//! Times the parts of the engine a device must keep up with, and saves what it drew:
//! speed <photo folder> <work folder> [<seconds of steady drawing> [plain]]

use otl_core::render::{shot, Compare, Gpu, Renderer, Uploads};
use otl_core::{export, flow, ingest, jpeg, project::Project, timeline::Timeline};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const STORE: (u32, u32) = (2560, 1280);

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// The middle and the slowest twentieth.
fn spread(mut v: Vec<f64>) -> String {
    v.sort_by(f64::total_cmp);
    format!("{:.1} ms, 95% under {:.1} ms", v[v.len() / 2], v[(v.len() * 95 / 100).min(v.len() - 1)])
}

/// Kilobytes in use now and at most, where the system says.
fn memory() -> String {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let of = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()).unwrap_or(0.0) / 1e3;
    format!("{:.0} MB, at most {:.0} MB", of("VmRSS"), of("VmHWM"))
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let work = PathBuf::from(&a[1]);
    let steady = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(10);
    let set = otl_core::catalog::scan(&[PathBuf::from(&a[0])]).into_iter().max_by_key(|s| s.files.len()).expect("no photos");
    let (n, full) = (set.files.len(), (set.files[0].width, set.files[0].height));
    println!("{n} photos of {}x{}, {} threads", full.0, full.1, rayon::current_num_threads());

    let cache = work.join("cache");
    let _ = std::fs::remove_dir_all(&cache);
    let t = Instant::now();
    let an = ingest::run(&set, &cache, &Default::default(), &mut |_| {})?;
    println!("measured and lined up: {:.0} ms a photo, gaps: {:?}", ms(t) / n as f64, an.gap);

    let bytes = std::fs::read(&set.files[0].path)?;
    println!("full photo, read on one thread: {}", spread((0..5).map(|_| { let t = Instant::now(); jpeg::decode(&bytes).unwrap(); ms(t) }).collect()));
    println!("preview photo, read on one thread: {}", spread((0..n.min(8)).map(|i| { let t = Instant::now(); export::preview_image(&cache, i, STORE).unwrap(); ms(t) }).collect()));

    let t = Instant::now();
    let gpu = Gpu::new()?;
    println!("graphics: {} through {:?}, ready in {:.0} ms", gpu.name, gpu.backend, ms(t));
    let wait = |g: &Arc<Gpu>| { let _ = g.device.poll(wgpu::PollType::wait_indefinitely()); };

    let mut p = Project::new(set.clone());
    // The heaviest way to pass from photo to photo, unless told otherwise.
    if a.get(3).map(String::as_str) != Some("plain") {
        p.blend = otl_core::project::Blend::Flow;
    }
    let tl = Timeline::build_with(&p, &an, &otl_core::ai::ready_in(&cache), false)?;
    let mut r = Renderer::new(gpu.clone(), STORE, n as u32 + 2);
    r.set_overlay(0, || (1, 1, vec![0; 4]));
    let mut put = vec![];
    for i in 0..n {
        let m = export::preview_image(&cache, i, STORE)?;
        let t = Instant::now();
        r.photos.put(&gpu, i as u64, &m.px, &[]);
        wait(&gpu);
        put.push(ms(t));
    }
    println!("preview photo to graphics: {}", spread(put));

    let shots: Vec<_> = (0..(tl.duration() * 60.0) as usize).map(|k| shot(&p, &tl, &an, k as f64 / 60.0, None, Compare::Off)).collect();
    let mut keys: Vec<_> = shots.iter().flat_map(|s| s.flows()).collect();
    keys.sort();
    keys.dedup();
    let mut took = vec![];
    for k in &keys {
        let t = Instant::now();
        let f = export::motion(&cache, &tl, k.0, k.1)?;
        took.push(ms(t));
        r.put_flow(*k, &f);
    }
    if !took.is_empty() {
        println!("motion between two photos ({}x{}): {}", flow::FLOW_W, flow::FLOW_H, spread(took));
    }
    println!("{:.1} s of video, up to {} photos mixed", tl.duration(), shots.iter().map(|s| s.layers.len()).max().unwrap_or(0));

    let mid = &shots[shots.len() / 2];
    for (name, w, h) in [("preview on a phone", 1080, 608), ("whole phone screen", 1080, 2400), ("1080p export", 1920, 1080), ("4K export", 3840, 2160)] {
        let to = r.target(w, h);
        let t = Instant::now();
        r.draw(mid, &to);
        wait(&gpu);
        let first = ms(t);
        let v = shots.iter().cycle().take(90).map(|s| { let t = Instant::now(); r.draw(s, &to); wait(&gpu); ms(t) }).collect();
        println!("draw {name} {w}x{h}: {} (first {first:.0} ms)", spread(v));
        let v = (0..5).map(|_| { let t = Instant::now(); gpu.read(&to, 4).unwrap(); ms(t) }).collect();
        println!("  copy it back: {}", spread(v));
        r.draw(mid, &to);
        let p = r.read_rgb(&to)?;
        std::fs::write(work.join(format!("draw-{w}x{h}.jpg")), jpeg::encode(&p.px, p.w, p.h, 92)?)?;
    }

    // Heat slows a phone down, so the first and last seconds are compared.
    let to = r.target(1080, 2400);
    let (t, mut v) = (Instant::now(), vec![]);
    for s in shots.iter().cycle() {
        let d = Instant::now();
        r.draw(s, &to);
        wait(&gpu);
        v.push(ms(d));
        if t.elapsed() > Duration::from_secs(steady) {
            break;
        }
    }
    let k = (v.len() / 5).max(1);
    println!("{steady} s without a pause: begins at {}, ends at {}", spread(v[..k].to_vec()), spread(v[v.len() - k..].to_vec()));
    println!("memory: {}", memory());
    drop(r);

    let ids = mid.frames();
    let up: Arc<Uploads> = Default::default();
    let mut big = Renderer::new(gpu.clone(), full, ids.len() as u32 + 1);
    big.set_overlay(0, || (1, 1, vec![0; 4]));
    for &i in &ids {
        let m = export::rgba(&std::fs::read(&set.files[i].path)?, full)?;
        let t = Instant::now();
        let u = up.fill(&gpu, &m)?;
        big.photos.put_upload(&gpu, i as u64, &u, &[]);
        wait(&gpu);
        println!("full photo to graphics: {:.0} ms", ms(t));
    }
    for k in mid.flows() {
        big.put_flow(k, &export::motion(&cache, &tl, k.0, k.1)?);
    }
    let to = big.target(3840, 2160);
    println!("draw 4K from full photos: {}", spread((0..30).map(|_| { let t = Instant::now(); big.draw(mid, &to); wait(&gpu); ms(t) }).collect()));
    let p = big.read_rgb(&to)?;
    std::fs::write(work.join("full-4k.jpg"), jpeg::encode(&p.px, p.w, p.h, 92)?)?;
    println!("memory: {}", memory());
    Ok(())
}
