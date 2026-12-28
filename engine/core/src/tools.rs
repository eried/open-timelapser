//! Looking at a whole night at once, and helpers that fill in part of an edit.

use crate::analyze::{LightPreset, CELLS_X, CELLS_Y};
use crate::catalog::SetInfo;
use crate::ingest::{self, Analysis};
use crate::jpeg::{self, Rgb};
use crate::project::{BeatMode, Ease, Key, Music, Pace, Project, Sample, SpeedPoint, SpeedTrack};
use crate::rot::{apply, Span};
use crate::timeline::{both, key_at, own_speed, short, speed, speed_between, track_at, Timeline};
use anyhow::{bail, Context, Result};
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
                let p = ingest::load_preview(set, i).ok()?;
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
    let seen: Vec<Sample> = (0..path.len() as isize)
        .filter_map(|i| {
            let mut s = [0f32; 3];
            for d in -r..=r {
                let k = (-0.5 * (d as f32 / width).powi(2)).exp();
                let v = path[(i + d).clamp(0, path.len() as isize - 1) as usize].1;
                (0..3).for_each(|j| s[j] += v[j] * k);
            }
            let up = s[1].atan2((s[0] * s[0] + s[2] * s[2]).sqrt()).to_degrees();
            // Keeps some ground in the picture.
            (s != [0.0; 3]).then(|| Sample { f: path[i as usize].0 as f32, yaw: s[0].atan2(s[2]).to_degrees(), pitch: up.clamp(0.0, fov * 0.35), roll: 0.0, fov, rate: 1.0 })
        })
        .collect();
    let seen = crate::timeline::unwrap(&seen);
    // While there is none, the view goes slowly from where it was last to where it comes next.
    let between = |f: f32| {
        let i = seen.partition_point(|s| s.f <= f);
        let (a, b) = (seen[i.max(1) - 1], seen[i.min(seen.len() - 1)]);
        let k = Ease::Smooth.curve((f - a.f) / (b.f - a.f).max(1e-6));
        Sample { f, yaw: a.yaw + (b.yaw - a.yaw) * k, pitch: a.pitch + (b.pitch - a.pitch) * k, ..a }
    };
    Ok(path.iter().map(|p| between(p.0 as f32)).collect())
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

/// The Timing lane as the song asks for it, for the photos known so far.
pub fn song_lane(p: &Project, a: &Analysis) -> Result<SpeedTrack> {
    // Only which photos are shown matters, so light, turns and moves are not worked out.
    let mut bare = p.clone();
    (bare.light.preset, bare.align.on) = (LightPreset::Off, false);
    (bare.takes, bare.keys, bare.smooth) = Default::default();
    speed_to_music(p, &Timeline::build(&bare, a)?)
}

/// The Timing lane as the song asks for it. The changes fall on their moments in the finished
/// video, also where photos are left out or a move keeps its recorded speed, and a length that was
/// asked for stays.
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
    let ease = if steps { Ease::Block } else { Ease::Smooth };
    // Where photos are left out for good, the next one shown stands far from the last.
    let gaps: Vec<usize> = (0..n - 1).filter(|i| tl.slots[i + 1].pos() - tl.slots[*i].pos() > 1.5).collect();
    let point = |f: f32, speed: f32| SpeedPoint { f, speed, ease: None };
    // What moves add to the lane, for each photo shown.
    let own: Vec<f32> = tl.slots.iter().map(|s| own_speed(&p.takes, s.pos())).collect();
    let fastest = own.iter().fold(1.0f32, |a, v| a.max(*v));
    // How long the photos from `u` to `v` are shown, each at the speed where it stands.
    let shown = |t: &SpeedTrack, at: &dyn Fn(f32) -> f32, u: f32, v: f32| {
        let (mut sum, mut j) = (0.0, u.floor());
        while j < v {
            sum += ((j + 1.0).min(v) - j.max(u)) / speed(t, own[(j as usize).min(n - 1)], at(j));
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
            let (mut lo, mut hi) = (u, u + want * now.max(to) * fastest * 1.05 + 1.0);
            // This is asked for more often than anything else, so it is worked out in short: all
            // but the photo `u` lies in are between the last point and the new one.
            let (from, end) = ((u, now, now.ln()), to.ln());
            let first = track_at(&track(near.clone()), u.floor());
            let in_line = |v: f32| {
                let mut sum = 0.0;
                for j in u as usize..v.ceil() as usize {
                    let x = j as f32;
                    let lane = if x < u { first } else { speed_between(ease, from, (v, end), x) };
                    sum += ((x + 1.0).min(v) - x.max(u)) / both(lane, own[j.min(n - 1)]);
                }
                sum
            };
            for _ in 0..18 {
                let mid = (lo + hi) * 0.5;
                if in_line(mid) < want { lo = mid } else { hi = mid }
            }
            let mut v = (lo + hi) * 0.5;
            let to_there = track([&near[..], &[point(v, to)]].concat());
            // Across stretches that are left out, the speed is held at both of their edges, which
            // changes how long the way takes. So the end is looked for again with them.
            let crossed = |v: f32| gaps.iter().map(|g| *g as f32).filter(move |g| *g >= u && *g < v);
            let across = |v: f32| -> Vec<SpeedPoint> {
                let way = track([&near[..], &[point(v, to)]].concat());
                let mut edges: Vec<f32> = crossed(v).flat_map(|g| [g, g + 1.0]).filter(|x| *x > u && *x < v.min(last)).collect();
                edges.dedup();
                edges.into_iter().map(|x| point(place(x), track_at(&way, x))).collect()
            };
            let tail = out[out.len().saturating_sub(2)..].to_vec();
            let takes = |v: f32| shown(&track([&tail[..], &across(v)[..], &[point(place(v), to)]].concat()), &place, u, v);
            let jumps = crossed(v).next().is_some();
            if jumps && v <= last {
                let (mut lo, mut hi) = (u, last.min(v * 2.0 - u + 4.0));
                for _ in 0..18 {
                    let mid = (lo + hi) * 0.5;
                    if takes(mid) < want { lo = mid } else { hi = mid }
                }
                v = (lo + hi) * 0.5;
                // A change can't fall between the two edges.
                if crossed(v).any(|g| v < g + 1.0) {
                    v = v.round();
                }
            }
            if v > last {
                // On its way to a change that comes after the video.
                if last - u > 0.05 {
                    out.extend(across(v));
                    out.push(point(place(last), track_at(&to_there, last)));
                }
                break;
            }
            // Two changes within one photo can't both be shown.
            if v - u < 0.05 {
                continue;
            }
            t = if jumps { t + takes(v) / rate } else { at };
            out.extend(across(v));
            out.push(point(place(v), to));
            near.push(point(v, to));
            u = v;
        }
        out
    };
    // Seconds all photos take at one photo a second, with the lane for this many a second.
    let total = |rate: f32| {
        let t = track(walk(rate));
        tl.slots.iter().zip(&own).map(|(s, own)| 1.0 / speed(&t, *own, s.pos()).max(0.01)).sum::<f32>()
    };
    let rate = match p.pace {
        Pace::Rate(r) => r,
        Pace::Length(l) => {
            // The photos a second depend on the curve, and the curve on them.
            let mut far = 0.0;
            for (i, m) in marks.iter().enumerate().filter(|m| m.1 .0 < l) {
                let next = marks.get(i + 1).map_or((l, m.1), |n| *n);
                far += (next.0.min(l) - m.0) * if steps { m.1 } else { (m.1 * next.1).sqrt() };
            }
            let guess = n as f32 / far.max(0.01);
            // More photos a second make a shorter video, so the right number is closed in on.
            let lasts = |rate: f32| total(rate) / rate;
            let (mut lo, mut hi) = (guess * 0.6, guess * 1.6);
            for _ in 0..12 {
                match (lasts(lo) < l, lasts(hi) > l) {
                    (true, _) => (lo, hi) = (lo * 0.5, lo),
                    (_, true) => (lo, hi) = (hi, hi * 2.0),
                    _ => break,
                }
            }
            // Halved three times at once, each way it could go on a core of its own.
            while hi - lo > lo * 2e-5 {
                let mut ways = vec![(lo, hi)];
                for k in 0..3 {
                    let (a, b) = ways[k];
                    let mid = (a + b) * 0.5;
                    ways.extend([(a, mid), (mid, b)]);
                }
                let longer: Vec<bool> = ways.par_iter().map(|(a, b)| lasts((a + b) * 0.5) > l).collect();
                let mut k = 0;
                while k < ways.len() && hi - lo > lo * 2e-5 {
                    let mid = (lo + hi) * 0.5;
                    if longer[k] { lo = mid } else { hi = mid }
                    k = k * 2 + if longer[k] { 2 } else { 1 };
                }
            }
            (lo + hi) * 0.5
        }
    };
    // Never faster or slower than the video can go, which depends a little on the lane.
    let able = |rate: f32| if (0.5..=240.0).contains(&rate) { rate } else { crate::timeline::pace(Pace::Rate(rate), n, total(rate) as f64) };
    Ok(track(walk((0..3).fold(rate, |r, _| able(r)))))
}

/// How far apart two framings are, as a share of the picture's width. `fov` is how much it shows.
fn apart(a: &Key, b: &Key, fov: f32) -> f32 {
    let turn = (a.yaw - b.yaw).abs().max((a.pitch - b.pitch).abs()).max((a.roll - b.roll).abs() * 0.5);
    (turn / fov).max((a.zoom - b.zoom).abs() * 0.35).max((a.warmth - b.warmth).abs() * 0.5)
}

/// Makes move `id` keyframes and switches it off. The rest of the video stays as it was: they are
/// made from what the camera does with the move and without it.
pub fn take_to_keys(p: &mut Project, a: &Analysis, id: u32) -> Result<()> {
    let k = p.takes.iter().position(|t| t.id == id).context("no such take")?;
    p.takes[k].span().context("Nothing is left of this move.")?;
    let with = |on: bool| {
        let mut q = p.clone();
        q.light.preset = LightPreset::Off;
        q.takes[k].enabled = on;
        Timeline::build(&q, a)
    };
    let (was, rest) = (with(true)?, with(false)?);
    // What has to be added at a photo, and how much the picture shows there.
    let want = |f: f32| {
        let (a, b) = (was.asked(f), rest.without_keys(f));
        (Key { f, yaw: a.yaw - b.yaw, pitch: a.pitch - b.pitch, roll: a.roll - b.roll, zoom: (b.fov / a.fov).log2(), warmth: a.warmth, ..Default::default() }, a.fov)
    };
    let ((mut bends, mut cuts), more) = (was.corners(), rest.corners());
    bends.extend(more.0);
    cuts.extend(more.1);
    let last = (p.set.files.len() - 1) as f32;
    // Every picture of the video counts, where photos are shown for longer than one.
    let per = (crate::export::FPS as f32 / was.rate).ceil().clamp(1.0, 8.0);
    let at = (0..=(last * per) as usize).map(|k| k as f32 / per).collect();
    let keys = follow(&p.keys, at, bends, cuts, &want, 0.01, Ease::Through).context("Nothing of this move is seen, so it was left as it is.")?;

    // Its own speed goes to the Timing lane, unless a song makes that.
    if p.takes[k].enabled && p.takes[k].use_speed && !p.music.follow {
        let mut others = p.takes.clone();
        others[k].enabled = false;
        let lane = |f: f32| speed(&p.speed, own_speed(&p.takes, f), f) / own_speed(&others, f);
        let mut cuts = vec![];
        for t in p.takes.iter().filter(|t| t.enabled && t.use_speed) {
            cuts.extend(t.span().into_iter().flat_map(|(a, b)| [a, b]));
            cuts.extend(t.samples.windows(2).filter(|w| w[0].rate != w[1].rate).map(|w| w[1].f + t.adjust.shift));
        }
        // As keyframes that zoom by how much faster it goes.
        let usual = if p.speed.steps { Ease::Block } else { Ease::Smooth };
        let old: Vec<Key> = if p.speed.enabled { p.speed.points.iter().map(|q| Key { f: q.f, zoom: q.speed.log2(), ease: Some(q.ease.unwrap_or(usual)), ..Default::default() }).collect() } else { vec![] };
        let want = |f: f32| (Key { f, zoom: lane(f).log2(), ..Default::default() }, 80.0);
        if let Some(v) = follow(&old, (0..=last as usize).map(|k| k as f32).collect(), vec![], cuts, &want, 0.003, Ease::Linear) {
            p.speed.points = v.into_iter().map(|k| SpeedPoint { f: k.f, speed: k.zoom.exp2(), ease: k.ease.filter(|e| *e != usual) }).collect();
            p.speed.enabled = true;
        }
    }
    p.keys = keys;
    p.takes[k].enabled = false;
    Ok(())
}

/// Keyframes `old`, changed so that they give what is `want`ed at all these photos, within `near` of
/// it, with as few new ones as will do, each going on to the next as `ease` says. The way bends at
/// `bends` and may jump at `cuts`. None when the old ones do it already.
fn follow(old: &[Key], mut at: Vec<f32>, bends: Vec<f32>, cuts: Vec<f32>, want: &dyn Fn(f32) -> (Key, f32), near: f32, ease: Ease) -> Option<Vec<Key>> {
    let last = at.iter().copied().fold(0.0, f32::max);
    at.extend(old.iter().map(|k| k.f));
    at.extend(&bends);
    let (mut fixed, mut holds) = (bends, vec![]);
    // Where it jumps, one keyframe stays until just before and the next is there at once.
    for (a, b) in cuts.into_iter().flat_map(|c| [(c - 0.01, c), (c, c + 0.01)]) {
        let ((x, fov), (y, _)) = (want(a), want(b));
        if a > 0.0 && b < last && apart(&Key { yaw: x.yaw + short(y.yaw - x.yaw), roll: x.roll + short(y.roll - x.roll), ..y }, &x, fov) > near {
            holds.push(a);
            fixed.extend([a, b]);
            at.extend([a, b]);
        }
    }
    at.retain(|f| (0.0..=last).contains(f));
    at.sort_by(f32::total_cmp);
    at.dedup();
    let mut want: Vec<(Key, f32)> = at.iter().map(|f| want(*f)).collect();
    // Sideways and rolled it goes on from place to place, however often around.
    let (mut yaw, mut roll) = (0.0, 0.0);
    for (k, _) in &mut want {
        (yaw, roll) = (yaw + short(k.yaw - yaw), roll + short(k.roll - roll));
        (k.yaw, k.roll) = (yaw, roll);
    }

    // The part that has to change, with the ways between old keyframes that it touches.
    let other = |w: &(Key, f32)| {
        let k = key_at(old, w.0.f).unwrap_or_default();
        apart(&Key { yaw: k.yaw + short(w.0.yaw - k.yaw), roll: k.roll + short(w.0.roll - k.roll), ..w.0.clone() }, &k, w.1) > near * 0.1
    };
    let (from, to) = (want.iter().position(other)?, want.iter().rposition(other)?);
    let (from, to) = (from.saturating_sub(1), (to + 1).min(want.len() - 1));
    let mut before = old.iter().rposition(|k| k.f <= at[from]);
    let mut after = old.iter().position(|k| k.f >= at[to]);
    // Ways that glide through a keyframe bend with the ways beside them.
    let glides = |k: usize| old[k].ease == Some(Ease::Through);
    while let Some(k) = before.filter(|k| *k > 0 && glides(k - 1)) {
        before = Some(k - 1);
    }
    while let Some(k) = after.filter(|k| k + 1 < old.len() && glides(*k)) {
        after = Some(k + 1);
    }
    let spot = |k: Option<usize>, or: usize| k.and_then(|k| at.iter().position(|f| *f == old[k].f)).unwrap_or(or);
    let (from, to) = (spot(before, from), spot(after, to));

    // Keyframes at these places, and the old ones before and after.
    let hold = |i: usize| holds.contains(&at[i]);
    let keys = |keep: &[usize]| -> Vec<Key> {
        let mut v: Vec<Key> = old.iter().filter(|k| k.f < at[from]).cloned().collect();
        for (n, &i) in keep.iter().enumerate() {
            let mut k = want[i].0.clone();
            match keep.get(n + 1) {
                Some(&j) if !hold(i) => {
                    let way = want[j].0.yaw - k.yaw;
                    (k.ease, k.turns) = (Some(ease), ((way - short(way)) / 360.0).round() as i32);
                }
                Some(_) => k.ease = Some(Ease::Hold),
                // On from there it goes as it did.
                None => (k.ease, k.turns) = after.map_or((None, 0), |a| (old[a].ease, old[a].turns)),
            }
            v.push(k);
        }
        v.extend(old.iter().filter(|k| k.f > at[to]).cloned());
        v
    };
    let miss = |keys: &[Key], i: usize| key_at(keys, want[i].0.f).map_or(1.0, |k| apart(&k, &want[i].0, want[i].1));
    let mut keep: Vec<usize> = (from..=to).filter(|&i| i == from || i == to || fixed.contains(&at[i])).collect();
    // One more wherever it is furthest off, until it fits everywhere.
    loop {
        let all = keys(&keep);
        let worst = |w: &[usize]| (w[0] + 1..w[1]).map(|i| (miss(&all, i), i)).max_by(|a, b| a.0.total_cmp(&b.0)).filter(|m| m.0 > near).map(|m| m.1);
        let more: Vec<usize> = keep.windows(2).filter_map(worst).collect();
        if more.is_empty() {
            break;
        }
        keep.extend(more);
        keep.sort_unstable();
    }
    // Those it does without go again.
    let mut n = 1;
    while n + 1 < keep.len() {
        let mut less = keep.clone();
        less.remove(n);
        // Only the ways around it change.
        let all = keys(&less[n.saturating_sub(4)..(n + 4).min(less.len())]);
        let jumps = hold(keep[n]) || hold(keep[n - 1]);
        if !jumps && (less[n.saturating_sub(2)]..=less[(n + 1).min(less.len() - 1)]).all(|i| miss(&all, i) <= near) {
            (keep, n) = (less, n.saturating_sub(2).max(1));
        } else {
            n += 1;
        }
    }
    let mut all = keys(&keep);
    // The first counts for all photos before it, and the last for all after it.
    let still = |a: &Key, b: &Key| apart(a, b, 80.0) < 1e-4;
    if before.is_none() && all.len() > 1 && still(&all[0], &all[1]) {
        all.remove(0);
    }
    if after.is_none() && all.len() > 1 && still(&all[all.len() - 1], &all[all.len() - 2]) {
        all.pop();
    }
    for k in all.iter_mut().filter(|k| (at[from]..=at[to]).contains(&k.f)) {
        (k.yaw, k.roll) = (short(k.yaw), short(k.roll));
    }
    if let Some(k) = all.last_mut().filter(|_| after.is_none()) {
        (k.ease, k.turns) = (None, 0);
    }
    Some(all)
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
    fn the_camera_waits_where_the_aurora_was() {
        let (p, mut a) = crate::timeline::tests::project(400);
        // Green to the right and half way up, but not from photo 150 to 300, and not at first.
        let (x, y) = (28, 4);
        for i in (20..150).chain(300..400) {
            a.stats[i].cells[y * CELLS_X + x] = [20.0, 120.0, 20.0];
        }
        let v = aurora_path(&a, &Timeline::build(&p, &a).unwrap(), p.section, 80.0).unwrap();
        let there = ((x as f32 + 0.5) / CELLS_X as f32 - 0.5) * 360.0;
        for s in &v {
            assert!((s.yaw - there).abs() < 1.0 && s.pitch > 20.0, "photo {} looks at {} / {}, not at {there}", s.f, s.yaw, s.pitch);
        }
    }

    /// Fast photos and how far each is from the beat it is there for, in seconds.
    fn off_the_beat(p: &Project, a: &Analysis) -> Vec<(f32, f32)> {
        let tl = Timeline::build(p, a).unwrap();
        let fast = p.speed.points.iter().filter(|q| q.speed > 2.59 && q.f < tl.slots[tl.slots.len() - 1].pos() - 0.1);
        fast.map(|q| (q.f, tl.time_of(q.f) as f32)).map(|(f, t)| (f, p.music.beats.iter().map(|b| (b - t).abs()).fold(9.0, f32::min))).collect()
    }

    #[test]
    fn beats_stay_right_after_photos_that_were_left_out() {
        let (mut p, a) = crate::timeline::tests::project(900);
        p.music.beats = (0..60).map(|i| 0.2 + i as f32 * 0.6 + 0.13 * (i as f32 * 1.7).sin()).collect();
        let mut late = vec![];
        for from in 100..160 {
            // Three places, the last two close together.
            p.decisions = (from..from + 30).chain(from + 300..from + 320).chain(from + 326..from + 345).map(|i| (i, false)).collect();
            p.speed = Default::default();
            p.speed = speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).unwrap();
            assert!(p.speed.points.windows(2).all(|w| w[1].f > w[0].f), "goes forward");
            // The change to a photo beside a gap comes with that photo, so it may be a photo early or late.
            let gap = |f: f32| [from as f32, from as f32 + 300.0, from as f32 + 326.0].iter().any(|g| (g - 2.0..g + 32.0).contains(&f));
            late.extend(off_the_beat(&p, &a).into_iter().filter(|(f, off)| *off > 0.06 && !gap(*f)).map(|(f, off)| (from, f, off)));
        }
        assert!(late.is_empty(), "{} are off, such as {:?}", late.len(), &late[..late.len().min(6)]);
    }

    #[test]
    fn beats_stay_right_with_a_move_that_keeps_its_speed() {
        let (mut p, a) = crate::timeline::tests::project(900);
        p.music.beats = (0..120).map(|i| 0.2 + i as f32 * 0.5).collect();
        p.takes = vec![crate::timeline::tests::take(1, 200.0, 400.0, |_| 0.0, 0.5)];
        p.takes[0].use_speed = true;
        for pace in [Pace::Rate(30.0), Pace::Length(24.0)] {
            p.pace = pace;
            p.speed = Default::default();
            p.speed = speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).unwrap();
            // A slow photo in the move stands for twice as long as elsewhere.
            let late: Vec<_> = off_the_beat(&p, &a).into_iter().filter(|v| v.1 > 0.09).collect();
            assert!(late.is_empty(), "{pace:?}: {} are off, such as {:?}", late.len(), &late[..late.len().min(6)]);
            if let Pace::Length(l) = pace {
                assert!((Timeline::build(&p, &a).unwrap().duration() - l as f64).abs() < 0.1);
            }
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
