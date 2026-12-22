//! Directions and rotations. x right, y up, z forward. Angles are degrees at the edges.
//!
//! A `Pose` says how the camera was turned: a thing in direction `w` in the reference
//! frame shows up in direction `pose.mat() * w` in this frame.

use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub type V3 = [f32; 3];
pub type M3 = [V3; 3];
pub const IDENT: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Rotation vector in degrees: turning about x is pitch, y is yaw, z is roll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Pose {
    pub fn new(x: f32, y: f32, z: f32) -> Self {
        Pose { x, y, z }
    }
    pub fn mat(&self) -> M3 {
        from_vec([self.x.to_radians(), self.y.to_radians(), self.z.to_radians()])
    }
    pub fn of(m: &M3) -> Self {
        let v = to_vec(m);
        Pose::new(v[0].to_degrees(), v[1].to_degrees(), v[2].to_degrees())
    }
    pub fn scale(&self, k: f32) -> Self {
        Pose::new(self.x * k, self.y * k, self.z * k)
    }
    pub fn arr(&self) -> V3 {
        [self.x, self.y, self.z]
    }
    /// Angle between two poses in degrees.
    pub fn distance(&self, o: &Pose) -> f32 {
        let v = to_vec(&mul(&self.mat(), &transpose(&o.mat())));
        (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().to_degrees()
    }
}

pub fn from_vec(v: V3) -> M3 {
    let a = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if a < 1e-9 {
        return IDENT;
    }
    let (s, c) = a.sin_cos();
    let [x, y, z] = [v[0] / a, v[1] / a, v[2] / a];
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

pub fn to_vec(m: &M3) -> V3 {
    let w = [m[2][1] - m[1][2], m[0][2] - m[2][0], m[1][0] - m[0][1]];
    let s = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt() * 0.5;
    let c = (m[0][0] + m[1][1] + m[2][2] - 1.0) * 0.5;
    let a = s.atan2(c);
    if s < 1e-7 {
        if c > 0.0 {
            return [w[0] * 0.5, w[1] * 0.5, w[2] * 0.5];
        }
        // Half a turn: read the axis from the diagonal.
        let d = |i: usize| ((m[i][i] + 1.0) * 0.5).max(0.0).sqrt() * PI;
        let (x, y, z) = (d(0), d(1), d(2));
        return [x, if m[0][1] < 0.0 { -y } else { y }, if m[0][2] < 0.0 { -z } else { z }];
    }
    let k = a / (2.0 * s);
    [w[0] * k, w[1] * k, w[2] * k]
}

pub fn mul(a: &M3, b: &M3) -> M3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    r
}

pub fn transpose(a: &M3) -> M3 {
    [[a[0][0], a[1][0], a[2][0]], [a[0][1], a[1][1], a[2][1]], [a[0][2], a[1][2], a[2][2]]]
}

#[inline]
/// How far up or down a view may turn. Past straight up it goes on over the top and comes down
/// upside down, twice around at most.
pub fn tilt(pitch: f32) -> f32 {
    pitch.clamp(-720.0, 720.0)
}

/// How sideways movement on the screen turns the view: faster near straight up and down, and
/// the other way around while upside down.
pub fn sideways(pitch: f32) -> f32 {
    let c = pitch.to_radians().cos();
    if c < 0.0 { c.min(-0.25) } else { c.max(0.25) }
}

pub fn apply(m: &M3, v: V3) -> V3 {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// View rotation: where the output camera looks, as a matrix from view to world.
pub fn view(yaw: f32, pitch: f32, roll: f32) -> M3 {
    let y = from_vec([0.0, yaw.to_radians(), 0.0]);
    let p = from_vec([-pitch.to_radians(), 0.0, 0.0]);
    let r = from_vec([0.0, 0.0, -roll.to_radians()]);
    mul(&mul(&y, &p), &r)
}

/// Yaw, pitch and roll in degrees of a view rotation, the reverse of `view`.
pub fn angles(m: &M3) -> [f32; 3] {
    // The third column is where the view looks; the second row says how it is rolled.
    let pitch = m[1][2].atan2(m[1][0].hypot(m[1][1]));
    if m[1][0].hypot(m[1][1]) < 1e-6 {
        // Straight up or down, where yaw and roll turn the same way: all of it is yaw.
        return [(-m[2][0]).atan2(m[0][0]).to_degrees(), pitch.to_degrees(), 0.0];
    }
    [m[0][2].atan2(m[2][2]).to_degrees(), pitch.to_degrees(), (-m[1][0]).atan2(m[1][1]).to_degrees()]
}

/// Pixel centre to direction in a 360 picture.
#[inline]
pub fn dir_of(x: f32, y: f32, w: usize, h: usize) -> V3 {
    let lon = ((x + 0.5) / w as f32 - 0.5) * 2.0 * PI;
    let lat = (0.5 - (y + 0.5) / h as f32) * PI;
    let c = lat.cos();
    [c * lon.sin(), lat.sin(), c * lon.cos()]
}

/// Direction to pixel position (pixel centres at whole numbers).
#[inline]
pub fn pixel_of(d: V3, w: usize, h: usize) -> (f32, f32) {
    let lon = d[0].atan2(d[2]);
    let lat = d[1].clamp(-1.0, 1.0).asin();
    ((lon / (2.0 * PI) + 0.5) * w as f32 - 0.5, (0.5 - lat / PI) * h as f32 - 0.5)
}

/// What part of the world a photo shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Span {
    /// All around: a 360 picture.
    #[default]
    Sphere,
    /// A plain photo, straight ahead. Half its width and height at distance 1.
    Window { x: f32, y: f32 },
}

impl Span {
    /// A plain photo of `w` by `h` that sees `fov` degrees along its longer side.
    pub fn window(fov: f32, w: u32, h: u32) -> Span {
        let (t, w, h) = ((fov.to_radians() * 0.5).tan(), w.max(1) as f32, h.max(1) as f32);
        Span::Window { x: t * (w / h).min(1.0), y: t * (h / w).min(1.0) }
    }

    /// Pixel centre to direction.
    #[inline]
    pub fn dir(&self, x: f32, y: f32, w: usize, h: usize) -> V3 {
        match *self {
            Span::Sphere => dir_of(x, y, w, h),
            Span::Window { x: a, y: b } => {
                let d = [((x + 0.5) / w as f32 * 2.0 - 1.0) * a, (1.0 - (y + 0.5) / h as f32 * 2.0) * b, 1.0];
                let n = (d[0] * d[0] + d[1] * d[1] + 1.0).sqrt();
                d.map(|v| v / n)
            }
        }
    }

    /// Direction to pixel position. Far outside the picture for what a plain photo cannot see.
    #[inline]
    pub fn pixel(&self, d: V3, w: usize, h: usize) -> (f32, f32) {
        match *self {
            Span::Sphere => pixel_of(d, w, h),
            Span::Window { x: a, y: b } => {
                if d[2] < 1e-3 {
                    return (-1e6, -1e6);
                }
                ((d[0] / d[2] / a + 1.0) * 0.5 * w as f32 - 0.5, (1.0 - d[1] / d[2] / b) * 0.5 * h as f32 - 0.5)
            }
        }
    }

    /// Whether a pixel position is on the picture, with a little room for sampling.
    #[inline]
    pub fn sees(&self, x: f32, y: f32, w: usize, h: usize) -> bool {
        *self == Span::Sphere || (x >= 1.0 && y >= 1.0 && x <= w as f32 - 2.0 && y <= h as f32 - 2.0)
    }

    /// How far a pixel position moves for a small extra turn about x, y and z: across, then down.
    #[inline]
    pub fn slope(&self, d: V3, w: usize, h: usize) -> [V3; 2] {
        let (w, h) = (w as f32, h as f32);
        match *self {
            Span::Sphere => {
                let q = (d[0] * d[0] + d[2] * d[2]).max(1e-4);
                let c = q.sqrt();
                let (kx, ky) = (w / (2.0 * PI), -h / PI);
                [[-d[0] * d[1] / q * kx, kx, -d[2] * d[1] / q * kx], [-d[2] / c * ky, 0.0, d[0] / c * ky]]
            }
            Span::Window { x: a, y: b } => {
                let z = d[2].max(1e-3);
                let (x, y) = (d[0] / z, d[1] / z);
                let (kx, ky) = (w / (2.0 * a), -h / (2.0 * b));
                [[-x * y * kx, (1.0 + x * x) * kx, -y * kx], [-(1.0 + y * y) * ky, x * y * ky, x * ky]]
            }
        }
    }

    /// Angle of one pixel at the middle, in radians.
    pub fn pixel_angle(&self, w: usize) -> f32 {
        match *self {
            Span::Sphere => 2.0 * PI / w as f32,
            Span::Window { x, .. } => 2.0 * x / w as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_maps_there_and_back_and_its_slope_is_right() {
        for s in [Span::Sphere, Span::window(70.0, 1600, 900), Span::window(70.0, 900, 1600)] {
            let d = s.dir(300.0, 500.0, 1600, 900);
            let (x, y) = s.pixel(d, 1600, 900);
            assert!((x - 300.0).abs() < 0.01 && (y - 500.0).abs() < 0.01, "{s:?} {x} {y}");
            let j = s.slope(d, 1600, 900);
            for k in 0..3 {
                let mut v = [0.0; 3];
                v[k] = 1e-3;
                let (u, w) = s.pixel(apply(&from_vec(v), d), 1600, 900);
                assert!((u - x - j[0][k] * 1e-3).abs() < 0.02 && (w - y - j[1][k] * 1e-3).abs() < 0.02, "{s:?} axis {k}");
            }
        }
        // The long side sees the whole angle.
        let e = Span::window(90.0, 1600, 800).dir(1599.5, 399.5, 1600, 800);
        assert!((e[0].atan2(e[2]).to_degrees() - 45.0).abs() < 0.01);
    }

    #[test]
    fn angles_undo_view() {
        for (y, p, r) in [(30.0, 20.0, 90.0), (-170.0, -60.0, -45.0), (0.0, 0.0, 0.0), (91.0, 1.0, 179.0), (40.0, 90.0, 0.0)] {
            let a = angles(&view(y, p, r));
            let m = view(a[0], a[1], a[2]);
            let n = view(y, p, r);
            assert!((0..3).all(|i| (0..3).all(|j| (m[i][j] - n[i][j]).abs() < 1e-5)), "{a:?}");
            assert!((a[1] - p).abs() < 1e-3, "{a:?}");
        }
    }

    #[test]
    fn vectors_round_trip() {
        for p in [Pose::new(0.2, -3.0, 0.5), Pose::new(0.0, 120.0, 10.0), Pose::new(0.0, 180.0, 0.0), Pose::default()] {
            let q = Pose::of(&p.mat());
            assert!(p.distance(&q) < 0.01, "{p:?} {q:?}");
        }
    }

    #[test]
    fn pixels_round_trip() {
        for (x, y) in [(0.0, 10.0), (700.5, 368.0), (1471.0, 700.0)] {
            let (u, v) = pixel_of(dir_of(x, y, 1472, 736), 1472, 736);
            assert!((u - x).abs() < 0.01 && (v - y).abs() < 0.01, "{x} {y} {u} {v}");
        }
    }

    #[test]
    fn view_looks_where_asked() {
        let d = apply(&view(90.0, 0.0, 0.0), [0.0, 0.0, 1.0]);
        assert!((d[0] - 1.0).abs() < 1e-5, "yaw 90 looks right: {d:?}");
        let d = apply(&view(0.0, 30.0, 0.0), [0.0, 0.0, 1.0]);
        assert!((d[1] - 0.5).abs() < 1e-5, "pitch 30 looks up: {d:?}");
    }
}
