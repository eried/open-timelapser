use super::*;
use crate::align::Match;
use crate::catalog::FileInfo;
use crate::ingest::preview_path;
use crate::jpeg::{encode, Rgb};
use crate::project::{Blend, Pace};
use crate::rot::Pose;
use crate::synth::{frame, Scene as Pretend};

/// The size of the photos the preview keeps here.
const STORE: (u32, u32) = (1024, 512);

/// A timelapse as the preview sees it: photos and previews in a folder, and what was measured.
struct Night {
    dir: tempfile::TempDir,
    project: Project,
    analysis: Analysis,
}

impl Night {
    /// `whole` is the size the photos say they have. `photo` draws one of them at a size.
    fn new(n: usize, whole: (u32, u32), photo: impl Fn(usize, usize, usize) -> Rgb) -> Night {
        let dir = tempfile::tempdir().unwrap();
        let (mut project, analysis) = crate::timeline::tests::project(n);
        std::fs::create_dir(dir.path().join("cache")).unwrap();
        let write = |at: &std::path::Path, p: Rgb| std::fs::write(at, encode(&p.px, p.w, p.h, 95).unwrap()).unwrap();
        for (i, f) in Arc::make_mut(&mut project.set).files.iter_mut().enumerate() {
            *f = FileInfo { path: dir.path().join(format!("{i}.jpg")), size: 1, time_ms: i as i64 * 10_000, width: whole.0, height: whole.1 };
            let small = photo(i, STORE.0 as usize, STORE.1 as usize);
            // A huge photo is not worth writing out; its size is what matters.
            let big = if whole.0 > 4096 { small.clone() } else { photo(i, whole.0 as usize, whole.1 as usize) };
            write(&f.path, big);
            write(&preview_path(&dir.path().join("cache"), i), small);
        }
        Night { dir, project, analysis }
    }
    /// Every photo is one even grey, brighter from one to the next.
    fn grey(n: usize) -> Night {
        Night::new(n, STORE, |i, w, h| Rgb { w, h, px: vec![40 + i as u8 * 10; w * h * 3] })
    }
    fn cache(&self) -> PathBuf {
        self.dir.path().join("cache")
    }
}

struct Stage {
    gpu: Arc<Gpu>,
    viewer: Viewer,
    last: Arc<Mutex<Rgb>>,
    said: Arc<Mutex<Vec<String>>>,
    takes: Arc<Mutex<Vec<Vec<Sample>>>>,
}

impl Stage {
    fn new() -> Stage {
        let gpu = Gpu::new().unwrap();
        let last = Arc::new(Mutex::new(Rgb { w: 0, h: 0, px: vec![] }));
        let l = last.clone();
        let out = Memory::new(gpu.clone(), move |w, h, b| {
            *l.lock().unwrap() = Rgb { w: w as usize, h: h as usize, px: b.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect() };
        });
        let (said, takes): (Arc<Mutex<Vec<String>>>, Arc<Mutex<Vec<Vec<Sample>>>>) = Default::default();
        let (s, t) = (said.clone(), takes.clone());
        let viewer = Viewer::new(Graphics::of(gpu.clone()), Box::new(out), STORE, 32, move |n| match n {
            Note::Recorded(v) => t.lock().unwrap().push(v),
            Note::Trouble(m) => s.lock().unwrap().push(m),
            Note::Farewell => {}
        });
        Stage { gpu, viewer, last, said, takes }
    }
    fn show(&self, n: &Night, reload: bool) {
        let timeline = Arc::new(Timeline::build(&n.project, &n.analysis).unwrap());
        self.viewer.set_scene(Some(Scene { project: Arc::new(n.project.clone()), timeline, analysis: Arc::new(n.analysis.clone()), cache: n.cache() }), reload);
    }
    /// Opens a night and waits for its picture.
    fn open(&self, n: &Night, w: u32, h: u32) {
        self.show(n, true);
        self.viewer.size(w, h);
        self.still();
    }
    /// Waits until everything asked for is in the picture and nothing is drawn any more.
    fn still(&self) {
        self.wait("the preview to rest", || self.viewer.rested());
        let n = self.viewer.status().drawn;
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(self.viewer.status().drawn, n, "it goes on drawing");
    }
    fn wait(&self, what: &str, f: impl Fn() -> bool) {
        // Long, as some computers draw all this with the processor.
        let until = Instant::now() + Duration::from_secs(150);
        while !f() {
            assert!(Instant::now() < until, "waited for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn picture(&self) -> Rgb {
        self.last.lock().unwrap().clone()
    }
    /// The middle of the last picture.
    fn middle(&self) -> u8 {
        let p = self.picture();
        p.px[(p.h / 2 * p.w + p.w / 2) * 3]
    }
}

fn apart(a: &Rgb, b: &Rgb) -> f32 {
    assert_eq!((a.w, a.h), (b.w, b.h));
    a.px.iter().zip(&b.px).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / a.px.len() as f32
}

fn cam(yaw: f32, fov: f32) -> Camera {
    Camera { yaw, pitch: 5.0, roll: 0.0, fov, warmth: 0.0 }
}

#[test]
fn what_is_asked_for_shows_in_the_status_at_once() {
    let (s, n) = (Stage::new(), Night::grey(12));
    s.open(&n, 320, 180);
    s.viewer.look(Some(cam(30.0, 40.0)));
    let now = s.viewer.status();
    assert!(now.looking && now.cam.yaw == 30.0 && now.cam.fov == 40.0, "{now:?}");
    s.viewer.seek_photo(5.0);
    let now = s.viewer.status();
    assert!((now.photo - 5.0).abs() < 1e-3 && now.cam.fov == 40.0, "{now:?}");
    s.viewer.look(None);
    let now = s.viewer.status();
    assert!(!now.looking && now.cam.fov == 80.0, "{now:?}");
    // Another photo has another view, where a move says so.
    let mut n = n;
    n.project.keys = vec![crate::project::Key { f: 0.0, yaw: 0.0, pitch: 0.0, roll: 0.0, zoom: 0.0, warmth: 0.0, ease: None }, crate::project::Key { f: 10.0, yaw: 50.0, pitch: 0.0, roll: 0.0, zoom: 0.0, warmth: 0.0, ease: None }];
    s.show(&n, false);
    s.viewer.seek_photo(10.0);
    assert!((s.viewer.status().cam.yaw - 50.0).abs() < 0.01, "{:?}", s.viewer.status());
}

#[test]
fn a_preview_short_of_memory_comes_to_rest() {
    let (s, mut n) = (Stage::new(), Night::grey(20));
    (n.project.fx.denoise, n.project.fx.remove_passing) = (4, true);
    s.open(&n, 320, 180);
    s.viewer.seek_photo(10.0);
    s.still();
    let all = s.picture();
    s.viewer.lean(true);
    s.still();
    s.viewer.lean(false);
    s.still();
    assert!(apart(&all, &s.picture()) < 0.5, "it is back to what it was");
}

#[test]
fn motion_follows_when_photos_are_steadied_another_way() {
    let pose = |i: usize| Pose::new(0.0, if i % 2 == 0 { 0.0 } else { 3.0 }, 0.0);
    let mut n = Night::new(6, STORE, |i, w, h| frame(&Pretend { pose: pose(i), ..Default::default() }, w, h));
    n.analysis.matches = (0..6).map(|i| Some(Match { pose: pose(i), conf: 0.9 })).collect();
    (n.project.blend, n.project.pace) = (Blend::Flow, Pace::Rate(1.0));
    let s = Stage::new();
    s.open(&n, 512, 288);
    s.viewer.seek_photo(2.5);
    s.still();
    let right = |n: &Night| crate::export::still(&s.gpu, &n.project, &n.analysis, &n.cache(), 2.5, (512, 288)).unwrap();
    let (a, b) = (apart(&s.picture(), &right(&n)), right(&n));
    assert!(a < 1.5, "steadied: {a}");
    n.project.align.on = false;
    s.show(&n, false);
    s.still();
    let (c, d) = (apart(&s.picture(), &right(&n)), apart(&b, &right(&n)));
    assert!(c < 1.5 && d > 3.0, "loose: {c}, and the two differ by {d}");
}

#[test]
fn a_night_does_not_show_the_star_trail_of_the_one_before() {
    // Long enough that parts of the trail are kept for the next picture.
    let night = |x0: usize, step: isize, y0: usize| {
        let mut n = Night::new(40, STORE, |i, w, h| {
            let mut px = vec![10u8; w * h * 3];
            let x0 = (x0 as isize + step * i as isize) as usize;
            for y in y0..y0 + 8 {
                px[(y * w + x0) * 3..][..24].fill(250);
            }
            Rgb { w, h, px }
        });
        let p = &mut n.project;
        (p.align.on, p.light.preset, p.blend, p.pace) = (false, crate::analyze::LightPreset::Off, Blend::Hold, Pace::Rate(1.0));
        p.view.projection = Projection::Full;
        p.fx.star_trails = 36;
        n
    };
    let (a, b) = (night(200, 20, 100), night(900, -20, 160));
    let look = |s: &Stage, n: &Night| {
        s.open(n, 1024, 512);
        s.viewer.seek_photo(36.0);
        s.still();
        s.picture()
    };
    let alone = look(&Stage::new(), &b);
    let s = Stage::new();
    look(&s, &a);
    s.viewer.set_scene(None, true);
    let after = look(&s, &b);
    let worst = alone.px.iter().zip(&after.px).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst < 20, "stars of the first night: {worst}");
    assert!(alone.px.iter().filter(|v| **v > 100).count() > 500, "there are trails");
}

#[test]
fn a_photo_that_takes_long_is_shown_when_it_comes() {
    let _lock = crate::test_lock::timing();
    let (s, mut n) = (Stage::new(), Night::grey(20));
    n.project.pace = Pace::Rate(1.0);
    n.project.blend = Blend::Hold;
    s.open(&n, 320, 180);
    let before = s.middle();
    // Everything that reads photos has something else to do for a while.
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(true));
    for _ in 0..rayon::current_num_threads() {
        let b = busy.clone();
        rayon::spawn(move || {
            while b.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
    }
    s.viewer.seek_photo(15.0);
    std::thread::sleep(Duration::from_millis(2500));
    busy.store(false, std::sync::atomic::Ordering::Relaxed);
    s.wait("the photo asked for", || s.middle() > before + 100);
}

#[test]
fn memory_for_photos_on_their_way_goes_back_with_the_project() {
    let (s, n) = (Stage::new(), Night::grey(12));
    s.open(&n, 320, 180);
    let kept = held(&s.viewer.link).uploads.clone();
    assert!(kept.upgrade().is_some());
    s.viewer.set_scene(None, true);
    s.wait("the memory", || kept.upgrade().is_none());
}

#[test]
fn a_recording_has_sixty_samples_to_the_second() {
    let _lock = crate::test_lock::timing();
    let (s, mut n) = (Stage::new(), Night::grey(20));
    n.project.pace = Pace::Length(6.0);
    s.open(&n, 320, 180);
    s.viewer.record(true);
    let begun = Instant::now();
    // A quick mouse on an ordinary screen.
    let mut k = 0;
    while begun.elapsed() < Duration::from_millis(1500) {
        if k % 4 == 0 {
            s.viewer.tick();
        }
        s.viewer.look(Some(cam(k as f32 * 0.1, 80.0)));
        k += 1;
        std::thread::sleep(Duration::from_millis(4));
    }
    s.viewer.record(false);
    s.wait("the recording", || !s.takes.lock().unwrap().is_empty());
    let v = s.takes.lock().unwrap()[0].clone();
    // Of the video, which falls behind the clock where drawing is slow.
    let a_second = v.len() as f64 / s.viewer.status().t;
    assert!((50.0..68.0).contains(&a_second), "{a_second:.0} a second");
    // The way itself is kept: as far, and never back.
    assert!((v.last().unwrap().yaw - (k - 1) as f32 * 0.1).abs() < 1.0, "{:?} of {k}", v.last());
    assert!(v.windows(2).all(|w| w[1].yaw >= w[0].yaw - 1e-3 && w[1].f >= w[0].f));
}

#[test]
fn a_paused_picture_is_sharp_with_star_trails_and_with_motion_too() {
    let mut n = Night::new(8, (2048, 1024), |_, w, h| frame(&Pretend::default(), w, h));
    n.project.pace = Pace::Rate(1.0);
    let s = Stage::new();
    s.open(&n, 320, 180);
    assert!(s.viewer.status().sharp, "without either");
    n.project.fx.star_trails = 5;
    s.show(&n, false);
    s.still();
    assert!(s.viewer.status().sharp, "with star trails");
    n.project.blend = Blend::Flow;
    s.show(&n, false);
    s.viewer.seek_photo(3.5);
    s.still();
    assert!(s.viewer.status().sharp, "with motion");
}

#[test]
fn photos_larger_than_the_card_takes_are_shown_sharp_too() {
    let n = Night::new(4, (20_000, 10_000), |_, w, h| frame(&Pretend::default(), w, h));
    let s = Stage::new();
    s.open(&n, 320, 180);
    let before = s.viewer.status().drawn;
    s.viewer.look(Some(cam(90.0, 60.0)));
    s.wait("another picture", || s.viewer.status().drawn > before);
    s.still();
    assert!(s.viewer.status().sharp && s.said.lock().unwrap().is_empty(), "{:?}", s.said.lock().unwrap());
}

#[test]
fn the_preview_goes_on_after_the_graphics_card_was_lost() {
    let (s, n) = (Stage::new(), Night::grey(12));
    s.open(&n, 320, 180);
    s.gpu.lose();
    let before = s.viewer.status().drawn;
    s.viewer.seek_photo(9.0);
    s.wait("a picture on the card as it is now", || s.viewer.status().drawn > before && s.middle() > 110);
    s.still();
    assert!(s.said.lock().unwrap().is_empty(), "nothing the user has to do: {:?}", s.said.lock().unwrap());
}

/// Takes long over its first picture, as when a driver gets something ready.
struct Slow(std::sync::mpsc::Sender<()>);
impl Output for Slow {
    fn on(&mut self, _: Option<&Arc<Gpu>>) {}
    fn resize(&mut self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn show(&mut self, _: &mut dyn FnMut(&wgpu::Texture)) -> Result<()> {
        let _ = self.0.send(());
        std::thread::sleep(Duration::from_secs(20));
        Ok(())
    }
}

#[test]
fn the_app_closes_while_a_driver_takes_its_time() {
    let (tx, rx) = channel();
    let n = Night::grey(3);
    let mut s = Stage::new();
    s.viewer = Viewer::new(Graphics::of(s.gpu.clone()), Box::new(Slow(tx)), STORE, 8, |_| {});
    s.show(&n, true);
    s.viewer.size(64, 36);
    rx.recv_timeout(Duration::from_secs(100)).unwrap();
    let begun = Instant::now();
    drop(s);
    assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
}

/// What a driver that stops does to the app. It takes the card from every test beside it as well,
/// so this one is run alone, by hand.
#[cfg(windows)]
#[test]
#[ignore]
fn the_preview_goes_on_after_the_driver_stopped() {
    use windows::{core::Interface, Win32::Graphics::Direct3D12::ID3D12Device5};
    let (s, n) = (Stage::new(), Night::grey(12));
    s.open(&n, 320, 180);
    s.gpu.stay_calm();
    let before = s.viewer.status().drawn;
    let Stage { gpu, viewer, last, said, .. } = s;
    unsafe { gpu.device.as_hal::<wgpu::hal::api::Dx12>().unwrap().raw_device().cast::<ID3D12Device5>().unwrap().RemoveDevice() };
    // The card can't be opened again as long as anybody holds on to it.
    drop(gpu);
    viewer.seek_photo(9.0);
    let until = Instant::now() + Duration::from_secs(20);
    while viewer.status().drawn <= before || last.lock().unwrap().px[0] < 110 {
        assert!(Instant::now() < until, "no picture came, and this was said: {:?}", said.lock().unwrap());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(said.lock().unwrap().is_empty(), "{:?}", said.lock().unwrap());
}
