//! One running app: the open project, background work, and the commands the screens send.
//! Commands and answers are JSON, so every platform uses the same small interface.

use crate::align::{Anchor, Match, WEAK};
use crate::awake::Awake;
use crate::catalog::{self, SetInfo};
use crate::export::{self, Preset};
use crate::ingest::{self, Analysis, Step};
use crate::project::{History, Key, Project, Sample, Take};
use crate::remote::{Desk, Remote, Said, Steer, Told};
use crate::render::{Compare, Gpu};
use crate::rot::Pose;
use crate::timeline::{short, speed_at, Camera, Kept, Timeline};
use crate::viewer::{Note, Output, Scene, Viewer};
use crate::{analyze, tools};
use anyhow::{bail, Context, Result};
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;

struct Open {
    /// Folder of this project: `project.json`, `cache/`.
    dir: PathBuf,
    history: History,
    analysis: Arc<Analysis>,
    timeline: Result<Arc<Timeline>, String>,
    kept: Kept,
    cancel: Arc<AtomicBool>,
    /// Still reading or copying.
    busy: bool,
    /// The thread that reads or copies.
    reading: Option<std::thread::JoinHandle<()>>,
    unsaved: bool,
    /// Held while it is open, so a second window can't write over this edit.
    _lock: Option<std::fs::File>,
    /// Photos on a card that is gone are left out instead of waited for.
    go_on: bool,
    /// The anchor the matches belong to, or are being worked out for.
    anchor: Anchor,
    /// Steps of the edit may be from before all photos were read or the song was heard.
    early: bool,
    /// How many threads are working matches out.
    aligning: usize,
    /// The song that was looked for last, and whether it is there.
    song: Option<(String, bool)>,
}

impl Open {
    fn timeline(&self) -> Result<&Arc<Timeline>> {
        self.timeline.as_ref().map_err(|e| anyhow::anyhow!("{e}"))
    }
    /// Photos in the section that still need the user's decision.
    fn review(&self) -> Vec<u32> {
        let Ok(t) = &self.timeline else { return vec![] };
        let p = &self.history.now;
        (p.section[0]..p.section[1].min(t.verdicts.len() as u32))
            .filter(|i| matches!(t.verdicts[*i as usize], analyze::Verdict::Review { .. }) && !p.decisions.contains_key(i))
            .collect()
    }
    /// Reading is over. A song chosen while photos were still coming knew only some of them.
    fn all_read(&mut self) {
        (self.busy, self.early) = (false, true);
        self.song_lane();
    }
    /// Makes the Timing lane again when it is left to the song. That is no step of its own.
    fn song_lane(&mut self) {
        let p = &mut self.history.now;
        if let Some(t) = Some(&*p).filter(|p| p.music.follow).and_then(|p| tools::song_lane(p, &self.analysis).ok()) {
            p.speed = t;
        }
    }
}

/// Whether the song asks for the same Timing lane in both.
fn same_song(p: &Project, q: &Project) -> bool {
    // Moves only count when one brings its own speed.
    let own = |p: &Project| p.takes.iter().any(|t| t.enabled && t.use_speed);
    let alike = |a: &Take, b: &Take| (a.enabled, a.use_speed, a.join, a.adjust.trim, a.adjust.shift) == (b.enabled, b.use_speed, b.join, b.adjust.trim, b.adjust.shift) && Arc::ptr_eq(&a.samples, &b.samples);
    let moves = !own(p) && !own(q) || p.takes.len() == q.takes.len() && p.takes.iter().zip(&q.takes).all(|(a, b)| alike(a, b));
    moves && p.music == q.music && p.pace == q.pace && p.section == q.section && p.decisions == q.decisions && p.threshold == q.threshold && p.gaps == q.gaps
}

/// Whether a recording can be a move. Within one photo there is nothing to move over.
fn far_enough(v: &[Sample]) -> bool {
    v.len() > 2 && v[v.len() - 1].f - v[0].f >= 1.0
}

/// The project a helper began with, and how to tell that it is still the one that is open.
struct Began {
    project: Project,
    analysis: Arc<Analysis>,
    timeline: Arc<Timeline>,
    cache: PathBuf,
    open: Arc<AtomicBool>,
}

pub struct Studio(Arc<Inner>);

struct Inner {
    root: PathBuf,
    graphics: Arc<crate::render::Graphics>,
    viewer: Viewer,
    emit: Emit,
    sets: Mutex<Vec<SetInfo>>,
    open: Mutex<Option<Open>>,
    /// Held while a project is written, so a late save can't bring back a deleted one.
    saving: Mutex<()>,
    /// The last try at saving failed, and the user was told.
    unsaveable: AtomicBool,
    /// The thread that read the photos of the project before this one. It may need a moment to end.
    leaving: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Found sets that wait for their strip of small pictures, and whether someone makes them.
    strips: Mutex<(VecDeque<SetInfo>, bool)>,
    /// Whether photos lie on a camera's card. Tests answer this themselves.
    card: Mutex<fn(&Path) -> bool>,
    remote: Mutex<Option<Remote>>,
    outside: Mutex<Outside>,
    /// Another program is in front, and what a controller does is meant for that one.
    away: AtomicBool,
    /// The sky of every photo, kept for the sky strip.
    dome: Mutex<Option<(u64, Arc<tools::SkyDome>)>>,
    export: Mutex<Option<Arc<AtomicBool>>>,
    /// A video being turned into photos.
    importing: Mutex<Option<Arc<AtomicBool>>>,
    /// The AI in-betweener, when it is there.
    maker: Mutex<Option<crate::ai::Maker>>,
    ai: Mutex<AiWork>,
    /// One AI picture is made at a time, by the background or by an export.
    making: Mutex<()>,
    /// The song last read, for finding its beats in other ways.
    song: Mutex<Option<(String, Arc<crate::audio::Rises>)>>,
    listening: AtomicBool,
    me: OnceLock<Weak<Inner>>,
    quit: AtomicBool,
}

/// What is steered from outside the window: by a linked phone, by turning the phone the app runs
/// on, or with a controller.
#[derive(Default)]
struct Outside {
    steer: Steer,
    /// The view it was turned to last, and when.
    turned: Option<(Camera, Instant)>,
    /// When the window was last told.
    told: Option<Instant>,
    /// A linked phone began the recording.
    recording: bool,
    /// The photo that was shown when a phone last said something.
    word: f32,
    /// When the last phone went.
    left: Option<Instant>,
}

/// A view turned from outside is kept once it rests for this long.
const RESTS: Duration = Duration::from_millis(600);
/// A phone that lost the network for a moment goes on where it was.
const COMES_BACK: Duration = Duration::from_secs(5);

/// AI pictures being made in the background.
#[derive(Default)]
struct AiWork {
    running: bool,
    /// Which run is the current one. A run left over from a closed timelapse changes nothing.
    run: u64,
    stop: Arc<AtomicBool>,
    /// Pictures that could not be made, not tried again while this timelapse is open.
    failed: HashSet<usize>,
    /// What was still wanted when stopped. It starts again once that changes.
    stopped_at: Option<Vec<usize>>,
}

fn arg<T: DeserializeOwned>(v: &Value, k: &str) -> Result<T> {
    serde_json::from_value(v.get(k).cloned().unwrap_or(Value::Null)).with_context(|| format!("bad value for {k}"))
}

/// Values that are one choice with its own settings. They are replaced, not mixed.
const WHOLE: [&str; 2] = ["pace", "anchor"];

/// Applies a change. In lists by number, such as decisions, `null` removes an entry.
pub fn patch(a: &mut Value, b: Value) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                if v.is_null() && k.chars().all(|c| c.is_ascii_digit()) {
                    a.remove(&k);
                } else if WHOLE.contains(&k.as_str()) {
                    a.insert(k, v);
                } else {
                    patch(a.entry(k).or_insert(Value::Null), v);
                }
            }
        }
        (a, b) => *a = b,
    }
}

impl Studio {
    /// `root` holds projects and copies. The preview runs on `near`, exports on `gpu`.
    /// `photo` and `room` size the preview store.
    pub fn new(root: PathBuf, near: Arc<Gpu>, gpu: Arc<Gpu>, out: Box<dyn Output>, photo: (u32, u32), room: u32, emit: Emit) -> Studio {
        let late: Arc<Mutex<std::sync::Weak<Inner>>> = Default::default();
        let (l, e) = (late.clone(), emit.clone());
        // The same card is opened again together.
        let one = Arc::ptr_eq(&near, &gpu);
        let graphics = crate::render::Graphics::of(gpu);
        let near = if one { graphics.clone() } else { crate::render::Graphics::of(near) };
        let viewer = Viewer::new(near, out, photo, room, move |n| match n {
            Note::Farewell => e(json!({"event": "projects"})),
            Note::Trouble(m) => e(json!({"event": "trouble", "message": m})),
            Note::Recorded(s) => {
                // Not on the preview thread, because adding the take talks to the viewer.
                let l = l.clone();
                std::thread::spawn(move || {
                    let i = l.lock().unwrap().upgrade();
                    if let Some(i) = i {
                        i.recorded();
                        i.add_take(s, None);
                    }
                });
            }
        });
        let maker = crate::ai::tool().map(|t| crate::ai::rife(t, &root));
        // Not waited for, as it may be on a drive that has to wake up.
        let notes = root.join(HALVES);
        std::thread::spawn(move || export::sweep(&notes));
        let i = Arc::new(Inner {
            root,
            graphics,
            viewer,
            emit,
            sets: Default::default(),
            open: Default::default(),
            saving: Default::default(),
            unsaveable: Default::default(),
            leaving: Default::default(),
            strips: Default::default(),
            card: Mutex::new(on_card),
            remote: Default::default(),
            outside: Default::default(),
            away: Default::default(),
            dome: Default::default(),
            export: Default::default(),
            importing: Default::default(),
            maker: Mutex::new(maker),
            ai: Default::default(),
            making: Default::default(),
            song: Default::default(),
            listening: Default::default(),
            me: OnceLock::new(),
            quit: AtomicBool::new(false),
        });
        let _ = i.me.set(Arc::downgrade(&i));
        *late.lock().unwrap() = Arc::downgrade(&i);
        let w = Arc::downgrade(&i);
        std::thread::Builder::new().name("controller".into()).spawn(move || pad_loop(w)).ok();
        let me = i.clone();
        std::thread::spawn(move || me.tidy_imports());
        let w = Arc::downgrade(&i);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(700));
            match w.upgrade() {
                Some(i) if !i.quit.load(Ordering::Relaxed) => {
                    i.tend();
                    i.keep_saved();
                }
                _ => return,
            }
        });
        Studio(i)
    }

    pub fn viewer(&self) -> &Viewer {
        &self.0.viewer
    }

    /// Asks all that takes long to end, because the app is closing. Commands that wait for it come
    /// back soon after.
    pub fn hush(&self) {
        let i = &self.0;
        i.quit.store(true, Ordering::Relaxed);
        i.ai.lock().unwrap_or_else(|e| e.into_inner()).stop.store(true, Ordering::Relaxed);
        for work in [&i.export, &i.importing] {
            if let Some(stop) = work.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                stop.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Uses this in-betweener instead of the one found at start, or none.
    pub fn with_maker(&self, m: Option<crate::ai::Maker>) {
        *self.0.maker.lock().unwrap() = m;
        let _ = self.0.refresh(false);
    }

    /// Runs one command, for example `{"op":"play","on":true}`.
    pub fn call(&self, text: &str) -> String {
        match serde_json::from_str::<Value>(text).map_err(Into::into).and_then(|v| self.0.run(&v)) {
            Ok(v) => json!({"ok": v}),
            Err(e) => json!({"error": format!("{e:#}")}),
        }
        .to_string()
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        if let Some(c) = self.0.export.lock().unwrap().as_ref() {
            c.store(true, Ordering::Relaxed);
        }
        // The phone link talks to us, so it ends first.
        let r = self.0.remote.lock().unwrap().take();
        drop(r);
        if let Some(c) = self.0.importing.lock().unwrap().as_ref() {
            c.store(true, Ordering::Relaxed);
        }
        let _ = self.0.close(true);
        self.0.quit.store(true, Ordering::Relaxed);
        // Halves of videos and of photo folders are taken away by those who made them.
        let end = Instant::now() + Duration::from_secs(4);
        while (self.0.export.lock().unwrap().is_some() || self.0.importing.lock().unwrap().is_some()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

impl Inner {
    fn run(self: &Arc<Self>, v: &Value) -> Result<Value> {
        let op: String = arg(v, "op")?;
        match op.as_str() {
            // Drawing the mount's outline: a spot of the preview to a corner, corners to spots.
            "point_at" => return Ok(json!(self.viewer.point_at(arg(v, "x")?, arg(v, "y")?))),
            "outline_spots" => {
                let corners = self.with(|o| Ok(o.history.now.fx.mount_outline.clone()))?;
                return Ok(json!(self.viewer.screen_of(&corners)));
            }
            "overlay_boxes" => {
                let (w, h): (u32, u32) = (arg(v, "w")?, arg(v, "h")?);
                let at = self.viewer.status().photo;
                let [c, m, i] = self.with(|o| {
                    let p = &o.history.now;
                    let f = crate::overlay::facts(p, &o.analysis, o.timeline()?.duration(), at);
                    Ok(crate::overlay::boxes(&p.fx, &f, w.clamp(16, 8192), h.clamp(16, 8192)))
                })?;
                return Ok(json!({"clock": c, "moon": m, "info": i}));
            }
            "fonts" => return Ok(json!(crate::overlay::fonts().into_iter().map(|(n, p)| json!({"name": n, "path": p})).collect::<Vec<_>>())),
            "info" => return Ok(json!({"gpu": self.graphics.name, "backend": format!("{:?}", self.graphics.backend), "root": self.root})),
            "scan" => {
                let dirs: Vec<PathBuf> = arg(v, "folders")?;
                self.strips.lock().unwrap().0.clear();
                let nothing = |me: &Arc<Inner>| me.emit(json!({"event": "sets", "sets": [], "clips": [], "others": {}}));
                self.work(nothing, move |me| {
                    let (s, others) = catalog::look(&dirs);
                    let list: Vec<Value> = s.iter().map(|s| me.set_model(s)).collect();
                    let made = me.import_folders(None);
                    let clips: Vec<Result<Value>> = catalog::clips(&dirs).iter().map(|p| me.clip_model(p, &made)).collect();
                    // Recordings that broke off, as with an empty battery. They can't be read, but are told of.
                    let cut_off = clips.iter().filter(|c| c.as_ref().is_err_and(|e| e.is::<crate::osv::CutOff>())).count();
                    let clips: Vec<Value> = clips.into_iter().flatten().collect();
                    me.find_again(&s);
                    *me.sets.lock().unwrap() = s;
                    me.emit(json!({"event": "sets", "sets": list, "clips": clips, "others": others, "cut_off": cut_off}));
                });
            }
            "import_video" => {
                let (path, every): (PathBuf, u32) = (arg(v, "path")?, arg(v, "every")?);
                let photos = v.get("to").and_then(Value::as_str).filter(|t| !t.is_empty()).map_or_else(|| self.root.join("photos"), PathBuf::from);
                let interval = v.get("interval_s").and_then(Value::as_f64);
                self.imports_go_to(&photos);
                let stop = Arc::new(AtomicBool::new(false));
                {
                    let mut g = self.importing.lock().unwrap();
                    if g.is_some() {
                        bail!("A video is already being read.");
                    }
                    *g = Some(stop.clone());
                }
                let crashed = |me: &Arc<Inner>| {
                    *me.importing.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    me.emit(json!({"event": "import_video", "state": "cancelled"}));
                };
                self.work(crashed, move |me| {
                    let _awake = Awake::now();
                    let mut told = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
                    let mut progress = |n, total| {
                        if told.elapsed() > Duration::from_millis(100) {
                            told = Instant::now();
                            me.emit(json!({"event": "import_video", "state": "running", "done": n, "total": total}));
                        }
                    };
                    let r = if crate::osv::is_clip(&path) {
                        crate::osv::MfSource::open(&path, interval).and_then(|mut src| crate::osv::to_photos(&mut src, every, crate::osv::OUT, &photos, &me.root.join("lenses"), me.gpu()?, &stop, &mut progress))
                    } else {
                        crate::video_in::to_photos(&path, every, &photos, &stop, &mut progress)
                    };
                    *me.importing.lock().unwrap() = None;
                    match r {
                        Ok(i) => {
                            // A project at once, so the photos are found again whenever that is.
                            for set in catalog::scan(std::slice::from_ref(&i.dir)) {
                                if let Err(e) = me.keep(set) {
                                    me.emit(json!({"event": "trouble", "message": format!("{e:#}")}));
                                }
                            }
                            // A phone's own copy of a video from another app has served.
                            if path.starts_with(me.root.join("picked")) {
                                let _ = std::fs::remove_file(&path);
                                let _ = path.parent().map(std::fs::remove_dir);
                            }
                            me.emit(json!({"event": "projects"}));
                            me.emit(json!({"event": "import_video", "state": "done", "folder": i.dir, "made": i.made, "wanted": i.wanted, "dim": i.dim}));
                        }
                        Err(_) if stop.load(Ordering::Relaxed) => me.emit(json!({"event": "import_video", "state": "cancelled"})),
                        Err(e) => me.emit(json!({"event": "import_video", "state": "failed", "message": format!("{e:#}")})),
                    }
                });
            }
            "video_info" => {
                let path = arg::<PathBuf>(v, "path")?;
                let to = v.get("to").and_then(Value::as_str).filter(|t| !t.is_empty()).map_or_else(|| self.root.join("photos"), PathBuf::from);
                let free = crate::tools::free_bytes(&to);
                if crate::osv::is_clip(&path) {
                    let c = crate::osv::read(&path)?;
                    crate::osv::check(&c)?;
                    let (w, h) = crate::osv::OUT;
                    let i = json!({
                        "kind": "osv", "frames": c.frames, "fps": 1.0 / c.interval_s.max(1e-6), "w": w, "h": h, "interval_s": c.interval_s, "guessed": c.guessed,
                        "start": crate::osv::start_text(&c), "bytes_per_photo": crate::osv::BYTES_PER_PHOTO, "free": free,
                    });
                    return Ok(with_imported(i, &path, crate::osv::stamp(&c), &self.import_folders(Some(to))));
                }
                let i = crate::video_in::info(&path)?;
                let stamp = crate::video_in::stamp(&path, &i);
                let mut i = json!(i);
                i["kind"] = json!("video");
                i["free"] = json!(free);
                return Ok(with_imported(i, &path, stamp, &self.import_folders(Some(to))));
            }
            "media" => {
                #[cfg(target_os = "linux")]
                return Ok(json!({"ready": crate::ffmpeg::ready(), "install": crate::ffmpeg::install()}));
                #[cfg(not(target_os = "linux"))]
                return Ok(json!({"ready": true, "install": null}));
            }
            "import_video_stop" => {
                if let Some(s) = self.importing.lock().unwrap().as_ref() {
                    s.store(true, Ordering::Relaxed);
                }
            }
            "strip" => {
                let set = self.set(&arg::<String>(v, "set")?)?;
                let mut g = self.strips.lock().unwrap();
                g.0.push_back(set);
                // One at a time: a folder of holiday pictures can hold hundreds of sets.
                if !std::mem::replace(&mut g.1, true) {
                    self.work(|me| me.strips.lock().unwrap().1 = false, |me| loop {
                        let next = {
                            let mut g = me.strips.lock().unwrap();
                            let next = g.0.pop_front();
                            g.1 = next.is_some();
                            next
                        };
                        let Some(set) = next else { return };
                        let files = tools::strip_thumbs(&set, &me.root.join("strips").join(&set.id), 8);
                        me.emit(json!({"event": "strip", "set": set.id, "files": files}));
                    });
                }
            }
            "projects" => return Ok(Value::Array(self.projects())),
            "delete_project" => self.delete(&arg::<String>(v, "id")?, v.get("copies") == Some(&Value::Bool(true)))?,
            "duplicate_project" => return Ok(json!(self.duplicate(&arg::<String>(v, "id")?)?)),
            "open" => {
                let home = self.root.join("projects");
                let take = v.get("move").and_then(Value::as_bool).unwrap_or(false);
                let (p, name) = if v.get("set").is_some() {
                    let set = self.set(&arg::<String>(v, "set")?)?;
                    let name = set.id.clone();
                    let to = v.get("to").and_then(Value::as_str).filter(|t| !t.is_empty()).map(PathBuf::from);
                    // Moving or choosing a folder means copying.
                    let copy = v.get("copy").and_then(Value::as_bool).unwrap_or_else(|| take || to.is_some() || self.is_card(&set.files[0].path));
                    let at = home.join(&set.id).join("project.json");
                    let mut p = match Project::saved(&at).then(|| Project::load(&at)) {
                        // An edit from before goes on with the photos just found, not with its own copies.
                        Some(Ok(p)) => p.found_at(set.files.into_iter().map(|f| f.path).collect()),
                        Some(Err(e)) if e.to_string() == crate::project::DAMAGED => {
                            // Kept beside the new one, as somebody may still get something out of it.
                            let _ = std::fs::rename(&at, at.with_extension("damaged"));
                            let _ = std::fs::remove_file(at.with_extension("bak"));
                            self.emit(json!({"event": "trouble", "message": "The edit of this timelapse was damaged, so it begins anew."}));
                            Project::new(set)
                        }
                        Some(Err(e)) => return Err(e),
                        None => Project::new(set),
                    };
                    p.copying_to = copy.then(|| to.unwrap_or_else(|| self.root.join("photos")));
                    (p, name)
                } else {
                    // Its photos are used where they are, unless copying them was cut short.
                    let name: String = arg(v, "project")?;
                    (Project::load(&home.join(folder_name(&name)?).join("project.json"))?, name)
                };
                self.open(p, &name, take)?;
            }
            "close" => self.close(v.get("anyway") == Some(&Value::Bool(true)))?,
            "without_card" => self.with(|o| {
                o.go_on = true;
                Ok(())
            })?,
            "project" => return self.model(),
            "frames" => return self.frames(),
            "curves" => return self.curves(arg(v, "n")?),
            "song_view" => return self.song_view(arg(v, "from")?, arg(v, "to")?, arg(v, "n")?),
            "edit" => {
                let label = v.get("label").and_then(Value::as_str).unwrap_or("").to_string();
                let change = v.get("patch").cloned().context("no patch")?;
                self.edit(&label, |p| {
                    // Recordings and photos are not changed this way, and too long to write out
                    // at every step of a slider. Nor is what was heard in the song.
                    let kept = p.lighten(change.get("music").is_none());
                    let mut whole = serde_json::to_value(&*p)?;
                    patch(&mut whole, change);
                    *p = serde_json::from_value(whole).context("bad edit")?;
                    p.restore(kept);
                    Ok(())
                })?;
            }
            "settle" => self.with(|o| {
                o.history.settle();
                Ok(())
            })?,
            "undo" | "redo" => {
                let done = self.with(|o| {
                    let done = if op == "undo" { o.history.undo() } else { o.history.redo() };
                    if done && o.early {
                        o.song_lane();
                    }
                    Ok(done)
                })?;
                if done {
                    self.changed(true)?;
                }
            }
            "take" => self.edit_take(v)?,
            "take_front" | "take_delete" => {
                let id: u32 = arg(v, "id")?;
                self.edit("", |p| {
                    let k = p.takes.iter().position(|t| t.id == id).context("no such take")?;
                    let t = p.takes.remove(k);
                    if op == "take_front" {
                        p.takes.push(t);
                    }
                    Ok(())
                })?;
            }
            // Once, for somebody who then goes on by hand.
            "apply_song" => {
                let a = self.with(|o| Ok(o.analysis.clone()))?;
                self.edit("", |p| {
                    p.speed = tools::song_lane(p, &a)?;
                    p.music.follow = false;
                    Ok(())
                })?;
            }
            "key_here" => self.key_here()?,
            "take_to_keys" => self.take_to_keys(arg(v, "id")?)?,
            "key_delete" => {
                let f: f32 = arg(v, "f")?;
                self.edit("", |p| {
                    p.keys.retain(|k| (k.f - f).abs() > 0.01);
                    Ok(())
                })?;
            }
            "exclude_review" => {
                let list = self.with(|o| Ok(o.review()))?;
                self.edit("", |p| {
                    p.decisions.extend(list.iter().map(|k| (*k, false)));
                    Ok(())
                })?;
            }
            "play" => self.play(arg(v, "on")?, false),
            "seek" => self.viewer.seek(arg(v, "t")?),
            "seek_photo" => self.viewer.seek_photo(arg(v, "f")?),
            "rate" => self.viewer.rate(arg(v, "v")?),
            "look" => self.viewer.look(arg::<Option<Camera>>(v, "cam")?),
            "record" => self.record(arg(v, "on")?, false),
            "pad" => self.away.store(!arg::<bool>(v, "on")?, Ordering::Relaxed),
            "size" => self.viewer.size(arg(v, "w")?, arg(v, "h")?),
            "compare" => self.viewer.compare(arg::<Compare>(v, "how")?),
            "bench" => return Ok(bench_report(self.viewer.bench(arg(v, "on")?))),
            "export" => self.export(arg::<Vec<Item>>(v, "presets")?.into_iter().map(Item::split).collect::<Result<_>>()?, arg(v, "folder")?)?,
            "export_size" => {
                let (items, folder): (Vec<Item>, PathBuf) = (arg(v, "presets")?, arg(v, "folder")?);
                let mut n = 0;
                for (preset, size, _, fps) in items.into_iter().map(Item::split).collect::<Result<Vec<_>>>()? {
                    n += self.with(|o| export::bytes(&o.history.now, o.timeline()?.duration(), preset, size, fps))?;
                }
                return Ok(json!({"bytes": n, "free": tools::free_bytes(&folder)}));
            }
            "save_picture" => return self.save_picture(v),
            "gap_look" => return self.gap_look(v),
            "ai_stop" => self.ai.lock().unwrap().stop.store(true, Ordering::Relaxed),
            "ai_resume" => {
                self.ai.lock().unwrap().stopped_at = None;
                self.start_ai();
            }
            "export_cancel" => {
                if let Some(c) = self.export.lock().unwrap().as_ref() {
                    c.store(true, Ordering::Relaxed);
                }
            }
            "remote" if arg::<bool>(v, "on")? => {
                let mut g = self.remote.lock().unwrap();
                if g.is_none() {
                    *g = Some(Remote::start(Arc::new(Link(Arc::downgrade(self))), self.viewer.tap.clone())?);
                }
                let ways = g.as_ref().unwrap().ways();
                let Some(first) = ways.first() else {
                    // Nobody can come, so the door is closed again.
                    *g = None;
                    bail!("This computer is not on a network. Connect it to the one your phone is on.");
                };
                let mut answer = json!(first);
                answer["ways"] = json!(ways);
                return Ok(answer);
            }
            "remote" => {
                let r = self.remote.lock().unwrap().take();
                drop(r);
            }
            // Steering by hand on the phone itself, as a linked phone would.
            "steer" => {
                let link = Link(Arc::downgrade(self));
                link.said(serde_json::from_value(v.clone())?);
                return Ok(json!(link.told()));
            }
            "picture" => return self.picture(v),
            "colours" => return Ok(self.colours()),
            "auto_look" => return self.auto_look(),
            "tool" => self.tool(v)?,
            _ => bail!("unknown command {op}"),
        }
        Ok(Value::Null)
    }

    fn lock(&self) -> MutexGuard<'_, Option<Open>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn with<R>(&self, f: impl FnOnce(&mut Open) -> Result<R>) -> Result<R> {
        f(self.lock().as_mut().context("No timelapse is open.")?)
    }
    /// Like `with`, but only for background work that belongs to the project still open.
    fn mine<R>(&self, cancel: &Arc<AtomicBool>, f: impl FnOnce(&mut Open) -> R) -> Option<R> {
        self.lock().as_mut().filter(|o| Arc::ptr_eq(&o.cancel, cancel) && !cancel.load(Ordering::Relaxed)).map(f)
    }
    fn emit(&self, v: Value) {
        (self.emit)(v)
    }
    /// The graphics card for long work. After it was lost, the preview has to let go of it too.
    fn gpu(&self) -> Result<Arc<Gpu>> {
        self.graphics.get(&|| {
            self.viewer.redraw();
            !self.quit.load(Ordering::Relaxed)
        })
    }

    /// Runs long work on a thread of its own. Should it crash, `crashed` tidies up after it, so
    /// nothing waits for its end for ever.
    fn work(self: &Arc<Self>, crashed: impl FnOnce(&Arc<Inner>) + Send + 'static, f: impl FnOnce(&Arc<Inner>) + Send + 'static) -> std::thread::JoinHandle<()> {
        let me = self.clone();
        std::thread::spawn(move || {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&me))).is_err() {
                crashed(&me);
                me.emit(json!({"event": "trouble", "message": "Something went wrong inside the app. If it happens again, start the app anew."}));
            }
        })
    }
    fn is_card(&self, p: &Path) -> bool {
        let f = *self.card.lock().unwrap();
        f(p)
    }
    /// A found set, for the start screen.
    fn set_model(&self, s: &SetInfo) -> Value {
        let mut m = set_facts(s);
        m["card"] = self.is_card(&s.files[0].path).into();
        m
    }
    fn set(&self, id: &str) -> Result<SetInfo> {
        self.sets.lock().unwrap().iter().find(|s| s.id == id).cloned().context("unknown set")
    }

    fn projects(&self) -> Vec<Value> {
        let Ok(d) = std::fs::read_dir(self.root.join("projects")) else { return vec![] };
        let mut v: Vec<(std::time::SystemTime, Value)> = d
            .flatten()
            .filter_map(|e| {
                let f = e.path().join("project.json");
                let id = e.file_name().to_string_lossy().into_owned();
                let when = || std::fs::metadata(&f).or_else(|_| std::fs::metadata(e.path())).ok()?.modified().ok();
                let p = match Project::load(&f) {
                    Ok(p) => p,
                    // It can still be removed.
                    Err(e) if Project::saved(&f) => return Some((when()?, json!({"id": id, "name": id, "problem": e.to_string()}))),
                    Err(_) => return None,
                };
                let mut m = set_facts(&p.set);
                m["name"] = p.name.clone().into();
                // Several projects can share one set of photos.
                m["set"] = m["id"].take();
                m["id"] = id.into();
                m["folder"] = p.set.files.first().and_then(|f| f.path.parent()).map(|d| d.to_string_lossy().into_owned()).into();
                m["first"] = first_picture(&e.path()).filter(|f| f.exists()).map(|f| f.to_string_lossy().into_owned()).into();
                let cache = e.path().join("cache");
                let n = p.set.files.len();
                m["thumb"] = ingest::thumb_path(&cache, n / 2).to_string_lossy().into();
                // Eight small pictures across the night, from the previews already made.
                m["strip"] = (0..8)
                    .map(|k| ingest::thumb_path(&cache, k * n.saturating_sub(1) / 7))
                    .filter(|t| t.exists())
                    .map(|t| t.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .into();
                Some((when()?, m))
            })
            .collect();
        // Copies in the library that only one project uses can go with it.
        let uses: Vec<Option<PathBuf>> = v.iter().map(|p| self.kept_in(Path::new(p.1["folder"].as_str()?))).collect();
        for (k, p) in v.iter_mut().enumerate() {
            p.1["own"] = (uses[k].is_some() && uses.iter().filter(|u| **u == uses[k]).count() == 1).into();
        }
        v.sort_by_key(|x| std::cmp::Reverse(x.0));
        v.into_iter().map(|x| x.1).collect()
    }

    /// The folder of a timelapse's own in the library that this is, or is in.
    fn kept_in(&self, folder: &Path) -> Option<PathBuf> {
        let home = self.root.join("photos");
        Some(home.join(folder.strip_prefix(&home).ok()?.components().next()?))
    }

    /// The photos of a project that lie in a folder of their own in the library, and which no other
    /// project uses. Only these can ever be deleted.
    fn copies(&self, id: &str) -> Result<(PathBuf, Vec<PathBuf>)> {
        let all = std::fs::read_dir(self.root.join("projects"))?.flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        let files = |id: &str| Project::load(&self.root.join("projects").join(id).join("project.json")).map(|p| p.set.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>());
        let mine = files(folder_name(id)?)?;
        let dir = mine.first().and_then(|f| self.kept_in(f.parent()?)).filter(|d| mine.iter().all(|f| f.starts_with(d)));
        // One that can't be read may use them too.
        let shared = |dir: &Path| all.filter(|o| o != id && Project::saved(&self.root.join("projects").join(o).join("project.json"))).any(|o| files(&o).map_or(true, |v| v.iter().any(|f| f.starts_with(dir))));
        match dir {
            Some(d) if !shared(&d) => Ok((d, mine)),
            _ => bail!("These photos are not only this project's, so they stay."),
        }
    }

    /// Removes the edit and its previews. Photos stay, but for `copies` made for it.
    fn delete(self: &Arc<Self>, id: &str, copies: bool) -> Result<()> {
        let dir = self.root.join("projects").join(folder_name(id)?);
        if self.lock().as_ref().is_some_and(|o| o.dir == dir) {
            self.close(true)?;
        }
        drop(only_window(&dir)?);
        let photos = copies.then(|| self.copies(id)).transpose()?;
        let _one = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        // The one before goes first, or it would come back in place of the last.
        for f in ["project.bak", "project.part", "project.damaged", "project.json", "lock"] {
            match std::fs::remove_file(dir.join(f)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        let _ = std::fs::remove_dir_all(dir.join("cache"));
        // Only goes when nothing else is in it.
        let _ = std::fs::remove_dir(dir);
        if let Some((dir, files)) = photos {
            let left = files.iter().filter(|f| std::fs::remove_file(f).is_err() && f.exists()).count();
            // Folders only go when nothing else is in them.
            let inside: HashSet<&Path> = files.iter().filter_map(|f| f.parent()).collect();
            inside.into_iter().chain([dir.as_path()]).for_each(|d| {
                let _ = std::fs::remove_dir(d);
            });
            if left > 0 {
                bail!("{left} photos could not be deleted. They are in {}.", dir.display());
            }
        }
        Ok(())
    }

    fn save(&self) -> Result<()> {
        let _one = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        let (p, at) = {
            let mut g = self.lock();
            let Some(o) = g.as_mut().filter(|o| o.unsaved) else { return Ok(()) };
            o.unsaved = false;
            (o.history.now.clone(), o.dir.join("project.json"))
        };
        let r = p.save(&at).context("The project could not be saved");
        if r.is_err() {
            if let Some(o) = self.lock().as_mut() {
                o.unsaved = true;
            }
        }
        r
    }

    /// Saves, and tells of a failure once, not each time it is tried again.
    fn keep_saved(&self) {
        let r = self.save();
        let before = self.unsaveable.swap(r.is_err(), Ordering::Relaxed);
        if let (Err(e), false) = (r, before) {
            self.emit(json!({"event": "trouble", "message": format!("{e:#}")}));
        }
    }

    /// Gives a set found just now a project, without opening it. One it has already stays as it is.
    fn keep(&self, set: SetInfo) -> Result<()> {
        let dir = self.root.join("projects").join(&set.id);
        if Project::saved(&dir.join("project.json")) {
            self.find_again(&[set]);
            return Ok(());
        }
        let n = set.files.len();
        for i in (0..8).map(|k| k * n.saturating_sub(1) / 7) {
            // What the list of projects shows. Not worth a word when it fails.
            let _ = ingest::prepare(&set, &dir.join("cache"), i, None);
        }
        let _one = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        Project::new(set).save(&dir.join("project.json"))
    }

    /// A second edit of the same photos, beside the first. Gives the name of its folder.
    fn duplicate(&self, id: &str) -> Result<String> {
        let home = self.root.join("projects");
        let from = home.join(folder_name(id)?);
        if self.lock().as_ref().is_some_and(|o| o.dir == from) {
            self.save()?;
        }
        let mut p = Project::load(&from.join("project.json"))?;
        let n = (2..).find(|n| !home.join(format!("{}-{n}", p.set.id)).exists()).unwrap();
        let (name, to) = (format!("{}-{n}", p.set.id), home.join(format!("{}-{n}", p.set.id)));
        p.name = format!("{} {n}", p.name);
        share(&from.join("cache"), &to.join("cache"))?;
        let _one = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        p.save(&to.join("project.json"))?;
        self.emit(json!({"event": "projects"}));
        Ok(name)
    }

    /// Projects whose photos are gone from where they were use the ones just found instead: the
    /// same names and sizes, moved to another folder or on a drive with another letter.
    fn find_again(&self, sets: &[SetInfo]) {
        let _one = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        // The photos count, and not their set: those were not always put together as they are now.
        let mut found = HashMap::new();
        for f in sets.iter().flat_map(|s| &s.files) {
            found.entry((f.path.file_name(), f.size)).or_insert(&f.path);
        }
        let mut any = false;
        for d in std::fs::read_dir(self.root.join("projects")).into_iter().flatten().flatten().filter(|_| !found.is_empty()) {
            let (dir, at) = (d.path(), d.path().join("project.json"));
            let open = self.lock().as_ref().is_some_and(|o| o.dir == dir);
            let Some(p) = (!open && Project::saved(&at)).then(|| Project::load(&at).ok()).flatten() else { continue };
            let now: Option<Vec<PathBuf>> = p.set.files.iter().map(|f| found.get(&(f.path.file_name(), f.size)).map(|p| p.to_path_buf())).collect();
            // A look at a drive that is not there can take long, so it comes last.
            if let Some(now) = now.filter(|_| p.set.files.first().is_some_and(|f| !f.path.exists())) {
                // Copying that was cut short goes on from there.
                let to = p.copying_to.clone();
                any |= Project { copying_to: to, ..p.found_at(now) }.save(&at).is_ok();
            }
        }
        if any {
            self.emit(json!({"event": "projects"}));
        }
    }

    /// Puts the project away. One that can't be saved stays open, unless it is to go `anyway`.
    fn close(self: &Arc<Self>, anyway: bool) -> Result<()> {
        // A move that is still being recorded is kept, and so is a view just turned from outside.
        if let Some(r) = self.viewer.cut() {
            self.recorded();
            if r.len() > 2 {
                self.add_take(r, None);
            }
        }
        self.keep_view();
        let saved = self.save();
        if !anyway {
            saved?;
        }
        {
            let mut g = self.ai.lock().unwrap();
            g.stop.store(true, Ordering::Relaxed);
            g.run += 1;
            g.running = false;
            g.failed.clear();
            g.stopped_at = None;
        }
        *self.outside.lock().unwrap() = Default::default();
        let mut left = self.lock().take();
        if let Some(o) = &mut left {
            o.cancel.store(true, Ordering::Relaxed);
            if let Some(h) = o.reading.take() {
                *self.leaving.lock().unwrap() = Some(h);
            }
        }
        match left.filter(|o| !o.busy).and_then(|o| first_picture(&o.dir)) {
            // Already there from the last time, with the same edit.
            Some(f) if !f.exists() => self.viewer.leave(f),
            _ => self.viewer.set_scene(None, true),
        }
        Ok(())
    }

    /// `name` is the project's folder. With `take`, photos leave the place they are copied from.
    fn open(self: &Arc<Self>, mut p: Project, name: &str, take: bool) -> Result<()> {
        self.close(false)?;
        let dir = self.root.join("projects").join(name);
        std::fs::create_dir_all(&dir)?;
        let lock = only_window(&dir)?;
        let set = p.set.clone();
        let first = &set.files[0].path;
        // Photos that lie where they would be copied to stay as they are.
        p.copying_to = p.copying_to.filter(|to| !catalog::already_in(to, &set));
        let store = p.copying_to.clone();
        if let Some(store) = &store {
            if self.is_card(first) && camera_drive(first) && same_drive(first, store) {
                bail!("That folder is on the card itself. Choose one on this {}.", if cfg!(target_os = "android") { "phone" } else { "computer" });
            }
            std::fs::create_dir_all(store).with_context(|| format!("cannot make the folder {}", store.display()))?;
        }
        room(&set, &dir.join("cache"), store.as_deref())?;
        let cancel = Arc::new(AtomicBool::new(false));
        *self.lock() = Some(Open {
            dir: dir.clone(),
            analysis: Default::default(),
            timeline: Err("Reading photos".into()),
            kept: Default::default(),
            cancel: cancel.clone(),
            busy: true,
            reading: None,
            unsaved: true,
            _lock: lock,
            go_on: false,
            anchor: Anchor::Ground,
            early: false,
            aligning: 0,
            song: None,
            history: History::new(p),
        });
        self.emit(json!({"event": "opened"}));
        if store.is_none() && !first.exists() {
            self.emit(json!({"event": "trouble", "message": "The photos are not where they were. Connect their drive, or open the folder they are in now."}));
        }
        let before = self.leaving.lock().unwrap().take();
        let end = {
            let cancel = cancel.clone();
            move |me: &Arc<Inner>| {
                me.mine(&cancel, |o| o.busy = false);
                me.emit(json!({"event": "ready"}));
            }
        };
        let mine = cancel.clone();
        let reading = self.work(end, move |me| {
            // The same photos may still be on their way from the last time.
            if let Some(h) = before {
                let _ = h.join();
            }
            let r = me.import(&set, &dir, store.as_deref(), &cancel);
            if me.mine(&cancel, Open::all_read).is_none() {
                return;
            }
            let read = r.is_ok();
            let r = r.and_then(|()| me.changed(true));
            if let Err(e) = r {
                me.emit(json!({"event": "trouble", "message": format!("{e:#}")}));
            }
            me.emit(json!({"event": "ready"}));
            // A song from before hits were heard this way is listened to again.
            if let Ok(Some(f)) = me.with(|o| Ok(o.history.now.music.path.clone().filter(|_| o.history.now.music.wave.is_empty()))) {
                me.listen(f);
            }
            if let (Some(store), true) = (&store, take && read) {
                me.take_away(&set, store, &cancel);
            }
        });
        self.mine(&mine, |o| o.reading = Some(reading));
        Ok(())
    }

    /// After a move: removes each photo from where it came from, once its copy reads back the same.
    fn take_away(&self, set: &SetInfo, store: &Path, cancel: &Arc<AtomicBool>) {
        // Photos whose copy is not the same, and those the card did not let go.
        let (mut moved, mut other, mut locked) = (0usize, 0usize, 0usize);
        let mut told: Option<Instant> = None;
        for (i, f) in set.files.iter().enumerate() {
            if self.mine(cancel, |_| ()).is_none() {
                break;
            }
            if told.is_none_or(|t| t.elapsed() > Duration::from_millis(400)) {
                told = Some(Instant::now());
                self.emit(json!({"event": "moving", "done": i, "total": set.files.len()}));
            }
            let to = catalog::library_path(store, set, f);
            // The very same file, reached another way, is no copy.
            let two = std::fs::canonicalize(&f.path).ok().zip(std::fs::canonicalize(&to).ok()).is_some_and(|(a, b)| a != b);
            let same = two
                && match (std::fs::read(&f.path), std::fs::read(&to)) {
                    (Ok(a), Ok(b)) => a.len() as u64 == f.size && a == b,
                    _ => false,
                };
            match same.then(|| std::fs::remove_file(&f.path)) {
                Some(Ok(())) => moved += 1,
                Some(Err(_)) => locked += 1,
                None => other += 1,
            }
        }
        self.emit(json!({"event": "moved", "moved": moved, "kept": set.files.len() - moved, "locked": locked, "other": other}));
    }

    /// Reads the photos, copying them into `store` first when it is given.
    fn import(self: &Arc<Self>, set: &Arc<SetInfo>, dir: &Path, store: Option<&Path>, cancel: &Arc<AtomicBool>) -> Result<()> {
        let card = store.is_some();
        let store = store.map(Path::to_path_buf).unwrap_or_default();
        let waiting = AtomicBool::new(false);
        let copy = |f: &catalog::FileInfo| -> Result<Vec<u8>> {
            let to = catalog::library_path(&store, set, f);
            loop {
                let r = catalog::copy_file(f, &to);
                let gone = r.is_err() && !f.path.parent().is_some_and(Path::exists);
                if !gone || cancel.load(Ordering::Relaxed) || self.mine(cancel, |o| o.go_on) != Some(false) {
                    if waiting.swap(false, Ordering::Relaxed) {
                        self.emit(json!({"event": "card_back"}));
                    }
                    return r;
                }
                if !waiting.swap(true, Ordering::Relaxed) {
                    self.emit(json!({"event": "card_gone"}));
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        };
        let mut told: Option<Instant> = None;
        let first = !dir.join("cache").join("analysis.json").exists();
        // How one photo was turned when last told.
        let mut turned: Option<(usize, Pose)> = None;
        let a = ingest::run_copying(set, &dir.join("cache"), card.then_some(&copy as ingest::Copier), cancel, &mut |s| {
            let Step::Ready { done, total, analysis } = s;
            if done < total && told.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
                return;
            }
            let now = |i: usize| Some((i, analysis.matches.get(i).copied()??.pose));
            let taken = self.mine(cancel, |o| {
                // At the end the width of the photos may be known, and turns are counted from their middle. What was
                // framed until then goes along.
                if analysis.fov > 0.0 && o.history.now.set.fov != analysis.fov {
                    o.history.set_width(analysis.fov);
                }
                if let Some(((_, was), (_, is))) = turned.and_then(|t| Some((t, now(t.0)?))).filter(|(was, is)| was != is) {
                    o.history.recount(was, is);
                }
                turned = (0..analysis.matches.len()).find_map(now);
                o.analysis = Arc::new(analysis.clone());
            });
            if taken.is_some() {
                let _ = self.refresh(told.is_none());
                told = Some(Instant::now());
                self.emit(json!({"event": "progress", "done": done, "total": total}));
            }
        })?;
        let mut copies = (**set).clone();
        if card {
            // One that could not be copied is still where it was.
            for f in &mut copies.files {
                let to = catalog::library_path(&store, set, f);
                if to.exists() {
                    f.path = to;
                }
            }
        }
        // Photos that were developed again are found by their new size from now on.
        copies.files.iter_mut().zip(&a.sizes).for_each(|(f, size)| f.size = *size);
        let loose = first && a.matches.iter().all(Option::is_none) && a.stats.iter().any(|s| s.ok);
        let steady = self.mine(cancel, |o| {
            o.analysis = Arc::new(a);
            if card || copies.files != set.files {
                copies.fov = o.history.now.set.fov;
                o.history.relink(&Arc::new(copies));
            }
            o.history.read();
            o.unsaved = true;
            o.history.now.align.on
        });
        if loose && steady == Some(true) {
            self.emit(json!({"event": "trouble", "message": "There is too little detail in these photos to line them up, so they are not steadied."}));
        }
        Ok(())
    }

    /// Recomputes the timeline and hands it to the preview.
    fn refresh(&self, reload: bool) -> Result<()> {
        let tool = self.maker.lock().unwrap().is_some();
        let scene = self.with(|o| {
            let p = &o.history.now;
            let made = o.kept.pictures(&o.dir.join("cache"));
            o.timeline = Timeline::build_from(p, &o.analysis, &|i| made.contains(&i), tool, &mut o.kept).map(Arc::new).map_err(|e| e.to_string());
            let Ok(t) = &o.timeline else { return Ok(None) };
            Ok(Some(Scene { project: Arc::new(p.clone()), timeline: t.clone(), analysis: o.analysis.clone(), cache: o.dir.join("cache") }))
        })?;
        if scene.is_some() {
            self.viewer.set_scene(scene, reload);
            self.start_ai();
        }
        Ok(())
    }

    /// AI pictures the timeline wants and that may be tried, in order.
    fn ai_todo(&self) -> Option<(Vec<usize>, Vec<usize>, PathBuf, SetInfo)> {
        let (want, cache, set) = self.with(|o| Ok((if o.busy { vec![] } else { o.timeline()?.wanted_ai() }, o.dir.join("cache"), (*o.history.now.set).clone()))).ok()?;
        let g = self.ai.lock().unwrap();
        let todo = want.iter().copied().filter(|i| !g.failed.contains(i)).collect();
        Some((want, todo, cache, set))
    }

    /// Makes wanted AI pictures in the background, one at a time.
    fn start_ai(&self) {
        let Some(maker) = self.maker.lock().unwrap().clone() else { return };
        let Some((want, todo, ..)) = self.ai_todo() else { return };
        let stop = {
            let mut g = self.ai.lock().unwrap();
            if g.running || todo.is_empty() || g.stopped_at.as_ref() == Some(&want) {
                return;
            }
            let Some(me) = self.me.get().and_then(Weak::upgrade) else { return };
            g.running = true;
            g.stopped_at = None;
            g.stop = Arc::new(AtomicBool::new(false));
            (me, g.stop.clone(), g.run)
        };
        std::thread::spawn(move || stop.0.make_ai(maker, stop.1, stop.2));
    }

    fn make_ai(self: Arc<Self>, maker: crate::ai::Maker, stop: Arc<AtomicBool>, run: u64) {
        let mut done = 0;
        while !stop.load(Ordering::Relaxed) && !self.quit.load(Ordering::Relaxed) {
            let Some((_, todo, cache, set)) = self.ai_todo() else { break };
            let Some(&i) = todo.first() else { break };
            self.emit(json!({"event": "ai", "state": "running", "done": done, "total": done + todo.len()}));
            let r = {
                let _one = self.making.lock().unwrap();
                if crate::ai::ready_in(&cache)(i) { Ok(()) } else { crate::ai::make(&maker, &cache, &set, i, &stop) }
            };
            match r {
                Ok(()) => {
                    done += 1;
                    let _ = self.refresh(false);
                }
                Err(_) if stop.load(Ordering::Relaxed) => break,
                Err(e) => {
                    // A failure is most often the in-betweener itself, so the rest is not tried either.
                    let mut g = self.ai.lock().unwrap();
                    if g.run == run {
                        g.failed.extend(todo);
                        drop(g);
                        self.emit(json!({"event": "ai", "state": "failed", "message": crate::ai::plain(&e), "detail": format!("{e:#}")}));
                    }
                    break;
                }
            }
        }
        let want = self.ai_todo().map(|t| t.0);
        let stopped = stop.load(Ordering::Relaxed);
        {
            let mut g = self.ai.lock().unwrap();
            if g.run != run {
                return;
            }
            g.running = false;
            if stopped {
                g.stopped_at = want;
            }
        }
        self.emit(json!({"event": "ai", "state": "idle", "done": done}));
        // Anything wanted while this run was ending would otherwise wait for the next edit.
        if !stopped {
            self.start_ai();
        }
    }

    /// After an edit: recompute, tell the screens, and align again if the anchor changed.
    fn changed(self: &Arc<Self>, frames: bool) -> Result<()> {
        self.look_for_song();
        self.refresh(false)?;
        self.emit(json!({"event": "edited", "frames": frames}));
        let job = self.with(|o| {
            o.unsaved = true;
            let want = o.history.now.align.anchor.clone();
            // Photos that are not lined up need nothing worked out. Switching it on comes here again.
            if o.busy || want == o.anchor || !o.history.now.align.on {
                return Ok(None);
            }
            let was = std::mem::replace(&mut o.anchor, want.clone());
            o.aligning += 1;
            Ok(Some((want, was, o.analysis.clone(), o.dir.join("cache"), o.cancel.clone())))
        })?;
        if let Some((want, was, a, cache, cancel)) = job {
            let open = cancel.clone();
            // An export may be waiting for it.
            let end = move |me: &Arc<Inner>| {
                me.mine(&open, |o| o.aligning -= 1);
            };
            self.work(end.clone(), move |me| {
                if let Err(e) = me.realign(&want, was, &a, &cache, &cancel) {
                    me.emit(json!({"event": "trouble", "message": format!("{e:#}")}));
                }
                end(me);
            });
        }
        Ok(())
    }

    fn realign(self: &Arc<Self>, want: &Anchor, was: Anchor, a: &Analysis, cache: &Path, cancel: &Arc<AtomicBool>) -> Result<()> {
        let span = self.with(|o| Ok(o.history.now.set.span()))?;
        let file = cache.join(format!("match-{:x}.json", crc32fast::hash(&serde_json::to_vec(want)?)));
        let current = || self.mine(cancel, |o| o.anchor == *want && o.history.now.align.on).unwrap_or(false);
        let n = a.stats.len();
        // One that fits only itself holds nothing in place.
        let holds = |m: &Vec<Option<Match>>| m.iter().flatten().filter(|m| m.conf >= WEAK).count() > 1;
        let known = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Vec<_>>(&b).ok()).filter(|m| m.len() == n && holds(m));
        let m = match known {
            Some(m) => m,
            None => {
                let stop = AtomicBool::new(false);
                let r = ingest::realign(cache, &a.stats, want, span, &stop, &mut |done| {
                    stop.store(!current(), Ordering::Relaxed);
                    self.emit(json!({"event": "aligning", "done": done, "total": n}));
                });
                if !current() {
                    // Switched off half way: the old matches are still the ones in use.
                    self.mine(cancel, |o| {
                        if o.anchor == *want {
                            o.anchor = was;
                        }
                    });
                    self.emit(json!({"event": "aligning", "done": n, "total": n}));
                    return Ok(());
                }
                let m = r?;
                if !holds(&m) {
                    // The photos stay lined up as they were, and this is not tried again at the next edit.
                    self.emit(json!({"event": "aligning", "done": n, "total": n}));
                    let what = if matches!(want, Anchor::Area { .. }) { "There is too little detail in this area to hold on to. Draw a larger one." } else { "There is too little detail there to hold on to. The photos stay lined up as they were." };
                    self.emit(json!({"event": "trouble", "message": what}));
                    return Ok(());
                }
                std::fs::write(&file, serde_json::to_vec(&m)?)?;
                m
            }
        };
        let ours = self.mine(cancel, |o| {
            let ours = o.anchor == *want;
            if ours {
                Arc::make_mut(&mut o.analysis).matches = m;
            }
            ours
        });
        if ours == Some(true) {
            self.refresh(false)?;
            self.emit(json!({"event": "edited", "frames": true}));
        }
        Ok(())
    }

    fn edit(self: &Arc<Self>, label: &str, f: impl FnOnce(&mut Project) -> Result<()>) -> Result<()> {
        let frames = self.with(|o| self.step(o, label, f))?;
        self.changed(frames)
    }

    /// The same for work that took a while. False when its project is no longer the open one, and
    /// then nothing is changed.
    fn edit_later(self: &Arc<Self>, open: &Arc<AtomicBool>, label: &str, f: impl FnOnce(&mut Project) -> Result<()>) -> Result<bool> {
        match self.mine(open, |o| self.step(o, label, f)) {
            Some(frames) => self.changed(frames?).map(|()| true),
            None => Ok(false),
        }
    }

    /// One step in the edit. True when it changes what is shown of each photo.
    fn step(self: &Arc<Self>, o: &mut Open, label: &str, f: impl FnOnce(&mut Project) -> Result<()>) -> Result<bool> {
        let old = o.history.now.clone();
        let mut p = old.clone();
        f(&mut p)?;
        p.tidy();
        self.follow_song(&mut p, o)?;
        o.history.edit(label, p);
        let new = &o.history.now;
        let light = new.light != old.light || new.view.horizon != old.view.horizon;
        Ok(new.decisions != old.decisions || new.threshold != old.threshold || light || new.align != old.align)
    }

    /// Finds out whether the song is still where it was. A drive that is away can take long to
    /// answer, so nobody waits for it.
    fn look_for_song(self: &Arc<Self>) {
        let new = self.with(|o| {
            let path = o.history.now.music.path.clone();
            let known = o.song.as_ref().map(|s| &s.0) == path.as_ref();
            if !known {
                o.song = path.clone().map(|p| (p, true));
            }
            Ok(path.filter(|_| !known))
        });
        let Ok(Some(path)) = new else { return };
        let me = self.clone();
        std::thread::spawn(move || {
            if !Path::new(&path).exists() {
                let ours = me.with(|o| Ok(o.song.as_mut().filter(|s| s.0 == path).map(|s| s.1 = false).is_some()));
                if ours.unwrap_or(false) {
                    me.emit(json!({"event": "edited", "frames": false}));
                }
            }
        });
    }

    /// Finds the beats again when that is tuned, and keeps the Timing lane with the song.
    fn follow_song(self: &Arc<Self>, p: &mut Project, o: &Open) -> Result<()> {
        let old = &o.history.now;
        if let Some(path) = p.music.path.clone().filter(|_| p.music.find != old.music.find) {
            let known = self.song.lock().unwrap().clone();
            match known.filter(|k| k.0 == path) {
                Some(k) => p.music.hear(&k.1),
                // Opened again since the song was read.
                None => self.listen(path),
            }
        }
        if !p.music.follow {
            return Ok(());
        }
        // Changed by hand, the lane is the user's own again.
        if old.music.follow && p.speed != old.speed {
            p.music.follow = false;
            return Ok(());
        }
        if same_song(p, old) {
            return Ok(());
        }
        match tools::song_lane(p, &o.analysis) {
            Ok(s) => p.speed = s,
            Err(e) if !old.music.follow => return Err(e),
            // A setting on its way through values that find nothing leaves the lane as it was.
            Err(_) => {}
        }
        Ok(())
    }

    /// Reads the song again in the background, then finds its beats.
    fn listen(self: &Arc<Self>, path: String) {
        if self.listening.swap(true, Ordering::Relaxed) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let r = crate::audio::listen(Path::new(&path)).map(Arc::new);
            me.listening.store(false, Ordering::Relaxed);
            match r {
                Ok(r) => me.heard(path, r),
                Err(e) => me.emit(json!({"event": "tool", "name": "song", "message": format!("{e:#}")})),
            }
        });
    }

    /// A song was read. Its beats belong to every step of the edit that has it, so undo keeps them.
    fn heard(self: &Arc<Self>, path: String, r: Arc<crate::audio::Rises>) {
        *self.song.lock().unwrap() = Some((path.clone(), r.clone()));
        let open = self.with(|o| {
            o.history.heard(&path, &r);
            o.early = true;
            o.song_lane();
            Ok(())
        });
        // The project may have been closed meanwhile.
        let _ = open.and_then(|()| self.changed(false));
    }

    fn edit_take(self: &Arc<Self>, v: &Value) -> Result<()> {
        let id: u32 = arg(v, "id")?;
        // Dragging the smoothing slider is one step for undo.
        let label = if v.get("smoothing").is_some() || v.get("adjust").is_some() || v.get("strength").is_some() || v.get("aurora").is_some() { format!("take {id}") } else { String::new() };
        // One that follows the aurora is found again with the new settings, over the same photos.
        let again = match v.get("aurora") {
            Some(change) => {
                let began = self.began()?;
                let t = began.project.takes.iter().find(|t| t.id == id).context("no such take")?;
                let mut how = serde_json::to_value(t.aurora.as_ref().context("this move does not follow the aurora")?)?;
                patch(&mut how, change.clone());
                let mut how: crate::project::Aurora = serde_json::from_value(how).context("bad aurora")?;
                how.tidy();
                let at = |s: Option<&Sample>| s.map_or(0, |s| s.f as u32);
                let samples = crate::aurora::path(&began.analysis, &began.timeline, [at(t.samples.first()), at(t.samples.last()) + 1], &how)?;
                Some((samples, how))
            }
            None => None,
        };
        self.edit(&label, |p| {
            let t = p.takes.iter_mut().find(|t| t.id == id).context("no such take")?;
            if let Some((samples, how)) = again.filter(|a| far_enough(&a.0)) {
                (t.samples, t.aurora) = (Arc::new(samples), Some(how));
            }
            if v.get("name").is_some() {
                t.name = arg(v, "name")?;
            }
            if v.get("enabled").is_some() {
                t.enabled = arg(v, "enabled")?;
            }
            if v.get("use_speed").is_some() {
                t.use_speed = arg(v, "use_speed")?;
            }
            if v.get("join").is_some() {
                t.join = arg(v, "join")?;
                // Half way is the useful start for a mix; an added move counts fully.
                t.strength = if t.join == crate::project::Join::Mix { 0.5 } else { 1.0 };
            }
            if v.get("strength").is_some() {
                t.strength = arg::<f32>(v, "strength")?.clamp(0.0, 1.0);
            }
            if v.get("smoothing").is_some() {
                t.smoothing = arg::<f32>(v, "smoothing")?.clamp(0.0, 240.0);
            }
            if let Some(a) = v.get("adjust") {
                let mut now = serde_json::to_value(&t.adjust)?;
                patch(&mut now, a.clone());
                t.adjust = serde_json::from_value(now).context("bad adjust")?;
                let len = t.samples.last().map_or(0.0, |l| l.f) - t.samples.first().map_or(0.0, |f| f.f);
                // At least two photos stay.
                let room = (len - 2.0).max(0.0);
                t.adjust.trim[0] = t.adjust.trim[0].clamp(0.0, room);
                t.adjust.trim[1] = t.adjust.trim[1].clamp(0.0, room - t.adjust.trim[0]);
            }
            Ok(())
        })
    }

    fn add_take(self: &Arc<Self>, samples: Vec<Sample>, name: Option<String>) {
        let samples = crate::timeline::unwrap(&samples);
        if !far_enough(&samples) {
            self.emit(json!({"event": "take", "message": "The recording was too short to keep."}));
            return;
        }
        let r = self.edit("", |p| {
            p.add_take(samples, name);
            Ok(())
        });
        match r {
            Ok(()) => self.emit(json!({"event": "take"})),
            Err(e) => self.emit(json!({"event": "take", "message": format!("{e:#}")})),
        }
    }

    /// Makes keyframes that follow a take closely, and switches the take off. Keyframes can
    /// then be changed one by one.
    fn take_to_keys(self: &Arc<Self>, id: u32) -> Result<()> {
        let a = self.with(|o| Ok(o.analysis.clone()))?;
        self.edit("", |p| tools::take_to_keys(p, &a, id))
    }

    /// Keeps the current look as a correction at this moment.
    fn key_here(self: &Arc<Self>) -> Result<()> {
        let s = self.viewer.status();
        let (f, c) = (s.photo, s.cam);
        let base = self.with(|o| Ok(o.timeline()?.without_keys(f)))?;
        self.edit("", |p| {
            // One that is there already still goes on to the next as it did.
            let (ease, turns) = p.keys.iter().find(|k| (k.f - f).abs() <= 0.5).map_or((None, 0), |k| (k.ease, k.turns));
            p.keys.retain(|k| (k.f - f).abs() > 0.5);
            p.keys.push(Key { f, yaw: short(c.yaw - base.yaw), pitch: c.pitch - base.pitch, roll: c.roll - base.roll, zoom: (base.fov / c.fov).log2(), warmth: c.warmth, turns, ease });
            Ok(())
        })?;
        self.viewer.look(None);
        Ok(())
    }

    fn model(&self) -> Result<Value> {
        self.with(|o| {
            let p = &o.history.now;
            let mut light = p.clone();
            light.lighten(false);
            let mut e = serde_json::to_value(&light)?;
            let m = e.as_object_mut().unwrap();
            m.remove("set");
            let takes = p.takes.iter().map(|t| {
                let (from, to) = t.span().unwrap_or_default();
                let at = |s: Option<&Sample>| s.map_or(0.0, |s| s.f);
                json!({
                    "id": t.id, "name": t.name, "enabled": t.enabled, "smoothing": t.smoothing, "use_speed": t.use_speed, "join": t.join, "strength": t.strength, "aurora": t.aurora,
                    "from": from, "to": to, "adjust": t.adjust, "length": at(t.samples.last()) - at(t.samples.first()),
                    "speed": t.samples.iter().map(|s| s.rate).sum::<f32>() / t.samples.len().max(1) as f32,
                })
            });
            m.insert("takes".into(), takes.collect());
            let (undo, redo) = o.history.can();
            let mut v = json!({
                "edit": e, "set": set_facts(&p.set), "undo": undo, "redo": redo, "ready": o.analysis.stats.len(), "busy": o.busy,
                "id": o.dir.file_name().unwrap_or_default().to_string_lossy(), "cache": o.dir.join("cache"), "gap_auto": o.analysis.gap, "review": o.review(), "ai": self.maker.lock().unwrap().is_some(),
                "song_gone": o.song.as_ref().is_some_and(|s| !s.1 && Some(&s.0) == p.music.path.as_ref()),
            });
            match &o.timeline {
                Ok(t) => {
                    v["duration"] = t.duration().into();
                    // The seconds it can be made with these photos and speeds, as far as may be asked for.
                    v["shortest"] = t.shortest.max(0.2).into();
                    v["longest"] = t.longest.min(3600.0).into();
                    v["rate"] = t.rate.into();
                    v["pictures"] = t.slots.len().into();
                    v["closed_gaps"] = t.closed_gaps.into();
                    v["ai_wanted"] = t.wanted_ai().len().into();
                    // For each range smoothed by AI, how many of its pictures the video shows.
                    let seen = |r: &crate::project::Smooth| t.ai.iter().filter_map(|i| crate::ai::made_of(*i)).filter(|(a, b, _)| *a >= r.from as usize && *b <= r.to as usize && *b == a + 1).count();
                    v["smooth_shown"] = p.smooth.iter().map(seen).collect::<Vec<_>>().into();
                    v["ai_stopped"] = (!t.wanted_ai().is_empty() && self.ai.lock().unwrap().stopped_at.is_some()).into();
                    v["gaps"] = t.gaps.iter().map(|g| json!({"at": g.0, "len": g.1, "filled": g.2, "how": p.gaps.get(&(g.0 as u32))})).collect();
                }
                Err(e) => v["problem"] = e.as_str().into(),
            }
            Ok(v)
        })
    }

    /// Per-photo numbers for the lanes and graphs.
    fn frames(&self) -> Result<Value> {
        self.with(|o| {
            // With no photo left in use there is no timeline, but photos can still be brought back.
            let (t, a) = (o.timeline().ok(), &o.analysis);
            let (verdicts, used) = match t {
                Some(t) => (t.verdicts.clone(), t.used.clone()),
                None => Timeline::chosen(&o.history.now, a),
            };
            let n = used.len();
            let col = |f: &dyn Fn(usize) -> f32| (0..n).map(|i| (f(i) as f64 * 1000.0).round() / 1000.0).collect::<Vec<_>>();
            let pose = |k: usize| col(&|i| a.matches.get(i).copied().flatten().map_or(0.0, |m| m.pose.arr()[k]));
            let light = t.map(|t| &t.light);
            let turn = |i: usize| t.and_then(|t| t.poses.get(i));
            let errors: Map<String, Value> = a.stats.iter().enumerate().filter_map(|(i, s)| Some((i.to_string(), s.error.clone()?.into()))).collect();
            Ok(json!({
                "luma": col(&|i| a.stats[i].luma), "sky": col(&|i| a.stats[i].sky), "ground": col(&|i| a.stats[i].ground), "sharp": col(&|i| a.stats[i].sharp),
                "gain": col(&|i| t.map_or(1.0, |t| t.gains[i][1])), "pitch": pose(0), "yaw": pose(1), "roll": pose(2),
                "match": col(&|i| a.matches.get(i).copied().flatten().map_or(0.0, |m| m.conf)),
                // How the light is evened, step by step: flicker, then the slow trend.
                "light_flicker": col(&|i| light.and_then(|l| l.flicker.get(i)).map_or(1.0, |g| g[1])), "light_trend": col(&|i| light.and_then(|l| l.trend.get(i)).copied().unwrap_or(1.0)),
                "light_recipe": o.history.now.light_recipe(),
                // The turn each photo gets to steady it, after strength and smoothing.
                "fix_pitch": col(&|i| turn(i).map_or(0.0, |p| p.x)), "fix_yaw": col(&|i| turn(i).map_or(0.0, |p| p.y)), "fix_roll": col(&|i| turn(i).map_or(0.0, |p| p.z)),
                "used": used, "verdicts": verdicts, "errors": errors, "away": (0..n).filter(|i| a.stats[*i].away).collect::<Vec<_>>(),
                "time": o.history.now.set.files[..n].iter().map(|f| f.time_ms).collect::<Vec<_>>(),
            }))
        })
    }

    /// Camera path and speed at `n` even steps through the photos.
    fn curves(&self, n: usize) -> Result<Value> {
        let n = n.clamp(2, 4096);
        self.with(|o| {
            let t = o.timeline()?;
            let last = (o.history.now.set.files.len() - 1) as f32;
            let at: Vec<f32> = (0..n).map(|i| last * i as f32 / (n - 1) as f32).collect();
            let mut c: Vec<Camera> = at.iter().map(|f| t.camera(*f)).collect();
            // One line, also where the view goes past straight behind.
            (1..n).for_each(|i| c[i].yaw = c[i - 1].yaw + short(c[i].yaw - c[i - 1].yaw));
            let col = |f: &dyn Fn(&Camera) -> f32| c.iter().map(f).collect::<Vec<_>>();
            // The Timing lane by itself, on or off, for points that are added to it.
            let lane = crate::project::SpeedTrack { enabled: true, ..o.history.now.speed.clone() };
            Ok(json!({
                "yaw": col(&|c| c.yaw), "pitch": col(&|c| c.pitch), "fov": col(&|c| c.fov),
                "speed": at.iter().map(|f| speed_at(&o.history.now, *f)).collect::<Vec<_>>(),
                "track": at.iter().map(|f| crate::timeline::track_at(&lane, *f)).collect::<Vec<_>>(),
            }))
        })
    }

    /// The speed at `n` even moments of the video, from second `from` to `to`. While the lane is the
    /// user's own, also what the song would make of it.
    fn song_view(&self, from: f64, to: f64, n: usize) -> Result<Value> {
        if !from.is_finite() || !to.is_finite() {
            bail!("That is no part of the video.");
        }
        let n = n.clamp(2, 4096);
        let (now, a, tl) = self.with(|o| Ok((o.history.now.clone(), o.analysis.clone(), o.timeline()?.clone())))?;
        let speeds = |p: &Project, t: &Timeline| -> Vec<Option<f32>> {
            // Nothing is shown before the video begins or after it ends.
            (0..n).map(|i| from + (to - from) * i as f64 / (n - 1) as f64).map(|s| (0.0..=t.duration()).contains(&s).then(|| speed_at(p, t.photo_at(s)))).collect()
        };
        let mut v = json!({"speed": speeds(&now, &tl)});
        if !now.music.follow && now.music.path.is_some() {
            match tools::song_lane(&now, &a) {
                Ok(lane) => {
                    let p = Project { speed: lane, ..now };
                    v["asked"] = speeds(&p, &tools::only_photos(&p, &a)?).into();
                }
                Err(e) => v["why"] = format!("{e:#}").into(),
            }
        }
        Ok(v)
    }

    fn export(self: &Arc<Self>, presets: Vec<Asked>, folder: PathBuf) -> Result<()> {
        // The video shows what the screen shows.
        self.keep_view();
        let take = |o: &mut Open| {
            if o.busy {
                bail!("Photos are still being read. Export works when that is done.");
            }
            let want = o.timeline()?.wanted_ai();
            Ok((o.history.now.clone(), o.analysis.clone(), o.dir.join("cache"), want))
        };
        let (now, lining) = self.with(|o| Ok((take(o)?, (o.aligning > 0).then(|| o.cancel.clone()))))?;
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut g = self.export.lock().unwrap();
            if g.is_some() {
                bail!("An export is already running.");
            }
            *g = Some(stop.clone());
        }
        let crashed = |me: &Arc<Inner>| {
            me.viewer.lean(false);
            *me.export.lock().unwrap_or_else(|e| e.into_inner()) = None;
            me.emit(json!({"event": "export", "state": "failed", "message": "The video could not be finished."}));
            me.emit(json!({"event": "export", "state": "idle"}));
        };
        self.work(crashed, move |me| {
            let _awake = Awake::now();
            let ready = || {
                export::ready(&folder, &now.0)?;
                let now = match lining {
                    // The matches the edit is made with come only at the end of this.
                    Some(open) => me.lined_up(&open, &stop).and_then(|()| me.with(take))?,
                    None => now,
                };
                me.prepare_ai(&now.3, &now.2, &now.0.set, &stop);
                Ok(now)
            };
            let r: Result<_> = ready();
            if stop.load(Ordering::Relaxed) || r.is_err() {
                *me.export.lock().unwrap() = None;
                me.emit(match r {
                    Err(e) if !stop.load(Ordering::Relaxed) => json!({"event": "export", "state": "failed", "message": format!("{e:#}")}),
                    _ => json!({"event": "export", "state": "cancelled"}),
                });
                me.emit(json!({"event": "export", "state": "idle"}));
                return;
            }
            let (p, a, cache, _) = r.unwrap();
            // A phone can't hold the preview's photos and the export's at once.
            let short = cfg!(target_os = "android");
            me.viewer.lean(short);
            // Elsewhere only when it turns out that it can't.
            let make_room = || {
                me.viewer.lean(true);
                std::thread::sleep(Duration::from_millis(500));
            };
            let items = presets.len();
            for (k, (preset, size, name, fps)) in presets.into_iter().enumerate() {
                let tell = |state: &str, more: Value| {
                    let mut v = json!({"event": "export", "state": state, "preset": preset, "item": k + 1, "items": items});
                    patch(&mut v, more);
                    me.emit(v);
                };
                // Asked again at the end, as the video may have become smaller.
                let out = |w: u32, h: u32| {
                    let label = match &name {
                        _ if size.is_none() || preset == Preset::Full360 => tag(preset).to_string(),
                        Some(n) => format!("{} {w}x{h}", clean(n)),
                        None => format!("{w}x{h}"),
                    };
                    let many = if fps > export::FPS { format!(" {fps}fps") } else { String::new() };
                    free_name(&folder, &format!("{} {label}{many}", clean(&p.name)), "mp4")
                };
                let begun = Instant::now();
                let mut told = begun;
                let job = export::Job { project: &p, analysis: &a, cache: &cache, preset, size, fps, out: &out, ai: me.maker.lock().unwrap().is_some(), open: crate::encode::open, notes: Some(&me.root.join(HALVES)), make_room: &make_room };
                let mut on = |n: u64, total: u64| {
                    if told.elapsed() > Duration::from_millis(100) || n == total {
                        told = Instant::now();
                        let note = if n == total { json!("Finishing") } else { Value::Null };
                        tell("running", json!({"done": n, "total": total, "left": begun.elapsed().as_secs_f64() / n as f64 * (total - n) as f64, "note": note}));
                    }
                };
                let r = me.gpu().and_then(|g| g.during(|| export::run(&g, &job, &stop, &mut on)));
                match r {
                    Ok(r) => tell("done", json!({"report": r})),
                    Err(_) if stop.load(Ordering::Relaxed) => {
                        tell("cancelled", json!({}));
                        break;
                    }
                    Err(e) => tell("failed", json!({"message": format!("{e:#}")})),
                }
            }
            me.viewer.lean(false);
            *me.export.lock().unwrap() = None;
            me.emit(json!({"event": "export", "state": "idle"}));
        });
        Ok(())
    }

    /// Waits until the photos of a project are lined up to what it is locked to now.
    fn lined_up(&self, open: &Arc<AtomicBool>, stop: &AtomicBool) -> Result<()> {
        self.emit(json!({"event": "export", "state": "preparing", "done": 0, "total": 1, "note": "Lining up the photos"}));
        loop {
            match self.mine(open, |o| o.aligning) {
                Some(0) => return Ok(()),
                Some(_) if !stop.load(Ordering::Relaxed) => std::thread::sleep(Duration::from_millis(30)),
                Some(_) => bail!("cancelled"),
                None => bail!("The timelapse was closed before its photos were lined up."),
            }
        }
    }

    /// Before an export, makes the AI pictures it shows. Any that fail are shown by motion.
    fn prepare_ai(&self, want: &[usize], cache: &Path, set: &SetInfo, stop: &AtomicBool) {
        let Some(maker) = self.maker.lock().unwrap().clone() else { return };
        let failed = self.ai.lock().unwrap().failed.clone();
        let want: Vec<usize> = want.iter().copied().filter(|i| !failed.contains(i)).collect();
        for (k, &i) in want.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            self.emit(json!({"event": "export", "state": "preparing", "done": k, "total": want.len()}));
            // Waits for a picture being made in the background, but not past a cancel.
            let _one = loop {
                if let Ok(g) = self.making.try_lock() {
                    break g;
                }
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            if !crate::ai::ready_in(cache)(i) {
                if let Err(e) = crate::ai::make(&maker, cache, set, i, stop) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    self.ai.lock().unwrap().failed.extend(want[k..].iter().copied());
                    self.emit(json!({"event": "ai", "state": "failed", "message": crate::ai::plain(&e), "detail": format!("{e:#}")}));
                    return;
                }
            }
        }
        if !want.is_empty() {
            self.emit(json!({"event": "export", "state": "preparing", "done": want.len(), "total": want.len()}));
            // The preview shows them too.
            let _ = self.refresh(false);
        }
    }

    /// An error once the app is closing.
    fn go_on(&self) -> Result<()> {
        anyhow::ensure!(!self.quit.load(Ordering::Relaxed), "The app is closing.");
        Ok(())
    }

    /// Keeps the picture on the screen as a photo of its own, finished as in a video.
    fn save_picture(&self, v: &Value) -> Result<Value> {
        let (w, h, folder): (u32, u32, PathBuf) = (arg(v, "w")?, arg(v, "h")?, arg(v, "folder")?);
        let (p, a, cache) = self.with(|o| {
            o.timeline()?;
            Ok((o.history.now.clone(), o.analysis.clone(), o.dir.join("cache")))
        })?;
        let (now, ai) = (self.viewer.status(), self.maker.lock().unwrap().is_some());
        let (pic, poor) = export::picture(&self.gpu()?, &p, &a, &cache, ai, now.t, now.looking.then_some(now.cam), (w, h))?;
        let full = || format!("The picture can't be saved in {}.", folder.display());
        std::fs::create_dir_all(&folder).with_context(full)?;
        // One at a time, or two would choose the same name.
        static NAMING: Mutex<()> = Mutex::new(());
        let _one = NAMING.lock().unwrap_or_else(|e| e.into_inner());
        let path = free_name(&folder, &format!("{} {}x{}", clean(&p.name), pic.w, pic.h), "jpg");
        // Under another name first, so a full disk leaves nothing that looks like a picture. A phone
        // takes only pictures among pictures, so its ending stays.
        let part = path.with_extension("part.jpg");
        let whole = p.set.is_360 && p.view.projection == crate::project::Projection::Full;
        let b = if whole { crate::jpeg::encode_360(&pic.px, pic.w, pic.h, 95)? } else { crate::jpeg::encode(&pic.px, pic.w, pic.h, 95)? };
        let r = std::fs::write(&part, b).and_then(|()| std::fs::File::options().write(true).open(&part)?.sync_all()).and_then(|()| std::fs::rename(&part, &path));
        if r.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        r.with_context(full)?;
        Ok(json!({"path": path, "w": pic.w, "h": pic.h, "poor": poor}))
    }

    /// One gap seen each way it can be filled, `k` of the way across it. Changes nothing.
    fn gap_look(&self, v: &Value) -> Result<Value> {
        let (at, k, w, h): (usize, f32, u32, u32) = (arg(v, "at")?, arg(v, "k")?, arg(v, "w")?, arg(v, "h")?);
        let (mut p, a, cache, len) = self.with(|o| {
            let len = o.timeline()?.gaps.iter().find(|g| g.0 == at).map(|g| g.1).context("There is no gap there.")?;
            Ok((o.history.now.clone(), o.analysis.clone(), o.dir.join("cache"), len))
        })?;
        // Flow from photo to photo would hide the difference.
        if p.blend == crate::project::Blend::Flow {
            p.blend = crate::project::Blend::Crossfade;
        }
        let (k, size) = (k.clamp(0.0, 1.0), (w.clamp(16, 4096), h.clamp(16, 4096)));
        let f = (at - 1) as f32 + k * (len + 1) as f32;
        let maker = self.maker.lock().unwrap().clone();
        let mut files = Map::new();
        let mut problem = None;
        let gpu = self.gpu()?;
        use crate::project::GapChoice as G;
        for (name, how) in [("blend", G::Blend), ("motion", G::Motion), ("ai", G::Ai)] {
            self.go_on()?;
            p.gaps.insert(at as u32, how);
            if how == G::Ai {
                let Some(maker) = &maker else { continue };
                // Only the pictures either side of this point.
                let u = k * (len + 1) as f32;
                let ids: Vec<usize> = [u.floor(), u.ceil()].map(|j| crate::ai::made_id(at - 1, at + len, (j as usize).clamp(1, len) as f32 / (len + 1) as f32)).into();
                // When the in-betweener fails, the other two are still shown, and it is not tried again.
                let r = ids.iter().try_for_each(|&id| {
                    if self.ai.lock().unwrap().failed.contains(&id) {
                        bail!("It did not work before.");
                    }
                    // Waits for a picture being made in the background, but not past the end of the app.
                    let _one = loop {
                        match self.making.try_lock() {
                            Ok(g) => break g,
                            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
                            Err(_) => self.go_on()?,
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    };
                    if crate::ai::ready_in(&cache)(id) { Ok(()) } else { crate::ai::make(maker, &cache, &p.set, id, &self.quit) }
                });
                if let Err(e) = r {
                    self.ai.lock().unwrap().failed.extend(ids);
                    problem = Some(e);
                    continue;
                }
                // If the gap already uses AI, the preview shows them too.
                let _ = self.refresh(false);
            }
            let pic = export::still(&gpu, &p, &a, &cache, f, size)?;
            let file = cache.join(format!("gap-{name}-{:x}.jpg", crate::render::shot::hash(&(at, k.to_bits(), size, name, std::time::SystemTime::now()))));
            if let Ok(d) = std::fs::read_dir(&cache) {
                for e in d.flatten() {
                    if e.file_name().to_string_lossy().starts_with(&format!("gap-{name}-")) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
            std::fs::write(&file, crate::jpeg::encode(&pic.px, pic.w, pic.h, 90)?)?;
            files.insert(name.into(), json!(file));
        }
        let mut v = json!({"files": files});
        if let Some(e) = problem {
            v["ai_problem"] = json!(crate::ai::plain(&e));
            v["ai_detail"] = json!(format!("{e:#}"));
        }
        Ok(v)
    }

    /// Writes an analysis picture and returns its path.
    /// The colours of the picture on screen as it is now, or null if none came in time.
    fn colours(&self) -> Value {
        self.viewer.tap.lock().unwrap().want_colours = true;
        self.viewer.redraw();
        let end = std::time::Instant::now() + std::time::Duration::from_millis(700);
        while std::time::Instant::now() < end {
            if let Some(h) = self.viewer.tap.lock().unwrap().colours.take() {
                return json!(h);
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        self.viewer.tap.lock().unwrap().want_colours = false;
        Value::Null
    }

    /// A colour look worked out from photos across the section. Not applied: the app does that.
    fn auto_look(&self) -> Result<Value> {
        let (tl, cache, section) = self.with(|o| Ok((o.timeline()?.clone(), o.dir.join("cache"), o.history.now.section)))?;
        let used: Vec<usize> = (section[0] as usize..(section[1] as usize).min(tl.used.len())).filter(|i| tl.used[*i]).collect();
        if used.is_empty() {
            bail!("No photos left in this section.");
        }
        use rayon::prelude::*;
        let n = used.len().min(16);
        let photos: Vec<crate::jpeg::Rgb> = (0..n)
            .into_par_iter()
            .filter_map(|k| std::fs::read(crate::ingest::thumb_path(&cache, used[k * used.len() / n])).ok().and_then(|b| crate::jpeg::decode(&b).ok()))
            .collect();
        let l = crate::colour::auto(&photos);
        Ok(json!({"exposure": l.exposure, "contrast": l.contrast, "saturation": l.saturation, "warmth": l.warmth, "tint": l.tint, "shadows": l.shadows}))
    }

    fn picture(&self, v: &Value) -> Result<Value> {
        let kind: String = arg(v, "kind")?;
        let at = v.get("at").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let (tl, cache, section) = self.with(|o| Ok((o.timeline()?.clone(), o.dir.join("cache"), o.history.now.section)))?;
        let p = match kind.as_str() {
            "sky" => {
                // The photos are read once; turning the direction is then quick.
                let key = crate::render::shot::hash(&(&cache, section, &tl.used, &tl.poses));
                let mut g = self.dome.lock().unwrap();
                if g.as_ref().is_none_or(|(k, _)| *k != key) {
                    *g = Some((key, Arc::new(tools::sky_dome(&cache, &tl, section, &self.quit)?)));
                }
                let d = g.as_ref().unwrap().1.clone();
                drop(g);
                tools::sky_from(&d, at)
            }
            "slice" => tools::time_slice(&cache, &tl, section, at, &self.quit)?,
            _ => bail!("unknown picture {kind}"),
        };
        let f = cache.join(format!("{kind}-{:x}.jpg", crate::render::shot::hash(&(at.to_bits(), section, &tl.used, &tl.poses))));
        // Only the newest of each kind is kept, so turning a slider leaves no pile behind.
        if let Ok(d) = std::fs::read_dir(&cache) {
            for e in d.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with(&format!("{kind}-")) && n.ends_with(".jpg") && e.path() != f {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        std::fs::write(&f, crate::jpeg::encode(&p.px, p.w, p.h, 90)?)?;
        Ok(json!({"file": f, "w": p.w, "h": p.h}))
    }

    /// Helpers that fill in part of the edit. They answer with a `tool` event, unless their project
    /// was closed meanwhile.
    fn tool(self: &Arc<Self>, v: &Value) -> Result<()> {
        let (name, path): (String, Option<String>) = (arg(v, "name")?, arg(v, "path")?);
        let began = self.began()?;
        let told = name.clone();
        let crashed = move |me: &Arc<Inner>| {
            me.listening.store(false, Ordering::Relaxed);
            me.emit(json!({"event": "tool", "name": told}));
        };
        self.work(crashed, move |me| {
            let mut e = json!({"event": "tool", "name": name});
            match me.help(&name, path, &began) {
                Ok(true) => {}
                Ok(false) => return,
                Err(_) if me.mine(&began.open, |_| ()).is_none() => return,
                Err(x) => e["message"] = format!("{x:#}").into(),
            }
            me.emit(e);
        });
        Ok(())
    }

    fn began(&self) -> Result<Began> {
        self.with(|o| Ok(Began { project: o.history.now.clone(), analysis: o.analysis.clone(), timeline: o.timeline()?.clone(), cache: o.dir.join("cache"), open: o.cancel.clone() }))
    }

    /// Does what a helper is for. False when its project is not open any more.
    fn help(self: &Arc<Self>, name: &str, path: Option<String>, began: &Began) -> Result<bool> {
        let (p, tl) = (&began.project, &began.timeline);
        match name {
            "aurora" => {
                let (samples, how) = {
                    let how = crate::project::Aurora { fov: p.view.fov, ..Default::default() };
                    (crate::aurora::path(&began.analysis, tl, p.section, &how)?, how)
                };
                if !far_enough(&samples) {
                    bail!("There are too few photos here for a move.");
                }
                let done = self.edit_later(&began.open, "", |p| {
                    p.add_take(samples, Some("Aurora".into()));
                    p.takes.last_mut().unwrap().aurora = Some(how);
                    Ok(())
                })?;
                if done {
                    self.emit(json!({"event": "take"}));
                }
                Ok(done)
            }
            "level" => {
                let (pitch, roll) = tools::level(&began.cache, tl)?;
                self.edit_later(&began.open, "", |p| {
                    (p.view.level_pitch, p.view.level_roll) = (pitch, roll);
                    Ok(())
                })
            }
            "song" => {
                let f = path.context("no song")?;
                // Heard once its first second is read. The rest, and its beats, follow.
                self.listening.store(true, Ordering::Relaxed);
                let from = p.music.offset as f64;
                let song = Arc::new(crate::audio::Song::around(from, from + tl.duration()));
                let mut ear = crate::audio::Ear::default();
                let mut taken = Ok(true);
                let begun = &mut || {
                    // It is there, even if one of this name was missing before.
                    if self.mine(&began.open, |o| o.song = Some((f.clone(), true))).is_some() {
                        self.viewer.song(f.clone(), song.clone());
                    }
                    taken = self.edit_later(&began.open, "", |p| {
                        let m = &mut p.music;
                        if m.path.as_ref() != Some(&f) {
                            m.path = Some(f.clone());
                            [&mut m.beats, &mut m.loud, &mut m.wave, &mut m.rise].into_iter().for_each(|v| v.clear());
                        }
                        Ok(())
                    });
                };
                let read = song.read(Path::new(&f), begun, &mut |b| ear.hear(b));
                let done = read.and(taken);
                if let Ok(true) = done {
                    self.emit(json!({"event": "edited", "frames": false}));
                    self.heard(f, Arc::new(ear.done()));
                }
                self.listening.store(false, Ordering::Relaxed);
                done
            }
            _ => bail!("unknown tool {name}"),
        }
    }
}

/// Reads a game controller while the app runs, and tells the app when one comes or goes.
fn pad_loop(w: std::sync::Weak<Inner>) {
    use crate::pad::{Pad, Reader};
    let Some(mut reader) = Reader::new() else { return };
    let mut pad = Pad::default();
    let mut name: Option<String> = None;
    let mut last = std::time::Instant::now();
    let mut away = false;
    loop {
        // Polled often while in use, rarely while nothing is connected or nobody means us.
        std::thread::sleep(Duration::from_millis(if name.is_some() && !away { 8 } else { 500 }));
        let Some(i) = w.upgrade().filter(|i| !i.quit.load(Ordering::Relaxed)) else { return };
        away = i.away.load(Ordering::Relaxed);
        let read = reader.read();
        let now_name = read.as_ref().map(|r| r.0.clone());
        if now_name != name {
            name = now_name;
            i.emit(json!({"event": "pad", "name": name}));
        }
        let dt = last.elapsed().as_secs_f32().min(0.1);
        last = std::time::Instant::now();
        let Some((_, input)) = read else { continue };
        i.pad(&mut pad, &input, dt);
    }
}

/// Steering from outside the window.
impl Inner {
    /// Does what a controller asks for, `dt` seconds after it was last read.
    fn pad(self: &Arc<Self>, pad: &mut crate::pad::Pad, input: &crate::pad::Input, dt: f32) {
        use crate::pad::Press;
        let v = &self.viewer;
        let now = v.status();
        let (view, presses) = pad.step(input, dt, now.cam);
        // Heard all the same, so a button that is still held later does not count as pressed then.
        if now.duration <= 0.0 || self.away.load(Ordering::Relaxed) {
            return;
        }
        if let Some(c) = view {
            let mut g = self.outside.lock().unwrap();
            // A phone goes on from there.
            g.steer.from(c);
            self.turn(&mut g, c);
        }
        if !presses.is_empty() {
            self.wake(&mut self.outside.lock().unwrap());
        }
        for p in presses {
            match p {
                Press::Record => self.record(!now.recording, false),
                Press::Play => self.play(!now.playing, true),
                Press::Keyframe if !now.recording => {
                    if let Err(e) = self.key_here() {
                        self.emit(json!({"event": "trouble", "message": format!("{e:#}")}));
                    }
                }
                Press::BackToMove if !now.recording => v.look(None),
                Press::Recentre => {
                    if let Ok(c) = self.with(|o| Ok(o.timeline()?.camera(now.photo))) {
                        let mut g = self.outside.lock().unwrap();
                        g.steer.from(c);
                        self.turn(&mut g, c);
                    }
                }
                Press::Slower => v.rate(now.rate * 0.5),
                Press::Faster => v.rate(now.rate * 2.0),
                Press::Back => v.seek_photo((now.photo.round() - 1.0).max(0.0)),
                Press::Forward => v.seek_photo(now.photo.round() + 1.0),
                _ => {}
            }
        }
    }

    /// The window moves the preview on, and rests when all is still. This wakes it.
    fn wake(&self, g: &mut Outside) {
        if g.told.is_none_or(|t| t.elapsed() > Duration::from_millis(250)) {
            g.told = Some(Instant::now());
            self.emit(json!({"event": "awake"}));
        }
    }

    /// Turns the view, and notes that it was not the window.
    fn turn(&self, g: &mut Outside, c: Camera) {
        self.viewer.look(Some(c));
        g.turned = Some((self.viewer.status().cam, Instant::now()));
        self.wake(g);
    }

    /// Without a move, a view turned from outside becomes the framing, as one turned with the
    /// mouse does when it is let go. Beside a move it stays a look-around.
    fn keep_view(self: &Arc<Self>) {
        let s = self.viewer.status();
        if s.recording {
            return;
        }
        let Some((c, _)) = self.outside.lock().unwrap().turned.take() else { return };
        // Turned on by the mouse since, or gone back to the move.
        if !s.looking || s.cam != c {
            return;
        }
        let view = |p: &Project| (p.keys.is_empty() && p.takes.iter().all(|t| !t.enabled)).then(|| p.view.clone());
        let Ok(Some(v)) = self.with(|o| Ok(view(&o.history.now))) else { return };
        let half = |d: f32| (d + 180.0).rem_euclid(360.0) - 180.0;
        let (yaw, pitch) = (half(c.yaw), half(c.pitch));
        let same = half(yaw - v.yaw).abs().max(half(pitch - v.pitch).abs()).max((c.fov - v.fov).abs()) < 0.05;
        // The whole 360 has no framing.
        if !same && v.projection != crate::project::Projection::Full {
            let kept = self.edit("view", |p| {
                (p.view.yaw, p.view.pitch, p.view.fov) = (yaw, pitch, c.fov);
                Ok(())
            });
            if kept.is_err() {
                return;
            }
            let _ = self.with(|o| {
                o.history.settle();
                Ok(())
            });
        }
        let g = self.outside.lock().unwrap();
        // Unless it was turned on meanwhile.
        if g.turned.is_none() && self.viewer.status().cam == c {
            self.viewer.look(None);
        }
    }

    /// Playing shows the planned move, not where a phone still points. With `drop`, a look-around
    /// that was not kept goes first, as the app does it for its own buttons.
    fn play(self: &Arc<Self>, on: bool, drop: bool) {
        if on && !self.viewer.status().recording {
            self.outside.lock().unwrap().steer.aim = false;
            self.keep_view();
            if drop {
                self.viewer.look(None);
            }
        }
        self.viewer.play(on);
    }

    /// Starts or ends a recording. One that a linked phone begins follows it.
    fn record(self: &Arc<Self>, on: bool, phone: bool) {
        let new = on && !self.viewer.status().recording;
        if new {
            self.keep_view();
        }
        {
            let mut g = self.outside.lock().unwrap();
            if new {
                g.recording = phone;
            }
            if phone {
                g.steer.aim = on;
                g.steer.from(self.viewer.status().cam);
            }
        }
        self.viewer.record(on);
    }

    /// However a recording ended, the move can then be watched in peace.
    fn recorded(&self) {
        let mut g = self.outside.lock().unwrap();
        (g.recording, g.turned) = (false, None);
        if std::mem::take(&mut g.steer.aim) {
            self.viewer.look(None);
        }
    }

    /// Now and then: keeps a view that came to rest, and ends what a phone left behind.
    fn tend(self: &Arc<Self>) {
        let (rests, lost) = {
            let mut g = self.outside.lock().unwrap();
            let gone = g.left.is_some_and(|t| t.elapsed() > COMES_BACK);
            if gone {
                (g.left, g.steer.aim) = (None, false);
            }
            (g.turned.is_some_and(|t| t.1.elapsed() > RESTS), (gone && g.recording).then_some(g.word))
        };
        if let Some((word, mut r)) = lost.and_then(|w| Some((w, self.viewer.cut()?))) {
            // The view stood still since then.
            r.retain(|s| s.f <= word);
            self.recorded();
            self.viewer.look(None);
            self.add_take(r, None);
        } else if rests {
            self.keep_view();
        }
    }
}

/// One video to export: a preset, or a preset with a size or a number of pictures of the user's choosing.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Item {
    Plain(Preset),
    /// The name tells shapes of the same size apart in the file name.
    Chosen { preset: Preset, w: Option<u32>, h: Option<u32>, name: Option<String>, fps: Option<u32> },
}

/// The size, the name of the shape, and the pictures a second.
type Asked = (Preset, Option<(u32, u32)>, Option<String>, u32);

impl Item {
    fn split(self) -> Result<Asked> {
        let (preset, size, name, fps) = match self {
            Item::Plain(p) => (p, None, None, None),
            Item::Chosen { preset, w, h, name, fps } => (preset, w.zip(h), name, fps),
        };
        let fps = fps.unwrap_or(export::FPS);
        if fps != 30 && fps != 60 {
            bail!("A video can have 30 or 60 pictures a second, not {fps}.");
        }
        Ok((preset, size, name, fps))
    }
}

/// The phone's side of the app. Does not keep the app alive.
struct Link(std::sync::Weak<Inner>);

impl Desk for Link {
    fn said(&self, s: Said) {
        let Some(i) = self.0.upgrade() else { return };
        let v = &i.viewer;
        {
            let mut g = i.outside.lock().unwrap();
            g.word = v.status().photo;
            // An answer to a picture asks for nothing, and must not touch the view.
            if s == (Said { got: s.got, ..Default::default() }) {
                return;
            }
            i.wake(&mut g);
        }
        if let Some(r) = s.rate {
            v.rate(r);
        }
        if let Some(on) = s.play.filter(|on| !on || !v.status().recording) {
            i.play(on, true);
            if on {
                return;
            }
        }
        if let Some(on) = s.record {
            return i.record(on, true);
        }
        let now = v.status();
        let mut g = i.outside.lock().unwrap();
        // Starts from what is on screen unless the phone itself brought the view there.
        let fresh = !now.looking || g.turned.is_none_or(|t| t.0 != now.cam);
        if fresh || s.aim.is_some() {
            g.steer.from(now.cam);
        }
        if let Some(on) = s.aim {
            g.steer.aim = on;
        }
        if s.recentre == Some(true) {
            let home = i.with(|o| Ok(o.timeline()?.camera(now.photo)));
            g.steer.from(home.unwrap_or(now.cam));
            g.steer.aim = true;
        }
        let follows = g.steer.aim && s.q.is_some();
        // The view is the phone's from the first moment on, or it would start anew each time.
        let begins = s.aim == Some(true) || s.recentre == Some(true) || follows && fresh;
        if g.steer.apply(&s) || begins {
            let c = g.steer.cam;
            i.turn(&mut g, c);
            if let Some((shown, _)) = g.turned.filter(|_| s.drag.is_some() || s.zoom.is_some()) {
                g.steer.ends_at(shown);
            }
        } else if let Some(t) = g.turned.as_mut().filter(|_| follows) {
            // Held still it is still in use.
            t.1 = Instant::now();
        }
        drop(g);
        if s.aim == Some(false) {
            i.keep_view();
        }
    }

    fn told(&self) -> Told {
        let none = Told { open: false, playing: false, recording: false, aim: false, rate: 1.0, t: 0.0, duration: 0.0, aspect: 0.0 };
        let Some(i) = self.0.upgrade() else { return none };
        let s = i.viewer.status();
        let aim = i.outside.lock().unwrap().steer.aim;
        Told { open: s.duration > 0.0, playing: s.playing, recording: s.recording, aim, rate: s.rate, t: s.t as f32, duration: s.duration as f32, ..none }
    }

    fn linked(&self, on: bool) {
        let Some(i) = self.0.upgrade() else { return };
        {
            let mut g = i.outside.lock().unwrap();
            g.left = (!on).then(Instant::now);
            // Whichever phone comes, it points elsewhere than the last one did.
            if on {
                g.steer.from(i.viewer.status().cam);
            }
        }
        i.viewer.watched(on);
        i.viewer.redraw();
        i.emit(json!({"event": "remote", "linked": on}));
    }
}

impl Inner {
    /// Where imports have put photos so far: in the library, and in folders chosen for that.
    fn import_places(&self) -> Vec<PathBuf> {
        let more = std::fs::read(self.root.join("imports.json")).ok().and_then(|b| serde_json::from_slice::<Vec<PathBuf>>(&b).ok());
        std::iter::once(self.root.join("photos")).chain(more.unwrap_or_default()).collect()
    }
    fn imports_go_to(&self, photos: &Path) {
        let mut all = self.import_places();
        if !all.iter().any(|p| p == photos) {
            all.push(photos.into());
            let _ = std::fs::create_dir_all(&self.root);
            let _ = serde_json::to_vec(&all[1..]).map(|b| std::fs::write(self.root.join("imports.json"), b));
        }
    }

    /// The folders in all those places. A drive that is asleep or gone may take long to say so, and
    /// is not waited for.
    fn import_folders(&self, to: Option<PathBuf>) -> Vec<PathBuf> {
        let (tx, rx) = std::sync::mpsc::channel();
        for p in self.import_places().into_iter().chain(to) {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let all = std::fs::read_dir(p).into_iter().flatten().flatten().map(|d| d.path());
                let _ = tx.send(all.collect::<Vec<_>>());
            });
        }
        drop(tx);
        let (mut all, end) = (vec![], Instant::now() + Duration::from_millis(700));
        while let Ok(more) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            all.extend(more);
        }
        all
    }

    /// Clears what imports left behind when the app ended in the middle of them.
    fn tidy_imports(&self) {
        self.import_places().iter().for_each(|p| crate::video_in::tidy(p));
        // Videos a phone copied from other apps. Songs and pictures stay: projects use them.
        let Ok(picked) = std::fs::read_dir(self.root.join("picked")) else { return };
        for p in picked.flatten().map(|p| p.path()) {
            let old = p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t > Duration::from_secs(86_400)));
            // Each in a folder of its own, but for those of earlier versions.
            let f = if p.is_dir() { std::fs::read_dir(&p).ok().and_then(|mut d| d.next()?.ok()).map_or(p.clone(), |f| f.path()) } else { p.clone() };
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !old || !crate::video_in::is_video(&f) || self.project_uses(&name) {
                continue;
            }
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    }
    /// Whether any project names this file.
    fn project_uses(&self, name: &str) -> bool {
        let all = std::fs::read_dir(self.root.join("projects")).into_iter().flatten().flatten();
        all.filter_map(|d| std::fs::read(d.path().join("project.json")).ok()).any(|b| String::from_utf8_lossy(&b).contains(name))
    }

    /// A camera clip for the start screen, with a small picture of it kept in the library.
    fn clip_model(&self, p: &Path, made: &[PathBuf]) -> Result<Value> {
        let c = crate::osv::read(p)?;
        let dir = self.root.join("strips").join("osv");
        let _ = std::fs::create_dir_all(&dir);
        let thumb = dir.join(format!("{}-{}.jpg", p.file_stem().unwrap_or_default().to_string_lossy(), c.bytes));
        let thumb = (thumb.is_file() || crate::osv::thumb(p, &thumb).is_ok()).then_some(thumb);
        let m = json!({
            "path": p, "name": p.file_name().unwrap_or_default().to_string_lossy(), "frames": c.frames, "interval_s": c.interval_s, "guessed": c.guessed,
            "start": crate::osv::start_text(&c), "thumb": thumb,
        });
        Ok(with_imported(m, p, crate::osv::stamp(&c), made))
    }
}

/// Adds how many photos were made from a clip or video before, and where they are.
fn with_imported(mut m: Value, video: &Path, stamp: String, made: &[PathBuf]) -> Value {
    if let Some((dir, n)) = crate::video_in::made_before(made, &video.file_stem().unwrap_or_default().to_string_lossy(), &stamp) {
        m["imported"] = n.into();
        m["folder"] = json!(dir);
    }
    // As the set made from it has it.
    m["stamp"] = stamp.into();
    m
}

fn set_facts(s: &SetInfo) -> Value {
    let f = &s.files[0];
    json!({
        "id": s.id, "camera": s.camera, "stamp": s.stamp, "count": s.files.len(), "interval": s.interval_s, "is_360": s.is_360, "fov": s.width_seen(),
        "first_ms": f.time_ms, "last_ms": s.files[s.files.len() - 1].time_ms, "width": f.width, "height": f.height,
        "bytes": s.files.iter().map(|f| f.size).sum::<u64>(),
    })
}

fn bench_report(mut b: Vec<[f32; 2]>) -> Value {
    if b.len() < 5 {
        return Value::Null;
    }
    // The first pictures still load photos.
    b.drain(..2);
    let mut q = |k: usize| {
        b.sort_by(|x, y| x[k].total_cmp(&y[k]));
        let at = |p: f32| b[((b.len() - 1) as f32 * p) as usize][k];
        json!({"half": at(0.5), "p95": at(0.95), "p99": at(0.99), "worst": at(1.0)})
    };
    let (draw, gap) = (q(0), q(1));
    json!({"pictures": b.len(), "draw_ms": draw, "gap_ms": gap})
}

fn tag(p: Preset) -> &'static str {
    match p {
        Preset::Vertical => "vertical",
        Preset::Flat => "flat",
        Preset::Flat4k => "flat 4K",
        Preset::Planet => "planet",
        Preset::Full360 => "360",
    }
}

/// Where the picture a project opens with is kept. The name belongs to the saved edit, so one
/// from before a change is never taken for it.
fn first_picture(dir: &Path) -> Option<PathBuf> {
    let edit = std::fs::read(dir.join("project.json")).ok()?;
    Some(dir.join("cache").join(format!("first-{:08x}.jpg", crc32fast::hash(&edit))))
}

/// Project folders are named by us. Anything that could lead elsewhere is refused.
fn folder_name(s: &str) -> Result<&str> {
    let mut parts = Path::new(s).components();
    let one = matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(n)), None) if n == s);
    // Elsewhere photos may well have a colon in their names. On Windows it leads to other drives.
    if !one || s.starts_with('.') || cfg!(windows) && s.contains(':') {
        bail!("bad project name");
    }
    Ok(s)
}

/// Puts previews and measurements in a second place. A picture made anew takes the place of the old
/// file and leaves the other one alone, so the disk keeps one of each where it can.
fn share(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for f in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let at = to.join(f.file_name());
        if f.path().is_dir() {
            share(&f.path(), &at)?;
        } else if f.path().extension().is_none_or(|e| e != "jpg") || std::fs::hard_link(f.path(), &at).is_err() {
            std::fs::copy(f.path(), &at)?;
        }
    }
    Ok(())
}

/// Says no when another window of the app has this project open. What it gives is kept while open.
fn only_window(dir: &Path) -> Result<Option<std::fs::File>> {
    let Ok(f) = std::fs::File::create(dir.join("lock")) else { return Ok(None) };
    match f.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => bail!("This timelapse is open in another window."),
        // Not every drive can lock files.
        _ => Ok(Some(f)),
    }
}

/// Where halves of videos are written down, in the app's own folder.
const HALVES: &str = "halves";

/// About what a preview and its small picture take.
const PREVIEW_ROOM: u64 = 800_000;

/// Whether an import fits: previews beside the project, copies in `store`.
fn room(set: &SetInfo, cache: &Path, store: Option<&Path>) -> Result<()> {
    let done = std::fs::read_dir(cache).map_or(0, |d| d.flatten().filter(|f| f.file_name().to_string_lossy().starts_with('p')).count());
    let previews = set.files.len().saturating_sub(done) as u64 * PREVIEW_ROOM;
    let copies: u64 = store.map_or(0, |to| set.files.iter().filter(|f| !catalog::library_path(to, set, f).exists()).map(|f| f.size).sum());
    let one = store.is_some_and(|to| same_drive(to, cache));
    let fits = |at: &Path, need: u64, what: &str| {
        // Some room is left for the rest of the computer.
        match crate::tools::free_bytes(at).filter(|free| need > 0 && *free < need + (2 << 30)) {
            Some(free) => bail!("There is not enough room {what}. They need {:.1} GB and {:.1} GB is free.", need as f64 / 1e9, free as f64 / 1e9),
            None => Ok(()),
        }
    };
    if let Some(to) = store {
        fits(to, if one { copies + previews } else { copies }, "to copy these photos")?;
    }
    if one { Ok(()) } else { fits(cache, previews, "for the previews of these photos") }
}

/// Whether both are on the same drive. The nearest folders there are count.
fn same_drive(a: &Path, b: &Path) -> bool {
    let of = |p: &Path| {
        let p = p.ancestors().find(|p| p.exists())?;
        #[cfg(windows)]
        {
            let mut at = [0u16; 512];
            unsafe { windows::Win32::Storage::FileSystem::GetVolumePathNameW(&windows::core::HSTRING::from(p.as_os_str()), &mut at) }.ok()?;
            Some(String::from_utf16_lossy(&at[..at.iter().position(|c| *c == 0)?]).to_lowercase())
        }
        #[cfg(not(windows))]
        Some(std::os::unix::fs::MetadataExt::dev(&std::fs::metadata(p).ok()?))
    };
    of(a).is_some_and(|x| of(b) == Some(x))
}

/// A name that works as a file name everywhere.
fn clean(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let t = t.trim().trim_end_matches('.');
    if t.is_empty() { "Timelapse".into() } else { t.into() }
}

fn free_name(dir: &Path, name: &str, ending: &str) -> PathBuf {
    let mut p = dir.join(format!("{name}.{ending}"));
    let mut i = 2;
    while p.exists() {
        p = dir.join(format!("{name} {i}.{ending}"));
        i += 1;
    }
    p
}

/// The drive `p` is on, where these systems put the ones that are plugged in.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn removable(p: &Path) -> Option<PathBuf> {
    // The number of folders above a drive's own: /media/<user>/<drive>, /Volumes/<drive>.
    let places = [("/run/media", 2), ("/media", 2), ("/mnt", 1), ("/Volumes", 1)];
    let (at, more) = places.into_iter().find(|(d, _)| p.starts_with(d))?;
    let deep = Path::new(at).components().count() + more;
    (p.components().count() >= deep).then(|| p.components().take(deep).collect())
}

/// Whether the drive is a camera's, or was formatted by one.
fn camera_drive(p: &Path) -> bool {
    #[cfg(windows)]
    let root = p.ancestors().last().map(Path::to_path_buf);
    #[cfg(target_os = "android")]
    let root = Some(p.components().take(3).collect::<PathBuf>());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let root = removable(p);
    root.is_some_and(|r| r.join("DCIM").is_dir())
}

/// Photos on a removable drive are copied. Others are used where they are.
fn on_card(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        let Some(root) = p.ancestors().last() else { return false };
        let kind = unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(&HSTRING::from(root.as_os_str())) };
        // 2 is removable. Some cameras show up as a fixed disk with only a DCIM folder.
        kind == 2 || (root.join("DCIM").is_dir() && !root.join("Windows").is_dir())
    }
    #[cfg(target_os = "android")]
    {
        // The phone's own storage is "emulated"; cards and cameras are mounted beside it.
        let own = p.starts_with("/storage/emulated") || p.starts_with("/storage/self");
        (p.starts_with("/storage") && !own) || p.starts_with("/mnt/media_rw")
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        removable(p).is_some_and(|root| root.join("DCIM").is_dir())
    }
}

#[cfg(test)]
mod tests;
