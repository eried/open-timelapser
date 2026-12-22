//! A video turned into a folder of photos, so it can be used like a camera's photo set.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Keeps one frame in `every` of `video` as JPEGs in a new folder inside `out`, named and dated
/// like a camera's, from the video's own times. Returns the folder.
pub fn to_photos(video: &Path, every: u32, out: &Path, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf> {
    let every = every.max(1) as u64;
    let start = std::fs::metadata(video).and_then(|m| m.modified()).unwrap_or(SystemTime::now());
    let stamp = stamp_of(start.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64);
    let name = video.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let dir = new_folder(out, &name, &stamp)?;
    let mut kept = 0u64;
    let r = frames(video, &mut |n, total, at, f| {
        if stop.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        progress(n, total);
        if n % every != 0 {
            return Ok(());
        }
        kept += 1;
        let p = dir.join(format!("IMG_{stamp}_00_{kept:05}.jpg"));
        std::fs::write(&p, crate::jpeg::encode(&f.px, f.w, f.h, 92)?)?;
        std::fs::File::options().write(true).open(&p)?.set_modified(start + at)?;
        Ok(())
    });
    if r.is_err() || kept == 0 {
        let _ = std::fs::remove_dir_all(&dir);
    }
    r?;
    if kept == 0 {
        bail!("No pictures could be read from this video.");
    }
    Ok(dir)
}

/// `20260924_220639` for a time in seconds since 1970.
pub(crate) fn stamp_of(secs: i64) -> String {
    let (y, mo, d) = crate::overlay::civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!("{y:04}{mo:02}{d:02}_{:02}{:02}{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Always a folder of its own, so importing the same video again never touches an earlier set.
pub(crate) fn new_folder(out: &Path, name: &str, stamp: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(out).with_context(|| format!("The folder {} could not be made.", out.display()))?;
    let mut dir = out.join(format!("{name} {stamp}"));
    for n in 2.. {
        match std::fs::create_dir(&dir) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => dir = out.join(format!("{name} {stamp} {n}")),
            Err(e) => return Err(e).with_context(|| format!("The folder {} could not be made.", dir.display())),
        }
    }
    Ok(dir)
}

/// What a video holds, read without decoding it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Info {
    pub frames: u64,
    pub fps: f64,
    pub w: u32,
    pub h: u32,
}

#[cfg(windows)]
pub(crate) mod mf {
    use super::Info;
    use anyhow::{Context, Result};
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    /// Media Foundation running on this thread; stopped when dropped.
    pub struct Started(bool);

    pub fn start() -> Result<Started> {
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                if com {
                    CoUninitialize();
                }
                return Err(e).context("Windows has no media support installed.");
            }
            Ok(Started(com))
        }
    }
    impl Drop for Started {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
                if self.0 {
                    CoUninitialize();
                }
            }
        }
    }

    /// A video opened to read its pictures as 32-bit colour. The reader goes before the media system.
    pub struct Reader {
        pub r: IMFSourceReader,
        pub info: Info,
        /// Bytes per row; negative when rows are stored bottom up.
        pub stride: i32,
        _started: Started,
    }

    pub const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    pub fn open(video: &Path) -> Result<Reader> {
        unsafe {
            let started = start()?;
            let mut a = None;
            MFCreateAttributes(&mut a, 1)?;
            let a = a.context("no attributes")?;
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(video.as_os_str()), &a).with_context(|| format!("{} could not be opened as a video.", video.display()))?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            r.SetCurrentMediaType(STREAM, None, &t).context("This video's pictures could not be read.")?;
            let t = r.GetCurrentMediaType(STREAM)?;
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as u32, (size & 0xffff_ffff) as u32);
            let rate = t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(30 << 32 | 1);
            let fps = (rate >> 32) as f64 / (rate & 0xffff_ffff).max(1) as f64;
            let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * 4, |s| s as i32);
            let frames = r
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok()
                .and_then(|v| u64::try_from(&v).ok())
                .map_or(0, |d| (d as f64 / 1e7 * fps).round() as u64);
            Ok(Reader { r, info: Info { frames, fps, w, h }, stride, _started: started })
        }
    }
}

/// The size, rate and length of a video.
#[cfg(windows)]
pub fn info(video: &Path) -> Result<Info> {
    Ok(mf::open(video)?.info)
}

/// Calls `f` with each picture's number, the expected count, its time and the picture.
#[cfg(windows)]
fn frames(video: &Path, f: &mut dyn FnMut(u64, u64, Duration, &crate::jpeg::Rgb) -> Result<()>) -> Result<()> {
    use windows::Win32::Media::MediaFoundation::MF_SOURCE_READERF_ENDOFSTREAM;
    let m = mf::open(video)?;
    let (w, h, stride) = (m.info.w as usize, m.info.h as usize, m.stride);
    let mut n = 0u64;
    unsafe {
        loop {
            let (mut flags, mut at, mut sample) = (0u32, 0i64, None);
            m.r.ReadSample(mf::STREAM, 0, None, Some(&mut flags), Some(&mut at), Some(&mut sample))?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(());
            }
            let Some(s) = sample else { continue };
            let b = s.ConvertToContiguousBuffer()?;
            let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
            b.Lock(&mut p, None, Some(&mut len))?;
            let bytes = std::slice::from_raw_parts(p, len as usize);
            let mut px = vec![0u8; w * h * 3];
            let row = stride.unsigned_abs() as usize;
            for y in 0..h {
                // A negative stride means the rows are stored bottom up.
                let src = if stride < 0 { h - 1 - y } else { y } * row;
                for x in 0..w {
                    let (i, o) = (src + x * 4, (y * w + x) * 3);
                    if i + 2 < bytes.len() {
                        px[o..o + 3].copy_from_slice(&[bytes[i + 2], bytes[i + 1], bytes[i]]);
                    }
                }
            }
            b.Unlock()?;
            f(n, m.info.frames.max(n + 1), Duration::from_nanos(at.max(0) as u64 * 100), &crate::jpeg::Rgb { w, h, px })?;
            n += 1;
        }
    }
}

#[cfg(target_os = "android")]
pub fn info(video: &Path) -> Result<Info> {
    Ok(crate::ndk::Reader::open(video, None)?.info)
}

#[cfg(target_os = "android")]
fn frames(video: &Path, f: &mut dyn FnMut(u64, u64, Duration, &crate::jpeg::Rgb) -> Result<()>) -> Result<()> {
    let mut r = crate::ndk::Reader::open(video, None)?;
    while let Some(p) = r.next(&|_, _| true)? {
        let px = p.rgba.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
        f(p.n, r.info.frames.max(p.n + 1), p.at, &crate::jpeg::Rgb { w: p.w, h: p.h, px })?;
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "android")))]
pub fn info(_: &Path) -> Result<Info> {
    bail!("Reading videos is not available on this system yet.")
}

#[cfg(not(any(windows, target_os = "android")))]
fn frames(_: &Path, _: &mut dyn FnMut(u64, u64, Duration, &crate::jpeg::Rgb) -> Result<()>) -> Result<()> {
    bail!("Reading videos is not available on this system yet.")
}

#[cfg(all(test, any(windows, target_os = "android")))]
mod tests {
    use super::*;
    use crate::encode::{self, Codec, Spec};

    fn video(path: &Path, w: u32, h: u32, n: u64) {
        let mut e = encode::open(&Spec { w, h, fps: 30, codec: Codec::H264, bitrate: 4_000_000, sound: false }, path).unwrap();
        for k in 0..n {
            let mut nv12 = vec![128u8; (w * h * 3 / 2) as usize];
            nv12[..(w * h) as usize].fill(40 + (k * 5) as u8);
            e.picture(&nv12, k).unwrap();
        }
        e.finish().unwrap();
    }

    #[test]
    fn a_video_becomes_a_photo_set() {
        for (w, h, round) in [(512, 256, true), (640, 360, false)] {
            let d = tempfile::tempdir().unwrap();
            let v = d.path().join("clip.mp4");
            video(&v, w, h, 30);
            let mut seen = (0, 0);
            let dir = to_photos(&v, 3, &d.path().join("photos"), &AtomicBool::new(false), &mut |n, t| seen = (n, t)).unwrap();
            assert_eq!(seen.0, 29);
            let i = info(&v).unwrap();
            assert_eq!((i.frames, i.w, i.h, i.fps.round() as u32), (30, w, h, 30));
            let sets = crate::catalog::scan(&[dir]);
            assert_eq!(sets.len(), 1);
            let s = &sets[0];
            assert_eq!(s.files.len(), 10);
            assert_eq!((s.files[0].width, s.files[0].height), (w, h));
            assert_eq!(s.is_360, round);
            assert!(s.files.windows(2).all(|p| p[1].time_ms > p[0].time_ms), "{:?}", s.files.iter().map(|f| f.time_ms).collect::<Vec<_>>());
            // Every third picture, a tenth of a second apart, getting brighter.
            assert!((s.files[1].time_ms - s.files[0].time_ms - 100).abs() <= 2);
            let first = crate::jpeg::decode(&std::fs::read(&s.files[0].path).unwrap()).unwrap();
            let last = crate::jpeg::decode(&std::fs::read(&s.files[9].path).unwrap()).unwrap();
            assert!(last.px[0] > first.px[0] + 50, "{} {}", first.px[0], last.px[0]);
        }
    }

    #[test]
    fn stopping_leaves_nothing() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("clip.mp4");
        video(&v, 256, 128, 30);
        let stop = AtomicBool::new(false);
        let e = to_photos(&v, 1, &d.path().join("photos"), &stop, &mut |n, _| stop.store(n >= 5, Ordering::Relaxed)).unwrap_err();
        assert_eq!(e.to_string(), "cancelled");
        assert_eq!(std::fs::read_dir(d.path().join("photos")).unwrap().count(), 0);
        assert!(to_photos(&d.path().join("none.mp4"), 1, &d.path().join("photos"), &stop, &mut |_, _| {}).is_err());
    }

    #[test]
    fn importing_again_keeps_the_first_set() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("clip.mp4");
        video(&v, 256, 128, 30);
        let photos = d.path().join("photos");
        let go = AtomicBool::new(false);
        let first = to_photos(&v, 1, &photos, &go, &mut |_, _| {}).unwrap();
        let count = |p: &Path| std::fs::read_dir(p).unwrap().count();
        assert_eq!(count(&first), 30);
        // Stopped part way: the first set is untouched.
        let stop = AtomicBool::new(false);
        assert!(to_photos(&v, 1, &photos, &stop, &mut |n, _| stop.store(n >= 5, Ordering::Relaxed)).is_err());
        assert!(first.is_dir() && count(&first) == 30);
        // Done again with fewer pictures: a set of its own.
        let second = to_photos(&v, 3, &photos, &go, &mut |_, _| {}).unwrap();
        assert_ne!(first, second);
        assert_eq!((count(&first), count(&second)), (30, 10));
    }
}
