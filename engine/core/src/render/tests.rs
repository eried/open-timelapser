use super::*;
use crate::project::{Blend, Effects, Pace};
use crate::rot::{dir_of, mul, transpose, view, Pose, IDENT};
use crate::synth::{color, frame, Scene};
use std::sync::OnceLock;

fn gpu() -> Arc<Gpu> {
    static G: OnceLock<Arc<Gpu>> = OnceLock::new();
    G.get_or_init(|| Gpu::new().expect("GPU")).clone()
}
fn rgba(p: &Rgb) -> Vec<u8> {
    p.px.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect()
}
fn flat(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
    (0..w * h).flat_map(|_| [c[0], c[1], c[2], 255]).collect()
}
fn base(frame: usize, weight: f32, kind: Kind) -> shot::ShotLayer {
    shot::ShotLayer { frame, weight, gain: [1.0; 3], turn: IDENT, warp: None, kind }
}
fn plain(layers: Vec<shot::ShotLayer>) -> Shot {
    Shot {
        layers,
        view: IDENT,
        level: IDENT,
        projection: Projection::Full,
        fov: 80.0,
        look: Default::default(),
        cover: 0.0,
        cover_shape: [1.0, 0.0, 0.0, 0.0, 0.0],
        cleanup: 0.0,
        passing: 0.0,
        trail: None,
        compare: Compare::Off,
        at: 0.0,
        patch: Default::default(),
        outline: vec![],
        span: Default::default(),
        slide: [0.0; 2],
        horizon: 0.0,
    }
}
fn draw(r: &mut Renderer, s: &Shot, w: u32, h: u32) -> Rgb {
    let t = r.target(w, h);
    r.draw(s, &t);
    r.read_rgb(&t).unwrap()
}
fn at(p: &Rgb, x: usize, y: usize) -> [u8; 3] {
    let i = (y * p.w + x) * 3;
    [p.px[i], p.px[i + 1], p.px[i + 2]]
}
fn near(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (a[i] as i32 - b[i] as i32).abs() <= tol)
}
/// The share of pixels that differ by more than `tol`.
fn off(a: &Rgb, b: &Rgb, tol: i32) -> f32 {
    let n = a.px.chunks_exact(3).zip(b.px.chunks_exact(3)).filter(|(a, b)| (0..3).any(|i| (a[i] as i32 - b[i] as i32).abs() > tol)).count();
    n as f32 / (a.w * a.h) as f32
}

#[test]
fn equirect_identity() {
    let p = frame(&Scene { noise: 0.0, ..Default::default() }, 1024, 512);
    let mut r = Renderer::new(gpu(), (1024, 512), 2);
    r.photos.put(&gpu(), 0, &rgba(&p), &[]);
    let o = draw(&mut r, &plain(vec![base(0, 1.0, Kind::Base)]), 1024, 512);
    assert!(off(&o, &p, 2) < 0.0001, "{}", off(&o, &p, 2));
}

#[test]
fn views_match_cpu_reference() {
    let s = Scene::default();
    let mut r = Renderer::new(gpu(), (2048, 1024), 2);
    r.photos.put(&gpu(), 0, &rgba(&frame(&s, 2048, 1024)), &[]);
    for (proj, fov) in [(Projection::Flat, 80.0), (Projection::Wide, 160.0), (Projection::Planet, 250.0)] {
        for (yaw, pitch, roll) in [(0.0, 0.0, 0.0), (90.0, -30.0, 0.0), (179.0, 10.0, 20.0), (-120.0, -80.0, 0.0), (30.0, 60.0, -45.0)] {
            let mut q = plain(vec![base(0, 1.0, Kind::Base)]);
            (q.projection, q.fov, q.view) = (proj, fov, view(yaw, pitch, roll));
            let (w, h) = (216usize, 384usize);
            let o = draw(&mut r, &q, w as u32, h as u32);
            let e = extents(proj, fov, w as f32 / h as f32);
            let mut bad = 0;
            for y in (2..h).step_by(7) {
                for x in (2..w).step_by(7) {
                    let (a, b) = (((x as f32 + 0.5) / w as f32 * 2.0 - 1.0) * e[0], (1.0 - (y as f32 + 0.5) / h as f32 * 2.0) * e[1]);
                    let v = if proj == Projection::Flat { [a, b, 1.0] } else { [2.0 * a, 2.0 * b, 1.0 - a * a - b * b] };
                    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    let c = color(&s, apply(&q.view, v.map(|k| k / n))).map(|v| v.clamp(0.0, 255.0) as u8);
                    bad += !near(at(&o, x, y), c, 14) as usize;
                }
            }
            assert!(bad < 60, "{proj:?} {yaw} {pitch} {roll}: {bad} of 1705 points differ");
        }
    }
}

#[test]
fn pose_correction_cancels_rotation() {
    let pose = Pose::new(1.0, -7.0, 2.0);
    let mut r = Renderer::new(gpu(), (2048, 1024), 2);
    r.photos.put(&gpu(), 0, &rgba(&frame(&Scene { pose, ..Default::default() }, 2048, 1024)), &[]);
    let mut l = base(0, 1.0, Kind::Base);
    let want = frame(&Scene::default(), 1024, 512);
    let wrong = off(&draw(&mut r, &plain(vec![l.clone()]), 1024, 512), &want, 12);
    l.turn = pose.mat();
    let right = off(&draw(&mut r, &plain(vec![l]), 1024, 512), &want, 12);
    assert!(right < 0.01 && wrong > 0.2, "corrected {right}, uncorrected {wrong}");
}

#[test]
fn crossfade_midpoint_is_linear_mean() {
    let mut r = Renderer::new(gpu(), (256, 128), 2);
    r.photos.put(&gpu(), 0, &flat(256, 128, [0; 3]), &[]);
    r.photos.put(&gpu(), 1, &flat(256, 128, [200; 3]), &[]);
    let o = draw(&mut r, &plain(vec![base(0, 0.5, Kind::Base), base(1, 0.5, Kind::Base)]), 64, 64);
    // Half the light of 200 is stored as about 146, not 100.
    let lin = ((200.0f32 / 255.0 + 0.055) / 1.055).powf(2.4) * 0.5;
    let want = ((1.055 * lin.powf(1.0 / 2.4) - 0.055) * 255.0) as u8;
    assert!(near(at(&o, 30, 30), [want; 3], 2), "{:?} wanted {want}", at(&o, 30, 30));
}

#[test]
fn gains_hit_the_stored_ratio() {
    let mut r = Renderer::new(gpu(), (256, 128), 1);
    r.photos.put(&gpu(), 0, &flat(256, 128, [100; 3]), &[]);
    let mut l = base(0, 1.0, Kind::Base);
    l.gain = [1.2f32.powf(2.2); 3];
    let o = draw(&mut r, &plain(vec![l]), 32, 32);
    assert!(near(at(&o, 9, 9), [120; 3], 4), "{:?}", at(&o, 9, 9));
}

#[test]
fn passing_object_disappears_and_ground_stays() {
    let clean = frame(&Scene::default(), 1024, 512);
    let mut r = Renderer::new(gpu(), (1024, 512), 8);
    for i in 0..7 {
        let lamps = if i == 3 { vec![(20.0, -25.0, 6.0)] } else { vec![] };
        r.photos.put(&gpu(), i, &rgba(&frame(&Scene { lamps, ..Default::default() }, 1024, 512)), &[]);
    }
    let mut s = plain((0..7).map(|i| base(i, 1.0, Kind::Passing)).chain([base(3, 1.0, Kind::Base)]).collect());
    let before = off(&draw(&mut r, &s, 1024, 512), &clean, 6);
    s.passing = 0.017;
    let after = off(&draw(&mut r, &s, 1024, 512), &clean, 6);
    assert!(before > 0.001 && after < before * 0.05, "before {before}, after {after}");
}

#[test]
fn a_longer_reach_removes_things_that_stay_longer() {
    let clean = frame(&Scene::default(), 1024, 512);
    let mut r = Renderer::new(gpu(), (1024, 512), 16);
    // A car parked for five photos, in the middle of fifteen.
    for i in 0..15 {
        let lamps = if (5..10).contains(&i) { vec![(20.0, -25.0, 6.0)] } else { vec![] };
        r.photos.put(&gpu(), i, &rgba(&frame(&Scene { lamps, ..Default::default() }, 1024, 512)), &[]);
    }
    let around = |k: usize| plain((7 - k..=7 + k).map(|i| base(i, 1.0, Kind::Passing)).chain([base(7, 1.0, Kind::Base)]).collect());
    let mut short = around(3);
    short.passing = 0.017;
    let mut long = around(7);
    long.passing = 0.017;
    let kept = off(&draw(&mut r, &short, 1024, 512), &clean, 6);
    let gone = off(&draw(&mut r, &long, 1024, 512), &clean, 6);
    assert!(kept > 0.001 && gone < kept * 0.05, "kept {kept}, gone {gone}");
}

#[test]
fn cleanup_lowers_noise_and_keeps_moving_things() {
    let clean = frame(&Scene::default(), 1024, 512);
    let mut r = Renderer::new(gpu(), (1024, 512), 8);
    for i in 0..7u32 {
        let lamps = if i == 3 { vec![(20.0, 30.0, 4.0)] } else { vec![] };
        r.photos.put(&gpu(), i as u64, &rgba(&frame(&Scene { lamps, noise: 8.0, seed: i + 1, ..Default::default() }, 1024, 512)), &[]);
    }
    let mut s = plain((0..7).filter(|i| *i != 3).map(|i| base(i, 1.0, Kind::Clean)).chain([base(3, 1.0, Kind::Base)]).collect());
    let err = |o: &Rgb| {
        // Away from the lamp.
        let mut e = 0.0f64;
        for y in 150..400 {
            for x in 0..300 {
                e += (at(o, x, y)[1] as f64 - at(&clean, x, y)[1] as f64).powi(2);
            }
        }
        (e / 75000.0).sqrt()
    };
    let raw = draw(&mut r, &s, 1024, 512);
    s.cleanup = 0.25;
    let done = draw(&mut r, &s, 1024, 512);
    assert!(err(&done) < err(&raw) * 0.6, "noise {} then {}", err(&raw), err(&done));
    let (x, y) = photo_pixel(&IDENT, apply(&view(20.0, 30.0, 0.0), [0.0, 0.0, 1.0]), 1024, 512);
    let (a, b) = (at(&raw, x as usize, y as usize), at(&done, x as usize, y as usize));
    assert!(near(a, b, 25), "lamp {a:?} then {b:?}");
}

fn star_set(n: usize) -> (crate::project::Project, crate::ingest::Analysis) {
    let files = (0..n).map(|i| crate::catalog::FileInfo { path: format!("{i}.jpg").into(), size: 1, time_ms: i as i64 * 1000, width: 2560, height: 1280 }).collect();
    let set = crate::catalog::SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files, interval_s: 1.0, is_360: true, fov: 0.0 };
    let s = crate::analyze::FrameStats { ok: true, luma: 50.0, sky: 50.0, ground: 50.0, cells: vec![[50.0; 3]; 512], ..Default::default() };
    let mut a: crate::ingest::Analysis = serde_json::from_str(r#"{"version":1,"stats":[],"matches":[],"gap":"blend"}"#).unwrap();
    a.stats = vec![s; n];
    a.matches = vec![Some(crate::align::Match { pose: Pose::default(), conf: 0.9 }); n];
    (crate::project::Project::new(set), a)
}

#[test]
fn star_trails_keep_every_star_and_the_window_moves() {
    let (w, h) = (2560u32, 1280u32);
    let star = |i: usize| (300 + i * 30, 300);
    let photo = move |i: usize| {
        let mut p = flat(w, h, [10; 3]);
        let (x, y) = star(i);
        for dy in 0..6 {
            for dx in 0..6 {
                let k = ((y + dy) * w as usize + x + dx) * 4;
                p[k..k + 3].fill(250);
            }
        }
        Image { w, h, px: p }
    };
    let get = move |ids: &[usize]| ids.iter().map(|&i| (i, photo(i))).collect::<Vec<_>>();
    let (mut p, a) = star_set(48);
    p.view.projection = Projection::Full;
    p.blend = Blend::Hold;
    p.pace = Pace::Rate(1.0);
    p.fx = Effects { star_trails: 40, ..Default::default() };
    let tl = Timeline::build(&p, &a).unwrap();
    let g = gpu();
    let mut r = Renderer::new(g.clone(), (w, h), 4);
    let mut small = Pool::new(&g, (w, h), 20, wgpu::TextureFormat::Rgba8UnormSrgb, true);
    for t in [44.5, 45.5] {
        let s = shot(&p, &tl, &a, t, None, Compare::Off);
        r.photos.load(&g, &s.frames(), &get);
        r.draw_trail(s.trail.as_ref().unwrap(), &mut small, &get);
        let o = draw(&mut r, &s, w, h);
        let last = t as usize;
        for i in 0..48 {
            let (x, y) = star(i);
            // Comets fade to a few percent at the end of the tail.
            let lit = at(&o, x + 3, y + 3)[0] > 30;
            assert_eq!(lit, i <= last && i + 40 > last, "star {i} at {t}");
        }
    }
}
use crate::timeline::Timeline;

#[test]
fn tripod_is_covered_by_ground() {
    let mut r = Renderer::new(gpu(), (1024, 512), 1);
    let mut px = flat(1024, 512, [90, 80, 70]);
    px[1024 * 4 * 480..].fill(255);
    r.photos.put(&gpu(), 0, &px, &[]);
    let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
    s.cover = 14.0;
    let o = draw(&mut r, &s, 1024, 512);
    assert!(near(at(&o, 500, 508), [90, 80, 70], 3), "{:?}", at(&o, 500, 508));
}

#[test]
fn every_mount_fill_hides_it() {
    let mut r = Renderer::new(gpu(), (1024, 512), 1);
    let mut px = flat(1024, 512, [90, 80, 70]);
    px[1024 * 4 * 480..].fill(255);
    r.photos.put(&gpu(), 0, &px, &[]);
    for (fill, want) in [(0.0, [90, 80, 70]), (1.0, [90, 80, 70]), (4.0, [90, 80, 70])] {
        let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
        s.cover = 14.0;
        s.cover_shape = [2.2, 30.0, fill, 0.0, 0.0];
        let o = draw(&mut r, &s, 1024, 512);
        assert!(near(at(&o, 500, 508), want, 12), "fill {fill}: {:?}", at(&o, 500, 508));
    }
    for fill in [2.0, 3.0] {
        let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
        s.cover = 14.0;
        s.cover_shape = [1.0, 0.0, fill, 0.0, 0.0];
        let o = draw(&mut r, &s, 1024, 512);
        assert!(at(&o, 500, 510).iter().take(3).all(|c| *c < 30), "fill {fill}: {:?}", at(&o, 500, 510));
    }
    // Moved 25 degrees off straight down, the cover leaves straight down alone.
    for shift in [[25.0, 0.0], [0.0, 25.0]] {
        let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
        s.cover = 14.0;
        s.cover_shape = [1.0, 0.0, 2.0, shift[0], shift[1]];
        let o = draw(&mut r, &s, 1024, 512);
        assert!(at(&o, 500, 511)[0] > 200, "{shift:?}: {:?}", at(&o, 500, 511));
        let dark = (0..1024).step_by(4).flat_map(|x| (440..512).step_by(4).map(move |y| (x, y))).filter(|&(x, y)| at(&o, x, y)[0] < 30).count();
        assert!(dark > 50, "{shift:?}: the cover went somewhere, {dark}");
    }
}

#[test]
fn motion_moves_the_sample_point() {
    let mut r = Renderer::new(gpu(), (1024, 512), 2);
    let mut px = flat(1024, 512, [0; 3]);
    for y in 250..262 {
        px[(y * 1024 + 500) * 4..][..48].fill(255);
    }
    r.photos.put(&gpu(), 0, &px, &[]);
    let (fw, fh) = (crate::flow::FLOW_W, crate::flow::FLOW_H);
    // 25 pixels of the flow grid are 40 pixels here.
    r.put_flow((0, 1), &crate::flow::Flow { w: fw, h: fh, v: vec![[25.0, 0.0]; fw * fh] });
    let mut l = base(0, 1.0, Kind::Base);
    l.warp = Some(crate::timeline::Warp { a: 0, b: 1, k: -0.5 });
    let o = draw(&mut r, &plain(vec![l]), 1024, 512);
    assert!(at(&o, 526, 256)[0] > 240 && at(&o, 504, 256)[0] < 10);
}

#[test]
fn missing_photo_is_skipped_and_reported() {
    let mut r = Renderer::new(gpu(), (256, 128), 2);
    r.photos.put(&gpu(), 0, &flat(256, 128, [100; 3]), &[]);
    let t = r.target(64, 64);
    assert!(!r.draw(&plain(vec![base(0, 0.3, Kind::Base), base(1, 0.7, Kind::Base)]), &t));
    assert!(near(at(&r.read_rgb(&t).unwrap(), 5, 5), [100; 3], 1), "the photo that is there keeps its brightness");
    assert!(!r.draw(&plain(vec![base(1, 1.0, Kind::Base)]), &t));
}

#[test]
fn compare_split_and_difference() {
    let mut r = Renderer::new(gpu(), (256, 128), 2);
    r.photos.put(&gpu(), 0, &flat(256, 128, [100; 3]), &[]);
    r.photos.put(&gpu(), 1, &flat(256, 128, [110, 100, 100]), &[]);
    let mut s = plain(vec![base(0, 1.0, Kind::Base), base(1, 1.0, Kind::Other)]);
    s.compare = Compare::Split { with: 1, at: 0.5, down: false };
    let o = draw(&mut r, &s, 200, 100);
    assert!(near(at(&o, 20, 50), [100; 3], 1) && near(at(&o, 180, 50), [110, 100, 100], 1));
    s.compare = Compare::Difference { with: 1, boost: 10.0 };
    assert!(near(at(&draw(&mut r, &s, 200, 100), 50, 50), [100, 0, 0], 4));
}

#[test]
fn store_reuses_the_oldest_place() {
    let g = gpu();
    let mut p = Pool::new(&g, (64, 64), 2, wgpu::TextureFormat::Rgba8UnormSrgb, false);
    let px = flat(64, 64, [1; 3]);
    p.put(&g, 1, &px, &[]);
    p.put(&g, 2, &px, &[]);
    p.touch([1]);
    p.put(&g, 3, &px, &[]);
    assert!(p.has(1) && !p.has(2) && p.has(3));
}

#[test]
fn half_numbers() {
    assert_eq!((half(1.0), half(-2.0), half(0.5), half(0.0), half(65504.0)), (0x3C00, 0xC000, 0x3800, 0, 0x7BFF));
}

#[test]
fn level_tilts_the_world() {
    let m = mul(&Pose::new(0.0, 0.0, 10.0).mat(), &transpose(&Pose::new(0.0, 0.0, 10.0).mat()));
    assert!((m[0][0] - 1.0).abs() < 1e-5);
    let d = dir_of(0.0, 0.0, 4, 2);
    assert!((apply(&IDENT, d)[1] - d[1]).abs() < 1e-6);
}

/// Draws photo `i` of a moving-lights set: each light is (x of photo 0, step per photo, y, half size, value).
fn lights(w: u32, h: u32, i: usize, ls: &[(usize, usize, usize, usize, u8)]) -> Image {
    let mut p = flat(w, h, [10; 3]);
    for &(x0, step, y, r, v) in ls {
        let x = x0 + i * step;
        for yy in y - r..y + r {
            for xx in x - r..x + r {
                let k = (yy * w as usize + xx) * 4;
                p[k..k + 3].fill(v);
            }
        }
    }
    Image { w, h, px: p }
}

/// The picture at photo `t` with these effects, from photos drawn by `photo`.
fn trail_at(n: usize, fx: Effects, t: f64, photo: impl Fn(usize) -> Image + Sync + Send + Clone + 'static) -> Rgb {
    trail_sized(TRAIL_SIZE, n, fx, t, photo)
}

/// The same with the trail picture made at another size, as on a phone.
fn trail_sized(size: (u32, u32), n: usize, fx: Effects, t: f64, photo: impl Fn(usize) -> Image + Sync + Send + Clone + 'static) -> Rgb {
    let (w, h) = (2560u32, 1280u32);
    let get = move |ids: &[usize]| ids.iter().map(|&i| (i, photo(i))).collect::<Vec<_>>();
    let (mut p, a) = star_set(n);
    p.view.projection = Projection::Full;
    p.blend = Blend::Hold;
    p.pace = Pace::Rate(1.0);
    p.fx = fx;
    let tl = Timeline::build(&p, &a).unwrap();
    let g = gpu();
    let mut r = Renderer::new(g.clone(), (w, h), 4);
    r.trail_size = size;
    let mut small = Pool::new(&g, (w, h), 20, wgpu::TextureFormat::Rgba8UnormSrgb, true);
    let s = shot(&p, &tl, &a, t, None, Compare::Off);
    r.photos.load(&g, &s.frames(), &get);
    r.draw_trail(s.trail.as_ref().unwrap(), &mut small, &get);
    draw(&mut r, &s, w, h)
}

#[test]
fn comet_trails_fade_behind_each_star() {
    let star = |i: usize| (300 + i * 30, 300);
    let o = trail_at(48, Effects { star_trails: 40, ..Default::default() }, 44.5, |i| lights(2560, 1280, i, &[(300, 30, 300, 3, 250)]));
    let v = |i: usize| at(&o, star(i).0, star(i).1)[0] as i32;
    let bg = at(&o, 200, 200)[0] as i32;
    // Newer is brighter, all the way down the tail, through cached blocks and loose photos alike.
    assert!(v(44) > 230, "{}", v(44));
    for (a, b) in [(44, 40), (40, 32), (32, 31), (31, 20), (20, 10)] {
        assert!(v(a) >= v(b), "{a}: {} < {b}: {}", v(a), v(b));
    }
    assert!(v(40) > v(20) + 60 && v(20) > v(10) + 15, "{} {} {}", v(40), v(20), v(10));
    // Smooth where a cached block meets loose photos.
    assert!((v(32) - v(31)).abs() < 15, "{} {}", v(32), v(31));
    // The end of the tail is nearly gone, and before it nothing.
    assert!(v(5) < bg + 60, "{} {bg}", v(5));
    assert!(v(3) <= bg + 3, "{} {bg}", v(3));
}

#[test]
fn growing_trails_build_then_hold() {
    let star = |i: usize| (300 + i * 30, 300);
    let fx = Effects { star_trails: 20, trail_growing: true, ..Default::default() };
    let photo = |i: usize| lights(2560, 1280, i, &[(300, 30, 300, 3, 250)]);
    let o = trail_at(48, fx.clone(), 10.5, photo);
    assert!((0..=10).all(|i| at(&o, star(i).0, star(i).1)[0] > 230));
    let o = trail_at(48, fx, 30.5, photo);
    for i in 0..30 {
        assert_eq!(at(&o, star(i).0, star(i).1)[0] > 230, i < 20, "star {i}");
    }
}

#[test]
fn small_points_trail_but_glows_do_not() {
    // A star and a big glow, both moving.
    let ls = [(300, 30, 300, 3, 250), (300, 40, 500, 60, 200)];
    let photo = move |i: usize| lights(2560, 1280, i, &ls);
    let (star, glow) = (|i: usize| (300 + i * 30, 300), |i: usize| (300 + i * 40, 500));
    let small = Effects { star_trails: 30, trail_size: 0.2, ..Default::default() };
    let o = trail_at(30, small, 25.5, photo);
    assert!(at(&o, star(20).0, star(20).1)[0] > 150, "star {:?}", at(&o, star(20).0, star(20).1));
    assert!(at(&o, glow(18).0, glow(18).1)[0] < 40, "glow {:?}", at(&o, glow(18).0, glow(18).1));
    let any = Effects { star_trails: 30, ..Default::default() };
    let o = trail_at(30, any, 25.5, photo);
    assert!(at(&o, glow(18).0, glow(18).1)[0] > 100, "glow {:?}", at(&o, glow(18).0, glow(18).1));
}

#[test]
fn brightness_range_and_sky_choose_what_trails() {
    // A bright star, a dim star, and a bright light below the horizon.
    let ls = [(300, 30, 300, 3, 250), (300, 30, 400, 3, 90), (300, 30, 900, 3, 250)];
    let photo = move |i: usize| lights(2560, 1280, i, &ls);
    let x = 300 + 14 * 30;
    let lit = |o: &Rgb, y: usize| at(o, x, y)[0] > 60;
    let o = trail_at(20, Effects { star_trails: 15, trail_bright: [0.6, 1.0], ..Default::default() }, 15.5, photo);
    assert!(lit(&o, 300) && !lit(&o, 400) && !lit(&o, 900));
    let o = trail_at(20, Effects { star_trails: 15, trail_sky: false, ..Default::default() }, 15.5, photo);
    assert!(lit(&o, 300) && lit(&o, 400) && lit(&o, 900));
    // Brighter trails, and trails that fade in at the start.
    let v = |fx: Effects| at(&trail_at(20, fx, 15.5, photo), x, 400)[0];
    let plain = v(Effects { star_trails: 15, ..Default::default() });
    assert!(v(Effects { star_trails: 15, trail_boost: 2.0, ..Default::default() }) > plain + 20, "{plain}");
    assert!(v(Effects { star_trails: 15, trail_ease: 40, ..Default::default() }) + 20 < plain, "{plain}");
}

#[test]
fn old_projects_keep_their_star_trails() {
    let fx: Effects = serde_json::from_str(r#"{"star_trails": 40}"#).unwrap();
    assert_eq!((fx.star_trails, fx.trail_growing, fx.trail_bright, fx.trail_size, fx.trail_sky, fx.trail_boost, fx.trail_ease), (40, false, [0.0, 1.0], 1.0, true, 1.0, 0));
}

#[test]
fn soft_and_ground_fills_have_no_point_in_the_middle() {
    // Red ground on one side, blue on the other, the mount white below 14 degrees.
    let mut r = Renderer::new(gpu(), (1024, 512), 1);
    let mut px = flat(1024, 512, [90, 80, 70]);
    for y in 380..512 {
        for x in 0..1024 {
            let c: [u8; 3] = if y >= 472 { [255; 3] } else if x < 512 { [200, 30, 30] } else { [30, 30, 200] };
            px[(y * 1024 + x) * 4..][..3].copy_from_slice(&c);
        }
    }
    r.photos.put(&gpu(), 0, &px, &[]);
    for fill in [0.0, 1.0] {
        let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
        s.cover = 14.0;
        s.cover_shape = [1.0, 0.0, fill, 0.0, 0.0];
        let o = draw(&mut r, &s, 1024, 512);
        // Just around straight down, both sides are the same mix of red and blue.
        let (a, b) = (at(&o, 256, 511), at(&o, 768, 511));
        let d = (0..3).map(|k| (a[k] as i32 - b[k] as i32).abs()).max().unwrap();
        assert!(d < 40, "fill {fill}: {a:?} {b:?}");
        assert!(a[0] > 60 && a[2] > 60, "fill {fill}: a mix, not one side: {a:?}");
        // Near the edge it is the ground just outside, and the mount is gone.
        let e = at(&o, 256, 474);
        assert!(e[0] > e[2] + 60 && e[1] < 120, "fill {fill}: {e:?}");
    }
}

/// A PNG file, uncompressed, for tests.
fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let chunk = |out: &mut Vec<u8>, kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut c = kind.to_vec();
        c.extend(data);
        out.extend(&c);
        out.extend(crc32fast::hash(&c).to_be_bytes());
    };
    let mut raw = vec![];
    for row in rgba.chunks(w as usize * 4) {
        raw.push(0);
        raw.extend(row);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for x in &raw {
        a = (a + *x as u32) % 65521;
        b = (b + a) % 65521;
    }
    let mut z = vec![0x78, 0x01];
    for (k, part) in raw.chunks(65535).enumerate() {
        z.push((k == raw.len().div_ceil(65535) - 1) as u8);
        z.extend((part.len() as u16).to_le_bytes());
        z.extend((!(part.len() as u16)).to_le_bytes());
        z.extend(part);
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut head = w.to_be_bytes().to_vec();
    head.extend(h.to_be_bytes());
    head.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &head);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[test]
fn own_patch_shows_a_colour_or_a_picture() {
    let mut r = Renderer::new(gpu(), (1024, 512), 1);
    let mut px = flat(1024, 512, [90, 80, 70]);
    px[1024 * 4 * 480..].fill(255);
    r.photos.put(&gpu(), 0, &px, &[]);
    let d = tempfile::tempdir().unwrap();
    // Green in the middle, see-through around it, so the colour shows there.
    let (w, h) = (64u32, 64u32);
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| if (i % w).abs_diff(32) < 16 && (i / w).abs_diff(32) < 16 { [20, 220, 20, 255] } else { [0, 0, 0, 0] }).collect();
    let pic = d.path().join("logo.png");
    std::fs::write(&pic, png(w, h, &rgba)).unwrap();
    for (picture, want) in [(None, [200, 25, 25]), (Some(pic.clone()), [20, 220, 20])] {
        let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
        s.cover = 14.0;
        s.cover_shape = [1.0, 0.0, 5.0, 0.0, 0.0];
        s.patch = shot::Patch { picture, colour: [0.58, 0.01, 0.01] };
        let o = draw(&mut r, &s, 1024, 512);
        assert!(near(at(&o, 500, 511), want, 30), "{:?}", at(&o, 500, 511));
        // Around the picture, the colour; at the edge, the ground again.
        assert!(near(at(&o, 500, 482), [200, 25, 25], 40), "{:?}", at(&o, 500, 482));
        assert!(near(at(&o, 500, 471), [90, 80, 70], 25), "{:?}", at(&o, 500, 471));
    }
}

#[test]
fn a_spot_on_the_picture_turns_into_a_direction_and_back() {
    let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
    // Seen whole: the bottom edge is straight down, three quarters across is 90 degrees round.
    s.projection = Projection::Full;
    let d = s.point_at(0.5, 0.999, 2.0).unwrap();
    assert!(d[1] < 1.0, "{d:?}");
    let d = s.point_at(0.75, 0.75, 2.0).unwrap();
    assert!((d[0] - 90.0).abs() < 0.5 && (d[1] - 45.0).abs() < 0.5, "{d:?}");
    // Every way of showing it, looking down at a slant, comes back to the same spot.
    for p in [Projection::Flat, Projection::Wide, Projection::Planet, Projection::Full] {
        s.projection = p;
        s.view = Pose::new(-70.0, 30.0, 0.0).mat();
        s.layers[0].turn = Pose::new(5.0, -40.0, 3.0).mat();
        for at in [[0.3, 0.6], [0.5, 0.5], [0.8, 0.2]] {
            let d = s.point_at(at[0], at[1], 0.5625).unwrap();
            let back = s.screen_of(d, 0.5625).unwrap();
            assert!((back[0] - at[0]).abs() < 1e-3 && (back[1] - at[1]).abs() < 1e-3, "{p:?} {at:?} {d:?} {back:?}");
        }
    }
    // Behind a flat view there is no spot on the picture.
    s.projection = Projection::Flat;
    s.view = IDENT;
    s.layers[0].turn = IDENT;
    assert!(s.screen_of([180.0, 90.0], 1.0).is_none());
    assert!(s.screen_of([0.0, 170.0], 1.0).is_none(), "off the picture");
}

#[test]
fn a_drawn_outline_covers_what_is_inside_it_only() {
    let mut r = Renderer::new(gpu(), (1024, 512), 1);
    let mut px = flat(1024, 512, [90, 80, 70]);
    px[1024 * 4 * 470..].fill(255);
    r.photos.put(&gpu(), 0, &px, &[]);
    let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
    s.cover_shape = [1.0, 0.0, 2.0, 0.0, 0.0];
    // A narrow box along 0 and 180 degrees, 20 degrees out, 6 degrees wide.
    s.outline = vec![[-17.0, 20.0], [17.0, 20.0], [163.0, 20.0], [-163.0, 20.0]];
    let o = draw(&mut r, &s, 1024, 512);
    // Inside: black. Along 0 degrees (x 512) 15 degrees out (y 469) still inside.
    assert!(at(&o, 512, 508)[0] < 30, "{:?}", at(&o, 512, 508));
    assert!(at(&o, 512, 480)[0] < 30, "{:?}", at(&o, 512, 480));
    // Outside: at 90 degrees, 15 degrees out, the white is left alone.
    assert!(at(&o, 768, 480)[0] > 200, "{:?}", at(&o, 768, 480));
    // Ground fill follows the box too: inside along it, the ground comes in.
    s.cover_shape = [1.0, 0.0, 0.0, 0.0, 0.0];
    s.outline = vec![[-40.0, 30.0], [40.0, 30.0], [140.0, 30.0], [-140.0, 30.0]];
    let o = draw(&mut r, &s, 1024, 512);
    assert!(near(at(&o, 512, 500), [90, 80, 70], 25), "{:?}", at(&o, 512, 500));
    // A shape of two points is no shape: nothing is covered.
    s.outline = vec![[0.0, 20.0], [90.0, 20.0]];
    let o = draw(&mut r, &s, 1024, 512);
    assert!(at(&o, 512, 508)[0] > 200, "{:?}", at(&o, 512, 508));
}

#[test]
fn before_shows_the_photo_as_the_camera_took_it() {
    // Grey, with a bright line at the height of the camera and a white mount.
    let mut r = Renderer::new(gpu(), (1024, 512), 1);
    let mut px = flat(1024, 512, [90, 80, 70]);
    px[1024 * 4 * 250..1024 * 4 * 262].fill(200);
    px[1024 * 4 * 480..].fill(255);
    r.photos.put(&gpu(), 0, &px, &[]);
    let mut s = plain(vec![base(0, 1.0, Kind::Base), base(0, 1.0, Kind::Other)]);
    s.look.exposure = 1.0;
    s.level = Pose::new(0.0, 0.0, 20.0).mat();
    s.cover = 14.0;
    s.compare = Compare::Before { at: 0.5, down: false };
    // Words lie over the finished picture only.
    r.set_overlay(9, || (1024, 512, (0..1024 * 512).flat_map(|i| if i / 1024 < 20 { [255u8; 4] } else { [0; 4] }).collect::<Vec<u8>>()));
    let o = draw(&mut r, &s, 1024, 512);
    let photo = |x: usize, y: usize| [px[(y * 1024 + x) * 4], px[(y * 1024 + x) * 4 + 1], px[(y * 1024 + x) * 4 + 2]];
    for (x, y) in [(600, 100), (900, 100), (600, 256), (768, 256), (1000, 256), (700, 508), (900, 500), (800, 8)] {
        assert!(near(at(&o, x, y), photo(x, y), 2), "{x},{y}: {:?} and not {:?}", at(&o, x, y), photo(x, y));
    }
    // Shown whole, there is no line at its side.
    s.compare = Compare::Before { at: 0.0, down: false };
    let all = draw(&mut r, &s, 1024, 512);
    assert!((0..1024).step_by(100).all(|x| near(at(&all, x, 100), [90, 80, 70], 2)), "{:?}", at(&all, 0, 100));
    // After: brighter, level, the mount gone, words on it.
    assert!(at(&o, 200, 100)[0] > 115 && at(&o, 256, 256)[0] < 200 && at(&o, 200, 508)[0] < 200 && at(&o, 300, 8)[1] > 250, "{:?} {:?} {:?}", at(&o, 200, 100), at(&o, 256, 256), at(&o, 200, 508));
}

#[test]
fn finished_parts_of_a_star_trail_are_not_asked_for_again() {
    let (mut p, a) = star_set(48);
    p.blend = Blend::Hold;
    p.pace = Pace::Rate(1.0);
    p.fx = Effects { star_trails: 40, ..Default::default() };
    let tl = Timeline::build(&p, &a).unwrap();
    let g = gpu();
    let (w, h) = (256, 128);
    let get = move |ids: &[usize]| ids.iter().map(|&i| (i, Image { w, h, px: flat(w, h, [9; 3]) })).collect::<Vec<_>>();
    let mut r = Renderer::new(g.clone(), (w, h), 4);
    r.trail_size = (w, h);
    let mut small = Pool::new(&g, (w, h), 20, wgpu::TextureFormat::Rgba8UnormSrgb, true);
    let trail = |t: f64| shot(&p, &tl, &a, t, None, Compare::Off).trail.unwrap();
    r.draw_trail(&trail(44.5), &mut small, &get);
    assert!(r.trail_needs(&trail(44.5)).is_empty());
    // Photos 16 to 31 are laid together already.
    assert_eq!(r.trail_needs(&trail(45.5)), (6..16).chain(32..46).collect::<Vec<_>>());
}

#[test]
fn the_sky_straight_up_is_as_sharp_as_around_it() {
    if gpu().name.contains("llvmpipe") {
        return eprintln!("the processor draws all that is stretched more coarsely");
    }
    // Rings around straight up, two rows of the photo bright and two dark.
    let (w, h) = (2048usize, 1024usize);
    let mut r = Renderer::new(gpu(), (w as u32, h as u32), 1);
    let px: Vec<u8> = (0..w * h).flat_map(|i| if i / w / 2 % 2 == 0 { [210, 210, 210, 255] } else { [30, 30, 30, 255] }).collect();
    r.photos.put(&gpu(), 0, &px, &[]);
    for (roll, projection) in [(0.0, Projection::Flat), (30.0, Projection::Flat), (0.0, Projection::Wide)] {
        let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
        // About one photo row to one pixel in the middle.
        (s.projection, s.fov, s.view) = (projection, 80.0, view(0.0, 90.0, roll));
        let n = 640usize;
        let o = draw(&mut r, &s, n as u32, n as u32);
        let e = extents(projection, 80.0, 1.0)[0];
        // How far apart light and dark are, between two distances from straight up.
        let contrast = |from: f32, to: f32| {
            let (mut sum, mut sq, mut k) = (0.0f32, 0.0f32, 0.0f32);
            for y in 0..n {
                for x in 0..n {
                    let (a, b) = (((x as f32 + 0.5) / n as f32 * 2.0 - 1.0) * e, (1.0 - (y as f32 + 0.5) / n as f32 * 2.0) * e);
                    let far = (a * a + b * b).sqrt();
                    let deg = if projection == Projection::Flat { far.atan() } else { 2.0 * far.atan() }.to_degrees();
                    if (from..to).contains(&deg) {
                        let v = at(&o, x, y)[0] as f32;
                        (sum, sq, k) = (sum + v, sq + v * v, k + 1.0);
                    }
                }
            }
            (sq / k - (sum / k).powi(2)).max(0.0).sqrt()
        };
        let (middle, around) = (contrast(0.7, 3.0), contrast(12.0, 16.0));
        assert!(around > 30.0 && middle > around * 0.7, "{projection:?} {roll}: {middle:.1} straight up, {around:.1} around it");
    }
}

#[test]
fn an_outline_that_bends_inwards_leaves_the_sky_alone() {
    let mut r = Renderer::new(gpu(), (1024, 512), 1);
    r.photos.put(&gpu(), 0, &flat(1024, 512, [90, 80, 70]), &[]);
    let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
    s.cover_shape = [1.0, 0.0, 2.0, 0.0, 0.0];
    let corners: [&[[f32; 2]]; 2] = [
        // The bonnet of a car and its mirror, as an L.
        &[[-10.0, 45.0], [10.0, 45.0], [20.0, 12.0], [80.0, 40.0], [100.0, 40.0], [180.0, 8.0]],
        // A box whose last two corners were clicked the wrong way round.
        &[[-40.0, 30.0], [40.0, 35.0], [-140.0, 30.0], [150.0, 42.0]],
    ];
    for c in corners {
        s.outline = c.to_vec();
        let o = draw(&mut r, &s, 1024, 512);
        let gone: Vec<usize> = (0..1024).step_by(8).filter(|x| !near(at(&o, *x, 85), [90, 80, 70], 3)).collect();
        assert!(gone.is_empty(), "60 degrees up nothing is covered: {} of 128 are, for {c:?}", gone.len());
        // What was clicked is.
        assert!(c.iter().all(|p| {
            let (x, y) = ((p[0] / 360.0 + 0.5).rem_euclid(1.0) * 1024.0, (1.0 - p[1] * 0.5 / 180.0) * 512.0);
            at(&o, x as usize % 1024, (y as usize).min(511))[0] < 60
        }), "{c:?}");
    }
}

#[test]
fn the_size_of_stars_that_trail_is_the_same_on_a_phone() {
    // A star, and a glow a little larger than the size asked for, both moving.
    let ls = [(300, 30, 300, 2, 250), (300, 40, 500, 6, 200)];
    let photo = move |i: usize| lights(2560, 1280, i, &ls);
    let fx = Effects { star_trails: 30, trail_size: 0.2, ..Default::default() };
    for size in [(2560, 1280), (1280, 640)] {
        let o = trail_sized(size, 30, fx.clone(), 25.5, photo);
        assert!(at(&o, 300 + 20 * 30, 300)[0] > 100, "{size:?}: star {:?}", at(&o, 900, 300));
        assert!(at(&o, 300 + 18 * 40, 500)[0] < 40, "{size:?}: glow {:?}", at(&o, 1020, 500));
    }
}

#[test]
fn noise_is_lowered_as_much_in_a_large_video_as_in_the_preview() {
    let mut r = Renderer::new(gpu(), (2048, 1024), 8);
    for i in 0..7u32 {
        let noisy = frame_of(2048, 1024, i + 1, 24.0);
        r.photos.put(&gpu(), i as u64, &noisy, &[]);
    }
    let mut s = plain((0..7).filter(|i| *i != 3).map(|i| base(i, 1.0, Kind::Clean)).chain([base(3, 1.0, Kind::Base)]).collect());
    (s.projection, s.fov) = (Projection::Flat, 80.0);
    let grain = |o: &Rgb| {
        let v: Vec<f64> = o.px.chunks_exact(3).map(|c| c[1] as f64).collect();
        let m = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    };
    // The share of the grain that is left.
    let mut left = |w: u32, h: u32| {
        s.cleanup = 0.0;
        let raw = grain(&draw(&mut r, &s, w, h));
        s.cleanup = 0.25;
        grain(&draw(&mut r, &s, w, h)) / raw
    };
    let (small, large) = (left(480, 270), left(1920, 1080));
    assert!((small - large).abs() < 0.1, "{small:.2} is left in the preview, {large:.2} in the video");
}

/// An even dark sky with this much noise.
fn frame_of(w: u32, h: u32, seed: u32, noise: f32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_769);
    (0..w * h)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let v = (40.0 + ((x >> 8 & 0xffff) as f32 / 65535.0 * 2.0 - 1.0) * noise).clamp(0.0, 255.0) as u8;
            [v, v, v, 255]
        })
        .collect()
}

#[test]
fn a_colour_file_that_is_gone_leaves_the_colours_as_they_are() {
    let d = tempfile::tempdir().unwrap();
    let red = d.path().join("red.cube");
    std::fs::write(&red, format!("LUT_3D_SIZE 2\n{}", "1 0 0\n".repeat(8))).unwrap();
    let mut r = Renderer::new(gpu(), (256, 128), 1);
    r.photos.put(&gpu(), 0, &flat(256, 128, [100, 110, 120]), &[]);
    let mut s = plain(vec![base(0, 1.0, Kind::Base)]);
    s.look.lut_amount = 1.0;
    let without = draw(&mut r, &s, 64, 32);
    r.set_lut(red.to_str()).unwrap();
    assert!(near(at(&draw(&mut r, &s, 64, 32), 9, 9), [255, 0, 0], 1));
    // Another project's file, on a drive that is not there.
    assert!(r.set_lut(d.path().join("gone.cube").to_str()).is_err());
    assert_eq!(draw(&mut r, &s, 64, 32).px, without.px);
    // Chosen again, the first one works again.
    r.set_lut(red.to_str()).unwrap();
    assert!(near(at(&draw(&mut r, &s, 64, 32), 9, 9), [255, 0, 0], 1));
}

#[test]
fn words_that_move_or_go_leave_nothing_behind() {
    use crate::overlay::{draw as over, key, Facts};
    use crate::project::Corner;
    let photo = |r: &mut Renderer| r.photos.put(&gpu(), 0, &flat(256, 128, [90, 80, 70]), &[]);
    let (w, h) = (400, 300);
    let set = |r: &mut Renderer, fx: &Effects, t: i64| {
        let f = Facts::from(t);
        r.set_overlay(key(fx, &f, w, h), || over(fx, &f, w, h));
    };
    let mut r = Renderer::new(gpu(), (256, 128), 1);
    photo(&mut r);
    let s = plain(vec![base(0, 1.0, Kind::Base)]);
    let bare = draw(&mut r, &s, w, h);
    let low = Effects { clock: true, moon: true, moon_at: Corner::TopRight, ..Default::default() };
    let high = Effects { clock: true, clock_at: Corner::TopRight, place: "Here".into(), ..Default::default() };
    for (fx, t) in [(&low, 0), (&low, 3_600_000), (&high, 3_600_000), (&low, 7_200_000)] {
        set(&mut r, fx, t);
        let mut new = Renderer::new(gpu(), (256, 128), 1);
        photo(&mut new);
        set(&mut new, fx, t);
        let (a, b) = (draw(&mut r, &s, w, h), draw(&mut new, &s, w, h));
        assert!(a.px == b.px && a.px != bare.px, "at {t}");
    }
    r.set_overlay(0, || (1, 1, vec![0; 4]));
    assert!(draw(&mut r, &s, w, h).px == bare.px);
}

#[test]
fn a_small_graphics_chip_is_asked_for_no_more_than_it_has() {
    let small = wgpu::Limits { max_color_attachments: 4, max_compute_invocations_per_workgroup: 128, max_texture_dimension_2d: 4096, max_texture_dimension_3d: 1024, max_storage_buffer_binding_size: 1 << 26, ..Default::default() };
    let l = limits(&small);
    assert!(l.check_limits(&small), "{l:?}");
    // A large one is used as far as it helps.
    let l = limits(&wgpu::Limits { max_texture_dimension_2d: 32768, max_buffer_size: 1 << 40, max_color_attachments: 32, ..Default::default() });
    assert_eq!((l.max_texture_dimension_2d, l.max_buffer_size, l.max_color_attachments), (16384, 1 << 30, 8));
}

#[test]
fn whole_photos_are_fewer_and_then_smaller_when_they_are_large() {
    let gb = 1u64 << 30;
    let bytes = |((w, h), n): ((u32, u32), u32)| w as u64 * h as u64 * 16 / 3 * n as u64;
    // Those of an Insta360 X5 as ever: nine of them.
    assert_eq!(fitting(16384, (5888, 2944), 2, 9, gb), ((5888, 2944), 9));
    assert_eq!(fitting(8192, (5888, 2944), 8, 9, gb), ((5888, 2944), 9));
    // 72 megapixels: only those needed. Three of them are made a little smaller.
    assert_eq!(fitting(16384, (11904, 5952), 2, 9, gb), ((11904, 5952), 2));
    let three = fitting(16384, (11904, 5952), 3, 9, gb);
    assert!(three.1 == 3 && three.0 .0 > 11000 && bytes(three) <= gb, "{three:?}");
    // A chip that takes no side longer than 8192.
    assert_eq!(fitting(8192, (11904, 5952), 2, 9, gb).0, (8192, 4096));
    assert_eq!(fitting(8192, (6000, 12000), 1, 9, gb).0, (4096, 8192));
    for (photo, need) in [((15520, 7760), 2), ((20000, 10000), 1), ((20000, 10000), 8), ((3, 1), 2)] {
        let (size, n) = fitting(16384, photo, need, 9, gb);
        assert!(n >= need && bytes((size, n)) <= gb && size.0 <= 16384 && size.0 >= 1 && size.1 >= 1, "{photo:?} {need}: {size:?} {n}");
        assert!((size.0 as f32 / size.1 as f32 - photo.0 as f32 / photo.1 as f32).abs() < 0.01 || photo.0 < 10);
    }
}

#[test]
fn one_piece_of_work_does_not_take_the_trouble_of_another() {
    let g = Gpu::new().unwrap();
    g.stay_calm();
    // A side longer than any card takes.
    let ask = |g: &Gpu| drop(g.texture(1 << 20, 64, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT));
    ask(&g);
    std::thread::scope(|t| {
        t.spawn(|| assert_eq!(g.trouble(), None, "somebody else's"));
    });
    assert!(g.trouble().unwrap().contains("graphics card") && g.trouble().is_none() && !g.lost());
    // One that is gone is gone for all, and is opened anew.
    let cards = Graphics::of(g.clone());
    assert!(Arc::ptr_eq(&cards.get(&|| true).unwrap(), &g));
    // Work that breaks for a reason of its own says that.
    assert_eq!(g.during(|| Ok(7)).unwrap(), 7);
    assert_eq!(g.during(|| -> Result<()> { bail!("its own") }).unwrap_err().to_string(), "its own");
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| g.during(|| -> Result<()> { panic!("made up for a test") }))).is_err());
    g.lose();
    std::thread::scope(|t| {
        t.spawn(|| assert!(g.lost() && g.trouble().is_some()));
    });
    for e in [g.during(|| -> Result<()> { bail!("its own") }), g.during(|| -> Result<()> { panic!("made up for a test") })] {
        assert!(e.unwrap_err().to_string().contains("graphics card stopped"));
    }
    let new = cards.get(&|| true).unwrap();
    assert!(!new.lost() && Arc::ptr_eq(&cards.get(&|| true).unwrap(), &new));
    let mut r = Renderer::new(new.clone(), (64, 32), 1);
    r.photos.put(&new, 0, &flat(64, 32, [100; 3]), &[]);
    assert!(near(at(&draw(&mut r, &plain(vec![base(0, 1.0, Kind::Base)]), 32, 16), 5, 5), [100; 3], 1));
}

#[test]
fn there_is_room_for_the_motion_of_the_next_second() {
    let mut r = Renderer::new(gpu(), (64, 32), 1);
    let (w, h) = (crate::flow::FLOW_W, crate::flow::FLOW_H);
    let still = crate::flow::Flow { w, h, v: vec![[0.0; 2]; w * h] };
    // Nearest first, as they are measured while playing.
    for k in 0..30 {
        r.put_flow((k, k + 1), &still);
    }
    assert!((0..30).all(|k| r.has_flow((k, k + 1))), "the one needed now is still there");
}

/// How far the line between light and dark falls from left to right, in pixels.
fn fall(o: &Rgb) -> f32 {
    let edge = |x: usize| (0..o.h).find(|y| at(o, x, *y)[1] < 120).unwrap() as f32;
    edge(o.w - 8) - edge(7)
}

#[test]
fn a_flat_photo_taken_with_a_crooked_tripod_is_straightened() {
    // Light above, dark below, and red all around the side.
    let (w, h) = (1280u32, 720u32);
    let px: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            if x < 4 || y < 4 || x >= w - 4 || y >= h - 4 { [255, 0, 0, 255] } else if y < h / 2 { [200, 200, 200, 255] } else { [40, 40, 40, 255] }
        })
        .collect();
    let picture = |is_360: bool, lean: f32, yaw: f32, before: bool| {
        let files = (0..3).map(|i| crate::catalog::FileInfo { path: format!("{i}.jpg").into(), size: 1, time_ms: i * 1000, width: w, height: if is_360 { w / 2 } else { h } }).collect();
        let set = crate::catalog::SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files, interval_s: 1.0, is_360, fov: if is_360 { 0.0 } else { 65.0 } };
        let mut p = crate::project::Project::new(set);
        let (_, mut a) = star_set(3);
        a.stats.truncate(3);
        (p.view.aspect, p.view.yaw, p.view.pitch, p.view.fov, p.view.level_roll) = (16.0 / 9.0, yaw, 0.0, 60.0, lean);
        let tl = Timeline::build(&p, &a).unwrap();
        let s = shot(&p, &tl, &a, 0.0, None, if before { Compare::Before { at: 0.0, down: false } } else { Compare::Off });
        let (sw, sh) = if is_360 { (w, w / 2) } else { (w, h) };
        let photo = if is_360 { (0..sw * sh).flat_map(|i| if i / sw < sh / 2 { [200, 200, 200, 255] } else { [40, 40, 40, 255] }).collect() } else { px.clone() };
        let mut r = Renderer::new(gpu(), (sw, sh), 1);
        r.photos.put(&gpu(), 0, &photo, &[]);
        draw(&mut r, &s, 960, 540)
    };
    assert!(fall(&picture(false, 0.0, 0.0, false)).abs() <= 1.0);
    let o = picture(false, 2.0, 0.0, false);
    // 944 pixels across, 2 degrees.
    assert!((fall(&o).abs() - 944.0 * 2f32.to_radians().tan()).abs() < 3.0, "{}", fall(&o));
    // The same way round as a 360 view leans.
    assert_eq!(fall(&o) > 0.0, fall(&picture(true, 2.0, 0.0, false)) > 0.0, "{} {}", fall(&o), fall(&picture(true, 2.0, 0.0, false)));
    // Zoomed in just enough: nothing of the photo's side is seen, wherever one looks.
    for (lean, yaw) in [(2.0, 0.0), (6.0, 0.0), (6.0, 60.0), (-6.0, -60.0)] {
        let o = picture(false, lean, yaw, false);
        let red = o.px.chunks_exact(3).filter(|c| c[0] as i32 - c[1] as i32 > 40).count();
        assert!(red < 960 * 540 / 1000, "{lean} {yaw}: {red} pixels of the side");
    }
    // The photo as it was taken lies the way it did.
    assert!(fall(&picture(false, 6.0, 0.0, true)).abs() <= 1.0);
}

/// How long each drawing program takes to get ready. Run by hand.
#[test]
#[ignore]
fn programs_get_ready() {
    for extras in [0, SMART, SOFT, PASSING, CLEAN, COMPARE] {
        let g = Gpu::new().unwrap();
        g.pipes();
        let t = std::time::Instant::now();
        g.pipes().main(false, extras);
        eprintln!("extras {extras}: {:?}", t.elapsed());
    }
    let g = Gpu::new().unwrap();
    let t = std::time::Instant::now();
    g.pipes().lay();
    eprintln!("trails: {:?}", t.elapsed());
}
