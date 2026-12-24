//! Looking at a whole night at once, and helpers that fill in part of an edit.

use crate::analyze::{CELLS_X, CELLS_Y};
use crate::catalog::SetInfo;
use crate::ingest::{self, Analysis};
use crate::jpeg::{self, Rgb};
use crate::project::{BeatMode, Music, Pace, Project, Sample, SpeedPoint, SpeedTrack};
use crate::rot::{apply, Span};
use crate::timeline::Timeline;
use anyhow::{bail, Result};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const STRIP_W: usize = 1600;

/// A few small pictures of a set that is not open yet.
/// Free bytes on the drive holding `dir` (or its nearest existing parent).
#[cfg(windows)]
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let at = dir.ancestors().find(|p| p.exists())?;
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(at.as_os_str()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

#[cfg(target_os = "android")]
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let at = dir.ancestors().find(|p| p.exists())?;
    let at = std::ffi::CString::new(at.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs64 = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs64(at.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let at = dir.ancestors().find(|p| p.exists())?;
    let at = std::ffi::CString::new(at.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(at.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

pub fn strip_thumbs(set: &SetInfo, dir: &Path, n: usize) -> Vec<PathBuf> {
    let _ = std::fs::create_dir_all(dir);
    let last = set.files.len() - 1;
    let mut at: Vec<usize> = (0..n).map(|i| last * (2 * i + 1) / (2 * n)).collect();
    at.dedup();
    at.into_iter()
        .filter_map(|i| {
            let to = dir.join(format!("{i:05}.jpg"));
            if !to.exists() {
                let p = ingest::load_preview(&set.files[i]).ok()?;
                let p = p.resize(256, (p.h * 256 / p.w).max(1));
                std::fs::write(&to, jpeg::encode(&p.px, p.w, p.h, 85).ok()?).ok()?;
            }
            Some(to)
        })
        .collect()
}

/// Photos of the section, spread over the width of a picture.
fn columns(tl: &Timeline, section: [u32; 2]) -> Result<Vec<usize>> {
    let used: Vec<usize> = (section[0] as usize..(section[1] as usize).min(tl.used.len())).filter(|i| tl.used[*i]).collect();
    if used.is_empty() {
        bail!("No photos left in this section.");
    }
    Ok((0..STRIP_W).map(|x| used[x * used.len() / STRIP_W]).collect())
}

/// Runs `column` for every photo in the strip and lays the results side by side.
fn lay(cache: &Path, cols: &[usize], h: usize, quit: &AtomicBool, name: fn(&Path, usize) -> PathBuf, column: impl Fn(usize, &Rgb, usize) -> Vec<[u8; 3]> + Sync) -> Rgb {
    let groups: Vec<&[usize]> = cols.chunk_by(|a, b| a == b).collect();
    let mut starts = vec![0];
    groups.iter().for_each(|g| starts.push(starts.last().unwrap() + g.len()));
    let parts: Vec<Vec<Vec<[u8; 3]>>> = groups
        .par_iter()
        .zip(&starts)
        .map(|(g, x)| match small(&name(cache, g[0]), quit) {
            Some(p) => (0..g.len()).map(|k| column(g[0], &p, x + k)).collect(),
            None => vec![vec![[0; 3]; h]; g.len()],
        })
        .collect();
    let all: Vec<&Vec<[u8; 3]>> = parts.iter().flatten().collect();
    let px = (0..h).flat_map(|y| all.iter().flat_map(move |c| c[y])).collect();
    Rgb { w: cols.len(), h, px }
}

/// A picture from the cache, or none when it can't be read or the app is closing.
fn small(at: &Path, quit: &AtomicBool) -> Option<Rgb> {
    if quit.load(Ordering::Relaxed) {
        return None;
    }
    std::fs::read(at).ok().and_then(|b| jpeg::decode(&b).ok())
}

/// Rows of the sky strip, from straight up to just below the horizon.
const SKY_H: usize = 220;
/// Directions kept for every photo, so any direction is drawn without reading photos again.
pub const DOME_D: usize = 48;

/// The sky of every photo in the strip, read once: `DOME_D` lines from the horizon to
/// straight up, all around. Any direction is then made from memory.
pub struct SkyDome {
    cols: Vec<usize>,
    /// Per photo, DOME_D lines of SKY_H pixels.
    lines: std::collections::HashMap<usize, Vec<[u8; 3]>>,
}

pub fn sky_dome(cache: &Path, tl: &Timeline, section: [u32; 2], quit: &AtomicBool) -> Result<SkyDome> {
    let cols = columns(tl, section)?;
    let mut unique = cols.clone();
    unique.dedup();
    let lines = unique
        .par_iter()
        .map(|&i| {
            let px = match small(&ingest::thumb_path(cache, i), quit) {
                Some(p) => {
                    let m = tl.poses[i].mat();
                    let step = 360.0 / DOME_D as f32;
                    (0..DOME_D)
                        .flat_map(|d| {
                            let (p, m) = (&p, &m);
                            (0..SKY_H).map(move |y| {
                                // A plain photo has no all around: its own columns, top to bottom.
                                if tl.span != Span::Sphere {
                                    return pick(p, tl.span, apply(m, tl.span.dir(d as f32, y as f32, DOME_D, SKY_H)));
                                }
                                let lat = (90.0 - 95.0 * y as f32 / (SKY_H - 1) as f32).to_radians();
                                // Three samples across the line's width, so nothing between lines is missed.
                                let mut s = [0f32; 3];
                                for k in [-1.0, 0.0, 1.0] {
                                    let lon = (d as f32 * step + k * step / 3.0).to_radians();
                                    let c = pick(p, tl.span, apply(m, [lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos()]));
                                    (0..3).for_each(|j| s[j] += c[j] as f32 / 3.0);
                                }
                                s.map(|v| v as u8)
                            })
                        })
                        .collect()
                }
                None => vec![[0; 3]; DOME_D * SKY_H],
            };
            (i, px)
        })
        .collect();
    Ok(SkyDome { cols, lines })
}

/// The night from left to right, the sky from straight up to the horizon. With a
/// direction (0 to 360, or -1 for all around) it follows one part of the sky.
pub fn sky_from(d: &SkyDome, at: f32) -> Rgb {
    let step = 360.0 / DOME_D as f32;
    // Lines near the direction, weighed by how near: about 16 degrees of sky, as before.
    let weights: Vec<(usize, f32)> = if at < 0.0 {
        (0..DOME_D).map(|k| (k, 1.0 / DOME_D as f32)).collect()
    } else {
        let w: Vec<(usize, f32)> = (0..DOME_D)
            .filter_map(|k| {
                let off = ((k as f32 * step - at + 540.0).rem_euclid(360.0) - 180.0).abs();
                (off < 10.0).then_some((k, 1.0 - off / 10.0))
            })
            .collect();
        let sum: f32 = w.iter().map(|x| x.1).sum::<f32>().max(1e-6);
        w.into_iter().map(|(k, v)| (k, v / sum)).collect()
    };
    let w = d.cols.len();
    let mut px = vec![0u8; w * SKY_H * 3];
    for (x, i) in d.cols.iter().enumerate() {
        let l = &d.lines[i];
        for y in 0..SKY_H {
            let mut s = [0f32; 3];
            for &(k, wt) in &weights {
                let c = l[k * SKY_H + y];
                (0..3).for_each(|j| s[j] += c[j] as f32 * wt);
            }
            let o = (y * w + x) * 3;
            px[o..o + 3].copy_from_slice(&s.map(|v| v.round().min(255.0) as u8));
        }
    }
    Rgb { w, h: SKY_H, px }
}

/// The sky strip in one go, for when it is needed once.
pub fn sky_strip(cache: &Path, tl: &Timeline, section: [u32; 2], at: f32) -> Result<Rgb> {
    Ok(sky_from(&sky_dome(cache, tl, section, &AtomicBool::new(false))?, at))
}

/// One picture in which every column comes from a later photo.
pub fn time_slice(cache: &Path, tl: &Timeline, section: [u32; 2], yaw: f32, quit: &AtomicBool) -> Result<Rgb> {
    const H: usize = 800;
    let cols = columns(tl, section)?;
    let v = crate::rot::view(if tl.span == Span::Sphere { yaw } else { 0.0 }, 0.0, 0.0);
    Ok(lay(cache, &cols, H, quit, ingest::preview_path, |i, p, x| {
        let m = tl.poses[i].mat();
        (0..H).map(|y| pick(p, tl.span, apply(&m, apply(&v, tl.span.dir(x as f32, y as f32, STRIP_W, H))))).collect()
    }))
}

fn pick(p: &Rgb, span: Span, d: [f32; 3]) -> [u8; 3] {
    let (x, y) = span.pixel(d, p.w, p.h);
    let x = if span == Span::Sphere { x } else { x.clamp(0.0, p.w as f32 - 1.0) };
    let i = ((y.round().max(0.0) as usize).min(p.h - 1) * p.w + (x.round() as isize).rem_euclid(p.w as isize) as usize) * 3;
    [p.px[i], p.px[i + 1], p.px[i + 2]]
}

/// A camera move that keeps the brightest green part of the sky in view.
pub fn aurora_path(a: &Analysis, tl: &Timeline, section: [u32; 2], fov: f32) -> Result<Vec<Sample>> {
    let mut path: Vec<(usize, [f32; 3])> = vec![];
    for i in (section[0] as usize..(section[1] as usize).min(tl.used.len())).filter(|i| tl.used[*i]) {
        let (m, c) = (crate::rot::transpose(&tl.poses[i].mat()), &a.stats[i].cells);
        let green = |k: usize| (c[k][1] - 0.5 * (c[k][0] + c[k][2])).max(0.0);
        let sky = 0..CELLS_X * CELLS_Y * 7 / 16;
        let top = sky.clone().map(green).fold(0.0, f32::max);
        let mut s = [0f32; 3];
        for k in sky.filter(|_| top > 4.0) {
            // Only the strongest parts count, so a faint glow all around does not pull.
            let w = (green(k) / top - 0.5).max(0.0);
            let d = apply(&m, tl.span.dir((k % CELLS_X) as f32, (k / CELLS_X) as f32, CELLS_X, CELLS_Y));
            let area = (1.0 - d[1] * d[1]).max(0.0).sqrt();
            (0..3).for_each(|j| s[j] += d[j] * w * w * area);
        }
        path.push((i, s));
    }
    if path.iter().filter(|p| p.1 != [0.0; 3]).count() * 4 < path.len().max(4) {
        bail!("No aurora was found in this section.");
    }
    // The move is slow on purpose: about a fortieth of the section, at least 4 photos.
    let width = (path.len() as f32 / 40.0).max(4.0);
    let r = (width * 2.5) as isize;
    let out: Vec<Sample> = (0..path.len() as isize)
        .map(|i| {
            let mut s = [0f32; 3];
            for d in -r..=r {
                let k = (-0.5 * (d as f32 / width).powi(2)).exp();
                let v = path[(i + d).clamp(0, path.len() as isize - 1) as usize].1;
                (0..3).for_each(|j| s[j] += v[j] * k);
            }
            let up = s[1].atan2((s[0] * s[0] + s[2] * s[2]).sqrt()).to_degrees();
            // Keeps some ground in the picture.
            Sample { f: path[i as usize].0 as f32, yaw: s[0].atan2(s[2]).to_degrees(), pitch: up.clamp(0.0, fov * 0.35), roll: 0.0, fov, rate: 1.0 }
        })
        .collect();
    Ok(crate::timeline::unwrap(&out))
}

/// How far the camera leaned, as pitch and roll in degrees, from the line between sky
/// and ground in a few photos.
pub fn level(cache: &Path, tl: &Timeline) -> Result<(f32, f32)> {
    if tl.span != Span::Sphere {
        bail!("Levelling needs 360 photos.");
    }
    let used: Vec<usize> = (0..tl.used.len()).filter(|i| tl.used[*i]).collect();
    let mut found: Vec<(f32, f32)> = used
        .iter()
        .step_by((used.len() / 9).max(1))
        .collect::<Vec<_>>()
        .par_iter()
        .filter_map(|&&i| Some(lean(&ingest::upright(&ingest::load_cached(cache, i).ok()?, &tl.poses[i], Span::Sphere, 720, 360))).flatten())
        .collect();
    if found.is_empty() {
        bail!("No clear horizon was found.");
    }
    let mut mid = |f: fn(&(f32, f32)) -> f32| {
        found.sort_by(|a, b| f(a).total_cmp(&f(b)));
        f(&found[found.len() / 2])
    };
    Ok((mid(|v| v.0), mid(|v| v.1)))
}

fn lean(g: &jpeg::Gray) -> Option<(f32, f32)> {
    let g = g.blur(2);
    // In every direction: the height with the largest step in brightness.
    let pts: Vec<(f32, f32, f32)> = (0..g.w)
        .step_by(2)
        .map(|x| {
            let edge = |y: usize| {
                let mean = |a: usize, b: usize| (a..b).map(|y| g.px[y * g.w + x]).sum::<f32>() / (b - a) as f32;
                (mean(y - 12, y) - mean(y, y + 12)).abs()
            };
            let y = (g.h * 5 / 12..g.h * 7 / 12).max_by(|a, b| edge(*a).total_cmp(&edge(*b))).unwrap();
            let lon = ((x as f32 + 0.5) / g.w as f32 - 0.5) * std::f32::consts::TAU;
            (lon, (0.5 - (y as f32 + 0.5) / g.h as f32) * 180.0, edge(y))
        })
        .filter(|p| p.2 > 4.0)
        .collect();
    if pts.len() < g.w / 8 {
        return None;
    }
    // lat = c + a cos(lon) + b sin(lon), trusting mountains and lamps less each round.
    let mut k = [0f32; 3];
    for round in 0..12 {
        let (mut m, mut r) = ([[0f32; 3]; 3], [0f32; 3]);
        for &(lon, lat, _) in &pts {
            let v = [1.0, lon.cos(), lon.sin()];
            let e = lat - (0..3).map(|i| k[i] * v[i]).sum::<f32>();
            let w = if round == 0 { 1.0 } else { 1.0 / (1.0 + (e / 1.5).powi(2)) };
            for i in 0..3 {
                r[i] += w * v[i] * lat;
                (0..3).for_each(|j| m[i][j] += w * v[i] * v[j]);
            }
        }
        k = solve(m, r)?;
    }
    // Seen from a camera leaning forward the horizon rises in front.
    (k[1].hypot(k[2]) < 20.0).then_some((-k[1], k[2]))
}

fn solve(mut m: [[f32; 3]; 3], mut r: [f32; 3]) -> Option<[f32; 3]> {
    for i in 0..3 {
        let p = (i..3).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, p);
        r.swap(i, p);
        if m[i][i].abs() < 1e-6 {
            return None;
        }
        for j in 0..3 {
            if j != i {
                let f = m[j][i] / m[i][i];
                (0..3).for_each(|k| m[j][k] -= f * m[i][k]);
                r[j] -= f * r[i];
            }
        }
    }
    Some([r[0] / m[0][0], r[1] / m[1][1], r[2] / m[2][2]])
}

/// Moments in the video, in seconds, and the speed reached there.
fn marks(m: &Music) -> Result<Vec<(f32, f32)>> {
    let b = &m.beat;
    let (slow, fast) = (b.slow, b.fast.max(b.slow));
    let from = m.offset + b.early;
    if b.mode == BeatMode::Loud {
        if m.loud.len() < 20 {
            bail!("This song is too short to follow.");
        }
        return Ok(std::iter::once((0.0, slow))
            .chain(m.loud.iter().enumerate().step_by(5).map(|(i, v)| (i as f32 * 0.1 - from, (slow.ln() + (fast.ln() - slow.ln()) * v).exp())).filter(|m| m.0 >= 0.0))
            .collect());
    }
    let beats: Vec<f32> = m.beats.iter().skip(b.first as usize).step_by(b.every.max(1) as usize).map(|t| t - from).filter(|t| *t >= 0.0).collect();
    if beats.len() < 2 {
        bail!("No clear beat was found in this song. How the beats are found can be tuned below.");
    }
    // Between slow (0) and fast (1), even to the eye.
    let mix = |k: f32| (slow.ln() + (fast.ln() - slow.ln()) * k).exp();
    let from_song = |t: f32| t + from;
    // Calm until just before the hit, however long that is, and calm again soon after it.
    let bursts = |calm: f32, high: &dyn Fn(f32) -> f32| -> Vec<(f32, f32)> {
        std::iter::once((0.0, calm))
            .chain(beats.iter().enumerate().flat_map(|(i, t)| {
                let before = if i > 0 { t - beats[i - 1] } else { *t };
                let after = beats.get(i + 1).map_or(1.0, |n| n - t).min(1.0);
                let mut v = vec![(*t, high(*t)), (t + after * b.burst, calm)];
                if t - 0.12 > 0.0 && before.min(1.0) * b.burst + 0.14 < before {
                    v.insert(0, (t - 0.12, calm));
                }
                v
            }))
            .collect()
    };
    let start = |v: f32| std::iter::once((0.0, v));
    Ok(match b.mode {
        BeatMode::Pulse => start(1.0).chain(beats.iter().filter(|b| **b > 0.15).flat_map(|b| [(b - 0.08, 1.0), (*b, fast), (b + 0.25, 1.0)])).collect(),
        BeatMode::Steps => start(slow).chain(beats.iter().enumerate().map(|(i, b)| (*b, if i % 2 == 0 { fast } else { slow }))).collect(),
        BeatMode::Stairs => start(slow).chain(beats.iter().enumerate().map(|(i, b)| (*b, mix((i + 1) as f32 % 4.0 / 3.0)))).collect(),
        BeatMode::Stop => bursts(fast, &|_| slow),
        BeatMode::Strong => bursts(slow, &|t| {
            let k = (from_song(t) * crate::audio::DRAWN as f32) as usize;
            let near = &m.rise[k.saturating_sub(1).min(m.rise.len())..(k + 2).min(m.rise.len())];
            mix(if near.is_empty() { 1.0 } else { near.iter().fold(0.0f32, |a, v| a.max(*v)).sqrt().max(0.15) })
        }),
        BeatMode::Build => start(slow).chain(beats.iter().filter(|b| **b > 0.1).flat_map(|b| [(b - 0.04, fast), (*b, slow)])).collect(),
        BeatMode::Wave => start(slow).chain(beats.iter().enumerate().flat_map(|(i, t)| [(*t, fast), (t + beats.get(i + 1).map_or(1.0, |n| n - t) * 0.5, slow)])).collect(),
        _ => bursts(slow, &|_| fast),
    })
}

/// The Timing lane as the song asks for it. The changes fall on their moments in the finished
/// video, also where photos are left out, and a length that was asked for stays.
pub fn speed_to_music(p: &Project, tl: &Timeline) -> Result<SpeedTrack> {
    let marks = marks(&p.music)?;
    let steps = matches!(p.music.beat.mode, BeatMode::Steps | BeatMode::Stairs);
    let n = tl.slots.len();
    let place = |u: f32| {
        let i = (u.max(0.0) as usize).min(n - 1);
        let (a, b) = (tl.slots[i].pos(), tl.slots[(i + 1).min(n - 1)].pos());
        if i == n - 1 { a } else { a + (b - a) * (u - i as f32).max(0.0) }
    };
    let track = |points| SpeedTrack { enabled: true, steps, points };
    // Where photos are left out for good, the next one shown stands far from the last.
    let gaps: Vec<usize> = (0..n - 1).filter(|i| tl.slots[i + 1].pos() - tl.slots[*i].pos() > 1.5).collect();
    let point = |f: f32, speed: f32| SpeedPoint { f, speed, ease: None };
    // How long the photos from `u` to `v` are shown, each at the speed where it stands.
    let shown = |t: &SpeedTrack, at: &dyn Fn(f32) -> f32, u: f32, v: f32| {
        let (mut sum, mut j) = (0.0, u.floor());
        while j < v {
            sum += ((j + 1.0).min(v) - j.max(u)) / crate::timeline::track_at(t, at(j));
            j += 1.0;
        }
        sum
    };
    // Counted in photos shown. How the speed goes between two points depends only on them.
    let walk = |rate: f32| -> Vec<SpeedPoint> {
        let mut out = vec![point(place(0.0), marks[0].1)];
        let mut near = vec![point(0.0, marks[0].1)];
        let (mut u, mut t) = (0.0f32, 0.0f32);
        let last = (n - 1) as f32;
        for &(at, to) in &marks[1..] {
            if at - t < 0.02 {
                continue;
            }
            near = near.split_off(near.len().saturating_sub(2));
            let want = (at - t) * rate;
            let now = near[near.len() - 1].speed;
            let (mut lo, mut hi) = (u, u + want * now.max(to) * 1.05 + 1.0);
            let mut to_there = track([&near[..], &[point(hi, to)]].concat());
            let end = to_there.points.len() - 1;
            for _ in 0..18 {
                let mid = (lo + hi) * 0.5;
                to_there.points[end].f = mid;
                if shown(&to_there, &|j| j, u, mid) < want { lo = mid } else { hi = mid }
            }
            let mut v = (lo + hi) * 0.5;
            to_there.points[end].f = v;
            // Across a stretch that is left out, the speed is held at both of its edges, which
            // changes how long the way takes. So the end is looked for again with them.
            let gap = gaps.iter().map(|g| *g as f32).find(|g| *g > u && *g < v);
            let across = |v: f32| -> Vec<SpeedPoint> {
                let way = track([&near[..], &[point(v, to)]].concat());
                let edges = gap.into_iter().flat_map(|g| [g, g + 1.0]).filter(|x| *x < v.min(last));
                edges.map(|x| point(place(x), crate::timeline::track_at(&way, x))).collect()
            };
            let tail = out[out.len().saturating_sub(2)..].to_vec();
            let takes = |v: f32| shown(&track([&tail[..], &across(v)[..], &[point(place(v), to)]].concat()), &place, u, v);
            if let Some(g) = gap.filter(|_| v <= last) {
                let (mut lo, mut hi) = (u, last.min(v * 2.0 - u + 4.0));
                for _ in 0..18 {
                    let mid = (lo + hi) * 0.5;
                    if takes(mid) < want { lo = mid } else { hi = mid }
                }
                v = (lo + hi) * 0.5;
                // A change can't fall between the two.
                if v > g && v < g + 1.0 {
                    v = v.round();
                }
            }
            if v > last {
                // On its way to a change that comes after the video.
                if last - u > 0.05 {
                    out.extend(across(v));
                    out.push(point(place(last), crate::timeline::track_at(&to_there, last)));
                }
                break;
            }
            // Two changes within one photo can't both be shown.
            if v - u < 0.05 {
                continue;
            }
            t = if gap.is_some() { t + takes(v) / rate } else { at };
            out.extend(across(v));
            out.push(point(place(v), to));
            near.push(point(v, to));
            u = v;
        }
        out
    };
    Ok(track(match p.pace {
        Pace::Rate(r) => walk(r),
        Pace::Length(l) => {
            // The photos a second depend on the curve, and the curve on them.
            let mut far = 0.0;
            for (i, m) in marks.iter().enumerate().filter(|m| m.1 .0 < l) {
                let next = marks.get(i + 1).map_or((l, m.1), |n| *n);
                far += (next.0.min(l) - m.0) * if steps { m.1 } else { (m.1 * next.1).sqrt() };
            }
            let guess = n as f32 / far.max(0.01);
            // More photos a second make a shorter video, so the right number is closed in on.
            let lasts = |rate: f32| {
                let t = track(walk(rate));
                tl.slots.iter().map(|s| 1.0 / crate::timeline::track_at(&t, s.pos()).max(0.01)).sum::<f32>() / rate
            };
            let (mut lo, mut hi) = (guess * 0.6, guess * 1.6);
            while hi - lo > lo * 2e-5 {
                let mid = (lo + hi) * 0.5;
                if lasts(mid) > l { lo = mid } else { hi = mid }
            }
            walk(((lo + hi) * 0.5).clamp(0.5, 240.0))
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Beat;
    use crate::rot::Pose;
    use crate::synth::{frame, Scene};

    #[test]
    fn finds_the_lean_of_the_camera() {
        for (x, z) in [(0.0, 0.0), (4.0, 0.0), (0.0, -6.0), (-3.0, 5.0)] {
            // The stored photo is level again when sampled through `level`, as the renderer does.
            let lean_by = Pose::new(x, 0.0, z);
            let p = frame(&Scene { pose: lean_by, ..Default::default() }, 1440, 720);
            let (a, b) = lean(&ingest::upright(&p, &Pose::default(), Span::Sphere, 720, 360)).expect("a horizon");
            let fix = crate::rot::mul(&Pose::new(a, 0.0, 0.0).mat(), &Pose::new(0.0, 0.0, b).mat());
            let left = lean_by.distance(&Pose::of(&fix));
            assert!(left < 1.2, "lean {x} {z}: got {a} {b}, {left} degrees left");
        }
    }

    #[test]
    fn every_music_mode_lands_on_the_beat() {
        let (mut p, a) = crate::timeline::tests::project(900);
        p.music.beats = (0..160).map(|i| 0.2 + i as f32 * 0.5).collect();
        p.music.loud = (0..800).map(|i| (i as f32 * 0.1).sin().abs()).collect();
        // Photos left out must not shift what comes after them.
        p.decisions.extend((100..130).map(|i| (i, false)));
        for pace in [Pace::Rate(30.0), Pace::Length(24.0)] {
            for mode in [BeatMode::Rush, BeatMode::Steps, BeatMode::Loud, BeatMode::Pulse, BeatMode::Strong, BeatMode::Stop, BeatMode::Build, BeatMode::Wave, BeatMode::Stairs] {
                for (every, first, early) in [(1, 0, 0.0), (4, 2, 0.1)] {
                    p.pace = pace;
                    p.speed = Default::default();
                    p.music.beat = Beat { mode, every, first, early, ..Default::default() };
                    p.speed = speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).unwrap();
                    let pts = &p.speed.points;
                    let what = format!("{mode:?} {pace:?} every {every}");
                    assert!(pts.len() > 5, "{what}: {}", pts.len());
                    assert_eq!(p.speed.steps, matches!(mode, BeatMode::Steps | BeatMode::Stairs));
                    assert!(pts.windows(2).all(|w| w[1].f > w[0].f), "{what} goes forward");
                    assert!(pts.iter().all(|q| (0.4..2.7).contains(&q.speed)), "{what} stays in its range");
                    let tl = Timeline::build(&p, &a).unwrap();
                    if let Pace::Length(l) = pace {
                        assert!((tl.duration() - l as f64).abs() < 0.05, "{what} lasts {}", tl.duration());
                    }
                    // These are fast between the beats.
                    if matches!(mode, BeatMode::Loud | BeatMode::Stop) {
                        continue;
                    }
                    let mut seen = 0;
                    let begun = std::time::Instant::now();
                    let _ = speed_to_music(&p, &tl);
                    assert!(begun.elapsed().as_millis() < 5000, "{what} took {:?}", begun.elapsed());
                    for q in pts.iter().filter(|q| q.speed > 2.59 && !(98.9..130.1).contains(&q.f) && q.f < 898.9) {
                        let t = tl.time_of(q.f) as f32 + early;
                        let off = p.music.beats.iter().skip(first as usize).step_by(every as usize).map(|b| (b - t).abs()).fold(9.0, f32::min);
                        // A slow photo stands for 76 ms, and changes come with photos.
                        assert!(off < 0.06, "{what}: {off:.3} s off at {t:.2} s");
                        seen += 1;
                    }
                    assert!(seen >= 3, "{what}: {seen}");
                }
            }
        }
        // Strong hits are faster than soft ones.
        p.pace = Pace::Rate(30.0);
        p.music.beat = Beat { mode: BeatMode::Strong, every: 2, ..Default::default() };
        p.music.rise = (0..2000).map(|i| if i / 20 % 2 == 0 { 1.0 } else { 0.1 }).collect();
        let speeds: Vec<f32> = speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).unwrap().points.iter().map(|q| q.speed).filter(|v| *v > 0.5).collect();
        assert!(speeds.iter().any(|v| *v > 2.5) && speeds.iter().any(|v| *v < 1.0), "{speeds:?}");
        p.music.beats.clear();
        p.music.beat.mode = BeatMode::Pulse;
        assert!(speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).is_err());
    }
}
