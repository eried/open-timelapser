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
    let a = v[2].clamp(-1.0, 1.0).acos();
    let s = v[0].hypot(v[1]);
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
    px.par_chunks_exact_mut(w * 3).enumerate().for_each(|(y, row)| {
        for (x, o) in row.chunks_exact_mut(3).enumerate() {
            let c = colour(rig, fish, crate::rot::dir_of(x as f32, y as f32, w, h));
            (0..3).for_each(|k| o[k] = (c[k] + 0.5).clamp(0.0, 255.0) as u8);
        }
    });
    Rgb { w, h, px }
}

/// Centre and radius of the lit disc of a fisheye picture (it is black outside).
pub fn find_circle(fish: &Rgb) -> (f32, f32, f32) {
    let (w, h) = (fish.w, fish.h);
    let lum = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        fish.px[i] as u32 + fish.px[i + 1] as u32 + fish.px[i + 2] as u32
    };
    // Lit is a little above the black outside, scaled to how bright the middle is.
    let mut middle: Vec<u32> = (h / 4..h * 3 / 4).step_by(4).flat_map(|y| (w / 4..w * 3 / 4).step_by(4).map(move |x| (x, y))).map(|(x, y)| lum(x, y)).collect();
    middle.sort_unstable();
    let t = (middle.get(middle.len() / 2).copied().unwrap_or(0) / 6).max(18);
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
    let reach = 97.5f32;
    let lens = |p: &Rgb, yaw: f32| {
        let (cx, cy, r) = find_circle(p);
        Lens { cx, cy, f: r / reach.to_radians(), k: 0.0, turn: [yaw, 0.0, 0.0], gain: 1.0, reach }
    };
    Rig { lenses: [lens(fish[0], 0.0), lens(fish[1], 180.0)], band: 3.0 }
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
