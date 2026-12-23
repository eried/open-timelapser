//! Video files through the encoder the system already has.

use anyhow::Result;
use std::path::Path;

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
}

pub fn open(s: &Spec, path: &Path) -> Result<Box<dyn Encoder>> {
    #[cfg(windows)]
    return Ok(Box::new(windows::Writer::open(s, path)?));
    #[cfg(target_os = "android")]
    return Ok(Box::new(crate::ndk::Writer::open(s, path)?));
    #[cfg(target_os = "linux")]
    return Ok(Box::new(crate::ffmpeg::Writer::open(s, path)?));
    #[cfg(target_os = "macos")]
    return Ok(Box::new(crate::mac::Writer::open(s, path)?));
}
