//! Media Foundation. Uses the graphics card's encoder when there is one.

use super::{Codec, Encoder, Spec};
use crate::audio::RATE;
use anyhow::{anyhow, bail, Context, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::{Duration, Instant};
use windows::core::{GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// An encoder that takes longer than this to begin has hung.
const HUNG: Duration = Duration::from_secs(20);
/// Bytes of pictures that may wait to be coded.
const WAITING: usize = 300_000_000;

/// Intel's driver crashes when encoders open or close at the same moment. So: one at a time, but
/// one that hangs in there doesn't keep the others out for ever.
fn door() -> Option<MutexGuard<'static, ()>> {
    static DOOR: Mutex<()> = Mutex::new(());
    let since = Instant::now();
    loop {
        match DOOR.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(TryLockError::WouldBlock) if since.elapsed() > HUNG * 3 => return None,
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// What `f` gives, or None when it takes too long. Then its thread is left behind, and what it
/// brings later goes to `late`.
fn in_time<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static, late: fn(T)) -> Option<T> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        if let Err(v) = tx.send(f()) {
            late(v.0);
        }
    });
    rx.recv_timeout(limit).ok()
}

/// This thread may use the media system while this is kept. One set up another way still works.
struct Com(bool);
impl Com {
    fn here() -> Com {
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// A file with its streams. It may be made on one thread and used on another.
struct Made {
    w: IMFSinkWriter,
    video: u32,
    audio: u32,
}
unsafe impl Send for Made {}

pub struct Writer {
    made: Option<Made>,
    /// What may wait besides [`WAITING`], for an encoder that has to see many pictures first.
    more: usize,
    fps: u64,
    sent: u64,
    com: Option<Com>,
}

fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

fn video_type(s: &Spec, sub: &GUID) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(s.w, s.h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(s.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

impl Writer {
    pub fn open(s: &Spec, path: &Path) -> Result<Writer> {
        Self::open_with(s, path, &[true, false])
    }

    /// With the graphics card's encoder (true) or the one Windows has (false).
    pub fn open_with(s: &Spec, path: &Path, ways: &[bool]) -> Result<Writer> {
        // The driver also crashes when the media system restarts, so it is started once for good.
        static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
        // The card did not answer once, and is left alone from then on.
        static DEAF: AtomicBool = AtomicBool::new(false);
        let one = door();
        let com = Com::here();
        if let Err(e) = STARTED.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|e| e.to_string())) {
            bail!("Windows has no media support installed. On N editions, add the Media Feature Pack. ({e})");
        }
        let mut why = None;
        for &hardware in ways.iter().filter(|h| !**h || !DEAF.load(Ordering::Relaxed)) {
            let made = if hardware {
                let (s, p) = (*s, path.to_path_buf());
                let ask = move || {
                    let _com = Com::here();
                    unsafe { Self::begin(&s, &p, true) }
                };
                let late = |m| {
                    let (_one, _com) = (door(), Com::here());
                    drop(m);
                };
                in_time(HUNG, ask, late).unwrap_or_else(|| {
                    DEAF.store(true, Ordering::Relaxed);
                    let _ = std::fs::remove_file(path);
                    Err(anyhow!("The graphics card's encoder did not answer."))
                })
            } else {
                unsafe { Self::begin(s, path, false) }
            };
            match made {
                Ok(m) => return Ok(Writer { made: Some(m), more: 0, fps: s.fps as u64, sent: 0, com: Some(com) }),
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        drop(one);
        Err(why.unwrap_or_else(|| anyhow!("The graphics card's encoder did not answer.")))
    }

    unsafe fn begin(s: &Spec, path: &Path, hardware: bool) -> Result<Made> {
        let mut a = None;
        MFCreateAttributes(&mut a, 3)?;
        let a = a.context("no attributes")?;
        a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hardware as u32)?;
        // Windows would let two seconds of pictures wait, which can be gigabytes. See `pace`.
        a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        let w = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &a).with_context(|| format!("The video could not be created at {}.", path.display()))?;
        let name = if s.codec == Codec::Hevc { "HEVC" } else { "H.264" };
        Self::streams(w, s).with_context(|| format!("This computer could not start a {name} encoder for {} x {}.", s.w, s.h))
    }

    unsafe fn streams(w: IMFSinkWriter, s: &Spec) -> Result<Made> {
        let out = video_type(s, if s.codec == Codec::Hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 })?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, s.bitrate)?;
        if s.codec == Codec::H264 {
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        }
        let video = w.AddStream(&out)?;
        let input = video_type(s, &MFVideoFormat_NV12)?;
        input.SetUINT32(&MF_MT_DEFAULT_STRIDE, s.w)?;
        let mut how = None;
        MFCreateAttributes(&mut how, 2)?;
        let how = how.context("no attributes")?;
        // Pictures that lean on later ones would all come one picture after the sound. And one that
        // stands on its own every two seconds makes the video easy to cut.
        how.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
        how.SetUINT32(&CODECAPI_AVEncMPVGOPSize, s.fps * 2)?;
        // Not every encoder can be told.
        w.SetInputMediaType(video, &input, &how).or_else(|_| w.SetInputMediaType(video, &input, None))?;
        let mut audio = 0;
        if s.sound {
            let kind = |sub: &GUID| -> windows::core::Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                Ok(t)
            };
            let t = kind(&MFAudioFormat_AAC)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
            audio = w.AddStream(&t)?;
            let t = kind(&MFAudioFormat_PCM)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
            w.SetInputMediaType(audio, &t, None)?;
        }
        w.BeginWriting()?;
        Ok(Made { w, video, audio })
    }

    fn state(&self) -> MF_SINK_WRITER_STATISTICS {
        let mut s = MF_SINK_WRITER_STATISTICS { cb: size_of::<MF_SINK_WRITER_STATISTICS>() as u32, ..Default::default() };
        let m = self.made.as_ref().unwrap();
        // Without an answer there are zeros, and nothing waits.
        let _ = unsafe { m.w.GetStatistics(m.video, &mut s) };
        s
    }

    /// Waits while the encoder has enough to do, or a slow one would fill the memory. When nothing
    /// comes out for a second it seems to want more pictures before it gives the first.
    fn pace(&mut self, size: usize) -> Result<()> {
        // A few are always needed, however large.
        let enough = WAITING.max(size * 12);
        let (mut since, mut coded) = (Instant::now(), 0);
        loop {
            let s = self.state();
            if (s.dwByteCountQueued as usize) < enough + self.more {
                return Ok(());
            }
            if s.qwNumSamplesEncoded != coded {
                (since, coded) = (Instant::now(), s.qwNumSamplesEncoded);
            } else if since.elapsed() > HUNG * 3 {
                bail!("The video encoder stopped answering.");
            } else if since.elapsed() > Duration::from_secs(1) && self.more < enough * 3 {
                self.more += size * 4;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    unsafe fn write(&self, sound: bool, bytes: &[u8], at: i64, len: i64) -> Result<()> {
        let m = self.made.as_ref().unwrap();
        let b = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut p = std::ptr::null_mut();
        b.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        b.Unlock()?;
        b.SetCurrentLength(bytes.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&b)?;
        s.SetSampleTime(at)?;
        s.SetSampleDuration(len)?;
        m.w.WriteSample(if sound { m.audio } else { m.video }, &s).context("The video could not be written. The disk may be full or disconnected.")
    }
}

impl Encoder for Writer {
    fn picture(&mut self, nv12: &[u8], n: u64) -> Result<()> {
        self.pace(nv12.len())?;
        let t = |n: u64| (n * 10_000_000 / self.fps) as i64;
        unsafe { self.write(false, nv12, t(n), t(n + 1) - t(n)) }
    }
    fn sound(&mut self, pcm: &[i16]) -> Result<()> {
        let t = |n: u64| (n * 10_000_000 / RATE as u64) as i64;
        let n = pcm.len() as u64 / 2;
        unsafe { self.write(true, bytemuck::cast_slice(pcm), t(self.sent), t(self.sent + n) - t(self.sent))? };
        self.sent += n;
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<()> {
        let m = self.made.as_ref().unwrap();
        unsafe { m.w.Finalize().context("The video could not be finished. The disk may be full or disconnected.") }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _one = door();
        self.made = None;
        self.com = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(w: u32, h: u32, sound: bool) -> Spec {
        Spec { w, h, fps: 30, codec: Codec::H264, bitrate: 24_000_000, sound }
    }

    #[test]
    fn pictures_do_not_pile_up_when_coding_is_slow() {
        let d = tempfile::tempdir().unwrap();
        let s = spec(2560, 1440, true);
        let mut e = Writer::open_with(&s, &d.path().join("v.mp4"), &[false]).unwrap();
        // Noise takes longest.
        let mut k = 1u32;
        let nv12: Vec<u8> = (0..2560 * 1440 * 3 / 2).map(|_| { k = k.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (k >> 24) as u8 }).collect();
        let mut most = 0;
        for n in 0..120 {
            e.picture(&nv12, n).unwrap();
            e.sound(&[0i16; 3200]).unwrap();
            most = most.max(e.state().dwByteCountQueued as usize);
        }
        Box::new(e).finish().unwrap();
        // Nothing at all would mean that nobody counts. A little more is allowed when it begins late.
        assert!(most > nv12.len() && most < WAITING + nv12.len() * 24, "{most} bytes of {}", nv12.len() * 120);
    }

    #[test]
    fn a_driver_that_hangs_is_left_behind() {
        static LATE: AtomicBool = AtomicBool::new(false);
        let slow = || {
            std::thread::sleep(Duration::from_millis(900));
            5
        };
        let t = Instant::now();
        assert_eq!(in_time(Duration::from_millis(100), slow, |v| LATE.store(v == 5, Ordering::Relaxed)), None);
        assert!(t.elapsed() < Duration::from_millis(800), "{:?}", t.elapsed());
        std::thread::sleep(Duration::from_millis(1500));
        assert!(LATE.load(Ordering::Relaxed), "what comes late is put away");
        assert_eq!(in_time(HUNG, || 7, |_| ()), Some(7));
    }

    #[test]
    fn a_folder_that_is_gone_is_not_blamed_on_the_encoder() {
        let d = tempfile::tempdir().unwrap();
        let e = Writer::open(&spec(320, 180, false), &d.path().join("gone").join("v.mp4")).err().unwrap();
        assert!(e.to_string().contains("could not be created") && !format!("{e:#}").contains("encoder"), "{e:#}");
    }
}
