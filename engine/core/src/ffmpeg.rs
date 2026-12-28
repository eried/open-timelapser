//! Video and Opus sound on Linux, through the system's own FFmpeg.
//!
//! Linux has no media system that is always there, so the app runs the `ffmpeg` and `ffprobe`
//! programs. Without them everything but video still works, and the app says how to get them.

use crate::audio::RATE;
use crate::encode::{Breaker, Codec, Encoder, Spec};
use crate::video_in::Info;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn found(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

/// Looked up each time, so installing FFmpeg helps without starting the app again.
pub fn ready() -> bool {
    found("ffmpeg").is_some() && found("ffprobe").is_some()
}

/// The command that installs FFmpeg on this system, when its family is known.
pub fn install() -> Option<&'static str> {
    install_for(&std::fs::read_to_string("/etc/os-release").ok()?)
}

fn install_for(release: &str) -> Option<&'static str> {
    let of = |key: &str| release.lines().find_map(|l| l.strip_prefix(key)).unwrap_or_default().trim_matches('"').to_lowercase();
    let names = format!("{} {}", of("ID="), of("ID_LIKE="));
    names.split_whitespace().find_map(|n| match n {
        "debian" | "ubuntu" => Some("sudo apt install ffmpeg"),
        "fedora" | "rhel" => Some("sudo dnf install ffmpeg-free"),
        "arch" => Some("sudo pacman -S ffmpeg"),
        "suse" | "opensuse" => Some("sudo zypper install ffmpeg"),
        _ => None,
    })
}

fn tool(name: &str) -> Result<Command> {
    if !ready() {
        match install() {
            Some(how) => bail!("This needs FFmpeg, which is not installed. In a terminal: {how}"),
            None => bail!("This needs FFmpeg, which is not installed. Your system's software store has it."),
        }
    }
    let mut c = Command::new(name);
    c.args(["-hide_banner", "-loglevel", "error"]);
    if name == "ffmpeg" {
        c.arg("-nostdin");
    }
    Ok(c)
}

/// Keeps what a program says about its troubles, so it never waits for someone to read it.
fn listen(c: &mut Child) -> JoinHandle<String> {
    let mut e = c.stderr.take().unwrap();
    std::thread::spawn(move || {
        let mut s = vec![];
        let _ = e.read_to_end(&mut s);
        String::from_utf8_lossy(&s).into_owned()
    })
}

fn last_line(s: &str) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).next_back().unwrap_or("FFmpeg stopped without a reason.").to_string()
}

/// The ways to make a video, the graphics card's first.
fn coders(c: Codec) -> [&'static str; 4] {
    match c {
        Codec::H264 => ["h264_nvenc", "h264_vaapi", "libx264", "libopenh264"],
        Codec::Hevc => ["hevc_nvenc", "hevc_vaapi", "libx265", "libkvazaar"],
    }
}

const CARD: &str = "/dev/dri/renderD128";

/// What goes before the inputs, and what makes the picture.
fn coding(coder: &str, s: &Spec) -> (Vec<String>, Vec<String>) {
    // A picture that stands on its own every two seconds makes the video easy to cut.
    let (rate, apart) = (s.bitrate.to_string(), (s.fps * 2).to_string());
    let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let before = if coder.ends_with("_vaapi") { v(&["-vaapi_device", CARD]) } else { vec![] };
    let mut o = v(&["-c:v", coder, "-b:v", &rate, "-g", &apart]);
    match coder {
        "libx264" => o.extend(v(&["-preset", "fast", "-profile:v", "high", "-pix_fmt", "yuv420p"])),
        "libx265" => o.extend(v(&["-preset", "fast", "-pix_fmt", "yuv420p", "-x265-params", "log-level=error"])),
        c if c.ends_with("_vaapi") => o.extend(v(&["-vf", "format=nv12,hwupload"])),
        c if c.ends_with("_nvenc") => o.extend(v(&["-pix_fmt", "yuv420p"])),
        _ => o.extend(v(&["-pix_fmt", "yuv420p"])),
    }
    if s.codec == Codec::Hevc {
        // The name Apple's players look for.
        o.extend(v(&["-tag:v", "hvc1"]));
    }
    (before, o)
}

/// Whether a program ends well, and in time. One that uses the graphics card can hang.
fn ends_well(c: &mut Command, limit: Duration) -> bool {
    let Ok(mut c) = c.spawn() else { return false };
    let since = Instant::now();
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if since.elapsed() < limit => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = c.kill();
                let _ = c.wait();
                return false;
            }
        }
    }
}

/// Tries a coder on a few pictures of the real size, as a listed one may still not work here.
fn works(coder: &str, s: &Spec) -> bool {
    let (before, coding) = coding(coder, s);
    let Ok(mut c) = tool("ffmpeg") else { return false };
    c.args(before).args(["-f", "lavfi", "-i", &format!("color=gray:s={}x{}:r={},format=nv12", s.w, s.h, s.fps), "-frames:v", "3"]).args(coding).args(["-f", "null", "-"]);
    // The processor may need long for large pictures.
    let limit = if coder.contains("_") { 20 } else { 60 };
    ends_well(c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()), Duration::from_secs(limit))
}

fn coder_for(s: &Spec) -> Result<&'static str> {
    type Known = Vec<((u32, u32, Codec), &'static str)>;
    static KNOWN: Mutex<Known> = Mutex::new(Vec::new());
    let key = (s.w, s.h, s.codec);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = known.iter().find(|k| k.0 == key) {
        return Ok(k.1);
    }
    tool("ffmpeg")?;
    let Some(c) = coders(s.codec).into_iter().find(|c| works(c, s)) else {
        let name = if s.codec == Codec::Hevc { "HEVC" } else { "H.264" };
        bail!("This computer's FFmpeg could not start a {name} encoder for {} x {}.", s.w, s.h)
    };
    known.push((key, c));
    Ok(c)
}

pub struct Writer {
    /// Shared with whoever ends it when it hangs.
    c: Arc<Mutex<Child>>,
    video: Option<ChildStdin>,
    /// FFmpeg reads pictures and sound in turns of its own, so the sound waits on its own thread.
    sound: Option<Sender<Vec<i16>>>,
    sounding: Option<JoinHandle<()>>,
    said: Option<JoinHandle<String>>,
}

fn held(c: &Mutex<Child>) -> MutexGuard<'_, Child> {
    c.lock().unwrap_or_else(|e| e.into_inner())
}

impl Writer {
    pub fn open(s: &Spec, path: &Path) -> Result<Writer> {
        let (before, coding) = coding(coder_for(s)?, s);
        let mut c = tool("ffmpeg")?;
        c.arg("-y").args(before);
        let colours = ["-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"];
        c.args(["-f", "rawvideo", "-pix_fmt", "nv12", "-s", &format!("{}x{}", s.w, s.h), "-r", &s.fps.to_string()]).args(colours).args(["-i", "pipe:0"]);
        let mut pipe = None;
        if s.sound {
            let (from, to) = std::io::pipe()?;
            let fd = from.as_raw_fd();
            // Only this program gets the reading end, as its number 3.
            unsafe {
                c.pre_exec(move || {
                    let ok = if fd == 3 { libc::fcntl(3, libc::F_SETFD, 0) } else { libc::dup2(fd, 3) };
                    if ok < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
                });
            }
            // Not looked at beforehand: FFmpeg would wait for sound that only comes with later
            // pictures, which it does not take meanwhile.
            c.args(["-probesize", "32", "-analyzeduration", "0"]);
            c.args(["-f", "s16le", "-ar", &RATE.to_string(), "-ac", "2", "-i", "pipe:3", "-map", "0:v", "-map", "1:a", "-c:a", "aac", "-b:a", "192k"]);
            pipe = Some((from, to));
        }
        c.args(coding).args(colours).args(["-movflags", "+faststart", "-f", "mp4"]).arg(path);
        c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        unsafe {
            // Should the app die, it would otherwise make half a video look finished.
            c.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        let mut c = c.spawn().context("FFmpeg could not start.")?;
        let said = Some(listen(&mut c));
        let (mut sound, mut sounding) = (None, None);
        if let Some((from, mut to)) = pipe {
            drop(from);
            let (tx, rx) = channel::<Vec<i16>>();
            sounding = Some(std::thread::spawn(move || {
                for b in rx {
                    if to.write_all(bytemuck::cast_slice(&b)).is_err() {
                        return;
                    }
                }
            }));
            sound = Some(tx);
        }
        Ok(Writer { video: c.stdin.take(), c: Arc::new(Mutex::new(c)), sound, sounding, said })
    }

    /// Lets the program end and says why it failed.
    fn end(&mut self) -> Result<()> {
        self.video = None;
        self.sound = None;
        // Only looked at now and then, so that it can be stopped meanwhile.
        let ok = loop {
            if let Some(s) = held(&self.c).try_wait()? {
                break s.success();
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        if let Some(t) = self.sounding.take() {
            let _ = t.join();
        }
        let said = self.said.take().and_then(|t| t.join().ok()).unwrap_or_default();
        if !ok {
            bail!("The video could not be written. The disk may be full or disconnected. ({})", last_line(&said));
        }
        Ok(())
    }
}

impl Encoder for Writer {
    fn picture(&mut self, nv12: &[u8], _: u64) -> Result<()> {
        let Some(v) = self.video.as_mut() else { bail!("The video has already ended.") };
        if v.write_all(nv12).is_err() {
            self.end()?;
            bail!("The video could not be written.");
        }
        Ok(())
    }
    fn sound(&mut self, pcm: &[i16]) -> Result<()> {
        // When the program is gone, the next picture says so.
        if let Some(s) = &self.sound {
            let _ = s.send(pcm.to_vec());
        }
        Ok(())
    }
    fn sound_ends(&mut self) -> Result<()> {
        // It would wait for more otherwise, and take no pictures.
        self.sound = None;
        Ok(())
    }
    fn finish(mut self: Box<Self>) -> Result<()> {
        self.end()
    }
    fn breaker(&self) -> Option<Breaker> {
        let c = self.c.clone();
        Some(Box::new(move || {
            let _ = held(&c).kill();
        }))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // After `finish` it has ended, and this does nothing.
        let mut c = held(&self.c);
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn probe(path: &Path, args: &[&str]) -> Result<Value> {
    let o = tool("ffprobe")?.args(args).args(["-of", "json", "-i"]).arg(path).stdin(Stdio::null()).output().context("FFmpeg could not start.")?;
    if !o.status.success() {
        bail!("{} could not be opened as a video.", path.display());
    }
    Ok(serde_json::from_slice(&o.stdout)?)
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok())
}

pub fn info(path: &Path) -> Result<Info> {
    let v = probe(path, &["-select_streams", "v:0", "-show_streams", "-show_format"])?;
    let s = &v["streams"][0];
    let (Some(w), Some(h)) = (s["width"].as_u64(), s["height"].as_u64()) else { bail!("{} could not be opened as a video.", path.display()) };
    let fps = s["avg_frame_rate"].as_str().and_then(|r| r.split_once('/')).and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?)).filter(|f| f.is_finite() && *f > 0.0).unwrap_or(30.0);
    let long = number(&s["duration"]).or_else(|| number(&v["format"]["duration"])).unwrap_or(0.0);
    let frames = number(&s["nb_frames"]).map_or((long * fps).round() as u64, |n| n as u64);
    // FFmpeg turns the pictures of a video filmed upright.
    let turned = s["side_data_list"].as_array().into_iter().flatten().filter_map(|d| number(&d["rotation"])).any(|r| (r.round() as i64).rem_euclid(180) == 90);
    let (w, h) = if turned { (h, w) } else { (w, h) };
    Ok(Info { frames, fps, w: w as u32, h: h as u32 })
}

/// The times of a video's pictures, in the order they are shown.
fn times(path: &Path) -> Result<Vec<f64>> {
    let v = probe(path, &["-select_streams", "v:0", "-show_entries", "packet=pts_time"])?;
    let mut t: Vec<f64> = v["packets"].as_array().into_iter().flatten().filter_map(|p| number(&p["pts_time"])).collect();
    t.sort_by(f64::total_cmp);
    Ok(t)
}

/// The option for no pictures left out or doubled. Before 5.1 it had another name.
fn as_they_come() -> &'static str {
    static OLD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let old = *OLD.get_or_init(|| Command::new("ffmpeg").arg("-version").stdin(Stdio::null()).output().is_ok_and(|o| before_5_1(&String::from_utf8_lossy(&o.stdout))));
    if old { "-vsync" } else { "-fps_mode" }
}

fn before_5_1(said: &str) -> bool {
    let v = said.split_whitespace().nth(2).unwrap_or_default().trim_start_matches('n');
    let mut n = v.split(['.', '-']).map_while(|p| p.parse::<u32>().ok());
    // Builds between releases have no number, and are newer.
    n.next().is_some_and(|major| (major, n.next().unwrap_or(0)) < (5, 1))
}

/// Pictures of one video in a file, one after the other.
pub struct Reader {
    c: Child,
    from: ChildStdout,
    size: usize,
    said: Option<JoinHandle<String>>,
}

impl Reader {
    /// Every `every`-th picture of video `stream`, `px` bytes for each point.
    fn open(path: &Path, stream: &str, every: u64, (w, h): (u32, u32), px: (&str, usize)) -> Result<Reader> {
        let mut c = tool("ffmpeg")?;
        c.arg("-i").arg(path).args(["-map", stream, "-vf", &format!("select=not(mod(n\\,{every}))"), as_they_come(), "passthrough", "-f", "rawvideo", "-pix_fmt", px.0, "pipe:1"]);
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut c = c.spawn().context("FFmpeg could not start.")?;
        let said = Some(listen(&mut c));
        Ok(Reader { from: c.stdout.take().unwrap(), c, size: w as usize * h as usize * px.1, said })
    }

    fn next(&mut self) -> Result<Option<Vec<u8>>> {
        let mut b = Vec::with_capacity(self.size);
        (&mut self.from).take(self.size as u64).read_to_end(&mut b)?;
        if b.len() == self.size {
            return Ok(Some(b));
        }
        if !self.c.wait()?.success() {
            let said = self.said.take().and_then(|t| t.join().ok()).unwrap_or_default();
            bail!("This video's pictures could not be read. ({})", last_line(&said));
        }
        Ok(None)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.c.kill();
        let _ = self.c.wait();
    }
}

pub fn frames(path: &Path, f: &mut dyn FnMut(u64, u64, Duration, &crate::jpeg::Rgb) -> Result<()>) -> Result<()> {
    let i = info(path)?;
    let at = times(path)?;
    let mut r = Reader::open(path, "0:v:0", 1, (i.w, i.h), ("rgb24", 3))?;
    let mut n = 0u64;
    while let Some(px) = r.next()? {
        let t = at.get(n as usize).copied().unwrap_or(n as f64 / i.fps);
        f(n, i.frames.max(n + 1), Duration::from_secs_f64(t.max(0.0)), &crate::jpeg::Rgb { w: i.w as usize, h: i.h as usize, px })?;
        n += 1;
    }
    Ok(())
}

/// Both lens videos of a clip in step: `f` gets the number, the size and the two pictures as RGBA.
pub fn pairs(path: &Path, every: u64, f: &mut dyn FnMut(u64, (u32, u32), [Vec<u8>; 2]) -> Result<bool>) -> Result<()> {
    let every = every.max(1);
    let v = probe(path, &["-select_streams", "v", "-show_entries", "stream=index,codec_name,width,height"])?;
    let lenses: Vec<(u64, u32, u32)> = v["streams"].as_array().into_iter().flatten().filter(|s| s["codec_name"] == "hevc").filter_map(|s| Some((s["index"].as_u64()?, s["width"].as_u64()? as u32, s["height"].as_u64()? as u32))).collect();
    let [a, b, ..] = lenses[..] else { bail!("This clip's lens videos could not be found.") };
    if (a.1, a.2) != (b.1, b.2) {
        bail!("This clip's lens videos differ in size.");
    }
    let size = (a.1, a.2);
    let open = |i: u64| Reader::open(path, &format!("0:{i}"), every, size, ("rgba", 4));
    let (mut x, mut y) = (open(a.0)?, open(b.0)?);
    let mut n = 0;
    while let (Some(p), Some(q)) = (x.next()?, y.next()?) {
        if !f(n, size, [p, q])? {
            break;
        }
        n += every;
    }
    Ok(())
}

/// Opus packets put back in an Ogg file, which FFmpeg decodes at the end.
pub struct Opus {
    ogg: Vec<u8>,
    page: u32,
    at: u64,
    /// The program once it decodes, and what comes out of it.
    going: Option<(Child, ChildStdout)>,
}

fn crc(b: &[u8]) -> u32 {
    b.iter().fold(0u32, |c, v| (0..8).fold(c ^ (*v as u32) << 24, |c, _| if c >> 31 != 0 { c << 1 ^ 0x04c1_1db7 } else { c << 1 }))
}

impl Opus {
    pub fn new(head: &[u8]) -> Opus {
        let mut me = Opus { ogg: vec![], page: 0, at: 0, going: None };
        // Nothing is skipped at the start, as with the other systems' decoders.
        let mut head = head.to_vec();
        if head.len() >= 12 {
            head[10..12].fill(0);
        }
        me.put(&head);
        me.put(b"OpusTags\x00\x00\x00\x00\x00\x00\x00\x00");
        me
    }

    fn put(&mut self, packet: &[u8]) {
        let from = self.ogg.len();
        self.ogg.extend(b"OggS\x00");
        self.ogg.push(if self.page == 0 { 2 } else { 0 });
        self.ogg.extend(self.at.to_le_bytes());
        self.ogg.extend(1u32.to_le_bytes());
        self.ogg.extend(self.page.to_le_bytes());
        self.ogg.extend([0; 4]);
        let full = packet.len() / 255;
        self.ogg.push(full as u8 + 1);
        self.ogg.extend(std::iter::repeat_n(255u8, full));
        self.ogg.push((packet.len() % 255) as u8);
        self.ogg.extend(packet);
        let sum = crc(&self.ogg[from..]);
        self.ogg[from + 22..from + 26].copy_from_slice(&sum.to_le_bytes());
        self.page += 1;
    }

    pub fn feed(&mut self, packet: &[u8]) {
        // The longest packet Opus allows is far below what one page holds.
        if !packet.is_empty() && packet.len() < 255 * 254 {
            self.at += crate::opus::samples(packet);
            self.put(packet);
        }
    }

    /// Gives the next few seconds of the decoded song, and says whether there may be more. All of a
    /// long one at once would fill the memory.
    pub fn next(&mut self, channels: usize, out: &mut Vec<f32>) -> Result<bool> {
        let first = self.going.is_none();
        if first {
            let mut c = tool("ffmpeg")?;
            c.args(["-f", "ogg", "-i", "pipe:0", "-f", "f32le", "-ar", &RATE.to_string(), "-ac", &channels.to_string(), "pipe:1"]);
            let mut c = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("FFmpeg could not start.")?;
            let (mut to, from, ogg) = (c.stdin.take().unwrap(), c.stdout.take().unwrap(), std::mem::take(&mut self.ogg));
            self.going = Some((c, from));
            // Ends by itself when the program does.
            std::thread::spawn(move || {
                let _ = to.write_all(&ogg);
            });
        }
        let Some((_, from)) = &mut self.going else { return Ok(false) };
        let room = 1 << 20;
        let mut b = Vec::with_capacity(room);
        from.take(room as u64).read_to_end(&mut b)?;
        if first && b.is_empty() {
            bail!("The song could not be read.");
        }
        out.extend(b.as_chunks::<4>().0.iter().map(|v| f32::from_le_bytes(*v)));
        Ok(b.len() == room)
    }
}

impl Drop for Opus {
    fn drop(&mut self) {
        if let Some((c, _)) = &mut self.going {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_to_install_it() {
        assert_eq!(install_for("NAME=\"Linux Mint\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"), Some("sudo apt install ffmpeg"));
        assert_eq!(install_for("ID=fedora\nVERSION_ID=43\n"), Some("sudo dnf install ffmpeg-free"));
        assert_eq!(install_for("ID=manjaro\nID_LIKE=arch\n"), Some("sudo pacman -S ffmpeg"));
        assert_eq!(install_for("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n"), Some("sudo zypper install ffmpeg"));
        assert_eq!(install_for("ID=nixos\n"), None);
    }

    #[test]
    fn knows_an_old_one() {
        for (v, old) in [("4.4.2-0ubuntu0.22.04.1", true), ("5.0.1", true), ("5.1.6-0+deb12u1", false), ("n7.1", false), ("8.0", false), ("N-118193-g5f38c82536", false)] {
            assert_eq!(before_5_1(&format!("ffmpeg version {v} Copyright (c)")), old, "{v}");
        }
        assert!(!before_5_1(""));
    }

    #[test]
    fn both_lens_videos_are_read_in_step() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("two.mp4");
        // One lens gets brighter, the other darker, so a slip would show.
        let made = tool("ffmpeg").unwrap()
            .args(["-f", "lavfi", "-i", "color=black:s=128x128:r=10:d=1.2,format=yuv420p,geq=lum='40+N*8':cb=128:cr=128", "-f", "lavfi", "-i", "color=black:s=128x128:r=10:d=1.2,format=yuv420p,geq=lum='200-N*8':cb=128:cr=128"])
            .args(["-map", "0:v", "-map", "1:v", "-c:v", "libx265", "-x265-params", "log-level=error"])
            .arg(&p)
            .status()
            .unwrap();
        assert!(made.success());
        let mut seen = vec![];
        pairs(&p, 3, &mut |n, size, [a, b]| {
            assert_eq!((size, a.len(), b.len()), ((128, 128), 128 * 128 * 4, 128 * 128 * 4));
            seen.push((n, a[0] as i32, b[0] as i32));
            Ok(true)
        })
        .unwrap();
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 3, 6, 9]);
        assert!(seen.windows(2).all(|w| w[1].1 > w[0].1 + 15 && w[1].2 < w[0].2 - 15), "{seen:?}");
        // Stopping early is fine.
        let mut n = 0;
        pairs(&p, 1, &mut |_, _, _| { n += 1; Ok(n < 2) }).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn a_video_with_a_song_has_all_of_both() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("song.mp4");
        let s = Spec { w: 320, h: 180, fps: 30, codec: Codec::H264, bitrate: 1_000_000, sound: true };
        let (to, (done, written)) = (p.clone(), channel());
        std::thread::spawn(move || {
            let mut w = Writer::open(&s, &to).unwrap();
            let nv12 = vec![128u8; 320 * 180 * 3 / 2];
            let tone: Vec<i16> = (0..RATE * 5).flat_map(|i| [((i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 9000.0) as i16; 2]).collect();
            for (n, part) in tone.chunks(RATE as usize / 30 * 2).enumerate() {
                w.picture(&nv12, n as u64).unwrap();
                w.sound(part).unwrap();
            }
            Box::new(w).finish().unwrap();
            done.send(()).unwrap();
        });
        // When sound is missing, FFmpeg waits for it and takes no more pictures.
        written.recv_timeout(Duration::from_secs(120)).expect("the video gets written");
        assert_eq!(info(&p).unwrap().frames, 150);
        let heard = crate::audio::load(&p, 0.0, 60.0).unwrap();
        assert!((heard.seconds() - 5.0).abs() < 0.1, "{} s of sound", heard.seconds());
        // A second from its middle is still 440 Hz.
        let ups = heard.pcm[RATE as usize * 4..RATE as usize * 6].as_chunks::<2>().0.windows(2).filter(|w| w[0][0] < 0.0 && w[1][0] >= 0.0).count();
        assert!((438..=442).contains(&ups), "{ups}");
    }

    #[test]
    fn a_program_that_hangs_is_ended() {
        let t = Instant::now();
        assert!(!ends_well(Command::new("sleep").arg("30"), Duration::from_millis(200)));
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(ends_well(&mut Command::new("true"), Duration::from_secs(20)) && !ends_well(&mut Command::new("false"), Duration::from_secs(20)));
    }

    #[test]
    fn an_ffmpeg_that_hangs_can_be_stopped() {
        let d = tempfile::tempdir().unwrap();
        let s = Spec { w: 1280, h: 720, fps: 30, codec: Codec::H264, bitrate: 1_000_000, sound: false };
        let mut w = Writer::open(&s, &d.path().join("v.mp4")).unwrap();
        let (stop, id) = (w.breaker().unwrap(), held(&w.c).id());
        // Asleep it takes no more pictures.
        unsafe { libc::kill(id as i32, libc::SIGSTOP) };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = (0..200).try_for_each(|n| w.picture(&vec![128u8; 1280 * 720 * 3 / 2], n));
            let _ = tx.send(r);
        });
        assert!(rx.recv_timeout(Duration::from_secs(1)).is_err(), "it waits");
        stop();
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap().is_err());
    }

    #[test]
    fn a_video_that_cannot_be_written_says_so() {
        let s = Spec { w: 320, h: 180, fps: 30, codec: Codec::H264, bitrate: 1_000_000, sound: false };
        let mut w = Writer::open(&s, Path::new("/nowhere/at/all.mp4")).unwrap();
        let nv12 = vec![128u8; 320 * 180 * 3 / 2];
        let r = (0..200).try_for_each(|n| w.picture(&nv12, n)).and_then(|()| Box::new(w).finish());
        assert!(r.unwrap_err().to_string().contains("could not be written"));
    }
}
