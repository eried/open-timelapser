//! Pictures as video decoders give them, brightness apart from colour, turned into red, green and
//! blue. HDR ones become ordinary ones on the way, the same on every system.

use anyhow::{bail, Result};
use rayon::prelude::*;
use std::sync::OnceLock;

/// How much red and blue weigh in the brightness.
pub type Weights = (f32, f32);
pub const BT601: Weights = (0.299, 0.114);
pub const BT709: Weights = (0.2126, 0.0722);
pub const BT2020: Weights = (0.2627, 0.0593);

/// The two brightness curves of HDR video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hdr {
    Hlg,
    Pq,
}

impl Hdr {
    /// Going by the number video standards give a brightness curve.
    pub fn of(number: u32) -> Option<Hdr> {
        match number {
            16 => Some(Hdr::Pq),
            18 => Some(Hdr::Hlg),
            _ => None,
        }
    }
}

/// How a decoded picture lies in memory: a plane of brightness, then red and blue at half size.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub w: usize,
    pub h: usize,
    pub left: usize,
    pub top: usize,
    /// Bytes per row, and rows of the first plane, shown or not.
    pub stride: usize,
    pub rows: usize,
    /// Two bytes a value, the picture in the upper ten bits.
    pub deep: bool,
    /// All blue comes before all red. Otherwise they take turns.
    pub planar: bool,
    pub weights: Weights,
    /// Black is 0 and white 255, not 16 and 235.
    pub full: bool,
    pub hdr: Option<Hdr>,
}

impl Layout {
    /// A 10-bit HDR picture without gaps between its rows.
    pub fn packed(w: usize, h: usize, full: bool, hdr: Hdr) -> Layout {
        Layout { w, h, left: 0, top: 0, stride: w.next_multiple_of(2) * 2, rows: h.next_multiple_of(2), deep: true, planar: false, weights: BT2020, full, hdr: Some(hdr) }
    }
    /// How many bytes it takes.
    pub fn bytes(&self) -> usize {
        self.stride * self.rows * 3 / 2
    }
}

/// Red, green and blue of every point, and with `N` 4 a spare byte.
pub fn colours<const N: usize>(b: &[u8], l: &Layout) -> Result<Vec<u8>> {
    let size = if l.deep { 2 } else { 1 };
    let base = l.stride * l.rows;
    let need = if l.planar { base * 3 / 2 } else { base + l.stride * ((l.top + l.h).div_ceil(2).max(1) - 1) + (l.left + l.w).next_multiple_of(2) * size };
    if l.w == 0 || b.len() < need {
        bail!("This video's pictures are of a kind the app does not know.");
    }
    let (kr, kb) = l.weights;
    let kg = 1.0 - kr - kb;
    let (black, bright, vivid) = if l.full { (0.0, 1.0, 1.0) } else { (16.0, 255.0 / 219.0, 255.0 / 224.0) };
    let (rv, bu) = (2.0 * (1.0 - kr) * vivid, 2.0 * (1.0 - kb) * vivid);
    let (gv, gu) = (-rv * kr / kg, -bu * kb / kg);
    let at = |i: usize| if l.deep { u16::from_le_bytes([b[i], b[i + 1]]) as f32 / 256.0 } else { b[i] as f32 };
    let plain = l.hdr.map(Plain::of);
    let mut px = vec![255u8; l.w * l.h * N];
    px.par_chunks_exact_mut(l.w * N).enumerate().for_each(|(y, row)| {
        let (y, c) = ((y + l.top) * l.stride, (y + l.top) / 2);
        for (x, p) in row.chunks_exact_mut(N).enumerate() {
            let x = x + l.left;
            let (u, v) = if l.planar {
                (at(base + c * l.stride / 2 + x / 2 * size), at(base + base / 4 + c * l.stride / 2 + x / 2 * size))
            } else {
                let i = base + c * l.stride + (x & !1) * size;
                (at(i), at(i + size))
            };
            let (e, u, v) = ((at(y + x * size) - black) * bright, u - 128.0, v - 128.0);
            let c = [e + rv * v, e + gu * u + gv * v, e + bu * u];
            // Casting stops at 0 and 255.
            p[..3].copy_from_slice(&plain.map_or_else(|| c.map(|v| (v + 0.5) as u8), |h| h.shown(c.map(|v| v / 255.0))));
        }
    });
    Ok(px)
}

/// The light of a sheet of white paper in HDR video, and of the brightest screens it is made
/// for, in candela per square metre.
const WHITE: f32 = 203.0;
const PEAK: f32 = 1000.0;
/// Up to here an ordinary picture shows the light as it is, white being 1. The rest is pressed
/// together above it, so a bright sky keeps its shape instead of becoming a white patch.
const KNEE: f32 = 0.7;

/// From an HDR signal to what an ordinary picture holds.
struct Plain {
    hdr: Hdr,
    /// The light of each step of the signal, white being 1. For HLG, still that of the scene.
    light: Vec<f32>,
    /// What stands for a light, found by its root.
    code: Vec<u8>,
}

const STEPS: f32 = 4095.0;

impl Plain {
    fn of(hdr: Hdr) -> &'static Plain {
        static KNOWN: [OnceLock<Plain>; 2] = [OnceLock::new(), OnceLock::new()];
        KNOWN[hdr as usize].get_or_init(|| {
            let steps = || (0..=STEPS as usize).map(|i| i as f32 / STEPS);
            let light = |v: f32| match hdr {
                Hdr::Hlg if v <= 0.5 => v * v / 3.0,
                Hdr::Hlg => (((v - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0,
                Hdr::Pq => {
                    let p = v.powf(32.0 / 2523.0);
                    ((p - 0.835_937_5).max(0.0) / (18.851_563 - 18.6875 * p)).powf(8192.0 / 1305.0) * 10_000.0 / WHITE
                }
            };
            let code = |root: f32| {
                let v = root * root;
                let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                (s * 255.0 + 0.5) as u8
            };
            Plain { hdr, light: steps().map(light).collect(), code: steps().map(code).collect() }
        })
    }

    fn shown(&self, signal: [f32; 3]) -> [u8; 3] {
        let [r, g, b] = signal.map(|v| self.light[(v.clamp(0.0, 1.0) * STEPS + 0.5) as usize]);
        // HLG holds the light of the scene. A screen shows its bright parts brighter still.
        let k = if self.hdr == Hdr::Hlg { PEAK / WHITE * (0.2627 * r + 0.678 * g + 0.0593 * b).powf(0.2) } else { 1.0 };
        let c = [1.6605 * r - 0.5876 * g - 0.0728 * b, -0.1246 * r + 1.1329 * g - 0.0083 * b, -0.0182 * r - 0.1006 * g + 1.1187 * b].map(|v| v * k);
        let top = c[0].max(c[1]).max(c[2]);
        // All three together, so the colour stays.
        let by = if top > KNEE { pressed(top) / top } else { 1.0 };
        c.map(|v| self.code[((v * by).clamp(0.0, 1.0).sqrt() * STEPS + 0.5) as usize])
    }
}

/// Light above the knee, up to the peak, brought below 1.
fn pressed(v: f32) -> f32 {
    let (t, most) = ((v - KNEE) / (1.0 - KNEE), (PEAK / WHITE - KNEE) / (1.0 - KNEE));
    KNEE + (1.0 - KNEE) * t * (1.0 + t / (most * most)) / (1.0 + t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of one colour, given as a 10-bit signal in red, green and blue from 0 to 1.
    fn flat(rgb: [f32; 3], hdr: Hdr) -> (Vec<u8>, Layout) {
        let l = Layout::packed(4, 2, false, hdr);
        let [r, g, b] = rgb;
        let y = 0.2627 * r + 0.678 * g + 0.0593 * b;
        let (u, v) = ((b - y) / 1.8814, (r - y) / 1.4746);
        let ten = |v: f32| ((v.round() as u16) << 6).to_le_bytes();
        let mut px: Vec<u8> = (0..8).flat_map(|_| ten(64.0 + 876.0 * y)).collect();
        px.extend((0..2).flat_map(|_| [ten(512.0 + 896.0 * u), ten(512.0 + 896.0 * v)].concat()));
        assert_eq!(px.len(), l.bytes());
        (px, l)
    }

    fn seen(rgb: [f32; 3], hdr: Hdr) -> [u8; 3] {
        let (px, l) = flat(rgb, hdr);
        let got = colours::<3>(&px, &l).unwrap();
        assert_eq!(got.len(), 4 * 2 * 3);
        assert!(got.chunks(3).all(|c| c == &got[..3]));
        [got[0], got[1], got[2]]
    }

    fn near(got: [u8; 3], want: [u8; 3], by: i32) {
        assert!(got.iter().zip(want).all(|(a, b)| (*a as i32 - b as i32).abs() <= by), "{got:?}, wanted {want:?}");
    }

    #[test]
    fn hdr_greys_are_as_bright_as_on_an_ordinary_screen() {
        // Paper white is 75 percent of an HLG signal and 58 of a PQ one. Brighter still is not all the same.
        for (signal, hdr, want) in [(0.0, Hdr::Hlg, 0), (0.25, Hdr::Hlg, 61), (0.5, Hdr::Hlg, 137), (0.75, Hdr::Hlg, 238), (0.9, Hdr::Hlg, 251), (1.0, Hdr::Hlg, 255), (0.0, Hdr::Pq, 0), (0.508, Hdr::Pq, 186), (0.5807, Hdr::Pq, 238), (0.752, Hdr::Pq, 255)] {
            near(seen([signal; 3], hdr), [want; 3], 2);
        }
        // Phones may give it in 8 bits.
        let l = Layout { deep: false, stride: 4, ..Layout::packed(4, 2, false, Hdr::Hlg) };
        let px = [vec![126u8; 8], vec![128; 4]].concat();
        near(colours::<3>(&px, &l).unwrap()[..3].try_into().unwrap(), [138; 3], 2);
    }

    #[test]
    fn hdr_colours_come_back_as_they_were() {
        // From an ordinary picture's colours to HLG, written out here the other way round.
        let to_light = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        for want in [[200u8, 40, 30], [30, 160, 60], [40, 60, 190], [150, 140, 120], [12, 20, 40], [205, 120, 20]] {
            let [r, g, b] = want.map(to_light);
            let wide = [0.6274 * r + 0.3293 * g + 0.0433 * b, 0.0691 * r + 0.9195 * g + 0.0114 * b, 0.0164 * r + 0.0880 * g + 0.8956 * b];
            let nits = wide.map(|v| v * 203.0);
            // What a 1000 candela screen makes of the scene, undone.
            let y = (0.2627 * nits[0] + 0.678 * nits[1] + 0.0593 * nits[2]) / 1000.0;
            let scene = nits.map(|v| v / 1000.0 * y.powf(-1.0 / 6.0));
            let hlg = scene.map(|e| if e <= 1.0 / 12.0 { (3.0 * e).sqrt() } else { 0.178_832_77 * (12.0 * e - 0.284_668_92).ln() + 0.559_910_7 });
            near(seen(hlg, Hdr::Hlg), want, 3);
            let pq = nits.map(|v| {
                let p = (v / 10_000.0).powf(0.159_301_76);
                ((0.835_937_5 + 18.851_563 * p) / (1.0 + 18.6875 * p)).powf(78.84375)
            });
            near(seen(pq, Hdr::Pq), want, 3);
        }
    }

    #[test]
    fn a_picture_cut_out_of_a_larger_one_is_read_in_place() {
        // 8 bits, both ways the colour can lie, with a border that is not shown.
        for planar in [false, true] {
            let l = Layout { w: 4, h: 2, left: 2, top: 2, stride: 8, rows: 6, deep: false, planar, weights: BT709, full: true, hdr: None };
            let mut px = vec![9u8; l.bytes()];
            for y in 2..4 {
                px[y * 8 + 2..y * 8 + 6].copy_from_slice(&[10, 20, 30, 40]);
            }
            px[48..].fill(128);
            let got = colours::<4>(&px, &l).unwrap();
            assert_eq!(&got[..16], &[10, 10, 10, 255, 20, 20, 20, 255, 30, 30, 30, 255, 40, 40, 40, 255], "{planar}");
            assert_eq!(got[16..], got[..16]);
            assert!(colours::<4>(&px[..60], &l).is_err());
        }
    }
}
