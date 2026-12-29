//! Finding photos, reading them and lining them up.

use super::*;
use crate::project::Sample;

#[test]
fn a_look_tells_of_pictures_that_make_no_timelapse() {
    let r = Rig::new(0);
    let shots = r.dir.path().join("shots");
    for n in ["a.ARW", "b.arw", "c.jpg"] {
        std::fs::write(shots.join(n), b"x").unwrap();
    }
    r.go(json!({"op": "scan", "folders": [shots]}));
    let s = r.event("sets");
    assert_eq!((&s["sets"], &s["others"]), (&json!([]), &json!({"ARW": 2, "JPG": 1})), "{s}");
}

/// The same names and sizes elsewhere are the same photos. What was known of them stays what the edit was
/// made with, such as the time on the clock.
#[test]
fn photos_found_again_change_nothing_but_their_place() {
    let r = Rig::new(5);
    let id = r.find(&r.dir.path().join("shots"));
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    r.go(json!({"op": "close"}));
    let mut p = r.saved(&id);
    let mut set = (*p.set).clone();
    set.files.iter_mut().for_each(|f| (f.time_ms, f.height) = (f.time_ms - 7_200_000, 500));
    let times: Vec<i64> = set.files.iter().map(|f| f.time_ms).collect();
    p.set = Arc::new(set);
    p.save(&r.library().join("projects").join(id.as_str().unwrap()).join("project.json")).unwrap();
    let new = r.dir.path().join("another drive");
    std::fs::rename(r.dir.path().join("shots"), &new).unwrap();
    assert_eq!(r.find(&new), id);
    let q = r.saved(&id);
    assert!(q.set.files.iter().all(|f| f.path.starts_with(&new) && f.height == 500));
    assert_eq!(q.set.files.iter().map(|f| f.time_ms).collect::<Vec<_>>(), times);
}

#[test]
fn an_area_with_too_little_to_hold_on_to_is_told() {
    let r = Rig::new(20);
    r.open(false);
    let turns = || r.go(json!({"op": "frames"}))["yaw"].clone();
    let before = turns();
    let draw = |to: f32| {
        r.forget();
        r.go(json!({"op": "edit", "patch": {"align": {"anchor": {"kind": "area", "x0": 0.3, "y0": 0.6, "x1": 0.3 + to, "y1": 0.6 + to, "photo": 4}}}}));
    };
    draw(0.03);
    let told = r.event("trouble");
    assert!(told["message"].as_str().unwrap().contains("too little"), "{told}");
    r.wait("the end of it", |v| v["event"] == "aligning" && v["done"] == v["total"]);
    assert_eq!(turns(), before, "the photos stay lined up as they were");
    // The next edit does not begin again.
    r.forget();
    r.go(json!({"op": "edit", "patch": {"name": "x"}}));
    std::thread::sleep(Duration::from_millis(400));
    assert!(!r.events.lock().unwrap().iter().any(|v| v["event"] == "aligning" || v["event"] == "trouble"));
    draw(0.25);
    r.wait("the end of it", |v| v["event"] == "aligning" && v["done"] == v["total"]);
    let until = Instant::now() + Duration::from_secs(20);
    while turns() == before {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!r.events.lock().unwrap().iter().any(|v| v["event"] == "trouble"));
}

#[test]
fn a_night_too_dark_to_steady_is_told_once() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("shots")).unwrap();
    for i in 0..4 {
        shoot(&dir.path().join("shots"), i, &Pretend { light: 0.05, ..Default::default() });
    }
    let r = Rig::over(dir);
    r.open(false);
    let told = r.event("trouble");
    assert!(told["message"].as_str().unwrap().contains("too little"), "{told}");
    r.go(json!({"op": "close"}));
    r.enter(json!({"op": "open", "project": r.go(json!({"op": "projects"}))[0]["id"]}));
    assert!(!r.events.lock().unwrap().iter().any(|v| v["event"] == "trouble"));
}

/// Photo `i` of a night, 5 seconds after the one before.
fn shoot(dir: &Path, i: usize, s: &Pretend) {
    let f = frame(s, 1024, 512);
    let p = dir.join(format!("IMG_20260101_200000_00_{:03}.jpg", i + 1));
    std::fs::write(&p, crate::jpeg::encode(&f.px, f.w, f.h, 92).unwrap()).unwrap();
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i as u64 * 5)).unwrap();
}

/// The tripod is knocked by 10 degrees, and stays that way for the greater part of the night. The photos
/// after that lie in a second folder, which is out of reach for a while.
#[test]
fn what_is_framed_while_photos_come_in_stays_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let shots = dir.path().join("shots");
    let n = (std::thread::available_parallelism().map_or(4, |n| n.get()) * 2).max(8);
    let (first, second) = (shots.join("Camera01"), shots.join("Camera02"));
    for d in [&first, &second] {
        std::fs::create_dir_all(d).unwrap();
    }
    for i in 0..n * 2 + 4 {
        shoot(if i < n { &first } else { &second }, i, &Pretend { pose: Pose::new(0.0, if i < n { 0.0 } else { 10.0 }, 0.0), ..Default::default() });
    }
    let r = Rig::over(dir);
    let id = r.find(&shots);
    let away = shots.join("away");
    std::fs::rename(&second, &away).unwrap();
    r.forget();
    r.go(json!({"op": "open", "set": id, "copy": true}));
    r.event("card_gone");
    // Where the middle of the picture is on the first photo.
    let seen = || {
        r.studio.0.with(|o| {
            let t = o.timeline()?;
            let c = t.camera(0.0);
            Ok((crate::rot::apply(&t.poses[0].mat(), crate::rot::apply(&crate::rot::view(c.yaw, c.pitch, 0.0), [0.0, 0.0, 1.0])), t.poses[0]))
        })
        .unwrap()
    };
    let apart = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f32>().clamp(-1.0, 1.0).acos().to_degrees();
    r.go(json!({"op": "edit", "patch": {"view": {"yaw": 30.0, "pitch": 5.0}}}));
    let framed = seen();
    r.studio.0.add_take((0..4).map(|i| Sample { f: i as f32, yaw: -40.0 + i as f32, pitch: 12.0, roll: 0.0, fov: 70.0, rate: 1.0 }).collect(), None);
    let moved = seen();
    assert!(apart(framed.0, moved.0) > 40.0);
    std::fs::rename(&away, &second).unwrap();
    r.event("ready");
    let now = seen();
    assert!(now.1.distance(&moved.1) > 8.0, "the turns are counted from the middle: {:?}", now.1);
    assert!(apart(now.0, moved.0) < 0.2, "the move shows something else by {}", apart(now.0, moved.0));
    r.go(json!({"op": "undo"}));
    assert!(apart(seen().0, framed.0) < 0.2, "the view shows something else by {}", apart(seen().0, framed.0));
    // What was never framed stays straight ahead.
    r.go(json!({"op": "undo"}));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["view"]["yaw"], 0.0);
}

/// Plain photos that do not say how wide they are turn out to be wider or narrower once all are read.
#[test]
fn moves_and_keyframes_keep_their_place_when_the_lens_is_found() {
    let file = |i: i64| catalog::FileInfo { path: format!("{i}.jpg").into(), size: 1, time_ms: i * 5000, width: 1200, height: 800 };
    let set = SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files: (0..10).map(file).collect(), interval_s: 5.0, is_360: false, fov: 0.0, turned: 0 };
    // Never framed, all of the photo is shown as before.
    let mut h = History::new(Project::new(set.clone()));
    h.set_width(95.0);
    h.recount(Pose::default(), Pose::new(0.5, 3.0, 0.0));
    assert!(h.now.view.yaw == 0.0 && h.now.view.pitch == 0.0 && (h.now.view.fov - 95.0).abs() < 0.01, "{:?}", h.now.view);
    let mut p = Project::new(set);
    p.takes.push(Take { id: 1, name: "a".into(), enabled: true, smoothing: 0.0, use_speed: false, samples: Arc::new((0..5).map(|i| Sample { f: i as f32, yaw: 10.0, pitch: -6.0, roll: 0.0, fov: 65.0, rate: 1.0 }).collect()), adjust: Default::default(), join: Default::default(), strength: 1.0, aurora: None });
    p.view.yaw = 4.0;
    p.keys.push(serde_json::from_value(json!({"f": 0.0, "yaw": 8.0, "pitch": 3.0, "zoom": 1.0})).unwrap());
    let mut h = History::new(p);
    // The same edge of the photo, seen through a lens of 95 degrees instead of the usual 65.
    let place = |deg: f32, wide: f32| deg.to_radians().tan() / (wide.to_radians() * 0.5).tan();
    let old = h.now.clone();
    h.set_width(95.0);
    let (a, b) = (&old.takes[0].samples[2], &h.now.takes[0].samples[2]);
    for (a, b) in [(a.yaw, b.yaw), (a.pitch, b.pitch), (a.fov * 0.5, b.fov * 0.5), (old.view.yaw + old.keys[0].yaw, h.now.view.yaw + h.now.keys[0].yaw), (old.keys[0].pitch, h.now.keys[0].pitch), (old.view.fov * 0.25, h.now.view.fov * 0.5 * (-h.now.keys[0].zoom).exp2())] {
        assert!((place(a, 65.0) - place(b, 95.0)).abs() < 0.001, "{a} became {b}");
    }
    assert_eq!(*old.takes[0].samples, [a.clone(); 5].iter().enumerate().map(|(i, s)| Sample { f: i as f32, ..*s }).collect::<Vec<_>>(), "the recording itself is another one now");
}

/// Sets were not always put together as they are now, so a project may hold only some of a set's photos.
#[test]
fn a_project_with_other_photos_than_the_set_finds_them_again() {
    let r = Rig::new(6);
    let id = r.find(&r.dir.path().join("shots"));
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    r.go(json!({"op": "close"}));
    let mut p = r.saved(&id);
    let mut set = (*p.set).clone();
    (set.id, p.section) = ("before".into(), [0, 4]);
    set.files.truncate(4);
    p.set = Arc::new(set);
    r.go(json!({"op": "delete_project", "id": id}));
    p.save(&r.library().join("projects").join("before").join("project.json")).unwrap();
    let new = r.dir.path().join("another drive");
    std::fs::rename(r.dir.path().join("shots"), &new).unwrap();
    assert_ne!(r.find(&new), json!("before"));
    let q = r.saved(&json!("before"));
    assert!(q.set.files.len() == 4 && q.set.files.iter().all(|f| f.path.exists()), "{:?}", q.set.files);
}

/// A move that follows the aurora is found again when what it follows is changed, over the photos it had.
#[test]
fn what_an_aurora_move_follows_can_be_changed_later() {
    let r = Rig::new(12);
    let id = r.find(&r.dir.path().join("shots"));
    r.enter(json!({"op": "open", "set": id, "copy": false}));
    r.studio.0
        .with(|o| {
            for s in &mut Arc::make_mut(&mut o.analysis).stats {
                (8..20).for_each(|x| s.cells[4 * crate::analyze::CELLS_X + x] = [20.0, 120.0, 20.0]);
            }
            Ok(())
        })
        .unwrap();
    r.forget();
    r.go(json!({"op": "tool", "name": "aurora"}));
    r.event("take");
    let take = || r.go(json!({"op": "project"}))["edit"]["takes"][0].clone();
    let yaw = || r.studio.0.with(|o| Ok(o.history.now.takes[0].samples[6].yaw)).unwrap();
    let (first, was) = (yaw(), take());
    assert_eq!((&was["aurora"]["follow"], &was["name"]), (&json!("all"), &json!("Aurora")));
    // The view's zoom has changed since, but the move keeps its own.
    let fov = was["aurora"]["fov"].clone();
    r.go(json!({"op": "edit", "patch": {"view": {"fov": 40.0}}}));
    for along in [0.3, 0.6, 1.0] {
        r.go(json!({"op": "take", "id": 1, "aurora": {"along": along}}));
    }
    assert!(yaw() > first + 30.0, "{first} {}", yaw());
    let now = take();
    assert_eq!((&now["aurora"]["fov"], &now["from"], &now["to"]), (&fov, &was["from"], &was["to"]));
    // Dragging was one step.
    r.go(json!({"op": "undo"}));
    assert_eq!((yaw(), take()["aurora"].clone()), (first, was["aurora"].clone()));
    // One from before these settings were kept has them too when it is opened, a recorded one does not.
    r.go(json!({"op": "close"}));
    let at = r.library().join("projects").join(id.as_str().unwrap()).join("project.json");
    let mut p: Value = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
    p["takes"][0].as_object_mut().unwrap().remove("aurora");
    std::fs::write(&at, p.to_string()).unwrap();
    assert!(r.saved(&id).takes[0].aurora.is_some());
    p["takes"][0]["samples"][1]["f"] = json!(1.4);
    std::fs::write(&at, p.to_string()).unwrap();
    assert!(r.saved(&id).takes[0].aurora.is_none());
}
