//! Turns a set of photos into previews, measurements and alignment, front to back,
//! reporting as it goes. Results are kept on disk, so a set opens instantly next time.

use crate::align::{Anchor, Match, Reference};
use crate::analyze::{measure, FrameStats};
use crate::catalog::{FileInfo, SetInfo};
use crate::flow;
use crate::jpeg::{self, Gray, Rgb};
use crate::rot::{apply, Pose, Span};
use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// Film strip and sky strip pictures.
pub const THUMB: (usize, usize) = (256, 128);
/// One of each kind of photo. Raised by two when photos have to be measured anew: how they line up is still taken
/// from the version before.
const CACHE_VERSION: u32 = 3;
const PLAIN_VERSION: u32 = 4;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Analysis {
    version: u32,
    pub stats: Vec<FrameStats>,
    pub matches: Vec<Option<Match>>,
    pub gap: Option<GapMethod>,
    /// How wide plain photos turned out to be, when they do not say. 0: nothing found.
    #[serde(default)]
    pub fov: f32,
    /// How long the files were that all this was read from. Developed again, they have another length.
    #[serde(default)]
    pub sizes: Vec<u64>,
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
pub fn load_preview(set: &SetInfo, i: usize) -> Result<Rgb> {
    let f = &set.files[i];
    let mut file = fs::File::open(&f.path).with_context(|| format!("opening {}", f.path.display()))?;
    let mut b = Vec::with_capacity(jpeg::EMBEDDED_HEAD as usize);
    (&mut file).take(jpeg::EMBEDDED_HEAD).read_to_end(&mut b)?;
    if let Some(p) = jpeg::embedded_preview(&b) {
        if file.metadata()?.len() >= f.size {
            return Ok(p);
        }
    }
    file.read_to_end(&mut b)?;
    jpeg::preview_held(&b, set.turned)
}

pub enum Step<'a> {
    /// Frames `..done` have previews, measurements and alignment. More may be known from before.
    Ready { done: usize, total: usize, analysis: &'a Analysis },
}

pub fn gray1280(p: &Rgb) -> Gray {
    let mut g = p.gray();
    while g.w >= 2560 {
        g = g.half();
    }
    g
}

/// Photos are read on threads of their own. The window's small jobs run on the common ones, and
/// would otherwise wait behind a slow card, or for ever behind one that was pulled out.
fn readers() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        // Every photo is decoded whole, and a phone has little memory.
        let n = if cfg!(target_os = "android") { cores.min(4) } else { (cores - 1).max(1) };
        rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("reader {i}")).build().expect("threads")
    })
}

/// Reads a whole photo while copying it somewhere.
pub type Copier<'a> = &'a (dyn Fn(&FileInfo) -> Result<Vec<u8>> + Sync);

pub fn run(set: &SetInfo, cache: &Path, cancel: &AtomicBool, on: &mut dyn FnMut(Step)) -> Result<Analysis> {
    run_copying(set, cache, None, cancel, on)
}

/// The length of every photo's file, and whether it is another one than was read before, or could not be read
/// then. A photo that is gone counts as it was.
fn look_at_files(set: &SetInfo, old: Option<&Analysis>) -> Vec<(u64, bool)> {
    let known = |i: usize| old.and_then(|a| a.sizes.get(i).copied()).unwrap_or(set.files[i].size);
    let away = |i: usize| old.is_some_and(|a| a.stats[i].away);
    // On a drive that is not there, each look can take long.
    let there = set.files.first().into_iter().chain(set.files.last()).any(|f| f.path.exists());
    let look = |i: usize| {
        let now = fs::metadata(&set.files[i].path).ok().filter(|_| there).map(|m| m.len());
        (now.unwrap_or(known(i)), now.is_some_and(|n| n != known(i) || away(i)))
    };
    readers().install(|| (0..set.files.len()).into_par_iter().map(look).collect())
}

/// Takes away what was made from photos that are others now, so it is made again.
fn forget(cache: &Path, new: &dyn Fn(usize) -> bool, n: usize) {
    let drop_from = |dir: PathBuf, stale: &dyn Fn(&str) -> bool| {
        for f in fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| stale(&f.file_name().to_string_lossy())) {
            let _ = fs::remove_file(f.path());
        }
    };
    (0..n).filter(|i| new(*i)).for_each(|i| drop(fs::remove_file(preview_path(cache, i))));
    drop_from(cache.to_path_buf(), &|f| f.starts_with("match-"));
    // Named after the two photos they lie between.
    drop_from(cache.join("ai"), &|f| f.split('-').take(2).any(|i| i.parse().is_ok_and(new)));
}

/// With a copier, every photo is read once: for the copy, the preview and the analysis.
pub fn run_copying(set: &SetInfo, cache: &Path, copy: Option<Copier>, cancel: &AtomicBool, on: &mut dyn FnMut(Step)) -> Result<Analysis> {
    fs::create_dir_all(cache)?;
    let store = cache.join("analysis.json");
    let n = set.files.len();
    let version = if set.is_360 { CACHE_VERSION } else { PLAIN_VERSION };
    let old = fs::read(&store).ok().and_then(|b| serde_json::from_slice::<Analysis>(&b).ok());
    let old = old.filter(|a| [a.version, a.version + 2].contains(&version) && a.stats.len() == n && a.matches.len() == n && a.gap.is_some());
    // Photos on a card that was not there are read once it is, and those that were developed again.
    let files = look_at_files(set, old.as_ref());
    let new = |i: usize| files.get(i).is_some_and(|f| f.1);
    let first_new = (0..n).find(|i| new(*i));
    if first_new.is_some() {
        forget(cache, &new, n);
    }
    // With a copier every photo has to be copied, however well it is known.
    let done = |a: &Analysis| a.version == version && copy.is_none();
    if let Some(a) = old.as_ref().filter(|a| done(a) && first_new.is_none()) {
        on(Step::Ready { done: n, total: n, analysis: a });
        return Ok(a.clone());
    }
    let kept = |i: usize| old.as_ref().filter(|_| !new(i));
    let turn = |a: &Analysis, i: usize| a.matches[i].filter(|m| m.conf > 0.5).map(|m| m.pose);
    // What is known is there all the while, unless some of it shows what is no more.
    let whole = old.is_some() && first_new.is_none();
    let mut a = match &old {
        Some(o) if whole => Analysis { version, ..o.clone() },
        _ => Analysis { version, fov: old.as_ref().map_or(0.0, |o| o.fov), ..Default::default() },
    };
    a.sizes = files.iter().map(|f| f.0).collect();
    let mut span = if a.fov > 0.0 && set.fov == 0.0 { SetInfo { fov: a.fov, ..set.clone() }.span() } else { set.span() };
    let mut aligner = Aligner::new(Anchor::Ground, span);
    if whole {
        on(Step::Ready { done: 0, total: n, analysis: &a });
    }
    // Turns go on being counted as they were, or everything framed would shift: new photos are lined up with the
    // nearest one that is as it was.
    let near = first_new.and_then(|k| (0..n).filter_map(|i| Some((i, turn(kept(i)?, i)?))).min_by_key(|(i, _)| i.abs_diff(k)));
    if let Some((p, pose)) = near.and_then(|(i, pose)| Some((load_cached(cache, i).ok()?, pose))) {
        aligner.start(&gray1280(&p), pose);
    }
    let batch = (readers().current_num_threads() * 2).max(8);
    for from in (0..n).step_by(batch) {
        let to = (from + batch).min(n);
        let read = |i: usize| {
            if cancel.load(Ordering::Relaxed) {
                return Default::default();
            }
            if let Some(o) = kept(i).filter(|o| done(o)) {
                return (o.stats[i].clone(), None);
            }
            match prepare(set, cache, i, copy) {
                Ok((s, g)) => (s, Some(g).filter(|_| kept(i).is_none())),
                Err(e) => {
                    let away = e.chain().any(|c| c.is::<std::io::Error>());
                    (FrameStats { error: Some(format!("{e:#}")), away, ..Default::default() }, None)
                }
            }
        };
        let got: Vec<(FrameStats, Option<Gray>)> = readers().install(|| (from..to).into_par_iter().map(read).collect());
        if cancel.load(Ordering::Relaxed) {
            anyhow::bail!("cancelled");
        }
        let (stats, grays): (Vec<_>, Vec<_>) = got.into_iter().unzip();
        if aligner.refs.is_empty() {
            // Every photo is another one. The first to be seen well is taken to be turned as it was.
            let was = |k: usize| Some((grays[k].as_ref().filter(|_| stats[k].luma > 8.0)?, turn(old.as_ref()?, from + k)?));
            if let Some((g, pose)) = (0..grays.len()).find_map(was) {
                aligner.start(g, pose);
            }
        }
        let lined_up = readers().install(|| aligner.next(&stats, &grays));
        let at = if whole { from..to } else { from..from };
        a.matches.splice(at.clone(), lined_up.into_iter().enumerate().map(|(k, m)| kept(from + k).map_or(m, |o| o.matches[from + k])));
        a.stats.splice(at, stats);
        on(Step::Ready { done: to, total: n, analysis: &a });
    }
    if !old.as_ref().is_some_and(|o| (0..n).any(|i| turn(o, i).is_some())) {
        centre(&mut a.matches);
    }
    if old.is_none() && set.fov == 0.0 && !set.is_360 {
        if let Some(fov) = readers().install(|| find_width(set, cache, &a)) {
            a.fov = fov;
            span = SetInfo { fov, ..set.clone() }.span();
            a.matches = realign(cache, &a.stats, &Anchor::Ground, span, cancel, &mut |_| {})?;
        }
    }
    if !whole {
        a.gap = Some(readers().install(|| choose_gap_method(cache, &a, span)));
    }
    fs::write(&store, serde_json::to_vec(&a)?)?;
    on(Step::Ready { done: n, total: n, analysis: &a });
    Ok(a)
}

/// Makes photo `i`'s preview and small picture, unless they are there, and measures it.
pub fn prepare(set: &SetInfo, cache: &Path, i: usize, copy: Option<Copier>) -> Result<(FrameStats, Gray)> {
    fs::create_dir_all(cache)?;
    let at = preview_path(cache, i);
    let bytes = copy.map(|c| c(&set.files[i])).transpose()?;
    let p = match fs::read(&at).ok().and_then(|b| jpeg::decode(&b).ok()) {
        Some(p) => p,
        None => {
            let p = match &bytes {
                Some(b) => jpeg::preview_held(b, set.turned)?,
                None => load_preview(set, i)?,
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
    span: Span,
    anchor: Anchor,
    refs: Vec<(Reference, Pose)>,
    last: Pose,
}

impl Aligner {
    pub fn new(anchor: Anchor, span: Span) -> Self {
        Aligner { span, anchor, refs: vec![], last: Pose::default() }
    }

    /// Lines up with this photo from now on, which is turned by `pose`. False when it has too little to hold on to.
    fn start(&mut self, g: &Gray, pose: Pose) -> bool {
        let r = Reference::turned(g, &self.anchor, self.span, &pose);
        let good = r.usable();
        if good {
            self.refs.push((r, pose));
            self.last = pose;
        }
        good
    }

    pub fn next(&mut self, stats: &[FrameStats], grays: &[Option<Gray>]) -> Vec<Option<Match>> {
        let good = |i: usize| stats[i].ok && stats[i].luma > 8.0;
        if self.refs.is_empty() {
            if let Some(g) = (0..grays.len()).filter(|&i| good(i)).find_map(|i| grays[i].as_ref()) {
                self.start(g, Pose::default());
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
                // Only the first and the newest are looked at, and each takes megabytes.
                self.refs.truncate(1);
                self.refs.push((Reference::turned(grays[i].as_ref().unwrap(), &self.anchor, self.span, &m.pose), m.pose));
            }
        }
        out
    }
}

/// Aligns again from the stored previews, for another anchor. Without one match, there is too little to hold on to.
pub fn realign(cache: &Path, stats: &[FrameStats], anchor: &Anchor, span: Span, cancel: &AtomicBool, on: &mut dyn FnMut(usize)) -> Result<Vec<Option<Match>>> {
    let mut al = Aligner::new(anchor.clone(), span);
    // An area is looked up on the photo it was drawn on, or on the first one that shows something.
    if let Anchor::Area { photo, .. } = anchor {
        let good = |i: &usize| stats[*i].ok && stats[*i].luma > 8.0;
        let at = Some(*photo as usize).filter(|i| *i < stats.len() && good(i)).or_else(|| (0..stats.len()).find(good));
        if !at.and_then(|i| load_cached(cache, i).ok()).is_some_and(|p| al.start(&gray1280(&p), Pose::default())) {
            return Ok(vec![None; stats.len()]);
        }
    }
    let batch = (readers().current_num_threads() * 2).max(8);
    let mut out = Vec::with_capacity(stats.len());
    for (b, s) in stats.chunks(batch).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            anyhow::bail!("cancelled");
        }
        let load = |k: usize| s[k].ok.then(|| load_cached(cache, b * batch + k).ok().map(|p| gray1280(&p))).flatten();
        let g: Vec<Option<Gray>> = readers().install(|| (0..s.len()).into_par_iter().map(load).collect());
        out.extend(readers().install(|| al.next(s, &g)));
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
pub fn upright(p: &Rgb, pose: &Pose, span: Span, w: usize, h: usize) -> Gray {
    let mut g = p.gray();
    while g.w > w {
        g = g.half();
    }
    let r = pose.mat();
    let px = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (u, v) = span.pixel(apply(&r, span.dir((i % w) as f32, (i / w) as f32, w, h)), g.w, g.h);
            // Past the side of a plain photo its edge goes on, instead of the other side.
            g.at(if span == Span::Sphere { u } else { u.clamp(0.0, g.w as f32 - 1.0) }, v)
        })
        .collect();
    Gray { w, h, px }
}

/// How wide plain photos are, from how they line up: a camera that turned moves things at the
/// sides further than in the middle, and by how much depends on the lens. None when the camera
/// hardly turned, and then it does not matter either.
fn find_width(set: &SetInfo, cache: &Path, a: &Analysis) -> Option<f32> {
    let good: Vec<usize> = (0..a.stats.len()).filter(|&i| a.stats[i].ok && a.stats[i].luma > 8.0).collect();
    let pick: Vec<Gray> = good.iter().step_by((good.len() / 16).max(1)).filter_map(|&i| load_cached(cache, i).ok().map(|p| gray1280(&p))).collect();
    let (first, rest) = pick.split_first()?;
    // How well they line up on average.
    let score = |fov: f32| {
        let r = Reference::new(first, &Anchor::Ground, SetInfo { fov, ..set.clone() }.span());
        let m: Vec<Match> = rest.par_iter().map(|g| r.align(g, Pose::default())).collect();
        m.iter().map(|m| m.conf).sum::<f32>() / m.len().max(1) as f32
    };
    let usual = set.width_seen();
    let base = score(usual);
    let (mut best, mut top) = (usual, base);
    let mut step = 10.0;
    for fov in [35.0, 45.0, 55.0, 75.0, 85.0, 95.0, 105.0, 115.0] {
        let s = score(fov);
        if s > top {
            (best, top) = (fov, s);
        }
    }
    if top < base + 0.02 {
        return None;
    }
    while step > 1.0 {
        step *= 0.5;
        for fov in [best - step, best + step] {
            let s = score(fov);
            if s > top {
                (best, top) = (fov, s);
            }
        }
    }
    Some(best)
}

/// Hides good frames, rebuilds them both ways and keeps the method that came closer.
fn choose_gap_method(cache: &Path, a: &Analysis, span: Span) -> GapMethod {
    let n = a.stats.len();
    let fine = |i: usize| a.matches[i].map_or(false, |m| m.conf > 0.5) && a.stats[i].ok;
    let calm = |i: usize| (a.stats[i].luma - a.stats[i - 1].luma).abs() + (a.stats[i].luma - a.stats[i + 1].luma).abs() < 0.08 * a.stats[i].luma;
    let all: Vec<usize> = (1..n.saturating_sub(1)).filter(|&i| fine(i - 1) && fine(i) && fine(i + 1) && calm(i)).collect();
    let pick: Vec<usize> = all.iter().step_by((all.len() / 12).max(1)).copied().collect();
    let wins: Vec<bool> = pick
        .par_iter()
        .filter_map(|&i| {
            let g = |j: usize| load_cached(cache, j).ok().map(|p| upright(&p, &a.matches[j].unwrap().pose, span, flow::FLOW_W, flow::FLOW_H));
            let (p, m, q) = (g(i - 1)?, g(i)?, g(i + 1)?);
            let f = flow::estimate_in(span, &p, &q);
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
    fn photos_out_of_reach_are_read_once_they_are_back() {
        let t = tempfile::tempdir().unwrap();
        let set = make(t.path(), 8);
        let cache = t.path().join("cache");
        let away = t.path().join("away");
        fs::rename(&set.files[6].path, &away).unwrap();
        let a = run(&set, &cache, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert!(!a.stats[6].ok && a.stats[6].away && a.stats[5].ok);
        fs::rename(&away, &set.files[6].path).unwrap();
        let a = run(&set, &cache, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert!(a.stats[6].ok && a.matches[6].is_some());
    }

    /// The window works out light and frames on the common threads.
    #[test]
    fn a_card_that_hangs_does_not_hold_up_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let set = make(t.path(), 60);
        let go = AtomicBool::new(false);
        let copy = |f: &FileInfo| -> Result<Vec<u8>> {
            while !go.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Ok(fs::read(&f.path)?)
        };
        std::thread::scope(|s| {
            let reading = s.spawn(|| run_copying(&set, &t.path().join("cache"), Some(&copy), &AtomicBool::new(false), &mut |_| {}).unwrap());
            std::thread::sleep(std::time::Duration::from_millis(100));
            let (tx, rx) = std::sync::mpsc::channel();
            s.spawn(move || tx.send((0..1000).into_par_iter().map(|i| i * 2).sum::<usize>()));
            let done = rx.recv_timeout(std::time::Duration::from_secs(5));
            go.store(true, Ordering::Relaxed);
            assert_eq!(done, Ok(999_000));
            assert!(reading.join().unwrap().stats.iter().all(|s| s.ok));
        });
    }

    #[test]
    fn cancel_stops() {
        let t = tempfile::tempdir().unwrap();
        let set = make(t.path(), 4);
        assert!(run(&set, &t.path().join("c"), &AtomicBool::new(true), &mut |_| {}).is_err());
    }

    #[test]
    fn photos_developed_again_are_read_again() {
        let t = tempfile::tempdir().unwrap();
        let set = make(t.path(), 12);
        let cache = t.path().join("cache");
        let go = || run(&set, &cache, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let a = go();
        let (preview, made) = (fs::read(preview_path(&cache, 3)).unwrap(), crate::ai::file(&cache, crate::ai::made_id(3, 4, 0.5), true));
        fs::create_dir_all(made.parent().unwrap()).unwrap();
        fs::write(&made, b"from the old photo").unwrap();
        // Brighter, under the same name.
        let f = frame(&Scene { pose: Pose::new(0.0, 2.0 * (3f32 * 0.3).sin(), 0.0), light: 1.3, ..Default::default() }, 1280, 640);
        fs::write(&set.files[3].path, jpeg::encode(&f.px, f.w, f.h, 92).unwrap()).unwrap();
        let b = go();
        assert!(b.stats[3].luma > a.stats[3].luma * 1.2, "{} {}", a.stats[3].luma, b.stats[3].luma);
        assert!(fs::read(preview_path(&cache, 3)).unwrap() != preview && !made.exists());
        // The rest is as it was, and this one is lined up with it.
        assert!((0..12).filter(|i| *i != 3).all(|i| b.matches[i] == a.matches[i] && b.stats[i].luma == a.stats[i].luma));
        assert!(b.matches[3].unwrap().pose.distance(&a.matches[3].unwrap().pose) < 0.05);
        // From then on it is known.
        fs::write(preview_path(&cache, 3), b"not looked at").unwrap();
        assert_eq!(go().matches, b.matches);
    }

    /// The light is measured finer than it once was. Photos stay lined up as they were, so a finished edit
    /// looks the same.
    #[test]
    fn an_analysis_from_before_keeps_its_turns() {
        let t = tempfile::tempdir().unwrap();
        let set = make(t.path(), 8);
        let cache = t.path().join("cache");
        run(&set, &cache, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let store = cache.join("analysis.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
        v["version"] = 1.into();
        v.as_object_mut().unwrap().remove("sizes");
        for c in v["stats"].as_array_mut().unwrap().iter_mut().flat_map(|s| s["cells"].as_array_mut().unwrap()).flat_map(|c| c.as_array_mut().unwrap()) {
            *c = c.as_f64().unwrap().round().into();
        }
        for m in v["matches"].as_array_mut().unwrap() {
            m["pose"]["y"] = (m["pose"]["y"].as_f64().unwrap() + 3.0).into();
        }
        fs::write(&store, serde_json::to_vec(&v).unwrap()).unwrap();
        let old: Analysis = serde_json::from_value(v).unwrap();
        let mut shown = vec![];
        let a = run(&set, &cache, &AtomicBool::new(false), &mut |Step::Ready { analysis, .. }| shown.push(analysis.stats.len())).unwrap();
        assert_eq!(a.matches, old.matches);
        assert!(a.stats.iter().all(|s| s.cells.iter().flatten().any(|c| c.fract() != 0.0)), "measured anew");
        assert!(shown.iter().all(|n| *n == 8), "all of it is there all the while: {shown:?}");
    }

    #[test]
    fn few_photos_are_kept_for_lining_up() {
        let mut al = Aligner::new(Anchor::Ground, Span::Sphere);
        for b in 0..6 {
            let g: Vec<Option<Gray>> = (0..3).map(|i| Some(frame(&Scene { noise: 16.0, seed: b * 3 + i, ..Default::default() }, 1280, 640).gray())).collect();
            let m = al.next(&vec![FrameStats { ok: true, luma: 50.0, ..Default::default() }; 3], &g);
            assert!(b == 0 || m.iter().flatten().all(|m| m.conf > crate::align::WEAK && m.conf < 0.6), "{m:?}");
        }
        assert!(al.refs.len() <= 2, "{}", al.refs.len());
    }

    /// One thing stands still and everything around it moves. The tripod is knocked half way.
    #[test]
    fn an_area_is_looked_for_where_it_was_drawn() {
        use crate::rot::{dir_of, transpose};
        let cache = tempfile::tempdir().unwrap();
        let (w, h) = (1280, 640);
        let turned = |i: usize| if i < 6 { 0.0 } else { 30.0 };
        let stats: Vec<FrameStats> = (0..12)
            .map(|i| {
                let (back, away) = (transpose(&Pose::new(0.0, turned(i), 0.0).mat()), Pose::new(0.0, 40.0 + i as f32 * 25.0, 0.0).mat());
                let px = (0..w * h).into_par_iter().flat_map_iter(|k| {
                    let d = apply(&back, dir_of((k % w) as f32, (k / w) as f32, w, h));
                    let still = d[0].atan2(d[2]).to_degrees().abs() < 15.0 && (-35.0..-5.0).contains(&d[1].asin().to_degrees());
                    // Mirrored, so the thing itself is nowhere else.
                    crate::synth::color(&Scene::default(), if still { d } else { apply(&away, [-d[0], d[1], d[2]]) }).map(|v| v as u8)
                });
                let p = Rgb { w, h, px: px.collect() };
                fs::write(preview_path(cache.path(), i), jpeg::encode(&p.px, w, h, 92).unwrap()).unwrap();
                measure(&p)
            })
            .collect();
        // Drawn on photo 9, where it is 30 degrees further round.
        let area = Anchor::Area { x0: 0.5 + 16.0 / 360.0, x1: 0.5 + 44.0 / 360.0, y0: 0.5 + 6.0 / 180.0, y1: 0.5 + 34.0 / 180.0, photo: 9 };
        let m = realign(cache.path(), &stats, &area, Span::Sphere, &AtomicBool::new(false), &mut |_| {}).unwrap();
        // Where each photo is taken to show the middle of it.
        let at = |round: f32| dir_of((0.5 + round / 360.0) * w as f32 - 0.5, (0.5 + 20.0 / 180.0) * h as f32 - 0.5, w, h);
        let thing = apply(&transpose(&m[9].unwrap().pose.mat()), at(30.0));
        for i in 0..12 {
            let (a, b) = (apply(&m[i].unwrap().pose.mat(), thing), at(turned(i)));
            let off = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).clamp(-1.0, 1.0).acos().to_degrees();
            assert!(off < 0.1, "photo {i} is {off} degrees off: {:?}", m[i]);
        }
        // With nothing to hold on to there, no photo is said to fit.
        let small = Anchor::Area { x0: 0.6, x1: 0.62, y0: 0.6, y1: 0.62, photo: 9 };
        assert!(realign(cache.path(), &stats, &small, Span::Sphere, &AtomicBool::new(false), &mut |_| {}).unwrap().iter().all(Option::is_none));
    }

    /// Pointing steeply up, the camera noted for one photo that it was held on its side.
    #[test]
    fn a_photo_taken_for_turned_is_read_like_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let set = make(t.path(), 4);
        let b = fs::read(&set.files[2].path).unwrap();
        let note = [b"\xFF\xE1\0\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0".as_slice(), &[0; 4]].concat();
        let b = [&b[..2], &note, &b[2..]].concat();
        fs::write(&set.files[2].path, &b).unwrap();
        let (cache, id) = (t.path().join("cache"), crate::ai::made_id(2, 3, 0.5));
        // The in-betweener does not look at such notes.
        let maker: crate::ai::Maker = std::sync::Arc::new(|_, _, _, out, _| Ok(fs::write(out, jpeg::encode(&[90; 64 * 32 * 3], 64, 32, 90)?)?));
        for (turned, w, h) in [(1, 1280, 640), (0, 640, 1280)] {
            let set = SetInfo { turned, ..set.clone() };
            let p = load_preview(&set, 2).unwrap();
            assert_eq!((p.w, p.h), (w, h));
            let whole = crate::export::rgba_held(&b, (w as u32, h as u32), set.held(2)).unwrap();
            assert!(whole.px.iter().zip(p.px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255])).all(|(a, b)| a.abs_diff(b) < 2));
            crate::ai::make(&maker, &cache, &set, id, &AtomicBool::new(false)).unwrap();
            let made = jpeg::decode(&fs::read(crate::ai::file(&cache, id, true)).unwrap()).unwrap();
            assert_eq!(made.w > made.h, turned == 1);
            assert_eq!(set.held(id), 0, "that one is upright");
        }
    }
}
