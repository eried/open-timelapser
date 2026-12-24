//! Edits saved by earlier versions, one for each that changed what is saved. They were written by
//! those versions themselves and use all they had. A release that saves something new adds its
//! own: the project.json of an edit that uses it.

use crate::project::Project;
use crate::timeline::{tests::project, Timeline};
use serde_json::Value;

const SAVED: [(&str, &str); 4] = [
    ("1.0.0", include_str!("../testdata/project-1.0.0.json")),
    ("1.0.2", include_str!("../testdata/project-1.0.2.json")),
    ("1.0.3", include_str!("../testdata/project-1.0.3.json")),
    ("1.0.4", include_str!("../testdata/project-1.0.4.json")),
];
/// Choices that were taken away on purpose.
const GONE: [&str; 1] = [".music.find.hear"];

/// What `old` says and `new` does not say any more.
fn lost(old: &Value, new: &Value, at: &str, out: &mut Vec<String>) {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => a.iter().for_each(|(k, v)| lost(v, b.get(k).unwrap_or(&Value::Null), &format!("{at}.{k}"), out)),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a.iter().zip(b).enumerate().for_each(|(i, (v, w))| lost(v, w, &format!("{at}.{i}"), out)),
        (Value::Number(a), Value::Number(b)) if (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 1e-5 => {}
        _ if old == new || GONE.contains(&at) => {}
        _ => out.push(format!("{at}: {old} is {new}")),
    }
}

#[test]
fn edits_of_every_earlier_version_open_as_they_were_left() {
    for (version, text) in SAVED {
        let d = tempfile::tempdir().unwrap();
        let at = d.path().join("project.json");
        std::fs::write(&at, text).unwrap();
        let mut p = Project::load(&at).unwrap_or_else(|e| panic!("{version}: {e:#}"));
        p.tidy();
        let now = serde_json::to_value(&p).unwrap();
        let mut gone = vec![];
        lost(&serde_json::from_str(text).unwrap(), &now, "", &mut gone);
        assert!(gone.is_empty(), "{version}: {gone:#?}");
        let (_, photos) = project(p.set.files.len());
        let t = Timeline::build(&p, &photos).unwrap_or_else(|e| panic!("{version}: {e:#}"));
        assert!((t.duration() - 6.5).abs() < 0.1 && !t.used[3], "{version}: {} s", t.duration());
        // Saved again, it is the same edit.
        p.save(&at).unwrap();
        assert_eq!(serde_json::to_value(Project::load(&at).unwrap()).unwrap(), now, "{version}");
    }
}
