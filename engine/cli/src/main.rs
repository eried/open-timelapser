//! Headless access to the engine, for tests on real photo sets.
use anyhow::Context;
use otl_core::awake::Awake;
use otl_core::catalog::{self, SetInfo};
use std::path::PathBuf;

const USAGE: &str = "usage:
  otl scan <folder>...
  otl analyse <folder> <set> <cache>
  otl check <folder>
  otl export <folder> <set> <cache> <preset> <out.mp4> [<edit.json>]
  otl clip <file.OSV> <folder>
<set> is how the name of a set begins, as scan shows it.
<preset> is vertical, flat, flat4k, planet or full360.";

/// Whether this is a command with all the words it needs.
fn complete(a: &[String]) -> bool {
    let more = match a.first().map(String::as_str) {
        Some("scan" | "check") => 1,
        Some("clip") => 2,
        Some("analyse") => 3,
        Some("export") => 5,
        _ => return false,
    };
    a.len() > more
}

fn find(root: &str, name: &str) -> anyhow::Result<SetInfo> {
    catalog::scan(&[PathBuf::from(root)]).into_iter().find(|s| s.id.starts_with(name)).with_context(|| format!("No timelapse in {root} begins with {name}."))
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if !complete(&a) {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    match a.first().map(String::as_str) {
        Some("scan") => {
            for s in otl_core::catalog::scan(&a[1..].iter().map(PathBuf::from).collect::<Vec<_>>()) {
                println!("{} | {} | {} frames | every {} s | {:.1} GB | 360: {}", s.id, s.camera, s.files.len(), s.interval_s, s.bytes() as f64 / 1e9, s.is_360);
            }
        }
        Some("analyse") => analyse(&a[1], &a[2], &a[3])?,
        Some("check") => check(&a[1])?,
        Some("export") => export(&a[1..])?,
        _ => clip(&a[1], &a[2])?,
    }
    Ok(())
}

fn analyse(root: &str, stamp: &str, cache: &str) -> anyhow::Result<()> {
    use otl_core::{analyze::*, ingest};
    let set = find(root, stamp)?;
    let t = std::time::Instant::now();
    let a = ingest::run(&set, &PathBuf::from(cache).join(&set.id), &Default::default(), &mut |_| {})?;
    let n = a.stats.len();
    println!("{} frames in {:.1} s, gap filling: {:?}", n, t.elapsed().as_secs_f32(), a.gap);
    if a.fov > 0.0 {
        println!("lens found: {:.1} degrees", a.fov);
    }
    let v = judge(&a.stats, &a.matches, 0.15);
    let list = |f: &dyn Fn(&Verdict) -> bool| v.iter().enumerate().filter(|(_, v)| f(v)).map(|(i, _)| i + 1).collect::<Vec<_>>();
    println!("out: {:?}", list(&|v| matches!(v, Verdict::Out { .. })));
    println!("review: {:?}", list(&|v| matches!(v, Verdict::Review { .. })));
    let px = set.files[0].width as f32 / 360.0;
    let m: Vec<_> = a.matches.iter().flatten().collect();
    let mut conf: Vec<f32> = m.iter().map(|m| m.conf).collect();
    conf.sort_by(f32::total_cmp);
    if conf.is_empty() {
        println!("no photo could be lined up");
        return Ok(());
    }
    println!("match quality: lowest {:.2}, 5% {:.2}, middle {:.2}", conf[0], conf[conf.len() / 20], conf[conf.len() / 2]);
    for (name, f) in [("pitch", 0), ("yaw", 1), ("roll", 2)] {
        let mut d: Vec<f32> = m.iter().filter(|m| m.conf > 0.35).map(|m| m.pose.arr()[f] * px).collect();
        d.sort_by(f32::total_cmp);
        if let (Some(low), Some(high)) = (d.first(), d.last()) {
            println!("{name}: {low:.1} to {high:.1} px at full size");
        }
    }
    let g = gains(&a.stats, &v.iter().map(|v| *v == Verdict::Good).collect::<Vec<_>>(), LightPreset::Starlight, 1.0);
    let smooth = |f: &dyn Fn(usize) -> f32, i: usize| {
        let mut w: Vec<f32> = (i.saturating_sub(4)..(i + 5).min(n)).filter(|&j| v[j] == Verdict::Good).map(f).collect();
        w.sort_by(f32::total_cmp);
        w.get(w.len() / 2).copied().unwrap_or(0.0)
    };
    let rise = |f: &dyn Fn(usize) -> f32| (0..n).map(|i| smooth(f, i)).fold(0.0, f32::max) / smooth(f, 0);
    println!("sky rise: {:.2}x before, {:.2}x after", rise(&|i| a.stats[i].sky), rise(&|i| a.stats[i].sky * g[i][1]));
    let flick = |f: &dyn Fn(usize) -> f32| {
        let mut d: Vec<f32> = (1..n).filter(|&i| v[i] == Verdict::Good && v[i - 1] == Verdict::Good).map(|i| (f(i) / f(i - 1) - 1.0).abs() * 100.0).collect();
        d.sort_by(f32::total_cmp);
        if d.is_empty() { (0.0, 0.0) } else { (d[d.len() / 2], d[d.len() * 95 / 100]) }
    };
    println!("ground flicker %: {:.2?} before, {:.2?} after (middle, 95%)", flick(&|i| a.stats[i].ground), flick(&|i| a.stats[i].ground * g[i][1]));
    Ok(())
}

/// `edit.json` holds the parts of the project to change, for example {"view":{"yaw":90}}.
fn export(a: &[String]) -> anyhow::Result<()> {
    use otl_core::{export::*, ingest, project::Project, render::Gpu};
    let preset: Preset = serde_json::from_value(a[3].as_str().into()).context("There is no such preset.")?;
    let set = find(&a[0], &a[1])?;
    let _awake = Awake::now();
    let cache = PathBuf::from(&a[2]).join(&set.id);
    let analysis = ingest::run(&set, &cache, &Default::default(), &mut |_| {})?;
    let mut p = Project::new(set);
    if analysis.fov > 0.0 {
        let set = otl_core::catalog::SetInfo { fov: analysis.fov, ..(*p.set).clone() };
        p.set_width(&std::sync::Arc::new(set), analysis.fov);
    }
    if let Some(f) = a.get(5) {
        let mut v = serde_json::to_value(&p)?;
        merge(&mut v, serde_json::from_slice(&std::fs::read(f)?)?);
        p = serde_json::from_value(v)?;
        p.tidy();
        // The speed is made from the song, as the app does it.
        if let Some(song) = p.music.path.clone().filter(|_| p.music.follow) {
            p.music.hear(&otl_core::audio::listen(song.as_ref())?);
            p.speed = otl_core::tools::song_lane(&p, &analysis)?;
            println!("{} beats, {} points in the Timing lane", p.music.beats.len(), p.speed.points.len());
        }
    }
    let gpu = Gpu::new()?;
    let job = Job { project: &p, analysis: &analysis, cache: &cache, preset, size: None, fps: FPS, out: &|_, _| PathBuf::from(&a[4]), ai: false, open: otl_core::encode::open, notes: None, make_room: &|| () };
    let r = run(&gpu, &job, &Default::default(), &mut |_, _| {})?;
    println!("{}: {} x {}, {} pictures, {:.1} s of video in {:.1} s ({:.0} per second), {:.0} MB, on {}", r.path.display(), r.w, r.h, r.frames, r.seconds, r.took, r.frames as f64 / r.took, r.bytes as f64 / 1e6, gpu.name);
    if !r.poor.is_empty() {
        println!("damaged photos, shown from their previews: {:?}", r.poor);
    }
    if r.soft {
        println!("the photos were made smaller, as the graphics card has too little memory");
    }
    println!("{:.1?}", r.waits);
    Ok(())
}

fn merge(a: &mut serde_json::Value, b: serde_json::Value) {
    match (a, b) {
        // Choices such as {"rate": 30} are replaced whole.
        (serde_json::Value::Object(a), serde_json::Value::Object(b)) if !(a.len() == 1 && b.len() == 1) => b.into_iter().for_each(|(k, v)| merge(a.entry(k).or_insert(serde_json::Value::Null), v)),
        (a, b) => *a = b,
    }
}

/// Joins the two lenses of an Osmo clip into 360 photos.
fn clip(file: &str, out: &str) -> anyhow::Result<()> {
    let _awake = Awake::now();
    let out = PathBuf::from(out);
    let t = std::time::Instant::now();
    let mut src = otl_core::osv::MfSource::open(file.as_ref(), None)?;
    let r = otl_core::osv::to_photos(&mut src, 1, otl_core::osv::OUT, &out, &out.join("lenses"), otl_core::render::Gpu::new()?, &Default::default(), &mut |_, _| {})?;
    println!("{} of {} photos in {:.1} s: {}", r.made, r.wanted, t.elapsed().as_secs_f32(), r.dir.display());
    Ok(())
}

/// Decodes every photo in full.
fn check(root: &str) -> anyhow::Result<()> {
    use rayon::prelude::*;
    let t = std::time::Instant::now();
    let files: Vec<PathBuf> = otl_core::catalog::scan(&[PathBuf::from(root)]).into_iter().flat_map(|s| s.files).map(|f| f.path).collect();
    let bad: Vec<String> = files.par_iter().filter_map(|f| otl_core::jpeg::decode(&std::fs::read(f).ok()?).err().map(|e| format!("{}: {e:#}", f.display()))).collect();
    println!("{} photos in {:.1} s, {} damaged", files.len(), t.elapsed().as_secs_f32(), bad.len());
    bad.iter().for_each(|b| println!("  {b}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_needs_all_its_words() {
        let ok = |s: &str| complete(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert!(ok("scan a") && ok("scan a b") && ok("analyse a b c") && ok("check a") && ok("export a b c vertical d.mp4") && ok("export a b c flat d.mp4 e.json") && ok("clip a b"));
        assert!(!ok("") && !ok("fly") && !ok("scan") && !ok("analyse a b") && !ok("export") && !ok("export a b c vertical") && !ok("clip a"));
    }

    #[test]
    fn an_unknown_set_is_said_plainly() {
        let e = find("nowhere at all", "2026").unwrap_err().to_string();
        assert!(e.contains("begins with 2026"), "{e}");
    }
}
