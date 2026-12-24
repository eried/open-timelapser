//! Finds timelapse sets in folders and copies them off a card.
//! The only module that opens files on the camera card, and it only reads them.

use crate::rot::Span;
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Fewer photos than this is not a timelapse.
pub const MIN_FRAMES: usize = 3;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FileInfo {
    pub path: PathBuf,
    pub size: u64,
    /// Capture time in milliseconds. Camera local time, only used for order and spacing.
    pub time_ms: i64,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SetInfo {
    pub id: String,
    pub camera: String,
    pub stamp: String,
    pub files: Vec<FileInfo>,
    pub interval_s: f64,
    pub is_360: bool,
    /// What a plain photo sees along its longer side, in degrees. 0: not known.
    #[serde(default)]
    pub fov: f32,
}

/// For plain photos that do not say how wide they are: about a 28 mm lens, as on phones.
const USUAL_FOV: f32 = 65.0;

impl SetInfo {
    /// How wide a plain photo is taken to be.
    pub fn width_seen(&self) -> f32 {
        if (5.0..=150.0).contains(&self.fov) { self.fov } else { USUAL_FOV }
    }
    pub fn span(&self) -> Span {
        match self.files.iter().find(|f| f.width > 0 && f.height > 0) {
            Some(f) if !self.is_360 => Span::window(self.width_seen(), f.width, f.height),
            _ => Span::Sphere,
        }
    }
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

struct Found {
    info: FileInfo,
    camera: String,
    /// Degrees seen along the longer side, when the photo says so.
    fov: f32,
    /// `20260402_223132` and the counter, for names like `IMG_20260402_223132_00_478.jpg`.
    stamp: Option<(String, u32)>,
}

pub fn scan(roots: &[PathBuf]) -> Vec<SetInfo> {
    let mut paths = Vec::new();
    for r in roots {
        walk(r, 0, &mut paths);
    }
    paths.sort();
    paths.dedup();
    let found: Vec<Found> = paths.par_iter().filter_map(|p| inspect(p).ok()).collect();

    let mut stamped: BTreeMap<(String, String, u32, u32), Vec<Found>> = BTreeMap::new();
    let mut loose: BTreeMap<(PathBuf, String, u32, u32), Vec<Found>> = BTreeMap::new();
    for f in found {
        let (w, h) = (f.info.width, f.info.height);
        match &f.stamp {
            Some((s, _)) => stamped.entry((s.clone(), f.camera.clone(), w, h)).or_default().push(f),
            None => {
                let dir = f.info.path.parent().unwrap_or(Path::new("")).to_path_buf();
                loose.entry((dir, f.camera.clone(), w, h)).or_default().push(f)
            }
        }
    }

    let mut sets = Vec::new();
    for ((stamp, camera, ..), mut v) in stamped {
        v.sort_by_key(|f| (f.info.time_ms, f.stamp.as_ref().map(|s| s.1), f.info.path.clone()));
        push_set(&mut sets, stamp, camera, v);
    }
    for ((_, camera, ..), mut v) in loose {
        v.sort_by_key(|f| (f.info.time_ms, f.info.path.clone()));
        for part in split_by_gap(v) {
            let stamp = part[0].info.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            push_set(&mut sets, stamp, camera.clone(), part);
        }
    }
    sets.sort_by_key(|s| s.files[0].time_ms);
    sets
}

fn push_set(sets: &mut Vec<SetInfo>, stamp: String, camera: String, v: Vec<Found>) {
    if v.len() < MIN_FRAMES {
        return;
    }
    let fov = v[0].fov;
    let files: Vec<FileInfo> = v.into_iter().map(|f| f.info).collect();
    let (w, h) = (files[0].width, files[0].height);
    let mut hash = crc32fast::Hasher::new();
    for f in &files {
        hash.update(f.path.file_name().unwrap_or_default().to_string_lossy().as_bytes());
        hash.update(&f.size.to_le_bytes());
    }
    sets.push(SetInfo {
        id: format!("{}-{:08x}", stamp, hash.finalize()),
        interval_s: median_interval_ms(&files) as f64 / 1000.0,
        is_360: w == 2 * h,
        fov,
        camera,
        stamp,
        files,
    });
}

fn median_interval_ms(files: &[FileInfo]) -> i64 {
    let mut d: Vec<i64> = files.windows(2).map(|w| w[1].time_ms - w[0].time_ms).collect();
    d.sort_unstable();
    d.get(d.len() / 2).copied().unwrap_or(0)
}

/// Starts a new set when a pause is far longer than the rhythm so far.
fn split_by_gap(v: Vec<Found>) -> Vec<Vec<Found>> {
    let mut out: Vec<Vec<Found>> = Vec::new();
    for f in v {
        let fresh = match out.last() {
            None => true,
            Some(cur) => {
                let gap = f.info.time_ms - cur.last().unwrap().info.time_ms;
                let mut d: Vec<i64> = cur.windows(2).map(|w| w[1].info.time_ms - w[0].info.time_ms).collect();
                d.sort_unstable();
                let typical = d.get(d.len() / 2).copied().unwrap_or(120_000).max(1000);
                gap > typical * 4
            }
        };
        if fresh {
            out.push(Vec::new());
        }
        out.last_mut().unwrap().push(f);
    }
    out
}

/// Non-empty Osmo `.OSV` clips in these folders.
pub fn clips(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for r in roots {
        walk_for(r, 0, &mut out, &|n| n.to_ascii_lowercase().ends_with(".osv"));
    }
    out.sort();
    out.dedup();
    out.retain(|p| fs::metadata(p).is_ok_and(|m| m.len() > 0));
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    walk_for(dir, depth, out, &is_jpeg_name)
}

fn walk_for(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, keep: &dyn Fn(&str) -> bool) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => walk_for(&p, depth + 1, out, keep),
            Ok(_) if keep(&name) => out.push(p),
            _ => {}
        }
    }
}

fn is_jpeg_name(n: &str) -> bool {
    let n = n.to_ascii_lowercase();
    n.ends_with(".jpg") || n.ends_with(".jpeg")
}

/// Reads only the headers. Some cameras put megabytes of preview data before the
/// image size, so this hops from marker to marker instead of reading a fixed amount.
fn inspect(path: &Path) -> Result<Found> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    let mut head = Vec::with_capacity(32 << 10);
    (&mut file).take(32 << 10).read_to_end(&mut head)?;
    if exif_is_longer_than(&head) {
        (&mut file).take(96 << 10).read_to_end(&mut head)?;
    }
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
    let (mut time_ms, mut camera, mut size, mut fov, mut turned) = (mtime, String::new(), None, 0.0, false);
    if let Ok(x) = exif::Reader::new().read_from_container(&mut Cursor::new(&head)) {
        if let Some(t) = exif_time(&x) {
            time_ms = t;
        }
        camera = exif_text(&x, exif::Tag::Model).unwrap_or_default();
        let n = |t| x.get_field(t, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)).filter(|v| *v > 0);
        size = n(exif::Tag::PixelXDimension).zip(n(exif::Tag::PixelYDimension));
        // As if on 36 mm wide film.
        fov = n(exif::Tag::FocalLengthIn35mmFilm).map_or(0.0, |f| (18.0 / f as f32).atan().to_degrees() * 2.0);
        turned = n(exif::Tag::Orientation).is_some_and(|o| (5..=8).contains(&o));
    }
    // Over USB, hopping through a photo costs far more than this one read.
    let (width, height) = size.or_else(|| jpeg_size(&mut file)).context("not a JPEG")?;
    // The camera was held upright: the photo is turned when it is read.
    let (width, height) = if turned { (height, width) } else { (width, height) };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    Ok(Found {
        info: FileInfo { path: path.to_path_buf(), size: meta.len(), time_ms, width, height },
        camera,
        fov,
        stamp: parse_stamp(&stem),
    })
}

/// Shutter time in seconds, ISO and aperture of a photo, each 0 when it does not say. Read once.
pub fn settings(path: &Path) -> [f32; 3] {
    use std::collections::HashMap;
    static KNOWN: std::sync::Mutex<Option<HashMap<PathBuf, [f32; 3]>>> = std::sync::Mutex::new(None);
    let mut g = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = g.get_or_insert_with(HashMap::new);
    if let Some(v) = known.get(path) {
        return *v;
    }
    let read = || -> Option<[f32; 3]> {
        let mut head = vec![];
        File::open(path).ok()?.take(128 << 10).read_to_end(&mut head).ok()?;
        let x = exif::Reader::new().read_from_container(&mut Cursor::new(&head)).ok()?;
        let n = |t| {
            x.get_field(t, exif::In::PRIMARY).map_or(0.0, |f| match &f.value {
                exif::Value::Rational(v) => v.first().map_or(0.0, |r| r.to_f64()) as f32,
                v => v.get_uint(0).unwrap_or(0) as f32,
            })
        };
        Some([exif::Tag::ExposureTime, exif::Tag::PhotographicSensitivity, exif::Tag::FNumber].map(|t| Some(n(t)).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0)))
    };
    let v = read().unwrap_or_default();
    known.insert(path.to_path_buf(), v);
    v
}

fn exif_is_longer_than(head: &[u8]) -> bool {
    head.len() > 5 && head[2..4] == [0xFF, 0xE1] && u16::from_be_bytes([head[4], head[5]]) as usize + 4 > head.len()
}

fn exif_text(x: &exif::Exif, tag: exif::Tag) -> Option<String> {
    match &x.get_field(tag, exif::In::PRIMARY)?.value {
        exif::Value::Ascii(v) => Some(String::from_utf8_lossy(v.first()?).trim_matches(['\0', ' ']).to_string()),
        _ => None,
    }
}

fn exif_time(x: &exif::Exif) -> Option<i64> {
    let s = exif_text(x, exif::Tag::DateTimeOriginal)?;
    let d = exif::DateTime::from_ascii(s.as_bytes()).ok()?;
    if d.year == 0 {
        return None;
    }
    let sub = exif_text(x, exif::Tag::SubSecTimeOriginal)
        .and_then(|s| format!("{:0<3}", s.chars().take(3).collect::<String>()).parse::<i64>().ok())
        .unwrap_or(0);
    let days = days_from_civil(d.year as i64, d.month as i64, d.day as i64);
    Some((days * 86400 + d.hour as i64 * 3600 + d.minute as i64 * 60 + d.second as i64) * 1000 + sub)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// A moment in UTC as the clock on the wall showed it here, both in milliseconds since 1970.
#[cfg(windows)]
pub fn on_the_wall(utc_ms: i64) -> i64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    let (days, ms) = (utc_ms.div_euclid(86_400_000), utc_ms.rem_euclid(86_400_000));
    let (y, m, d) = crate::overlay::civil(days);
    let part = |unit: i64, of: i64| (ms / unit % of) as u16;
    let t = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, wHour: part(3_600_000, 24), wMinute: part(60_000, 60), wSecond: part(1000, 60), ..Default::default() };
    let mut l = SYSTEMTIME::default();
    if unsafe { windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime(None, &t, &mut l) }.is_err() {
        return utc_ms;
    }
    let days = days_from_civil(l.wYear as i64, l.wMonth as i64, l.wDay as i64);
    (days * 86_400 + l.wHour as i64 * 3600 + l.wMinute as i64 * 60 + l.wSecond as i64) * 1000 + ms % 1000
}
/// A moment in UTC as the clock on the wall showed it here, both in milliseconds since 1970.
#[cfg(not(windows))]
pub fn on_the_wall(utc_ms: i64) -> i64 {
    let at = utc_ms.div_euclid(1000) as libc::time_t;
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&at, &mut t) }.is_null() {
        return utc_ms;
    }
    utc_ms + t.tm_gmtoff as i64 * 1000
}

fn parse_stamp(stem: &str) -> Option<(String, u32)> {
    let p: Vec<&str> = stem.split('_').collect();
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if p.len() == 5 && p[0] == "IMG" && digits(p[1], 8) && digits(p[2], 6) {
        return Some((format!("{}_{}", p[1], p[2]), p[4].parse().ok()?));
    }
    None
}

/// Width and height from the first start-of-frame marker.
pub fn jpeg_size<R: Read + Seek>(r: &mut R) -> Option<(u32, u32)> {
    let mut b = [0u8; 9];
    r.seek(SeekFrom::Start(0)).ok()?;
    r.read_exact(&mut b[..2]).ok()?;
    if b[..2] != [0xFF, 0xD8] {
        return None;
    }
    loop {
        r.read_exact(&mut b[..4]).ok()?;
        if b[0] != 0xFF {
            return None;
        }
        if b[1] == 0xFF {
            r.seek(SeekFrom::Current(-3)).ok()?;
            continue;
        }
        let len = u16::from_be_bytes([b[2], b[3]]) as i64;
        if matches!(b[1], 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            r.read_exact(&mut b[4..9]).ok()?;
            let (h, w) = (u16::from_be_bytes([b[5], b[6]]) as u32, u16::from_be_bytes([b[7], b[8]]) as u32);
            return (w > 0 && h > 0).then_some((w, h));
        }
        if b[1] == 0xDA || len < 2 {
            return None;
        }
        r.seek(SeekFrom::Current(len - 2)).ok()?;
    }
}

/// Where a photo lands inside the library. The camera folder is kept because the
/// counter wraps: one set can hold `_246.jpg` twice, in two folders.
pub fn library_path(dest: &Path, set: &SetInfo, f: &FileInfo) -> PathBuf {
    let dir = f.path.parent().and_then(|p| p.file_name()).unwrap_or_default();
    dest.join(&set.id).join(dir).join(f.path.file_name().unwrap_or_default())
}

/// Whether the photos already lie where [`library_path`] would put them.
pub fn already_in(dest: &Path, set: &SetInfo) -> bool {
    let mut dirs: Vec<(Option<&Path>, PathBuf)> = set.files.iter().map(|f| (f.path.parent(), library_path(dest, set, f))).collect();
    dirs.dedup_by(|a, b| a.0 == b.0);
    dirs.iter().all(|(from, to)| {
        let real = |p: Option<&Path>| p.and_then(|p| fs::canonicalize(p).ok());
        real(*from).is_some_and(|a| real(to.parent()) == Some(a))
    })
}

/// Copies one photo and returns its bytes. Skips a finished copy, replaces a partial one.
pub fn copy_file(src: &FileInfo, to: &Path) -> Result<Vec<u8>> {
    if fs::metadata(to).map(|m| m.len() == src.size).unwrap_or(false) {
        return Ok(fs::read(to)?);
    }
    let bytes = fs::read(&src.path).with_context(|| format!("reading {}", src.path.display()))?;
    if bytes.len() as u64 != src.size {
        bail!("{} changed size while copying", src.path.display());
    }
    fs::create_dir_all(to.parent().context("no parent folder")?)?;
    let part = to.with_extension("part");
    let mut f = File::create(&part)?;
    f.write_all(&bytes)?;
    if let Ok(t) = fs::metadata(&src.path).and_then(|m| m.modified()) {
        let _ = f.set_modified(t);
    }
    f.sync_all()?;
    drop(f);
    if crc32fast::hash(&fs::read(&part)?) != crc32fast::hash(&bytes) {
        let _ = fs::remove_file(&part);
        bail!("{} did not copy correctly", src.path.display());
    }
    fs::rename(&part, to)?;
    Ok(bytes)
}

#[derive(Debug, Default, Serialize)]
pub struct CopyReport {
    pub copied: usize,
    pub failed: Vec<String>,
}

pub fn copy_set(set: &SetInfo, dest: &Path, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<CopyReport> {
    let mut r = CopyReport::default();
    for (i, f) in set.files.iter().enumerate() {
        match copy_file(f, &library_path(dest, set, f)) {
            Ok(_) => r.copied += 1,
            Err(e) => r.failed.push(format!("{e:#}")),
        }
        progress(i + 1, set.files.len());
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn a_photo_cut_after_five_bytes_is_passed_over() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("x.jpg"), [0xFF, 0xD8, 0xFF, 0xE1, 0]).unwrap();
        assert!(scan(&[d.path().to_path_buf()]).is_empty());
    }

    #[test]
    fn the_clock_on_the_wall_is_a_few_hours_off_at_most() {
        for utc in [0i64, 951_782_399_123, 1_775_169_092_000, 1_782_000_000_500] {
            let off = on_the_wall(utc) - utc;
            assert!(off.abs() <= 14 * 3_600_000 && off % 900_000 == 0, "{utc}: {off}");
        }
    }

    fn photo(dir: &Path, name: &str, sec: u64) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        let img = vec![(sec % 200) as u8; 64 * 32 * 3];
        fs::write(&p, crate::jpeg::encode(&img, 64, 32, 80).unwrap()).unwrap();
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + sec);
        File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        p
    }
    fn names(s: &SetInfo) -> Vec<String> {
        s.files.iter().map(|f| f.path.file_stem().unwrap().to_string_lossy()[23..].to_string()).collect()
    }

    #[test]
    fn stamped_photos_read_back_like_a_cameras() {
        let d = tempfile::tempdir().unwrap();
        let start = (days_from_civil(2026, 9, 24) * 86400 + 22 * 3600 + 6 * 60 + 44) * 1000 + 33;
        let px = vec![90u8; 64 * 32 * 3];
        for k in 0..3i64 {
            let s = crate::jpeg::Stamp { local_ms: start + k * 5000, model: "Osmo 360 II".into(), w: 7680, h: 3840 };
            fs::write(d.path().join(format!("IMG_20260924_220644_00_{:05}.jpg", k + 1)), crate::jpeg::encode_stamped(&px, 64, 32, 92, &s).unwrap()).unwrap();
        }
        let sets = scan(&[d.path().to_path_buf()]);
        assert_eq!(sets.len(), 1);
        let s = &sets[0];
        assert_eq!((s.camera.as_str(), s.files.len(), s.interval_s), ("Osmo 360 II", 3, 5.0));
        assert_eq!(s.files[0].time_ms, start);
        assert_eq!((s.files[0].width, s.files[0].height), (7680, 3840));
        assert!(s.is_360);
        // Still a picture anyone can open.
        assert_eq!(crate::jpeg::decode(&fs::read(&s.files[1].path).unwrap()).unwrap().w, 64);
    }

    #[test]
    fn plain_photos_say_how_wide_they_are_and_how_they_were_held() {
        let d = tempfile::tempdir().unwrap();
        // Two directories: held upright, and 24 mm.
        let mut tiff = b"II*\0".to_vec();
        tiff.extend([8, 0, 0, 0, 2, 0]);
        tiff.extend([0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        tiff.extend([0x69, 0x87, 4, 0, 1, 0, 0, 0, 38, 0, 0, 0]);
        tiff.extend([0, 0, 0, 0, 1, 0]);
        tiff.extend([0x05, 0xA4, 3, 0, 1, 0, 0, 0, 24, 0, 0, 0, 0, 0, 0, 0]);
        for k in 0..3 {
            let mut out = Vec::new();
            let mut e = jpeg_encoder::Encoder::new(&mut out, 90);
            e.add_app_segment(1, &[b"Exif\0\0".as_slice(), &tiff].concat()).unwrap();
            e.encode(&vec![90u8; 64 * 48 * 3], 64, 48, jpeg_encoder::ColorType::Rgb).unwrap();
            fs::write(d.path().join(format!("DSC_{k:04}.jpg")), out).unwrap();
        }
        let s = scan(&[d.path().to_path_buf()]).remove(0);
        assert!(!s.is_360 && (s.files[0].width, s.files[0].height) == (48, 64), "{s:?}");
        assert!((s.width_seen() - 73.74).abs() < 0.1, "{}", s.fov);
        let Span::Window { x, y } = s.span() else { panic!() };
        assert!((y - 0.75).abs() < 0.001 && (x - 0.5625).abs() < 0.001);
        // Projects from before keep opening.
        let mut old = serde_json::to_value(&s).unwrap();
        old.as_object_mut().unwrap().remove("fov");
        assert_eq!(serde_json::from_value::<SetInfo>(old).unwrap().width_seen(), USUAL_FOV);
    }

    #[test]
    fn joins_counter_wrap_across_folders() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("Camera02"), t.path().join("Camera03"));
        photo(&b, "IMG_20260402_223132_00_001.jpg", 20);
        photo(&b, "IMG_20260402_223132_00_002.jpg", 30);
        photo(&a, "IMG_20260402_223132_00_998.jpg", 0);
        photo(&a, "IMG_20260402_223132_00_999.jpg", 10);
        let s = scan(&[t.path().to_path_buf()]);
        assert_eq!(s.len(), 1);
        assert_eq!(names(&s[0]), ["998", "999", "001", "002"]);
        assert_eq!(s[0].interval_s, 10.0);
        assert!(s[0].is_360);
    }

    #[test]
    fn splits_on_stamp() {
        let t = tempfile::tempdir().unwrap();
        for i in 1..=4 {
            photo(t.path(), &format!("IMG_20260310_224606_00_{i:03}.jpg"), i * 5);
            photo(t.path(), &format!("IMG_20260312_210149_00_{i:03}.jpg"), 100 + i * 5);
        }
        assert_eq!(scan(&[t.path().to_path_buf()]).len(), 2);
    }

    #[test]
    fn ignores_other_files() {
        let t = tempfile::tempdir().unwrap();
        for n in ["a.insv", "a.lrv", "a.OSV", "broken.jpg", "IMG_20260101_000000_00_002.jpg"] {
            fs::write(t.path().join(n), b"nothing").unwrap();
        }
        photo(t.path(), "IMG_20260101_000000_00_001.jpg", 1);
        assert!(scan(&[t.path().to_path_buf()]).is_empty());
        assert!(scan(&[t.path().join("missing")]).is_empty());
    }

    #[test]
    fn unknown_names_group_by_interval() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..5u64 {
            photo(t.path(), &format!("DSC{i:04}.jpg"), i * 5);
            photo(t.path(), &format!("DSC1{i:03}.jpg"), 620 + i * 5);
        }
        let s = scan(&[t.path().to_path_buf()]);
        assert_eq!(s.iter().map(|s| s.files.len()).collect::<Vec<_>>(), [5, 5]);
    }

    #[test]
    fn copy_resumes_and_verifies() {
        let t = tempfile::tempdir().unwrap();
        let (src, dst) = (t.path().join("card/Camera02"), t.path().join("lib"));
        for i in 1..=3 {
            photo(&src, &format!("IMG_20260402_223132_00_{i:03}.jpg"), i * 5);
        }
        let set = scan(&[src.clone()]).remove(0);
        let before: Vec<_> = set.files.iter().map(|f| fs::read(&f.path).unwrap()).collect();
        let first = library_path(&dst, &set, &set.files[0]);
        fs::create_dir_all(first.parent().unwrap()).unwrap();
        fs::write(&first, b"half").unwrap();
        let r = copy_set(&set, &dst, &|_, _| {}).unwrap();
        assert_eq!((r.copied, r.failed.len()), (3, 0));
        for (f, b) in set.files.iter().zip(&before) {
            assert_eq!(&fs::read(library_path(&dst, &set, f)).unwrap(), b);
            assert_eq!(&fs::read(&f.path).unwrap(), b);
        }
        assert_eq!(scan(&[dst]).remove(0).files.len(), 3);
    }

    #[test]
    fn size_is_found_behind_megabytes_of_preview_data() {
        let t = tempfile::tempdir().unwrap();
        for i in 1..=3 {
            let p = photo(t.path(), &format!("IMG_20260402_223132_00_{i:03}.jpg"), i * 5);
            let j = fs::read(&p).unwrap();
            let mut big = j[..2].to_vec();
            for _ in 0..75 {
                big.extend([0xFF, 0xE2, 0xFF, 0xFF]);
                big.extend(vec![16u8; 65533]);
            }
            big.extend(&j[2..]);
            fs::write(&p, big).unwrap();
        }
        assert_eq!(scan(&[t.path().to_path_buf()])[0].files[0].width, 64);
    }

    #[test]
    fn missing_source_is_reported_not_fatal() {
        let t = tempfile::tempdir().unwrap();
        for i in 1..=3 {
            photo(t.path(), &format!("IMG_20260402_223132_00_{i:03}.jpg"), i * 5);
        }
        let set = scan(&[t.path().to_path_buf()]).remove(0);
        fs::remove_file(&set.files[1].path).unwrap();
        let r = copy_set(&set, &t.path().join("lib"), &|_, _| {}).unwrap();
        assert_eq!((r.copied, r.failed.len()), (2, 1));
    }
}
