//! Osmo 360 `.OSV` clips: two fisheye lens videos, the camera's own small stitched preview and
//! data streams, in one MP4. Only ever read; the clip stays as it is.

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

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
    Ok(Clip {
        path: path.to_path_buf(),
        frames,
        lens: (lenses[0].w, lenses[0].h),
        has_preview: cover_at.is_some(),
        cover_at,
        start_utc,
        start_local: local_stamp(&path.file_stem().unwrap_or_default().to_string_lossy()),
        interval_s: interval(start_utc, end, frames),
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

    /// Run with OTL_OSV naming a real clip.
    #[test]
    #[ignore]
    fn real_clip_headers() {
        let p = std::env::var("OTL_OSV").expect("OTL_OSV");
        println!("{:?}", read(Path::new(&p)).unwrap());
    }
}
