use otl_core::{analyze::*, ingest, project::Project, timeline::Timeline};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let set = otl_core::catalog::scan(&[a[1].clone().into()]).into_iter().max_by_key(|s| s.files.len()).unwrap();
    let an = ingest::run(&set, &std::path::Path::new(&a[2]).join(&set.id), &Default::default(), &mut |_| {}).unwrap();
    let p = Project::new(set);
    let t = std::time::Instant::now();
    for _ in 0..10 { Timeline::build(&p, &an).unwrap(); }
    println!("timeline {:.1} ms", t.elapsed().as_secs_f32() * 100.0);
    let n = an.stats.len();
    let t = std::time::Instant::now();
    for _ in 0..10 { gains(&an.stats, &vec![true; n], LightPreset::Starlight, 1.0); }
    println!("gains {:.1} ms", t.elapsed().as_secs_f32() * 100.0);
    let tl = Timeline::build(&p, &an).unwrap();
    let t = std::time::Instant::now();
    for i in 0..1000 { otl_core::render::shot(&p, &tl, &an, i as f64 * 0.01, None, Default::default()); }
    println!("shot {:.3} ms", t.elapsed().as_secs_f32());
}
