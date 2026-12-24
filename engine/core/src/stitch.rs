//! Two back-to-back fisheye pictures joined into one 360 picture.
//!
//! Each lens looks along its own +z, turned by `turn` (yaw, pitch, roll as in `rot::view`).
//! A direction at angle θ from the lens axis lands at radius `f·θ·(1 + k·θ²)` from the centre
//! (an equidistant fisheye with one bending term), with up in the world up in the picture.
//! Where both lenses see a direction, they are blended over the last `band` degrees before
//! each lens's `reach`.

use crate::jpeg::Rgb;
use crate::rot::{apply, transpose, view, V3};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lens {
    /// Centre of the fisheye circle, in pixels (pixel i spans i..i+1).
    pub cx: f32,
    pub cy: f32,
    /// Pixels per radian.
    pub f: f32,
    /// Bending: radius grows by `1 + k·θ²`.
    pub k: f32,
    /// Yaw, pitch, roll in degrees.
    pub turn: [f32; 3],
    /// Brightness factor.
    pub gain: f32,
    /// Widest angle from the axis that is used, in degrees.
    pub reach: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rig {
    pub lenses: [Lens; 2],
    /// Blend width in degrees.
    pub band: f32,
}

/// Where `dir` lands on the lens picture, and its angle from the axis in degrees.
pub fn to_lens(l: &Lens, dir: V3) -> Option<([f32; 2], f32)> {
    let v = apply(&transpose(&turn(l)), dir);
    let s = v[0].hypot(v[1]);
    let a = s.atan2(v[2]);
    let r = l.f * a * (1.0 + l.k * a * a);
    let p = if s < 1e-9 { [l.cx, l.cy] } else { [l.cx + r * v[0] / s, l.cy - r * v[1] / s] };
    (p[0].is_finite() && p[1].is_finite()).then_some((p, a.to_degrees()))
}

fn turn(l: &Lens) -> crate::rot::M3 {
    view(l.turn[0], l.turn[1], l.turn[2])
}

/// The direction seen at point `p` of the lens picture.
pub fn from_lens(l: &Lens, p: [f32; 2]) -> Option<V3> {
    let (dx, dy) = (p[0] - l.cx, p[1] - l.cy);
    let r = dx.hypot(dy);
    // Solve f·a·(1 + k·a²) = r for the angle a.
    let mut a = r / l.f;
    for _ in 0..20 {
        let g = l.f * a * (1.0 + l.k * a * a) - r;
        let slope = l.f * (1.0 + 3.0 * l.k * a * a);
        if slope.abs() < 1e-6 {
            return None;
        }
        a -= g / slope;
    }
    if !(0.0..=std::f32::consts::PI).contains(&a) || (l.f * a * (1.0 + l.k * a * a) - r).abs() > 0.01 {
        return None;
    }
    let v = if r < 1e-9 { [0.0, 0.0, 1.0] } else { [a.sin() * dx / r, -a.sin() * dy / r, a.cos()] };
    Some(apply(&turn(l), v))
}

/// Bilinear colour at a point (pixel i spans i..i+1), edges held.
fn sample(p: &Rgb, at: [f32; 2]) -> [f32; 3] {
    let (u, v) = ((at[0] - 0.5).clamp(0.0, (p.w - 1) as f32), (at[1] - 0.5).clamp(0.0, (p.h - 1) as f32));
    let (x0, y0) = (u as usize, v as usize);
    let (x1, y1) = ((x0 + 1).min(p.w - 1), (y0 + 1).min(p.h - 1));
    let (fx, fy) = (u - x0 as f32, v - y0 as f32);
    let px = |x: usize, y: usize, c: usize| p.px[(y * p.w + x) * 3 + c] as f32;
    std::array::from_fn(|c| {
        let top = px(x0, y0, c) * (1.0 - fx) + px(x1, y0, c) * fx;
        let bottom = px(x0, y1, c) * (1.0 - fx) + px(x1, y1, c) * fx;
        top * (1.0 - fy) + bottom * fy
    })
}

/// The colour of one direction: both lenses blended near their edges, gains applied.
pub fn colour(rig: &Rig, fish: [&Rgb; 2], d: V3) -> [f32; 3] {
    let mut sum = [0.0f32; 3];
    let mut total = 0.0;
    let mut nearest = (f32::MAX, 0usize, [0.0f32; 2]);
    for (i, l) in rig.lenses.iter().enumerate() {
        let Some((p, a)) = to_lens(l, d) else { continue };
        if a < nearest.0 {
            nearest = (a, i, p);
        }
        let inside = p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= fish[i].w as f32 && p[1] <= fish[i].h as f32;
        let w = if inside { ((l.reach - a) / rig.band.max(0.01)).clamp(0.0, 1.0) } else { 0.0 };
        if w > 0.0 {
            let c = sample(fish[i], p);
            (0..3).for_each(|k| sum[k] += c[k] * l.gain * w);
            total += w;
        }
    }
    if total > 0.0 {
        return sum.map(|v| v / total);
    }
    let (_, i, p) = nearest;
    sample(fish[i], p).map(|v| v * rig.lenses[i].gain)
}

pub fn stitch_cpu(rig: &Rig, fish: [&Rgb; 2], w: usize, h: usize) -> Rgb {
    use rayon::prelude::*;
    let mut px = vec![0u8; w * h * 3];
    // Half the processor at most: fitting runs while the preview plays.
    pool().install(|| {
        px.par_chunks_exact_mut(w * 3).enumerate().for_each(|(y, row)| {
            for (x, o) in row.chunks_exact_mut(3).enumerate() {
                let c = colour(rig, fish, crate::rot::dir_of(x as f32, y as f32, w, h));
                (0..3).for_each(|k| o[k] = (c[k] + 0.5).clamp(0.0, 255.0) as u8);
            }
        })
    });
    Rgb { w, h, px }
}

fn pool() -> &'static rayon::ThreadPool {
    static P: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(2, |n| n.get());
        rayon::ThreadPoolBuilder::new().num_threads((n / 2).max(1)).thread_name(|i| format!("stitch fit {i}")).build().expect("threads")
    })
}

/// Centre and radius of the lit disc of a fisheye picture (it is black outside).
pub fn find_circle(fish: &Rgb) -> (f32, f32, f32) {
    let (w, h) = (fish.w, fish.h);
    let lum = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        fish.px[i] as u32 + fish.px[i + 1] as u32 + fish.px[i + 2] as u32
    };
    // Lit is a little above the black outside, scaled to how bright the middle is. In the flat
    // colours meant for grading, that black is a grey.
    let mut middle: Vec<u32> = (h / 4..h * 3 / 4).step_by(4).flat_map(|y| (w / 4..w * 3 / 4).step_by(4).map(move |x| (x, y))).map(|(x, y)| lum(x, y)).collect();
    middle.sort_unstable();
    let black = [(2, 2), (w - 3, 2), (2, h - 3), (w - 3, h - 3)].map(|(x, y)| lum(x, y)).into_iter().min().unwrap_or(0);
    let t = black + (middle.get(middle.len() / 2).copied().unwrap_or(0).saturating_sub(black) / 6).max(18);
    let mut pts = Vec::new();
    for y in 0..h {
        if let (Some(a), Some(b)) = ((0..w).find(|&x| lum(x, y) > t), (0..w).rev().find(|&x| lum(x, y) > t)) {
            // A disc cut by the picture's edge has no edge of its own there.
            if a > 0 {
                pts.push((a as f64 + 0.5, y as f64 + 0.5));
            }
            if b + 1 < w {
                pts.push((b as f64 + 0.5, y as f64 + 0.5));
            }
        }
    }
    for x in 0..w {
        if let (Some(a), Some(b)) = ((0..h).find(|&y| lum(x, y) > t), (0..h).rev().find(|&y| lum(x, y) > t)) {
            if a > 0 {
                pts.push((x as f64 + 0.5, a as f64 + 0.5));
            }
            if b + 1 < h {
                pts.push((x as f64 + 0.5, b as f64 + 0.5));
            }
        }
    }
    let fallback = (w as f32 / 2.0, h as f32 / 2.0, w.min(h) as f32 * 0.49);
    let mut c = match circle_through(&pts) {
        Some(c) => c,
        None => return fallback,
    };
    // Twice more without the points that are far off, such as dark patches inside.
    for _ in 0..2 {
        pts.retain(|&(x, y)| ((x - c.0).hypot(y - c.1) - c.2).abs() < 2.0);
        match circle_through(&pts) {
            Some(n) => c = n,
            None => break,
        }
    }
    let (cx, cy, r) = (c.0 as f32, c.1 as f32, c.2 as f32);
    if !r.is_finite() || r < w.min(h) as f32 * 0.25 || (cx - w as f32 / 2.0).abs() > w as f32 * 0.1 || (cy - h as f32 / 2.0).abs() > h as f32 * 0.1 {
        return fallback;
    }
    (cx, cy, r)
}

/// The circle closest to the points, by least squares on x² + y² + Dx + Ey + F = 0.
fn circle_through(pts: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    if pts.len() < 8 {
        return None;
    }
    let (mut a, mut b) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
    for &(x, y) in pts {
        let row = [x, y, 1.0];
        let rhs = -(x * x + y * y);
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] += row[i] * row[j];
            }
            b[i] += row[i] * rhs;
        }
    }
    let det = |m: [[f64; 3]; 3]| m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let d = det(a);
    if d.abs() < 1e-12 {
        return None;
    }
    let solve = |k: usize| {
        let mut m = a;
        (0..3).for_each(|i| m[i][k] = b[i]);
        det(m) / d
    };
    let (dd, ee, ff) = (solve(0), solve(1), solve(2));
    let (cx, cy) = (-dd / 2.0, -ee / 2.0);
    let r2 = cx * cx + cy * cy - ff;
    (r2 > 0.0).then(|| (cx, cy, r2.sqrt()))
}

/// A first guess from the pictures alone: circles found, lens 1 facing back.
pub fn seed(fish: [&Rgb; 2]) -> Rig {
    let reach = 95.0f32;
    let lens = |p: &Rgb, yaw: f32| {
        let (cx, cy, r) = find_circle(p);
        Lens { cx, cy, f: r / reach.to_radians(), k: 0.0, turn: [yaw, 0.0, 0.0], gain: 1.0, reach }
    };
    Rig { lenses: [lens(fish[0], 0.0), lens(fish[1], 180.0)], band: 3.0 }
}

/// The values of a rig that are looked for. The centres stay where the lit circles are: moving one
/// looks almost the same as turning the lens a little, so fitting both only drifts. Where the whole
/// is evened to the cover, the brightness of the first lens makes no difference.
fn sought(even: bool) -> impl Iterator<Item = usize> {
    (0..16).filter(move |i| i % 8 > 1 && !(even && *i == 7))
}

/// Damped Gauss-Newton over the values `nudge` changes, on picture `level`.
fn refine(mut best: Rig, work: &[([Rgb; 2], [Rgb; 3])], level: usize, even: bool, nudge: &dyn Fn(&mut Rig, usize, f32), stop: &AtomicBool) -> Rig {
    let which: Vec<usize> = sought(even).collect();
    let probe = [0.0, 0.0, 0.002, 0.002, 0.05, 0.05, 0.05, 0.01];
    let residual = |r: &Rig| -> Vec<f32> {
        work.iter()
            .flat_map(|(f, p)| {
                let want = &p[level];
                unlike(&stitch_cpu(r, [&f[0], &f[1]], want.w, want.h), want, even)
            })
            .collect()
    };
    let cost = |r: &[f32]| r.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
    let mut now = residual(&best);
    let mut c = cost(&now);
    let mut damp = 1e-3;
    for _ in 0..12 {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let cols: Vec<Vec<f32>> = which
            .iter()
            .map(|&i| {
                let mut r = best;
                nudge(&mut r, i, probe[i % 8]);
                residual(&r).iter().zip(&now).map(|(a, b)| (a - b) / probe[i % 8]).collect()
            })
            .collect();
        let n = which.len();
        let mut a = vec![vec![0.0f64; n]; n];
        let mut g = vec![0.0f64; n];
        for i in 0..n {
            for j in i..n {
                a[i][j] = cols[i].iter().zip(&cols[j]).map(|(x, y)| *x as f64 * *y as f64).sum();
                a[j][i] = a[i][j];
            }
            g[i] = cols[i].iter().zip(&now).map(|(x, y)| *x as f64 * *y as f64).sum();
        }
        let mut moved = false;
        for _ in 0..6 {
            let mut m = a.clone();
            (0..n).for_each(|i| m[i][i] *= 1.0 + damp);
            let Some(step) = solve(m, g.iter().map(|v| -v).collect()) else { break };
            let mut r = best;
            for (k, &i) in which.iter().enumerate() {
                nudge(&mut r, i, step[k] as f32);
            }
            let next = residual(&r);
            let nc = cost(&next);
            if nc < c {
                (best, now, c, moved) = (r, next, nc, true);
                damp = (damp / 3.0).max(1e-7);
                break;
            }
            damp *= 4.0;
        }
        if !moved {
            break;
        }
    }
    best
}

/// Solves m·x = b by elimination with row swaps.
fn solve(mut m: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| m[i][c].abs().total_cmp(&m[j][c].abs()))?;
        if m[p][c].abs() < 1e-12 {
            return None;
        }
        m.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let k = m[r][c] / m[c][c];
            for j in c..n {
                m[r][j] -= k * m[c][j];
            }
            b[r] -= k * b[c];
        }
    }
    let mut x = vec![0.0; n];
    for c in (0..n).rev() {
        x[c] = (b[c] - (c + 1..n).map(|j| m[c][j] * x[j]).sum::<f64>()) / m[c][c];
    }
    Some(x)
}

/// Fisheyes shrunk to about 960 px across (by the returned factor), with the camera's picture
/// at 240, 480 and 960 px wide.
type Work = Vec<([Rgb; 2], [Rgb; 3])>;

fn prepare(frames: &[([Rgb; 2], Rgb)]) -> (f32, Work) {
    let k = frames.first().map_or(1.0, |f| (960.0 / f.0[0].w as f32).min(1.0));
    let small = |p: &Rgb| p.resize((p.w as f32 * k).round() as usize, (p.h as f32 * k).round() as usize);
    (k, frames.iter().map(|(f, p)| ([small(&f[0]), small(&f[1])], [p.resize(240, 120), p.resize(480, 240), p.resize(960, 480)])).collect())
}

fn scaled(r: &Rig, by: f32) -> Rig {
    let mut r = *r;
    for l in &mut r.lenses {
        (l.cx, l.cy, l.f) = (l.cx * by, l.cy * by, l.f * by);
    }
    r
}

/// What is left between two pictures. With `even`, once each colour of the first has been given the
/// brightness and contrast it has in the second: a clip may be in the flat colours meant for
/// grading, and its cover not. Then only the shapes in them can be compared.
fn unlike(got: &Rgb, want: &Rgb, even: bool) -> Vec<f32> {
    if !even {
        return got.px.iter().zip(&want.px).map(|(a, b)| *a as f32 - *b as f32).collect();
    }
    let n = (got.px.len() / 3).max(1) as f64;
    let to: [(f32, f32); 3] = std::array::from_fn(|c| {
        let (mut g, mut w, mut gg, mut gw) = (0u64, 0u64, 0u64, 0u64);
        for (a, b) in got.px.iter().skip(c).step_by(3).zip(want.px.iter().skip(c).step_by(3)) {
            let (a, b) = (*a as u64, *b as u64);
            (g, w, gg, gw) = (g + a, w + b, gg + a * a, gw + a * b);
        }
        let (g, w, gg, gw) = (g as f64 / n, w as f64 / n, gg as f64 / n, gw as f64 / n);
        let k = if gg - g * g > 1e-3 { ((gw - g * w) / (gg - g * g)).clamp(0.25, 4.0) } else { 1.0 };
        (k as f32, (w - k * g) as f32)
    });
    got.px.iter().zip(&want.px).enumerate().map(|(i, (a, b))| *a as f32 * to[i % 3].0 + to[i % 3].1 - *b as f32).collect()
}

/// How far our stitch is from the camera's pictures, on average per value, each way.
fn scores<const N: usize>(work: &Work, r: &Rig, level: usize, even: [bool; N]) -> [f64; N] {
    let mut sum = [0.0; N];
    for (f, p) in work {
        let got = stitch_cpu(r, [&f[0], &f[1]], p[level].w, p[level].h);
        for (s, even) in sum.iter_mut().zip(even) {
            *s += unlike(&got, &p[level], even).iter().map(|v| v.abs() as f64).sum::<f64>() / got.px.len() as f64;
        }
    }
    sum
}
/// As they are, and evened.
const BOTH: [bool; 2] = [false, true];
/// Evened, the colours of a clip have to come this much closer to be taken for flat ones.
const FLATTER: f64 = 0.5;

/// How far the stitch with these lens values is from the camera's own pictures.
pub fn off(r: &Rig, frames: &[([Rgb; 2], Rgb)]) -> f64 {
    let (k, work) = prepare(frames);
    scores(&work, &scaled(r, k), 1, [true])[0]
}

/// Whether the lit circles lie where these lens values have them, as with the same camera. Each
/// one's lenses sit a little differently.
pub fn same_lenses(r: &Rig, fish: [&Rgb; 2]) -> bool {
    r.lenses.iter().zip(fish).all(|(l, p)| {
        let (x, y, _) = find_circle(p);
        (x - l.cx).hypot(y - l.cy) < p.w as f32 * 0.003
    })
}

/// The rig turned as a whole by `w` (view to world), as the camera standing differently.
fn turned(r: &Rig, w: &crate::rot::M3) -> Rig {
    let mut r = *r;
    for l in &mut r.lenses {
        l.turn = crate::rot::angles(&crate::rot::mul(w, &turn(l)));
    }
    r
}

/// Below this spread of brightness (0 to 1) a picture is too flat to say how the camera stood.
/// A dark night preview with a few lit windows has about 0.045.
const FLAT: f32 = 0.01;

/// How much the values of a picture vary: their standard deviation, 0 to 1.
pub fn spread(p: &Rgb) -> f32 {
    let n = p.px.len().max(1) as f64;
    let mean = p.px.iter().map(|v| *v as f64).sum::<f64>() / n;
    ((p.px.iter().map(|v| (*v as f64 - mean).powi(2)).sum::<f64>() / n).sqrt() / 255.0) as f32
}

/// `base` turned as a whole from `w` to where it scores lowest: small turns about each axis, in
/// ever smaller steps. With `zoom` the focal length both lenses share is found along with it; a
/// wrong one would bend the turn.
fn settle(base: &Rig, w: crate::rot::M3, zoom: bool, score: &dyn Fn(&Rig) -> f64) -> (Rig, crate::rot::M3) {
    let at = |w: &crate::rot::M3, z: f32| {
        let mut r = turned(base, w);
        r.lenses.iter_mut().for_each(|l| l.f *= z);
        r
    };
    let (mut w, mut z) = (w, 1.0f32);
    let mut now = score(&at(&w, z));
    for halving in 0..10 {
        let step = 16.0 * 0.5f32.powi(halving);
        for _ in 0..12 {
            let mut better = false;
            for axis in 0..if zoom { 4 } else { 3 } {
                for by in [step, -step] {
                    let mut a = [0.0; 4];
                    a[axis] = by;
                    // A step of 1 degree goes with one of 0.5% in focal length.
                    let next = (crate::rot::mul(&view(a[0], a[1], a[2]), &w), z * (1.0 + a[3] * 0.005));
                    let s = score(&at(&next.0, next.1));
                    if s < now {
                        (now, w, z, better) = (s, next.0, next.1, true);
                        break;
                    }
                }
            }
            if !better {
                break;
            }
        }
    }
    (at(&w, z), w)
}

/// Lens values borrowed from another clip of the same camera, turned as a whole to match this
/// clip's own picture: the lens shapes and how they sit on the camera stay, how the camera
/// stood is found. For clips too dark to fit the lenses on.
/// Once `stop` is set it returns soon, with values not worth keeping.
pub fn level(borrowed: Rig, frames: &[([Rgb; 2], Rgb)], stop: &AtomicBool) -> Rig {
    // With next to nothing to see, every way round looks the same: keep the borrowed stance.
    if frames.iter().all(|(_, p)| spread(&p.resize(480, 240)) < FLAT) {
        return borrowed;
    }
    let (k, work) = prepare(frames);
    let score = |r: &Rig, even: bool| if stop.load(Ordering::Relaxed) { f64::INFINITY } else { scores(&work, r, 1, [even])[0] };
    let rough = |r: &Rig| if stop.load(Ordering::Relaxed) { [f64::INFINITY; 2] } else { scores(&work, r, 0, BOTH) };
    let base = scaled(&borrowed, k);
    let at = |w: &crate::rot::M3| turned(&base, w);
    // Every way round, 45 degrees apart; another stance only when it is clearly better.
    let still = view(0.0, 0.0, 0.0);
    let mut best = rough(&at(&still)).map(|s| (s, still));
    let keep = best.map(|b| b.0 * 0.9);
    for pitch in [-90.0, -45.0, 0.0, 45.0, 90.0] {
        for yaw in (0..8).map(|i| i as f32 * 45.0) {
            for roll in (0..8).map(|i| i as f32 * 45.0) {
                let w = view(yaw, pitch, roll);
                let s = rough(&at(&w));
                for i in 0..2 {
                    if s[i] < best[i].0.min(keep[i]) {
                        best[i] = (s[i], w);
                    }
                }
            }
        }
    }
    let [plain, flat] = BOTH.map(|even| {
        let (r, w) = settle(&base, best[even as usize].1, false, &|r| score(r, even));
        (score(&r, even), w)
    });
    let w = if flat.0 < plain.0 * FLATTER { flat.1 } else { plain.1 };
    let mut r = turned(&borrowed, &w);
    for l in &mut r.lenses {
        l.turn = l.turn.map(|a| (a + 180.0).rem_euclid(360.0) - 180.0);
    }
    r
}

/// Lens values that make our stitch of each pair of fisheyes look like the camera's own
/// stitched picture of it. Once `stop` is set it returns soon, with values not worth keeping.
pub fn fit(seed: Rig, frames: &[([Rgb; 2], Rgb)], stop: &AtomicBool) -> Rig {
    if frames.is_empty() {
        return seed;
    }
    // Fisheyes about 960 px across; lens values are scaled to match and back at the end.
    let (k, work) = prepare(frames);
    let score = |r: &Rig, even: bool| if stop.load(Ordering::Relaxed) { f64::INFINITY } else { scores(&work, r, 1, [even])[0] };
    let start = scaled(&seed, k);
    // Which way lens 1's picture is turned against lens 0's, and how the camera stood: upright
    // first, then lying down or facing up or down.
    let mut rough = Vec::new();
    for pitch in [0.0, 45.0, -45.0, 90.0, -90.0] {
        for (yaw, roll) in (0..64).map(|i| ((i / 8) as f32 * 45.0, (i % 8) as f32 * 45.0)) {
            for apart in [0.0, 90.0, 180.0, 270.0] {
                let mut r = start;
                r.lenses[0].turn = [0.0; 3];
                r.lenses[1].turn = [180.0, 0.0, apart];
                let r = turned(&r, &view(yaw, pitch, roll));
                rough.push((if stop.load(Ordering::Relaxed) { [f64::INFINITY; 2] } else { scores(&work, &r, 0, BOTH) }, r));
            }
        }
    }
    // The likeliest few, each with the whole camera turned to where it matches best and
    // its focal length with it.
    let settled = |even: bool, few: usize| {
        let mut all: Vec<(f64, Rig)> = rough.iter().map(|(s, r)| (s[even as usize], *r)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut low, mut best) = (f64::INFINITY, start);
        for (_, r) in all.into_iter().take(few) {
            let (r, _) = settle(&r, view(0.0, 0.0, 0.0), true, &|r| score(r, even));
            let s = score(&r, even);
            if s < low {
                (low, best) = (s, r);
            }
        }
        (low, best)
    };
    let (low, mut best) = settled(false, 6);
    let even = settled(true, 2).0 < low * FLATTER;
    if even {
        best = settled(true, 6).1;
    }
    // Then each value in turn, in ever smaller steps.
    let first_steps = [8.0, 8.0, 0.02, 0.02, 1.0, 1.0, 1.0, 0.1];
    let nudge = |r: &mut Rig, i: usize, by: f32| {
        let l = &mut r.lenses[i / 8];
        match i % 8 {
            0 => l.cx += by,
            1 => l.cy += by,
            2 => l.f *= 1.0 + by,
            3 => l.k += by,
            // About the world's axes, which stay apart whichever way the lens faces.
            4..=6 => {
                let mut a = [0.0; 3];
                a[i % 8 - 4] = by;
                l.turn = crate::rot::angles(&crate::rot::mul(&view(a[0], a[1], a[2]), &turn(l)));
            }
            _ => l.gain *= 1.0 + by,
        }
    };
    let mut now = score(&best, even);
    for halving in 0..7 {
        let scale = 0.5f32.powi(halving);
        for _ in 0..8 {
            let mut better = false;
            for i in sought(even) {
                let step = first_steps[i % 8] * scale;
                for by in [step, -step] {
                    let mut r = best;
                    nudge(&mut r, i, by);
                    let s = score(&r, even);
                    if s < now {
                        (now, best, better) = (s, r, true);
                        break;
                    }
                }
            }
            if !better {
                break;
            }
        }
    }
    // Last, all values together by least squares on the sharper pictures.
    best = refine(best, &work, 2, even, &nudge, stop);
    // Lens 0 keeps its brightness; lens 1 is evened to it.
    let g = best.lenses[0].gain;
    best.lenses[0].gain = 1.0;
    best.lenses[1].gain /= g;
    for l in &mut best.lenses {
        l.turn = l.turn.map(|a| (a + 180.0).rem_euclid(360.0) - 180.0);
    }
    scaled(&best, 1.0 / k)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rot::dir_of;

    /// A rig like the camera's but a little off everywhere, for 1024 px pictures.
    pub fn true_rig() -> Rig {
        let lens = |cx, cy, turn| Lens { cx, cy, f: 262.0, k: 0.02, turn, gain: 1.0, reach: 97.5 };
        Rig { lenses: [lens(519.0, 508.0, [0.0, 0.0, 0.0]), lens(505.0, 515.0, [181.0, 0.0, 0.8])], band: 3.0 }
    }

    fn dark(p: &Rgb, x: usize, y: usize) -> bool {
        let i = (y * p.w + x) * 3;
        (p.px[i] as u32 + p.px[i + 1] as u32 + p.px[i + 2] as u32) < 120
    }

    /// Degrees between two lens turns.
    fn apart(a: &Lens, b: &Lens) -> f32 {
        let (m, n) = (turn(a), turn(b));
        let tr: f32 = (0..3).map(|i| (0..3).map(|k| m[k][i] * n[k][i]).sum::<f32>()).sum();
        ((tr - 1.0) / 2.0).clamp(-1.0, 1.0).acos().to_degrees()
    }

    fn check_fit(truth: Rig, render: Rig) -> Rig {
        let (fish, preview) = crate::synth::fisheye_pair(&render, 1024);
        let got = fit(seed([&fish[0], &fish[1]]), &[(fish, preview)], &AtomicBool::new(false));
        for (g, t) in got.lenses.iter().zip(truth.lenses) {
            assert!((g.cx - t.cx).abs() < 2.0 && (g.cy - t.cy).abs() < 2.0, "centre {} {} vs {} {}", g.cx, g.cy, t.cx, t.cy);
            assert!(apart(g, &t) < 0.2, "turn {:?} vs {:?}: {} deg", g.turn, t.turn, apart(g, &t));
        }
        got
    }

    #[test]
    fn fit_recovers_the_lenses() {
        let _lock = crate::test_lock::heavy();
        let t = true_rig();
        let got = check_fit(t, t);
        assert_eq!(got.lenses[0].gain, 1.0);
        assert!((got.lenses[1].gain - 1.0).abs() < 0.03, "{}", got.lenses[1].gain);
    }

    #[test]
    fn fit_evens_the_gain() {
        let _lock = crate::test_lock::heavy();
        let t = true_rig();
        let mut dim = t;
        dim.lenses[1].gain = 0.8;
        let got = check_fit(t, dim);
        assert_eq!(got.lenses[0].gain, 1.0);
        assert!((got.lenses[1].gain - 1.25).abs() < 0.03 * 1.25, "{}", got.lenses[1].gain);
        // Across the seam (left and right of the picture's middle) brightness matches the world.
        let (fish, truth) = crate::synth::fisheye_pair(&dim, 1024);
        let p = stitch_cpu(&got, [&fish[0], &fish[1]], 1920, 960);
        for mid in [480usize, 1440] {
            let (mut diff, mut n) = (0.0f64, 0.0f64);
            for y in 200..760 {
                for x in mid - 40..mid + 40 {
                    let i = (y * 1920 + x) * 3;
                    diff += (0..3).map(|c| p.px[i + c] as f64 - truth.px[i + c] as f64).sum::<f64>();
                    n += 3.0;
                }
            }
            assert!((diff / n).abs() < 2.0, "seam at {mid} off by {}", diff / n);
        }
    }

    /// A rig turned as a whole, as a camera standing differently would be.
    pub fn tilted(r: Rig, by: [f32; 3]) -> Rig {
        let w = view(by[0], by[1], by[2]);
        let mut r = r;
        for l in &mut r.lenses {
            l.turn = crate::rot::angles(&crate::rot::mul(&w, &turn(l)));
        }
        r
    }

    /// A clip in the flat colours of a log profile, dark parts lifted and bright ones held back, with
    /// its cover in ordinary ones.
    fn graded(rig: &Rig) -> [([Rgb; 2], Rgb); 1] {
        let (mut fish, preview) = crate::synth::fisheye_pair(rig, 1024);
        for v in fish.iter_mut().flat_map(|p| p.px.iter_mut()) {
            *v = (40.0 + 170.0 * (1.0 + *v as f32 / 255.0 * 30.0).ln() / 31f32.ln()) as u8;
        }
        [(fish, preview)]
    }

    #[test]
    fn a_clip_in_flat_colours_is_lined_up_on_a_cover_in_ordinary_ones() {
        let _lock = crate::test_lock::heavy();
        let t = true_rig();
        let seen = graded(&t);
        let got = fit(seed([&seen[0].0[0], &seen[0].0[1]]), &seen, &AtomicBool::new(false));
        for (g, t) in got.lenses.iter().zip(t.lenses) {
            assert!(apart(g, &t) < 0.3, "turn {:?} vs {:?}: {} deg", g.turn, t.turn, apart(g, &t));
        }
    }

    #[test]
    fn level_finds_how_the_camera_stood_in_flat_colours_too() {
        let _lock = crate::test_lock::heavy();
        let t = tilted(true_rig(), [25.0, -35.0, 10.0]);
        let got = level(true_rig(), &graded(&t), &AtomicBool::new(false));
        for (g, t) in got.lenses.iter().zip(t.lenses) {
            assert!(apart(g, &t) < 0.5, "turn {:?} vs {:?}: {} deg", g.turn, t.turn, apart(g, &t));
        }
    }

    #[test]
    fn another_camera_is_told_by_where_its_lenses_sit() {
        let r = true_rig();
        let (fish, _) = crate::synth::fisheye_pair(&r, 1024);
        assert!(same_lenses(&r, [&fish[0], &fish[1]]));
        let mut other = r;
        other.lenses[1].cx += 8.0;
        assert!(!same_lenses(&other, [&fish[0], &fish[1]]));
    }

    #[test]
    fn level_finds_how_the_camera_stood() {
        let _lock = crate::test_lock::heavy();
        let borrowed = true_rig();
        for by in [[0.0, 0.0, 90.0], [25.0, -35.0, 10.0]] {
            let t = tilted(borrowed, by);
            let (fish, truth) = crate::synth::fisheye_pair(&t, 1024);
            let want = truth.resize(480, 240);
            let diff = |r: &Rig| {
                let got = stitch_cpu(r, [&fish[0], &fish[1]], 480, 240);
                got.px.iter().zip(&want.px).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / got.px.len() as f32
            };
            let got = level(borrowed, &[(fish.clone(), truth.clone())], &AtomicBool::new(false));
            assert!(diff(&borrowed) > 20.0, "{by:?} {}", diff(&borrowed));
            // As close as the true rig, give or take resampling.
            assert!(diff(&got) < diff(&t) + 1.0, "{by:?} {} {} {got:?}", diff(&got), diff(&t));
            // Only the turn changes: the lens shape stays as borrowed.
            for (a, b) in got.lenses.iter().zip(&borrowed.lenses) {
                assert_eq!((a.cx, a.cy, a.f, a.k, a.gain), (b.cx, b.cy, b.f, b.k, b.gain));
            }
        }
    }

    #[test]
    fn level_keeps_the_borrowed_stance_on_a_flat_picture() {
        let _lock = crate::test_lock::heavy();
        let borrowed = true_rig();
        let (mut fish, mut cover) = crate::synth::fisheye_pair(&borrowed, 1024);
        // A starless night: all but black, with only noise in it.
        for p in fish.iter_mut().chain([&mut cover]) {
            p.px.iter_mut().enumerate().for_each(|(i, v)| *v = 2 + (i * 7919 % 3) as u8);
        }
        assert_eq!(level(borrowed, &[(fish, cover)], &AtomicBool::new(false)), borrowed);
    }

    #[test]
    fn fit_finds_a_quarter_turned_lens() {
        let _lock = crate::test_lock::heavy();
        let mut t = true_rig();
        t.lenses[0].turn = [0.0, 0.0, 90.0];
        t.lenses[1].turn = [181.0, 0.0, 90.8];
        check_fit(t, t);
    }

    #[test]
    fn fit_finds_a_camera_that_was_not_upright() {
        let _lock = crate::test_lock::heavy();
        for by in [[0.0, 90.0, 0.0], [0.0, 0.0, 90.0], [-130.0, 20.0, -110.0]] {
            let t = tilted(true_rig(), by);
            let (fish, truth) = crate::synth::fisheye_pair(&t, 1024);
            let want = truth.resize(960, 480);
            let diff = |r: &Rig| {
                let got = stitch_cpu(r, [&fish[0], &fish[1]], 960, 480);
                got.px.iter().zip(&want.px).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / got.px.len() as f32
            };
            let got = fit(seed([&fish[0], &fish[1]]), &[(fish.clone(), truth.clone())], &AtomicBool::new(false));
            for (g, t) in got.lenses.iter().zip(&t.lenses) {
                assert!(apart(g, t) < 0.5, "{by:?} turn {:?} vs {:?}: {} deg", g.turn, t.turn, apart(g, t));
            }
            // As close as when the camera stands upright (5.3; the true lenses give 2.1 to 2.4).
            assert!(diff(&got) < 6.5, "{by:?} {}", diff(&got));
        }
    }

    #[test]
    fn grid_comes_back_within_a_pixel() {
        let rig = true_rig();
        let (fish, truth) = crate::synth::fisheye_pair(&rig, 1024);
        let got = stitch_cpu(&rig, [&fish[0], &fish[1]], 1920, 960);
        let (mut lines, mut missed) = (0, 0);
        // Away from the poles, where a 1 px line is many degrees wide.
        for y in 60..900 {
            for x in 1..1919 {
                if dark(&truth, x, y) {
                    lines += 1;
                    if !(y - 1..=y + 1).any(|v| (x - 1..=x + 1).any(|u| dark(&got, u, v))) {
                        missed += 1;
                    }
                }
            }
        }
        assert!(lines > 20_000, "{lines}");
        assert!(missed * 200 < lines, "{missed} of {lines} line pixels are more than 1 px off");
        // And the stitch has no lines the world does not have.
        let extra = (60..900).flat_map(|y| (1..1919).map(move |x| (x, y))).filter(|&(x, y)| dark(&got, x, y) && !(y - 1..=y + 1).any(|v| (x - 1..=x + 1).any(|u| dark(&truth, u, v)))).count();
        assert!(extra * 200 < lines, "{extra} stray dark pixels");
    }

    #[test]
    fn poles_have_no_holes() {
        let rig = true_rig();
        let (fish, _) = crate::synth::fisheye_pair(&rig, 1024);
        let got = stitch_cpu(&rig, [&fish[0], &fish[1]], 1920, 960);
        for y in (0..5).chain(955..960) {
            for x in 0..1920 {
                let i = (y * 1920 + x) * 3;
                assert!(got.px[i..i + 3] != [0, 0, 0], "black at {x},{y}");
            }
        }
    }

    #[test]
    fn a_point_goes_to_the_lens_and_back() {
        let l = true_rig().lenses[1];
        for (x, y) in [(10.0, 480.0), (960.0, 100.0), (1500.0, 700.0)] {
            let d = dir_of(x, y, 1920, 960);
            if let Some((p, _)) = to_lens(&l, d) {
                let back = from_lens(&l, p).unwrap();
                let dot: f32 = (0..3).map(|i| back[i] * d[i]).sum();
                assert!(dot > 0.99999, "{x},{y}: {dot}");
            }
        }
        // Straight down the axis lands on the centre.
        let axis = apply(&view(l.turn[0], l.turn[1], l.turn[2]), [0.0, 0.0, 1.0]);
        let (p, a) = to_lens(&l, axis).unwrap();
        assert!((p[0] - l.cx).abs() < 0.01 && (p[1] - l.cy).abs() < 0.01 && a < 0.01);
    }

    #[test]
    fn circle_is_found() {
        let rig = true_rig();
        let (fish, _) = crate::synth::fisheye_pair(&rig, 1024);
        let edge = crate::synth::FISH_EDGE.to_radians();
        for (p, l) in fish.iter().zip(rig.lenses) {
            let (cx, cy, r) = find_circle(p);
            let want = l.f * edge * (1.0 + l.k * edge * edge);
            assert!((cx - l.cx).abs() < 1.0 && (cy - l.cy).abs() < 1.0 && (r - want).abs() < 1.0, "{cx} {cy} {r} vs {} {} {want}", l.cx, l.cy);
        }
        let s = seed([&fish[0], &fish[1]]);
        assert_eq!(s.lenses[1].turn, [180.0, 0.0, 0.0]);
        assert!((s.lenses[0].cx - 519.0).abs() < 1.0);
    }
}
