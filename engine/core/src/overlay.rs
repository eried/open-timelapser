//! The clock, place name and moon drawn over the video.
//!
//! The clock reads the time each photo was taken, as the camera wrote it (its own local time),
//! moved by `clock_shift` minutes. Between photos it can run smoothly.

use crate::project::{Corner, Detail, Effects, Info, Project};
use ab_glyph::{Font, FontArc, GlyphId, OutlinedGlyph, PxScale, ScaleFont};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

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
    let phase = if fx.moon { ((moon(time_ms) * 200.0) as i32, south(fx)) } else { (-1, false) };
    let layout = format!("{:?}", (fx.clock_at, fx.clock_xy, fx.clock_size, fx.date_size, fx.moon_at, fx.moon_xy, fx.moon_size, &fx.clock_font, fx.moon));
    let steps = |v: f32| (v * 600.0) as u32;
    let said = format!("{:?}", (&f.info, f.progress.map(steps), f.sky.as_ref().map(|s| steps(s.1)), &fx.info, fx.info_at, fx.info_xy, fx.info_size));
    crate::render::shot::hash(&(lines(fx, time_ms), phase, w, h, layout, said))
}

/// Kept between pictures. A crash while it was held did it no harm.
fn kept<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The font chosen, or the one built in.
fn font(path: &str) -> FontArc {
    static LAST: Mutex<Option<(String, FontArc)>> = Mutex::new(None);
    let built_in = || FontArc::try_from_slice(FONT).unwrap();
    if path.is_empty() {
        return built_in();
    }
    let mut last = kept(&LAST);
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

/// A letter as one font has it, and how large it is drawn.
struct Letter {
    font: FontArc,
    id: GlyphId,
    scale: PxScale,
}

/// Where each letter goes from the start of a line, and how wide the line is. All digits take the
/// room of the widest one, whatever the font, so a running clock stands still.
fn walk(font: &FontArc, size: f32, s: &str) -> (Vec<(Letter, f32)>, f32) {
    walk_with(font, size, s, &stand_ins)
}

/// `others` gives fonts for the letters this one lacks.
fn walk_with(font: &FontArc, size: f32, s: &str, others: &dyn Fn(&str) -> HashMap<char, FontArc>) -> (Vec<(Letter, f32)>, f32) {
    let s = laid(s);
    let scale = PxScale::from(size);
    let f = font.as_scaled(scale);
    let cell = ('0'..='9').map(|c| f.h_advance(f.glyph_id(c))).fold(0.0, f32::max);
    // Marks that only say how others are to be written, such as between emoji.
    let shown = |c: &char| !c.is_control() && !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{fe00}'..='\u{fe0f}');
    let lacking: String = s.chars().filter(|c| shown(c) && f.glyph_id(*c).0 == 0).collect();
    let others = if lacking.is_empty() { HashMap::new() } else { others(&lacking) };
    // Fonts leave more or less room above and below their letters, but these are to be of one size.
    let em = |f: &FontArc| f.height_unscaled() / f.units_per_em().unwrap_or(1000.0);
    let (mut out, mut x, mut last) = (vec![], 0.0, None);
    for c in s.chars().filter(shown) {
        if let Some(o) = others.get(&c) {
            let scale = PxScale::from(size * em(o) / em(font));
            let id = o.glyph_id(c);
            let own = o.as_scaled(scale).h_advance(id);
            out.push((Letter { font: o.clone(), id, scale }, x));
            x += own;
            last = None;
            continue;
        }
        let id = f.glyph_id(c);
        let own = f.h_advance(id);
        let letter = Letter { font: font.clone(), id, scale };
        if c.is_ascii_digit() {
            out.push((letter, x + (cell - own) / 2.0));
            x += cell;
            last = None;
        } else {
            x += last.map_or(0.0, |l| f.kern(l, id));
            out.push((letter, x));
            x += own;
            last = Some(id);
        }
    }
    (out, x)
}

/// A line as its letters stand from left to right. Arabic and Hebrew run the other way, and Arabic
/// letters join.
fn laid(s: &str) -> String {
    let far = |c: char| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}');
    if !s.chars().any(far) {
        return s.into();
    }
    // Without the small signs above and below letters, as names mostly are.
    let sign = |c: &char| matches!(c, '\u{591}'..='\u{5c7}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}');
    let c = joined(&s.chars().filter(|c| !sign(c)).collect::<Vec<_>>());
    let line = c.iter().find(|c| c.is_alphabetic()).is_some_and(|c| far(*c));
    let own = |c: &char| if far(*c) { Some(true) } else { c.is_alphanumeric().then_some(false) };
    let mut runs: Vec<(bool, Vec<char>)> = vec![];
    for i in 0..c.len() {
        // A space or a comma goes with its neighbours where they agree, and with the line elsewhere.
        let around = || {
            let before = c[..i].iter().rev().find_map(own).unwrap_or(line);
            if c[i..].iter().find_map(own).unwrap_or(line) == before { before } else { line }
        };
        let way = own(&c[i]).unwrap_or_else(around);
        match runs.last_mut() {
            Some(r) if r.0 == way => r.1.push(c[i]),
            _ => runs.push((way, vec![c[i]])),
        }
    }
    if line {
        runs.reverse();
    }
    let turned = |c: char| "()[]{}<>«»".chars().zip(")(][}{><»«".chars()).find(|p| p.0 == c).map_or(c, |p| p.1);
    runs.into_iter().flat_map(|(way, r)| if way { r.into_iter().rev().map(turned).collect::<Vec<char>>() } else { r }).collect()
}

/// Arabic letters as they look alone, at the end, at the start and in the middle of a word.
fn joined(c: &[char]) -> Vec<char> {
    // The first of its forms, and how many there are. Those with two don't reach on to the next.
    let forms = |c: char| -> Option<(u32, u32)> {
        const BASE: [(u32, u32, &[u32]); 2] = [(0x621, 0xfe80, &[1, 2, 2, 2, 2, 4, 2, 4, 2, 4, 4, 4, 4, 4, 2, 2, 2, 2, 4, 4, 4, 4, 4, 4, 4, 4]), (0x641, 0xfed1, &[4, 4, 4, 4, 4, 4, 4, 2, 2, 4])];
        // Persian and Urdu.
        const MORE: [(u32, u32, u32); 13] = [(0x67e, 0xfb56, 4), (0x686, 0xfb7a, 4), (0x698, 0xfb8a, 2), (0x6a9, 0xfb8e, 4), (0x6af, 0xfb92, 4), (0x6cc, 0xfbfc, 4), (0x679, 0xfb66, 4), (0x688, 0xfb88, 2), (0x691, 0xfb8c, 2), (0x6ba, 0xfb9e, 2), (0x6be, 0xfbaa, 4), (0x6c1, 0xfba6, 4), (0x6d2, 0xfbae, 2)];
        let c = c as u32;
        let base = BASE.iter().find_map(|(from, first, n)| {
            let k = c.checked_sub(*from)? as usize;
            Some((first + n.get(..k)?.iter().sum::<u32>(), *n.get(k)?))
        });
        base.or_else(|| MORE.iter().find(|m| m.0 == c).map(|m| (m.1, m.2)))
    };
    let reaches = |c: Option<&char>, most: u32| c.is_some_and(|c| *c == '\u{640}' || forms(*c).is_some_and(|f| f.1 >= most));
    let mut out = Vec::with_capacity(c.len());
    let mut i = 0;
    while i < c.len() {
        let before = i > 0 && reaches(c.get(i - 1), 4) && reaches(c.get(i), 2);
        // Lam and alef are one sign.
        let two = match (c[i], c.get(i + 1)) {
            ('\u{644}', Some('\u{622}')) => Some(0xfef5),
            ('\u{644}', Some('\u{623}')) => Some(0xfef7),
            ('\u{644}', Some('\u{625}')) => Some(0xfef9),
            ('\u{644}', Some('\u{627}')) => Some(0xfefb),
            _ => None,
        };
        let after = two.is_none() && reaches(c.get(i), 4) && reaches(c.get(i + 1), 2);
        let sign = two.or(forms(c[i]).map(|f| f.0)).and_then(|f| char::from_u32(f + before as u32 + 2 * after as u32));
        out.push(sign.unwrap_or(c[i]));
        i += 1 + two.is_some() as usize;
    }
    out
}

/// Fonts that write many scripts well, by the names of their files. The others are asked after them.
const WIDE: [&str; 17] = [
    "Arial Unicode.ttf", "segoeui.ttf", "YuGothM.ttc", "msgothic.ttc", "msyh.ttc", "malgun.ttf", "msjh.ttc", "Nirmala.ttc", "Nirmala.ttf", "LeelawUI.ttf", "PingFang.ttc", "AppleSDGothicNeo.ttc",
    "NotoSans-Regular.ttf", "DejaVuSans.ttf", "NotoSansCJK-Regular.ttc", "Roboto-Regular.ttf", "DroidSansFallbackFull.ttf",
];

/// Fonts of this computer for letters the chosen one lacks: the same for all of them where one has
/// them all, or else the first that has each.
fn stand_ins(lacking: &str) -> HashMap<char, FontArc> {
    #[derive(Default)]
    struct Known {
        asked: HashMap<String, HashMap<char, FontArc>>,
        open: Vec<(PathBuf, FontArc)>,
    }
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let mut g = kept(&KNOWN);
    let known = g.get_or_insert_with(Default::default);
    if let Some(k) = known.asked.get(lacking) {
        return k.clone();
    }
    // Large fonts take tens of megabytes each, and a name being typed asks once for every letter.
    if known.asked.len() > 50 || known.open.len() > 5 {
        *known = Default::default();
    }
    let mut want: Vec<char> = lacking.chars().collect();
    want.sort_unstable();
    want.dedup();
    let mut paths = files();
    // Those in use come first, so words don't change their looks while they are typed.
    let rank = |p: &PathBuf| {
        let name = p.file_name().unwrap_or_default();
        let wide = WIDE.iter().position(|w| name.eq_ignore_ascii_case(w)).unwrap_or(WIDE.len());
        (known.open.iter().position(|o| o.0 == *p).unwrap_or(usize::MAX), wide)
    };
    paths.sort_by_cached_key(rank);
    let mut found: HashMap<char, PathBuf> = HashMap::new();
    for p in paths {
        let has = letters(&p, &want);
        if has.len() == want.len() {
            found = want.iter().map(|c| (*c, p.clone())).collect();
            break;
        }
        for c in has {
            found.entry(c).or_insert(p.clone());
        }
    }
    let mut out = HashMap::new();
    for (c, p) in found {
        let open = known.open.iter().find(|o| o.0 == p).map(|o| o.1.clone());
        let Some(f) = open.or_else(|| FontArc::try_from_vec(std::fs::read(&p).ok()?).ok()) else { continue };
        if !known.open.iter().any(|o| o.0 == p) {
            known.open.push((p, f.clone()));
        }
        if f.glyph_id(c).0 != 0 {
            out.insert(c, f);
        }
    }
    known.asked.insert(lacking.into(), out.clone());
    out
}

/// One table of a font file, or of the first font in a file of several. Whole files can be large,
/// and there are hundreds of them.
fn table(at: &Path, tag: &[u8; 4]) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(at).ok()?;
    let mut read = |from: u64, n: usize| {
        let mut b = vec![0; n];
        f.seek(SeekFrom::Start(from)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let word = |b: &[u8], k: usize| u32::from_be_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
    let mut head = read(0, 16)?;
    let mut from = 0;
    if head.starts_with(b"ttcf") {
        from = word(&head, 12) as u64;
        head = read(from, 16)?;
    }
    let list = read(from + 12, u16::from_be_bytes([head[4], head[5]]) as usize * 16)?;
    let t = list.chunks_exact(16).find(|t| t.starts_with(tag))?;
    let long = word(t, 12) as usize;
    (long < 8 << 20).then(|| read(word(t, 8) as u64, long))?
}

/// Which of these letters a font file has.
fn letters(at: &Path, want: &[char]) -> Vec<char> {
    let Some(b) = table(at, b"cmap") else { return vec![] };
    let Some(t) = ttf_parser::cmap::Table::parse(&b) else { return vec![] };
    let has = |c: &&char| t.subtables.into_iter().any(|s| s.is_unicode() && s.glyph_index(**c as u32).is_some_and(|g| g.0 != 0));
    want.iter().filter(has).copied().collect()
}

/// What a font file calls itself, such as Segoe UI Semibold.
fn name(at: &Path) -> Option<String> {
    let b = table(at, b"name")?;
    let full: Vec<_> = ttf_parser::name::Table::parse(&b)?.names.into_iter().filter(|n| n.name_id == ttf_parser::name_id::FULL_NAME).collect();
    // In English where it says so, and on old Macs' fonts in plain letters only.
    let english = full.iter().find(|n| n.is_unicode() && n.language().primary_language() == "English").and_then(|n| n.to_string());
    let any = || full.iter().find_map(|n| n.to_string());
    let plain = || full.iter().find(|n| n.platform_id == ttf_parser::PlatformId::Macintosh && n.name.is_ascii()).map(|n| String::from_utf8_lossy(n.name).into_owned());
    english.or_else(any).or_else(plain).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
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
            // With the clock, wherever that is: just above or below the words.
            None if fx.moon_at == fx.clock_at && !words.is_empty() => {
                let cx = match ax as i32 {
                    -1 => px + r,
                    1 => px - r,
                    _ => px,
                };
                let cy = if ay < 0.0 { top + tall + r * 1.4 } else { top - r * 1.6 };
                (cx, cy.min(h as f32 - r).max(r))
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

/// Something drawn, in pixels of the picture.
enum Mark {
    Letter(OutlinedGlyph),
    /// A stretch of a line with round ends, `r` to each side, as strong as `v`. Of no length it is a dot.
    Line { a: [f32; 2], b: [f32; 2], r: f32, v: f32 },
    Moon { x: f32, y: f32, r: f32, phase: f32, south: bool },
}

impl Mark {
    /// Left, top, right and bottom of where it leaves ink.
    fn bounds(&self) -> [i32; 4] {
        let around = |x0: f32, y0: f32, x1: f32, y1: f32| [x0.floor() as i32 - 1, y0.floor() as i32 - 1, x1.ceil() as i32 + 1, y1.ceil() as i32 + 1];
        match self {
            Mark::Letter(o) => {
                let b = o.px_bounds();
                [b.min.x as i32, b.min.y as i32, b.max.x as i32, b.max.y as i32]
            }
            Mark::Line { a, b, r, .. } => around(a[0].min(b[0]) - r, a[1].min(b[1]) - r, a[0].max(b[0]) + r, a[1].max(b[1]) + r),
            Mark::Moon { x, y, r, .. } => around(x - r, y - r, x + r, y + r),
        }
    }

    fn draw(&self, ink: &mut Ink) {
        let at = self.bounds();
        match *self {
            Mark::Letter(ref o) => o.draw(|x, y, a| ink.add(at[0] + x as i32, at[1] + y as i32, a)),
            Mark::Line { a, b, r, v } => {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = (dx * dx + dy * dy).max(1e-6);
                ink.fill(at, |x, y| {
                    let (px, py) = (x + 0.5 - a[0], y + 0.5 - a[1]);
                    let t = ((px * dx + py * dy) / len).clamp(0.0, 1.0);
                    let d = ((px - t * dx).powi(2) + (py - t * dy).powi(2)).sqrt();
                    (r - d + 0.5).clamp(0.0, 1.0) * v
                });
            }
            Mark::Moon { x: cx, y: cy, r, phase, south } => {
                let c = (phase * std::f32::consts::TAU).cos();
                ink.fill(at, |x, y| {
                    let (dx, dy) = (x - cx, y - cy);
                    let edge = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                    let half = (r * r - dy * dy).max(0.0).sqrt();
                    // Lit from the right while growing and from the left while shrinking, and the
                    // other way round where people stand on the other side of the world.
                    let side = if (phase < 0.5) != south { dx } else { -dx };
                    let lit = (side - half * c + 0.5).clamp(0.0, 1.0);
                    edge * (0.18 + 0.82 * lit)
                });
            }
        }
    }
}

/// Ink on a part of the picture, which may reach past its sides.
struct Ink {
    x: i32,
    y: i32,
    w: i32,
    v: Vec<f32>,
}

impl Ink {
    fn add(&mut self, x: i32, y: i32, v: f32) {
        let (x, y) = (x - self.x, y - self.y);
        if x >= 0 && y >= 0 && x < self.w {
            if let Some(k) = self.v.get_mut((y * self.w + x) as usize) {
                *k = k.max(v);
            }
        }
    }
    fn fill(&mut self, at: [i32; 4], f: impl Fn(f32, f32) -> f32) {
        let end = self.y + self.v.len() as i32 / self.w;
        for y in at[1].max(self.y)..at[3].min(end) {
            for x in at[0].max(self.x)..at[2].min(self.x + self.w) {
                self.add(x, y, f(x as f32, y as f32));
            }
        }
    }
}

fn write(to: &mut Vec<Mark>, font: &FontArc, size: f32, s: &str, left: f32, top: f32) {
    let base = top + font.as_scaled(PxScale::from(size)).ascent();
    for (l, x) in walk(font, size, s).0 {
        let g = l.id.with_scale_and_position(l.scale, ab_glyph::point(left + x, base));
        to.extend(l.font.outline_glyph(g).map(Mark::Letter));
    }
}

/// Seen from south of the equator, as far as is known.
fn south(fx: &Effects) -> bool {
    fx.spot.is_some_and(|s| s[0] < 0.0)
}

/// All there is to draw: the words of the clock, the information, and the moon.
fn marks(fx: &Effects, facts: &Facts, w: u32, h: u32) -> [Vec<Mark>; 3] {
    let time_ms = facts.time_ms;
    let font = font(&fx.clock_font);
    let (mut clock, mut info) = (vec![], vec![]);
    let p = place(fx, time_ms, w, h, &font);
    let mut y = p.top;
    for (i, s) in p.words.iter().enumerate() {
        let size = p.sizes[i];
        write(&mut clock, &font, size, s, hang(p.px, p.ax, p.widths[i]), y);
        y += size * 1.25;
    }
    if let Some(b) = block(fx, facts, w, h, &font) {
        let mut stroke = |a, b, r, v| info.push(Mark::Line { a, b, r, v });
        let mut y = b.top + b.size * 1.25 * facts.info.len() as f32;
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
                stroke(at(k as f32), at(k as f32 + 1.0), pen, if (k as f32) < now { 1.0 } else { 0.38 });
            }
            let c = at(now);
            stroke(c, c, pen * 3.2, 1.0);
            y += b.size * CURVE;
        }
        if let Some(done) = facts.progress {
            let m = y + b.size * BAR * 0.6;
            stroke([b.left, m], [b.left + b.wide, m], pen, 0.38);
            stroke([b.left, m], [b.left + b.wide * done, m], pen * 1.5, 1.0);
        }
        let mut y = b.top;
        for (s, wide) in facts.info.iter().zip(&b.widths) {
            write(&mut info, &font, b.size, s, hang(b.left + b.wide * (b.ax + 1.0) / 2.0, b.ax, *wide), y);
            y += b.size * 1.25;
        }
    }
    let moon = p.moon.map(|(x, y, r)| Mark::Moon { x, y, r, phase: moon(time_ms), south: south(fx) });
    [clock, info, moon.into_iter().collect()]
}

/// A part of the picture with something on it: RGBA with colour already multiplied by alpha.
pub struct Piece {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// What lies over a picture of `w` by `h`. Between the pieces it is clear.
pub struct Drawn {
    pub w: u32,
    pub h: u32,
    pub pieces: Vec<Piece>,
}

impl From<(u32, u32, Vec<u8>)> for Drawn {
    fn from((w, h, px): (u32, u32, Vec<u8>)) -> Drawn {
        Drawn { w, h, pieces: vec![Piece { x: 0, y: 0, w, h, px }] }
    }
}

/// How soft the shadow is, in pixels. It reaches twice as far.
fn softness(w: u32, h: u32) -> i32 {
    (w.min(h) as f32 * 0.012).max(2.0) as i32
}

/// Draws the overlay. Only where something is, as a large picture is long in the making and a clock
/// may change with every one.
pub fn draw(fx: &Effects, facts: &Facts, w: u32, h: u32) -> Drawn {
    let m = softness(w, h) * 3;
    let mut parts: Vec<([i32; 4], Vec<Mark>)> = vec![];
    for marks in marks(fx, facts, w, h) {
        let all = marks.iter().map(Mark::bounds).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        let Some(b) = all else { continue };
        // With the shadow, which may fall into the picture from just outside.
        let mut part = ([b[0].max(0) - m, b[1].max(0) - m, b[2].min(w as i32) + m, b[3].min(h as i32) + m], marks);
        // Shadows that meet belong together.
        while let Some(k) = parts.iter().position(|(o, _)| part.0[0] < o[2] && o[0] < part.0[2] && part.0[1] < o[3] && o[1] < part.0[3]) {
            let (o, more) = parts.swap_remove(k);
            part.0 = [part.0[0].min(o[0]), part.0[1].min(o[1]), part.0[2].max(o[2]), part.0[3].max(o[3])];
            part.1.extend(more);
        }
        parts.push(part);
    }
    Drawn { w, h, pieces: parts.iter().filter_map(|(at, marks)| piece(*at, marks, w, h)).collect() }
}

/// One part of the picture, with a soft shadow that keeps it readable.
fn piece(at: [i32; 4], marks: &[Mark], w: u32, h: u32) -> Option<Piece> {
    let (x0, y0, x1, y1) = (at[0].max(0), at[1].max(0), at[2].min(w as i32), at[3].min(h as i32));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let wide = at[2] - at[0];
    let mut ink = Ink { x: at[0], y: at[1], w: wide, v: vec![0.0; (wide * (at[3] - at[1])) as usize] };
    marks.iter().for_each(|m| m.draw(&mut ink));
    let soft = crate::jpeg::Gray { w: wide as usize, h: (at[3] - at[1]) as usize, px: ink.v.clone() }.blur(softness(w, h) as usize);
    let mut px = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for y in y0 - at[1]..y1 - at[1] {
        for i in (y * wide + x0 - at[0])..(y * wide + x1 - at[0]) {
            let (a, s) = (ink.v[i as usize].clamp(0.0, 1.0), soft.px[i as usize]);
            let alpha = a + (s * 1.2).clamp(0.0, 0.6) * (1.0 - a);
            let c = (a * 255.0) as u8;
            px.extend([c, c, c, (alpha * 255.0) as u8]);
        }
    }
    Some(Piece { x: x0 as u32, y: y0 as u32, w: (x1 - x0) as u32, h: (y1 - y0) as u32, px })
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

/// Every font file here, the system's and the user's own.
fn files() -> Vec<PathBuf> {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = |d: &str| var("HOME").map_or(vec![], |h| folders(&h.join(d)));
    let all = |d: &str| folders(Path::new(d));
    let dirs = if cfg!(windows) {
        let own = var("LOCALAPPDATA").map(|l| l.join("Microsoft\\Windows\\Fonts"));
        [var("WINDIR").unwrap_or("C:\\Windows".into()).join("Fonts")].into_iter().chain(own).collect()
    } else if cfg!(target_os = "macos") {
        [home("Library/Fonts"), all("/Library/Fonts"), all("/System/Library/Fonts")].concat()
    } else {
        [all("/system/fonts"), home(".local/share/fonts"), home(".fonts"), all("/usr/local/share/fonts"), all("/usr/share/fonts")].concat()
    };
    let font = |p: &PathBuf| p.extension().is_some_and(|e| ["ttf", "otf", "ttc"].iter().any(|k| e.eq_ignore_ascii_case(k)));
    dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()).filter(font).collect()
}

/// Fonts on this computer, by what they call themselves, and their files.
pub fn fonts() -> Vec<(String, String)> {
    static NAMES: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);
    let mut g = kept(&NAMES);
    let names = g.get_or_insert_with(HashMap::new);
    let files = files();
    let new: Vec<&PathBuf> = files.iter().filter(|f| !names.contains_key(*f)).collect();
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    // Some hundred files, most of them small, are read quickest a few at a time.
    let read: Vec<(PathBuf, String)> = std::thread::scope(|s| {
        let work: Vec<_> = new.chunks(new.len().div_ceil(8).max(1)).map(|c| s.spawn(move || c.iter().map(|p| (p.to_path_buf(), name(p).unwrap_or_else(|| stem(p)))).collect::<Vec<_>>())).collect();
        work.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    names.extend(read);
    // Macs mark those that are only for the system with a dot.
    let mut v: Vec<(String, String)> = files.iter().filter_map(|f| Some((names.get(f)?.clone(), f.to_string_lossy().into_owned()))).filter(|f| !f.0.starts_with('.')).collect();
    v.sort_by_key(|a| a.0.to_lowercase());
    v.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole picture with what is drawn over it.
    fn draw(fx: &Effects, f: &Facts, w: u32, h: u32) -> (u32, u32, Vec<u8>) {
        let d = super::draw(fx, f, w, h);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for p in &d.pieces {
            for (y, line) in p.px.chunks_exact(p.w as usize * 4).enumerate() {
                let at = ((p.y as usize + y) * w as usize + p.x as usize) * 4;
                px[at..at + line.len()].copy_from_slice(line);
            }
        }
        (d.w, d.h, px)
    }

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
        let mut p = Project::new(SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files, interval_s: 10.0, is_360: true, fov: 0.0 });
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
        let set = crate::catalog::SetInfo { id: "t".into(), camera: "c".into(), stamp: "s".into(), files, interval_s: 60.0, is_360: true, fov: 0.0 };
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

    /// How much is drawn at each place, 0 to 255.
    fn ink(fx: &Effects, time_ms: i64, w: u32, h: u32) -> Vec<u8> {
        draw(fx, &time_ms.into(), w, h).2.chunks(4).map(|c| c[0]).collect()
    }

    #[test]
    fn letters_of_other_scripts_are_not_all_the_same_box() {
        let word = |s: &str| ink(&Effects { place: s.into(), clock_size: 4.0, clock_at: Corner::TopLeft, ..Default::default() }, 0, 400, 300);
        // Greek, Russian, Japanese, Chinese and Korean. Windows and Macs can write them all.
        let far: Vec<&str> = ["Ψ", "Ж", "山", "长", "산"].into_iter().filter(|s| cfg!(any(windows, target_os = "macos")) || !stand_ins(s).is_empty()).collect();
        let all: Vec<Vec<u8>> = far.iter().map(|s| word(s)).collect();
        for i in 0..all.len() {
            assert!(all[i].iter().any(|v| *v > 200), "{} is written", far[i]);
            for j in 0..i {
                assert!(all[i] != all[j], "{} looks like {}", far[i], far[j]);
            }
        }
    }

    #[test]
    fn the_moon_is_lit_from_the_other_side_in_the_south() {
        // Two days after a new moon and two days before the next, seen from both halves of the world.
        for (t, right_in_the_north) in [(1_774_056_180_000i64, true), (1_776_260_000_000, false)] {
            let side = |spot: Option<[f32; 2]>| {
                let fx = Effects { moon: true, moon_xy: Some([0.5, 0.5]), moon_size: 5.0, spot, ..Default::default() };
                let v = ink(&fx, t, 200, 200);
                let half = |right: bool| (0..200 * 200).filter(|i| (i % 200 >= 100) == right).map(|i| v[i] as u32).sum::<u32>();
                half(true) > half(false)
            };
            assert_eq!((side(Some([45.0, 170.0])), side(None)), (right_in_the_north, right_in_the_north));
            assert_eq!(side(Some([-45.0, 170.0])), !right_in_the_north);
        }
        // The place may be given while the moon is already there.
        let at = |spot| key(&Effects { moon: true, spot, ..Default::default() }, &0.into(), 100, 100);
        assert_ne!(at(Some([45.0, 0.0])), at(Some([-45.0, 0.0])));
    }

    #[test]
    fn words_at_the_side_cast_no_shadow_at_their_other_end() {
        let (w, h) = (1080usize, 600usize);
        for at in [[0.0, 0.5], [1.0, 0.5], [0.5, 0.0], [0.5, 1.0]] {
            let fx = Effects { place: "Here".into(), clock_size: 3.0, clock_xy: Some(at), ..Default::default() };
            let (_, _, px) = draw(&fx, &0.into(), w as u32, h as u32);
            let lit: Vec<(usize, usize)> = (0..w * h).filter(|i| px[i * 4] > 0).map(|i| (i % w, i / w)).collect();
            let (l, r) = (lit.iter().map(|p| p.0).min().unwrap(), lit.iter().map(|p| p.0).max().unwrap());
            let (t, b) = (lit.iter().map(|p| p.1).min().unwrap(), lit.iter().map(|p| p.1).max().unwrap());
            // The shadow is soft: farther than twice its width from the words there is none of it.
            let far = 2 * (600.0f32 * 0.012) as usize + 1;
            let stray = (0..w * h).filter(|i| px[i * 4 + 3] > 0).find(|i| i % w + far < l || i % w > r + far || i / w + far < t || i / w > b + far);
            assert!(stray.is_none(), "{at:?}: a shadow at {:?}, words from {l},{t} to {r},{b}", stray.map(|i| (i % w, i / w)));
        }
    }

    #[test]
    fn the_moon_goes_along_when_the_clock_is_dragged() {
        for (xy, corner) in [([0.5, 0.5], Corner::BottomLeft), ([0.1, 0.3], Corner::TopRight), ([0.9, 0.98], Corner::TopLeft)] {
            let mut fx = Effects { clock: true, moon: true, clock_at: corner, moon_at: corner, clock_xy: Some(xy), ..Default::default() };
            let [c, m, _] = boxes(&fx, &1_773_353_040_000.into(), 360, 640);
            let (c, m) = (c.unwrap(), m.unwrap());
            // One right above or below the other.
            let gap = (m[1] - (c[1] + c[3])).max(c[1] - (m[1] + m[3]));
            assert!(gap.abs() < 0.03 && m[0] >= c[0] - 0.05 && m[0] + m[2] <= c[0] + c[2] + 0.05, "{xy:?}: clock {c:?}, moon {m:?}");
            assert!(m[1] >= 0.0 && m[1] + m[3] <= 1.0, "{m:?}");
            // Put elsewhere by hand, it goes there.
            fx.moon_xy = Some([0.5, 0.1]);
            assert!(boxes(&fx, &1_773_353_040_000.into(), 360, 640)[1].unwrap()[1] < 0.15);
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn fonts_are_listed_by_the_names_people_know() {
        let begun = std::time::Instant::now();
        let all = fonts();
        eprintln!("{} fonts in {:?}", all.len(), begun.elapsed());
        let has = |n: &str| all.iter().any(|f| f.0 == n);
        assert!(has("Arial") && has("Arial Bold") && has("Georgia"), "{:?}", all.iter().map(|f| &f.0).take(40).collect::<Vec<_>>());
        // Files that hold several fonts are read too: most Japanese, Chinese and Korean ones are such.
        let many = all.iter().find(|f| f.1.to_lowercase().ends_with(".ttc")).expect("a file with several fonts");
        assert!(font(&many.1).glyph_count() != font("").glyph_count(), "{many:?}");
        let begun = std::time::Instant::now();
        assert_eq!(fonts(), all);
        eprintln!("and again in {:?}", begun.elapsed());
    }

    /// A font with one letter, a box, that calls itself `name`. As a file of several, it is the first in there.
    fn toy(letter: char, name: &str, several: bool) -> Vec<u8> {
        let short = |v: &[i32]| v.iter().flat_map(|v| (*v as i16).to_be_bytes()).collect::<Vec<u8>>();
        let long = |v: &[u32]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let text: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        // From 100 to 700 across and up to 700, of 1000 to the em.
        let shape = [short(&[1, 100, 0, 700, 700, 3, 0]), vec![1; 4], short(&[100, 0, 600, 0, 0, 700, 0, -700]), vec![0; 2]].concat();
        let tables: [(&[u8; 4], Vec<u8>); 8] = [
            (b"cmap", [short(&[0, 1, 3, 10, 0, 12, 12, 0]), long(&[28, 0, 1, letter as u32, letter as u32, 1])].concat()),
            (b"glyf", shape.clone()),
            (b"head", [long(&[0x10000, 0x10000, 0, 0x5F0F_3CF5]), short(&[0, 1000]), vec![0; 16], short(&[0, 0, 1000, 800, 0, 8, 2, 0, 0])].concat()),
            (b"hhea", [long(&[0x10000]), short(&[800, -200, 0, 1000, 0, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, 2])].concat()),
            (b"hmtx", short(&[500, 0, 800, 100])),
            (b"loca", short(&[0, 0, shape.len() as i32 / 2])),
            (b"maxp", [long(&[0x5000]), short(&[2])].concat()),
            (b"name", [short(&[0, 1, 18, 3, 1, 0x409, 4, text.len() as i32, 0]), text].concat()),
        ];
        let mut out = if several { [b"ttcf".to_vec(), long(&[0x10000, 1, 16])].concat() } else { vec![] };
        out.extend([long(&[0x10000]), short(&[8, 128, 3, 0])].concat());
        let mut at = out.len() + 8 * 16;
        for (tag, t) in &tables {
            out.extend([tag.to_vec(), long(&[0, at as u32, t.len() as u32])].concat());
            at += t.len().next_multiple_of(4);
        }
        for (_, mut t) in tables {
            t.resize(t.len().next_multiple_of(4), 0);
            out.extend(t);
        }
        out
    }

    #[test]
    fn a_letter_the_font_lacks_comes_from_another_one() {
        let other = FontArc::try_from_vec(toy('\u{e000}', "Toy", false)).unwrap();
        let asked = std::cell::RefCell::new(String::new());
        let others = |s: &str| {
            asked.borrow_mut().push_str(s);
            HashMap::from([('\u{e000}', other.clone())])
        };
        let main = font("");
        let (l, wide) = walk_with(&main, 100.0, "A\u{e000}\u{200d} 1", &others);
        // Only what is missing is looked for, and marks that show nothing are left out.
        assert_eq!((asked.borrow().as_str(), l.len()), ("\u{e000}", 4));
        assert_eq!((l[1].0.id.0, l[1].0.font.glyph_count(), l[0].0.font.glyph_count()), (1, 2, main.glyph_count()));
        // The box is seven tenths of an em high, and an em is as large as in the font of the rest.
        let em = 100.0 / main.height_unscaled() * main.units_per_em().unwrap();
        let b = other.outline_glyph(l[1].0.id.with_scale(l[1].0.scale)).unwrap().px_bounds();
        assert!((b.height() - em * 0.7).abs() < 2.0, "{} of {em}", b.height());
        // The line goes on after it.
        assert!((l[2].1 - l[1].1 - em * 0.8).abs() < 0.1 && wide > l[3].1);
        // Where no font has it, it stays the box it was.
        assert_eq!(walk_with(&main, 100.0, "\u{e000}", &|_| HashMap::new()).0[0].0.id.0, 0);
    }

    #[test]
    fn arabic_and_hebrew_names_run_from_right_to_left() {
        // Plain words are left as they are.
        assert_eq!(laid("Tromsø (69° N), 富士山"), "Tromsø (69° N), 富士山");
        // Castle: four letters that join, the first at the right.
        assert_eq!(laid("قلعة"), "\u{fe94}\u{fecc}\u{fee0}\u{fed7}");
        // Peace: lam and alef are one sign, and nothing joins after it. The small signs are left out.
        assert_eq!(laid("سَلام"), "\u{fee1}\u{fefc}\u{feb3}");
        // The last letters of both halves of the alphabet, and one from Persian.
        assert_eq!(laid("غ ي پ"), "\u{fb56} \u{fef1} \u{fecd}");
        // Numbers and other words keep their order, whichever way the line runs.
        assert_eq!(laid("ירושלים 2026"), "2026 םילשורי");
        assert_eq!(laid("Haifa (חיפה), 2026"), "Haifa (הפיח), 2026");
        assert_eq!(laid("חוף (הים) Beach"), "Beach (םיה) ףוח");
    }

    #[test]
    fn a_font_file_says_its_name_and_its_letters() {
        let d = tempfile::tempdir().unwrap();
        for (file, b) in [("one.ttf", toy('Ω', "One Letter Bold", false)), ("several.ttc", toy('Ω', "One Letter Bold", true))] {
            let p = d.path().join(file);
            std::fs::write(&p, &b).unwrap();
            assert_eq!(name(&p).as_deref(), Some("One Letter Bold"), "{file}");
            assert_eq!(letters(&p, &['A', 'Ω', '山']), ['Ω'], "{file}");
            assert!(FontArc::try_from_vec(b).unwrap().glyph_id('Ω').0 == 1, "{file}");
        }
        let p = d.path().join("built in.ttf");
        std::fs::write(&p, FONT).unwrap();
        assert_eq!(name(&p).as_deref(), Some("Barlow Condensed SemiBold"));
        assert_eq!(letters(&p, &['A', 'Ж', 'ø']), ['A', 'ø']);
        std::fs::write(&p, "not a font at all").unwrap();
        assert!(name(&p).is_none() && letters(&p, &['A']).is_empty());
    }

    #[test]
    fn pieces_make_up_the_whole_and_are_small() {
        let mut f = Facts { time_ms: 1_773_353_045_678, info: vec!["Photo 6 of 11".into(), "5 min passed".into()], progress: Some(0.3), ..Default::default() };
        f.sky = Some((std::sync::Arc::new((0..60).map(|i| (i as f32 * 0.3).sin().abs()).collect()), 0.4));
        let corners = [Corner::TopLeft, Corner::TopMiddle, Corner::TopRight, Corner::BottomLeft, Corner::BottomMiddle, Corner::BottomRight];
        let mut most = 0;
        for (k, at) in corners.into_iter().enumerate() {
            for (w, h) in [(360u32, 640u32), (640, 360)] {
                for (size, xy) in [(1.0, None), (2.5, None), (1.0, Some([k as f32 * 0.2, 0.4]))] {
                    let fx = Effects { clock: true, moon: true, info: vec![Info::Photo], clock_at: at, clock_size: size, clock_xy: xy, moon_at: corners[(k + 3) % 6], info_at: corners[(k + 1) % 6], ..Default::default() };
                    let d = super::draw(&fx, &f, w, h);
                    most = most.max(d.pieces.len());
                    let all: Vec<Mark> = marks(&fx, &f, w, h).into_iter().flatten().collect();
                    let one = piece([-40, -40, w as i32 + 40, h as i32 + 40], &all, w, h).unwrap();
                    assert_eq!((one.x, one.y, one.w, one.h), (0, 0, w, h));
                    let far = draw(&fx, &f, w, h).2.iter().zip(&one.px).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                    assert!(far <= 1, "{at:?} {w}x{h} {size} {xy:?}: {far}");
                }
            }
        }
        assert_eq!(most, 3, "each in a piece of its own");
        let clock = Effects { clock: true, clock_detail: Detail::Seconds, ..Default::default() };
        let d = super::draw(&clock, &f.time_ms.into(), 3840, 2160);
        assert!(d.pieces.len() == 1 && d.pieces[0].w * d.pieces[0].h < 3840 * 2160 / 16, "{} pixels", d.pieces[0].w * d.pieces[0].h);
    }
}
