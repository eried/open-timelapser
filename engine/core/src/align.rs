//! Finds how the camera turned between frames, using what stands still.

use crate::jpeg::Gray;
use crate::rot::{apply, dir_of, from_vec, mul, pixel_of, Pose, M3, V3};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

/// What the picture is locked to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Anchor {
    #[default]
    Ground,
    /// The car or tripod the camera sits on.
    Mount,
    /// Scenery around the horizon, ignoring the mount below.
    Outside,
    /// A drawn area, as fractions of the 360 picture. `x0 > x1` crosses the seam.
    Area { x0: f32, y0: f32, x1: f32, y1: f32 },
}

impl Anchor {
    pub fn contains(&self, u: f32, v: f32) -> bool {
        let lat = (0.5 - v) * 180.0;
        match *self {
            Anchor::Ground => (-60.0..=4.0).contains(&lat),
            Anchor::Mount => lat <= -35.0,
            Anchor::Outside => (-25.0..=15.0).contains(&lat),
            Anchor::Area { x0, y0, x1, y1 } => {
                let x = if x0 <= x1 { (x0..=x1).contains(&u) } else { u >= x0 || u <= x1 };
                x && (y0.min(y1)..=y0.max(y1)).contains(&v)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Match {
    pub pose: Pose,
    /// Similarity after alignment, from 0 (nothing in common) to 1.
    pub conf: f32,
}

/// Below this the match is not trusted.
pub const WEAK: f32 = 0.35;

/// Local contrast, so exposure and slow light changes drop out.
fn texture(g: &Gray, r: usize) -> Gray {
    let mean = g.blur(r);
    let mut d = Gray { w: g.w, h: g.h, px: g.px.iter().zip(&mean.px).map(|(a, b)| a - b).collect() };
    let var = Gray { w: g.w, h: g.h, px: d.px.iter().map(|v| v * v).collect() }.blur(r);
    d.px.iter_mut().zip(&var.px).for_each(|(v, s)| *v = (*v / (s.sqrt() + 1.5)).clamp(-3.0, 3.0));
    d
}

struct Point {
    d: V3,
    val: f32,
}

struct Level {
    tex: Gray,
    pts: Vec<Point>,
}

/// A frame prepared for matching against others.
pub struct Reference {
    levels: Vec<Level>,
}

/// Coarse to fine, starting from a 1280 or wider picture.
fn pyramid(g: &Gray) -> Vec<Gray> {
    let h = g.half();
    let q = h.half();
    vec![texture(&q, 4), texture(&h, 5), texture(g, 6)]
}

impl Reference {
    pub fn new(g: &Gray, anchor: &Anchor) -> Self {
        let levels = pyramid(g).into_iter().map(|tex| Level { pts: pick(&tex, anchor), tex }).collect();
        Reference { levels }
    }

    /// Enough detail to lock on to.
    pub fn usable(&self) -> bool {
        self.levels[2].pts.len() > 500
    }

    pub fn align(&self, cur: &Gray, guess: Pose) -> Match {
        let cur = pyramid(cur);
        let coarse = &self.levels[0];
        let mut best = guess;
        let mut score = ncc(&coarse.pts, &cur[0], &guess.mat());
        let zero = ncc(&coarse.pts, &cur[0], &Pose::default().mat());
        if zero > score {
            (best, score) = (Pose::default(), zero);
        }
        if score < 0.5 {
            // Lost: try every direction of yaw.
            let step = 360.0 / cur[0].w as f32;
            let few: Vec<Point> = coarse.pts.iter().step_by(4).map(|p| Point { d: p.d, val: p.val }).collect();
            for i in 0..cur[0].w {
                let p = Pose::new(0.0, i as f32 * step - 180.0, 0.0);
                let s = ncc(&few, &cur[0], &p.mat());
                if s > score + 0.05 {
                    (best, score) = (p, s);
                }
            }
        }
        let mut r = best.mat();
        for (l, c) in self.levels.iter().zip(&cur) {
            r = refine(&l.pts, c, r);
        }
        Match { pose: Pose::of(&r), conf: ncc(&self.levels[2].pts, &cur[2], &r).max(0.0) }
    }

    pub fn width(&self) -> usize {
        self.levels[2].tex.w
    }
}

/// The most detailed spots, spread evenly so one bright corner cannot dominate.
fn pick(t: &Gray, anchor: &Anchor) -> Vec<Point> {
    let cell = (t.w / 64).max(4);
    let mut out = Vec::new();
    for cy in 0..t.h / cell {
        // Cells shrink on the sphere towards the poles, so take fewer points there.
        let lat = (0.5 - (cy as f32 + 0.5) * cell as f32 / t.h as f32) * PI;
        let take = ((cell * cell / 6) as f32 * lat.cos()).round().clamp(2.0, 48.0) as usize;
        for cx in 0..t.w / cell {
            let mut c: Vec<(f32, usize, usize)> = Vec::with_capacity(cell * cell);
            for y in (cy * cell).max(1)..((cy + 1) * cell).min(t.h - 1) {
                for x in cx * cell..(cx + 1) * cell {
                    if !anchor.contains((x as f32 + 0.5) / t.w as f32, (y as f32 + 0.5) / t.h as f32) {
                        continue;
                    }
                    let i = y * t.w;
                    let gx = t.px[i + (x + 1) % t.w] - t.px[i + (x + t.w - 1) % t.w];
                    let gy = t.px[i + t.w + x] - t.px[i - t.w + x];
                    c.push((gx * gx + gy * gy, x, y));
                }
            }
            c.sort_by(|a, b| b.0.total_cmp(&a.0));
            for &(g, x, y) in c.iter().take(take) {
                if g > 0.02 {
                    out.push(Point { d: dir_of(x as f32, y as f32, t.w, t.h), val: t.px[y * t.w + x] });
                }
            }
        }
    }
    out
}

/// Similarity that ignores the worst third of the points: lamps, cars and people.
fn ncc(pts: &[Point], cur: &Gray, r: &M3) -> f32 {
    if pts.len() < 50 {
        return 0.0;
    }
    let v: Vec<(f32, f32)> = pts
        .iter()
        .map(|p| {
            let (x, y) = pixel_of(apply(r, p.d), cur.w, cur.h);
            (p.val, cur.at(x, y))
        })
        .collect();
    let mut e: Vec<f32> = v.iter().map(|(a, b)| (a - b).abs()).collect();
    let k = e.len() * 2 / 3;
    let lim = *e.select_nth_unstable_by(k, f32::total_cmp).1;
    let (mut ab, mut aa, mut bb) = (0.0f64, 1e-9f64, 1e-9f64);
    for (a, b) in v {
        if (a - b).abs() <= lim {
            ab += (a * b) as f64;
            aa += (a * a) as f64;
            bb += (b * b) as f64;
        }
    }
    (ab / (aa * bb).sqrt()) as f32
}

/// Gauss-Newton on the three rotation angles, with points that disagree weighted out.
fn refine(pts: &[Point], cur: &Gray, mut r: M3) -> M3 {
    let (w, h) = (cur.w as f32, cur.h as f32);
    let mut err = vec![0.0f32; pts.len()];
    for _ in 0..12 {
        let mut jac = Vec::with_capacity(pts.len());
        for (p, e) in pts.iter().zip(err.iter_mut()) {
            let d = apply(&r, p.d);
            let (x, y) = pixel_of(d, cur.w, cur.h);
            *e = cur.at(x, y) - p.val;
            let gx = (cur.at(x + 1.0, y) - cur.at(x - 1.0, y)) * 0.5 * w / (2.0 * PI);
            let gy = -(cur.at(x, y + 1.0) - cur.at(x, y - 1.0)) * 0.5 * h / PI;
            // A small extra turn v moves d by v x d. Turn that into longitude and latitude.
            let q = (d[0] * d[0] + d[2] * d[2]).max(1e-4);
            let c = q.sqrt();
            let lon = [-d[0] * d[1] / q, 1.0, -d[2] * d[1] / q];
            let lat = [-d[2] / c, 0.0, d[0] / c];
            jac.push([gx * lon[0] + gy * lat[0], gx * lon[1], gx * lon[2] + gy * lat[2]]);
        }
        let mut a: Vec<f32> = err.iter().map(|e| e.abs()).collect();
        let mid = a.len() / 2;
        if a.is_empty() {
            return r;
        }
        let k = 4.0 * 1.48 * a.select_nth_unstable_by(mid, f32::total_cmp).1.max(0.02);
        let (mut ata, mut atb) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
        for (j, e) in jac.iter().zip(&err) {
            let t = (e / k).powi(2);
            if t >= 1.0 {
                continue;
            }
            let wt = ((1.0 - t) * (1.0 - t)) as f64;
            for i in 0..3 {
                for l in 0..3 {
                    ata[i][l] += wt * (j[i] * j[l]) as f64;
                }
                atb[i] -= wt * (j[i] * e) as f64;
            }
        }
        for (i, row) in ata.iter_mut().enumerate() {
            row[i] = row[i] * 1.001 + 1e-6;
        }
        let Some(v) = solve(ata, atb) else { return r };
        // Never jump further than the picture detail can support.
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let lim = 6.0 * 2.0 * PI / w;
        let s = if len > lim { lim / len } else { 1.0 };
        r = mul(&from_vec(v.map(|x| x * s)), &r);
        if len < 0.002 * 2.0 * PI / w {
            break;
        }
    }
    r
}

fn solve(m: [[f64; 3]; 3], b: [f64; 3]) -> Option<V3> {
    let det = |a: [[f64; 3]; 3]| {
        a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
    };
    let d = det(m);
    if d.abs() < 1e-12 {
        return None;
    }
    let mut out = [0.0; 3];
    for c in 0..3 {
        let mut t = m;
        for r in 0..3 {
            t[r][c] = b[r];
        }
        out[c] = (det(t) / d) as f32;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{frame, Scene};

    const W: usize = 1280;

    fn gray(s: &Scene) -> Gray {
        frame(s, W, W / 2).gray()
    }

    #[test]
    fn recovers_known_rotation() {
        let r = Reference::new(&gray(&Scene::default()), &Anchor::Ground);
        for p in [Pose::new(0.1, 3.0, -0.2), Pose::new(-0.5, -1.3, 0.5), Pose::new(0.0, 0.08, 0.0)] {
            let m = r.align(&gray(&Scene { pose: p, noise: 4.0, seed: 9, light: 0.8, ..Default::default() }), Pose::default());
            assert!(m.pose.distance(&p) < 0.03, "{p:?} gave {m:?}");
            assert!(m.conf > 0.7, "{m:?}");
        }
    }

    #[test]
    fn finds_a_large_turn() {
        let r = Reference::new(&gray(&Scene::default()), &Anchor::Ground);
        let p = Pose::new(0.0, 75.0, 0.0);
        let m = r.align(&gray(&Scene { pose: p, ..Default::default() }), Pose::default());
        assert!(m.pose.distance(&p) < 0.03, "{m:?}");
    }

    #[test]
    fn moving_lights_do_not_pull_alignment() {
        let r = Reference::new(&gray(&Scene { lamps: vec![(20.0, -20.0, 25.0)], ..Default::default() }), &Anchor::Ground);
        let p = Pose::new(0.2, 1.0, 0.1);
        let lamps = vec![(60.0, -15.0, 30.0), (-100.0, -10.0, 20.0)];
        let m = r.align(&gray(&Scene { pose: p, lamps, sky: 2.5, ..Default::default() }), Pose::default());
        assert!(m.pose.distance(&p) < 0.03, "{m:?}");
    }

    #[test]
    fn black_frame_is_weak() {
        let r = Reference::new(&gray(&Scene::default()), &Anchor::Ground);
        let m = r.align(&Gray { w: W, h: W / 2, px: vec![2.0; W * W / 2] }, Pose::default());
        assert!(m.conf < WEAK, "{m:?}");
    }

    #[test]
    fn area_can_cross_the_seam() {
        let a = Anchor::Area { x0: 0.9, y0: 0.4, x1: 0.1, y1: 0.6 };
        assert!(a.contains(0.95, 0.5) && a.contains(0.05, 0.5) && !a.contains(0.5, 0.5));
    }
}
