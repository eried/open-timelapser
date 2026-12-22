//! Osmo 360 `.OSV` clips: two fisheye lens videos, the camera's own small stitched preview and
//! data streams, in one MP4. Only ever read; the clip stays as it is.

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use crate::jpeg::Rgb;
use crate::render::Gpu;
use crate::stitch::Rig;

/// What a clip holds, from its headers alone.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Clip {
    pub path: PathBuf,
    /// Photos in the clip: one per lens video frame.
    pub frames: u64,
    /// Size of each lens picture.
    pub lens: (u32, u32),
    /// The camera's own stitched picture is there.
    pub has_preview: bool,
    /// Where the camera's stitched cover picture (a JPEG) is in the file.
    #[serde(skip)]
    pub cover_at: Option<(u64, u64)>,
    /// Recording start, seconds since 1970, UTC.
    pub start_utc: i64,
    /// Recording start in the camera's local time (from the file name), as seconds since 1970.
    pub start_local: Option<i64>,
    /// Real seconds between photos.
    pub interval_s: f64,
    /// The file's date, which the interval comes from, was lost, so the interval is `USUAL_S`.
    pub guessed: bool,
    pub bytes: u64,
}

/// A box: where its contents start, where it ends, and its kind.
type MpBox = (u64, u64, [u8; 4]);

fn at(f: &mut File, pos: u64, n: usize) -> Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    f.seek(SeekFrom::Start(pos))?;
    f.read_exact(&mut b)?;
    Ok(b)
}

fn be32(b: &[u8], i: usize) -> u64 {
    u32::from_be_bytes(b[i..i + 4].try_into().unwrap()) as u64
}

/// The boxes between `from` and `to`, reading only their headers.
fn boxes(f: &mut File, from: u64, to: u64) -> Result<Vec<MpBox>> {
    let mut out = Vec::new();
    let mut pos = from;
    while pos + 8 <= to {
        let h = at(f, pos, 8)?;
        let kind: [u8; 4] = h[4..8].try_into().unwrap();
        let (body, end) = match be32(&h, 0) {
            1 => (pos + 16, pos + u64::from_be_bytes(at(f, pos + 8, 8)?.try_into().unwrap())),
            0 => (pos + 8, to),
            n => (pos + 8, pos + n),
        };
        if end < body || end > to {
            bail!("The clip's headers are damaged.");
        }
        out.push((body, end, kind));
        pos = end;
    }
    Ok(out)
}

fn inside(f: &mut File, b: MpBox, kind: &[u8; 4]) -> Result<Option<MpBox>> {
    Ok(boxes(f, b.0, b.1)?.into_iter().find(|x| &x.2 == kind))
}

/// A video track: its picture format, size and number of pictures.
struct Track {
    format: [u8; 4],
    w: u32,
    h: u32,
    samples: u64,
}

fn track(f: &mut File, trak: MpBox) -> Result<Option<Track>> {
    let Some(mdia) = inside(f, trak, b"mdia")? else { return Ok(None) };
    let Some(hdlr) = inside(f, mdia, b"hdlr")? else { return Ok(None) };
    if at(f, hdlr.0 + 8, 4)? != b"vide" {
        return Ok(None);
    }
    let Some(minf) = inside(f, mdia, b"minf")? else { return Ok(None) };
    let Some(stbl) = inside(f, minf, b"stbl")? else { return Ok(None) };
    let (Some(stsd), Some(stsz)) = (inside(f, stbl, b"stsd")?, inside(f, stbl, b"stsz")?) else { return Ok(None) };
    let e = at(f, stsd.0 + 8, 36)?;
    let z = at(f, stsz.0, 12)?;
    Ok(Some(Track {
        format: e[4..8].try_into().unwrap(),
        w: u16::from_be_bytes([e[32], e[33]]) as u32,
        h: u16::from_be_bytes([e[34], e[35]]) as u32,
        samples: be32(&z, 8),
    }))
}

pub fn read(path: &Path) -> Result<Clip> {
    let mut f = File::open(path).with_context(|| format!("{} could not be opened.", path.display()))?;
    let meta = f.metadata()?;
    let len = meta.len();
    if len == 0 {
        bail!("{} is empty (0 bytes): the recording was probably cut short.", path.display());
    }
    let not_osmo = || anyhow::anyhow!("{} is not an Osmo 360 clip.", path.display());
    let moov = boxes(&mut f, 0, len).map_err(|_| not_osmo())?.into_iter().find(|b| &b.2 == b"moov").ok_or_else(not_osmo)?;
    let mut created = None;
    let mut tracks = Vec::new();
    for b in boxes(&mut f, moov.0, moov.1)? {
        match &b.2 {
            b"mvhd" => {
                let h = at(&mut f, b.0, 12)?;
                created = Some(if h[0] == 1 { u64::from_be_bytes(h[4..12].try_into().unwrap()) } else { be32(&h, 4) });
            }
            b"trak" => tracks.extend(track(&mut f, b)?),
            _ => {}
        }
    }
    let lenses: Vec<&Track> = tracks.iter().filter(|t| matches!(&t.format, b"hvc1" | b"hev1")).collect();
    if lenses.len() < 2 {
        return Err(not_osmo());
    }
    let cover_at = find_cover(&mut f, moov)?;
    let start_utc = created.context("The clip has no start time.")? as i64 - FROM_1904 as i64;
    let end = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(start_utc, |d| d.as_secs() as i64);
    let frames = lenses[0].samples;
    let interval_s = interval(start_utc, end, frames);
    // Some ways of copying give the file a new date, or its start: too long or no time at all.
    let guessed = frames > 1 && !(f64::MIN_POSITIVE..=LONGEST_S).contains(&interval_s);
    Ok(Clip {
        path: path.to_path_buf(),
        frames,
        lens: (lenses[0].w, lenses[0].h),
        has_preview: cover_at.is_some(),
        cover_at,
        start_utc,
        start_local: local_stamp(&path.file_stem().unwrap_or_default().to_string_lossy()),
        interval_s: if guessed { USUAL_S } else { interval_s },
        guessed,
        bytes: len,
    })
}

/// The cover picture's JPEG: `moov/udta/meta/ilst/covr/data`, after the data box's own 8 bytes.
fn find_cover(f: &mut File, moov: MpBox) -> Result<Option<(u64, u64)>> {
    let Some(udta) = inside(f, moov, b"udta")? else { return Ok(None) };
    let Some(meta) = inside(f, udta, b"meta")? else { return Ok(None) };
    // `meta` is a full box: 4 bytes of version and flags before its contents.
    let Some(ilst) = inside(f, (meta.0 + 4, meta.1, meta.2), b"ilst")? else { return Ok(None) };
    let Some(covr) = inside(f, ilst, b"covr")? else { return Ok(None) };
    let Some(data) = inside(f, covr, b"data")? else { return Ok(None) };
    Ok((data.1 > data.0 + 8).then_some((data.0 + 8, data.1 - data.0 - 8)))
}

/// The camera's own stitched picture of the clip, as JPEG bytes.
pub fn cover(clip: &Clip) -> Result<Vec<u8>> {
    let (from, len) = clip.cover_at.context("This clip has no preview to line the lenses up with.")?;
    at(&mut File::open(&clip.path)?, from, len as usize)
}

/// Longer between photos than this is taken for a file whose date was changed.
const LONGEST_S: f64 = 300.0;

/// Seconds between photos when the file can't say.
const USUAL_S: f64 = 5.0;

/// Real seconds between photos: the recording time over the photo count. Camera timelapse
/// intervals are whole or half seconds, so longer ones are rounded to the nearest half.
pub fn interval(start_utc: i64, end_utc: i64, frames: u64) -> f64 {
    let s = (end_utc - start_utc).max(0) as f64 / frames.max(1) as f64;
    if s > 1.0 { (s * 2.0).round() / 2.0 } else { s }
}

/// The local time in a name like `CAM_20260924220639_0012_D`, as seconds since 1970.
pub fn local_stamp(name: &str) -> Option<i64> {
    let d = name.strip_prefix("CAM_")?.get(..14)?;
    if !d.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| d[a..b].parse::<i64>().unwrap();
    let (mo, day, h, mi, s) = (n(4, 6), n(6, 8), n(8, 10), n(10, 12), n(12, 14));
    if !(1..=12).contains(&mo) || !(1..=31).contains(&day) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    Some(crate::catalog::days_from_civil(n(0, 4), mo, day) * 86400 + h * 3600 + mi * 60 + s)
}

/// The size of the photos a clip becomes.
pub const OUT: (u32, u32) = (7680, 3840);

/// About how big one stitched photo is: measured 10.1 MB on a bright clip, rounded up.
pub const BYTES_PER_PHOTO: u64 = 10_500_000;

/// `2026-09-24 22:06`: the clip's start in the camera's local time.
pub fn start_text(c: &Clip) -> String {
    let s = c.start_local.unwrap_or(c.start_utc);
    let (y, mo, d) = crate::overlay::civil(s.div_euclid(86_400));
    let t = s.rem_euclid(86_400);
    format!("{y:04}-{mo:02}-{d:02} {:02}:{:02}", t / 3600, t / 60 % 60)
}

/// The name ends in `.osv`, in any case.
pub fn is_clip(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("osv"))
}

/// A cover darker than this (0 to 1) says too little to line the lenses up with.
pub const DARK_COVER: f32 = 0.08;

/// One frame of both lenses, 4 bytes a pixel, rows packed.
pub struct Fish {
    pub w: u32,
    pub h: u32,
    /// Blue, green, red, unused; else red, green, blue, unused.
    pub bgra: bool,
    pub px: [Vec<u8>; 2],
}

impl Fish {
    pub fn rgb(&self, i: usize) -> Rgb {
        let (r, b) = if self.bgra { (2, 0) } else { (0, 2) };
        Rgb { w: self.w as usize, h: self.h as usize, px: self.px[i].chunks_exact(4).flat_map(|p| [p[r], p[1], p[b]]).collect() }
    }
}

/// Where a clip's pictures come from: the real file, or a made-up one in tests.
pub trait Source {
    fn clip(&self) -> &Clip;
    /// Every `every`-th frame from the first, with its number.
    fn frames(&mut self, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<()>) -> Result<()>;
    /// The first frame, the one the cover shows.
    fn first(&mut self) -> Result<Fish>;
    /// The camera's own stitched picture.
    fn cover(&mut self) -> Result<Rgb>;
    /// Another clip from the same camera with a cover to line the lenses up on, for when
    /// this one is too dark.
    fn neighbour(&self) -> Option<Box<dyn Source>> {
        None
    }
}

/// Stitches every `every`-th photo of the clip into a new folder inside `out`, named and dated
/// like a camera's, lens values from `lenses` (fitted and saved there when missing).
#[allow(clippy::too_many_arguments)]
pub fn to_photos(src: &mut dyn Source, every: u32, size: (u32, u32), out: &Path, lenses: &Path, gpu: Arc<Gpu>, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf> {
    let clip = src.clip().clone();
    let every = every.max(1) as u64;
    let photos = clip.frames.div_ceil(every);
    if photos < crate::catalog::MIN_FRAMES as u64 {
        bail!("This clip gives only {photos} {} this way; a timelapse needs at least 3.", if photos == 1 { "photo" } else { "photos" });
    }
    if !clip.has_preview {
        bail!("This clip has no preview to line the lenses up with.");
    }
    let rig = lens_values(src, lenses, stop)?;
    let local = clip.start_local.unwrap_or(clip.start_utc);
    let stamp = crate::video_in::stamp_of(local);
    let name = clip.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let dir = crate::video_in::new_folder(out, &name, &stamp)?;
    let r = stitch_all(src, every, size, &dir, &stamp, &rig, gpu, stop, progress);
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    r?;
    Ok(dir)
}

#[allow(clippy::too_many_arguments)]
fn stitch_all(src: &mut dyn Source, every: u64, size: (u32, u32), dir: &Path, stamp: &str, rig: &Rig, gpu: Arc<Gpu>, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let clip = src.clip().clone();
    let local_ms = clip.start_local.unwrap_or(clip.start_utc) * 1000;
    let utc = UNIX_EPOCH + std::time::Duration::from_secs(clip.start_utc.max(0) as u64);
    let failed: std::sync::Mutex<Option<anyhow::Error>> = Default::default();
    let broken = AtomicBool::new(false);
    let (tx, rx) = std::sync::mpsc::sync_channel::<(u64, Rgb)>(2);
    let rx = std::sync::Mutex::new(rx);
    // JPEG writing is the slow part, so three writers work while the next photo is stitched.
    let write = |k: u64, p: Rgb| -> Result<()> {
        let at = (k as f64 * clip.interval_s * 1000.0).round() as i64;
        let s = crate::jpeg::Stamp { local_ms: local_ms + at, model: "Osmo 360 II".into(), w: p.w as u32, h: p.h as u32 };
        let path = dir.join(format!("IMG_{stamp}_00_{:05}.jpg", k / every + 1));
        std::fs::write(&path, crate::jpeg::encode_stamped(&p.px, p.w, p.h, 92, &s)?).with_context(|| format!("{} could not be written.", path.display()))?;
        std::fs::File::options().write(true).open(&path)?.set_modified(utc + std::time::Duration::from_millis(at.max(0) as u64))?;
        Ok(())
    };
    std::thread::scope(|scope| -> Result<()> {
        for _ in 0..3 {
            scope.spawn(|| loop {
                let Ok((k, p)) = rx.lock().unwrap().recv() else { return };
                if let Err(e) = write(k, p) {
                    failed.lock().unwrap().get_or_insert(e);
                    broken.store(true, Ordering::Relaxed);
                }
            });
        }
        let mut stitcher: Option<crate::render::stitch::Stitcher> = None;
        let r = src.frames(every, &mut |k, f| {
            unless_stopped(stop)?;
            if broken.load(Ordering::Relaxed) {
                bail!("a photo could not be written");
            }
            progress(k / every + 1, clip.frames.div_ceil(every));
            if stitcher.is_none() {
                stitcher = Some(crate::render::stitch::Stitcher::new(gpu.clone(), (f.w, f.h), size, f.bgra)?);
            }
            let p = stitcher.as_ref().unwrap().run(rig, [&f.px[0], &f.px[1]])?;
            tx.send((k, p)).map_err(|_| anyhow::anyhow!("a photo could not be written"))?;
            Ok(())
        });
        drop(tx);
        r
    })
    .and_then(|()| failed.lock().unwrap().take().map_or(Ok(()), Err))
    .map_err(|e| failed.lock().unwrap().take().unwrap_or(e))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Camera {
    rig: Rig,
    /// How much detail the cover it was fitted on had (see `detail`).
    detail: f32,
}

/// The clip's saved lens values; else fitted on its cover, or borrowed from the camera's best
/// fit when the cover is too dark to say much.
fn lens_values(src: &mut dyn Source, dir: &Path, stop: &AtomicBool) -> Result<Rig> {
    let c = src.clip().clone();
    let own = dir.join(fit_name(&c));
    if let Some(r) = std::fs::read(&own).ok().and_then(|b| serde_json::from_slice::<Rig>(&b).ok()) {
        return Ok(r);
    }
    let cover = src.cover()?;
    let detail = detail(&cover);
    let camera = dir.join(format!("camera-{}.json", c.lens.0));
    let best = std::fs::read(&camera).ok().and_then(|b| serde_json::from_slice::<Camera>(&b).ok());
    std::fs::create_dir_all(dir).with_context(|| format!("The folder {} could not be made.", dir.display()))?;
    let rig = match (best, detail.is_none()) {
        // Too dark to fit the lenses on: their shape comes from a brighter clip of the same
        // camera (the camera's best, or else the most detailed beside this one) and only how the
        // camera stood is found here.
        (Some(b), true) => level(src, b.rig, cover, stop)?,
        (None, true) => match src.neighbour().map(|mut other| lens_values(other.as_mut(), dir, stop)) {
            Some(Ok(borrowed)) => level(src, borrowed, cover, stop)?,
            Some(Err(e)) if stop.load(Ordering::Relaxed) => return Err(e),
            // None beside it, or a broken one. Its own fit is the best there is for now, but not
            // kept: once the camera has a better one, the next import of this clip uses that.
            _ => return fit_own(src, cover, detail, &camera, None, stop),
        },
        (best, false) => fit_own(src, cover, detail, &camera, best, stop)?,
    };
    std::fs::write(&own, serde_json::to_vec(&rig)?)?;
    Ok(rig)
}

/// `borrowed` turned as a whole to match this clip's first frame to its cover.
fn level(src: &mut dyn Source, borrowed: Rig, cover: Rgb, stop: &AtomicBool) -> Result<Rig> {
    let f = src.first()?;
    let r = crate::stitch::level(borrowed, &[([f.rgb(0), f.rgb(1)], cover)], stop);
    unless_stopped(stop)?;
    Ok(r)
}

fn unless_stopped(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    Ok(())
}

/// How much there is to line the lenses up on in a cover: the spread of its brightness, 0 to
/// 1, or none when it is darker on average than `DARK_COVER`. A washed-out cover is bright but
/// has little spread.
fn detail(p: &Rgb) -> Option<f32> {
    let mean = p.px.iter().map(|v| *v as f64).sum::<f64>() / p.px.len().max(1) as f64;
    (mean / 255.0 >= DARK_COVER as f64).then(|| crate::stitch::spread(p))
}

/// Fits the clip's first frame to its cover; a bright fit better than the camera's becomes it.
fn fit_own(src: &mut dyn Source, cover: Rgb, detail: Option<f32>, camera: &Path, best: Option<Camera>, stop: &AtomicBool) -> Result<Rig> {
    let f = src.first()?;
    let fish = [f.rgb(0), f.rgb(1)];
    let r = crate::stitch::fit(crate::stitch::seed([&fish[0], &fish[1]]), &[(fish, cover)], stop);
    unless_stopped(stop)?;
    if let Some(detail) = detail.filter(|d| best.is_none_or(|b| b.detail < *d)) {
        std::fs::write(camera, serde_json::to_vec(&Camera { rig: r, detail })?)?;
    }
    Ok(r)
}

/// The cover as a small JPEG, for lists.
pub fn thumb(path: &Path, out: &Path) -> Result<()> {
    let j = crate::jpeg::decode(&cover(&read(path)?)?)?.resize(480, 240);
    std::fs::write(out, crate::jpeg::encode(&j.px, j.w, j.h, 85)?)?;
    Ok(())
}

/// The file the lens values of a clip are saved in.
pub fn fit_name(c: &Clip) -> String {
    format!("{}-{}.json", c.path.file_name().unwrap_or_default().to_string_lossy(), c.bytes)
}

/// Both lens videos read in step: `f` gets every `every`-th pair and says whether to go on.
#[cfg(windows)]
fn pairs(path: &Path, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    use std::collections::VecDeque;
    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::*;
    let every = every.max(1);
    unsafe {
        let _started = crate::video_in::mf::start()?;
        let mut a = None;
        MFCreateAttributes(&mut a, 1)?;
        let a = a.context("no attributes")?;
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &a).with_context(|| format!("{} could not be opened as a video.", path.display()))?;
        let mut lenses = Vec::new();
        for i in 0..64u32 {
            match r.GetNativeMediaType(i, 0) {
                Ok(t) if t.GetGUID(&MF_MT_MAJOR_TYPE)? == MFMediaType_Video && t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_HEVC => lenses.push(i),
                Ok(_) => {}
                Err(e) if e.code() == MF_E_INVALIDSTREAMNUMBER => break,
                Err(_) => {}
            }
        }
        if lenses.len() < 2 {
            bail!("This clip's lens videos could not be found. Windows may need the HEVC video extension.");
        }
        let lenses = [lenses[0], lenses[1]];
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        let mut size = (0u32, 0u32);
        let mut stride = [0i32; 2];
        for (i, &s) in lenses.iter().enumerate() {
            r.SetStreamSelection(s, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            r.SetCurrentMediaType(s, None, &t).context("This clip's lens videos could not be decoded. Windows may need the HEVC video extension.")?;
            let t = r.GetCurrentMediaType(s)?;
            let v = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            size = ((v >> 32) as u32, v as u32);
            stride[i] = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(size.0 as i32 * 4, |s| s as i32);
        }
        let (w, h) = (size.0 as usize, size.1 as usize);
        let mut count = [0u64; 2];
        let mut ended = [false; 2];
        let mut queue: [VecDeque<(u64, Vec<u8>)>; 2] = Default::default();
        while !(ended[0] && ended[1]) {
            let (mut at, mut flags, mut sample) = (0u32, 0u32, None);
            r.ReadSample(MF_SOURCE_READER_ANY_STREAM.0 as u32, 0, Some(&mut at), Some(&mut flags), None, Some(&mut sample))?;
            let Some(slot) = lenses.iter().position(|&s| s == at) else { continue };
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                ended[slot] = true;
            }
            let Some(sample) = sample else { continue };
            let k = count[slot];
            count[slot] += 1;
            if k % every != 0 {
                continue;
            }
            let b = sample.ConvertToContiguousBuffer()?;
            let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
            b.Lock(&mut p, None, Some(&mut len))?;
            let bytes = std::slice::from_raw_parts(p, len as usize);
            let row = stride[slot].unsigned_abs() as usize;
            let mut px = vec![0u8; w * h * 4];
            for y in 0..h {
                let from = if stride[slot] < 0 { h - 1 - y } else { y } * row;
                if from + w * 4 <= bytes.len() {
                    px[y * w * 4..(y + 1) * w * 4].copy_from_slice(&bytes[from..from + w * 4]);
                }
            }
            b.Unlock()?;
            queue[slot].push_back((k, px));
            while let (Some(x), Some(y)) = (queue[0].front(), queue[1].front()) {
                if x.0 != y.0 {
                    // One lens lost a picture: drop the older one.
                    let older = if x.0 < y.0 { 0 } else { 1 };
                    queue[older].pop_front();
                    continue;
                }
                let (k, a) = queue[0].pop_front().unwrap();
                let (_, b) = queue[1].pop_front().unwrap();
                if !f(k, Fish { w: size.0, h: size.1, bgra: true, px: [a, b] })? {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

/// Both lens videos read in step: `f` gets every `every`-th pair and says whether to go on.
#[cfg(target_os = "android")]
fn pairs(path: &Path, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    use crate::ndk::{streams, Reader};
    let every = every.max(1);
    let s = streams(path, "video/hevc")?;
    if s.len() < 2 {
        bail!("This clip's lens videos could not be found.");
    }
    let open = |i: usize| Reader::open(path, Some(i)).context("This phone can't read this clip's lens videos.");
    let mut a = open(s[0])?;
    if let Ok(mut b) = open(s[1]) {
        let keep = |n: u64, _| n % every == 0;
        while let (Some(x), Some(y)) = (a.next(&keep)?, b.next(&keep)?) {
            if !f(x.n, Fish { w: x.w as u32, h: x.h as u32, bgra: false, px: [x.rgba, y.rgba] })? {
                break;
            }
        }
        return Ok(());
    }
    drop(a);
    in_turns(path, [s[0], s[1]], every, f)
}

/// Some phones decode only one video this large at a time, so there the lenses take turns.
#[cfg(target_os = "android")]
fn in_turns(path: &Path, s: [usize; 2], every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    use crate::ndk::{times, Picture, Reader};
    let (ta, tb) = (times(path, s[0])?, times(path, s[1])?);
    let wanted: Vec<usize> = (0..ta.len().min(tb.len())).step_by(every as usize).collect();
    // Each picture takes 60 MB while it waits for the other lens.
    for turn in wanted.chunks(TURN) {
        let read = |stream: usize, t: &[std::time::Duration], got: &mut dyn FnMut(usize, Picture) -> Result<bool>| -> Result<()> {
            let mut r = Reader::open(path, Some(stream))?;
            r.seek(t[turn[0]]);
            for &n in turn {
                let Some(p) = r.next(&|_, at| at == t[n])? else { bail!("A picture of this clip could not be read.") };
                if !got(n, p)? {
                    break;
                }
            }
            Ok(())
        };
        let mut first = std::collections::VecDeque::new();
        read(s[0], &ta, &mut |_, p| {
            first.push_back(p);
            Ok(true)
        })?;
        let mut on = true;
        read(s[1], &tb, &mut |n, p| {
            let x: Picture = first.pop_front().context("a picture went missing")?;
            on = f(n as u64, Fish { w: x.w as u32, h: x.h as u32, bgra: false, px: [x.rgba, p.rgba] })?;
            Ok(on)
        })?;
        if !on {
            break;
        }
    }
    Ok(())
}

/// How many pictures of one lens are read before the other gets its turn.
#[cfg(target_os = "android")]
const TURN: usize = 10;

#[cfg(not(any(windows, target_os = "android")))]
fn pairs(_: &Path, _: u64, _: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    bail!("Reading .OSV clips is not available on this system yet.")
}

/// Says in plain words when this device can't decode the clip, before anything is started.
pub fn check(c: &Clip) -> Result<()> {
    #[cfg(target_os = "android")]
    {
        let s = crate::ndk::streams(&c.path, "video/hevc")?;
        let Some(&s) = s.first() else { bail!("This clip's lens videos could not be found.") };
        if crate::ndk::Reader::open(&c.path, Some(s)).is_err() {
            bail!("This phone's video chip can't read clips this large. Convert it with Open Timelapser on a computer, then bring the photos here.");
        }
    }
    let _ = c;
    Ok(())
}

/// A real clip read through the system's video decoders.
pub struct MfSource {
    clip: Clip,
}

impl MfSource {
    pub fn open(path: &Path) -> Result<MfSource> {
        Ok(MfSource { clip: read(path)? })
    }
}

impl Source for MfSource {
    fn clip(&self) -> &Clip {
        &self.clip
    }
    fn frames(&mut self, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<()>) -> Result<()> {
        pairs(&self.clip.path, every, &mut |k, fish| f(k, fish).map(|()| true))
    }
    fn first(&mut self) -> Result<Fish> {
        let mut got = None;
        pairs(&self.clip.path, 1, &mut |_, fish| {
            got = Some(fish);
            Ok(false)
        })?;
        got.context("No pictures could be read from this clip.")
    }
    fn cover(&mut self) -> Result<Rgb> {
        crate::jpeg::decode(&cover(&self.clip)?)
    }
    /// The other clip in the same folder, with lenses of the same size, whose cover has the most
    /// detail.
    fn neighbour(&self) -> Option<Box<dyn Source>> {
        let dir = self.clip.path.parent()?;
        let mut best: Option<(f32, Clip)> = None;
        for p in crate::catalog::clips(&[dir.to_path_buf()]) {
            if p == self.clip.path {
                continue;
            }
            let Ok(c) = read(&p) else { continue };
            if c.lens != self.clip.lens {
                continue;
            }
            let Some(d) = cover(&c).ok().and_then(|b| crate::jpeg::decode(&b).ok()).and_then(|j| detail(&j)) else { continue };
            if best.as_ref().is_none_or(|b| d > b.0) {
                best = Some((d, c));
            }
        }
        best.map(|(_, clip)| Box::new(MfSource { clip }) as Box<dyn Source>)
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! Hand-made clips with real headers and no pictures, for tests.
    use std::path::{Path, PathBuf};

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(body);
        b
    }

    fn track(format: &[u8; 4], w: u16, h: u16, samples: u32) -> Vec<u8> {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(b"vide");
        hdlr.extend_from_slice(&[0u8; 13]);
        let mut entry = vec![0u8; 24];
        entry.extend_from_slice(&w.to_be_bytes());
        entry.extend_from_slice(&h.to_be_bytes());
        entry.extend_from_slice(&[0u8; 50]);
        let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd.extend(boxed(format, &entry));
        let mut stsz = vec![0u8; 4];
        stsz.extend_from_slice(&1u32.to_be_bytes());
        stsz.extend_from_slice(&samples.to_be_bytes());
        let stbl = boxed(b"stbl", &[boxed(b"stsd", &stsd), boxed(b"stsz", &stsz)].concat());
        let minf = boxed(b"minf", &stbl);
        let mdia = boxed(b"mdia", &[boxed(b"hdlr", &hdlr), minf].concat());
        boxed(b"trak", &[boxed(b"tkhd", &[0u8; 84]), mdia].concat())
    }

    /// The cover picture every fake clip with a preview carries.
    pub fn cover() -> Vec<u8> {
        let px: Vec<u8> = (0..64 * 32).flat_map(|i| [(i % 64 * 4) as u8, 90, 200]).collect();
        crate::jpeg::encode(&px, 64, 32, 92).unwrap()
    }

    /// A clip made at `created` (seconds since 1904) with `frames` photos per lens, ending
    /// `secs` later by its modified time.
    pub fn clip(dir: &Path, name: &str, frames: u32, preview: bool, created: u64, version1: bool, secs: u64) -> PathBuf {
        let mut mvhd = Vec::new();
        if version1 {
            mvhd.extend_from_slice(&[1, 0, 0, 0]);
            mvhd.extend_from_slice(&created.to_be_bytes());
            mvhd.extend_from_slice(&created.to_be_bytes());
            mvhd.extend_from_slice(&[0u8; 12]);
            mvhd.extend_from_slice(&[0u8; 80]);
        } else {
            mvhd.extend_from_slice(&[0, 0, 0, 0]);
            mvhd.extend_from_slice(&(created as u32).to_be_bytes());
            mvhd.extend_from_slice(&(created as u32).to_be_bytes());
            mvhd.extend_from_slice(&[0u8; 8]);
            mvhd.extend_from_slice(&[0u8; 80]);
        }
        let mut moov = boxed(b"mvhd", &mvhd);
        moov.extend(track(b"hvc1", 3840, 3840, frames));
        moov.extend(track(b"hvc1", 3840, 3840, frames));
        if preview {
            let mut data = vec![0, 0, 0, 13, 0, 0, 0, 0];
            data.extend(cover());
            let ilst = boxed(b"ilst", &boxed(b"covr", &boxed(b"data", &data)));
            let mut meta = vec![0u8; 4];
            meta.extend(boxed(b"hdlr", &[0u8; 24]));
            meta.extend(ilst);
            moov.extend(boxed(b"udta", &[boxed(b"rmsk", &[1u8; 40]), boxed(b"meta", &meta)].concat()));
        }
        let mut file = boxed(b"ftyp", b"isom\0\0\0\0isom");
        file.extend(boxed(b"mdat", &[0u8; 64]));
        file.extend(boxed(b"moov", &moov));
        let p = dir.join(name);
        std::fs::write(&p, file).unwrap();
        let start = std::time::UNIX_EPOCH + std::time::Duration::from_secs(created - super::FROM_1904);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(start + std::time::Duration::from_secs(secs)).unwrap();
        p
    }
}

/// Seconds from 1904, where MP4 times start, to 1970.
pub(crate) const FROM_1904: u64 = 2_082_844_800;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::days_from_civil;

    fn secs(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
        days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + s
    }

    #[test]
    fn headers_give_frames_and_start() {
        let d = tempfile::tempdir().unwrap();
        let created = secs(2026, 9, 24, 20, 6, 39) as u64 + FROM_1904;
        let c = read(&fake::clip(d.path(), "CAM_20260924220639_0012_D.OSV", 1674, true, created, false, 8368)).unwrap();
        assert_eq!((c.frames, c.lens, c.has_preview), (1674, (3840, 3840), true));
        assert_eq!(c.start_utc, secs(2026, 9, 24, 20, 6, 39));
        assert_eq!(c.start_local, Some(secs(2026, 9, 24, 22, 6, 39)));
        assert_eq!(c.interval_s, 5.0);
        assert_eq!(cover(&c).unwrap(), fake::cover());
        let c = read(&fake::clip(d.path(), "other.OSV", 12, false, created, false, 60)).unwrap();
        assert_eq!((c.frames, c.has_preview, c.start_local), (12, false, None));
        assert!(cover(&c).is_err());
    }

    #[test]
    fn intervals_are_recording_time_over_frames() {
        assert_eq!(interval(0, 8368, 1674), 5.0);
        assert_eq!(interval(0, 30515, 3814), 8.0);
        assert!((interval(0, 89, 2662) - 89.0 / 2662.0).abs() < 1e-9);
        assert_eq!(interval(0, 0, 1), 0.0);
    }

    #[test]
    fn a_clip_that_lost_its_file_date_gets_a_guessed_interval() {
        let d = tempfile::tempdir().unwrap();
        let created = secs(2026, 9, 24, 20, 6, 39) as u64 + FROM_1904;
        let of = |name: &str, frames, took| read(&fake::clip(d.path(), name, frames, true, created, false, took)).map(|c| (c.interval_s, c.guessed)).unwrap();
        assert_eq!(of("a.OSV", 1674, 8368), (5.0, false));
        assert_eq!(of("b.OSV", 100, 6000), (60.0, false));
        // Copied by something that dated it a month later, or as old as its start.
        assert_eq!(of("c.OSV", 1674, 30 * 86_400), (5.0, true));
        assert_eq!(of("d.OSV", 1674, 0), (5.0, true));
    }

    #[test]
    fn empty_clip_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("CAM_20261021183017_0015_D.OSV");
        std::fs::write(&p, b"").unwrap();
        let e = read(&p).unwrap_err().to_string();
        assert!(e.contains("empty"), "{e}");
        std::fs::write(&p, b"not a clip at all").unwrap();
        assert!(read(&p).is_err());
    }

    #[test]
    fn version_1_mvhd_is_read() {
        let d = tempfile::tempdir().unwrap();
        let created = secs(2026, 10, 21, 16, 35, 57) as u64 + FROM_1904;
        let c = read(&fake::clip(d.path(), "CAM_20261021183557_0021_D.OSV", 3814, true, created, true, 30515)).unwrap();
        assert_eq!((c.start_utc, c.interval_s), (secs(2026, 10, 21, 16, 35, 57), 8.0));
    }

    use std::sync::atomic::AtomicUsize;

    /// A clip of the grid world: `frames` photos 5 s apart from 2026-09-24 22:06:39 local.
    struct Made {
        clip: Clip,
        fish: Fish,
        cover: Rgb,
        firsts: Arc<AtomicUsize>,
        /// Removes the photo folders after this many frames, like a card pulled out.
        yank: Option<(u64, PathBuf)>,
        /// A brighter clip in the same folder.
        beside: std::cell::RefCell<Option<Box<Made>>>,
    }

    fn made(name: &str, frames: u64, dark: bool) -> Made {
        made_with(name, frames, dark, crate::stitch::tests::true_rig())
    }

    /// A clip from a camera with lenses `rig`; a dark one is dark through the lenses too.
    fn made_with(name: &str, frames: u64, dark: bool, rig: Rig) -> Made {
        let (mut f, mut cover) = crate::synth::fisheye_pair(&rig, 1024);
        if dark {
            for p in f.iter_mut().chain([&mut cover]) {
                p.px.iter_mut().for_each(|v| *v /= 12);
            }
        }
        let px = |p: &Rgb| p.px.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect::<Vec<u8>>();
        let start_utc = secs(2026, 9, 24, 20, 6, 39);
        Made {
            clip: Clip { path: PathBuf::from(name), frames, lens: (1024, 1024), has_preview: true, cover_at: Some((0, 1)), start_utc, start_local: local_stamp(name), interval_s: 5.0, guessed: false, bytes: 1000 + frames },
            fish: Fish { w: 1024, h: 1024, bgra: false, px: [px(&f[0]), px(&f[1])] },
            cover,
            firsts: Arc::new(AtomicUsize::new(0)),
            yank: None,
            beside: Default::default(),
        }
    }

    impl Source for Made {
        fn clip(&self) -> &Clip {
            &self.clip
        }
        fn frames(&mut self, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<()>) -> Result<()> {
            for k in (0..self.clip.frames).step_by(every as usize) {
                if let Some((at, out)) = &self.yank {
                    if k >= *at {
                        for d in std::fs::read_dir(out)? {
                            std::fs::remove_dir_all(d?.path())?;
                        }
                    }
                }
                f(k, Fish { w: self.fish.w, h: self.fish.h, bgra: false, px: self.fish.px.clone() })?;
            }
            Ok(())
        }
        fn first(&mut self) -> Result<Fish> {
            self.firsts.fetch_add(1, Ordering::Relaxed);
            Ok(Fish { w: self.fish.w, h: self.fish.h, bgra: false, px: self.fish.px.clone() })
        }
        fn cover(&mut self) -> Result<Rgb> {
            if !self.clip.has_preview {
                bail!("This clip has no preview to line the lenses up with.");
            }
            Ok(self.cover.clone())
        }
        fn neighbour(&self) -> Option<Box<dyn Source>> {
            self.beside.borrow_mut().take().map(|m| m as Box<dyn Source>)
        }
    }

    fn gpu() -> Arc<Gpu> {
        static G: std::sync::OnceLock<Arc<Gpu>> = std::sync::OnceLock::new();
        G.get_or_init(|| Gpu::new().unwrap()).clone()
    }

    /// Saves the true lens values for a clip, so a test skips the fit.
    fn known(lenses: &Path, c: &Clip) {
        std::fs::create_dir_all(lenses).unwrap();
        std::fs::write(lenses.join(fit_name(c)), serde_json::to_vec(&crate::stitch::tests::true_rig()).unwrap()).unwrap();
    }

    const SMALL: (u32, u32) = (960, 480);
    const NAME: &str = "CAM_20260924220639_0012_D.OSV";

    fn run(m: &mut Made, every: u32, size: (u32, u32), d: &Path) -> Result<PathBuf> {
        to_photos(m, every, size, &d.join("photos"), &d.join("lenses"), gpu(), &AtomicBool::new(false), &mut |_, _| {})
    }

    #[test]
    fn a_clip_becomes_stamped_photos() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let mut m = made(NAME, 12, false);
        known(&d.path().join("lenses"), &m.clip);
        let mut seen = Vec::new();
        let dir = to_photos(&mut m, 2, OUT, &d.path().join("photos"), &d.path().join("lenses"), gpu(), &AtomicBool::new(false), &mut |n, t| seen.push((n, t))).unwrap();
        // Photos made, not frames of the clip.
        assert_eq!(seen, (1..=6).map(|n| (n, 6)).collect::<Vec<_>>());
        let sets = crate::catalog::scan(&[dir]);
        assert_eq!(sets.len(), 1);
        let s = &sets[0];
        assert_eq!((s.files.len(), s.interval_s, s.camera.as_str(), s.is_360), (6, 10.0, "Osmo 360 II", true));
        assert_eq!((s.files[0].width, s.files[0].height), OUT);
        assert_eq!(s.files[0].time_ms, secs(2026, 9, 24, 22, 6, 39) * 1000);
        let p = crate::jpeg::decode(&std::fs::read(&s.files[0].path).unwrap()).unwrap();
        assert_eq!((p.w, p.h), (7680, 3840));
    }

    #[test]
    fn stopping_leaves_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut m = made(NAME, 12, false);
        known(&d.path().join("lenses"), &m.clip);
        let stop = AtomicBool::new(false);
        let e = to_photos(&mut m, 1, SMALL, &d.path().join("photos"), &d.path().join("lenses"), gpu(), &stop, &mut |n, _| stop.store(n >= 4, Ordering::Relaxed)).unwrap_err();
        assert_eq!(e.to_string(), "cancelled");
        assert_eq!(std::fs::read_dir(d.path().join("photos")).unwrap().count(), 0);
    }

    #[test]
    fn stopping_while_the_lenses_are_lined_up_saves_nothing() {
        let _lock = crate::test_lock::heavy();
        for dark in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let lenses = d.path().join("lenses");
            let mut m = made(NAME, 6, dark);
            if dark {
                // The camera's lens values are known, so only the stance is looked for.
                std::fs::create_dir_all(&lenses).unwrap();
                std::fs::write(lenses.join("camera-1024.json"), serde_json::to_vec(&Camera { rig: crate::stitch::tests::true_rig(), detail: 0.3 }).unwrap()).unwrap();
            }
            let (stop, firsts) = (AtomicBool::new(false), m.firsts.clone());
            let e = std::thread::scope(|s| {
                s.spawn(|| {
                    while firsts.load(Ordering::Relaxed) == 0 {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    stop.store(true, Ordering::Relaxed);
                });
                to_photos(&mut m, 1, SMALL, &d.path().join("photos"), &lenses, gpu(), &stop, &mut |_, _| {}).unwrap_err()
            });
            assert_eq!(e.to_string(), "cancelled");
            assert!(!lenses.join(fit_name(&m.clip)).exists());
            assert_eq!(lenses.join("camera-1024.json").exists(), dark);
            assert!(!d.path().join("photos").exists());
        }
    }

    #[test]
    fn importing_again_makes_a_new_folder() {
        let d = tempfile::tempdir().unwrap();
        let mut m = made(NAME, 6, false);
        known(&d.path().join("lenses"), &m.clip);
        let a = run(&mut m, 1, SMALL, d.path()).unwrap();
        let b = run(&mut m, 2, SMALL, d.path()).unwrap();
        assert_ne!(a, b);
        let count = |p: &Path| std::fs::read_dir(p).unwrap().count();
        assert_eq!((count(&a), count(&b)), (6, 3));
    }

    #[test]
    fn the_fit_is_saved_and_reused() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let mut m = made(NAME, 3, false);
        run(&mut m, 1, SMALL, d.path()).unwrap();
        assert_eq!(m.firsts.load(Ordering::Relaxed), 1);
        let saved: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&m.clip))).unwrap()).unwrap();
        assert!((saved.lenses[1].turn[0] - 181.0).abs() < 0.3 || (saved.lenses[1].turn[0] + 179.0).abs() < 0.3, "{:?}", saved.lenses[1].turn);
        run(&mut m, 1, SMALL, d.path()).unwrap();
        assert_eq!(m.firsts.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_dark_cover_borrows_the_cameras_fit() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        // With nothing to borrow, a dark clip is still fitted.
        let mut night = made("CAM_20260924230000_0013_D.OSV", 3, true);
        run(&mut night, 1, SMALL, d.path()).unwrap();
        assert_eq!(night.firsts.load(Ordering::Relaxed), 1);
        // A bright clip's fit becomes the camera's, and the next dark clip uses it.
        let mut day = made(NAME, 3, false);
        run(&mut day, 1, SMALL, d.path()).unwrap();
        let mut later = made("CAM_20260925010000_0014_D.OSV", 3, true);
        run(&mut later, 1, SMALL, d.path()).unwrap();
        let a: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&day.clip))).unwrap()).unwrap();
        let b: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&later.clip))).unwrap()).unwrap();
        same_shape(&a, &b);
        same_stance(&a, &b);
    }

    /// The lens shapes are the same.
    fn same_shape(a: &Rig, b: &Rig) {
        for (x, y) in a.lenses.iter().zip(&b.lenses) {
            assert_eq!((x.cx, x.cy, x.f, x.k, x.gain), (y.cx, y.cy, y.f, y.k, y.gain), "{a:?} {b:?}");
        }
    }

    /// Both lenses face the same way, within about half a degree.
    fn same_stance(a: &Rig, b: &Rig) {
        for (x, y) in a.lenses.iter().zip(&b.lenses) {
            let (m, n) = (crate::rot::view(x.turn[0], x.turn[1], x.turn[2]), crate::rot::view(y.turn[0], y.turn[1], y.turn[2]));
            assert!((0..3).all(|i| (0..3).all(|j| (m[i][j] - n[i][j]).abs() < 0.01)), "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_night_clip_fitted_on_its_own_tries_again_once_there_is_better() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let name = "CAM_20260925010000_0014_D.OSV";
        // Nothing to borrow yet: fitted on its own dark picture.
        run(&mut made(name, 3, true), 1, SMALL, d.path()).unwrap();
        let mut day = made(NAME, 3, false);
        run(&mut day, 1, SMALL, d.path()).unwrap();
        // Imported again, it takes the bright clip's lens shape.
        let mut again = made(name, 3, true);
        run(&mut again, 1, SMALL, d.path()).unwrap();
        let a: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&day.clip))).unwrap()).unwrap();
        let b: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&again.clip))).unwrap()).unwrap();
        same_shape(&a, &b);
    }

    #[test]
    fn a_washed_out_clip_does_not_become_the_cameras() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let mut day = made(NAME, 3, false);
        run(&mut day, 1, SMALL, d.path()).unwrap();
        let camera = d.path().join("lenses").join("camera-1024.json");
        let before = std::fs::read(&camera).unwrap();
        // Brighter, but almost white: little to line the lenses up on.
        let mut white = made("CAM_20261205120631_0022_D.OSV", 3, false);
        for p in white.fish.px.iter_mut() {
            p.iter_mut().for_each(|v| *v = 215 + *v / 7);
        }
        white.cover.px.iter_mut().for_each(|v| *v = 215 + *v / 7);
        run(&mut white, 1, SMALL, d.path()).unwrap();
        assert_eq!(std::fs::read(&camera).unwrap(), before);
    }

    #[test]
    fn a_dark_clip_keeps_how_its_camera_stood() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let mut day = made(NAME, 3, false);
        run(&mut day, 1, SMALL, d.path()).unwrap();
        // The same camera lying on its side for the night.
        let side = crate::stitch::tests::tilted(crate::stitch::tests::true_rig(), [0.0, 0.0, 90.0]);
        let mut night = made_with("CAM_20260925010000_0014_D.OSV", 3, true, side);
        run(&mut night, 1, SMALL, d.path()).unwrap();
        let a: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&day.clip))).unwrap()).unwrap();
        let b: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&night.clip))).unwrap()).unwrap();
        same_shape(&a, &b);
        same_stance(&b, &side);
    }

    #[test]
    fn a_dark_clip_borrows_from_a_brighter_clip_beside_it() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let mut night = made("CAM_20261021183214_0017_D.OSV", 3, true);
        let day = made(NAME, 3, false);
        let day_firsts = day.firsts.clone();
        let day_clip = day.clip.clone();
        *night.beside.borrow_mut() = Some(Box::new(day));
        run(&mut night, 1, SMALL, d.path()).unwrap();
        // The bright clip was fitted, and the dark one only turned to match its own picture.
        assert_eq!((night.firsts.load(Ordering::Relaxed), day_firsts.load(Ordering::Relaxed)), (1, 1));
        let r: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&night.clip))).unwrap()).unwrap();
        let day_rig: Rig = serde_json::from_slice(&std::fs::read(d.path().join("lenses").join(fit_name(&day_clip))).unwrap()).unwrap();
        same_shape(&r, &day_rig);
        same_stance(&r, &crate::stitch::tests::true_rig());
        // And it is now the camera's, for the next dark clip.
        assert!(d.path().join("lenses").join(format!("camera-{}.json", day_clip.lens.0)).is_file());
    }

    #[test]
    fn a_dark_clip_does_without_a_broken_clip_beside_it() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let mut night = made("CAM_20261021183214_0017_D.OSV", 3, true);
        let mut broken = made(NAME, 3, false);
        broken.clip.has_preview = false;
        *night.beside.borrow_mut() = Some(Box::new(broken));
        let dir = run(&mut night, 1, SMALL, d.path()).unwrap();
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 3);
    }

    #[test]
    fn a_clip_without_preview_says_so() {
        let d = tempfile::tempdir().unwrap();
        let mut m = made(NAME, 6, false);
        m.clip.has_preview = false;
        let e = run(&mut m, 1, SMALL, d.path()).unwrap_err().to_string();
        assert_eq!(e, "This clip has no preview to line the lenses up with.");
        assert!(!d.path().join("photos").exists() || std::fs::read_dir(d.path().join("photos")).unwrap().count() == 0);
    }

    #[test]
    fn tiny_clips_import_or_say_why() {
        let d = tempfile::tempdir().unwrap();
        for (frames, every) in [(1, 1), (2, 1), (12, 5)] {
            let mut m = made(NAME, frames, false);
            known(&d.path().join("lenses"), &m.clip);
            let r = run(&mut m, every, SMALL, d.path());
            if frames < 3 {
                let e = r.unwrap_err().to_string();
                assert!(e.contains("at least 3"), "{e}");
            } else {
                assert_eq!(std::fs::read_dir(r.unwrap()).unwrap().count(), 3);
            }
        }
    }

    #[test]
    fn a_write_error_leaves_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut m = made(NAME, 8, false);
        known(&d.path().join("lenses"), &m.clip);
        m.yank = Some((3, d.path().join("photos")));
        // Which photo, and what Windows said about it.
        let e = run(&mut m, 1, SMALL, d.path()).unwrap_err();
        assert!(e.to_string().ends_with(".jpg could not be written."), "{e:#}");
        assert!(e.root_cause().is::<std::io::Error>(), "{e:#}");
        assert_eq!(std::fs::read_dir(d.path().join("photos")).unwrap().count(), 0);
    }

    #[test]
    fn a_thumb_comes_from_the_cover() {
        let d = tempfile::tempdir().unwrap();
        let p = fake::clip(d.path(), NAME, 12, true, secs(2026, 9, 24, 20, 6, 39) as u64 + FROM_1904, false, 60);
        let t = d.path().join("t.jpg");
        thumb(&p, &t).unwrap();
        let j = crate::jpeg::decode(&std::fs::read(&t).unwrap()).unwrap();
        assert_eq!((j.w, j.h), (480, 240));
    }

    /// Run with OTL_OSV naming a real clip; OTL_SEAM names where to save a look at the result.
    #[test]
    #[ignore]
    fn real_clip_stitches() {
        let p = std::env::var("OTL_OSV").expect("OTL_OSV");
        let d = tempfile::tempdir().unwrap();
        let mut src = MfSource::open(Path::new(&p)).unwrap();
        let every = (src.clip().frames / 4).max(1) as u32;
        let t = std::time::Instant::now();
        let mut n = 0;
        let dir = to_photos(&mut src, every, OUT, &d.path().join("photos"), &d.path().join("lenses"), gpu(), &AtomicBool::new(false), &mut |_, _| n += 1).unwrap();
        let files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        let bytes: u64 = files.iter().map(|f| std::fs::metadata(f).unwrap().len()).sum();
        println!("{} photos, {:.2} s each with the fit, {} bytes each", files.len(), t.elapsed().as_secs_f64() / files.len() as f64, bytes / files.len() as u64);
        println!("lenses: {}", std::fs::read_to_string(d.path().join("lenses").join(fit_name(src.clip()))).unwrap());
        if let Ok(to) = std::env::var("OTL_SEAM") {
            let first = crate::jpeg::decode(&std::fs::read(&files[0]).unwrap()).unwrap();
            std::fs::write(to, crate::jpeg::encode(&first.resize(1920, 960).px, 1920, 960, 90).unwrap()).unwrap();
        }
    }

    /// Run on a phone with OTL_OSV naming a real clip and OTL_SMALL its lens videos, made small
    /// enough for any phone. Turns give the same pictures as both at once, and whole photos.
    #[cfg(target_os = "android")]
    #[test]
    #[ignore]
    fn lenses_in_turns() {
        struct Small(MfSource, PathBuf);
        impl Source for Small {
            fn clip(&self) -> &Clip {
                self.0.clip()
            }
            fn frames(&mut self, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<()>) -> Result<()> {
                in_turns(&self.1, [0, 1], every, &mut |k, x| f(k, x).map(|()| true))
            }
            fn first(&mut self) -> Result<Fish> {
                let mut got = None;
                pairs(&self.1, 1, &mut |_, x| {
                    got = Some(x);
                    Ok(false)
                })?;
                got.context("nothing")
            }
            fn cover(&mut self) -> Result<Rgb> {
                self.0.cover()
            }
        }
        // An app has threads that answer the video service; a program from the command line has
        // to ask for them, or two decoders at once wait for each other.
        unsafe {
            let lib = libc::dlopen(c"libbinder_ndk.so".as_ptr(), libc::RTLD_NOW);
            let begin = libc::dlsym(lib, c"ABinderProcess_startThreadPool".as_ptr());
            assert!(!begin.is_null());
            std::mem::transmute::<*mut libc::c_void, extern "C" fn()>(begin)();
        }
        let (clip, small) = (std::env::var("OTL_OSV").unwrap(), PathBuf::from(std::env::var("OTL_SMALL").unwrap()));
        for every in [1, 5] {
            let (mut a, mut b) = (vec![], vec![]);
            pairs(&small, every, &mut |k, x| {
                a.push((k, x.px));
                Ok(true)
            })
            .unwrap();
            in_turns(&small, [0, 1], every, &mut |k, x| {
                b.push((k, x.px));
                Ok(true)
            })
            .unwrap();
            println!("every {every}: {} pictures", a.len());
            assert!(!a.is_empty() && a == b, "{} and {} pictures", a.len(), b.len());
        }
        let out = PathBuf::from(std::env::var("OTL_OUT").unwrap());
        let mut src = Small(MfSource::open(Path::new(&clip)).unwrap(), small);
        let t = std::time::Instant::now();
        let dir = to_photos(&mut src, 1, OUT, &out, &out.join("lenses"), gpu(), &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        println!("{} photos in {:.1} s", std::fs::read_dir(dir).unwrap().count(), t.elapsed().as_secs_f32());
    }

    /// Run with OTL_OSV naming a real clip.
    #[test]
    #[ignore]
    fn real_clip_headers() {
        let p = std::env::var("OTL_OSV").expect("OTL_OSV");
        println!("{:?}", read(Path::new(&p)).unwrap());
    }
}
