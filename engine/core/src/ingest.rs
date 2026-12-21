//! Turns a set of photos into previews, measurements and alignment, front to back,
//! reporting as it goes. Results are kept on disk, so a set opens instantly next time.

use crate::align::{Anchor, Match, Reference};
use crate::analyze::{measure, FrameStats};
use crate::catalog::{FileInfo, SetInfo};
use crate::flow;
use crate::jpeg::{self, Gray, Rgb};
use crate::rot::{apply, dir_of, pixel_of, Pose};
use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Film strip and sky strip pictures.
pub const THUMB: (usize, usize) = (256, 128);
const CACHE_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Analysis {
    version: u32,
    pub stats: Vec<FrameStats>,
    pub matches: Vec<Option<Match>>,
    pub gap: Option<GapMethod>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapMethod {
    Blend,
    Motion,
    /// Pictures made by AI.
    Ai,
}

pub fn preview_path(cache: &Path, i: usize) -> PathBuf {
    cache.join(format!("p{i:05}.jpg"))
}
pub fn thumb_path(cache: &Path, i: usize) -> PathBuf {
    cache.join(format!("t{i:05}.jpg"))
}

/// Reads what a preview needs. With `head_only` just the start of the file is fetched,
/// which is enough for photos that carry their own preview.
pub fn load_preview(f: &FileInfo) -> Result<Rgb> {
    let mut file = fs::File::open(&f.path).with_context(|| format!("opening {}", f.path.display()))?;
    let mut b = Vec::with_capacity(jpeg::EMBEDDED_HEAD as usize);
    (&mut file).take(jpeg::EMBEDDED_HEAD).read_to_end(&mut b)?;
    if let Some(p) = jpeg::embedded_preview(&b) {
        if file.metadata()?.len() >= f.size {
            return Ok(p);
        }
    }
    file.read_to_end(&mut b)?;
    jpeg::preview(&b)
}

pub enum Step<'a> {
    /// Frames `..done` have previews, measurements and alignment.
    Ready { done: usize, total: usize, analysis: &'a Analysis },
}

pub fn gray1280(p: &Rgb) -> Gray {
    let mut g = p.gray();
    while g.w >= 2560 {
        g = g.half();
    }
    g
}

/// Reads a whole photo while copying it somewhere.
pub type Copier<'a> = &'a (dyn Fn(&FileInfo) -> Result<Vec<u8>> + Sync);

pub fn run(set: &SetInfo, cache: &Path, cancel: &AtomicBool, on: &mut dyn FnMut(Step)) -> Result<Analysis> {
    run_copying(set, cache, None, cancel, on)
}

/// With a copier, every photo is read once: for the copy, the preview and the analysis.
pub fn run_copying(set: &SetInfo, cache: &Path, copy: Option<Copier>, cancel: &AtomicBool, on: &mut dyn FnMut(Step)) -> Result<Analysis> {
    fs::create_dir_all(cache)?;
    let store = cache.join("analysis.json");
    let n = set.files.len();
    if let Some(a) = fs::read(&store).ok().and_then(|b| serde_json::from_slice::<Analysis>(&b).ok()) {
        if a.version == CACHE_VERSION && a.stats.len() == n && a.gap.is_some() {
            on(Step::Ready { done: n, total: n, analysis: &a });
            return Ok(a);
        }
    }
    let mut a = Analysis { version: CACHE_VERSION, stats: vec![], matches: vec![], gap: None };
    let mut aligner = Aligner::new(Anchor::Ground);
    let batch = (rayon::current_num_threads() * 2).max(8);
    for (b, files) in set.files.chunks(batch).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            anyhow::bail!("cancelled");
        }
        let got: Vec<(FrameStats, Option<Gray>)> = files
            .par_iter()
            .enumerate()
            .map(|(k, f)| match prepare(f, cache, b * batch + k, copy) {
                Ok((s, g)) => (s, Some(g)),
                Err(e) => (FrameStats { error: Some(format!("{e:#}")), ..Default::default() }, None),
            })
            .collect();
        let (stats, grays): (Vec<_>, Vec<_>) = got.into_iter().unzip();
        a.matches.extend(aligner.next(&stats, &grays));
        a.stats.extend(stats);
        on(Step::Ready { done: a.stats.len(), total: n, analysis: &a });
    }
    centre(&mut a.matches);
    a.gap = Some(choose_gap_method(cache, &a));
    fs::write(&store, serde_json::to_vec(&a)?)?;
    on(Step::Ready { done: n, total: n, analysis: &a });
    Ok(a)
}

fn prepare(f: &FileInfo, cache: &Path, i: usize, copy: Option<Copier>) -> Result<(FrameStats, Gray)> {
    let at = preview_path(cache, i);
    let bytes = copy.map(|c| c(f)).transpose()?;
    let p = match fs::read(&at).ok().and_then(|b| jpeg::decode(&b).ok()) {
        Some(p) => p,
        None => {
            let p = match &bytes {
                Some(b) => jpeg::preview(b)?,
                None => load_preview(f)?,
            };
            let part = at.with_extension("part");
            fs::write(&part, jpeg::encode(&p.px, p.w, p.h, 92)?)?;
            fs::rename(part, &at)?;
            p
        }
    };
    let t = p.resize(THUMB.0, (p.h * THUMB.0 / p.w).max(1));
    fs::write(thumb_path(cache, i), jpeg::encode(&t.px, t.w, t.h, 85)?)?;
    Ok((measure(&p), gray1280(&p)))
}

/// Aligns frames in order. Keeps a few references so a long night that changes from
/// dusk to darkness still finds something similar to compare with.
pub struct Aligner {
    anchor: Anchor,
    refs: Vec<(Reference, Pose)>,
    last: Pose,
}

impl Aligner {
    pub fn new(anchor: Anchor) -> Self {
        Aligner { anchor, refs: vec![], last: Pose::default() }
    }

    pub fn next(&mut self, stats: &[FrameStats], grays: &[Option<Gray>]) -> Vec<Option<Match>> {
        let good = |i: usize| stats[i].ok && stats[i].luma > 8.0;
        if self.refs.is_empty() {
            if let Some(i) = (0..grays.len()).find(|&i| good(i) && grays[i].is_some()) {
                let r = Reference::new(grays[i].as_ref().unwrap(), &self.anchor);
                if r.usable() {
                    self.refs.push((r, Pose::default()));
                }
            }
        }
        if self.refs.is_empty() {
            return vec![None; grays.len()];
        }
        let (refs, last) = (&self.refs, self.last);
        let out: Vec<Option<Match>> = grays
            .par_iter()
            .map(|g| {
                let g = g.as_ref()?;
                let mut best: Option<Match> = None;
                for (r, base) in refs.iter().take(1).chain(refs.iter().skip(1).rev().take(1)) {
                    let rel = crate::rot::mul(&last.mat(), &crate::rot::transpose(&base.mat()));
                    let m = r.align(g, Pose::of(&rel));
                    let pose = Pose::of(&crate::rot::mul(&m.pose.mat(), &base.mat()));
                    // Later references add a small error each, so the first one is preferred.
                    if best.map_or(true, |b| m.conf > b.conf + 0.08) {
                        best = Some(Match { pose, conf: m.conf });
                    }
                }
                best
            })
            .collect();
        let top = (0..out.len()).filter(|&i| good(i)).max_by(|&a, &b| out[a].map_or(0.0, |m| m.conf).total_cmp(&out[b].map_or(0.0, |m| m.conf)));
        if let Some(m) = out.iter().rev().flatten().find(|m| m.conf > 0.5) {
            self.last = m.pose;
        }
        if let Some((i, m)) = top.and_then(|i| out[i].map(|m| (i, m))) {
            if m.conf < 0.6 && m.conf > crate::align::WEAK {
                self.refs.push((Reference::new(grays[i].as_ref().unwrap(), &self.anchor), m.pose));
            }
        }
        out
    }
}

/// Aligns again from the stored previews, for another anchor.
pub fn realign(cache: &Path, stats: &[FrameStats], anchor: &Anchor, cancel: &AtomicBool, on: &mut dyn FnMut(usize)) -> Result<Vec<Option<Match>>> {
    let mut al = Aligner::new(anchor.clone());
    let batch = (rayon::current_num_threads() * 2).max(8);
    let mut out = Vec::with_capacity(stats.len());
    for (b, s) in stats.chunks(batch).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            anyhow::bail!("cancelled");
        }
        let g: Vec<Option<Gray>> = (0..s.len())
            .into_par_iter()
            .map(|k| s[k].ok.then(|| load_cached(cache, b * batch + k).ok().map(|p| gray1280(&p))).flatten())
            .collect();
        out.extend(al.next(s, &g));
        on(out.len());
    }
    centre(&mut out);
    Ok(out)
}

pub fn load_cached(cache: &Path, i: usize) -> Result<Rgb> {
    jpeg::decode(&fs::read(preview_path(cache, i))?)
}

/// Makes the middle of the drift the neutral position, so corrections stay small.
fn centre(m: &mut [Option<Match>]) {
    let good: Vec<Pose> = m.iter().flatten().filter(|m| m.conf > 0.5).map(|m| m.pose).collect();
    if good.is_empty() {
        return;
    }
    let mid = |f: &dyn Fn(&Pose) -> f32| {
        let mut v: Vec<f32> = good.iter().map(f).collect();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    let c = Pose::new(mid(&|p| p.x), mid(&|p| p.y), mid(&|p| p.z));
    let back = crate::rot::transpose(&c.mat());
    for m in m.iter_mut().flatten() {
        m.pose = Pose::of(&crate::rot::mul(&m.pose.mat(), &back));
    }
}

/// A frame turned back to the reference direction, small, for comparing pictures.
pub fn upright(p: &Rgb, pose: &Pose, w: usize, h: usize) -> Gray {
    let mut g = p.gray();
    while g.w > w {
        g = g.half();
    }
    let r = pose.mat();
    let px = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (u, v) = pixel_of(apply(&r, dir_of((i % w) as f32, (i / w) as f32, w, h)), g.w, g.h);
            g.at(u, v)
        })
        .collect();
    Gray { w, h, px }
}

/// Hides good frames, rebuilds them both ways and keeps the method that came closer.
fn choose_gap_method(cache: &Path, a: &Analysis) -> GapMethod {
    let n = a.stats.len();
    let fine = |i: usize| a.matches[i].map_or(false, |m| m.conf > 0.5) && a.stats[i].ok;
    let calm = |i: usize| (a.stats[i].luma - a.stats[i - 1].luma).abs() + (a.stats[i].luma - a.stats[i + 1].luma).abs() < 0.08 * a.stats[i].luma;
    let all: Vec<usize> = (1..n.saturating_sub(1)).filter(|&i| fine(i - 1) && fine(i) && fine(i + 1) && calm(i)).collect();
    let pick: Vec<usize> = all.iter().step_by((all.len() / 12).max(1)).copied().collect();
    let wins: Vec<bool> = pick
        .par_iter()
        .filter_map(|&i| {
            let g = |j: usize| load_cached(cache, j).ok().map(|p| upright(&p, &a.matches[j].unwrap().pose, flow::FLOW_W, flow::FLOW_H));
            let (p, m, q) = (g(i - 1)?, g(i)?, g(i + 1)?);
            let f = flow::estimate(&p, &q);
            let zero = flow::Flow { w: p.w, h: p.h, v: vec![[0.0; 2]; p.px.len()] };
            Some(flow::mse(&flow::between(&p, &q, &f, 0.5), &m) < flow::mse(&flow::between(&p, &q, &zero, 0.5), &m))
        })
        .collect();
    if wins.iter().filter(|w| **w).count() * 2 > wins.len() {
        GapMethod::Motion
    } else {
        GapMethod::Blend
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{frame, Scene};

    fn make(dir: &Path, n: usize) -> SetInfo {
        for i in 0..n {
            let s = Scene {
                pose: Pose::new(0.0, 2.0 * (i as f32 * 0.3).sin(), 0.0),
                light: if i + 1 == n { 0.03 } else { 1.0 },
                ..Default::default()
            };
            let f = frame(&s, 1280, 640);
            let p = dir.join(format!("IMG_20260101_200000_00_{:03}.jpg", i + 1));
            fs::write(&p, jpeg::encode(&f.px, f.w, f.h, 92).unwrap()).unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + i as u64 * 5);
            fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        crate::catalog::scan(&[dir.to_path_buf()]).remove(0)
    }

    #[test]
    fn whole_set_with_damage_and_cache() {
        let t = tempfile::tempdir().unwrap();
        let mut set = make(t.path(), 14);
        let cut = fs::read(&set.files[5].path).unwrap();
        fs::write(&set.files[5].path, &cut[..cut.len() / 3]).unwrap();
        set.files[5].size = cut.len() as u64;
        let cache = t.path().join("cache");
        let mut steps = 0;
        let a = run(&set, &cache, &AtomicBool::new(false), &mut |_| steps += 1).unwrap();
        assert!(steps >= 2);
        assert!(!a.stats[5].ok && a.stats[5].error.as_ref().unwrap().contains("cut off"));
        let v = crate::analyze::judge(&a.stats, &a.matches, 0.15);
        assert_eq!(v.iter().filter(|v| **v != crate::analyze::Verdict::Good).count(), 2, "{v:?}");
        let d = |i: usize| a.matches[i].unwrap().pose.y;
        for i in [1, 3, 8, 11] {
            let want = 2.0 * ((i as f32 * 0.3).sin());
            assert!((d(i) - d(0) - want).abs() < 0.04, "frame {i}: {} wanted {want}", d(i) - d(0));
        }
        let again = run(&set, &cache, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(again.matches, a.matches);
    }

    #[test]
    fn cancel_stops() {
        let t = tempfile::tempdir().unwrap();
        let set = make(t.path(), 4);
        assert!(run(&set, &t.path().join("c"), &AtomicBool::new(true), &mut |_| {}).is_err());
    }
}
