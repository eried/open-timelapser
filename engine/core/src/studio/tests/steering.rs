//! Steering from outside the window: by a linked phone, by turning the phone the app runs on,
//! and by a game controller.

use super::*;
use crate::pad::{Buttons, Input, Pad};
use tungstenite::{stream::MaybeTlsStream, Message, WebSocket};

/// A phone's end of the link.
struct Phone(WebSocket<MaybeTlsStream<std::net::TcpStream>>);

impl Phone {
    fn link(r: &Rig) -> Phone {
        let a = r.go(json!({"op": "remote", "on": true}));
        let (host, key) = a["url"].as_str().unwrap().strip_prefix("http://").unwrap().split_once('/').unwrap();
        r.forget();
        let (w, _) = tungstenite::connect(format!("ws://127.0.0.1:{}/ws/{key}", host.split_once(':').unwrap().1)).unwrap();
        if let MaybeTlsStream::Plain(s) = w.get_ref() {
            s.set_read_timeout(Some(Duration::from_millis(2))).unwrap();
        }
        r.wait("the link", |v| v["event"] == "remote" && v["linked"] == true);
        Phone(w)
    }
    fn say(&mut self, v: Value) {
        self.0.send(Message::Text(v.to_string().into())).unwrap();
    }
    /// Answers the pictures that came, as the page and the app do.
    fn answer(&mut self) {
        while let Ok(m) = self.0.read() {
            if matches!(m, Message::Binary(_)) {
                self.say(json!({"got": true}));
            }
        }
    }
}

/// How a phone lies in the hand when it is held upright and turned right by so many degrees.
fn held(yaw: f32) -> Value {
    let ((s, c), h) = ((-yaw.to_radians() / 2.0).sin_cos(), std::f32::consts::FRAC_1_SQRT_2);
    json!([c * h, s * h, s * h, c * h])
}

/// A project with these changes.
fn opened(n: usize, change: Value) -> Rig {
    let r = Rig::new(n);
    r.open(false);
    r.go(json!({"op": "edit", "patch": change}));
    r.go(json!({"op": "size", "w": 320, "h": 180}));
    r
}

/// The same with its first picture shown, for tests that watch it move.
fn shown(n: usize, change: Value) -> Rig {
    let r = opened(n, change);
    r.still();
    r
}

impl Rig {
    pub(super) fn now(&self) -> crate::viewer::Status {
        self.studio.viewer().status()
    }
    fn view(&self) -> [f64; 3] {
        let v = &self.go(json!({"op": "project"}))["edit"]["view"];
        ["yaw", "pitch", "fov"].map(|k| v[k].as_f64().unwrap())
    }
    pub(super) fn soon(&self, what: &str, f: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(6);
        while !f() {
            assert!(Instant::now() < until, "{what}: {:?}", self.now());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn a_move_plays_while_a_phone_looks_on() {
    let _lock = crate::test_lock::timing();
    let r = shown(20, json!({"pace": {"length": 6.0}, "keys": [{"f": 0.0, "yaw": 10.3}, {"f": 19.0, "yaw": 47.7}]}));
    let mut w = Phone::link(&r);
    let planned = || {
        let s = r.now();
        let c = r.studio.0.with(|o| Ok(o.timeline()?.camera(s.photo))).unwrap();
        assert!(s.playing && !s.looking && (s.cam.yaw - c.yaw).abs() < 1e-3, "{s:?} instead of {c:?}");
        s.photo
    };
    r.go(json!({"op": "play", "on": true}));
    for _ in 0..60 {
        r.run(0.017);
        w.answer();
    }
    assert!(planned() > 1.0);
    // Pressed on the computer while the view follows the phone, Play shows the move as well.
    r.go(json!({"op": "play", "on": false}));
    w.say(json!({"aim": true}));
    for k in 0..10 {
        w.say(json!({"q": held(k as f32 * 3.0)}));
        r.run(0.034);
    }
    assert!(r.now().looking);
    r.go(json!({"op": "look", "cam": null}));
    r.go(json!({"op": "play", "on": true}));
    for k in 0..20 {
        w.say(json!({"q": held(30.0 + k as f32)}));
        w.answer();
        r.run(0.034);
    }
    planned();
}

#[test]
fn what_a_phone_does_wakes_the_window() {
    let r = opened(8, json!({}));
    let mut w = Phone::link(&r);
    r.forget();
    w.say(json!({"play": true}));
    r.event("awake");
}

#[test]
fn playing_goes_on_for_a_phone_while_the_window_is_hidden() {
    let _lock = crate::test_lock::timing();
    let r = shown(20, json!({"pace": {"length": 20.0}}));
    let mut w = Phone::link(&r);
    w.say(json!({"play": true}));
    // Nobody asks for the next picture.
    r.soon("the picture stands still", || r.now().t > 0.5);
    r.go(json!({"op": "remote", "on": false}));
    r.wait("the end of the link", |v| v["event"] == "remote" && v["linked"] == false);
    std::thread::sleep(Duration::from_millis(300));
    let t = r.now().t;
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(r.now().t, t, "it rests again without a phone");
}

#[test]
fn turning_the_phone_turns_the_view_from_the_start() {
    let r = opened(8, json!({}));
    r.go(json!({"op": "steer", "aim": true}));
    for yaw in [0.0, 40.0] {
        r.go(json!({"op": "steer", "q": held(yaw)}));
        r.run(0.1);
    }
    assert!(r.now().looking && (r.now().cam.yaw - 40.0).abs() < 0.1, "{:?}", r.now());
}

#[test]
fn a_view_turned_from_outside_becomes_the_framing() {
    let r = opened(8, json!({"view": {"yaw": 1.0}}));
    let turn = |to: f32| {
        r.go(json!({"op": "steer", "aim": true}));
        for k in 0..=5 {
            r.go(json!({"op": "steer", "q": held(to * k as f32 / 5.0)}));
            r.run(0.05);
        }
    };
    turn(40.0);
    r.go(json!({"op": "steer", "aim": false}));
    assert!((r.view()[0] - 41.0).abs() < 0.2, "{:?}", r.view());
    assert!(!r.now().looking && (r.now().cam.yaw - 41.0).abs() < 0.2, "{:?}", r.now());
    // One step back, and the phone goes on from there, whether that was drawn yet or not.
    r.go(json!({"op": "undo"}));
    assert_eq!((r.view()[0], r.now().cam.yaw), (1.0, 1.0));
    // Exported or played while it is still being turned, it is in there too.
    turn(-20.0);
    r.go(json!({"op": "export", "presets": [], "folder": r.dir.path().join("out")}));
    assert!((r.view()[0] + 19.0).abs() < 0.2, "{:?}", r.view());
    turn(10.0);
    r.go(json!({"op": "play", "on": true}));
    assert!((r.view()[0] + 9.0).abs() < 0.2, "{:?}", r.view());
    r.go(json!({"op": "play", "on": false}));
    // A linked phone's finger only moves on. The view is kept once it rests.
    let mut w = Phone::link(&r);
    let before = r.view()[0];
    for _ in 0..5 {
        w.say(json!({"drag": [-0.05, 0.0]}));
        r.run(0.05);
    }
    r.soon("the view was not kept", || (r.view()[0] - before - 20.0).abs() < 1.0);
    // Beside a move it stays a look-around, which its user keeps or drops.
    r.go(json!({"op": "edit", "patch": {"keys": [{"f": 2.0, "yaw": 5.0}]}}));
    let before = r.view();
    w.say(json!({"drag": [-0.2, 0.0]}));
    std::thread::sleep(Duration::from_millis(1800));
    assert!(r.view() == before && r.now().looking, "{:?}", r.now());
}

#[test]
fn a_finger_past_the_side_of_a_flat_photo_comes_back_at_once() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("shots")).unwrap();
    for i in 0..6 {
        let f = crate::synth::frame_through(&Pretend::default(), crate::rot::Span::window(65.0, 1280, 720), 1280, 720);
        let p = dir.path().join("shots").join(format!("night_{i:04}.jpg"));
        std::fs::write(&p, crate::jpeg::encode(&f.px, f.w, f.h, 92).unwrap()).unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i as u64 * 5);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
    }
    let r = Rig::over(dir);
    r.open(false);
    let steer = |v: Value| {
        let mut v = v;
        v["op"] = "steer".into();
        r.go(v);
        r.now().cam
    };
    // Closer, then far past the right side, which the view does not go beyond.
    steer(json!({"zoom": 2.0}));
    let side = steer(json!({"drag": [-3.0, 0.0]}));
    let back = steer(json!({"drag": [0.1, 0.0]}));
    assert!(side.yaw > 5.0 && back.yaw < side.yaw - 1.0, "{side:?} {back:?}");
    // The same for zooming out, which ends at the whole photo.
    let far = steer(json!({"zoom": 0.1}));
    let near = steer(json!({"zoom": 1.5}));
    assert!(near.fov < far.fov * 0.8, "{far:?} {near:?}");
}

#[test]
fn a_recording_ends_where_its_phone_went() {
    let _lock = crate::test_lock::timing();
    let r = shown(20, json!({"pace": {"length": 12.0}}));
    let mut w = Phone::link(&r);
    let film = |w: &mut Phone, from: i32| {
        for k in 0..30 {
            w.say(json!({"q": held((from + k) as f32)}));
            r.run(0.034);
            w.answer();
        }
    };
    w.say(json!({"record": true}));
    film(&mut w, 0);
    assert!(r.now().recording);
    // The network goes for a moment, and the phone is back in time.
    drop(w);
    r.run(1.0);
    let mut w = Phone::link(&r);
    film(&mut w, 30);
    assert!(r.now().recording, "{:?}", r.now());
    let at = r.now().photo;
    // Now it is gone for good.
    r.forget();
    drop(w);
    for _ in 0..80 {
        r.run(0.1);
        if r.events.lock().unwrap().iter().any(|v| v["event"] == "take") {
            break;
        }
    }
    assert!(r.event("take")["message"].is_null());
    let t = r.go(json!({"op": "project"}))["edit"]["takes"][0].clone();
    assert!((t["to"].as_f64().unwrap() - at as f64).abs() < 0.8, "{t} was left at {at}");
    // Told with the next picture, which a slow machine takes a while for.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while r.now().recording && std::time::Instant::now() < until {
        r.run(0.05);
    }
    assert!(!r.now().recording);
}

#[test]
fn a_recording_begun_on_the_computer_goes_on_when_a_phone_leaves() {
    let _lock = crate::test_lock::timing();
    let r = shown(20, json!({"pace": {"length": 20.0}}));
    let w = Phone::link(&r);
    r.go(json!({"op": "record", "on": true}));
    r.run(0.2);
    drop(w);
    r.run(6.5);
    assert!(r.now().recording, "{:?}", r.now());
}

fn stick(x: f32) -> Input {
    Input { left: [x, 0.0], ..Default::default() }
}

#[test]
fn a_held_stick_turns_as_far_however_long_drawing_takes() {
    let r = opened(8, json!({}));
    let mut pad = Pad::default();
    // The controller is read many times before the next picture is there.
    for _ in 0..20 {
        r.studio.0.pad(&mut pad, &stick(1.0), 0.008);
    }
    assert!((r.now().cam.yaw - 20.0 * 0.008 * 90.0).abs() < 0.1, "{:?}", r.now());
}

#[test]
fn what_a_controller_does_wakes_the_window() {
    let r = opened(8, json!({}));
    let mut pad = Pad::default();
    r.forget();
    r.studio.0.pad(&mut pad, &Input { buttons: Buttons { x: true, ..Default::default() }, ..Default::default() }, 0.008);
    r.event("awake");
}

#[test]
fn a_controller_is_not_for_us_while_another_program_is_in_front() {
    let r = opened(8, json!({}));
    let mut pad = Pad::default();
    let keys = || r.go(json!({"op": "project"}))["edit"]["keys"].as_array().unwrap().len();
    let y = Input { buttons: Buttons { y: true, ..Default::default() }, ..stick(1.0) };
    r.go(json!({"op": "pad", "on": false}));
    r.studio.0.pad(&mut pad, &y, 0.05);
    assert!(keys() == 0 && !r.now().looking, "{:?}", r.now());
    // Still held when the app is in front again, the button was not pressed for it.
    r.go(json!({"op": "pad", "on": true}));
    r.studio.0.pad(&mut pad, &y, 0.05);
    assert!(keys() == 0 && r.now().looking);
    r.studio.0.pad(&mut pad, &stick(0.0), 0.05);
    r.studio.0.pad(&mut pad, &y, 0.05);
    assert_eq!(keys(), 1);
}
