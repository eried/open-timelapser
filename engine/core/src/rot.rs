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

#[cfg(test)]
mod tests {
    use super::*;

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
