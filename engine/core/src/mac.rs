//! macOS's own video and sound parts, reached through `mac/media.m`.

use crate::audio::RATE;
use crate::encode::{Codec, Encoder, Spec};
use crate::jpeg::Rgb;
use crate::video_in::{upright, Info};
use crate::yuv::{colours, Hdr, Layout};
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
        pub turn: c_int,
        pub curve: c_int,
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

/// The pictures of one video in a file.
pub struct Reader {
    p: *mut c_void,
    /// Of the pictures as they are stored.
    pub info: Info,
    /// How far they have to be turned to be upright, clockwise in degrees.
    turn: i32,
    hdr: Option<Hdr>,
    tracks: usize,
}

impl Reader {
    /// Video `at` of the file; with `lenses`, of those in it that an Osmo clip keeps its lenses in.
    pub fn open(path: &Path, at: usize, lenses: bool) -> Result<Reader> {
        let (mut w, mut v): (Why, _) = ([0; 256], c::Video::default());
        let p = unsafe { c::otl_mac_reader(name(path)?.as_ptr(), at as c_int, lenses, &mut v, w.as_mut_ptr()) };
        if p.is_null() {
            bail!("{} could not be opened as a video. ({})", path.display(), why(&w));
        }
        let info = Info { frames: v.frames.max(0) as u64, fps: v.fps, w: v.w as u32, h: v.h as u32 };
        Ok(Reader { p, info, turn: v.turn, hdr: Hdr::of(v.curve as u32), tracks: v.tracks as usize })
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

    /// The picture in 4 bytes a point, and whether blue comes first.
    pub fn pixels(&self) -> Result<(Vec<u8>, bool)> {
        let (w, h) = (self.info.w as usize, self.info.h as usize);
        let hdr = self.hdr.map(|kind| Layout::packed(w, h, false, kind));
        let mut px = vec![0u8; hdr.map_or(w * h * 4, |l| l.bytes())];
        if !unsafe { c::otl_mac_copy(self.p, px.as_mut_ptr(), w as c_int, h as c_int) } {
            bail!("A picture of this video could not be read.");
        }
        match hdr {
            Some(l) => Ok((colours::<4>(&px, &l)?, false)),
            None => Ok((px, true)),
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { c::otl_mac_reader_free(self.p) }
    }
}

pub fn info(video: &Path) -> Result<Info> {
    let r = Reader::open(video, 0, false)?;
    Ok(r.info.turned(r.turn))
}

pub fn frames(video: &Path, every: u64, f: &mut dyn FnMut(u64, u64, Duration, Rgb) -> Result<()>) -> Result<()> {
    let mut r = Reader::open(video, 0, false)?;
    let mut n = 0u64;
    while let Some(at) = r.next()? {
        if n % every == 0 {
            let (px, bgra) = r.pixels()?;
            f(n, r.info.frames.max(n + 1), at, upright(r.info.w as usize, r.info.h as usize, &px, bgra, r.turn))?;
        }
        n += 1;
    }
    Ok(())
}

/// Readers for both lens videos of a clip.
pub fn lenses(path: &Path) -> Result<[Reader; 2]> {
    let a = Reader::open(path, 0, true)?;
    if a.tracks < 2 {
        bail!("This clip's lens videos could not be found.");
    }
    let b = Reader::open(path, 1, true)?;
    if (a.info.w, a.info.h) != (b.info.w, b.info.h) {
        bail!("This clip's lens videos differ in size.");
    }
    Ok([a, b])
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
