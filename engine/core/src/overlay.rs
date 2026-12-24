//! The clock, place name and moon drawn over the video.
//!
//! The clock reads the time each photo was taken, as the camera wrote it (its own local time),
//! moved by `clock_shift` minutes. Between photos it can run smoothly.

use crate::project::{Corner, Detail, Effects, Info, Project};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::sync::Mutex;

static FONT: &[u8] = include_bytes!("../assets/barlow-condensed.ttf");

/// The time shown at a photo position, in milliseconds.
pub fn time_at(p: &Project, at: f32) -> i64 {
    let f = &p.set.files;
    if f.is_empty() {
        return 0;
    }
    let last = f.len() - 1;
    let at = at.clamp(0.0, last as f32);
    let t = if p.fx.clock_smooth {
        let i = at.floor() as usize;
        let (a, b) = (f[i].time_ms, f[(i + 1).min(last)].time_ms);
        a + ((b - a) as f64 * (at - i as f32) as f64).round() as i64
    } else {
        f[(at.round() as usize).min(last)].time_ms
    };
    t + p.fx.clock_shift as i64 * 60_000
}

/// The format used when none is written: the time, then the date below it.
pub fn auto_format(fx: &Effects) -> String {
    let mut t = String::from(if fx.clock_12h { "h:mm" } else { "HH:mm" });
    match fx.clock_detail {
        Detail::Minutes => {}
        Detail::Seconds => t.push_str(":ss"),
        Detail::Millis => t.push_str(":ss.SSS"),
    }
    if fx.clock_12h {
        t.push_str(" a");
    }
    if fx.clock_date {
        t.push_str("\nd MMMM yyyy");
    }
    t
}

/// Writes a time with a format. Letters stand for parts of the time, anything in '' is
/// written as it is: HH 24-hour, h 12-hour, mm minutes, ss seconds, SSS milliseconds, a am/pm,
/// d day, MMMM month name, MMM short name, MM month number, yyyy year, EEEE weekday, EEE short.
pub fn format(fmt: &str, time_ms: i64) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    let days = time_ms.div_euclid(86_400_000);
    let in_day = time_ms.rem_euclid(86_400_000);
    let (y, mo, d) = civil(days);
    let (h, mi, s, ms) = (in_day / 3_600_000, in_day / 60_000 % 60, in_day / 1000 % 60, in_day % 1000);
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    let wd = (days + 4).rem_euclid(7) as usize;
    let mut out = String::new();
    let c: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\'' {
            i += 1;
            while i < c.len() && c[i] != '\'' {
                out.push(c[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let mut n = 1;
        while i + n < c.len() && c[i + n] == c[i] {
            n += 1;
        }
        let pad = |v: i64, w: usize| format!("{v:0w$}");
        let part = match (c[i], n) {
            ('H', 1) => h.to_string(),
            ('H', _) => pad(h, 2),
            ('h', 1) => h12.to_string(),
            ('h', _) => pad(h12, 2),
            ('m', 1) => mi.to_string(),
            ('m', _) => pad(mi, 2),
            ('s', 1) => s.to_string(),
            ('s', _) => pad(s, 2),
            ('S', 1) => (ms / 100).to_string(),
            ('S', 2) => pad(ms / 10, 2),
            ('S', _) => pad(ms, 3),
            ('a', _) => (if h < 12 { "am" } else { "pm" }).into(),
            ('d', 1) => d.to_string(),
            ('d', _) => pad(d as i64, 2),
            ('M', 1) => mo.to_string(),
            ('M', 2) => pad(mo as i64, 2),
            ('M', 3) => MONTHS[mo as usize - 1][..3].into(),
            ('M', _) => MONTHS[mo as usize - 1].into(),
            ('y', 2) => pad(y.rem_euclid(100), 2),
            ('y', _) => y.to_string(),
            ('E', 1..=3) => DAYS[wd][..3].into(),
            ('E', _) => DAYS[wd].into(),
            (ch, n) => std::iter::repeat_n(ch, n).collect(),
        };
        out.push_str(&part);
        i += n;
    }
    out
}

/// The words to show for a moment, or none. The first line is the big one when the clock is on.
pub fn lines(fx: &Effects, time_ms: i64) -> Vec<String> {
    let mut v = vec![];
    if fx.clock {
        let f = if fx.clock_format.trim().is_empty() { auto_format(fx) } else { fx.clock_format.clone() };
        v.extend(f.lines().map(|l| format(l, time_ms)));
    }
    if !fx.place.trim().is_empty() {
        v.push(fx.place.trim().to_string());
    }
    v
}

/// A project name that also works as a file name.
pub fn title(time_ms: i64) -> String {
    format("d MMMM yyyy, HH.mm", time_ms)
}

pub(crate) fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

/// What the overlay says at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub time_ms: i64,
    /// Lines of the information block.
    pub info: Vec<String>,
    /// How much of the video is over, 0 to 1.
    pub progress: Option<f32>,
    /// Brightness of the sky over the whole video, 0 to 1, and how much of it is over.
    pub sky: Option<(std::sync::Arc<Vec<f32>>, f32)>,
}

impl From<i64> for Facts {
    fn from(time_ms: i64) -> Facts {
        Facts { time_ms, ..Default::default() }
    }
}

/// `7 s`, `1/250 s`, `0.5 s`.
fn shutter(s: f32) -> String {
    if s >= 0.3 { format!("{} s", (s * 10.0).round() / 10.0) } else { format!("1/{} s", (1.0 / s).round()) }
}

fn span(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s:02} s"),
        (h, m, _) => format!("{h} h {m:02} min"),
    }
}

/// Everything the overlay needs to know at photo position `at` of a video of `long` seconds.
pub fn facts(p: &Project, a: &crate::ingest::Analysis, long: f64, at: f32) -> Facts {
    let mut f = Facts::from(time_at(p, at));
    let (fx, files) = (&p.fx, &p.set.files);
    if fx.info.is_empty() || files.is_empty() {
        return f;
    }
    let (from, to) = (p.section[0] as usize, (p.section[1] as usize).clamp(1, files.len()));
    let from = from.min(to - 1);
    let i = (at.round().max(0.0) as usize).min(files.len() - 1);
    let done = ((at - from as f32) / (to - 1 - from).max(1) as f32).clamp(0.0, 1.0);
    let utc = f.time_ms - (fx.spot_zone * 3_600_000.0) as i64;
    let clock = |utc: i64| format("HH:mm", utc + (fx.spot_zone * 3_600_000.0) as i64);
    for k in &fx.info {
        match k {
            Info::Camera => {
                let [s, iso, n] = crate::catalog::settings(&files[i].path);
                let parts: Vec<String> = [(s > 0.0).then(|| shutter(s)), (iso > 0.0).then(|| format!("ISO {iso}")), (n > 0.0).then(|| format!("f/{}", (n * 10.0).round() / 10.0))].into_iter().flatten().collect();
                if !parts.is_empty() {
                    f.info.push(parts.join("   "));
                }
            }
            Info::Photo => f.info.push(format!("Photo {} of {}", i.clamp(from, to - 1) - from + 1, to - from)),
            Info::Elapsed => f.info.push(format!("{} passed", span(f.time_ms - time_at(p, from as f32)))),
            Info::Speed => {
                let real = (files[to - 1].time_ms - files[from].time_ms) as f64 / 1000.0;
                if long > 0.0 && real > 0.0 {
                    f.info.push(format!("{}x speed", (real / long).round().max(1.0)));
                }
            }
            Info::Progress => f.progress = Some(done),
            Info::Aurora => {
                let v: Vec<f32> = a.stats.get(from..to).unwrap_or_default().iter().map(|s| s.sky).collect();
                // A few black or blinded photos must not flatten the rest.
                let mut sorted = v.clone();
                sorted.sort_by(f32::total_cmp);
                let at = |k: f32| sorted.get(((v.len() as f32 - 1.0).max(0.0) * k).round() as usize).copied().unwrap_or(0.0);
                let (lo, hi) = (at(0.02), at(0.98));
                if v.len() > 1 && hi > lo {
                    // As many steps as can be told apart, each the mean of its photos.
                    let n = v.len().min(160);
                    let c = (0..n).map(|k| {
                        let part = &v[k * v.len() / n..((k + 1) * v.len() / n).max(k * v.len() / n + 1)];
                        ((part.iter().sum::<f32>() / part.len() as f32 - lo) / (hi - lo)).clamp(0.0, 1.0)
                    });
                    f.sky = Some((std::sync::Arc::new(c.collect()), done));
                }
            }
            Info::Sun => {
                if let Some(s) = fx.spot {
                    let h = crate::sky::sun(utc, s);
                    f.info.push(format!("{}, sun {}°", crate::sky::light(h), h.round() + 0.0));
                    if let Some((t, rises)) = crate::sky::next_turn(utc, s) {
                        f.info.push(format!("{} {}", if rises { "Sunrise" } else { "Sunset" }, clock(t)));
                    }
                }
            }
            Info::Moon => {
                if let Some(s) = fx.spot {
                    let (h, lit) = crate::sky::moon(utc, s);
                    let place = if h > 0.0 { format!("{}° up", h.round()) } else { "below the horizon".into() };
                    f.info.push(format!("Moon {}% lit, {place}", (lit * 100.0).round()));
                }
            }
        }
    }
    f
}

/// How far the moon is through its month: 0 new, 0.5 full.
pub fn moon(time_ms: i64) -> f32 {
    // A new moon on 6 January 2000 at 18:14 UTC.
    (((time_ms as f64 / 86_400_000.0) - 10_962.76) / 29.530_588_853).rem_euclid(1.0) as f32
}

pub fn wanted(fx: &Effects) -> bool {
    fx.clock || fx.moon || !fx.info.is_empty() || !fx.place.trim().is_empty()
}

/// Where a spot is, as fractions of the picture. Phones cover the bottom fifth of a tall video.
pub fn spot(c: Corner, w: u32, h: u32) -> [f32; 2] {
    let m = w.min(h) as f32 * 0.06;
    let (x, y) = (m / w as f32, m / h as f32);
    let bottom = if h > w { 0.80 } else { 1.0 - y };
    match c {
        Corner::TopLeft => [x, y],
        Corner::TopMiddle => [0.5, y],
        Corner::TopRight => [1.0 - x, y],
        Corner::BottomLeft => [x, bottom],
        Corner::BottomMiddle => [0.5, bottom],
        Corner::BottomRight => [1.0 - x, bottom],
    }
}

/// How a block lines up with its point: -1 left or top, 0 middle, 1 right or bottom.
fn align(at: [f32; 2]) -> (f32, f32) {
    let x = if at[0] < 0.34 { -1.0 } else if at[0] > 0.66 { 1.0 } else { 0.0 };
    (x, if at[1] < 0.5 { -1.0 } else { 1.0 })
}

/// Names what `draw` would draw, so it is only redrawn when that changes. 0 is nothing.
pub fn key(fx: &Effects, f: &Facts, w: u32, h: u32) -> u64 {
    let time_ms = f.time_ms;
    if !wanted(fx) {
        return 0;
    }
    let phase = if fx.moon { (moon(time_ms) * 200.0) as i32 } else { -1 };
    let layout = format!("{:?}", (fx.clock_at, fx.clock_xy, fx.clock_size, fx.date_size, fx.moon_at, fx.moon_xy, fx.moon_size, &fx.clock_font, fx.moon));
    let steps = |v: f32| (v * 600.0) as u32;
    let said = format!("{:?}", (&f.info, f.progress.map(steps), f.sky.as_ref().map(|s| steps(s.1)), &fx.info, fx.info_at, fx.info_xy, fx.info_size));
    crate::render::shot::hash(&(lines(fx, time_ms), phase, w, h, layout, said))
}

/// The font chosen, or the one built in.
fn font(path: &str) -> FontArc {
    static LAST: Mutex<Option<(String, FontArc)>> = Mutex::new(None);
    let built_in = || FontArc::try_from_slice(FONT).unwrap();
    if path.is_empty() {
        return built_in();
    }
    let mut last = LAST.lock().unwrap();
    if let Some((p, f)) = last.as_ref().filter(|(p, _)| p == path) {
        let _ = p;
        return f.clone();
    }
    match std::fs::read(path).ok().and_then(|b| FontArc::try_from_vec(b).ok()) {
        Some(f) => {
            *last = Some((path.to_string(), f.clone()));
            f
        }
        None => built_in(),
    }
}

/// Where the words and the moon go, in pixels.
struct Placed {
    words: Vec<String>,
    sizes: Vec<f32>,
    widths: Vec<f32>,
    /// The point the words hang from, and how they line up with it.
    px: f32,
    ax: f32,
    top: f32,
    tall: f32,
    wide: f32,
    /// Centre and radius.
    moon: Option<(f32, f32, f32)>,
}

/// Where each letter goes from the start of a line, and how wide the line is. All digits take the
/// room of the widest one, whatever the font, so a running clock stands still.
fn walk(font: &FontArc, size: f32, s: &str) -> (Vec<(ab_glyph::GlyphId, f32)>, f32) {
    let f = font.as_scaled(PxScale::from(size));
    let cell = ('0'..='9').map(|c| f.h_advance(f.glyph_id(c))).fold(0.0, f32::max);
    let (mut out, mut x, mut last) = (vec![], 0.0, None);
    for c in s.chars() {
        let id = f.glyph_id(c);
        let own = f.h_advance(id);
        if c.is_ascii_digit() {
            out.push((id, x + (cell - own) / 2.0));
            x += cell;
            last = None;
        } else {
            x += last.map_or(0.0, |l| f.kern(l, id));
            out.push((id, x));
            x += own;
            last = Some(id);
        }
    }
    (out, x)
}

/// The information block: where it starts, how it lines up, and its measures.
struct Block {
    left: f32,
    top: f32,
    wide: f32,
    tall: f32,
    ax: f32,
    size: f32,
    widths: Vec<f32>,
}

const BAR: f32 = 0.55;
const CURVE: f32 = 2.4;

fn block(fx: &Effects, f: &Facts, w: u32, h: u32, font: &FontArc) -> Option<Block> {
    if f.info.is_empty() && f.progress.is_none() && f.sky.is_none() {
        return None;
    }
    let size = w.min(h) as f32 * 0.036 * fx.info_size;
    let widths: Vec<f32> = f.info.iter().map(|s| walk(font, size, s).1).collect();
    let mut wide = widths.iter().cloned().fold(0.0, f32::max);
    if f.progress.is_some() || f.sky.is_some() {
        wide = wide.max(size * 9.0);
    }
    let tall = size * (1.25 * f.info.len() as f32 + if f.sky.is_some() { CURVE } else { 0.0 } + if f.progress.is_some() { BAR } else { 0.0 });
    let at = fx.info_xy.unwrap_or_else(|| spot(fx.info_at, w, h));
    let (ax, ay) = align(at);
    let (px, py) = (at[0] * w as f32, at[1] * h as f32);
    let left = match ax as i32 {
        -1 => px,
        1 => px - wide,
        _ => px - wide / 2.0,
    };
    Some(Block { left, top: if ay < 0.0 { py } else { py - tall }, wide, tall, ax, size, widths })
}

/// A dot of ink with a soft edge, or a stretch of a line made of them.
fn stroke(ink: &mut [f32], w: u32, h: u32, a: [f32; 2], b: [f32; 2], r: f32, v: f32) {
    let (x0, x1) = (a[0].min(b[0]) - r - 1.0, a[0].max(b[0]) + r + 2.0);
    let (y0, y1) = (a[1].min(b[1]) - r - 1.0, a[1].max(b[1]) + r + 2.0);
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).max(1e-6);
    for y in y0.max(0.0) as u32..(y1.max(0.0) as u32).min(h) {
        for x in x0.max(0.0) as u32..(x1.max(0.0) as u32).min(w) {
            let (px, py) = (x as f32 + 0.5 - a[0], y as f32 + 0.5 - a[1]);
            let t = ((px * dx + py * dy) / len).clamp(0.0, 1.0);
            let d = ((px - t * dx).powi(2) + (py - t * dy).powi(2)).sqrt();
            let k = &mut ink[(y * w + x) as usize];
            *k = k.max((r - d + 0.5).clamp(0.0, 1.0) * v);
        }
    }
}

fn place(fx: &Effects, time_ms: i64, w: u32, h: u32, font: &FontArc) -> Placed {
    let unit = w.min(h) as f32;
    let words = lines(fx, time_ms);
    let big = unit * 0.1 * fx.clock_size;
    let sizes: Vec<f32> = (0..words.len()).map(|i| if i == 0 && fx.clock { big } else if fx.clock { big * fx.date_size } else { unit * 0.038 * fx.clock_size }).collect();
    let widths: Vec<f32> = words
        .iter()
        .zip(&sizes)
        .map(|(s, &z)| walk(font, z, s).1)
        .collect();
    let tall: f32 = sizes.iter().map(|z| z * 1.25).sum();
    let wide = widths.iter().cloned().fold(0.0, f32::max);
    let at = fx.clock_xy.unwrap_or_else(|| spot(fx.clock_at, w, h));
    let (ax, ay) = align(at);
    let (px, py) = (at[0] * w as f32, at[1] * h as f32);
    let top = if ay < 0.0 { py } else { py - tall };
    let moon = fx.moon.then(|| {
        let r = unit * 0.035 * fx.moon_size;
        let (cx, cy) = match fx.moon_xy {
            // With the clock, in the same spot: just above or below the words.
            None if fx.moon_at == fx.clock_at && fx.clock_xy.is_none() && !words.is_empty() => {
                let cx = match ax as i32 {
                    -1 => px + r,
                    1 => px - r,
                    _ => px,
                };
                (cx, if ay < 0.0 { top + tall + r * 1.4 } else { top - r * 1.6 })
            }
            m => {
                let at = m.unwrap_or_else(|| spot(fx.moon_at, w, h));
                let (mx, my) = align(at);
                (at[0] * w as f32 - mx * r, at[1] * h as f32 - my * r)
            }
        };
        (cx, cy, r)
    });
    Placed { words, sizes, widths, px, ax, top, tall, wide, moon }
}

/// Where the clock, the moon and the information are drawn, as left, top, width and height, each 0 to 1 of the picture.
pub fn boxes(fx: &Effects, f: &Facts, w: u32, h: u32) -> [Option<[f32; 4]>; 3] {
    let font = font(&fx.clock_font);
    let p = place(fx, f.time_ms, w, h, &font);
    let (fw, fh) = (w as f32, h as f32);
    let clock = (!p.words.is_empty()).then(|| {
        let left = match p.ax as i32 {
            -1 => p.px,
            1 => p.px - p.wide,
            _ => p.px - p.wide / 2.0,
        };
        [left / fw, p.top / fh, p.wide / fw, p.tall / fh]
    });
    let moon = p.moon.map(|(x, y, r)| [(x - r) / fw, (y - r) / fh, 2.0 * r / fw, 2.0 * r / fh]);
    let info = block(fx, f, w, h, &font).map(|b| [b.left / fw, b.top / fh, b.wide / fw, b.tall / fh]);
    [clock, moon, info]
}

/// The left end of a line `wide` long that hangs from `px`.
fn hang(px: f32, ax: f32, wide: f32) -> f32 {
    match ax as i32 {
        -1 => px,
        1 => px - wide,
        _ => px - wide / 2.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn write(ink: &mut [f32], w: u32, h: u32, font: &FontArc, size: f32, s: &str, left: f32, top: f32) {
    let base = top + font.as_scaled(PxScale::from(size)).ascent();
    for (id, x) in walk(font, size, s).0 {
        let g = id.with_scale_and_position(size, ab_glyph::point(left + x, base));
        let Some(o) = font.outline_glyph(g) else { continue };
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

/// RGBA with colour already multiplied by alpha. A soft shadow keeps it readable.
pub fn draw(fx: &Effects, facts: &Facts, w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let time_ms = facts.time_ms;
    let font = font(&fx.clock_font);
    let mut ink = vec![0f32; (w * h) as usize];
    let unit = w.min(h) as f32;
    let p = place(fx, time_ms, w, h, &font);
    let mut y = p.top;
    for (i, s) in p.words.iter().enumerate() {
        let size = p.sizes[i];
        write(&mut ink, w, h, &font, size, s, hang(p.px, p.ax, p.widths[i]), y);
        y += size * 1.25;
    }
    if let Some(b) = block(fx, facts, w, h, &font) {
        let mut y = b.top;
        for (s, wide) in facts.info.iter().zip(&b.widths) {
            write(&mut ink, w, h, &font, b.size, s, hang(b.left + b.wide * (b.ax + 1.0) / 2.0, b.ax, *wide), y);
            y += b.size * 1.25;
        }
        let pen = (b.size * 0.055).max(0.8);
        if let Some((v, done)) = &facts.sky {
            let (y0, high) = (y + b.size * (CURVE - 0.45), b.size * (CURVE - 0.9));
            let at = |k: f32| {
                let i = (k as usize).min(v.len() - 1);
                let t = k - i as f32;
                let y = v[i] + (v[(i + 1).min(v.len() - 1)] - v[i]) * t;
                [b.left + b.wide * k / (v.len() - 1) as f32, y0 - high * y]
            };
            let now = done * (v.len() - 1) as f32;
            for k in 0..v.len() - 1 {
                stroke(&mut ink, w, h, at(k as f32), at(k as f32 + 1.0), pen, if (k as f32) < now { 1.0 } else { 0.38 });
            }
            let c = at(now);
            stroke(&mut ink, w, h, c, c, pen * 3.2, 1.0);
            y += b.size * CURVE;
        }
        if let Some(done) = facts.progress {
            let m = y + b.size * BAR * 0.6;
            stroke(&mut ink, w, h, [b.left, m], [b.left + b.wide, m], pen, 0.38);
            stroke(&mut ink, w, h, [b.left, m], [b.left + b.wide * done, m], pen * 1.5, 1.0);
        }
    }
    if let Some((cx, cy, r)) = p.moon {
        disc(&mut ink, w, h, cx, cy, r, moon(time_ms));
    }
    let px = shade(&ink, w, h, unit);
    (w, h, px)
}

/// Adds the soft shadow, only around what was drawn.
fn shade(ink: &[f32], w: u32, h: u32, unit: f32) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let radius = (unit * 0.012).max(2.0) as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if ink[y * w + x] > 0.0 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    let mut px = vec![0u8; w * h * 4];
    if x0 > x1 {
        return px;
    }
    let m = radius * 3;
    let (x0, y0, x1, y1) = (x0.saturating_sub(m), y0.saturating_sub(m), (x1 + m).min(w - 1), (y1 + m).min(h - 1));
    let (cw, ch) = (x1 - x0 + 1, y1 - y0 + 1);
    let crop: Vec<f32> = (0..cw * ch).map(|i| ink[(y0 + i / cw) * w + x0 + i % cw]).collect();
    let soft = crate::jpeg::Gray { w: cw, h: ch, px: crop.clone() }.blur(radius);
    for i in 0..cw * ch {
        let (a, s) = (crop[i].clamp(0.0, 1.0), soft.px[i]);
        let alpha = a + (s * 1.2).clamp(0.0, 0.6) * (1.0 - a);
        let c = (a * 255.0) as u8;
        let o = ((y0 + i / cw) * w + x0 + i % cw) * 4;
        px[o..o + 4].copy_from_slice(&[c, c, c, (alpha * 255.0) as u8]);
    }
    px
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

/// A folder and those in it, a few levels down: Linux keeps each family in its own.
fn folders(at: &std::path::Path) -> Vec<std::path::PathBuf> {
    let (mut all, mut from) = (vec![at.to_path_buf()], 0);
    for _ in 0..4 {
        let now = all.len();
        for i in from..now {
            all.extend(std::fs::read_dir(&all[i]).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
        from = now;
    }
    all
}

/// Font files on this computer, by name.
pub fn fonts() -> Vec<(String, String)> {
    let dirs: Vec<std::path::PathBuf> = if cfg!(windows) {
        let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let mut v = vec![std::path::Path::new(&win).join("Fonts")];
        if let Ok(l) = std::env::var("LOCALAPPDATA") {
            v.push(std::path::Path::new(&l).join("Microsoft\\Windows\\Fonts"));
        }
        v
    } else if cfg!(target_os = "macos") {
        vec!["/System/Library/Fonts".into(), "/Library/Fonts".into()]
    } else {
        let mut v: Vec<std::path::PathBuf> = vec!["/system/fonts".into()];
        if let Some(h) = std::env::var_os("HOME") {
            v.extend(folders(&std::path::Path::new(&h).join(".local/share/fonts")));
        }
        v.extend(folders(std::path::Path::new("/usr/share/fonts")));
        v
    };
    let mut v: Vec<(String, String)> = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf")))
        .map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p.to_string_lossy().into_owned()))
        .collect();
    v.sort_by_key(|a| a.0.to_lowercase());
    v.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    v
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
        assert_eq!(key(&Effects::default(), &t.into(), 10, 10), 0);
        assert_eq!(key(&fx, &t.into(), 10, 10), key(&fx, &(t + 30_000).into(), 10, 10));
        assert_ne!(key(&fx, &t.into(), 10, 10), key(&fx, &(t + 60_000).into(), 10, 10));
    }

    #[test]
    fn formats() {
        // Thursday 12 March 2026, 22:04:05.678.
        let t = 1_773_353_045_678;
        assert_eq!(format("HH:mm:ss.SSS", t), "22:04:05.678");
        assert_eq!(format("h:mm a", t), "10:04 pm");
        assert_eq!(format("EEEE d MMM yy", t), "Thursday 12 Mar 26");
        assert_eq!(format("'at' H'h'", t), "at 22h");
        let fx = Effects { clock: true, clock_12h: true, clock_detail: Detail::Seconds, clock_date: false, ..Default::default() };
        assert_eq!(lines(&fx, t), ["10:04:05 pm"]);
        let fx = Effects { clock: true, clock_format: "EEE\nHH.mm".into(), ..Default::default() };
        assert_eq!(lines(&fx, t), ["Thu", "22.04"]);
    }

    #[test]
    fn time_runs_smoothly_between_photos() {
        use crate::catalog::{FileInfo, SetInfo};
        let files = (0..3).map(|i| FileInfo { path: "a.jpg".into(), size: 1, time_ms: i * 10_000, width: 2, height: 1 }).collect();
        let mut p = Project::new(SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files, interval_s: 10.0, is_360: true, fov: 0.0, turned: 0 });
        p.fx.clock_smooth = true;
        assert_eq!(time_at(&p, 0.25), 2_500);
        p.fx.clock_smooth = false;
        assert_eq!(time_at(&p, 0.25), 0);
        p.fx.clock_shift = 60;
        assert_eq!(time_at(&p, 2.0), 20_000 + 3_600_000);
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
        let (w, h, px) = draw(&fx, &1_773_353_040_000.into(), 270, 480);
        let lit: Vec<usize> = (0..(w * h) as usize).filter(|i| px[i * 4] > 200).collect();
        assert!(lit.len() > 300);
        assert!(lit.iter().all(|i| i / w as usize >= 200 && i / (w as usize) < 390));
    }

    #[test]
    fn a_running_clock_stands_still() {
        // Every font of this system, among them ones with a narrow 1.
        let fonts = std::iter::once(String::new()).chain(fonts().into_iter().map(|f| f.1).take(40));
        for path in fonts {
            let f = font(&path);
            let line = |s: &str| walk(&f, 100.0, s);
            let (a, b) = (line("11:11:11.111"), line("20:48:36.950"));
            assert!((a.1 - b.1).abs() < 0.01, "{path}: {} and {}", a.1, b.1);
            // The colons stay where they are too.
            assert!((a.0[2].1 - b.0[2].1).abs() < 0.01 && (a.0[5].1 - b.0[5].1).abs() < 0.01, "{path}");
        }
    }

    #[test]
    fn goes_where_it_is_put() {
        let lit_rows = |fx: &Effects| {
            let (w, h, px) = draw(fx, &1_773_353_040_000.into(), 270, 480);
            let rows: Vec<usize> = (0..(w * h) as usize).filter(|i| px[i * 4] > 200).map(|i| i / w as usize).collect();
            (*rows.iter().min().unwrap(), *rows.iter().max().unwrap())
        };
        let top = Effects { clock: true, clock_at: Corner::TopRight, ..Default::default() };
        assert!(lit_rows(&top).1 < 120);
        let dragged = Effects { clock: true, clock_xy: Some([0.5, 0.5]), ..Default::default() };
        let (a, b) = lit_rows(&dragged);
        assert!(a > 150 && b < 260, "{a} {b}");
        // The moon on its own, at the top while the clock is at the bottom.
        let moon = Effects { clock: true, moon: true, moon_at: Corner::TopLeft, ..Default::default() };
        assert!(lit_rows(&moon).0 < 40);
    }

    #[test]
    fn boxes_cover_what_is_drawn() {
        let mut fx = Effects { clock: true, moon: true, moon_at: Corner::TopRight, clock_xy: Some([0.2, 0.6]), ..Default::default() };
        let (w, h) = (360, 640);
        let [c, m, _] = boxes(&fx, &1_700_000_000_000.into(), w, h);
        let (c, m) = (c.unwrap(), m.unwrap());
        // Hangs from its point: left-aligned, above it because it sits low.
        assert!((c[0] - 0.2).abs() < 1e-4 && (c[1] + c[3] - 0.6).abs() < 1e-4, "{c:?}");
        assert!(c[2] > 0.1 && c[3] > 0.05);
        assert!(m[0] + m[2] <= 1.0 && m[1] >= 0.0 && m[0] > 0.5 && m[1] < 0.2, "{m:?}");
        // Every inked pixel lies in a box, give or take the shadow.
        let (_, _, px) = draw(&fx, &1_700_000_000_000.into(), w, h);
        let inside = |b: [f32; 4], x: f32, y: f32| x >= b[0] - 0.02 && x <= b[0] + b[2] + 0.02 && y >= b[1] - 0.02 && y <= b[1] + b[3] + 0.02;
        for (i, a) in px.chunks(4).enumerate() {
            if a[0] > 200 {
                let (x, y) = ((i as u32 % w) as f32 / w as f32, (i as u32 / w) as f32 / h as f32);
                assert!(inside(c, x, y) || inside(m, x, y), "ink at {x},{y} outside {c:?} {m:?}");
            }
        }
        // Bigger clock, bigger box.
        fx.clock_size = 2.0;
        assert!(boxes(&fx, &1_700_000_000_000.into(), w, h)[0].unwrap()[2] > c[2] * 1.8);
    }

    #[test]
    fn tells_what_the_photos_say() {

        let files = (0..11).map(|i| crate::catalog::FileInfo { path: format!("none{i}.jpg").into(), size: 1, time_ms: 1_775_169_092_000 + i * 60_000, width: 2, height: 1 }).collect();
        let set = crate::catalog::SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files, interval_s: 60.0, is_360: true, fov: 0.0, turned: 0 };
        let mut p = Project::new(set);
        p.fx.info = vec![Info::Camera, Info::Photo, Info::Elapsed, Info::Speed, Info::Progress, Info::Aurora, Info::Sun, Info::Moon];
        let mut a = crate::ingest::Analysis::default();
        a.stats = (0..11).map(|i| crate::analyze::FrameStats { sky: 1.0 + i as f32, ..Default::default() }).collect();
        let f = facts(&p, &a, 2.0, 5.0);
        // Without a place there is no sun, and photos that say nothing are not made up.
        assert_eq!(f.info, ["Photo 6 of 11", "5 min 00 s passed", "300x speed"]);
        assert_eq!(f.progress, Some(0.5));
        assert_eq!((f.sky.as_ref().unwrap().0[0], f.sky.as_ref().unwrap().0[10]), (0.0, 1.0));
        p.fx.spot = Some([69.65, 18.96]);
        p.fx.spot_zone = 2.0;
        let f = facts(&p, &a, 2.0, 5.0);
        assert!(f.info.iter().any(|l| l.contains("sun")) && f.info.iter().any(|l| l.starts_with("Moon ")), "{:?}", f.info);
        // All of it lies in its box, on every shape.
        for (w, h) in [(360, 640), (640, 360)] {
            for at in [Corner::TopLeft, Corner::BottomRight, Corner::TopMiddle] {
                p.fx.info_at = at;
                let b = boxes(&p.fx, &f, w, h)[2].unwrap();
                assert!(b[0] >= 0.0 && b[1] >= 0.0 && b[0] + b[2] <= 1.001 && b[1] + b[3] <= 1.001, "{at:?} {b:?}");
                let (_, _, px) = draw(&p.fx, &f, w, h);
                let mut n = 0;
                for (i, c) in px.chunks(4).enumerate() {
                    if c[0] > 200 {
                        let (x, y) = ((i as u32 % w) as f32 / w as f32, (i as u32 / w) as f32 / h as f32);
                        assert!(x >= b[0] - 0.02 && x <= b[0] + b[2] + 0.02 && y >= b[1] - 0.02 && y <= b[1] + b[3] + 0.02, "ink at {x},{y} outside {b:?}");
                        n += 1;
                    }
                }
                assert!(n > 200);
            }
        }
        assert_eq!((shutter(7.0), shutter(0.5), shutter(0.004)), ("7 s".into(), "0.5 s".into(), "1/250 s".into()));
    }
}
