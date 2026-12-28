//! Looking at a whole night at once, and helpers that fill in part of an edit.

use crate::analyze::{LightPreset, CELLS_X, CELLS_Y};
use crate::catalog::SetInfo;
use crate::ingest::{self, Analysis};
use crate::jpeg::{self, Rgb};
use crate::project::{BeatMode, Ease, Key, Music, Pace, Project, Sample, SpeedPoint, SpeedTrack};
use crate::rot::{apply, Span};
use crate::timeline::{both, key_at, own_speed, short, speed, speed_between, steps, track_at, Timeline, STEPS};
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
    // Between slow (0) and fast (1), even to the eye.
    let mix = |k: f32| slow.ln() + (fast.ln() - slow.ln()) * k.clamp(0.0, 1.0);
    let loud = |t: f32| {
        let x = ((t + from) * 10.0).max(0.0);
        let at = |i: usize| m.loud.get(i.min(m.loud.len().max(1) - 1)).copied().unwrap_or(0.0);
        at(x as usize) + (at(x as usize + 1) - at(x as usize)) * x.fract()
    };
    let bent = |k: f32, by: f32| k.clamp(0.0, 1.0).powf((1.5 * by).exp2());
    if b.mode == BeatMode::Loud {
        if m.loud.len() < 20 {
            bail!("This song is too short to follow.");
        }
        let end = m.loud.len() as f32 * 0.1 - from;
        return Ok(shape(vec![], end, &|t| mix(bent(loud(t), -b.bend))));
    }
    let beats: Vec<f32> = m.beats.iter().skip(b.first as usize).step_by(b.every.max(1) as usize).map(|t| t - from).filter(|t| *t >= 0.0).collect();
    if beats.len() < 2 {
        bail!("No clear beat was found in this song. How the beats are found can be tuned below.");
    }
    if matches!(b.mode, BeatMode::Steps | BeatMode::Stairs) {
        let n = if b.mode == BeatMode::Steps { 2 } else { b.count.max(2) as usize };
        let level = |i: usize| {
            let i = if b.back { let i = i % (2 * n - 2); i.min(2 * n - 2 - i) } else { i % n };
            mix(i as f32 / (n - 1) as f32).exp()
        };
        return Ok(std::iter::once((0.0, level(0))).chain(beats.iter().enumerate().map(|(i, b)| (*b, level(i + 1)))).collect());
    }
    // To the next beat. After the last one, as long as before it.
    let gap = |i: usize| {
        let i = i.min(beats.len() - 2);
        (beats[i + 1] - beats[i]).max(0.01)
    };
    let top = |l: &[f32], t: f32| {
        let k = ((t + from) * crate::audio::DRAWN as f32) as usize;
        l[k.saturating_sub(1).min(l.len())..(k + 3).min(l.len())].iter().copied().reduce(f32::max)
    };
    let loudest = beats.iter().filter_map(|t| top(&m.wave, *t)).fold(1e-3, f32::max);
    let high: Vec<f32> = beats
        .iter()
        .map(|t| {
            // A soft hit in a quiet part stands out as much as a strong one in a loud part, so how
            // loud it really is counts too.
            let hit = top(&m.rise, *t).map_or(1.0, f32::sqrt).min(top(&m.wave, *t).map_or(1.0, |v| v / loudest));
            1.0 - if b.mode == BeatMode::Strong { 1.0 } else { b.strength } * (1.0 - hit)
        })
        .collect();
    // A kick is over soon, however far away the next beat is. A burst does not drag on in a pause.
    let fall = |i: usize| if b.mode == BeatMode::Pulse { 0.25 * b.burst / 0.7 } else { gap(i).min(1.5) * b.burst };
    // Where beats come close, each is shorter, so that they stay apart, unless they are to run together.
    let apart = |v: f32, gap: f32| if b.burst > 1.0 { v } else { v.min(gap * 0.35) };
    let rise = |i: usize| if i == 0 { b.rise } else { apart(b.rise, gap(i - 1)) };
    let hold = |i: usize| apart(b.hold, gap(i));
    // How fast the beat `i` alone makes it at `t`.
    let burst = |i: usize, t: f32| {
        let x = t - beats[i];
        high[i] * if x < 0.0 { smooth(1.0 + x / rise(i).max(1e-3)) } else { 1.0 - smooth(bent((x - hold(i)) / fall(i).max(1e-3), -b.bend)) }
    };
    // Bursts that reach into each other add nothing, the faster one counts.
    let bursts = |t: f32| {
        let i = beats.partition_point(|b| *b <= t);
        (i.saturating_sub(8)..(i + 4).min(beats.len())).map(|i| burst(i, t)).fold(0.0, f32::max)
    };
    // Beats a second around each beat, and the slowest and quickest of them.
    let quick: Vec<f32> = (0..beats.len()).map(|i| {
        let (a, z) = (i.saturating_sub(1), (i + 1).min(beats.len() - 1));
        ((z - a) as f32 / (beats[z] - beats[a]).max(0.01)).ln()
    }).collect();
    let (least, most) = quick.iter().fold((f32::MAX, f32::MIN), |(a, z), v| (a.min(*v), z.max(*v)));
    let base = |t: f32| b.lift * loud(t);
    let over = |low: f32, k: f32| low + (1.0 - low) * k;
    // Where between two beats: the one before and the share of the way to the next.
    let place = |t: f32| {
        let i = beats.partition_point(|b| *b <= t);
        if i == 0 { (None, (t / beats[0].max(0.01)).clamp(0.0, 1.0)) } else { (Some(i - 1), ((t - beats[i - 1]) / gap(i - 1)).clamp(0.0, 1.0)) }
    };
    let next = |i: Option<usize>| i.map_or(0, |i| i + 1).min(beats.len() - 1);
    let want = |t: f32| match b.mode {
        BeatMode::Stop => mix(1.0 - bursts(t)),
        BeatMode::Build => {
            let (i, y) = place(t);
            // Let go of within the time it stays fast, and not at once, which looks like a fault.
            let gone = i.map_or(0.0, |i| high[i] * (1.0 - smooth((t - beats[i]) / b.hold.max(0.03))));
            let up = if t > beats[beats.len() - 1] { 0.0 } else { high[next(i)] * bent(y, 0.7 + b.bend) };
            mix(over(base(t), up.max(gone)))
        }
        BeatMode::Wave => {
            let (i, y) = place(t);
            let h = |i: usize| high[i];
            let (a, z) = (i.map_or(0.0, h), h(next(i)));
            mix(over(base(t), if y < 0.5 { a * (1.0 - smooth(bent(y * 2.0, -b.bend))) } else { z * smooth(bent(y * 2.0 - 1.0, b.bend)) }))
        }
        BeatMode::Tempo => {
            let (i, y) = place(t);
            let q = quick[i.unwrap_or(0)] + (quick[next(i)] - quick[i.unwrap_or(0)]) * y;
            // A steady song goes along in the middle.
            let k = if most - least < 0.15 { 0.5 } else { (q - least) / (most - least) };
            mix(over(base(t), bent(k, -b.bend)))
        }
        _ => mix(over(base(t), bursts(t))),
    };
    let last = beats.len() - 1;
    let end = beats[last] + b.hold + fall(last).max(b.rise) + 0.1;
    // Corners are looked at exactly, or a short burst would fall between two looks.
    let corners = (0..beats.len()).flat_map(|i| {
        let t = beats[i];
        let (up, on, down) = (rise(i), hold(i), fall(i));
        [t - up, t - up * 0.5, t, t + on, t + on + down * 0.1, t + on + down]
    });
    // The beat itself, and what is just before it where the speed is let go of at once.
    Ok(shape(corners.collect(), end, &want))
}

fn smooth(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// As few points as follow a speed over time closely. `want` gives its logarithm. From one point of
/// the lane to the next the speed changes evenly from photo to photo, and so not from second to
/// second: a fast stretch uses its photos up at once. Over time it is one over the speed that goes
/// in a straight line.
fn shape(mut at: Vec<f32>, end: f32, want: &dyn Fn(f32) -> f32) -> Vec<(f32, f32)> {
    at.extend((0..=(end.max(0.1) * 40.0) as usize).map(|i| i as f32 / 40.0));
    at.retain(|t| *t >= 0.0 && *t <= end.max(0.1));
    at.sort_by(f32::total_cmp);
    at.dedup_by(|a, b| *a - *b < 0.004);
    let v: Vec<f32> = at.iter().map(|t| want(*t)).collect();
    let mut keep = vec![false; at.len()];
    (keep[0], keep[at.len() - 1]) = (true, true);
    let mut left = vec![(0, at.len() - 1)];
    while let Some((a, b)) = left.pop() {
        let (from, to) = ((-v[a]).exp(), (-v[b]).exp());
        let off = |i: usize| (v[i] + (from + (to - from) * (at[i] - at[a]) / (at[b] - at[a])).ln()).abs();
        if let Some(i) = (a + 1..b).max_by(|i, j| off(*i).total_cmp(&off(*j))).filter(|i| off(*i) > 0.08) {
            keep[i] = true;
            left.extend([(a, i), (i, b)]);
        }
    }
    (0..at.len()).filter(|i| keep[*i]).map(|i| (at[i], v[i].exp())).collect()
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
    let blocks = matches!(p.music.beat.mode, BeatMode::Steps | BeatMode::Stairs);
    let n = tl.slots.len();
    let place = |u: f32| {
        let i = (u.max(0.0) as usize).min(n - 1);
        let (a, b) = (tl.slots[i].pos(), tl.slots[(i + 1).min(n - 1)].pos());
        if i == n - 1 { a } else { a + (b - a) * (u - i as f32).max(0.0) }
    };
    let track = |points| SpeedTrack { enabled: true, steps: blocks, points };
    let ease = if blocks { Ease::Block } else { Ease::Linear };
    // Where photos are left out for good, the next one shown stands far from the last.
    let gaps: Vec<usize> = (0..n - 1).filter(|i| tl.slots[i + 1].pos() - tl.slots[*i].pos() > 1.5).collect();
    let point = |f: f32, speed: f32| SpeedPoint { f, speed, ease: (!blocks).then_some(Ease::Linear) };
    // What moves add to the lane, for each step of the photos shown.
    let at_step = steps(&tl.slots);
    let own: Vec<f32> = at_step.iter().map(|f| own_speed(&p.takes, *f)).collect();
    const H: f32 = 1.0 / STEPS as f32;
    // Where the step begins that `u` lies in.
    let begins = |u: f32| (u * STEPS as f32).floor() * H;
    let fastest = own.iter().fold(1.0f32, |a, v| a.max(*v));
    // How long the photos from `u` to `v` are shown, each step at the speed where it begins.
    let shown = |t: &SpeedTrack, u: f32, v: f32| {
        (((u * STEPS as f32) as usize)..(v * STEPS as f32).ceil() as usize)
            .map(|j| {
                let (x, k) = (j as f32 * H, j.min(own.len() - 1));
                ((x + H).min(v) - x.max(u)) / speed(t, own[k], at_step[k])
            })
            .sum::<f32>()
    };
    // Counted in photos shown. How the speed goes between two points depends only on them.
    let walk = |rate: f32| -> Vec<SpeedPoint> {
        let mut out = vec![point(place(0.0), marks[0].1)];
        let mut near = vec![point(0.0, marks[0].1)];
        let (mut u, mut t) = (0.0f32, 0.0f32);
        let last = (n - 1) as f32;
        for &(at, to) in &marks[1..] {
            if at - t < 0.003 {
                continue;
            }
            // Back to where the step `u` lies in begins, which may be several points ago.
            near = near.split_off(near.partition_point(|q| q.f <= begins(u)).saturating_sub(1).min(near.len().saturating_sub(2)));
            let want = (at - t) * rate;
            let now = near[near.len() - 1].speed;
            let (mut lo, mut hi) = (u, u + want * now.max(to) * fastest * 1.05 + 1.0);
            // This is asked for more often than anything else, so it is worked out in short: all
            // but the step `u` lies in are between the last point and the new one.
            let (from, end) = ((u, now, now.ln()), to.ln());
            let first = track_at(&track(near.clone()), begins(u));
            let in_line = |v: f32| {
                let mut sum = 0.0;
                for j in (u * STEPS as f32) as usize..(v * STEPS as f32).ceil() as usize {
                    let x = j as f32 * H;
                    let lane = if x < u { first } else { speed_between(ease, from, (v, end), x) };
                    sum += ((x + H).min(v) - x.max(u)) / both(lane, own[j.min(own.len() - 1)]);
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
            let tail = out[out.partition_point(|q| q.f <= place(begins(u))).saturating_sub(1).min(out.len().saturating_sub(2))..].to_vec();
            let takes = |v: f32| shown(&track([&tail[..], &across(v)[..], &[point(place(v), to)]].concat()), u, v);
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
            // Two changes within one step can't both be shown.
            if v - u < 0.005 {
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
    let all = |t: &SpeedTrack| at_step.iter().zip(&own).map(|(f, own)| 1.0 / speed(t, *own, *f).max(0.01) as f64).sum::<f64>() as f32 * H;
    let total = |rate: f32| all(&track(walk(rate)));
    let rate = match p.pace {
        Pace::Rate(r) => r,
        Pace::Length(l) => {
            // The photos a second depend on the curve, and the curve on them.
            let mut far = 0.0;
            for (i, m) in marks.iter().enumerate().filter(|m| m.1 .0 < l) {
                let next = marks.get(i + 1).map_or((l, m.1), |n| *n);
                far += (next.0.min(l) - m.0) * if blocks { m.1 } else { (m.1 * next.1).sqrt() };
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
            while hi - lo > lo * 3e-4 {
                let mut ways = vec![(lo, hi)];
                for k in 0..3 {
                    let (a, b) = ways[k];
                    let mid = (a + b) * 0.5;
                    ways.extend([(a, mid), (mid, b)]);
                }
                let longer: Vec<bool> = ways.par_iter().map(|(a, b)| lasts((a + b) * 0.5) > l).collect();
                let mut k = 0;
                while k < ways.len() && hi - lo > lo * 3e-4 {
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
    let rate = (0..3).fold(rate, |r, _| able(r));
    let made = track(walk(rate));
    let Pace::Length(l) = p.pace else { return Ok(made) };
    // The speed changes step by step, so with short bursts no number of photos a second may
    // give the length exactly. The rest would shift every beat a little, so the last second takes it.
    let left = l * rate - all(&made);
    if left.abs() < 0.002 * rate || left.abs() > 0.4 * rate {
        return Ok(made);
    }
    let (mut from, mut sum) = (own.len() - 1, 0.0);
    while from > 0 && sum < rate {
        sum += H / speed(&made, own[from], at_step[from]);
        from -= 1;
    }
    let from = at_step[from];
    let bent = |k: f32| SpeedTrack { points: made.points.iter().map(|q| if q.f > from { SpeedPoint { speed: q.speed * k, ..q.clone() } } else { q.clone() }).collect(), ..made.clone() };
    let (mut lo, mut hi) = (0.3f32, 3.0f32);
    for _ in 0..16 {
        let mid = (lo * hi).sqrt();
        if all(&bent(mid)) > l * rate { lo = mid } else { hi = mid }
    }
    Ok(bent((lo * hi).sqrt()))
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
    // Keyframes count only the photos that are shown.
    let even = |v: Vec<f32>| v.into_iter().map(|f| was.even(f)).collect::<Vec<_>>();
    let at = (0..=(was.even(last) * per) as usize).map(|k| k as f32 / per).collect();
    let old: Vec<Key> = p.keys.iter().map(|k| Key { f: was.even(k.f), ..k.clone() }).collect();
    let in_even = |g: f32| {
        let (k, fov) = want(was.uneven(g));
        (Key { f: g, ..k }, fov)
    };
    let mut keys = follow(&old, at, even(bends), even(cuts), &in_even, 0.01, Ease::Through).context("Nothing of this move is seen, so it was left as it is.")?;
    keys.iter_mut().for_each(|k| k.f = was.uneven(k.f));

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

    /// Short and sharp, so all that is fast is on a beat.
    fn sharp() -> Beat {
        Beat { slow: 0.44, fast: 2.6, hold: 0.0, ..Default::default() }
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
        p.music.beat = sharp();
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
        p.music.beat = sharp();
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
            for mode in [BeatMode::Rush, BeatMode::Steps, BeatMode::Loud, BeatMode::Pulse, BeatMode::Strong, BeatMode::Stop, BeatMode::Build, BeatMode::Wave, BeatMode::Stairs, BeatMode::Tempo] {
                for (every, first, early) in [(1, 0, 0.0), (4, 2, 0.1)] {
                    p.pace = pace;
                    p.speed = Default::default();
                    p.music.beat = Beat { mode, every, first, early, ..sharp() };
                    p.speed = speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).unwrap();
                    let pts = &p.speed.points;
                    let what = format!("{mode:?} {pace:?} every {every}");
                    // An even beat asks for no change of pace.
                    assert!(pts.len() > if mode == BeatMode::Tempo { 1 } else { 5 }, "{what}: {}", pts.len());
                    assert_eq!(p.speed.steps, matches!(mode, BeatMode::Steps | BeatMode::Stairs));
                    assert!(pts.windows(2).all(|w| w[1].f > w[0].f), "{what} goes forward");
                    let tl = Timeline::build(&p, &a).unwrap();
                    // The last second may give way a little for the length.
                    let end = tl.photo_at(tl.duration() - 1.2);
                    assert!(pts.iter().all(|q| q.f > end || (0.4..2.7).contains(&q.speed)), "{what} stays in its range");
                    if let Pace::Length(l) = pace {
                        assert!((tl.duration() - l as f64).abs() < 0.05, "{what} lasts {}", tl.duration());
                    }
                    // These are fast between the beats.
                    if matches!(mode, BeatMode::Loud | BeatMode::Stop | BeatMode::Tempo) {
                        continue;
                    }
                    let mut seen = 0;
                    let begun = std::time::Instant::now();
                    let _ = speed_to_music(&p, &tl);
                    assert!(begun.elapsed().as_millis() < 5000, "{what} took {:?}", begun.elapsed());
                    for q in pts.iter().filter(|q| q.speed > 2.59 && !(98.9..130.1).contains(&q.f) && q.f < 898.9 && tl.time_of(q.f) < tl.duration() - 1.1) {
                        let t = tl.time_of(q.f) as f32 + early;
                        let off = p.music.beats.iter().skip(first as usize).step_by(every as usize).map(|b| (b - t).abs()).fold(9.0, f32::min);
                        assert!(off < 0.02, "{what}: {off:.3} s off at {t:.2} s");
                        seen += 1;
                    }
                    assert!(seen >= 3, "{what}: {seen}");
                }
            }
        }
        // Strong hits are faster than soft ones.
        p.pace = Pace::Rate(30.0);
        p.music.beat = Beat { mode: BeatMode::Strong, every: 2, ..sharp() };
        p.music.rise = (0..2000).map(|i| if i / 20 % 2 == 0 { 1.0 } else { 0.1 }).collect();
        let speeds: Vec<f32> = speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).unwrap().points.iter().map(|q| q.speed).filter(|v| *v > 0.5).collect();
        assert!(speeds.iter().any(|v| *v > 2.5) && speeds.iter().any(|v| *v < 1.0), "{speeds:?}");
        // Both stand out as much from what is around them, but one is louder.
        p.music.rise = vec![1.0; 2000];
        p.music.wave = (0..2000).map(|i| if i / 20 % 2 == 0 { 0.8 } else { 0.1 }).collect();
        let speeds: Vec<f32> = speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).unwrap().points.iter().map(|q| q.speed).filter(|v| *v > 0.5).collect();
        assert!(speeds.iter().any(|v| *v > 2.5) && speeds.iter().any(|v| *v < 1.0), "{speeds:?}");
        p.music.beats.clear();
        p.music.beat.mode = BeatMode::Pulse;
        assert!(speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).is_err());
    }

    /// Photos a second at a moment of the video, over the normal number.
    fn seen(tl: &Timeline, t: f64) -> f32 {
        (tl.photo_at(t + 0.02) - tl.photo_at(t - 0.02)) / 0.04 / tl.rate
    }

    #[test]
    fn a_short_burst_is_as_fast_and_as_long_as_asked_for() {
        let (mut p, a) = crate::timeline::tests::project(9000);
        p.music.beats = (0..60).map(|i| 0.5 + i as f32).collect();
        let b = Beat { slow: 2.0, fast: 20.0, rise: 0.05, hold: 0.15, burst: 0.3, ..Default::default() };
        p.music.beat = b.clone();
        let go = |p: &mut Project| {
            p.speed = Default::default();
            p.speed = speed_to_music(p, &Timeline::build(p, &a).unwrap()).unwrap();
            Timeline::build(p, &a).unwrap()
        };
        let tl = go(&mut p);
        for k in 1..8 {
            let t = 0.5 + k as f64;
            let v = [-0.15, 0.04, 0.12, 0.6].map(|d| seen(&tl, t + d));
            assert!(v[0] < 2.3 && v[1] > 17.0 && v[2] > 17.0 && v[3] < 2.3, "around {t} s: {v:?}");
        }
        // Most of the way down at first, or at the end.
        let half = |bend: f32, p: &mut Project| {
            p.music.beat = Beat { bend, burst: 0.6, ..b.clone() };
            seen(&go(p), 3.5 + 0.15 + 0.3)
        };
        let (soon, even, late) = (half(1.0, &mut p), half(0.0, &mut p), half(-1.0, &mut p));
        assert!(soon < even * 0.7 && late > even * 1.3, "{soon} {even} {late}");
        // Quick beats stay apart too.
        p.music.beat = b.clone();
        let far = std::mem::replace(&mut p.music.beats, (0..200).map(|i| 0.5 + i as f32 * 0.25).collect());
        let tl = go(&mut p);
        for k in 4..16 {
            let t = 0.5 + k as f64 * 0.25;
            assert!(seen(&tl, t + 0.04) > 15.0 && seen(&tl, t + 0.18) < 4.0, "at {t} s: {} {}", seen(&tl, t + 0.04), seen(&tl, t + 0.18));
        }
        p.music.beats = far;
        // Longer than to the next beat, it never calms down.
        p.music.beat = Beat { burst: 2.5, ..b.clone() };
        let tl = go(&mut p);
        assert!((0..20).all(|k| seen(&tl, 3.5 + k as f64 * 0.05) > 5.0));
    }

    #[test]
    fn a_song_that_grows_carries_the_speed_along() {
        let (mut p, a) = crate::timeline::tests::project(9000);
        // Slow beats and then quick ones, and louder all the time.
        p.music.beats = (0..10).map(|i| i as f32).chain((0..40).map(|i| 10.0 + i as f32 * 0.25)).collect();
        p.music.loud = (0..200).map(|i| i as f32 / 200.0).collect();
        let speed = |b: Beat, p: &mut Project, t: f64| {
            (p.music.beat, p.speed) = (b, Default::default());
            p.speed = speed_to_music(p, &Timeline::build(p, &a).unwrap()).unwrap();
            seen(&Timeline::build(p, &a).unwrap(), t)
        };
        let b = Beat { slow: 2.0, fast: 20.0, burst: 0.2, ..Default::default() };
        let t = Beat { mode: BeatMode::Tempo, ..b.clone() };
        assert!(speed(t.clone(), &mut p, 5.5) < 2.2 && speed(t, &mut p, 14.0) > 18.0);
        let calm = |lift: f32, t: f64, p: &mut Project| speed(Beat { lift, ..b.clone() }, p, t);
        assert!(calm(0.0, 8.8, &mut p) < 2.2 && calm(1.0, 8.8, &mut p) > calm(1.0, 2.8, &mut p) * 1.7);
        // Six steps up and the same way down.
        let s = Beat { mode: BeatMode::Stairs, count: 6, back: true, ..b.clone() };
        let v: Vec<f32> = (0..10).map(|k| speed(s.clone(), &mut p, k as f64 + 0.5)).collect();
        assert!(v[..5].windows(2).all(|w| w[1] > w[0] * 1.2) && v[4] > 18.0 && v[5..].windows(2).all(|w| w[1] < w[0]), "{v:?}");
    }

    /// Slow photos are shown for longer than a burst takes, and must not swallow it.
    #[test]
    fn bursts_stay_on_their_beats_with_few_photos_and_a_chosen_length() {
        let (mut p, a) = crate::timeline::tests::project(1232);
        p.pace = Pace::Length(30.0);
        // Closer and closer, then a pause, then quick ones.
        p.music.beats = (0..36).map(|i| 9.6 * (1.0 - 0.93f32.powi(i))).chain((0..90).map(|i| 15.3 + i as f32 * 0.234)).collect();
        for (strength, burst) in [(0.0, 0.3), (1.0, 0.5), (0.0, 0.9)] {
            p.music.beat = Beat { slow: 2.0, fast: 20.0, rise: 0.03, hold: 0.13, bend: 0.5, burst, strength, ..Default::default() };
            p.speed = Default::default();
            p.speed = speed_to_music(&p, &Timeline::build(&p, &a).unwrap()).unwrap();
            let tl = Timeline::build(&p, &a).unwrap();
            assert!((tl.duration() - 30.0).abs() < 0.05, "{}", tl.duration());
            for b in p.music.beats.iter().map(|b| *b as f64).filter(|b| *b < 5.0 || (15.0..28.0).contains(b)) {
                assert!(seen(&tl, b + 0.045) > 14.0 && seen(&tl, b - 0.055) < 14.0, "{burst} at {b} s: {} then {}", seen(&tl, b - 0.055), seen(&tl, b + 0.045));
            }
        }
    }
}
