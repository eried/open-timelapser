//! Headless access to the engine, for tests on real photo sets.
use std::path::PathBuf;
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("scan") => {
            for s in otl_core::catalog::scan(&a[1..].iter().map(PathBuf::from).collect::<Vec<_>>()) {
                println!("{} | {} | {} frames | every {} s | {:.1} GB | 360: {}", s.id, s.camera, s.files.len(), s.interval_s, s.bytes() as f64 / 1e9, s.is_360);
            }
        }
        _ => println!("usage: otl scan <folder>..."),
    }
    Ok(())
}
