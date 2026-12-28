//! Finds timelapse sets in folders and copies them off a card.
//! The only module that opens files on the camera card, and it only reads them.

use crate::rot::Span;
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Fewer photos than this is not a timelapse.
pub const MIN_FRAMES: usize = 3;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FileInfo {
    pub path: PathBuf,
    pub size: u64,
    /// Capture time in milliseconds, by the clock where it was taken.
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
    /// How the camera was held, as EXIF counts, for all photos where some say something else. 0: as each says.
    #[serde(default)]
    pub turned: u32,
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
    /// How photo `i` is to be turned when it is read. Made pictures are upright.
    pub fn held(&self, i: usize) -> u32 {
        if crate::ai::is_made(i) { 0 } else { self.turned }
    }
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

struct Found {
    /// Its time is the camera's clock, or UTC where `ahead` is known or the photo has no date of its own.
    info: FileInfo,
    camera: String,
    /// Degrees seen along the longer side, when the photo says so.
    fov: f32,
    /// `20260402_223132` and the counter, for names like `IMG_20260402_223132_00_478.jpg`.
    stamp: Option<(String, u32)>,
    /// It says when it was taken. Otherwise its time is when the file was written.
    dated: bool,
    /// Milliseconds the camera's clock was ahead of UTC, when it says so.
    ahead: Option<i64>,
    /// How the camera was held, 1 to 8 as EXIF counts.
    held: u32,
    /// `held` is not what the photo says, but what those around it say.
    set_right: bool,
}

pub fn scan(roots: &[PathBuf]) -> Vec<SetInfo> {
    look(roots).0
}

/// The timelapses in these folders, and how many other pictures lie there, by the ending of their names: raw
/// files, for example, or photos that came at no steady pace.
pub fn look(roots: &[PathBuf]) -> (Vec<SetInfo>, BTreeMap<String, usize>) {
    find(roots, &on_the_wall)
}

/// `wall` turns UTC into the time the clock on the wall shows here.
fn find(roots: &[PathBuf], wall: &dyn Fn(i64) -> i64) -> (Vec<SetInfo>, BTreeMap<String, usize>) {
    let mut paths = Vec::new();
    for r in roots {
        walk_for(r, 0, &mut paths, &|n| ending(n).is_some());
    }
    paths.sort();
    paths.dedup();
    let mut others: BTreeMap<String, usize> = BTreeMap::new();
    for e in paths.iter().filter_map(|p| ending(&p.to_string_lossy())) {
        *others.entry(e).or_default() += 1;
    }
    paths.retain(|p| ending(&p.to_string_lossy()).is_some_and(|e| e == JPG));
    let found: Vec<Found> = paths.par_iter().filter_map(|p| inspect(p).ok()).collect();

    let mut stamped: BTreeMap<(String, String, u32, u32), Vec<Found>> = BTreeMap::new();
    let mut loose: BTreeMap<(PathBuf, String, u32, u32), Vec<Found>> = BTreeMap::new();
    for f in found {
        // Lying and upright ones together for now.
        let (w, h) = (f.info.width.max(f.info.height), f.info.width.min(f.info.height));
        match &f.stamp {
            Some((s, _)) => stamped.entry((s.clone(), f.camera.clone(), w, h)).or_default().push(f),
            None => loose.entry((folder(&f).to_path_buf(), f.camera.clone(), w, h)).or_default().push(f),
        }
    }

    let mut sets = Vec::new();
    for ((stamp, camera, ..), v) in stamped {
        for v in copies_apart(v).into_iter().flat_map(|v| in_order(v, wall)) {
            let (named, rest) = by_name(v);
            for v in named.into_iter().chain([rest]) {
                push_set(&mut sets, stamp.clone(), camera.clone(), v, wall);
            }
        }
    }
    for ((_, camera, ..), v) in loose {
        for v in in_order(v, wall).into_iter().flat_map(timelapses) {
            let stamp = v[0].info.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            push_set(&mut sets, stamp, camera.clone(), v, wall);
        }
    }
    if let Some(n) = others.get_mut(JPG) {
        *n -= sets.iter().map(|s| s.files.len()).sum::<usize>();
    }
    others.retain(|_, n| *n > 0);
    // The same photos in another place are the same timelapse.
    let mut seen = HashSet::new();
    sets.retain(|s| seen.insert(s.id.clone()));
    sets.sort_by_key(|s| s.files[0].time_ms);
    (sets, others)
}

fn push_set(sets: &mut Vec<SetInfo>, stamp: String, camera: String, v: Vec<Found>, wall: &dyn Fn(i64) -> i64) {
    if v.len() < MIN_FRAMES {
        return;
    }
    let (fov, first) = (v[0].fov, v[0].info.time_ms);
    // The clock of the first photo counts for all, so one that is changed at night runs on evenly.
    let ahead = if v[0].dated { v[0].ahead.unwrap_or(0) } else { wall(first) - first };
    let turned = v.iter().find(|f| f.set_right).map_or(0, |f| f.held);
    let files: Vec<FileInfo> = v.into_iter().map(|f| FileInfo { time_ms: f.info.time_ms + ahead, ..f.info }).collect();
    let (w, h) = (files[0].width, files[0].height);
    let mut hash = crc32fast::Hasher::new();
    for f in &files {
        hash.update(f.path.file_name().unwrap_or_default().to_string_lossy().as_bytes());
        hash.update(&f.size.to_le_bytes());
    }
    sets.push(SetInfo {
        id: format!("{}-{:08x}", stamp, hash.finalize()),
        interval_s: pace(&files.iter().map(|f| f.time_ms).collect::<Vec<_>>()) as f64 / 1000.0,
        is_360: w == 2 * h && !LENS.contains(&fov),
        fov,
        turned,
        camera,
        stamp,
        files,
    });
}

/// The middle gap between times in order.
fn pace(t: &[i64]) -> i64 {
    let mut d: Vec<i64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    d.sort_unstable();
    d.get(d.len() / 2).copied().unwrap_or(0)
}

fn folder(f: &Found) -> &Path {
    f.info.path.parent().unwrap_or(Path::new(""))
}

/// One timelapse can lie in several folders: the counter begins again in the next one, or some photos were put
/// aside. A folder whose photos are there already holds a copy, and that is a timelapse of its own.
fn copies_apart(v: Vec<Found>) -> Vec<Vec<Found>> {
    // Names come again when the counter does, but not with the same time or size.
    let marks = |f: &Found| {
        let name = f.info.path.file_name().unwrap_or_default().to_os_string();
        [(name.clone(), 't', f.info.time_ms as u64), (name, 's', f.info.size)]
    };
    let mut dirs: BTreeMap<PathBuf, Vec<Found>> = BTreeMap::new();
    v.into_iter().for_each(|f| dirs.entry(folder(&f).to_path_buf()).or_default().push(f));
    let mut dirs: Vec<(PathBuf, Vec<Found>)> = dirs.into_iter().collect();
    dirs.sort_by_key(|d| Reverse(d.1.len()));
    let mut out: Vec<(PathBuf, HashSet<_>, Vec<Found>)> = Vec::new();
    for (dir, v) in dirs {
        let near = |other: &Path| other.components().zip(dir.components()).take_while(|(a, b)| a == b).count();
        let fits = out.iter_mut().filter(|o| v.iter().filter(|f| marks(f).iter().any(|m| o.1.contains(m))).count() * 2 < v.len());
        match fits.min_by_key(|o| Reverse(near(&o.0))) {
            Some(o) => {
                for f in v {
                    let m = marks(&f);
                    if !o.1.contains(&m[0]) {
                        o.1.extend(m);
                        o.2.push(f);
                    }
                }
            }
            None => out.push((dir, v.iter().flat_map(marks).collect(), v)),
        }
    }
    out.into_iter().map(|o| o.2).collect()
}

/// Photos of one camera and size in the order they were taken, the lying and the upright ones apart.
fn in_order(mut v: Vec<Found>, wall: &dyn Fn(i64) -> i64) -> Vec<Vec<Found>> {
    one_clock(&mut v, wall);
    v.sort_by_key(when);
    one_way_up(&mut v);
    let mut sizes: BTreeMap<(u32, u32), Vec<Found>> = BTreeMap::new();
    v.into_iter().for_each(|f| sizes.entry((f.info.width, f.info.height)).or_default().push(f));
    sizes.into_values().collect()
}

fn when(f: &Found) -> (i64, Option<u32>, PathBuf) {
    (f.info.time_ms, f.stamp.as_ref().map(|s| s.1), f.info.path.clone())
}

/// Counts the times in UTC where the camera says how far its clock is ahead, as phones do, so the hour that comes
/// twice in autumn is in order. A photo that does not say it has the same as the one before.
fn one_clock(v: &mut [Found], wall: &dyn Fn(i64) -> i64) {
    if !v.iter().any(|f| f.dated) {
        return;
    }
    for f in v.iter_mut().filter(|f| !f.dated) {
        (f.info.time_ms, f.dated) = (wall(f.info.time_ms), true);
    }
    v.sort_by_key(|f| f.info.time_ms);
    let mut last = v.iter().find_map(|f| f.ahead);
    for f in v {
        f.ahead = f.ahead.or(last);
        last = f.ahead;
        f.info.time_ms -= last.unwrap_or(0);
    }
}

/// A camera that points steeply up changes its mind about which side is up. Where that goes back and forth while
/// the photos go on at their pace, all of them are held as most of them are.
fn one_way_up(v: &mut [Found]) {
    let stored = |f: &Found| if f.held >= 5 { (f.info.height, f.info.width) } else { (f.info.width, f.info.height) };
    // Where they are not stored alike, some were put upright on a computer.
    if v.windows(2).all(|w| w[0].held == w[1].held) || v.iter().any(|f| stored(f) != stored(&v[0])) {
        return;
    }
    let gaps: Vec<i64> = v.windows(2).map(|w| w[1].info.time_ms - w[0].info.time_ms).collect();
    let mut from = 0;
    for to in 1..=v.len() {
        let goes_on = to < v.len() && {
            let g = to - 1;
            let mut near: Vec<i64> = (g.saturating_sub(4)..(g + 5).min(gaps.len())).filter(|i| *i != g).map(|i| gaps[i]).collect();
            near.sort_unstable();
            let pace = near.get(near.len() / 2).copied().unwrap_or(0).max(1000);
            gaps[g] <= pace * 4 && (v[to].held == v[g].held || (gaps[g] - pace).abs() <= pace / 4 + 1000)
        };
        if goes_on {
            continue;
        }
        let part = &mut v[from..to];
        from = to;
        // Changed once, somebody may have turned it.
        if part.windows(2).filter(|w| w[0].held != w[1].held).count() < 2 {
            continue;
        }
        let most = (1..=8).min_by_key(|h| Reverse(part.iter().filter(|f| f.held == *h).count())).unwrap_or(1);
        for f in part {
            if (f.held >= 5) != (most >= 5) {
                (f.info.width, f.info.height) = (f.info.height, f.info.width);
            }
            (f.held, f.set_right) = (most, true);
        }
    }
}

/// The timelapses among the photos of one folder.
fn timelapses(v: Vec<Found>) -> Vec<Vec<Found>> {
    let (mut out, rest) = by_name(v);
    let t: Vec<i64> = rest.iter().map(|f| f.info.time_ms).collect();
    let (mut rest, mut left) = (rest.into_iter(), Vec::new());
    for r in stretches(&t) {
        let run: Vec<Found> = rest.by_ref().take(r.len()).collect();
        if run.len() < MIN_FRAMES {
            left.extend(run);
        } else {
            out.extend(slow(std::mem::take(&mut left)));
            out.push(run);
        }
    }
    out.extend(slow(left));
    out
}

/// Part of a name. 2 comes before 10.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Piece {
    Number(u128),
    Text(String),
}

fn pieces(p: &Path) -> Vec<Piece> {
    let c: Vec<char> = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase().chars().collect();
    let parts = c.chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit()).map(|c| c.iter().collect::<String>());
    parts.map(|s| s.parse().map_or(Piece::Text(s), Piece::Number)).collect()
}

/// Photos without a date come in the order their files were written. Where that jumps back and forth through
/// names that count, a program wrote them, several at once, and the names are right. Gives those, and the rest.
fn by_name(v: Vec<Found>) -> (Vec<Vec<Found>>, Vec<Found>) {
    if v.iter().any(|f| f.dated) {
        return (vec![], v);
    }
    let mut alike: BTreeMap<Vec<Option<String>>, Vec<(Vec<Piece>, Found)>> = BTreeMap::new();
    for f in v {
        let name = pieces(&f.info.path);
        let texts = name.iter().map(|p| if let Piece::Text(t) = p { Some(t.clone()) } else { None }).collect();
        alike.entry(texts).or_default().push((name, f));
    }
    let (mut out, mut rest) = (vec![], vec![]);
    for (_, v) in alike {
        let (names, v): (Vec<Vec<Piece>>, Vec<Found>) = v.into_iter().unzip();
        let t: Vec<i64> = v.iter().map(|f| f.info.time_ms).collect();
        let mut v: Vec<Option<Found>> = v.into_iter().map(Some).collect();
        for part in numbered(&names, &t).unwrap_or_default() {
            let mut at: Vec<i64> = part.iter().map(|i| t[*i]).collect();
            at.sort_unstable();
            let all = at[at.len() - 1] - at[0];
            let step = match pace(&at) {
                0 if all == 0 => 1000,
                0 => (all / at.len() as i64).max(1),
                p => p,
            };
            // When each file was written says nothing, so they are spread evenly.
            let one = |(k, i): (usize, usize)| v[i].take().map(|f| Found { info: FileInfo { time_ms: at[0] + k as i64 * step, ..f.info }, ..f });
            out.push(part.into_iter().enumerate().filter_map(one).collect());
        }
        rest.extend(v.into_iter().flatten());
    }
    rest.sort_by_key(when);
    (out, rest)
}

/// Names in the order of their times `t`. When they say a better order themselves, that one, cut where another
/// timelapse begins.
fn numbered(names: &[Vec<Piece>], t: &[i64]) -> Option<Vec<Vec<usize>>> {
    let n = names.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| names[*a].cmp(&names[*b]));
    if n < MIN_FRAMES || order.windows(2).any(|w| names[w[0]] == names[w[1]]) {
        return None;
    }
    let mut rank = vec![0; n];
    order.iter().enumerate().for_each(|(r, i)| rank[*i] = r);
    // The times are right where the names go up with them. A counter may begin again once.
    let right = |r: Range<usize>| {
        let up: Vec<&[usize]> = rank[r].chunk_by(|a, b| a < b).collect();
        up.len() == 1 || up.len() == 2 && up[1].last() < up[0].first()
    };
    if stretches(t).into_iter().all(right) {
        return None;
    }
    // How far apart neighbours are, where a single number counts.
    let vary: Vec<usize> = (0..names[0].len()).filter(|k| names.iter().any(|x| x[*k] != names[0][*k])).collect();
    let number = |i: usize| match vary[..] {
        [k] => if let Piece::Number(v) = names[i][k] { v } else { 0 },
        _ => 0,
    };
    let steps: Vec<u128> = order.windows(2).map(|w| number(w[1]) - number(w[0])).collect();
    let mut sorted = steps.clone();
    sorted.sort_unstable();
    let usual = sorted[sorted.len() / 2];
    let counts = usual > 0 && steps.iter().filter(|s| **s == usual).count() * 2 > steps.len();
    // Or the times were only shuffled a little, whatever the names look like.
    let far = (n / 4).max(1);
    let agree = (far..n).filter(|i| rank[*i] > rank[i - far]).count() * 10 >= (n - far) * 9;
    if !counts && !agree {
        return None;
    }
    let pause = pace(t).max(1000) * 4;
    let mut out = vec![vec![order[0]]];
    for k in 1..n {
        // A pause alone says nothing: the computer may have slept.
        let jump = counts && steps[k - 1] > usual * 4;
        if jump && order[k..].iter().map(|i| t[*i]).min() > order[..k].iter().map(|i| t[*i] + pause).max() {
            out.push(vec![]);
        }
        out.last_mut()?.push(order[k]);
    }
    Some(out)
}

/// Times in order, cut where a pause is far longer than the rhythm so far.
fn stretches(t: &[i64]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    // The gaps in the newest one, shortest first.
    let mut gaps: Vec<i64> = Vec::new();
    for i in 0..t.len() {
        let typical = gaps.get(gaps.len() / 2).copied().unwrap_or(120_000).max(1000);
        match out.last_mut() {
            Some(r) if t[i] - t[i - 1] <= typical * 4 => {
                let gap = t[i] - t[i - 1];
                gaps.insert(gaps.partition_point(|g| *g < gap), gap);
                r.end = i + 1;
            }
            _ => {
                gaps.clear();
                out.push(i..i + 1);
            }
        }
    }
    out
}

/// Photos many minutes apart are a timelapse too when there are enough of them at an even pace. A pause, such as
/// every night, does not end it. Pictures of a trip come at no pace.
fn slow(v: Vec<Found>) -> Vec<Vec<Found>> {
    const ENOUGH: usize = 10;
    const PAUSE: i64 = 3 * 86_400_000;
    let t: Vec<i64> = v.iter().map(|f| f.info.time_ms).collect();
    let gap = |i: usize| t[i + 1] - t[i];
    let even = |a: i64, b: i64| (a - b).abs() * 5 <= a.max(b);
    // The first and the last photo of each stretch without a break, and its pace.
    let mut runs: Vec<(usize, usize, i64)> = Vec::new();
    let mut i = 0;
    while i + 2 < t.len() {
        let mut end = i + 1;
        while end + 1 < t.len() && even(gap(end), gap(i)) {
            end += 1;
        }
        if end - i < 2 {
            i += 1;
            continue;
        }
        match runs.last_mut() {
            // Two odd ones may lie in between.
            Some(r) if i - r.1 <= 3 && even(gap(i), r.2) && t[i] - t[r.1] <= PAUSE.max(r.2 * 4) => r.1 = end,
            _ => runs.push((i, end, gap(i))),
        }
        i = end;
    }
    // Three gaps in four have to be even, or pictures of a long trip would do now and then.
    runs.retain(|r| r.1 - r.0 + 1 >= ENOUGH && (r.0..r.1).filter(|k| even(gap(*k), r.2)).count() * 4 >= (r.1 - r.0) * 3);
    let mut v: Vec<Option<Found>> = v.into_iter().map(Some).collect();
    runs.into_iter().map(|r| v[r.0..=r.1].iter_mut().filter_map(Option::take).collect()).collect()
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

const JPG: &str = "JPG";

/// Pictures this app can't open, which it can tell of instead.
const OTHERS: [&str; 34] = [
    "3FR", "ARW", "AVIF", "CR2", "CR3", "CRW", "DCR", "DNG", "ERF", "FFF", "GPR", "HEIC", "HEIF", "HIF", "IIQ", "INSP", "JXL", "KDC", "MRW", "NEF", "NRW", "ORF", "PEF", "PNG", "RAF", "RAW", "RW2", "RWL", "SR2",
    "SRF", "SRW", "TIF", "WEBP", "X3F",
];

/// The ending of a picture's name, `JPG` for `a.jpeg` too. None for what is no picture.
fn ending(name: &str) -> Option<String> {
    let e = match name.rsplit_once('.')?.1.to_ascii_uppercase().as_str() {
        "JPEG" => JPG.into(),
        "TIFF" => "TIF".into(),
        e => e.to_string(),
    };
    (e == JPG || OTHERS.contains(&e.as_str())).then_some(e)
}

/// Degrees a lens of a plain photo sees. A 360 camera sees more.
const LENS: Range<f32> = 1.0..120.0;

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
    let (mut date, mut ahead, mut camera, mut noted, mut fov, mut held) = (None, None, String::new(), None, 0.0, 1);
    if let Ok(x) = exif::Reader::new().read_from_container(&mut Cursor::new(&head)) {
        (date, ahead) = exif_time(&x).unzip();
        camera = exif_text(&x, exif::Tag::Model).unwrap_or_default();
        let n = |t| x.get_field(t, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)).filter(|v| *v > 0);
        noted = n(exif::Tag::PixelXDimension).zip(n(exif::Tag::PixelYDimension));
        // As if on 36 mm wide film.
        fov = n(exif::Tag::FocalLengthIn35mmFilm).map_or(0.0, |f| (18.0 / f as f32).atan().to_degrees() * 2.0);
        held = n(exif::Tag::Orientation).filter(|o| *o <= 8).unwrap_or(1);
    }
    // Programs that cut photos often leave the old size in the notes, so the picture's own comes first. Where that
    // lies megabytes further on the notes have to do: over USB, hopping there costs far more than this one read.
    let size = jpeg_size(&mut Cursor::new(&head)).or(noted);
    let (width, height) = size.or_else(|| jpeg_size(&mut file)).context("not a JPEG")?;
    // The camera was held upright: the photo is turned when it is read.
    let (width, height) = if held >= 5 { (height, width) } else { (width, height) };
    // Pieced together on a phone, a picture of all around has the phone's lens in its notes.
    if width == 2 * height && LENS.contains(&fov) && head.windows(15).any(|w| w == b"equirectangular") {
        fov = 0.0;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    Ok(Found {
        info: FileInfo { path: path.to_path_buf(), size: meta.len(), time_ms: date.unwrap_or(mtime), width, height },
        camera,
        fov,
        stamp: parse_stamp(&stem),
        dated: date.is_some(),
        ahead: ahead.flatten(),
        held,
        set_right: false,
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
    let mut head = vec![];
    if File::open(path).and_then(|f| f.take(128 << 10).read_to_end(&mut head)).is_err() {
        // Out of reach for now. It is asked again.
        return [0.0; 3];
    }
    let read = || -> Option<[f32; 3]> {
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

/// When it was taken by the camera's clock, and how far that is ahead of UTC when it says so, in milliseconds.
fn exif_time(x: &exif::Exif) -> Option<(i64, Option<i64>)> {
    let s = exif_text(x, exif::Tag::DateTimeOriginal)?;
    let mut d = exif::DateTime::from_ascii(s.as_bytes()).ok()?;
    if d.year == 0 {
        return None;
    }
    let sub = exif_text(x, exif::Tag::SubSecTimeOriginal)
        .and_then(|s| format!("{:0<3}", s.chars().take(3).collect::<String>()).parse::<i64>().ok())
        .unwrap_or(0);
    let ahead = exif_text(x, exif::Tag::OffsetTimeOriginal).and_then(|s| d.parse_offset(s.as_bytes()).ok()).and(d.offset);
    let days = days_from_civil(d.year as i64, d.month as i64, d.day as i64);
    let ms = (days * 86400 + d.hour as i64 * 3600 + d.minute as i64 * 60 + d.second as i64) * 1000 + sub;
    Some((ms, ahead.map(|m| m as i64 * 60_000)))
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
            let s = crate::jpeg::Stamp { local_ms: start + k * 5000, model: "Osmo 360 II".into(), w: 64, h: 32 };
            fs::write(d.path().join(format!("IMG_20260924_220644_00_{:05}.jpg", k + 1)), crate::jpeg::encode_stamped(&px, 64, 32, 92, &s).unwrap()).unwrap();
        }
        let sets = scan(&[d.path().to_path_buf()]);
        assert_eq!(sets.len(), 1);
        let s = &sets[0];
        assert_eq!((s.camera.as_str(), s.files.len(), s.interval_s), ("Osmo 360 II", 3, 5.0));
        assert_eq!(s.files[0].time_ms, start);
        assert_eq!((s.files[0].width, s.files[0].height), (64, 32));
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

    /// What a made-up photo says about itself.
    #[derive(Clone, Copy, Default)]
    struct Says {
        model: &'static str,
        /// When it was taken, in seconds on 24 September 2026 by the camera's clock, and how far that is ahead of UTC.
        when: Option<i64>,
        ahead: &'static str,
        held: u16,
        /// Focal length as if on film.
        lens: u16,
        size: (u32, u32),
    }

    const DAY: i64 = 20_720 * 86_400;

    /// The notes cameras write into photos.
    fn notes(s: &Says) -> Vec<u8> {
        type Entry = (u16, u16, u32, Vec<u8>);
        let text = |tag: u16, t: String| -> Entry { (tag, 2, t.len() as u32 + 1, [t.as_bytes(), b"\0"].concat()) };
        let short = |tag: u16, v: u16| -> Entry { (tag, 3, 1, v.to_le_bytes().to_vec()) };
        let long = |tag: u16, v: u32| -> Entry { (tag, 4, 1, v.to_le_bytes().to_vec()) };
        let (mut first, mut second) = (vec![], vec![]);
        if !s.model.is_empty() { first.push(text(0x0110, s.model.into())) }
        if s.held > 0 { first.push(short(0x0112, s.held)) }
        if let Some(t) = s.when {
            let (y, m, d) = crate::overlay::civil((DAY + t).div_euclid(86_400));
            let t = (DAY + t).rem_euclid(86_400);
            second.push(text(0x9003, format!("{y:04}:{m:02}:{d:02} {:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)));
        }
        if !s.ahead.is_empty() { second.push(text(0x9011, s.ahead.into())) }
        if s.size.0 > 0 { second.extend([long(0xA002, s.size.0), long(0xA003, s.size.1)]) }
        if s.lens > 0 { second.push(short(0xA405, s.lens)) }
        let second_at = 8 + 2 + (first.len() as u32 + 1) * 12 + 4;
        first.push(long(0x8769, second_at));
        let mut long_at = second_at + 2 + second.len() as u32 * 12 + 4;
        let (mut out, mut longer) = (b"II*\0\x08\0\0\0".to_vec(), vec![]);
        for dir in [first, second] {
            out.extend((dir.len() as u16).to_le_bytes());
            for (tag, kind, n, mut v) in dir {
                out.extend([&tag.to_le_bytes()[..], &kind.to_le_bytes(), &n.to_le_bytes()].concat());
                if v.len() > 4 {
                    out.extend(long_at.to_le_bytes());
                    long_at += v.len() as u32;
                    longer.append(&mut v);
                } else {
                    v.resize(4, 0);
                    out.append(&mut v);
                }
            }
            out.extend([0; 4]);
        }
        [out, longer].concat()
    }

    /// The beginning of a photo as it lies on the card, `more` bytes longer than it has to be and written at second `at`.
    fn shot(p: &Path, (w, h): (u16, u16), s: &Says, more: usize, at: i64) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let n = notes(s);
        let mut b = [&[0xFF, 0xD8, 0xFF, 0xE1][..], &(n.len() as u16 + 8).to_be_bytes(), b"Exif\0\0", &n, &[0xFF, 0xC0, 0, 17, 8], &h.to_be_bytes(), &w.to_be_bytes(), &[3; 10]].concat();
        b.resize(b.len() + more, 0);
        b.extend([0xFF, 0xD9]);
        fs::write(p, b).unwrap();
        File::options().write(true).open(p).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs((DAY + at) as u64)).unwrap();
    }
    fn stems(s: &SetInfo) -> Vec<String> {
        s.files.iter().map(|f| f.path.file_stem().unwrap().to_string_lossy().into_owned()).collect()
    }
    fn counts(s: &[SetInfo]) -> Vec<usize> {
        let mut n: Vec<usize> = s.iter().map(|s| s.files.len()).collect();
        n.sort_unstable();
        n
    }

    /// Projects find their photos again by the id of the set. One that was right has to come out the same.
    #[test]
    fn sets_found_before_keep_their_id() {
        let t = tempfile::tempdir().unwrap();
        let mut n = 0;
        let mut put = |name: String, stored: (u16, u16), s: Says, at: i64| {
            n += 1;
            shot(&t.path().join(name), stored, &s, 40 + n * 17 % 90, at)
        };
        let flat = (64, 48);
        // Straight from the camera, the counter starting again in the next folder.
        for (i, name) in ["Camera02/IMG_20260924_200000_00_998", "Camera02/IMG_20260924_200000_00_999", "Camera03/IMG_20260924_200000_00_001", "Camera03/IMG_20260924_200000_00_002"].iter().enumerate() {
            put(format!("x5/{name}.jpg"), (64, 32), Says { model: "Insta360 X5", when: Some(i as i64 * 10), lens: 6, ..Default::default() }, 0);
        }
        // One photo of the night was put aside.
        for i in 1..=6 {
            put(format!("aside/{}IMG_20260924_210000_00_{i:03}.jpg", if i == 3 { "bad/" } else { "" }), (64, 32), Says { model: "Insta360 X5", when: Some(i * 5), ..Default::default() }, 0);
        }
        // Two nights in one folder, and single pictures around them.
        for (i, at) in [0, 9_000, 18_000, 18_005, 18_010, 18_015, 18_020, 19_000, 19_005, 19_010, 19_016, 40_000].iter().enumerate() {
            put(format!("two/DSC{i:04}.jpg"), flat, Says { model: "ILCE-7M3", when: Some(*at), ..Default::default() }, 0);
        }
        // The camera was turned on its side for the second one, soon after the first.
        for i in 0..10 {
            put(format!("turned/DSC{i:04}.jpg"), flat, Says { model: "ILCE-7M3", when: Some(i * 30 + if i > 4 { 50 } else { 0 }), held: if i > 4 { 8 } else { 1 }, ..Default::default() }, 0);
        }
        // Some were put upright on the computer.
        for i in 0..6 {
            put(format!("upright/DSC{i:04}.jpg"), if i % 2 == 0 { (48, 64) } else { flat }, Says { model: "ILCE-7M3", when: Some(i * 7), held: if i % 2 == 0 { 1 } else { 6 }, ..Default::default() }, 0);
        }
        // Close to eight minutes apart: the first two were never part of it.
        for (i, at) in [0, 481, 962, 1441, 1922, 2404, 2884].iter().enumerate() {
            put(format!("eight/DSC{i:04}.jpg"), flat, Says { model: "ILCE-7M3", when: Some(*at), ..Default::default() }, 0);
        }
        for i in 0..5 {
            put(format!("phone/20260924_{i:06}.jpg"), flat, Says { model: "Pixel 9", when: Some(i * 4), ahead: "+02:00", held: 6, lens: 24, ..Default::default() }, 0);
        }
        // Without a date: two days of a webcam, a counter that starts again, names that say nothing, and all of one time.
        for i in 0..12 {
            put(format!("webcam/img_{i:06}.jpg"), flat, Says::default(), i * 60 + if i > 5 { 50_000 } else { 0 });
        }
        for (i, k) in [9998, 9999, 1, 2, 3].iter().enumerate() {
            put(format!("again/DSC_{k:04}.jpg"), flat, Says::default(), i as i64 * 5);
        }
        for (i, name) in ["b7", "a93", "a4", "c1", "b2", "d"].iter().enumerate() {
            put(format!("names/{name}.jpg"), flat, Says::default(), i as i64 * 5);
        }
        for (i, name) in ["48213", "7", "930022", "1200", "56"].iter().enumerate() {
            put(format!("numbers/{name}.jpg"), flat, Says::default(), i as i64 * 5);
        }
        for i in 1..=5 {
            put(format!("unpacked/f_{i:02}.jpg"), flat, Says::default(), 0);
        }
        let mut ids: Vec<String> = scan(&[t.path().to_path_buf()]).into_iter().map(|s| s.id).collect();
        ids.sort();
        const BEFORE: [&str; 15] = [
            "20260924_000000-e62efa73", "20260924_200000-2ee81298", "20260924_210000-2d9447b8", "48213-6a13d436", "DSC0000-4e671e18",
            "DSC0000-b62051d7", "DSC0002-b6639dcd", "DSC0002-bfca0a76", "DSC0005-ccb4a91e", "DSC0007-28da713f",
            "DSC_9998-a469db3d", "b7-53071ea7", "f_01-6a1d03f5", "img_000000-67d144f4", "img_000006-6ff4d24a",
        ];
        assert_eq!(ids, BEFORE);
    }

    #[test]
    fn photos_a_quarter_of_an_hour_apart_are_a_timelapse() {
        let t = tempfile::tempdir().unwrap();
        let cam = |when: i64| Says { model: "ILCE-7M3", when: Some(when), ..Default::default() };
        for i in 0..12 {
            shot(&t.path().join(format!("plant/DSC{i:04}.jpg")), (64, 48), &cam(i * 900 + if i % 4 == 1 { 2 } else { 0 }), 0, 0);
        }
        // A building site: a photo an hour, not at night, and one is missing.
        for i in (0..96).filter(|i| (8..17).contains(&(i % 24)) && *i != 36) {
            shot(&t.path().join(format!("site/DSC{i:04}.jpg")), (64, 48), &cam(i * 3600), 0, 0);
        }
        // Pictures of a trip come at no pace.
        for (i, at) in [0, 700, 2000, 9000, 9600, 20_000, 21_000, 30_000, 36_000, 52_000, 60_000, 61_000, 90_000, 95_000].iter().enumerate() {
            shot(&t.path().join(format!("trip/DSC{i:04}.jpg")), (64, 48), &cam(*at), 0, 0);
        }
        let s = scan(&[t.path().to_path_buf()]);
        assert_eq!(counts(&s), [12, 35]);
        assert_eq!(s.iter().map(|s| s.interval_s.round()).collect::<Vec<_>>(), [900.0, 3600.0]);
    }

    #[test]
    fn a_copy_in_another_folder_is_not_mixed_in() {
        let t = tempfile::tempdir().unwrap();
        let cam = |i: i64| Says { model: "Insta360 X5", when: Some(i * 10), ..Default::default() };
        // Copied from the card twice, and the best ones once more.
        for (i, name) in ["Camera02/IMG_20260924_200000_00_998", "Camera02/IMG_20260924_200000_00_999", "Camera03/IMG_20260924_200000_00_001", "Camera03/IMG_20260924_200000_00_002"].iter().enumerate() {
            for place in ["first", "second"] {
                shot(&t.path().join(place).join(format!("{name}.jpg")), (64, 32), &cam(i as i64), i, 0);
            }
        }
        // Developed under the same names, so they are not as long.
        for i in 0..5 {
            shot(&t.path().join(format!("night/IMG_20260924_230000_00_{i:03}.jpg")), (64, 32), &cam(i), i as usize, 0);
            if i > 1 {
                shot(&t.path().join(format!("night/best/IMG_20260924_230000_00_{i:03}.jpg")), (64, 32), &cam(i), 90, 0);
            }
        }
        let s = scan(&[t.path().to_path_buf()]);
        assert_eq!(counts(&s), [3, 4, 5]);
        let two = s.iter().find(|s| s.files.len() == 4).unwrap();
        assert_eq!(names(two), ["998", "999", "001", "002"]);
        assert!(two.files.iter().all(|f| f.path.starts_with(t.path().join("first"))), "from one place");
    }

    #[test]
    fn names_put_photos_without_a_date_in_order() {
        let t = tempfile::tempdir().unwrap();
        // Written by a program, several at once, with a pause of a minute.
        for (i, at) in [2, 0, 3, 1, 5, 4, 67, 66, 70, 68, 71, 69].iter().enumerate() {
            shot(&t.path().join(format!("frame_{}.jpg", i + 1)), (64, 48), &Says::default(), 0, *at);
        }
        // Another night, written later.
        for (i, at) in [4001, 4000, 4002, 4004, 4003].iter().enumerate() {
            shot(&t.path().join(format!("frame_{}.jpg", i + 501)), (64, 48), &Says::default(), 0, *at);
        }
        shot(&t.path().join("cover.jpg"), (64, 48), &Says::default(), 0, 3);
        let s = scan(&[t.path().to_path_buf()]);
        assert_eq!(s.iter().map(stems).collect::<Vec<_>>(), [(1..=12).map(|i| format!("frame_{i}")).collect::<Vec<_>>(), (501..=505).map(|i| format!("frame_{i}")).collect()]);
        // Their times are only those of the files, so they are spread evenly.
        assert!(s[0].files.windows(2).all(|w| w[1].time_ms - w[0].time_ms == 1000) && s[0].interval_s == 1.0, "{:?}", s[0].files);
    }

    #[test]
    fn the_picture_itself_says_how_large_it_is() {
        let t = tempfile::tempdir().unwrap();
        let s = Says { model: "ILCE-7M3", size: (6000, 4000), ..Default::default() };
        for i in 0..3 {
            shot(&t.path().join(format!("cropped/DSC{i:04}.jpg")), (6000, 3376), &Says { when: Some(i * 5), ..s }, 0, 0);
            // Where that lies megabytes further on, the note is believed, so nothing more is read from the card.
            let far = t.path().join(format!("far/DSC{i:04}.jpg"));
            shot(&far, (64, 32), &Says { when: Some(100 + i * 5), ..s }, 0, 0);
            let b = fs::read(&far).unwrap();
            let at = b.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
            fs::write(&far, [&b[..at], &[0xFF, 0xE2, 0xFF, 0xFF], &vec![16u8; 65_533], &b[at..]].concat()).unwrap();
        }
        let s = scan(&[t.path().to_path_buf()]);
        assert_eq!(s.iter().map(|s| (s.files[0].width, s.files[0].height)).collect::<Vec<_>>(), [(6000, 3376), (6000, 4000)]);
    }

    #[test]
    fn photos_without_a_date_show_the_time_here() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..4 {
            shot(&t.path().join(format!("img_{i}.jpg")), (64, 48), &Says::default(), 0, i * 5);
            shot(&t.path().join(format!("DSC{i:04}.jpg")), (64, 48), &Says { model: "ILCE-7M3", when: Some(50 + i * 5), ..Default::default() }, 0, 9000);
        }
        let s = find(&[t.path().to_path_buf()], &|utc| utc + 7_200_000).0;
        let at = |s: &SetInfo| s.files.iter().map(|f| f.time_ms / 1000 - DAY).collect::<Vec<_>>();
        assert_eq!(s.iter().map(at).collect::<Vec<_>>(), [[50, 55, 60, 65], [7200, 7205, 7210, 7215]]);
        // The clocks change in between: the pace goes on.
        let s = find(&[t.path().to_path_buf()], &|utc| utc + if utc / 1000 - DAY < 7 { 7_200_000 } else { 3_600_000 }).0;
        assert_eq!(at(&s[1]), [7200, 7205, 7210, 7215]);
    }

    #[test]
    fn photos_the_camera_took_for_turned_stay_with_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let cam = |i: i64, held: u16| Says { model: "ILCE-7M3", when: Some(i * 5), held, ..Default::default() };
        // Pointing steeply up, it changed its mind twice.
        for i in 0..12 {
            shot(&t.path().join(format!("sky/DSC{i:04}.jpg")), (64, 48), &cam(i, if i == 4 || i == 5 || i == 9 { 6 } else { 1 }), 0, 0);
        }
        let s = scan(&[t.path().join("sky")]);
        assert_eq!(counts(&s), [12]);
        assert_eq!(s[0].turned, 1);
        assert!(s[0].files.iter().all(|f| (f.width, f.height) == (64, 48)));
        // Upright and flat pictures taken by hand in between are not the same.
        for (i, at) in [0, 9, 13, 40, 48, 81, 90, 97].iter().enumerate() {
            shot(&t.path().join(format!("hand/DSC{i:04}.jpg")), (64, 48), &Says { when: Some(*at), ..cam(0, if i % 3 == 1 { 6 } else { 1 }) }, 0, 0);
        }
        assert!(scan(&[t.path().join("hand")]).iter().all(|s| s.turned == 0));
    }

    #[test]
    fn flat_photos_twice_as_wide_as_high_are_not_taken_for_360() {
        let t = tempfile::tempdir().unwrap();
        for (k, (name, lens)) in [("phone", 24), ("round", 6), ("silent", 0)].into_iter().enumerate() {
            for i in 0..3 {
                shot(&t.path().join(format!("{name}/DSC{i:04}.jpg")), (64, 32), &Says { model: name, when: Some(i * 5), lens, ..Default::default() }, k, 0);
            }
        }
        // Pieced together on a phone, all around, with the phone's own lens.
        for i in 0..3 {
            let p = t.path().join(format!("sphere/DSC{i:04}.jpg"));
            shot(&p, (64, 32), &Says { model: "sphere", when: Some(i * 5), lens: 24, ..Default::default() }, 0, 0);
            let b = fs::read(&p).unwrap();
            fs::write(&p, [&b[..2], &[0xFF, 0xE4, 0, 48], b"<GPano:ProjectionType>equirectangular</GPano:>", &b[2..]].concat()).unwrap();
        }
        let mut s: Vec<_> = scan(&[t.path().to_path_buf()]).into_iter().map(|s| (s.camera, s.is_360)).collect();
        s.sort();
        assert_eq!(s, [("phone".into(), false), ("round".into(), true), ("silent".into(), true), ("sphere".into(), true)]);
    }

    #[test]
    fn the_night_the_clocks_go_back_stays_in_order() {
        let t = tempfile::tempdir().unwrap();
        // A photo every seven minutes from 2:41 on. At three it is two again.
        for i in 0..8i64 {
            let late = i > 2;
            let s = Says { model: "Pixel 9", when: Some(9660 + i * 420 - if late { 3600 } else { 0 }), ahead: if late { "+01:00" } else { "+02:00" }, ..Default::default() };
            shot(&t.path().join(format!("PXL_{i}.jpg")), (64, 48), &s, 0, 0);
        }
        let s = scan(&[t.path().to_path_buf()]);
        assert_eq!(counts(&s), [8]);
        assert_eq!(stems(&s[0]), (0..8).map(|i| format!("PXL_{i}")).collect::<Vec<_>>());
        assert!(s[0].files.windows(2).all(|w| w[1].time_ms - w[0].time_ms == 420_000), "the clock runs on evenly");
        assert_eq!(s[0].files[0].time_ms, (DAY + 9660) * 1000);
    }

    #[test]
    fn pictures_that_make_no_timelapse_are_counted() {
        let t = tempfile::tempdir().unwrap();
        for n in ["a.ARW", "b.arw", "c.ARW", "d.ARW", "sub/e.ARW", "f.heic", "g.txt", "h.mp4", ".hidden.arw"] {
            let p = t.path().join(n);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"x").unwrap();
        }
        photo(t.path(), "one.jpg", 0);
        photo(t.path(), "two.JPEG", 5000);
        for i in 0..3 {
            photo(&t.path().join("set"), &format!("DSC{i:04}.jpg"), i * 5);
            photo(&t.path().join("the same set"), &format!("DSC{i:04}.jpg"), i * 5);
        }
        let (sets, others) = look(&[t.path().to_path_buf()]);
        assert_eq!(counts(&sets), [3], "a copy is not listed twice");
        assert_eq!(others.into_iter().collect::<Vec<_>>(), [("ARW".into(), 5), ("HEIC".into(), 1), ("JPG".into(), 2)]);
    }

    #[test]
    fn what_a_photo_says_about_itself_is_asked_again_when_it_was_not_there() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("away.jpg");
        assert_eq!(settings(&p), [0.0; 3]);
        // One directory with the exposure time, ISO and aperture.
        let mut tiff = b"II*\0\x08\0\0\0\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0\x03\0".to_vec();
        tiff.extend(b"\x9a\x82\x05\0\x01\0\0\0\x44\0\0\0\x9d\x82\x05\0\x01\0\0\0\x4c\0\0\0\x27\x88\x03\0\x01\0\0\0\x20\x03\0\0\0\0\0\0");
        tiff.extend([1u32, 4, 28, 10].iter().flat_map(|v| v.to_le_bytes()));
        let mut out = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut out, 90);
        e.add_app_segment(1, &[b"Exif\0\0".as_slice(), &tiff].concat()).unwrap();
        e.encode(&vec![90u8; 64 * 48 * 3], 64, 48, jpeg_encoder::ColorType::Rgb).unwrap();
        fs::write(&p, out).unwrap();
        assert_eq!(settings(&p), [0.25, 800.0, 2.8]);
    }
}
