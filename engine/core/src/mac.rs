//! macOS's own video and sound parts, reached through `mac/media.m`.

use crate::audio::RATE;
use crate::encode::{Codec, Encoder, Spec};
use crate::video_in::Info;
use anyhow::{bail, Result};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

mod c {
    use super::*;
    #[repr(C)]
    #[derive(Default)]
    pub struct Video {
        pub frames: i64,
        pub fps: f64,
        pub w: c_int,
        pub h: c_int,
        pub tracks: c_int,
    }
    extern "C" {
        pub fn otl_mac_writer(path: *const c_char, w: c_int, h: c_int, fps: c_int, hevc: bool, bitrate: c_int, rate: c_int, why: *mut c_char) -> *mut c_void;
        pub fn otl_mac_picture(p: *mut c_void, nv12: *const u8, n: i64, why: *mut c_char) -> bool;
        pub fn otl_mac_sound(p: *mut c_void, pcm: *const i16, count: i64, rate: c_int, why: *mut c_char) -> bool;
        pub fn otl_mac_sound_ends(p: *mut c_void, why: *mut c_char) -> bool;
        pub fn otl_mac_finish(p: *mut c_void, why: *mut c_char) -> bool;
        pub fn otl_mac_writer_free(p: *mut c_void);

        pub fn otl_mac_reader(path: *const c_char, at: c_int, lenses: bool, out: *mut Video, why: *mut c_char) -> *mut c_void;
        pub fn otl_mac_next(p: *mut c_void, at: *mut f64, why: *mut c_char) -> c_int;
        pub fn otl_mac_copy(p: *mut c_void, to: *mut u8, w: c_int, h: c_int) -> bool;
        pub fn otl_mac_reader_free(p: *mut c_void);

        pub fn otl_mac_opus(channels: c_int, frames: c_int) -> *mut c_void;
        pub fn otl_mac_opus_feed(p: *mut c_void, packet: *const u8, size: c_int, out: *mut f32, room: c_int) -> c_int;
        pub fn otl_mac_opus_free(p: *mut c_void);

        pub fn otl_mac_awake() -> *mut c_void;
        pub fn otl_mac_awake_end(p: *mut c_void);

        pub fn otl_mac_out(rate: c_int, room: c_int) -> *mut c_void;
        pub fn otl_mac_ahead(p: *mut c_void) -> f64;
        pub fn otl_mac_play(p: *mut c_void, pcm: *const i16, count: c_int) -> bool;
        pub fn otl_mac_out_free(p: *mut c_void);
    }
}

type Why = [c_char; 256];

fn why(w: &Why) -> String {
    unsafe { CStr::from_ptr(w.as_ptr()) }.to_string_lossy().into_owned()
}

fn name(p: &Path) -> Result<CString> {
    Ok(CString::new(p.as_os_str().as_bytes())?)
}

pub struct Writer(*mut c_void);

impl Writer {
    pub fn open(s: &Spec, path: &Path) -> Result<Writer> {
        let mut w: Why = [0; 256];
        let rate = if s.sound { RATE as c_int } else { 0 };
        let p = unsafe { c::otl_mac_writer(name(path)?.as_ptr(), s.w as c_int, s.h as c_int, s.fps as c_int, s.codec == Codec::Hevc, s.bitrate as c_int, rate, w.as_mut_ptr()) };
        if p.is_null() {
            let kind = if s.codec == Codec::Hevc { "HEVC" } else { "H.264" };
            bail!("This Mac could not start a {kind} video of {} x {} at {}. ({})", s.w, s.h, path.display(), why(&w));
        }
        Ok(Writer(p))
    }
}

fn written(ok: bool, w: &Why) -> Result<()> {
    if !ok {
        bail!("The video could not be written. The disk may be full or disconnected. ({})", why(w));
    }
    Ok(())
}

impl Encoder for Writer {
    fn picture(&mut self, nv12: &[u8], n: u64) -> Result<()> {
        let mut w: Why = [0; 256];
        written(unsafe { c::otl_mac_picture(self.0, nv12.as_ptr(), n as i64, w.as_mut_ptr()) }, &w)
    }
    fn sound(&mut self, pcm: &[i16]) -> Result<()> {
        let mut w: Why = [0; 256];
        written(unsafe { c::otl_mac_sound(self.0, pcm.as_ptr(), pcm.len() as i64 / 2, RATE as c_int, w.as_mut_ptr()) }, &w)
    }
    fn sound_ends(&mut self) -> Result<()> {
        let mut w: Why = [0; 256];
        written(unsafe { c::otl_mac_sound_ends(self.0, w.as_mut_ptr()) }, &w)
    }
    fn finish(self: Box<Self>) -> Result<()> {
        let mut w: Why = [0; 256];
        written(unsafe { c::otl_mac_finish(self.0, w.as_mut_ptr()) }, &w)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        unsafe { c::otl_mac_writer_free(self.0) }
    }
}

/// The pictures of one video in a file, as BGRA.
pub struct Reader {
    p: *mut c_void,
    pub info: Info,
    pub tracks: usize,
}

impl Reader {
    /// Video `at` of the file; with `lenses`, of those in it that an Osmo clip keeps its lenses in.
    pub fn open(path: &Path, at: usize, lenses: bool) -> Result<Reader> {
        let (mut w, mut v): (Why, _) = ([0; 256], c::Video::default());
        let p = unsafe { c::otl_mac_reader(name(path)?.as_ptr(), at as c_int, lenses, &mut v, w.as_mut_ptr()) };
        if p.is_null() {
            bail!("{} could not be opened as a video. ({})", path.display(), why(&w));
        }
        Ok(Reader { p, info: Info { frames: v.frames.max(0) as u64, fps: v.fps, w: v.w as u32, h: v.h as u32 }, tracks: v.tracks as usize })
    }

    /// Goes to the next picture and says its time.
    pub fn next(&mut self) -> Result<Option<Duration>> {
        let (mut w, mut at): (Why, f64) = ([0; 256], 0.0);
        match unsafe { c::otl_mac_next(self.p, &mut at, w.as_mut_ptr()) } {
            1 => Ok(Some(Duration::from_secs_f64(if at.is_finite() { at.max(0.0) } else { 0.0 }))),
            0 => Ok(None),
            _ => bail!("This video's pictures could not be read. ({})", why(&w)),
        }
    }

    pub fn copy(&self) -> Result<Vec<u8>> {
        let mut px = vec![0u8; self.info.w as usize * self.info.h as usize * 4];
        if !unsafe { c::otl_mac_copy(self.p, px.as_mut_ptr(), self.info.w as c_int, self.info.h as c_int) } {
            bail!("A picture of this video could not be read.");
        }
        Ok(px)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { c::otl_mac_reader_free(self.p) }
    }
}

pub fn info(video: &Path) -> Result<Info> {
    Ok(Reader::open(video, 0, false)?.info)
}

pub fn frames(video: &Path, f: &mut dyn FnMut(u64, u64, Duration, &crate::jpeg::Rgb) -> Result<()>) -> Result<()> {
    let mut r = Reader::open(video, 0, false)?;
    let mut n = 0u64;
    while let Some(at) = r.next()? {
        let px = r.copy()?.as_chunks::<4>().0.iter().flat_map(|c| [c[2], c[1], c[0]]).collect();
        f(n, r.info.frames.max(n + 1), at, &crate::jpeg::Rgb { w: r.info.w as usize, h: r.info.h as usize, px })?;
        n += 1;
    }
    Ok(())
}

/// Both lens videos of a clip in step: `f` gets the number, the size and the two pictures as BGRA.
pub fn pairs(path: &Path, every: u64, f: &mut dyn FnMut(u64, (u32, u32), [Vec<u8>; 2]) -> Result<bool>) -> Result<()> {
    let every = every.max(1);
    let mut a = Reader::open(path, 0, true)?;
    if a.tracks < 2 {
        bail!("This clip's lens videos could not be found.");
    }
    let mut b = Reader::open(path, 1, true)?;
    let size = (a.info.w, a.info.h);
    if size != (b.info.w, b.info.h) {
        bail!("This clip's lens videos differ in size.");
    }
    let mut n = 0;
    while let (Some(_), Some(_)) = (a.next()?, b.next()?) {
        if n % every == 0 && !f(n, size, [a.copy()?, b.copy()?])? {
            break;
        }
        n += 1;
    }
    Ok(())
}

pub struct Opus {
    /// Made for the length of the first packet.
    p: *mut c_void,
    channels: usize,
    made: Vec<f32>,
}

impl Opus {
    pub fn new(channels: usize) -> Opus {
        Opus { p: std::ptr::null_mut(), channels, made: vec![] }
    }
    pub fn feed(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<()> {
        let long = crate::opus::samples(packet);
        if packet.is_empty() || long == 0 {
            return Ok(());
        }
        if self.p.is_null() {
            self.p = unsafe { c::otl_mac_opus(self.channels as c_int, long as c_int) };
            if self.p.is_null() {
                bail!("This Mac has no part for Opus sound. MP3, M4A, FLAC and WAV work.");
            }
        }
        // The longest packet holds 120 ms.
        self.made.resize(5760 * self.channels, 0.0);
        let n = unsafe { c::otl_mac_opus_feed(self.p, packet.as_ptr(), packet.len() as c_int, self.made.as_mut_ptr(), 5760) };
        out.extend(&self.made[..n.max(0) as usize * self.channels]);
        Ok(())
    }
}

impl Drop for Opus {
    fn drop(&mut self) {
        if !self.p.is_null() {
            unsafe { c::otl_mac_opus_free(self.p) }
        }
    }
}

/// The Mac stays awake, and works at full speed, for as long as this is kept.
pub struct Activity(*mut c_void);

impl Activity {
    pub fn begin() -> Activity {
        Activity(unsafe { c::otl_mac_awake() })
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        unsafe { c::otl_mac_awake_end(self.0) }
    }
}

/// The Mac's speakers, stereo at 48 kHz.
pub struct Out(*mut c_void);

/// Sound pairs in one part of what is queued.
const ROOM: usize = 480;

impl Out {
    pub fn open() -> Result<Out> {
        let p = unsafe { c::otl_mac_out(RATE as c_int, ROOM as c_int) };
        if p.is_null() {
            bail!("this Mac gave no sound");
        }
        Ok(Out(p))
    }

    /// Seconds until sound written now is heard.
    pub fn ahead(&self) -> f64 {
        let pairs = unsafe { c::otl_mac_ahead(self.0) };
        pairs / RATE as f64
    }

    /// Waits until there is room.
    pub fn write(&mut self, b: &[i16]) -> Result<()> {
        for b in b.chunks(ROOM * 2) {
            if !unsafe { c::otl_mac_play(self.0, b.as_ptr(), b.len() as c_int / 2) } {
                bail!("this Mac's sound stopped");
            }
        }
        Ok(())
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        unsafe { c::otl_mac_out_free(self.0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clip is made up: one video gets brighter, the other darker.
    #[test]
    fn both_lens_videos_are_read_in_step() {
        let d = tempfile::tempdir().unwrap();
        // macOS does not know this ending by itself.
        let p = d.path().join("two.OSV");
        std::fs::write(&p, include_bytes!("../testdata/two_lenses.mp4")).unwrap();
        let mut seen = vec![];
        pairs(&p, 3, &mut |n, size, [a, b]| {
            assert_eq!((size, a.len(), b.len()), ((256, 256), 256 * 256 * 4, 256 * 256 * 4));
            seen.push((n, a[0] as i32, b[0] as i32));
            Ok(true)
        })
        .unwrap();
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 3, 6, 9]);
        assert!(seen.windows(2).all(|w| w[1].1 > w[0].1 + 15 && w[1].2 < w[0].2 - 15), "{seen:?}");
        let mut n = 0;
        pairs(&p, 1, &mut |_, _, _| { n += 1; Ok(n < 2) }).unwrap();
        assert_eq!(n, 2);
    }
}
