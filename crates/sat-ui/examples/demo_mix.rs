//! Renders the demo song to a WAV file, and any of its tracks alone, to
//! balance the mix:
//! `cargo run --release -p sat-ui --example demo_mix <out dir> [track]...`.

use sat_doc::{Op, TrackFlag, apply, sat_time::Ticks};

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().expect("an output folder"));
    let d = sat_ui::demo::demo();
    let end = sat_compile::song_end(&d.doc);
    let render = |doc: &sat_doc::Document, name: &str| {
        let (l, r) = sat_compile::render_range(doc, d.sounds.sounds(), 48_000.0, Ticks::ZERO, end, false).unwrap();
        sat_disk::encode(&dir.join(format!("{name}.wav")), &sat_disk::Sample { rate: 48_000.0, l, r }).unwrap();
    };
    render(&d.doc, "mix");
    for name in args {
        let t = d.doc.tracks.values().find(|t| t.name == name).unwrap_or_else(|| panic!("no track {name}"));
        let mut doc = d.doc.clone();
        apply(&mut doc, Op::SetTrackFlag { id: t.id, flag: TrackFlag::Solo, on: true }).unwrap();
        render(&doc, &name);
    }
}
