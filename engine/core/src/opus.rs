//! Opus sound, decoded by the system: Windows, Android and macOS come with a decoder, Linux uses FFmpeg.

pub use system::Decoder;

/// How many channels the head of an Opus stream asks for. More than two need several decoders.
fn channels(head: &[u8]) -> anyhow::Result<usize> {
    match head.get(9) {
        Some(n @ (1 | 2)) if head.starts_with(b"OpusHead") => Ok(*n as usize),
        _ => anyhow::bail!("This song has more than two channels, which is not supported. A stereo version works."),
    }
}

/// Samples in a packet at 48 kHz, from its first bytes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn samples(p: &[u8]) -> u64 {
    let Some(&t) = p.first() else { return 0 };
    let one = match t >> 3 {
        c @ 0..=11 => [480, 960, 1920, 2880][c as usize & 3],
        c @ 12..=15 => [480, 960][c as usize & 1],
        c => [120, 240, 480, 960][c as usize & 3],
    };
    one * match t & 3 { 0 => 1, 1 | 2 => 2, _ => p.get(1).map_or(0, |n| *n as u64 & 63) }
}

#[cfg(windows)]
mod system {
    use anyhow::{Context, Result};
    use std::mem::ManuallyDrop;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

    pub struct Decoder {
        part: Option<IMFTransform>,
        room: u32,
        pub channels: usize,
        at: i64,
        com: bool,
    }

    impl Decoder {
        pub fn new(head: &[u8]) -> Result<Decoder> {
            let channels = super::channels(head)?;
            unsafe {
                let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                let mut me = Decoder { part: None, room: 0, channels, at: 0, com };
                me.begin(head).context("This computer has no part for Opus sound. MP3, M4A, FLAC and WAV work.")?;
                Ok(me)
            }
        }

        unsafe fn begin(&mut self, head: &[u8]) -> windows::core::Result<()> {
            let part: IMFTransform = CoCreateInstance(&CLSID_MSOpusDecoder, None, CLSCTX_INPROC_SERVER)?;
            let from = MFCreateMediaType()?;
            from.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            from.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Opus)?;
            from.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
            from.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, self.channels as u32)?;
            from.SetBlob(&MF_MT_USER_DATA, head)?;
            part.SetInputType(0, &from, 0)?;
            // The only one it offers: decimal numbers of 32 bits.
            let to = part.GetOutputAvailableType(0, 0)?;
            self.channels = to.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? as usize;
            part.SetOutputType(0, &to, 0)?;
            // The longest packet holds 120 ms.
            self.room = part.GetOutputStreamInfo(0)?.cbSize.max(5760 * 4 * self.channels as u32);
            part.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            part.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            self.part = Some(part);
            Ok(())
        }

        pub fn feed(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<()> {
            if packet.is_empty() {
                return Ok(());
            }
            unsafe {
                let b = MFCreateMemoryBuffer(packet.len() as u32)?;
                let mut p = std::ptr::null_mut();
                b.Lock(&mut p, None, None)?;
                std::ptr::copy_nonoverlapping(packet.as_ptr(), p, packet.len());
                b.Unlock()?;
                b.SetCurrentLength(packet.len() as u32)?;
                let s = MFCreateSample()?;
                s.AddBuffer(&b)?;
                s.SetSampleTime(self.at)?;
                self.at += 200_000;
                // One broken packet is skipped, like in the other formats.
                if self.part.as_ref().unwrap().ProcessInput(0, &s, 0).is_err() {
                    return Ok(());
                }
            }
            self.empty(out)
        }

        fn empty(&mut self, out: &mut Vec<f32>) -> Result<()> {
            unsafe {
                loop {
                    let s = MFCreateSample()?;
                    let b = MFCreateMemoryBuffer(self.room)?;
                    s.AddBuffer(&b)?;
                    let mut o = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(Some(s)), ..Default::default() }];
                    let mut st = 0;
                    let r = self.part.as_ref().unwrap().ProcessOutput(0, &mut o, &mut st);
                    let [o] = o;
                    drop(ManuallyDrop::into_inner(o.pSample));
                    drop(ManuallyDrop::into_inner(o.pEvents));
                    // Wants more, or has nothing for a broken packet.
                    if r.is_err() {
                        return Ok(());
                    }
                    let (mut p, mut n) = (std::ptr::null_mut(), 0);
                    b.Lock(&mut p, None, Some(&mut n))?;
                    out.extend(std::slice::from_raw_parts(p, n as usize).as_chunks::<4>().0.iter().map(|v| f32::from_le_bytes(*v)));
                    b.Unlock()?;
                    if n == 0 {
                        return Ok(());
                    }
                }
            }
        }

        /// Gives the rest, piece by piece, and says whether there is more.
        pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<bool> {
            unsafe { self.part.as_ref().unwrap().ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)? };
            self.empty(out).map(|()| false)
        }
    }

    impl Drop for Decoder {
        fn drop(&mut self) {
            self.part = None;
            if self.com {
                unsafe { CoUninitialize() };
            }
        }
    }
}

#[cfg(target_os = "android")]
mod system {
    use anyhow::Result;

    pub struct Decoder {
        part: crate::ndk::Opus,
        pub channels: usize,
    }
    impl Decoder {
        pub fn new(head: &[u8]) -> Result<Decoder> {
            let channels = super::channels(head)?;
            Ok(Decoder { part: crate::ndk::Opus::new(head, channels)?, channels })
        }
        pub fn feed(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<()> {
            self.part.feed(packet, out)
        }
        pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<bool> {
            self.part.finish(out).map(|()| false)
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use anyhow::Result;

    pub struct Decoder {
        part: crate::ffmpeg::Opus,
        pub channels: usize,
    }
    impl Decoder {
        pub fn new(head: &[u8]) -> Result<Decoder> {
            let channels = super::channels(head)?;
            Ok(Decoder { part: crate::ffmpeg::Opus::new(head), channels })
        }
        /// Decoding begins once everything is there.
        pub fn feed(&mut self, packet: &[u8], _: &mut Vec<f32>) -> Result<()> {
            self.part.feed(packet);
            Ok(())
        }
        pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<bool> {
            self.part.next(self.channels, out)
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use anyhow::Result;

    pub struct Decoder {
        part: crate::mac::Opus,
        pub channels: usize,
    }
    impl Decoder {
        pub fn new(head: &[u8]) -> Result<Decoder> {
            let channels = super::channels(head)?;
            Ok(Decoder { part: crate::mac::Opus::new(channels), channels })
        }
        pub fn feed(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<()> {
            self.part.feed(packet, out)
        }
        pub fn finish(&mut self, _: &mut Vec<f32>) -> Result<bool> {
            Ok(false)
        }
    }
}
