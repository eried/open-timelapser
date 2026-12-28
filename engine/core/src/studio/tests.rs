use super::*;
use crate::rot::Pose;
use crate::synth::{frame, Scene as Pretend};
use crate::viewer::Memory;

mod timing;
mod song;
mod steering;

struct Rig {
    dir: tempfile::TempDir,
    studio: Studio,
    events: Arc<Mutex<Vec<Value>>>,
    last: Arc<Mutex<(u32, u32, Vec<u8>)>>,
    /// The size and mean brightness of everything shown.
    shown: Arc<Mutex<Vec<(u32, u32, f64)>>>,
}

impl Rig {
    fn new(n: usize) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("shots")).unwrap();
        for i in 0..n {
            let s = Pretend { pose: Pose::new(0.0, (i as f32 * 0.3).sin(), 0.0), light: if i == 9 { 1.4 } else { 1.0 }, ..Default::default() };
            let f = frame(&s, 1024, 512);
            let p = dir.path().join("shots").join(format!("IMG_20260101_200000_00_{:03}.jpg", i + 1));
            std::fs::write(&p, crate::jpeg::encode(&f.px, f.w, f.h, 92).unwrap()).unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i as u64 * 5);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        Self::over(dir)
    }
    fn over(dir: tempfile::TempDir) -> Rig {
        let gpu = Gpu::new().unwrap();
        let events: Arc<Mutex<Vec<Value>>> = Default::default();
        let last: Arc<Mutex<(u32, u32, Vec<u8>)>> = Default::default();
        let (e, l) = (events.clone(), last.clone());
        let shown: Arc<Mutex<Vec<(u32, u32, f64)>>> = Default::default();
        let all = shown.clone();
        let out = Memory::new(gpu.clone(), move |w, h, b| {
            all.lock().unwrap().push((w, h, b.iter().map(|v| *v as u64).sum::<u64>() as f64 / b.len() as f64));
            *l.lock().unwrap() = (w, h, b);
        });
        let studio = Studio::new(dir.path().join("library"), gpu.clone(), gpu, Box::new(out), (1024, 512), 24, Arc::new(move |v| e.lock().unwrap().push(v)));
        Rig { dir, studio, events, last, shown }
    }
    fn ask(&self, v: Value) -> Result<Value, String> {
        let r: Value = serde_json::from_str(&self.studio.call(&v.to_string())).unwrap();
        match r.get("error") {
            Some(e) => Err(e.as_str().unwrap().into()),
            None => Ok(r["ok"].clone()),
        }
    }
    fn go(&self, v: Value) -> Value {
        self.ask(v.clone()).unwrap_or_else(|e| panic!("{v}: {e}"))
    }
    fn wait(&self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        // Long, as everything may be drawn by a busy processor.
        let until = Instant::now() + Duration::from_secs(300);
        loop {
            if let Some(v) = self.events.lock().unwrap().iter().find(|v| f(v)) {
                return v.clone();
            }
            assert!(Instant::now() < until, "waited for {what}, got {:?}", self.events.lock().unwrap());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn event(&self, name: &str) -> Value {
        self.wait(name, |v| v["event"] == name)
    }
    fn forget(&self) {
        self.events.lock().unwrap().clear();
    }
    fn open(&self, copy: bool) {
        self.go(json!({"op": "scan", "folders": [self.dir.path().join("shots")]}));
        let s = self.event("sets");
        assert_eq!(s["sets"].as_array().unwrap().len(), 1);
        self.go(json!({"op": "open", "set": s["sets"][0]["id"], "copy": copy}));
        self.event("ready");
    }
    /// Plays for a while as if a 60 Hz screen were asking.
    fn run(&self, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            self.studio.viewer().tick();
            let next = Instant::now() + Duration::from_micros(16_600);
            // Short sleeps take four times as long on GitHub's Macs.
            while cfg!(target_os = "macos") && Instant::now() < next {
                std::thread::yield_now();
            }
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    }
    /// Waits until pictures have come and stopped changing.
    fn still(&self) {
        // Long, as some computers draw all this with the processor.
        let until = Instant::now() + Duration::from_secs(120);
        while !self.studio.viewer().rested() {
            assert!(Instant::now() < until, "the preview does not settle");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn copies_go_with_their_project_only_when_asked_and_when_nobody_else_uses_them() {
    let r = Rig::new(12);
    let shots = r.dir.path().join("shots");
    r.open(true);
    let id = r.go(json!({"op": "project"}))["id"].as_str().unwrap().to_string();
    r.go(json!({"op": "close"}));
    let of = |id: &str| r.go(json!({"op": "projects"})).as_array().unwrap().iter().find(|p| p["id"] == id).cloned().unwrap();
    let folder = PathBuf::from(of(&id)["folder"].as_str().unwrap());
    let photos = || std::fs::read_dir(&folder).map_or(0, |d| d.count());
    assert!(of(&id)["own"] == true && photos() == 12);
    // A second edit needs them.
    let two = r.go(json!({"op": "duplicate_project", "id": id})).as_str().unwrap().to_string();
    assert_eq!((of(&id)["own"].clone(), of(&two)["own"].clone()), (json!(false), json!(false)));
    assert!(r.ask(json!({"op": "delete_project", "id": two, "copies": true})).is_err());
    assert_eq!(photos(), 12);
    r.go(json!({"op": "delete_project", "id": two}));
    assert_eq!(photos(), 12, "nobody asked");
    // Something of the user's own beside them stays.
    std::fs::write(folder.join("notes.txt"), "mine").unwrap();
    r.go(json!({"op": "delete_project", "id": id, "copies": true}));
    assert_eq!(photos(), 1);
    assert_eq!(walk(&shots).len(), 12, "the card is untouched");
    // Photos used where they are can't be deleted at all.
    r.open(false);
    let id = r.go(json!({"op": "project"}))["id"].as_str().unwrap().to_string();
    r.go(json!({"op": "close"}));
    assert_eq!(of(&id)["own"], false);
    assert!(r.ask(json!({"op": "delete_project", "id": id, "copies": true})).is_err());
    assert_eq!(walk(&shots).len(), 12);
}

#[test]
fn open_review_undo_and_reopen() {
    let r = Rig::new(20);
    r.open(false);
    let m = r.go(json!({"op": "project"}));
    assert_eq!(m["review"], json!([9]));
    assert_eq!(m["edit"]["section"], json!([0, 20]));
    r.go(json!({"op": "exclude_review"}));
    let f = r.go(json!({"op": "frames"}));
    assert_eq!(f["used"][9], false);
    r.go(json!({"op": "edit", "patch": {"decisions": {"9": true, "3": false}}}));
    assert_eq!(r.go(json!({"op": "frames"}))["used"][9], true);
    r.go(json!({"op": "edit", "patch": {"decisions": {"3": null}}}));
    assert_eq!(r.go(json!({"op": "frames"}))["used"][3], true);
    (0..3).for_each(|_| { r.go(json!({"op": "undo"})); });
    let m = r.go(json!({"op": "project"}));
    assert_eq!((m["review"].clone(), m["undo"].clone(), m["redo"].clone()), (json!([9]), json!(false), json!(true)));

    r.go(json!({"op": "edit", "patch": {"name": "First night", "pace": {"length": 4.0}}}));
    r.go(json!({"op": "close"}));
    assert!(r.ask(json!({"op": "project"})).unwrap_err().contains("No timelapse is open"));
    let list = r.go(json!({"op": "projects"}));
    assert_eq!(list[0]["name"], "First night");
    r.forget();
    r.go(json!({"op": "open", "project": list[0]["id"]}));
    r.event("ready");
    assert!((r.go(json!({"op": "project"}))["duration"].as_f64().unwrap() - 4.0).abs() < 1e-3);
    // A colon or a backslash is a letter like any other outside Windows.
    for bad in ["..", "a/b", if cfg!(windows) { "C:\\x" } else { "/x" }, ""] {
        assert!(r.ask(json!({"op": "delete_project", "id": bad})).is_err(), "{bad}");
    }
    r.go(json!({"op": "delete_project", "id": list[0]["id"]}));
    assert_eq!(r.go(json!({"op": "projects"})), json!([]));
    assert_eq!(std::fs::read_dir(r.dir.path().join("shots")).unwrap().count(), 20, "photos stay");
}

#[test]
fn copying_reads_once_and_uses_the_copies() {
    let r = Rig::new(12);
    r.open(true);
    r.go(json!({"op": "close"}));
    std::fs::remove_dir_all(r.dir.path().join("shots")).unwrap();
    let id = r.go(json!({"op": "projects"}))[0]["id"].clone();
    r.forget();
    r.go(json!({"op": "open", "project": id, "copy": false}));
    r.event("ready");
    let out = r.dir.path().join("out");
    r.go(json!({"op": "export", "presets": ["planet"], "folder": out}));
    r.wait("idle export", |v| v["state"] == "idle");
    let done = r.wait("finished export", |v| v["state"] == "done");
    assert!(Path::new(done["report"]["path"].as_str().unwrap()).exists());
}

#[test]
fn moving_copies_to_the_chosen_folder_then_empties_the_card() {
    let r = Rig::new(6);
    let to = r.dir.path().join("my photos");
    r.go(json!({"op": "scan", "folders": [r.dir.path().join("shots")]}));
    let s = r.event("sets");
    r.go(json!({"op": "open", "set": s["sets"][0]["id"], "to": to, "move": true}));
    r.event("ready");
    let moved = r.event("moved");
    assert_eq!((moved["moved"].as_u64(), moved["kept"].as_u64()), (Some(6), Some(0)));
    let left = std::fs::read_dir(r.dir.path().join("shots")).unwrap().count();
    assert_eq!(left, 0, "the card is empty");
    let copies: Vec<_> = walk(&to);
    assert_eq!(copies.iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).count(), 6);
    // The project now reads the copies.
    r.go(json!({"op": "close"}));
    let saved = std::fs::read_to_string(r.dir.path().join("library").join("projects").join(s["sets"][0]["id"].as_str().unwrap()).join("project.json")).unwrap();
    let p: Project = serde_json::from_str(&saved).unwrap();
    assert!(p.set.files.iter().all(|f| f.path.starts_with(&to) && f.path.exists()));
}

#[test]
fn copying_to_a_folder_leaves_the_card_alone() {
    let r = Rig::new(4);
    let to = r.dir.path().join("elsewhere");
    r.go(json!({"op": "scan", "folders": [r.dir.path().join("shots")]}));
    let s = r.event("sets");
    r.go(json!({"op": "open", "set": s["sets"][0]["id"], "to": to}));
    r.event("ready");
    assert_eq!(std::fs::read_dir(r.dir.path().join("shots")).unwrap().count(), 4);
    assert_eq!(walk(&to).iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).count(), 4);
    assert!(!r.events.lock().unwrap().iter().any(|v| v["event"] == "moved"));
}

/// The photos as they lie on disk, by name.
fn jpgs(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = walk(d).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
    v.sort();
    v
}

/// The copies lie where they would be copied to, as when the folder they are in is on a drive that
/// can be taken out, and is looked through again.
#[test]
fn moving_photos_to_where_they_are_keeps_them() {
    let r = Rig::new(6);
    let to = r.dir.path().join("my photos");
    r.go(json!({"op": "scan", "folders": [r.dir.path().join("shots")]}));
    let id = r.event("sets")["sets"][0]["id"].clone();
    r.go(json!({"op": "open", "set": id, "to": to, "copy": true}));
    r.event("ready");
    r.go(json!({"op": "close"}));
    r.go(json!({"op": "delete_project", "id": id}));
    assert_eq!(r.find(&to), id);
    r.forget();
    r.go(json!({"op": "open", "set": id, "to": to, "copy": true, "move": true}));
    r.event("ready");
    assert_eq!(jpgs(&to).len(), 6, "the only photos there are");
    r.go(json!({"op": "close"}));
}

/// The project was made from copies. Moving the same photos from the card must not take those.
#[test]
fn moving_photos_that_were_copied_before_keeps_the_copies() {
    let r = Rig::new(6);
    let to = r.dir.path().join("my photos");
    r.go(json!({"op": "scan", "folders": [r.dir.path().join("shots")]}));
    let id = r.event("sets")["sets"][0]["id"].clone();
    r.go(json!({"op": "open", "set": id, "to": to, "copy": true}));
    r.event("ready");
    r.go(json!({"op": "close"}));
    r.forget();
    r.go(json!({"op": "open", "set": id, "to": to, "copy": true, "move": true}));
    r.event("ready");
    assert_eq!(jpgs(&to).len(), 6, "the copies stay");
    r.go(json!({"op": "close"}));
}

impl Rig {
    fn library(&self) -> PathBuf {
        self.dir.path().join("library")
    }
    /// The edit as it lies on the disk.
    fn saved(&self, id: &Value) -> Project {
        Project::load(&self.library().join("projects").join(id.as_str().unwrap()).join("project.json")).unwrap()
    }
    /// Looks through a folder and gives the only set in it.
    fn find(&self, folder: &Path) -> Value {
        self.forget();
        self.go(json!({"op": "scan", "folders": [folder]}));
        let s = self.event("sets");
        assert_eq!(s["sets"].as_array().unwrap().len(), 1, "{s}");
        s["sets"][0]["id"].clone()
    }
    /// Opens something and waits until its photos are there.
    fn enter(&self, how: Value) {
        self.forget();
        self.go(how);
        self.event("ready");
    }
}

fn shots_are_a_card(p: &Path) -> bool {
    p.components().any(|c| c.as_os_str() == "shots")
}

#[test]
fn a_project_opened_from_the_card_stays_there() {
    let r = Rig::new(6);
    *r.studio.0.card.lock().unwrap() = shots_are_a_card;
    let shots = r.dir.path().join("shots");
    let id = r.find(&shots);
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    r.go(json!({"op": "close"}));
    // From the list of projects, without a word on copying.
    r.enter(json!({"op": "open", "project": id}));
    r.go(json!({"op": "close"}));
    assert!(r.saved(&id).set.files.iter().all(|f| f.path.starts_with(&shots)), "the photos are still used from the card");
    assert!(jpgs(&r.library().join("photos")).is_empty(), "nothing is copied unasked");
}

#[test]
fn copying_cut_short_goes_on_into_the_same_folder() {
    let r = Rig::new(40);
    *r.studio.0.card.lock().unwrap() = shots_are_a_card;
    let to = r.dir.path().join("my photos");
    let id = r.find(&r.dir.path().join("shots"));
    r.go(json!({"op": "open", "set": id, "copy": true, "to": to}));
    r.go(json!({"op": "close"}));
    assert_eq!(r.saved(&id).copying_to.as_ref(), Some(&to));
    r.enter(json!({"op": "open", "project": id}));
    r.go(json!({"op": "close"}));
    let p = r.saved(&id);
    assert!(p.copying_to.is_none() && p.set.files.iter().all(|f| f.path.starts_with(&to) && f.path.exists()));
    assert_eq!(jpgs(&to).len(), 40);
    assert!(jpgs(&r.library().join("photos")).is_empty(), "no second copy elsewhere");
}

#[test]
fn photos_moved_to_another_folder_are_found_again() {
    let r = Rig::new(6);
    let id = r.find(&r.dir.path().join("shots"));
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    r.go(json!({"op": "edit", "patch": {"name": "Moved"}}));
    r.go(json!({"op": "close"}));
    let new = r.dir.path().join("another drive");
    std::fs::rename(r.dir.path().join("shots"), &new).unwrap();
    r.forget();
    r.go(json!({"op": "open", "project": id}));
    let told = r.event("trouble");
    assert!(told["message"].as_str().unwrap().contains("not where they were"), "{told}");
    r.event("ready");
    r.go(json!({"op": "close"}));
    assert_eq!(r.find(&new), id);
    r.enter(json!({"op": "open", "project": id}));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["name"], "Moved");
    let out = r.dir.path().join("out");
    r.go(json!({"op": "export", "presets": ["planet"], "folder": out}));
    let end = r.wait("an end", |v| v["event"] == "export" && (v["state"] == "done" || v["state"] == "failed"));
    assert_eq!(end["state"], "done", "{end}");
}

#[test]
fn a_project_can_have_a_second_edit() {
    let r = Rig::new(6);
    let shots = r.dir.path().join("shots");
    let id = r.find(&shots);
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    r.go(json!({"op": "edit", "patch": {"name": "Night"}}));
    let second = r.go(json!({"op": "duplicate_project", "id": id}));
    assert_ne!(second, id);
    r.enter(json!({"op": "open", "project": second}));
    assert_eq!(r.go(json!({"op": "project"}))["id"], second);
    r.go(json!({"op": "edit", "patch": {"view": {"aspect": 1.5}}}));
    r.go(json!({"op": "close"}));
    // Each has its own edit.
    assert_eq!((r.saved(&id).name, r.saved(&second).name), ("Night".to_string(), "Night 2".to_string()));
    assert_eq!((r.saved(&id).view.aspect, r.saved(&second).view.aspect), (0.5625, 1.5));
    let list = r.go(json!({"op": "projects"}));
    assert!(list.as_array().unwrap().iter().all(|p| p["set"] == id) && list.as_array().unwrap().len() == 2, "{list}");
    // Both find their photos again, and removing one leaves the other whole.
    let new = r.dir.path().join("elsewhere");
    std::fs::rename(&shots, &new).unwrap();
    r.find(&new);
    r.go(json!({"op": "delete_project", "id": id}));
    assert!(r.saved(&second).set.files.iter().all(|f| f.path.exists()));
    r.enter(json!({"op": "open", "project": second}));
    assert_eq!(r.go(json!({"op": "project"}))["ready"], 6);
}

#[test]
fn a_photo_whose_copy_differs_stays_on_the_card() {
    let r = Rig::new(6);
    let (shots, to) = (r.dir.path().join("shots"), r.dir.path().join("my photos"));
    let id = r.find(&shots);
    let set = r.studio.0.set(id.as_str().unwrap()).unwrap();
    // As long as the photo, and something else.
    let stale = catalog::library_path(&to, &set, &set.files[2]);
    std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
    std::fs::write(&stale, vec![7u8; set.files[2].size as usize]).unwrap();
    r.enter(json!({"op": "open", "set": id, "to": to, "move": true}));
    let m = r.event("moved");
    assert_eq!((m["moved"].as_u64(), m["other"].as_u64(), m["locked"].as_u64()), (Some(5), Some(1), Some(0)), "{m}");
    assert_eq!(jpgs(&shots), [set.files[2].path.clone()]);
}

#[test]
fn a_damaged_edit_falls_back_and_never_locks_the_photos() {
    let r = Rig::new(5);
    let id = r.find(&r.dir.path().join("shots"));
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    for name in ["First", "Second"] {
        r.go(json!({"op": "edit", "patch": {"name": name}}));
        r.studio.0.save().unwrap();
    }
    r.go(json!({"op": "close"}));
    let at = r.library().join("projects").join(id.as_str().unwrap()).join("project.json");
    // What a power cut can leave.
    let long = std::fs::metadata(&at).unwrap().len() as usize;
    std::fs::write(&at, vec![0u8; long]).unwrap();
    assert_eq!(r.go(json!({"op": "projects"}))[0]["name"], "First", "the one saved before");
    std::fs::write(&at, "{").unwrap();
    std::fs::write(at.with_extension("bak"), "").unwrap();
    let list = r.go(json!({"op": "projects"}));
    assert!(list[0]["problem"].as_str().unwrap().contains("damaged"), "{list}");
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    assert_eq!(r.go(json!({"op": "project"}))["ready"], 5);
    r.go(json!({"op": "close"}));
    assert!(at.with_extension("damaged").exists());
    r.go(json!({"op": "delete_project", "id": id}));
    assert!(!at.parent().unwrap().exists());
}

#[test]
fn an_edit_that_cannot_be_saved_stays_open_and_is_told_once() {
    let r = Rig::new(4);
    r.open(false);
    let id = r.go(json!({"op": "project"}))["set"]["id"].clone();
    r.studio.0.save().unwrap();
    // A folder where the file is written first.
    let part = r.library().join("projects").join(id.as_str().unwrap()).join("project.part");
    std::fs::create_dir(&part).unwrap();
    r.forget();
    r.go(json!({"op": "edit", "patch": {"name": "Kept"}}));
    std::thread::sleep(Duration::from_millis(2600));
    let told = r.events.lock().unwrap().iter().filter(|v| v["event"] == "trouble").count();
    assert_eq!(told, 1);
    assert!(r.ask(json!({"op": "close"})).unwrap_err().contains("could not be saved"));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["name"], "Kept");
    std::fs::remove_dir(&part).unwrap();
    r.go(json!({"op": "close"}));
    assert_eq!(r.saved(&id).name, "Kept");
}

#[test]
fn a_recording_is_kept_when_the_project_is_left() {
    let r = Rig::new(20);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 4.0}}}));
    r.go(json!({"op": "size", "w": 320, "h": 180}));
    r.still();
    let id = r.go(json!({"op": "project"}))["set"]["id"].clone();
    r.go(json!({"op": "record", "on": true}));
    r.run(1.0);
    r.go(json!({"op": "close"}));
    assert_eq!(r.saved(&id).takes.len(), 1);
}

#[test]
fn a_project_says_where_its_photos_are() {
    let r = Rig::new(4);
    r.open(false);
    r.go(json!({"op": "close"}));
    assert_eq!(r.go(json!({"op": "projects"}))[0]["folder"], json!(r.dir.path().join("shots")));
}

#[test]
fn a_camera_clock_that_was_years_off_can_be_put_right() {
    let r = Rig::new(4);
    r.open(false);
    let years = 5 * 365 * 24 * 60;
    r.go(json!({"op": "edit", "patch": {"fx": {"clock_shift": years}}}));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["fx"]["clock_shift"], years);
}

#[test]
fn the_timing_lane_is_told_apart_from_the_speed_of_a_move() {
    let r = Rig::new(20);
    r.open(false);
    r.studio.0.add_take((0..10).map(|f| Sample { f: f as f32, yaw: 0.0, pitch: 0.0, roll: 0.0, fov: 80.0, rate: 2.0 }).collect(), None);
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["takes"][0]["name"], "Move 1");
    r.go(json!({"op": "take", "id": 1, "use_speed": true}));
    for (on, whole) in [(true, 6.0), (false, 2.0)] {
        r.go(json!({"op": "edit", "patch": {"speed": {"enabled": on, "points": [{"f": 0.0, "speed": 3.0}, {"f": 19.0, "speed": 3.0}]}}}));
        let c = r.go(json!({"op": "curves", "n": 20}));
        let at = |k: &str| c[k][5].as_f64().unwrap();
        assert!((at("speed") - whole).abs() < 1e-3, "{c}");
        // What a point added there would be, whether the lane is on or not.
        assert!((at("track") - 3.0).abs() < 1e-3, "{c}");
    }
}

#[test]
fn a_timelapse_is_open_in_one_window_only() {
    let r = Rig::new(4);
    r.open(false);
    let id = r.go(json!({"op": "project"}))["set"]["id"].clone();
    r.studio.0.save().unwrap();
    let gpu = Gpu::new().unwrap();
    let other = Studio::new(r.library(), gpu.clone(), gpu.clone(), Box::new(Memory::new(gpu, |_, _, _| {})), (256, 128), 8, Arc::new(|_| {}));
    let open = json!({"op": "open", "project": id}).to_string();
    assert!(other.call(&open).contains("open in another window"), "{}", other.call(&open));
    assert!(other.call(&json!({"op": "delete_project", "id": id}).to_string()).contains("open in another window"));
    r.go(json!({"op": "close"}));
    assert_eq!(other.call(&open), r#"{"ok":null}"#);
}

#[test]
fn photos_all_left_out_can_be_brought_back() {
    let r = Rig::new(5);
    r.open(false);
    let all: serde_json::Map<String, Value> = (0..5).map(|i| (i.to_string(), json!(false))).collect();
    r.go(json!({"op": "edit", "patch": {"decisions": all}}));
    assert!(r.go(json!({"op": "project"}))["problem"].as_str().unwrap().contains("No photos left"));
    assert_eq!(r.go(json!({"op": "frames"}))["used"], json!([false, false, false, false, false]));
    r.go(json!({"op": "edit", "patch": {"decisions": {"2": null}}}));
    assert!(r.go(json!({"op": "project"}))["problem"].is_null());
}

#[test]
fn a_slider_dragged_back_tells_the_lanes() {
    let r = Rig::new(8);
    r.open(false);
    r.forget();
    for v in [0.5, 1.0] {
        r.go(json!({"op": "edit", "label": "light", "patch": {"light": {"strength": v}}}));
    }
    let told: Vec<_> = r.events.lock().unwrap().iter().filter(|v| v["event"] == "edited").map(|v| v["frames"].clone()).collect();
    assert_eq!(told, [json!(true), json!(true)]);
}

#[test]
fn work_that_crashes_is_told_and_ends() {
    let r = Rig::new(3);
    let ended = Arc::new(AtomicBool::new(false));
    let e = ended.clone();
    r.studio.0.work(move |_| e.store(true, Ordering::Relaxed), |_| panic!("made up for a test")).join().unwrap();
    assert!(ended.load(Ordering::Relaxed));
    r.event("trouble");
}

#[test]
fn closing_the_app_leaves_no_half_video() {
    let r = Rig::new(12);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 20.0}}}));
    let out = r.dir.path().join("out");
    r.go(json!({"op": "export", "presets": ["vertical"], "folder": out}));
    r.wait("some of the video", |v| v["event"] == "export" && v["state"] == "running");
    drop(r.studio);
    let left: Vec<_> = std::fs::read_dir(&out).map_or(vec![], |d| d.flatten().map(|f| f.file_name()).collect());
    assert!(left.is_empty(), "{left:?}");
}

/// A colon is an ordinary letter there, and cameras made of a small computer like it.
#[cfg(not(windows))]
#[test]
fn a_name_with_a_colon_opens_again() {
    let r = Rig::new(4);
    let shots = r.dir.path().join("shots");
    for (i, f) in jpgs(&shots).into_iter().enumerate() {
        std::fs::rename(f, shots.join(format!("2026-12-24_22:06:{i:02}.jpg"))).unwrap();
    }
    let id = r.find(&shots);
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    r.go(json!({"op": "close"}));
    r.enter(json!({"op": "open", "project": id}));
    r.go(json!({"op": "close"}));
    r.go(json!({"op": "delete_project", "id": id}));
}

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
    }
    out
}

#[test]
fn exports_at_a_chosen_size() {
    let r = Rig::new(8);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 1.0}, "view": {"aspect": 0.8}}}));
    let out = r.dir.path().join("out");
    // The shape's name tells it apart from another shape of the same size.
    r.go(json!({"op": "export", "presets": [{"preset": "vertical", "w": 720, "h": 900, "name": "4-5"}], "folder": out}));
    let done = r.wait("finished export", |v| v["state"] == "done" || v["state"] == "failed");
    assert_eq!(done["state"], "done", "{done}");
    let path = PathBuf::from(done["report"]["path"].as_str().unwrap());
    assert!(path.file_name().unwrap().to_string_lossy().ends_with(" 4-5 720x900.mp4"), "{path:?}");
    let (w, h) = crate::mp4tags::size(&path).unwrap();
    assert_eq!((w, h), (720, 900));
    assert_eq!((&done["report"]["w"], &done["report"]["h"], &done["report"]["fps"], &done["report"]["poor"]), (&json!(720), &json!(900), &json!(30), &json!([])), "{done}");
}

#[test]
fn an_export_can_have_sixty_pictures_a_second() {
    let r = Rig::new(8);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 0.2}}}));
    let out = r.dir.path().join("out");
    r.go(json!({"op": "export", "presets": [{"preset": "vertical", "w": 180, "h": 320, "name": "9-16", "fps": 60}], "folder": out}));
    let done = r.wait("finished export", |v| v["state"] == "done" || v["state"] == "failed")["report"].clone();
    assert_eq!((done["frames"].as_u64(), done["fps"].as_u64()), (Some(12), Some(60)), "{done}");
    assert!(done["path"].as_str().unwrap().ends_with(" 9-16 180x320 60fps.mp4"), "{done}");
    // The whole 360 needs no size to have them. Half as large again, as the pictures differ less.
    let of = |item: Value| r.go(json!({"op": "export_size", "presets": [item], "folder": out}))["bytes"].as_f64().unwrap();
    let k = of(json!({"preset": "full360", "fps": 60})) / of(json!("full360"));
    assert!((k - 1.5).abs() < 0.01, "{k}");
    assert!(r.ask(json!({"op": "export", "presets": [{"preset": "full360", "fps": 7}], "folder": out})).unwrap_err().contains("30 or 60"));
}

#[test]
fn an_export_waits_until_the_photos_are_lined_up() {
    let r = Rig::new(24);
    r.open(false);
    r.forget();
    r.go(json!({"op": "edit", "patch": {"align": {"anchor": {"kind": "area", "x0": 0.2, "y0": 0.5, "x1": 0.8, "y1": 0.8}}}}));
    r.go(json!({"op": "export", "presets": ["planet"], "folder": r.dir.path().join("out")}));
    r.wait("the end", |v| v["event"] == "export" && v["state"] == "idle");
    let all = r.events.lock().unwrap().clone();
    assert!(all.iter().any(|v| v["event"] == "export" && v["state"] == "done"), "{all:?}");
    assert!(all.iter().any(|v| v["event"] == "export" && v["state"] == "preparing" && v["note"] == "Lining up the photos"), "{all:?}");
    // The screens are told once the new matches are in use.
    let lined = all.iter().rposition(|v| v["event"] == "edited").unwrap();
    let begun = all.iter().position(|v| v["event"] == "export" && v["state"] == "running").unwrap();
    assert!(lined < begun, "{all:?}");
}

#[test]
fn what_would_fail_later_is_told_before_anything_is_made() {
    let r = ai_rig(20, crate::ai::tests::mixer());
    r.go(json!({"op": "ai_stop"}));
    let song = r.dir.path().join("song.wav");
    std::fs::write(&song, wav((0..96_000).map(|_| 0i16))).unwrap();
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "ai"}, "pace": {"length": 1.0}, "music": {"path": song}}}));
    let failed = |folder: PathBuf| {
        r.forget();
        r.go(json!({"op": "export", "presets": ["vertical", "planet"], "folder": folder}));
        r.wait("the end", |v| v["event"] == "export" && v["state"] == "idle");
        let all: Vec<Value> = r.events.lock().unwrap().iter().filter(|v| v["event"] == "export").cloned().collect();
        assert!(all.iter().all(|v| v["state"] != "preparing" && v["state"] != "running"), "{all:?}");
        let f: Vec<&Value> = all.iter().filter(|v| v["state"] == "failed").collect();
        assert_eq!(f.len(), 1, "said once: {all:?}");
        f[0]["message"].as_str().unwrap().to_string()
    };
    // A folder below a file.
    let m = failed(r.dir.path().join("song.wav").join("videos"));
    assert!(m.starts_with("The video can't be saved in "), "{m}");
    std::fs::remove_file(&song).unwrap();
    let m = failed(r.dir.path().join("out"));
    assert!(m.starts_with("The song "), "{m}");
    assert!(walk(&r.dir.path().join("out")).is_empty());
}

#[test]
fn the_size_of_an_export_is_told_beforehand() {
    let r = Rig::new(12);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 10.0}}}));
    let of = |presets: Value| r.go(json!({"op": "export_size", "presets": presets, "folder": r.dir.path().join("not yet")}));
    let one = of(json!([{"preset": "vertical", "w": 1080, "h": 1920, "name": "9-16"}]));
    assert!((one["bytes"].as_f64().unwrap() / 1e6 - 30.0).abs() < 1.5, "{one}");
    assert!(one["free"].as_u64().unwrap() > 0, "{one}");
    let two = of(json!([{"preset": "vertical", "w": 1080, "h": 1920, "name": "9-16", "fps": 60}, "full360"]));
    assert!(two["bytes"].as_f64().unwrap() > one["bytes"].as_f64().unwrap() * 1.3 + 140e6 * 10.0 / 8.0, "{two}");
}

#[test]
fn the_picture_on_the_screen_is_saved_as_in_the_video() {
    let r = Rig::new(12);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"rate": 24.0}, "fx": {"star_trails": 4, "clock": true, "denoise": 1}}}));
    r.go(json!({"op": "seek", "t": 0.2}));
    r.still();
    let out = r.dir.path().join("out");
    let save = || {
        let v = r.go(json!({"op": "save_picture", "w": 540, "h": 960, "folder": out}));
        let p = PathBuf::from(v["path"].as_str().unwrap());
        assert!(p.starts_with(&out) && p.extension().unwrap() == "jpg", "{p:?}");
        let b = std::fs::read(&p).unwrap();
        // Galleries let you look around in it.
        let round = b.windows(38).any(|w| w == b"GPano:ProjectionType=\"equirectangular\"");
        let p = crate::jpeg::decode(&b).unwrap();
        assert_eq!(round, p.w == 1024, "only the whole 360 is marked");
        p
    };
    let apart = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / a.len() as f32;
    let p = save();
    assert_eq!((p.w, p.h), (540, 960));
    r.go(json!({"op": "export", "presets": [{"preset": "vertical", "w": 540, "h": 960, "name": "9-16"}], "folder": out}));
    let done = r.wait("finished export", |v| v["state"] == "done" || v["state"] == "failed");
    let raw = crate::export::tests::seen(Path::new(done["report"]["path"].as_str().unwrap()), 6);
    assert_eq!(raw.len(), p.px.len());
    assert!(apart(&raw, &p.px) < 3.0, "mean difference {}", apart(&raw, &p.px));
    // Looking around, what is seen is what is kept. An earlier picture stays.
    r.go(json!({"op": "look", "cam": {"yaw": 90.0, "pitch": -30.0, "roll": 0.0, "fov": 60.0, "warmth": 0.0}}));
    r.still();
    let q = save();
    assert!(apart(&q.px, &p.px) > 6.0, "{}", apart(&q.px, &p.px));
    r.go(json!({"op": "look", "cam": null}));
    // The whole 360 has the size of the photos.
    r.go(json!({"op": "edit", "patch": {"view": {"projection": "full"}}}));
    r.still();
    let p = save();
    assert_eq!((p.w, p.h), (1024, 512));
    let left = walk(&out);
    assert!(left.len() == 4 && left.iter().all(|p| !p.to_string_lossy().contains("part")), "{left:?}");
}

#[test]
fn preview_plays_records_and_replays_the_move() {
    let _lock = crate::test_lock::timing();
    let r = Rig::new(20);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 3.0}}}));
    r.go(json!({"op": "size", "w": 270, "h": 480}));
    r.still();
    let (w, h, px) = r.last.lock().unwrap().clone();
    assert_eq!((w, h), (270, 480));
    assert!(px.iter().any(|v| *v > 60 && *v < 255), "there is a picture");

    r.go(json!({"op": "rate", "v": 2.0}));
    r.go(json!({"op": "look", "cam": {"yaw": 170.0, "pitch": 0.0, "roll": 0.0, "fov": 80.0, "warmth": 0.0}}));
    r.forget();
    r.go(json!({"op": "record", "on": true}));
    let begun = Instant::now();
    // About a second. A slow machine plays past the end of the video in 60 rounds.
    let t = || r.studio.viewer().status().t;
    while t() < 2.0 && begun.elapsed().as_secs() < 60 {
        r.studio.viewer().look(Some(Camera { yaw: 170.0 + t() as f32 * 15.0, pitch: 5.0, roll: 0.0, fov: 80.0, warmth: 0.0 }));
        r.run(0.0167);
    }
    let s = r.studio.viewer().status();
    // About a second, but longer on a slow machine.
    let most = begun.elapsed().as_secs_f64() * 2.0 + 0.6;
    assert!(s.recording && s.t > 1.5 && (s.t as f64) < most, "double speed: {} of at most {most}", s.t);
    r.go(json!({"op": "record", "on": false}));
    r.event("take");
    let m = r.go(json!({"op": "project"}));
    let t = &m["edit"]["takes"][0];
    assert!(t["use_speed"] == false && (t["speed"].as_f64().unwrap() - 2.0).abs() < 1e-3, "{t}");
    assert!((m["duration"].as_f64().unwrap() - 3.0).abs() < 1e-3, "the recorded speed stays off");
    assert!(t["join"] == "replace" && t["strength"] == 1.0, "{t}");
    // Mixing starts half way; the strength can then be set, within 0 to 1.
    r.go(json!({"op": "take", "id": 1, "join": "mix"}));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["takes"][0]["strength"], 0.5);
    r.go(json!({"op": "take", "id": 1, "strength": 3.0}));
    let t = &r.go(json!({"op": "project"}))["edit"]["takes"][0];
    assert!(t["join"] == "mix" && t["strength"] == 1.0, "{t}");
    r.go(json!({"op": "undo"}));
    r.go(json!({"op": "undo"}));
    r.go(json!({"op": "take", "id": 1, "use_speed": true, "smoothing": 0.0}));
    r.go(json!({"op": "seek", "t": 0.0}));
    r.still();
    let s = r.studio.viewer().status();
    assert!(!s.recording && !s.looking && (s.cam.yaw - 170.0).abs() < 3.0, "{s:?}");
    r.go(json!({"op": "undo"}));
    r.go(json!({"op": "undo"}));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["takes"], json!([]));
}

#[test]
fn looking_around_becomes_a_key() {
    let _lock = crate::test_lock::timing();
    let r = Rig::new(12);
    r.open(false);
    r.go(json!({"op": "seek_photo", "f": 6.0}));
    r.go(json!({"op": "look", "cam": {"yaw": 40.0, "pitch": 20.0, "roll": 0.0, "fov": 40.0, "warmth": 0.0}}));
    r.still();
    assert!(r.studio.viewer().status().looking);
    r.go(json!({"op": "key_here"}));
    r.still();
    let s = r.studio.viewer().status();
    assert!(!s.looking && (s.cam.yaw - 40.0).abs() < 0.1 && (s.cam.fov - 40.0).abs() < 0.1, "{s:?}");
    let k = r.go(json!({"op": "project"}))["edit"]["keys"][0].clone();
    assert!((k["zoom"].as_f64().unwrap() - 1.0).abs() < 1e-3);
    r.go(json!({"op": "key_delete", "f": k["f"]}));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["keys"], json!([]));
}

#[test]
fn preview_equals_export() {
    let _lock = crate::test_lock::timing();
    let r = Rig::new(12);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"rate": 6.0}}}));
    r.go(json!({"op": "size", "w": 1080, "h": 1920}));
    r.go(json!({"op": "seek", "t": 1.0}));
    r.still();
    r.still();
    let (w, h, px) = r.last.lock().unwrap().clone();
    let out = r.dir.path().join("out");
    r.go(json!({"op": "export", "presets": ["vertical"], "folder": out}));
    let done = r.wait("finished export", |v| v["state"] == "done");
    let raw = crate::export::tests::seen(std::path::Path::new(done["report"]["path"].as_str().unwrap()), 30);
    assert_eq!(((w * h * 3) as usize, (w, h)), (raw.len(), (1080, 1920)));
    let mean = raw.iter().zip(px.chunks(4).flat_map(|c| &c[..3])).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / raw.len() as f32;
    assert!(mean < 3.0, "mean difference {mean}");
}

#[test]
fn the_first_picture_is_the_finished_one() {
    let r = Rig::new(20);
    r.open(false);
    // Extras whose drawing programs take a while to get ready.
    r.go(json!({"op": "edit", "patch": {"fx": {"patch_below": 60.0, "mount_fill": "blur_dark", "denoise": 3, "star_trails": 5}}}));
    let id = r.go(json!({"op": "projects"}));
    r.go(json!({"op": "close"}));
    std::thread::sleep(Duration::from_millis(300));
    r.forget();
    r.shown.lock().unwrap().clear();
    let id = if id.as_array().is_some_and(|a| !a.is_empty()) { id[0]["id"].clone() } else { r.go(json!({"op": "projects"}))[0]["id"].clone() };
    r.go(json!({"op": "open", "project": id}));
    std::thread::sleep(Duration::from_millis(120));
    r.go(json!({"op": "size", "w": 400, "h": 700}));
    r.event("ready");
    let until = Instant::now() + Duration::from_secs(30);
    while r.shown.lock().unwrap().is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let all = r.shown.lock().unwrap().clone();
    let last = *all.last().expect("a picture");
    assert!(all.iter().all(|p| (p.0, p.1) == (400, 700) && (p.2 - last.2).abs() < 1.0), "{all:?}");
}

#[test]
fn a_closed_project_leaves_the_picture_it_opens_with() {
    let r = Rig::new(20);
    r.open(false);
    r.go(json!({"op": "size", "w": 300, "h": 500}));
    r.go(json!({"op": "edit", "patch": {"look": {"exposure": 0.5}, "fx": {"clock": true, "star_trails": 5}}}));
    r.go(json!({"op": "seek", "t": 0.5}));
    r.still();
    r.forget();
    r.go(json!({"op": "close"}));
    r.event("projects");
    let p = r.go(json!({"op": "projects"}))[0].clone();
    let kept = crate::jpeg::decode(&std::fs::read(p["first"].as_str().unwrap()).unwrap()).unwrap();
    // Opened again, that is what is there first.
    r.go(json!({"op": "open", "project": p["id"]}));
    r.go(json!({"op": "size", "w": 300, "h": 500}));
    r.event("ready");
    r.still();
    let (w, h, px) = r.last.lock().unwrap().clone();
    assert_eq!((kept.w as u32, kept.h as u32), (w, h));
    let mean = kept.px.iter().zip(px.chunks(4).flat_map(|c| &c[..3])).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / kept.px.len() as f32;
    assert!(mean < 2.5, "mean difference {mean}");
    // An edit makes it out of date at once.
    r.go(json!({"op": "edit", "patch": {"look": {"exposure": -0.5}}}));
    std::thread::sleep(Duration::from_millis(1600));
    assert!(r.go(json!({"op": "projects"}))[0]["first"].is_null());
}

#[test]
fn the_song_is_heard_while_the_preview_plays() {
    use crate::audio::RATE;
    use crate::speaker::{tests::speakers, HEARD};
    use std::sync::atomic::Ordering::Relaxed;
    if !speakers() {
        return crate::missing("speakers");
    }
    let r = Rig::new(20);
    // Too quiet to notice: 8 of 32768.
    let song = r.dir.path().join("quiet.wav");
    std::fs::write(&song, wav((0..RATE as usize * 6).map(|i| if i / 50 % 2 == 0 { 8 } else { -8 }))).unwrap();
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"music": {"path": song}, "pace": {"length": 5.0}}}));
    // Played at once, the picture waits for the song, and then both go together.
    r.go(json!({"op": "play", "on": true}));
    r.run(0.05);
    let until = Instant::now() + Duration::from_secs(20);
    while r.studio.viewer().status().waiting {
        assert_eq!(r.studio.viewer().status().t, 0.0, "the picture stands still");
        assert!(Instant::now() < until);
        r.run(0.02);
    }
    let (n, t) = (HEARD.load(Relaxed), r.studio.viewer().status().t);
    assert!(n < 12 && t < 0.15, "{n} pieces heard, the picture at {t}");
    r.run(1.5);
    let (n, t) = (HEARD.load(Relaxed) as f64 / 100.0, r.studio.viewer().status().t);
    assert!(t > 0.1 && n > t - 0.12 && n < t + 0.3, "{n} s heard, the picture at {t} s");
    r.go(json!({"op": "play", "on": false}));
    r.still();
    let n = HEARD.load(Relaxed);
    r.run(0.5);
    assert_eq!(HEARD.load(Relaxed), n, "quiet while nothing plays");
    // Paused and started again at once, also together.
    for pause in [0.0, 0.06] {
        r.go(json!({"op": "play", "on": true}));
        r.run(0.3);
        r.go(json!({"op": "play", "on": false}));
        r.run(pause);
        r.go(json!({"op": "seek", "t": 0.0}));
        r.go(json!({"op": "play", "on": true}));
        while r.studio.viewer().status().waiting || r.studio.viewer().status().t == 0.0 {
            assert!(Instant::now() < until + Duration::from_secs(20));
            r.run(0.02);
        }
        let (n, t) = (HEARD.load(Relaxed) as f64 / 100.0, r.studio.viewer().status().t);
        r.run(1.0);
        let (heard, went) = (HEARD.load(Relaxed) as f64 / 100.0 - n, r.studio.viewer().status().t - t);
        assert!(heard > went - 0.15, "{heard:.2} s heard while the picture went {went:.2} s");
    }
    // Paused, and also when the screen no longer asks for pictures.
    r.go(json!({"op": "play", "on": false}));
    r.run(0.3);
    let n = HEARD.load(Relaxed);
    r.run(0.3);
    assert_eq!(HEARD.load(Relaxed), n);
    r.go(json!({"op": "play", "on": true}));
    r.run(0.3);
    std::thread::sleep(Duration::from_millis(900));
    let n = HEARD.load(Relaxed);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(HEARD.load(Relaxed), n);
}

#[test]
fn the_speed_follows_the_song_until_it_is_changed_by_hand() {
    let r = Rig::new(100);
    // Two clicks a second.
    let song = r.dir.path().join("clicks.wav");
    std::fs::write(&song, wav(crate::audio::tests::clicks(120.0, 12.0).pcm.chunks(2).map(|c| (c[0] * 20_000.0) as i16))).unwrap();
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 8.0}}}));
    r.go(json!({"op": "tool", "name": "song", "path": song}));
    r.event("tool");
    let edit = || r.go(json!({"op": "project"}))["edit"].clone();
    let points = || edit()["speed"]["points"].as_array().unwrap().len();
    let beats = || edit()["music"]["beats"].as_array().unwrap().len();
    assert_eq!((points(), edit()["speed"]["enabled"].clone()), (0, json!(false)), "nothing changes before it is asked for");
    let set = |m: Value| r.go(json!({"op": "edit", "label": "music", "patch": {"music": m}}));
    set(json!({"follow": true}));
    let each = points();
    assert!(each > 10, "{each}");
    set(json!({"beat": {"every": 4}}));
    assert!(points() < each / 2);
    // Another way to find beats, another curve; also after the project was opened again.
    let n = beats();
    set(json!({"find": {"hits": false, "tempo": [50.0, 70.0]}}));
    assert!(beats() < n * 2 / 3, "{} of {n}", beats());
    let id = r.go(json!({"op": "projects"}))[0]["id"].clone();
    r.go(json!({"op": "close"}));
    *r.studio.0.song.lock().unwrap() = None;
    r.forget();
    r.go(json!({"op": "open", "project": id}));
    r.event("ready");
    r.go(json!({"op": "edit", "patch": {"music": {"beat": {"every": 1}, "find": {"hits": true}}}}));
    let until = Instant::now() + Duration::from_secs(20);
    while beats() != n {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    let long = points();
    assert!((long as i64 - each as i64).abs() <= 2, "{long} and {each}");
    // A shorter video has fewer beats, and keeps its length.
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 4.0}}}));
    assert!(points() < long * 2 / 3);
    assert!((r.studio.viewer().status().duration - 4.0).abs() < 0.1 || { r.still(); (r.studio.viewer().status().duration - 4.0).abs() < 0.1 });
    // By hand.
    r.go(json!({"op": "edit", "patch": {"speed": {"points": [{"f": 3.0, "speed": 2.0}]}}}));
    assert_eq!((points(), edit()["music"]["follow"].clone()), (1, json!(false)));
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 9.0}}}));
    assert_eq!(points(), 1);
    // Undo brings back the song's own.
    r.go(json!({"op": "undo"}));
    r.go(json!({"op": "undo"}));
    assert_eq!(edit()["music"]["follow"], json!(true));
    assert!(points() > 5);
    // Let go of together with its lane, as the app does it: both are off, and the points stay.
    let kept = points();
    r.go(json!({"op": "edit", "patch": {"music": {"follow": false}, "speed": {"enabled": false}}}));
    let now = edit();
    assert_eq!((points(), &now["speed"]["enabled"], &now["music"]["follow"]), (kept, &json!(false), &json!(false)));
}

fn wav(v: impl Iterator<Item = i16>) -> Vec<u8> {
    let data: Vec<u8> = v.flat_map(|v| v.to_le_bytes()).collect();
    let rate = crate::audio::RATE;
    let mut w = b"RIFF".to_vec();
    w.extend((36 + data.len() as u32).to_le_bytes());
    w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    w.extend(rate.to_le_bytes());
    w.extend((rate * 2).to_le_bytes());
    w.extend(b"\x02\0\x10\0data");
    w.extend((data.len() as u32).to_le_bytes());
    w.extend(data);
    w
}

#[test]
fn nothing_is_lined_up_while_that_is_off() {
    let r = Rig::new(20);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"align": {"on": false}}}));
    r.forget();
    r.go(json!({"op": "edit", "patch": {"align": {"anchor": {"kind": "area", "x0": 0.2, "y0": 0.55, "x1": 0.6, "y1": 0.8}}}}));
    // What the photos are lined up to changes before the work on it begins, so there is nothing to wait for.
    assert_eq!(r.studio.0.with(|o| Ok(o.anchor.clone())).unwrap(), Anchor::Ground);
    // Switched on, what was chosen meanwhile is worked out.
    r.go(json!({"op": "edit", "patch": {"align": {"on": true}}}));
    r.wait("aligning", |v| v["event"] == "aligning" && v["done"] == v["total"]);
}

#[test]
fn every_edit_works_while_playing() {
    let _lock = crate::test_lock::timing();
    let r = Rig::new(20);
    r.open(false);
    r.go(json!({"op": "size", "w": 320, "h": 180}));
    r.go(json!({"op": "play", "on": true}));
    // The first picture waits for the drawing programs to be built, which is slow while other
    // tests build theirs. Edits are timed from there.
    assert!((0..600).any(|_| {
        r.run(0.1);
        r.studio.viewer().status().drawn > 0
    }));
    let edits = [
        json!({"blend": "flow"}), json!({"blend": "trail"}), json!({"fx": {"star_trails": 8}}), json!({"fx": {"denoise": 2, "remove_passing": true, "patch_below": 20.0}}),
        json!({"fx": {"clock": true, "moon": true, "place": "Here"}}), json!({"view": {"projection": "planet"}}), json!({"view": {"projection": "wide"}}), json!({"view": {"projection": "full"}}),
        json!({"look": {"exposure": 0.5, "contrast": 0.3, "shadows": 0.4, "warmth": -0.2}}), json!({"look": {"lut": "Z:/none.cube"}}), json!({"look": {"lut": null}}), json!({"light": {"preset": "sunset"}}),
        json!({"align": {"mode": "jumps"}}), json!({"align": {"anchor": {"kind": "mount"}}}), json!({"align": {"anchor": {"kind": "area", "x0": 0.2, "y0": 0.55, "x1": 0.6, "y1": 0.8}}}),
        json!({"speed": {"enabled": true, "points": [{"f": 0.0, "speed": 2.0}, {"f": 10.0, "speed": 0.5}]}}), json!({"section": [3, 15]}), json!({"gap": "motion"}),
    ];
    for e in edits {
        r.go(json!({"op": "edit", "patch": e}));
        let before = r.studio.viewer().status().drawn;
        // Other tests load the machine, and some have no graphics card, so this checks for life, not for speed.
        let came = (0..600).any(|_| {
            r.run(0.1);
            r.studio.viewer().status().drawn > before + 3
        });
        assert!(came, "pictures keep coming after {e}");
    }
    for how in [json!({"mode": "split", "with": 2, "at": 0.5}), json!({"mode": "difference", "with": 2, "boost": 4.0}), json!({"mode": "before", "at": 0.5}), json!({"mode": "off"})] {
        r.go(json!({"op": "compare", "how": how}));
        r.run(0.1);
    }
    assert!(r.ask(json!({"op": "edit", "patch": {"blend": "nonsense"}})).is_err());
    let trouble: Vec<Value> = r.events.lock().unwrap().iter().filter(|e| e["event"] == "trouble").cloned().collect();
    assert!(trouble.iter().all(|t| t["message"].as_str().unwrap().contains("none.cube")), "{trouble:?}");
    for kind in ["sky", "slice"] {
        let p = r.go(json!({"op": "picture", "kind": kind, "at": 0.0}));
        assert!(Path::new(p["file"].as_str().unwrap()).exists());
    }
    // Turning the sky strip reads no photos again, so it keeps up with a slider: it also works
    // when they are gone.
    let cache = PathBuf::from(r.go(json!({"op": "project"}))["cache"].as_str().unwrap());
    let hide = |yes: bool| {
        for t in (0..20).map(|i| crate::ingest::thumb_path(&cache, i)) {
            let away = t.with_extension("away");
            let (from, to) = if yes { (&t, &away) } else { (&away, &t) };
            std::fs::rename(from, to).unwrap();
        }
    };
    hide(true);
    let turned = [90.0, -1.0].map(|at| {
        let p = r.go(json!({"op": "picture", "kind": "sky", "at": at}));
        let px = crate::jpeg::decode(&std::fs::read(p["file"].as_str().unwrap()).unwrap()).unwrap().px;
        assert!(px.iter().filter(|v| **v > 20).count() > px.len() / 2, "the strip is dark");
        p["file"].clone()
    });
    hide(false);
    assert_ne!(turned[0], turned[1]);
    assert_eq!(r.go(json!({"op": "curves", "n": 50}))["yaw"].as_array().unwrap().len(), 50);
    // Auto works out a look from the photos; the picture's colours come back from the preview.
    let auto = r.go(json!({"op": "auto_look"}));
    assert!(auto["exposure"].as_f64().unwrap().is_finite(), "{auto}");
    r.go(json!({"op": "edit", "patch": {"look": auto}}));
    // There is no answer while the next picture takes longer than a panel would wait.
    let h = (0..100).map(|_| r.go(json!({"op": "colours"}))).find(|h| !h.is_null()).unwrap();
    assert_eq!(h["l"].as_array().unwrap().len(), crate::colour::BINS, "{h}");
    assert!((0.0..=1.0).contains(&h["median"].as_f64().unwrap()));
}

#[test]
fn nonsense_is_an_error_not_a_crash() {
    let r = Rig::new(3);
    for t in ["", "{", "[]", "{}", r#"{"op":"fly"}"#, r#"{"op":"seek"}"#, r#"{"op":"open","project":"../x"}"#, r#"{"op":"edit","patch":{}}"#] {
        assert!(r.studio.call(t).contains("error"), "{t}");
    }
    r.go(json!({"op": "play", "on": true}));
    r.go(json!({"op": "record", "on": true}));
    assert!(!r.studio.viewer().status().playing);
}

#[test]
fn a_phone_records_a_move() {
    use tungstenite::Message;
    let _lock = crate::test_lock::timing();
    let r = Rig::new(20);
    r.go(json!({"op": "scan", "folders": [r.dir.path().join("shots")]}));
    let set = r.event("sets")["sets"][0]["id"].clone();
    r.go(json!({"op": "open", "set": set}));
    r.event("ready");
    r.still();
    let a = r.go(json!({"op": "remote", "on": true}));
    assert!(a["qr"].as_array().unwrap().len() > 20);
    let url = a["url"].as_str().unwrap();
    let (host, key) = url.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let (mut w, _) = tungstenite::connect(format!("ws://127.0.0.1:{}/ws/{key}", host.split_once(':').unwrap().1)).unwrap();
    let mut say = |v: Value| w.send(Message::Text(v.to_string().into())).unwrap();
    assert_eq!(r.event("remote")["linked"], true);
    say(json!({"rate": 0.25}));
    say(json!({"record": true}));
    // Upright, turning right by 40 degrees.
    // Held still for a while before and after, as a slow machine draws only a few pictures a second.
    for k in -40..=80i32 {
        let (s, c) = (-(k.clamp(0, 40) as f32).to_radians() / 2.0).sin_cos();
        let h = std::f32::consts::FRAC_1_SQRT_2;
        say(json!({"q": [c * h, s * h, s * h, c * h]}));
        r.run(0.02);
    }
    say(json!({"record": false}));
    r.event("take");
    let t = r.go(json!({"op": "project"}))["edit"]["takes"][0].clone();
    assert!((t["speed"].as_f64().unwrap() - 0.25).abs() < 0.01, "{t}");
    let c = r.go(json!({"op": "curves", "n": 200}))["yaw"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    let turned = c[199] - c[0];
    assert!((30.0..42.0).contains(&turned), "turned {turned}");
    // The phone gets pictures.
    let pic = (0..50).find_map(|_| match w.read() {
        Ok(Message::Binary(b)) => Some(crate::jpeg::decode(&b).unwrap()),
        _ => None,
    });
    assert!(pic.is_some_and(|p| p.w.max(p.h) == 640));
    r.go(json!({"op": "remote", "on": false}));
    while w.read().is_ok() {}
}

fn ai_rig(n: usize, maker: crate::ai::Maker) -> Rig {
    let r = Rig::new(n);
    r.studio.with_maker(Some(maker));
    r.open(false);
    r
}
fn made_files(r: &Rig) -> usize {
    let cache = PathBuf::from(r.go(json!({"op": "project"}))["cache"].as_str().unwrap());
    std::fs::read_dir(cache.join("ai")).map_or(0, |d| d.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".full.jpg")).count())
}
fn ai_events(r: &Rig, state: &str) -> Vec<Value> {
    r.events.lock().unwrap().iter().filter(|v| v["event"] == "ai" && v["state"] == state).cloned().collect()
}
fn slow(ms: u64) -> crate::ai::Maker {
    let m = crate::ai::tests::mixer();
    Arc::new(move |a: &Path, b: &Path, t: f32, o: &Path, s: &AtomicBool| {
        std::thread::sleep(Duration::from_millis(ms));
        m(a, b, t, o, s)
    })
}

#[test]
fn ai_gaps_are_made_in_the_background() {
    let r = ai_rig(20, crate::ai::tests::mixer());
    assert_eq!(r.go(json!({"op": "project"}))["ai"], true);
    r.forget();
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "ai"}}}));
    r.wait("ai idle", |v| v["event"] == "ai" && v["state"] == "idle");
    assert!(ai_events(&r, "running").iter().any(|v| v["total"] == 2), "{:?}", r.events.lock().unwrap());
    assert_eq!(made_files(&r), 2);
    assert_eq!(r.go(json!({"op": "project"}))["ai_wanted"], 0);

    // Pictures deleted from the cache are made again when the timelapse is opened again.
    let cache = PathBuf::from(r.go(json!({"op": "project"}))["cache"].as_str().unwrap());
    let id = r.go(json!({"op": "projects"}))[0]["id"].clone();
    r.go(json!({"op": "close"}));
    std::fs::remove_dir_all(cache.join("ai")).unwrap();
    r.forget();
    r.go(json!({"op": "open", "project": id}));
    r.wait("ai idle again", |v| v["event"] == "ai" && v["state"] == "idle");
    assert_eq!(made_files(&r), 2);
}

#[test]
fn a_failing_maker_falls_back_to_motion() {
    let bad: crate::ai::Maker = Arc::new(|_: &Path, _: &Path, _: f32, _: &Path, _: &AtomicBool| anyhow::bail!("no Vulkan device"));
    let r = ai_rig(20, bad);
    r.forget();
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "ai"}}}));
    let f = r.wait("ai failed", |v| v["event"] == "ai" && v["state"] == "failed");
    // Said plainly, with the program's own words kept for anyone who asks.
    assert_eq!(f["message"], "The graphics card could not run it.", "{f}");
    assert!(f["detail"].as_str().unwrap().contains("no Vulkan device"), "{f}");
    r.wait("ai idle", |v| v["event"] == "ai" && v["state"] == "idle");
    // Another edit does not try again and again.
    r.go(json!({"op": "edit", "patch": {"name": "x"}}));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ai_events(&r, "failed").len(), 1);
    assert_eq!(made_files(&r), 0);
    assert!(r.go(json!({"op": "project"}))["duration"].as_f64().unwrap() > 0.0);
}

#[test]
fn stop_ends_making() {
    let r = ai_rig(30, slow(60));
    r.forget();
    let out: Map<String, Value> = (3..23).map(|i| (i.to_string(), json!(false))).collect();
    r.go(json!({"op": "edit", "patch": {"decisions": out, "gaps": {"3": "ai"}}}));
    r.wait("first made", |v| v["event"] == "ai" && v["state"] == "running" && v["done"] == 1);
    assert_eq!(ai_events(&r, "running")[0]["total"], 20);
    r.go(json!({"op": "ai_stop"}));
    r.wait("ai idle", |v| v["event"] == "ai" && v["state"] == "idle");
    let n = made_files(&r);
    assert!(n < 20, "{n}");
    // It stays stopped while nothing about the gaps changes.
    r.forget();
    r.go(json!({"op": "edit", "patch": {"name": "x"}}));
    std::thread::sleep(Duration::from_millis(400));
    assert!(ai_events(&r, "running").is_empty());
    assert_eq!(made_files(&r), n);
    assert_eq!(r.go(json!({"op": "project"}))["ai_stopped"], true);
    // Resume carries on with the rest.
    r.go(json!({"op": "ai_resume"}));
    let until = Instant::now() + Duration::from_secs(20);
    while made_files(&r) < 20 {
        assert!(Instant::now() < until, "{} made", made_files(&r));
        std::thread::sleep(Duration::from_millis(50));
    }
    r.wait("ai idle", |v| v["event"] == "ai" && v["state"] == "idle");
    assert_eq!(r.go(json!({"op": "project"}))["ai_stopped"], false);
}

#[test]
fn export_makes_missing_pictures_first() {
    let r = ai_rig(20, slow(150));
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "ai"}, "pace": {"length": 1.0}}}));
    // Stopped in the background after the first, so the export has one left to make.
    r.wait("making", |v| v["event"] == "ai" && v["state"] == "running");
    r.go(json!({"op": "ai_stop"}));
    r.wait("ai idle", |v| v["event"] == "ai" && v["state"] == "idle");
    assert_eq!(made_files(&r), 1);
    let out = r.dir.path().join("out");
    r.go(json!({"op": "export", "presets": ["vertical"], "folder": out}));
    let done = r.wait("finished export", |v| v["event"] == "export" && (v["state"] == "done" || v["state"] == "failed"));
    assert_eq!(done["state"], "done", "{done}");
    let prep: Vec<Value> = r.events.lock().unwrap().iter().filter(|v| v["event"] == "export" && v["state"] == "preparing").cloned().collect();
    assert!(prep.iter().any(|v| v["total"] == 1), "{prep:?}");
    assert_eq!(made_files(&r), 2);
    // The preview uses them straight away, not at the next edit.
    assert_eq!(r.go(json!({"op": "project"}))["ai_wanted"], 0);
}

#[test]
fn gap_look_renders_each_choice() {
    // A made picture that is plainly red, so AI is told apart from the others.
    let red: crate::ai::Maker = Arc::new(|a: &Path, _: &Path, _: f32, o: &Path, _: &AtomicBool| {
        let p = crate::jpeg::decode(&std::fs::read(a)?)?;
        let px: Vec<u8> = (0..p.w * p.h).flat_map(|_| [230u8, 20, 20]).collect();
        std::fs::write(o, crate::jpeg::encode(&px, p.w, p.h, 95)?)?;
        Ok(())
    });
    let r = ai_rig(20, red);
    r.go(json!({"op": "ai_stop"}));
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "blend"}}}));
    let v = r.go(json!({"op": "gap_look", "at": 5, "k": 0.5, "w": 320, "h": 180}));
    let pic = |n: &str| {
        let f = v["files"][n].as_str().unwrap_or_else(|| panic!("no {n} in {v}"));
        crate::jpeg::decode(&std::fs::read(f).unwrap()).unwrap()
    };
    let (b, m, a) = (pic("blend"), pic("motion"), pic("ai"));
    assert_eq!((b.w, b.h), (320, 180));
    let redness = |p: &crate::jpeg::Rgb| p.px.chunks(3).map(|c| c[0] as f32 - c[1] as f32).sum::<f32>() / (p.w * p.h) as f32;
    assert!(redness(&a) > 120.0 && redness(&b) < 60.0 && redness(&m) < 60.0, "{} {} {}", redness(&a), redness(&b), redness(&m));
    // Looking changes nothing in the timelapse.
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["gaps"]["5"], "blend");
    // A gap that does not exist is a plain error.
    assert!(r.ask(json!({"op": "gap_look", "at": 9, "k": 0.5, "w": 320, "h": 180})).is_err());
}

#[test]
fn a_video_is_imported_as_a_set() {
    let r = Rig::new(0);
    let v = r.dir.path().join("clip.mp4");
    {
        let (w, h) = (512, 256);
        let mut e = crate::encode::open(&crate::encode::Spec { w, h, fps: 30, codec: crate::encode::Codec::H264, bitrate: 4_000_000, sound: false }, &v).unwrap();
        for k in 0..20u64 {
            e.picture(&vec![(40 + k * 5) as u8; (w * h * 3 / 2) as usize], k).unwrap();
        }
        e.finish().unwrap();
    }
    let i = r.go(json!({"op": "video_info", "path": v}));
    assert_eq!((&i["frames"], i.get("imported")), (&json!(20), None), "{i}");
    r.go(json!({"op": "import_video", "path": v, "every": 2}));
    let dir = r.wait("done", |v| v["event"] == "import_video" && v["state"] == "done");
    assert_eq!((&dir["made"], &dir["wanted"], &dir["dim"]), (&json!(10), &json!(10), &json!(false)), "{dir}");
    // From now on it says how many photos there are already.
    let i = r.go(json!({"op": "video_info", "path": v}));
    assert_eq!((&i["imported"], &i["folder"]), (&json!(10), &dir["folder"]), "{i}");
    assert!(r.events.lock().unwrap().iter().any(|v| v["event"] == "import_video" && v["state"] == "running"));
    // The photos live in the library, and are a project at once, there after a restart too.
    assert!(dir["folder"].as_str().unwrap().contains("library"), "{dir}");
    let list = r.go(json!({"op": "projects"}));
    assert_eq!((&list[0]["count"], list[0]["strip"].as_array().unwrap().len()), (&json!(10), 8), "{list}");
    assert_eq!(list[0]["stamp"], i["stamp"]);
    let id = list[0]["id"].clone();
    r.enter(json!({"op": "open", "project": id}));
    r.go(json!({"op": "edit", "patch": {"name": "From a video"}}));
    r.go(json!({"op": "close"}));
    // Once more: the edit of the first time is not lost.
    r.forget();
    r.go(json!({"op": "import_video", "path": v, "every": 2}));
    r.wait("done", |v| v["event"] == "import_video" && v["state"] == "done");
    assert_eq!(r.go(json!({"op": "projects"}))[0]["name"], "From a video");
    // A file that is not a video says so.
    r.forget();
    r.go(json!({"op": "import_video", "path": r.dir.path().join("none.mp4"), "every": 2}));
    let f = r.wait("failed", |v| v["event"] == "import_video" && v["state"] == "failed");
    assert!(f["message"].as_str().unwrap().contains("could not be opened"), "{f}");
}

mod finding;

fn osv_at(dir: &Path, name: &str, frames: u32, preview: bool) -> PathBuf {
    // Started 2026-09-24 20:06:39 UTC, 5 s a photo.
    let created = crate::catalog::days_from_civil(2026, 9, 24) as u64 * 86400 + 20 * 3600 + 6 * 60 + 39 + crate::osv::FROM_1904;
    crate::osv::fake::clip(dir, name, frames, preview, created, false, frames as u64 * 5)
}

#[test]
fn osv_info_has_space_and_times() {
    let r = Rig::new(0);
    let p = osv_at(r.dir.path(), "CAM_20260924220639_0012_D.OSV", 1674, true);
    let i = r.go(json!({"op": "video_info", "path": p}));
    assert_eq!((i["kind"].as_str(), i["frames"].as_u64(), i["w"].as_u64(), i["h"].as_u64()), (Some("osv"), Some(1674), Some(7680), Some(3840)), "{i}");
    assert_eq!((i["interval_s"].as_f64(), i["start"].as_str(), i["bytes_per_photo"].as_u64()), (Some(5.0), Some("2026-09-24 22:06"), Some(8_500_000)), "{i}");
    assert!((i["fps"].as_f64().unwrap() - 0.2).abs() < 1e-9);
    assert!(i["free"].as_u64().unwrap() > 0, "{i}");
    // An ordinary video says what it is and how much room there is too.
    let v = r.dir.path().join("clip.mp4");
    {
        let mut e = crate::encode::open(&crate::encode::Spec { w: 256, h: 128, fps: 30, codec: crate::encode::Codec::H264, bitrate: 1_000_000, sound: false }, &v).unwrap();
        for k in 0..3u64 {
            e.picture(&vec![60u8; 256 * 128 * 3 / 2], k).unwrap();
        }
        e.finish().unwrap();
    }
    let i = r.go(json!({"op": "video_info", "path": v}));
    assert_eq!(i["kind"], "video");
    assert!(i["free"].as_u64().unwrap() > 0, "{i}");
    // An empty clip, as the camera leaves when a recording is cut short, says so.
    std::fs::write(r.dir.path().join("CAM_1.OSV"), b"").unwrap();
    assert!(r.ask(json!({"op": "video_info", "path": r.dir.path().join("CAM_1.OSV")})).unwrap_err().contains("empty"));
}

#[test]
fn scan_lists_clips_but_not_empty_ones() {
    let r = Rig::new(0);
    let card = r.dir.path().join("card").join("DCIM").join("CAM_001");
    std::fs::create_dir_all(&card).unwrap();
    osv_at(&card, "CAM_20260924220639_0012_D.OSV", 1674, true);
    std::fs::write(card.join("CAM_20260924220201_0009_D.OSV"), b"").unwrap();
    r.go(json!({"op": "scan", "folders": [r.dir.path().join("card")]}));
    let s = r.event("sets");
    let clips = s["clips"].as_array().unwrap();
    assert_eq!(clips.len(), 1, "{s}");
    // The empty one is told of, as a recording that broke off.
    assert_eq!(s["cut_off"], 1, "{s}");
    let c = &clips[0];
    assert_eq!((c["name"].as_str(), c["frames"].as_u64(), c["interval_s"].as_f64(), c["start"].as_str()), (Some("CAM_20260924220639_0012_D.OSV"), Some(1674), Some(5.0), Some("2026-09-24 22:06")), "{c}");
    assert!(Path::new(c["thumb"].as_str().unwrap()).is_file(), "{c}");
    assert!(c["path"].as_str().unwrap().ends_with("CAM_20260924220639_0012_D.OSV"));
}

#[test]
fn a_clip_imported_before_says_so() {
    let r = Rig::new(0);
    let card = r.dir.path().join("card");
    std::fs::create_dir_all(&card).unwrap();
    let p = osv_at(&card, "CAM_20260924220639_0012_D.OSV", 1674, true);
    osv_at(&card, "CAM_20260925220639_0013_D.OSV", 1674, true);
    // Once into the library, once more into a folder chosen for it, and one of another clip.
    let other = r.dir.path().join("other");
    let names = [(r.library().join("photos"), "CAM_20260924220639_0012_D 20260924_220639", 4), (other.clone(), "CAM_20260924220639_0012_D 20260924_220639 2", 6), (other.clone(), "CAM_20260924220639_0012_D 20260924_220639 old", 9)];
    for (at, name, photos) in &names {
        std::fs::create_dir_all(at.join(name)).unwrap();
        (0..*photos).for_each(|k| std::fs::write(at.join(name).join(format!("IMG_{k}.jpg")), b"x").unwrap());
    }
    std::fs::write(r.library().join("imports.json"), json!([other]).to_string()).unwrap();
    let i = r.go(json!({"op": "video_info", "path": p}));
    assert_eq!((&i["imported"], &i["folder"], &i["stamp"]), (&json!(6), &json!(other.join(names[1].1)), &json!("20260924_220639")), "{i}");
    r.go(json!({"op": "scan", "folders": [card]}));
    let s = r.event("sets");
    assert_eq!((&s["clips"][0]["imported"], &s["clips"][0]["folder"], s["clips"][1].get("imported")), (&i["imported"], &i["folder"], None), "{s}");
}

#[test]
fn closing_the_app_during_an_import_leaves_no_half_folder() {
    let r = Rig::new(0);
    let v = r.dir.path().join("clip.mp4");
    let mut e = crate::encode::open(&crate::encode::Spec { w: 640, h: 360, fps: 30, codec: crate::encode::Codec::H264, bitrate: 1_000_000, sound: false }, &v).unwrap();
    for k in 0..300u64 {
        e.picture(&vec![(40 + k / 2) as u8; 640 * 360 * 3 / 2], k).unwrap();
    }
    e.finish().unwrap();
    let photos = r.library().join("photos");
    r.go(json!({"op": "import_video", "path": v, "every": 1}));
    r.wait("some of the photos", |v| v["event"] == "import_video" && v["state"] == "running");
    drop(r.studio);
    let left: Vec<_> = std::fs::read_dir(&photos).map_or(vec![], |d| d.flatten().map(|f| f.file_name()).collect());
    assert!(left.is_empty(), "{left:?}");
}

/// As if last changed long ago.
fn age(p: &Path) {
    let mut o = std::fs::File::options();
    #[cfg(windows)]
    let f = std::os::windows::fs::OpenOptionsExt::custom_flags(o.write(true), 0x0200_0000).open(p);
    #[cfg(not(windows))]
    let f = o.read(true).open(p);
    f.unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(2 * 86_400)).unwrap();
}

#[test]
fn what_imports_left_behind_is_gone_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let (library, other) = (dir.path().join("library"), dir.path().join("other"));
    let half = |at: &Path| {
        let p = at.join(".unfinished clip 20260620_220639");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("IMG_1.jpg"), b"x").unwrap();
        std::fs::write(p.join("lock"), b"").unwrap();
        p
    };
    let mut gone = vec![half(&library.join("photos")), half(&other)];
    std::fs::write(library.join("imports.json"), json!([other]).to_string()).unwrap();
    // Videos a phone copied from other apps go too, but nothing a project may use.
    let picked = library.join("picked");
    let copy = |name: &str, old: bool| {
        let p = picked.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"x").unwrap();
        if old {
            age(&p);
            // In a folder of its own, that one's age counts.
            if p.parent().unwrap() != picked {
                age(p.parent().unwrap());
            }
        }
        p
    };
    gone.extend([copy("1-old.mp4", true), copy("2/CAM_1.OSV", true)]);
    let kept = [copy("3-now.mp4", false), copy("4/now.mov", false), copy("5-song.mp3", true), copy("6/song.mp4", true)];
    std::fs::create_dir_all(library.join("projects/a")).unwrap();
    std::fs::write(library.join("projects/a/project.json"), json!({"music": {"path": kept[3]}}).to_string()).unwrap();
    let r = Rig::over(dir);
    let until = Instant::now() + Duration::from_secs(20);
    while gone.iter().any(|p| p.exists()) {
        assert!(Instant::now() < until, "{:?}", gone.iter().filter(|p| p.exists()).collect::<Vec<_>>());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(kept.iter().all(|p| p.exists()), "{:?}", kept.iter().filter(|p| !p.exists()).collect::<Vec<_>>());
    drop(r);
}

#[test]
fn a_phones_copy_of_a_video_goes_once_it_is_imported() {
    let r = Rig::new(0);
    let v = r.library().join("picked").join("17").join("clip.mp4");
    std::fs::create_dir_all(v.parent().unwrap()).unwrap();
    std::fs::write(&v, include_bytes!("../../testdata/untagged_hd.mp4")).unwrap();
    // It stays for another try as long as there are no photos.
    r.go(json!({"op": "import_video", "path": v, "every": 100, "to": v.join("not a folder")}));
    r.wait("failed", |v| v["event"] == "import_video" && v["state"] == "failed");
    assert!(v.exists());
    r.go(json!({"op": "import_video", "path": v, "every": 1}));
    r.wait("done", |v| v["event"] == "import_video" && v["state"] == "done");
    assert!(!v.exists() && !v.parent().unwrap().exists());
}

fn red() -> crate::ai::Maker {
    Arc::new(|a: &Path, _: &Path, _: f32, o: &Path, _: &AtomicBool| {
        let p = crate::jpeg::decode(&std::fs::read(a)?)?;
        let px: Vec<u8> = (0..p.w * p.h).flat_map(|_| [230u8, 20, 20]).collect();
        std::fs::write(o, crate::jpeg::encode(&px, p.w, p.h, 95)?)?;
        Ok(())
    })
}

#[test]
fn export_uses_ai_for_gaps_left_on_automatic() {
    let r = ai_rig(20, red());
    r.forget();
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "pace": {"length": 1.0}}}));
    r.wait("ai idle", |v| v["event"] == "ai" && v["state"] == "idle");
    assert_eq!(made_files(&r), 2);
    let out = r.dir.path().join("out");
    r.go(json!({"op": "export", "presets": ["full360"], "folder": out}));
    let done = r.wait("finished export", |v| v["event"] == "export" && (v["state"] == "done" || v["state"] == "failed"));
    assert_eq!(done["state"], "done", "{done}");
    let path = done["report"]["path"].as_str().unwrap();
    let reddest = (0..30)
        .map(|n| {
            let f = crate::export::tests::seen(std::path::Path::new(path), n);
            f.chunks(3).map(|c| c[0] as f32 - c[1] as f32).sum::<f32>() / (f.len() / 3).max(1) as f32
        })
        .fold(f32::MIN, f32::max);
    assert!(reddest > 120.0, "the made pictures are not in the video: {reddest}");
}

#[test]
fn reopening_while_making_still_makes_the_new_pictures() {
    let r = ai_rig(20, slow(400));
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "ai"}}}));
    r.wait("making", |v| v["event"] == "ai" && v["state"] == "running");
    // Home and straight back in, while the picture is still being made.
    r.go(json!({"op": "close"}));
    let id = r.go(json!({"op": "projects"}))[0]["id"].clone();
    r.go(json!({"op": "open", "project": id}));
    let until = Instant::now() + Duration::from_secs(10);
    while made_files(&r) < 2 {
        assert!(Instant::now() < until, "only {} made after reopening: {:?}", made_files(&r), r.events.lock().unwrap().iter().filter(|v| v["event"] == "ai" || v["event"] == "project").collect::<Vec<_>>());
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_gap_explorer_still_shows_fade_and_motion_when_the_ai_fails() {
    let bad: crate::ai::Maker = Arc::new(|_: &Path, _: &Path, _: f32, _: &Path, _: &AtomicBool| anyhow::bail!("vkCreateInstance failed -9"));
    let r = ai_rig(20, bad);
    r.go(json!({"op": "ai_stop"}));
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "blend"}}}));
    let v = r.go(json!({"op": "gap_look", "at": 5, "k": 0.5, "w": 320, "h": 180}));
    assert!(v["files"]["blend"].is_string() && v["files"]["motion"].is_string(), "{v}");
    assert!(v["files"].get("ai").is_none(), "{v}");
    assert_eq!(v["ai_problem"], "The graphics card could not run it.", "{v}");
    assert!(v["ai_detail"].as_str().unwrap().contains("vkCreateInstance"), "{v}");
}

/// Never finishes a picture until told to stop.
fn stuck() -> crate::ai::Maker {
    Arc::new(|_: &Path, _: &Path, _: f32, _: &Path, s: &AtomicBool| {
        let until = Instant::now() + Duration::from_secs(30);
        while !s.load(Ordering::Relaxed) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        anyhow::bail!("stopped")
    })
}

#[test]
fn stop_ends_a_picture_being_made() {
    let r = ai_rig(20, stuck());
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "ai"}}}));
    r.wait("making", |v| v["event"] == "ai" && v["state"] == "running");
    let begun = Instant::now();
    r.go(json!({"op": "ai_stop"}));
    r.wait("ai idle", |v| v["event"] == "ai" && v["state"] == "idle");
    assert!(begun.elapsed() < Duration::from_secs(3), "{:?}", begun.elapsed());
    // Stopping is not a failure.
    assert!(ai_events(&r, "failed").is_empty(), "{:?}", ai_events(&r, "failed"));
}

#[test]
fn export_cancel_is_not_held_up_by_a_picture_being_made() {
    let r = ai_rig(20, stuck());
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false}, "gaps": {"5": "ai"}}}));
    r.wait("making", |v| v["event"] == "ai" && v["state"] == "running");
    r.go(json!({"op": "export", "presets": ["vertical"], "folder": r.dir.path().join("out")}));
    std::thread::sleep(Duration::from_millis(200));
    let begun = Instant::now();
    r.go(json!({"op": "export_cancel"}));
    r.wait("export cancelled", |v| v["event"] == "export" && v["state"] == "cancelled");
    assert!(begun.elapsed() < Duration::from_secs(3), "{:?}", begun.elapsed());
    r.go(json!({"op": "ai_stop"}));
}

#[test]
fn corners_clicked_on_the_preview_come_back_where_they_were_clicked() {
    let _lock = crate::test_lock::timing();
    let r = Rig::new(12);
    r.open(false);
    // Looking straight down, as the app does while the outline is drawn.
    r.go(json!({"op": "look", "cam": {"yaw": 0.0, "pitch": -90.0, "roll": 0.0, "fov": 110.0, "warmth": 0.0}}));
    r.still();
    let spots = [[0.3, 0.4], [0.7, 0.4], [0.6, 0.7]];
    let corners: Vec<Value> = spots.iter().map(|s| r.go(json!({"op": "point_at", "x": s[0], "y": s[1]}))).collect();
    assert!(corners.iter().all(|c| c[1].as_f64().unwrap() < 60.0), "all below: {corners:?}");
    r.go(json!({"op": "edit", "patch": {"fx": {"mount_outline": corners}}}));
    r.still();
    let back = r.go(json!({"op": "outline_spots"}));
    for (s, b) in spots.iter().zip(back.as_array().unwrap()) {
        assert!((b[0].as_f64().unwrap() - s[0]).abs() < 0.01 && (b[1].as_f64().unwrap() - s[1]).abs() < 0.01, "{s:?} {b}");
    }
    // Looking up, the corners are off the picture.
    r.go(json!({"op": "look", "cam": {"yaw": 0.0, "pitch": 60.0, "roll": 0.0, "fov": 60.0, "warmth": 0.0}}));
    r.still();
    assert!(r.go(json!({"op": "outline_spots"})).as_array().unwrap().iter().all(Value::is_null));
}

#[test]
fn closing_the_app_does_not_wait_for_a_gap_being_looked_at() {
    let r = ai_rig(20, stuck());
    // One picture is being made in the background, and the gap being looked at waits for its own.
    r.go(json!({"op": "edit", "patch": {"decisions": {"5": false, "6": false, "12": false}, "gaps": {"5": "blend", "12": "ai"}}}));
    r.wait("making", |v| v["event"] == "ai" && v["state"] == "running");
    std::thread::scope(|t| {
        let look = t.spawn(|| r.studio.call(&json!({"op": "gap_look", "at": 5, "k": 0.5, "w": 320, "h": 180}).to_string()));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!look.is_finished(), "it is waiting for the picture");
        let begun = Instant::now();
        r.studio.hush();
        look.join().unwrap();
        // The picture that is being drawn is finished first.
        assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
    });
}

#[test]
fn an_export_that_loses_the_graphics_card_ends_and_the_next_one_works() {
    let r = Rig::new(12);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 20.0}}}));
    r.still();
    let out = r.dir.path().join("out");
    r.go(json!({"op": "export", "presets": ["vertical"], "folder": out}));
    r.wait("some of the video", |v| v["event"] == "export" && v["state"] == "running");
    r.studio.0.graphics.get(&|| true).unwrap().lose();
    let end = r.wait("an end", |v| v["event"] == "export" && (v["state"] == "failed" || v["state"] == "done"));
    assert_eq!(end["state"], "failed");
    assert!(end["message"].as_str().unwrap().contains("graphics card"), "{end}");
    r.wait("idle", |v| v["event"] == "export" && v["state"] == "idle");
    r.forget();
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 1.0}}}));
    // In another folder, as what wrote the first may not have let go of its file yet.
    r.go(json!({"op": "export", "presets": ["vertical"], "folder": out.join("next")}));
    let end = r.wait("the next one", |v| v["event"] == "export" && (v["state"] == "failed" || v["state"] == "done"));
    assert_eq!(end["state"], "done", "{end}");
    // The preview works again as well.
    let before = r.studio.viewer().status().drawn;
    r.go(json!({"op": "seek", "t": 0.5}));
    r.still();
    assert!(r.studio.viewer().status().drawn > before);
}
