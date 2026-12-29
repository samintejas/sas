//! Tries a plugin outside the app: `try_plugin <spec> [seconds]` opens its
//! window, plays it a few notes over a tone and says what happens;
//! `try_plugin --list` lists the installed ones.

use std::time::{Duration, Instant};

use sat_engine::{PlugEvent, Transport};
use sat_plug::{Do, Notice, PlugHost, scan};

const RATE: f64 = 48_000.0;
const BLOCK: usize = 512;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap();
    let exe = exe.parent().and_then(|d| d.parent()).unwrap().join("sat-plughost");
    if args.first().is_none_or(|a| a == "--list") {
        let t = Instant::now();
        let mut k = scan::Known::default();
        let files = scan::files(&scan::folders());
        k.refresh(&exe, &[], &files, &|_| {});
        for p in k.plugins() {
            let kind = if p.found.instrument { "instrument" } else { "effect" };
            println!("{kind:10} {} ({}) {}", p.found.name, p.found.vendor, p.spec);
        }
        println!("{} files in {:?}", files.len(), t.elapsed());
        return;
    }
    let secs: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let t = Instant::now();
    let mut h = match PlugHost::spawn(&exe, &[], &args[0], &[], RATE, BLOCK) {
        Ok(h) => h,
        Err(e) => return println!("failed: {e}"),
    };
    println!(
        "{} loaded in {:?}: {} parameters, latency {}, editor {}",
        h.hello.name,
        t.elapsed(),
        h.hello.params.len(),
        h.hello.latency,
        h.hello.editor
    );
    println!("window: {:?}", h.ask(Do::Open(format!("{} - try", h.hello.name))));
    let mut p = h.processor();
    let (mut n, mut peak, mut missed, mut busy, mut shown) = (0usize, 0f32, 0, Duration::ZERO, 0);
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < secs {
        let mut events = Vec::new();
        if n % 48 == 0 {
            let i = (n / 48) as i32;
            events.push(PlugEvent { at: 0, id: i, kind: PlugEvent::ON, key: 48 + (i as u16 * 5) % 24, value: 0.8 });
        } else if n % 48 == 30 {
            let i = (n / 48) as i32;
            events.push(PlugEvent { at: 9, id: i, kind: PlugEvent::OFF, key: 48 + (i as u16 * 5) % 24, value: 0.0 });
        }
        let song = Transport { beat: n as f64 * BLOCK as f64 / RATE * 2.0, playing: 1, ..Transport::default() };
        let mut l: Vec<f32> = (0..BLOCK).map(|k| ((n * BLOCK + k) as f32 * 0.03).sin() * 0.2).collect();
        let mut r = l.clone();
        let b = Instant::now();
        missed += !p.run(&mut l, &mut r, &[], &events, &song) as u32;
        busy += b.elapsed();
        peak = l.iter().chain(&r).fold(peak, |a, x| a.max(x.abs()));
        n += 1;
        while let Some(note) = h.notice() {
            shown += 1;
            if shown < 12 && !matches!(note, Notice::Params(_)) {
                println!("  {note:?}");
            }
        }
        let due = Duration::from_secs_f64(n as f64 * BLOCK as f64 / RATE);
        std::thread::sleep(due.saturating_sub(start.elapsed()));
    }
    println!(
        "{n} blocks, {missed} missed, {:.1}% busy, peak {peak:.3}, {:?}",
        busy.as_secs_f64() / start.elapsed().as_secs_f64() * 100.0,
        h.status()
    );
    let state = std::env::temp_dir().join("sat-try.state");
    println!(
        "state: {:?}, {} bytes, back: {:?}",
        h.save_state(&state),
        std::fs::metadata(&state).map_or(0, |m| m.len()),
        h.load_state(&state)
    );
    let t = Instant::now();
    drop(p);
    drop(h);
    println!("closed in {:?}", t.elapsed());
}
