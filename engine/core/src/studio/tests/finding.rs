//! Finding photos, reading them and lining them up.

use super::*;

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
