//! Opens a project as the app does and tells what the preview shows, moment by moment:
//! open <library folder> <project> <width> <height>
use otl_core::{render::Gpu, studio::Studio, viewer::Memory};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let gpu = Gpu::new().unwrap();
    let t = Instant::now();
    // As if some seconds went by on the start screen.
    if let Some(s) = a.get(4) {
        gpu.warm(false);
        std::thread::sleep(Duration::from_secs_f32(s.parse().unwrap()));
    }
    let t0 = t.elapsed();
    let t = Instant::now();
    println!("waited {t0:.1?}");
    let out = Memory::new(gpu.clone(), move |w, h, b| {
        let mean = b.chunks(4).map(|p| p[0] as u64 + p[1] as u64 + p[2] as u64).sum::<u64>() as f64 / (b.len() / 4 * 3) as f64;
        println!("{:6} ms  {w}x{h} brightness {mean:.1}", t.elapsed().as_millis());
    });
    let say = move |v: serde_json::Value| println!("{:6} ms  {}", t.elapsed().as_millis(), v.to_string().chars().take(160).collect::<String>());
    let s = Studio::new(a[0].clone().into(), gpu.clone(), gpu, Box::new(out), (2560, 1280), 64, Arc::new(say));
    let ask = |v: serde_json::Value| println!("{:6} ms  {} -> {}", t.elapsed().as_millis(), v, s.call(&v.to_string()).chars().take(90).collect::<String>());
    ask(json!({"op": "open", "project": a[1]}));
    std::thread::sleep(Duration::from_millis(60));
    ask(json!({"op": "size", "w": a[2].parse::<u32>().unwrap(), "h": a[3].parse::<u32>().unwrap()}));
    for _ in 0..80 {
        s.viewer().tick();
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("{:?}", s.viewer().status());
}
