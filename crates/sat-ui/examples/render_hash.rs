//! Prints a hash of full renders of the demo and the old demo fixture, to
//! check that an engine change leaves the sound bit for bit the same.
//!
//! `cargo run --release -p sat-ui --example render_hash [dir]`: with a
//! directory, also writes each render there as raw little-endian f32
//! (left then right), for a null test against another build.

use std::hash::{Hash, Hasher};

fn hash(name: &str, d: &sat_ui::demo::Demo) {
    let end = sat_compile::song_end(&d.doc);
    let (l, r) =
        sat_compile::render_range(&d.doc, d.sounds.sounds(), 48_000.0, sat_doc::sat_time::Ticks::ZERO, end, false)
            .unwrap();
    let mut h = std::hash::DefaultHasher::new();
    for x in l.iter().chain(&r) {
        x.to_bits().hash(&mut h);
    }
    println!("{name}: {} frames, hash {:016x}", l.len(), h.finish());
    if let Some(dir) = std::env::args().nth(1) {
        let bytes: Vec<u8> = l.iter().chain(&r).flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.f32")), bytes).unwrap();
    }
}

fn main() {
    hash("demo", &sat_ui::demo::demo());
    hash("fixture", &sat_ui::fixture::fixture());
}
