//! In-between pictures made by a small neural network (RIFE), kept in the project cache.
//!
//! A made picture has an id like a photo's, with a high bit set, that says which two photos
//! it sits between and where. The rest of the engine treats it as one more photo.

use crate::catalog::SetInfo;
use crate::jpeg;
use anyhow::{bail, Context, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const MADE: usize = 1 << 62;
const STEPS: f32 = 10000.0;

/// The id of the picture at `t` (0 to 1) of the way from photo `a` to photo `b`.
pub fn made_id(a: usize, b: usize, t: f32) -> usize {
    debug_assert!(b > a && b - a < 1 << 14 && a < 1 << 32);
    MADE | a << 30 | (b - a) << 16 | (t.clamp(0.0, 1.0) * STEPS).round() as usize
}

pub fn is_made(i: usize) -> bool {
    i & MADE != 0
}

pub fn made_of(i: usize) -> Option<(usize, usize, f32)> {
    is_made(i).then(|| {
        let a = (i & !MADE) >> 30;
        (a, a + (i >> 16 & 0x3fff), (i & 0xffff) as f32 / STEPS)
    })
}

/// Where a made picture is kept: full size for export, or preview size for the screen.
pub fn file(cache: &Path, i: usize, full: bool) -> PathBuf {
    let (a, b, t) = made_of(i).expect("a made picture");
    let t4 = (t * STEPS).round() as u32;
    cache.join("ai").join(format!("{a}-{b}-{t4:04}{}.jpg", if full { ".full" } else { "" }))
}

/// Every made picture that is ready in this cache, found with one look at its folder.
pub fn there(cache: &Path) -> HashSet<usize> {
    let id = |name: &str| {
        let mut n = name.strip_suffix(".jpg")?.split('-').map(|n| n.parse::<usize>());
        let (a, b, t) = (n.next()?.ok()?, n.next()?.ok()?, n.next()?.ok()?);
        (n.next().is_none() && a < b && b - a < 1 << 14 && a < 1 << 32 && t <= STEPS as usize).then_some(MADE | a << 30 | (b - a) << 16 | t)
    };
    std::fs::read_dir(cache.join("ai")).map_or(HashSet::new(), |d| d.flatten().filter_map(|e| id(&e.file_name().to_string_lossy())).collect())
}

static COUNT: AtomicU64 = AtomicU64::new(0);
/// How many pictures were made since the app began. While it stays the same, `there` does too.
pub fn so_far() -> u64 {
    COUNT.load(Ordering::Relaxed)
}

/// Whether a made picture is ready, looked up in this cache.
pub fn ready_in(cache: &Path) -> impl Fn(usize) -> bool + '_ {
    move |i| file(cache, i, false).is_file()
}

/// The in-betweener, when it is installed.
pub fn tool() -> Option<PathBuf> {
    static T: OnceLock<Option<PathBuf>> = OnceLock::new();
    // On a phone it lies beside the engine, under a library's name.
    #[cfg(target_os = "android")]
    return T
        .get_or_init(|| {
            let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
            let own = maps.lines().filter_map(|l| l.split_whitespace().last()).find(|p| p.ends_with("/libotl.so"))?;
            Some(Path::new(own).with_file_name("librife.so")).filter(|p| p.is_file())
        })
        .clone();
    #[cfg(not(target_os = "android"))]
    T.get_or_init(|| {
        let exe = if cfg!(windows) { "rife-ncnn-vulkan.exe" } else { "rife-ncnn-vulkan" };
        let mut places = vec![];
        if let Some(p) = std::env::var_os("OTL_RIFE") {
            places.push(PathBuf::from(p));
        }
        if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
            places.push(d.join("rife").join(exe));
            // Inside a Mac app, programs and what they come with are kept apart.
            #[cfg(target_os = "macos")]
            places.push(d.join("../Resources/rife").join(exe));
        }
        if let Some(d) = std::env::var_os("LOCALAPPDATA") {
            places.push(PathBuf::from(d).join("OpenTimelapser").join("tools").join("rife").join(exe));
        }
        places.into_iter().find(|p| p.is_file())
    })
    .clone()
}

/// Makes the picture at `t` between two photo files and writes it to the path after. Gives up
/// soon after the flag is raised.
pub type Maker = Arc<dyn Fn(&Path, &Path, f32, &Path, &AtomicBool) -> Result<()> + Send + Sync>;

/// Longest one picture may take before the in-betweener is taken to be stuck.
const LIMIT: Duration = Duration::from_secs(300);

/// Runs a program to its end, or ends it when `stop` is raised or after `limit`.
/// Returns what it wrote to its error output.
pub fn run(mut c: std::process::Command, stop: &AtomicBool, limit: Duration) -> Result<String> {
    use std::io::Read;
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    let mut child = c.spawn().context("The in-betweener could not start.")?;
    let mut err = child.stderr.take().unwrap();
    let said = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let begun = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            return Ok(said.join().unwrap_or_default());
        }
        let late = begun.elapsed() > limit;
        if late || stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            if late {
                bail!("The in-betweener took too long and was stopped.");
            }
            bail!("stopped");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `home` is the app's own folder, where a phone keeps the model.
pub fn rife(tool: PathBuf, home: &Path) -> Maker {
    let beside = tool.parent().unwrap_or(Path::new(".")).join("rife-v4.6");
    let model = if beside.is_dir() { beside } else { home.join("rife-v4.6") };
    Arc::new(move |a: &Path, b: &Path, t: f32, out: &Path, stop: &AtomicBool| {
        let mut c = std::process::Command::new(&tool);
        c.arg("-0").arg(a).arg("-1").arg(b).arg("-o").arg(out).arg("-m").arg(&model).arg("-s").arg(format!("{t}"));
        // Phones' graphics chips refuse it, so there the processor does it.
        #[cfg(target_os = "android")]
        c.arg("-g").arg("-1");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let said = run(c, stop, LIMIT)?;
        if !out.is_file() {
            let why = said.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("It made no picture.");
            bail!("{why}");
        }
        Ok(())
    })
}

/// What went wrong, in words for someone who does not know the program.
pub fn plain(e: &anyhow::Error) -> String {
    let raw = format!("{e:#}").to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| raw.contains(w));
    if has(&["out of device memory", "out of memory", "vkallocate"]) {
        "The graphics card ran out of memory."
    } else if has(&["vkcreate", "vulkan", "gpu", "device lost"]) {
        "The graphics card could not run it."
    } else if has(&["could not start"]) {
        "The AI program is missing or could not start."
    } else if has(&["too long"]) {
        "It took too long and was stopped."
    } else {
        "It stopped with an error."
    }
    .into()
}

/// Makes made picture `i` at full size from its two photos, then its preview. A crash in there, as
/// over a damaged photo, is a failure like any other, so whoever waits for the end hears of it.
pub fn make(maker: &Maker, cache: &Path, set: &SetInfo, i: usize, stop: &AtomicBool) -> Result<()> {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| put(maker, cache, set, i, stop)));
    r.unwrap_or_else(|_| bail!("The in-betweener crashed."))
}

fn put(maker: &Maker, cache: &Path, set: &SetInfo, i: usize, stop: &AtomicBool) -> Result<()> {
    let (a, b, t) = made_of(i).context("not a made picture")?;
    let photo = |i: usize| -> Result<PathBuf> {
        let f = set.files.get(i).context("no such photo")?;
        // Whole photos are too much for a phone; the previews take it seconds.
        Ok(if cfg!(target_os = "android") { crate::ingest::preview_path(cache, i) } else { f.path.clone() })
    };
    let (fa, fb) = (&photo(a)?, &photo(b)?);
    let full = file(cache, i, true);
    std::fs::create_dir_all(full.parent().unwrap())?;
    // Written under another name first, so a stopped run never leaves half a picture.
    let part = full.with_extension("part.jpg");
    let _ = std::fs::remove_file(&part);
    maker(fa, fb, t, &part, stop)?;
    // The in-betweener does not look at how the camera was held.
    let held = if set.turned > 0 && !cfg!(target_os = "android") { set.turned } else { jpeg::orientation(&std::fs::read(fa)?) };
    if held > 1 {
        let p = jpeg::decode(&std::fs::read(&part)?)?.turned(held);
        std::fs::write(&part, jpeg::encode(&p.px, p.w, p.h, 95)?)?;
    }
    let p = jpeg::preview(&std::fs::read(&part)?).context("Its picture could not be read.")?;
    let prev = file(cache, i, false);
    std::fs::write(prev.with_extension("part"), jpeg::encode(&p.px, p.w, p.h, 92)?)?;
    std::fs::rename(&part, &full)?;
    std::fs::rename(prev.with_extension("part"), &prev)?;
    COUNT.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::catalog::FileInfo;

    fn photo(dir: &Path, name: &str, v: u8) -> FileInfo {
        let (w, h) = (64, 32);
        let p = dir.join(name);
        std::fs::write(&p, jpeg::encode(&vec![v; w * h * 3], w, h, 95).unwrap()).unwrap();
        FileInfo { path: p, size: 0, time_ms: 0, width: w as u32, height: h as u32 }
    }

    fn set(files: Vec<FileInfo>) -> SetInfo {
        SetInfo { id: "s".into(), camera: String::new(), stamp: String::new(), files, interval_s: 5.0, is_360: true, fov: 0.0, turned: 0 }
    }

    /// Mixes the two photos by `t`, as a stand-in for the network.
    pub(crate) fn mixer() -> Maker {
        Arc::new(|a: &Path, b: &Path, t: f32, out: &Path, _: &AtomicBool| {
            let (x, y) = (jpeg::decode(&std::fs::read(a)?)?, jpeg::decode(&std::fs::read(b)?)?);
            let px: Vec<u8> = x.px.iter().zip(&y.px).map(|(p, q)| (*p as f32 * (1.0 - t) + *q as f32 * t).round() as u8).collect();
            std::fs::write(out, jpeg::encode(&px, x.w, x.h, 95)?)?;
            Ok(())
        })
    }

    #[test]
    fn problems_are_said_plainly() {
        for (raw, said) in [
            ("vkCreateInstance failed -9", "The graphics card could not run it."),
            ("no Vulkan device", "The graphics card could not run it."),
            ("vkAllocateMemory failed -2: out of device memory", "The graphics card ran out of memory."),
            ("The in-betweener could not start.: program not found", "The AI program is missing or could not start."),
            ("The in-betweener took too long and was stopped.", "It took too long and was stopped."),
            ("decode image a.jpg failed", "It stopped with an error."),
        ] {
            assert_eq!(plain(&anyhow::anyhow!("{raw}")), said, "{raw}");
        }
    }

    #[test]
    fn made_ids_round_trip() {
        for (a, b, t) in [(0, 1, 0.5), (100000, 100003, 0.25), (7, 8, 0.9999)] {
            let i = made_id(a, b, t);
            assert!(is_made(i));
            let (x, y, u) = made_of(i).unwrap();
            assert_eq!((x, y), (a, b));
            assert!((u - t).abs() < 1e-4);
        }
        assert!(!is_made(5));
        assert_eq!(made_of(5), None);
    }

    #[test]
    fn make_writes_full_and_preview() {
        let d = tempfile::tempdir().unwrap();
        let s = set(vec![photo(d.path(), "a.jpg", 20), photo(d.path(), "b.jpg", 220)]);
        let cache = d.path().join("cache");
        let i = made_id(0, 1, 0.5);
        assert!(there(&cache).is_empty());
        make(&mixer(), &cache, &s, i, &AtomicBool::new(false)).unwrap();
        assert!(file(&cache, i, true).is_file());
        // Other files beside it are no pictures to show.
        std::fs::write(cache.join("ai").join("0-1-2500.part"), b"").unwrap();
        assert_eq!(there(&cache), HashSet::from([i]));
        let p = jpeg::decode(&std::fs::read(file(&cache, i, false)).unwrap()).unwrap();
        assert_eq!((p.w, p.h), (64, 32));
        assert!((p.px[0] as i32 - 120).abs() < 6, "{}", p.px[0]);
    }

    #[test]
    fn a_maker_that_writes_nothing_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let s = set(vec![photo(d.path(), "a.jpg", 20), photo(d.path(), "b.jpg", 220)]);
        let none: Maker = Arc::new(|_: &Path, _: &Path, _: f32, _: &Path, _: &AtomicBool| Ok(()));
        assert!(make(&none, &d.path().join("cache"), &s, made_id(0, 1, 0.5), &AtomicBool::new(false)).is_err());
        assert!(!file(&d.path().join("cache"), made_id(0, 1, 0.5), false).exists());
    }

    #[test]
    fn a_crash_is_an_error_too() {
        let d = tempfile::tempdir().unwrap();
        let s = set(vec![photo(d.path(), "a.jpg", 20), photo(d.path(), "b.jpg", 220)]);
        let crash: Maker = Arc::new(|_: &Path, _: &Path, _: f32, _: &Path, _: &AtomicBool| panic!("made up for a test"));
        assert!(make(&crash, &d.path().join("cache"), &s, made_id(0, 1, 0.5), &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn real_rife_makes_a_picture() {
        let Some(t) = tool() else { return crate::missing("rife") };
        let d = tempfile::tempdir().unwrap();
        let mk = |n: &str, v: u8| {
            let (w, h) = (256, 128);
            let px: Vec<u8> = (0..w * h).flat_map(|k| [v, ((k % w) as u8).wrapping_add(v), 90]).collect();
            let p = d.path().join(n);
            std::fs::write(&p, jpeg::encode(&px, w, h, 95).unwrap()).unwrap();
            FileInfo { path: p, size: 0, time_ms: 0, width: w as u32, height: h as u32 }
        };
        let s = set(vec![mk("a.jpg", 40), mk("b.jpg", 200)]);
        let i = made_id(0, 1, 0.5);
        make(&rife(t, Path::new(".")), &d.path().join("cache"), &s, i, &AtomicBool::new(false)).unwrap();
        let p = jpeg::decode(&std::fs::read(file(&d.path().join("cache"), i, false)).unwrap()).unwrap();
        assert_eq!((p.w, p.h), (256, 128));
    }

    fn sleeper() -> std::process::Command {
        // Windows has no program that only waits.
        let (name, args): (_, &[&str]) = if cfg!(windows) { ("ping", &["-n", "30", "127.0.0.1"]) } else { ("sleep", &["30"]) };
        let mut c = std::process::Command::new(name);
        c.args(args);
        c
    }

    #[test]
    fn a_stuck_in_betweener_is_ended() {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            s.store(true, Ordering::Relaxed);
        });
        let begun = Instant::now();
        assert_eq!(run(sleeper(), &stop, LIMIT).unwrap_err().to_string(), "stopped");
        assert!(begun.elapsed() < Duration::from_secs(3), "{:?}", begun.elapsed());
        let e = run(sleeper(), &AtomicBool::new(false), Duration::from_millis(300)).unwrap_err();
        assert!(e.to_string().contains("too long"), "{e}");
        assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());
    }
}
