//! A video turned into a folder of photos, so it can be used like a camera's photo set.

use crate::jpeg::Rgb;
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What became of a video or a camera's clip.
#[derive(Debug)]
pub struct Imported {
    pub dir: PathBuf,
    pub made: u64,
    /// As many as were made, unless part of it could not be read.
    pub wanted: u64,
    /// Too dark to line the two lenses up well, with no brighter clip of the camera to go by.
    pub dim: bool,
}

/// Fewer photos are not a timelapse.
pub(crate) fn enough(photos: u64) -> bool {
    photos >= crate::catalog::MIN_FRAMES as u64
}

/// Keeps one frame in `every` of `video` as JPEGs in a new folder inside `out`, named and dated
/// like a camera's, from the video's own times.
pub fn to_photos(video: &Path, every: u32, out: &Path, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<Imported> {
    let i = info(video)?;
    let name = video.file_stem().unwrap_or_default().to_string_lossy();
    photos(&name, began(video, &i), &i, every, out, stop, progress, &mut |every, f| frames(video, every, f))
}

/// Gives every so-manieth picture to a function: its number, how many there are in all, when it
/// is shown, and the picture.
type Read<'a> = dyn FnMut(u64, &mut dyn FnMut(u64, u64, Duration, Rgb) -> Result<()>) -> Result<()> + 'a;

#[allow(clippy::too_many_arguments)]
fn photos(name: &str, start_ms: i64, i: &Info, every: u32, out: &Path, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64), read: &mut Read) -> Result<Imported> {
    let every = every.max(1) as u64;
    let local_ms = crate::catalog::on_the_wall(start_ms);
    let stamp = stamp_of(local_ms.div_euclid(1000));
    let dir = Making::begin(out, name, &stamp)?;
    let mut made = 0u64;
    // Whether it was us who stopped reading.
    let mut ours = false;
    let mut keep = |n: u64, total: u64, at: Duration, p: Rgb| -> Result<()> {
        if stop.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        // Those left out until the next one are done with too.
        progress((n + every).min(total) - 1, total);
        let ms = at.as_millis() as i64;
        let s = crate::jpeg::Stamp { local_ms: local_ms + ms, model: String::new(), w: p.w as u32, h: p.h as u32 };
        let to = dir.dir.join(format!("IMG_{stamp}_00_{:05}.jpg", made + 1));
        std::fs::write(&to, crate::jpeg::encode_stamped(&p.px, p.w, p.h, 92, &s)?)
            .and_then(|_| File::options().write(true).open(&to)?.set_modified(UNIX_EPOCH + Duration::from_millis((start_ms + ms).max(0) as u64)))
            .with_context(|| format!("{} could not be written.", to.display()))?;
        made += 1;
        Ok(())
    };
    let r = read(every, &mut |n, total, at, p| keep(n, total, at, p).inspect_err(|_| ours = true));
    // Photos from before a video breaks off are kept.
    if ours || !enough(made) {
        r?;
    }
    if made == 0 {
        bail!("No pictures could be read from this video.");
    }
    // The length is known only roughly, and some pictures at the ends may be cut off on purpose.
    let (wanted, short) = (i.frames.div_ceil(every), i.frames.div_ceil(every) * 19 / 20);
    Ok(Imported { dir: dir.finish()?, made, wanted: if made + 2 < short { wanted } else { made }, dim: false })
}

/// When a video began, in milliseconds since 1970: its length before the file was last written. A
/// copy may have a new date, and then the time noted in the video is the earlier one.
fn began(video: &Path, i: &Info) -> i64 {
    let written = std::fs::metadata(video).and_then(|m| m.modified()).unwrap_or(SystemTime::now());
    let written = written.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    first_ms(written, crate::osv::noted(video), i.frames as f64 / i.fps.max(1e-3))
}

fn first_ms(written_ms: i64, noted_s: Option<i64>, long_s: f64) -> i64 {
    let start = written_ms - (long_s * 1000.0) as i64;
    let Some(noted) = noted_s.map(|s| s * 1000).filter(|n| *n < start) else { return start };
    // Some cameras note the time on their own clock as if it were UTC, so whole half hours off.
    const HALF: i64 = 1_800_000;
    let apart = start - noted;
    let zone = apart > HALF / 2 && apart < 29 * HALF && ((apart + HALF / 2) % HALF - HALF / 2).abs() < 10_000;
    if zone { start } else { noted }
}

/// `20260924_220639` for a time in seconds since 1970.
pub(crate) fn stamp_of(secs: i64) -> String {
    let (y, mo, d) = crate::overlay::civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!("{y:04}{mo:02}{d:02}_{:02}{:02}{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// The stamp in the names of the photos made from a video.
pub(crate) fn stamp(video: &Path, i: &Info) -> String {
    stamp_of(crate::catalog::on_the_wall(began(video, i)).div_euclid(1000))
}

/// Going by its name, a video or a camera's clip.
pub(crate) fn is_video(p: &Path) -> bool {
    let end = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    ["osv", "mp4", "mov", "m4v", "mkv", "avi", "wmv", "3gp", "webm"].contains(&end.as_str())
}

/// A folder for photos on their way, passed over by scans because of the dot its name begins
/// with. Complete, it gets its real name. Otherwise it goes when this does.
pub(crate) struct Making {
    pub dir: PathBuf,
    out: PathBuf,
    name: String,
    /// Held as long as someone works on it, so another window knows.
    lock: Option<File>,
}

const UNFINISHED: &str = ".unfinished ";
const LOCK: &str = "lock";

impl Making {
    pub fn begin(out: &Path, name: &str, stamp: &str) -> Result<Making> {
        std::fs::create_dir_all(out).with_context(|| format!("The folder {} could not be made.", out.display()))?;
        tidy(out);
        let name = format!("{name} {stamp}");
        let dir = (1..1000).map(|n| out.join(format!("{UNFINISHED}{stamp}{}", nth(n)))).find(|d| !d.exists()).context("no name is free")?;
        std::fs::create_dir(&dir).with_context(|| format!("The folder {} could not be made.", dir.display()))?;
        // Not every drive can lock files.
        let lock = File::create(dir.join(LOCK)).ok();
        let _ = lock.as_ref().map(File::try_lock);
        Ok(Making { dir, out: out.to_path_buf(), name, lock })
    }

    /// Always a folder of its own, so importing the same video again never touches an earlier set.
    pub fn finish(mut self) -> Result<PathBuf> {
        self.lock = None;
        let _ = std::fs::remove_file(self.dir.join(LOCK));
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            let to = (1..).map(|n| self.out.join(format!("{}{}", self.name, nth(n)))).find(|d| !d.exists()).unwrap();
            if std::fs::rename(&self.dir, &to).is_ok() {
                return Ok(to);
            }
            // Virus scanners and photo lists look into new files, and until they are done Windows
            // lets nobody rename the folder. If it takes too long, the photos go one by one.
            if Instant::now() > until {
                std::fs::create_dir(&to).with_context(|| format!("The folder {} could not be made.", to.display()))?;
                for f in std::fs::read_dir(&self.dir)?.flatten() {
                    let at = to.join(f.file_name());
                    std::fs::rename(f.path(), &at).or_else(|_| std::fs::copy(f.path(), &at).map(|_| ())).with_context(|| format!("{} could not be written.", at.display()))?;
                }
                return Ok(to);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        self.lock = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What a second folder of the same name has behind it.
fn nth(n: u32) -> String {
    if n < 2 { String::new() } else { format!(" {n}") }
}

/// Removes what imports left behind here when the app ended before they did.
pub(crate) fn tidy(out: &Path) {
    let Ok(all) = std::fs::read_dir(out) else { return };
    for d in all.flatten().filter(|d| d.file_name().to_string_lossy().starts_with(UNFINISHED)).map(|d| d.path()) {
        let left = match File::options().write(true).open(d.join(LOCK)).map(|f| f.try_lock()) {
            Ok(Ok(())) => true,
            Ok(Err(std::fs::TryLockError::WouldBlock)) => false,
            // Not every drive can lock files, and one without a lock may be getting its name just now.
            _ => d.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t > Duration::from_secs(600))),
        };
        if left {
            let _ = std::fs::remove_dir_all(&d);
        }
    }
}

/// The folder in one of these places with the most photos made earlier from the clip or video of
/// this name and stamp, and how many there are.
pub(crate) fn made_before(places: &[PathBuf], name: &str, stamp: &str) -> Option<(PathBuf, usize)> {
    let name = format!("{name} {stamp}");
    let ours = |d: &str| d.strip_prefix(&name).is_some_and(|n| n.is_empty() || n.strip_prefix(' ').is_some_and(|n| n.parse::<u32>().is_ok()));
    let photos = |d: &Path| std::fs::read_dir(d).map_or(0, |d| d.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "jpg")).count());
    let all = places.iter().filter_map(|p| std::fs::read_dir(p).ok()).flat_map(|d| d.flatten()).filter(|d| ours(&d.file_name().to_string_lossy())).map(|d| d.path());
    all.map(|d| (photos(&d), d)).filter(|(n, _)| *n > 0).max_by_key(|x| x.0).map(|(n, d)| (d, n))
}

/// What a video holds, read without decoding it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Info {
    pub frames: u64,
    pub fps: f64,
    pub w: u32,
    pub h: u32,
}

#[cfg(not(target_os = "linux"))]
impl Info {
    /// Of a video whose pictures have to be turned by this many degrees.
    pub(crate) fn turned(self, by: i32) -> Info {
        if by.rem_euclid(180) == 90 { Info { w: self.h, h: self.w, ..self } } else { self }
    }
}

/// A picture of 4 bytes a point, turned clockwise by this many degrees, as cameras note it when
/// they are held upright.
#[cfg(not(target_os = "linux"))]
pub(crate) fn upright(w: usize, h: usize, px: &[u8], bgra: bool, by: i32) -> Rgb {
    let (r, b) = if bgra { (2, 0) } else { (0, 2) };
    let px = px.chunks_exact(4).flat_map(|p| [p[r], p[1], p[b]]).collect();
    Rgb { w, h, px }.turned(match by.rem_euclid(360) {
        90 => 6,
        180 => 3,
        270 => 8,
        _ => 1,
    })
}

#[cfg(windows)]
pub(crate) mod mf {
    use super::Info;
    use crate::yuv::{colours, Hdr, Layout, BT2020};
    use anyhow::{bail, Context, Result};
    use std::path::Path;
    use std::time::Duration;
    use windows::core::{GUID, HSTRING};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};

    pub const HEVC: GUID = MFVideoFormat_HEVC;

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

    /// Whether Windows has a part that reads videos coded this way.
    pub fn reads(kind: GUID) -> bool {
        unsafe {
            let Ok(_started) = start() else { return true };
            let kind = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: kind };
            let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
            let which = MFT_ENUM_FLAG(MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_ASYNCMFT.0 | MFT_ENUM_FLAG_LOCALMFT.0);
            if MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, which, Some(&kind), None, &mut list, &mut n).is_err() {
                return true;
            }
            (0..n as usize).for_each(|i| drop(std::ptr::read(list.add(i))));
            CoTaskMemFree(Some(list as *const _));
            n > 0
        }
    }

    /// Says in plain words what to get when Windows can't read videos of this kind.
    pub fn can_read(kind: GUID, reads: impl Fn(GUID) -> bool) -> Result<()> {
        if kind == HEVC && !reads(HEVC) {
            bail!("Windows needs the HEVC Video Extensions from the Microsoft Store to read this video.");
        }
        Ok(())
    }

    pub fn reader(video: &Path) -> Result<IMFSourceReader> {
        unsafe {
            let mut a = None;
            MFCreateAttributes(&mut a, 1)?;
            let a = a.context("no attributes")?;
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            MFCreateSourceReaderFromURL(&HSTRING::from(video.as_os_str()), &a).with_context(|| format!("{} could not be opened as a video.", video.display()))
        }
    }

    /// How the pictures of a video come.
    pub struct Look {
        pub w: u32,
        pub h: u32,
        /// Bytes per row; negative when rows are stored bottom up.
        stride: i32,
        hdr: Option<Layout>,
        /// How far they are still to be turned, in degrees.
        pub turn: i32,
    }

    /// Left, top, width and height of what is shown, where a stream holds more than that: coders
    /// like multiples of 16.
    fn shown(t: &IMFMediaType) -> Option<[usize; 4]> {
        let mut b = [0u8; 16];
        let size = unsafe {
            t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut b, None).ok()?;
            t.GetUINT64(&MF_MT_FRAME_SIZE).ok()?
        };
        // Its place as a fraction and a whole number each, then its size.
        let short = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize;
        let [left, top, w, h] = [short(2), short(6), short(8), short(12)];
        let (all_w, all_h) = ((size >> 32) as usize, size as u32 as usize);
        (w > 0 && h > 0 && left + w <= all_w && top + h <= all_h && (w, h) != (all_w, all_h)).then_some([left, top, w, h])
    }

    /// Asks for the pictures of a stream in 32-bit colour. Windows makes HDR ones far too dark
    /// that way, so those come as they are and are turned into colours here.
    pub fn look(r: &IMFSourceReader, stream: u32) -> Result<Look> {
        unsafe {
            let native = r.GetNativeMediaType(stream, 0)?;
            let (shown, turn) = (shown(&native), native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) as i32);
            let ask = |kind: &GUID, size: Option<[usize; 2]>| {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, kind)?;
                if let Some([w, h]) = size {
                    t.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
                }
                r.SetCurrentMediaType(stream, None, &t)
            };
            let curve = MFVideoTransferFunction(native.GetUINT32(&MF_MT_TRANSFER_FUNCTION).unwrap_or(0) as i32);
            let kinds = [(MFVideoTransFunc_HLG, Hdr::Hlg), (MFVideoTransFunc_2084, Hdr::Pq)];
            let hdr = kinds.into_iter().find(|k| k.0 == curve).map(|k| k.1).filter(|_| ask(&MFVideoFormat_P010, None).is_ok());
            if hdr.is_none() {
                // Without the size, rows that are not shown would come out black.
                let size = shown.map(|[_, _, w, h]| if turn.rem_euclid(180) == 90 { [h, w] } else { [w, h] });
                if let Err(e) = ask(&MFVideoFormat_RGB32, size).or_else(|_| ask(&MFVideoFormat_RGB32, None)) {
                    let kind = native.GetGUID(&MF_MT_SUBTYPE)?;
                    can_read(kind, reads)?;
                    let why = if e.code() == MF_E_TOPO_CODEC_NOT_FOUND { "Windows can't read this kind of video." } else { "This video's pictures could not be read." };
                    return Err(e).context(why);
                }
            }
            let t = r.GetCurrentMediaType(stream)?;
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as u32, size as u32);
            let points = if hdr.is_some() { 2 } else { 4 };
            let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * points, |s| s as i32);
            // Already upright.
            let Some(hdr) = hdr else { return Ok(Look { w, h, stride, hdr: None, turn: 0 }) };
            let [left, top, sw, sh] = shown.unwrap_or([0, 0, w as usize, h as usize]);
            let full = native.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).is_ok_and(|v| v == MFNominalRange_0_255.0 as u32);
            let l = Layout { w: sw, h: sh, left, top, stride: stride.unsigned_abs() as usize, rows: h as usize, deep: true, planar: false, weights: BT2020, full, hdr: Some(hdr) };
            Ok(Look { w: sw as u32, h: sh as u32, stride, hdr: Some(l), turn })
        }
    }

    impl Look {
        /// 4 bytes a point, rows packed, and whether blue comes first.
        pub fn pixels(&self, s: &IMFSample) -> Result<(Vec<u8>, bool)> {
            unsafe {
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                b.Lock(&mut p, None, Some(&mut len))?;
                let bytes = std::slice::from_raw_parts(p, len as usize);
                let r = match &self.hdr {
                    Some(l) => colours::<4>(bytes, l).map(|px| (px, false)),
                    None => {
                        let (w, h, row) = (self.w as usize * 4, self.h as usize, self.stride.unsigned_abs() as usize);
                        let mut px = vec![0u8; w * h];
                        for (y, to) in px.chunks_exact_mut(w).enumerate() {
                            let from = if self.stride < 0 { h - 1 - y } else { y } * row;
                            if from + w <= bytes.len() {
                                to.copy_from_slice(&bytes[from..from + w]);
                            }
                        }
                        Ok((px, true))
                    }
                };
                b.Unlock()?;
                r
            }
        }
    }

    /// The next picture of a stream, or of any: which one it was, when the picture is shown, and the
    /// picture. Nothing at its end.
    pub fn next(r: &IMFSourceReader, stream: u32) -> Result<(u32, Option<(Duration, IMFSample)>)> {
        loop {
            let (mut from, mut flags, mut at, mut sample) = (0u32, 0u32, 0i64, None);
            unsafe { r.ReadSample(stream, 0, Some(&mut from), Some(&mut flags), Some(&mut at), Some(&mut sample))? };
            if let Some(s) = sample {
                return Ok((from, Some((Duration::from_nanos(at.max(0) as u64 * 100), s))));
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok((from, None));
            }
        }
    }

    /// A video opened to read its pictures. The reader goes before the media system.
    pub struct Reader {
        pub r: IMFSourceReader,
        pub info: Info,
        pub look: Look,
        _started: Started,
    }

    pub const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    pub fn open(video: &Path) -> Result<Reader> {
        let started = start()?;
        let r = reader(video)?;
        let look = look(&r, STREAM)?;
        unsafe {
            let rate = r.GetCurrentMediaType(STREAM)?.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(30 << 32 | 1);
            let fps = (rate >> 32) as f64 / (rate & 0xffff_ffff).max(1) as f64;
            let frames = r
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok()
                .and_then(|v| u64::try_from(&v).ok())
                .map_or(0, |d| (d as f64 / 1e7 * fps).round() as u64);
            Ok(Reader { info: Info { frames, fps, w: look.w, h: look.h }.turned(look.turn), r, look, _started: started })
        }
    }
}

/// The size, rate and length of a video.
#[cfg(windows)]
pub fn info(video: &Path) -> Result<Info> {
    Ok(mf::open(video)?.info)
}

#[cfg(windows)]
fn frames(video: &Path, every: u64, f: &mut dyn FnMut(u64, u64, Duration, Rgb) -> Result<()>) -> Result<()> {
    let m = mf::open(video)?;
    let mut n = 0;
    while let (_, Some((at, s))) = mf::next(&m.r, mf::STREAM)? {
        if n % every == 0 {
            let (px, bgra) = m.look.pixels(&s)?;
            f(n, m.info.frames.max(n + 1), at, upright(m.look.w as usize, m.look.h as usize, &px, bgra, m.look.turn))?;
        }
        n += 1;
    }
    Ok(())
}

#[cfg(target_os = "android")]
pub fn info(video: &Path) -> Result<Info> {
    let r = crate::ndk::Reader::open(video, None)?;
    Ok(r.info.turned(r.turn))
}

#[cfg(target_os = "android")]
fn frames(video: &Path, every: u64, f: &mut dyn FnMut(u64, u64, Duration, Rgb) -> Result<()>) -> Result<()> {
    let mut r = crate::ndk::Reader::open(video, None)?;
    while let Some(p) = r.next(&|n, _| n % every == 0)? {
        f(p.n, r.info.frames.max(p.n + 1), p.at, upright(p.w, p.h, &p.rgba, false, r.turn))?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub use crate::ffmpeg::info;
#[cfg(target_os = "linux")]
use crate::ffmpeg::frames;

#[cfg(target_os = "macos")]
use crate::mac::frames;
#[cfg(target_os = "macos")]
pub use crate::mac::info;

#[cfg(test)]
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
            // It ended at 20:06:40 UTC, a second after it began.
            let start = (crate::catalog::days_from_civil(2026, 6, 20) * 86_400 + 20 * 3600 + 6 * 60 + 39) * 1000;
            let dated = |f: &Path, ms: i64| File::options().write(true).open(f).unwrap().set_modified(UNIX_EPOCH + Duration::from_millis(ms as u64)).unwrap();
            dated(&v, start + 1000);
            let i = to_photos(&v, 3, &d.path().join("photos"), &AtomicBool::new(false), &mut |n, t| seen = (n, t)).unwrap();
            assert_eq!((i.made, i.wanted), (10, 10));
            let dir = i.dir;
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
            // As the clock on the wall showed it, noted in the photo itself.
            let here = crate::catalog::on_the_wall(start);
            assert!((s.files[0].time_ms - here).abs() <= 80, "{} {here}", s.files[0].time_ms);
            assert_eq!(s.stamp, stamp_of(here.div_euclid(1000)));
            s.files.iter().for_each(|f| dated(&f.path, 1_000_000_000_000));
            assert_eq!(crate::catalog::scan(&[s.files[0].path.parent().unwrap().into()])[0].files, s.files);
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
        let first = to_photos(&v, 1, &photos, &go, &mut |_, _| {}).unwrap().dir;
        let count = |p: &Path| std::fs::read_dir(p).unwrap().count();
        assert_eq!(count(&first), 30);
        // Stopped part way: the first set is untouched.
        let stop = AtomicBool::new(false);
        assert!(to_photos(&v, 1, &photos, &stop, &mut |n, _| stop.store(n >= 5, Ordering::Relaxed)).is_err());
        assert!(first.is_dir() && count(&first) == 30);
        // Done again with fewer pictures: a set of its own.
        let second = to_photos(&v, 3, &photos, &go, &mut |_, _| {}).unwrap().dir;
        assert_ne!(first, second);
        assert_eq!((count(&first), count(&second)), (30, 10));
    }

    /// The middle of the upper and lower half, once the video is read.
    fn halves(clip: &[u8], name: &str) -> (Info, [[u8; 3]; 2]) {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join(name);
        std::fs::write(&v, clip).unwrap();
        let i = info(&v).unwrap();
        let mut got = vec![];
        frames(&v, 4, &mut |n, total, _, p| {
            assert_eq!((total, p.w as u32, p.h as u32), (6, i.w, i.h));
            let at = |y: usize| -> [u8; 3] { p.px[(y * p.w + p.w / 2) * 3..][..3].try_into().unwrap() };
            got.push((n, [at(p.h / 4), at(p.h * 3 / 4)]));
            Ok(())
        })
        .unwrap();
        assert_eq!((got[0].0, got[1].0, got.len()), (0, 4, 2));
        (i, got[0].1)
    }

    #[test]
    fn a_video_filmed_upright_gives_upright_photos() {
        let (i, [top, bottom]) = halves(include_bytes!("../testdata/upright.mp4"), "up.mp4");
        assert_eq!((i.w, i.h), (96, 128));
        assert!(top[0] > 170 && top[2] < 80 && bottom[2] > 160 && bottom[0] < 80, "{top:?} {bottom:?}");
    }

    #[test]
    fn an_hdr_video_comes_out_in_ordinary_colours() {
        #[cfg(windows)]
        if !mf::reads(mf::HEVC) {
            return;
        }
        // Filmed upright too: a middle grey above a red, both made for an ordinary screen first.
        let (i, got) = halves(include_bytes!("../testdata/hdr_upright.mp4"), "hdr.mp4");
        assert_eq!((i.w, i.h), (120, 192));
        for (got, want) in got.iter().zip([[137, 137, 137], [200, 40, 30]]) {
            assert!(got.iter().zip(want).all(|(a, b): (&u8, i32)| (*a as i32 - b).abs() <= 4), "{got:?}, wanted {want:?}");
        }
    }

    /// Videos of 1080 rows are stored with 1088, as coders work in squares.
    #[test]
    fn rows_that_are_not_shown_stay_out_of_the_photos() {
        #[cfg(windows)]
        if !mf::reads(mf::HEVC) {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("clip.mp4");
        std::fs::write(&v, include_bytes!("../testdata/cropped.mp4")).unwrap();
        assert_eq!((info(&v).unwrap().w, info(&v).unwrap().h), (120, 192));
        frames(&v, 10, &mut |_, _, _, p| {
            // From bright at the left to dark at the right, up to the last column.
            let across: Vec<i32> = (0..120).map(|x| p.px[(96 * 120 + x) * 3] as i32).collect();
            assert!((across[0] - 217).abs() <= 3 && (across[119] - 51).abs() <= 3 && across.windows(2).all(|c| c[0] + 1 >= c[1]), "{across:?}");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_large_video_without_a_word_on_its_colours_keeps_them() {
        let (_, got) = halves(include_bytes!("../testdata/untagged_hd.mp4"), "hd.mp4");
        assert!(got[0].iter().zip([32, 192, 64]).all(|(a, b): (&u8, i32)| (*a as i32 - b).abs() <= 3), "{got:?}");
    }

    #[cfg(windows)]
    #[test]
    fn a_video_windows_cannot_read_says_so_in_plain_words() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("clip.mov");
        std::fs::write(&v, include_bytes!("../testdata/prores.mov")).unwrap();
        let e = format!("{:#}", info(&v).unwrap_err());
        assert!(e.starts_with("Windows can't read this kind of video."), "{e}");
        let e = mf::can_read(mf::HEVC, |_| false).unwrap_err().to_string();
        assert!(e.contains("HEVC Video Extensions") && e.contains("Microsoft Store"), "{e}");
        assert!(mf::can_read(mf::HEVC, |_| true).is_ok() && mf::can_read(windows::Win32::Media::MediaFoundation::MFVideoFormat_H264, |_| false).is_ok());
        assert!(mf::reads(windows::Win32::Media::MediaFoundation::MFVideoFormat_H264));
    }

    /// Run with OTL_VIDEO naming a video, to see how long keeping one picture in 30 takes.
    #[test]
    #[ignore]
    fn real_video_imports() {
        let v = std::env::var("OTL_VIDEO").expect("OTL_VIDEO");
        let d = tempfile::tempdir().unwrap();
        let t = Instant::now();
        let i = to_photos(Path::new(&v), 30, d.path(), &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        println!("{} of {} photos in {:.1} s", i.made, i.wanted, t.elapsed().as_secs_f64());
    }

    const SOME: Info = Info { frames: 100, fps: 30.0, w: 8, h: 8 };

    /// Reads a made-up video that ends after `whole` pictures, for a reason or just so.
    fn made_up(d: &Path, every: u32, whole: u64, why: Option<&'static str>) -> Result<Imported> {
        photos("clip", 1_780_000_000_000, &SOME, every, d, &AtomicBool::new(false), &mut |_, _| {}, &mut |every, f| {
            for n in (0..whole).step_by(every as usize) {
                f(n, 100, Duration::from_millis(n * 33), Rgb { w: 8, h: 8, px: vec![n as u8; 192] })?;
            }
            why.map_or(Ok(()), |w| Err(anyhow::anyhow!(w)))
        })
    }

    #[test]
    fn a_video_that_breaks_off_keeps_its_photos_and_says_how_many() {
        let d = tempfile::tempdir().unwrap();
        let of = |every, whole, why| made_up(d.path(), every, whole, why).map(|i| (i.made, i.wanted));
        assert_eq!(of(1, 100, None).unwrap(), (100, 100));
        assert_eq!(of(3, 100, None).unwrap(), (34, 34));
        // The length is only known roughly.
        assert_eq!(of(1, 95, None).unwrap(), (95, 95));
        assert_eq!(of(1, 40, None).unwrap(), (40, 100));
        assert_eq!(of(5, 40, Some("the card is gone")).unwrap(), (8, 20));
        let sets = std::fs::read_dir(d.path()).unwrap().count();
        assert_eq!(of(1, 2, Some("the card is gone")).unwrap_err().to_string(), "the card is gone");
        assert!(of(1, 0, None).unwrap_err().to_string().contains("No pictures could be read"));
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), sets);
    }

    #[test]
    fn a_video_began_its_length_before_its_file_was_written() {
        let noon = 1_780_000_000_000;
        let from = |noted: Option<i64>| first_ms(noon, noted.map(|s| noon / 1000 + s), 60.0) - noon;
        assert_eq!(from(None), -60_000);
        // Noted when it ended, as phones do, or on a clock two hours ahead.
        assert_eq!((from(Some(0)), from(Some(7140))), (-60_000, -60_000));
        // The file is a copy from the day after.
        assert_eq!(from(Some(-93_000)), -93_000_000);
        // A clock five hours behind UTC, noted as if it were UTC.
        assert_eq!(from(Some(-18_060 - 3)), -60_000);
        // Noted as it began, a little before the length says.
        assert_eq!(from(Some(-63)), -63_000);
    }

    #[test]
    fn folders_left_unfinished_are_cleared_but_not_those_in_use() {
        let d = tempfile::tempdir().unwrap();
        let make = |name: &str| {
            let p = d.path().join(format!("{UNFINISHED}{name}"));
            std::fs::create_dir(&p).unwrap();
            std::fs::write(p.join("IMG_1.jpg"), b"x").unwrap();
            p
        };
        let (left, new, own) = (make("left"), make("new"), d.path().join("unfinished 20260620_220639"));
        std::fs::write(left.join(LOCK), b"").unwrap();
        std::fs::create_dir(&own).unwrap();
        let busy = Making::begin(d.path(), "clip", "20260620_220639").unwrap();
        // The first is gone. The second has no lock, but was touched just now.
        assert!(!left.exists() && new.exists() && own.exists() && busy.dir.exists());
        tidy(d.path());
        assert!(busy.dir.exists());
        let gone = busy.dir.clone();
        drop(busy);
        assert!(!gone.exists());
    }

    /// Windows lets nobody rename a folder while someone reads a file in it.
    #[test]
    fn a_photo_being_looked_at_does_not_stop_its_folder_from_getting_its_name() {
        let d = tempfile::tempdir().unwrap();
        let m = Making::begin(d.path(), "clip", "20260620_220639").unwrap();
        std::fs::write(m.dir.join("IMG_1.jpg"), b"x").unwrap();
        let looked_at = File::open(m.dir.join("IMG_1.jpg")).unwrap();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(looked_at);
        });
        let to = m.finish().unwrap();
        t.join().unwrap();
        assert_eq!(to, d.path().join("clip 20260620_220639"));
        assert_eq!(std::fs::read_dir(&to).unwrap().map(|f| f.unwrap().file_name()).collect::<Vec<_>>(), ["IMG_1.jpg"]);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    }
}
