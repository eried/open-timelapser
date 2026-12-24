//! Video files through the encoder the system already has.

mod making;

pub use making::Making;

use anyhow::{anyhow, bail, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
mod windows;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    H264,
    Hevc,
}

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub codec: Codec,
    /// Bits per second.
    pub bitrate: u32,
    pub sound: bool,
}

/// Lives on one thread from `open` to `finish`.
pub trait Encoder {
    /// Picture `n` as NV12, BT.709, limited range, without padding.
    fn picture(&mut self, nv12: &[u8], n: u64) -> Result<()>;
    /// Stereo at 48 kHz, following on from the last call.
    fn sound(&mut self, pcm: &[i16]) -> Result<()>;
    /// All sound was given, though pictures may follow.
    fn sound_ends(&mut self) -> Result<()> {
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<()>;
    /// Ends it from another thread when it hangs, where that can be done.
    fn breaker(&self) -> Option<Breaker> {
        None
    }
}

pub type Breaker = Box<dyn Fn() + Send>;

/// Begins a video file.
pub type Opener = fn(&Spec, &Path) -> Result<Box<dyn Encoder>>;

/// What to try, best first: the video as asked for, the same in the older kind that more computers
/// can make, then smaller ones. `widest` is the longest side the graphics card draws.
pub fn tries(s: Spec, widest: u32) -> Vec<Spec> {
    let long = s.w.max(s.h);
    let smaller = |to: u32| {
        let side = |v: u32| ((v as u64 * to as u64 / long as u64) as u32 & !1).max(2);
        let (w, h) = (side(s.w), side(s.h));
        Spec { w, h, bitrate: (s.bitrate as u64 * (w as u64 * h as u64) / (s.w as u64 * s.h as u64)) as u32, ..s }
    };
    // H.264 ends at 4096 x 2304, counted in squares of 16 pixels.
    let old = |s: &Spec| s.w.max(s.h) <= 4096 && s.w.div_ceil(16) * s.h.div_ceil(16) <= 256 * 144;
    let sizes = std::iter::once(s).chain([8192, 7680, 5760, 4096, 3840, 2560, 1920].into_iter().filter(|to| *to < long).map(smaller));
    sizes.filter(|s| s.w.max(s.h) <= widest).flat_map(|s| [Some(s), (s.codec == Codec::Hevc && old(&s)).then_some(Spec { codec: Codec::H264, ..s })]).flatten().collect()
}

/// Opens the first of these that works. When none does, the first one says why.
fn fitting(tries: &[Spec], path: &Path, open: Opener, quit: &AtomicBool) -> Result<(Spec, Box<dyn Encoder>)> {
    let mut why = None;
    for s in tries {
        if quit.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        match open(s, path) {
            Ok(e) => return Ok((*s, e)),
            Err(e) => {
                why.get_or_insert(e);
            }
        }
    }
    Err(why.unwrap_or_else(|| anyhow!("Nothing here can save a video this large.")))
}

pub fn open(s: &Spec, path: &Path) -> Result<Box<dyn Encoder>> {
    // These may only find out with the first pictures that they are too large for them.
    if cfg!(any(target_os = "macos", target_os = "android")) && s.w.max(s.h) > 4096 {
        let mut e = begin(&Spec { sound: false, ..*s }, path)?;
        let grey = vec![128; s.w as usize * s.h as usize * 3 / 2];
        (0..3).try_for_each(|n| e.picture(&grey, n))?;
        e.finish()?;
    }
    begin(s, path)
}

fn begin(s: &Spec, path: &Path) -> Result<Box<dyn Encoder>> {
    #[cfg(windows)]
    return Ok(Box::new(windows::Writer::open(s, path)?));
    #[cfg(target_os = "android")]
    return Ok(Box::new(crate::ndk::Writer::open(s, path)?));
    #[cfg(target_os = "linux")]
    return Ok(Box::new(crate::ffmpeg::Writer::open(s, path)?));
    #[cfg(target_os = "macos")]
    return Ok(Box::new(crate::mac::Writer::open(s, path)?));
}

/// As on a computer whose graphics card has no encoder.
#[cfg(test)]
pub fn open_plain(s: &Spec, path: &Path) -> Result<Box<dyn Encoder>> {
    #[cfg(windows)]
    return Ok(Box::new(windows::Writer::open_with(s, path, &[false])?));
    #[cfg(not(windows))]
    open(s, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_tried_from_the_one_asked_for_down() {
        let s = |w, h, codec| Spec { w, h, fps: 30, codec, bitrate: 140_000_000, sound: false };
        let of = |s: Spec, widest: u32| tries(s, widest).iter().map(|t| (t.w, t.h, t.codec == Codec::Hevc)).collect::<Vec<_>>();
        assert_eq!(
            of(s(7680, 3840, Codec::Hevc), 16384),
            [(7680, 3840, true), (5760, 2880, true), (4096, 2048, true), (4096, 2048, false), (3840, 1920, true), (3840, 1920, false), (2560, 1280, true), (2560, 1280, false), (1920, 960, true), (1920, 960, false)]
        );
        // Larger than any standard knows, and than the graphics card draws.
        assert_eq!(of(s(11904, 5952, Codec::Hevc), 16384)[..2], [(11904, 5952, true), (8192, 4096, true)]);
        assert_eq!(of(s(11904, 5952, Codec::Hevc), 8192)[0], (8192, 4096, true));
        assert_eq!(of(s(2160, 3840, Codec::Hevc), 16384)[..3], [(2160, 3840, true), (2160, 3840, false), (1440, 2560, true)]);
        // Small enough for everything.
        assert_eq!(of(s(1080, 1920, Codec::H264), 16384), [(1080, 1920, false)]);
        // Fewer points need fewer bits.
        let t = tries(s(7680, 3840, Codec::Hevc), 16384);
        assert!((t[2].bitrate as f64 / t[0].bitrate as f64 - 4096.0 * 4096.0 / 7680.0 / 7680.0).abs() < 0.01, "{t:?}");
    }
}
