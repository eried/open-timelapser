//! Motion between two aligned frames, for in-between pictures.
//!
//! The result is symmetric: for the moment `t` between the frames, sample the first at
//! `x - t * f` and the second at `x + (1 - t) * f`.

use crate::jpeg::Gray;
use rayon::prelude::*;

pub const FLOW_W: usize = 640;
pub const FLOW_H: usize = 320;

#[derive(Clone)]
pub struct Flow {
    pub w: usize,
    pub h: usize,
    /// Pixels of this grid, x and y.
    pub v: Vec<[f32; 2]>,
}

fn prepare(g: &Gray) -> Gray {
    let m = g.blur(10);
    let d = Gray { w: g.w, h: g.h, px: g.px.iter().zip(&m.px).map(|(a, b)| a - b).collect() };
    let s = Gray { w: g.w, h: g.h, px: d.px.iter().map(|v| v * v).collect() }.blur(10);
    Gray { w: g.w, h: g.h, px: d.px.iter().zip(&s.px).map(|(v, s)| v / (s.max(0.0).sqrt() + 3.0)).collect() }
}

pub fn estimate(a: &Gray, b: &Gray) -> Flow {
    let mut pa = vec![prepare(a)];
    let mut pb = vec![prepare(b)];
    for _ in 0..3 {
        pa.push(pa.last().unwrap().half());
        pb.push(pb.last().unwrap().half());
    }
    let mut f: Option<Flow> = None;
    for (a, b) in pa.iter().zip(&pb).rev() {
        let mut cur = match f {
            None => Flow { w: a.w, h: a.h, v: vec![[0.0; 2]; a.w * a.h] },
            Some(p) => p.enlarge(a.w, a.h),
        };
        for _ in 0..4 {
            cur = step(a, b, &cur);
        }
        f = Some(cur);
    }
    f.unwrap()
}

impl Flow {
    fn enlarge(&self, w: usize, h: usize) -> Flow {
        let chan = |c: usize| Gray { w: self.w, h: self.h, px: self.v.iter().map(|v| v[c]).collect() };
        let (x, y) = (chan(0), chan(1));
        let (kx, ky) = (w as f32 / self.w as f32, h as f32 / self.h as f32);
        let v = (0..w * h)
            .map(|i| {
                let (u, v) = (((i % w) as f32 + 0.5) / kx - 0.5, ((i / w) as f32 + 0.5) / ky - 0.5);
                [x.at(u, v) * kx, y.at(u, v) * ky]
            })
            .collect();
        Flow { w, h, v }
    }
}

/// One smoothed Lucas-Kanade update.
fn step(a: &Gray, b: &Gray, f: &Flow) -> Flow {
    let (w, h) = (a.w, a.h);
    let rows: Vec<[f32; 5]> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let [u, v] = f.v[i];
            let (ax, ay, bx, by) = (x - u * 0.5, y - v * 0.5, x + u * 0.5, y + v * 0.5);
            let gx = (a.at(ax + 1.0, ay) - a.at(ax - 1.0, ay) + b.at(bx + 1.0, by) - b.at(bx - 1.0, by)) * 0.25;
            let gy = (a.at(ax, ay + 1.0) - a.at(ax, ay - 1.0) + b.at(bx, by + 1.0) - b.at(bx, by - 1.0)) * 0.25;
            let e = b.at(bx, by) - a.at(ax, ay);
            // Spots that changed rather than moved should not drag their surroundings.
            let k = 1.0 / (1.0 + e * e * 2.0);
            [gx * gx * k, gx * gy * k, gy * gy * k, gx * e * k, gy * e * k]
        })
        .collect();
    let sums: Vec<Gray> = (0..5).into_par_iter().map(|c| Gray { w, h, px: rows.iter().map(|r| r[c]).collect() }.blur(4)).collect();
    let mut du = Gray { w, h, px: vec![0.0; w * h] };
    let mut dv = du.clone();
    for i in 0..w * h {
        let (xx, xy, yy, xe, ye) = (sums[0].px[i] + 2e-3, sums[1].px[i], sums[2].px[i] + 2e-3, sums[3].px[i], sums[4].px[i]);
        let d = xx * yy - xy * xy;
        du.px[i] = f.v[i][0] - ((yy * xe - xy * ye) / d).clamp(-1.5, 1.5);
        dv.px[i] = f.v[i][1] - ((xx * ye - xy * xe) / d).clamp(-1.5, 1.5);
    }
    let (du, dv) = (du.blur(2), dv.blur(2));
    Flow { w, h, v: du.px.iter().zip(&dv.px).map(|(a, b)| [*a, *b]).collect() }
}

/// The in-between picture at `t`, on the CPU. The renderer does the same on the GPU.
pub fn between(a: &Gray, b: &Gray, f: &Flow, t: f32) -> Gray {
    let (w, h) = (a.w, a.h);
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let [u, v] = f.v[i];
            a.at(x - u * t, y - v * t) * (1.0 - t) + b.at(x + u * (1.0 - t), y + v * (1.0 - t)) * t
        })
        .collect();
    Gray { w, h, px }
}

pub fn mse(a: &Gray, b: &Gray) -> f32 {
    a.px.iter().zip(&b.px).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() / a.px.len() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(cx: f32) -> Gray {
        let (w, h) = (320, 160);
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let d = ((x - cx).powi(2) + (y - 80.0).powi(2)) / 200.0;
                20.0 + 180.0 * (-d).exp()
            })
            .collect();
        Gray { w, h, px }
    }

    #[test]
    fn motion_beats_blend_for_a_moving_shape() {
        let (a, m, b) = (blob(150.0), blob(156.0), blob(162.0));
        let f = estimate(&a, &b);
        let got = f.v[80 * 320 + 156];
        assert!((got[0] - 12.0).abs() < 1.5, "{got:?}");
        let zero = Flow { w: 320, h: 160, v: vec![[0.0; 2]; 320 * 160] };
        let (moved, mixed) = (mse(&between(&a, &b, &f, 0.5), &m), mse(&between(&a, &b, &zero, 0.5), &m));
        assert!(moved < mixed * 0.25, "motion {moved}, blend {mixed}");
    }

    #[test]
    fn still_pictures_do_not_move() {
        let a = blob(150.0);
        let f = estimate(&a, &a);
        assert!(f.v.iter().all(|v| v[0].abs() < 0.05 && v[1].abs() < 0.05));
    }
}
