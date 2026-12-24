//! The live preview: its own thread that plays, scrubs, records moves and draws.

use crate::export::{motion, preview_image, rgba};
use crate::flow::Flow;
use crate::ingest::Analysis;
use crate::overlay;
use crate::project::{Project, Projection, Sample};
use crate::render::{shot, Compare, Gpu, Pool, Renderer, Shot, Upload, Uploads};
use crate::timeline::{Camera, Timeline};
use anyhow::Result;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Where finished pictures go: a shared texture, a phone surface, or plain memory.
pub trait Output: Send {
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
    rec: Option<Vec<Sample>>,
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
    link: Arc<(Mutex<State>, Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Viewer {
    /// `size` is the size of the photos kept on the graphics card, `room` how many.
    pub fn new(gpu: Arc<Gpu>, out: Box<dyn Output>, size: (u32, u32), room: u32, note: impl Fn(Note) + Send + 'static) -> Viewer {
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
        };
        let link = Arc::new((Mutex::new(st), Condvar::new()));
        let l = link.clone();
        let tap: Arc<Mutex<Tap>> = Default::default();
        let t = tap.clone();
        let thread = std::thread::Builder::new().name("preview".into()).spawn(move || Painter::new(gpu, out, l, size, room, t).run(&note)).unwrap();
        Viewer { tap, link, thread: Some(thread) }
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut s = self.link.0.lock().unwrap();
        let r = f(&mut s);
        self.link.1.notify_one();
        r
    }

    /// Called at every screen refresh.
    pub fn tick(&self) {
        self.with(|s| s.tick = true);
    }
    pub fn status(&self) -> Status {
        self.link.0.lock().unwrap().now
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
        let s = self.link.0.lock().unwrap();
        let (shot, aspect) = s.shown.as_ref()?;
        shot.point_at(x, y, *aspect)
    }

    /// Where each direction shows on the preview, 0 to 1 across and down, if it does.
    pub fn screen_of(&self, at: &[[f32; 2]]) -> Vec<Option<[f32; 2]>> {
        let s = self.link.0.lock().unwrap();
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
            r
        })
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
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

enum Done {
    Photo(u64, usize, Result<Upload>),
    Full(u64, usize, Result<Upload>),
    Flow(u64, (usize, usize), Result<Flow>),
}

struct Painter {
    gpu: Arc<Gpu>,
    out: Box<dyn Output>,
    link: Arc<(Mutex<State>, Condvar)>,
    tap: Arc<Mutex<Tap>>,
    flowing: rayon::ThreadPool,
    tapped: (Option<wgpu::Texture>, Instant),
    r: Renderer,
    /// Full-size photos, for a sharp picture while standing still.
    big: Option<Renderer>,
    small: Option<Pool>,
    uploads: Arc<Uploads>,
    done: (Sender<Done>, Receiver<Done>),
    loading: HashSet<(u8, usize, usize)>,
    /// Photos that could not be loaded. Not asked for again.
    broken: HashSet<(u8, usize, usize)>,
    /// Answers for an older scene are thrown away.
    turn: u64,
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

/// Puts the clock and the moon on the picture, where there are any.
fn overlay_on(r: &mut Renderer, c: &Scene, at: f32, size: (u32, u32)) {
    let p = &c.project;
    if p.view.projection == Projection::Full {
        return r.set_overlay(0, || (1, 1, vec![0; 4]));
    }
    let f = overlay::facts(p, &c.analysis, c.timeline.duration(), at);
    r.set_overlay(overlay::key(&p.fx, &f, size.0, size.1), || overlay::draw(&p.fx, &f, size.0, size.1));
}

fn renderer(gpu: &Arc<Gpu>, size: (u32, u32), room: u32) -> Renderer {
    let mut r = Renderer::new(gpu.clone(), size, room);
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

impl Painter {
    fn new(gpu: Arc<Gpu>, out: Box<dyn Output>, link: Arc<(Mutex<State>, Condvar)>, size: (u32, u32), room: u32, tap: Arc<Mutex<Tap>>) -> Painter {
        Painter {
            r: renderer(&gpu, size, room),
            gpu,
            out,
            link,
            tap,
            flowing: rayon::ThreadPoolBuilder::new().num_threads(3).thread_name(|i| format!("motion {i}")).build().expect("threads"),
            tapped: (None, Instant::now()),
            big: None,
            small: None,
            uploads: Default::default(),
            done: channel(),
            loading: HashSet::new(),
            broken: HashSet::new(),
            turn: 0,
            size: (0, 0),
            store: (size, room),
            lean: false,
            speaker: Default::default(),
        }
    }

    /// Draws what a project shows first, just as it will when it is opened again.
    fn farewell(&mut self, c: &Scene, to: &std::path::Path) -> Result<()> {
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
        let bgra = self.out.bgra();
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

    fn run(mut self, note: &dyn Fn(Note)) {
        let mut last = Instant::now();
        let mut moving = false;
        let mut shown = Instant::now();
        let mut still = Instant::now();
        let mut sharp = false;
        let mut lut = None;
        // Nothing of this project has been shown yet.
        let mut first = true;
        loop {
            let begun;
            let (scene, aim, t, size, compare, playing, rate, lean);
            {
                let (m, c) = (&self.link.0, &self.link.1);
                let mut s = m.lock().unwrap();
                let mut waited = false;
                while !s.quit && !waited {
                    // The first picture of a project waits for its size, so it comes only once.
                    let early = if s.asked || s.scene.is_none() { Duration::ZERO } else { UNASKED.saturating_sub(s.since.elapsed()) };
                    if !early.is_zero() {
                        s = c.wait_timeout(s, early).unwrap().0;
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
                        s = c.wait_timeout(s, left).unwrap().0;
                    } else if s.scene.is_some() && !sharp && !s.now.playing {
                        let r = c.wait_timeout(s, IDLE.saturating_sub(still.elapsed()).max(Duration::from_millis(4))).unwrap();
                        s = r.0;
                        waited = still.elapsed() >= IDLE;
                    } else {
                        s = c.wait(s).unwrap();
                    }
                }
                if s.scene.is_none() || s.quit {
                    self.speaker.stop();
                    self.speaker.song(None);
                    if let Some((c, to)) = s.farewell.take() {
                        drop(s);
                        // Only a convenience, so a failure is not worth a word.
                        if self.farewell(&c, &to).is_ok() {
                            note(Note::Farewell);
                        }
                        lut = c.project.look.lut.clone();
                        continue;
                    }
                }
                if s.quit {
                    return;
                }
                begun = Instant::now();
                if s.dirty {
                    still = begun;
                    sharp = false;
                }
                s.dirty = false;
                s.tick = false;
                if std::mem::take(&mut s.fresh) {
                    first = true;
                    self.turn += 1;
                    self.loading.clear();
                    self.broken.clear();
                    self.r.photos.clear();
                    self.r.clear_flows();
                    self.big = None;
                    self.small = None;
                }
                let Some(sc) = s.scene.clone() else {
                    s.now = Status { rate: s.now.rate, drawn: s.now.drawn, ..Default::default() };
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
                // The first picture after pressing play belongs to the old position.
                if s.now.playing && !s.now.waiting && std::mem::replace(&mut moving, true) {
                    s.now.t += begun.duration_since(last).as_secs_f64().min(0.1) * s.now.rate as f64;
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
                    r.push(Sample { f, yaw: cam.yaw, pitch: cam.pitch, roll: cam.roll, fov: cam.fov, rate: rate_now });
                }
                if !s.now.playing {
                    if let Some(r) = s.rec.take() {
                        s.aim = None;
                        s.dirty = true;
                        note(Note::Recorded(r));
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

            if self.lean != lean {
                self.lean = lean;
                // The old store goes before the new one comes.
                self.r = Renderer::new(self.gpu.clone(), (1, 1), 1);
                self.r = renderer(&self.gpu, self.store.0, if lean { FEW } else { self.store.1 });
                (self.big, self.small, lut) = (None, None, None);
                self.turn += 1;
                self.loading.clear();
            }

            if self.size != size {
                if let Err(e) = self.out.resize(size.0, size.1) {
                    note(Note::Trouble(format!("{e:#}")));
                    continue;
                }
                self.size = size;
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
                s.trail = None;
            }
            self.link.0.lock().unwrap().shown = Some((Shot { layers: s.layers.iter().take(1).cloned().collect(), trail: None, ..s.clone() }, size.0 as f32 / size.1.max(1) as f32));
            let want_sharp = !playing && !lean && still.elapsed() >= IDLE;
            let trail = s.trail.as_ref().map_or(vec![], |tr| self.r.trail_needs(tr));
            // Long trails that start from nothing are drawn at once instead, with a pause.
            let smooth = playing && trail.len() + 16 < self.r.photos.room() as usize;
            self.request(&scene, &s, if smooth { &trail } else { &[] }, t, playing, rate, want_sharp);
            // Standing still waits for the right photos. Playing never waits.
            if !playing {
                self.wait_for(&s);
            }
            if let Some(tr) = s.trail.as_ref().filter(|_| smooth) {
                self.r.draw_trail_from_here(tr);
            } else if let Some(tr) = &s.trail {
                self.trail(tr, &scene.cache);
            }
            let full = want_sharp && self.big_ready(&s);
            let r = if full { self.big.as_mut().unwrap() } else { &mut self.r };
            overlay_on(r, &scene, s.at, size);
            // With none of its photos here yet, the last picture stays up.
            let mut plain = false;
            let ready = s.layers.iter().any(|l| l.kind == shot_base() && r.photos.has(l.frame as u64));
            // The first picture is shown finished. Later ones don't wait for extras just switched on.
            r.eager = !first;
            if ready {
                if first {
                    r.prepare(&s, self.out.bgra());
                }
                // Another project may have been opened meanwhile, and this is not a picture of it.
                let st = self.link.0.lock().unwrap();
                if st.fresh || st.scene.is_none() {
                    continue;
                }
            }
            if ready {
                first = false;
                if let Err(e) = self.out.show(&mut |to| {
                    r.draw(&s, to);
                }) {
                    note(Note::Trouble(format!("{e:#}")));
                }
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
            let mut st = self.link.0.lock().unwrap();
            st.now.drawn += ready as u64;
            st.now.sharp = full;
            if let Some(b) = &mut st.bench {
                b.push([begun.elapsed().as_secs_f32() * 1000.0, shown.elapsed().as_secs_f32() * 1000.0]);
            }
            shown = Instant::now();
            // A picture without its extras is drawn again until they are there.
            sharp = !plain && (full || (want_sharp && !self.loading.iter().any(|l| l.0 == 1)));
        }
    }

    fn collect(&mut self) {
        while let Ok(d) = self.done.1.try_recv() {
            self.accept(d);
        }
    }

    fn accept(&mut self, d: Done) {
        let (turn, key) = match &d {
            Done::Photo(t, i, _) => (*t, (0, *i, 0)),
            Done::Full(t, i, _) => (*t, (1, *i, 0)),
            Done::Flow(t, k, _) => (*t, (2, k.0, k.1)),
        };
        if turn != self.turn {
            return;
        }
        self.loading.remove(&key);
        match d {
            Done::Photo(_, i, Ok(u)) => {
                self.r.photos.put_upload(&self.gpu, i as u64, &u, &[]);
            }
            Done::Full(_, i, Ok(u)) => {
                if let Some(b) = &mut self.big {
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
            let n = shot(&c.project, &c.timeline, &c.analysis, t, None, Compare::Off);
            ids.extend(n.frames().into_iter().filter(|i| !ids.contains(i)).collect::<Vec<_>>());
            flows.extend(n.flows().into_iter().filter(|i| !flows.contains(i)).collect::<Vec<_>>());
        }
        // The nearest photos are used last, so they are the last to be replaced.
        self.r.photos.touch(ids.iter().map(|i| *i as u64));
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
                let (tx, turn, link) = (self.done.0.clone(), self.turn, self.link.clone());
                self.flowing.spawn(move || {
                    let _ = tx.send(Done::Flow(turn, k, motion(&cache, &tl, k.0, k.1)));
                    link.1.notify_one();
                });
            }
        }
        let ids = s.frames();
        if full && ids.len() < BIG as usize && s.flows().is_empty() && s.trail.is_none() {
            let Some(f) = c.project.set.files.get(ids[0]).or(c.project.set.files.first()) else { return };
            let size = (f.width, f.height);
            if size.0 as usize > self.r.photos.size().0 as usize && self.big.as_ref().is_none_or(|b| b.photos.size() != size) {
                let mut b = Renderer::new(self.gpu.clone(), size, BIG);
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
                    let path = crate::export::source(&c.project.set, &c.cache, i, true);
                    self.start(move |turn, g, u| Done::Full(turn, i, std::fs::read(&path).map_err(Into::into).and_then(|b| rgba(&b, size)).and_then(|p| u.fill(g, &p))));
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
        self.big.as_ref().is_some_and(|b| s.trail.is_none() && s.flows().is_empty() && s.frames().iter().all(|i| b.photos.has(*i as u64)))
    }
}

fn shot_base() -> crate::render::Kind {
    crate::render::Kind::Base
}

/// Keeps the last picture in main memory. Used when textures cannot be shared, and in tests.
pub struct Memory {
    gpu: Arc<Gpu>,
    to: Option<wgpu::Texture>,
    send: Box<dyn FnMut(u32, u32, Vec<u8>) + Send>,
}
impl Memory {
    pub fn new(gpu: Arc<Gpu>, send: impl FnMut(u32, u32, Vec<u8>) + Send + 'static) -> Memory {
        Memory { gpu, to: None, send: Box::new(send) }
    }
}
impl Output for Memory {
    fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        use wgpu::TextureUsages as U;
        self.to = Some(self.gpu.texture(w, h, wgpu::TextureFormat::Rgba8Unorm, U::RENDER_ATTACHMENT | U::COPY_SRC));
        Ok(())
    }
    fn show(&mut self, draw: &mut dyn FnMut(&wgpu::Texture)) -> Result<()> {
        if let Some(t) = &self.to {
            draw(t);
            let b = self.gpu.read(t, 4)?;
            (self.send)(t.width(), t.height(), b);
        }
        Ok(())
    }
}

#[cfg(windows)]
pub struct Shared {
    gpu: Arc<Gpu>,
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
        Shared { gpu, screen: None, old: None, size: (0, 0), send: Box::new(send) }
    }
}
#[cfg(windows)]
impl Output for Shared {
    fn bgra(&self) -> bool {
        true
    }
    fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        self.old = self.screen.replace(crate::present::Screen::new(self.gpu.clone(), w, h)?);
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
