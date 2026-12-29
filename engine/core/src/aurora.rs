//! Finds a camera move that follows the aurora.
use crate::{
    analyze::{CELLS_X, CELLS_Y},
    ingest::Analysis,
    project::{Aurora, Ease, Follow, Sample},
    rot::{apply, Span},
    timeline::Timeline,
};
use anyhow::{bail, Result};

/// The cells of a photo that are looked at: what is above the horizon.
const SKY: usize = CELLS_X * CELLS_Y * 7 / 16;

/// One place the camera could look at in a photo.
struct Patch {
    /// Its direction, as long as it is strong.
    to: [f32; 3],
    /// How much it is what is looked for.
    score: f32,
    /// How wide it is, in degrees.
    size: f32,
}

/// The camera move for the photos of a section.
pub fn path(a: &Analysis, tl: &Timeline, section: [u32; 2], how: &Aurora) -> Result<Vec<Sample>> {
    let shown: Vec<usize> = (section[0] as usize..(section[1] as usize).min(tl.used.len())).filter(|i| tl.used[*i]).collect();
    let green = |i: usize| -> Vec<f32> { a.stats[i].cells[..SKY].iter().map(|c| (c[1] - 0.5 * (c[0] + c[2])).max(0.0)).collect() };
    let glow: Vec<Vec<f32>> = shown.iter().map(|i| green(*i)).collect();
    let top = |v: &[f32]| v.iter().copied().fold(0.0, f32::max);
    if glow.iter().filter(|g| top(g) > 4.0).count() * 4 < shown.len().max(4) {
        bail!("No aurora was found in this section.");
    }
    let find = |follow: Follow| -> Vec<Vec<Patch>> {
        (0..shown.len())
            .map(|n| {
                let g = &glow[n];
                if top(g) <= 4.0 {
                    return vec![];
                }
                let m = crate::rot::transpose(&tl.poses[shown[n]].mat());
                let dir = |k: usize| apply(&m, tl.span.dir((k % CELLS_X) as f32, (k / CELLS_X) as f32, CELLS_X, CELLS_Y));
                if follow == Follow::Lively {
                    let (p, q) = (&glow[n.saturating_sub(1)], &glow[(n + 1).min(glow.len() - 1)]);
                    let moved: Vec<f32> = (0..SKY).map(|k| (g[k] - p[k]).abs() + (g[k] - q[k]).abs()).collect();
                    return if top(&moved) > 2.0 { patches(&moved, follow, tl.span, how, &dir) } else { vec![] };
                }
                patches(g, follow, tl.span, how, &dir)
            })
            .collect()
    };
    // One that hardly changes has no lively part.
    let found = Some(find(how.follow)).filter(|f| how.follow != Follow::All && f.iter().any(|p| !p.is_empty()));
    let change = if found.is_some() { how.change } else { 1.0 };
    let found = found.unwrap_or_else(|| find(Follow::All));
    let picked = choose(&found, change);
    let looks: Vec<Option<&Patch>> = found.iter().zip(&picked).map(|(p, k)| k.map(|k| &p[k])).collect();
    // The move is slow on purpose: about a fortieth of the section, at least 4 photos.
    let width = ((shown.len() as f32 / 40.0).max(4.0) * (6.0 * (how.calm - 0.5)).exp2()).max(0.5);
    let near = |i: usize| {
        let r = (width * 2.5).ceil() as isize;
        let looks = &looks;
        (-r..=r).filter_map(move |d| {
            let j = (i as isize + d).clamp(0, looks.len() as isize - 1) as usize;
            looks[j].map(|p| (j, p, (-0.5 * (d as f32 / width).powi(2)).exp()))
        })
    };
    // From one patch to another the camera pans, also when they are on opposite sides.
    let mut turns = vec![[0f32; 2]; looks.len()];
    let mut last = None;
    for (i, p) in looks.iter().enumerate().filter_map(|(i, p)| p.map(|p| (i, p))) {
        let (yaw, up) = angles(p.to);
        let yaw = last.map_or(yaw, |l: f32| l + around(yaw - l));
        last = Some(yaw);
        turns[i] = [yaw, up];
    }
    let seen: Vec<Sample> = (0..looks.len())
        .filter_map(|i| {
            let (mut s, mut turn, mut size, mut all) = ([0f32; 3], [0f32; 2], 0.0, 0.0);
            for (j, p, k) in near(i) {
                let much = k * p.to.iter().map(|v| v * v).sum::<f32>().sqrt();
                (0..3).for_each(|c| s[c] += p.to[c] * k);
                (0..2).for_each(|c| turn[c] += turns[j][c] * much);
                size += p.size * much;
                all += much;
            }
            if all <= 0.0 {
                return None;
            }
            let (yaw, up) = if how.follow == Follow::All { angles(s) } else { (turn[0] / all, turn[1] / all) };
            let fits = (size / all * 3.6).clamp(how.fov * 0.5, (how.fov * 1.8).clamp(how.fov, how.fov.max(130.0)));
            let fov = how.fov * (fits / how.fov).powf(how.zoom);
            // Keeps some ground in the picture.
            let most = if how.ground > 0.0 { fov * (0.5 - how.ground) } else { 90.0 };
            Some(Sample { f: shown[i] as f32, yaw, pitch: up.clamp(0.0, most), roll: 0.0, fov, rate: 1.0 })
        })
        .collect();
    let seen = crate::timeline::unwrap(&seen);
    // While there is none, the view goes slowly from where it was last to where it comes next.
    let between = |f: f32| {
        let i = seen.partition_point(|s| s.f <= f);
        let (a, b) = (seen[i.max(1) - 1], seen[i.min(seen.len() - 1)]);
        let k = Ease::Smooth.curve((f - a.f) / (b.f - a.f).max(1e-6));
        let mix = |a: f32, b: f32| a + (b - a) * k;
        Sample { f, yaw: mix(a.yaw, b.yaw), pitch: mix(a.pitch, b.pitch), fov: mix(a.fov, b.fov), ..a }
    };
    let way: Vec<Sample> = shown.iter().map(|i| Sample { f: *i as f32, ..between(*i as f32 + how.ahead) }).collect();
    // Glows on opposite sides hold each other in balance until one wins, and then it would turn at once.
    let width = width * 0.5;
    let r = (width * 2.5).ceil() as isize;
    let even = |i: usize| {
        let (mut v, mut all) = ([0f32; 3], 0.0);
        for d in -r..=r {
            let s = &way[(i as isize + d).clamp(0, way.len() as isize - 1) as usize];
            let k = (-0.5 * (d as f32 / width).powi(2)).exp();
            [s.yaw, s.pitch, s.fov].iter().enumerate().for_each(|(j, x)| v[j] += x * k);
            all += k;
        }
        Sample { yaw: v[0] / all, pitch: v[1] / all, fov: v[2] / all, ..way[i] }
    };
    Ok((0..way.len()).map(even).collect())
}

/// Sideways and up, in degrees.
fn angles(d: [f32; 3]) -> (f32, f32) {
    (d[0].atan2(d[2]).to_degrees(), d[1].atan2(d[0].hypot(d[2])).to_degrees())
}

/// The same turn, the short way.
fn around(v: f32) -> f32 {
    (v + 180.0).rem_euclid(360.0) - 180.0
}

/// The places that stand out in one photo. `v` is how strongly each cell counts.
fn patches(v: &[f32], follow: Follow, span: Span, how: &Aurora, dir: &dyn Fn(usize) -> [f32; 3]) -> Vec<Patch> {
    let top = v.iter().copied().fold(1e-6, f32::max);
    // Only the stronger parts count, so a faint glow all around does not pull.
    let w: Vec<f32> = v.iter().map(|v| (v / top - how.faint).max(0.0)).collect();
    let mut groups: Vec<Vec<usize>> = vec![];
    if follow == Follow::All {
        groups.push((0..w.len()).filter(|k| w[*k] > 0.0).collect());
    } else {
        let mut free: Vec<bool> = w.iter().map(|w| *w > 0.0).collect();
        for k in 0..w.len() {
            if !std::mem::take(&mut free[k]) {
                continue;
            }
            let mut group = vec![k];
            let mut i = 0;
            while i < group.len() {
                let (x, y) = ((group[i] % CELLS_X) as isize, (group[i] / CELLS_X) as isize);
                for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let (mut nx, ny) = (x + dx, y + dy);
                    if span == Span::Sphere {
                        nx = nx.rem_euclid(CELLS_X as isize);
                    }
                    if !(0..CELLS_X as isize).contains(&nx) || ny < 0 {
                        continue;
                    }
                    let n = ny as usize * CELLS_X + nx as usize;
                    if free.get(n) == Some(&true) {
                        free[n] = false;
                        group.push(n);
                    }
                }
                i += 1;
            }
            groups.push(group);
        }
    }
    groups.iter().filter_map(|g| patch(g, v, &w, follow, how, dir)).collect()
}

fn patch(cells: &[usize], v: &[f32], w: &[f32], follow: Follow, how: &Aurora, dir: &dyn Fn(usize) -> [f32; 3]) -> Option<Patch> {
    // Cells high up are smaller.
    let all: Vec<([f32; 3], f32, usize)> = cells
        .iter()
        .map(|k| {
            let d = dir(*k);
            (d, (1.0 - d[1] * d[1]).max(0.0).sqrt(), *k)
        })
        .collect();
    // The brightest spot itself, and not the middle of its patch.
    let power = if follow == Follow::Bright { 6 } else { 2 };
    let mut s = [0f32; 3];
    for (d, area, k) in &all {
        (0..3).for_each(|j| s[j] += d[j] * w[*k].powi(power) * area);
    }
    let long = s.iter().map(|v| v * v).sum::<f32>().sqrt();
    if long <= 0.0 {
        return None;
    }
    let (yaw, up) = angles(s);
    // Each cell as it lies from there: to the right, up, and how much it counts.
    let lie: Vec<(f32, f32, f32)> = all
        .iter()
        .map(|(d, area, k)| {
            let (y, u) = angles(*d);
            (around(y - yaw), u, w[*k] * area)
        })
        .collect();
    let heavy: f32 = lie.iter().map(|l| l.2).sum::<f32>().max(1e-9);
    let mut at = (0.0, up);
    if how.along != 0.0 {
        let end = tip(&lie, |l| l.0 * how.along.signum());
        at = (at.0 + (end.0 - at.0) * how.along.abs(), at.1 + (end.1 - at.1) * how.along.abs());
    }
    if how.height != 0.0 {
        // Its edge there, and not somewhere else along it.
        let here: Vec<_> = lie.iter().copied().filter(|l| (l.0 - at.0).abs() < 20.0).collect();
        let end = tip(if here.is_empty() { &lie } else { &here }, |l| l.1 * how.height.signum());
        at.1 += (end.1 - at.1) * how.height.abs();
    }
    let to = if how.along == 0.0 && how.height == 0.0 {
        s
    } else {
        let (y, u) = ((yaw + at.0).to_radians(), at.1.to_radians());
        [y.sin() * u.cos() * long, u.sin() * long, y.cos() * u.cos() * long]
    };
    let score = match follow {
        Follow::Bright => cells.iter().map(|k| v[*k]).fold(0.0, f32::max),
        Follow::Large => all.iter().map(|a| a.1).sum(),
        _ => all.iter().map(|a| v[a.2] * a.1).sum(),
    };
    let wide = |l: &(f32, f32, f32)| (l.0 * l.1.to_radians().cos()).powi(2) + (l.1 - up).powi(2);
    // A single cell is not a point.
    let size = (lie.iter().map(|l| wide(l) * l.2).sum::<f32>() / heavy).sqrt().max(180.0 / CELLS_Y as f32 * 0.5);
    Some(Patch { to, score, size })
}

/// The middle of the sixth that lies furthest out.
fn tip(lie: &[(f32, f32, f32)], out: impl Fn(&(f32, f32, f32)) -> f32) -> (f32, f32) {
    let mut by: Vec<_> = lie.to_vec();
    by.sort_by(|a, b| out(b).total_cmp(&out(a)));
    let enough = by.iter().map(|l| l.2).sum::<f32>() / 6.0;
    let (mut x, mut y, mut sum) = (0.0, 0.0, 0.0);
    for l in by {
        let w = l.2.min(enough - sum);
        if w <= 0.0 {
            break;
        }
        (x, y, sum) = (x + l.0 * w, y + l.1 * w, sum + w);
    }
    if sum > 0.0 { (x / sum, y / sum) } else { (0.0, lie.first().map_or(0.0, |l| l.1)) }
}

/// Which patch to look at in each photo: the best ones, but going over to another only when it is
/// better for long enough. None waits where the last one was.
fn choose(found: &[Vec<Patch>], change: f32) -> Vec<Option<usize>> {
    #[derive(Clone, Copy)]
    struct Way {
        at: [f32; 3],
        cost: f32,
        /// The way it goes on from, one photo before.
        from: usize,
        patch: Option<usize>,
    }
    // Photos a turn by 57 degrees has to pay off for. Normally a few in a hundred, at 0 more than there are.
    let far = 0.013 * (1.0 - change) / change.max(1e-3) * found.iter().filter(|p| !p.is_empty()).count() as f32;
    let mut all: Vec<Vec<Way>> = vec![];
    for patches in found {
        let best = patches.iter().map(|p| p.score).fold(1e-9, f32::max);
        let before = all.last().map_or(&[][..], |w| w);
        let mut now: Vec<Way> = vec![];
        for (k, p) in patches.iter().enumerate() {
            let l = p.to.iter().map(|v| v * v).sum::<f32>().sqrt();
            let at = p.to.map(|v| v / l);
            // Every bit of the way counts, or it would go round by many small steps.
            let go = |w: &Way| w.cost + (0..3).map(|j| w.at[j] * at[j]).sum::<f32>().clamp(-1.0, 1.0).acos() * far;
            let (from, cost) = before.iter().map(go).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0));
            now.push(Way { at, cost: cost + 1.0 - p.score / best, from, patch: Some(k) });
        }
        // Waiting is worse than any patch, but only where there is one.
        let idle = if patches.is_empty() { 0.0 } else { 1.2 };
        now.extend(before.iter().enumerate().map(|(from, w)| Way { cost: w.cost + idle, from, patch: None, ..*w }));
        now.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        now.truncate(32);
        all.push(now);
    }
    let mut k = 0;
    let mut out: Vec<Option<usize>> = all
        .iter()
        .rev()
        .map(|ways| {
            let w = ways.get(k)?;
            k = w.from;
            w.patch
        })
        .collect();
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A green patch, given by its cells, in some photos.
    fn paint(a: &mut Analysis, photos: impl Iterator<Item = usize>, x: std::ops::Range<usize>, y: std::ops::Range<usize>, green: f32) {
        for i in photos {
            y.clone().for_each(|y| x.clone().for_each(|x| a.stats[i].cells[y * CELLS_X + x] = [20.0, 20.0 + green, 20.0]));
        }
    }
    fn yaw(x: f32) -> f32 {
        ((x + 0.5) / CELLS_X as f32 - 0.5) * 360.0
    }
    fn go(a: &Analysis, p: &crate::project::Project, how: Aurora) -> Vec<Sample> {
        path(a, &Timeline::build(p, a).unwrap(), p.section, &Aurora { fov: 80.0, ..how }).unwrap()
    }

    #[test]
    fn the_camera_waits_where_the_aurora_was() {
        let (p, mut a) = crate::timeline::tests::project(400);
        // Green to the right and half way up, but not from photo 150 to 300, and not at first.
        paint(&mut a, (20..150).chain(300..400), 28..29, 4..5, 100.0);
        for follow in [Follow::All, Follow::Bright, Follow::Large, Follow::Lively] {
            for s in go(&a, &p, Aurora { follow, ..Default::default() }) {
                assert!((s.yaw - yaw(28.0)).abs() < 1.0 && s.pitch > 20.0, "{follow:?}: photo {} looks at {} / {}", s.f, s.yaw, s.pitch);
            }
        }
    }

    #[test]
    fn the_patch_that_is_asked_for_is_followed() {
        let (p, mut a) = crate::timeline::tests::project(400);
        // Small and bright on the left, large in the middle, and one on the right that flickers.
        paint(&mut a, 0..400, 4..5, 4..5, 100.0);
        paint(&mut a, 0..400, 13..18, 3..6, 75.0);
        paint(&mut a, (0..400).step_by(2), 27..28, 4..5, 90.0);
        let at = |follow| go(&a, &p, Aurora { follow, ..Default::default() })[200].yaw;
        for (follow, x) in [(Follow::Bright, 4.0), (Follow::Large, 15.0), (Follow::Lively, 27.0)] {
            assert!((at(follow) - yaw(x)).abs() < 2.0, "{follow:?} looks at {}, not {}", at(follow), yaw(x));
        }
    }

    #[test]
    fn it_goes_over_to_another_patch_as_readily_as_asked() {
        let (p, mut a) = crate::timeline::tests::project(400);
        paint(&mut a, 0..400, 8..9, 4..5, 80.0);
        // Brighter on the other side, for a while.
        paint(&mut a, 180..220, 22..23, 4..5, 110.0);
        let at = |change: f32| go(&a, &p, Aurora { follow: Follow::Bright, change, calm: 0.2, ..Default::default() });
        assert!(at(0.0).iter().all(|s| (s.yaw - yaw(8.0)).abs() < 2.0), "stays");
        let v = at(1.0);
        assert!((v[200].yaw - yaw(22.0)).abs() < 2.0 && (v[100].yaw - yaw(8.0)).abs() < 2.0, "{} {}", v[200].yaw, v[100].yaw);
    }

    #[test]
    fn many_small_patches_do_not_carry_it_round() {
        let (p, mut a) = crate::timeline::tests::project(400);
        // One after the other all around, each the brightest for a while. The first one stays, weaker.
        paint(&mut a, 0..400, 2..3, 4..5, 95.0);
        for k in 0..14 {
            paint(&mut a, 20 + k * 25..45 + k * 25, 2 + 2 * k..3 + 2 * k, 4..5, 110.0);
        }
        let v = go(&a, &p, Aurora { follow: Follow::Bright, change: 0.0, ..Default::default() });
        assert!(v.iter().all(|s| (s.yaw - v[0].yaw).abs() < 25.0), "{} to {}", v[0].yaw, v[399].yaw);
        // Gone for a while, it is waited for, also when there is another.
        let (p, mut a) = crate::timeline::tests::project(400);
        paint(&mut a, (0..150).chain(200..400), 8..9, 4..5, 90.0);
        paint(&mut a, 120..230, 22..23, 4..5, 60.0);
        let v = go(&a, &p, Aurora { follow: Follow::Bright, change: 0.0, ..Default::default() });
        assert!(v.iter().all(|s| (s.yaw - yaw(8.0)).abs() < 2.0));
        // Opposite glows that take turns are panned to, without a jump.
        let (p, mut a) = crate::timeline::tests::project(400);
        paint(&mut a, 0..400, 4..5, 4..5, 90.0);
        paint(&mut a, 200..400, 20..21, 4..5, 160.0);
        let v = go(&a, &p, Aurora { faint: 0.05, ..Default::default() });
        assert!(v.windows(2).all(|w| (w[1].yaw - w[0].yaw).abs() < 20.0));
    }

    #[test]
    fn its_ends_and_edges_can_be_followed() {
        let (p, mut a) = crate::timeline::tests::project(100);
        paint(&mut a, 0..100, 10..22, 3..7, 100.0);
        let at = |along: f32, height: f32| {
            let s = go(&a, &p, Aurora { along, height, ground: 0.0, ..Default::default() })[50];
            (s.yaw, s.pitch)
        };
        let (left, mid, right) = (at(-1.0, 0.0), at(0.0, 0.0), at(1.0, 0.0));
        assert!((left.0 - yaw(10.5)).abs() < 8.0 && (mid.0 - yaw(15.5)).abs() < 1.0 && (right.0 - yaw(20.5)).abs() < 8.0, "{left:?} {mid:?} {right:?}");
        assert!((at(0.5, 0.0).0 - (mid.0 + right.0) / 2.0).abs() < 2.0);
        let (low, high) = (at(0.0, -1.0).1, at(0.0, 1.0).1);
        assert!(low < mid.1 - 8.0 && high > mid.1 + 8.0, "{low} {} {high}", mid.1);
        // Ground stays in the picture when it should.
        let how = Aurora { height: 1.0, ground: 0.3, ..Default::default() };
        assert!((go(&a, &p, how)[50].pitch - 80.0 * 0.2).abs() < 0.1);
    }

    #[test]
    fn calm_ahead_and_zoom_do_what_they_say() {
        let (p, mut a) = crate::timeline::tests::project(400);
        // It jumps to the side in the middle, and is wide from there on.
        paint(&mut a, 0..200, 12..13, 4..5, 100.0);
        paint(&mut a, 200..400, 16..26, 3..6, 100.0);
        // Photos the pan takes.
        let pan = |v: &[Sample]| {
            let (a, b) = (v[0].yaw, v[399].yaw);
            v.iter().filter(|s| (0.1..0.9).contains(&((s.yaw - a) / (b - a)))).count()
        };
        let calm = |calm: f32| pan(&go(&a, &p, Aurora { calm, ..Default::default() }));
        assert!(calm(0.0) < calm(0.5) && calm(0.5) * 3 < calm(1.0), "{} {} {}", calm(0.0), calm(0.5), calm(1.0));
        let begins = |ahead: f32| {
            let v = go(&a, &p, Aurora { ahead, ..Default::default() });
            v.iter().position(|s| s.yaw > (v[0].yaw + v[399].yaw) / 2.0).unwrap()
        };
        assert_eq!((begins(20.0) + 20, begins(-20.0)), (begins(0.0), begins(0.0) + 20));
        let v = go(&a, &p, Aurora { zoom: 1.0, ..Default::default() });
        assert!(v[50].fov < 50.0 && v[350].fov > 80.0, "{} {}", v[50].fov, v[350].fov);
        assert!(go(&a, &p, Aurora::default()).iter().all(|s| (s.fov - 80.0).abs() < 0.01));
    }
}
