//! What the colours of a picture look like, and a colour look worked out from the photos.
use crate::jpeg::Rgb;
use crate::project::Look;
use serde::Serialize;

pub const BINS: usize = 64;

/// How many pixels fall at each brightness, per channel, the tallest bin being 1.
#[derive(Clone, Debug, Serialize)]
pub struct Histogram {
    pub r: Vec<f32>,
    pub g: Vec<f32>,
    pub b: Vec<f32>,
    pub l: Vec<f32>,
    /// Share of pixels that are pure black or pure white.
    pub dark: f32,
    pub bright: f32,
    /// Middle brightness, 0 to 1.
    pub median: f32,
}

fn luma(r: f32, g: f32, b: f32) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

impl Histogram {
    pub fn of(p: &Rgb) -> Histogram {
        let mut c = [[0u32; BINS]; 4];
        let mut fine = [0u32; 256];
        let (mut dark, mut bright, mut n) = (0u32, 0u32, 0u32);
        for px in p.px.chunks_exact(3) {
            let l = luma(px[0] as f32, px[1] as f32, px[2] as f32).round() as usize;
            for (k, v) in [px[0] as usize, px[1] as usize, px[2] as usize, l.min(255)].into_iter().enumerate() {
                c[k][v * BINS / 256] += 1;
            }
            fine[l.min(255)] += 1;
            dark += (l <= 2) as u32;
            bright += (l >= 253) as u32;
            n += 1;
        }
        let top = c.iter().flatten().copied().max().unwrap_or(1).max(1) as f32;
        let norm = |k: usize| c[k].iter().map(|&v| v as f32 / top).collect();
        let mut seen = 0;
        let median = fine.iter().position(|&v| {
            seen += v;
            seen * 2 >= n
        });
        let n = n.max(1) as f32;
        Histogram { r: norm(0), g: norm(1), b: norm(2), l: norm(3), dark: dark as f32 / n, bright: bright as f32 / n, median: median.unwrap_or(0) as f32 / 255.0 }
    }
}

fn decode(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn encode(v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0);
    if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

/// The share of the weight at or below which `q` of the values lie.
fn quantile(v: &mut [(f32, f32)], q: f32) -> f32 {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: f32 = v.iter().map(|x| x.1).sum();
    let mut seen = 0.0;
    for &(x, w) in v.iter() {
        seen += w;
        if seen >= q * total {
            return x;
        }
    }
    v.last().map_or(0.0, |x| x.0)
}

/// Night skies stay dark: the middle of the picture is lifted to here, no further.
const MIDDLE: f32 = 0.30;

/// A look for whole 360 photos, wide pictures with the sky at the top. Every row is
/// weighted by how much of the sphere it covers. The night keeps its mood: colour
/// casts are only half taken out, and nothing is pushed far.
pub fn auto(photos: &[Rgb]) -> Look {
    // Linear colour and weight of every sampled pixel.
    let mut px: Vec<([f32; 3], f32)> = vec![];
    for p in photos {
        let step = (p.w / 256).max(1);
        for y in (0..p.h).step_by(step) {
            let lat = (0.5 - (y as f32 + 0.5) / p.h as f32) * std::f32::consts::PI;
            let w = lat.cos();
            for x in (0..p.w).step_by(step) {
                let i = (y * p.w + x) * 3;
                px.push(([decode(p.px[i] as f32 / 255.0), decode(p.px[i + 1] as f32 / 255.0), decode(p.px[i + 2] as f32 / 255.0)], w));
            }
        }
    }
    if px.is_empty() {
        return Look::default();
    }
    let mut l: Vec<(f32, f32)> = px.iter().map(|(c, w)| (luma(c[0], c[1], c[2]), *w)).collect();
    let mid = quantile(&mut l, 0.5).max(1e-5);
    let exposure = (decode(MIDDLE) / mid).log2().clamp(-2.0, 3.0);
    let gain = exposure.exp2();

    // Grey world on the middle tones only: lamps and black sky would pull it off.
    let (lo, hi) = (quantile(&mut l, 0.25), quantile(&mut l, 0.85));
    let mut sum = [0f32; 3];
    for (c, w) in &px {
        let y = luma(c[0], c[1], c[2]);
        if y >= lo && y <= hi {
            (0..3).for_each(|k| sum[k] += c[k] * w);
        }
    }
    let [r, g, b] = sum.map(|v| v.max(1e-6));
    // The shader warms by e^(w/4) on red and e^(-w/4) on blue, and greens by e^(-t/5).
    let warmth = (0.5 * 2.0 * (b / r).ln()).clamp(-0.5, 0.5);
    let tint = (0.5 * 5.0 * (g / (r * b).sqrt()).ln()).clamp(-0.5, 0.5);

    // How spread out the picture is once lifted.
    let mut shown: Vec<(f32, f32)> = l.iter().map(|&(y, w)| (encode(y * gain), w)).collect();
    let (p2, p10, p98) = (quantile(&mut shown, 0.02), quantile(&mut shown, 0.10), quantile(&mut shown, 0.98));
    // Only a flat, misty picture gets more; a full one is left as it is.
    let contrast = ((0.6 - (p98 - p2)) * 1.2).clamp(0.0, 0.4);
    let shadows = ((0.08 - p10) * 3.0).clamp(0.0, 0.4);

    // Faint colour gets a little more; already strong colour is left alone.
    let chroma: f32 = px
        .iter()
        .map(|(c, w)| {
            let e = c.map(|v| encode(v * gain));
            (e.iter().copied().fold(0.0, f32::max) - e.iter().copied().fold(1.0, f32::min)) * w
        })
        .sum::<f32>()
        / px.iter().map(|p| p.1).sum::<f32>();
    let saturation = ((0.18 - chroma) * 1.5).clamp(-0.15, 0.3);

    let round = |v: f32| (v * 100.0).round() / 100.0;
    Look {
        exposure: round(exposure),
        contrast: round(contrast),
        saturation: round(saturation),
        warmth: round(warmth),
        tint: round(tint),
        shadows: round(shadows),
        lut: None,
        lut_amount: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: usize, h: usize, c: [u8; 3]) -> Rgb {
        Rgb { w, h, px: c.repeat(w * h) }
    }

    #[test]
    fn histogram_counts_where_pixels_fall() {
        let mut p = flat(10, 10, [0, 0, 0]);
        p.px[..150].iter_mut().for_each(|v| *v = 255);
        let h = Histogram::of(&p);
        assert_eq!(h.l.len(), BINS);
        assert!((h.dark - 0.5).abs() < 1e-6 && (h.bright - 0.5).abs() < 1e-6);
        assert_eq!(h.l[0], 1.0);
        assert_eq!(h.r[BINS - 1], 1.0);
        assert!(h.l[BINS / 2] == 0.0);
    }

    #[test]
    fn a_dark_blue_night_is_lifted_and_warmed_a_little() {
        let night = flat(64, 32, [10, 14, 30]);
        let a = auto(&[night]);
        assert!(a.exposure > 1.0, "{a:?}");
        assert!(a.warmth > 0.1 && a.warmth <= 0.5, "{a:?}");
        assert!(a.lut.is_none());
    }

    #[test]
    fn a_well_exposed_grey_picture_is_left_almost_alone() {
        let v = (encode(decode(MIDDLE)) * 255.0).round() as u8;
        let mut p = flat(64, 32, [v, v, v]);
        // Some spread, so contrast has nothing to do either.
        for (i, px) in p.px.chunks_exact_mut(3).enumerate() {
            let k = [10u8, v, 235][i % 3];
            px.copy_from_slice(&[k, k, k]);
        }
        let a = auto(&[p]);
        assert!(a.exposure.abs() < 0.3, "{a:?}");
        assert!(a.warmth.abs() < 0.05 && a.tint.abs() < 0.05, "{a:?}");
        assert!(a.contrast.abs() < 0.15, "{a:?}");
    }
}
