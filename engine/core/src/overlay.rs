//! The clock, place name and moon drawn over the video.

use crate::project::Effects;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};

static FONT: &[u8] = include_bytes!("../assets/roboto-medium.ttf");

/// The words to show for a moment, or none. `time_ms` is local time at the camera.
pub fn lines(fx: &Effects, time_ms: i64) -> Vec<String> {
    let mut v = vec![];
    if fx.clock {
        let (h, m) = hour(time_ms);
        v.push(format!("{h:02}:{m:02}"));
        v.push(day(time_ms));
    }
    if !fx.place.trim().is_empty() {
        v.push(fx.place.trim().to_string());
    }
    v
}

fn hour(time_ms: i64) -> (i64, i64) {
    let m = time_ms.div_euclid(60_000);
    (m.div_euclid(60).rem_euclid(24), m.rem_euclid(60))
}

fn day(time_ms: i64) -> String {
    const N: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let (y, m, d) = civil(time_ms.div_euclid(86_400_000));
    format!("{d} {} {y}", N[m as usize - 1])
}

/// A project name that also works as a file name.
pub fn title(time_ms: i64) -> String {
    let (h, m) = hour(time_ms);
    format!("{}, {h:02}.{m:02}", day(time_ms))
}

fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

/// How far the moon is through its month: 0 new, 0.5 full.
pub fn moon(time_ms: i64) -> f32 {
    // A new moon on 6 January 2000 at 18:14 UTC.
    (((time_ms as f64 / 86_400_000.0) - 10_962.76) / 29.530_588_853).rem_euclid(1.0) as f32
}

pub fn wanted(fx: &Effects) -> bool {
    fx.clock || fx.moon || !fx.place.trim().is_empty()
}

/// Names what `draw` would draw, so it is only redrawn when that changes. 0 is nothing.
pub fn key(fx: &Effects, time_ms: i64, w: u32, h: u32) -> u64 {
    if !wanted(fx) {
        return 0;
    }
    let phase = if fx.moon { (moon(time_ms) * 200.0) as i32 } else { -1 };
    crate::render::shot::hash(&(lines(fx, time_ms), phase, w, h))
}

/// RGBA with colour already multiplied by alpha. A soft shadow keeps it readable.
pub fn draw(fx: &Effects, time_ms: i64, w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let font = FontRef::try_from_slice(FONT).unwrap();
    let mut ink = vec![0f32; (w * h) as usize];
    let unit = w.min(h) as f32;
    let left = unit * 0.06;
    let words = lines(fx, time_ms);
    let size = |i: usize| if i == 0 && fx.clock { unit * 0.1 } else { unit * 0.038 };
    let tall: f32 = (0..words.len()).map(|i| size(i) * 1.25).sum();
    // Phones cover the bottom fifth of a vertical video with buttons.
    let bottom = if h > w { h as f32 * 0.80 } else { h as f32 * 0.94 };
    let mut y = bottom - tall;
    if fx.moon {
        let r = unit * 0.035;
        disc(&mut ink, w, h, left + r, y - r * 1.6, r, moon(time_ms));
    }
    for (i, s) in words.iter().enumerate() {
        let f = font.as_scaled(PxScale::from(size(i)));
        let mut x = left;
        let base = y + f.ascent();
        let mut last = None;
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(l) = last {
                x += f.kern(l, id);
            }
            last = Some(id);
            let g = id.with_scale_and_position(size(i), ab_glyph::point(x, base));
            x += f.h_advance(id);
            if let Some(o) = font.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|gx, gy, a| {
                    let (px, py) = (gx as i32 + b.min.x as i32, gy as i32 + b.min.y as i32);
                    if px >= 0 && py >= 0 && px < w as i32 && py < h as i32 {
                        let k = &mut ink[(py as u32 * w + px as u32) as usize];
                        *k = k.max(a);
                    }
                });
            }
        }
        y += size(i) * 1.25;
    }
    let shade = crate::jpeg::Gray { w: w as usize, h: h as usize, px: ink.clone() }.blur((unit * 0.012).max(2.0) as usize);
    let px = ink
        .iter()
        .zip(&shade.px)
        .flat_map(|(&a, &s)| {
            let a = a.clamp(0.0, 1.0);
            let alpha = a + (s * 1.2).clamp(0.0, 0.6) * (1.0 - a);
            let c = (a * 255.0) as u8;
            [c, c, c, (alpha * 255.0) as u8]
        })
        .collect();
    (w, h, px)
}

fn disc(ink: &mut [f32], w: u32, h: u32, cx: f32, cy: f32, r: f32, phase: f32) {
    let c = (phase * std::f32::consts::TAU).cos();
    for y in (cy - r - 1.0).max(0.0) as u32..((cy + r + 2.0).max(0.0) as u32).min(h) {
        for x in (cx - r - 1.0).max(0.0) as u32..((cx + r + 2.0).max(0.0) as u32).min(w) {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let edge = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            let half = (r * r - dy * dy).max(0.0).sqrt();
            // Lit from the right while growing, from the left while shrinking.
            let side = if phase < 0.5 { dx } else { -dx };
            let lit = (side - half * c + 0.5).clamp(0.0, 1.0);
            let k = &mut ink[(y * w + x) as usize];
            *k = k.max(edge * (0.18 + 0.82 * lit));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_text() {
        let fx = Effects { clock: true, place: " Abisko ".into(), ..Default::default() };
        // 12 March 2026, 22:04.
        let t = 1_773_353_040_000;
        assert_eq!(lines(&fx, t), ["22:04", "12 March 2026", "Abisko"]);
        assert_eq!(title(t), "12 March 2026, 22.04");
        assert_eq!(lines(&Effects::default(), t), Vec::<String>::new());
        assert_eq!(key(&Effects::default(), t, 10, 10), 0);
        assert_eq!(key(&fx, t, 10, 10), key(&fx, t + 30_000, 10, 10));
        assert_ne!(key(&fx, t, 10, 10), key(&fx, t + 60_000, 10, 10));
    }

    #[test]
    fn moon_phases() {
        // Full moon 3 March 2026 11:38 UTC, new moon 19 March 2026 01:23 UTC.
        assert!((moon(1_772_537_880_000) - 0.5).abs() < 0.03);
        let new = moon(1_773_883_380_000);
        assert!(new < 0.03 || new > 0.97, "{new}");
    }

    #[test]
    fn draws_in_the_safe_area() {
        let fx = Effects { clock: true, moon: true, place: "Æøå ñ".into(), ..Default::default() };
        let (w, h, px) = draw(&fx, 1_773_353_040_000, 270, 480);
        let lit: Vec<usize> = (0..(w * h) as usize).filter(|i| px[i * 4] > 200).collect();
        assert!(lit.len() > 300);
        assert!(lit.iter().all(|i| i / w as usize >= 200 && i / (w as usize) < 390));
    }
}
