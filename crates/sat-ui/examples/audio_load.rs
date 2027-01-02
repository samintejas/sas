//! Audio-thread load of the demo set: plays the whole song through the
//! engine in device-sized callbacks and reports the average and the worst
//! callback against its real-time budget, plus how many callbacks would
//! have missed their deadline (an underrun on a real device).
//!
//! `cargo run --release -p sat-ui --example audio_load -- [callback frames] [rate] [workers]`
//!
//! Workers are threads beside the audio thread (default: none).
//! `SAT_LOAD_SCOPES=1` looks at as many signals as the engine takes, as the patch's scopes do.

use std::time::Instant;

use sat_engine::{Command, engine};

fn main() {
    if cfg!(debug_assertions) {
        eprintln!("note: debug build; run with --release for meaningful numbers");
    }
    let mut args = std::env::args().skip(1);
    let frames: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(256);
    let rate: f64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(48_000.0);
    let workers: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(0);
    let d = if std::env::var_os("SAT_SHOWCASE").is_some() { sat_ui::showcase::song() } else { sat_ui::demo::demo() };
    let mut compiled = sat_compile::compile_with(&d.doc, rate, 1024, d.sounds.sounds()).expect("compiles");
    let end = compiled.tempo.tick_to_secs(sat_compile::song_end(&d.doc).0 as f64);
    // as in the app: always there, on or off
    let probes = std::sync::Arc::new(sat_engine::Probes::default());
    compiled.schedule.set_probes(&probes);
    if std::env::var_os("SAT_LOAD_SCOPES").is_some() {
        let ports = d.doc.cables.values().map(|k| sat_modules::signals::port_key(&k.from));
        probes.show(&ports.collect::<Vec<_>>(), &[]);
    }
    let tasks = compiled.schedule.tasks();
    let (e, mut h) = engine(compiled.schedule, 16);
    let mut e = e.with_workers(workers, || true);
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
    let budget = frames as f64 / rate;
    let n = (end * rate / frames as f64).ceil() as usize;
    let (mut worst, mut late, mut over_half) = (0.0f64, 0, 0);
    let mut times = Vec::with_capacity(n);
    let t = Instant::now();
    for _ in 0..n {
        let b = Instant::now();
        e.process(&mut l, &mut r);
        let s = b.elapsed().as_secs_f64();
        if s > budget * 0.5 && std::env::var("SAT_LOAD_TRACE").is_ok() {
            eprintln!("  callback {} at {:.3} s took {:.0} µs", times.len(), times.len() as f64 * budget, s * 1e6);
        }
        worst = worst.max(s);
        late += (s > budget) as usize;
        over_half += (s > budget * 0.5) as usize;
        times.push(s);
    }
    let avg = t.elapsed().as_secs_f64() / n as f64;
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p99 = times[(n * 99 / 100).min(n - 1)];
    println!("demo set, {:.1} s @ {rate} Hz in {frames}-frame callbacks (budget {:.2} ms)", end, budget * 1e3);
    println!("  {tasks} tasks on the audio thread + {} workers", e.workers());
    println!(
        "  average {:.0} µs ({:.1}%), p99 {:.0} µs ({:.0}%), worst {:.0} µs ({:.0}%)",
        avg * 1e6,
        avg / budget * 100.0,
        p99 * 1e6,
        p99 / budget * 100.0,
        worst * 1e6,
        worst / budget * 100.0
    );
    println!("  callbacks over budget: {late} of {n}; over half the budget: {over_half}");
}
