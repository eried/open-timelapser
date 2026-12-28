//! Osmo 360 `.OSV` clips: two fisheye lens videos, the camera's own small stitched preview and
//! data streams, in one MP4. Only ever read; the clip stays as it is.

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use crate::jpeg::Rgb;
use crate::render::Gpu;
use crate::stitch::Rig;
use crate::video_in::{enough, Imported, Making};

/// What a clip holds, from its headers alone.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Clip {
    pub path: PathBuf,
    /// Photos in the clip: one per lens video frame.
    pub frames: u64,
    /// Size of each lens picture.
    pub lens: (u32, u32),
    /// Seconds between two pictures when the clip is played, which says nothing about `interval_s`.
    #[serde(skip)]
    pub step_s: f64,
    /// The camera, in its own words.
    pub model: String,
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

impl Clip {
    /// Recording start in local time, the camera's own when its name for the clip is still there.
    pub fn began(&self) -> i64 {
        self.start_local.unwrap_or_else(|| crate::catalog::on_the_wall(self.start_utc * 1000).div_euclid(1000))
    }
}

/// The camera had no time to finish the clip, so it can't be read.
#[derive(Debug)]
pub struct CutOff(String);
impl std::fmt::Display for CutOff {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CutOff {}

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

/// A video track: its picture format, size, number of pictures and seconds from one to the next.
struct Track {
    format: [u8; 4],
    w: u32,
    h: u32,
    samples: u64,
    step_s: f64,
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
        step_s: step(f, mdia, stbl).unwrap_or(None).unwrap_or(1001.0 / 30_000.0),
    }))
}

/// Seconds between the pictures of a track, when all are equally far apart but for the last ones.
fn step(f: &mut File, mdia: MpBox, stbl: MpBox) -> Result<Option<f64>> {
    let (Some(mdhd), Some(stts)) = (inside(f, mdia, b"mdhd")?, inside(f, stbl, b"stts")?) else { return Ok(None) };
    let h = at(f, mdhd.0, 24)?;
    let scale = be32(&h, if h[0] == 1 { 20 } else { 12 });
    let ticks = be32(&at(f, stts.0, 16)?, 12);
    Ok((scale > 0 && ticks > 0).then(|| ticks as f64 / scale as f64))
}

/// The camera's name, from the start of the clip's data stream. It stands there after its length.
fn model(f: &mut File, moov: MpBox) -> Result<Option<String>> {
    for t in boxes(f, moov.0, moov.1)?.into_iter().filter(|b| &b.2 == b"trak") {
        let mut b = Some(t);
        for kind in [b"mdia", b"minf", b"stbl"] {
            b = match b {
                Some(b) => inside(f, b, kind)?,
                None => None,
            };
        }
        let Some(stbl) = b else { continue };
        let Some(stsd) = inside(f, stbl, b"stsd")? else { continue };
        if at(f, stsd.0 + 12, 4)? != b"djmd" {
            continue;
        }
        let first = match (inside(f, stbl, b"stco")?, inside(f, stbl, b"co64")?) {
            (Some(b), _) => be32(&at(f, b.0 + 8, 4)?, 0),
            (_, Some(b)) => u64::from_be_bytes(at(f, b.0 + 8, 8)?.try_into().unwrap()),
            _ => continue,
        };
        let mut d = Vec::new();
        f.seek(SeekFrom::Start(first))?;
        f.take(4096).read_to_end(&mut d)?;
        let name = d.windows(8).position(|w| w == b"Osmo 360").filter(|p| *p > 0).and_then(|p| d.get(p..p + d[p - 1] as usize));
        return Ok(name.filter(|n| (8..40).contains(&n.len()) && n.iter().all(|c| (32..127).contains(c))).map(|n| String::from_utf8_lossy(n).into_owned()));
    }
    Ok(None)
}

/// The time noted in an MP4 or MOV as that of its making, in seconds since 1970.
pub(crate) fn noted(path: &Path) -> Option<i64> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let moov = boxes(&mut f, 0, len).ok()?.into_iter().find(|b| &b.2 == b"moov")?;
    let mvhd = inside(&mut f, moov, b"mvhd").ok()??;
    Some(created(&mut f, mvhd).ok()? as i64 - FROM_1904 as i64).filter(|t| *t > 0)
}

/// Seconds since 1904 at which a file's contents were made.
fn created(f: &mut File, mvhd: MpBox) -> Result<u64> {
    let h = at(f, mvhd.0, 12)?;
    Ok(if h[0] == 1 { u64::from_be_bytes(h[4..12].try_into().unwrap()) } else { be32(&h, 4) })
}

pub fn read(path: &Path) -> Result<Clip> {
    let mut f = File::open(path).with_context(|| format!("{} could not be opened.", path.display()))?;
    let meta = f.metadata()?;
    let len = meta.len();
    if len == 0 {
        bail!(CutOff(format!("{} is empty (0 bytes): the recording was probably cut short.", path.display())));
    }
    let not_osmo = || anyhow::anyhow!("{} is not an Osmo 360 clip.", path.display());
    let Some(moov) = boxes(&mut f, 0, len).ok().and_then(|b| b.into_iter().find(|b| &b.2 == b"moov")) else {
        // The list of what is in a clip is written last, when the recording ends.
        if len >= 8 && at(&mut f, 4, 4)? == b"ftyp" {
            bail!(CutOff("This recording is cut off, so it can't be read. The camera could not finish it, or the copy is not whole.".into()));
        }
        return Err(not_osmo());
    };
    let mut start = None;
    let mut tracks = Vec::new();
    for b in boxes(&mut f, moov.0, moov.1)? {
        match &b.2 {
            b"mvhd" => start = Some(created(&mut f, b)?),
            b"trak" => tracks.extend(track(&mut f, b)?),
            _ => {}
        }
    }
    let lenses: Vec<&Track> = tracks.iter().filter(|t| matches!(&t.format, b"hvc1" | b"hev1")).collect();
    if lenses.len() < 2 {
        return Err(not_osmo());
    }
    let cover_at = find_cover(&mut f, moov)?;
    let start_utc = start.context("The clip has no start time.")? as i64 - FROM_1904 as i64;
    let end = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(start_utc, |d| d.as_secs() as i64);
    let (frames, step_s) = (lenses[0].samples, lenses[0].step_s);
    let start_local = local_stamp(&path.file_stem().unwrap_or_default().to_string_lossy());
    let known = if frames > 1 { pace(end - start_utc, start_local.map_or(0, |l| l - start_utc), frames, step_s) } else { Some(interval(start_utc, end, frames)) };
    Ok(Clip {
        path: path.to_path_buf(),
        frames,
        lens: (lenses[0].w, lenses[0].h),
        step_s,
        model: model(&mut f, moov).unwrap_or(None).unwrap_or_else(|| "Osmo 360".into()),
        has_preview: cover_at.is_some(),
        cover_at,
        start_utc,
        start_local,
        interval_s: known.unwrap_or(USUAL_S),
        guessed: known.is_none(),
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

/// Real seconds between the photos of a clip whose file was last written `took` seconds after it
/// began. None when that can't have been its end: a copy may be given a new date, and a card's
/// clock is read hours off where the time zone is another. `zone` is the camera's, in seconds.
fn pace(took: i64, zone: i64, frames: u64, step_s: f64) -> Option<f64> {
    let n = frames as f64;
    // A camera takes a photo every whole second, or half one when it is fast, and stops less than
    // that after the last. Then it needs some seconds to finish, more for a long clip.
    let fits = |took: f64, s: f64| s > 0.0 && s <= LONGEST_S && (s < 3.0 || s.fract() == 0.0) && (-s - 4.0..=(n * 0.02).max(15.0)).contains(&(took - s * n));
    let whole = |took: f64| [(took / n).round(), (took / n * 2.0).round() / 2.0].into_iter().find(|s| fits(took, *s));
    let took = took as f64;
    if let Some(s) = whole(took) {
        return Some(s);
    }
    // Ordinary video, or made to run faster by one of the camera's speeds.
    if let Some(s) = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0].map(|k| k * step_s).into_iter().find(|s| fits(took, *s)) {
        return Some(s);
    }
    let raw = took / n;
    // With few photos, some whole number of seconds would fit any time.
    let hours = [-zone, zone, -3600, 3600].into_iter().filter(|h| *h != 0).find_map(|h| whole(took + h as f64)).filter(|s| n > 10.0 * (s + 12.0));
    hours.or((raw > 0.0 && raw <= 1.0).then_some(raw))
}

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
    let d = name.split_once("CAM_")?.1.get(..14)?;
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

/// About how big one stitched photo is, rounded up: 10.1 MB measured on a bright clip, a fifth less
/// since its colour is kept at half size.
pub const BYTES_PER_PHOTO: u64 = 8_500_000;

/// `2026-09-24 22:06`: the clip's start in the camera's local time.
pub fn start_text(c: &Clip) -> String {
    let s = c.began();
    let (y, mo, d) = crate::overlay::civil(s.div_euclid(86_400));
    let t = s.rem_euclid(86_400);
    format!("{y:04}-{mo:02}-{d:02} {:02}:{:02}", t / 3600, t / 60 % 60)
}

/// `20260924_220639`: the same, as the names of the photos have it.
pub fn stamp(c: &Clip) -> String {
    crate::video_in::stamp_of(c.began())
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
    /// Another clip from the same camera whose cover has more detail than this to line the
    /// lenses up on.
    fn neighbour(&self, _detail: f32) -> Option<Box<dyn Source>> {
        None
    }
}

/// Stitches every `every`-th photo of the clip into a new folder inside `out`, named and dated
/// like a camera's, lens values from `lenses` (fitted and saved there when missing).
#[allow(clippy::too_many_arguments)]
pub fn to_photos(src: &mut dyn Source, every: u32, size: (u32, u32), out: &Path, lenses: &Path, gpu: Arc<Gpu>, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<Imported> {
    let clip = src.clip().clone();
    let every = every.max(1) as u64;
    let photos = clip.frames.div_ceil(every);
    if photos < crate::catalog::MIN_FRAMES as u64 {
        bail!("This clip gives only {photos} {} this way; a timelapse needs at least 3.", if photos == 1 { "photo" } else { "photos" });
    }
    if !clip.has_preview {
        bail!("This clip has no preview to line the lenses up with.");
    }
    let (rig, dim) = lens_values(src, lenses, stop)?;
    let stamp = stamp(&clip);
    let name = clip.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let dir = Making::begin(out, &name, &stamp)?;
    let made = stitch_all(src, every, size, &dir.dir, &stamp, &rig, gpu, stop, progress)?;
    Ok(Imported { dir: dir.finish()?, made, wanted: if made + 2 < photos { photos } else { made }, dim })
}

/// Says how many photos it made. Those from before a clip breaks off are kept.
#[allow(clippy::too_many_arguments)]
fn stitch_all(src: &mut dyn Source, every: u64, size: (u32, u32), dir: &Path, stamp: &str, rig: &Rig, gpu: Arc<Gpu>, stop: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<u64> {
    let clip = src.clip().clone();
    let local_ms = clip.began() * 1000;
    let utc = UNIX_EPOCH + std::time::Duration::from_secs(clip.start_utc.max(0) as u64);
    let failed: std::sync::Mutex<Option<anyhow::Error>> = Default::default();
    let broken = AtomicBool::new(false);
    let made = AtomicU64::new(0);
    // Whether it was us who stopped reading.
    let ours = AtomicBool::new(false);
    let (tx, rx) = std::sync::mpsc::sync_channel::<(u64, Rgb)>(2);
    let rx = std::sync::Mutex::new(rx);
    // JPEG writing is the slow part, so three writers work while the next photo is stitched.
    let write = |k: u64, p: Rgb| -> Result<()> {
        let at = (k as f64 * clip.interval_s * 1000.0).round() as i64;
        let s = crate::jpeg::Stamp { local_ms: local_ms + at, model: clip.model.clone(), w: p.w as u32, h: p.h as u32 };
        let path = dir.join(format!("IMG_{stamp}_00_{:05}.jpg", k / every + 1));
        let px = crate::jpeg::encode_stamped(&p.px, p.w, p.h, 92, &s)?;
        let taken = utc + std::time::Duration::from_millis(at.max(0) as u64);
        std::fs::write(&path, px)
            .and_then(|_| std::fs::File::options().write(true).open(&path)?.set_modified(taken))
            .with_context(|| format!("{} could not be written.", path.display()))
    };
    std::thread::scope(|scope| -> Result<()> {
        for _ in 0..3 {
            scope.spawn(|| loop {
                let Ok((k, p)) = rx.lock().unwrap().recv() else { return };
                match write(k, p) {
                    Ok(()) => _ = made.fetch_add(1, Ordering::Relaxed),
                    Err(e) => {
                        failed.lock().unwrap().get_or_insert(e);
                        broken.store(true, Ordering::Relaxed);
                    }
                }
            });
        }
        let mut stitcher: Option<crate::render::stitch::Stitcher> = None;
        let mut join = |k: u64, f: Fish| {
            unless_stopped(stop)?;
            if broken.load(Ordering::Relaxed) {
                bail!("a photo could not be written");
            }
            progress(k / every + 1, clip.frames.div_ceil(every));
            if stitcher.is_none() {
                stitcher = Some(crate::render::stitch::Stitcher::new(gpu.clone(), (f.w, f.h), size, f.bgra)?);
            }
            let p = stitcher.as_ref().unwrap().run(rig, [&f.px[0], &f.px[1]])?;
            tx.send((k, p)).map_err(|_| anyhow::anyhow!("a photo could not be written"))
        };
        let r = src.frames(every, &mut |k, f| join(k, f).inspect_err(|_| ours.store(true, Ordering::Relaxed)));
        drop(tx);
        r
    })
    .and_then(|()| failed.lock().unwrap().take().map_or(Ok(()), Err))
    .map_err(|e| failed.lock().unwrap().take().unwrap_or(e))
    .or_else(|e| if !ours.load(Ordering::Relaxed) && !broken.load(Ordering::Relaxed) && enough(made.load(Ordering::Relaxed)) { Ok(()) } else { Err(e) })?;
    let made = made.into_inner();
    if !enough(made) {
        bail!("{} of this clip's photos could be read. It may be damaged, or the card came loose.", if made == 0 { "None".into() } else { format!("Only {made}") });
    }
    Ok(made)
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Camera {
    rig: Rig,
    /// How much detail the cover it was fitted on had (see `detail`).
    detail: f32,
}

/// The clip's saved lens values, else the camera's with how it stood found here, else fitted on
/// the clip's own cover. Says too when the cover is too dark for that to come out well, with
/// nothing to borrow.
fn lens_values(src: &mut dyn Source, dir: &Path, stop: &AtomicBool) -> Result<(Rig, bool)> {
    let c = src.clip().clone();
    let own = dir.join(fit_name(&c));
    let saved = std::fs::read(&own).ok().and_then(|b| serde_json::from_slice::<Rig>(&b).ok());
    let camera = dir.join(format!("camera-{}.json", c.lens.0));
    let mut best = std::fs::read(&camera).ok().and_then(|b| serde_json::from_slice::<Camera>(&b).ok());
    let shape = |r: &Rig| r.lenses.map(|l| (l.cx, l.cy, l.f, l.k));
    if let Some(r) = saved.filter(|r| best.as_ref().is_none_or(|b| shape(&b.rig) == shape(r))) {
        return Ok((r, false));
    }
    let cover = src.cover()?;
    let detail = detail(&cover);
    let hazy = detail.is_none_or(|d| d < HAZY);
    // Those of a clip with too little to see are looked for again once the camera has better ones.
    if let Some(r) = saved.filter(|_| !hazy) {
        return Ok((r, false));
    }
    std::fs::create_dir_all(dir).with_context(|| format!("The folder {} could not be made.", dir.display()))?;
    if best.is_none() && hazy {
        // Too little to see: the lenses' shape comes from the most detailed clip beside this one.
        match src.neighbour(detail.unwrap_or(0.0)).map(|mut other| lens_values(other.as_mut(), dir, stop)) {
            Some(Ok((rig, _))) => best = Some(Camera { rig, detail: 0.0 }),
            Some(Err(e)) if stop.load(Ordering::Relaxed) => return Err(e),
            // None beside it, or a broken one.
            _ => {}
        }
    }
    let f = src.first()?;
    let seen = [([f.rgb(0), f.rgb(1)], cover)];
    let fish = [&seen[0].0[0], &seen[0].0[1]];
    let fitted = || {
        let r = crate::stitch::fit(crate::stitch::seed(fish), &seen, stop);
        unless_stopped(stop).map(|()| r)
    };
    let save = |rig: Rig, detail: Option<f32>| detail.map_or(Ok(()), |detail| std::fs::write(&camera, serde_json::to_vec(&Camera { rig, detail })?).map_err(anyhow::Error::from));
    let rig = match best {
        Some(b) => {
            let r = crate::stitch::level(b.rig, &seen, stop);
            unless_stopped(stop)?;
            // Its own fit is only worth the time when it sees more than the camera's best did, or
            // when this is another camera, and only taken when it is clearly better.
            let more = detail.filter(|d| *d > b.detail);
            if hazy || more.is_none() && crate::stitch::same_lenses(&b.rig, fish) {
                r
            } else {
                let mine = fitted()?;
                let better = crate::stitch::off(&mine, &seen) < crate::stitch::off(&r, &seen) * 0.95;
                save(if better { mine } else { b.rig }, more)?;
                if better { mine } else { r }
            }
        }
        None => {
            let r = fitted()?;
            save(r, detail)?;
            if hazy {
                // The best there is for now, but not kept: once the camera has better values, the
                // next import of this clip uses those.
                return Ok((r, detail.is_none()));
            }
            r
        }
    };
    std::fs::write(&own, serde_json::to_vec(&rig)?)?;
    Ok((rig, false))
}

fn unless_stopped(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    Ok(())
}

/// Less detail than this, as in fog, and a clip's own lens values come out worse than the camera's.
const HAZY: f32 = 0.03;

/// How much there is to line the lenses up on in a cover: the spread of its brightness, 0 to
/// 1, or none when it is darker on average than `DARK_COVER`. A washed-out cover is bright but
/// has little spread.
fn detail(p: &Rgb) -> Option<f32> {
    let mean = p.px.iter().map(|v| *v as f64).sum::<f64>() / p.px.len().max(1) as f64;
    (mean / 255.0 >= DARK_COVER as f64).then(|| crate::stitch::spread(p))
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

/// Puts the pictures of both lenses together by the time they are shown. Where a clip is damaged
/// one lens may lack some, and going by their count the two would be of different moments from
/// there on.
struct InStep<P> {
    wait: [VecDeque<(f64, P)>; 2],
    ended: [bool; 2],
    /// Seconds from one picture to the next, and when the first one is shown.
    step: f64,
    first: Cell<f64>,
}

impl<P> InStep<P> {
    fn new(step: f64) -> InStep<P> {
        InStep { wait: Default::default(), ended: [false; 2], step, first: Cell::new(f64::INFINITY) }
    }
    /// Which picture of the clip is shown at this time.
    fn number(&self, at: f64) -> u64 {
        self.first.set(self.first.get().min(at));
        ((at - self.first.get()) / self.step).round() as u64
    }
    /// The lens to read from next, or none once there can be no more pairs.
    fn next(&self) -> Option<usize> {
        if (0..2).any(|i| self.ended[i] && self.wait[i].is_empty()) {
            return None;
        }
        // The one with less in waiting. Each picture takes 60 MB.
        let i = usize::from(self.wait[1].len() < self.wait[0].len());
        Some(if self.ended[i] { 1 - i } else { i })
    }
    /// Takes a picture of lens `i`, and gives a pair with its number when that makes one.
    fn put(&mut self, i: usize, at: f64, p: P) -> Option<(u64, [P; 2])> {
        self.wait[i].push_back((at, p));
        while let [Some(a), Some(b)] = [self.wait[0].front(), self.wait[1].front()] {
            let late = a.0 - b.0;
            if late.abs() < self.step / 2.0 {
                let [a, b] = [0, 1].map(|i| self.wait[i].pop_front().unwrap());
                return Some((self.number(a.0.min(b.0)), [a.1, b.1]));
            }
            // The other lens has none that goes with it.
            self.wait[if late < 0.0 { 0 } else { 1 }].pop_front();
        }
        None
    }
}

/// A lens and its next picture with its time, or nothing at its end.
type Next<P> = (usize, Option<(f64, P)>);

/// Both lens videos read in step: `f` gets every pair with its number and says whether to go on.
/// `next` reads the next picture that is wanted, best that of the lens it is given.
fn in_step<P>(step: f64, next: &mut dyn FnMut(usize, &InStep<P>) -> Result<Next<P>>, f: &mut dyn FnMut(u64, [P; 2]) -> Result<bool>) -> Result<()> {
    let mut s = InStep::new(step);
    while let Some(i) = s.next() {
        match next(i, &s)? {
            (i, None) => s.ended[i] = true,
            (i, Some((at, p))) => {
                if let Some((n, pair)) = s.put(i, at, p) {
                    if !f(n, pair)? {
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Both lens videos read in step: `f` gets every `every`-th pair and says whether to go on.
#[cfg(windows)]
fn pairs(clip: &Clip, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    use crate::video_in::mf;
    use windows::Win32::Media::MediaFoundation::*;
    let every = every.max(1);
    unsafe {
        let _started = mf::start()?;
        let r = mf::reader(&clip.path)?;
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
            bail!("This clip's lens videos could not be found.");
        }
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        let mut looks = Vec::new();
        for &s in &lenses[..2] {
            r.SetStreamSelection(s, true)?;
            looks.push(mf::look(&r, s)?);
        }
        let next = &mut |i: usize, s: &InStep<(Vec<u8>, bool)>| -> Result<_> {
            // Whichever is ready is quicker, as both lenses are then decoded at once. But none may
            // get far ahead.
            let any = !s.ended.contains(&true) && s.wait[0].len().max(s.wait[1].len()) < 4;
            loop {
                let (from, got) = mf::next(&r, if any { MF_SOURCE_READER_ANY_STREAM.0 as u32 } else { lenses[i] })?;
                let i = lenses.iter().position(|l| *l == from).unwrap_or(i);
                let Some((at, sample)) = got else { return Ok((i, None)) };
                let at = at.as_secs_f64();
                if s.number(at) % every == 0 {
                    return Ok((i, Some((at, looks[i].pixels(&sample)?))));
                }
            }
        };
        in_step(clip.step_s, next, &mut |n, [a, b]| f(n, Fish { w: looks[0].w, h: looks[0].h, bgra: a.1, px: [a.0, b.0] }))
    }
}

/// Both lens videos read in step: `f` gets every `every`-th pair and says whether to go on.
#[cfg(target_os = "android")]
fn pairs(clip: &Clip, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    use crate::ndk::{streams, Reader};
    let every = every.max(1);
    let s = streams(&clip.path, "video/hevc")?;
    if s.len() < 2 {
        bail!("This clip's lens videos could not be found.");
    }
    let open = |i: usize| Reader::open(&clip.path, Some(i)).context("This phone can't read this clip's lens videos.");
    let a = open(s[0])?;
    let Ok(b) = open(s[1]) else {
        drop(a);
        return in_turns(clip, [s[0], s[1]], every, f);
    };
    let mut read = [a, b];
    let next = &mut |i: usize, s: &InStep<crate::ndk::Picture>| -> Result<_> { Ok((i, read[i].next(&|_, at| s.number(at.as_secs_f64()) % every == 0)?.map(|p| (p.at.as_secs_f64(), p)))) };
    in_step(clip.step_s, next, &mut |n, [x, y]| f(n, Fish { w: x.w as u32, h: x.h as u32, bgra: false, px: [x.rgba, y.rgba] }))
}

/// Some phones decode only one video this large at a time, so there the lenses take turns.
#[cfg(target_os = "android")]
fn in_turns(clip: &Clip, streams: [usize; 2], every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    use crate::ndk::{Picture, Reader};
    let s = InStep::<()>::new(clip.step_s);
    let wanted: Vec<u64> = (0..clip.frames).step_by(every as usize).collect();
    // Each picture takes 60 MB while it waits for the other lens.
    for turn in wanted.chunks(TURN) {
        let (from, to) = (turn[0], turn[turn.len() - 1]);
        // Says whether the lens has more after this.
        let read = |i: usize, got: &mut dyn FnMut(u64, Picture) -> Result<bool>| -> Result<bool> {
            let mut r = Reader::open(&clip.path, Some(streams[i]))?;
            if from > 0 && s.first.get().is_finite() {
                r.seek(std::time::Duration::from_secs_f64(s.first.get() + from as f64 * clip.step_s));
            }
            loop {
                // One past the turn ends it, as its last picture may be missing.
                let wanted = |_, at: std::time::Duration| {
                    let n = s.number(at.as_secs_f64());
                    n >= from && (n % every == 0 || n > to)
                };
                let Some(p) = r.next(&wanted)? else { return Ok(false) };
                let n = s.number(p.at.as_secs_f64());
                if n > to || !got(n, p)? || n == to {
                    return Ok(true);
                }
            }
        };
        let mut first = VecDeque::new();
        let more = read(0, &mut |n, p| {
            first.push_back((n, p));
            Ok(true)
        })?;
        let mut on = true;
        let more = read(1, &mut |n, p| {
            while first.front().is_some_and(|x| x.0 < n) {
                first.pop_front();
            }
            if first.front().is_some_and(|x| x.0 == n) {
                let (_, x) = first.pop_front().unwrap();
                on = f(n, Fish { w: x.w as u32, h: x.h as u32, bgra: false, px: [x.rgba, p.rgba] })?;
            }
            Ok(on)
        })? && more;
        if !on || !more {
            break;
        }
    }
    Ok(())
}

/// How many pictures of one lens are read before the other gets its turn.
#[cfg(target_os = "android")]
const TURN: usize = 10;

#[cfg(target_os = "linux")]
fn pairs(clip: &Clip, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    let ((w, h), mut read) = crate::ffmpeg::lenses(&clip.path, every.max(1), clip.step_s)?;
    in_step(clip.step_s, &mut |i, _| Ok((i, read[i].next()?)), &mut |n, px| f(n, Fish { w, h, bgra: false, px }))
}

#[cfg(target_os = "macos")]
fn pairs(clip: &Clip, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<bool>) -> Result<()> {
    let every = every.max(1);
    let mut read = crate::mac::lenses(&clip.path)?;
    let (w, h) = (read[0].info.w, read[0].info.h);
    let next = &mut |i: usize, s: &InStep<(Vec<u8>, bool)>| -> Result<_> {
        while let Some(at) = read[i].next()?.map(|t| t.as_secs_f64()) {
            if s.number(at) % every == 0 {
                return Ok((i, Some((at, read[i].pixels()?))));
            }
        }
        Ok((i, None))
    };
    in_step(clip.step_s, next, &mut |n, [a, b]| f(n, Fish { w, h, bgra: a.1, px: [a.0, b.0] }))
}

/// Says in plain words when this device can't decode the clip, before anything is started.
pub fn check(c: &Clip) -> Result<()> {
    // Tests use clips without pictures, on computers that may lack the part for real ones.
    #[cfg(all(windows, not(test)))]
    crate::video_in::mf::can_read(crate::video_in::mf::HEVC, crate::video_in::mf::reads)?;
    #[cfg(target_os = "linux")]
    crate::ffmpeg::can_read("hevc")?;
    #[cfg(target_os = "android")]
    {
        // One without videos is told about when it is read.
        let s = crate::ndk::streams(&c.path, "video/hevc").unwrap_or_default();
        if s.first().is_some_and(|s| crate::ndk::Reader::open(&c.path, Some(*s)).is_err()) {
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
    /// `interval_s` is given by someone who knows it better than the file.
    pub fn open(path: &Path, interval_s: Option<f64>) -> Result<MfSource> {
        let mut clip = read(path)?;
        if let Some(s) = interval_s.filter(|s| (0.01..=86_400.0).contains(s)) {
            (clip.interval_s, clip.guessed) = (s, false);
        }
        Ok(MfSource { clip })
    }
}

impl Source for MfSource {
    fn clip(&self) -> &Clip {
        &self.clip
    }
    fn frames(&mut self, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<()>) -> Result<()> {
        pairs(&self.clip, every, &mut |k, fish| f(k, fish).map(|()| true))
    }
    fn first(&mut self) -> Result<Fish> {
        let mut got = None;
        pairs(&self.clip, 1, &mut |_, fish| {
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
    fn neighbour(&self, above: f32) -> Option<Box<dyn Source>> {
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
            if d > best.as_ref().map_or(above, |b| b.0) {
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

    /// The camera's data stream: its first entry, 28 bytes into the file, names the camera.
    fn data() -> Vec<u8> {
        let mut entry = vec![0u8; 8];
        entry[7] = 1;
        let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd.extend(boxed(b"djmd", &entry));
        let mut stco = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stco.extend_from_slice(&28u32.to_be_bytes());
        let stbl = boxed(b"stbl", &[boxed(b"stsd", &stsd), boxed(b"stco", &stco)].concat());
        boxed(b"trak", &boxed(b"mdia", &boxed(b"minf", &stbl)))
    }

    /// The cover picture every fake clip with a preview carries.
    pub fn cover() -> Vec<u8> {
        let px: Vec<u8> = (0..64 * 32).flat_map(|i| [(i % 64 * 4) as u8, 90, 200]).collect();
        crate::jpeg::encode(&px, 64, 32, 92).unwrap()
    }

    /// A clip made at `created` (seconds since 1904) with `frames` photos per lens, ending
    /// `secs` later by its modified time.
    pub fn clip(dir: &Path, name: &str, frames: u32, preview: bool, created: u64, version1: bool, secs: u64) -> PathBuf {
        clip_from("", dir, name, frames, preview, created, version1, secs)
    }

    /// The same from a camera that gives its name.
    #[allow(clippy::too_many_arguments)]
    pub fn clip_from(camera: &str, dir: &Path, name: &str, frames: u32, preview: bool, created: u64, version1: bool, secs: u64) -> PathBuf {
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
        // As the camera writes it: numbered texts, each after its length, one right after the other.
        let mut said = b"\x0a\x10dvtm_OQ102.proto\x52".to_vec();
        said.push(camera.len() as u8);
        said.extend(camera.bytes());
        said.extend(b"Z\x02ok");
        said.resize(64, 0);
        if !camera.is_empty() {
            moov.extend(data());
        }
        let mut file = boxed(b"ftyp", b"isom\0\0\0\0isom");
        file.extend(boxed(b"mdat", &said));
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

/// Made-up clips through the system's own decoders.
#[cfg(test)]
mod reading {
    use super::*;

    /// Nothing when this computer has no part for such videos, as those that only run tests.
    fn lens_values_of(clip: &[u8], every: u64) -> Option<Vec<(u64, i32, i32)>> {
        #[cfg(windows)]
        if !crate::video_in::mf::reads(crate::video_in::mf::HEVC) {
            return None;
        }
        let d = tempfile::tempdir().unwrap();
        // macOS does not know this ending by itself.
        let p = d.path().join("two.OSV");
        std::fs::write(&p, clip).unwrap();
        let c = read(&p).unwrap();
        let mut seen = vec![];
        pairs(&c, every, &mut |n, f| {
            assert!(f.w == f.h && f.px.iter().all(|p| p.len() == (f.w * f.h * 4) as usize), "{} x {}", f.w, f.h);
            // Which of the two comes first is up to the system.
            let (a, b) = (f.px[0][0] as i32, f.px[1][0] as i32);
            seen.push(if n == 0 && a > b || n > 0 && seen.first().is_some_and(|s: &(u64, i32, i32, bool)| s.3) { (n, b, a, true) } else { (n, a, b, false) });
            Ok(true)
        })
        .unwrap();
        // Stopping early is fine.
        let mut n = 0;
        pairs(&c, 1, &mut |_, _| {
            n += 1;
            Ok(n < 2)
        })
        .unwrap();
        assert_eq!(n, 2);
        Some(seen.into_iter().map(|s| (s.0, s.1, s.2)).collect())
    }

    /// The clip is made up: one lens gets brighter, the other darker, so a slip would show.
    #[test]
    fn both_lens_videos_are_read_in_step() {
        let Some(seen) = lens_values_of(include_bytes!("../testdata/two_lenses.mp4"), 3) else { return };
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 3, 6, 9]);
        assert!(seen.windows(2).all(|w| w[1].1 > w[0].1 + 15 && w[1].2 < w[0].2 - 15), "{seen:?}");
    }

    #[test]
    fn after_a_damaged_picture_both_lenses_show_the_same_moment() {
        // Picture 13 of 30 is damaged in one lens, and those up to 20 build on it.
        for every in [1, 5] {
            let Some(seen) = lens_values_of(include_bytes!("../testdata/one_lens_damaged.mp4"), every) else { return };
            // Counted by hand from the brightness each was made with.
            // A Mac may also lose those it was still working on when it met the damage.
            let sure = |n: u64| !(if cfg!(target_os = "macos") { 10..20 } else { 13..20 }).contains(&n);
            for (n, up, down) in seen.iter().filter(|s| sure(s.0)) {
                assert!((up - (28 + *n as i32 * 7)).abs() <= 2 && (down - (238 - *n as i32 * 7)).abs() <= 2, "{n}: {up} {down}");
            }
            assert_eq!(seen.iter().map(|s| s.0).filter(|n| sure(*n)).collect::<Vec<_>>(), (0..30).step_by(every as usize).filter(|n| sure(*n)).collect::<Vec<_>>());
        }
    }
}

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
    fn a_clip_names_its_camera() {
        let d = tempfile::tempdir().unwrap();
        let created = secs(2026, 9, 24, 20, 6, 39) as u64 + FROM_1904;
        for (says, name) in [("Osmo 360 II", "Osmo 360 II"), ("Osmo 360", "Osmo 360"), ("", "Osmo 360"), ("Some other camera", "Osmo 360")] {
            let c = read(&fake::clip_from(says, d.path(), "a.OSV", 12, true, created, false, 60)).unwrap();
            assert_eq!(c.model, name);
        }
    }

    #[test]
    fn a_clip_without_its_name_is_dated_by_the_clock_here() {
        let d = tempfile::tempdir().unwrap();
        let created = secs(2026, 9, 24, 20, 6, 39) as u64 + FROM_1904;
        let c = read(&fake::clip(d.path(), "other.OSV", 12, true, created, false, 60)).unwrap();
        assert_eq!(c.began() * 1000, crate::catalog::on_the_wall(c.start_utc * 1000));
        // As earlier versions named what a phone copied.
        let c = read(&fake::clip(d.path(), "1766556000000-CAM_20260924220639_0012_D.OSV", 12, true, created, false, 60)).unwrap();
        assert_eq!(c.began(), secs(2026, 9, 24, 22, 6, 39));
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
        // Or half a day later, which no camera's pace explains.
        assert_eq!(of("e.OSV", 1674, 43_200), (5.0, true));
        assert_eq!(of(NAME, 1674, 43_200), (5.0, true));
    }

    #[test]
    fn a_card_read_in_another_time_zone_keeps_the_clips_pace() {
        let d = tempfile::tempdir().unwrap();
        let created = secs(2026, 9, 24, 20, 6, 39) as u64 + FROM_1904;
        let of = |name: &str, frames, took| read(&fake::clip(d.path(), name, frames, true, created, false, took)).map(|c| (c.interval_s, c.guessed)).unwrap();
        // The camera's clock is two hours ahead of UTC, as its name for the clip says.
        assert_eq!(of(NAME, 1674, 8368 + 7200), (5.0, false));
        assert_eq!(of(NAME, 1674, 8368 - 7200), (5.0, false));
        assert_eq!(of("a.OSV", 1674, 8368 + 3600), (5.0, false));
        assert_eq!(of("a.OSV", 3814, 30_515), (8.0, false));
        // One that took its time to finish.
        assert_eq!(of("a.OSV", 1674, 8368 + 25), (5.0, false));
        // Few photos fit too many paces to tell, so the file is believed.
        assert_eq!(of(NAME, 20, 7300), (USUAL_S, true));
        assert_eq!(of(NAME, 20, 101), (5.0, false));
        // Ordinary video, fast timelapses and ones made to run faster.
        assert!((of("a.OSV", 2662, 89).0 - 1001.0 / 30_000.0).abs() < 1e-9);
        assert!((of("a.OSV", 300, 12).0 - 1001.0 / 30_000.0).abs() < 1e-9);
        assert_eq!(of("a.OSV", 2000, 1003), (0.5, false));
        assert!((of("a.OSV", 3000, 1002).0 - 10.0 * 1001.0 / 30_000.0).abs() < 1e-9);
    }

    #[test]
    fn a_given_pace_is_taken() {
        let d = tempfile::tempdir().unwrap();
        let p = fake::clip(d.path(), "a.OSV", 1674, true, secs(2026, 9, 24, 20, 6, 39) as u64 + FROM_1904, false, 0);
        let of = |s| MfSource::open(&p, s).map(|m| (m.clip.interval_s, m.clip.guessed)).unwrap();
        assert_eq!((of(None), of(Some(8.0))), ((5.0, true), (8.0, false)));
        for nonsense in [0.0, -3.0, f64::NAN, 1e9] {
            assert_eq!(of(Some(nonsense)), (5.0, true));
        }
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
    fn a_clip_the_camera_could_not_finish_says_so() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(NAME);
        // Its pictures are there, but the list of them, which comes last, is not.
        std::fs::write(&p, [b"\0\0\0\x14ftypisom\0\0\0\0isom\0\x10\0\0mdat".as_slice(), &[7u8; 5000]].concat()).unwrap();
        let e = read(&p).unwrap_err();
        assert!(e.is::<CutOff>() && e.to_string().contains("cut off"), "{e}");
        std::fs::write(&p, b"").unwrap();
        assert!(read(&p).unwrap_err().is::<CutOff>());
        std::fs::write(&p, b"not a clip at all").unwrap();
        let e = read(&p).unwrap_err();
        assert!(!e.is::<CutOff>() && e.to_string().contains("is not an Osmo 360 clip"), "{e}");
    }

    /// Lens 0 has all pictures, lens 1 lacks some, as after damage to the clip.
    #[test]
    fn a_picture_missing_in_one_lens_shifts_nothing() {
        for (every, step) in [(1u64, 0.1), (3, 1001.0 / 30_000.0)] {
            let has = [(0..60).collect::<Vec<u64>>(), (0..60).filter(|n| !(20..30).contains(n) && *n != 45).collect()];
            let mut at = [0usize; 2];
            let mut most = 0;
            let mut seen = vec![];
            let next = &mut |i: usize, s: &InStep<u64>| -> Result<_> {
                most = most.max(s.wait[0].len() + s.wait[1].len());
                loop {
                    let Some(&n) = has[i].get(at[i]) else { return Ok((i, None)) };
                    at[i] += 1;
                    // Later than it should be by a little, as some players count.
                    let t = 0.0667 + n as f64 * step + i as f64 * 0.001;
                    if s.number(t) % every == 0 {
                        return Ok((i, Some((t, n))));
                    }
                }
            };
            in_step(step, next, &mut |n, [a, b]| {
                seen.push((n, a, b));
                Ok(true)
            })
            .unwrap();
            let both: Vec<u64> = has[1].iter().copied().filter(|n| n % every == 0).collect();
            assert_eq!(seen, both.iter().map(|n| (*n, *n, *n)).collect::<Vec<_>>());
            // Each takes 60 MB in a real clip.
            assert!(most <= 2, "{most} pictures waited");
        }
    }

    #[test]
    fn reading_ends_with_the_shorter_lens() {
        let mut read = [0u32; 2];
        let mut n = 0;
        let next = &mut |i: usize, _: &InStep<()>| -> Result<_> {
            read[i] += 1;
            Ok((i, (i == 0 || read[1] <= 5).then_some((read[i] as f64, ()))))
        };
        in_step(1.0, next, &mut |_, _| {
            n += 1;
            Ok(true)
        })
        .unwrap();
        assert!(n == 5 && read[0] <= 7, "{n} {read:?}");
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
        /// Gives no more after this many frames, and says why or just ends.
        short: Option<(u64, Option<&'static str>)>,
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
            clip: Clip { path: PathBuf::from(name), frames, lens: (1024, 1024), step_s: 1001.0 / 30_000.0, model: "Osmo 360 II".into(), has_preview: true, cover_at: Some((0, 1)), start_utc, start_local: local_stamp(name), interval_s: 5.0, guessed: false, bytes: 1000 + frames },
            fish: Fish { w: 1024, h: 1024, bgra: false, px: [px(&f[0]), px(&f[1])] },
            cover,
            firsts: Arc::new(AtomicUsize::new(0)),
            yank: None,
            short: None,
            beside: Default::default(),
        }
    }

    impl Source for Made {
        fn clip(&self) -> &Clip {
            &self.clip
        }
        fn frames(&mut self, every: u64, f: &mut dyn FnMut(u64, Fish) -> Result<()>) -> Result<()> {
            for k in (0..self.clip.frames).step_by(every as usize) {
                if let Some((_, why)) = self.short.filter(|s| k >= s.0) {
                    return why.map_or(Ok(()), |w| Err(anyhow::anyhow!(w)));
                }
                if let Some((at, out)) = &self.yank {
                    if k >= *at {
                        // The writers may put another photo in meanwhile.
                        while let Some(d) = std::fs::read_dir(out)?.next() {
                            let _ = std::fs::remove_dir_all(d?.path());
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
        fn neighbour(&self, _: f32) -> Option<Box<dyn Source>> {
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
        import(m, every, size, d).map(|i| i.dir)
    }
    fn import(m: &mut Made, every: u32, size: (u32, u32), d: &Path) -> Result<Imported> {
        to_photos(m, every, size, &d.join("photos"), &d.join("lenses"), gpu(), &AtomicBool::new(false), &mut |_, _| {})
    }

    #[test]
    fn a_clip_becomes_stamped_photos() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let mut m = made(NAME, 12, false);
        known(&d.path().join("lenses"), &m.clip);
        let mut seen = Vec::new();
        let i = to_photos(&mut m, 2, OUT, &d.path().join("photos"), &d.path().join("lenses"), gpu(), &AtomicBool::new(false), &mut |n, t| seen.push((n, t))).unwrap();
        // Photos made, not frames of the clip.
        assert_eq!(seen, (1..=6).map(|n| (n, 6)).collect::<Vec<_>>());
        assert_eq!((i.made, i.wanted, i.dim), (6, 6, false));
        let sets = crate::catalog::scan(&[i.dir]);
        assert_eq!(sets.len(), 1);
        let s = &sets[0];
        assert_eq!((s.files.len(), s.interval_s, s.camera.as_str(), s.is_360), (6, 10.0, "Osmo 360 II", true));
        assert_eq!((s.files[0].width, s.files[0].height), OUT);
        assert_eq!(s.files[0].time_ms, secs(2026, 9, 24, 22, 6, 39) * 1000);
        let p = crate::jpeg::decode(&std::fs::read(&s.files[0].path).unwrap()).unwrap();
        assert_eq!((p.w, p.h), (7680, 3840));
    }

    #[test]
    fn a_clip_that_breaks_off_keeps_its_photos_and_says_how_many() {
        let whys = [None, Some("the card is gone")];
        for why in whys {
            let d = tempfile::tempdir().unwrap();
            let mut m = made(NAME, 12, false);
            known(&d.path().join("lenses"), &m.clip);
            m.short = Some((5, why));
            let i = import(&mut m, 1, SMALL, d.path()).unwrap();
            assert_eq!((i.made, i.wanted), (5, 12));
            assert_eq!(std::fs::read_dir(&i.dir).unwrap().count(), 5);
            // One or two too few are not worth a word.
            m.short = Some((10, why));
            let i = import(&mut m, 1, SMALL, d.path()).unwrap();
            assert_eq!((i.made, i.wanted), (10, 10));
        }
        for why in whys {
            for few in [0, 2] {
                let d = tempfile::tempdir().unwrap();
                let mut m = made(NAME, 12, false);
                known(&d.path().join("lenses"), &m.clip);
                m.short = Some((few, why));
                let e = run(&mut m, 1, SMALL, d.path()).unwrap_err().to_string();
                assert!(e.contains(why.unwrap_or("could be read. It may be damaged")), "{e}");
                assert_eq!(std::fs::read_dir(d.path().join("photos")).unwrap().count(), 0);
            }
        }
    }

    #[test]
    fn photos_on_their_way_are_not_found_until_all_are_there() {
        let d = tempfile::tempdir().unwrap();
        let photos = d.path().join("photos");
        let mut m = made(NAME, 6, false);
        known(&d.path().join("lenses"), &m.clip);
        let mut most = 0;
        let mut look = |_, _| {
            most = most.max(std::fs::read_dir(&photos).unwrap().flatten().map(|d| std::fs::read_dir(d.path()).unwrap().count()).sum::<usize>());
            assert!(crate::catalog::scan(&[photos.clone()]).is_empty());
        };
        let i = to_photos(&mut m, 1, SMALL, &photos, &d.path().join("lenses"), gpu(), &AtomicBool::new(false), &mut look).unwrap();
        assert!(most > 3, "{most}");
        assert_eq!(i.dir, photos.join("CAM_20260924220639_0012_D 20260924_220639"));
        let sets = crate::catalog::scan(&[photos.clone()]);
        assert_eq!((sets.len(), sets[0].files.len()), (1, 6));
        assert_eq!((std::fs::read_dir(&photos).unwrap().count(), std::fs::read_dir(&i.dir).unwrap().count()), (1, 6));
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
        // With nothing to borrow, a dark clip is still fitted, and says it may not be good.
        let mut night = made("CAM_20260924230000_0013_D.OSV", 3, true);
        assert!(import(&mut night, 1, SMALL, d.path()).unwrap().dim);
        assert_eq!(night.firsts.load(Ordering::Relaxed), 1);
        // A bright clip's fit becomes the camera's, and the next dark clip uses it.
        let mut day = made(NAME, 3, false);
        run(&mut day, 1, SMALL, d.path()).unwrap();
        let mut later = made("CAM_20260925010000_0014_D.OSV", 3, true);
        assert!(!import(&mut later, 1, SMALL, d.path()).unwrap().dim);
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
        // Nor does it use what little it shows itself.
        let of = |m: &Made| serde_json::from_slice::<Rig>(&std::fs::read(d.path().join("lenses").join(fit_name(&m.clip))).unwrap()).unwrap();
        same_shape(&of(&day), &of(&white));
        same_stance(&of(&day), &of(&white));
        // Values of its own, as earlier versions gave to clips with even less in them, are not kept.
        for v in white.fish.px.iter_mut().flatten().chain(&mut white.cover.px) {
            *v = 225 + (*v).saturating_sub(215) / 3;
        }
        assert!(detail(&white.cover).unwrap() < HAZY);
        let mut old = of(&white);
        old.lenses[0].f *= 1.02;
        std::fs::write(d.path().join("lenses").join(fit_name(&white.clip)), serde_json::to_vec(&old).unwrap()).unwrap();
        run(&mut white, 1, SMALL, d.path()).unwrap();
        same_shape(&of(&day), &of(&white));
    }

    #[test]
    fn another_camera_gets_lens_values_of_its_own() {
        let _lock = crate::test_lock::heavy();
        let d = tempfile::tempdir().unwrap();
        let lenses = d.path().join("lenses");
        std::fs::create_dir_all(&lenses).unwrap();
        // The first camera's best clip was clearer than this one.
        let first = Camera { rig: crate::stitch::tests::true_rig(), detail: 0.9 };
        std::fs::write(lenses.join("camera-1024.json"), serde_json::to_vec(&first).unwrap()).unwrap();
        let mut rig = first.rig;
        for (l, by) in rig.lenses.iter_mut().zip([-11.0, 9.0]) {
            (l.cx, l.cy, l.f) = (l.cx + by, l.cy - by, l.f * 1.02);
        }
        let mut m = made_with(NAME, 3, false, rig);
        run(&mut m, 1, SMALL, d.path()).unwrap();
        let got: Rig = serde_json::from_slice(&std::fs::read(lenses.join(fit_name(&m.clip))).unwrap()).unwrap();
        same_stance(&got, &rig);
        assert!(got.lenses.iter().zip(rig.lenses).all(|(a, b)| (a.cx - b.cx).abs() < 1.5 && (a.f / b.f - 1.0).abs() < 0.01), "{got:?}");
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
        let mut src = MfSource::open(Path::new(&p), None).unwrap();
        let every = (src.clip().frames / 4).max(1) as u32;
        let t = std::time::Instant::now();
        let mut n = 0;
        let dir = to_photos(&mut src, every, OUT, &d.path().join("photos"), &d.path().join("lenses"), gpu(), &AtomicBool::new(false), &mut |_, _| n += 1).unwrap().dir;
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
        struct Small(MfSource, Clip);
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
        let clip = MfSource::open(Path::new(&std::env::var("OTL_OSV").unwrap()), None).unwrap();
        let small = Clip { path: PathBuf::from(std::env::var("OTL_SMALL").unwrap()), ..clip.clip().clone() };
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
        let mut src = Small(clip, small);
        let t = std::time::Instant::now();
        let made = to_photos(&mut src, 1, OUT, &out, &out.join("lenses"), gpu(), &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        println!("{} photos in {:.1} s", made.made, t.elapsed().as_secs_f32());
    }

    /// Run with OTL_OSV naming a real clip, to see how fast its pictures come.
    #[test]
    #[ignore]
    fn real_clip_is_read() {
        let c = read(Path::new(&std::env::var("OTL_OSV").expect("OTL_OSV"))).unwrap();
        let (t, mut n) = (std::time::Instant::now(), 0);
        pairs(&c, 1, &mut |_, _| {
            n += 1;
            Ok(n < 60)
        })
        .unwrap();
        println!("{n} pairs of {} x {}, {:.0} ms each", c.lens.0, c.lens.1, t.elapsed().as_secs_f64() * 1000.0 / n as f64);
    }

    /// Run with OTL_OSV naming a real clip.
    #[test]
    #[ignore]
    fn real_clip_headers() {
        let p = std::env::var("OTL_OSV").expect("OTL_OSV");
        println!("{:?}", read(Path::new(&p)).unwrap());
    }
}
