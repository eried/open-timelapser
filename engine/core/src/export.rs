//! Renders a project to a video file.

use crate::audio::{self, RATE};
use crate::catalog::SetInfo;
use crate::encode::{self, Codec, Making, Opener, Spec};
use crate::flow::{self, Flow};
use crate::ingest::{self, Analysis};
use crate::jpeg;
use crate::project::{Music, Project, Projection};
use crate::render::shot::Aim;
use crate::render::{shot, Compare, Gpu, Image, Pool, Renderer, Shot, Upload, Uploads};
use crate::timeline::Timeline;
use crate::{mp4tags, overlay};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Pictures a second, unless more are asked for.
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
    /// Smaller than asked for, when nothing here can save it larger.
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub frames: u64,
    pub seconds: f64,
    pub took: f64,
    pub bytes: u64,
    /// Numbers, from 1, of photos that could not be read whole and are shown from their preview.
    pub poor: Vec<u32>,
    /// The photos were made smaller, as the graphics card has too little memory for them whole.
    pub soft: bool,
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
    rgba_held(b, size, 0)
}

/// `held` as in [`jpeg::decode_held`].
pub fn rgba_held(b: &[u8], size: (u32, u32), held: u32) -> Result<Image> {
    let p = jpeg::decode_held(b, held)?;
    let p = if (p.w as u32, p.h as u32) == size {
        p
    } else if (p.w as u32) < size.0 || (p.h as u32) < size.1 {
        p.enlarge(size.0 as usize, size.1 as usize)
    } else { p.resize(size.0 as usize, size.1 as usize) };
    let mut px = vec![255u8; p.w * p.h * 4];
    px.chunks_exact_mut(4).zip(p.px.chunks_exact(3)).for_each(|(o, i)| o[..3].copy_from_slice(i));
    Ok(Image { w: size.0, h: size.1, px })
}

/// The whole photo `i`. A damaged one is shown from its preview, and why comes along.
fn whole(set: &SetInfo, cache: &Path, i: usize, size: (u32, u32)) -> Result<(Image, Option<anyhow::Error>)> {
    let f = source(set, cache, i, true);
    let read = || rgba_held(&std::fs::read(&f)?, size, set.held(i));
    // A damaged photo may also crash what reads it.
    let e = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)) {
        Ok(Ok(p)) => return Ok((p, None)),
        Ok(Err(e)) => e,
        Err(_) => anyhow!("the photo is damaged"),
    };
    let made = crate::ai::made_of(i);
    let name = made.map_or_else(|| format!("Photo {}", i + 1), |(a, b, _)| format!("The AI picture between photos {} and {}", a + 1, b + 1));
    // With the whole drive gone, all that follow would only be previews too.
    if made.is_none() && !f.exists() {
        return Err(e.context(format!("{name} is gone. ({})", f.display())));
    }
    let e = e.context(format!("{name} could not be read. ({})", f.display()));
    match preview_image(cache, i, size) {
        Ok(p) => Ok((p, Some(e))),
        Err(_) => Err(e),
    }
}

/// The same, ready to hand to the GPU.
fn full(g: &Gpu, up: &Arc<Uploads>, set: &SetInfo, cache: &Path, i: usize, size: (u32, u32)) -> Result<(Upload, Option<anyhow::Error>)> {
    let (p, why) = whole(set, cache, i, size)?;
    let mut watch = Watch::new(g);
    let u = up.fill(g, &p);
    watch.look()?;
    Ok((u?, why))
}

pub fn preview_image(cache: &Path, i: usize, size: (u32, u32)) -> Result<Image> {
    let f = if crate::ai::is_made(i) { crate::ai::file(cache, i, false) } else { ingest::preview_path(cache, i) };
    rgba(&std::fs::read(f)?, size)
}

/// The file for a photo or a made picture: full size, or the preview in the cache.
pub fn source(set: &SetInfo, cache: &Path, i: usize, full: bool) -> std::path::PathBuf {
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
    Ok(flow::estimate_in(tl.span, &a?, &b?))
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
    let mut watch = Watch::new(gpu);
    let mut r = Renderer::new(gpu.clone(), store, ids.len() as u32 + 2);
    r.set_lut(p.look.lut.as_deref())?;
    r.set_overlay(0, || (1, 1, vec![0; 4]));
    for &i in &ids {
        r.photos.put(gpu, i as u64, &preview_image(cache, i, store)?.px, &[]);
    }
    let pic = drawn(&mut r, &s, &tl, cache, size);
    // What the card refused says more than that the picture did not come.
    watch.look()?;
    pic
}

/// Draws a shot whose photos are in the store, and reads it back.
fn drawn(r: &mut Renderer, s: &Shot, tl: &Timeline, cache: &Path, size: (u32, u32)) -> Result<jpeg::Rgb> {
    for k in s.flows() {
        r.put_flow(k, &motion(cache, tl, k.0, k.1)?);
    }
    let t = r.target(size.0, size.1);
    ensure!(r.draw(s, &t), "A photo of this picture is missing.");
    r.read_rgb(&t).map_err(|e| stopped(&r.gpu, e))
}

/// Why the graphics card did not give a picture back.
fn stopped(gpu: &Gpu, e: anyhow::Error) -> anyhow::Error {
    gpu.trouble().map_or_else(|| e.context("The graphics card stopped. Start the app again to go on."), |t| anyhow!(t))
}

/// The finished picture at second `t`, from the whole photos, as it is in a video, and the numbers of
/// those that were damaged. `aim` looks elsewhere than planned. The whole 360 has the size of the
/// photos, whatever `size` says.
#[allow(clippy::too_many_arguments)]
pub fn picture(gpu: &Arc<Gpu>, p: &Project, a: &Analysis, cache: &Path, ai: bool, t: f64, aim: Aim, size: (u32, u32)) -> Result<(jpeg::Rgb, Vec<u32>)> {
    let widest = gpu.device.limits().max_texture_dimension_2d;
    let photo = photo_size(p)?;
    let (w, h) = within(if p.view.projection == Projection::Full { photo } else { (size.0.max(16), size.1.max(16)) }, widest);
    let mut p = p.clone();
    p.view.aspect = w as f32 / h as f32;
    let tl = Timeline::build_with(&p, a, &crate::ai::ready_in(cache), ai)?;
    let s = shot(&p, &tl, a, t, aim, Compare::Off);
    let ids = s.frames();
    for (store, room) in stores(photo, ids.len() as u32, 0, widest) {
        let one = || -> Result<(jpeg::Rgb, Vec<u32>)> {
            let (mut watch, mut poor) = (Watch::new(gpu), vec![]);
            let mut r = Renderer::new(gpu.clone(), store, room);
            r.set_lut(p.look.lut.as_deref())?;
            // A few at a time, as each takes a lot of memory until it is on the card.
            for few in ids.chunks(4) {
                use rayon::prelude::*;
                let load = |&i: &usize| Ok((i, whole(&p.set, cache, i, store)?));
                for (i, (img, why)) in few.par_iter().map(load).collect::<Result<Vec<_>>>()? {
                    r.photos.put(gpu, i as u64, &img.px, &[]);
                    poor.extend((why.is_some() && !crate::ai::is_made(i)).then_some(i as u32 + 1));
                }
            }
            watch.look()?;
            if let Some(t) = &s.trail {
                let mut small = trail_store(gpu);
                r.draw_trail(t, &mut small, &|ids: &[usize]| previews(cache, ids));
            }
            text_on(&mut r, &p, a, tl.duration(), s.at, (w, h));
            let pic = drawn(&mut r, &s, &tl, cache, (w, h));
            watch.look()?;
            Ok((pic?, poor))
        };
        match one() {
            Err(e) if e.is::<NoRoom>() => {}
            r => return r,
        }
    }
    Err(no_room(&p, "picture"))
}

/// Small photos, for star trails.
fn previews(cache: &Path, ids: &[usize]) -> Vec<(usize, Image)> {
    use rayon::prelude::*;
    ids.par_iter().filter_map(|&i| Some((i, preview_image(cache, i, (2560, 1280)).ok()?))).collect()
}

/// Room for a block of a trail, all needed at once.
fn trail_store(gpu: &Gpu) -> Pool {
    Pool::new(gpu, (2560, 1280), if cfg!(target_os = "android") { 16 } else { 24 }, wgpu::TextureFormat::Rgba8UnormSrgb, true)
}

/// The clock and the other texts. The whole 360 goes without.
fn text_on(r: &mut Renderer, p: &Project, a: &Analysis, long: f64, at: f32, (w, h): (u32, u32)) {
    if p.view.projection != Projection::Full {
        let f = overlay::facts(p, a, long, at);
        r.set_overlay(overlay::key(&p.fx, &f, w, h), || overlay::draw(&p.fx, &f, w, h));
    }
}

/// The size of the photos.
fn photo_size(p: &Project) -> Result<(u32, u32)> {
    let f = p.set.files.iter().find(|f| f.width > 0).context("The set has no readable photos.")?;
    Ok((f.width, f.height))
}

/// Work started before it is needed.
struct Ahead<K, V>(HashMap<K, Receiver<Result<V>>>);
impl<K: std::hash::Hash + Eq + Copy, V: Send + 'static> Ahead<K, V> {
    fn start(&mut self, k: K, f: impl FnOnce() -> Result<V> + Send + 'static) {
        self.0.entry(k).or_insert_with(|| {
            let (tx, rx) = channel();
            rayon::spawn(move || {
                // Left alone, a crash in there would take the whole app with it.
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
                let _ = tx.send(r.unwrap_or_else(|_| Err(anyhow!("A photo could not be made ready."))));
            });
            rx
        });
    }
    /// Waits for it, but not past a cancel.
    fn take(&mut self, k: K, cancel: &AtomicBool) -> Option<Result<V>> {
        let r = self.0.remove(&k)?;
        loop {
            match r.recv_timeout(Duration::from_millis(20)) {
                Ok(v) => return Some(v),
                Err(RecvTimeoutError::Timeout) if !cancel.load(Ordering::Relaxed) => {}
                Err(RecvTimeoutError::Timeout) => return Some(Err(anyhow!("cancelled"))),
                Err(RecvTimeoutError::Disconnected) => return Some(Err(anyhow!("A photo could not be made ready."))),
            }
        }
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
    /// Pictures a second.
    pub fps: u32,
    /// Where a video of this size goes.
    pub out: &'a dyn Fn(u32, u32) -> PathBuf,
    /// The in-betweener is there, so gaps left on automatic are AI gaps, as in the preview.
    pub ai: bool,
    /// What makes the file. Tests put something else in its place.
    pub open: Opener,
    /// Where halves are written down, for [`sweep`].
    pub notes: Option<&'a Path>,
    /// Lets go of what else is on the graphics card. Called when its memory is short.
    pub make_room: &'a dyn Fn(),
}

/// Half a video. Goes when it was not finished, however that came about.
struct Half {
    path: PathBuf,
    /// Held while the video is made, so nobody else takes it for a left one.
    note: Option<(PathBuf, std::fs::File)>,
}
impl Half {
    fn new(path: PathBuf, notes: Option<&Path>) -> Half {
        let note = || -> Option<_> {
            let dir = notes?;
            std::fs::create_dir_all(dir).ok()?;
            let at = dir.join(format!("{}-{}", std::process::id(), path.file_name()?.to_string_lossy()));
            std::fs::write(&at, path.to_string_lossy().as_bytes()).ok()?;
            let f = std::fs::File::open(&at).ok()?;
            f.try_lock().ok()?;
            Some((at, f))
        };
        Half { note: note(), path }
    }
}
impl Drop for Half {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        // One that an encoder will not let go of waits for the next start.
        if let Some((at, f)) = self.note.take().filter(|_| !self.path.exists()) {
            drop(f);
            let _ = std::fs::remove_file(at);
        }
    }
}

/// Takes away the halves of videos that a crash or a power cut left, but not those another window
/// is making. On a drive that is not there they wait for the next time.
pub fn sweep(notes: &Path) {
    for e in std::fs::read_dir(notes).into_iter().flatten().flatten() {
        let at = e.path();
        let Some(f) = std::fs::File::open(&at).ok().filter(|f| f.try_lock().is_ok()) else { continue };
        let half = PathBuf::from(std::io::read_to_string(&f).unwrap_or_default());
        drop(f);
        if !half.to_string_lossy().ends_with(".part.mp4") || half.parent().is_some_and(Path::exists) && (!half.exists() || std::fs::remove_file(&half).is_ok()) {
            let _ = std::fs::remove_file(at);
        }
    }
}

pub fn run(gpu: &Arc<Gpu>, job: &Job, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<Report> {
    let begun = Instant::now();
    let want = asked(job.project, job.preset, job.size, job.fps)?;
    let at = (job.out)(want.w, want.h);
    std::fs::create_dir_all(at.parent().context("no folder")?).with_context(|| format!("The folder for {} could not be created.", at.display()))?;
    // No two halves share a name: an encoder that hung may take its own away long after.
    static HALVES: AtomicU32 = AtomicU32::new(1);
    let half = Half::new(at.with_extension(format!("{}.part.mp4", HALVES.fetch_add(1, Ordering::Relaxed))), job.notes);
    let mut less = 0;
    let (spec, frames, poor, soft, waits) = loop {
        match write(gpu, job, &half.path, less, cancel, progress) {
            Err(e) if e.is::<NoRoom>() => {
                if less == 0 {
                    (job.make_room)();
                }
                less += 1;
                // The old store goes before a smaller one comes.
                let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
            }
            r => break r?,
        }
    };
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    let out = (job.out)(spec.w, spec.h);
    std::fs::rename(&half.path, &out).context("The finished video could not be renamed.")?;
    let bytes = std::fs::metadata(&out).map_or(0, |m| m.len());
    Ok(Report { path: out, w: spec.w, h: spec.h, fps: spec.fps, frames, seconds: frames as f64 / spec.fps as f64, took: begun.elapsed().as_secs_f64(), bytes, poor, soft, waits })
}

/// Says early what would otherwise only stop a video after minutes of work: a folder nothing can be
/// saved in, a song or a colour file that is gone.
pub fn ready(folder: &Path, p: &Project) -> Result<()> {
    let at = folder.join(format!("Open Timelapser {}.part.mp4", std::process::id()));
    std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&at, [])).with_context(|| format!("The video can't be saved in {}.", folder.display()))?;
    let _ = std::fs::remove_file(&at);
    if let Some(f) = p.music.path.as_ref().filter(|_| !p.music.mute) {
        std::fs::File::open(f).with_context(|| format!("The song {f} could not be opened."))?;
    }
    if let Some(f) = &p.look.lut {
        std::fs::File::open(f).with_context(|| format!("The colour file {f} could not be read."))?;
    }
    Ok(())
}

/// The video as asked for. What is made can be smaller, see [`encode::tries`].
pub fn asked(p: &Project, preset: Preset, size: Option<(u32, u32)>, fps: u32) -> Result<Spec> {
    let mut spec = preset.spec(photo_size(p)?);
    if let Some((w, h)) = size {
        let (w, h) = (w.clamp(64, 8192) & !1, h.clamp(64, 8192) & !1);
        // H.264 stops at about 4K wide; past that, or above 1440p, HEVC keeps quality per bit.
        let big = w.max(h) > 2560;
        let px = (w * h) as f64 / (1080.0 * 1920.0);
        spec = Spec { w, h, codec: if big { Codec::Hevc } else { Codec::H264 }, bitrate: ((24_000_000.0 * px.powf(0.8)) as u32).clamp(6_000_000, 160_000_000), ..spec };
    }
    if fps > FPS {
        // Twice the pictures, but each differs less from the one before.
        spec.bitrate = spec.bitrate / 2 * 3;
    }
    Ok(Spec { fps, ..spec })
}

/// About how large the file will be.
pub fn bytes(p: &Project, seconds: f64, preset: Preset, size: Option<(u32, u32)>, fps: u32) -> Result<u64> {
    let sound = if p.music.path.is_some() && !p.music.mute { 192_000 } else { 0 };
    Ok(((asked(p, preset, size, fps)?.bitrate + sound) as f64 / 8.0 * seconds) as u64)
}

/// The graphics card has no room for what is needed at once.
#[derive(Debug)]
pub struct NoRoom;
impl std::fmt::Display for NoRoom {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("The graphics card has too little memory for this.")
    }
}
impl std::error::Error for NoRoom {}

/// The last word, when smaller stores were tried too.
fn no_room(p: &Project, what: &str) -> anyhow::Error {
    let hint = if p.fx.denoise > 0 || p.fx.remove_passing { "Less noise reduction helps." } else { "Closing other apps may help." };
    anyhow!("The graphics card has too little memory for this {what}. {hint}")
}

/// Notes what the graphics card refuses on this thread. The preview may share the card, and has its
/// own troubles.
pub struct Watch<'a> {
    gpu: &'a Gpu,
    on: Vec<wgpu::ErrorScopeGuard>,
}
impl<'a> Watch<'a> {
    pub fn new(gpu: &'a Gpu) -> Watch<'a> {
        let mut w = Watch { gpu, on: vec![] };
        w.begin();
        w
    }
    fn begin(&mut self) {
        use wgpu::ErrorFilter as F;
        self.on = [F::Internal, F::Validation, F::OutOfMemory].map(|f| self.gpu.device.push_error_scope(f)).into();
    }
    fn end(&mut self) -> Vec<wgpu::Error> {
        // The last one begun ends first.
        std::iter::from_fn(|| self.on.pop()).filter_map(|s| pollster::block_on(s.pop())).collect()
    }
    /// Fails when something was refused since the last look.
    pub fn look(&mut self) -> Result<()> {
        let seen = self.end();
        self.begin();
        refused(&seen)
    }
}
impl Drop for Watch<'_> {
    fn drop(&mut self) {
        self.end();
    }
}

/// Too little memory comes first, as what fails after it only follows from it.
fn refused(seen: &[wgpu::Error]) -> Result<()> {
    if seen.iter().any(|e| matches!(e, wgpu::Error::OutOfMemory { .. })) {
        return Err(NoRoom.into());
    }
    match seen.first() {
        None => Ok(()),
        Some(e) => bail!("The graphics card could not do this. ({})", e.to_string().lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")),
    }
}

/// The same shape, no side longer than `widest`.
fn within((w, h): (u32, u32), widest: u32) -> (u32, u32) {
    let long = w.max(h).max(1);
    if long <= widest {
        return (w, h);
    }
    let side = |v: u32| ((v as u64 * widest as u64 / long as u64) as u32).max(1);
    (side(w), side(h))
}

/// How large and how many photos the graphics card is to hold, best first. `most` are in one
/// picture, `spare` more let it get the next ones ready.
fn stores(photo: (u32, u32), most: u32, spare: u32, widest: u32) -> Vec<((u32, u32), u32)> {
    let whole = within(photo, widest);
    let few = most + spare.min(1);
    let mut v = vec![(whole, most + spare), (whole, few), (within(whole, whole.0.max(whole.1) / 2), few), (within(whole, whole.0.max(whole.1) / 4), few)];
    v.dedup();
    v
}

/// How many photos are made ready at once. Each takes 8 bytes a point meanwhile.
fn ahead(threads: usize, (w, h): (u32, u32)) -> usize {
    let (most, room) = if cfg!(target_os = "android") { (4, 600_000_000) } else { (20, 3_000_000_000) };
    threads.min(most).min((room / (8 * w as u64 * h as u64).max(1)) as usize).max(2)
}

/// More damaged photos than this one after the other, and it is the drive rather than the photos.
const FEW: usize = 5;

/// What was made, how many pictures, the photos shown from their previews, whether all of them were
/// made smaller, and what took the time.
type Made = (Spec, u64, Vec<u32>, bool, Waits);

/// `less`: how many stores were too large for the graphics card.
fn write(gpu: &Arc<Gpu>, job: &Job, part: &Path, less: usize, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<Made> {
    let mut p = job.project.clone();
    job.preset.apply(&mut p);
    let (a, cache) = (job.analysis, job.cache);
    let mut want = asked(&p, job.preset, job.size, job.fps)?;
    // The view of plain photos is kept inside them, for the shape that is really made.
    let plan = |w: u32, h: u32| {
        let mut p = p.clone();
        p.view.aspect = w as f32 / h as f32;
        Timeline::build_with(&p, a, &crate::ai::ready_in(cache), job.ai).map(Arc::new)
    };
    let mut tl = plan(want.w, want.h)?;
    let total = ((tl.duration() * want.fps as f64).round() as u64).max(1);
    let song = match &p.music.path {
        Some(f) if !p.music.mute => Some(audio::load(Path::new(f), p.music.offset, total as f64 / want.fps as f64 + 1.0)?),
        _ => None,
    };
    want.sound = song.is_some();

    let make = |tl: &Timeline, n: u64| shot(&p, tl, a, n as f64 / want.fps as f64, None, Compare::Off);
    let most = {
        // Trails are drawn from small photos.
        let mut p = p.clone();
        p.fx.star_trails = 0;
        (0..total).map(|n| shot(&p, &tl, a, n as f64 / want.fps as f64, None, Compare::Off).frames().len()).max().unwrap_or(2) as u32
    };
    let (photo, widest) = (photo_size(&p)?, gpu.device.limits().max_texture_dimension_2d);
    let Some(&(size, room)) = stores(photo, most, if cfg!(target_os = "android") { 1 } else { 4 }, widest).get(less) else { return Err(no_room(&p, "video")) };
    let mut watch = Watch::new(gpu);
    let mut r = Renderer::new(gpu.clone(), size, room);
    r.set_lut(p.look.lut.as_deref())?;
    let mut small = (p.fx.star_trails > 0).then(|| trail_store(gpu));
    watch.look()?;

    // How many pictures the sound is ahead. A Mac and FFmpeg take no more pictures until they have
    // the sound that goes beside them, and some more.
    let lead = want.fps as u64 * if cfg!(target_os = "macos") { 2 } else if cfg!(target_os = "linux") { 1 } else { 0 };
    let whole_360 = job.preset == Preset::Full360;
    let last = move |f: &Path, quit: &AtomicBool| {
        let mark = if whole_360 { mp4tags::mark_360(f, quit) } else { mp4tags::check(f) };
        // Only once it is on the disk is it ready, as a stick may be pulled out then.
        mark.and_then(|()| Ok(std::fs::File::options().write(true).open(f)?.sync_all()?)).context("The video could not be finished. The disk may be full or disconnected.")
    };
    let mut file = Making::begin(encode::tries(want, widest), part.into(), job.open, total, lead, last, cancel);
    let uploads = Arc::new(Uploads::default());
    let mut photos: Ahead<usize, (Upload, Option<anyhow::Error>)> = Ahead(HashMap::new());
    let mut flows: Ahead<(usize, usize), Flow> = Ahead(HashMap::new());
    let limit = ahead(rayon::current_num_threads(), photo);
    let fetch = |photos: &mut Ahead<_, _>, i: usize| {
        let (set, c, g, u) = (p.set.clone(), cache.to_path_buf(), gpu.clone(), uploads.clone());
        photos.start(i, move || full(&g, &u, &set, &c, i, size));
    };
    // The first photos are made ready while the file is being opened.
    for i in (0..total.min(120)).flat_map(|n| make(&tl, n).frames()) {
        if photos.0.len() < limit {
            fetch(&mut photos, i);
        }
    }
    let spec = file.spec()?;
    if (spec.w, spec.h) != (want.w, want.h) {
        tl = plan(spec.w, spec.h)?;
    }
    let target = r.target(spec.w, spec.h);
    use wgpu::{TextureFormat as F, TextureUsages as U};
    let (ty, tuv) = (gpu.texture(spec.w, spec.h, F::R8Unorm, U::RENDER_ATTACHMENT | U::COPY_SRC), gpu.texture(spec.w / 2, spec.h / 2, F::Rg8Unorm, U::RENDER_ATTACHMENT | U::COPY_SRC));
    let row = spec.w.next_multiple_of(256);
    let staging = |rows: u32| {
        gpu.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * rows) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false })
    };
    let mut free: Vec<_> = (0..3).map(|_| (staging(spec.h), staging(spec.h / 2))).collect();
    watch.look()?;
    let mut busy = VecDeque::new();

    let mut waiting: VecDeque<(Shot, Vec<usize>)> = VecDeque::new();
    // How many waiting pictures need each photo.
    let mut wanted: HashMap<usize, u32> = HashMap::new();
    let mut planned = 0;
    let (mut poor, mut bad) = (BTreeSet::new(), vec![]);
    let drain = |b: &mut VecDeque<(Option<wgpu::SubmissionIndex>, (wgpu::Buffer, wgpu::Buffer), u64)>, free: &mut Vec<_>, w: &mut Waits| -> Result<()> {
        let (i, (y, uv), n) = b.pop_front().unwrap();
        let v = timed(&mut w.gpu, || -> Result<Vec<u8>> {
            let mut v = gpu.map(&y, row, spec.w, spec.h, i.clone())?;
            v.extend(gpu.map(&uv, row, spec.w, spec.h / 2, i)?);
            Ok(v)
        })
        .map_err(|e| stopped(gpu, e))?;
        free.push((y, uv));
        // The first picture brings the sound of the lead too.
        let from = if n == 0 { 0 } else { n + lead };
        let s = (from..=n + lead).filter(|k| *k < total).flat_map(|k| sound_for(song.as_ref(), &p.music, k, total, spec.fps)).collect();
        timed(&mut w.encoder, || file.send((v, s)))
    };

    let mut waits = Waits::default();
    let mut told = 0;
    let mut tell = |done: u64| {
        if done != told {
            told = done;
            progress(done, total);
        }
    };
    for n in 0..total {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        while waiting.is_empty() || (planned < total && photos.0.len() < limit && waiting.len() < 120) {
            let s = make(&tl, planned);
            let ids = s.frames();
            for &i in &ids {
                let w = wanted.entry(i).or_default();
                *w += 1;
                if *w == 1 && !r.photos.has(i as u64) {
                    fetch(&mut photos, i);
                }
            }
            for (x, y) in s.flows() {
                if !r.has_flow((x, y)) {
                    let (c, t) = (cache.to_path_buf(), tl.clone());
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
            // One that was in the store when planned may have been replaced since.
            if !photos.0.contains_key(&i) {
                fetch(&mut photos, i);
            }
            let (img, why) = timed(&mut waits.photos, || photos.take(i, cancel)).unwrap()?;
            match why {
                None => bad.clear(),
                // A made picture is nobody's photo, and its preview will do.
                Some(_) if crate::ai::is_made(i) => {}
                Some(e) => {
                    bad.push(i as u32 + 1);
                    poor.insert(i as u32 + 1);
                    if bad.len() > FEW {
                        return Err(e.context(format!("Photo {} and those after it could not be read.", bad[0])));
                    }
                }
            }
            let keep: Vec<u32> = ids.iter().filter_map(|i| r.photos.layer(*i as u64)).collect();
            timed(&mut waits.upload, || {
                r.photos.put_upload(gpu, i as u64, &img, &keep);
                drop(img);
            });
        }
        for k in s.flows() {
            if !r.has_flow(k) {
                let f = flows.take(k, cancel).unwrap_or_else(|| motion(cache, &tl, k.0, k.1))?;
                r.put_flow(k, &f);
            }
        }
        if let (Some(t), Some(small)) = (&s.trail, &mut small) {
            r.draw_trail(t, small, &|ids: &[usize]| previews(cache, ids));
        }
        text_on(&mut r, &p, a, tl.duration(), s.at, (spec.w, spec.h));
        ensure!(r.draw(&s, &target), "A photo of picture {} is missing.", n + 1);
        if free.is_empty() {
            drain(&mut busy, &mut free, &mut waits)?;
        }
        let b = free.pop().unwrap();
        let mut e = gpu.device.create_command_encoder(&Default::default());
        r.split(&mut e, &target, &ty, &tuv);
        gpu.copy_out(&mut e, &ty, &b.0, row);
        gpu.copy_out(&mut e, &tuv, &b.1, row);
        busy.push_back((gpu.queue.submit([e.finish()]), b, n));
        watch.look()?;
        tell(file.done());
    }
    while !busy.is_empty() {
        drain(&mut busy, &mut free, &mut waits)?;
        tell(file.done());
    }
    watch.look()?;
    waits.encoding = file.finish(&mut tell)?;
    Ok((spec, total, poor.into_iter().collect(), size != within(photo, widest), waits))
}

/// The piece of the song that belongs to picture `n`, fading out over the last second. A song
/// that begins in its middle would click, so it takes 20 ms to be there.
fn sound_for(s: Option<&audio::Sound>, m: &Music, n: u64, total: u64, fps: u32) -> Vec<i16> {
    let Some(s) = s else { return vec![] };
    let per = (RATE / fps) as u64;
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
        let set = crate::catalog::SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files: vec![], interval_s: 10.0, is_360: true, fov: 0.0, turned: 0 };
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
        /// How often others were asked to make room on the graphics card.
        asked: std::cell::Cell<u32>,
    }
    fn fixture(n: usize) -> Fixture {
        fixture_of(n, 1280, 640)
    }
    fn fixture_of(n: usize, w: usize, h: usize) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..n {
            let s = Scene { pose: Pose::new(0.0, (i as f32 * 0.3).sin(), 0.0), ..Default::default() };
            let f = frame(&s, w, h);
            let p = dir.path().join(format!("IMG_20260101_200000_00_{:03}.jpg", i + 1));
            std::fs::write(&p, jpeg::encode(&f.px, f.w, f.h, 92).unwrap()).unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + i as u64 * 5);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        let set = scan(&[dir.path().to_path_buf()]).remove(0);
        let analysis = ingest::run(&set, &dir.path().join("cache"), &AtomicBool::new(false), &mut |_| {}).unwrap();
        Fixture { dir, project: Project::new(set), analysis, gpu: Gpu::new().unwrap(), asked: Default::default() }
    }
    impl Fixture {
        fn go(&self, preset: Preset, cancel: &AtomicBool, f: &mut dyn FnMut(u64, u64)) -> Result<Report> {
            self.with(preset, None, FPS, encode::open, cancel, f)
        }
        fn with(&self, preset: Preset, size: Option<(u32, u32)>, fps: u32, open: Opener, cancel: &AtomicBool, f: &mut dyn FnMut(u64, u64)) -> Result<Report> {
            let cache = self.dir.path().join("cache");
            let out = |w: u32, h: u32| self.dir.path().join(format!("out/video {w}x{h}.mp4"));
            run(&self.gpu, &Job { project: &self.project, analysis: &self.analysis, cache: &cache, preset, size, fps, out: &out, ai: false, open, notes: Some(&self.dir.path().join("notes")), make_room: &|| self.asked.set(self.asked.get() + 1) }, cancel, f)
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
        Fixture { dir, project: Project::new(set), analysis, gpu: Gpu::new().unwrap(), asked: Default::default() }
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
        // Not every Windows has a part that makes HEVC. H.264 stands in there.
        let hevc = s.contains("codec_name=hevc") || cfg!(windows) && {
            let hevc = Spec { w: 1280, h: 640, fps: 30, codec: Codec::Hevc, bitrate: 1_000_000, sound: false };
            crate::encode::open(&hevc, &f.dir.path().join("none.mp4")).is_err()
        };
        assert!(hevc && s.contains("width=1280") && s.contains("projection=equirectangular"), "{s}");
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
        let first = |offset: f32, volume: f32| sound_for(Some(&loud), &Music { offset, volume, ..Default::default() }, 0, 90, 30);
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
        let job = Job { project: &f.project, analysis: &f.analysis, cache: &f.dir.path().join("cache"), preset: Preset::Vertical, size: None, fps: FPS, out: &|_, _| bad.clone(), ai: false, open: encode::open, notes: None, make_room: &|| () };
        assert!(run(&f.gpu, &job, &AtomicBool::new(false), &mut |_, _| {}).is_err());
    }

    /// The encoder may only have got as far as making its file by then.
    #[test]
    fn a_first_photo_that_is_gone_leaves_no_file() {
        let f = fixture(6);
        std::fs::remove_file(&f.project.set.files[0].path).unwrap();
        let e = f.go(Preset::Vertical, &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert!(e.to_string().contains("Photo 1 is gone"), "{e:#}");
        std::thread::sleep(Duration::from_secs(3));
        assert!(f.files().is_empty(), "{:?}", f.files());
    }

    /// Makes a file and then answers late, as when a driver has hung.
    struct Late {
        picture: Duration,
        finish: Duration,
        _file: std::fs::File,
    }
    impl encode::Encoder for Late {
        fn picture(&mut self, _: &[u8], _: u64) -> Result<()> {
            std::thread::sleep(self.picture);
            Ok(())
        }
        fn sound(&mut self, _: &[i16]) -> Result<()> {
            Ok(())
        }
        fn finish(self: Box<Self>) -> Result<()> {
            std::thread::sleep(self.finish);
            Ok(())
        }
    }
    fn late(p: &Path, picture: u64, finish: u64) -> Result<Box<dyn encode::Encoder>> {
        Ok(Box::new(Late { picture: Duration::from_secs(picture), finish: Duration::from_secs(finish), _file: std::fs::File::create(p)? }))
    }

    #[test]
    fn an_encoder_that_hangs_does_not_hold_up_a_cancel() {
        static OPEN: AtomicBool = AtomicBool::new(false);
        let f = fixture(12);
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let raised = std::thread::spawn(move || {
            while !OPEN.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
            // By now everything is drawn that can wait to be coded.
            std::thread::sleep(Duration::from_millis(1500));
            s.store(true, Ordering::Relaxed);
            Instant::now()
        });
        let hang = |_: &Spec, p: &Path| {
            OPEN.store(true, Ordering::Relaxed);
            late(p, 7, 0)
        };
        let e = f.with(Preset::Planet, None, FPS, hang, &stop, &mut |_, _| {}).unwrap_err();
        let took = raised.join().unwrap().elapsed();
        assert_eq!(e.to_string(), "cancelled");
        assert!(took < Duration::from_secs(5), "{took:?}");
        // Its half goes as soon as it comes back, whatever happens meanwhile.
        std::thread::sleep(Duration::from_secs(7));
        assert!(f.files().is_empty(), "{:?}", f.files());
    }

    #[test]
    fn a_cancel_is_heard_until_the_video_is_there() {
        let f = fixture(4);
        let stop = Arc::new(AtomicBool::new(false));
        let raised: std::cell::Cell<Option<Instant>> = Default::default();
        let e = f.with(Preset::Planet, None, FPS, |_, p| late(p, 0, 7), &stop, &mut |n, total| {
            if n == total {
                raised.set(Some(Instant::now()));
                stop.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(e.unwrap_err().to_string(), "cancelled");
        assert!(raised.get().unwrap().elapsed() < Duration::from_secs(5), "{:?}", raised.get().unwrap().elapsed());
        std::thread::sleep(Duration::from_secs(6));
        assert!(f.files().is_empty(), "{:?}", f.files());
    }

    /// Fails at the third picture.
    struct Breaks(Box<dyn encode::Encoder>, bool);
    impl encode::Encoder for Breaks {
        fn picture(&mut self, b: &[u8], n: u64) -> Result<()> {
            match (n, self.1) {
                (2, true) => panic!("made up for a test"),
                (2, false) => bail!("The disk is full."),
                _ => self.0.picture(b, n),
            }
        }
        fn sound(&mut self, _: &[i16]) -> Result<()> {
            Ok(())
        }
        fn finish(self: Box<Self>) -> Result<()> {
            self.0.finish()
        }
    }

    #[test]
    fn an_encoder_that_fails_or_crashes_says_why_and_leaves_no_file() {
        let f = fixture(12);
        let e = f.with(Preset::Planet, None, FPS, |s, p| Ok(Box::new(Breaks(encode::open(s, p)?, false))), &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert_eq!(e.to_string(), "The disk is full.");
        assert!(f.files().is_empty(), "{:?}", f.files());
        let e = f.with(Preset::Planet, None, FPS, |s, p| Ok(Box::new(Breaks(encode::open(s, p)?, true))), &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert!(e.to_string().contains("stopped unexpectedly"), "{e:#}");
        assert!(f.files().is_empty(), "{:?}", f.files());
    }

    #[test]
    fn a_half_left_by_a_crash_goes_at_the_next_start() {
        let d = tempfile::tempdir().unwrap();
        let (notes, out) = (d.path().join("notes"), d.path().join("Videos"));
        std::fs::create_dir(&out).unwrap();
        let half = |name: &str| {
            let h = Half::new(out.join(name), Some(&notes));
            std::fs::write(&h.path, b"half").unwrap();
            h
        };
        // As if the app had ended in the middle: nobody holds the note any more, and nobody tidied up.
        let mut left = half("left.1.part.mp4");
        left.note.as_ref().unwrap().1.unlock().unwrap();
        left.path = d.path().join("nothing");
        let note = left.note.take().unwrap().0;
        let own = half("own.2.part.mp4");
        // On a drive that is not there now.
        std::fs::write(notes.join("gone"), d.path().join("drive").join("x.3.part.mp4").to_string_lossy().as_bytes()).unwrap();
        // Nothing else is ever touched.
        std::fs::write(out.join("mine.mp4"), b"").unwrap();
        std::fs::write(notes.join("odd"), out.join("mine.mp4").to_string_lossy().as_bytes()).unwrap();
        sweep(&notes);
        assert!(!out.join("left.1.part.mp4").exists() && !note.exists());
        assert!(own.path.exists() && out.join("mine.mp4").exists());
        assert!(notes.join("gone").exists() && !notes.join("odd").exists());
        drop(own);
        assert_eq!((std::fs::read_dir(&out).unwrap().count(), std::fs::read_dir(&notes).unwrap().count()), (1, 1));
    }

    /// Damages a photo so that its small preview, made before, is all there is.
    fn damage(f: &Fixture, i: usize) {
        let p = &f.project.set.files[i].path;
        let mut b = std::fs::read(p).unwrap();
        let mid = b.len() / 2;
        // A marker that has no place among the picture's data.
        b[mid..mid + 64].fill(0xFF);
        b[mid + 64..mid + 66].copy_from_slice(&[0xFF, 0xC4]);
        std::fs::write(p, &b).unwrap();
        assert!(jpeg::decode(&b).is_err(), "still a photo");
    }

    #[test]
    fn a_damaged_photo_is_shown_from_its_preview_and_named() {
        let f = fixture(12);
        damage(&f, 6);
        let r = f.go(Preset::Vertical, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!((r.frames, r.poor), (12, vec![7]));
        // The next photos are damaged too: more likely the drive is.
        (0..9).filter(|i| *i != 6).for_each(|i| damage(&f, i));
        let e = f.go(Preset::Vertical, &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert!(e.to_string().contains("Photo 1"), "{e:#}");
    }

    #[test]
    fn a_video_nothing_can_save_becomes_one_that_can() {
        let mut f = fixture(6);
        f.project.pace = Pace::Length(0.2);
        // No encoder for the newer kind: the older one takes the same size.
        let r = f.with(Preset::Vertical, Some((2160, 3840)), FPS, |s, p| if s.codec == Codec::Hevc { bail!("no HEVC here") } else { encode::open(s, p) }, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!(((r.w, r.h), mp4tags::size(&r.path).unwrap()), ((2160, 3840), (2160, 3840)));
        // Nor anything this large: smaller, and the name says so.
        let r = f.with(Preset::Vertical, Some((2160, 3840)), FPS, |s, p| if s.codec == Codec::Hevc || s.h > 2560 { bail!("not here") } else { encode::open(s, p) }, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!(((r.w, r.h), mp4tags::size(&r.path).unwrap()), ((1440, 2560), (1440, 2560)));
        assert!(r.path.ends_with("video 1440x2560.mp4"), "{:?}", r.path);
        // With nothing at all, the first try says why.
        let e = f.with(Preset::Vertical, Some((2160, 3840)), FPS, |s, _| bail!("no {} x {}", s.w, s.h), &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert_eq!(e.to_string(), "no 2160 x 3840");
    }

    /// Windows' own encoder ends far below the size of the photos.
    #[cfg(windows)]
    #[test]
    fn without_the_cards_encoder_the_whole_360_is_as_large_as_windows_makes_it() {
        let mut f = fixture_of(4, 5888, 2944);
        f.project.pace = Pace::Length(0.2);
        let r = f.with(Preset::Full360, None, FPS, encode::open_plain, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!(((r.w, r.h), mp4tags::size(&r.path).unwrap()), ((4096, 2048), (4096, 2048)));
        assert!(probe(&r.path, "stream=codec_name,width,height:stream_side_data").contains("projection=equirectangular"));
    }

    #[test]
    fn with_too_little_memory_it_is_tried_again_with_less() {
        let mut f = fixture(6);
        static TIMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        // As if the card had refused twice. The third store holds smaller photos.
        let r = f.with(Preset::Vertical, None, FPS, |s, p| if TIMES.fetch_add(1, Ordering::Relaxed) < 2 { Err(NoRoom.into()) } else { encode::open(s, p) }, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!((r.frames, TIMES.load(Ordering::Relaxed), r.soft, f.asked.get()), (6, 3, true, 1));
        assert!(!f.go(Preset::Planet, &AtomicBool::new(false), &mut |_, _| {}).unwrap().soft);
        f.project.fx.denoise = 2;
        let e = f.with(Preset::Vertical, None, FPS, |_, _| Err(NoRoom.into()), &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert!(e.to_string().contains("too little memory") && e.to_string().contains("noise"), "{e:#}");
        assert!(f.files().iter().all(|n| !n.to_string_lossy().contains("part")), "{:?}", f.files());
    }

    #[test]
    fn stores_get_fewer_then_smaller_photos_and_stay_within_the_card() {
        let s = stores((11904, 5952), 9, 4, 16384);
        assert!(s.len() >= 3 && s[0].0 == (11904, 5952) && s[0].1 > 9, "{s:?}");
        assert!(s.windows(2).all(|w| w[1].0 .0 as u64 * w[1].0 .1 as u64 * (w[1].1 as u64) < w[0].0 .0 as u64 * w[0].0 .1 as u64 * w[0].1 as u64), "{s:?}");
        assert!(s.iter().all(|s| s.1 > 9), "all photos of one picture fit: {s:?}");
        assert_eq!(s.last().unwrap().0, (2976, 1488));
        assert_eq!(stores((20000, 10000), 2, 4, 16384)[0].0, (16384, 8192));
        assert_eq!(stores((6000, 12000), 2, 4, 8192)[0].0, (4096, 8192));
    }

    #[test]
    fn what_the_card_refuses_is_told() {
        let g = Gpu::new().unwrap();
        let mut w = Watch::new(&g);
        g.texture(64, 64, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT);
        w.look().unwrap();
        g.texture(1 << 20, 64, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let e = w.look().unwrap_err();
        assert!(e.to_string().starts_with("The graphics card could not do this.") && !e.is::<NoRoom>(), "{e:#}");
        // Told once. What the preview does on the same card is not seen here.
        w.look().unwrap();
        // Asking for too much would take the memory of everybody else, so that is made up.
        let (short, other) = (wgpu::Error::OutOfMemory { source: "made up".into() }, wgpu::Error::Internal { source: "made up".into(), description: "x".into() });
        assert!(refused(&[other, short]).unwrap_err().is::<NoRoom>());
    }

    #[test]
    fn fewer_large_photos_are_made_ready_at_once() {
        if !cfg!(target_os = "android") {
            assert_eq!((ahead(24, (5888, 2944)), ahead(20, (11904, 5952)), ahead(8, (5888, 2944)), ahead(1, (5888, 2944))), (20, 5, 8, 2));
        }
    }

    #[test]
    fn sixty_pictures_a_second_with_a_song() {
        let mut f = fixture(12);
        f.project.pace = Pace::Length(5.0);
        let wav = f.dir.path().join("s.wav");
        tone(&wav);
        f.project.music.path = Some(wav.to_string_lossy().into());
        let r = f.with(Preset::Planet, None, 60, encode::open, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!((r.frames, r.fps, r.seconds.round()), (300, 60, 5.0));
        let s = probe(&r.path, "stream=codec_name,duration,avg_frame_rate,nb_read_frames");
        assert!(s.contains("avg_frame_rate=60/1") && s.contains("nb_read_frames=300") && s.contains("codec_name=aac"), "{s}");
        assert!(s.lines().filter_map(|l| l.strip_prefix("duration=")?.parse::<f64>().ok()).all(|d| (d - 5.0).abs() < 0.1), "{s}");
    }

    /// Made to the beat, and easy to cut in another app.
    #[cfg(not(target_os = "android"))]
    #[test]
    fn picture_and_sound_begin_together_and_can_be_cut_every_two_seconds() {
        let mut f = fixture(12);
        f.project.pace = Pace::Length(5.0);
        let wav = f.dir.path().join("s.wav");
        tone(&wav);
        f.project.music.path = Some(wav.to_string_lossy().into());
        for open in [encode::open as Opener, encode::open_plain] {
            let r = f.with(Preset::Planet, None, FPS, open, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
            let s = probe(&r.path, "stream=start_time");
            let at: Vec<f64> = s.lines().filter_map(|l| l.strip_prefix("start_time=")?.parse().ok()).collect();
            assert!(at.len() == 2 && (at[0] - at[1]).abs() < 0.005, "{s}");
            let o = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v", "-show_entries", "packet=pts_time,flags", "-of", "csv=p=0"]).arg(&r.path).output().unwrap();
            let mut keys: Vec<f64> = String::from_utf8(o.stdout).unwrap().lines().filter(|l| l.contains(",K")).filter_map(|l| l.split(',').next()?.parse().ok()).collect();
            keys.push(5.0);
            assert!(keys[0] < 0.05 && keys.windows(2).all(|w| w[1] - w[0] < 2.1), "{keys:?}");
        }
    }
}
