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
