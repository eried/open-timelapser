//! Marks an MP4 as a full 360 video, so players and editors let you look around.
//! Writes both the newer boxes (st3d, sv3d) and the older XML note, because tools differ.

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const XML: &str = r#"<?xml version="1.0"?><rdf:SphericalVideo xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:GSpherical="http://ns.google.com/videos/1.0/spherical/"><GSpherical:Spherical>true</GSpherical:Spherical><GSpherical:Stitched>true</GSpherical:Stitched><GSpherical:StitchingSoftware>OpenTimelapser</GSpherical:StitchingSoftware><GSpherical:ProjectionType>equirectangular</GSpherical:ProjectionType></rdf:SphericalVideo>"#;
const UUID: [u8; 16] = [0xff, 0xcc, 0x82, 0x63, 0xf8, 0x55, 0x4a, 0x93, 0x88, 0x14, 0x58, 0x7a, 0x02, 0x52, 0x1f, 0xdd];

fn make(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    b.extend(kind);
    b.extend(body);
    b
}

/// Child boxes inside `b[from..to]`: start, header length, end, kind.
fn boxes(b: &[u8], from: usize, to: usize) -> Result<Vec<(usize, usize, usize, [u8; 4])>> {
    let mut v = vec![];
    let mut p = from;
    while p + 8 <= to {
        let n = u32::from_be_bytes(b[p..p + 4].try_into()?) as usize;
        let kind: [u8; 4] = b[p + 4..p + 8].try_into()?;
        let (head, n) = match n {
            1 if p + 16 <= to => (16, u64::from_be_bytes(b[p + 8..p + 16].try_into()?) as usize),
            0 => (8, to - p),
            n => (8, n),
        };
        if n < head || p + n > to {
            bail!("the video file has a damaged index");
        }
        v.push((p, head, p + n, kind));
        p += n;
    }
    Ok(v)
}

fn find(b: &[u8], from: usize, to: usize, kind: &[u8; 4]) -> Result<(usize, usize, usize)> {
    let x = boxes(b, from, to)?.into_iter().find(|x| &x.3 == kind).with_context(|| format!("the video file has no {} part", String::from_utf8_lossy(kind)))?;
    Ok((x.0, x.1, x.2))
}

/// Adds the marks to the index (`moov`), and returns the new one.
fn tag_moov(mut b: Vec<u8>) -> Result<Vec<u8>> {
    let tracks: Vec<_> = boxes(&b, 8, b.len())?.into_iter().filter(|x| &x.3 == b"trak").collect();
    for (start, head, end, _) in tracks {
        let mut path = vec![start];
        let (mut s, mut h, mut e) = (start, head, end);
        let mut found = true;
        for k in [b"mdia", b"minf", b"stbl", b"stsd"] {
            match find(&b, s + h, e, k) {
                Ok(x) => (s, h, e) = x,
                Err(_) => {
                    found = false;
                    break;
                }
            }
            path.push(s);
        }
        if !found || e < s + h + 8 {
            continue;
        }
        let entry = boxes(&b, s + h + 8, e)?;
        let Some(v) = entry.iter().find(|x| matches!(&x.3, b"hvc1" | b"hev1" | b"avc1")) else { continue };
        path.push(v.0);
        let st3d = make(b"st3d", &[0, 0, 0, 0, 0]);
        let svhd = make(b"svhd", b"\0\0\0\0OpenTimelapser\0");
        let proj = make(b"proj", &[make(b"prhd", &[0; 16]), make(b"equi", &[0; 20])].concat());
        let inner = [st3d, make(b"sv3d", &[svhd, proj].concat())].concat();
        let note = make(b"uuid", &[&UUID[..], XML.as_bytes()].concat());
        // Back to front, so earlier positions stay right.
        b.splice(end..end, note.iter().copied());
        b.splice(v.2..v.2, inner.iter().copied());
        for (i, p) in path.iter().enumerate() {
            let add = inner.len() + if i == 0 { note.len() } else { 0 };
            grow(&mut b, *p, add)?;
        }
        grow(&mut b, 0, inner.len() + note.len())?;
        return Ok(b);
    }
    bail!("the video file has no picture track")
}

fn grow(b: &mut [u8], at: usize, add: usize) -> Result<()> {
    let n = u32::from_be_bytes(b[at..at + 4].try_into()?);
    if n < 8 {
        bail!("the video index is too large to mark");
    }
    b[at..at + 4].copy_from_slice(&(n + add as u32).to_be_bytes());
    Ok(())
}

/// Adds `by` to all chunk positions, needed when the index sits before the pictures.
fn shift(b: &mut [u8], from: usize, to: usize, by: u64) -> Result<()> {
    for (s, h, e, k) in boxes(b, from, to)? {
        match &k {
            b"trak" | b"mdia" | b"minf" | b"stbl" => shift(b, s + h, e, by)?,
            b"stco" => {
                for p in (s + h + 8..e).step_by(4) {
                    let v = u32::from_be_bytes(b[p..p + 4].try_into()?) as u64 + by;
                    b[p..p + 4].copy_from_slice(&u32::try_from(v).context("the video is too large to mark")?.to_be_bytes());
                }
            }
            b"co64" => {
                for p in (s + h + 8..e).step_by(8) {
                    let v = u64::from_be_bytes(b[p..p + 8].try_into()?) + by;
                    b[p..p + 8].copy_from_slice(&v.to_be_bytes());
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Moves everything from `from` to the end of the file `by` bytes on, the last part first. In pieces,
/// as a long video may be larger than the computer's memory.
fn make_way(f: &mut File, from: u64, by: u64, cancel: &AtomicBool) -> Result<()> {
    let mut b = vec![0; 8 << 20];
    let mut end = f.seek(SeekFrom::End(0))?;
    while end > from {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let n = (end - from).min(b.len() as u64) as usize;
        let b = &mut b[..n];
        end -= n as u64;
        f.seek(SeekFrom::Start(end))?;
        f.read_exact(b)?;
        f.seek(SeekFrom::Start(end + by))?;
        f.write_all(b)?;
    }
    Ok(())
}

/// Where the index of a complete file is, how long it is, and whether nothing comes after it.
fn index(f: &mut File) -> Result<(u64, u64, bool)> {
    let len = f.metadata()?.len();
    let mut p = 0u64;
    let (mut moov, mut pictures) = (None, false);
    let mut last = 0;
    while p + 8 <= len {
        f.seek(SeekFrom::Start(p))?;
        let mut h = [0u8; 16];
        let got = f.read(&mut h)?;
        let n = match u32::from_be_bytes(h[..4].try_into()?) as u64 {
            1 if got == 16 => u64::from_be_bytes(h[8..16].try_into()?),
            0 => len - p,
            n => n,
        };
        if n < 8 || p + n > len {
            bail!("the video file is damaged");
        }
        if &h[4..8] == b"moov" {
            moov = Some((p, n));
        }
        pictures |= &h[4..8] == b"mdat";
        last = p;
        p += n;
    }
    if !pictures {
        bail!("the video file has no pictures");
    }
    let (at, n) = moov.context("the video file has no index")?;
    Ok((at, n, at == last))
}

/// Fails on a file that is not a whole video, as when the disk was full without anybody saying so.
pub fn check(path: &Path) -> Result<()> {
    index(&mut File::open(path)?).map(|_| ())
}

/// Marks a finished file in place.
pub fn mark_360(path: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut f = File::options().read(true).write(true).open(path)?;
    let (at, n, ends) = index(&mut f)?;
    f.seek(SeekFrom::Start(at))?;
    let mut b = vec![0; n as usize];
    f.read_exact(&mut b)?;
    let mut b = tag_moov(b)?;
    if !ends {
        let by = b.len() as u64 - n;
        let end = b.len();
        shift(&mut b, 8, end, by)?;
        make_way(&mut f, at + n, by, cancel)?;
    }
    f.seek(SeekFrom::Start(at))?;
    f.write_all(&b)?;
    f.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(index_first: bool) -> Vec<u8> {
        let ftyp = make(b"ftyp", b"isom\0\0\0\0");
        let moov = |off: u32| {
            let stco = make(b"stco", &[&[0, 0, 0, 0, 0, 0, 0, 1][..], &off.to_be_bytes()].concat());
            let stsd = make(b"stsd", &[&[0, 0, 0, 0, 0, 0, 0, 1][..], &make(b"hvc1", &[0; 78])].concat());
            let stbl = make(b"stbl", &[stsd, stco].concat());
            make(b"moov", &make(b"trak", &make(b"mdia", &make(b"minf", &stbl))))
        };
        let mdat = make(b"mdat", b"PICTURES");
        if index_first {
            let n = moov(0).len();
            [ftyp.clone(), moov((ftyp.len() + n + 8) as u32), mdat].concat()
        } else {
            [ftyp.clone(), mdat, moov(ftyp.len() as u32 + 8)].concat()
        }
    }

    #[test]
    fn marks_and_keeps_positions_right() {
        let d = tempfile::tempdir().unwrap();
        for first in [false, true] {
            let p = d.path().join("v.mp4");
            std::fs::write(&p, video(first)).unwrap();
            mark_360(&p, &AtomicBool::new(false)).unwrap();
            let b = std::fs::read(&p).unwrap();
            let find = |n: &[u8]| b.windows(n.len()).position(|w| w == n).unwrap();
            let s = find(b"stco") + 12;
            let off = u32::from_be_bytes(b[s..s + 4].try_into().unwrap()) as usize;
            assert_eq!(&b[off..off + 8], b"PICTURES", "index first: {first}");
            for k in [&b"st3d"[..], b"sv3d", b"equi", b"GSpherical:Spherical>true"] {
                find(k);
            }
            // The tree still adds up.
            let top = boxes(&b, 0, b.len()).unwrap();
            assert_eq!(top.len(), 3);
        }
    }

    /// Longer than two of the pieces it is moved in, and not a round number of them.
    #[test]
    fn long_pictures_after_the_index_are_moved_unchanged() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("v.mp4");
        let mut b = video(true);
        let long: Vec<u8> = (0..19_000_003u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let at = b.len() - 8 - 8;
        b.truncate(at);
        b.extend(((long.len() + 8 + 8) as u32).to_be_bytes());
        b.extend(b"mdatPICTURES");
        b.extend(&long);
        std::fs::write(&p, &b).unwrap();
        assert_eq!(mark_360(&p, &AtomicBool::new(true)).unwrap_err().to_string(), "cancelled");
        std::fs::write(&p, &b).unwrap();
        mark_360(&p, &AtomicBool::new(false)).unwrap();
        let b = std::fs::read(&p).unwrap();
        let s = b.windows(4).position(|w| w == b"stco").unwrap() + 12;
        let off = u32::from_be_bytes(b[s..s + 4].try_into().unwrap()) as usize;
        assert!(b[off..].starts_with(b"PICTURES") && b[off + 8..] == long[..]);
        assert_eq!(boxes(&b, 0, b.len()).unwrap().len(), 3);
    }

    #[test]
    fn damaged_files_are_errors() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("v.mp4");
        let v = video(false);
        for cut in [0, 5, 30, v.len() - 9] {
            std::fs::write(&p, &v[..cut]).unwrap();
            assert!(mark_360(&p, &AtomicBool::new(false)).is_err() && check(&p).is_err(), "cut at {cut}");
        }
        std::fs::write(&p, &v).unwrap();
        check(&p).unwrap();
        // The pictures end early, after an index that is whole.
        let v = video(true);
        for cut in 1..12 {
            std::fs::write(&p, &v[..v.len() - cut]).unwrap();
            assert!(check(&p).is_err(), "{cut} short");
        }
    }
}

/// The picture size a video says it has, from its first track with one.
pub fn size(path: &Path) -> Result<(u32, u32)> {
    let b = std::fs::read(path)?;
    let mut i = 4;
    while let Some(k) = b[i..].windows(4).position(|w| w == b"tkhd") {
        let at = i + k;
        let len = u32::from_be_bytes(b[at - 4..at].try_into()?) as usize;
        let end = at - 4 + len;
        if end <= b.len() && len >= 16 {
            let (w, h) = (u32::from_be_bytes(b[end - 8..end - 4].try_into()?) >> 16, u32::from_be_bytes(b[end - 4..end].try_into()?) >> 16);
            if w > 0 && h > 0 {
                return Ok((w, h));
            }
        }
        i = at + 4;
    }
    anyhow::bail!("no picture size in {}", path.display())
}
