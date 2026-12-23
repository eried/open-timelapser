//! Reads songs, for the sound track and for finding beats.

use crate::project::Find;
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use symphonia::core::codecs::audio::{well_known::CODEC_ID_OPUS, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::{probe::Hint, TrackType};
use symphonia::core::io::MediaSourceStream;

pub const RATE: u32 = 48_000;

/// Stereo at 48 kHz, left and right taking turns.
pub struct Sound {
    pub pcm: Vec<f32>,
}

impl Sound {
    pub fn seconds(&self) -> f32 {
        self.pcm.len() as f32 / 2.0 / RATE as f32
    }
}

/// The whole song at once, for the sound track.
pub fn load(path: &Path) -> Result<Sound> {
    let mut pcm = vec![];
    stream(path, &mut |b| pcm.extend_from_slice(b))?;
    Ok(Sound { pcm })
}

/// A song as it is being read: whoever plays it can begin long before the end is there.
#[derive(Default)]
pub struct Song {
    /// A second each.
    blocks: RwLock<Vec<Arc<Vec<i16>>>>,
    done: AtomicBool,
}

const BLOCK: usize = RATE as usize * 2;

impl Song {
    /// Reads the file. `begun` is called once, when the first second is there.
    pub fn read(&self, path: &Path, begun: &mut dyn FnMut()) -> Result<()> {
        let mut part: Vec<i16> = Vec::with_capacity(BLOCK);
        let mut first = true;
        let r = stream(path, &mut |b| {
            for v in b {
                part.push((v.clamp(-1.0, 1.0) * 32767.0) as i16);
                if part.len() == BLOCK {
                    self.blocks.write().unwrap().push(Arc::new(std::mem::replace(&mut part, Vec::with_capacity(BLOCK))));
                    if std::mem::take(&mut first) {
                        begun();
                    }
                }
            }
        });
        if !part.is_empty() {
            self.blocks.write().unwrap().push(Arc::new(part));
        }
        self.done.store(true, Ordering::Release);
        if first && r.is_ok() {
            begun();
        }
        r
    }

    /// Whether it can be played from here for a while.
    pub fn reaches(&self, seconds: f64) -> bool {
        self.done.load(Ordering::Acquire) || self.blocks.read().unwrap().len() as f64 > seconds + 2.0
    }

    /// What is there now.
    pub fn heard(&self) -> Heard {
        Heard { blocks: self.blocks.read().unwrap().clone() }
    }
}

/// The part of a song that was read: stereo at 48 kHz, in whole numbers.
#[derive(Clone, Default)]
pub struct Heard {
    blocks: Vec<Arc<Vec<i16>>>,
}

impl Heard {
    #[cfg(test)]
    pub fn of(s: &Sound) -> Heard {
        Heard::from(s.pcm.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16).collect::<Vec<_>>())
    }
    #[cfg(test)]
    pub fn from(v: Vec<i16>) -> Heard {
        Heard { blocks: v.chunks(BLOCK).map(|c| Arc::new(c.to_vec())).collect() }
    }

    /// How many pairs there are.
    pub fn len(&self) -> usize {
        self.blocks.last().map_or(0, |l| ((self.blocks.len() - 1) * BLOCK + l.len()) / 2)
    }

    /// Left and right at a moment, silence outside the song.
    #[inline]
    pub fn pair(&self, i: usize) -> [f32; 2] {
        let k = i * 2;
        match self.blocks.get(k / BLOCK) {
            Some(b) if k % BLOCK + 1 < b.len() => [b[k % BLOCK] as f32, b[k % BLOCK + 1] as f32],
            _ => [0.0; 2],
        }
    }

    /// Both together, from -1 to 1.
    #[inline]
    fn mono(&self, i: usize) -> f32 {
        let [a, b] = self.pair(i);
        (a + b) / 65536.0
    }
}

/// Hands on the song piece by piece, as stereo at 48 kHz.
fn stream(path: &Path, out: &mut dyn FnMut(&[f32])) -> Result<()> {
    let f = std::fs::File::open(path).with_context(|| format!("The song {} could not be opened.", path.display()))?;
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, MediaSourceStream::new(Box::new(f), Default::default()), Default::default(), Default::default())
        .map_err(|_| anyhow::anyhow!("This sound file type is not supported. MP3, M4A, FLAC, OGG, Opus and WAV work."))?;
    let track = format.default_track(TrackType::Audio).context("This file has no sound.")?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).context("This file has no sound.")?;
    let mut even = Even::default();
    let mut raw = vec![];
    if params.codec == CODEC_ID_OPUS {
        let mut dec = crate::opus::Decoder::new(params.extra_data.as_deref().unwrap_or(&[]))?;
        while let Ok(Some(p)) = format.next_packet() {
            if p.track_id == id {
                dec.feed(&p.data, &mut raw)?;
                even.push(&raw, dec.channels, RATE, out);
                raw.clear();
            }
        }
        dec.finish(&mut raw)?;
        even.push(&raw, dec.channels, RATE, out);
        return even.finish(out);
    }
    let mut dec = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|_| anyhow::anyhow!("This kind of sound is not supported. MP3, M4A, FLAC, OGG, Opus and WAV work."))?;
    loop {
        let p = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(Error::ResetRequired) => break,
            Err(Error::IoError(_)) => break,
            Err(e) => bail!("The song could not be read: {e}"),
        };
        if p.track_id != id {
            continue;
        }
        match dec.decode(&p) {
            Ok(b) => {
                b.copy_to_vec_interleaved(&mut raw);
                even.push(&raw, b.spec().channels().count(), b.spec().rate(), out);
            }
            Err(Error::IoError(_) | Error::DecodeError(_)) => {}
            Err(e) => bail!("The song could not be read: {e}"),
        }
    }
    even.finish(out)
}

/// Brings any sound to stereo at 48 kHz, piece by piece.
#[derive(Default)]
struct Even {
    /// Pairs not used up yet.
    held: Vec<[f32; 2]>,
    /// Where between them the next one is taken.
    at: f64,
    any: bool,
    made: Vec<f32>,
}

impl Even {
    fn push(&mut self, raw: &[f32], ch: usize, rate: u32, out: &mut dyn FnMut(&[f32])) {
        if ch == 0 || rate == 0 || raw.len() < ch {
            return;
        }
        self.any = true;
        self.held.extend(raw.chunks_exact(ch).map(|c| [c[0], c[1.min(ch - 1)]]));
        self.made.clear();
        while self.at + 1.0 < self.held.len() as f64 {
            let (k, t) = (self.at as usize, self.at.fract() as f32);
            let (a, b) = (self.held[k], self.held[k + 1]);
            self.made.extend([a[0] * (1.0 - t) + b[0] * t, a[1] * (1.0 - t) + b[1] * t]);
            self.at += rate as f64 / RATE as f64;
        }
        let used = (self.at as usize).min(self.held.len() - 1);
        self.held.drain(..used);
        self.at -= used as f64;
        out(&self.made);
    }

    fn finish(self, out: &mut dyn FnMut(&[f32])) -> Result<()> {
        if !self.any {
            bail!("This file has no sound.");
        }
        out(self.held.last().unwrap());
        Ok(())
    }
}

/// How loud the song is 10 times a second, from 0 for its quiet parts to 1 for its loud ones.
fn loudness(s: &Heard) -> Vec<f32> {
    let (step, n) = ((RATE / 10) as usize, s.len());
    let db: Vec<f32> = (0..n.div_ceil(step))
        .map(|k| {
            let c = k * step..((k + 1) * step).min(n);
            let len = c.len() as f32;
            10.0 * (1e-9 + c.map(|i| s.pair(i).iter().map(|v| (v / 32768.0).powi(2)).sum::<f32>() / 2.0).sum::<f32>() / len).log10()
        })
        .collect();
    if db.is_empty() {
        return vec![];
    }
    // Half a second either way, so single drum hits do not count.
    let r = 5isize;
    let n = db.len() as isize;
    let soft: Vec<f32> = (0..n).map(|i| (i - r..=i + r).map(|j| db[j.clamp(0, n - 1) as usize]).sum::<f32>() / (2 * r + 1) as f32).collect();
    let mut sorted = soft.clone();
    sorted.sort_by(f32::total_cmp);
    let (lo, hi) = (sorted[sorted.len() / 10], sorted[sorted.len() * 95 / 100]);
    soft.iter().map(|v| ((v - lo) / (hi - lo).max(1.0)).clamp(0.0, 1.0)).collect()
}

/// Between two looks at the song: 11 ms.
const HOP: usize = 512;
const WINDOW: usize = 2048;
/// Frequencies are heard in this many steps, evenly spaced to the ear.
const BANDS: usize = 40;
pub const LOWEST: f32 = 30.0;
pub const HIGHEST: f32 = 16_000.0;
const PER: f32 = RATE as f32 / HOP as f32;
/// Values a second kept for drawing the song.
pub const DRAWN: usize = 20;

/// What was heard in a song, small enough to keep: where sound begins, by frequency.
pub struct Rises {
    /// For each moment, how much each band rises above what was there just before.
    rise: Vec<[f32; BANDS]>,
    /// How loud it is, 10 times a second.
    pub loud: Vec<f32>,
    /// The shape of the sound itself, for drawing.
    pub wave: Vec<f32>,
}

/// The strength of each frequency of a piece of sound. A plain fast Fourier transform.
struct Spectrum {
    turn: Vec<[f32; 2]>,
    shape: Vec<f32>,
    /// Which results belong to each band.
    bands: [(usize, usize); BANDS],
}

fn band_at(hz: f32) -> f32 {
    (hz / LOWEST).ln() / (HIGHEST / LOWEST).ln() * BANDS as f32
}

impl Spectrum {
    fn new() -> Spectrum {
        let tau = std::f32::consts::TAU;
        let edge = |b: usize| LOWEST * (HIGHEST / LOWEST).powf(b as f32 / BANDS as f32) * WINDOW as f32 / RATE as f32;
        Spectrum {
            turn: (0..WINDOW / 2).map(|i| { let (s, c) = (-tau * i as f32 / WINDOW as f32).sin_cos(); [c, s] }).collect(),
            shape: (0..WINDOW).map(|i| 0.5 - 0.5 * (tau * i as f32 / WINDOW as f32).cos()).collect(),
            // The lowest bands are narrower than what can be told apart, so each has at least one.
            bands: std::array::from_fn(|b| { let a = edge(b).round() as usize; (a, (edge(b + 1).round() as usize).max(a + 1)) }),
        }
    }

    fn of(&self, piece: impl Fn(usize) -> f32) -> [f32; BANDS] {
        let bits = WINDOW.trailing_zeros();
        let mut v = [[0.0f32; 2]; WINDOW];
        for i in 0..WINDOW {
            v[i.reverse_bits() >> (usize::BITS - bits)][0] = piece(i) * self.shape[i];
        }
        let mut half = 1;
        while half < WINDOW {
            let step = WINDOW / 2 / half;
            for block in v.chunks_exact_mut(half * 2) {
                let (a, b) = block.split_at_mut(half);
                for k in 0..half {
                    let [c, s] = self.turn[k * step];
                    let t = [b[k][0] * c - b[k][1] * s, b[k][0] * s + b[k][1] * c];
                    b[k] = [a[k][0] - t[0], a[k][1] - t[1]];
                    a[k] = [a[k][0] + t[0], a[k][1] + t[1]];
                }
            }
            half *= 2;
        }
        self.bands.map(|(a, b)| v[a..b].iter().map(|x| x[0] * x[0] + x[1] * x[1]).sum::<f32>().sqrt())
    }
}

impl Rises {
    pub fn of(s: &Heard) -> Rises {
        use rayon::prelude::*;
        let n = s.len();
        let look = Spectrum::new();
        let mut heard: Vec<[f32; BANDS]> = (0..n / HOP + 1)
            .into_par_iter()
            .map(|f| {
                let from = (f * HOP) as isize - WINDOW as isize / 2;
                look.of(|i| {
                    let k = from + i as isize;
                    if k < 0 { 0.0 } else { s.mono(k as usize) }
                })
            })
            .collect();
        // Measured against the loudest parts of this song, and on a scale more like the ear's:
        // what is nearly silent there stays nearly nothing.
        let mut tops: Vec<f32> = heard.par_iter().map(|b| b.iter().fold(0.0, |a: f32, v| a.max(*v))).collect();
        tops.sort_by(f32::total_cmp);
        let top = tops[(tops.len() - 1) * 98 / 100].max(1.0);
        heard.par_iter_mut().for_each(|b| b.iter_mut().for_each(|v| *v = (1.0 + 100.0 * *v / top).ln()));
        let rise = (0..heard.len())
            .into_par_iter()
            .map(|f| {
                // The file being cut off at its end is no hit.
                let Some(old) = f.checked_sub(2).filter(|_| f * HOP + WINDOW / 2 < n) else { return [0.0; BANDS] };
                // Compared with the bands beside it too, so a voice that wavers is no hit.
                std::array::from_fn(|b| {
                    let before = heard[old][b.saturating_sub(1)..(b + 2).min(BANDS)].iter().fold(0.0f32, |a, v| a.max(*v));
                    (heard[f][b] - before).max(0.0)
                })
            })
            .collect();
        let mut wave: Vec<f32> = {
            let step = RATE as usize / DRAWN;
            (0..n.div_ceil(step)).into_par_iter().map(|k| (k * step..(k + 1) * step).fold(0.0f32, |a, i| a.max(s.mono(i).abs()))).collect()
        };
        let high = wave.iter().fold(1e-4f32, |a, v| a.max(*v));
        wave.iter_mut().for_each(|v| *v = short(*v / high));
        Rises { rise, loud: loudness(s), wave }
    }

    /// How much begins at each moment within a range of frequencies: 1 for the strongest hits
    /// of the song.
    fn curve(&self, hz: [f32; 2]) -> Vec<f32> {
        let a = (band_at(hz[0]).floor().max(0.0) as usize).min(BANDS - 1);
        let b = (band_at(hz[1]).ceil() as usize).clamp(a + 1, BANDS);
        let x: Vec<f32> = self.rise.iter().map(|r| r[a..b].iter().sum::<f32>() / (b - a) as f32).collect();
        // What stands out from the half second around it. Sound that swells slowly does not.
        let wide = (PER * 0.4) as usize;
        let mut sum = vec![0.0f64; x.len() + 1];
        for (i, v) in x.iter().enumerate() {
            sum[i + 1] = sum[i] + *v as f64;
        }
        let mut out: Vec<f32> = (0..x.len())
            .map(|i| {
                let (p, q) = (i.saturating_sub(wide), (i + wide + 1).min(x.len()));
                (x[i] - ((sum[q] - sum[p]) / (q - p) as f64) as f32).max(0.0)
            })
            .collect();
        let mut sorted = out.clone();
        sorted.sort_by(f32::total_cmp);
        // One hit a second or two is strong; less than this is only the hiss of a quiet recording.
        let high = sorted[(sorted.len() - 1) * 995 / 1000].max(0.12);
        out.iter_mut().for_each(|v| *v = (*v / high).min(1.0));
        out
    }
}

/// Few enough digits to keep in a project.
fn short(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// How strong a hit must be, for a slider that asks how soft it may be.
fn floor(sense: f32) -> f32 {
    0.03 + 0.72 * (1.0 - sense).powi(2)
}

/// Seconds at which something is hit, and how much begins at each moment, for drawing.
pub fn beats(s: &Rises, how: &Find) -> (Vec<f32>, Vec<f32>) {
    let x = s.curve(how.range);
    let drawn = (0..x.len() * HOP * DRAWN / RATE as usize)
        .map(|i| {
            let at = |i: usize| (i as f32 * PER / DRAWN as f32) as usize;
            short(x[at(i)..at(i + 1).min(x.len()).max(at(i) + 1)].iter().fold(0.0f32, |a, v| a.max(*v)))
        })
        .collect();
    let found = if how.own > 0.0 {
        even(&x, how.own)
    } else if how.hits { hits(&x, floor(how.sense), how.apart) } else { steady(&x, floor(how.sense), how.tempo) };
    (found.into_iter().map(|i| i as f32 / PER).collect(), drawn)
}

/// Every moment where something begins. Of several close together, the strongest.
fn hits(x: &[f32], floor: f32, apart: f32) -> Vec<usize> {
    let near = (PER * 0.03) as usize;
    let mut tops: Vec<usize> = (1..x.len().saturating_sub(1))
        .filter(|&i| x[i] >= floor && x[i.saturating_sub(near)..i].iter().all(|v| *v < x[i]) && x[i + 1..(i + near + 1).min(x.len())].iter().all(|v| *v <= x[i]))
        .collect();
    tops.sort_by(|a, b| x[*b].total_cmp(&x[*a]).then(a.cmp(b)));
    let gap = (apart * PER).max(1.0) as usize;
    let mut kept = std::collections::BTreeSet::new();
    for i in tops {
        if kept.range((i + 1).saturating_sub(gap)..i + gap).next().is_none() {
            kept.insert(i);
        }
    }
    kept.into_iter().collect()
}

/// A given tempo through the whole song, placed so that it meets as much as it can.
fn even(x: &[f32], tempo: f32) -> Vec<usize> {
    let step = 60.0 * PER / tempo;
    let at = |from: usize| (0..).map(move |k| (from as f32 + k as f32 * step).round() as usize).take_while(|i| *i < x.len());
    // A hit a moment beside it counts too.
    let near = |i: usize| x[i.saturating_sub(1)..(i + 2).min(x.len())].iter().fold(0.0f32, |a, v| a.max(*v));
    let from = (0..(step as usize).max(1)).map(|f| (at(f).map(near).sum::<f32>(), f)).max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1))).map_or(0, |m| m.1);
    at(from).collect()
}

/// An even beat. The tempo that fits the hits best is followed through the song, and left out
/// where hardly anything is hit.
fn steady(x: &[f32], floor: f32, tempo: [f32; 2]) -> Vec<usize> {
    let n = x.len();
    if n < (PER * 4.0) as usize {
        return vec![];
    }
    let mean = x.iter().sum::<f32>() / n as f32;
    let spread = (x.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n as f32).sqrt();
    if spread < 1e-3 {
        return vec![];
    }
    let y: Vec<f32> = x.iter().map(|v| (v - mean) / spread).collect();
    // With a mild preference for the middle of the range.
    let middle = (tempo[0] * tempo[1]).sqrt() * 1.1;
    let score = |lag: f32| {
        let (k, t) = (lag as usize, lag.fract());
        let c: f32 = (0..n - k - 1).map(|i| y[i] * (y[i + k] * (1.0 - t) + y[i + k + 1] * t)).sum();
        c * (-0.5 * ((60.0 * PER / lag / middle).log2() / 0.8).powi(2)).exp()
    };
    let (lo, hi) = (PER * 60.0 / tempo[1], PER * 60.0 / tempo[0]);
    let lag = (0..).map(|i| lo + i as f32 * 0.1).take_while(|l| *l <= hi).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(lo);
    // Best chain of beats about one lag apart.
    let mut total = y.clone();
    let mut from = vec![usize::MAX; n];
    for i in 0..n {
        let (a, b) = ((i as f32 - lag * 1.5).max(0.0) as usize, (i as f32 - lag * 0.6).max(0.0) as usize);
        let best = (a..b).map(|j| (total[j] - 60.0 * (((i - j) as f32 / lag).ln()).powi(2), j)).max_by(|p, q| p.0.total_cmp(&q.0));
        if let Some((v, j)) = best {
            total[i] += v;
            from[i] = j;
        }
    }
    let tail = n - lag as usize;
    let mut i = (tail..n).max_by(|a, b| total[*a].total_cmp(&total[*b])).unwrap_or(n - 1);
    let mut chain = vec![];
    while i != usize::MAX {
        chain.push(i);
        i = from[i];
    }
    chain.reverse();
    // A beat stays where the beats around it are mostly heard, so a missed one is filled in and
    // a silent stretch is not.
    let heard: Vec<bool> = chain.iter().map(|&i| x[i.saturating_sub(4)..(i + 5).min(n)].iter().any(|v| *v >= floor)).collect();
    (0..chain.len())
        .filter(|&k| {
            let around = &heard[k.saturating_sub(3)..(k + 4).min(heard.len())];
            around.iter().filter(|h| **h).count() * 2 > around.len()
        })
        .map(|k| chain[k])
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn loud_parts_are_found() {
        // Quiet for 4 seconds, then loud for 4.
        let pcm: Vec<f32> = (0..RATE as usize * 8).flat_map(|i| {
            let a = if i < RATE as usize * 4 { 0.02 } else { 0.5 };
            let v = a * (i as f32 * 0.05).sin();
            [v, v]
        }).collect();
        let l = loudness(&Heard::of(&Sound { pcm }));
        assert_eq!(l.len(), 80);
        assert!(l[..30].iter().all(|v| *v < 0.1) && l[50..].iter().all(|v| *v > 0.9), "{l:?}");
    }

    pub fn clicks(bpm: f32, seconds: f32) -> Sound {
        let n = (seconds * RATE as f32) as usize;
        let gap = 60.0 / bpm;
        let pcm = (0..n)
            .flat_map(|i| {
                let t = i as f32 / RATE as f32;
                let d = (t - 0.25).rem_euclid(gap);
                let v = (t * 440.0 * 6.283).sin() * 0.05 + (-d * 30.0).exp() * (t * 90.0 * 6.283).sin() * 0.8;
                [v, v]
            })
            .collect();
        Sound { pcm }
    }

    /// The system's own decoder, on a phone too.
    #[test]
    fn reads_opus_with_the_system() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("tone.oga");
        std::fs::write(&p, include_bytes!("../testdata/tone.opus")).unwrap();
        let s = load(&p).unwrap();
        assert!((s.seconds() - 2.0).abs() < 0.1, "{} s", s.seconds());
        let ups = s.pcm[RATE as usize..RATE as usize * 3].as_chunks::<2>().0.windows(2).filter(|w| w[0][0] < 0.0 && w[1][0] >= 0.0).count();
        assert!((438..=442).contains(&ups), "{ups}");
    }

    /// Songs saved as Vorbis or Opus, both with the endings `.ogg` and `.oga`.
    #[cfg(not(target_os = "android"))]
    #[test]
    fn reads_vorbis_and_opus() {
        let d = tempfile::tempdir().unwrap();
        for (coder, name, layout) in [("libvorbis", "a.ogg", "stereo"), ("libopus", "b.oga", "stereo"), ("libopus", "c.opus", "mono"), ("libopus", "d.ogg", "5.1")] {
            let p = d.path().join(name);
            let made = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-f", "lavfi", "-i", "sine=440:duration=3", "-af", &format!("volume=4,aformat=channel_layouts={layout}"), "-c:a", coder])
                .arg(&p)
                .status();
            if !made.is_ok_and(|s| s.success()) {
                return eprintln!("no ffmpeg here");
            }
            if layout == "5.1" {
                assert!(load(&p).err().unwrap().to_string().contains("two channels"));
                continue;
            }
            let s = load(&p).unwrap();
            assert!((s.seconds() - 3.0).abs() < 0.1, "{name}: {} s", s.seconds());
            // A clean 440 Hz tone goes up through zero 440 times a second.
            let mid = &s.pcm[RATE as usize * 2..RATE as usize * 4];
            let ups = mid.chunks_exact(2).map(|c| c[0]).collect::<Vec<_>>().windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            assert!((438..=442).contains(&ups), "{name}: {ups}");
            assert!(mid.iter().fold(0.0f32, |a, v| a.max(v.abs())) > 0.2, "{name} is too quiet");
        }
    }

    fn sound(seconds: f32, f: impl Fn(f32) -> f32) -> Sound {
        Sound { pcm: (0..(seconds * RATE as f32) as usize).flat_map(|i| [f(i as f32 / RATE as f32); 2]).collect() }
    }

    fn near(found: &[f32], real: &[f32]) -> (usize, usize) {
        let hit = |a: f32, l: &[f32]| l.iter().any(|b| (a - b).abs() < 0.03);
        (real.iter().filter(|r| hit(**r, found)).count(), found.iter().filter(|f| !hit(**f, real)).count())
    }

    /// A slow, soft song: chords that swell, a voice that wavers, a little hiss, a stretch of
    /// next to nothing, and a few plucks and drums at uneven times.
    fn dream(plucks: &[f32], drums: &[f32]) -> Sound {
        let noise = |t: f32| ((t * 12345.678).sin() * 43758.547).fract();
        sound(40.0, |t| {
            let swell = (t * 0.35).sin().max(0.0).powi(2) * if t < 10.0 { 0.02 } else { 1.0 };
            let chord = [110.0, 164.8, 220.0, 329.6].iter().map(|h| (t * h * 6.2832).sin()).sum::<f32>() * 0.07 * swell;
            let voice = (t * 440.0 * 6.2832 + 3.0 * (t * 5.5 * 6.2832).sin()).sin() * 0.12 * swell;
            let pluck: f32 = plucks.iter().filter(|p| t >= **p).map(|p| ((t - p) / 0.005).min(1.0) * (-(t - p) * 6.0).exp() * (t * 880.0 * 6.2832).sin() * 0.12).sum();
            let drum: f32 = drums.iter().filter(|p| t >= **p).map(|p| ((t - p) / 0.005).min(1.0) * (-(t - p) * 18.0).exp() * ((t * 70.0 * 6.2832).sin() * 0.5 + noise(t) * 0.05)).sum();
            chord + voice + pluck + drum + noise(t) * 0.0006
        })
    }

    #[test]
    fn hits_are_heard_and_silence_is_not() {
        let (plucks, drums) = ([13.1, 14.45, 17.9, 21.3, 26.05, 27.2], [16.2, 19.0, 23.7, 24.6, 30.3, 34.9]);
        let r = Rises::of(&Heard::of(&dream(&plucks, &drums)));
        let all = [&plucks[..], &drums[..]].concat();
        let (b, drawn) = beats(&r, &Find::default());
        let (found, wrong) = near(&b, &all);
        assert!(found >= 11 && wrong <= 1, "{found} of 12, {wrong} wrong: {b:?}");
        assert!(b.iter().all(|t| *t > 10.0), "nothing in the quiet beginning: {b:?}");
        assert!((drawn.len() as i32 - 800).abs() < 3 && drawn[..190].iter().all(|v| *v < 0.2), "{:?}", &drawn[..190]);
        // By frequency: only the drums below, only the plucks around their note.
        let (b, _) = beats(&r, &Find { range: [30.0, 100.0], ..Default::default() });
        assert_eq!(near(&b, &drums), (6, 0), "{b:?}");
        let (b, _) = beats(&r, &Find { range: [750.0, 1100.0], sense: 0.7, ..Default::default() });
        assert!(near(&b, &plucks).0 == 6, "{b:?}");
        // Softer hits, more of them.
        let count = |sense: f32| beats(&r, &Find { sense, ..Default::default() }).0.len();
        assert!(count(0.1) <= count(0.5) && count(0.5) <= count(0.9));
        // Far apart, the strongest stay.
        let (b, _) = beats(&r, &Find { apart: 2.0, ..Default::default() });
        assert!(b.len() < 11 && b.windows(2).all(|w| w[1] - w[0] >= 1.97), "{b:?}");
        // An even beat does not fill what has none.
        let (b, _) = beats(&r, &Find { hits: false, ..Default::default() });
        assert!(b.iter().all(|t| *t > 9.0), "{b:?}");
    }

    #[test]
    fn finds_the_beat() {
        for bpm in [84.0, 120.0, 140.0] {
            let r = Rises::of(&Heard::of(&clicks(bpm, 20.0)));
            let gap = 60.0 / bpm;
            let real: Vec<f32> = (0..(19.75 / gap) as usize + 1).map(|i| 0.25 + i as f32 * gap).collect();
            for hits in [true, false] {
                let (b, _) = beats(&r, &Find { hits, ..Default::default() });
                let (found, wrong) = near(&b, &real);
                assert!(found + 2 >= real.len() && wrong <= 1, "{bpm} {hits}: {found} of {}, {wrong} wrong", real.len());
            }
        }
        // Half and double the tempo.
        let r = Rises::of(&Heard::of(&clicks(120.0, 20.0)));
        let count = |tempo| beats(&r, &Find { hits: false, tempo, sense: 0.9, ..Default::default() }).0.len() as i32;
        assert!((count([50.0, 70.0]) - 20).abs() <= 2, "{}", count([50.0, 70.0]));
        // A tempo of one's own runs through everything, on the hits where it can.
        let (b, _) = beats(&r, &Find { own: 60.0, ..Default::default() });
        assert!((b.len() as i32 - 20).abs() <= 1 && b.windows(2).all(|w| (w[1] - w[0] - 1.0).abs() < 0.02), "{b:?}");
        assert!(b.iter().all(|t| { let d = (t - 0.25).rem_euclid(0.5); d < 0.03 || d > 0.47 }), "{b:?}");
        // A beat that pauses, pauses.
        let r = Rises::of(&Heard::of(&sound(30.0, |t| if (10.0..20.0).contains(&t) { 0.0 } else { (-(t % 0.5) * 30.0).exp() * (t * 90.0 * 6.2832).sin() * 0.8 })));
        let (b, _) = beats(&r, &Find { hits: false, ..Default::default() });
        assert!(b.iter().filter(|t| (11.5..18.5).contains(*t)).count() == 0 && b.len() > 30, "{b:?}");
    }

    #[test]
    fn a_long_song_is_heard_quickly() {
        let s = clicks(100.0, 240.0);
        let t = std::time::Instant::now();
        let r = Rises::of(&Heard::of(&s));
        let listened = t.elapsed();
        let t = std::time::Instant::now();
        for hits in [true, false] {
            beats(&r, &Find { hits, ..Default::default() });
        }
        eprintln!("4 minutes: heard in {listened:?}, both ways of finding in {:?}", t.elapsed());
        // Far above what it takes, for machines that are busy with everything else.
        assert!(listened.as_secs_f32() < 60.0 && t.elapsed().as_secs_f32() < 60.0);
    }

    #[test]
    fn a_song_can_be_played_while_it_is_read() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("tone.oga");
        std::fs::write(&p, include_bytes!("../testdata/tone.opus")).unwrap();
        let s = Song::default();
        assert!(!s.reaches(0.0) && s.heard().len() == 0);
        let mut begun = 0;
        s.read(&p, &mut || {
            begun += 1;
            assert!((RATE as usize..RATE as usize + 100).contains(&s.heard().len()), "after a second");
        })
        .unwrap();
        // Piece by piece it is the same song as at once.
        let all = load(&p).unwrap();
        assert_eq!((begun, s.reaches(1e6), s.heard().len()), (1, true, all.pcm.len() / 2));
        assert!(all.pcm.as_chunks::<2>().0.iter().enumerate().all(|(i, c)| (s.heard().pair(i)[1] / 32767.0 - c[1]).abs() < 1e-3));
        assert_eq!(s.heard().pair(1 << 40), [0.0; 2]);
    }

    #[test]
    fn other_rates_come_out_the_same_however_they_are_cut() {
        let raw: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.05).sin()).collect();
        let run = |cut: usize| {
            let (mut e, mut v) = (Even::default(), vec![]);
            raw.chunks(cut).for_each(|c| e.push(c, 1, 44_100, &mut |b| v.extend_from_slice(b)));
            e.finish(&mut |b| v.extend_from_slice(b)).unwrap();
            v
        };
        let whole = run(44_100);
        assert!((whole.len() as i32 / 2 - 48_000).abs() < 3, "{}", whole.len());
        for cut in [1, 7, 1024] {
            let v = run(cut);
            assert!(v.len() == whole.len() && v.iter().zip(&whole).all(|(a, b)| (a - b).abs() < 1e-3), "{cut}");
        }
    }

    #[test]
    fn silence_has_no_beat() {
        assert!([true, false].iter().all(|hits| beats(&Rises::of(&Heard::of(&Sound { pcm: vec![0.0; 96000 * 10] })), &Find { hits: *hits, ..Default::default() }).0.is_empty()));
    }

    #[test]
    fn reads_wav_and_rejects_other_files() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.wav");
        let data: Vec<u8> = (0..44100).flat_map(|i| (((i as f32 * 0.05).sin() * 9000.0) as i16).to_le_bytes()).collect();
        let mut w = b"RIFF".to_vec();
        w.extend((36 + data.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        w.extend(44100u32.to_le_bytes());
        w.extend(88200u32.to_le_bytes());
        w.extend(b"\x02\0\x10\0data");
        w.extend((data.len() as u32).to_le_bytes());
        w.extend(data);
        std::fs::write(&p, w).unwrap();
        assert!((load(&p).unwrap().seconds() - 1.0).abs() < 0.01);
        std::fs::write(&p, b"not a song").unwrap();
        assert!(load(&p).is_err());
        assert!(load(&d.path().join("none.mp3")).is_err());
    }
}
