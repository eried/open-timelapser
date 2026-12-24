//! Finds how the camera turned between frames, using what stands still.

use crate::jpeg::Gray;
use crate::rot::{apply, from_vec, mul, Pose, Span, M3, V3};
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
    Area {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        /// The number of the photo it was drawn on.
        #[serde(default, skip_serializing_if = "is_first")]
        photo: u32,
    },
}

fn is_first(photo: &u32) -> bool {
    *photo == 0
}

impl Anchor {
    /// The same for a plain photo, which has no mount below and an unknown horizon: a drawn
    /// area, or everything but the top, where the sky moves.
    fn holds(&self, span: Span, u: f32, v: f32) -> bool {
        match (span, self) {
            (Span::Sphere, _) => self.contains(u, v),
            // Contrast next to the sides is measured with the other side mixed in.
            _ if !(0.02..=0.98).contains(&u) => false,
            (_, Anchor::Area { .. }) => self.contains(u, v),
            _ => v > 0.35,
        }
    }

    pub fn contains(&self, u: f32, v: f32) -> bool {
        let lat = (0.5 - v) * 180.0;
        match *self {
            Anchor::Ground => (-60.0..=4.0).contains(&lat),
            Anchor::Mount => lat <= -35.0,
            Anchor::Outside => (-25.0..=15.0).contains(&lat),
            Anchor::Area { x0, y0, x1, y1, .. } => {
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
    d.px.iter_mut().zip(&var.px).for_each(|(v, s)| *v = (*v / (s.max(0.0).sqrt() + 1.5)).clamp(-3.0, 3.0));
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
    span: Span,
    levels: Vec<Level>,
    /// Plain photos only: smaller still, to find a camera that was knocked and tilted.
    far: Option<Level>,
}

fn tiny(g: &Gray) -> Gray {
    texture(&g.half().half().half(), 3)
}

/// Coarse to fine, starting from a 1280 or wider picture.
fn pyramid(g: &Gray) -> Vec<Gray> {
    let h = g.half();
    let q = h.half();
    vec![texture(&q, 4), texture(&h, 5), texture(g, 6)]
}

impl Reference {
    pub fn new(g: &Gray, anchor: &Anchor, span: Span) -> Self {
        Self::turned(g, anchor, span, &Pose::default())
    }

    /// For a photo that is turned by `pose` against the one an area was drawn on.
    pub fn turned(g: &Gray, anchor: &Anchor, span: Span, pose: &Pose) -> Self {
        let levels = pyramid(g).into_iter().map(|tex| Level { pts: pick(&tex, anchor, span, pose), tex }).collect();
        let far = (span != Span::Sphere).then(|| {
            let tex = tiny(g);
            Level { pts: pick(&tex, anchor, span, pose), tex }
        });
        Reference { span, levels, far }
    }

    /// Enough detail to lock on to.
    pub fn usable(&self) -> bool {
        self.levels[2].pts.len() > 500
    }

    pub fn align(&self, whole: &Gray, guess: Pose) -> Match {
        let cur = pyramid(whole);
        // The smallest one with enough to compare. Of a drawn area there may be next to nothing in it.
        let small = self.levels.iter().position(|l| l.pts.len() >= 200).unwrap_or(2);
        let (coarse, seen) = (&self.levels[small], &cur[small]);
        let ncc = |pts: &[Point], cur: &Gray, r: &M3| ncc(self.span, pts, cur, r);
        let mut best = guess;
        let mut score = ncc(&coarse.pts, seen, &guess.mat());
        let zero = ncc(&coarse.pts, seen, &Pose::default().mat());
        if zero > score {
            (best, score) = (Pose::default(), zero);
        }
        if score < 0.5 {
            // Lost: try every direction of yaw, or for a plain photo every shift by up to a
            // third, with a few tilts.
            if let Some(far) = &self.far {
                let t = tiny(whole);
                let step = self.span.pixel_angle(t.w).to_degrees() * 2.0;
                let (nx, ny) = (t.w as i32 / 6, t.h as i32 / 6);
                let mut top = (0.0, Pose::default());
                for i in 0..(2 * nx + 1) * (2 * ny + 1) * 5 {
                    let (x, y, z) = (i % (2 * nx + 1) - nx, i / (2 * nx + 1) % (2 * ny + 1) - ny, i / ((2 * nx + 1) * (2 * ny + 1)) - 2);
                    let p = Pose::new(y as f32 * step, x as f32 * step, z as f32 * 1.5);
                    let s = ncc(&far.pts, &t, &p.mat());
                    if s > top.0 {
                        top = (s, p);
                    }
                }
                let p = Pose::of(&refine(self.span, &far.pts, &t, top.1.mat()));
                if ncc(&coarse.pts, seen, &p.mat()) > score + 0.05 {
                    best = p;
                }
            } else {
                let step = 360.0 / seen.w as f32;
                let few: Vec<Point> = coarse.pts.iter().step_by(4).map(|p| Point { d: p.d, val: p.val }).collect();
                for i in 0..seen.w {
                    let p = Pose::new(0.0, i as f32 * step - 180.0, 0.0);
                    let s = ncc(&few, seen, &p.mat());
                    if s > score + 0.05 {
                        (best, score) = (p, s);
                    }
                }
            }
        }
        let mut r = best.mat();
        for (l, c) in self.levels.iter().zip(&cur) {
            r = refine(self.span, &l.pts, c, r);
        }
        Match { pose: Pose::of(&r), conf: ncc(&self.levels[2].pts, &cur[2], &r).max(0.0) }
    }

    pub fn width(&self) -> usize {
        self.levels[2].tex.w
    }
}

/// The most detailed spots, spread evenly so one bright corner cannot dominate.
fn pick(t: &Gray, anchor: &Anchor, span: Span, pose: &Pose) -> Vec<Point> {
    let cell = (t.w / 64).max(4);
    // An area is a thing out there, so it is elsewhere on a photo that is turned.
    let back = (matches!(anchor, Anchor::Area { .. }) && *pose != Pose::default()).then(|| crate::rot::transpose(&pose.mat()));
    let holds = |x: usize, y: usize| {
        let (u, v) = ((x as f32 + 0.5) / t.w as f32, (y as f32 + 0.5) / t.h as f32);
        let Some(back) = &back else { return anchor.holds(span, u, v) };
        let (x, y) = span.pixel(apply(back, span.dir(x as f32, y as f32, t.w, t.h)), t.w, t.h);
        // Contrast next to the sides of a plain photo is measured with the other side mixed in.
        (span == Span::Sphere || (0.02..=0.98).contains(&u)) && anchor.contains((x + 0.5) / t.w as f32, (y + 0.5) / t.h as f32)
    };
    let mut out = Vec::new();
    for cy in 0..t.h / cell {
        // Cells shrink on the sphere towards the poles, so take fewer points there.
        let lat = (0.5 - (cy as f32 + 0.5) * cell as f32 / t.h as f32) * PI;
        let thin = if span == Span::Sphere { lat.cos() } else { 1.0 };
        let take = ((cell * cell / 6) as f32 * thin).round().clamp(2.0, 48.0) as usize;
        for cx in 0..t.w / cell {
            let mut c: Vec<(f32, usize, usize)> = Vec::with_capacity(cell * cell);
            for y in (cy * cell).max(1)..((cy + 1) * cell).min(t.h - 1) {
                for x in cx * cell..(cx + 1) * cell {
                    if !holds(x, y) {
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
                    out.push(Point { d: span.dir(x as f32, y as f32, t.w, t.h), val: t.px[y * t.w + x] });
                }
            }
        }
    }
    out
}

/// Plain correlation. Dropping the worst points would make unrelated pictures look alike.
fn ncc(span: Span, pts: &[Point], cur: &Gray, r: &M3) -> f32 {
    if pts.len() < 50 {
        return 0.0;
    }
    let (mut ab, mut aa, mut bb) = (0.0f64, 1e-9f64, 1e-9f64);
    let mut seen = 0;
    for p in pts {
        let (x, y) = span.pixel(apply(r, p.d), cur.w, cur.h);
        if !span.sees(x, y, cur.w, cur.h) {
            continue;
        }
        seen += 1;
        let (a, b) = (p.val, cur.at(x, y));
        ab += (a * b) as f64;
        aa += (a * a) as f64;
        bb += (b * b) as f64;
    }
    // A match on a corner of the photo says little.
    if seen * 5 < pts.len() * 2 {
        return 0.0;
    }
    (ab / (aa * bb).sqrt()) as f32
}

/// Gauss-Newton on the three rotation angles, with points that disagree weighted out.
fn refine(span: Span, pts: &[Point], cur: &Gray, mut r: M3) -> M3 {
    let pixel = span.pixel_angle(cur.w);
    let mut err: Vec<f32> = Vec::with_capacity(pts.len());
    for _ in 0..12 {
        let mut jac = Vec::with_capacity(pts.len());
        err.clear();
        for p in pts {
            let d = apply(&r, p.d);
            let (x, y) = span.pixel(d, cur.w, cur.h);
            if !span.sees(x, y, cur.w, cur.h) {
                continue;
            }
            err.push(cur.at(x, y) - p.val);
            let gx = (cur.at(x + 1.0, y) - cur.at(x - 1.0, y)) * 0.5;
            let gy = (cur.at(x, y + 1.0) - cur.at(x, y - 1.0)) * 0.5;
            let [sx, sy] = span.slope(d, cur.w, cur.h);
            jac.push([0, 1, 2].map(|k| gx * sx[k] + gy * sy[k]));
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
        let lim = 6.0 * pixel;
        let s = if len > lim { lim / len } else { 1.0 };
        r = mul(&from_vec(v.map(|x| x * s)), &r);
        if len < 0.002 * pixel {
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
        let r = Reference::new(&gray(&Scene::default()), &Anchor::Ground, Span::Sphere);
        for p in [Pose::new(0.1, 3.0, -0.2), Pose::new(-0.5, -1.3, 0.5), Pose::new(0.0, 0.08, 0.0)] {
            let m = r.align(&gray(&Scene { pose: p, noise: 4.0, seed: 9, light: 0.8, ..Default::default() }), Pose::default());
            assert!(m.pose.distance(&p) < 0.03, "{p:?} gave {m:?}");
            assert!(m.conf > 0.7, "{m:?}");
        }
    }

    #[test]
    fn plain_photos_line_up_too() {
        let span = Span::window(70.0, 1280, 720);
        let shot = |s: &Scene| crate::synth::frame_through(s, span, 1280, 720).gray();
        let r = Reference::new(&shot(&Scene::default()), &Anchor::Ground, span);
        assert!(r.usable());
        // The last ones are a camera that was knocked: far more than the search starts with.
        for p in [Pose::new(0.1, 0.6, -0.2), Pose::new(-0.3, -1.3, 0.5), Pose::new(2.0, 9.0, 1.0), Pose::new(-3.0, -11.0, 0.0), Pose::new(1.2, 2.5, 3.0)] {
            let m = r.align(&shot(&Scene { pose: p, noise: 4.0, seed: 9, light: 0.8, ..Default::default() }), Pose::default());
            assert!(m.pose.distance(&p) < 0.03, "{p:?} gave {m:?}");
            // Closer up the world is smoother, so the same noise weighs more.
            assert!(m.conf > 0.5, "{m:?}");
        }
        let other = shot(&Scene { pose: Pose::new(0.0, 120.0, 0.0), ..Default::default() });
        assert!(r.align(&other, Pose::default()).conf < WEAK);
    }

    #[test]
    fn finds_a_large_turn() {
        let r = Reference::new(&gray(&Scene::default()), &Anchor::Ground, Span::Sphere);
        let p = Pose::new(0.0, 75.0, 0.0);
        let m = r.align(&gray(&Scene { pose: p, ..Default::default() }), Pose::default());
        assert!(m.pose.distance(&p) < 0.03, "{m:?}");
    }

    #[test]
    fn moving_lights_do_not_pull_alignment() {
        let r = Reference::new(&gray(&Scene { lamps: vec![(20.0, -20.0, 25.0)], ..Default::default() }), &Anchor::Ground, Span::Sphere);
        let p = Pose::new(0.2, 1.0, 0.1);
        let lamps = vec![(60.0, -15.0, 30.0), (-100.0, -10.0, 20.0)];
        let m = r.align(&gray(&Scene { pose: p, lamps, sky: 2.5, ..Default::default() }), Pose::default());
        assert!(m.pose.distance(&p) < 0.03, "{m:?}");
    }

    #[test]
    fn black_frame_is_weak() {
        let r = Reference::new(&gray(&Scene::default()), &Anchor::Ground, Span::Sphere);
        let m = r.align(&Gray { w: W, h: W / 2, px: vec![2.0; W * W / 2] }, Pose::default());
        assert!(m.conf < WEAK, "{m:?}");
    }

    #[test]
    fn area_can_cross_the_seam() {
        let a = Anchor::Area { x0: 0.9, y0: 0.4, x1: 0.1, y1: 0.6, photo: 0 };
        assert!(a.contains(0.95, 0.5) && a.contains(0.05, 0.5) && !a.contains(0.5, 0.5));
    }

    #[test]
    fn a_later_photo_is_searched_for_the_same_things() {
        // The box is a thing in the first photo. This one was taken after a knock.
        let a = Anchor::Area { x0: 0.5, y0: 0.55, x1: 0.6, y1: 0.7, photo: 0 };
        let p = Pose::new(0.0, 25.0, 0.0);
        let r = Reference::turned(&gray(&Scene { pose: p, ..Default::default() }), &a, Span::Sphere, &p);
        let back = crate::rot::transpose(&p.mat());
        let on: Vec<f32> = r.levels[2].pts.iter().map(|t| crate::rot::pixel_of(apply(&back, t.d), W, W / 2).0 / W as f32).collect();
        assert!(on.len() > 500 && on.iter().all(|x| (0.499..0.601).contains(x)), "{} {:?}", on.len(), on.first());
    }
}
