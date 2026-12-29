//! Answers "what does the video show at second t": which photos, how they are mixed,
//! and where the camera looks. Preview and export both ask here.

use crate::align::WEAK;
use crate::analyze::{judge, Light, LightPreset, Reason, Verdict};
use crate::ingest::{Analysis, GapMethod};
use crate::project::{Adjust, AlignEdit, AlignMode, Blend, Ease, GapChoice, Join, Key, Pace, Project, Sample, Smooth, SpeedPoint, SpeedTrack, Take};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use crate::rot::{Pose, Span};
use anyhow::{bail, Result};
use rayon::prelude::*;

/// Longer gaps are closed instead of invented.
pub const MAX_FILL: usize = 3;
/// Photos mixed by the motion trail.
const TRAIL: usize = 5;
/// The most photos mixed when all that pass are.
const MOST: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slot {
    Real(usize),
    /// A removed photo, rebuilt between `a` and `b`.
    Fill { a: usize, b: usize, t: f32 },
}
impl Slot {
    pub fn pos(&self) -> f32 {
        match *self {
            Slot::Real(i) => i as f32,
            Slot::Fill { a, b, t } => a as f32 + (b - a) as f32 * t,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Warp {
    pub a: usize,
    pub b: usize,
    /// Moves the sample point by this many times the motion from a to b.
    pub k: f32,
}

/// One photo's share in the output picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub frame: usize,
    pub weight: f32,
    pub warp: Option<Warp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub fov: f32,
    pub warmth: f32,
}

pub struct Timeline {
    pub verdicts: Vec<Verdict>,
    /// After the user's decisions.
    pub used: Vec<bool>,
    pub slots: Vec<Slot>,
    /// Second at which each step starts, [`STEPS`] to a slot, plus the end.
    starts: Vec<f64>,
    pub rate: f32,
    /// Seconds the video can last with these photos and speeds, at least and at most.
    pub shortest: f64,
    pub longest: f64,
    pub poses: Vec<Pose>,
    /// For the light lane, as shown. The renderer wants them linear.
    pub gains: Vec<[f32; 3]>,
    /// The two steps the factors come from. Empty while the light is left as it is.
    pub light: Arc<Light>,
    pub closed_gaps: usize,
    /// Every gap in the section: first missing photo, how many, and whether it is filled.
    pub gaps: Vec<(usize, usize, bool)>,
    gap: GapMethod,
    /// AI pictures that exist, and those the video shows, in order.
    made: HashSet<usize>,
    pub ai: Vec<usize>,
    gap_each: BTreeMap<u32, GapChoice>,
    smooth: Vec<Smooth>,
    blend: Blend,
    segments: Vec<Segment>,
    /// Moves mixed or added on top of the ones that take over, lowest first.
    overs: Vec<Over>,
    ease: f32,
    base: Camera,
    /// With their places counted as in [`even`].
    keys: Vec<crate::project::Key>,
    /// Photos left out for good: the last before, the first after, and how far the moves turn there.
    skips: Vec<(f32, f32, Camera)>,
    pub span: Span,
    /// For plain photos: the left, right, bottom and top of what every used photo shows, at
    /// distance 1. The view stays inside, so no edge comes into the picture.
    room: [f32; 4],
    aspect: f32,
    /// For plain photos: how far they are turned to be straight, in degrees.
    lean: f32,
}

struct Segment {
    from: f32,
    to: f32,
    path: Arc<Vec<Sample>>,
    /// Whole turns, sideways and rolled, that let the view go on from the segment before.
    turns: [f32; 2],
}

struct Over {
    from: f32,
    to: f32,
    path: Arc<Vec<Sample>>,
    join: Join,
    strength: f32,
    /// Spans of moves higher up that take over, and so hide this one.
    above: Vec<(f32, f32)>,
    /// Whole turns that bring it nearest to each segment below, each from a photo on.
    turns: Vec<Vec<(f32, [f32; 2])>>,
}

/// What takes long to work out, kept from one edit to the next. It is made anew only when what it
/// comes from is another.
#[derive(Default)]
pub struct Kept {
    light: Arc<Light>,
    /// Smoothed moves, each behind the recording and the changes it was made from.
    paths: Vec<(Arc<Vec<Sample>>, Adjust, f32, Arc<Vec<Sample>>)>,
    turns: Option<(AlignEdit, Vec<Option<crate::align::Match>>, Vec<Pose>)>,
    /// The AI pictures there were when so many had been made since the app began.
    pictures: Option<(u64, Arc<HashSet<usize>>)>,
}

impl Kept {
    /// The AI pictures in this cache. It is only looked through again once more were made.
    pub fn pictures(&mut self, cache: &Path) -> Arc<HashSet<usize>> {
        let so_far = crate::ai::so_far();
        match &self.pictures {
            Some((n, all)) if *n == so_far => all.clone(),
            _ => self.pictures.insert((so_far, Arc::new(crate::ai::there(cache)))).1.clone(),
        }
    }

    fn path(&mut self, t: &Take) -> Arc<Vec<Sample>> {
        if let Some(k) = self.paths.iter().find(|k| Arc::ptr_eq(&k.0, &t.samples) && k.1 == t.adjust && k.2 == t.smoothing) {
            return k.3.clone();
        }
        let path = Arc::new(smoothed(&t.path(), t.smoothing));
        self.paths.push((t.samples.clone(), t.adjust.clone(), t.smoothing, path.clone()));
        path
    }

    fn turns(&mut self, p: &Project, a: &Analysis, n: usize) -> Vec<Pose> {
        match &self.turns {
            Some((align, matches, turns)) if turns.len() == n && *align == p.align && *matches == a.matches => turns.clone(),
            _ => self.turns.insert((p.align.clone(), a.matches.clone(), corrections(p, a, n))).2.clone(),
        }
    }
}

impl Timeline {
    pub fn build(p: &Project, a: &Analysis) -> Result<Timeline> {
        Self::build_with(p, a, &|_| false, false)
    }

    /// `made` says which AI pictures exist. With the in-betweener (`tool`), AI fills short gaps
    /// by default, and pictures not made yet are listed to be made.
    pub fn build_with(p: &Project, a: &Analysis, made: &dyn Fn(usize) -> bool, tool: bool) -> Result<Timeline> {
        Self::build_from(p, a, made, tool, &mut Kept::default())
    }

    /// The same, with what was kept from the edit before.
    pub fn build_from(p: &Project, a: &Analysis, made: &dyn Fn(usize) -> bool, tool: bool, kept: &mut Kept) -> Result<Timeline> {
        let n = a.stats.len().min(p.set.files.len());
        let (verdicts, used) = Self::chosen(p, a);
        let (from, to) = (p.section[0] as usize, (p.section[1] as usize).min(n));
        let (slots, gaps) = slots(&used, from, to, &p.gaps);
        let closed_gaps = gaps.iter().filter(|g| !g.2).count();
        if slots.is_empty() {
            bail!("No photos left in this section. Bring some back or pick a longer section.");
        }
        let slow: Vec<f64> = steps(&slots).into_iter().map(|f| 1.0 / (speed_at(p, f).max(0.01) as f64 * STEPS as f64)).collect();
        let total: f64 = slow.iter().sum();
        let (shortest, longest) = reach(slots.len(), total);
        let rate = pace(p.pace, slots.len(), total);
        let mut starts = vec![0.0];
        for s in &slow {
            starts.push(starts.last().unwrap() + s / rate as f64);
        }
        let (light, gains) = if p.light.preset == LightPreset::Off {
            (Default::default(), vec![[1.0; 3]; n])
        } else {
            // A photo of another brightness does not set the level. One that is hard to line up may.
            let odd = |v: &Verdict| matches!(v, Verdict::Out { .. } | Verdict::Review { reason: Reason::Brighter | Reason::Darker, .. });
            let calm: Vec<bool> = verdicts.iter().zip(&used).map(|(v, u)| *u && !odd(v)).collect();
            let r = p.light_recipe();
            if !kept.light.fits(&a.stats[..n], &calm, &r) {
                Arc::make_mut(&mut kept.light).update(&a.stats[..n], &calm, &r);
            }
            (kept.light.clone(), kept.light.gains(&r, p.light.strength))
        };
        let moves = live(p, kept);
        let mut t = Timeline {
            poses: kept.turns(p, a, n),
            gains,
            light,
            segments: segments(&moves, p.ease),
            overs: overs(&moves),
            verdicts,
            used,
            slots,
            starts,
            rate,
            shortest,
            longest,
            closed_gaps,
            gaps,
            gap: p.gap.or(if tool { Some(GapMethod::Ai) } else { a.gap }).unwrap_or(GapMethod::Blend),
            made: HashSet::new(),
            ai: vec![],
            gap_each: p.gaps.clone(),
            smooth: p.smooth.clone(),
            blend: p.blend,
            ease: p.ease.max(0.0),
            base: Camera { yaw: p.view.yaw, pitch: p.view.pitch, roll: 0.0, fov: p.view.fov, warmth: 0.0 },
            keys: vec![],
            skips: vec![],
            span: p.set.span(),
            room: [0.0; 4],
            aspect: p.view.aspect,
            lean: p.view.level_roll,
        };
        t.skips = t.gaps.iter().filter(|g| !g.2 && g.0 > from && g.0 + g.1 < to).map(|g| (g.0 as f32 - 1.0, (g.0 + g.1) as f32, Camera::default())).collect();
        t.keys = p.keys.iter().map(|k| Key { f: t.even(k.f), ..k.clone() }).collect();
        for i in 0..t.skips.len() {
            let (a, b, _) = t.skips[i];
            // Where one move takes over from another there, the view changes on purpose.
            let changes = t.segments.iter().any(|s| s.from > a && s.from < b);
            if !t.segments.is_empty() && !changes || !t.overs.is_empty() && !changes {
                let (x, y) = (t.recorded(a), t.recorded(b));
                t.skips[i].2 = Camera { yaw: short(y.yaw - x.yaw), pitch: y.pitch - x.pitch, roll: short(y.roll - x.roll), fov: (y.fov / x.fov).ln(), warmth: y.warmth - x.warmth };
            }
        }
        t.room = t.shared(from, to);
        t.decide_turns();
        t.made = t.ai_between().into_iter().filter(|i| made(*i)).collect();
        if tool {
            t.ai = t.ai_shown(crate::export::FPS);
        }
        Ok(t)
    }

    /// What the app thinks of each photo read so far, and which are used after the user's decisions.
    pub fn chosen(p: &Project, a: &Analysis) -> (Vec<Verdict>, Vec<bool>) {
        let n = a.stats.len().min(p.set.files.len());
        // Photos that are not to be lined up can't be hard to line up.
        let matches = if p.align.on { &a.matches[..n.min(a.matches.len())] } else { &[] };
        let mut verdicts = judge(&a.stats[..n], matches, p.threshold);
        // Photos not read yet are simply not there yet.
        verdicts.truncate(n);
        let used = verdicts
            .iter()
            .enumerate()
            .map(|(i, v)| a.stats[i].ok && p.decisions.get(&(i as u32)).copied().unwrap_or(!matches!(v, Verdict::Out { .. })))
            .collect();
        (verdicts, used)
    }

    /// AI pictures the video shows that are not made yet, in order.
    pub fn wanted_ai(&self) -> Vec<usize> {
        self.ai.iter().copied().filter(|i| !self.made.contains(i)).collect()
    }

    /// The same for a video of `fps` pictures a second, which shows more of them.
    pub fn wanted_ai_at(&self, fps: u32) -> Vec<usize> {
        self.ai_shown(fps).into_iter().filter(|i| !self.made.contains(i)).collect()
    }

    /// Whether AI pictures may show from slot `i` on.
    fn ai_from(&self, i: usize) -> bool {
        match (self.slots[i], self.slots.get(i + 1)) {
            // Flow from photo to photo draws gaps its own way.
            (Slot::Fill { a, t, .. }, _) => t > 0.0 && self.uses_ai(a) && self.blend != Blend::Flow,
            (Slot::Real(a), Some(&Slot::Real(b))) => self.smooth_per(a, b).is_some(),
            _ => false,
        }
    }

    /// Every AI picture there could be in these gaps and between these photos.
    fn ai_between(&self) -> Vec<usize> {
        let mut ids = vec![];
        for i in (0..self.slots.len()).filter(|i| self.ai_from(*i)) {
            match (self.slots[i], self.slots.get(i + 1)) {
                (Slot::Fill { a, b, t }, _) => ids.push(crate::ai::made_id(a, b, t)),
                (Slot::Real(a), Some(&Slot::Real(b))) => {
                    let per = self.smooth_per(a, b).unwrap_or(0);
                    ids.extend((1..=per).map(|j| crate::ai::made_id(a, b, j as f32 / (per + 1) as f32)));
                }
                _ => {}
            }
        }
        ids
    }

    /// The AI pictures in a video of `fps` pictures a second, made or not, in order. Where photos
    /// go by quickly, few of those between them are ever seen.
    pub fn ai_shown(&self, fps: u32) -> Vec<usize> {
        let n = self.slots.len();
        let Some(first) = (0..n).find(|i| self.ai_from(*i)) else { return vec![] };
        let last = (first..n).rev().find(|i| self.ai_from(*i)).unwrap_or(first);
        // A trail begins before its photos and holds on to them.
        let (from, to) = (self.starts[first.saturating_sub(TRAIL) * STEPS], self.starts[(last + TRAIL).min(n) * STEPS]);
        let total = (self.duration() * fps as f64).round().max(1.0) as u64;
        let mut ids: Vec<usize> = ((from * fps as f64) as u64..total)
            .map(|k| k as f64 / fps as f64)
            .take_while(|t| *t <= to)
            .flat_map(|t| self.mixed(t, &|_| true))
            .map(|l| l.frame)
            .filter(|i| crate::ai::is_made(*i))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// How many AI pictures go between these two photos, if they are smoothed.
    /// Only next to each other, and only where photos fade into each other.
    fn smooth_per(&self, a: usize, b: usize) -> Option<usize> {
        if b != a + 1 || self.blend != Blend::Crossfade {
            return None;
        }
        self.smooth.iter().rev().find(|r| a >= r.from as usize && b <= r.to as usize).map(|r| r.per as usize)
    }

    /// Between photos `a` and `b`, `k` of the way: the two nearest of them and the AI
    /// pictures `there` are between them. None when there are none.
    fn smoothed(&self, i: usize, k: f32, there: &dyn Fn(usize) -> bool) -> Option<[Layer; 2]> {
        let (Slot::Real(a), Some(&Slot::Real(b))) = (self.slots[i], self.slots.get(i + 1)) else { return None };
        let per = self.smooth_per(a, b)?;
        let mut nodes = vec![(0.0, a)];
        for j in 1..=per {
            let t = j as f32 / (per + 1) as f32;
            let id = crate::ai::made_id(a, b, t);
            if there(id) {
                nodes.push((t, id));
            }
        }
        nodes.push((1.0, b));
        if nodes.len() == 2 {
            return None;
        }
        let w = nodes.windows(2).find(|w| k <= w[1].0).unwrap_or(&nodes[nodes.len() - 2..]);
        let u = ((k - w[0].0) / (w[1].0 - w[0].0)).clamp(0.0, 1.0);
        Some([Layer { frame: w[0].1, weight: 1.0 - u, warp: None }, Layer { frame: w[1].1, weight: u, warp: None }])
    }

    fn choice(&self, a: usize) -> Option<GapChoice> {
        self.gap_each.get(&(a as u32 + 1)).copied()
    }

    /// Whether the gap after photo `a` is filled by AI pictures, once they are made.
    fn uses_ai(&self, a: usize) -> bool {
        self.choice(a).map_or(self.gap == GapMethod::Ai, |c| c == GapChoice::Ai)
    }

    /// Reference world to photo, for a photo or a made picture between two.
    pub fn turn(&self, i: usize) -> crate::rot::M3 {
        match crate::ai::made_of(i) {
            Some((a, b, t)) => {
                let (p, q) = (self.poses[a], self.poses[b]);
                Pose::new(p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t, p.z + (q.z - p.z) * t).mat()
            }
            None => self.poses[i].mat(),
        }
    }

    /// Light factors as shown, for a photo or a made picture between two.
    pub fn gain(&self, i: usize) -> [f32; 3] {
        match crate::ai::made_of(i) {
            Some((a, b, t)) => std::array::from_fn(|c| self.gains[a][c] + (self.gains[b][c] - self.gains[a][c]) * t),
            None => self.gains[i],
        }
    }

    pub fn duration(&self) -> f64 {
        *self.starts.last().unwrap()
    }

    /// Slot position at a moment of the video, with fraction.
    fn slot_at(&self, t: f64) -> f32 {
        let t = t.clamp(0.0, self.duration());
        let i = self.starts.partition_point(|s| *s <= t).saturating_sub(1).min(self.starts.len() - 2);
        let len = self.starts[i + 1] - self.starts[i];
        ((i as f32 + ((t - self.starts[i]) / len).clamp(0.0, 1.0) as f32) / STEPS as f32).min(self.slots.len() as f32 - 1.0)
    }

    /// Photo position at a moment of the video.
    pub fn photo_at(&self, t: f64) -> f32 {
        let s = self.slot_at(t);
        let i = s as usize;
        let a = self.slots[i].pos();
        let b = self.slots[(i + 1).min(self.slots.len() - 1)].pos();
        a + (b - a) * (s - i as f32)
    }

    /// Moment of the video that shows a photo position.
    pub fn time_of(&self, f: f32) -> f64 {
        let i = self.slots.partition_point(|s| s.pos() <= f);
        if i == 0 {
            return 0.0;
        }
        if i == self.slots.len() {
            return self.starts[(i - 1) * STEPS];
        }
        let (a, b) = (self.slots[i - 1].pos(), self.slots[i].pos());
        let s = ((i - 1) as f32 + (f - a) / (b - a)) * STEPS as f32;
        let k = (s as usize).min(self.starts.len() - 2);
        self.starts[k] + (self.starts[k + 1] - self.starts[k]) * (s - k as f32) as f64
    }

    fn slot_layers(&self, i: usize, w: f32, there: &dyn Fn(usize) -> bool, out: &mut Vec<Layer>) {
        if w <= 0.0 {
            return;
        }
        match self.slots[i] {
            Slot::Real(f) => out.push(Layer { frame: f, weight: w, warp: None }),
            Slot::Fill { a, b, t } => {
                if self.uses_ai(a) {
                    let id = crate::ai::made_id(a, b, t);
                    if there(id) {
                        out.push(Layer { frame: id, weight: w, warp: None });
                        return;
                    }
                }
                // AI pictures not made yet, or no in-betweener: motion stands in.
                let motion = match self.choice(a) {
                    Some(c) => matches!(c, GapChoice::Motion | GapChoice::Ai),
                    None => matches!(self.gap, GapMethod::Motion | GapMethod::Ai),
                };
                let warp = |k| motion.then_some(Warp { a, b, k });
                out.push(Layer { frame: a, weight: w * (1.0 - t), warp: warp(-t) });
                out.push(Layer { frame: b, weight: w * t, warp: warp(1.0 - t) });
            }
        }
    }

    /// Photos to mix at a moment. Weights add up to 1.
    pub fn layers(&self, t: f64) -> Vec<Layer> {
        self.mixed(t, &|i| self.made.contains(&i))
    }

    /// The same with these AI pictures `there`.
    fn mixed(&self, t: f64, there: &dyn Fn(usize) -> bool) -> Vec<Layer> {
        let s = self.slot_at(t);
        let (i, k) = (s as usize, s.fract());
        let last = self.slots.len() - 1;
        let mut out = Vec::with_capacity(4);
        match self.blend {
            Blend::Hold => self.slot_layers(i, 1.0, there, &mut out),
            Blend::Crossfade => match self.smoothed(i, k, there) {
                Some(l) => out.extend(l),
                None => {
                    self.slot_layers(i, 1.0 - k, there, &mut out);
                    self.slot_layers((i + 1).min(last), k, there, &mut out);
                }
            },
            Blend::Trail => {
                let n = TRAIL as f32;
                for d in 0..=TRAIL {
                    let j = i as isize + 1 - d as isize;
                    let w = if d == 0 { k } else if d == TRAIL { 1.0 - k } else { 1.0 };
                    self.slot_layers(j.clamp(0, last as isize) as usize, w / n, there, &mut out);
                }
            }
            Blend::All => {
                // From this picture to the next, at the usual 30 a second.
                let to = self.slot_at(t + 1.0 / crate::export::FPS as f64);
                let long = to - s;
                if long <= 1.0 {
                    self.slot_layers(i, 1.0 - k, there, &mut out);
                    self.slot_layers((i + 1).min(last), k, there, &mut out);
                } else {
                    // How much of the time each is seen while one melts into the next.
                    let until = |x: f32| if x <= 0.0 { 0.5 * (1.0 + x).max(0.0).powi(2) } else { 1.0 - 0.5 * (1.0 - x).max(0.0).powi(2) };
                    let all: Vec<(usize, f32)> = (i..=(to.ceil() as usize).min(last)).map(|j| (j, (until(to - j as f32) - until(s - j as f32)) / long)).collect();
                    // More would take too long, so of those evenly spread ones stand for the rest.
                    let n = all.len().min(MOST);
                    for part in 0..n {
                        let near = &all[part * all.len() / n..(part + 1) * all.len() / n];
                        self.slot_layers(near[near.len() / 2].0, near.iter().map(|v| v.1).sum(), there, &mut out);
                    }
                }
            }
            Blend::Flow => {
                let f = self.photo_at(t);
                let a = (0..=f.floor() as usize).rev().find(|&j| self.used[j]);
                let b = (f.floor() as usize + 1..self.used.len()).find(|&j| self.used[j]);
                match (a, b) {
                    (Some(a), Some(b)) if b - a <= MAX_FILL + 1 && f > a as f32 => {
                        let t = (f - a as f32) / (b - a) as f32;
                        out.push(Layer { frame: a, weight: 1.0 - t, warp: Some(Warp { a, b, k: -t }) });
                        out.push(Layer { frame: b, weight: t, warp: Some(Warp { a, b, k: 1.0 - t }) });
                    }
                    _ => {
                        self.slot_layers(i, 1.0 - k, there, &mut out);
                        self.slot_layers((i + 1).min(last), k, there, &mut out);
                    }
                }
            }
        }
        merge(out)
    }

    /// Used photos around a moment, nearest first, for noise cleanup and passers-by. At the start
    /// and the end, where one side has too few, the other makes up for it.
    pub fn around(&self, f: f32, before: usize, after: usize) -> Vec<usize> {
        let (c, all) = ((f.round() as usize).min(self.used.len() - 1), before + after + 1);
        let mut v: Vec<usize> = (0..=c).rev().filter(|&i| self.used[i]).take(all).collect();
        let a: Vec<usize> = (c + 1..self.used.len()).filter(|&i| self.used[i]).take(all).collect();
        v.truncate((before + 1).max(all.saturating_sub(a.len())));
        let left = all - v.len();
        v.extend(a.into_iter().take(left));
        v.sort_by_key(|&i| i.abs_diff(c));
        v
    }

    pub fn camera(&self, f: f32) -> Camera {
        self.within(self.asked(f))
    }

    /// The view that moves and keyframes ask for, also where a plain photo does not reach.
    pub fn asked(&self, f: f32) -> Camera {
        let mut c = self.without_keys(f);
        if let Some(k) = key_at(&self.keys, self.even(f)) {
            c.yaw += k.yaw;
            c.pitch = crate::rot::tilt(c.pitch + k.pitch);
            c.roll += k.roll;
            c.fov = (c.fov * 2f32.powf(-k.zoom)).clamp(2.0, 170.0);
            c.warmth = k.warmth;
        }
        c
    }

    /// What all used photos from `from` to `to` show once they are lined up. A photo that is
    /// far off may cost at most a fifth on each side.
    fn shared(&self, from: usize, to: usize) -> [f32; 4] {
        let Span::Window { x, y } = self.span else { return [0.0; 4] };
        let mut r = [-x, x, -y, y];
        for m in (from..to).filter(|&i| self.used[i]).map(|i| crate::rot::transpose(&self.poses[i].mat())) {
            let at = |sx: f32, sy: f32| {
                let d = crate::rot::apply(&m, [sx * x, sy * y, 1.0]);
                let z = d[2].max(0.1);
                (d[0] / z, d[1] / z)
            };
            let (tl, tr, bl, br) = (at(-1.0, 1.0), at(1.0, 1.0), at(-1.0, -1.0), at(1.0, -1.0));
            r[0] = r[0].max(tl.0.max(bl.0));
            r[1] = r[1].min(tr.0.min(br.0));
            r[2] = r[2].max(bl.1.max(br.1));
            r[3] = r[3].min(tl.1.min(tr.1));
        }
        [r[0].min(-0.6 * x), r[1].max(0.6 * x), r[2].min(-0.6 * y), r[3].max(0.6 * y)]
    }

    /// Keeps a view of plain photos inside them: zoomed in enough, and not past a side.
    pub fn within(&self, mut c: Camera) -> Camera {
        if self.span == Span::Sphere {
            return c;
        }
        let [left, right, bottom, top] = self.room;
        let e = crate::render::extents(crate::project::Projection::Flat, c.fov, self.aspect);
        let turned = (c.roll - self.lean).to_radians();
        let (s, k) = (turned.sin().abs(), turned.cos().abs());
        let (w, h) = (e[0] * k + e[1] * s, e[0] * s + e[1] * k);
        let z = 1f32.min((right - left) * 0.5 / w).min((top - bottom) * 0.5 / h);
        if z < 1.0 {
            c.fov = (e[0].max(e[1]) * z).atan().to_degrees() * 2.0;
        }
        let keep = |at: f32, lo: f32, hi: f32, half: f32| {
            let (lo, hi) = (lo + half, hi - half);
            if lo > hi { (lo + hi) * 0.5 } else { at.clamp(lo, hi) }
        };
        // Directions follow the straightened horizon, the room the sides of the photo.
        let (ls, lk) = self.lean.to_radians().sin_cos();
        let at = |deg: f32| deg.clamp(-85.0, 85.0).to_radians().tan();
        let (x, y) = (at((c.yaw + 180.0).rem_euclid(360.0) - 180.0), at(c.pitch));
        let (x, y) = (keep(x * lk - y * ls, left, right, w * z), keep(x * ls + y * lk, bottom, top, h * z));
        c.yaw = (x * lk + y * ls).atan().to_degrees();
        c.pitch = (y * lk - x * ls).atan().to_degrees();
        c
    }

    /// A place counted in photos that are shown. Those left out for good are one step together, so
    /// a pan goes on evenly where time jumps.
    pub fn even(&self, f: f32) -> f32 {
        let mut less = 0.0;
        for &(a, b, _) in self.skips.iter().take_while(|s| s.0 < f) {
            less += (f.min(b) - a) * (1.0 - 1.0 / (b - a));
        }
        f - less
    }

    /// The photo at such a place.
    pub fn uneven(&self, g: f32) -> f32 {
        let mut f = g;
        for &(a, b, _) in self.skips.iter() {
            if f <= a {
                break;
            }
            f = if f < a + 1.0 { a + (f - a) * (b - a) } else { f + b - a - 1.0 };
        }
        f
    }

    /// The framing before hand corrections: the takes, or the default view. What a move would turn at
    /// once where photos are left out, it turns in the photos around them.
    pub fn without_keys(&self, f: f32) -> Camera {
        const AROUND: f32 = 15.0;
        let mut c = self.recorded(f);
        for (i, &(a, b, d)) in self.skips.iter().enumerate() {
            let before = AROUND.min(if i > 0 { (a - self.skips[i - 1].1) * 0.5 } else { f32::MAX });
            let after = AROUND.min(self.skips.get(i + 1).map_or(f32::MAX, |n| (n.0 - b) * 0.5));
            let k = if f <= a {
                0.5 * smooth(1.0 - (a - f) / before.max(1e-3))
            } else if f >= b {
                -0.5 * smooth(1.0 - (f - b) / after.max(1e-3))
            } else {
                0.5 - (f - a) / (b - a)
            };
            if k != 0.0 {
                c.yaw += d.yaw * k;
                c.pitch += d.pitch * k;
                c.roll += d.roll * k;
                c.fov *= (d.fov * k).exp();
                c.warmth += d.warmth * k;
            }
        }
        c
    }

    fn recorded(&self, f: f32) -> Camera {
        let i = self.segments.partition_point(|s| s.to <= f).min(self.segments.len().saturating_sub(1));
        // Within half an ease of a border, mix with the view on the other side.
        let (before, after) = (self.half(i), self.half(i + 1));
        if before > 0.0 && f < self.segments[i].from + before {
            let x = (f - self.segments[i].from + before) / (before * 2.0);
            return mix(self.view_on(i - 1, f), self.view_on(i, f), smooth(x));
        }
        if after > 0.0 && f > self.segments[i].to - after {
            let x = (f - self.segments[i].to + after) / (after * 2.0);
            return mix(self.view_on(i, f), self.view_on(i + 1, f), smooth(x));
        }
        self.view_on(i, f)
    }

    /// Half of the ease at the beginning of segment `i`. A short move eases over no more than half
    /// of itself, so that its way in and its way out never meet.
    fn half(&self, i: usize) -> f32 {
        if i == 0 || i >= self.segments.len() {
            return 0.0;
        }
        let room = |k: usize| if k == 0 || k + 1 == self.segments.len() { f32::MAX } else { (self.segments[k].to - self.segments[k].from) * 0.5 };
        (self.ease * 0.5).min(room(i - 1)).min(room(i))
    }

    /// The view with segment `i` below, or the default view when no move takes over, and the other
    /// moves on top.
    fn view_on(&self, i: usize, f: f32) -> Camera {
        let mut c = self.stacked(i, f, self.overs.len());
        if let Some(s) = self.segments.get(i) {
            c.yaw += s.turns[0];
            c.roll += s.turns[1];
        }
        c
    }

    /// How much one of the moves on top counts at a photo. Those above it that take over hide it.
    fn weight(&self, o: &Over, f: f32) -> f32 {
        let hidden = o.above.iter().map(|&(a, b)| presence(a, b, f, self.ease)).fold(0.0, f32::max);
        presence(o.from, o.to, f, self.ease) * o.strength * (1.0 - hidden)
    }

    /// The same with only the lowest `n` of the moves on top, and as many turns round as recorded.
    fn stacked(&self, i: usize, f: f32, n: usize) -> Camera {
        let mut c = self.segments.get(i).map_or(self.base, |s| s.at(f));
        for o in &self.overs[..n] {
            let w = self.weight(o, f);
            if w <= 0.0 {
                continue;
            }
            let s = sample(&o.path, f);
            match o.join {
                Join::Mix => {
                    let [yaw, roll] = o.turns[i][o.turns[i].partition_point(|t| t.0 <= f).max(1) - 1].1;
                    c = mix(c, Camera { yaw: s.yaw + yaw, pitch: s.pitch, roll: s.roll + roll, fov: s.fov, warmth: c.warmth }, w);
                }
                Join::Add => {
                    let s0 = sample(&o.path, o.from);
                    c.yaw += (s.yaw - s0.yaw) * w;
                    c.pitch = crate::rot::tilt(c.pitch + (s.pitch - s0.pitch) * w);
                    c.roll += (s.roll - s0.roll) * w;
                    c.fov = (c.fov * (s.fov / s0.fov.max(0.1)).powf(w)).clamp(2.0, 170.0);
                }
                Join::Replace => {}
            }
        }
        c
    }

    /// Decides which way round views are mixed: the one that is short at most of the photos, and that
    /// one for all of them. Looked for at every photo, it would change where two views get half a
    /// turn apart, and the picture would flip over.
    fn decide_turns(&mut self) {
        let last = self.segments.len().saturating_sub(1);
        for k in 0..self.overs.len() {
            // Where a move below comes in or goes, another way may be the short one.
            let below = self.overs[..k].iter().filter(|o| o.join == Join::Mix).flat_map(|o| o.above.iter().copied().chain([(o.from, o.to)]));
            let news: Vec<f32> = below.map(|(a, b)| (a, b, self.ease.min((b - a) * 0.5) * 0.5)).flat_map(|(a, b, e)| [a + e, b - e]).collect();
            for i in 0..=last {
                let o = &self.overs[k];
                let from = if i == 0 { o.from } else { o.from.max(self.segments[i].from - self.half(i)) };
                let to = if i == last { o.to } else { o.to.min(self.segments[i].to + self.half(i + 1)) };
                let n = if o.join == Join::Mix && to > from { (to - from).clamp(64.0, 512.0) as usize } else { 0 };
                let step = (to - from) / n.max(1) as f32;
                let at: Vec<(f32, f32)> = (0..n).map(|j| from + step * (j as f32 + 0.5)).map(|f| (f, self.weight(o, f))).collect();
                // Where it is not seen, or nothing but it, all ways look the same. So there it can change.
                let counts = |w: f32| w * (1.0 - w);
                let on = |a: &(f32, f32), b: &(f32, f32)| counts(a.1) > 1e-4 && counts(b.1) > 1e-4 && !news.iter().any(|n| *n > a.0 && *n <= b.0);
                let mut turns = vec![(from, [0.0; 2])];
                for part in at.chunk_by(on).filter(|p| counts(p[0].1) > 1e-4) {
                    let own = |f: f32| Camera { yaw: sample(&o.path, f).yaw, roll: sample(&o.path, f).roll, ..self.base };
                    let pairs: Vec<(Camera, Camera, f32)> = part.iter().map(|&(f, w)| (self.stacked(i, f, k), own(f), counts(w))).collect();
                    turns.push((part[0].0 - step, nearest(&pairs)));
                }
                self.overs[k].turns.push(turns);
            }
        }
        for i in 1..=last {
            let f = self.segments[i].from;
            self.segments[i].turns = nearest(&[(self.view_on(i - 1, f), self.view_on(i, f), 1.0)]);
        }
    }

    /// Photos where the way into or out of a move begins or ends, and photos where the view cuts.
    pub fn corners(&self) -> (Vec<f32>, Vec<f32>) {
        let (mut bends, mut cuts) = (vec![], vec![]);
        for (f, h) in (1..self.segments.len()).map(|i| (self.segments[i].from, self.half(i))) {
            if h > 0.0 { bends.extend([f - h, f + h]) } else { cuts.push(f) }
        }
        for (a, b) in self.overs.iter().flat_map(|o| o.above.iter().copied().chain([(o.from, o.to)])) {
            let e = self.ease.min((b - a) * 0.5);
            if e > 0.0 { bends.extend([a, a + e, b - e, b]) } else { cuts.extend([a, b]) }
        }
        (bends, cuts)
    }
}

/// How much a move counts at a photo: fully inside, easing to nothing at its ends.
fn presence(from: f32, to: f32, f: f32, ease: f32) -> f32 {
    if f < from || f > to {
        return 0.0;
    }
    let e = ease.min((to - from) * 0.5);
    if e <= 0.0 {
        return 1.0;
    }
    smooth((f - from) / e) * smooth((to - f) / e)
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A view part of the way from one to another.
fn mix(a: Camera, b: Camera, t: f32) -> Camera {
    let l = |a: f32, b: f32| a + (b - a) * t;
    Camera { yaw: l(a.yaw, b.yaw), pitch: l(a.pitch, b.pitch), roll: l(a.roll, b.roll), fov: l(a.fov, b.fov), warmth: l(a.warmth, b.warmth) }
}

/// Whole turns, sideways and rolled, that bring the second view of each pair nearest to the first,
/// as it is for most of them, counted by how much each matters. Of two as good, those that come first.
fn nearest(pairs: &[(Camera, Camera, f32)]) -> [f32; 2] {
    let of = |v: fn(&Camera) -> f32| {
        let mut votes: Vec<(f32, f32)> = vec![];
        for (k, w) in pairs.iter().map(|(a, b, w)| (((v(a) - v(b)) / 360.0).round(), *w)) {
            match votes.iter_mut().find(|v| v.0 == k) {
                Some(v) => v.1 += w,
                None => votes.push((k, w)),
            }
        }
        votes.into_iter().reduce(|a, b| if b.1 > a.1 * 1.001 { b } else { a }).map_or(0.0, |v| v.0 * 360.0)
    };
    [of(|c| c.yaw), of(|c| c.roll)]
}

/// The same angle the short way round, from -180 to 180.
pub fn short(d: f32) -> f32 {
    (d + 180.0).rem_euclid(360.0) - 180.0
}

/// The shortest and the longest that `n` photos can last, `total` being the seconds they take at one
/// photo a second. At most 240 photos a second go by and at least half a one, at normal speed or as
/// they are shown, whichever allows more. Five seconds is never too short.
fn reach(n: usize, total: f64) -> (f64, f64) {
    ((total.min(n as f64) / 240.0).min(5.0), total.max(n as f64) * 2.0)
}

/// So often the speed can change while one photo goes over into the next. A short burst would else be
/// lost in a photo that is shown slowly.
pub const STEPS: usize = 8;

/// Where each step of the slots stands, in photos.
pub fn steps(slots: &[Slot]) -> Vec<f32> {
    let next = |i: usize| slots.get(i + 1).map_or(slots[i].pos(), |s| s.pos());
    // Where photos are left out for good, there is nothing in between.
    let way = |i: usize| Some(next(i) - slots[i].pos()).filter(|d| *d <= 1.5).unwrap_or(0.0);
    (0..slots.len()).flat_map(|i| (0..STEPS).map(move |k| (i, k))).map(|(i, k)| slots[i].pos() + way(i) * k as f32 / STEPS as f32).collect()
}

/// Photos a second at normal speed.
pub fn pace(p: Pace, n: usize, total: f64) -> f32 {
    let (shortest, longest) = reach(n, total);
    match p {
        Pace::Rate(r) => r.clamp((total / longest) as f32, (total / shortest) as f32),
        Pace::Length(l) => (total / (l as f64).clamp(shortest, longest)) as f32,
    }
}

fn merge(v: Vec<Layer>) -> Vec<Layer> {
    let mut out: Vec<Layer> = Vec::with_capacity(v.len());
    for l in v.into_iter().filter(|l| l.weight > 1e-4) {
        match out.iter_mut().find(|o| o.frame == l.frame && o.warp == l.warp) {
            Some(o) => o.weight += l.weight,
            None => out.push(l),
        }
    }
    let s: f32 = out.iter().map(|l| l.weight).sum();
    out.iter_mut().for_each(|l| l.weight /= s);
    out
}

/// Short gaps are filled, long ones closed, unless a gap was given its own choice.
fn slots(used: &[bool], from: usize, to: usize, each: &BTreeMap<u32, GapChoice>) -> (Vec<Slot>, Vec<(usize, usize, bool)>) {
    let (mut out, mut gaps) = (Vec::new(), Vec::new());
    let mut prev: Option<usize> = None;
    for i in (from..to).filter(|&i| used[i]) {
        if let Some(a) = prev.filter(|a| i - a > 1) {
            let missing = i - a - 1;
            let choice = each.get(&(a as u32 + 1)).copied();
            let filled = match choice {
                Some(GapChoice::Close) => false,
                Some(_) => true,
                None => missing <= MAX_FILL,
            };
            if filled {
                let hold = choice == Some(GapChoice::Hold);
                out.extend((1..=missing).map(|k| Slot::Fill { a, b: i, t: if hold { 0.0 } else { k as f32 / (missing + 1) as f32 } }));
            }
            gaps.push((a + 1, missing, filled));
        }
        out.push(Slot::Real(i));
        prev = Some(i);
    }
    (out, gaps)
}

/// How much of the way from point `a` to point `b` is behind at photo `f`, for all that stop there.
fn share(e: Ease, a: f32, b: f32, f: f32) -> f32 {
    match e {
        // Stays, then moves over the last six photos, or over all of them where there are fewer.
        Ease::Block => smooth(1.0 - (b - f) / (b - a).clamp(1e-6, 6.0)),
        e => e.curve((f - a) / (b - a).max(1e-6)),
    }
}

/// The way from a point to the next: how it goes, how many photos it takes, what it adds.
type Way = (Ease, f32, f32);

/// How steep a value is at a point it glides through: like the line from the point before to the
/// one after, but never so steep that it would swing past one of them.
fn steep(before: Option<Way>, after: Option<Way>) -> f32 {
    let (Some((ea, la, a)), Some((eb, lb, b))) = (before, after) else { return 0.0 };
    if la < 1e-3 || lb < 1e-3 || a * b <= 0.0 {
        return 0.0;
    }
    let m = match (ea, eb) {
        (Ease::Through, Ease::Through) => (a + b) / (la + lb),
        // As steep as the straight way it meets.
        (Ease::Linear, _) => a / la,
        (_, Ease::Linear) => b / lb,
        // The others stand still at their points.
        _ => 0.0,
    };
    m.signum() * m.abs().min(3.0 * (a / la).abs()).min(3.0 * (b / lb).abs())
}

/// What is added since point `i`, `x` of the way to the next, on a curve through all the points.
fn glide(way: &dyn Fn(usize) -> Option<Way>, i: usize, x: f32) -> f32 {
    let Some((_, long, by)) = way(i) else { return 0.0 };
    let (m0, m1) = (steep(i.checked_sub(1).and_then(way), way(i)), steep(way(i), way(i + 1)));
    let (x2, x3) = (x * x, x * x * x);
    by * (3.0 * x2 - 2.0 * x3) + long * (m0 * (x3 - 2.0 * x2 + x) + m1 * (x3 - x2))
}

/// What the Timing lane alone says.
pub fn track_at(t: &SpeedTrack, f: f32) -> f32 {
    let i = t.points.partition_point(|q| q.f <= f);
    if !t.enabled || t.points.is_empty() {
        return 1.0;
    }
    if i == 0 || i == t.points.len() {
        return t.points[i.saturating_sub(1)].speed;
    }
    let ease = |p: &SpeedPoint| p.ease.unwrap_or(if t.steps { Ease::Block } else { Ease::Smooth });
    let (a, b) = (&t.points[i - 1], &t.points[i]);
    if ease(a) == Ease::Through {
        let way = |i: usize| t.points.get(i).zip(t.points.get(i + 1)).map(|(a, b)| (ease(a), b.f - a.f, b.speed.ln() - a.speed.ln()));
        return (a.speed.ln() + glide(&way, i - 1, (f - a.f) / (b.f - a.f).max(1e-6))).exp();
    }
    speed_between(ease(a), (a.f, a.speed, a.speed.ln()), (b.f, b.speed.ln()), f)
}

/// The speed at photo `f` between two points, given as photo, speed and its logarithm. Halfway from
/// 1x to 4x is 2x.
pub fn speed_between(ease: Ease, a: (f32, f32, f32), b: (f32, f32), f: f32) -> f32 {
    let k = share(ease, a.0, b.0, f);
    if k <= 0.0 { a.1 } else { (a.2 + (b.1 - a.2) * k).exp() }
}

/// The recorded speed at a photo, where a move uses it. A move that is only mixed in or added
/// leaves the speed to the one below, unless it uses its own.
pub fn own_speed(takes: &[Take], f: f32) -> f32 {
    let on_top = takes.iter().rev().find(|t| t.enabled && (t.use_speed || t.join == Join::Replace) && covers(t, f));
    on_top.filter(|t| t.use_speed).map_or(1.0, |t| t.rate_at(f))
}

/// Speed at a photo position: the drawn curve, and the recorded speed of takes that use it.
pub fn speed_at(p: &Project, f: f32) -> f32 {
    speed(&p.speed, own_speed(&p.takes, f), f)
}

/// The same with another Timing lane, and `own` for the recorded speed there.
pub fn speed(t: &SpeedTrack, own: f32, f: f32) -> f32 {
    both(track_at(t, f), own)
}

/// The speed of the lane and of a move together.
pub fn both(lane: f32, own: f32) -> f32 {
    (lane * own).clamp(0.02, 50.0)
}

fn covers(t: &Take, f: f32) -> bool {
    t.span().is_some_and(|(a, b)| f >= a && f <= b)
}

fn sample(v: &[Sample], f: f32) -> Sample {
    let i = v.partition_point(|s| s.f <= f);
    if i == 0 {
        return v[0];
    }
    if i == v.len() {
        return v[i - 1];
    }
    let (a, b) = (v[i - 1], v[i]);
    let k = (f - a.f) / (b.f - a.f).max(1e-6);
    let l = |a: f32, b: f32| a + (b - a) * k;
    Sample { f, yaw: l(a.yaw, b.yaw), pitch: l(a.pitch, b.pitch), roll: l(a.roll, b.roll), fov: l(a.fov, b.fov), rate: l(a.rate, b.rate) }
}

impl Segment {
    fn at(&self, f: f32) -> Camera {
        let s = sample(&self.path, f);
        Camera { yaw: s.yaw, pitch: s.pitch, roll: s.roll, fov: s.fov, warmth: 0.0 }
    }
}

/// Makes yaw continuous: 179 then -179 becomes 179 then 181.
pub fn unwrap(v: &[Sample]) -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::with_capacity(v.len());
    for s in v {
        let mut s = *s;
        if let Some(p) = out.last() {
            s.yaw = p.yaw + short(s.yaw - p.yaw);
            s.roll = p.roll + short(s.roll - p.roll);
            if s.f <= p.f {
                // Paused while recording: the newest framing wins.
                s.f = p.f;
                out.pop();
            }
        }
        out.push(s);
    }
    out
}

pub fn smoothed(v: &[Sample], width: f32) -> Vec<Sample> {
    let v = unwrap(v);
    if width < 0.5 || v.len() < 3 {
        return v;
    }
    let r = (width * 2.5).ceil() as isize;
    let last = v.len() as isize - 1;
    let share: Vec<f32> = (-r..=r).map(|d| (-0.5 * (d as f32 / width).powi(2)).exp()).collect();
    (0..v.len())
        .into_par_iter()
        .with_min_len(256)
        .map(|i| {
            let mut o = Sample { yaw: 0.0, pitch: 0.0, roll: 0.0, fov: 0.0, ..v[i] };
            let mut w = 0.0;
            for (d, k) in (-r..=r).zip(share.iter().copied()) {
                let s = v[(i as isize + d).clamp(0, last) as usize];
                o.yaw += s.yaw * k;
                o.pitch += s.pitch * k;
                o.roll += s.roll * k;
                o.fov += s.fov * k;
                w += k;
            }
            o.yaw /= w;
            o.pitch /= w;
            o.roll /= w;
            o.fov /= w;
            o
        })
        .collect()
}

/// A move as it plays: how it joins the others, its span and its smoothed path.
struct Move {
    join: Join,
    strength: f32,
    from: f32,
    to: f32,
    path: Arc<Vec<Sample>>,
}

/// Enabled takes that have something left.
fn live(p: &Project, kept: &mut Kept) -> Vec<Move> {
    let on = p.takes.iter().filter(|t| t.enabled);
    let all: Vec<Move> = on.filter_map(|t| t.span().map(|(from, to)| Move { join: t.join, strength: t.strength, from, to, path: kept.path(t) })).filter(|m| m.path.len() > 1).collect();
    // Those that nothing uses any more.
    kept.paths.retain(|k| all.iter().any(|m| Arc::ptr_eq(&m.path, &k.3)));
    all
}

/// Moves that mix or add, each with the moves above it that take over.
fn overs(all: &[Move]) -> Vec<Over> {
    let mut out = Vec::new();
    for (i, m) in all.iter().enumerate().filter(|(_, m)| m.join != Join::Replace && m.strength > 0.0) {
        let above = all[i + 1..].iter().filter(|u| u.join == Join::Replace).map(|u| (u.from, u.to)).collect();
        out.push(Over { from: m.from, to: m.to, path: m.path.clone(), join: m.join, strength: m.strength, above, turns: vec![] });
    }
    out
}

/// Splits the timeline between the takes that take over. Where they overlap the later one wins.
/// Gaps between takes are shared: each side holds its framing up to the middle.
fn segments(all: &[Move], ease: f32) -> Vec<Segment> {
    let takes: Vec<&Move> = all.iter().filter(|t| t.join == Join::Replace).collect();
    let mut cuts: Vec<f32> = takes.iter().flat_map(|t| [t.from, t.to]).collect();
    cuts.sort_by(f32::total_cmp);
    cuts.dedup();
    let mut out: Vec<(usize, f32, f32)> = Vec::new();
    for w in cuts.windows(2) {
        let mid = (w[0] + w[1]) * 0.5;
        if let Some(i) = takes.iter().rposition(|t| t.from <= mid && mid <= t.to) {
            match out.last_mut() {
                Some(l) if l.0 == i && l.2 == w[0] => l.2 = w[1],
                _ => out.push((i, w[0], w[1])),
            }
        }
    }
    // What others leave of a move for less than half an ease is no more than a gap between them.
    let (mut k, n) = (0, out.len());
    out.retain(|&(i, from, to)| {
        k += 1;
        k == 1 || k == n || to - from >= ease * 0.5 || to - from > (takes[i].to - takes[i].from) * 0.999
    });
    for k in 1..out.len() {
        let m = (out[k - 1].2 + out[k].1) * 0.5;
        out[k - 1].2 = m;
        out[k].1 = m;
    }
    out.into_iter().map(|(i, from, to)| Segment { from, to, path: takes[i].path.clone(), turns: [0.0; 2] }).collect()
}

/// What the keyframes add at a photo.
pub fn key_at(keys: &[Key], f: f32) -> Option<Key> {
    let i = keys.partition_point(|k| k.f <= f);
    if i == 0 {
        return keys.first().cloned();
    }
    if i == keys.len() {
        return keys.last().cloned();
    }
    let (a, b) = (&keys[i - 1], &keys[i]);
    let ease = |k: &Key| k.ease.unwrap_or(Ease::Smooth);
    // Sideways the short way round, and as many whole turns more as are asked for.
    let by: [fn(&Key, &Key) -> f32; 5] = [|a, b| short(b.yaw - a.yaw) + 360.0 * a.turns as f32, |a, b| b.pitch - a.pitch, |a, b| b.roll - a.roll, |a, b| b.zoom - a.zoom, |a, b| b.warmth - a.warmth];
    let [yaw, pitch, roll, zoom, warmth] = by.map(|by| match ease(a) {
        Ease::Through => glide(&|i| keys.get(i).zip(keys.get(i + 1)).map(|(a, b)| (ease(a), b.f - a.f, by(a, b))), i - 1, (f - a.f) / (b.f - a.f).max(1e-6)),
        e => by(a, b) * share(e, a.f, b.f, f),
    });
    Some(Key { f, yaw: a.yaw + yaw, pitch: a.pitch + pitch, roll: a.roll + roll, zoom: a.zoom + zoom, warmth: a.warmth + warmth, turns: 0, ease: None })
}

/// How far a turn goes, in degrees.
fn size(p: &Pose) -> f32 {
    (p.x * p.x + p.y * p.y + p.z * p.z).sqrt()
}

/// How far each photo is turned back. Weak matches take the value between their neighbours.
fn corrections(p: &Project, a: &Analysis, n: usize) -> Vec<Pose> {
    if !p.align.on {
        return vec![Pose::default(); n];
    }
    let mut good: Vec<(usize, Pose)> = (0..n).filter_map(|i| a.matches.get(i).copied().flatten().filter(|m| m.conf >= WEAK).map(|m| (i, m.pose))).collect();
    // Turned past half way round, it goes on from there instead of coming back from the other side.
    for i in 1..good.len() {
        let (v, before) = (good[i].1, good[i - 1].1);
        let long = size(&v);
        let whole = (((before.x * v.x + before.y * v.y + before.z * v.z) / long.max(1e-3) - long) / 360.0).round();
        if whole != 0.0 && long > 1e-3 {
            good[i].1 = v.scale(1.0 + 360.0 * whole / long);
        }
    }
    if good.is_empty() {
        return vec![Pose::default(); n];
    }
    let raw: Vec<Pose> = (0..n)
        .map(|i| {
            let k = good.partition_point(|g| g.0 <= i);
            if k == 0 {
                return good[0].1;
            }
            if k == good.len() || good[k - 1].0 == i {
                return good[k - 1].1;
            }
            let ((ia, pa), (ib, pb)) = (good[k - 1], good[k]);
            let t = (i - ia) as f32 / (ib - ia) as f32;
            Pose::new(pa.x + (pb.x - pa.x) * t, pa.y + (pb.y - pa.y) * t, pa.z + (pb.z - pa.z) * t)
        })
        .collect();
    // The middle of the turns around photo `i`, each as `turn` gives it.
    let slow = |i: usize, turn: &dyn Fn(usize) -> Pose| {
        let (mut s, mut w) = ([0.0; 3], 0.0);
        for j in i.saturating_sub(24)..(i + 25).min(n) {
            let k = (-0.5 * ((j as f32 - i as f32) / 10.0).powi(2)).exp();
            let v = turn(j).arr();
            (0..3).for_each(|c| s[c] += v[c] * k);
            w += k;
        }
        Pose::new(s[0] / w, s[1] / w, s[2] / w)
    };
    // Turns are only added up like lengths while they are small. A camera that turns further is
    // compared with how it stood around each photo.
    let jumps = p.align.mode == AlignMode::Jumps;
    let mats: Vec<crate::rot::M3> = if jumps && raw.iter().any(|v| size(v) > 10.0) { raw.iter().map(Pose::mat).collect() } else { vec![] };
    (0..n)
        .into_par_iter()
        .with_min_len(256)
        .map(|i| {
            let mut v = raw[i];
            if !mats.is_empty() {
                let back = crate::rot::transpose(&mats[i]);
                v = slow(i, &|j| Pose::of(&crate::rot::mul(&mats[j], &back))).scale(-1.0);
            } else if jumps {
                let s = slow(i, &|j| raw[j]);
                v = Pose::new(v.x - s.x, v.y - s.y, v.z - s.z);
            }
            let k = p.align.axes.map(|a| a * p.align.strength);
            Pose::new(v.x * k[0], v.y * k[1], v.z * k[2])
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::align::Match;
    use crate::analyze::FrameStats;
    use crate::catalog::{FileInfo, SetInfo};
    use crate::project::*;
    use std::sync::Arc;

    pub(crate) fn project(n: usize) -> (Project, Analysis) {
        let files = (0..n).map(|i| FileInfo { path: format!("{i}.jpg").into(), size: 1, time_ms: i as i64 * 10_000, width: 5888, height: 2944 }).collect();
        let set = SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files, interval_s: 10.0, is_360: true, fov: 0.0, turned: 0 };
        let s = FrameStats { ok: true, luma: 50.0, sky: 50.0, ground: 50.0, cells: vec![[50.0; 3]; 512], ..Default::default() };
        let mut a: Analysis = serde_json::from_str(r#"{"version":1,"stats":[],"matches":[],"gap":"blend"}"#).unwrap();
        a.stats = vec![s; n];
        a.matches = vec![Some(Match { pose: Pose::default(), conf: 0.9 }); n];
        (Project::new(set), a)
    }
    pub(crate) fn take(id: u32, from: f32, to: f32, yaw: impl Fn(f32) -> f32, rate: f32) -> Take {
        let n = ((to - from) * 2.0) as usize;
        let samples = (0..=n)
            .map(|i| {
                let f = from + (to - from) * i as f32 / n as f32;
                Sample { f, yaw: yaw(f), pitch: 0.0, roll: 0.0, fov: 80.0, rate }
            })
            .collect();
        Take { id, name: String::new(), enabled: true, smoothing: 0.0, use_speed: false, samples: Arc::new(samples), adjust: Default::default(), join: Join::Replace, strength: 1.0, aurora: None }
    }

    fn biggest_step(t: &Timeline) -> f32 {
        (0..990).map(|i| (t.camera(i as f32 / 10.0).yaw - t.camera((i + 1) as f32 / 10.0).yaw).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn a_mixed_move_lands_between_and_eases_at_its_ends() {
        let (mut p, a) = project(100);
        p.takes = vec![take(1, 0.0, 99.0, |_| 10.0, 1.0), take(2, 40.0, 60.0, |_| 50.0, 1.0)];
        (p.takes[1].join, p.takes[1].strength) = (Join::Mix, 0.5);
        let t = Timeline::build(&p, &a).unwrap();
        assert_eq!((t.camera(20.0).yaw, t.camera(80.0).yaw), (10.0, 10.0));
        assert!((t.camera(50.0).yaw - 30.0).abs() < 0.01, "{}", t.camera(50.0).yaw);
        assert!(biggest_step(&t) < 1.0, "no jumps at its ends");
    }

    #[test]
    fn an_added_move_turns_on_top_from_nothing_and_a_move_above_hides_it() {
        let (mut p, a) = project(100);
        // A slow pan below, a quick look around on top.
        p.takes = vec![take(1, 0.0, 99.0, |f| f * 0.5, 1.0), take(2, 40.0, 60.0, |f| 100.0 + (f - 40.0) * 2.0, 1.0)];
        p.takes[1].join = Join::Add;
        p.ease = 0.0;
        let t = Timeline::build(&p, &a).unwrap();
        assert!((t.camera(40.0).yaw - 20.0).abs() < 0.01, "starts from nothing: {}", t.camera(40.0).yaw);
        assert!((t.camera(55.0).yaw - 57.5).abs() < 0.01, "{}", t.camera(55.0).yaw);
        assert!((t.camera(70.0).yaw - 35.0).abs() < 0.01);
        p.ease = 12.0;
        assert!(biggest_step(&Timeline::build(&p, &a).unwrap()) < 1.0, "eases out at its end");
        // A move above that takes over hides both, once it is fully in.
        p.ease = 4.0;
        p.takes.push(take(3, 45.0, 55.0, |_| 0.0, 1.0));
        assert!(Timeline::build(&p, &a).unwrap().camera(50.0).yaw.abs() < 0.01);
    }

    #[test]
    fn a_short_move_does_not_jump_at_its_end() {
        let (mut p, a) = project(100);
        for long in [4.0, 6.0, 8.0, 10.0] {
            p.takes = vec![take(1, 0.0, 99.0, |_| 10.0, 1.0), take(2, 40.0, 40.0 + long, |_| 50.0, 1.0)];
            let t = Timeline::build(&p, &a).unwrap();
            assert!(biggest_step(&t) < 2.0, "{long} photos: {}", biggest_step(&t));
            assert!((t.camera(40.0 + long / 2.0).yaw - 50.0).abs() < 0.1, "it gets where it was to go");
        }
        p.takes[1] = take(2, 40.0, 80.0, |_| 50.0, 1.0);
        p.ease = 60.0;
        assert!(biggest_step(&Timeline::build(&p, &a).unwrap()) < 2.0);
    }

    #[test]
    fn views_half_a_turn_apart_do_not_flip_over() {
        let (mut p, a) = project(100);
        p.view.yaw = 0.0;
        // Once around, half as strong, over a still view.
        p.takes = vec![take(1, 20.0, 80.0, |f| (f - 20.0) * 6.0, 1.0)];
        (p.takes[0].join, p.takes[0].strength) = (Join::Mix, 0.5);
        let t = Timeline::build(&p, &a).unwrap();
        assert!(biggest_step(&t) < 2.0, "{}", biggest_step(&t));
        assert!((t.camera(50.0).yaw - 90.0).abs() < 0.1 && (t.camera(68.0).yaw - 144.0).abs() < 0.1, "{} {}", t.camera(50.0).yaw, t.camera(68.0).yaw);
        // A move that begins almost behind the one before and turns on.
        p.takes = vec![take(1, 0.0, 50.0, |_| 0.0, 1.0), take(2, 50.0, 99.0, |f| 175.0 + (f - 50.0) * 1.5, 1.0)];
        let t = Timeline::build(&p, &a).unwrap();
        assert!(biggest_step(&t) < 3.0, "{}", biggest_step(&t));
    }

    /// Where two moves nearly touch, the one below them would only flash up.
    #[test]
    fn what_peeks_through_for_a_moment_is_passed_over() {
        let (mut p, a) = project(100);
        p.takes = vec![take(1, 0.0, 99.0, |_| 90.0, 1.0), take(2, 5.0, 50.0, |_| 10.0, 1.0), take(3, 50.4, 95.0, |_| 20.0, 1.0)];
        let t = Timeline::build(&p, &a).unwrap();
        assert!((200..800).all(|f| (9.9..20.1).contains(&t.camera(f as f32 / 10.0).yaw)), "{}", t.camera(50.2).yaw);
        // Left alone for longer, it is seen.
        p.takes[2] = take(3, 60.0, 95.0, |_| 20.0, 1.0);
        assert!((Timeline::build(&p, &a).unwrap().camera(55.0).yaw - 90.0).abs() < 0.1);
    }

    /// Fully mixed in, a move is all that is seen, and where it goes the view turns back the short way.
    #[test]
    fn a_move_mixed_in_fully_ends_the_short_way() {
        let (mut p, a) = project(100);
        p.view.yaw = 0.0;
        p.takes = vec![take(1, 20.0, 80.0, |f| (f - 20.0) * 5.0, 1.0)];
        p.takes[0].join = Join::Mix;
        let t = Timeline::build(&p, &a).unwrap();
        let yaw = |f: f32| short(t.camera(f).yaw);
        assert!((yaw(50.0) - 150.0).abs() < 0.1 && (yaw(74.0) + 45.0).abs() < 1.0, "{} {}", yaw(50.0), yaw(74.0));
        assert!((200..800).all(|f| short(t.camera(f as f32 / 10.0).yaw - t.camera(f as f32 / 10.0 + 0.1).yaw).abs() < 2.0));
    }

    /// Whatever is below, a mixed move lies between it and itself, not behind both of them.
    #[test]
    fn a_mixed_move_goes_the_short_way_from_each_move_below() {
        let (mut p, a) = project(100);
        p.takes = vec![take(1, 0.0, 50.0, |_| 0.0, 1.0), take(2, 50.0, 99.0, |_| 170.0, 1.0), take(3, 10.0, 90.0, |_| 190.0, 1.0)];
        (p.takes[2].join, p.takes[2].strength) = (Join::Mix, 0.5);
        for ease in [0.0, 12.0] {
            p.ease = ease;
            let t = Timeline::build(&p, &a).unwrap();
            let apart = |f: f32, yaw: f32| ((t.camera(f).yaw - yaw + 180.0).rem_euclid(360.0) - 180.0).abs();
            assert!(apart(30.0, -85.0) < 0.01 && apart(70.0, 180.0) < 0.01, "{} {}", t.camera(30.0).yaw, t.camera(70.0).yaw);
        }
    }

    #[test]
    fn a_mixed_move_alone_mixes_with_the_default_view() {
        let (mut p, a) = project(100);
        p.view.yaw = 0.0;
        p.takes = vec![take(1, 20.0, 80.0, |_| 40.0, 1.0)];
        (p.takes[0].join, p.takes[0].strength) = (Join::Mix, 0.25);
        let t = Timeline::build(&p, &a).unwrap();
        assert!((t.camera(50.0).yaw - 10.0).abs() < 0.01 && t.camera(5.0).yaw.abs() < 0.01);
    }

    #[test]
    fn a_flat_photo_that_is_straightened_shows_none_of_its_corners() {
        use crate::rot::{apply, view};
        let (mut p, a) = project(5);
        let set = Arc::make_mut(&mut p.set);
        (set.is_360, set.fov) = (false, 60.0);
        set.files.iter_mut().for_each(|f| (f.width, f.height) = (4000, 3000));
        let Span::Window { x, y } = p.set.span() else { panic!("a flat photo") };
        p.view = View { aspect: 4.0 / 3.0, pitch: 0.0, fov: 60.0, ..Default::default() };
        assert!((Timeline::build(&p, &a).unwrap().camera(2.0).fov - 60.0).abs() < 1e-3);
        for (lean, yaw, pitch, fov) in [(3.0, 0.0, 0.0, 60.0), (-3.0, 0.0, 0.0, 60.0), (8.0, 80.0, 0.0, 30.0), (8.0, -20.0, 60.0, 40.0), (-8.0, 20.0, -60.0, 20.0)] {
            (p.view.level_roll, p.view.yaw, p.view.pitch, p.view.fov) = (lean, yaw, pitch, fov);
            let c = Timeline::build(&p, &a).unwrap().camera(2.0);
            assert!(fov < 60.0 || c.fov < 57.0 && c.fov > 45.0, "{lean}: {}", c.fov);
            let e = crate::render::extents(Projection::Flat, c.fov, p.view.aspect);
            for (sx, sy) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                let q = apply(&view(0.0, 0.0, c.roll), [sx * e[0], sy * e[1], 1.0]);
                let d = apply(&Pose::new(0.0, 0.0, lean).mat(), [q[0] + c.yaw.to_radians().tan(), q[1] + c.pitch.to_radians().tan(), 1.0]);
                assert!(d[0].abs() < x + 1e-3 && d[1].abs() < y + 1e-3, "{lean} {yaw} {pitch}: a corner at {d:?} of {x} {y}");
            }
        }
    }

    #[test]
    fn gap_of_three_is_filled_gap_of_four_is_closed() {
        let (mut p, a) = project(30);
        for i in [10, 11, 12, 20, 21, 22, 23] {
            p.decisions.insert(i, false);
        }
        let t = Timeline::build(&p, &a).unwrap();
        assert_eq!(t.slots.len(), 26);
        assert_eq!(t.closed_gaps, 1);
        assert_eq!(t.slots[11], Slot::Fill { a: 9, b: 13, t: 0.5 });
        // Each gap can be handled its own way.
        let mut p2 = p.clone();
        p2.gaps.insert(10, GapChoice::Close);
        p2.gaps.insert(20, GapChoice::Hold);
        let t2 = Timeline::build(&p2, &a).unwrap();
        assert_eq!(t2.closed_gaps, 1);
        assert!(t2.slots.iter().all(|s| !matches!(s, Slot::Fill { a: 9, .. })));
        assert!(t2.slots.iter().any(|s| matches!(s, Slot::Fill { a: 19, t, .. } if *t == 0.0)));
        assert_eq!(t2.gaps.iter().map(|g| g.0).collect::<Vec<_>>(), t.gaps.iter().map(|g| g.0).collect::<Vec<_>>());
        assert!(t.layers(11.0 / 30.0).iter().all(|l| l.frame == 9 || l.frame == 13));
    }

    #[test]
    fn length_and_rate_follow_each_other() {
        let (mut p, a) = project(450);
        assert!((Timeline::build(&p, &a).unwrap().duration() - 15.0).abs() < 1e-3);
        p.pace = Pace::Length(45.0);
        let t = Timeline::build(&p, &a).unwrap();
        assert!((t.rate - 10.0).abs() < 1e-3 && (t.duration() - 45.0).abs() < 1e-3);
        // An hour from three photos stays a few seconds; a blink from many stays watchable.
        let (mut p, a) = project(3);
        p.pace = Pace::Length(999_999.0);
        p.tidy();
        assert!(Timeline::build(&p, &a).unwrap().duration() <= 6.01);
        let (mut p, a) = project(450);
        p.pace = Pace::Length(0.2);
        assert!((Timeline::build(&p, &a).unwrap().rate - 240.0).abs() < 1e-3);
    }

    #[test]
    fn a_long_night_can_be_a_short_video() {
        let (mut p, a) = project(6000);
        for l in [7.0, 15.0] {
            p.pace = Pace::Length(l);
            p.speed.enabled = false;
            p.tidy();
            assert!((Timeline::build(&p, &a).unwrap().duration() - l as f64).abs() < 0.01, "{}", Timeline::build(&p, &a).unwrap().duration());
            // Slow parts don't make it longer.
            p.speed = SpeedTrack { enabled: true, steps: false, points: vec![SpeedPoint { f: 0.0, speed: 0.25, ease: None }] };
            assert!((Timeline::build(&p, &a).unwrap().duration() - l as f64).abs() < 0.01);
        }
    }

    #[test]
    fn an_added_move_leaves_the_speed_to_the_one_below() {
        let (mut p, _) = project(100);
        p.takes = vec![take(1, 0.0, 99.0, |f| f, 0.5), take(2, 40.0, 60.0, |f| f, 1.0)];
        p.takes[0].use_speed = true;
        for (join, speed) in [(Join::Add, 0.5), (Join::Mix, 0.5), (Join::Replace, 1.0)] {
            p.takes[1].join = join;
            assert_eq!((speed_at(&p, 20.0), speed_at(&p, 50.0), speed_at(&p, 80.0)), (0.5, speed, 0.5), "{join:?}");
        }
        p.takes[1].use_speed = true;
        p.takes[1].join = Join::Add;
        assert_eq!(speed_at(&p, 50.0), 1.0, "its own, when that is asked for");
    }

    #[test]
    fn recorded_speed_is_off_by_default() {
        let (mut p, a) = project(300);
        p.takes.push(take(1, 0.0, 299.0, |_| 0.0, 0.5));
        assert!((Timeline::build(&p, &a).unwrap().duration() - 10.0).abs() < 1e-3);
        p.takes[0].use_speed = true;
        assert!((Timeline::build(&p, &a).unwrap().duration() - 20.0).abs() < 1e-3);
        p.takes[0].enabled = false;
        assert!((Timeline::build(&p, &a).unwrap().duration() - 10.0).abs() < 1e-3);
    }

    #[test]
    fn speed_curve_changes_length_and_time_maps_back() {
        let (mut p, a) = project(300);
        p.speed = SpeedTrack { enabled: true, steps: false, points: vec![SpeedPoint { f: 0.0, speed: 4.0, ease: None }, SpeedPoint { f: 299.0, speed: 0.5, ease: None }] };
        let t = Timeline::build(&p, &a).unwrap();
        for f in [0.0, 17.5, 150.0, 298.0] {
            assert!((t.photo_at(t.time_of(f)) - f).abs() < 0.02, "{f}");
        }
        assert!(t.photo_at(0.5) > 40.0, "starts fast");
        p.speed.enabled = false;
        assert!((Timeline::build(&p, &a).unwrap().duration() - 10.0).abs() < 1e-3);
    }

    #[test]
    fn seam_crossing_takes_short_way() {
        let (mut p, a) = project(100);
        p.takes.push(take(1, 0.0, 99.0, |f| { let y = 170.0 + f * 0.2; if y > 180.0 { y - 360.0 } else { y } }, 1.0));
        p.takes[0].smoothing = 8.0;
        let t = Timeline::build(&p, &a).unwrap();
        for f in 5..95 {
            assert!((t.camera(f as f32).yaw - (170.0 + f as f32 * 0.2)).abs() < 1.5, "{f}: {}", t.camera(f as f32).yaw);
        }
        p.takes = vec![take(1, 0.0, 49.0, |_| 175.0, 1.0), take(2, 50.0, 99.0, |_| -175.0, 1.0)];
        let y = Timeline::build(&p, &a).unwrap().camera(49.5).yaw;
        assert!((y - 180.0).abs() < 1.0, "{y}");
    }

    #[test]
    fn camera_holds_outside_takes_and_keys_offset_them() {
        let (mut p, a) = project(100);
        p.takes.push(take(1, 30.0, 60.0, |f| f, 1.0));
        let t = Timeline::build(&p, &a).unwrap();
        assert_eq!((t.camera(0.0).yaw, t.camera(99.0).yaw), (30.0, 60.0));
        p.keys = vec![Key { f: 40.0, yaw: 5.0, pitch: 0.0, roll: 0.0, zoom: 1.0, warmth: 0.0, turns: 0, ease: None }];
        let c = Timeline::build(&p, &a).unwrap().camera(45.0);
        assert!((c.yaw - 50.0).abs() < 0.01 && (c.fov - 40.0).abs() < 0.01);
        p.takes.clear();
        assert!((Timeline::build(&p, &a).unwrap().camera(45.0).yaw - 5.0).abs() < 0.01);
    }

    #[test]
    fn later_take_wins_where_they_overlap() {
        let (mut p, a) = project(100);
        p.takes = vec![take(1, 0.0, 99.0, |_| 10.0, 1.0), take(2, 40.0, 60.0, |_| 50.0, 1.0)];
        let t = Timeline::build(&p, &a).unwrap();
        assert_eq!((t.camera(20.0).yaw, t.camera(50.0).yaw, t.camera(80.0).yaw), (10.0, 50.0, 10.0));
        let jump = (0..990).map(|i| (t.camera(i as f32 / 10.0).yaw - t.camera((i + 1) as f32 / 10.0).yaw).abs()).fold(0.0, f32::max);
        assert!(jump < 1.0, "no jumps at the borders: {jump}");
    }

    fn ai_gap() -> (Project, Analysis) {
        let (mut p, a) = project(20);
        p.decisions.insert(10, false);
        p.decisions.insert(11, false);
        (p, a)
    }

    #[test]
    fn an_ai_gap_uses_made_pictures_once_they_exist() {
        let (mut p, a) = ai_gap();
        p.gaps.insert(10, GapChoice::Ai);
        let ids = vec![crate::ai::made_id(9, 12, 1.0 / 3.0), crate::ai::made_id(9, 12, 2.0 / 3.0)];
        let t = Timeline::build_with(&p, &a, &|_| false, true).unwrap();
        assert_eq!(t.wanted_ai(), ids);
        // Until they are made, motion stands in.
        let l = t.layers(t.time_of(10.0));
        assert!(l.iter().all(|l| l.warp.is_some() && !crate::ai::is_made(l.frame)), "{l:?}");
        let t = Timeline::build_with(&p, &a, &|_| true, true).unwrap();
        assert!(t.wanted_ai().is_empty());
        assert_eq!(t.layers(t.time_of(10.0)), vec![Layer { frame: ids[0], weight: 1.0, warp: None }]);
        // Without the in-betweener nothing is asked for.
        assert!(Timeline::build(&p, &a).unwrap().wanted_ai().is_empty());
    }

    #[test]
    fn ai_is_the_default_for_short_gaps_only_when_it_is_there() {
        let (mut p, a) = ai_gap();
        assert_eq!(Timeline::build_with(&p, &a, &|_| false, true).unwrap().wanted_ai().len(), 2);
        assert!(Timeline::build(&p, &a).unwrap().wanted_ai().is_empty());
        p.gap = Some(GapMethod::Blend);
        assert!(Timeline::build_with(&p, &a, &|_| false, true).unwrap().wanted_ai().is_empty());
    }

    #[test]
    fn ai_pictures_are_wanted_only_where_they_are_shown() {
        let want = |p: &Project, a: &Analysis| Timeline::build_with(p, a, &|_| false, true).unwrap().wanted_ai().len();
        // Flow from photo to photo never shows gap pictures; the others do.
        let (mut p, a) = ai_gap();
        p.gaps.insert(10, GapChoice::Ai);
        for (b, n) in [(Blend::Crossfade, 2), (Blend::Hold, 2), (Blend::Trail, 2), (Blend::Flow, 0)] {
            p.blend = b;
            assert_eq!(want(&p, &a), n, "{b:?}");
        }
        // Smoothing shows only with Crossfade.
        let (mut p, a) = project(40);
        p.pace = Pace::Rate(15.0);
        p.smooth = vec![Smooth { from: 10, to: 20, per: 1 }];
        assert_eq!(want(&p, &a), 10);
        p.blend = Blend::Hold;
        assert_eq!(want(&p, &a), 0);
        // Not across a gap that is skipped, where time jumps.
        p.blend = Blend::Crossfade;
        p.decisions.insert(15, false);
        p.gaps.insert(15, GapChoice::Close);
        let t = Timeline::build_with(&p, &a, &|_| false, true).unwrap();
        assert!(t.wanted_ai().iter().all(|&i| { let (x, y, _) = crate::ai::made_of(i).unwrap(); y == x + 1 }), "{:?}", t.wanted_ai().iter().map(|&i| crate::ai::made_of(i)).collect::<Vec<_>>());
        assert_eq!(t.wanted_ai().len(), 8);
    }

    #[test]
    fn no_ai_pictures_are_made_that_no_video_shows() {
        let (mut p, a) = project(40);
        p.smooth = vec![Smooth { from: 10, to: 20, per: 3 }];
        let want = |p: &Project| Timeline::build_with(p, &a, &|_| false, true).unwrap().wanted_ai().len();
        // A photo in each picture of the video: there is nothing between them.
        p.pace = Pace::Rate(30.0);
        assert_eq!(want(&p), 0);
        p.pace = Pace::Rate(5.0);
        assert_eq!(want(&p), 30);
        // Every second picture falls half way, and with twice as many pictures all are seen.
        p.pace = Pace::Rate(15.0);
        assert_eq!(want(&p), 10);
        assert_eq!(Timeline::build_with(&p, &a, &|_| false, true).unwrap().wanted_ai_at(60).len(), 30);
    }

    #[test]
    fn smoothing_uses_the_nearest_made_pictures() {
        let (mut p, a) = project(40);
        // Slow enough for all of them to be seen.
        p.pace = Pace::Rate(5.0);
        p.smooth = vec![Smooth { from: 10, to: 20, per: 3 }];
        let m = |a: usize, t: f32| crate::ai::made_id(a, a + 1, t);
        let t = Timeline::build_with(&p, &a, &|_| false, true).unwrap();
        assert_eq!(t.wanted_ai().len(), 30);
        assert_eq!(&t.wanted_ai()[..3], &[m(10, 0.25), m(10, 0.5), m(10, 0.75)]);
        // Until they are made, it is as before.
        let at = |t: &Timeline, f: f32| {
            let mut l = t.layers(t.time_of(f));
            l.sort_by_key(|l| l.frame);
            l
        };
        let plain = at(&t, 10.4);
        assert_eq!(plain.iter().map(|l| l.frame).collect::<Vec<_>>(), vec![10, 11]);
        let t = Timeline::build_with(&p, &a, &|_| true, true).unwrap();
        assert!(t.wanted_ai().is_empty());
        let l = at(&t, 10.4);
        assert_eq!(l.iter().map(|l| l.frame).collect::<Vec<_>>(), vec![m(10, 0.25), m(10, 0.5)]);
        assert!((l[0].weight - 0.4).abs() < 0.02 && (l[1].weight - 0.6).abs() < 0.02, "{l:?}");
        // Near a photo it is that photo and the first made picture.
        let l = at(&t, 19.9);
        assert_eq!(l.iter().map(|l| l.frame).collect::<Vec<_>>(), vec![20, m(19, 0.75)]);
        // Outside the range, as before.
        assert_eq!(at(&t, 25.4).iter().map(|l| l.frame).collect::<Vec<_>>(), vec![25, 26]);
        // Only some made: the nearest of those that are.
        let t = Timeline::build_with(&p, &a, &|i| i == m(10, 0.75), true).unwrap();
        assert_eq!(at(&t, 10.4).iter().map(|l| l.frame).collect::<Vec<_>>(), vec![10, m(10, 0.75)]);
    }

    #[test]
    fn made_pictures_sit_between_their_photos() {
        let (p, a) = project(20);
        let mut t = Timeline::build(&p, &a).unwrap();
        t.poses[9] = Pose::new(0.0, 0.0, 0.0);
        t.poses[12] = Pose::new(0.0, 30.0, 0.0);
        t.gains[9] = [1.0; 3];
        t.gains[12] = [2.0; 3];
        let i = crate::ai::made_id(9, 12, 1.0 / 3.0);
        let (got, want) = (t.turn(i), Pose::new(0.0, 10.0, 0.0).mat());
        for r in 0..3 {
            for c in 0..3 {
                assert!((got[r][c] - want[r][c]).abs() < 1e-4);
            }
        }
        assert!((t.gain(i)[0] - 4.0 / 3.0).abs() < 1e-4);
        assert_eq!(t.turn(9), t.poses[9].mat());
        assert_eq!(t.gain(12), [2.0; 3]);
    }

    #[test]
    fn no_frames_is_an_error_not_a_panic() {
        let (mut p, a) = project(5);
        (0..5).for_each(|i| { p.decisions.insert(i, false); });
        assert!(Timeline::build(&p, &a).err().unwrap().to_string().contains("No photos left"));
        p.decisions.remove(&2);
        let t = Timeline::build(&p, &a).unwrap();
        assert_eq!(t.layers(0.02), vec![Layer { frame: 2, weight: 1.0, warp: None }]);
        assert!(t.duration() > 0.0);
    }

    #[test]
    fn weights_always_add_up() {
        let (mut p, mut a) = project(40);
        p.decisions.insert(7, false);
        p.decisions.insert(8, false);
        a.gap = Some(GapMethod::Motion);
        for b in [Blend::Hold, Blend::Crossfade, Blend::Trail, Blend::Flow] {
            p.blend = b;
            let t = Timeline::build(&p, &a).unwrap();
            for i in 0..200 {
                let l = t.layers(t.duration() * i as f64 / 199.0);
                assert!((l.iter().map(|l| l.weight).sum::<f32>() - 1.0).abs() < 1e-4);
                assert!(l.iter().all(|l| t.used[l.frame]), "{b:?} {l:?}");
            }
        }
    }

    #[test]
    fn weak_matches_are_bridged_and_strength_scales() {
        let (mut p, mut a) = project(11);
        for i in 0..11 {
            a.matches[i] = Some(Match { pose: Pose::new(0.0, i as f32, 0.0), conf: if i == 5 { 0.1 } else { 0.9 } });
        }
        a.matches[5].as_mut().unwrap().pose.y = 80.0;
        assert!((Timeline::build(&p, &a).unwrap().poses[5].y - 5.0).abs() < 1e-4);
        p.align.strength = 0.5;
        assert!((Timeline::build(&p, &a).unwrap().poses[10].y - 5.0).abs() < 1e-4);
        p.align.on = false;
        assert_eq!(Timeline::build(&p, &a).unwrap().poses[10], Pose::default());
    }

    #[test]
    fn photos_that_are_hard_to_line_up_still_even_out_the_light() {
        let (mut p, mut a) = project(60);
        for (i, s) in a.stats.iter_mut().enumerate() {
            s.cells = vec![[if i % 3 == 0 { 53.0 } else { 50.0 }; 3]; 512];
            a.matches[i].as_mut().unwrap().conf = 0.1;
        }
        let t = Timeline::build(&p, &a).unwrap();
        let left = (1..60).map(|i| (a.stats[i].cells[300][1] * t.gains[i][1] / (a.stats[i - 1].cells[300][1] * t.gains[i - 1][1]) - 1.0).abs()).fold(0.0, f32::max);
        assert!(left < 0.01, "still flickers by {left}");
        assert!(t.verdicts.iter().all(|v| matches!(v, Verdict::Review { reason: crate::analyze::Reason::WeakMatch, .. })));
        // With nothing to line up, none of them is in question.
        p.align.on = false;
        assert!(Timeline::build(&p, &a).unwrap().verdicts.iter().all(|v| *v == Verdict::Good));
    }

    #[test]
    fn plain_photos_measure_the_ground_below_where_the_sky_ends() {
        let (mut p, mut a) = project(60);
        let mut set = (*p.set).clone();
        set.is_360 = false;
        p = Project::new(set);
        p.view.horizon = 0.75;
        // Two photos of aurora low in the sky, above the mountains.
        for i in [30, 31] {
            a.stats[i].cells[8 * 32..12 * 32].fill([90.0; 3]);
        }
        let t = Timeline::build(&p, &a).unwrap();
        assert!(t.gains.iter().all(|g| g.iter().all(|v| (v - 1.0).abs() < 1e-3)), "{:?}", t.gains[30]);
        // Where the sky ends in the middle, as it does until it is set, all stays as it was.
        p.view.horizon = 0.5;
        assert!(Timeline::build(&p, &a).unwrap().gains[30][1] < 0.6);
    }

    #[test]
    fn the_first_and_last_photos_have_as_many_neighbours_as_the_others() {
        let (mut p, a) = project(40);
        let sorted = |t: &Timeline, f: f32| { let mut v = t.around(f, 3, 3); v.sort(); v };
        let t = Timeline::build(&p, &a).unwrap();
        assert_eq!(sorted(&t, 0.0), (0..7).collect::<Vec<_>>());
        assert_eq!(sorted(&t, 1.0), (0..7).collect::<Vec<_>>());
        assert_eq!(sorted(&t, 20.0), (17..24).collect::<Vec<_>>());
        assert_eq!(sorted(&t, 39.0), (33..40).collect::<Vec<_>>());
        assert_eq!(t.around(0.0, 3, 3)[0], 0, "the nearest first");
        // Never more than there are.
        (0..36).for_each(|i| { p.decisions.insert(i, false); });
        assert_eq!(sorted(&Timeline::build(&p, &a).unwrap(), 38.0), [36, 37, 38, 39]);
    }

    #[test]
    fn a_camera_that_turns_more_than_once_around_is_steadied_too() {
        let n = 400;
        let (mut p, mut a) = project(n);
        let turned = |a: &mut Analysis, whole: f32, shake: f32| {
            for i in 0..n {
                let slow = Pose::new(0.0, whole * (i as f32 / (n - 1) as f32 - 0.5), 0.0).mat();
                let quick = Pose::new(shake * (i as f32 * 2.1).sin(), 0.0, 0.0).mat();
                a.matches[i] = Some(Match { pose: Pose::of(&crate::rot::mul(&quick, &slow)), conf: 0.9 });
            }
        };
        p.align.mode = AlignMode::Jumps;
        turned(&mut a, 420.0, 0.0);
        let t = Timeline::build(&p, &a).unwrap();
        let most = t.poses.iter().map(|p| p.distance(&Pose::default())).fold(0.0, f32::max);
        assert!(most < 10.0, "turned by {most}");
        // On waves as well: the shaking goes, the slow turning stays.
        turned(&mut a, 1000.0, 2.0);
        let t = Timeline::build(&p, &a).unwrap();
        for i in 30..n - 30 {
            let shake = Pose::new(2.0 * (i as f32 * 2.1).sin(), 0.0, 0.0);
            assert!(t.poses[i].distance(&shake) < 0.3, "photo {i}: {:?} for {shake:?}", t.poses[i]);
        }
        // Half as strong is half the way, not the other way round.
        (p.align.mode, p.align.strength) = (AlignMode::Lock, 0.5);
        turned(&mut a, 420.0, 0.0);
        let t = Timeline::build(&p, &a).unwrap();
        assert!(t.poses.windows(2).all(|w| w[0].distance(&w[1]) < 1.0));
    }

    #[test]
    fn json_round_trip_and_newer_version() {
        let (mut p, _) = project(5);
        p.takes.push(take(1, 0.0, 4.0, |f| f, 1.0));
        p.align.anchor = crate::align::Anchor::Area { x0: 0.1, y0: 0.2, x1: 0.3, y1: 0.4, photo: 0 };
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a/b.json");
        p.save(&f).unwrap();
        let q = Project::load(&f).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), serde_json::to_value(&q).unwrap());
        p.version = 99;
        p.save(&f).unwrap();
        assert!(Project::load(&f).unwrap_err().to_string().contains("newer version"));
        std::fs::write(&f, "{").unwrap();
        assert_eq!(Project::load(&f).unwrap().version, 1, "the one saved before stands in for a damaged file");
        std::fs::remove_file(f.with_extension("bak")).unwrap();
        assert!(Project::load(&f).unwrap_err().to_string().contains("damaged"));
    }

    #[test]
    fn undo_restores_exactly() {
        let (p, _) = project(5);
        let first = serde_json::to_value(&p).unwrap();
        let mut h = History::new(p);
        for v in [0.2, 0.3, 0.4] {
            let mut q = h.now.clone();
            q.align.strength = v;
            h.edit("strength", q);
        }
        assert!(h.undo() && !h.undo(), "a slider drag is one step");
        assert_eq!(serde_json::to_value(&h.now).unwrap(), first);
        assert!(h.redo());
        assert_eq!(h.now.align.strength, 0.4);
    }

    #[test]
    fn an_edit_that_changes_nothing_is_no_step() {
        let (p, _) = project(5);
        let mut h = History::new(p);
        let mut q = h.now.clone();
        q.align.strength = 0.5;
        h.edit("", q.clone());
        assert!(h.undo());
        assert_eq!(h.can(), (false, true));
        // What is chosen already is pressed again.
        h.edit("", h.now.clone());
        h.edit("slider", h.now.clone());
        assert_eq!(h.can(), (false, true), "nothing to undo, and redo is still there");
        h.redo();
        h.edit("", q);
        assert_eq!(h.can(), (true, false));
    }

    #[test]
    fn a_slider_dragged_back_leaves_no_step() {
        let (p, _) = project(5);
        let mut h = History::new(p);
        for v in [0.5, 0.2, 1.0] {
            let mut q = h.now.clone();
            q.align.strength = v;
            h.edit("strength", q);
        }
        h.settle();
        assert_eq!(h.can(), (false, false));
    }

    #[test]
    fn bad_numbers_are_tidied() {
        let (mut p, a) = project(5);
        p.section = [9, 2];
        p.pace = Pace::Rate(f32::NAN);
        p.speed.points.push(SpeedPoint { f: f32::NAN, speed: 0.0, ease: None });
        p.tidy();
        assert!(Timeline::build(&p, &a).unwrap().duration() > 0.0);
    }

    #[test]
    fn each_speed_point_has_its_own_way_to_the_next() {
        use crate::project::{Ease, SpeedPoint, SpeedTrack};
        let (mut p, _) = project(100);
        let pt = |f: f32, speed: f32, ease| SpeedPoint { f, speed, ease };
        p.speed = SpeedTrack { enabled: true, steps: false, points: vec![pt(0.0, 1.0, Some(Ease::Linear)), pt(40.0, 4.0, Some(Ease::Hold)), pt(60.0, 1.0, Some(Ease::Block)), pt(90.0, 2.0, None)] };
        // Linear: halfway in log space is twice as fast.
        assert!((speed_at(&p, 20.0) - 2.0).abs() < 0.01, "{}", speed_at(&p, 20.0));
        // Hold: stays until the next point, then jumps.
        assert!((speed_at(&p, 59.5) - 4.0).abs() < 1e-4);
        assert!((speed_at(&p, 60.0) - 1.0).abs() < 1e-4);
        // Block: stays, eases in over the last photos.
        assert!((speed_at(&p, 70.0) - 1.0).abs() < 1e-4);
        assert!(speed_at(&p, 88.0) > 1.2);
        // In and Out differ from Smooth at a quarter of the way.
        p.speed.points[0].ease = Some(Ease::In);
        let slow = speed_at(&p, 10.0);
        p.speed.points[0].ease = Some(Ease::Out);
        let fast = speed_at(&p, 10.0);
        assert!(slow < 1.1 && fast > 2.0, "{slow} {fast}");
        // Unset follows the track: blocks when steps are on.
        p.speed.steps = true;
        p.speed.points[0].ease = None;
        assert!((speed_at(&p, 20.0) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn keyframes_can_glide_or_cut() {
        use crate::project::{Ease, Key};
        let key = |f: f32, yaw: f32, ease| Key { f, yaw, pitch: 0.0, roll: 0.0, zoom: 0.0, warmth: 0.0, turns: 0, ease };
        let mut keys = vec![key(0.0, 0.0, Some(Ease::Linear)), key(100.0, 40.0, None)];
        let at = |k: &[Key], f: f32| key_at(k, f).unwrap().yaw;
        assert!((at(&keys, 25.0) - 10.0).abs() < 1e-3);
        keys[0].ease = Some(Ease::Hold);
        assert_eq!(at(&keys, 99.0), 0.0);
        keys[0].ease = Some(Ease::Block);
        assert_eq!(at(&keys, 90.0), 0.0);
        assert!(at(&keys, 98.0) > 10.0);
        keys[0].ease = None;
        assert!(at(&keys, 25.0) < 10.0, "smooth starts slowly");
        // Close to the next one it still stays first.
        let keys = vec![key(10.0, 0.0, Some(Ease::Block)), key(13.0, 40.0, None)];
        assert_eq!((at(&keys, 10.0), at(&keys, 11.5), at(&keys, 13.0)), (0.0, 20.0, 40.0));
    }

    #[test]
    fn the_camera_can_glide_through_its_keyframes() {
        let key = |f: f32, yaw: f32| Key { f, yaw, ease: Some(Ease::Through), ..Default::default() };
        let at = |k: &[Key], f: f32| key_at(k, f).unwrap().yaw;
        let turn = |k: &[Key], f: f32| at(k, f + 0.5) - at(k, f - 0.5);
        let mut keys = vec![key(0.0, 0.0), key(50.0, 20.0), key(100.0, 40.0)];
        assert!((turn(&keys, 50.0) - 0.4).abs() < 0.08, "it does not stop in the middle: {}", turn(&keys, 50.0));
        assert!((at(&keys, 0.5) - at(&keys, 0.0)) < 0.05 && (at(&keys, 100.0) - at(&keys, 99.5)) < 0.05, "but at both ends");
        // It never swings past a keyframe, however unevenly they lie, and stands still where it turns back.
        keys = vec![key(0.0, 0.0), key(5.0, 30.0), key(80.0, 31.0), key(90.0, 60.0), key(100.0, 10.0)];
        for w in keys.windows(2) {
            let (lo, hi) = (w[0].yaw.min(w[1].yaw), w[0].yaw.max(w[1].yaw));
            assert!((0..=50).map(|k| at(&keys, w[0].f + (w[1].f - w[0].f) * k as f32 / 50.0)).all(|v| v > lo - 1e-3 && v < hi + 1e-3));
        }
        assert!(turn(&keys, 90.0).abs() < 1.0);
        // Beside a straight way it is as fast as that. Beside one that stops, it stops too.
        keys = vec![Key { ease: Some(Ease::Linear), ..key(0.0, 0.0) }, key(50.0, 20.0), Key { ease: None, ..key(100.0, 50.0) }, key(150.0, 80.0)];
        assert!((at(&keys, 50.5) - 20.2).abs() < 0.02 && (at(&keys, 100.0) - at(&keys, 99.5)) < 0.05, "{} {}", at(&keys, 50.5), at(&keys, 99.5));
        // The speed can do the same.
        let (mut p, _) = project(100);
        let pt = |f: f32, speed: f32| SpeedPoint { f, speed, ease: Some(Ease::Through) };
        p.speed = SpeedTrack { enabled: true, steps: false, points: vec![pt(0.0, 1.0), pt(40.0, 2.0), pt(80.0, 4.0)] };
        assert!((speed_at(&p, 40.0) - 2.0).abs() < 1e-3 && speed_at(&p, 41.0) / speed_at(&p, 39.0) > 1.03);
    }

    #[test]
    fn a_keyframe_can_go_once_around_on_its_way() {
        let straight = |f: f32, turns: i32| Key { f, yaw: 30.0, turns, ease: Some(Ease::Linear), ..Default::default() };
        let at = |k: &[Key], f: f32| key_at(k, f).unwrap().yaw;
        let keys = [straight(0.0, 1), straight(100.0, -2), straight(200.0, 0)];
        assert!((at(&keys, 25.0) - 120.0).abs() < 1e-3 && (at(&keys, 150.0) - (30.0 - 360.0)).abs() < 1e-3, "{} {}", at(&keys, 25.0), at(&keys, 150.0));
        // Added to the short way.
        let keys = [Key { yaw: 170.0, ..straight(0.0, 1) }, Key { yaw: -170.0, ..straight(100.0, 0) }];
        assert!((at(&keys, 50.0) - (170.0 + 190.0)).abs() < 1e-3);
        // Keyframes from before have none, and those without are written as before.
        let old: Key = serde_json::from_str(r#"{"f": 1.0, "yaw": 2.0}"#).unwrap();
        assert_eq!(old.turns, 0);
        assert!(!serde_json::to_string(&old).unwrap().contains("turns"));
        let again: Key = serde_json::from_str(&serde_json::to_string(&keys[0]).unwrap()).unwrap();
        assert_eq!(again, keys[0]);
    }

    #[test]
    fn only_what_an_edit_changes_is_worked_out_again() {
        let (mut p, mut a) = project(400);
        a.stats.iter_mut().enumerate().for_each(|(i, s)| s.cells.fill([50.0 + (i % 5) as f32; 3]));
        p.takes = vec![take(1, 0.0, 200.0, |f| f, 1.0), take(2, 210.0, 399.0, |f| -f, 1.0)];
        p.takes.iter_mut().for_each(|t| t.smoothing = 20.0);
        p.align.mode = AlignMode::Jumps;
        let mut kept = Kept::default();
        let mut build = |p: &Project| Timeline::build_from(p, &a, &|_| false, false, &mut kept).unwrap();
        let first = build(&p);
        p.look.exposure = 0.5;
        p.fx.clock = true;
        p.light.strength = 0.5;
        let second = build(&p);
        assert!(Arc::ptr_eq(&first.light, &second.light), "the light");
        assert!((0..2).all(|i| Arc::ptr_eq(&first.segments[i].path, &second.segments[i].path)), "the moves");
        // One move is changed: the other stays.
        p.takes[1].adjust.yaw = 5.0;
        let third = build(&p);
        assert!(Arc::ptr_eq(&first.segments[0].path, &third.segments[0].path) && !Arc::ptr_eq(&first.segments[1].path, &third.segments[1].path));
        // With what was kept it is the same as without.
        p.decisions.insert(100, false);
        p.section = [10, 380];
        p.align.strength = 0.5;
        let (with, without) = (build(&p), Timeline::build(&p, &a).unwrap());
        assert_eq!((&with.gains, &with.poses), (&without.gains, &without.poses));
        assert!((0..400).all(|f| with.camera(f as f32) == without.camera(f as f32)));
    }

    #[test]
    fn blocks_close_together_keep_their_own_speed() {
        let (mut p, _) = project(40);
        let pt = |f: f32, speed: f32| SpeedPoint { f, speed, ease: None };
        p.speed = SpeedTrack { enabled: true, steps: true, points: vec![pt(0.0, 4.0), pt(10.0, 1.0), pt(13.0, 4.0)] };
        assert!((speed_at(&p, 10.0) - 1.0).abs() < 1e-4, "{}", speed_at(&p, 10.0));
        assert!((speed_at(&p, 11.5) - 2.0).abs() < 1e-3, "{}", speed_at(&p, 11.5));
    }

    #[test]
    fn a_pan_goes_on_evenly_where_photos_are_left_out() {
        let (mut p, a) = project(1000);
        p.decisions = (450..550).map(|i| (i, false)).collect();
        let steps = |p: &Project| {
            let t = Timeline::build(p, &a).unwrap();
            let yaw: Vec<f32> = t.slots.iter().map(|s| t.camera(s.pos()).yaw).collect();
            yaw.windows(2).map(|w| short(w[1] - w[0])).collect::<Vec<_>>()
        };
        let most = |v: &[f32]| v.iter().fold(0.0f32, |a, d| a.max(d.abs()));
        p.keys = [(0.0, 0.0), (999.0, 90.0)].map(|(f, yaw)| Key { f, yaw, ease: Some(Ease::Linear), ..Default::default() }).to_vec();
        let v = steps(&p);
        assert!((v.iter().sum::<f32>() - 90.0).abs() < 0.1 && most(&v) < 0.11, "{}", most(&v));
        // The same with a move that was recorded before they were left out.
        p.keys.clear();
        p.takes = vec![take(1, 0.0, 999.0, |f| f * 0.09, 1.0)];
        let v = steps(&p);
        assert!((v.iter().sum::<f32>() - 90.0).abs() < 1.0 && most(&v) < 0.75, "{}", most(&v));
        let t = Timeline::build(&p, &a).unwrap();
        for f in [0.0, 200.0, 449.0, 470.0, 549.9, 550.0, 999.0] {
            assert!((t.uneven(t.even(f)) - f).abs() < 0.01, "{f}");
        }
    }

    #[test]
    fn all_photos_of_a_fast_part_can_be_mixed() {
        let (mut p, a) = project(600);
        p.pace = Pace::Rate(120.0);
        let seen = |p: &Project| {
            let t = Timeline::build(p, &a).unwrap();
            let n = (t.duration() * 30.0) as usize;
            let mut sums = vec![0.0f32; 600];
            for k in 0..n {
                let l = t.layers(k as f64 / 30.0);
                assert!((l.iter().map(|l| l.weight).sum::<f32>() - 1.0).abs() < 1e-3 && l.len() <= 9);
                l.iter().for_each(|l| sums[l.frame] += l.weight);
            }
            sums
        };
        assert!(seen(&p).iter().filter(|v| **v > 0.0).count() < 200);
        p.blend = Blend::All;
        let v = seen(&p);
        // Each of them counts as much as the next.
        assert!(v[4..590].iter().all(|v| (v - 0.25).abs() < 0.02), "{:?}", &v[..20]);
        // Far too many for one picture, evenly spread ones stand for the rest.
        p.pace = Pace::Rate(900.0);
        assert!(seen(&p).iter().filter(|v| **v > 0.0).count() > 120);
        // Slow, it is an ordinary crossfade.
        p.pace = Pace::Rate(10.0);
        let slow = Timeline::build(&p, &a).unwrap().layers(1.234);
        p.blend = Blend::Crossfade;
        assert_eq!(slow, Timeline::build(&p, &a).unwrap().layers(1.234));
    }
}
