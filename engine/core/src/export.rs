//! Renders a project to a video file.

use crate::audio::{self, RATE};
use crate::encode::{self, Codec, Spec};
use crate::flow::{self, Flow};
use crate::ingest::{self, Analysis};
use crate::jpeg;
use crate::project::{Music, Project, Projection};
use crate::render::{shot, Compare, Gpu, Image, Pool, Renderer, Shot, Upload, Uploads};
use crate::timeline::Timeline;
use crate::{mp4tags, overlay};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

pub const FPS: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Vertical,
    Flat,
    Flat4k,
    Planet,
    Full360,
}

impl Preset {
    pub const ALL: [Preset; 5] = [Preset::Vertical, Preset::Flat, Preset::Flat4k, Preset::Planet, Preset::Full360];

    /// The full 360 size follows the photos.
    pub fn spec(self, photo: (u32, u32)) -> Spec {
        use Codec::*;
        let (w, h, codec, bitrate) = match self {
            Preset::Vertical => (1080, 1920, H264, 24_000_000),
            Preset::Flat => (1920, 1080, H264, 24_000_000),
            Preset::Flat4k => (3840, 2160, Hevc, 70_000_000),
            Preset::Planet => (1080, 1080, H264, 20_000_000),
            Preset::Full360 => (photo.0 & !1, photo.1 & !1, Hevc, 140_000_000),
        };
        Spec { w, h, fps: FPS, codec, bitrate, sound: false }
    }
    pub fn apply(self, p: &mut Project) {
        match self {
            Preset::Planet => p.view.projection = Projection::Planet,
            Preset::Full360 => p.view.projection = Projection::Full,
            // Another shape next to the chosen one is always a plain picture.
            Preset::Flat | Preset::Flat4k => p.view.projection = Projection::Flat,
            _ if matches!(p.view.projection, Projection::Full) => p.view.projection = Projection::Flat,
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub path: PathBuf,
    pub frames: u64,
    pub seconds: f64,
    pub took: f64,
    pub bytes: u64,
    pub waits: Waits,
}

/// Seconds the drawing thread spent waiting, to see what limits the speed.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Waits {
    pub photos: f64,
    pub upload: f64,
    pub gpu: f64,
    pub encoder: f64,
    /// Time inside the encoder, on its own thread.
    pub encoding: f64,
}

fn timed<T>(to: &mut f64, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let r = f();
    *to += t.elapsed().as_secs_f64();
    r
}

pub fn rgba(b: &[u8], size: (u32, u32)) -> Result<Image> {
    let p = jpeg::decode(b)?;
    let p = if (p.w as u32, p.h as u32) == size {
        p
    } else if (p.w as u32) < size.0 || (p.h as u32) < size.1 {
        p.enlarge(size.0 as usize, size.1 as usize)
    } else { p.resize(size.0 as usize, size.1 as usize) };
    let mut px = vec![255u8; p.w * p.h * 4];
    px.chunks_exact_mut(4).zip(p.px.chunks_exact(3)).for_each(|(o, i)| o[..3].copy_from_slice(i));
    Ok(Image { w: size.0, h: size.1, px })
}

/// The whole photo, ready to hand to the GPU.
fn full(g: &Gpu, up: &Arc<Uploads>, f: &Path, size: (u32, u32)) -> Result<Upload> {
    let b = std::fs::read(f).with_context(|| format!("The photo {} is gone.", f.display()))?;
    up.fill(g, &rgba(&b, size).with_context(|| format!("The photo {} could not be read.", f.display()))?)
}

pub fn preview_image(cache: &Path, i: usize, size: (u32, u32)) -> Result<Image> {
    let f = if crate::ai::is_made(i) { crate::ai::file(cache, i, false) } else { ingest::preview_path(cache, i) };
    rgba(&std::fs::read(f)?, size)
}

/// The file for a photo or a made picture: full size, or the preview in the cache.
pub fn source(set: &crate::catalog::SetInfo, cache: &Path, i: usize, full: bool) -> std::path::PathBuf {
    match (crate::ai::is_made(i), full) {
        (true, _) => crate::ai::file(cache, i, full),
        (false, true) => set.files[i].path.clone(),
        (false, false) => ingest::preview_path(cache, i),
    }
}

/// Motion between two photos, both turned to the steady direction.
pub fn motion(cache: &Path, tl: &Timeline, a: usize, b: usize) -> Result<Flow> {
    let g = |i: usize| Ok::<_, anyhow::Error>(ingest::upright(&ingest::load_cached(cache, i)?, &tl.poses[i], tl.span, flow::FLOW_W, flow::FLOW_H));
    let (a, b) = rayon::join(|| g(a), || g(b));
    Ok(flow::estimate(&a?, &b?))
}

/// One framed picture at photo position `f`, from the previews, without clock or trails.
pub fn still(gpu: &Arc<Gpu>, p: &Project, a: &Analysis, cache: &Path, f: f32, size: (u32, u32)) -> Result<jpeg::Rgb> {
    let mut p = p.clone();
    p.fx.star_trails = 0;
    p.view.aspect = size.0 as f32 / size.1.max(1) as f32;
    let tl = Timeline::build_with(&p, a, &crate::ai::ready_in(cache), false)?;
    let s = shot(&p, &tl, a, tl.time_of(f), None, Compare::Off);
    let ids = s.frames();
    let store = (2560, 1280);
    let mut r = Renderer::new(gpu.clone(), store, ids.len() as u32 + 2);
    r.set_lut(p.look.lut.as_deref())?;
    r.set_overlay(0, || (1, 1, vec![0; 4]));
    for &i in &ids {
        r.photos.put(gpu, i as u64, &preview_image(cache, i, store)?.px, &[]);
    }
    for k in s.flows() {
        r.put_flow(k, &motion(cache, &tl, k.0, k.1)?);
    }
    let t = r.target(size.0, size.1);
    r.draw(&s, &t);
    r.read_rgb(&t)
}

/// Work started before it is needed.
struct Ahead<K, V>(HashMap<K, Receiver<Result<V>>>);
impl<K: std::hash::Hash + Eq + Copy, V: Send + 'static> Ahead<K, V> {
    fn start(&mut self, k: K, f: impl FnOnce() -> Result<V> + Send + 'static) {
        self.0.entry(k).or_insert_with(|| {
            let (tx, rx) = channel();
            rayon::spawn(move || {
                let _ = tx.send(f());
            });
            rx
        });
    }
    fn take(&mut self, k: K) -> Option<Result<V>> {
        self.0.remove(&k).map(|r| r.recv().unwrap_or_else(|_| Err(anyhow::anyhow!("a background task stopped"))))
    }
}

pub struct Job<'a> {
    pub project: &'a Project,
    pub analysis: &'a Analysis,
    /// Folder with the previews of this set.
    pub cache: &'a Path,
    pub preset: Preset,
    /// A size of the user's choosing, instead of the preset's.
    pub size: Option<(u32, u32)>,
    pub out: &'a Path,
    /// The in-betweener is there, so gaps left on automatic are AI gaps, as in the preview.
    pub ai: bool,
}

pub fn run(gpu: &Arc<Gpu>, job: &Job, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<Report> {
    let part = job.out.with_extension("part.mp4");
    std::fs::create_dir_all(job.out.parent().context("no folder")?).with_context(|| format!("The folder for {} could not be created.", job.out.display()))?;
    let r = write(gpu, job, &part, cancel, progress).and_then(|(frames, seconds, took, waits)| {
        if job.preset == Preset::Full360 {
            mp4tags::mark_360(&part)?;
        }
        std::fs::rename(&part, job.out).context("The finished video could not be renamed.")?;
        Ok(Report { path: job.out.into(), frames, seconds, took, bytes: std::fs::metadata(job.out)?.len(), waits })
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

fn write(gpu: &Arc<Gpu>, job: &Job, part: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<(u64, f64, f64, Waits)> {
    let begun = Instant::now();
    let mut p = job.project.clone();
    job.preset.apply(&mut p);
    let a = job.analysis;
    let first = p.set.files.iter().find(|f| f.width > 0).context("The set has no readable photos.")?;
    let size = (first.width, first.height);
    let mut spec = job.preset.spec(size);
    if let Some((w, h)) = job.size {
        let (w, h) = (w.clamp(64, 8192) & !1, h.clamp(64, 8192) & !1);
        // H.264 stops at about 4K wide; past that, or above 1440p, HEVC keeps quality per bit.
        let big = w.max(h) > 2560;
        let px = (w * h) as f64 / (1080.0 * 1920.0);
        spec = Spec { w, h, codec: if big { Codec::Hevc } else { Codec::H264 }, bitrate: ((24_000_000.0 * px.powf(0.8)) as u32).clamp(6_000_000, 160_000_000), ..spec };
    }
    #[cfg(target_os = "android")]
    let mut spec = crate::ndk::fitting(spec);
    // The view of plain photos is kept inside them, for the shape that is really made.
    p.view.aspect = spec.w as f32 / spec.h as f32;
    let tl = Arc::new(Timeline::build_with(&p, a, &crate::ai::ready_in(job.cache), job.ai)?);
    let total = ((tl.duration() * FPS as f64).round() as u64).max(1);
    let at = |n: u64| n as f64 / FPS as f64;
    let song = match &p.music.path {
        Some(f) if !p.music.mute => Some(audio::load(Path::new(f), p.music.offset, total as f64 / FPS as f64 + 1.0)?),
        _ => None,
    };
    spec.sound = song.is_some();

    let make = |n: u64| -> Shot { shot(&p, &tl, a, at(n), None, Compare::Off) };
    let most = (0..total).step_by((total as usize / 200).max(1)).map(|n| make(n).frames().len()).max().unwrap_or(2) as u32;
    let mut r = Renderer::new(gpu.clone(), size, most + if cfg!(target_os = "android") { 1 } else { 4 });
    r.set_lut(p.look.lut.as_deref())?;
    let mut small = Pool::new(gpu, (2560, 1280), match p.fx.star_trails { 0 => 1, // A block of a trail, all needed at once.
        _ if cfg!(target_os = "android") => 16, _ => 24 }, wgpu::TextureFormat::Rgba8UnormSrgb, p.fx.star_trails > 0);

    // The encoder keeps to its own thread, so drawing never waits for the disk.
    let (tx, rx) = sync_channel::<(Vec<u8>, Vec<i16>)>(3);
    let path = part.to_path_buf();
    let writer = std::thread::spawn(move || -> Result<f64> {
        let mut e = encode::open(&spec, &path)?;
        let (mut n, mut spent) = (0, 0.0);
        for (v, s) in rx {
            timed(&mut spent, || e.picture(&v, n))?;
            if !s.is_empty() {
                e.sound(&s)?;
            }
            if n + LEAD + 1 == total.max(LEAD + 1) {
                e.sound_ends()?;
            }
            n += 1;
        }
        // Cut short means cancelled or failed, and the file is thrown away anyway.
        if n == total {
            timed(&mut spent, || e.finish())?;
        }
        Ok(spent)
    });

    let target = r.target(spec.w, spec.h);
    use wgpu::{TextureFormat as F, TextureUsages as U};
    let (ty, tuv) = (gpu.texture(spec.w, spec.h, F::R8Unorm, U::RENDER_ATTACHMENT | U::COPY_SRC), gpu.texture(spec.w / 2, spec.h / 2, F::Rg8Unorm, U::RENDER_ATTACHMENT | U::COPY_SRC));
    let row = spec.w.next_multiple_of(256);
    let staging = |rows: u32| {
        gpu.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * rows) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false })
    };
    let mut free: Vec<_> = (0..3).map(|_| (staging(spec.h), staging(spec.h / 2))).collect();
    let mut busy = VecDeque::new();

    let uploads = Arc::new(Uploads::default());
    let mut photos: Ahead<usize, Upload> = Ahead(HashMap::new());
    let mut flows: Ahead<(usize, usize), Flow> = Ahead(HashMap::new());
    let mut waiting: VecDeque<(Shot, Vec<usize>)> = VecDeque::new();
    // How many waiting pictures need each photo.
    let mut wanted: HashMap<usize, u32> = HashMap::new();
    let mut planned = 0;
    // Each full photo is 70 MB in memory.
    let limit = rayon::current_num_threads().clamp(2, if cfg!(target_os = "android") { 4 } else { 20 });
    let get = |ids: &[usize]| -> Vec<(usize, Image)> {
        use rayon::prelude::*;
        ids.par_iter().filter_map(|&i| Some((i, preview_image(job.cache, i, (2560, 1280)).ok()?))).collect()
    };
    let drain = |b: &mut VecDeque<(Option<wgpu::SubmissionIndex>, (wgpu::Buffer, wgpu::Buffer), u64)>, free: &mut Vec<_>, w: &mut Waits| -> Result<bool> {
        let (i, (y, uv), n) = b.pop_front().unwrap();
        let v = timed(&mut w.gpu, || -> Result<Vec<u8>> {
            let mut v = gpu.map(&y, row, spec.w, spec.h, i.clone())?;
            v.extend(gpu.map(&uv, row, spec.w, spec.h / 2, i)?);
            Ok(v)
        })?;
        free.push((y, uv));
        // The first picture brings the sound of the lead too.
        let from = if n == 0 { 0 } else { n + LEAD };
        let s = (from..=n + LEAD).filter(|k| *k < total).flat_map(|k| sound_for(song.as_ref(), &p.music, k, total)).collect();
        Ok(timed(&mut w.encoder, || tx.send((v, s))).is_ok())
    };

    let mut stopped = false;
    let mut waits = Waits::default();
    for n in 0..total {
        if cancel.load(Ordering::Relaxed) {
            drop(tx);
            let _ = writer.join();
            bail!("cancelled");
        }
        while waiting.is_empty() || (planned < total && photos.0.len() < limit && waiting.len() < 120) {
            let s = make(planned);
            let ids = s.frames();
            for &i in &ids {
                let w = wanted.entry(i).or_default();
                *w += 1;
                if *w == 1 && !r.photos.has(i as u64) {
                    let (f, g, u) = (source(&p.set, job.cache, i, true), gpu.clone(), uploads.clone());
                    photos.start(i, move || full(&g, &u, &f, size));
                }
            }
            for (x, y) in s.flows() {
                if !r.has_flow((x, y)) {
                    let (c, t) = (job.cache.to_path_buf(), tl.clone());
                    flows.start((x, y), move || motion(&c, &t, x, y));
                }
            }
            waiting.push_back((s, ids));
            planned += 1;
        }
        let (s, ids) = waiting.pop_front().unwrap();
        r.photos.touch(ids.iter().map(|i| *i as u64));
        for &i in &ids {
            if let Some(w) = wanted.get_mut(&i) {
                *w -= 1;
                if *w == 0 {
                    wanted.remove(&i);
                }
            }
            if r.photos.has(i as u64) {
                continue;
            }
            let img = match timed(&mut waits.photos, || photos.take(i)) {
                Some(v) => v?,
                // Was in the store when planned, and has been replaced since.
                None => full(gpu, &uploads, &source(&p.set, job.cache, i, true), size)?,
            };
            let keep: Vec<u32> = ids.iter().filter_map(|i| r.photos.layer(*i as u64)).collect();
            timed(&mut waits.upload, || {
                r.photos.put_upload(gpu, i as u64, &img, &keep);
                drop(img);
            });
        }
        for k in s.flows() {
            if !r.has_flow(k) {
                let f = flows.take(k).unwrap_or_else(|| motion(job.cache, &tl, k.0, k.1))?;
                r.put_flow(k, &f);
            }
        }
        if let Some(t) = &s.trail {
            r.draw_trail(t, &mut small, &get);
        }
        if p.view.projection != Projection::Full {
            let f = overlay::facts(&p, a, tl.duration(), s.at);
            r.set_overlay(overlay::key(&p.fx, &f, spec.w, spec.h), || overlay::draw(&p.fx, &f, spec.w, spec.h));
        }
        r.draw(&s, &target);
        if free.is_empty() && !drain(&mut busy, &mut free, &mut waits)? {
            stopped = true;
            break;
        }
        let b = free.pop().unwrap();
        let mut e = gpu.device.create_command_encoder(&Default::default());
        r.split(&mut e, &target, &ty, &tuv);
        gpu.copy_out(&mut e, &ty, &b.0, row);
        gpu.copy_out(&mut e, &tuv, &b.1, row);
        busy.push_back((gpu.queue.submit([e.finish()]), b, n));
        progress(n + 1, total);
    }
    while !stopped && !busy.is_empty() {
        stopped = !drain(&mut busy, &mut free, &mut waits)?;
    }
    drop(tx);
    waits.encoding = writer.join().map_err(|_| anyhow::anyhow!("the encoder stopped unexpectedly"))??;
    if stopped {
        bail!("the encoder stopped early");
    }
    Ok((total, total as f64 / FPS as f64, begun.elapsed().as_secs_f64(), waits))
}

/// How many pictures the sound is ahead. A Mac takes no more pictures until it has the sound
/// that goes beside them, and some more.
const LEAD: u64 = if cfg!(target_os = "macos") { 2 * FPS as u64 } else { 0 };

/// The piece of the song that belongs to picture `n`, fading out over the last second. A song
/// that begins in its middle would click, so it takes 20 ms to be there.
fn sound_for(s: Option<&audio::Sound>, m: &Music, n: u64, total: u64) -> Vec<i16> {
    let Some(s) = s else { return vec![] };
    let per = (RATE / FPS) as u64;
    let end = total * per;
    (n * per..(n + 1) * per)
        .flat_map(|i| {
            let begins = if m.offset > 0.0 { i as f32 / (RATE as f32 * 0.02) } else { 1.0 };
            let k = ((end - i) as f32 / RATE as f32).min(1.0) * begins.min(1.0) * m.volume;
            let j = (i * 2) as usize;
            [0, 1].map(|c| (s.pcm.get(j + c).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * k * 32767.0) as i16)
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::catalog::scan;
    use crate::project::Pace;
    use crate::rot::Pose;
    use crate::synth::{frame, Scene};
    #[cfg(not(target_os = "android"))]
    use std::process::Command;

    #[test]
    fn flat_is_always_plain_and_vertical_keeps_the_chosen_lens() {
        let set = crate::catalog::SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files: vec![], interval_s: 10.0, is_360: true, fov: 0.0 };
        for from in [Projection::Wide, Projection::Planet, Projection::Full, Projection::Flat] {
            let mut p = Project::new(set.clone());
            p.view.projection = from;
            Preset::Flat.apply(&mut p);
            assert_eq!(p.view.projection, Projection::Flat);
        }
        let mut p = Project::new(set);
        p.view.projection = Projection::Wide;
        Preset::Vertical.apply(&mut p);
        assert_eq!(p.view.projection, Projection::Wide);
    }

    struct Fixture {
        dir: tempfile::TempDir,
        project: Project,
        analysis: Analysis,
        gpu: Arc<Gpu>,
    }
    fn fixture(n: usize) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..n {
            let s = Scene { pose: Pose::new(0.0, (i as f32 * 0.3).sin(), 0.0), ..Default::default() };
            let f = frame(&s, 1280, 640);
            let p = dir.path().join(format!("IMG_20260101_200000_00_{:03}.jpg", i + 1));
            std::fs::write(&p, jpeg::encode(&f.px, f.w, f.h, 92).unwrap()).unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + i as u64 * 5);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        let set = scan(&[dir.path().to_path_buf()]).remove(0);
        let analysis = ingest::run(&set, &dir.path().join("cache"), &AtomicBool::new(false), &mut |_| {}).unwrap();
        Fixture { dir, project: Project::new(set), analysis, gpu: Gpu::new().unwrap() }
    }
    impl Fixture {
        fn go(&self, preset: Preset, cancel: &AtomicBool, f: &mut dyn FnMut(u64, u64)) -> Result<Report> {
            let cache = self.dir.path().join("cache");
            let out = self.dir.path().join("out/video.mp4");
            run(&self.gpu, &Job { project: &self.project, analysis: &self.analysis, cache: &cache, preset, size: None, out: &out, ai: false }, cancel, f)
        }
        fn files(&self) -> Vec<std::ffi::OsString> {
            std::fs::read_dir(self.dir.path().join("out")).map_or(vec![], |d| d.map(|f| f.unwrap().file_name()).collect())
        }
    }
    #[cfg(target_os = "android")]
    fn probe(p: &Path, _: &str) -> String {
        crate::ndk::probe(p)
    }
    #[cfg(not(target_os = "android"))]
    fn probe(p: &Path, what: &str) -> String {
        let o = Command::new("ffprobe").args(["-v", "error", "-count_frames", "-show_entries", what, "-of", "default=nw=1"]).arg(p).output().expect("ffprobe is needed for this test");
        assert!(o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    }

    /// Picture `n` of a video, read by something other than what wrote it where there is such.
    pub(crate) fn seen(p: &Path, n: u64) -> Vec<u8> {
        #[cfg(target_os = "android")]
        return crate::ndk::Reader::open(p, None).unwrap().next(&|k, _| k == n).unwrap().unwrap().rgba.chunks(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
        #[cfg(not(target_os = "android"))]
        Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(p).args(["-vf", &format!("select=eq(n\\,{n})"), "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap().stdout
    }

    /// Five seconds of a plain tone.
    fn tone(p: &Path) {
        let pcm: Vec<u8> = (0..44_100 * 5).flat_map(|i| (((i as f32 * 440.0 / 44_100.0 * std::f32::consts::TAU).sin() * 9000.0) as i16).to_le_bytes()).collect();
        let mut b = b"RIFF".to_vec();
        b.extend((36 + pcm.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        for v in [16u32, 1 | 1 << 16, 44_100, 88_200, 2 | 16 << 16] {
            b.extend(v.to_le_bytes());
        }
        b.extend(b"data");
        b.extend((pcm.len() as u32).to_le_bytes());
        b.extend(pcm);
        std::fs::write(p, b).unwrap();
    }

    /// A folder of plain photos from a camera that wobbles and is knocked halfway.
    fn plain_fixture(n: usize) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let span = crate::rot::Span::window(65.0, 1280, 720);
        for i in 0..n {
            let k = if i * 2 >= n { 1.0 } else { 0.0 };
            let pose = Pose::new(0.3 * (i as f32).cos() + k, (i as f32 * 1.3).sin() * 0.6 + 3.0 * k, 0.5 * k);
            let f = crate::synth::frame_through(&Scene { pose, ..Default::default() }, span, 1280, 720);
            let p = dir.path().join(format!("night_{i:04}.jpg"));
            std::fs::write(&p, jpeg::encode(&f.px, f.w, f.h, 95).unwrap()).unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + i as u64 * 5);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        let set = scan(&[dir.path().to_path_buf()]).remove(0);
        let analysis = ingest::run(&set, &dir.path().join("cache"), &AtomicBool::new(false), &mut |_| {}).unwrap();
        Fixture { dir, project: Project::new(set), analysis, gpu: Gpu::new().unwrap() }
    }

    #[test]
    fn the_lens_is_found_from_a_knocked_camera() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..10 {
            let k = if i >= 5 { 1.0 } else { 0.0 };
            let pose = Pose::new(3.0 * k, 9.0 * k, 0.2 * i as f32);
            let f = crate::synth::frame_through(&Scene { pose, ..Default::default() }, crate::rot::Span::window(92.0, 1280, 720), 1280, 720);
            let p = dir.path().join(format!("a{i:03}.jpg"));
            std::fs::write(&p, jpeg::encode(&f.px, f.w, f.h, 95).unwrap()).unwrap();
            // Evenly apart however long this takes, or they would be two series.
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + i as u64 * 5);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        let set = scan(&[dir.path().to_path_buf()]).remove(0);
        assert_eq!(set.files.len(), 10);
        let a = ingest::run(&set, &dir.path().join("cache"), &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert!((a.fov - 92.0).abs() < 2.5, "{}", a.fov);
        assert!(a.matches.iter().all(|m| m.unwrap().conf > 0.8), "{:?}", a.matches);
        // The view still shows the whole photo.
        let mut h = crate::project::History::new(Project::new(set));
        h.set_width(a.fov);
        assert!((h.now.view.fov - a.fov).abs() < 0.01 && h.now.set.fov == a.fov);
    }

    fn apart(a: &jpeg::Rgb, b: &jpeg::Rgb) -> f32 {
        a.px.iter().zip(&b.px).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / a.px.len() as f32
    }

    #[test]
    fn plain_photos_come_out_as_taken() {
        let mut f = plain_fixture(4);
        (f.project.align.on, f.project.light.preset) = (false, crate::analyze::LightPreset::Off);
        assert!((f.project.view.aspect - 16.0 / 9.0).abs() < 1e-3);
        let got = still(&f.gpu, &f.project, &f.analysis, &f.dir.path().join("cache"), 1.0, (1280, 720)).unwrap();
        let photo = jpeg::decode(&std::fs::read(&f.project.set.files[1].path).unwrap()).unwrap();
        assert!(apart(&got, &photo) < 2.0, "{}", apart(&got, &photo));
    }

    #[test]
    fn plain_photos_stay_steady_without_showing_their_edges() {
        let mut f = plain_fixture(12);
        f.project.light.preset = crate::analyze::LightPreset::Off;
        let cache = f.dir.path().join("cache");
        let shots = |p: &Project| [1.0, 4.0, 9.0].map(|i| still(&f.gpu, p, &f.analysis, &cache, i, (1280, 720)).unwrap());
        let [a, b, c] = shots(&f.project);
        // The world is the same in all of them, right up to every side.
        assert!(apart(&a, &b) < 3.0 && apart(&a, &c) < 3.0, "{} {}", apart(&a, &b), apart(&a, &c));
        let side = |p: &jpeg::Rgb| jpeg::Rgb { w: 12, h: 720, px: (0..720).flat_map(|y| p.px[y * 1280 * 3..][..36].to_vec()).collect() };
        assert!(apart(&side(&a), &side(&c)) < 4.0, "{}", apart(&side(&a), &side(&c)));
        // Looking past the side stops at it.
        let mut far = f.project.clone();
        (far.view.yaw, far.view.fov) = (170.0, 30.0);
        let [a, _, c] = shots(&far);
        assert!(apart(&a, &c) < 3.0, "{}", apart(&a, &c));
        let mut loose = f.project.clone();
        loose.align.on = false;
        let [a, _, c] = shots(&loose);
        assert!(apart(&a, &c) > 6.0, "{}", apart(&a, &c));
    }

    #[test]
    fn vertical_file_is_h264_1080x1920_30fps() {
        let mut f = fixture(12);
        f.project.pace = Pace::Length(2.0);
        let r = f.go(Preset::Vertical, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        let s = probe(&r.path, "stream=codec_name,width,height,avg_frame_rate,nb_read_frames,color_space,color_range");
        for k in ["codec_name=h264", "width=1080", "height=1920", "avg_frame_rate=30/1", "nb_read_frames=60", "color_space=bt709"] {
            assert!(s.contains(k), "{k} missing in\n{s}");
        }
        assert_eq!((r.frames, f.files().len()), (60, 1));
    }

    #[test]
    fn full_360_is_marked_and_stays_upright() {
        let f = fixture(6);
        let r = f.go(Preset::Full360, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        let s = probe(&r.path, "stream=codec_name,width,height:stream_side_data");
        assert!(s.contains("codec_name=hevc") && s.contains("width=1280") && s.contains("projection=equirectangular"), "{s}");
        let b = std::fs::read(&r.path).unwrap();
        assert!(b.windows(26).any(|w| w == b"<GSpherical:Spherical>true"));
        // The first video frame looks like the steady scene.
        let raw = seen(&r.path, 0);
        let want = frame(&Scene::default(), 1280, 640);
        let mean = raw.iter().zip(&want.px).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / raw.len() as f32;
        assert!(raw.len() == want.px.len() && mean < 4.0, "mean difference {mean}");
    }

    #[test]
    fn exports_with_an_ai_gap() {
        let mut f = fixture(12);
        f.project.pace = Pace::Length(2.0);
        f.project.decisions.insert(4, false);
        f.project.gaps.insert(4, crate::project::GapChoice::Ai);
        // A made picture that is plainly not a mix of its photos.
        let cache = f.dir.path().join("cache");
        let i = crate::ai::made_id(3, 5, 0.5);
        let red: Vec<u8> = (0..1280 * 640).flat_map(|_| [230u8, 20, 20]).collect();
        std::fs::create_dir_all(cache.join("ai")).unwrap();
        for full in [true, false] {
            std::fs::write(crate::ai::file(&cache, i, full), jpeg::encode(&red, 1280, 640, 95).unwrap()).unwrap();
        }
        let r = f.go(Preset::Full360, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!(r.frames, 60);
        // The fifth of twelve steps shows it.
        let raw = seen(&r.path, 20);
        let n = (raw.len() / 3).max(1) as u64;
        let (red, green) = raw.chunks(3).fold((0u64, 0u64), |(r, g), p| (r + p[0] as u64, g + p[1] as u64));
        let (red, green) = (red / n, green / n);
        assert!(red > 180 && green < 70, "red {red} green {green}");
    }

    #[test]
    fn song_is_added() {
        let mut f = fixture(12);
        // Longer than the sound's lead on a Mac.
        f.project.pace = Pace::Length(5.0);
        let wav = f.dir.path().join("s.wav");
        tone(&wav);
        f.project.music.path = Some(wav.to_string_lossy().into());
        let r = f.go(Preset::Planet, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        let s = probe(&r.path, "stream=codec_name,duration");
        assert!(s.contains("codec_name=aac") && s.contains("codec_name=h264"), "{s}");
        assert!(s.lines().filter_map(|l| l.strip_prefix("duration=")?.parse::<f64>().ok()).all(|d| (d - 5.0).abs() < 0.1), "{s}");
    }

    /// Seven seconds of next to nothing, with a click at 1.5 s.
    fn click(p: &Path) {
        let at = |i: usize| i as f32 / RATE as f32 - 1.5;
        let pcm: Vec<u8> = (0..RATE as usize * 7).flat_map(|i| if (0.0..0.005).contains(&at(i)) { ((at(i) * 2000.0 * std::f32::consts::TAU).sin() * 20_000.0) as i16 } else { 0 }.to_le_bytes()).collect();
        let mut b = b"RIFF".to_vec();
        b.extend((36 + pcm.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        for v in [16u32, 1 | 1 << 16, RATE, RATE * 2, 2 | 16 << 16] {
            b.extend(v.to_le_bytes());
        }
        b.extend(b"data");
        b.extend((pcm.len() as u32).to_le_bytes());
        b.extend(pcm);
        std::fs::write(p, b).unwrap();
    }

    /// How much of the sound's beginning a video tells players to pass over, in seconds. Every
    /// encoder needs a moment to get going, and says so there.
    fn passed_over(p: &Path) -> f64 {
        fn inside<'a>(b: &'a [u8], kind: &[u8; 4]) -> Vec<&'a [u8]> {
            let (mut v, mut p) = (vec![], 0);
            while p + 16 <= b.len() {
                let n = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
                let (head, size) = match n(p) { 1 => (16, n(p + 8) << 32 | n(p + 12)), 0 => (8, b.len() - p), s => (8, s) };
                if &b[p + 4..p + 8] == kind {
                    v.push(&b[p + head..(p + size).min(b.len())]);
                }
                p += size.max(8);
            }
            v
        }
        let four = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
        // Newer boxes have longer times in front of it.
        let scale = |b: &[u8]| four(b, if b[0] == 1 { 20 } else { 12 }) as f64;
        let file = std::fs::read(p).unwrap();
        let moov = inside(&file, b"moov")[0];
        let all = scale(inside(moov, b"mvhd")[0]);
        for t in inside(moov, b"trak") {
            let mdia = inside(t, b"mdia")[0];
            if &inside(mdia, b"hdlr")[0][8..12] != b"soun" {
                continue;
            }
            let own = scale(inside(mdia, b"mdhd")[0]);
            let Some(l) = inside(t, b"edts").first().and_then(|e| inside(e, b"elst").first().copied()) else { return 0.0 };
            let mut sum = 0.0;
            for k in 0..four(l, 4) as usize {
                let (long, from) = if l[0] == 1 {
                    let e = &l[8 + k * 20..];
                    ((four(e, 0) as f64) * 4294967296.0 + four(e, 4) as f64, ((four(e, 8) as u64) << 32 | four(e, 12) as u64) as i64)
                } else {
                    (four(l, 8 + k * 12) as f64, four(l, 12 + k * 12) as i32 as i64)
                };
                // An edit without sound is a pause before it.
                if from >= 0 {
                    return sum + from as f64 / own;
                }
                sum -= long / all;
            }
        }
        0.0
    }

    /// The first loud moment, in seconds.
    fn loud_at(mono: &[f32]) -> f64 {
        let top = mono.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(top > 0.05, "nothing is heard");
        mono.iter().position(|v| v.abs() > top * 0.3).unwrap() as f64 / RATE as f64
    }

    #[test]
    fn the_song_is_in_step_with_the_picture() {
        let mut f = fixture(4);
        f.project.pace = Pace::Length(5.0);
        let wav = f.dir.path().join("click.wav");
        click(&wav);
        (f.project.music.path, f.project.music.offset) = (Some(wav.to_string_lossy().into()), 0.5);
        let r = f.go(Preset::Planet, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        // With our own reader, which passes over nothing by itself, so a phone can be checked as well.
        let own = loud_at(&audio::load(&r.path, 0.0, 60.0).unwrap().pcm.as_chunks::<2>().0.iter().map(|c| c[0]).collect::<Vec<_>>()) - passed_over(&r.path);
        assert!((own - 1.0).abs() < 0.01, "the click at 1.000 s is heard at {own:.3} s");
        #[cfg(not(target_os = "android"))]
        {
            let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&r.path).args(["-vn", "-f", "f32le", "-ar", "48000", "-ac", "1", "-"]).output().unwrap();
            let at = loud_at(&o.stdout.as_chunks::<4>().0.iter().map(|v| f32::from_le_bytes(*v)).collect::<Vec<_>>());
            assert!((at - 1.0).abs() < 0.01, "the click at 1.000 s is heard at {at:.3} s, or {own:.3} s with our reader");
        }
    }

    #[test]
    fn a_song_begun_in_its_middle_eases_in() {
        let loud = audio::Sound { pcm: vec![0.5; RATE as usize * 2 * 20] };
        let first = |offset: f32, volume: f32| sound_for(Some(&loud), &Music { offset, volume, ..Default::default() }, 0, 90);
        assert!(first(0.0, 1.0)[0] > 16_000, "its own beginning stays as it is");
        assert!(first(0.0, 0.5).iter().zip(first(0.0, 1.0)).all(|(a, b)| (a * 2 - b).abs() < 3), "half as loud");
        let v = first(5.0, 1.0);
        assert!(v[..2] == [0, 0] && (7_500..8_900).contains(&v[960]) && v[v.len() - 1] > 16_000, "{} {} {}", v[0], v[960], v[v.len() - 1]);
    }

    #[test]
    fn cancel_leaves_no_file() {
        let f = fixture(12);
        let stop = AtomicBool::new(false);
        let e = f.go(Preset::Vertical, &stop, &mut |n, _| stop.store(n > 3, Ordering::Relaxed)).unwrap_err();
        assert_eq!(e.to_string(), "cancelled");
        assert!(f.files().is_empty(), "{:?}", f.files());
    }

    #[test]
    fn problems_are_reported_and_leave_no_file() {
        let mut f = fixture(12);
        let gone = f.project.set.files[7].path.clone();
        std::fs::remove_file(&gone).unwrap();
        let e = f.go(Preset::Vertical, &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert!(e.to_string().contains("is gone"), "{e:#}");
        assert!(f.files().is_empty(), "{:?}", f.files());
        (0..12).for_each(|i| { f.project.decisions.insert(i, false); });
        assert!(f.go(Preset::Vertical, &AtomicBool::new(false), &mut |_, _| {}).unwrap_err().to_string().contains("No photos left"));
        // A path that cannot be written.
        let bad = f.dir.path().join("cache/analysis.json/x.mp4");
        f.project.decisions.clear();
        let r = run(&f.gpu, &Job { project: &f.project, analysis: &f.analysis, cache: &f.dir.path().join("cache"), preset: Preset::Vertical, size: None, out: &bad, ai: false }, &AtomicBool::new(false), &mut |_, _| {});
        assert!(r.is_err());
    }
}
