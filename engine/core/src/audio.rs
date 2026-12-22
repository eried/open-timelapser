//! Reads songs, for the sound track and for finding beats.

use anyhow::{bail, Context, Result};
use std::path::Path;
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

pub fn load(path: &Path) -> Result<Sound> {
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
    let (mut raw, mut ch, mut rate) = (Vec::<f32>::new(), 0usize, 0u32);
    if params.codec == CODEC_ID_OPUS {
        let mut dec = crate::opus::Decoder::new(params.extra_data.as_deref().unwrap_or(&[]))?;
        while let Ok(Some(p)) = format.next_packet() {
            if p.track_id == id {
                dec.feed(&p.data, &mut raw)?;
            }
        }
        dec.finish(&mut raw)?;
        if raw.is_empty() {
            bail!("This file has no sound.");
        }
        return Ok(Sound { pcm: resample(&raw, dec.channels, RATE) });
    }
    let mut dec = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|_| anyhow::anyhow!("This kind of sound is not supported. MP3, M4A, FLAC, OGG, Opus and WAV work."))?;
    let mut part = Vec::new();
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
                ch = b.spec().channels().count();
                rate = b.spec().rate();
                b.copy_to_vec_interleaved(&mut part);
                raw.extend_from_slice(&part);
            }
            Err(Error::IoError(_) | Error::DecodeError(_)) => {}
            Err(e) => bail!("The song could not be read: {e}"),
        }
    }
    if ch == 0 || rate == 0 || raw.len() < ch {
        bail!("This file has no sound.");
    }
    Ok(Sound { pcm: resample(&raw, ch, rate) })
}

fn resample(raw: &[f32], ch: usize, rate: u32) -> Vec<f32> {
    let n = raw.len() / ch;
    let out = (n as u64 * RATE as u64 / rate as u64) as usize;
    let step = rate as f64 / RATE as f64;
    let at = |i: usize, c: usize| raw[i.min(n - 1) * ch + c.min(ch - 1)];
    (0..out)
        .flat_map(|i| {
            let p = i as f64 * step;
            let (k, t) = (p as usize, p.fract() as f32);
            [0, 1].map(|c| at(k, c) * (1.0 - t) + at(k + 1, c) * t)
        })
        .collect()
}

/// How loud the song is 10 times a second, from 0 for its quiet parts to 1 for its loud ones.
pub fn loudness(s: &Sound) -> Vec<f32> {
    let step = (RATE / 10) as usize * 2;
    let db: Vec<f32> = s.pcm.chunks(step).map(|c| 10.0 * (1e-9 + c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).log10()).collect();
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

/// Seconds at which the beat falls. Finds the tempo that fits the louder moments best,
/// then follows it through the song.
pub fn beats(s: &Sound) -> Vec<f32> {
    const HOP: usize = 512;
    let mono: Vec<f32> = s.pcm.chunks_exact(2).map(|c| (c[0] + c[1]) * 0.5).collect();
    // Energy rise, with the bass counted on its own.
    let (mut lp, mut prev) = (0.0f32, [0.0f32; 2]);
    let rise: Vec<f32> = mono
        .chunks(HOP)
        .map(|c| {
            let (mut lo, mut all) = (0.0, 0.0);
            for v in c {
                lp += (v - lp) * 0.02;
                lo += lp * lp;
                all += v * v;
            }
            let e = [(1e-4 + lo / HOP as f32).ln(), (1e-4 + all / HOP as f32).ln()];
            let r = (e[0] - prev[0]).max(0.0) + (e[1] - prev[1]).max(0.0);
            prev = e;
            r
        })
        .collect();
    let per = RATE as f32 / HOP as f32;
    let n = rise.len();
    if n < (per * 4.0) as usize {
        return vec![];
    }
    let mean = rise.iter().sum::<f32>() / n as f32;
    let x: Vec<f32> = rise.iter().map(|v| v - mean).collect();
    let power: f32 = x.iter().map(|v| v * v).sum();
    if power < 1e-3 * n as f32 {
        return vec![];
    }
    // 60 to 180 beats a minute, with a mild preference for the middle.
    let score = |lag: f32| {
        let (k, t) = (lag as usize, lag.fract());
        let c: f32 = (0..n - k - 1).map(|i| x[i] * (x[i + k] * (1.0 - t) + x[i + k + 1] * t)).sum();
        let bpm = 60.0 * per / lag;
        c * (-0.5 * ((bpm / 115.0).log2() / 0.8).powi(2)).exp()
    };
    let (lo, hi) = (per * 60.0 / 180.0, per);
    let lag = (0..).map(|i| lo + i as f32 * 0.1).take_while(|l| *l < hi).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap();
    // Best chain of beats about one lag apart.
    let mut total = x.clone();
    let mut from = vec![usize::MAX; n];
    for i in 0..n {
        let (a, b) = ((i as f32 - lag * 1.5).max(0.0) as usize, (i as f32 - lag * 0.6).max(0.0) as usize);
        let best = (a..b).map(|j| (total[j] - 12.0 * (((i - j) as f32 / lag).ln()).powi(2), j)).max_by(|p, q| p.0.total_cmp(&q.0));
        if let Some((v, j)) = best.filter(|b| b.0 > 0.0) {
            total[i] += v;
            from[i] = j;
        }
    }
    let tail = n - lag as usize;
    let mut i = (tail..n).max_by(|a, b| total[*a].total_cmp(&total[*b])).unwrap();
    let mut out = vec![];
    while i != usize::MAX {
        out.push(i as f32 * HOP as f32 / RATE as f32);
        i = from[i];
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loud_parts_are_found() {
        // Quiet for 4 seconds, then loud for 4.
        let pcm: Vec<f32> = (0..RATE as usize * 8).flat_map(|i| {
            let a = if i < RATE as usize * 4 { 0.02 } else { 0.5 };
            let v = a * (i as f32 * 0.05).sin();
            [v, v]
        }).collect();
        let l = loudness(&Sound { pcm });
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

    #[test]
    fn finds_the_beat() {
        for bpm in [84.0, 120.0, 140.0] {
            let b = beats(&clicks(bpm, 20.0));
            let gap = 60.0 / bpm;
            assert!((b.len() as f32 - 20.0 / gap).abs() < 4.0, "{bpm}: {} beats", b.len());
            let near = b.iter().filter(|t| { let d = (**t - 0.25).rem_euclid(gap); d < 0.04 || gap - d < 0.04 }).count();
            assert!(near * 10 >= b.len() * 9, "{bpm}: {near} of {} on the beat", b.len());
        }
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

    #[test]
    fn silence_has_no_beat() {
        assert!(beats(&Sound { pcm: vec![0.0; 96000 * 10] }).is_empty());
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
