//! Renders the demo song to a WAV file, and any of its tracks alone, to
//! balance the mix:
//! `cargo run --release -p sat-ui --example demo_mix <out dir> [<from>..<to>] [track]...`
//! (from and to in bars; `all` is every track that plays).

use sat_doc::{Op, TrackFlag, TrackKind, apply, sat_time::Ticks};
use sat_ui::demo::bars;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    assert!(!args.is_empty(), "an output folder");
    let dir = std::path::PathBuf::from(args.remove(0));
    std::fs::create_dir_all(&dir).unwrap();
    let d = if std::env::var_os("SAT_SHOWCASE").is_some() { sat_ui::showcase::song() } else { sat_ui::demo::demo() };
    let c = sat_compile::compile_with(&d.doc, 48_000.0, 1024, d.sounds.sounds()).unwrap();
    let at: Vec<String> =
        (0..=sat_compile::song_end(&d.doc).0 / bars(1).0).map(|b| c.sample(bars(b)).to_string()).collect();
    std::fs::write(dir.join("bars.txt"), at.join(" ")).unwrap();
    // the song as a project too, to open in the app
    let bundle = dir.join("carrier.signals");
    sat_doc::file::save_bundle(&bundle, &d.doc).unwrap();
    sat_disk::write_sounds(&bundle, &d.doc, d.sounds.sounds()).unwrap();
    let (mut from, mut to) = (Ticks::ZERO, sat_compile::song_end(&d.doc));
    if let Some((a, b)) = args.first().and_then(|a| a.split_once("..")) {
        (from, to) = (bars(a.parse().expect("a bar")), bars(b.parse().expect("a bar")));
        args.remove(0);
    }
    if args == ["all"] {
        args = d.doc.tracks.values().filter(|t| t.kind == TrackKind::Track).map(|t| t.name.clone()).collect();
    }
    let mut jobs = vec![("mix".to_string(), d.doc.clone())];
    for name in args {
        let t = d.doc.tracks.values().find(|t| t.name == name).unwrap_or_else(|| panic!("no track {name}"));
        let mut doc = d.doc.clone();
        apply(&mut doc, Op::SetTrackFlag { id: t.id, flag: TrackFlag::Solo, on: true }).unwrap();
        jobs.push((name, doc));
    }
    // one after the other: each render already uses every core
    for (name, doc) in &jobs {
        let (l, r) =
            sat_compile::render_range(doc, d.sounds.sounds(), 48_000.0, from, to, to == sat_compile::song_end(&d.doc))
                .unwrap();
        let sound = sat_disk::Sample { rate: 48_000.0, l, r };
        sat_disk::encode(&dir.join(format!("{name}.wav")), &sound).unwrap();
    }
}
