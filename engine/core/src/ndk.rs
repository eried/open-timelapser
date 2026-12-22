//! Android's own video parts, through its C interface: reading, decoding, coding and writing.

use crate::audio::RATE;
use crate::encode::{Codec, Encoder, Spec};
use crate::video_in::Info;
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

#[allow(non_snake_case)]
mod c {
    use super::*;
    pub enum Format {}
    pub enum MediaCodec {}
    pub enum Muxer {}
    pub enum Extractor {}
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Info {
        pub offset: i32,
        pub size: i32,
        pub time_us: i64,
        pub flags: u32,
    }
    #[link(name = "mediandk")]
    extern "C" {
        pub fn AMediaFormat_new() -> *mut Format;
        pub fn AMediaFormat_delete(f: *mut Format) -> i32;
        pub fn AMediaFormat_setInt32(f: *mut Format, k: *const c_char, v: i32);
        pub fn AMediaFormat_setString(f: *mut Format, k: *const c_char, v: *const c_char);
        pub fn AMediaFormat_setBuffer(f: *mut Format, k: *const c_char, b: *const c_void, size: usize);
        pub fn AMediaFormat_getInt32(f: *mut Format, k: *const c_char, v: *mut i32) -> bool;
        pub fn AMediaFormat_getInt64(f: *mut Format, k: *const c_char, v: *mut i64) -> bool;
        pub fn AMediaFormat_getFloat(f: *mut Format, k: *const c_char, v: *mut f32) -> bool;
        pub fn AMediaFormat_getString(f: *mut Format, k: *const c_char, v: *mut *const c_char) -> bool;
        pub fn AMediaFormat_getRect(f: *mut Format, k: *const c_char, l: *mut i32, t: *mut i32, r: *mut i32, b: *mut i32) -> bool;

        pub fn AMediaCodec_createEncoderByType(mime: *const c_char) -> *mut MediaCodec;
        pub fn AMediaCodec_createDecoderByType(mime: *const c_char) -> *mut MediaCodec;
        pub fn AMediaCodec_delete(c: *mut MediaCodec) -> i32;
        pub fn AMediaCodec_configure(c: *mut MediaCodec, f: *const Format, window: *mut c_void, crypto: *mut c_void, flags: u32) -> i32;
        pub fn AMediaCodec_start(c: *mut MediaCodec) -> i32;
        pub fn AMediaCodec_stop(c: *mut MediaCodec) -> i32;
        pub fn AMediaCodec_getInputBuffer(c: *mut MediaCodec, i: usize, size: *mut usize) -> *mut u8;
        pub fn AMediaCodec_getOutputBuffer(c: *mut MediaCodec, i: usize, size: *mut usize) -> *mut u8;
        pub fn AMediaCodec_dequeueInputBuffer(c: *mut MediaCodec, wait_us: i64) -> isize;
        pub fn AMediaCodec_queueInputBuffer(c: *mut MediaCodec, i: usize, offset: isize, size: usize, time_us: u64, flags: u32) -> i32;
        pub fn AMediaCodec_dequeueOutputBuffer(c: *mut MediaCodec, info: *mut Info, wait_us: i64) -> isize;
        pub fn AMediaCodec_getOutputFormat(c: *mut MediaCodec) -> *mut Format;
        pub fn AMediaCodec_getInputFormat(c: *mut MediaCodec) -> *mut Format;
        pub fn AMediaCodec_releaseOutputBuffer(c: *mut MediaCodec, i: usize, render: bool) -> i32;

        pub fn AMediaMuxer_new(fd: i32, kind: i32) -> *mut Muxer;
        pub fn AMediaMuxer_delete(m: *mut Muxer) -> i32;
        pub fn AMediaMuxer_addTrack(m: *mut Muxer, f: *const Format) -> isize;
        pub fn AMediaMuxer_start(m: *mut Muxer) -> i32;
        pub fn AMediaMuxer_stop(m: *mut Muxer) -> i32;
        pub fn AMediaMuxer_writeSampleData(m: *mut Muxer, track: usize, data: *const u8, info: *const Info) -> i32;

        pub fn AMediaExtractor_new() -> *mut Extractor;
        pub fn AMediaExtractor_delete(e: *mut Extractor) -> i32;
        pub fn AMediaExtractor_setDataSourceFd(e: *mut Extractor, fd: i32, offset: i64, len: i64) -> i32;
        pub fn AMediaExtractor_getTrackCount(e: *mut Extractor) -> usize;
        pub fn AMediaExtractor_getTrackFormat(e: *mut Extractor, i: usize) -> *mut Format;
        pub fn AMediaExtractor_selectTrack(e: *mut Extractor, i: usize) -> i32;
        pub fn AMediaExtractor_readSampleData(e: *mut Extractor, to: *mut u8, room: usize) -> isize;
        pub fn AMediaExtractor_getSampleTime(e: *mut Extractor) -> i64;
        pub fn AMediaExtractor_seekTo(e: *mut Extractor, at_us: i64, how: i32) -> i32;
        pub fn AMediaExtractor_advance(e: *mut Extractor) -> bool;
    }
    pub const TRY_AGAIN: isize = -1;
    pub const NEW_FORMAT: isize = -2;
    pub const NEW_BUFFERS: isize = -3;
    pub const CONFIG: u32 = 2;
    pub const END: u32 = 4;
    pub const ENCODE: u32 = 1;
}

const NV12: i32 = 21;
const PLANAR: i32 = 19;
const P010: i32 = 54;
const FLEXIBLE: i32 = 0x7F42_0888;
/// A coder that says nothing for this long has hung.
const HUNG: Duration = Duration::from_secs(20);

/// An app has threads that answer the video service. A program from the command line has to ask
/// for them, or it waits forever; asking twice does nothing.
fn answer() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let lib = libc::dlopen(c"libbinder_ndk.so".as_ptr(), libc::RTLD_NOW);
        if !lib.is_null() {
            let begin = libc::dlsym(lib, c"ABinderProcess_startThreadPool".as_ptr());
            if !begin.is_null() {
                std::mem::transmute::<*mut c_void, extern "C" fn()>(begin)();
            }
        }
    });
}

fn cs(s: &str) -> CString {
    CString::new(s).unwrap()
}

struct Format(*mut c::Format);
impl Format {
    fn new(mime: &str) -> Format {
        let f = Format(unsafe { c::AMediaFormat_new() });
        unsafe { c::AMediaFormat_setString(f.0, cs("mime").as_ptr(), cs(mime).as_ptr()) };
        f
    }
    fn set(self, k: &str, v: i32) -> Format {
        unsafe { c::AMediaFormat_setInt32(self.0, cs(k).as_ptr(), v) };
        self
    }
    fn int(&self, k: &str) -> Option<i32> {
        let mut v = 0;
        unsafe { c::AMediaFormat_getInt32(self.0, cs(k).as_ptr(), &mut v) }.then_some(v)
    }
    fn long(&self, k: &str) -> Option<i64> {
        let mut v = 0;
        unsafe { c::AMediaFormat_getInt64(self.0, cs(k).as_ptr(), &mut v) }.then_some(v)
    }
    /// Some systems keep the frame rate as a whole number, others not.
    fn rate(&self) -> Option<f64> {
        let mut v = 0.0;
        let k = cs("frame-rate");
        let float = unsafe { c::AMediaFormat_getFloat(self.0, k.as_ptr(), &mut v) }.then_some(v as f64);
        float.or_else(|| self.int("frame-rate").map(|v| v as f64)).filter(|v| *v > 0.0)
    }
    fn mime(&self) -> String {
        let mut p = std::ptr::null();
        if unsafe { c::AMediaFormat_getString(self.0, cs("mime").as_ptr(), &mut p) } && !p.is_null() {
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        } else {
            String::new()
        }
    }
    /// Left, top, right and bottom of what is shown, the last two included.
    fn crop(&self) -> Option<[i32; 4]> {
        let mut r = [0; 4];
        let [left, top, right, bottom] = &mut r;
        unsafe { c::AMediaFormat_getRect(self.0, cs("crop").as_ptr(), left, top, right, bottom) }.then_some(r)
    }
}
impl Drop for Format {
    fn drop(&mut self) {
        unsafe { c::AMediaFormat_delete(self.0) };
    }
}

struct Coder(*mut c::MediaCodec);
impl Coder {
    fn begin(p: *mut c::MediaCodec, f: &Format, flags: u32) -> Result<Coder> {
        if p.is_null() {
            bail!("this phone has no part for {}", f.mime());
        }
        let me = Coder(p);
        let r = unsafe { c::AMediaCodec_configure(p, f.0, std::ptr::null_mut(), std::ptr::null_mut(), flags) };
        if r != 0 {
            bail!("setting up {} gave {r}", f.mime());
        }
        let r = unsafe { c::AMediaCodec_start(p) };
        if r != 0 {
            bail!("starting {} gave {r}", f.mime());
        }
        Ok(me)
    }

    /// A free input buffer, if one turns up in time.
    #[allow(clippy::mut_from_ref)]
    fn room(&self, wait_us: i64) -> Result<Option<(usize, &mut [u8])>> {
        let i = unsafe { c::AMediaCodec_dequeueInputBuffer(self.0, wait_us) };
        if i == c::TRY_AGAIN {
            return Ok(None);
        }
        if i < 0 {
            bail!("the video part stopped ({i})");
        }
        let mut n = 0;
        let p = unsafe { c::AMediaCodec_getInputBuffer(self.0, i as usize, &mut n) };
        if p.is_null() {
            bail!("the video part gave no room");
        }
        Ok(Some((i as usize, unsafe { std::slice::from_raw_parts_mut(p, n) })))
    }

    fn send(&self, i: usize, size: usize, at_us: i64, flags: u32) -> Result<()> {
        let r = unsafe { c::AMediaCodec_queueInputBuffer(self.0, i, 0, size, at_us.max(0) as u64, flags) };
        if r != 0 {
            bail!("the video part refused a picture ({r})");
        }
        Ok(())
    }
}
impl Drop for Coder {
    fn drop(&mut self) {
        unsafe {
            c::AMediaCodec_stop(self.0);
            c::AMediaCodec_delete(self.0);
        }
    }
}

// ---- Opus sound ----

/// The decoder, the time of the next packet, and whether the last sound has come out.
pub struct Opus(Coder, u64, bool);
impl Opus {
    pub fn new(head: &[u8], channels: usize) -> Result<Opus> {
        answer();
        let f = Format::new("audio/opus").set("sample-rate", RATE as i32).set("channel-count", channels as i32);
        // How much to skip at the start, and to listen in before a jump, in billionths of a second.
        let skip = u16::from_le_bytes([head[10], head[11]]) as i64 * 1_000_000_000 / RATE as i64;
        for (k, v) in [("csd-0", head.to_vec()), ("csd-1", skip.to_le_bytes().to_vec()), ("csd-2", 80_000_000i64.to_le_bytes().to_vec())] {
            unsafe { c::AMediaFormat_setBuffer(f.0, cs(k).as_ptr(), v.as_ptr() as *const c_void, v.len()) };
        }
        let p = unsafe { c::AMediaCodec_createDecoderByType(cs("audio/opus").as_ptr()) };
        Ok(Opus(Coder::begin(p, &f, 0).context("This phone has no part for Opus sound. MP3, M4A, FLAC and WAV work.")?, 0, false))
    }

    /// Takes what is ready.
    fn empty(&mut self, wait_us: i64, out: &mut Vec<f32>) -> Result<()> {
        while !self.2 {
            let mut info = c::Info::default();
            let i = unsafe { c::AMediaCodec_dequeueOutputBuffer(self.0 .0, &mut info, wait_us) };
            match i {
                c::TRY_AGAIN => return Ok(()),
                c::NEW_FORMAT | c::NEW_BUFFERS => continue,
                i if i < 0 => bail!("The song could not be read ({i})."),
                _ => {}
            }
            unsafe {
                let mut n = 0;
                let p = c::AMediaCodec_getOutputBuffer(self.0 .0, i as usize, &mut n);
                if !p.is_null() && info.size > 0 {
                    let b = std::slice::from_raw_parts(p.add(info.offset as usize), info.size as usize);
                    out.extend(b.as_chunks::<2>().0.iter().map(|v| i16::from_le_bytes(*v) as f32 / 32768.0));
                }
                c::AMediaCodec_releaseOutputBuffer(self.0 .0, i as usize, false);
            }
            self.2 = info.flags & c::END != 0;
        }
        Ok(())
    }

    fn send(&mut self, packet: &[u8], flags: u32, out: &mut Vec<f32>) -> Result<()> {
        let since = Instant::now();
        loop {
            if let Some((i, b)) = self.0.room(2_000)? {
                let n = packet.len().min(b.len());
                b[..n].copy_from_slice(&packet[..n]);
                self.0.send(i, n, self.1 as i64, flags)?;
                self.1 += 20_000;
                self.empty(0, out)?;
                return Ok(());
            }
            self.empty(2_000, out)?;
            if since.elapsed() > HUNG {
                bail!("The song could not be read.");
            }
        }
    }

    pub fn feed(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<()> {
        self.send(packet, 0, out)
    }

    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<()> {
        self.send(&[], c::END, out)?;
        let since = Instant::now();
        while !self.2 {
            self.empty(10_000, out)?;
            if since.elapsed() > HUNG {
                bail!("The song could not be read.");
            }
        }
        Ok(())
    }
}

// ---- Saving ----

/// One coded stream on its way into the file.
struct Lane {
    coder: Coder,
    track: Option<usize>,
    ended: bool,
}

pub struct Writer {
    video: Lane,
    sound: Option<Lane>,
    mux: *mut c::Muxer,
    file: File,
    running: bool,
    /// Coded before every stream had told its format.
    held: Vec<(usize, Vec<u8>, c::Info)>,
    w: usize,
    h: usize,
    stride: usize,
    rows: usize,
    planar: bool,
    fps: u64,
    /// Sound pairs sent.
    sent: u64,
}

fn video_format(s: &Spec, colour: i32) -> Format {
    Format::new(if s.codec == Codec::Hevc { "video/hevc" } else { "video/avc" })
        .set("width", s.w as i32)
        .set("height", s.h as i32)
        .set("color-format", colour)
        .set("bitrate", s.bitrate as i32)
        .set("bitrate-mode", 1)
        .set("frame-rate", s.fps as i32)
        .set("i-frame-interval", 2)
        // BT.709 in limited range, as on every platform.
        .set("color-standard", 1)
        .set("color-transfer", 3)
        .set("color-range", 2)
        // Not live: take the time that is needed.
        .set("priority", 1)
}

fn encoder(f: &Format) -> Result<Coder> {
    Coder::begin(unsafe { c::AMediaCodec_createEncoderByType(cs(&f.mime()).as_ptr()) }, f, c::ENCODE)
}

fn video_encoder(s: &Spec) -> Result<Coder> {
    answer();
    encoder(&video_format(s, NV12)).or_else(|_| encoder(&video_format(s, FLEXIBLE)))
}

/// The same video, made smaller if it is larger than this phone can save.
pub fn fitting(s: Spec) -> Spec {
    let long = s.w.max(s.h);
    let smaller = |to: u32| {
        let k = |v: u32| (v as u64 * to as u64 / long as u64) as u32 & !1;
        let (w, h) = (k(s.w), k(s.h));
        Spec { w, h, bitrate: (s.bitrate as u64 * (w as u64 * h as u64) / (s.w as u64 * s.h as u64)) as u32, ..s }
    };
    let tries = std::iter::once(s).chain([4096, 3840, 2560, 1920].into_iter().filter(|to| *to < long).map(smaller));
    // With none that works, the first one says why.
    tries.into_iter().find(|t| video_encoder(t).is_ok()).unwrap_or(s)
}

impl Writer {
    pub fn open(s: &Spec, path: &Path) -> Result<Writer> {
        let name = if s.codec == Codec::Hevc { "HEVC" } else { "H.264" };
        let coder = video_encoder(s).with_context(|| format!("This phone can't save {name} video of {} x {}.", s.w, s.h))?;
        let given = Format(unsafe { c::AMediaCodec_getInputFormat(coder.0) });
        let at_least = |k: &str, v: u32| given.int(k).filter(|g| *g >= v as i32).unwrap_or(v as i32) as usize;
        let (stride, rows) = (at_least("stride", s.w), at_least("slice-height", s.h));
        let planar = given.int("color-format") == Some(PLANAR);
        let sound = if s.sound {
            let f = Format::new("audio/mp4a-latm").set("sample-rate", RATE as i32).set("channel-count", 2).set("bitrate", 192_000).set("aac-profile", 2).set("max-input-size", 16_384);
            Some(Lane { coder: encoder(&f).context("This phone can't save the music.")?, track: None, ended: false })
        } else {
            None
        };
        let file = File::options().read(true).write(true).create(true).truncate(true).open(path).with_context(|| format!("The video could not be created at {}.", path.display()))?;
        let mux = unsafe { c::AMediaMuxer_new(file.as_raw_fd(), 0) };
        if mux.is_null() {
            bail!("The video could not be created at {}.", path.display());
        }
        Ok(Writer {
            video: Lane { coder, track: None, ended: false },
            sound,
            mux,
            file,
            running: false,
            held: vec![],
            w: s.w as usize,
            h: s.h as usize,
            stride,
            rows,
            planar,
            fps: s.fps as u64,
            sent: 0,
        })
    }

    /// Moves whatever is coded into the file, waiting a little for the first piece. Says
    /// whether there was any.
    fn drain(&mut self, sound: bool, wait_us: i64) -> Result<bool> {
        let mut any = false;
        loop {
            let lane = match if sound { self.sound.as_mut() } else { Some(&mut self.video) } {
                Some(l) if !l.ended => l,
                _ => return Ok(any),
            };
            let mut info = c::Info::default();
            let i = unsafe { c::AMediaCodec_dequeueOutputBuffer(lane.coder.0, &mut info, if any { 0 } else { wait_us }) };
            match i {
                c::TRY_AGAIN => return Ok(any),
                c::NEW_BUFFERS => {}
                c::NEW_FORMAT => {
                    any = true;
                    let f = Format(unsafe { c::AMediaCodec_getOutputFormat(lane.coder.0) });
                    let t = unsafe { c::AMediaMuxer_addTrack(self.mux, f.0) };
                    if t < 0 {
                        bail!("the video file refused a stream ({t})");
                    }
                    lane.track = Some(t as usize);
                    self.begin()?;
                }
                i if i < 0 => bail!("the encoder stopped ({i})"),
                i => {
                    any = true;
                    let (track, coder) = (lane.track, lane.coder.0);
                    lane.ended = info.flags & c::END != 0;
                    let mut n = 0;
                    let p = unsafe { c::AMediaCodec_getOutputBuffer(coder, i as usize, &mut n) };
                    // The set-up bytes already came with the format.
                    let r = if info.size > 0 && info.flags & c::CONFIG == 0 && !p.is_null() {
                        let b = unsafe { std::slice::from_raw_parts(p.add(info.offset as usize), info.size as usize) };
                        self.keep(track, b, c::Info { offset: 0, ..info })
                    } else {
                        Ok(())
                    };
                    unsafe { c::AMediaCodec_releaseOutputBuffer(coder, i as usize, false) };
                    r?;
                }
            }
        }
    }

    /// The file starts once every stream has told its format.
    fn begin(&mut self) -> Result<()> {
        if self.video.track.is_none() || self.sound.as_ref().is_some_and(|s| s.track.is_none()) {
            return Ok(());
        }
        let r = unsafe { c::AMediaMuxer_start(self.mux) };
        if r != 0 {
            bail!("the video file could not be started ({r})");
        }
        self.running = true;
        for (t, b, i) in std::mem::take(&mut self.held) {
            self.put(t, &b, &i)?;
        }
        Ok(())
    }

    fn keep(&mut self, track: Option<usize>, b: &[u8], i: c::Info) -> Result<()> {
        let t = track.context("the encoder skipped its format")?;
        if self.running {
            return self.put(t, b, &i);
        }
        self.held.push((t, b.to_vec(), i));
        Ok(())
    }

    fn put(&self, track: usize, b: &[u8], i: &c::Info) -> Result<()> {
        if unsafe { c::AMediaMuxer_writeSampleData(self.mux, track, b.as_ptr(), i) } != 0 {
            bail!("The video could not be written. The phone may be full.");
        }
        Ok(())
    }

    /// Sends one buffer to a coder, emptying both while there is no room.
    fn feed(&mut self, sound: bool, at_us: i64, flags: u32, fill: &mut dyn FnMut(&mut [u8]) -> Result<usize>) -> Result<()> {
        let mut since = Instant::now();
        loop {
            let coder = if sound { &self.sound.as_ref().context("no sound")?.coder } else { &self.video.coder };
            if let Some((i, b)) = coder.room(2_000)? {
                let n = fill(b)?;
                return coder.send(i, n, at_us, flags);
            }
            let any = self.drain(false, 2_000)? | self.drain(true, 0)?;
            if any {
                since = Instant::now();
            } else if since.elapsed() > HUNG {
                bail!("the encoder stopped answering");
            }
        }
    }
}

impl Encoder for Writer {
    fn picture(&mut self, nv12: &[u8], n: u64) -> Result<()> {
        let (w, h, stride, rows, planar) = (self.w, self.h, self.stride, self.rows, self.planar);
        self.feed(false, (n * 1_000_000 / self.fps) as i64, 0, &mut |b| {
            let (y, uv) = nv12.split_at(w * h);
            let need = if planar { stride * rows * 3 / 2 } else { stride * rows + stride * (h / 2 - 1) + w };
            if b.len() < need {
                bail!("the encoder's room is too small");
            }
            for (k, r) in y.chunks_exact(w).enumerate() {
                b[k * stride..k * stride + w].copy_from_slice(r);
            }
            let at = stride * rows;
            for (k, r) in uv.chunks_exact(w).enumerate() {
                if planar {
                    let (u, v) = (at + k * stride / 2, at + at / 4 + k * stride / 2);
                    for (x, p) in r.chunks_exact(2).enumerate() {
                        b[u + x] = p[0];
                        b[v + x] = p[1];
                    }
                } else {
                    b[at + k * stride..at + k * stride + w].copy_from_slice(r);
                }
            }
            Ok(need)
        })?;
        self.drain(false, 0)?;
        Ok(())
    }

    fn sound(&mut self, pcm: &[i16]) -> Result<()> {
        let mut bytes: &[u8] = bytemuck::cast_slice(pcm);
        while !bytes.is_empty() {
            let at = (self.sent * 1_000_000 / RATE as u64) as i64;
            let mut n = 0;
            self.feed(true, at, 0, &mut |b| {
                n = bytes.len().min(b.len()) & !3;
                b[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            })?;
            if n == 0 {
                bail!("the encoder's room is too small");
            }
            bytes = &bytes[n..];
            self.sent += n as u64 / 4;
        }
        self.drain(true, 0)?;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<()> {
        self.feed(false, 0, c::END, &mut |_| Ok(0))?;
        if self.sound.is_some() {
            let at = (self.sent * 1_000_000 / RATE as u64) as i64;
            self.feed(true, at, c::END, &mut |_| Ok(0))?;
        }
        let mut since = Instant::now();
        while !self.video.ended || self.sound.as_ref().is_some_and(|s| !s.ended) {
            if self.drain(false, 5_000)? | self.drain(true, 5_000)? {
                since = Instant::now();
            } else if since.elapsed() > HUNG {
                bail!("the encoder stopped answering");
            }
        }
        if unsafe { c::AMediaMuxer_stop(self.mux) } != 0 {
            bail!("The video could not be finished. The phone may be full.");
        }
        self.file.sync_all().context("The video could not be finished. The phone may be full.")
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        unsafe { c::AMediaMuxer_delete(self.mux) };
    }
}

// ---- Reading ----

/// The file stays open as long as the system reads from it.
struct Extractor(*mut c::Extractor, File);
impl Extractor {
    fn open(path: &Path) -> Result<Extractor> {
        answer();
        let f = File::open(path).with_context(|| format!("{} could not be opened as a video.", path.display()))?;
        let len = f.metadata()?.len() as i64;
        let e = Extractor(unsafe { c::AMediaExtractor_new() }, f);
        if unsafe { c::AMediaExtractor_setDataSourceFd(e.0, e.1.as_raw_fd(), 0, len) } != 0 {
            bail!("{} could not be opened as a video.", path.display());
        }
        Ok(e)
    }
    fn formats(&self) -> Vec<Format> {
        (0..unsafe { c::AMediaExtractor_getTrackCount(self.0) }).map(|i| Format(unsafe { c::AMediaExtractor_getTrackFormat(self.0, i) })).collect()
    }
}
impl Drop for Extractor {
    fn drop(&mut self) {
        unsafe { c::AMediaExtractor_delete(self.0) };
    }
}

/// The places of the streams coded as `mime`.
pub fn streams(path: &Path, mime: &str) -> Result<Vec<usize>> {
    Ok(Extractor::open(path)?.formats().iter().enumerate().filter(|(_, f)| f.mime() == mime).map(|(i, _)| i).collect())
}

/// When each picture of a stream is shown, in order.
pub fn times(path: &Path, stream: usize) -> Result<Vec<Duration>> {
    let e = Extractor::open(path)?;
    let mut v = vec![];
    unsafe {
        c::AMediaExtractor_selectTrack(e.0, stream);
        loop {
            let t = c::AMediaExtractor_getSampleTime(e.0);
            if t < 0 {
                break;
            }
            v.push(Duration::from_micros(t as u64));
            c::AMediaExtractor_advance(e.0);
        }
    }
    v.sort();
    Ok(v)
}

/// A picture as red, green, blue and a spare byte per pixel.
pub struct Picture {
    pub n: u64,
    pub at: Duration,
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

/// One video stream, read picture by picture.
pub struct Reader {
    coder: Coder,
    from: Extractor,
    out: Option<Layout>,
    /// Everything was handed to the decoder.
    fed: bool,
    ended: bool,
    n: u64,
    pub info: Info,
}

/// How a decoded picture lies in memory.
#[derive(Clone, Copy, Debug)]
struct Layout {
    w: usize,
    h: usize,
    left: usize,
    top: usize,
    /// Bytes per row.
    stride: usize,
    rows: usize,
    kind: i32,
    /// 1: BT.709, 2 and 4: BT.601, 6: BT.2020.
    standard: i32,
    full: bool,
}

impl Reader {
    /// Stream `at`, or the first video.
    pub fn open(path: &Path, at: Option<usize>) -> Result<Reader> {
        let from = Extractor::open(path)?;
        let formats = from.formats();
        let at = at.or_else(|| formats.iter().position(|f| f.mime().starts_with("video/"))).with_context(|| format!("{} holds no video.", path.display()))?;
        let f = &formats[at];
        let long = f.long("durationUs").unwrap_or(0) as f64 / 1e6;
        unsafe { c::AMediaExtractor_selectTrack(from.0, at) };
        let fps = f.rate().unwrap_or(30.0);
        let info = Info { frames: (long * fps).round() as u64, fps, w: f.int("width").unwrap_or(0) as u32, h: f.int("height").unwrap_or(0) as u32 };
        let mime = cs(&f.mime());
        let mut last = None;
        // Not played, only read: no part of the phone has to be held ready to keep up with it.
        for (k, v) in [("priority", 1), ("operating-rate", 5), ("frame-rate", 5)] {
            unsafe { c::AMediaFormat_setInt32(f.0, cs(k).as_ptr(), v) };
        }
        // 10-bit video comes out as 8-bit where the phone can do that itself.
        for colour in [FLEXIBLE, P010] {
            unsafe { c::AMediaFormat_setInt32(f.0, cs("color-format").as_ptr(), colour) };
            match Coder::begin(unsafe { c::AMediaCodec_createDecoderByType(mime.as_ptr()) }, f, 0) {
                Ok(coder) => return Ok(Reader { coder, from, out: None, fed: false, ended: false, n: 0, info }),
                Err(e) => {
                    last.get_or_insert(e);
                }
            }
        }
        Err(last.unwrap()).context("This phone can't read this video's pictures.")
    }

    /// Goes to the last picture at or before this time that needs no others, before any is read.
    pub fn seek(&mut self, at: Duration) {
        unsafe { c::AMediaExtractor_seekTo(self.from.0, at.as_micros() as i64, 0) };
    }

    /// Fills the decoder's free input buffers.
    fn feed(&mut self) -> Result<()> {
        while !self.fed {
            let Some((i, b)) = self.coder.room(0)? else { return Ok(()) };
            let n = unsafe { c::AMediaExtractor_readSampleData(self.from.0, b.as_mut_ptr(), b.len()) };
            if n < 0 {
                self.fed = true;
                self.coder.send(i, 0, 0, c::END)?;
            } else {
                let at = unsafe { c::AMediaExtractor_getSampleTime(self.from.0) };
                self.coder.send(i, n as usize, at, 0)?;
                unsafe { c::AMediaExtractor_advance(self.from.0) };
            }
        }
        Ok(())
    }

    fn layout(&self) -> Layout {
        let f = Format(unsafe { c::AMediaCodec_getOutputFormat(self.coder.0) });
        let (w, h) = (f.int("width").unwrap_or(self.info.w as i32), f.int("height").unwrap_or(self.info.h as i32));
        let [left, top, right, bottom] = f.crop().unwrap_or([0, 0, w - 1, h - 1]);
        let kind = f.int("color-format").unwrap_or(NV12);
        let given = |k: &str, or: i32| f.int(k).filter(|v| *v > 0).unwrap_or(or) as usize;
        Layout {
            w: (right - left + 1) as usize,
            h: (bottom - top + 1) as usize,
            left: left as usize,
            top: top as usize,
            stride: given("stride", if kind == P010 { w * 2 } else { w }),
            rows: given("slice-height", h),
            kind,
            standard: f.int("color-standard").unwrap_or(if h >= 720 { 1 } else { 4 }),
            full: f.int("color-range") == Some(1),
        }
    }

    /// The next picture that `keep` wants, going by its number (counted from where reading
    /// began) and its time. The others are only passed over.
    pub fn next(&mut self, keep: &dyn Fn(u64, Duration) -> bool) -> Result<Option<Picture>> {
        let mut since = Instant::now();
        while !self.ended {
            self.feed()?;
            let mut info = c::Info::default();
            let i = unsafe { c::AMediaCodec_dequeueOutputBuffer(self.coder.0, &mut info, 5_000) };
            match i {
                c::TRY_AGAIN if since.elapsed() > HUNG => bail!("The phone stopped reading this video."),
                c::TRY_AGAIN => continue,
                c::NEW_FORMAT => self.out = Some(self.layout()),
                c::NEW_BUFFERS => {}
                i if i < 0 => bail!("The phone stopped reading this video ({i})."),
                i => {
                    self.ended = info.flags & c::END != 0;
                    let mut got = None;
                    if info.size > 0 {
                        let n = self.n;
                        self.n += 1;
                        if keep(n, Duration::from_micros(info.time_us.max(0) as u64)) {
                            got = Some(self.picture(i as usize, n, &info));
                        }
                    }
                    unsafe { c::AMediaCodec_releaseOutputBuffer(self.coder.0, i as usize, false) };
                    if let Some(g) = got {
                        return g.map(Some);
                    }
                }
            }
            since = Instant::now();
        }
        Ok(None)
    }

    fn picture(&self, i: usize, n: u64, info: &c::Info) -> Result<Picture> {
        let l = self.out.unwrap_or_else(|| self.layout());
        let mut len = 0;
        let p = unsafe { c::AMediaCodec_getOutputBuffer(self.coder.0, i, &mut len) };
        if p.is_null() {
            bail!("The phone gave an empty picture.");
        }
        let rgba = rgba(unsafe { std::slice::from_raw_parts(p, len) }, &l)?;
        Ok(Picture { n, at: Duration::from_micros(info.time_us.max(0) as u64), w: l.w, h: l.h, rgba })
    }
}

/// Brightness and colour planes to red, green and blue.
fn rgba(b: &[u8], l: &Layout) -> Result<Vec<u8>> {
    let deep = l.kind == P010;
    let size = if deep { 2 } else { 1 };
    let planar = l.kind == PLANAR;
    let base = l.stride * l.rows;
    let need = if planar { base * 3 / 2 } else { base + l.stride * ((l.top + l.h).div_ceil(2).max(1) - 1) + (l.left + l.w) * size };
    if l.w == 0 || b.len() < need {
        bail!("The phone gave a picture of an unknown kind ({}).", l.kind);
    }
    // How much red and blue weigh in the brightness.
    let (kr, kb) = match l.standard {
        2 | 4 => (0.299f32, 0.114f32),
        6 => (0.2627, 0.0593),
        _ => (0.2126, 0.0722),
    };
    let kg = 1.0 - kr - kb;
    let (black, bright, vivid) = if l.full { (0.0, 1.0, 1.0) } else { (16.0, 255.0 / 219.0, 255.0 / 224.0) };
    let (rv, bu) = (2.0 * (1.0 - kr) * vivid, 2.0 * (1.0 - kb) * vivid);
    let (gv, gu) = (-rv * kr / kg, -bu * kb / kg);
    let at = |i: usize| if deep { u16::from_le_bytes([b[i], b[i + 1]]) as f32 / 256.0 } else { b[i] as f32 };
    let mut px = vec![255u8; l.w * l.h * 4];
    px.par_chunks_exact_mut(l.w * 4).enumerate().for_each(|(y, row)| {
        let (y, c) = ((y + l.top) * l.stride, (y + l.top) / 2);
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let x = x + l.left;
            let (u, v) = if planar {
                (at(base + c * l.stride / 2 + x / 2), at(base + base / 4 + c * l.stride / 2 + x / 2))
            } else {
                let i = base + c * l.stride + (x & !1) * size;
                (at(i), at(i + size))
            };
            let (e, u, v) = ((at(y + x * size) - black) * bright, u - 128.0, v - 128.0);
            // Casting stops at 0 and 255.
            p[0] = (e + rv * v + 0.5) as u8;
            p[1] = (e + gu * u + gv * v + 0.5) as u8;
            p[2] = (e + bu * u + 0.5) as u8;
        }
    });
    Ok(px)
}

/// What `ffprobe` says about a video on a computer, for tests.
#[cfg(test)]
pub fn probe(path: &Path) -> String {
    let mut s = String::new();
    for (i, f) in Extractor::open(path).unwrap().formats().iter().enumerate() {
        let mime = f.mime();
        let name = match mime.as_str() {
            "video/avc" => "h264",
            "video/hevc" => "hevc",
            "audio/mp4a-latm" => "aac",
            m => m,
        };
        s += &format!("codec_name={name}\n");
        if mime.starts_with("video/") {
            let mut r = Reader::open(path, Some(i)).unwrap();
            while r.next(&|_, _| false).unwrap().is_some() {}
            let colour = if f.int("color-standard") == Some(1) { "bt709" } else { "other" };
            s += &format!("width={}\nheight={}\navg_frame_rate={}/1\nnb_read_frames={}\ncolor_space={colour}\n", r.info.w, r.info.h, r.info.fps.round(), r.n);
        }
    }
    let b = std::fs::read(path).unwrap();
    if b.windows(4).any(|w| w == b"sv3d") || b.windows(18).any(|w| w == b"equirectangular</G") {
        s += "projection=equirectangular\n";
    }
    s
}
