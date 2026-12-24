//! Everything one output picture needs, worked out from the project at second `t`.

use crate::ingest::Analysis;
use crate::project::{Look, Project, Projection};
use crate::rot::{self, mul, Pose, Span, M3};
use std::f32::consts::PI;
use crate::timeline::{Timeline, Warp};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Base = 0,
    /// Neighbours averaged to lower noise.
    Clean = 1,
    /// Neighbours compared to find people and cars.
    Passing = 2,
    /// The other picture when comparing.
    Other = 3,
}

#[derive(Clone, Debug)]
pub struct ShotLayer {
    pub frame: usize,
    pub weight: f32,
    pub gain: [f32; 3],
    /// Reference world to photo.
    pub turn: M3,
    pub warp: Option<Warp>,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Compare {
    #[default]
    Off,
    /// This picture on the left of `at`, photo `with` on the right. Above and below when `down`.
    Split {
        with: usize,
        at: f32,
        #[serde(default)]
        down: bool,
    },
    /// What differs from photo `with`, made `boost` times stronger.
    Difference { with: usize, boost: f32 },
    /// The untouched photo on the right, to judge alignment and light.
    Before {
        at: f32,
        #[serde(default)]
        down: bool,
    },
}

impl Compare {
    pub(super) fn mode(&self) -> u32 {
        match self {
            Compare::Off => 0,
            Compare::Split { .. } => 1,
            Compare::Difference { .. } => 2,
            Compare::Before { .. } => 3,
        }
    }
    pub(super) fn values(&self) -> [f32; 4] {
        match *self {
            Compare::Split { at, down, .. } | Compare::Before { at, down } => [at, 0.0, down as u32 as f32, 0.0],
            Compare::Difference { boost, .. } => [0.0, boost, 0.0, 0.0],
            Compare::Off => [0.0; 4],
        }
    }
}

#[derive(Clone, Debug)]
pub struct TrailFrame {
    pub index: usize,
    pub turn: M3,
    pub gain: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Trail {
    pub frames: Vec<TrailFrame>,
    /// Usable photos in each group of 16.
    lens: Vec<usize>,
    pub key: u64,
    /// A photo's share of the trail is this to the power of its age in photos. 1 never fades.
    pub fade: f32,
    /// The newest photo the trail is seen from.
    pub end: usize,
    /// Brightness range of lights that trail, and the radius in trail pixels of the ring a
    /// light must stand out from (0: anything bright trails).
    pub filter: [f32; 3],
    /// Only above the horizon.
    pub sky: bool,
    /// How bright, with the fade in at the start.
    pub strength: f32,
    pub span: Span,
}
impl Trail {
    pub(super) fn block_len(&self, b: usize) -> usize {
        self.lens[b]
    }
    /// Names a block of photos laid together, seen from its newest one.
    pub(super) fn block_key(&self, c: &[TrailFrame]) -> u64 {
        hash(&(c, self.fade, self.filter))
    }
}

/// What a mount filled with a patch shows: a picture over a colour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Patch {
    pub picture: Option<std::path::PathBuf>,
    /// Linear light.
    pub colour: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Shot {
    pub layers: Vec<ShotLayer>,
    pub view: M3,
    pub level: M3,
    pub projection: Projection,
    pub fov: f32,
    pub look: Look,
    /// Degrees covered around straight down.
    pub cover: f32,
    /// Length compared to width, direction in degrees, how it is filled, and how far it is
    /// moved off straight down, forward and sideways in degrees.
    pub cover_shape: [f32; 5],
    /// How different a neighbour may be and still be averaged. 0 is off.
    pub cleanup: f32,
    pub passing: f32,
    pub trail: Option<Trail>,
    pub compare: Compare,
    /// Photo position.
    pub at: f32,
    pub patch: Patch,
    /// A drawn outline of the mount, each corner degrees round and degrees down from
    /// straight down, as the camera sees it. Fewer than 3: the shape from the settings.
    pub outline: Vec<[f32; 2]>,
    pub span: Span,
    /// For plain photos: where the middle of the view is on them, at distance 1. They are
    /// panned over like a print, not turned.
    pub slide: [f32; 2],
    /// How high the sky begins, at distance 1.
    pub horizon: f32,
}

impl Shot {
    /// The direction under a spot of the picture (0 to 1 across and down), as the camera
    /// sees it: degrees round and degrees from straight down, as an outline keeps them.
    pub fn point_at(&self, x: f32, y: f32, aspect: f32) -> Option<[f32; 2]> {
        let d = match self.projection {
            Projection::Full => {
                let (lon, lat) = ((x - 0.5) * 2.0 * PI, (0.5 - y) * PI);
                [lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos()]
            }
            p => {
                let e = super::extents(p, self.fov, aspect);
                let q = [(x * 2.0 - 1.0) * e[0], (1.0 - y * 2.0) * e[1]];
                if p == Projection::Flat {
                    let n = (q[0] * q[0] + q[1] * q[1] + 1.0).sqrt();
                    [q[0] / n, q[1] / n, 1.0 / n]
                } else {
                    let r = q[0] * q[0] + q[1] * q[1];
                    [2.0 * q[0] / (1.0 + r), 2.0 * q[1] / (1.0 + r), (1.0 - r) / (1.0 + r)]
                }
            }
        };
        let c = rot::apply(&self.layers.first()?.turn, rot::apply(&self.level, rot::apply(&self.view, d)));
        let round = c[0].atan2(c[2]).to_degrees();
        Some([round, (-c[1]).clamp(-1.0, 1.0).acos().to_degrees()])
    }

    /// Where a direction as `point_at` gives it shows on the picture, if it does.
    pub fn screen_of(&self, at: [f32; 2], aspect: f32) -> Option<[f32; 2]> {
        let (a, t) = (at[0].to_radians(), at[1].to_radians());
        let c = [a.sin() * t.sin(), -t.cos(), a.cos() * t.sin()];
        let back = |m: &M3, v| rot::apply(&rot::transpose(m), v);
        let d = back(&self.view, back(&self.level, back(&self.layers.first()?.turn, c)));
        let (x, y) = match self.projection {
            Projection::Full => (d[0].atan2(d[2]) / (2.0 * PI) + 0.5, 0.5 - d[1].clamp(-1.0, 1.0).asin() / PI),
            p => {
                let k = if p == Projection::Flat { d[2] } else { 1.0 + d[2] };
                if k <= 1e-4 {
                    return None;
                }
                let e = super::extents(p, self.fov, aspect);
                ((d[0] / k / e[0] + 1.0) * 0.5, (1.0 - d[1] / k / e[1]) * 0.5)
            }
        };
        ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some([x, y])
    }

    /// The outline as the shader takes it: corners on the ground seen from above, their middle,
    /// and the distance from the middle to the nearest side. None without a shape.
    pub fn outline_ground(&self) -> Option<(Vec<[f32; 2]>, [f32; 2], f32)> {
        if self.outline.len() < 3 {
            return None;
        }
        let mut g: Vec<[f32; 2]> = self
            .outline
            .iter()
            .map(|p| {
                let (a, r) = (p[0].to_radians(), (0.5 * p[1].clamp(0.0, 170.0).to_radians()).tan());
                [a.sin() * r, a.cos() * r]
            })
            .collect();
        let middle = |g: &[[f32; 2]]| [0, 1].map(|k| g.iter().map(|p| p[k]).sum::<f32>() / g.len() as f32);
        let mut mid = middle(&g);
        // Bent inwards or clicked out of order, it has no edge in some directions, and everything
        // there would be covered. Its outermost corners go all the way round.
        if super::ways().any(|d| super::hit(&g, mid, d) >= super::FAR) {
            g = hull(g);
            if g.len() < 3 {
                return None;
            }
            mid = middle(&g);
        }
        let side = (0..g.len())
            .map(|i| {
                let (a, b) = (g[i], g[(i + 1) % g.len()]);
                let e = [b[0] - a[0], b[1] - a[1]];
                let u = (((mid[0] - a[0]) * e[0] + (mid[1] - a[1]) * e[1]) / (e[0] * e[0] + e[1] * e[1]).max(1e-9)).clamp(0.0, 1.0);
                ((a[0] + e[0] * u - mid[0]).powi(2) + (a[1] + e[1] * u - mid[1]).powi(2)).sqrt()
            })
            .fold(f32::MAX, f32::min);
        Some((g, mid, side.max(1e-3)))
    }
    pub fn frames(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.layers.iter().map(|l| l.frame).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    pub fn flows(&self) -> Vec<(usize, usize)> {
        let mut v: Vec<(usize, usize)> = self.layers.iter().filter_map(|l| l.warp.map(|w| (w.a, w.b))).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// The outermost of these points, one after the other all the way round.
fn hull(mut p: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let half = |p: &mut dyn Iterator<Item = [f32; 2]>| {
        let mut o: Vec<[f32; 2]> = vec![];
        for c in p {
            // Drops the ones before it that would make a bend inwards.
            while let [.., a, b] = o[..] {
                if (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.0 {
                    break;
                }
                o.pop();
            }
            o.push(c);
        }
        o.pop();
        o
    };
    let mut o = half(&mut p.iter().copied());
    o.extend(half(&mut p.iter().rev().copied()));
    o
}

pub(crate) fn hash<T: std::fmt::Debug>(v: &T) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{v:?}").hash(&mut h);
    h.finish().max(1)
}

/// Directions that replace the camera path, while recording or looking around by hand.
pub type Aim = Option<crate::timeline::Camera>;

/// Factors were measured on stored values; light is mixed in linear space.
fn gain(tl: &Timeline, i: usize) -> [f32; 3] {
    tl.gain(i).map(|g| g.powf(2.2))
}

/// The photos of the picture at second `t`, and how each goes into it.
pub fn layers(p: &Project, tl: &Timeline, t: f64, compare: Compare) -> Vec<ShotLayer> {
    let f = tl.photo_at(t);
    let layer = |frame, weight, kind| ShotLayer { frame, weight, gain: gain(tl, frame), turn: tl.turn(frame), warp: None, kind };
    let base = tl.layers(t);
    let mut layers: Vec<ShotLayer> = base.iter().map(|l| ShotLayer { warp: l.warp, ..layer(l.frame, l.weight, Kind::Base) }).collect();
    let near = f.round().clamp(0.0, tl.used.len() as f32 - 1.0);
    if p.fx.denoise > 0 {
        let k = p.fx.denoise.min(6) as usize;
        let extra = tl.around(near, k, k).into_iter().filter(|i| base.iter().all(|b| b.frame != *i));
        layers.extend(extra.map(|i| layer(i, 1.0, Kind::Clean)));
    }
    if p.fx.remove_passing {
        let k = p.fx.passing_reach.clamp(2, 7) as usize;
        layers.extend(tl.around(near, k, k).into_iter().map(|i| layer(i, 1.0, Kind::Passing)));
    }
    match compare {
        Compare::Split { with, .. } | Compare::Difference { with, .. } if with < tl.used.len() => layers.push(layer(with, 1.0, Kind::Other)),
        Compare::Before { .. } => {
            let i = base.iter().max_by(|a, b| a.weight.total_cmp(&b.weight)).map_or(0, |l| l.frame);
            layers.push(ShotLayer { gain: [1.0; 3], turn: rot::IDENT, ..layer(i, 1.0, Kind::Other) });
        }
        _ => {}
    }
    layers
}

pub fn shot(p: &Project, tl: &Timeline, _a: &Analysis, t: f64, aim: Aim, compare: Compare) -> Shot {
    let f = tl.photo_at(t);
    let cam = aim.map_or_else(|| tl.camera(f), |c| tl.within(c));

    let trail = (p.fx.star_trails > 0).then(|| {
        let fx = &p.fx;
        let n = fx.star_trails as usize;
        let first = p.section[0] as usize;
        let end = (f.floor() as usize).min(tl.used.len() - 1).max(first);
        // A comet keeps the last photos and fades them; a growing trail builds from the start, then holds.
        let (start, last, fade) = if fx.trail_growing { (first, end.min(first + n - 1), 1.0) } else { ((end + 1).saturating_sub(n).max(first), end, 0.03f32.powf(1.0 / n as f32)) };
        let frames: Vec<TrailFrame> = (start..=last).filter(|&i| tl.used[i]).map(|i| TrailFrame { index: i, turn: tl.turn(i), gain: gain(tl, i) }).collect();
        let lens = tl.used.chunks(super::BLOCK).map(|c| c.iter().filter(|u| **u).count()).collect();
        let filter = [fx.trail_bright[0], fx.trail_bright[1], if fx.trail_size >= 1.0 { 0.0 } else { 1.0 + 15.0 * fx.trail_size }];
        let ease = if fx.trail_ease == 0 { 1.0 } else { ((f - first as f32 + 1.0) / fx.trail_ease as f32).clamp(0.0, 1.0) };
        Trail { span: tl.span, key: hash(&(tl.span, &frames, fade, filter, if fade < 1.0 { end } else { 0 })), frames, lens, fade, end, filter, sky: fx.trail_sky, strength: fx.trail_boost * ease }
    });

    let plain = tl.span != Span::Sphere;
    // Wide and planet views need the whole surroundings.
    let projection = if plain && p.view.projection != Projection::Full { Projection::Flat } else { p.view.projection };
    let (view, fov) = match projection {
        Projection::Flat if plain => (rot::view(0.0, 0.0, cam.roll), cam.fov),
        Projection::Full => (rot::IDENT, 360.0),
        // A planet looks straight down; looking up or down leans it.
        Projection::Planet => (rot::view(cam.yaw, cam.pitch - 90.0, cam.roll), (150.0 + cam.fov * 1.4).clamp(120.0, 345.0)),
        Projection::Wide => (rot::view(cam.yaw, cam.pitch, cam.roll), (cam.fov * 1.4).min(260.0)),
        Projection::Flat => (rot::view(cam.yaw, cam.pitch, cam.roll), cam.fov.min(150.0)),
    };
    let mut look = p.look.clone();
    look.warmth += cam.warmth;
    let lean = Pose::new(0.0, 0.0, p.view.level_roll).mat();
    Shot {
        layers: layers(p, tl, t, compare),
        view,
        level: match projection {
            // The whole of a plain photo is shown as it was taken.
            Projection::Full if plain => rot::IDENT,
            _ if plain => lean,
            _ => mul(&Pose::new(p.view.level_pitch, 0.0, 0.0).mat(), &lean),
        },
        projection,
        fov,
        look,
        cover: if plain { 0.0 } else { p.fx.patch_below },
        cover_shape: [
            if p.fx.mount == crate::project::Mount::Car { p.fx.mount_length } else { 1.0 },
            p.fx.mount_turn,
            p.fx.mount_fill as u32 as f32,
            p.fx.mount_shift[0],
            p.fx.mount_shift[1],
        ],
        cleanup: if p.fx.denoise > 0 { 0.25 } else { 0.0 },
        // The smallest change that counts, 0 when off.
        passing: if p.fx.remove_passing { 0.03 - 0.026 * p.fx.passing_sensitivity.clamp(0.0, 1.0) } else { 0.0 },
        trail,
        compare,
        at: f,
        patch: Patch {
            picture: (!p.fx.mount_picture.is_empty()).then(|| p.fx.mount_picture.clone().into()),
            colour: p.fx.mount_colour.map(|c| c.powf(2.2)),
        },
        outline: if plain { vec![] } else { p.fx.mount_outline.clone() },
        span: tl.span,
        slide: if plain && projection == Projection::Flat { [cam.yaw.to_radians().tan(), cam.pitch.to_radians().tan()] } else { [0.0; 2] },
        horizon: match tl.span {
            Span::Window { y, .. } => (1.0 - 2.0 * p.view.horizon) * y,
            Span::Sphere => 0.0,
        },
    }
}
