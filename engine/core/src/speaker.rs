//! Plays the song along with the preview.
//!
//! The picture leads: it says where it is, and the sound follows, catching up a little at a
//! time, or at once when the user jumps.

use crate::audio::{Heard, Song, RATE};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Sound pairs written at a time: 10 ms.
const PIECE: usize = RATE as usize / 100;
/// A picture that says nothing for this long has stopped, such as when a phone shows another app.
const SILENT: Duration = Duration::from_millis(500);
/// Off by more than this, the sound jumps.
const FAR: f64 = 0.08;
/// Seconds. What a system says about the way of the sound beyond our queue is believed up to here.
#[cfg(any(windows, target_os = "android"))]
const LONGEST_WAY: f64 = 1.0;

/// Where the picture was at a moment.
#[derive(Clone, Copy)]
struct Now {
    /// Seconds into the song.
    song: f64,
    /// Seconds of video left.
    left: f64,
    rate: f64,
    when: Instant,
    /// The picture stands still until the sound can start.
    held: bool,
    volume: f32,
}

#[derive(Default)]
struct State {
    path: Option<String>,
    /// Perhaps still being read.
    song: Option<Arc<Song>>,
    /// Read for playing only, not for its beats as well.
    own: bool,
    /// The song can't be read, or nothing here plays sound. The picture goes on without.
    mute: bool,
    /// The speakers are running.
    open: bool,
    now: Option<Now>,
    quit: bool,
}

/// Sound sent to the speakers, in pieces that were not silent.
#[cfg(test)]
pub static HEARD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

type Link = Arc<(Mutex<State>, Condvar)>;

#[derive(Default)]
pub struct Speaker {
    link: Link,
    running: bool,
}

impl Speaker {
    /// Which song belongs to the picture, and from where to where in it the video goes, in
    /// seconds. It is read in the background.
    pub fn song(&mut self, song: Option<(&str, f64, f64)>) {
        let mut s = self.link.0.lock().unwrap();
        let there = song.is_none_or(|(_, from, to)| s.mute || s.song.as_ref().is_some_and(|g| g.covers(from, to)));
        if there && s.path.as_deref() == song.map(|g| g.0) {
            return;
        }
        s.change(song.map(|g| g.0), None);
        drop(s);
        let Some((path, from, to)) = song else { return };
        let path = path.to_string();
        self.begin();
        let song = Arc::new(Song::around(from, to));
        {
            let mut s = self.link.0.lock().unwrap();
            (s.song, s.own) = (Some(song.clone()), true);
        }
        let l = self.link.clone();
        std::thread::spawn(move || {
            // The project tells of a song that is gone. The preview is just quiet.
            if song.read(std::path::Path::new(&path), &mut || l.1.notify_all(), &mut |_| {}).is_err() {
                let mut s = l.0.lock().unwrap();
                if s.path.as_ref() == Some(&path) {
                    s.mute = true;
                }
            }
        });
    }

    /// A song that is being read for its beats need not be read twice.
    pub fn give(&mut self, path: &str, song: Arc<Song>) {
        self.link.0.lock().unwrap().change(Some(path), Some(song));
        self.begin();
    }

    fn begin(&mut self) {
        if !std::mem::replace(&mut self.running, true) {
            let l = self.link.clone();
            let _ = std::thread::Builder::new().name("sound".into()).spawn(move || run(&l));
        }
    }

    /// Whether the picture may go on, `at` seconds into the song: enough of it is read and the
    /// speakers run, or there is nothing to wait for.
    pub fn ready(&self, at: f64) -> bool {
        let s = self.link.0.lock().unwrap();
        s.path.is_none() || s.mute || s.open && s.song.as_ref().is_some_and(|g| g.reaches(at))
    }

    /// The picture is at `song` seconds into the song, with `left` seconds of video to go.
    /// While `held` it stands there, and waits for [`Speaker::ready`].
    pub fn at(&self, song: f64, left: f64, rate: f64, when: Instant, held: bool, volume: f32) {
        self.link.0.lock().unwrap().now = Some(Now { song, left, rate, when, held, volume });
        self.link.1.notify_all();
    }

    pub fn stop(&self) {
        self.link.0.lock().unwrap().now = None;
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        let mut s = self.link.0.lock().unwrap();
        s.change(None, None);
        s.quit = true;
        drop(s);
        self.link.1.notify_all();
    }
}

impl State {
    /// Takes another song, or none. The one before is not read on if it was only for playing.
    fn change(&mut self, path: Option<&str>, song: Option<Arc<Song>>) {
        if let Some(old) = self.song.take().filter(|_| self.own) {
            old.stop();
        }
        (self.path, self.song, self.own, self.mute) = (path.map(Into::into), song, false, false);
    }
}

/// What is to be heard, or nothing.
fn wanted(s: &State) -> Option<(Arc<Song>, Now)> {
    let n = s.now.filter(|n| n.when.elapsed() < SILENT)?;
    Some((s.song.clone()?, n))
}

fn run(l: &Link) {
    loop {
        {
            let mut s = l.0.lock().unwrap();
            while !s.quit && wanted(&s).is_none() {
                s = l.1.wait(s).unwrap();
            }
            if s.quit {
                return;
            }
        }
        // Opened for as long as it plays, so a headset plugged in meanwhile is found.
        let Ok(mut out) = out::Out::open() else {
            l.0.lock().unwrap().mute = true;
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        {
            let mut s = l.0.lock().unwrap();
            (s.open, s.mute) = (true, false);
        }
        let mut v = Voice::default();
        let mut b = [0i16; PIECE * 2];
        loop {
            let w = {
                let mut s = l.0.lock().unwrap();
                let w = wanted(&s);
                // Told at once, so a picture that starts again right now waits for the next opening.
                s.open = w.is_some();
                w
            };
            let Some((song, n)) = w else {
                v.fade(&mut b);
                v.level(None, &mut b);
                let _ = out.write(&b);
                std::thread::sleep(Duration::from_secs_f64(out.ahead().min(0.2)));
                break;
            };
            if n.held {
                // Keeps the speakers running until the picture starts.
                if out.write(&[0; PIECE * 2]).is_err() {
                    break;
                }
                continue;
            }
            let on = (n.when.elapsed().as_secs_f64() + out.ahead()) * n.rate;
            v.fill(&song.heard(), n.song + on, n.left - on, n.rate, &mut b);
            v.level(Some(n.volume), &mut b);
            if out.write(&b).is_err() {
                break;
            }
            #[cfg(test)]
            if b.iter().any(|v| *v != 0) {
                HEARD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
        l.0.lock().unwrap().open = false;
    }
}

/// The place in the song, and what was last heard.
#[derive(Default)]
struct Voice {
    /// In sound pairs.
    pos: Option<f64>,
    last: [f32; 2],
    volume: Option<f32>,
}

impl Voice {
    /// The next piece, for a picture that is `at` seconds into the song.
    fn fill(&mut self, song: &Heard, at: f64, left: f64, rate: f64, to: &mut [i16]) {
        let want = at * RATE as f64;
        let off = self.pos.map_or(f64::MAX, |p| want - p) / RATE as f64;
        let jump = off.abs() > FAR * rate.max(1.0);
        let mut p = if jump { want } else { self.pos.unwrap_or(want) };
        // Catches up by at most a hundredth, which nobody hears.
        let step = if jump { rate } else { rate * (1.0 + (off * 0.5).clamp(-0.01, 0.01)) };
        let from = self.last;
        let get = |i: f64| if i >= 0.0 { song.pair(i as usize) } else { [0.0; 2] };
        let len = to.len() / 2;
        for (i, o) in to.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            // The same ending as in the finished video.
            let k = (left - i as f64 / RATE as f64 * rate).clamp(0.0, 1.0) as f32;
            let (a, t) = (p.floor(), (p - p.floor()) as f32);
            let (one, two) = (get(a), get(a + 1.0));
            for c in 0..2 {
                let mut x = (one[c] * (1.0 - t) + two[c] * t) * k;
                if jump {
                    // No click where the sound jumps.
                    let m = i as f32 / len as f32;
                    x = x * m + from[c] * (1.0 - m);
                }
                self.last[c] = x;
                o[c] = x as i16;
            }
            p += step;
        }
        self.pos = Some(p);
    }

    /// Makes a piece as loud as in the finished video, or as the one before. A change goes over
    /// the whole piece, so moving the slider does not crackle.
    fn level(&mut self, to: Option<f32>, piece: &mut [i16]) {
        let from = self.volume.or(to).unwrap_or(1.0);
        let to = to.unwrap_or(from);
        self.volume = Some(to);
        let len = piece.len() as f32 / 2.0;
        if (from, to) != (1.0, 1.0) {
            piece.as_chunks_mut::<2>().0.iter_mut().enumerate().for_each(|(i, o)| *o = o.map(|v| (v as f32 * (from + (to - from) * i as f32 / len)) as i16));
        }
    }

    /// Goes quiet without a click.
    fn fade(&mut self, to: &mut [i16]) {
        let len = to.len() / 2;
        for (i, o) in to.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let m = 1.0 - (i + 1) as f32 / len as f32;
            *o = self.last.map(|v| (v * m) as i16);
        }
        self.last = [0.0; 2];
    }
}

#[cfg(windows)]
mod out {
    use super::{LONGEST_WAY, RATE};
    use anyhow::{bail, Result};
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

    /// The computer's speakers, whatever format they run at.
    pub struct Out {
        client: IAudioClient,
        to: IAudioRenderClient,
        room: u32,
        /// Tells which sound is heard now, in steps of its own, and how many make a second.
        clock: Option<(IAudioClock, f64)>,
        written: u64,
    }

    impl Out {
        pub fn open() -> Result<Out> {
            unsafe {
                // Only ever called on the sound thread, which keeps it.
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let client: IAudioClient = all.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?;
                let f = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 4, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 600_000, 0, &f, None)?;
                let clock = client.GetService::<IAudioClock>().ok().and_then(|c| c.GetFrequency().ok().filter(|f| *f > 0).map(|f| (c, f as f64)));
                let me = Out { room: client.GetBufferSize()?, to: client.GetService()?, client, clock, written: 0 };
                me.client.Start()?;
                Ok(me)
            }
        }

        /// Seconds until sound written now is heard. A Bluetooth headset takes much longer than
        /// our own queue.
        pub fn ahead(&self) -> f64 {
            let queued = unsafe { self.client.GetCurrentPadding() }.unwrap_or(0) as f64 / RATE as f64;
            let mut at = 0;
            match &self.clock {
                Some((c, f)) if unsafe { c.GetPosition(&mut at, None) }.is_ok() => (self.written as f64 / RATE as f64 - at as f64 / f).clamp(queued, queued + LONGEST_WAY),
                _ => queued,
            }
        }

        /// Waits until there is room.
        pub fn write(&mut self, b: &[i16]) -> Result<()> {
            let n = b.len() as u32 / 2;
            let since = Instant::now();
            unsafe {
                while self.room - self.client.GetCurrentPadding()? < n {
                    if since.elapsed() > Duration::from_secs(2) {
                        bail!("the speakers stopped");
                    }
                    std::thread::sleep(Duration::from_millis(3));
                }
                let p = self.to.GetBuffer(n)?;
                std::ptr::copy_nonoverlapping(b.as_ptr() as *const u8, p, b.len() * 2);
                self.to.ReleaseBuffer(n, 0)?;
            }
            self.written += n as u64;
            Ok(())
        }
    }

    impl Drop for Out {
        fn drop(&mut self) {
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }
}

#[cfg(target_os = "android")]
mod out {
    use super::{LONGEST_WAY, RATE};
    use anyhow::{bail, Result};

    enum Builder {}
    enum Stream {}
    #[link(name = "aaudio")]
    extern "C" {
        fn AAudio_createStreamBuilder(b: *mut *mut Builder) -> i32;
        fn AAudioStreamBuilder_setFormat(b: *mut Builder, f: i32);
        fn AAudioStreamBuilder_setChannelCount(b: *mut Builder, n: i32);
        fn AAudioStreamBuilder_setSampleRate(b: *mut Builder, r: i32);
        fn AAudioStreamBuilder_setUsage(b: *mut Builder, u: i32);
        fn AAudioStreamBuilder_setContentType(b: *mut Builder, t: i32);
        fn AAudioStreamBuilder_openStream(b: *mut Builder, s: *mut *mut Stream) -> i32;
        fn AAudioStreamBuilder_delete(b: *mut Builder) -> i32;
        fn AAudioStream_requestStart(s: *mut Stream) -> i32;
        fn AAudioStream_requestStop(s: *mut Stream) -> i32;
        fn AAudioStream_close(s: *mut Stream) -> i32;
        fn AAudioStream_setBufferSizeInFrames(s: *mut Stream, n: i32) -> i32;
        fn AAudioStream_write(s: *mut Stream, b: *const i16, frames: i32, wait_ns: i64) -> i32;
        fn AAudioStream_getFramesWritten(s: *mut Stream) -> i64;
        fn AAudioStream_getFramesRead(s: *mut Stream) -> i64;
        fn AAudioStream_getTimestamp(s: *mut Stream, clock: i32, frame: *mut i64, at_ns: *mut i64) -> i32;
    }

    pub struct Out(*mut Stream);

    impl Out {
        pub fn open() -> Result<Out> {
            unsafe {
                let mut b = std::ptr::null_mut();
                if AAudio_createStreamBuilder(&mut b) != 0 {
                    bail!("the phone gave no sound");
                }
                // Whole numbers of 16 bits, played as music.
                AAudioStreamBuilder_setFormat(b, 1);
                AAudioStreamBuilder_setChannelCount(b, 2);
                AAudioStreamBuilder_setSampleRate(b, RATE as i32);
                AAudioStreamBuilder_setUsage(b, 1);
                AAudioStreamBuilder_setContentType(b, 2);
                let mut s = std::ptr::null_mut();
                let r = AAudioStreamBuilder_openStream(b, &mut s);
                AAudioStreamBuilder_delete(b);
                if r != 0 || s.is_null() {
                    bail!("the phone gave no sound ({r})");
                }
                let me = Out(s);
                AAudioStream_setBufferSizeInFrames(s, RATE as i32 * 6 / 100);
                let r = AAudioStream_requestStart(s);
                if r != 0 {
                    bail!("the phone's sound did not start ({r})");
                }
                Ok(me)
            }
        }

        /// Seconds until sound written now is heard. Bluetooth headphones take much longer than
        /// our own queue.
        pub fn ahead(&self) -> f64 {
            let written = unsafe { AAudioStream_getFramesWritten(self.0) };
            let queued = (written - unsafe { AAudioStream_getFramesRead(self.0) }).max(0) as f64 / RATE as f64;
            // Which sound was heard when. There is no answer for the first moments.
            let (mut frame, mut at) = (0i64, 0i64);
            let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            let known = unsafe { AAudioStream_getTimestamp(self.0, libc::CLOCK_MONOTONIC, &mut frame, &mut at) == 0 && libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) == 0 };
            if !known || frame <= 0 {
                return queued;
            }
            let since = (now.tv_sec as i64 * 1_000_000_000 + now.tv_nsec as i64 - at) as f64 / 1e9;
            ((written - frame) as f64 / RATE as f64 - since).clamp(queued, queued + LONGEST_WAY)
        }

        /// Waits until there is room.
        pub fn write(&mut self, mut b: &[i16]) -> Result<()> {
            while !b.is_empty() {
                let n = unsafe { AAudioStream_write(self.0, b.as_ptr(), b.len() as i32 / 2, 1_000_000_000) };
                // Such as when a headset is pulled out.
                if n <= 0 {
                    bail!("the phone's sound stopped ({n})");
                }
                b = &b[n as usize * 2..];
            }
            Ok(())
        }
    }

    impl Drop for Out {
        fn drop(&mut self) {
            unsafe {
                AAudioStream_requestStop(self.0);
                AAudioStream_close(self.0);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod out {
    use super::RATE;
    use anyhow::{bail, Result};
    use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong};

    enum Pcm {}
    // ALSA's "default" also reaches PulseAudio and PipeWire.
    #[link(name = "asound")]
    extern "C" {
        fn snd_pcm_open(p: *mut *mut Pcm, name: *const c_char, stream: c_int, mode: c_int) -> c_int;
        fn snd_pcm_set_params(p: *mut Pcm, format: c_int, access: c_int, channels: c_uint, rate: c_uint, resample: c_int, latency_us: c_uint) -> c_int;
        fn snd_pcm_writei(p: *mut Pcm, b: *const i16, frames: c_ulong) -> c_long;
        fn snd_pcm_recover(p: *mut Pcm, err: c_int, silent: c_int) -> c_int;
        fn snd_pcm_delay(p: *mut Pcm, frames: *mut c_long) -> c_int;
        fn snd_pcm_drop(p: *mut Pcm) -> c_int;
        fn snd_pcm_close(p: *mut Pcm) -> c_int;
    }

    pub struct Out(*mut Pcm);

    impl Out {
        pub fn open() -> Result<Out> {
            unsafe {
                let mut p = std::ptr::null_mut();
                let r = snd_pcm_open(&mut p, c"default".as_ptr(), 0, 0);
                if r < 0 {
                    bail!("this computer gave no sound ({r})");
                }
                let me = Out(p);
                // 16 bits, left and right in turns, 60 ms ahead.
                let r = snd_pcm_set_params(p, 2, 3, 2, RATE, 1, 60_000);
                if r < 0 {
                    bail!("this computer's sound did not start ({r})");
                }
                Ok(me)
            }
        }

        /// Seconds of sound still to be heard.
        pub fn ahead(&self) -> f64 {
            let mut n = 0;
            let r = unsafe { snd_pcm_delay(self.0, &mut n) };
            if r < 0 { 0.0 } else { n.max(0) as f64 / RATE as f64 }
        }

        /// Waits until there is room.
        pub fn write(&mut self, mut b: &[i16]) -> Result<()> {
            while !b.is_empty() {
                let n = unsafe { snd_pcm_writei(self.0, b.as_ptr(), b.len() as c_ulong / 2) };
                if n < 0 {
                    // It ran dry, or the computer slept.
                    if unsafe { snd_pcm_recover(self.0, n as c_int, 1) } < 0 {
                        bail!("this computer's sound stopped ({n})");
                    }
                    continue;
                }
                b = &b[n as usize * 2..];
            }
            Ok(())
        }
    }

    impl Drop for Out {
        fn drop(&mut self) {
            unsafe {
                snd_pcm_drop(self.0);
                snd_pcm_close(self.0);
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod out {
    pub use crate::mac::Out;
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn speakers() -> bool {
        out::Out::open().is_ok()
    }

    /// A song whose loudness tells the place: one step per 10 ms.
    fn ramp(seconds: usize) -> Heard {
        Heard::from((0..seconds * RATE as usize).flat_map(|i| [(i / PIECE) as i16; 2]).collect())
    }

    #[test]
    fn sound_follows_the_picture() {
        let song = ramp(20);
        let mut v = Voice::default();
        let mut b = [0i16; PIECE * 2];
        for rate in [1.0, 0.25, 2.0] {
            v.fill(&song, 2.0, 9.0, rate, &mut b);
            // The picture is a little late or early now and then.
            for i in 1..300 {
                let at = 2.0 + i as f64 * 0.01 * rate;
                v.fill(&song, at + if i % 2 == 0 { 0.012 } else { -0.012 }, 9.0, rate, &mut b);
                assert!((b[PIECE] as f64 - at * 100.0).abs() < 4.0, "{rate}: {} at {at}", b[PIECE]);
            }
        }
        // A jump is there within one piece.
        v.fill(&song, 15.0, 9.0, 1.0, &mut b);
        v.fill(&song, 15.01, 9.0, 1.0, &mut b);
        assert!((b[0] - 1501).abs() < 2);
    }

    #[test]
    fn a_song_is_read_again_only_when_its_start_moves_far() {
        let mut s = Speaker::default();
        let now = |s: &Speaker| s.link.0.lock().unwrap().song.clone().unwrap();
        // The tool that finds the beats gives it, still being read.
        let first = Arc::new(Song::around(0.0, 30.0));
        s.give("none.wav", first.clone());
        for from in [0.0, 5.0, 250.0] {
            s.song(Some(("none.wav", from, from + 30.0)));
            assert!(Arc::ptr_eq(&now(&s), &first), "{from}");
        }
        s.song(Some(("none.wav", 900.0, 930.0)));
        assert!(!Arc::ptr_eq(&now(&s), &first) && now(&s).covers(900.0, 930.0));
        s.song(None);
        assert!(s.link.0.lock().unwrap().song.is_none());
    }

    #[test]
    fn the_volume_is_heard_at_once_and_without_a_click() {
        let song = Heard::from(vec![10_000i16; RATE as usize * 2 * 4]);
        let mut v = Voice::default();
        let mut b = [0i16; PIECE * 2];
        let mut next = |k: usize, volume: Option<f32>| {
            v.fill(&song, 1.0 + k as f64 * 0.01, 5.0, 1.0, &mut b);
            v.level(volume, &mut b);
            b
        };
        next(0, Some(1.0));
        assert!(next(1, Some(1.0)).iter().all(|x| (*x - 10_000).abs() < 3));
        let b = next(2, Some(0.5));
        assert!(b[0] > 9_900 && b[PIECE * 2 - 1] < 5_100 && b.windows(2).all(|w| (w[0] - w[1]).abs() < 20), "{b:?}");
        assert!(next(3, Some(0.5)).iter().all(|x| (*x - 5_000).abs() < 3));
        // The last piece before the end stays at it.
        assert!(next(4, None).iter().all(|x| (*x - 5_000).abs() < 3));
    }

    #[test]
    fn it_fades_at_the_end_and_is_quiet_outside_the_song() {
        let song = Heard::from(vec![10_000i16; RATE as usize * 2 * 4]);
        let mut v = Voice::default();
        let mut b = [0i16; PIECE * 2];
        v.fill(&song, 1.0, 5.0, 1.0, &mut b);
        // No click at the start.
        assert!(b[0] == 0 && b[PIECE * 2 - 1] > 9_000);
        v.fill(&song, 1.01, 0.5, 1.0, &mut b);
        assert!((b[0] - 5_000).abs() < 100, "{}", b[0]);
        for at in [-3.0, 30.0] {
            v.fill(&song, at, 5.0, 1.0, &mut b);
            v.fill(&song, at + 0.01, 5.0, 1.0, &mut b);
            assert!(b.iter().all(|v| *v == 0));
        }
        v.fill(&song, 1.0, 5.0, 1.0, &mut b);
        v.fade(&mut b);
        assert!(b[0] > 8_000 && b[PIECE * 2 - 1] == 0);
    }

    /// Silence, through the real speakers, takes as long as it lasts.
    #[test]
    fn the_speakers_take_sound_at_their_own_pace() {
        let Ok(mut o) = out::Out::open() else {
            return eprintln!("no speakers here");
        };
        let t = Instant::now();
        for _ in 0..60 {
            o.write(&[0; PIECE * 2]).unwrap();
        }
        let took = t.elapsed().as_secs_f64();
        assert!((0.25..1.2).contains(&took), "0.6 s of sound took {took:.2} s");
        assert!(o.ahead() < 0.5);
    }
}
