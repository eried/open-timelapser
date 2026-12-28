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
    /// The photo is not damaged, it could not be got at. Tried again when the set is opened again.
    #[serde(default)]
    pub away: bool,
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
    // On dark ground a whole step is as large as the flicker, so two decimals are kept.
    let cells: Vec<[f32; 3]> = p.means(CELLS_X, CELLS_Y).into_iter().map(|c| c.map(|v| (v * 100.0).round() / 100.0)).collect();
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
        away: false,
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

/// How bright the eight nearest usable frames are, not counting the frame itself, and how many
/// there are. Near the ends the window slides inwards, so the first and last frames are judged like
/// any other.
fn neighbours(s: &[FrameStats], i: usize) -> ([f32; 8], usize) {
    let near = |all: &mut dyn Iterator<Item = usize>| {
        let (mut v, mut n) = ([0.0; 8], 0);
        for j in all.filter(|&j| s[j].ok).take(8) {
            v[n] = s[j].luma;
            n += 1;
        }
        (v, n)
    };
    let ((mut v, before), (next, after)) = (near(&mut (0..i).rev()), near(&mut (i + 1..s.len())));
    let b = before.min(8 - after.min(4));
    let a = after.min(8 - b);
    v[b..b + a].copy_from_slice(&next[..a]);
    (v, b + a)
}

/// `threshold` is a fraction: 0.15 flags jumps of 15%.
pub fn judge(s: &[FrameStats], m: &[Option<Match>], threshold: f32) -> Vec<Verdict> {
    (0..s.len())
        .map(|i| {
            if !s[i].ok {
                return Verdict::Out { reason: Reason::Unreadable };
            }
            let (mut near, n) = neighbours(s, i);
            let near = &mut near[..n];
            let typical = median(near);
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
    /// The user's own recipe.
    Custom,
}

/// What a light mode does, step by step.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightRecipe {
    /// The band of the picture that is measured, in degrees from the horizon: -90 is straight down.
    pub from: f32,
    pub to: f32,
    /// Step 1, flicker: each photo is compared with this many photos on each side.
    pub window: u32,
    /// Step 2, the slower trend.
    pub trend: Trend,
    /// How many photos the trend follows, for `Trend::Follow`.
    pub follow: f32,
    /// The largest brightening or darkening, as a factor.
    pub limit: f32,
    /// Each colour on its own, which also evens out colour shifts.
    pub colour: bool,
}

impl Default for LightRecipe {
    fn default() -> Self {
        LightRecipe { from: -60.0, to: -2.0, window: 4, trend: Trend::None, follow: 12.0, limit: 2.5, colour: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Trend {
    /// Leaves the slow changes, such as night falling.
    #[default]
    None,
    /// Pulls towards the brightness around each photo, hiding exposure steps.
    Follow,
    /// One level for the whole video.
    Level,
}

impl LightPreset {
    pub fn recipe(self) -> LightRecipe {
        let all = LightRecipe { from: -90.0, to: 90.0, ..Default::default() };
        match self {
            LightPreset::Starlight | LightPreset::Off | LightPreset::Custom => LightRecipe::default(),
            LightPreset::Sunset => LightRecipe { trend: Trend::Follow, ..all },
            LightPreset::Afternoon => all,
            LightPreset::Site => LightRecipe { trend: Trend::Level, ..all },
            LightPreset::RoadTrip => LightRecipe { from: -90.0, to: -35.0, ..Default::default() },
        }
    }
}

/// Brightness factors per frame and colour. `used` marks frames that may set the level.
pub fn gains(s: &[FrameStats], used: &[bool], preset: LightPreset, strength: f32) -> Vec<[f32; 3]> {
    if preset == LightPreset::Off {
        return vec![[1.0; 3]; s.len()];
    }
    gains_with(s, used, &preset.recipe(), strength)
}

/// The two steps on their own, as factors per frame: flicker and trend. For showing how it works.
pub fn light_steps(s: &[FrameStats], used: &[bool], r: &LightRecipe) -> (Vec<f32>, Vec<f32>) {
    let l = Light::of(s, used, r);
    (l.flicker.iter().map(|g| g[1]).collect(), l.trend)
}

pub fn gains_with(s: &[FrameStats], used: &[bool], r: &LightRecipe, strength: f32) -> Vec<[f32; 3]> {
    Light::of(s, used, r).gains(r, strength)
}

/// Rows of cells a recipe measures.
fn band(r: &LightRecipe) -> Vec<usize> {
    let (lo, hi) = (r.from.min(r.to), r.from.max(r.to));
    let rows: Vec<usize> = (0..CELLS_Y).filter(|&y| (lo..=hi).contains(&row_lat(y).0)).collect();
    if !rows.is_empty() {
        return rows;
    }
    // A band thinner than a row still measures the nearest row.
    let mid = (lo + hi) / 2.0;
    (0..CELLS_Y).min_by(|&a, &b| (row_lat(a).0 - mid).abs().total_cmp(&(row_lat(b).0 - mid).abs())).into_iter().collect()
}

/// The two steps of the light, before its limit and strength. Kept from one edit to the next, only
/// photos near a change are worked out again: on a long night this is most of what an edit costs.
#[derive(Clone, Debug, Default)]
pub struct Light {
    rows: Vec<usize>,
    /// Photos compared with on each side.
    half: usize,
    aim: (Trend, f32),
    /// What each photo was: readable, one that may set the level, and its brightness.
    was: Vec<(bool, bool, f32)>,
    /// Step 1, a factor for each colour.
    pub flicker: Vec<[f32; 3]>,
    /// How bright each photo is after step 1, as a logarithm. NaN until it is asked for.
    level: Vec<f32>,
    /// Step 2.
    pub trend: Vec<f32>,
}

impl Light {
    /// `calm` marks the photos that may set the level. The others only follow it.
    pub fn of(s: &[FrameStats], calm: &[bool], r: &LightRecipe) -> Light {
        let mut l = Light::default();
        l.update(s, calm, r);
        l
    }

    fn half(r: &LightRecipe) -> usize {
        r.window.clamp(1, 60) as usize
    }
    fn aim(r: &LightRecipe) -> (Trend, f32) {
        (r.trend, if r.trend == Trend::Follow { r.follow.clamp(1.0, 500.0) } else { 0.0 })
    }
    fn now<'a>(s: &'a [FrameStats], calm: &'a [bool]) -> impl Iterator<Item = (bool, bool, f32)> + 'a {
        s.iter().zip(calm).map(|(s, c)| (s.ok, *c, s.luma))
    }

    /// Whether nothing would be worked out anew for these photos and this recipe.
    pub fn fits(&self, s: &[FrameStats], calm: &[bool], r: &LightRecipe) -> bool {
        self.half == Self::half(r) && self.aim == Self::aim(r) && self.was.len() == s.len() && Self::now(s, calm).eq(self.was.iter().copied()) && self.rows == band(r)
    }

    pub fn update(&mut self, s: &[FrameStats], calm: &[bool], r: &LightRecipe) {
        let (rows, half, n) = (band(r), Self::half(r), s.len());
        if (&self.rows, self.half) != (&rows, half) {
            *self = Light { rows, half, ..Default::default() };
        }
        let cells: Vec<usize> = self.rows.iter().flat_map(|y| y * CELLS_X..(y + 1) * CELLS_X).collect();
        let now: Vec<(bool, bool, f32)> = Self::now(s, calm).collect();
        let valid: Vec<bool> = now.iter().map(|w| w.0 && w.1).collect();

        // A photo is stale when one that it is compared with came, went or is another now.
        let mut stale = vec![false; n];
        let changed: Vec<usize> = (0..n.max(self.was.len())).filter(|&j| now.get(j) != self.was.get(j)).collect();
        for &j in &changed {
            stale[j.saturating_sub(half).min(n)..(j + half + 1).min(n)].fill(true);
        }
        self.flicker.resize(n, [1.0; 3]);
        self.level.resize(n, f32::NAN);
        // Some at a time, for all cores, and as many as share most of what they are compared with.
        let mut runs: Vec<std::ops::Range<usize>> = vec![];
        for i in (0..n).filter(|i| stale[*i]) {
            match runs.last_mut().filter(|r| r.end == i && r.len() < 64) {
                Some(r) => r.end += 1,
                None => runs.push(i..i + 1),
            }
        }
        for (run, g) in runs.par_iter().map(|r| (r.clone(), flicker(s, &valid, &cells, half, r.clone()))).collect::<Vec<_>>() {
            self.level[run.clone()].fill(f32::NAN);
            self.flicker[run].copy_from_slice(&g);
        }

        // Step 2: for some scenes also steer the slower trend.
        let aim = Self::aim(r);
        if !changed.is_empty() || self.aim != aim {
            self.trend = vec![1.0; n];
            if r.trend != Trend::None {
                let level = |i: usize| {
                    let (g, mut v) = (self.flicker[i], cells.iter().map(|&k| luma(&s[i].cells[k])).collect::<Vec<f32>>());
                    (i, (median(&mut v).max(0.5) * (g[0] + 2.0 * g[1] + g[2]) / 4.0).ln())
                };
                let new: Vec<usize> = (0..n).filter(|i| s[*i].ok && self.level[*i].is_nan()).collect();
                // A few are done sooner here than handed out to other cores.
                let new: Vec<(usize, f32)> = new.into_par_iter().with_min_len(100).map(level).collect();
                new.into_iter().for_each(|(i, l)| self.level[i] = l);
                self.trend = steer(&self.level, &valid, aim);
            }
        }
        (self.was, self.aim) = (now, aim);
    }

    /// Both steps in one factor per colour, held within the limit and as strong as asked for.
    pub fn gains(&self, r: &LightRecipe, strength: f32) -> Vec<[f32; 3]> {
        let (limit, strength) = (r.limit.clamp(1.0, 8.0), strength.clamp(0.0, 1.0));
        self.flicker
            .iter()
            .zip(&self.trend)
            .map(|(g, e)| {
                let g = if r.colour { *g } else { [g[1]; 3] };
                g.map(|v| (v * e).clamp(1.0 / limit, limit)).map(|v| if strength == 1.0 { v } else { v.powf(strength) })
            })
            .collect()
    }
}

/// Step 1 for the photos of `run`: compare each cell with its own recent past and future, then take
/// the middle opinion of all cells. A headlight on part of the ground is outvoted.
fn flicker(s: &[FrameStats], valid: &[bool], cells: &[usize], half: usize, run: std::ops::Range<usize>) -> Vec<[f32; 3]> {
    let all = run.start.saturating_sub(half)..(run.end + half).min(s.len());
    let wide = all.len();
    let mut out = vec![[1.0; 3]; run.len()];
    let mut votes: Vec<Vec<f32>> = vec![Vec::with_capacity(cells.len()); run.len()];
    // One colour of each cell over the photos, side by side.
    let mut lines = vec![0.0; cells.len() * wide];
    let mut near: Vec<f32> = Vec::with_capacity(2 * half + 1);
    for c in 0..3 {
        for j in all.clone().filter(|&j| s[j].ok) {
            for (line, &k) in lines.chunks_exact_mut(wide).zip(cells) {
                line[j - all.start] = s[j].cells[k][c];
            }
        }
        for line in lines.chunks_exact(wide) {
            let at = |j: usize| line[j - all.start];
            // Those around the photo that may set the level, sorted, moving on photo by photo.
            near.clear();
            near.extend((all.start..(run.start + half).min(all.end)).filter(|&j| valid[j]).map(at));
            near.sort_unstable_by(f32::total_cmp);
            for i in run.clone() {
                if let Some(j) = i.checked_sub(half + 1).filter(|&j| j >= all.start && valid[j]) {
                    near.remove(near.partition_point(|v| *v < at(j)));
                }
                if i + half < all.end && valid[i + half] {
                    near.insert(near.partition_point(|v| *v < at(i + half)), at(i + half));
                }
                if s[i].ok && near.len() >= 3 {
                    let m = near[near.len() / 2];
                    if m > 3.0 && at(i) > 1.5 {
                        votes[i - run.start].push(m / at(i));
                    }
                }
            }
        }
        for (v, o) in votes.iter_mut().zip(&mut out) {
            if v.len() >= 8 {
                o[c] = median(v);
            }
            v.clear();
        }
    }
    out
}

/// Step 2: the factor that takes each photo from its own level to where the light is going there.
/// Photos that do not set the trend follow it too, or they would flash between the others.
fn steer(level: &[f32], valid: &[bool], (trend, sigma): (Trend, f32)) -> Vec<f32> {
    let n = level.len();
    let overall = median(&mut (0..n).filter(|i| valid[*i]).map(|i| level[i]).collect::<Vec<_>>());
    let any = valid.contains(&true);
    let reach = (sigma * 2.5).ceil() as usize;
    let share: Vec<f32> = (0..=reach).map(|d| d as f32 / sigma).map(|d| (-0.5 * d * d).exp()).collect();
    let target = |i: usize| {
        if trend == Trend::Level {
            return any.then_some(overall);
        }
        let (mut a, mut w) = (0.0, 1e-6);
        for j in (i.saturating_sub(reach)..(i + reach + 1).min(n)).filter(|j| valid[*j]) {
            a += level[j] * share[i.abs_diff(j)];
            w += share[i.abs_diff(j)];
        }
        (w > 1e-6).then(|| a / w)
    };
    // Where none is near that sets the trend, a photo stays as step 1 left it.
    (0..n).into_par_iter().with_min_len(500_000 / (2 * reach + 1)).map(|i| target(i).filter(|_| !level[i].is_nan()).map_or(1.0, |t| (t - level[i]).exp())).collect()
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
    fn photos_that_do_not_set_the_light_follow_it() {
        // The light wanders, and photo 30 is under a cloud, so it is not one of those that count.
        let light = |i: usize| (1.0 + 0.3 * (i as f32 / 9.0).sin()) * if i == 30 { 0.75 } else { 1.0 };
        let s: Vec<FrameStats> = (0..60).map(|i| shot(light(i), 1.0, vec![])).collect();
        let mut used = all(60);
        used[30] = false;
        for p in [LightPreset::Site, LightPreset::Sunset] {
            let g = gains(&s, &used, p, 1.0);
            let l = |i: usize| s[i].ground * g[i][1];
            assert!((l(30) / ((l(29) + l(31)) / 2.0) - 1.0).abs() < 0.03, "{p:?}: {} {} {}", l(29), l(30), l(31));
        }
        // With none to go by, all of them stay as they are.
        assert!(gains(&s, &vec![false; 60], LightPreset::Sunset, 1.0).iter().all(|g| *g == [1.0; 3]));
    }

    #[test]
    fn building_site_is_level() {
        let s: Vec<FrameStats> = (0..40).map(|i| shot(0.8 + 0.4 * ((i / 10) % 2) as f32, 1.0, vec![])).collect();
        let g = gains(&s, &all(40), LightPreset::Site, 1.0);
        let l: Vec<f32> = (0..40).map(|i| s[i].luma * g[i][1]).collect();
        assert!(l.iter().all(|v| (v / l[0] - 1.0).abs() < 0.06), "{l:?}");
    }

    /// Step 1 and 2 said plainly, for one photo after the other.
    fn plainly(s: &[FrameStats], calm: &[bool], r: &LightRecipe) -> (Vec<[f32; 3]>, Vec<f32>) {
        let (n, half) = (s.len(), r.window as usize);
        let cells: Vec<usize> = (0..512).filter(|k| (r.from..=r.to).contains(&row_lat(k / 32).0)).collect();
        let around = |i: usize, by: usize| (i.saturating_sub(by)..(i + by + 1).min(n)).filter(|&j| s[j].ok && calm[j]).collect::<Vec<_>>();
        let one = |i: usize, c: usize| {
            let near = around(i, half);
            let ratio = |k: &usize| {
                let m = median(&mut near.iter().map(|&j| s[j].cells[*k][c]).collect::<Vec<_>>());
                (m > 3.0 && s[i].cells[*k][c] > 1.5).then(|| m / s[i].cells[*k][c])
            };
            let mut all: Vec<f32> = if s[i].ok && near.len() >= 3 { cells.iter().filter_map(ratio).collect() } else { vec![] };
            if all.len() >= 8 { median(&mut all) } else { 1.0 }
        };
        let g: Vec<[f32; 3]> = (0..n).map(|i| [0, 1, 2].map(|c| one(i, c))).collect();
        let level = |i: usize| (median(&mut cells.iter().map(|&k| luma(&s[i].cells[k])).collect::<Vec<_>>()).max(0.5) * (g[i][0] + 2.0 * g[i][1] + g[i][2]) / 4.0).ln();
        let trend = (0..n).map(|i| {
            let near = around(i, if r.trend == Trend::Level { n } else { (r.follow * 2.5).ceil() as usize });
            if r.trend == Trend::None || !s[i].ok || near.is_empty() {
                return 1.0;
            }
            let k = |j: usize| (-0.5 * ((j as f32 - i as f32) / r.follow).powi(2)).exp();
            let to = match r.trend {
                Trend::Level => median(&mut near.iter().map(|&j| level(j)).collect::<Vec<_>>()),
                _ => near.iter().map(|&j| level(j) * k(j)).sum::<f32>() / near.iter().map(|&j| k(j)).sum::<f32>(),
            };
            (to - level(i)).exp()
        });
        (g.clone(), trend.collect())
    }

    #[test]
    fn light_kept_from_edit_to_edit_is_as_from_the_start() {
        let mut seed = 7u32;
        let mut dice = move |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % n
        };
        let mut photo = |i: usize| FrameStats { ok: dice(15) > 0, luma: i as f32 + dice(1000) as f32 / 1000.0, cells: (0..512).map(|_| [dice(90) as f32, dice(60) as f32 + 0.5, dice(200) as f32]).collect(), ..Default::default() };
        let mut s: Vec<FrameStats> = (0..90).map(&mut photo).collect();
        s.iter_mut().filter(|s| !s.ok).for_each(|s| s.cells.clear());
        let mut calm = all(90);
        let mut r = LightRecipe::default();
        let mut kept = Light::default();
        for (k, step) in ["", "out", "more photos", "trend", "out", "level", "back", "window", "out", "band", "more photos", "follow", "none"].into_iter().enumerate() {
            match step {
                "out" => [k * 7, k * 7 + 1, 80 - k].into_iter().for_each(|i| calm[i] = false),
                "back" => calm.fill(true),
                "more photos" => {
                    s.extend((0..80).map(|i| FrameStats { luma: 500.0 + (k * 100 + i) as f32, ..s[i % 40].clone() }).collect::<Vec<_>>());
                    calm.resize(s.len(), true);
                }
                "trend" => (r.trend, r.follow) = (Trend::Follow, 6.0),
                "level" => r.trend = Trend::Level,
                "window" => r.window = 17,
                "band" => (r.from, r.to) = (-90.0, 90.0),
                "follow" => (r.trend, r.follow) = (Trend::Follow, 40.0),
                "none" => r.trend = Trend::None,
                _ => {}
            }
            assert!(!kept.fits(&s, &calm, &r), "{step}");
            kept.update(&s, &calm, &r);
            assert!(kept.fits(&s, &calm, &r));
            let (flicker, trend) = plainly(&s, &calm, &r);
            assert_eq!(kept.flicker, flicker, "{step}");
            let far = kept.trend.iter().zip(&trend).map(|(a, b)| (a / b - 1.0).abs()).fold(0.0, f32::max);
            assert!(far < 1e-4, "{step}: {far}");
            // Only photos near the change were asked for again.
            if step == "out" {
                let mut spoilt = kept.clone();
                spoilt.flicker[60] = [9.0; 3];
                calm[20] = !calm[20];
                spoilt.update(&s, &calm, &r);
                assert_eq!(spoilt.flicker[60], [9.0; 3], "photo 60 has nothing to do with photo 20");
                calm[20] = !calm[20];
            }
        }
    }

    #[test]
    fn presets_are_recipes_and_custom_follows_its_recipe() {
        let mut s = plain(40);
        for (i, f) in s.iter_mut().enumerate() {
            if i % 5 == 0 {
                *f = shot(1.3, 1.0, vec![]);
            }
        }
        let used = all(40);
        assert_eq!(gains(&s, &used, LightPreset::Sunset, 1.0), gains_with(&s, &used, &LightPreset::Sunset.recipe(), 1.0));
        // A tight limit caps the correction.
        let tight = gains_with(&s, &used, &LightRecipe { limit: 1.05, ..Default::default() }, 1.0);
        assert!(tight.iter().all(|g| g.iter().all(|v| (1.0 / 1.05 - 1e-4..=1.05 + 1e-4).contains(v))));
        let free = gains_with(&s, &used, &LightRecipe::default(), 1.0);
        assert!(free[0][1] < 0.85, "{:?}", free[0]);
        // Without colour, all three match.
        let grey = gains_with(&s, &used, &LightRecipe { colour: false, ..Default::default() }, 1.0);
        assert!(grey.iter().all(|g| g[0] == g[1] && g[1] == g[2]));
        let (flicker, trend) = light_steps(&s, &used, &LightRecipe { trend: Trend::Level, ..Default::default() });
        assert_eq!((flicker.len(), trend.len()), (40, 40));
        assert!(flicker[0] < 0.85);
    }

    /// A night without a moon: the ground is at about 8 of 255, less than the noise.
    #[test]
    fn faint_flicker_on_dark_ground_is_evened_out() {
        let light = |i: usize| 0.085 * (0.97 + 0.005 * (i * 7919 % 13) as f32);
        let s: Vec<FrameStats> = (0..30).map(|i| measure(&frame(&Scene { light: light(i), noise: 3.0, seed: i as u32, ..Default::default() }, 1280, 640))).collect();
        assert!((6.0..10.0).contains(&s[0].ground), "{}", s[0].ground);
        let g = gains(&s, &all(30), LightPreset::Starlight, 1.0);
        let flicker = |f: &dyn Fn(usize) -> f32| (1..30).map(|i| (f(i) / f(i - 1) - 1.0).abs()).sum::<f32>() / 29.0 * 100.0;
        let (before, after) = (flicker(&light), flicker(&|i| light(i) * g[i][1]));
        assert!(before > 1.5 && after < 0.8, "{before:.1}% became {after:.1}%");
    }
}
