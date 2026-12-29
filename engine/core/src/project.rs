//! The edit: everything the user decided about one timelapse. Saved as JSON.
//!
//! Positions along the timelapse are photo numbers (0 = first photo, fractions allowed),
//! so a move stays attached to the same moment when frames are excluded or speed changes.

use crate::align::Anchor;
use crate::analyze::LightPreset;
use crate::catalog::SetInfo;
use crate::ingest::GapMethod;
use crate::rot::{self, Pose};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const VERSION: u32 = 1;
/// What [`Project::load`] says of a file it can make nothing of.
pub const DAMAGED: &str = "the project file is damaged";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AlignMode {
    #[default]
    Lock,
    /// Keeps slow movement and removes jumps.
    Jumps,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlignEdit {
    pub on: bool,
    pub mode: AlignMode,
    pub anchor: Anchor,
    pub strength: f32,
    /// Extra strength for pitch, yaw and roll.
    pub axes: [f32; 3],
}
impl Default for AlignEdit {
    fn default() -> Self {
        AlignEdit { on: true, mode: AlignMode::Lock, anchor: Anchor::Ground, strength: 1.0, axes: [1.0; 3] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightEdit {
    pub preset: LightPreset,
    pub strength: f32,
    /// Used when the preset is Custom.
    pub custom: crate::analyze::LightRecipe,
}
impl Default for LightEdit {
    fn default() -> Self {
        LightEdit { preset: LightPreset::Starlight, strength: 1.0, custom: Default::default() }
    }
}
impl LightEdit {
    pub fn recipe(&self) -> crate::analyze::LightRecipe {
        if self.preset == LightPreset::Custom { self.custom } else { self.preset.recipe() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    Hold,
    #[default]
    Crossfade,
    Trail,
    Flow,
    /// All photos that pass while a picture of the video lasts.
    All,
}

/// The user sets one, the other follows.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pace {
    /// Photos per second of video.
    Rate(f32),
    /// Length of the video in seconds.
    Length(f32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeedPoint {
    pub f: f32,
    /// 1 is normal, 2 is twice as fast.
    pub speed: f32,
    /// How the speed goes from this point to the next. Unset follows the track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
}

/// How a value travels from one point to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// Slow out of the point, slow into the next.
    Smooth,
    /// At an even rate.
    Linear,
    /// Starts slowly, arrives fast.
    In,
    /// Starts fast, arrives slowly.
    Out,
    /// Stays, then eases into the next over the last few photos.
    Block,
    /// Stays, then jumps.
    Hold,
    /// Goes on through both points without stopping, where the ways beside it do too.
    Through,
}

impl Ease {
    /// Progress from 0 to 1 for a share `x` of the way, for the gliding kinds.
    pub fn curve(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Ease::Linear => x,
            Ease::In => x * x * x,
            Ease::Out => 1.0 - (1.0 - x).powi(3),
            Ease::Hold | Ease::Block => 0.0,
            Ease::Smooth | Ease::Through => x * x * (3.0 - 2.0 * x),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SpeedTrack {
    pub enabled: bool,
    /// Constant blocks instead of a smooth curve.
    pub steps: bool,
    pub points: Vec<SpeedPoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub f: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub fov: f32,
    /// Playback speed while recording.
    pub rate: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Take {
    pub id: u32,
    pub name: String,
    pub enabled: bool,
    /// Width of the smoothing in samples. Takes are sampled 60 times a second.
    pub smoothing: f32,
    /// Use the recorded speed for this take. Off unless the user switches it on.
    #[serde(default)]
    pub use_speed: bool,
    /// The raw recording. Never changed after recording.
    pub samples: Arc<Vec<Sample>>,
    /// Changes made afterwards. The recording itself stays as it was.
    #[serde(default)]
    pub adjust: Adjust,
    /// How it joins the moves below it where they overlap.
    #[serde(default)]
    pub join: Join,
    /// How much of it counts when mixed or added, 0 to 1.
    #[serde(default = "full")]
    pub strength: f32,
    /// How it follows the aurora, for a move that was found that way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aurora: Option<Aurora>,
}

/// What a move that follows the aurora keeps in view, and how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Aurora {
    pub follow: Follow,
    /// How readily it goes over to another patch, 0 to 1.
    pub change: f32,
    /// From its left end, -1, to its right end, 1.
    pub along: f32,
    /// From its lower edge, -1, to its top, 1.
    pub height: f32,
    /// How slowly the camera goes along, 0 to 1.
    pub calm: f32,
    /// Photos it is ahead of the aurora. Below zero, behind.
    pub ahead: f32,
    /// Share of the picture below the horizon that stays, at least. At 0 it looks up as far as it likes.
    pub ground: f32,
    /// How faint the glow may be that still counts, as a share of the brightest.
    pub faint: f32,
    /// How far the zoom goes along with its size, 0 to 1.
    pub zoom: f32,
    /// Degrees the picture shows without that.
    pub fov: f32,
}
impl Default for Aurora {
    fn default() -> Self {
        Aurora { follow: Follow::All, change: 0.3, along: 0.0, height: 0.0, calm: 0.5, ahead: 0.0, ground: 0.15, faint: 0.5, zoom: 0.0, fov: 65.0 }
    }
}
impl Aurora {
    pub fn tidy(&mut self) {
        let fix = |v: &mut f32, lo: f32, hi: f32, d: f32| *v = if v.is_finite() { v.clamp(lo, hi) } else { d };
        fix(&mut self.change, 0.0, 1.0, 0.3);
        fix(&mut self.along, -1.0, 1.0, 0.0);
        fix(&mut self.height, -1.0, 1.0, 0.0);
        fix(&mut self.calm, 0.0, 1.0, 0.5);
        fix(&mut self.ahead, -500.0, 500.0, 0.0);
        fix(&mut self.ground, 0.0, 0.5, 0.15);
        fix(&mut self.faint, 0.05, 0.95, 0.5);
        fix(&mut self.zoom, 0.0, 1.0, 0.0);
        fix(&mut self.fov, 2.0, 170.0, 65.0);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Follow {
    /// The middle of all there is.
    #[default]
    All,
    /// The patch with the brightest spot.
    Bright,
    /// The largest patch.
    Large,
    /// The patch that changes most from photo to photo.
    Lively,
}

fn full() -> f32 {
    1.0
}

/// How a move joins the moves below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Join {
    /// Takes over, easing in and out at its ends.
    #[default]
    Replace,
    /// Lands part way between itself and what is below.
    Mix,
    /// Adds its turning, counted from where it starts, to what is below.
    Add,
}

/// Changes to a recorded move.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjust {
    /// Photos cut from the start and from the end.
    pub trim: [f32; 2],
    /// Photos later on the timeline.
    pub shift: f32,
    /// Degrees added.
    pub yaw: f32,
    pub pitch: f32,
    /// Doublings of zoom. Above 0 is closer.
    pub zoom: f32,
    /// How much of the movement is kept. 1 is all of it, 0 holds the average view.
    pub amount: f32,
}
impl Default for Adjust {
    fn default() -> Self {
        Adjust { trim: [0.0; 2], shift: 0.0, yaw: 0.0, pitch: 0.0, zoom: 0.0, amount: 1.0 }
    }
}

impl Take {
    /// Where the take sits on the timeline after trimming and moving, if anything is left.
    pub fn span(&self) -> Option<(f32, f32)> {
        let (a, b) = (self.samples.first()?.f + self.adjust.trim[0], self.samples.last()?.f - self.adjust.trim[1]);
        (b - a >= 1.0).then_some((a + self.adjust.shift, b + self.adjust.shift))
    }

    /// The recorded speed at a timeline position.
    pub fn rate_at(&self, f: f32) -> f32 {
        let s = &self.samples;
        let f = f - self.adjust.shift;
        let i = s.partition_point(|x| x.f <= f).clamp(1, s.len().max(2) - 1);
        s.get(i - 1).map_or(1.0, |a| a.rate)
    }

    /// The move as it plays, with all changes.
    pub fn path(&self) -> Vec<Sample> {
        let Some((a, b)) = self.span() else { return vec![] };
        let j = &self.adjust;
        let n = self.samples.len().max(1) as f32;
        let (my, mp) = (self.samples.iter().map(|s| s.yaw).sum::<f32>() / n, self.samples.iter().map(|s| s.pitch).sum::<f32>() / n);
        self.samples
            .iter()
            .map(|s| Sample { f: s.f + j.shift, ..*s })
            .filter(|s| s.f >= a - 1e-3 && s.f <= b + 1e-3)
            .map(|s| Sample {
                yaw: my + (s.yaw - my) * j.amount + j.yaw,
                pitch: crate::rot::tilt(mp + (s.pitch - mp) * j.amount + j.pitch),
                roll: s.roll * j.amount,
                fov: (s.fov * (-j.zoom).exp2()).clamp(2.0, 170.0),
                ..s
            })
            .collect()
    }
}

/// A correction on top of the takes, or the framing itself when there is no take.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub f: f32,
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub pitch: f32,
    #[serde(default)]
    pub roll: f32,
    /// Doublings of magnification.
    #[serde(default)]
    pub zoom: f32,
    /// Colour temperature shift, -1 cold to 1 warm.
    #[serde(default)]
    pub warmth: f32,
    /// Whole turns more on the way to the next keyframe, to the right when above 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turns: i32,
    /// How the camera gets to the next keyframe. Unset is a smooth curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Projection {
    #[default]
    Flat,
    Wide,
    Planet,
    Full,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub projection: Projection,
    /// Output width divided by height.
    pub aspect: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub fov: f32,
    /// Whole-video tilt, set by hand or by Level horizon.
    pub level_pitch: f32,
    pub level_roll: f32,
    /// For plain photos: how far down the picture the sky ends, 0 to 1.
    pub horizon: f32,
}
impl Default for View {
    fn default() -> Self {
        View { projection: Projection::Flat, aspect: 9.0 / 16.0, yaw: 0.0, pitch: 10.0, fov: 80.0, level_pitch: 0.0, level_roll: 0.0, horizon: 0.5 }
    }
}
impl View {
    /// What a new project shows.
    fn first(set: &SetInfo) -> View {
        match set.span() {
            rot::Span::Sphere => View::default(),
            // The whole photo, as it was taken.
            rot::Span::Window { x, y } => View { aspect: x / y, pitch: 0.0, fov: set.width_seen(), ..Default::default() },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Look {
    /// Stops.
    pub exposure: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub warmth: f32,
    pub tint: f32,
    pub shadows: f32,
    pub lut: Option<String>,
    pub lut_amount: f32,
}

/// Most photos in a star trail.
pub const MAX_TRAIL: u32 = 500;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    /// Photos in the star trail: how long a comet's tail is, or how many photos a growing
    /// trail builds over before it holds. 0 is off.
    pub star_trails: u32,
    /// Trails keep building from the start instead of fading behind each star.
    pub trail_growing: bool,
    /// Lights whose brightness (0 to 1) is in this range leave trails.
    pub trail_bright: [f32; 2],
    /// 1 lets anything bright trail; less only lets small points trail, not glows like an aurora.
    pub trail_size: f32,
    /// Trails only above the horizon.
    pub trail_sky: bool,
    /// How bright the trails are, 1 as they were photographed.
    pub trail_boost: f32,
    /// Photos over which the trails fade in at the start.
    pub trail_ease: u32,
    /// Neighbours averaged on each side. 0 is off.
    pub denoise: u32,
    /// Removes things that are only there briefly, below the horizon.
    pub remove_passing: bool,
    /// How many photos on each side are looked at: things that stay longer than about
    /// this are kept.
    pub passing_reach: u32,
    /// 0 removes only clear changes, 1 also faint ones.
    pub passing_sensitivity: f32,
    /// Degrees from straight down that are covered. 0 is off.
    pub patch_below: f32,
    /// What is hidden: a tripod is round, a car is long.
    pub mount: Mount,
    /// Length of a car compared to its width.
    pub mount_length: f32,
    /// Direction the car points, in degrees.
    pub mount_turn: f32,
    pub mount_fill: Fill,
    /// A PNG or JPEG laid flat over the mount when it is filled with a patch. Empty: colour only.
    pub mount_picture: String,
    /// Colour of the patch, 0 to 1 as shown.
    pub mount_colour: [f32; 3],
    /// A drawn outline of the mount: corners, each degrees round and degrees from straight
    /// down. With 3 or more it replaces the size, length, direction and shift.
    pub mount_outline: Vec<[f32; 2]>,
    /// How far the mount sits off straight down, forward and sideways, in degrees.
    pub mount_shift: [f32; 2],
    pub clock: bool,
    pub place: String,
    pub moon: bool,
    pub clock_at: Corner,
    /// 1 is the normal size.
    pub clock_size: f32,
    pub clock_date: bool,
    pub clock_12h: bool,
    /// Minutes added, for a camera clock in the wrong time zone, or years off after its battery ran out.
    pub clock_shift: i32,
    pub moon_at: Corner,
    pub moon_size: f32,
    /// Written format, lines split by a line break. Empty builds one from the choices above.
    pub clock_format: String,
    pub clock_detail: Detail,
    /// Runs the clock on between photos instead of jumping.
    pub clock_smooth: bool,
    /// Where it was dragged, as fractions of the picture. None sits at `clock_at`.
    pub clock_xy: Option<[f32; 2]>,
    pub moon_xy: Option<[f32; 2]>,
    /// A font file. Empty is the one built in.
    pub clock_font: String,
    /// Size of the lines below the time, compared with the time.
    pub date_size: f32,
    /// What else is written on the picture, in a block of its own.
    pub info: Vec<Info>,
    pub info_at: Corner,
    pub info_xy: Option<[f32; 2]>,
    pub info_size: f32,
    /// Latitude and longitude, for the sun and the moon.
    pub spot: Option<[f32; 2]>,
    /// Hours the camera's clock is ahead of UTC.
    pub spot_zone: f32,
}

/// Something the picture can say about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Info {
    /// Shutter, sensitivity and aperture of the photo.
    Camera,
    /// Which photo it is.
    Photo,
    /// Time since the first photo.
    Elapsed,
    /// How much faster than life it runs.
    Speed,
    /// A line that fills up over the video.
    Progress,
    /// A curve of how bright the sky is.
    Aurora,
    Sun,
    Moon,
}
impl Default for Effects {
    fn default() -> Self {
        Effects {
            star_trails: 0,
            trail_growing: false,
            trail_bright: [0.0, 1.0],
            trail_size: 1.0,
            trail_sky: true,
            trail_boost: 1.0,
            trail_ease: 0,
            denoise: 0,
            remove_passing: false,
            passing_reach: 3,
            passing_sensitivity: 0.5,
            patch_below: 0.0,
            mount: Mount::Tripod,
            mount_length: 2.2,
            mount_turn: 0.0,
            mount_fill: Fill::Ground,
            mount_picture: String::new(),
            mount_colour: [0.12, 0.12, 0.12],
            mount_outline: vec![],
            mount_shift: [0.0, 0.0],
            clock: false,
            place: String::new(),
            moon: false,
            clock_at: Corner::BottomLeft,
            clock_size: 1.0,
            clock_date: true,
            clock_12h: false,
            clock_shift: 0,
            moon_at: Corner::BottomLeft,
            moon_size: 1.0,
            clock_format: String::new(),
            clock_detail: Detail::Minutes,
            clock_smooth: true,
            clock_xy: None,
            moon_xy: None,
            clock_font: String::new(),
            date_size: 0.38,
            info: vec![],
            info_at: Corner::TopLeft,
            info_xy: None,
            info_size: 1.0,
            spot: None,
            spot_zone: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mount {
    Tripod,
    Car,
}

/// What goes where the mount was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// The ground around it, mirrored in near the edge and soft in the middle.
    Ground,
    /// Filled smoothly from the colours just around it (shown as Soft).
    Blur,
    /// A dark disc.
    Dark,
    /// Soft, then darkened towards the middle.
    BlurDark,
    /// Patches of the ground around it, scattered over the hole so no mirror shows.
    Smart,
    /// A picture of the user's, or a plain colour, laid flat under the camera.
    Patch,
}

/// Photos `from` to `to`, with `per` AI pictures made between each two of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Smooth {
    pub from: u32,
    pub to: u32,
    pub per: u32,
}

/// What happens in one gap left by photos left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapChoice {
    /// Fade from the photo before to the one after.
    Blend,
    /// Follow how things moved.
    Motion,
    /// Keep showing the photo before.
    Hold,
    /// Skip it, so time jumps.
    Close,
    /// Pictures made by AI from the photo before and after.
    Ai,
}

/// How exact the clock is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Detail {
    Minutes,
    Seconds,
    Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopMiddle,
    TopRight,
    BottomLeft,
    BottomMiddle,
    BottomRight,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Music {
    pub path: Option<String>,
    /// Seconds into the song where the video starts.
    pub offset: f32,
    pub beats: Vec<f32>,
    /// How loud the song is, 10 times a second, from 0 for its quiet parts to 1.
    pub loud: Vec<f32>,
    /// For drawing, 20 times a second: the shape of the sound, and how much is hit at each moment.
    pub wave: Vec<f32>,
    pub rise: Vec<f32>,
    pub mute: bool,
    /// How loud it is, from 0 to 1 for as loud as the song itself.
    pub volume: f32,
    /// How the beats are found.
    pub find: Find,
    /// The speed follows the song: the Timing lane is made again whenever something changes.
    pub follow: bool,
    pub beat: Beat,
}

impl Default for Music {
    fn default() -> Self {
        let none = Vec::new;
        Music { path: None, offset: 0.0, beats: none(), loud: none(), wave: none(), rise: none(), mute: false, volume: 1.0, find: Default::default(), follow: false, beat: Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Find {
    /// Every real hit counts. Otherwise an even beat is laid through them.
    pub hits: bool,
    /// Only what begins between these frequencies, in hertz.
    pub range: [f32; 2],
    /// How soft a hit may be, from 0 to 1.
    pub sense: f32,
    /// Seconds between two hits at least. Of those closer together the strongest stays.
    pub apart: f32,
    /// Between how many beats a minute an even beat is looked for.
    pub tempo: [f32; 2],
    /// A tempo of one's own in beats a minute, whatever the song does. 0 is none.
    pub own: f32,
}
impl Default for Find {
    fn default() -> Self {
        Find { hits: true, range: [30.0, 16_000.0], sense: 0.5, apart: 0.25, tempo: [60.0, 180.0], own: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BeatMode {
    /// Fast on the beat, calm in between.
    #[default]
    Rush,
    /// Fast and slow taking turns.
    Steps,
    /// Fast where the song is loud.
    Loud,
    /// Steady, with a kick on the beat.
    Pulse,
    /// Like `Rush`, as fast as the hit is strong.
    Strong,
    /// Nearly stands still on the beat, and rushes on.
    Stop,
    /// Faster and faster up to the beat, then back.
    Build,
    /// Glides up to each beat and down between them.
    Wave,
    /// A step faster on each of `count` beats, then from the start.
    Stairs,
    /// The closer the beats come, the faster.
    Tempo,
}

impl Music {
    /// Finds the beats again, the way it is set now.
    pub fn hear(&mut self, r: &crate::audio::Rises) {
        (self.beats, self.rise) = crate::audio::beats(r, &self.find);
        if self.wave != r.wave {
            (self.loud, self.wave) = (r.loud.clone(), r.wave.clone());
        }
    }
}

/// How the song becomes speed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Beat {
    pub mode: BeatMode,
    /// Only every so many beats count, from the `first` on.
    pub every: u32,
    pub first: u32,
    /// The speed away from the beats and the one on them. Stop has them the other way round. Either
    /// may be the faster one.
    pub slow: f32,
    pub fast: f32,
    /// Seconds from slow to fast, up to the beat.
    pub rise: f32,
    /// Seconds it stays fast.
    pub hold: f32,
    /// How much of the way to the next beat it takes to calm down. Over 1, the next one comes before that.
    pub burst: f32,
    /// How it calms down: above 0 most of it at first, below 0 most of it at the end.
    pub bend: f32,
    /// How much a soft hit falls short of a strong one.
    pub strength: f32,
    /// How far the calm between the beats goes along with how loud the song is.
    pub lift: f32,
    /// How many steps the stairs have, and whether they go down again the same way.
    pub count: u32,
    pub back: bool,
    /// Seconds the speed comes before the beat. Below zero, after it.
    pub early: f32,
}
impl Default for Beat {
    fn default() -> Self {
        Beat { mode: BeatMode::Rush, every: 1, first: 0, slow: 0.5, fast: 5.0, rise: 0.08, hold: 0.1, burst: 0.7, bend: 0.0, strength: 0.0, lift: 0.0, count: 4, back: false, early: 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub set: Arc<SetInfo>,
    /// The user's answer for single photos: true keeps, false excludes.
    #[serde(default)]
    pub decisions: BTreeMap<u32, bool>,
    /// Brightness jump that sends a photo to review.
    pub threshold: f32,
    #[serde(default)]
    pub align: AlignEdit,
    #[serde(default)]
    pub light: LightEdit,
    /// None lets the app choose per set.
    #[serde(default)]
    pub gap: Option<GapMethod>,
    /// Gaps handled their own way, by their first missing photo.
    #[serde(default)]
    pub gaps: BTreeMap<u32, GapChoice>,
    /// Ranges of photos smoothed by AI pictures between them.
    #[serde(default)]
    pub smooth: Vec<Smooth>,
    #[serde(default)]
    pub blend: Blend,
    /// First photo and one past the last.
    pub section: [u32; 2],
    pub pace: Pace,
    #[serde(default)]
    pub speed: SpeedTrack,
    #[serde(default)]
    pub takes: Vec<Take>,
    /// Photos over which one take eases into the next.
    pub ease: f32,
    #[serde(default)]
    pub keys: Vec<Key>,
    #[serde(default)]
    pub view: View,
    #[serde(default)]
    pub look: Look,
    #[serde(default)]
    pub fx: Effects,
    #[serde(default)]
    pub music: Music,
    /// Where the photos are being copied to, until all of them are there. A project opened again
    /// before that goes on copying.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copying_to: Option<PathBuf>,
    /// All photos were read once, so directions count from the middle of their turns, and not from the first one.
    #[serde(default = "yes")]
    pub read: bool,
}

/// Edits from before did not say it.
fn yes() -> bool {
    true
}

impl Project {
    pub fn new(set: SetInfo) -> Self {
        let n = set.files.len() as u32;
        Project {
            version: VERSION,
            name: set.files.first().map_or_else(|| set.stamp.clone(), |f| crate::overlay::title(f.time_ms)),
            view: View::first(&set),
            set: Arc::new(set),
            decisions: BTreeMap::new(),
            threshold: 0.15,
            align: Default::default(),
            light: Default::default(),
            gap: None,
            gaps: BTreeMap::new(),
            smooth: vec![],
            blend: Default::default(),
            section: [0, n],
            pace: Pace::Rate(30.0),
            speed: Default::default(),
            takes: vec![],
            ease: 12.0,
            keys: vec![],
            look: Default::default(),
            fx: Default::default(),
            music: Default::default(),
            copying_to: None,
            read: false,
        }
    }

    /// The same edit, with its photos where they were found now. All else that was known of them is what the edit
    /// was made with, and stays.
    pub fn found_at(mut self, places: Vec<PathBuf>) -> Self {
        let mut set = (*self.set).clone();
        set.files.iter_mut().zip(places).for_each(|(f, p)| f.path = p);
        (self.set, self.copying_to) = (Arc::new(set), None);
        self
    }

    /// The photos turned out to be `fov` degrees wide. The view, moves and keyframes keep showing the same part.
    pub fn set_width(&mut self, set: &Arc<SetInfo>, fov: f32) {
        let k = (fov.to_radians() * 0.5).tan() / (self.set.width_seen().to_radians() * 0.5).tan();
        let scaled = |deg: f32| (deg.to_radians().tan() * k).atan().to_degrees();
        let wide = |fov: f32| scaled(fov.min(170.0) * 0.5) * 2.0;
        let old = self.view.clone();
        let v = &mut self.view;
        (v.yaw, v.pitch, v.fov) = (scaled(v.yaw), scaled(v.pitch), wide(v.fov));
        for t in &mut self.takes {
            let s = |s: &Sample| Sample { yaw: scaled(s.yaw), pitch: scaled(s.pitch), fov: wide(s.fov), ..*s };
            t.samples = Arc::new(t.samples.iter().map(s).collect());
            (t.adjust.yaw, t.adjust.pitch) = (scaled(t.adjust.yaw), scaled(t.adjust.pitch));
        }
        // They count from the view.
        for q in &mut self.keys {
            (q.yaw, q.pitch) = (scaled(old.yaw + q.yaw) - v.yaw, scaled(old.pitch + q.pitch) - v.pitch);
            q.zoom = (v.fov / wide(old.fov * (-q.zoom).exp2())).log2();
        }
        self.set = set.clone();
    }

    /// The turns of the photos are counted from somewhere else now: one that was turned by `was` is turned by `is`.
    /// What was framed goes along, so it shows the same.
    fn recount(&mut self, was: Pose, is: Pose) {
        let (v, first) = (&self.view, View::first(&self.set));
        let near = [v.yaw - first.yaw, v.pitch - first.pitch, v.fov - first.fov].iter().all(|d| d.abs() < 0.01);
        let untouched = near && self.takes.is_empty() && self.keys.is_empty();
        // Only photos that are locked in place are turned by all of it.
        if untouched || !self.align.on || self.align.mode != AlignMode::Lock {
            return;
        }
        let k = self.align.axes.map(|a| a * self.align.strength);
        let seen = |p: Pose| Pose::new(p.x * k[0], p.y * k[1], p.z * k[2]).mat();
        let m = rot::mul(&rot::transpose(&seen(is)), &seen(was));
        let moved = |yaw: f32, pitch: f32| {
            let d = rot::apply(&rot::view(yaw, pitch, 0.0), [0.0, 0.0, 1.0]);
            let e = rot::apply(&m, d);
            let (dy, dp) = (e[0].atan2(e[2]) - d[0].atan2(d[2]), e[1].clamp(-1.0, 1.0).asin() - d[1].clamp(-1.0, 1.0).asin());
            // Past straight up the view comes down upside down.
            ((dy.to_degrees() + 540.0).rem_euclid(360.0) - 180.0, dp.to_degrees() * pitch.to_radians().cos().signum())
        };
        let (y, p) = moved(self.view.yaw, self.view.pitch);
        (self.view.yaw, self.view.pitch) = (self.view.yaw + y, rot::tilt(self.view.pitch + p));
        for t in &mut self.takes {
            let n = t.samples.len().max(1) as f32;
            let mid = |f: fn(&Sample) -> f32| t.samples.iter().map(f).sum::<f32>() / n;
            let (y, p) = moved(mid(|s| s.yaw) + t.adjust.yaw, mid(|s| s.pitch) + t.adjust.pitch);
            (t.adjust.yaw, t.adjust.pitch) = (t.adjust.yaw + y, t.adjust.pitch + p);
        }
    }

    /// Writes the edit to `path`. The one saved before stays beside it, as `.bak`.
    pub fn save(&self, path: &Path) -> Result<()> {
        fs::create_dir_all(path.parent().context("no folder")?)?;
        let part = path.with_extension("part");
        let mut f = fs::File::create(&part)?;
        f.write_all(&serde_json::to_vec_pretty(self)?)?;
        // On the disk before it gets its name, or a power cut could leave an empty file.
        f.sync_all()?;
        drop(f);
        if path.exists() {
            fs::rename(path, path.with_extension("bak"))?;
        }
        fs::rename(part, path)?;
        Ok(())
    }

    /// Whether an edit was saved there, readable or not.
    pub fn saved(path: &Path) -> bool {
        path.exists() || path.with_extension("bak").exists()
    }

    /// Reads the edit saved at `path`, or the one before it when that file is damaged or gone.
    pub fn load(path: &Path) -> Result<Self> {
        let read = |at: &Path| -> Result<Project> { serde_json::from_slice(&fs::read(at)?).context(DAMAGED) };
        let mut p = read(path).or_else(|e| read(&path.with_extension("bak")).map_err(|b| if path.exists() { e } else { b }))?;
        if p.version > VERSION {
            bail!("this project was made with a newer version of Open Timelapser");
        }
        for t in &mut p.takes {
            // Moves from before their settings were kept: one sample on each photo, which a recording never has.
            let found = t.aurora.is_none() && t.name == "Aurora" && t.samples.len() > 2 && t.samples.iter().all(|s| s.f.fract() == 0.0 && s.rate == 1.0);
            if found {
                t.aurora = Some(Aurora { fov: t.samples[0].fov, ..Default::default() });
            }
        }
        Ok(p)
    }

    /// Puts a recorded move on top of the others.
    pub fn add_take(&mut self, samples: Vec<Sample>, name: Option<String>) {
        let id = self.takes.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let name = name.unwrap_or_else(|| format!("Move {id}"));
        self.takes.push(Take { id, name, enabled: true, smoothing: 12.0, use_speed: false, samples: Arc::new(samples), adjust: Default::default(), join: Default::default(), strength: 1.0, aurora: None });
    }

    /// The light recipe as it counts for these photos. Where the sky of plain photos ends further
    /// down than in the middle, what measures the ground measures from there to their lower side.
    pub fn light_recipe(&self) -> crate::analyze::LightRecipe {
        let mut r = self.light.recipe();
        let ends = (0.5 - self.view.horizon) * 180.0;
        if !self.set.is_360 && self.light.preset != LightPreset::Custom && r.to <= 0.0 && ends < r.to {
            (r.from, r.to) = (-90.0, ends);
        }
        r
    }

    /// Whether nothing at all differs. Steps of one edit share photos and recordings, so of those
    /// it is enough to see that they are the very same.
    pub fn same(&self, o: &Project) -> bool {
        let shared = Arc::ptr_eq(&self.set, &o.set) && self.takes.len() == o.takes.len() && self.takes.iter().zip(&o.takes).all(|(a, b)| Arc::ptr_eq(&a.samples, &b.samples));
        let none = Arc::new(SetInfo { id: String::new(), camera: String::new(), stamp: String::new(), files: vec![], ..*self.set });
        let rest = |p: &Project| {
            let mut p = Project { set: none.clone(), ..p.clone() };
            p.takes.iter_mut().for_each(|t| t.samples = Default::default());
            p
        };
        shared && rest(self) == rest(o)
    }

    /// Takes out what is long and not changed by the screens: photos, recordings and, if asked
    /// to, what was heard in the song. [`Project::restore`] puts it back.
    pub fn lighten(&mut self, song: bool) -> Project {
        let whole = self.clone();
        self.set = Arc::new(SetInfo { id: String::new(), camera: String::new(), stamp: String::new(), files: vec![], ..*self.set });
        (self.takes, self.copying_to) = (vec![], None);
        if song {
            let m = &mut self.music;
            (m.beats, m.loud, m.wave, m.rise) = Default::default();
        }
        whole
    }

    /// Puts back what [`Project::lighten`] took out.
    pub fn restore(&mut self, whole: Project) {
        (self.set, self.takes, self.copying_to) = (whole.set, whole.takes, whole.copying_to);
        if self.music.wave.is_empty() && self.music.path == whole.music.path {
            let m = whole.music;
            (self.music.beats, self.music.loud, self.music.wave, self.music.rise) = (m.beats, m.loud, m.wave, m.rise);
        }
    }

    /// Keeps values that come from outside within sane limits.
    pub fn tidy(&mut self) {
        let n = self.set.files.len() as u32;
        self.section[0] = self.section[0].min(n.saturating_sub(1));
        self.section[1] = self.section[1].clamp(self.section[0] + 1, n.max(self.section[0] + 1));
        let fix = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.threshold = fix(self.threshold, 0.02, 2.0, 0.15);
        for r in &mut self.smooth {
            (r.from, r.to) = (r.from.min(r.to), r.from.max(r.to));
            r.per = match r.per {
                0..=1 => 1,
                2..=4 => 3,
                _ => 7,
            };
        }
        self.smooth.retain(|r| r.to > r.from);
        self.pace = match self.pace {
            // Fast enough for any night in a few seconds.
            Pace::Rate(v) => Pace::Rate(fix(v, 0.5, (n as f32 / 5.0).max(240.0), 30.0)),
            Pace::Length(v) => Pace::Length(fix(v, 0.2, 3600.0, 15.0)),
        };
        for t in &mut self.takes {
            if let Some(a) = &mut t.aurora {
                a.tidy();
            }
        }
        let u = &mut self.music;
        u.offset = fix(u.offset, 0.0, 36_000.0, 0.0);
        u.volume = fix(u.volume, 0.0, 1.0, 1.0);
        u.find.tempo[0] = fix(u.find.tempo[0], 40.0, 235.0, 60.0);
        u.find.tempo[1] = fix(u.find.tempo[1], u.find.tempo[0] + 5.0, 240.0, 180.0);
        u.find.sense = fix(u.find.sense, 0.0, 1.0, 0.5);
        u.find.own = if u.find.own > 0.0 { fix(u.find.own, 6.0, 600.0, 120.0) } else { 0.0 };
        u.find.apart = fix(u.find.apart, 0.05, 10.0, 0.25);
        u.find.range[0] = fix(u.find.range[0], 30.0, 12_000.0, 30.0);
        u.find.range[1] = fix(u.find.range[1], u.find.range[0] * 1.2, 16_000.0, 16_000.0);
        let b = &mut u.beat;
        // Once a kind of its own.
        if b.mode == BeatMode::Strong {
            (b.mode, b.strength) = (BeatMode::Rush, 1.0);
        }
        b.every = b.every.clamp(1, 64);
        b.first = b.first.min(b.every - 1);
        b.slow = fix(b.slow, 0.02, 50.0, 0.5);
        b.fast = fix(b.fast, 0.02, 50.0, 5.0);
        b.rise = fix(b.rise, 0.0, 5.0, 0.08);
        b.hold = fix(b.hold, 0.0, 5.0, 0.1);
        b.burst = fix(b.burst, 0.0, 4.0, 0.7);
        b.bend = fix(b.bend, -1.0, 1.0, 0.0);
        b.strength = fix(b.strength, 0.0, 1.0, 0.0);
        b.lift = fix(b.lift, 0.0, 1.0, 0.0);
        b.count = b.count.clamp(2, 32);
        b.early = fix(b.early, -2.0, 2.0, 0.0);
        let soft = |v: &mut f32, lo: f32, hi: f32| *v = fix(*v, lo, hi, 0.0);
        let l = &mut self.look;
        soft(&mut l.exposure, -4.0, 4.0);
        [&mut l.contrast, &mut l.saturation, &mut l.warmth, &mut l.tint, &mut l.shadows].into_iter().for_each(|v| soft(v, -1.0, 1.0));
        soft(&mut l.lut_amount, 0.0, 1.0);
        soft(&mut self.fx.patch_below, 0.0, 80.0);
        self.fx.mount_length = fix(self.fx.mount_length, 1.0, 5.0, 2.2);
        soft(&mut self.fx.mount_turn, -180.0, 180.0);
        self.fx.clock_size = fix(self.fx.clock_size, 0.2, 6.0, 1.0);
        self.fx.moon_size = fix(self.fx.moon_size, 0.2, 6.0, 1.0);
        self.fx.date_size = fix(self.fx.date_size, 0.15, 1.0, 0.38);
        self.fx.mount_shift = self.fx.mount_shift.map(|v| fix(v, -40.0, 40.0, 0.0));
        for xy in [&mut self.fx.clock_xy, &mut self.fx.moon_xy].into_iter().flatten() {
            *xy = [fix(xy[0], 0.0, 1.0, 0.5), fix(xy[1], 0.0, 1.0, 0.5)];
        }
        // Some forty years: a clock may have started anew.
        self.fx.clock_shift = self.fx.clock_shift.clamp(-21_000_000, 21_000_000);
        for t in &mut self.takes {
            let j = &mut t.adjust;
            j.trim.iter_mut().for_each(|v| soft(v, 0.0, 1e6));
            soft(&mut j.shift, -1e6, 1e6);
            soft(&mut j.yaw, -360.0, 360.0);
            soft(&mut j.pitch, -90.0, 90.0);
            soft(&mut j.zoom, -3.0, 6.0);
            j.amount = fix(j.amount, 0.0, 2.0, 1.0);
            t.strength = fix(t.strength, 0.0, 1.0, 1.0);
        }
        self.fx.star_trails = self.fx.star_trails.min(MAX_TRAIL);
        let [lo, hi] = self.fx.trail_bright;
        let (lo, hi) = (fix(lo, 0.0, 1.0, 0.0), fix(hi, 0.0, 1.0, 1.0));
        self.fx.trail_bright = [lo.min(hi), lo.max(hi)];
        self.fx.trail_size = fix(self.fx.trail_size, 0.0, 1.0, 1.0);
        self.fx.trail_boost = fix(self.fx.trail_boost, 0.5, 3.0, 1.0);
        self.fx.trail_ease = self.fx.trail_ease.min(MAX_TRAIL);
        self.fx.passing_reach = self.fx.passing_reach.clamp(2, 7);
        self.fx.passing_sensitivity = fix(self.fx.passing_sensitivity, 0.0, 1.0, 0.5);
        self.fx.denoise = self.fx.denoise.min(6);
        self.fx.mount_colour = self.fx.mount_colour.map(|c| fix(c, 0.0, 1.0, 0.12));
        self.fx.mount_outline.truncate(64);
        for p in &mut self.fx.mount_outline {
            *p = [fix(p[0], -360.0, 360.0, 0.0), fix(p[1], 0.0, 170.0, 20.0)];
        }
        soft(&mut self.view.level_pitch, -45.0, 45.0);
        soft(&mut self.view.level_roll, -45.0, 45.0);
        self.view.horizon = fix(self.view.horizon, 0.0, 1.0, 0.5);
        self.ease = fix(self.ease, 0.0, 500.0, 12.0);
        self.align.strength = fix(self.align.strength, 0.0, 1.0, 1.0);
        self.light.strength = fix(self.light.strength, 0.0, 1.0, 1.0);
        self.view.aspect = fix(self.view.aspect, 0.2, 5.0, 1.0);
        self.view.fov = fix(self.view.fov, 2.0, 170.0, 80.0);
        self.speed.points.retain(|p| p.f.is_finite() && p.speed.is_finite());
        self.speed.points.iter_mut().for_each(|p| p.speed = p.speed.clamp(0.02, 50.0));
        self.speed.points.sort_by(|a, b| a.f.total_cmp(&b.f));
        self.keys.retain(|k| k.f.is_finite());
        self.keys.iter_mut().for_each(|k| k.turns = k.turns.clamp(-100, 100));
        self.keys.sort_by(|a, b| a.f.total_cmp(&b.f));
    }
}

/// Undo and redo. Cheap, because photos and recordings are shared, not copied.
pub struct History {
    past: Vec<Project>,
    future: Vec<Project>,
    pub now: Project,
    /// Edits with the same label in a row (dragging a slider) count as one step.
    label: String,
}

impl History {
    pub fn new(p: Project) -> Self {
        History { past: vec![], future: vec![], now: p, label: String::new() }
    }
    pub fn edit(&mut self, label: &str, mut p: Project) {
        p.tidy();
        // Choosing what is chosen already is no step, and what was undone can still be done again.
        if p.same(&self.now) {
            return;
        }
        if label.is_empty() || label != self.label {
            self.past.push(std::mem::replace(&mut self.now, p));
            if self.past.len() > 200 {
                self.past.remove(0);
            }
        } else {
            self.now = p;
        }
        self.label = label.to_string();
        self.future.clear();
    }
    /// Ends a run of same-label edits. One that ends where it began leaves no step.
    pub fn settle(&mut self) {
        if !self.label.is_empty() && self.past.last().is_some_and(|p| p.same(&self.now)) {
            self.past.pop();
        }
        self.label.clear();
    }
    pub fn undo(&mut self) -> bool {
        self.settle();
        let Some(p) = self.past.pop() else { return false };
        self.future.push(std::mem::replace(&mut self.now, p));
        true
    }
    pub fn redo(&mut self) -> bool {
        self.settle();
        let Some(p) = self.future.pop() else { return false };
        self.past.push(std::mem::replace(&mut self.now, p));
        true
    }
    /// The version one undo step back.
    pub fn before(&self) -> Option<&Project> {
        self.past.last()
    }
    fn steps(&mut self) -> impl Iterator<Item = &mut Project> {
        self.past.iter_mut().chain(&mut self.future).chain([&mut self.now])
    }
    /// The photos were copied, and are used from there. Applies to every step.
    pub fn relink(&mut self, set: &Arc<SetInfo>) {
        self.steps().for_each(|p| (p.set, p.copying_to) = (set.clone(), None));
    }
    /// See [`Project::set_width`]. Applies to every step.
    pub fn set_width(&mut self, fov: f32) {
        let set = Arc::new(SetInfo { fov, ..(*self.now.set).clone() });
        self.steps().for_each(|p| p.set_width(&set, fov));
    }
    /// See [`Project::recount`]. Applies to every step made while the photos were read for the first time.
    pub fn recount(&mut self, was: Pose, is: Pose) {
        self.steps().filter(|p| !p.read).for_each(|p| p.recount(was, is));
    }
    /// All photos are there.
    pub fn read(&mut self) {
        self.steps().for_each(|p| p.read = true);
    }
    pub fn can(&self) -> (bool, bool) {
        (!self.past.is_empty(), !self.future.is_empty())
    }
    /// A song was listened to. Every step that has it gets what was heard, as its own settings find it.
    pub fn heard(&mut self, path: &str, r: &crate::audio::Rises) {
        let mut known: Vec<Music> = vec![];
        for m in self.steps().map(|p| &mut p.music).filter(|m| m.path.as_deref() == Some(path)) {
            if let Some(k) = known.iter().find(|k| k.find == m.find) {
                (m.beats, m.loud, m.wave, m.rise) = (k.beats.clone(), k.loud.clone(), k.wave.clone(), k.rise.clone());
                continue;
            }
            m.hear(r);
            known.push(m.clone());
        }
    }
}
