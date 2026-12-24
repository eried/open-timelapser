//! The song of a project: where it is, how loud, and how much of it is kept.

use super::*;

fn clicks(p: &Path) {
    std::fs::write(p, wav(crate::audio::tests::clicks(120.0, 6.0).pcm.chunks(2).map(|c| (c[0] * 20_000.0) as i16))).unwrap();
}

#[test]
fn a_song_that_is_gone_is_told_until_it_is_chosen_again() {
    let r = Rig::new(4);
    let song = r.dir.path().join("clicks.wav");
    clicks(&song);
    r.open(false);
    let gone = || r.go(json!({"op": "project"}))["song_gone"] == true;
    r.go(json!({"op": "tool", "name": "song", "path": song}));
    r.event("tool");
    assert!(!gone());
    let id = r.go(json!({"op": "project"}))["set"]["id"].clone();
    r.go(json!({"op": "close"}));
    let away = r.dir.path().join("elsewhere.wav");
    std::fs::rename(&song, &away).unwrap();
    r.forget();
    r.go(json!({"op": "open", "project": id}));
    r.event("ready");
    r.soon("the lost song was not told", gone);
    r.forget();
    r.go(json!({"op": "tool", "name": "song", "path": away}));
    r.event("tool");
    r.soon("it was found", || !gone());
    // Taking the song away leaves nothing to look for.
    std::fs::remove_file(&away).unwrap();
    r.go(json!({"op": "edit", "patch": {"music": {"path": null}}}));
    assert!(!gone());
}
