//! Moves, speed, light and songs, asked for the way the screens do.
use super::*;

impl Rig {
    /// Opens a project of `n` photos that were never taken, as if all of them had been read.
    fn pretend(&self, n: usize, change: impl FnOnce(&mut Project, &mut Analysis)) {
        let (mut p, mut a) = crate::timeline::tests::project(n);
        // No two photos or areas are alike.
        for (i, s) in a.stats.iter_mut().enumerate() {
            for (k, c) in s.cells.iter_mut().enumerate() {
                let v = 30.0 + 40.0 * ((i * 31 + k * 17) as f32 * 0.37).sin().abs() + (i % 7) as f32;
                *c = [v, v * 1.1, v * 0.8];
            }
        }
        change(&mut p, &mut a);
        let dir = self.dir.path().join("library").join("projects").join("pretend");
        *self.studio.0.lock() = Some(Open {
            dir,
            history: History::new(p),
            analysis: Arc::new(a),
            timeline: Err("Reading photos".into()),
            kept: Default::default(),
            cancel: Default::default(),
            busy: false,
            reading: None,
            unsaved: false,
            _lock: None,
            go_on: false,
            anchor: Anchor::Ground,
            early: false, aligning: 0, song: None,
        });
        self.studio.0.changed(true).unwrap();
    }
}

/// A recorded move of `n` samples that sways about.
fn sway(id: u32, from: f32, to: f32, n: usize) -> Take {
    let samples = (0..n).map(|i| {
        let x = i as f32 / (n - 1) as f32;
        Sample { f: from + (to - from) * x, yaw: 60.0 * (x * 9.0).sin(), pitch: 10.0 * (x * 5.0).cos(), roll: 0.0, fov: 80.0, rate: 1.0 }
    });
    Take { id, name: format!("Take {id}"), enabled: true, smoothing: 60.0, use_speed: false, samples: Arc::new(samples.collect()), adjust: Default::default(), join: Default::default(), strength: 1.0, aurora: None }
}

impl Rig {
    fn timeline(&self) -> Arc<Timeline> {
        self.studio.0.with(|o| Ok(o.timeline()?.clone())).unwrap()
    }
    /// Two clicks a second for so long.
    fn clicks(&self, seconds: f32) -> PathBuf {
        let song = self.dir.path().join("clicks.wav");
        std::fs::write(&song, wav(crate::audio::tests::clicks(120.0, seconds).pcm.chunks(2).map(|c| (c[0] * 20_000.0) as i16))).unwrap();
        song
    }
}

/// How far apart two directions are, whichever way round.
fn apart(a: f32, b: f32) -> f32 {
    ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs()
}

#[test]
fn a_song_can_be_applied_again_after_changes_by_hand() {
    let r = Rig::new(40);
    r.open(false);
    r.studio.0.with(|o| Ok(o.history.now.music.beats = (0..20).map(|i| 0.1 + i as f32 * 0.2).collect())).unwrap();
    let speed = || r.go(json!({"op": "project"}))["edit"]["speed"].clone();
    r.go(json!({"op": "apply_song"}));
    let made = speed();
    assert!(made["points"].as_array().unwrap().len() > 5);
    // Some points are taken away, and with a new setting nothing comes back by itself.
    r.go(json!({"op": "edit", "patch": {"speed": {"points": []}}}));
    r.go(json!({"op": "edit", "patch": {"music": {"beat": {"mode": "wave"}}}}));
    assert_eq!(speed()["points"], json!([]));
    r.go(json!({"op": "edit", "patch": {"music": {"beat": {"mode": "rush"}}}}));
    r.go(json!({"op": "apply_song"}));
    assert_eq!(speed(), made);
    // One press of Undo brings the hand's work back.
    r.go(json!({"op": "undo"}));
    assert_eq!(speed()["points"], json!([]));
}

/// Beside the song, the speed is told by the second, with what the settings would make of it.
#[test]
fn the_speed_beside_the_song_shows_what_applying_would_do() {
    let r = Rig::new(40);
    r.open(false);
    r.studio.0.with(|o| Ok((o.history.now.music.beats = (0..20).map(|i| 0.1 + i as f32 * 0.2).collect(), o.history.now.music.path = Some("a.wav".into())))).unwrap();
    let view = || r.go(json!({"op": "song_view", "from": -1.0, "to": 1.2, "n": 221}));
    let line = |v: &Value| v.as_array().unwrap().iter().map(|x| x.as_f64()).collect::<Vec<_>>();
    let top = |l: &[Option<f64>]| l.iter().flatten().fold(0.0, |a: f64, b| a.max(*b));
    let was = view();
    let (now, asked) = (line(&was["speed"]), line(&was["asked"]));
    assert!(now[..99].iter().all(|v| v.is_none()), "nothing before the video begins");
    assert_eq!(top(&now), 1.0);
    // The first beat is a tenth of a second in.
    assert!((asked[110].unwrap() - 5.0).abs() < 0.8 && asked[101].unwrap() < 3.0, "{:?}", &asked[100..112]);
    // Another setting is seen before it is applied.
    r.go(json!({"op": "edit", "patch": {"music": {"beat": {"fast": 12.0}}}}));
    let more = view();
    assert_eq!(top(&line(&more["speed"])), 1.0);
    assert!(top(&line(&more["asked"])) > 9.0);
    // Applied, it is so.
    r.go(json!({"op": "apply_song"}));
    let done = view();
    for (a, b) in line(&more["asked"]).iter().zip(line(&done["speed"])) {
        assert!((a.unwrap_or(0.0) - b.unwrap_or(0.0)).abs() < 0.35, "{a:?} {b:?}");
    }
    // While the lane goes with the song there is only the one.
    r.go(json!({"op": "edit", "patch": {"music": {"follow": true}}}));
    assert!(view()["asked"].is_null());
}

#[test]
fn a_move_made_keyframes_changes_nothing_in_the_picture() {
    use crate::project::Join;
    use crate::timeline::tests::take;
    let r = Rig::new(0);
    let mixed = |mut t: Take, join: Join, strength: f32| {
        (t.join, t.strength) = (join, strength);
        t
    };
    let wavy = |f: f32| 40.0 * (f / 40.0).sin() + 12.0 * (f / 11.0).sin();
    let key = |f: f32, yaw: f32| Key { f, yaw, pitch: 3.0, warmth: 0.5, ..Default::default() };
    let cases: Vec<(&str, Vec<Take>, Vec<Key>)> = vec![
        ("one even pan", vec![take(1, 0.0, 299.0, |f| f * 0.6 - 90.0, 1.0)], vec![]),
        ("one by hand", vec![take(1, 10.0, 280.0, wavy, 1.0)], vec![]),
        ("two", vec![take(1, 0.0, 100.0, |_| 0.0, 1.0), take(2, 120.0, 220.0, |_| 90.0, 1.0)], vec![]),
        ("three", vec![take(1, 0.0, 100.0, |_| 0.0, 1.0), take(2, 120.0, 180.0, |_| 90.0, 1.0), take(3, 200.0, 299.0, |_| -30.0, 1.0)], vec![]),
        ("one added", vec![take(1, 0.0, 299.0, |_| 20.0, 1.0), mixed(take(2, 50.0, 150.0, |f| 100.0 + (f - 50.0) * 0.4, 1.0), Join::Add, 1.0)], vec![]),
        ("one mixed", vec![take(1, 0.0, 299.0, wavy, 1.0), mixed(take(2, 50.0, 150.0, |f| 100.0 + f * 0.4, 1.0), Join::Mix, 0.5)], vec![]),
        ("with keyframes", vec![take(1, 0.0, 100.0, |_| 0.0, 1.0), take(2, 120.0, 180.0, |_| 90.0, 1.0)], vec![key(20.0, 5.0), key(150.0, 25.0), key(250.0, -30.0)]),
        ("with keyframes glided through", vec![take(1, 100.0, 200.0, |f| f * 0.1, 1.0)], [(0.0, 5.0), (60.0, 40.0), (240.0, 80.0), (299.0, 90.0)].map(|(f, yaw)| Key { ease: Some(crate::project::Ease::Through), ..key(f, yaw) }).to_vec()),
        ("twice around", vec![take(1, 0.0, 299.0, |f| f * 2.4, 1.0)], vec![]),
    ];
    for (what, takes, keys) in cases {
        for id in takes.iter().map(|t| t.id) {
            for ease in [0.0, 12.0] {
                r.pretend(300, |p, _| (p.takes, p.keys, p.ease) = (takes.clone(), keys.clone(), ease));
                let was = r.timeline();
                r.go(json!({"op": "take_to_keys", "id": id}));
                let now = r.timeline();
                for f in 0..300 {
                    let (a, b) = (was.camera(f as f32), now.camera(f as f32));
                    let far = apart(a.yaw, b.yaw).max((a.pitch - b.pitch).abs()).max((a.warmth - b.warmth).abs() * 10.0);
                    assert!(far < 1.5, "{what}, move {id}, ease {ease}: photo {f} was {a:?} and is {b:?}");
                }
                let m = r.go(json!({"op": "project"}));
                let on: Vec<bool> = m["edit"]["takes"].as_array().unwrap().iter().filter(|t| t["id"] == id).map(|t| t["enabled"].as_bool().unwrap()).collect();
                assert_eq!(on, [false]);
                let n = m["edit"]["keys"].as_array().unwrap().len();
                assert!((1..60).contains(&n), "{what}: {n} keyframes");
            }
        }
    }
}

#[test]
fn a_move_made_keyframes_leaves_its_speed_to_the_lane() {
    use crate::project::SpeedPoint;
    let r = Rig::new(0);
    // Recorded at half speed, and from the middle on at double.
    let mut fast = crate::timeline::tests::take(2, 100.0, 200.0, |f| f, 0.5);
    Arc::make_mut(&mut fast.samples).iter_mut().filter(|s| s.f >= 150.0).for_each(|s| s.rate = 2.0);
    fast.use_speed = true;
    let slow = Take { use_speed: true, ..crate::timeline::tests::take(1, 0.0, 180.0, |_| 0.0, 0.8) };
    let point = |f: f32, speed: f32| SpeedPoint { f, speed, ease: None };
    for (takes, points) in [(vec![fast.clone()], vec![]), (vec![fast.clone()], vec![point(0.0, 2.0), point(250.0, 0.5)]), (vec![slow, fast], vec![])] {
        r.pretend(300, |p, _| {
            p.takes = takes.clone();
            p.speed.enabled = !points.is_empty();
            p.speed.points = points.clone();
        });
        let was: Vec<f32> = r.studio.0.with(|o| Ok((0..300).map(|f| speed_at(&o.history.now, f as f32)).collect())).unwrap();
        let long = r.timeline().duration();
        r.go(json!({"op": "take_to_keys", "id": 2}));
        r.studio.0.with(|o| {
            for (f, was) in was.iter().enumerate() {
                let now = speed_at(&o.history.now, f as f32);
                assert!((now / was - 1.0).abs() < 0.01, "photo {f} went {was}x and goes {now}x: {:?}", o.history.now.speed.points);
            }
            assert!(o.history.now.speed.points.len() < 20, "{:?}", o.history.now.speed.points.iter().map(|q| (q.f, q.speed)).collect::<Vec<_>>());
            Ok(())
        }).unwrap();
        assert!((r.timeline().duration() / long - 1.0).abs() < 0.005);
    }
}

#[test]
fn a_recording_shorter_than_a_photo_is_not_kept() {
    let r = Rig::new(0);
    r.pretend(20, |_, _| {});
    let at = |f: f32| Sample { f, yaw: f, pitch: 0.0, roll: 0.0, fov: 80.0, rate: 1.0 };
    r.studio.0.add_take((0..30).map(|i| at(5.0 + i as f32 * 0.02)).collect(), None);
    assert!(r.event("take")["message"].as_str().is_some_and(|m| m.contains("too short")));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["takes"], json!([]));
}

impl Rig {
    /// The last photo that has a point in the Timing lane.
    fn lane_ends(&self) -> f64 {
        self.go(json!({"op": "project"}))["edit"]["speed"]["points"].as_array().unwrap().last().map_or(0.0, |p| p["f"].as_f64().unwrap())
    }
}

#[test]
fn a_song_chosen_while_photos_are_read_covers_them_all_in_the_end() {
    let r = Rig::new(0);
    let mut all = Analysis::default();
    r.pretend(400, |p, a| {
        all = a.clone();
        // A part of them is there.
        a.stats.truncate(150);
        a.matches.truncate(150);
        p.music.beats = (0..80).map(|i| 0.2 + i as f32 * 0.5).collect();
    });
    r.go(json!({"op": "edit", "patch": {"music": {"follow": true}}}));
    assert!(r.lane_ends() < 150.0);
    r.go(json!({"op": "edit", "patch": {"look": {"exposure": 0.5}}}));
    r.studio.0.with(|o| {
        o.analysis = Arc::new(all);
        o.all_read();
        Ok(())
    }).unwrap();
    assert!(r.lane_ends() > 380.0, "{}", r.lane_ends());
    // The step before is from the time when some were missing.
    r.go(json!({"op": "undo"}));
    assert!(r.lane_ends() > 380.0, "{}", r.lane_ends());
    r.go(json!({"op": "undo"}));
    assert_eq!(r.go(json!({"op": "project"}))["edit"]["speed"]["enabled"], false);
}

#[test]
fn a_song_s_lane_is_made_again_when_all_photos_are_read() {
    let r = Rig::new(20);
    let song = r.clicks(12.0);
    r.open(false);
    r.go(json!({"op": "edit", "patch": {"pace": {"length": 8.0}}}));
    r.go(json!({"op": "tool", "name": "song", "path": song}));
    r.event("tool");
    r.go(json!({"op": "edit", "patch": {"music": {"follow": true}}}));
    let end = r.lane_ends();
    assert!(end > 15.0, "{end}");
    let id = r.go(json!({"op": "project"}))["set"]["id"].clone();
    r.go(json!({"op": "close"}));
    // As it was saved by a project that knew only the first photos.
    let mut p = r.saved(&id);
    p.speed.points.truncate(3);
    p.save(&r.library().join("projects").join(id.as_str().unwrap()).join("project.json")).unwrap();
    r.enter(json!({"op": "open", "project": id}));
    assert_eq!(r.lane_ends(), end);
}

#[test]
fn undo_leaves_a_song_its_beats() {
    let r = Rig::new(20);
    let song = r.clicks(120.0);
    r.open(false);
    r.forget();
    r.go(json!({"op": "tool", "name": "song", "path": song}));
    let music = || r.go(json!({"op": "project"}))["edit"]["music"].clone();
    while music()["path"].is_null() {
        std::thread::sleep(Duration::from_millis(1));
    }
    // A slider is moved while the beats are being found.
    r.go(json!({"op": "edit", "label": "look", "patch": {"look": {"exposure": 0.5}}}));
    r.event("tool");
    r.go(json!({"op": "undo"}));
    let m = music();
    assert!(!m["path"].is_null() && !m["wave"].as_array().unwrap().is_empty() && !m["beats"].as_array().unwrap().is_empty(), "{} beats", m["beats"].as_array().unwrap().len());
    // One more goes back to before the song.
    r.go(json!({"op": "undo"}));
    assert!(music()["path"].is_null());
}

#[test]
fn help_for_one_project_does_not_land_in_the_next() {
    let r = Rig::new(20);
    let song = r.clicks(3.0).to_string_lossy().into_owned();
    r.open(false);
    let began = r.studio.0.began().unwrap();
    assert!(r.studio.0.help("level", None, &began).unwrap(), "while it is open it helps");
    r.go(json!({"op": "close"}));
    let help = |name: &str| r.studio.0.help(name, Some(song.clone()), &began);
    assert!(!help("level").unwrap(), "nothing is open");
    r.pretend(20, |_, _| {});
    r.forget();
    assert!(!help("level").unwrap() && !help("song").unwrap());
    let m = r.go(json!({"op": "project"}));
    assert_eq!((&m["undo"], &m["edit"]["view"]["level_pitch"], &m["edit"]["music"]["path"]), (&json!(false), &json!(0.0), &json!(null)));
    assert!(!r.events.lock().unwrap().iter().any(|v| v["event"] == "edited"));
}

#[test]
fn a_colour_slider_does_not_work_out_the_light_again() {
    let r = Rig::new(0);
    r.pretend(300, |p, _| p.takes = vec![sway(1, 0.0, 200.0, 900)]);
    let was = r.timeline();
    r.go(json!({"op": "edit", "label": "look", "patch": {"look": {"exposure": 0.3}}}));
    assert!(Arc::ptr_eq(&was.light, &r.timeline().light));
    r.go(json!({"op": "edit", "patch": {"decisions": {"30": false}}}));
    assert!(!Arc::ptr_eq(&was.light, &r.timeline().light));
}

#[test]
fn a_keyframe_set_again_goes_on_as_it_did() {
    let r = Rig::new(0);
    r.pretend(20, |p, _| p.keys = vec![Key { f: 5.0, turns: 1, ease: Some(crate::project::Ease::Linear), ..Default::default() }, Key { f: 15.0, ..Default::default() }]);
    r.go(json!({"op": "seek_photo", "f": 5.0}));
    r.go(json!({"op": "look", "cam": {"yaw": 40.0, "pitch": 20.0, "roll": 0.0, "fov": 40.0, "warmth": 0.0}}));
    let until = Instant::now() + Duration::from_secs(20);
    while !(r.studio.viewer().status().looking && (r.studio.viewer().status().photo - 5.0).abs() < 0.01) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    r.go(json!({"op": "key_here"}));
    let k = r.go(json!({"op": "project"}))["edit"]["keys"][0].clone();
    assert!((k["yaw"].as_f64().unwrap() - 40.0).abs() < 0.1 && k["turns"] == 1 && k["ease"] == "linear", "{k}");
}

#[test]
fn choosing_what_is_chosen_keeps_what_can_be_done_again() {
    let r = Rig::new(0);
    r.pretend(20, |_, _| {});
    r.go(json!({"op": "edit", "patch": {"blend": "hold"}}));
    r.go(json!({"op": "undo"}));
    r.go(json!({"op": "edit", "patch": {"blend": "crossfade"}}));
    let m = r.go(json!({"op": "project"}));
    assert_eq!((m["undo"].clone(), m["redo"].clone()), (json!(false), json!(true)));
}

#[test]
fn the_project_says_how_long_the_video_can_be() {
    let r = Rig::new(0);
    r.pretend(6000, |_, _| {});
    let m = r.go(json!({"op": "project"}));
    assert_eq!((m["shortest"].as_f64(), m["longest"].as_f64()), (Some(5.0), Some(3600.0)));
    r.pretend(240, |_, _| {});
    let m = r.go(json!({"op": "project"}));
    assert_eq!((m["shortest"].as_f64(), m["longest"].as_f64()), (Some(1.0), Some(480.0)));
    // What it says is what comes out.
    for l in [0.3, 480.0, 600.0] {
        r.go(json!({"op": "edit", "patch": {"pace": {"length": l}}}));
        let m = r.go(json!({"op": "project"}));
        assert!((m["duration"].as_f64().unwrap() - (l as f64).clamp(1.0, 480.0)).abs() < 0.01, "{l}: {}", m["duration"]);
    }
}

#[test]
fn smoothing_that_the_video_is_too_fast_for_is_told() {
    let r = ai_rig(20, crate::ai::tests::mixer());
    let set = |v: Value| {
        r.go(json!({"op": "edit", "patch": v}));
        let m = r.go(json!({"op": "project"}));
        (m["smooth_shown"].clone(), m["ai_wanted"].clone())
    };
    assert_eq!(set(json!({"smooth": [{"from": 2, "to": 6, "per": 3}]})), (json!([0]), json!(0)));
    assert_eq!(set(json!({"pace": {"rate": 5.0}})).0, json!([12]));
    r.wait("ai idle", |v| v["event"] == "ai" && v["state"] == "idle" && v["done"] == 12);
    assert_eq!(made_files(&r), 12);
}

#[test]
fn the_light_graph_shows_what_the_photos_get() {
    let r = Rig::new(0);
    r.pretend(60, |p, a| {
        for (i, s) in a.stats.iter_mut().enumerate() {
            let v = if i == 30 { 35.0 } else { 50.0 + (i as f32 * 0.2).sin() * 4.0 };
            (s.cells, s.luma) = (vec![[v; 3]; 512], v);
        }
        p.light.preset = analyze::LightPreset::Site;
    });
    let f = r.go(json!({"op": "frames"}));
    assert_eq!(f["verdicts"][30]["state"], "review");
    for i in 0..60 {
        let n = |k: &str| f[k][i].as_f64().unwrap();
        assert!((n("light_flicker") * n("light_trend") - n("gain")).abs() < 0.005, "photo {i}: {} x {} is not {}", n("light_flicker"), n("light_trend"), n("gain"));
    }
}

/// Not a test: prints what the app waits for after one step of a slider, with a long night.
#[test]
#[ignore]
fn what_an_edit_costs() {
    let r = Rig::new(0);
    let cost = |f: &dyn Fn(usize)| {
        let mut t: Vec<f64> = (0..15).map(|k| { let t = Instant::now(); f(k); t.elapsed().as_secs_f64() * 1e3 }).collect();
        t.sort_by(f64::total_cmp);
        format!("{:7.1} ms (best {:.1})", t[7], t[0])
    };
    for n in [1232, 5000] {
        for light in [json!({"preset": "starlight"}), json!({"preset": "sunset"}), json!({"preset": "custom", "custom": {"from": -90.0, "to": 90.0, "window": 30, "trend": "follow", "follow": 200.0}})] {
            r.pretend(n, |p, _| {
                p.takes = (0..3).map(|i| sway(i, i as f32 * n as f32 / 3.0, (i + 1) as f32 * n as f32 / 3.0 - 9.0, 3600)).collect();
                p.takes[2].join = crate::project::Join::Mix;
            });
            r.go(json!({"op": "edit", "patch": {"light": light}}));
            println!("{n} photos, {}, 3 moves of a minute", light["preset"]);
            println!("  exposure slider, one step   {}", cost(&|k| { r.go(json!({"op": "edit", "label": "look", "patch": {"look": {"exposure": k as f32 * 0.01}}})); }));
            println!("  a photo left out            {}", cost(&|k| { r.go(json!({"op": "edit", "patch": {"decisions": {(k * 50).to_string(): false}}})); }));
            println!("  strength of the light       {}", cost(&|k| { r.go(json!({"op": "edit", "label": "light", "patch": {"light": {"strength": 1.0 - k as f32 * 0.01}}})); }));
            println!("  then asking for the project {}", cost(&|_| { r.go(json!({"op": "project"})); }));
            println!("  for the curves              {}", cost(&|_| { r.go(json!({"op": "curves", "n": 600})); }));
            println!("  for the photos' numbers     {}", cost(&|_| { r.go(json!({"op": "frames"})); }));
        }
        let modes = ["afternoon", "starlight", "site", "road_trip"];
        println!("  another light mode          {}", cost(&|k| { r.go(json!({"op": "edit", "patch": {"light": {"preset": modes[k % 4]}}})); }));
        r.studio.0.with(|o| Ok(o.history.now.music.beats = (0..600).map(|i| 0.2 + i as f32 * 0.5).collect())).unwrap();
        for pace in [json!({"rate": 30.0}), json!({"length": 60.0})] {
            r.go(json!({"op": "edit", "patch": {"pace": pace, "music": {"follow": true}}}));
            println!("  the speed from a song, {pace} {}", cost(&|k| { r.go(json!({"op": "edit", "label": "music", "patch": {"music": {"beat": {"slow": 0.3 + k as f32 * 0.01}}}})); }));
        }
        println!("  a move made keyframes       {}", cost(&|k| { r.go(json!({"op": "take_to_keys", "id": k % 2})); r.go(json!({"op": "undo"})); }));
    }
}
