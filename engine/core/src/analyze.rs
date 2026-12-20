//! Brightness measurements, bad-frame rules and light correction.

use crate::align::{Match, WEAK};
use crate::jpeg::Rgb;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

pub const CELLS_X: usize = 32;
pub const CELLS_Y: usize = 16;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FrameStats {
    pub ok: bool,
    /// Plain average over the picture, 0 to 255.
    pub luma: f32,
    pub sky: f32,
    pub ground: f32,
    /// Average detail, for the sharpness graph.
    pub sharp: f32,
    /// Average colour of a 32 x 16 grid.
    pub cells: Vec<[f32; 3]>,
    pub error: Option<String>,
}

fn luma(c: &[f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}
/// Middle height of a cell row in degrees, and how much of the sphere it covers.
fn row_lat(y: usize) -> (f32, f32) {
    let lat = (0.5 - (y as f32 + 0.5) / CELLS_Y as f32) * 180.0;
    (lat, lat.to_radians().cos())
}

pub fn measure(p: &Rgb) -> FrameStats {
    let small = p.resize(CELLS_X * 8, CELLS_Y * 8);
    let c = small.resize(CELLS_X, CELLS_Y);
    let cells: Vec<[f32; 3]> = c.px.chunks_exact(3).map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    let region = |lo: f32, hi: f32| {
        let (mut s, mut n) = (0.0, 1e-6);
        for y in 0..CELLS_Y {
            let (lat, w) = row_lat(y);
            if lat >= lo && lat <= hi {
                s += cells[y * CELLS_X..(y + 1) * CELLS_X].iter().map(luma).sum::<f32>() * w;
                n += w * CELLS_X as f32;
            }
        }
        s / n
    };
    let g = p.gray();
    let sharp = g.px.chunks_exact(g.w).step_by(2).map(|r| r.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>()).sum::<f32>() / (g.px.len() / 2) as f32;
    FrameStats {
        ok: true,
        luma: cells.iter().map(luma).sum::<f32>() / cells.len() as f32,
        sky: region(5.0, 90.0),
        ground: region(-60.0, -2.0),
        sharp,
        cells,
        error: None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Black,
    Unreadable,
    Brighter,
    Darker,
    WeakMatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Verdict {
    #[default]
    Good,
    /// Stays in until the user decides.
    Review { reason: Reason, amount: f32 },
    Out { reason: Reason },
}

fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let m = v.len() / 2;
    *v.select_nth_unstable_by(m, f32::total_cmp).1
}

/// The eight nearest usable frames, not counting the frame itself. Near the ends the
/// window slides inwards, so the first and last frames are judged like any other.
fn neighbours(s: &[FrameStats], i: usize) -> Vec<usize> {
    let near = |it: &mut dyn Iterator<Item = usize>, n: usize| it.filter(|&j| s[j].ok).take(n).collect::<Vec<_>>();
    let before = near(&mut (0..i).rev(), 8);
    let after = near(&mut (i + 1..s.len()), 8);
    let b = before.len().min(8 - after.len().min(4));
    let a = after.len().min(8 - b);
    before[..b].iter().chain(&after[..a]).copied().collect()
}

/// `threshold` is a fraction: 0.15 flags jumps of 15%.
pub fn judge(s: &[FrameStats], m: &[Option<Match>], threshold: f32) -> Vec<Verdict> {
    (0..s.len())
        .map(|i| {
            if !s[i].ok {
                return Verdict::Out { reason: Reason::Unreadable };
            }
            let mut near: Vec<f32> = neighbours(s, i).iter().map(|&j| s[j].luma).collect();
            let typical = median(&mut near);
            if near.len() >= 2 {
                if s[i].luma < 12.0 && s[i].luma < typical * 0.4 {
                    return Verdict::Out { reason: Reason::Black };
                }
                let r = s[i].luma / typical.max(0.5) - 1.0;
                if r.abs() > threshold {
                    return Verdict::Review { reason: if r > 0.0 { Reason::Brighter } else { Reason::Darker }, amount: r };
                }
            }
            match m.get(i).copied().flatten() {
                Some(m) if m.conf < WEAK => Verdict::Review { reason: Reason::WeakMatch, amount: m.conf },
                _ => Verdict::Good,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LightPreset {
    Off,
    /// Measures the ground, so aurora keeps its real changes.
    #[default]
    Starlight,
    /// Follows the light as it goes, hiding the camera's exposure steps.
    Sunset,
    Afternoon,
    /// One steady level through days of changing weather.
    Site,
    /// Measures the car around the camera.
    RoadTrip,
}

const MAX_GAIN: f32 = 2.5;

/// Brightness factors per frame and colour. `used` marks frames that may set the level.
pub fn gains(s: &[FrameStats], used: &[bool], preset: LightPreset, strength: f32) -> Vec<[f32; 3]> {
    let n = s.len();
    if preset == LightPreset::Off || n == 0 {
        return vec![[1.0; 3]; n];
    }
    let rows: Vec<usize> = (0..CELLS_Y)
        .filter(|&y| {
            let lat = row_lat(y).0;
            match preset {
                LightPreset::Starlight => (-60.0..=-2.0).contains(&lat),
                LightPreset::RoadTrip => lat < -35.0,
                _ => true,
            }
        })
        .collect();
    let cells: Vec<usize> = rows.iter().flat_map(|y| y * CELLS_X..(y + 1) * CELLS_X).collect();
    let valid = |j: usize| s[j].ok && used[j];

    // Step 1: compare each cell with its own recent past and future, then take the middle
    // opinion of all cells. A headlight on part of the ground is outvoted.
    let mut g: Vec<[f32; 3]> = (0..n)
        .into_par_iter()
        .map(|i| {
            if !s[i].ok {
                return [1.0; 3];
            }
            let near: Vec<usize> = (i.saturating_sub(4)..(i + 5).min(n)).filter(|&j| valid(j)).collect();
            if near.len() < 3 {
                return [1.0; 3];
            }
            let mut out = [1.0; 3];
            for c in 0..3 {
                let mut r: Vec<f32> = cells
                    .iter()
                    .filter_map(|&k| {
                        let mut t: Vec<f32> = near.iter().map(|&j| s[j].cells[k][c]).collect();
                        let m = median(&mut t);
                        (m > 3.0 && s[i].cells[k][c] > 1.5).then(|| m / s[i].cells[k][c])
                    })
                    .collect();
                if r.len() >= 8 {
                    out[c] = median(&mut r);
                }
            }
            out
        })
        .collect();

    // Step 2: for some scenes also steer the slower trend.
    let level = |i: usize| {
        let mut v: Vec<f32> = cells.iter().map(|&k| luma(&s[i].cells[k])).collect();
        median(&mut v).max(0.5) * (g[i][0] + 2.0 * g[i][1] + g[i][2]) / 4.0
    };
    if matches!(preset, LightPreset::Sunset | LightPreset::Site) {
        let l: Vec<Option<f32>> = (0..n).map(|i| valid(i).then(|| level(i).ln())).collect();
        let overall = median(&mut l.iter().flatten().copied().collect::<Vec<_>>());
        let target = |i: usize| match preset {
            LightPreset::Site => overall,
            _ => {
                let (mut a, mut w) = (0.0, 1e-6);
                for j in i.saturating_sub(30)..(i + 31).min(n) {
                    if let Some(v) = l[j] {
                        let d = (j as f32 - i as f32) / 12.0;
                        let k = (-0.5 * d * d).exp();
                        a += v * k;
                        w += k;
                    }
                }
                a / w
            }
        };
        let extra: Vec<f32> = (0..n).map(|i| l[i].map_or(1.0, |v| (target(i) - v).exp())).collect();
        g.iter_mut().zip(extra).for_each(|(g, e)| g.iter_mut().for_each(|v| *v *= e));
    }
    g.iter().map(|g| g.map(|v| v.clamp(1.0 / MAX_GAIN, MAX_GAIN).powf(strength.clamp(0.0, 1.0)))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{frame, Scene};

    fn shot(light: f32, sky: f32, lamps: Vec<(f32, f32, f32)>) -> FrameStats {
        measure(&frame(&Scene { light, sky, lamps, ..Default::default() }, 256, 128))
    }
    fn plain(n: usize) -> Vec<FrameStats> {
        vec![shot(1.0, 1.0, vec![]); n]
    }
    fn all(n: usize) -> Vec<bool> {
        vec![true; n]
    }

    #[test]
    fn black_frames_at_the_ends_are_excluded() {
        let mut s = plain(20);
        s[0] = shot(0.04, 1.0, vec![]);
        s[19] = shot(0.04, 1.0, vec![]);
        let v = judge(&s, &vec![None; 20], 0.15);
        assert_eq!(v[0], Verdict::Out { reason: Reason::Black });
        assert_eq!(v[19], Verdict::Out { reason: Reason::Black });
        assert!(v[1..19].iter().all(|v| *v == Verdict::Good));
    }

    #[test]
    fn jump_goes_to_review_not_out() {
        let mut s = plain(20);
        s[7] = shot(1.4, 1.0, vec![]);
        let v = judge(&s, &vec![None; 20], 0.15);
        assert!(matches!(v[7], Verdict::Review { reason: Reason::Brighter, .. }), "{:?}", v[7]);
        assert_eq!(v.iter().filter(|v| **v != Verdict::Good).count(), 1);
    }

    #[test]
    fn a_dark_night_is_not_all_black() {
        let s = vec![shot(0.06, 1.0, vec![]); 12];
        assert!(judge(&s, &vec![None; 12], 0.15).iter().all(|v| *v == Verdict::Good));
    }

    #[test]
    fn weak_match_and_unreadable() {
        let mut s = plain(10);
        s[4] = FrameStats { error: Some("cut off".into()), ..Default::default() };
        let mut m = vec![Some(Match { pose: Default::default(), conf: 0.9 }); 10];
        m[6].as_mut().unwrap().conf = 0.1;
        let v = judge(&s, &m, 0.15);
        assert_eq!(v[4], Verdict::Out { reason: Reason::Unreadable });
        assert!(matches!(v[6], Verdict::Review { reason: Reason::WeakMatch, .. }));
    }

    #[test]
    fn slow_rise_is_kept() {
        // The aurora doubles the sky over 20 frames and lights the ground a little.
        let s: Vec<FrameStats> = (0..40)
            .map(|i| {
                let k = ((i as f32 - 10.0) / 20.0).clamp(0.0, 1.0);
                shot(1.0 + 0.15 * k, 1.0 + k, vec![])
            })
            .collect();
        let g = gains(&s, &all(40), LightPreset::Starlight, 1.0);
        let rise = |f: &dyn Fn(usize) -> f32| f(38) / f(2);
        let (before, after) = (rise(&|i| s[i].sky), rise(&|i| s[i].sky * g[i][1]));
        assert!((after / before - 1.0).abs() < 0.1, "before {before}, after {after}");
    }

    #[test]
    fn single_frame_flash_is_corrected() {
        let mut s = plain(20);
        s[9] = shot(1.25, 1.0, vec![]);
        let g = gains(&s, &all(20), LightPreset::Starlight, 1.0);
        assert!((s[9].ground * g[9][1] / s[8].ground - 1.0).abs() < 0.03, "{:?}", g[9]);
        let half = gains(&s, &all(20), LightPreset::Starlight, 0.0);
        assert_eq!(half[9], [1.0; 3]);
    }

    #[test]
    fn headlight_does_not_darken_the_scene() {
        let mut s = plain(20);
        s[9] = shot(1.0, 1.0, vec![(30.0, -20.0, 35.0)]);
        let g = gains(&s, &all(20), LightPreset::Starlight, 1.0);
        assert!((g[9][1] - 1.0).abs() < 0.03, "{:?}", g[9]);
    }

    #[test]
    fn sunset_hides_exposure_steps() {
        let s: Vec<FrameStats> = (0..60).map(|i| shot(if i < 30 { 1.0 } else { 0.7 }, 1.0, vec![])).collect();
        let g = gains(&s, &all(60), LightPreset::Sunset, 1.0);
        let l: Vec<f32> = (0..60).map(|i| s[i].luma * g[i][1]).collect();
        let worst = l.windows(2).map(|w| (w[1] / w[0] - 1.0).abs()).fold(0.0, f32::max);
        assert!(worst < 0.03, "largest step {worst}");
        assert!(l[59] < l[0] * 0.8, "the overall change stays");
    }

    #[test]
    fn building_site_is_level() {
        let s: Vec<FrameStats> = (0..40).map(|i| shot(0.8 + 0.4 * ((i / 10) % 2) as f32, 1.0, vec![])).collect();
        let g = gains(&s, &all(40), LightPreset::Site, 1.0);
        let l: Vec<f32> = (0..40).map(|i| s[i].luma * g[i][1]).collect();
        assert!(l.iter().all(|v| (v / l[0] - 1.0).abs() < 0.06), "{l:?}");
    }
}
