//! Lists the recorded instruments in `instruments/` for the library to hold.

use std::fmt::Write;
use std::path::Path;
use std::{env, fs};

/// Rate, channels and length in frames of an Ogg Vorbis file.
fn vorbis(b: &[u8]) -> Option<(u32, u8, u64)> {
    let head = b.windows(7).position(|w| w == b"\x01vorbis")? + 11;
    let rate = u32::from_le_bytes(b.get(head + 1..head + 5)?.try_into().ok()?);
    let last = b.windows(4).rposition(|w| w == b"OggS")?;
    let frames = u64::from_le_bytes(b.get(last + 6..last + 14)?.try_into().ok()?);
    Some((rate, *b.get(head)?, frames))
}

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> =
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    out.sort();
    out
}

fn main() {
    println!("cargo::rerun-if-changed=instruments");
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("instruments");
    let mut out = String::from("&[\n");
    for dir in names(&root).into_iter().filter(|d| root.join(d).is_dir()) {
        let at = root.join(&dir);
        let about = fs::read_to_string(at.join("about.txt")).unwrap();
        let line = |key: &str| {
            let found = about.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(": "));
            found.unwrap_or_else(|| panic!("{dir}/about.txt says no {key}")).to_string()
        };
        let tags: Vec<String> = line("tags").split(", ").map(String::from).collect();
        write!(out, "Recorded {{ dir: {dir:?}, name: {:?}, tags: &{tags:?}, ", line("name")).unwrap();
        write!(out, "from: {:?}, link: {:?}, licence: {:?}, ", line("from"), line("link"), line("licence")).unwrap();
        writeln!(out, "sfz: include_str!({:?}), files: &[", at.join("instrument.sfz")).unwrap();
        for f in names(&at).into_iter().filter(|f| f.ends_with(".ogg")) {
            let path = at.join(&f);
            let Some((rate, channels, frames)) = vorbis(&fs::read(&path).unwrap()) else { panic!("{dir}/{f}") };
            write!(out, "  File {{ name: {f:?}, rate: {rate}, channels: {channels}, frames: {frames}, ").unwrap();
            writeln!(out, "bytes: include_bytes!({path:?}) }},").unwrap();
        }
        out.push_str("] },\n");
    }
    out.push_str("]\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("recorded.rs"), out).unwrap();
}
