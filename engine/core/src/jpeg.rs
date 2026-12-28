//! JPEG decode, encode and resizing on plain byte buffers.

use anyhow::{bail, Context, Result};
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

/// Tightly packed 8-bit RGB.
#[derive(Clone)]
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// Fails on damaged or cut-off files instead of returning half a picture.
pub fn decode(bytes: &[u8]) -> Result<Rgb> {
    decode_held(bytes, 0)
}

/// The same for a photo that was held another way than it says, 1 to 8 as EXIF counts. 0: as it says.
pub fn decode_held(bytes: &[u8], held: u32) -> Result<Rgb> {
    if !has_end(bytes) {
        bail!("the photo is cut off");
    }
    let run = |strict: bool| {
        let opt = DecoderOptions::new_fast()
            .set_strict_mode(strict)
            .set_max_width(20000)
            .set_max_height(20000)
            .jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), opt);
        d.decode().map(|px| (px, d.dimensions())).map_err(|e| format!("{e:?}"))
    };
    // Some Insta360 X5 photos carry one stray marker after a complete picture.
    let (px, size) = match run(true) {
        Err(e) if e.contains("after completed scan") => run(false),
        r => r,
    }
    .map_err(|e| anyhow::anyhow!("the photo is damaged: {e}"))?;
    let (w, h) = size.context("no size")?;
    if px.len() != w * h * 3 {
        bail!("the photo is incomplete");
    }
    Ok(Rgb { w, h, px }.turned(if held > 0 { held } else { orientation(bytes) }))
}

/// How the camera was held, 1 to 8 as EXIF counts. 1 is upright.
pub fn orientation(b: &[u8]) -> u32 {
    let x = ::exif::Reader::new().read_from_container(&mut std::io::Cursor::new(b)).ok();
    x.and_then(|x| x.get_field(::exif::Tag::Orientation, ::exif::In::PRIMARY)?.value.get_uint(0)).unwrap_or(1)
}

/// Size of the working preview. Matches the one Insta360 X5 photos carry.
pub const PREVIEW: (usize, usize) = (2560, 1280);

/// The uncompressed 2560 x 1280 NV12 picture that Insta360 X5 photos store in their
/// APP2 blocks, before the real image. Works on the first 5 MB of the file.
pub fn embedded_preview(b: &[u8]) -> Option<Rgb> {
    let (w, h) = PREVIEW;
    let need = w * h * 3 / 2;
    if b.len() < need || b[..2] != [0xFF, 0xD8] {
        return None;
    }
    let mut yuv = Vec::with_capacity(need);
    let mut i = 2;
    while yuv.len() < need {
        let len = u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize;
        match (*b.get(i)?, *b.get(i + 1)?) {
            (0xFF, 0xE2) => yuv.extend_from_slice(b.get(i + 4..i + 2 + len)?),
            (0xFF, 0xC0..=0xDF) => return None,
            (0xFF, _) => {}
            _ => return None,
        }
        i += 2 + len;
    }
    // A colour profile or HDR gain map also lives in APP2, but never fills exactly this size.
    if yuv.len() != need || b.get(i + 1) == Some(&0xE2) {
        return None;
    }
    let mut px = vec![0u8; w * h * 3];
    let (luma, chroma) = yuv.split_at(w * h);
    for y in 0..h {
        let (l, c) = (&luma[y * w..], &chroma[y / 2 * w..]);
        for (x, o) in px[y * w * 3..(y + 1) * w * 3].chunks_exact_mut(3).enumerate() {
            let (l, u, v) = (l[x] as f32, c[x & !1] as f32 - 128.0, c[x | 1] as f32 - 128.0);
            o[0] = (l + 1.402 * v) as u8;
            o[1] = (l - 0.344 * u - 0.714 * v) as u8;
            o[2] = (l + 1.772 * u) as u8;
        }
    }
    Some(Rgb { w, h, px })
}

/// How much of the file `embedded_preview` needs.
pub const EMBEDDED_HEAD: u64 = 5_000_000;

/// The working preview of any photo, from the embedded picture when there is one.
pub fn preview(b: &[u8]) -> Result<Rgb> {
    preview_held(b, 0)
}

/// See [`decode_held`].
pub fn preview_held(b: &[u8], held: u32) -> Result<Rgb> {
    if !has_end(b) {
        bail!("the photo is cut off");
    }
    if let Some(p) = embedded_preview(b) {
        return Ok(p);
    }
    let full = decode_held(b, held)?;
    let k = (PREVIEW.0 as f32 / full.w.max(full.h) as f32).min(1.0);
    let side = |v: usize| ((v as f32 * k).round() as usize).max(1);
    Ok(full.resize(side(full.w), side(full.h)))
}

/// Cameras add data after the end marker, so look for the marker anywhere in the second half.
fn has_end(b: &[u8]) -> bool {
    b.len() > 4 && b[b.len() / 2..].windows(2).any(|w| w == [0xFF, 0xD9])
}

pub fn encode(rgb: &[u8], w: usize, h: usize, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, quality).encode(rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb)?;
    Ok(out)
}

/// A JPEG of the whole 360, with the note that lets galleries look around in it.
pub fn encode_360(rgb: &[u8], w: usize, h: usize, quality: u8) -> Result<Vec<u8>> {
    let note = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:GPano="http://ns.google.com/photos/1.0/panorama/" GPano:ProjectionType="equirectangular" GPano:UsePanoramaViewer="True" GPano:FullPanoWidthPixels="{w}" GPano:FullPanoHeightPixels="{h}" GPano:CroppedAreaImageWidthPixels="{w}" GPano:CroppedAreaImageHeightPixels="{h}" GPano:CroppedAreaLeftPixels="0" GPano:CroppedAreaTopPixels="0"/></rdf:RDF></x:xmpmeta>"#
    );
    let mut out = Vec::new();
    let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
    e.add_app_segment(1, &[b"http://ns.adobe.com/xap/1.0/\0".as_slice(), note.as_bytes()].concat())?;
    e.encode(rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb)?;
    Ok(out)
}

/// What a camera writes about a photo: when (its own local time), which camera, what size.
pub struct Stamp {
    pub local_ms: i64,
    /// Empty when it is not known.
    pub model: String,
    pub w: u32,
    pub h: u32,
}

/// A JPEG with the camera's EXIF: `DateTimeOriginal`, `SubSecTimeOriginal`, `Model` and size,
/// so the photo is dated and sized exactly like one straight from a camera. Colour is kept at half
/// size, as videos hold it, which takes a fifth less room.
pub fn encode_stamped(rgb: &[u8], w: usize, h: usize, quality: u8, s: &Stamp) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
    e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    e.add_app_segment(1, &exif(s))?;
    e.encode_image(Halved { px: rgb, w, h })?;
    Ok(out)
}

/// A picture whose colour is the mean of each four points. The writer alone would take that of one
/// of them, and small lights would lose theirs.
struct Halved<'a> {
    px: &'a [u8],
    w: usize,
    h: usize,
}

impl jpeg_encoder::ImageBuffer for Halved<'_> {
    fn get_jpeg_color_type(&self) -> jpeg_encoder::JpegColorType {
        jpeg_encoder::JpegColorType::Ycbcr
    }
    fn width(&self) -> u16 {
        self.w as u16
    }
    fn height(&self) -> u16 {
        self.h as u16
    }
    fn fill_buffers(&self, y: u16, to: &mut [Vec<u8>; 4]) {
        let (row, y) = (self.w * 3, y as usize);
        let (a, b) = (&self.px[y * row..], &self.px[(y + 1).min(self.h - 1) * row..]);
        // Only every second row and column of these is used, and the last ones to fill up with.
        let used = y % 2 == 0 || y + 1 == self.h;
        let mut colour = (128, 128);
        for x in 0..self.w {
            let (i, j) = (x * 3, (x + 1).min(self.w - 1) * 3);
            if used && x % 2 == 0 {
                let mean = |c: usize| ((a[i + c] as u16 + a[j + c] as u16 + b[i + c] as u16 + b[j + c] as u16 + 2) / 4) as u8;
                let (_, u, v) = jpeg_encoder::rgb_to_ycbcr(mean(0), mean(1), mean(2));
                colour = (u, v);
            }
            to[0].push(jpeg_encoder::rgb_to_ycbcr(a[i], a[i + 1], a[i + 2]).0);
            to[1].push(colour.0);
            to[2].push(colour.1);
        }
    }
}

/// A little-endian TIFF block: the first directory names the camera and points to the EXIF one.
fn exif(s: &Stamp) -> Vec<u8> {
    let (days, ms) = (s.local_ms.div_euclid(86_400_000), s.local_ms.rem_euclid(86_400_000));
    let (y, mo, d) = crate::overlay::civil(days);
    let secs = ms / 1000;
    let when = format!("{y:04}:{mo:02}:{d:02} {:02}:{:02}:{:02}\0", secs / 3600, secs / 60 % 60, secs % 60);
    let sub = format!("{:03}\0", ms % 1000);
    let model = if s.model.is_empty() { String::new() } else { format!("{}\0", s.model) };
    // Header, then two directories (1 or 2 and 4 entries), then the longer values.
    let named = !model.is_empty() as u32;
    let (first, second) = (8u32, 8 + 2 + (1 + named) * 12 + 4);
    let data = second + 2 + 4 * 12 + 4;
    let (model_at, when_at) = (data, data + model.len() as u32);
    let mut t = b"II*\0".to_vec();
    t.extend_from_slice(&first.to_le_bytes());
    let entry = |t: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        t.extend_from_slice(&tag.to_le_bytes());
        t.extend_from_slice(&kind.to_le_bytes());
        t.extend_from_slice(&count.to_le_bytes());
        t.extend_from_slice(&value);
    };
    let (ascii, long) = (2u16, 4u16);
    t.extend_from_slice(&(1 + named as u16).to_le_bytes());
    if named > 0 {
        entry(&mut t, 0x0110, ascii, model.len() as u32, model_at.to_le_bytes());
    }
    entry(&mut t, 0x8769, long, 1, second.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    t.extend_from_slice(&4u16.to_le_bytes());
    entry(&mut t, 0x9003, ascii, when.len() as u32, when_at.to_le_bytes());
    entry(&mut t, 0x9291, ascii, 4, sub.as_bytes().try_into().unwrap());
    entry(&mut t, 0xA002, long, 1, s.w.to_le_bytes());
    entry(&mut t, 0xA003, long, 1, s.h.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    debug_assert_eq!(t.len() as u32, data);
    t.extend_from_slice(model.as_bytes());
    t.extend_from_slice(when.as_bytes());
    [b"Exif\0\0".as_slice(), &t].concat()
}

impl Rgb {
    /// Upright, from how the camera was held.
    pub fn turned(self, o: u32) -> Rgb {
        if !(2..=8).contains(&o) {
            return self;
        }
        let (w, h) = if o >= 5 { (self.h, self.w) } else { (self.w, self.h) };
        let mut px = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = match o {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (y, w - 1 - x),
                    7 => (h - 1 - y, w - 1 - x),
                    _ => (h - 1 - y, x),
                };
                let (to, from) = ((y * w + x) * 3, (sy * self.w + sx) * 3);
                px[to..to + 3].copy_from_slice(&self.px[from..from + 3]);
            }
        }
        Rgb { w, h, px }
    }

    /// Smoothly to a larger size.
    pub fn enlarge(&self, w: usize, h: usize) -> Rgb {
        let mut px = vec![0u8; w * h * 3];
        let (kx, ky) = (self.w as f32 / w as f32, self.h as f32 / h as f32);
        for y in 0..h {
            let v = ((y as f32 + 0.5) * ky - 0.5).clamp(0.0, self.h as f32 - 1.0);
            let (y0, b) = (v as usize, v.fract());
            let y1 = (y0 + 1).min(self.h - 1);
            for x in 0..w {
                let u = ((x as f32 + 0.5) * kx - 0.5).clamp(0.0, self.w as f32 - 1.0);
                let (x0, a) = (u as usize, u.fract());
                let x1 = (x0 + 1).min(self.w - 1);
                for c in 0..3 {
                    let at = |x: usize, y: usize| self.px[(y * self.w + x) * 3 + c] as f32;
                    let (t, l) = (at(x0, y0) * (1.0 - a) + at(x1, y0) * a, at(x0, y1) * (1.0 - a) + at(x1, y1) * a);
                    px[(y * w + x) * 3 + c] = (t * (1.0 - b) + l * b + 0.5) as u8;
                }
            }
        }
        Rgb { w, h, px }
    }

    /// Averages 2 x 2 blocks.
    pub fn half(&self) -> Rgb {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = vec![0u8; w * h * 3];
        for y in 0..h {
            let a = &self.px[y * 2 * self.w * 3..];
            let b = &self.px[(y * 2 + 1) * self.w * 3..];
            for (x, o) in px[y * w * 3..(y + 1) * w * 3].chunks_exact_mut(3).enumerate() {
                let i = x * 6;
                for c in 0..3 {
                    o[c] = ((a[i + c] as u32 + a[i + 3 + c] as u32 + b[i + c] as u32 + b[i + 3 + c] as u32 + 2) / 4) as u8;
                }
            }
        }
        Rgb { w, h, px }
    }

    /// Area average to any smaller size.
    pub fn resize(&self, w: usize, h: usize) -> Rgb {
        let mut px = vec![0u8; w * h * 3];
        for y in 0..h {
            let (y0, y1) = (y * self.h / h, ((y + 1) * self.h / h).max(y * self.h / h + 1));
            for x in 0..w {
                let (x0, x1) = (x * self.w / w, ((x + 1) * self.w / w).max(x * self.w / w + 1));
                let mut s = [0u32; 3];
                for yy in y0..y1 {
                    for p in self.px[(yy * self.w + x0) * 3..(yy * self.w + x1) * 3].chunks_exact(3) {
                        for c in 0..3 {
                            s[c] += p[c] as u32;
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                for c in 0..3 {
                    px[(y * w + x) * 3 + c] = ((s[c] + n / 2) / n) as u8;
                }
            }
        }
        Rgb { w, h, px }
    }

    /// The average colours of `w` by `h` equal parts, with their fractions.
    pub fn means(&self, w: usize, h: usize) -> Vec<[f32; 3]> {
        let part = |i: usize, n: usize, of: usize| (i * of / n, ((i + 1) * of / n).max(i * of / n + 1));
        let mean = |i: usize| {
            let ((x0, x1), (y0, y1)) = (part(i % w, w, self.w), part(i / w, h, self.h));
            let mut s = [0u32; 3];
            for y in y0..y1 {
                for p in self.px[(y * self.w + x0) * 3..(y * self.w + x1) * 3].chunks_exact(3) {
                    (0..3).for_each(|c| s[c] += p[c] as u32);
                }
            }
            s.map(|s| s as f32 / ((x1 - x0) * (y1 - y0)) as f32)
        };
        (0..w * h).map(mean).collect()
    }

    pub fn gray(&self) -> Gray {
        let px = self.px.chunks_exact(3).map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).collect();
        Gray { w: self.w, h: self.h, px }
    }
}

#[derive(Clone)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Gray {
    pub fn half(&self) -> Gray {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let (a, b) = (&self.px[y * 2 * self.w..], &self.px[(y * 2 + 1) * self.w..]);
            px.extend((0..w).map(|x| (a[x * 2] + a[x * 2 + 1] + b[x * 2] + b[x * 2 + 1]) * 0.25));
        }
        Gray { w, h, px }
    }

    /// Box blur, repeated twice. Wraps left to right like a 360 picture does.
    pub fn blur(&self, r: usize) -> Gray {
        let mut a = self.clone();
        for _ in 0..2 {
            a = a.blur_rows(r).blur_cols(r);
        }
        a
    }

    fn blur_rows(&self, r: usize) -> Gray {
        let (w, n) = (self.w, (2 * r + 1) as f32);
        let mut px = vec![0.0; self.px.len()];
        for (src, dst) in self.px.chunks_exact(w).zip(px.chunks_exact_mut(w)) {
            let at = |i: isize| src[i.rem_euclid(w as isize) as usize];
            let mut s: f32 = (-(r as isize)..=r as isize).map(at).sum();
            for x in 0..w {
                dst[x] = s / n;
                s += at((x + r + 1) as isize) - at(x as isize - r as isize);
            }
        }
        Gray { px, ..*self }
    }

    fn blur_cols(&self, r: usize) -> Gray {
        let (w, h, n) = (self.w, self.h, (2 * r + 1) as f32);
        let row = |y: isize| {
            let y = y.clamp(0, h as isize - 1) as usize;
            &self.px[y * w..(y + 1) * w]
        };
        let mut s = vec![0.0f32; w];
        for y in -(r as isize)..=r as isize {
            s.iter_mut().zip(row(y)).for_each(|(s, v)| *s += v);
        }
        let mut px = vec![0.0; self.px.len()];
        for y in 0..h {
            px[y * w..(y + 1) * w].iter_mut().zip(&s).for_each(|(o, s)| *o = s / n);
            let (add, sub) = (row((y + r + 1) as isize), row(y as isize - r as isize));
            for x in 0..w {
                s[x] += add[x] - sub[x];
            }
        }
        Gray { px, ..*self }
    }

    /// Bilinear sample. Wraps sideways, clamps at the poles.
    #[inline]
    pub fn at(&self, u: f32, v: f32) -> f32 {
        let (fx, fy) = (u.floor(), v.floor());
        let (ax, ay) = (u - fx, v - fy);
        let x0 = (fx as isize).rem_euclid(self.w as isize) as usize;
        let x1 = if x0 + 1 == self.w { 0 } else { x0 + 1 };
        let y0 = (fy as isize).clamp(0, self.h as isize - 1) as usize;
        let y1 = (fy as isize + 1).clamp(0, self.h as isize - 1) as usize;
        let (a, b) = (&self.px[y0 * self.w..], &self.px[y1 * self.w..]);
        (a[x0] * (1.0 - ax) + a[x1] * ax) * (1.0 - ay) + (b[x0] * (1.0 - ax) + b[x1] * ax) * ay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_off_jpeg_is_an_error_not_panic() {
        let img: Vec<u8> = (0..256 * 128 * 3).map(|i| (i * 7 % 251) as u8).collect();
        let j = encode(&img, 256, 128, 90).unwrap();
        assert!(decode(&j).is_ok());
        for cut in [0, 1, 10, 100, j.len() / 2, j.len() - 3] {
            assert!(decode(&j[..cut]).is_err(), "cut at {cut}");
        }
        assert!(decode(&[0u8; 5000]).is_err());
    }

    #[test]
    fn photos_held_upright_are_turned() {
        // Left half red, right half blue, with a note on how the camera was held.
        let (w, h) = (64, 32);
        let px: Vec<u8> = (0..w * h).flat_map(|i| if i % w < w / 2 { [250u8, 0, 0] } else { [0, 0, 250] }).collect();
        let tag = |o: u8| {
            let mut out = Vec::new();
            let mut e = jpeg_encoder::Encoder::new(&mut out, 95);
            let tiff = [b"II*\0".as_slice(), &[8, 0, 0, 0, 1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, o, 0, 0, 0, 0, 0, 0, 0]].concat();
            e.add_app_segment(1, &[b"Exif\0\0".as_slice(), &tiff].concat()).unwrap();
            e.encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
            out
        };
        // 6: turn clockwise, so the left side ends up at the top. 8: the other way.
        for (o, top_red) in [(6, true), (8, false)] {
            let p = decode(&tag(o)).unwrap();
            assert_eq!((p.w, p.h), (32, 64));
            assert_eq!(p.px[16 * 3] > 200, top_red, "{o}");
        }
        let p = decode(&tag(3)).unwrap();
        assert!((p.w, p.h) == (64, 32) && p.px[2] > 200);
    }

    #[test]
    fn photos_from_clips_hold_colour_at_half_size_as_the_mean_of_what_was_there() {
        // Every second column red: taking the colour of single points, all of it would be red, or none.
        let (w, h) = (66, 34);
        let px: Vec<u8> = (0..w * h).flat_map(|i| if i % w % 2 == 0 { [200u8, 60, 60] } else { [60; 3] }).collect();
        let j = encode_stamped(&px, w, h, 92, &Stamp { local_ms: 0, model: String::new(), w: w as u32, h: h as u32 }).unwrap();
        // Frame header: length 17, 8 bits, height, width, then three parts with their sizes.
        let at = j.windows(4).position(|b| b == [0xFF, 0xC0, 0, 17]).unwrap();
        assert_eq!([j[at + 11], j[at + 14], j[at + 17]], [0x22, 0x11, 0x11]);
        let p = decode(&j).unwrap();
        // Everywhere, also at the edges, where the writer has to fill up.
        for (x0, y0) in [(20, 10), (w - 8, 10), (20, h - 8), (w - 8, h - 8)] {
            let mean = |c: usize| (0..64).map(|i| p.px[((y0 + i / 8) * w + x0 + i % 8) * 3 + c] as f32).sum::<f32>() / 64.0;
            assert!((mean(0) - 130.0).abs() < 6.0 && (mean(1) - 60.0).abs() < 6.0 && (mean(2) - 60.0).abs() < 6.0, "{x0},{y0}: {} {} {}", mean(0), mean(1), mean(2));
        }
        assert!(j.len() < encode(&px, w, h, 92).unwrap().len());
    }

    #[test]
    fn trailing_camera_data_is_fine() {
        let mut j = encode(&vec![90; 64 * 32 * 3], 64, 32, 90).unwrap();
        j.extend(vec![7u8; 300]);
        assert!(decode(&j).is_ok());
    }

    #[test]
    fn blur_keeps_the_mean_and_wraps() {
        let mut g = Gray { w: 32, h: 16, px: vec![0.0; 512] };
        g.px[8 * 32] = 100.0;
        let b = g.blur(2);
        assert!((b.px.iter().sum::<f32>() - 100.0).abs() < 0.1);
        assert!(b.px[8 * 32 + 31] > 0.5);
    }
}

/// A PNG or JPEG file as 8-bit RGBA, at most 1024 pixels on its longer side.
pub fn picture(path: &std::path::Path) -> Result<(u32, u32, Vec<u8>)> {
    let b = std::fs::read(path).with_context(|| format!("{} could not be read.", path.display()))?;
    let (w, h, rgba) = if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        let opt = DecoderOptions::new_fast().png_set_strip_to_8bit(true).png_set_add_alpha_channel(true);
        let mut d = zune_png::PngDecoder::new_with_options(ZCursor::new(&b[..]), opt);
        let px = d.decode_raw().map_err(|e| anyhow::anyhow!("{e:?}")).context("The picture could not be read.")?;
        let (w, h) = d.dimensions().context("no size")?;
        let rgba: Vec<u8> = match d.colorspace().context("no colours")? {
            ColorSpace::RGBA => px,
            ColorSpace::LumaA => px.chunks(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            c => bail!("Pictures in {c:?} colours are not supported."),
        };
        (w, h, rgba)
    } else {
        let p = decode(&b)?;
        (p.w, p.h, p.px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect())
    };
    if rgba.len() != w * h * 4 {
        bail!("The picture could not be read.");
    }
    let k = (w.max(h) as f32 / 1024.0).max(1.0);
    let (nw, nh) = (((w as f32 / k) as usize).max(1), ((h as f32 / k) as usize).max(1));
    if (nw, nh) == (w, h) {
        return Ok((w as u32, h as u32, rgba));
    }
    let px = (0..nw * nh).flat_map(|i| {
        let (x, y) = ((i % nw) * w / nw, (i / nw) * h / nh);
        let o = (y * w + x) * 4;
        [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]]
    });
    Ok((nw as u32, nh as u32, px.collect()))
}
