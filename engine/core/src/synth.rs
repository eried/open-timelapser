//! Generated 360 frames with known camera motion and light, for tests and demos.
//! No real photos are needed to check the engine.

use crate::jpeg::Rgb;
use crate::rot::{apply, dir_of, transpose, Pose, Span, V3};

#[derive(Clone)]
pub struct Scene {
    pub pose: Pose,
    /// Multiplies everything, like an exposure change.
    pub light: f32,
    /// Multiplies the sky only, like aurora.
    pub sky: f32,
    /// Bright spots on the ground: direction in degrees (yaw, pitch), radius in degrees.
    pub lamps: Vec<(f32, f32, f32)>,
    pub noise: f32,
    pub seed: u32,
}

impl Default for Scene {
    fn default() -> Self {
        Scene { pose: Pose::default(), light: 1.0, sky: 1.0, lamps: vec![], noise: 0.0, seed: 1 }
    }
}

fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65535.0
}

/// Smooth noise in 3D, so it has no seam or stretched poles on the sphere.
fn noise(p: V3) -> f32 {
    let f = p.map(f32::floor);
    let t = [0, 1, 2].map(|i| {
        let a = p[i] - f[i];
        a * a * (3.0 - 2.0 * a)
    });
    let mut s = 0.0;
    for c in 0..8 {
        let o = [c & 1, c >> 1 & 1, c >> 2 & 1];
        let w: f32 = (0..3).map(|i| if o[i] == 1 { t[i] } else { 1.0 - t[i] }).product();
        s += w * hash(f[0] as i32 + o[0], f[1] as i32 + o[1], f[2] as i32 + o[2]);
    }
    s
}

pub fn color(s: &Scene, d: V3) -> V3 {
    let n = |k: f32| noise(d.map(|v| v * k + 17.3));
    let mut c = if d[1] > 0.02 + 0.06 * (n(3.0) - 0.5) {
        let g = (20.0 + 40.0 * n(2.0)) * s.sky;
        [g * 0.4, g, g * 0.7]
    } else {
        let g = 30.0 + 60.0 * n(9.0) + 70.0 * n(37.0);
        [g, g * 0.9, g * 0.8]
    };
    for &(yaw, pitch, r) in &s.lamps {
        let (a, b) = (yaw.to_radians(), pitch.to_radians());
        let l = [b.cos() * a.sin(), b.sin(), b.cos() * a.cos()];
        let cos = (d[0] * l[0] + d[1] * l[1] + d[2] * l[2]).clamp(-1.0, 1.0);
        let k = 1.0 - (cos.acos().to_degrees() / r).min(1.0);
        c = c.map(|v| v + 255.0 * k);
    }
    c.map(|v| v * s.light)
}

pub fn frame(s: &Scene, w: usize, h: usize) -> Rgb {
    frame_through(s, Span::Sphere, w, h)
}

pub fn frame_through(s: &Scene, span: Span, w: usize, h: usize) -> Rgb {
    use rayon::prelude::*;
    let back = transpose(&s.pose.mat());
    let mut px = vec![0u8; w * h * 3];
    px.par_chunks_exact_mut(w * 3).enumerate().for_each(|(y, row)| {
        for (x, o) in row.chunks_exact_mut(3).enumerate() {
            let c = color(s, apply(&back, span.dir(x as f32, y as f32, w, h)));
            let g = if s.noise > 0.0 { (hash(x as i32, y as i32, s.seed as i32) - 0.5) * 2.0 * s.noise } else { 0.0 };
            for i in 0..3 {
                o[i] = (c[i] + g + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    });
    Rgb { w, h, px }
}

/// How far from the axis a made-up fisheye picture is lit, in degrees.
pub const FISH_EDGE: f32 = 100.0;

/// A world of smooth colours with black lines every 15 degrees of longitude and latitude.
pub fn grid_world(d: V3) -> [f32; 3] {
    let lon = d[0].atan2(d[2]).to_degrees();
    let lat = d[1].clamp(-1.0, 1.0).asin().to_degrees();
    let near = |a: f32| {
        let m = a.rem_euclid(15.0);
        m.min(15.0 - m)
    };
    // Longitude lines get wider towards the poles, so they stay about the same width. No
    // lines near the poles, where a line would cover everything.
    if lat.abs() < 80.0 && (near(lat) < 0.3 || near(lon) * lat.to_radians().cos() < 0.3) {
        return [0.0; 3];
    }
    let (a, b) = (lon.to_radians(), lat.to_radians());
    [150.0 + 80.0 * (3.0 * a).sin() * b.cos(), 150.0 + 80.0 * (2.0 * b + a).cos(), 150.0 + 70.0 * (a - 3.0 * b).sin()]
}

/// The grid world seen through both lenses of `rig` (pictures `size` square, black outside
/// `FISH_EDGE`), and the true 1920 x 960 picture of it.
pub fn fisheye_pair(rig: &crate::stitch::Rig, size: usize) -> ([Rgb; 2], Rgb) {
    use rayon::prelude::*;
    let lens = |l: &crate::stitch::Lens| {
        let mut px = vec![0u8; size * size * 3];
        px.par_chunks_exact_mut(size * 3).enumerate().for_each(|(y, row)| {
            for (x, o) in row.chunks_exact_mut(3).enumerate() {
                // 2 x 2 samples per pixel, so lines are smooth.
                let mut c = [0.0f32; 3];
                for (u, v) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    if let Some(d) = crate::stitch::from_lens(l, [x as f32 + u, y as f32 + v]).filter(|d| {
                        let axis = apply(&crate::rot::view(l.turn[0], l.turn[1], l.turn[2]), [0.0, 0.0, 1.0]);
                        (d[0] * axis[0] + d[1] * axis[1] + d[2] * axis[2]).clamp(-1.0, 1.0).acos().to_degrees() <= FISH_EDGE
                    }) {
                        let w = grid_world(d);
                        (0..3).for_each(|i| c[i] += w[i] * l.gain / 4.0);
                    }
                }
                (0..3).for_each(|i| o[i] = (c[i] + 0.5).clamp(0.0, 255.0) as u8);
            }
        });
        Rgb { w: size, h: size, px }
    };
    let (w, h) = (1920, 960);
    let mut px = vec![0u8; w * h * 3];
    px.par_chunks_exact_mut(w * 3).enumerate().for_each(|(y, row)| {
        for (x, o) in row.chunks_exact_mut(3).enumerate() {
            let c = grid_world(dir_of(x as f32, y as f32, w, h));
            (0..3).for_each(|i| o[i] = (c[i] + 0.5) as u8);
        }
    });
    ([lens(&rig.lenses[0]), lens(&rig.lenses[1])], Rgb { w, h, px })
}
