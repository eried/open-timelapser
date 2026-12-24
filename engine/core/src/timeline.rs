//! Answers "what does the video show at second t": which photos, how they are mixed,
//! and where the camera looks. Preview and export both ask here.

use crate::align::WEAK;
use crate::analyze::{judge, Verdict};
use crate::ingest::{Analysis, GapMethod};
use crate::project::{AlignMode, Blend, GapChoice, Join, Pace, Project, Sample, Smooth};
use std::collections::{BTreeMap, HashSet};
use crate::rot::{Pose, Span};
use anyhow::{bail, Result};

/// Longer gaps are closed instead of invented.
pub const MAX_FILL: usize = 3;
/// Photos mixed by the motion trail.
const TRAIL: usize = 5;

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
    /// Second at which each slot starts, plus the end.
    starts: Vec<f64>,
    pub rate: f32,
    pub poses: Vec<Pose>,
    /// For the light lane, as shown. The renderer wants them linear.
    pub gains: Vec<[f32; 3]>,
    pub closed_gaps: usize,
    /// Every gap in the section: first missing photo, how many, and whether it is filled.
    pub gaps: Vec<(usize, usize, bool)>,
    gap: GapMethod,
    /// AI pictures that exist, and those still to make, in order.
    made: HashSet<usize>,
    want: Vec<usize>,
    gap_each: BTreeMap<u32, GapChoice>,
    smooth: Vec<Smooth>,
    blend: Blend,
    segments: Vec<Segment>,
    /// Moves mixed or added on top of the ones that take over, lowest first.
    overs: Vec<Over>,
    ease: f32,
    base: Camera,
    keys: Vec<crate::project::Key>,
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
    path: Vec<Sample>,
}

struct Over {
    from: f32,
    to: f32,
    path: Vec<Sample>,
    join: Join,
    strength: f32,
    /// Spans of moves higher up that take over, and so hide this one.
    above: Vec<(f32, f32)>,
}

impl Timeline {
    pub fn build(p: &Project, a: &Analysis) -> Result<Timeline> {
        Self::build_with(p, a, &|_| false, false)
    }

    /// `made` says which AI pictures exist. With the in-betweener (`tool`), AI fills short gaps
    /// by default, and pictures not made yet are listed to be made.
    pub fn build_with(p: &Project, a: &Analysis, made: &dyn Fn(usize) -> bool, tool: bool) -> Result<Timeline> {
        let n = a.stats.len().min(p.set.files.len());
        let (verdicts, used) = Self::chosen(p, a);
        let calm: Vec<bool> = verdicts.iter().zip(&used).map(|(v, u)| *u && *v == Verdict::Good).collect();
        let (from, to) = (p.section[0] as usize, (p.section[1] as usize).min(n));
        let (slots, gaps) = slots(&used, from, to, &p.gaps);
        let closed_gaps = gaps.iter().filter(|g| !g.2).count();
        if slots.is_empty() {
            bail!("No photos left in this section. Bring some back or pick a longer section.");
        }
        let speed = |f: f32| speed_at(p, f);
        let slow: Vec<f64> = slots.iter().map(|s| 1.0 / speed(s.pos()).max(0.01) as f64).collect();
        let total: f64 = slow.iter().sum();
        let rate = match p.pace {
            Pace::Rate(r) => r,
            // However long it is asked to be, between half a photo and 240 photos a second.
            Pace::Length(l) => ((total / l as f64) as f32).clamp(0.5, 240.0),
        };
        let mut starts = vec![0.0];
        for s in &slow {
            starts.push(starts.last().unwrap() + s / rate as f64);
        }
        let mut t = Timeline {
            poses: corrections(p, a, n),
            gains: if p.light.preset == crate::analyze::LightPreset::Off { vec![[1.0; 3]; n] } else { crate::analyze::gains_with(&a.stats[..n], &calm, &p.light.recipe(), p.light.strength) },
            segments: segments(p),
            overs: overs(p),
            verdicts,
            used,
            slots,
            starts,
            rate,
            closed_gaps,
            gaps,
            gap: p.gap.or(if tool { Some(GapMethod::Ai) } else { a.gap }).unwrap_or(GapMethod::Blend),
            made: HashSet::new(),
            want: vec![],
            gap_each: p.gaps.clone(),
            smooth: p.smooth.clone(),
            blend: p.blend,
            ease: p.ease.max(0.0),
            base: Camera { yaw: p.view.yaw, pitch: p.view.pitch, roll: 0.0, fov: p.view.fov, warmth: 0.0 },
            keys: p.keys.clone(),
            span: p.set.span(),
            room: [0.0; 4],
            aspect: p.view.aspect,
            lean: p.view.level_roll,
        };
        t.room = t.shared(from, to);
        {
            let mut ids = vec![];
            for (i, s) in t.slots.iter().enumerate() {
                match (*s, t.slots.get(i + 1)) {
                    // Flow from photo to photo draws gaps its own way.
                    (Slot::Fill { a, b, t: k }, _) if k > 0.0 && t.uses_ai(a) && t.blend != Blend::Flow => ids.push(crate::ai::made_id(a, b, k)),
                    (Slot::Real(a), Some(&Slot::Real(b))) => {
                        if let Some(per) = t.smooth_per(a, b) {
                            ids.extend((1..=per).map(|j| crate::ai::made_id(a, b, j as f32 / (per + 1) as f32)));
                        }
                    }
                    _ => {}
                }
            }
            for i in ids {
                if made(i) {
                    t.made.insert(i);
                } else if tool {
                    t.want.push(i);
                }
            }
        }
        Ok(t)
    }

    /// What the app thinks of each photo read so far, and which are used after the user's decisions.
    pub fn chosen(p: &Project, a: &Analysis) -> (Vec<Verdict>, Vec<bool>) {
        let n = a.stats.len().min(p.set.files.len());
        let mut verdicts = judge(&a.stats[..n], &a.matches[..n.min(a.matches.len())], p.threshold);
        // Photos not read yet are simply not there yet.
        verdicts.truncate(n);
        let used = verdicts
            .iter()
            .enumerate()
            .map(|(i, v)| a.stats[i].ok && p.decisions.get(&(i as u32)).copied().unwrap_or(!matches!(v, Verdict::Out { .. })))
            .collect();
        (verdicts, used)
    }

    /// AI pictures this timeline would show that are not made yet.
    pub fn wanted_ai(&self) -> Vec<usize> {
        self.want.clone()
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
    /// pictures made between them. None when nothing is made there.
    fn smoothed(&self, i: usize, k: f32) -> Option<[Layer; 2]> {
        let (Slot::Real(a), Some(&Slot::Real(b))) = (self.slots[i], self.slots.get(i + 1)) else { return None };
        let per = self.smooth_per(a, b)?;
        let mut nodes = vec![(0.0, a)];
        for j in 1..=per {
            let t = j as f32 / (per + 1) as f32;
            let id = crate::ai::made_id(a, b, t);
            if self.made.contains(&id) {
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
        let i = self.starts.partition_point(|s| *s <= t).saturating_sub(1).min(self.slots.len() - 1);
        let len = self.starts[i + 1] - self.starts[i];
        (i as f32 + ((t - self.starts[i]) / len).clamp(0.0, 1.0) as f32).min(self.slots.len() as f32 - 1.0)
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
            return self.starts[i - 1];
        }
        let (a, b) = (self.slots[i - 1].pos(), self.slots[i].pos());
        self.starts[i - 1] + (self.starts[i] - self.starts[i - 1]) * ((f - a) / (b - a)) as f64
    }

    fn slot_layers(&self, i: usize, w: f32, out: &mut Vec<Layer>) {
        if w <= 0.0 {
            return;
        }
        match self.slots[i] {
            Slot::Real(f) => out.push(Layer { frame: f, weight: w, warp: None }),
            Slot::Fill { a, b, t } => {
                if self.uses_ai(a) {
                    let id = crate::ai::made_id(a, b, t);
                    if self.made.contains(&id) {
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
        let s = self.slot_at(t);
        let (i, k) = (s as usize, s.fract());
        let last = self.slots.len() - 1;
        let mut out = Vec::with_capacity(4);
        match self.blend {
            Blend::Hold => self.slot_layers(i, 1.0, &mut out),
            Blend::Crossfade => match self.smoothed(i, k) {
                Some(l) => out.extend(l),
                None => {
                    self.slot_layers(i, 1.0 - k, &mut out);
                    self.slot_layers((i + 1).min(last), k, &mut out);
                }
            },
            Blend::Trail => {
                let n = TRAIL as f32;
                for d in 0..=TRAIL {
                    let j = i as isize + 1 - d as isize;
                    let w = if d == 0 { k } else if d == TRAIL { 1.0 - k } else { 1.0 };
                    self.slot_layers(j.clamp(0, last as isize) as usize, w / n, &mut out);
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
                        self.slot_layers(i, 1.0 - k, &mut out);
                        self.slot_layers((i + 1).min(last), k, &mut out);
                    }
                }
            }
        }
        merge(out)
    }

    /// Used photos around a moment, nearest first, for noise cleanup and star trails.
    pub fn around(&self, f: f32, before: usize, after: usize) -> Vec<usize> {
        let c = (f.round() as usize).min(self.used.len() - 1);
        let b = (0..=c).rev().filter(|&i| self.used[i]).take(before + 1);
        let a = (c + 1..self.used.len()).filter(|&i| self.used[i]).take(after);
        let mut v: Vec<usize> = b.chain(a).collect();
        v.sort_by_key(|&i| i.abs_diff(c));
        v
    }

    pub fn camera(&self, f: f32) -> Camera {
        let mut c = self.without_keys(f);
        if let Some(k) = key_at(&self.keys, f) {
            c.yaw += k.yaw;
            c.pitch = crate::rot::tilt(c.pitch + k.pitch);
            c.roll += k.roll;
            c.fov = (c.fov * 2f32.powf(-k.zoom)).clamp(2.0, 170.0);
            c.warmth = k.warmth;
        }
        self.within(c)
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

    /// The framing before hand corrections: the takes, or the default view.
    pub fn without_keys(&self, f: f32) -> Camera {
        let mut c = self.under(f);
        for o in &self.overs {
            let hidden = o.above.iter().map(|&(a, b)| presence(a, b, f, self.ease)).fold(0.0, f32::max);
            let w = presence(o.from, o.to, f, self.ease) * o.strength * (1.0 - hidden);
            if w <= 0.0 {
                continue;
            }
            let s = sample(&o.path, f);
            match o.join {
                Join::Mix => c = mix(c, Camera { yaw: s.yaw, pitch: s.pitch, roll: s.roll, fov: s.fov, warmth: c.warmth }, w),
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

    /// The move in charge among those that take over, or the default view.
    fn under(&self, f: f32) -> Camera {
        if self.segments.is_empty() {
            return self.base;
        }
        let i = self.segments.partition_point(|s| s.to <= f).min(self.segments.len() - 1);
        let here = self.segments[i].at(f);
        let half = self.ease * 0.5;
        // Within half an ease of a border, mix with the take on the other side.
        if i > 0 && f < self.segments[i].from + half {
            let x = (f - self.segments[i].from + half) / self.ease;
            return mix(self.segments[i - 1].at(f), here, smooth(x));
        }
        if i + 1 < self.segments.len() && f > self.segments[i].to - half {
            let x = (f - self.segments[i].to + half) / self.ease;
            return mix(here, self.segments[i + 1].at(f), smooth(x));
        }
        here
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

/// Mixes two directions the short way round.
fn mix(a: Camera, b: Camera, t: f32) -> Camera {
    let near = |a: f32, b: f32| a + (b - a + 180.0).rem_euclid(360.0) - 180.0;
    let l = |a: f32, b: f32| a + (b - a) * t;
    Camera { yaw: l(a.yaw, near(a.yaw, b.yaw)), pitch: l(a.pitch, b.pitch), roll: l(a.roll, near(a.roll, b.roll)), fov: l(a.fov, b.fov), warmth: l(a.warmth, b.warmth) }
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

/// What the Timing lane alone says.
pub fn track_at(t: &crate::project::SpeedTrack, f: f32) -> f32 {
    let mut v = 1.0;
    if t.enabled && !t.points.is_empty() {
        use crate::project::Ease;
        let i = t.points.partition_point(|q| q.f <= f);
        let ease = |q: &crate::project::SpeedPoint| q.ease.unwrap_or(if t.steps { Ease::Block } else { Ease::Smooth });
        let mix = |a: f32, b: f32, k: f32| (a.ln() + (b.ln() - a.ln()) * k).exp();
        v = if i == 0 {
            t.points[0].speed
        } else if i == t.points.len() {
            t.points[i - 1].speed
        } else {
            let (a, b) = (&t.points[i - 1], &t.points[i]);
            match ease(a) {
                Ease::Hold => a.speed,
                // Blocks still ease into each other over a few photos.
                Ease::Block => {
                    let d = b.f - f;
                    if d < 6.0 { mix(a.speed, b.speed, smooth(1.0 - d / 6.0)) } else { a.speed }
                }
                e => mix(a.speed, b.speed, e.curve((f - a.f) / (b.f - a.f).max(1e-6))),
            }
        };
    }
    v
}

/// Speed at a photo position: the drawn curve, and the recorded speed of takes that use it.
pub fn speed_at(p: &Project, f: f32) -> f32 {
    let mut v = track_at(&p.speed, f);
    if let Some(t) = p.takes.iter().rev().find(|t| t.enabled && covers(t, f)) {
        if t.use_speed {
            v *= t.rate_at(f);
        }
    }
    v.clamp(0.02, 50.0)
}

fn covers(t: &crate::project::Take, f: f32) -> bool {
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
            s.yaw = p.yaw + (s.yaw - p.yaw + 180.0).rem_euclid(360.0) - 180.0;
            s.roll = p.roll + (s.roll - p.roll + 180.0).rem_euclid(360.0) - 180.0;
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

/// The fewest samples that stay within `tolerance` degrees of the path. Ends are kept.
pub fn simplify(v: &[Sample], tolerance: f32) -> Vec<Sample> {
    if v.len() < 3 {
        return v.to_vec();
    }
    let mut keep = vec![false; v.len()];
    let (first, last) = (0, v.len() - 1);
    keep[first] = true;
    keep[last] = true;
    let mut todo = vec![(first, last)];
    while let Some((a, b)) = todo.pop() {
        let (sa, sb) = (v[a], v[b]);
        let far = (a + 1..b)
            .map(|i| {
                let k = (v[i].f - sa.f) / (sb.f - sa.f).max(1e-6);
                let l = |x: f32, y: f32| x + (y - x) * k;
                let d = (v[i].yaw - l(sa.yaw, sb.yaw)).abs().max((v[i].pitch - l(sa.pitch, sb.pitch)).abs()).max((v[i].fov - l(sa.fov, sb.fov)).abs());
                (d, i)
            })
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((_, i)) = far.filter(|f| f.0 > tolerance) {
            keep[i] = true;
            todo.push((a, i));
            todo.push((i, b));
        }
    }
    v.iter().zip(keep).filter(|k| k.1).map(|k| *k.0).collect()
}

pub fn smoothed(v: &[Sample], width: f32) -> Vec<Sample> {
    let v = unwrap(v);
    if width < 0.5 || v.len() < 3 {
        return v;
    }
    let r = (width * 2.5).ceil() as isize;
    let last = v.len() as isize - 1;
    (0..=last)
        .map(|i| {
            let mut o = Sample { yaw: 0.0, pitch: 0.0, roll: 0.0, fov: 0.0, ..v[i as usize] };
            let mut w = 0.0;
            for d in -r..=r {
                let k = (-0.5 * (d as f32 / width).powi(2)).exp();
                let s = v[(i + d).clamp(0, last) as usize];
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

/// Enabled takes that have something left: how each joins, its span and its smoothed path.
fn live(p: &Project) -> Vec<(Join, f32, f32, f32, Vec<Sample>)> {
    p.takes
        .iter()
        .filter(|t| t.enabled)
        .filter_map(|t| {
            let path = t.path();
            let (a, b) = t.span()?;
            (path.len() > 1).then(|| (t.join, t.strength, a, b, smoothed(&path, t.smoothing)))
        })
        .collect()
}

/// Moves that mix or add, each with the moves above it that take over.
fn overs(p: &Project) -> Vec<Over> {
    let all = live(p);
    let mut out = Vec::new();
    for (i, (join, strength, from, to, path)) in all.iter().enumerate() {
        if *join == Join::Replace || *strength <= 0.0 {
            continue;
        }
        let above = all[i + 1..].iter().filter(|u| u.0 == Join::Replace).map(|u| (u.2, u.3)).collect();
        out.push(Over { from: *from, to: *to, path: path.clone(), join: *join, strength: *strength, above });
    }
    out
}

/// Splits the timeline between the takes that take over. Where they overlap the later one wins.
/// Gaps between takes are shared: each side holds its framing up to the middle.
fn segments(p: &Project) -> Vec<Segment> {
    let takes: Vec<(f32, f32, Vec<Sample>)> = live(p).into_iter().filter(|t| t.0 == Join::Replace).map(|t| (t.2, t.3, t.4)).collect();
    let mut cuts: Vec<f32> = takes.iter().flat_map(|t| [t.0, t.1]).collect();
    cuts.sort_by(f32::total_cmp);
    cuts.dedup();
    let mut out: Vec<(usize, f32, f32)> = Vec::new();
    for w in cuts.windows(2) {
        let mid = (w[0] + w[1]) * 0.5;
        if let Some(i) = takes.iter().rposition(|t| t.0 <= mid && mid <= t.1) {
            match out.last_mut() {
                Some(l) if l.0 == i && l.2 == w[0] => l.2 = w[1],
                _ => out.push((i, w[0], w[1])),
            }
        }
    }
    for k in 1..out.len() {
        let m = (out[k - 1].2 + out[k].1) * 0.5;
        out[k - 1].2 = m;
        out[k].1 = m;
    }
    out.into_iter().map(|(i, from, to)| Segment { from, to, path: takes[i].2.clone() }).collect()
}

fn key_at(keys: &[crate::project::Key], f: f32) -> Option<crate::project::Key> {
    let i = keys.partition_point(|k| k.f <= f);
    if i == 0 {
        return keys.first().cloned();
    }
    if i == keys.len() {
        return keys.last().cloned();
    }
    let (a, b) = (&keys[i - 1], &keys[i]);
    use crate::project::Ease;
    let x = (f - a.f) / (b.f - a.f).max(1e-6);
    let k = match a.ease.unwrap_or(Ease::Smooth) {
        Ease::Hold => 0.0,
        // Stays, then moves over the last six photos.
        Ease::Block => smooth(1.0 - ((b.f - f) / 6.0).min(1.0)),
        e => e.curve(x),
    };
    let l = |a: f32, b: f32| a + (b - a) * k;
    let yaw = a.yaw + ((b.yaw - a.yaw + 180.0).rem_euclid(360.0) - 180.0) * k;
    Some(crate::project::Key { f, yaw, pitch: l(a.pitch, b.pitch), roll: l(a.roll, b.roll), zoom: l(a.zoom, b.zoom), warmth: l(a.warmth, b.warmth), ease: None })
}

/// How far each photo is turned back. Weak matches take the value between their neighbours.
fn corrections(p: &Project, a: &Analysis, n: usize) -> Vec<Pose> {
    if !p.align.on {
        return vec![Pose::default(); n];
    }
    let good: Vec<(usize, Pose)> = (0..n).filter_map(|i| a.matches.get(i).copied().flatten().filter(|m| m.conf >= WEAK).map(|m| (i, m.pose))).collect();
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
    let slow = |i: usize| {
        let (mut s, mut w) = ([0.0; 3], 0.0);
        for j in i.saturating_sub(24)..(i + 25).min(n) {
            let k = (-0.5 * ((j as f32 - i as f32) / 10.0).powi(2)).exp();
            let v = raw[j].arr();
            (0..3).for_each(|c| s[c] += v[c] * k);
            w += k;
        }
        Pose::new(s[0] / w, s[1] / w, s[2] / w)
    };
    (0..n)
        .map(|i| {
            let mut v = raw[i];
            if p.align.mode == AlignMode::Jumps {
                let s = slow(i);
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
        let set = SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files, interval_s: 10.0, is_360: true, fov: 0.0 };
        let s = FrameStats { ok: true, luma: 50.0, sky: 50.0, ground: 50.0, cells: vec![[50.0; 3]; 512], ..Default::default() };
        let mut a: Analysis = serde_json::from_str(r#"{"version":1,"stats":[],"matches":[],"gap":"blend"}"#).unwrap();
        a.stats = vec![s; n];
        a.matches = vec![Some(Match { pose: Pose::default(), conf: 0.9 }); n];
        (Project::new(set), a)
    }
    fn take(id: u32, from: f32, to: f32, yaw: impl Fn(f32) -> f32, rate: f32) -> Take {
        let n = ((to - from) * 2.0) as usize;
        let samples = (0..=n)
            .map(|i| {
                let f = from + (to - from) * i as f32 / n as f32;
                Sample { f, yaw: yaw(f), pitch: 0.0, roll: 0.0, fov: 80.0, rate }
            })
            .collect();
        Take { id, name: String::new(), enabled: true, smoothing: 0.0, use_speed: false, samples: Arc::new(samples), adjust: Default::default(), join: Join::Replace, strength: 1.0 }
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
        p.keys = vec![Key { f: 40.0, yaw: 5.0, pitch: 0.0, roll: 0.0, zoom: 1.0, warmth: 0.0, ease: None }];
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
    fn smoothing_uses_the_nearest_made_pictures() {
        let (mut p, a) = project(40);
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
    fn json_round_trip_and_newer_version() {
        let (mut p, _) = project(5);
        p.takes.push(take(1, 0.0, 4.0, |f| f, 1.0));
        p.align.anchor = crate::align::Anchor::Area { x0: 0.1, y0: 0.2, x1: 0.3, y1: 0.4 };
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a/b.json");
        p.save(&f).unwrap();
        let q = Project::load(&f).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), serde_json::to_value(&q).unwrap());
        p.version = 99;
        p.save(&f).unwrap();
        assert!(Project::load(&f).unwrap_err().to_string().contains("newer version"));
        std::fs::write(&f, "{").unwrap();
        assert!(Project::load(&f).is_err());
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
        let key = |f: f32, yaw: f32, ease| Key { f, yaw, pitch: 0.0, roll: 0.0, zoom: 0.0, warmth: 0.0, ease };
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
    }
}
