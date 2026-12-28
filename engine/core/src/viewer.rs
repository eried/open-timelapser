//! The live preview: its own thread that plays, scrubs, records moves and draws.

use crate::export::{motion, preview_image, rgba_held};
use crate::flow::Flow;
use crate::ingest::Analysis;
use crate::overlay;
use crate::project::{Project, Projection, Sample};
use crate::render::{fitting, layers, shot, Compare, Gpu, Graphics, Kind, Pool, Renderer, Shot, Upload, Uploads};
use crate::timeline::{Camera, Timeline};
use anyhow::Result;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Where finished pictures go: a shared texture, a phone surface, or plain memory.
pub trait Output: Send {
    /// The graphics card to draw on from now on. None lets go of everything made on the last one.
    fn on(&mut self, gpu: Option<&Arc<Gpu>>);
    fn resize(&mut self, w: u32, h: u32) -> Result<()>;
    /// Whether its pictures have blue first.
    fn bgra(&self) -> bool {
        false
    }
    /// Calls `draw` with the texture to fill, then makes it visible.
    fn show(&mut self, draw: &mut dyn FnMut(&wgpu::Texture)) -> Result<()>;
}

#[derive(Clone)]
pub struct Scene {
    pub project: Arc<Project>,
    pub timeline: Arc<Timeline>,
    pub analysis: Arc<Analysis>,
    pub cache: PathBuf,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    pub t: f64,
    pub photo: f32,
    pub duration: f64,
    pub playing: bool,
    pub recording: bool,
    /// The user is looking around, away from the planned framing.
    pub looking: bool,
    pub rate: f32,
    pub cam: Camera,
    /// Counts drawn pictures.
    pub drawn: u64,
    /// The last picture used the full-size photos.
    pub sharp: bool,
    /// Playing begins as soon as the song is ready.
    pub waiting: bool,
}

struct State {
    scene: Option<Scene>,
    /// Photos or their positions changed, so nothing in the store can be trusted.
    fresh: bool,
    now: Status,
    aim: Option<Camera>,
    /// The move being recorded, each sample with the second it was taken at.
    rec: Option<Vec<(f64, Sample)>>,
    size: (u32, u32),
    /// The window has said how large the picture of this project is to be.
    asked: bool,
    /// When the project came.
    since: Instant,
    compare: Compare,
    tick: bool,
    dirty: bool,
    lean: bool,
    /// A phone looks on, so playing goes on also while a hidden window asks for no pictures.
    watched: bool,
    /// A project being left, and where its opening picture goes.
    farewell: Option<(Scene, PathBuf)>,
    /// A song read a moment ago, kept until its project comes to use it.
    song: Option<(String, Arc<crate::audio::Song>)>,
    quit: bool,
    bench: Option<Vec<[f32; 2]>>,
    /// The last picture's shot, with its first layer only, and its width over height.
    shown: Option<(Shot, f32)>,
    /// For tests: the memory photos come in by, and whether there is nothing left to draw.
    #[cfg(test)]
    uploads: std::sync::Weak<Uploads>,
    #[cfg(test)]
    rested: bool,
}

impl State {
    /// Puts what was just asked for into the status. Whoever reads that next and writes it back,
    /// as after a drag, must not get what was there before.
    fn answer(&mut self) {
        let Some(c) = &self.scene else { return };
        let (tl, n) = (&c.timeline, &mut self.now);
        n.duration = tl.duration();
        n.t = n.t.clamp(0.0, n.duration);
        n.photo = tl.photo_at(n.t);
        n.cam = self.aim.map_or_else(|| tl.camera(n.photo), |a| tl.within(a));
        n.looking = self.aim.is_some();
    }
}

/// The preview and those who tell it what to do.
type Link = Arc<(Mutex<State>, Condvar)>;

/// Drawing may have broken while it held this. What it left is good enough to go on with.
fn held(l: &Link) -> MutexGuard<'_, State> {
    l.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sixty samples to the second, as the smoothing counts them, however often the screen or the
/// mouse asked for pictures.
fn even(v: &[(f64, Sample)]) -> Vec<Sample> {
    let Some(&(long, last)) = v.last() else { return vec![] };
    let at = |t: f64| {
        let i = v.partition_point(|s| s.0 <= t).clamp(1, v.len() - 1);
        let ((ta, a), (tb, b)) = (v[i - 1], v[i]);
        let k = ((t - ta) / (tb - ta).max(1e-9)).clamp(0.0, 1.0) as f32;
        let l = |a: f32, b: f32| a + (b - a) * k;
        // Round the short way.
        let turn = |a: f32, b: f32| a + ((b - a + 180.0).rem_euclid(360.0) - 180.0) * k;
        Sample { f: l(a.f, b.f), yaw: turn(a.yaw, b.yaw), pitch: l(a.pitch, b.pitch), roll: turn(a.roll, b.roll), fov: l(a.fov, b.fov), rate: l(a.rate, b.rate) }
    };
    (0..(long * 60.0).ceil() as usize).map(|k| at(k as f64 / 60.0)).chain([last]).collect()
}

/// A small copy of the picture for a phone, made only when asked for.
#[derive(Default)]
pub struct Tap {
    pub want: bool,
    pub picture: Option<crate::jpeg::Rgb>,
    /// The colours of the next picture, for the Colour panel.
    pub want_colours: bool,
    pub colours: Option<crate::colour::Histogram>,
}

pub enum Note {
    /// A move was recorded.
    Recorded(Vec<Sample>),
    /// A project's opening picture was saved.
    Farewell,
    Trouble(String),
}

pub struct Viewer {
    pub tap: Arc<Mutex<Tap>>,
    link: Link,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Viewer {
    /// `size` is the size of the photos kept on the graphics card, `room` how many.
    pub fn new(cards: Arc<Graphics>, out: Box<dyn Output>, size: (u32, u32), room: u32, note: impl Fn(Note) + Send + 'static) -> Viewer {
        let st = State {
            scene: None,
            fresh: true,
            now: Status { rate: 1.0, ..Default::default() },
            aim: None,
            rec: None,
            size: (640, 360),
            asked: false,
            since: Instant::now(),
            compare: Compare::Off,
            tick: false,
            dirty: false,
            lean: false,
            watched: false,
            farewell: None,
            song: None,
            quit: false,
            bench: None,
            shown: None,
            #[cfg(test)]
            uploads: Default::default(),
            #[cfg(test)]
            rested: false,
        };
        let link = Arc::new((Mutex::new(st), Condvar::new()));
        let l = link.clone();
        let tap: Arc<Mutex<Tap>> = Default::default();
        let t = tap.clone();
        let thread = std::thread::Builder::new().name("preview".into()).spawn(move || paint(&cards, out, &l, (size, room), &t, &note)).unwrap();
        Viewer { tap, link, thread: Some(thread) }
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut s = held(&self.link);
        let r = f(&mut s);
        self.link.1.notify_one();
        r
    }

    /// Called at every screen refresh.
    pub fn tick(&self) {
        self.with(|s| s.tick = true);
    }
    pub fn status(&self) -> Status {
        held(&self.link).now
    }

    pub fn set_scene(&self, new: Option<Scene>, reload: bool) {
        self.with(|s| {
            // Stay on the same photo when the length of the video changes.
            if let (Some(old), Some(n)) = (&s.scene, &new) {
                s.now.t = if reload { 0.0 } else { n.timeline.time_of(old.timeline.photo_at(s.now.t)) };
            } else {
                s.now.t = 0.0;
            }
            if reload || new.is_none() {
                s.aim = None;
                s.rec = None;
                s.now.playing = false;
                s.compare = Compare::Off;
            }
            s.fresh |= reload;
            if s.scene.is_none() || new.is_none() {
                s.since = Instant::now();
                s.asked &= new.is_some();
            }
            s.scene = new;
            s.answer();
            s.dirty = true;
        })
    }
    /// Takes the project away and saves the picture it opens with, to show at once next time.
    pub fn leave(&self, picture: PathBuf) {
        self.with(|s| s.farewell = s.scene.clone().map(|c| (c, picture)));
        self.set_scene(None, true);
    }
    pub fn play(&self, on: bool) {
        self.with(|s| {
            s.now.playing = on && s.scene.is_some();
            if on && s.scene.as_ref().is_some_and(|c| s.now.t >= c.timeline.duration() - 0.02) {
                s.now.t = 0.0;
                s.answer();
            }
            s.dirty = true;
        })
    }
    /// Hands over a song that is about to be used, so it plays at once.
    pub fn song(&self, path: String, song: Arc<crate::audio::Song>) {
        self.with(|s| s.song = Some((path, song)));
    }
    pub fn seek(&self, t: f64) {
        self.with(|s| {
            if s.rec.is_none() && t.is_finite() {
                s.now.t = t.max(0.0);
                s.answer();
                s.dirty = true;
            }
        })
    }
    pub fn seek_photo(&self, f: f32) {
        let t = self.with(|s| s.scene.as_ref().map(|c| c.timeline.time_of(f)));
        if let Some(t) = t {
            self.seek(t);
        }
    }
    pub fn rate(&self, r: f32) {
        self.with(|s| s.now.rate = if r.is_finite() { r.clamp(0.1, 8.0) } else { 1.0 })
    }
    pub fn look(&self, aim: Option<Camera>) {
        self.with(|s| {
            s.aim = aim.map(|c| Camera { pitch: crate::rot::tilt(c.pitch), fov: c.fov.clamp(2.0, 170.0), ..c });
            s.answer();
            s.dirty = true;
        })
    }
    /// Whether a phone gets the pictures too.
    pub fn watched(&self, on: bool) {
        self.with(|s| s.watched = on)
    }
    /// The direction under a spot of the preview (0 to 1 across and down), as the camera sees
    /// it: degrees round and degrees from straight down.
    pub fn point_at(&self, x: f32, y: f32) -> Option<[f32; 2]> {
        let s = held(&self.link);
        let (shot, aspect) = s.shown.as_ref()?;
        shot.point_at(x, y, *aspect)
    }

    /// Where each direction shows on the preview, 0 to 1 across and down, if it does.
    pub fn screen_of(&self, at: &[[f32; 2]]) -> Vec<Option<[f32; 2]>> {
        let s = held(&self.link);
        at.iter().map(|d| s.shown.as_ref().and_then(|(shot, aspect)| shot.screen_of(*d, *aspect))).collect()
    }

    pub fn size(&self, w: u32, h: u32) {
        self.with(|s| {
            s.size = (w.clamp(16, 4096), h.clamp(16, 4096));
            s.asked = true;
            s.dirty = true;
        })
    }
    /// Lets go of most photos kept ready, while something else needs the memory. Star trails and
    /// the sharpest picture come back afterwards.
    pub fn lean(&self, on: bool) {
        self.with(|s| {
            s.lean = on;
            s.dirty = true;
        })
    }
    /// Draws the same picture once more, for a window that lost it.
    pub fn again(&self) {
        self.with(|s| s.dirty = true)
    }
    pub fn compare(&self, c: Compare) {
        self.with(|s| {
            s.compare = c;
            s.dirty = true;
        })
    }
    /// Starts recording from where the view is, or stops. Stopping sends a note.
    pub fn record(&self, on: bool) {
        self.with(|s| {
            if on && s.rec.is_none() {
                if let Some(c) = &s.scene {
                    if s.now.t >= c.timeline.duration() - 0.1 {
                        s.now.t = 0.0;
                    }
                    if s.aim.is_none() {
                        s.aim = Some(c.timeline.camera(c.timeline.photo_at(s.now.t)));
                    }
                    s.rec = Some(vec![]);
                    s.now.playing = true;
                    s.answer();
                }
            } else if !on && s.rec.is_some() {
                s.now.playing = false;
            }
            s.dirty = true;
        })
    }
    /// Ends a recording at once and hands over what there is, before the project goes away.
    pub fn cut(&self) -> Option<Vec<Sample>> {
        self.with(|s| {
            let r = s.rec.take();
            if r.is_some() {
                s.now.playing = false;
                s.aim = None;
            }
            r.map(|r| even(&r))
        })
    }
    /// Everything asked for is in the picture, and nothing is drawn any more.
    #[cfg(test)]
    pub fn rested(&self) -> bool {
        let s = held(&self.link);
        s.rested && !s.dirty && !s.fresh
    }
    /// Draws again, for example because a phone wants to see it.
    pub fn redraw(&self) {
        self.with(|s| s.dirty = true)
    }
    /// Starts measuring, or stops and returns drawing time and time between pictures in ms.
    pub fn bench(&self, on: bool) -> Vec<[f32; 2]> {
        self.with(|s| if on { s.bench.replace(vec![]) } else { s.bench.take() }).unwrap_or_default()
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.with(|s| s.quit = true);
        let Some(t) = self.thread.take() else { return };
        // Usually at once. But a driver can take a minute to get a drawing program ready, and the
        // window would stand frozen as long. Left behind, it can reach nothing any more.
        let until = Instant::now() + LONGEST;
        while !t.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        if t.is_finished() {
            let _ = t.join();
        }
    }
}

/// How long the app waits at its end for the last picture to be finished.
const LONGEST: Duration = Duration::from_secs(4);

enum Done {
    Photo(u64, usize, Result<Upload>),
    Full(u64, usize, Result<Upload>),
    Flow(u64, (usize, usize), Result<Flow>),
}

struct Painter {
    gpu: Arc<Gpu>,
    link: Link,
    tap: Arc<Mutex<Tap>>,
    flowing: rayon::ThreadPool,
    tapped: (Option<wgpu::Texture>, Instant),
    r: Renderer,
    /// Full-size photos, for a sharp picture while standing still.
    big: Option<Renderer>,
    /// The card had no room for those of this project.
    modest: bool,
    small: Option<Pool>,
    uploads: Arc<Uploads>,
    done: (Sender<Done>, Receiver<Done>),
    loading: HashSet<(u8, usize, usize)>,
    /// Photos that could not be loaded. Not asked for again.
    broken: HashSet<(u8, usize, usize)>,
    /// Answers for an older scene are thrown away.
    turn: u64,
    /// Motion is measured between photos as this timeline steadies them. Counts up with each other way.
    steadied: Option<Arc<Timeline>>,
    sway: u64,
    /// The last trouble told, so it is told once.
    told: Option<String>,
    size: (u32, u32),
    /// The size and number of photos kept, and whether there are fewer now.
    store: ((u32, u32), u32),
    lean: bool,
    speaker: crate::speaker::Speaker,
}

/// Photos kept while memory is short.
const FEW: u32 = 6;

/// Full-size photos kept for the sharp picture. Each takes about 90 MB.
const BIG: u32 = if cfg!(target_os = "android") { 3 } else { 9 };
/// The most memory they take together: of larger photos fewer are kept, and then smaller ones.
/// Tests do with little.
const BIG_BYTES: u64 = if cfg!(test) { 64 << 20 } else if cfg!(target_os = "android") { 300 << 20 } else { 1 << 30 };

/// Puts the clock and the moon on the picture, where there are any.
fn overlay_on(r: &mut Renderer, c: &Scene, at: f32, size: (u32, u32)) {
    let p = &c.project;
    if p.view.projection == Projection::Full {
        return r.set_overlay(0, || (1, 1, vec![0; 4]));
    }
    let f = overlay::facts(p, &c.analysis, c.timeline.duration(), at);
    r.set_overlay(overlay::key(&p.fx, &f, size.0, size.1), || overlay::draw(&p.fx, &f, size.0, size.1));
}

fn renderer(gpu: &Arc<Gpu>, size: (u32, u32), mut room: u32) -> Renderer {
    let mut r = Renderer::new(gpu.clone(), size, room);
    // A card with little memory keeps fewer photos ready.
    while room > FEW && gpu.trouble().is_some() && !gpu.lost() {
        room = (room / 2).max(FEW);
        r = Renderer::new(gpu.clone(), size, room);
    }
    r.eager = true;
    if cfg!(target_os = "android") {
        // Live trails lay many photos over each other for every picture.
        r.trail_size = (1280, 640);
    }
    r
}

/// How long a project waits for the window to say its size.
const UNASKED: Duration = Duration::from_millis(500);
/// How long playing waits for a window to ask for the next picture while a phone looks on.
const UNASKED_NEXT: Duration = Duration::from_millis(40);

const IDLE: Duration = Duration::from_millis(180);

/// Shows the preview until the app ends. When the graphics card is lost or drawing breaks, it
/// begins again with everything new.
fn paint(cards: &Graphics, mut out: Box<dyn Output>, link: &Link, store: ((u32, u32), u32), tap: &Arc<Mutex<Tap>>, note: &dyn Fn(Note)) {
    let open = || !held(link).quit;
    let mut told = false;
    while open() {
        let Ok(gpu) = cards.get(&open) else {
            if open() && !std::mem::replace(&mut told, true) {
                note(Note::Trouble("The graphics card stopped. Start the app again to go on. Everything is saved.".into()));
            }
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        told = false;
        out.on(Some(&gpu));
        let work = || Painter::new(gpu.clone(), link.clone(), store.0, store.1, tap.clone()).run(&mut *out, note);
        let broke = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err();
        out.on(None);
        if gpu.lost() {
            held(link).dirty = true;
        } else if broke {
            note(Note::Trouble("Something went wrong inside the app. If it happens again, start the app anew.".into()));
            // The same would break it again at once, so something has to change first.
            let mut s = held(link);
            (s.dirty, s.tick, s.now.playing) = (false, false, false);
            while !s.quit && !s.dirty {
                s = link.1.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

impl Painter {
    fn new(gpu: Arc<Gpu>, link: Link, size: (u32, u32), room: u32, tap: Arc<Mutex<Tap>>) -> Painter {
        Painter {
            r: renderer(&gpu, size, room),
            gpu,
            link,
            tap,
            flowing: rayon::ThreadPoolBuilder::new().num_threads(3).thread_name(|i| format!("motion {i}")).build().expect("threads"),
            tapped: (None, Instant::now()),
            big: None,
            modest: false,
            small: None,
            uploads: Default::default(),
            done: channel(),
            loading: HashSet::new(),
            broken: HashSet::new(),
            turn: 0,
            steadied: None,
            sway: 0,
            told: None,
            size: (0, 0),
            store: (size, room),
            lean: false,
            speaker: Default::default(),
        }
    }

    fn tell(&mut self, note: &dyn Fn(Note), why: String) {
        if self.told.as_ref() != Some(&why) {
            note(Note::Trouble(why.clone()));
            self.told = Some(why);
        }
    }

    /// Another project comes, or none: nothing kept here belongs to it.
    fn forget(&mut self) {
        (self.turn, self.sway, self.modest) = (self.turn + 1, self.sway + 1, false);
        self.loading.clear();
        self.broken.clear();
        self.r.photos.clear();
        self.r.clear_flows();
        self.r.forget_trail();
        // Photos still on their way find nobody here any more.
        (self.big, self.small, self.uploads, self.done) = (None, None, Default::default(), channel());
        // What the card was still reading goes back to the computer once it is done.
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// Draws what a project shows first, just as it will when it is opened again.
    fn farewell(&mut self, c: &Scene, to: &std::path::Path, bgra: bool) -> Result<()> {
        let (p, (w, h)) = (&c.project, self.size);
        anyhow::ensure!(w > 0, "nothing was shown");
        let s = shot(p, &c.timeline, &c.analysis, 0.0, None, Compare::Off);
        let store = self.r.photos.size();
        for i in s.frames() {
            if !self.r.photos.has(i as u64) {
                self.r.photos.put(&self.gpu, i as u64, &preview_image(&c.cache, i, store)?.px, &[]);
            }
        }
        for k in s.flows() {
            self.r.put_flow(k, &motion(&c.cache, &c.timeline, k.0, k.1)?);
        }
        self.r.set_lut(p.look.lut.as_deref())?;
        if let Some(t) = &s.trail {
            self.trail(t, &c.cache);
        }
        overlay_on(&mut self.r, c, s.at, (w, h));
        use wgpu::{TextureFormat as F, TextureUsages as U};
        let t = self.gpu.texture(w, h, if bgra { F::Bgra8Unorm } else { F::Rgba8Unorm }, U::RENDER_ATTACHMENT | U::COPY_SRC);
        self.r.eager = false;
        anyhow::ensure!(self.r.draw(&s, &t), "a photo is missing");
        let px: Vec<u8> = self.gpu.read(&t, 4)?.chunks_exact(4).flat_map(|c| if bgra { [c[2], c[1], c[0]] } else { [c[0], c[1], c[2]] }).collect();
        let dir = to.parent().ok_or_else(|| anyhow::anyhow!("no folder"))?;
        for f in std::fs::read_dir(dir)?.flatten().filter(|f| f.file_name().to_string_lossy().starts_with("first-")) {
            let _ = std::fs::remove_file(f.path());
        }
        let part = to.with_extension("part");
        std::fs::write(&part, crate::jpeg::encode(&px, w as usize, h as usize, 93)?)?;
        std::fs::rename(part, to)?;
        Ok(())
    }

    /// Builds a star trail at once, loading what it needs.
    fn trail(&mut self, t: &crate::render::Trail, cache: &std::path::Path) {
        let cache = cache.to_path_buf();
        let get = move |ids: &[usize]| {
            use rayon::prelude::*;
            ids.par_iter().filter_map(|&i| Some((i, preview_image(&cache, i, (2560, 1280)).ok()?))).collect()
        };
        let small = self.small.get_or_insert_with(|| Pool::new(&self.gpu, (2560, 1280), if cfg!(target_os = "android") { 16 } else { 24 }, wgpu::TextureFormat::Rgba8UnormSrgb, true));
        self.r.draw_trail(t, small, &get);
    }

    /// Draws until the app ends or the graphics card is lost.
    fn run(&mut self, out: &mut dyn Output, note: &dyn Fn(Note)) {
        let link = self.link.clone();
        let mut last = Instant::now();
        let mut moving = false;
        let mut shown = Instant::now();
        let mut still = Instant::now();
        // The picture stands still and has all it can get: nothing is drawn until something changes.
        let mut rested = false;
        let mut lut = None;
        // Nothing of this project has been shown yet.
        let mut first = true;
        while !self.gpu.lost() {
            let begun;
            let (scene, aim, t, size, compare, playing, rate, lean, fresh);
            {
                let c = &link.1;
                let mut s = held(&link);
                let mut waited = false;
                while !s.quit && !waited {
                    // The first picture of a project waits for its size, so it comes only once.
                    let early = if s.asked || s.scene.is_none() { Duration::ZERO } else { UNASKED.saturating_sub(s.since.elapsed()) };
                    if !early.is_zero() {
                        s = c.wait_timeout(s, early).unwrap_or_else(|e| e.into_inner()).0;
                        continue;
                    }
                    if s.dirty || s.tick && s.now.playing {
                        break;
                    }
                    s.tick = false;
                    if s.watched && s.now.playing {
                        let left = UNASKED_NEXT.saturating_sub(last.elapsed());
                        if left.is_zero() {
                            break;
                        }
                        s = c.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
                    } else if s.scene.is_some() && !rested && !s.now.playing {
                        // Whatever arrives wakes this at once.
                        s = c.wait_timeout(s, IDLE.saturating_sub(still.elapsed()).max(Duration::from_millis(30))).unwrap_or_else(|e| e.into_inner()).0;
                        waited = still.elapsed() >= IDLE;
                    } else {
                        s = c.wait(s).unwrap_or_else(|e| e.into_inner());
                    }
                }
                if s.scene.is_none() || s.quit {
                    self.speaker.stop();
                    self.speaker.song(None);
                    if let Some((c, to)) = s.farewell.take() {
                        drop(s);
                        // Only a convenience, so a failure is not worth a word.
                        if self.farewell(&c, &to, out.bgra()).is_ok() {
                            note(Note::Farewell);
                        }
                        lut = c.project.look.lut.clone();
                        continue;
                    }
                }
                if s.quit {
                    return;
                }
                #[cfg(test)]
                {
                    (s.uploads, s.rested) = (Arc::downgrade(&self.uploads), false);
                }
                begun = Instant::now();
                if s.dirty {
                    still = begun;
                    rested = false;
                }
                s.dirty = false;
                s.tick = false;
                fresh = std::mem::take(&mut s.fresh);
                first |= fresh;
                let Some(sc) = s.scene.clone() else {
                    s.now = Status { rate: s.now.rate, drawn: s.now.drawn, ..Default::default() };
                    drop(s);
                    if fresh {
                        self.forget();
                    }
                    continue;
                };
                let end = sc.timeline.duration();
                let music = &sc.project.music;
                if s.song.as_ref().is_some_and(|g| music.path.as_ref() == Some(&g.0)) {
                    let (path, song) = s.song.take().unwrap();
                    self.speaker.give(&path, song);
                }
                // An export needs the memory, and reads the song itself.
                let from = music.offset.max(0.0) as f64;
                self.speaker.song(music.path.as_deref().filter(|_| !s.lean).map(|p| (p, from, from + end)));
                // Picture and sound start together. Once running, nothing holds the picture up.
                s.now.waiting = s.now.playing && !moving && !self.speaker.ready(from + s.now.t);
                let mut step = 0.0;
                // The first picture after pressing play belongs to the old position.
                if s.now.playing && !s.now.waiting && std::mem::replace(&mut moving, true) {
                    step = begun.duration_since(last).as_secs_f64().min(0.1);
                    s.now.t += step * s.now.rate as f64;
                    if s.now.t >= end {
                        if s.rec.is_some() {
                            s.now.t = end;
                            s.now.playing = false;
                        } else {
                            s.now.t %= end;
                        }
                    }
                }
                moving = s.now.playing && !s.now.waiting;
                last = begun;
                s.now.t = s.now.t.clamp(0.0, end);
                let f = sc.timeline.photo_at(s.now.t);
                let cam = s.aim.map_or_else(|| sc.timeline.camera(f), |c| sc.timeline.within(c));
                let rate_now = s.now.rate;
                let waiting = s.now.waiting;
                if let Some(r) = s.rec.as_mut().filter(|_| !waiting) {
                    let at = r.last().map_or(0.0, |l| l.0 + step);
                    r.push((at, Sample { f, yaw: cam.yaw, pitch: cam.pitch, roll: cam.roll, fov: cam.fov, rate: rate_now }));
                }
                if !s.now.playing {
                    if let Some(r) = s.rec.take() {
                        s.aim = None;
                        s.dirty = true;
                        note(Note::Recorded(even(&r)));
                    }
                }
                s.now = Status { photo: f, duration: end, cam, recording: s.rec.is_some(), looking: s.aim.is_some(), ..s.now };
                if s.now.playing {
                    self.speaker.at(from + s.now.t, end - s.now.t, s.now.rate as f64, begun, s.now.waiting, music.volume);
                } else {
                    self.speaker.stop();
                }
                (scene, aim, t, size, compare, playing, rate, lean) = (sc, s.aim, s.now.t, s.size, s.compare, s.now.playing, s.now.rate, s.lean);
            }

            if fresh {
                self.forget();
            }
            if self.lean != lean {
                self.lean = lean;
                self.forget();
                // The old store goes before the new one comes.
                self.r = Renderer::new(self.gpu.clone(), (1, 1), 1);
                self.r = renderer(&self.gpu, self.store.0, if lean { FEW } else { self.store.1 });
                lut = None;
            }
            // Motion between photos that were steadied another way is of no use any more.
            let old = self.steadied.replace(scene.timeline.clone());
            if old.is_some_and(|o| !Arc::ptr_eq(&o, &scene.timeline) && o.poses.iter().zip(&scene.timeline.poses).any(|(a, b)| a != b)) {
                self.r.clear_flows();
                self.sway += 1;
                self.loading.retain(|k| k.0 != 2);
                self.broken.retain(|k| k.0 != 2);
            }

            if self.size != size {
                // One that does not work is not tried over and over.
                self.size = size;
                if let Err(e) = out.resize(size.0, size.1) {
                    if self.gpu.lost() {
                        return;
                    }
                    self.tell(note, format!("{e:#}"));
                }
            }
            self.collect();
            let p = &scene.project;
            if lut != p.look.lut {
                lut = p.look.lut.clone();
                if let Err(e) = self.r.set_lut(lut.as_deref()) {
                    note(Note::Trouble(format!("{e:#}")));
                }
                self.big = None;
            }
            let mut s = shot(p, &scene.timeline, &scene.analysis, t, aim, compare);
            if lean {
                s.layers.retain(|l| matches!(l.kind, Kind::Base | Kind::Other));
                (s.trail, s.cleanup, s.passing) = (None, 0.0, 0.0);
            }
            // More photos than are kept would take each other's place for ever.
            while s.frames().len() > self.r.photos.room() as usize {
                s.layers.pop();
            }
            if s.trail.is_none() {
                self.r.forget_trail();
                self.small = None;
            }
            held(&link).shown = Some((Shot { layers: s.layers.iter().take(1).cloned().collect(), trail: None, ..s.clone() }, size.0 as f32 / size.1.max(1) as f32));
            let rests = !playing && still.elapsed() >= IDLE;
            let trail = s.trail.as_ref().map_or(vec![], |tr| self.r.trail_needs(tr));
            // Long trails that start from nothing are drawn at once instead, with a pause.
            let smooth = playing && trail.len() + 16 < self.r.photos.room() as usize;
            self.request(&scene, &s, if smooth { &trail } else { &[] }, t, playing, rate, rests && !lean);
            // Standing still waits for the right photos. Playing never waits.
            if !playing {
                self.wait_for(&s);
            }
            if let Some(tr) = s.trail.as_ref().filter(|_| smooth) {
                self.r.draw_trail_from_here(tr);
            } else if let Some(tr) = &s.trail {
                self.trail(tr, &scene.cache);
            }
            let full = rests && !lean && self.big_ready(&s);
            let mut waits = !full && (self.missing(&s) || self.loading.iter().any(|l| l.0 == 1));
            let r = match &mut self.big {
                Some(b) if full => {
                    b.share(&self.r);
                    b
                }
                _ => &mut self.r,
            };
            overlay_on(r, &scene, s.at, size);
            // With none of its photos here yet, the last picture stays up.
            let mut plain = false;
            let mut wrong = None;
            let ready = s.layers.iter().any(|l| l.kind == Kind::Base && r.photos.has(l.frame as u64));
            // The first picture is shown finished. Later ones don't wait for extras just switched on.
            r.eager = !first;
            if ready {
                if first {
                    r.prepare(&s, out.bgra());
                }
                // Another project may have been opened meanwhile, and this is not a picture of it.
                let st = held(&link);
                if st.fresh || st.scene.is_none() {
                    continue;
                }
            }
            if ready {
                first = false;
                let shown = out.show(&mut |to| {
                    r.draw(&s, to);
                });
                wrong = shown.err();
                plain = r.plain;
                // About 15 a second are enough for a phone.
                let (phone, colours) = {
                    let t = self.tap.lock().unwrap();
                    (t.want, t.want_colours)
                };
                if colours || phone && (!playing || self.tapped.1.elapsed() > Duration::from_millis(60)) {
                    let k = 640.0 / size.0.max(size.1) as f32;
                    let small = (((size.0 as f32 * k).round() as u32 & !1).max(2), ((size.1 as f32 * k).round() as u32 & !1).max(2));
                    let old = self.tapped.0.take().filter(|t| (t.width(), t.height()) == small);
                    let t = old.unwrap_or_else(|| {
                        self.gpu.texture(small.0, small.1, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC)
                    });
                    r.draw(&s, &t);
                    if let Ok(p) = r.read_rgb(&t) {
                        let mut tap = self.tap.lock().unwrap();
                        if colours {
                            tap.colours = Some(crate::colour::Histogram::of(&p));
                            tap.want_colours = false;
                        }
                        if phone {
                            tap.picture = Some(p);
                            tap.want = false;
                        }
                    }
                    self.tapped = (Some(t), Instant::now());
                }
            }
            match wrong.map(|e| format!("{e:#}")).or_else(|| self.gpu.trouble()) {
                // Room is made before anybody hears of it.
                Some(_) if self.big.take().is_some() => (self.modest, waits) = (true, true),
                Some(e) if !self.gpu.lost() => self.tell(note, e),
                None if ready => self.told = None,
                _ => {}
            }
            let mut st = held(&link);
            st.now.drawn += ready as u64;
            st.now.sharp = full;
            if let Some(b) = &mut st.bench {
                b.push([begun.elapsed().as_secs_f32() * 1000.0, shown.elapsed().as_secs_f32() * 1000.0]);
            }
            shown = Instant::now();
            // A picture without its extras is drawn again until they are there.
            rested = rests && !plain && !waits;
            #[cfg(test)]
            {
                st.rested = rested;
            }
        }
    }

    fn collect(&mut self) {
        while let Ok(d) = self.done.1.try_recv() {
            self.accept(d);
        }
    }

    fn accept(&mut self, d: Done) {
        let (now, turn, key) = match &d {
            Done::Photo(t, i, _) => (self.turn, *t, (0, *i, 0)),
            Done::Full(t, i, _) => (self.turn, *t, (1, *i, 0)),
            Done::Flow(t, k, _) => (self.sway, *t, (2, k.0, k.1)),
        };
        if turn != now {
            return;
        }
        self.loading.remove(&key);
        match d {
            Done::Photo(_, i, Ok(u)) => {
                self.r.photos.put_upload(&self.gpu, i as u64, &u, &[]);
            }
            Done::Full(_, i, Ok(u)) => {
                // The store may have become another meanwhile.
                if let Some(b) = self.big.as_mut().filter(|b| b.photos.size() == (u.w, u.h)) {
                    b.photos.put_upload(&self.gpu, i as u64, &u, &[]);
                }
            }
            Done::Flow(_, k, Ok(f)) => self.r.put_flow(k, &f),
            _ => {
                self.broken.insert(key);
            }
        }
    }

    /// Starts loading what this picture and the next ones need.
    fn request(&mut self, c: &Scene, s: &Shot, trail: &[usize], t: f64, playing: bool, rate: f32, full: bool) {
        let room = self.r.photos.room() as usize;
        let mut ids = s.frames();
        ids.extend(trail.iter().filter(|i| !ids.contains(i)).collect::<Vec<_>>());
        let mut flows = s.flows();
        let ahead = if playing { 30 } else { 4 };
        for k in 1..ahead {
            let t = t + k as f64 * rate as f64 / 30.0;
            if ids.len() + 8 > room || t > c.timeline.duration() {
                break;
            }
            for l in layers(&c.project, &c.timeline, t, Compare::Off) {
                if !ids.contains(&l.frame) {
                    ids.push(l.frame);
                }
                if let Some(k) = l.warp.map(|w| (w.a, w.b)).filter(|k| !flows.contains(k)) {
                    flows.push(k);
                }
            }
        }
        // The nearest photos are used last, so they are the last to be replaced.
        self.r.photos.touch(ids.iter().map(|i| *i as u64));
        self.r.touch_flows(&flows);
        let limit = rayon::current_num_threads() * 2;
        for i in ids {
            if self.loading.iter().filter(|k| k.0 != 2).count() >= limit {
                break;
            }
            let key = (0, i, 0);
            if !self.r.photos.has(i as u64) && !self.broken.contains(&key) && self.loading.insert(key) {
                let (cache, size) = (c.cache.clone(), self.r.photos.size());
                self.start(move |turn, g, u| Done::Photo(turn, i, preview_image(&cache, i, size).and_then(|p| u.fill(g, &p))));
            }
        }
        // Motion is slow to measure. It runs on its own threads, a few at a time and nearest
        // first, so photos keep loading and playing never stalls: without it, photos fade.
        for k in flows {
            if self.loading.iter().filter(|k| k.0 == 2).count() >= 3 {
                break;
            }
            let key = (2, k.0, k.1);
            if !self.r.has_flow(k) && !self.broken.contains(&key) && self.loading.insert(key) {
                let (cache, tl) = (c.cache.clone(), c.timeline.clone());
                let (tx, turn, link) = (self.done.0.clone(), self.sway, self.link.clone());
                self.flowing.spawn(move || {
                    let _ = tx.send(Done::Flow(turn, k, motion(&cache, &tl, k.0, k.1)));
                    link.1.notify_one();
                });
            }
        }
        let ids = s.frames();
        if full && !self.modest && ids.len() < BIG as usize {
            let Some(f) = c.project.set.files.iter().find(|f| f.width > 0) else { return };
            // Between two photos there are two, so a store for one alone would soon be another.
            let (size, room) = fitting(self.gpu.device.limits().max_texture_dimension_2d, (f.width, f.height), ids.len().max(2) as u32, BIG, BIG_BYTES);
            if size.0 > self.r.photos.size().0 && self.big.as_ref().is_none_or(|b| b.photos.size() != size) {
                // The old store goes before the new one comes.
                self.big = None;
                let mut b = Renderer::new(self.gpu.clone(), size, room);
                if self.gpu.trouble().is_some() {
                    // The picture stays as sharp as the previews are.
                    self.modest = true;
                    return;
                }
                b.eager = true;
                let _ = b.set_lut(c.project.look.lut.as_deref());
                self.big = Some(b);
            }
            let Some(b) = &mut self.big else { return };
            b.photos.touch(ids.iter().map(|i| *i as u64));
            let miss: Vec<usize> = ids.into_iter().filter(|i| !b.photos.has(*i as u64)).collect();
            for i in miss {
                let key = (1, i, 0);
                if !self.broken.contains(&key) && self.loading.insert(key) {
                    let (path, held) = (crate::export::source(&c.project.set, &c.cache, i, true), c.project.set.held(i));
                    self.start(move |turn, g, u| Done::Full(turn, i, std::fs::read(&path).map_err(Into::into).and_then(|b| rgba_held(&b, size, held)).and_then(|p| u.fill(g, &p))));
                }
            }
        }
    }

    fn start(&self, f: impl FnOnce(u64, &Gpu, &Arc<Uploads>) -> Done + Send + 'static) {
        let (tx, turn, gpu, up, link) = (self.done.0.clone(), self.turn, self.gpu.clone(), self.uploads.clone(), self.link.clone());
        rayon::spawn(move || {
            let _ = tx.send(f(turn, &gpu, &up));
            link.1.notify_one();
        });
    }

    fn wait_for(&mut self, s: &Shot) {
        let until = Instant::now() + Duration::from_millis(700);
        loop {
            let photo = s.frames().iter().any(|i| self.loading.contains(&(0, *i, 0)));
            let flow = s.flows().iter().any(|k| self.loading.contains(&(2, k.0, k.1)));
            if !photo && !flow {
                return;
            }
            let Ok(d) = self.done.1.recv_timeout(until.saturating_duration_since(Instant::now())) else { return };
            self.accept(d);
        }
    }

    fn big_ready(&self, s: &Shot) -> bool {
        self.big.as_ref().is_some_and(|b| s.frames().iter().all(|i| b.photos.has(*i as u64)))
    }

    /// Whether something of this picture is still on its way.
    fn missing(&self, s: &Shot) -> bool {
        let photo = |i: &usize| !self.r.photos.has(*i as u64) && !self.broken.contains(&(0, *i, 0));
        let motion = |k: &(usize, usize)| !self.r.has_flow(*k) && !self.broken.contains(&(2, k.0, k.1));
        s.frames().iter().any(photo) || s.flows().iter().any(motion)
    }
}

/// Keeps the last picture in main memory. Used when textures cannot be shared, and in tests.
pub struct Memory {
    gpu: Option<Arc<Gpu>>,
    to: Option<wgpu::Texture>,
    send: Box<dyn FnMut(u32, u32, Vec<u8>) + Send>,
}
impl Memory {
    pub fn new(gpu: Arc<Gpu>, send: impl FnMut(u32, u32, Vec<u8>) + Send + 'static) -> Memory {
        Memory { gpu: Some(gpu), to: None, send: Box::new(send) }
    }
}
impl Output for Memory {
    fn on(&mut self, gpu: Option<&Arc<Gpu>>) {
        (self.gpu, self.to) = (gpu.cloned(), None);
    }
    fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        use wgpu::TextureUsages as U;
        self.to = self.gpu.as_ref().map(|g| g.texture(w, h, wgpu::TextureFormat::Rgba8Unorm, U::RENDER_ATTACHMENT | U::COPY_SRC));
        Ok(())
    }
    fn show(&mut self, draw: &mut dyn FnMut(&wgpu::Texture)) -> Result<()> {
        if let (Some(g), Some(t)) = (&self.gpu, &self.to) {
            draw(t);
            let b = g.read(t, 4)?;
            (self.send)(t.width(), t.height(), b);
        }
        Ok(())
    }
}

#[cfg(windows)]
pub struct Shared {
    gpu: Option<Arc<Gpu>>,
    screen: Option<crate::present::Screen>,
    /// The window may still be reading the old pictures just after a resize.
    old: Option<crate::present::Screen>,
    size: (u32, u32),
    /// Told the handle and size of every new picture.
    send: Box<dyn FnMut(usize, u32, u32) + Send>,
}
#[cfg(windows)]
impl Shared {
    pub fn new(gpu: Arc<Gpu>, send: impl FnMut(usize, u32, u32) + Send + 'static) -> Shared {
        Shared { gpu: Some(gpu), screen: None, old: None, size: (0, 0), send: Box::new(send) }
    }
}
#[cfg(windows)]
impl Output for Shared {
    fn on(&mut self, gpu: Option<&Arc<Gpu>>) {
        (self.gpu, self.screen, self.old) = (gpu.cloned(), None, None);
    }
    fn bgra(&self) -> bool {
        true
    }
    fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        let gpu = self.gpu.clone().ok_or_else(|| anyhow::anyhow!("no graphics card"))?;
        self.old = self.screen.replace(crate::present::Screen::new(gpu, w, h)?);
        self.size = (w, h);
        Ok(())
    }
    fn show(&mut self, draw: &mut dyn FnMut(&wgpu::Texture)) -> Result<()> {
        if let Some(s) = &mut self.screen {
            let h = s.show(|t| draw(t))?;
            (self.send)(h, self.size.0, self.size.1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
