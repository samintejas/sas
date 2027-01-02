//! Plays a few phrases on the guitar sounds of the browser, the way a
//! guitarist would, and writes each as a WAV to listen to.
//!
//! `cargo run --release -p sat-compile --example guitars -- <folder> [name]`

use im::Vector;
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Breakpoint, CurveId, Document, Note, NoteCurves, Op, PlacementId, TrackId, apply};
use sat_engine::{Command, engine};

const SR: f64 = 48_000.0;
const BLOCK: usize = 512;

/// Name, sound, beats a minute, knobs of the guitar, and its notes: start
/// and length in beats, pitch, strength, then points of a bend as
/// `beats:semitones`, or `m` for a palm on the strings.
type Phrase = (&'static str, &'static str, f64, &'static [(&'static str, f32)], &'static str);

const PHRASES: &[Phrase] = &[
    ("lead", "singing lead guitar", 84.0, &[], include_str!("guitars/lead.txt")),
    ("slides", "singing lead guitar", 84.0, &[("legato", 1.0), ("glide", 0.1)], include_str!("guitars/slides.txt")),
    ("rhythm", "heavy rhythm guitar", 132.0, &[], include_str!("guitars/rhythm.txt")),
    ("clean", "clean electric guitar", 88.0, &[], include_str!("guitars/arpeggio.txt")),
    ("steel", "steel acoustic guitar", 104.0, &[], include_str!("guitars/strum.txt")),
    ("nylon", "nylon guitar", 88.0, &[], include_str!("guitars/arpeggio.txt")),
    ("bass", "picked bass guitar", 104.0, &[], include_str!("guitars/bass.txt")),
];

fn ticks(beats: f64) -> Ticks {
    Ticks((beats * PPQ as f64).round() as i64)
}

/// The notes of `text` and the curves they follow.
fn read(text: &str) -> (Vec<Note>, Vec<(CurveId, NoteCurves)>) {
    let (mut notes, mut all) = (Vec::new(), Vec::new());
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let w: Vec<&str> = line.split_whitespace().collect();
        let f = |i: usize| w[i].parse::<f64>().expect("a number");
        let mut n = Note {
            start: ticks(f(0)),
            len: ticks(f(1)),
            pitch: f(2) as u8,
            velocity: f(3) as f32,
            chance: 1.0,
            expr: sat_doc::Expr::NONE,
        };
        let mut c = NoteCurves::default();
        let at = |beats: f64, v: f32| Breakpoint { tick: ticks(beats), value: v, curve: sat_doc::Curve::Linear };
        for x in &w[4..] {
            match x.split_once(':') {
                Some((t, v)) => c.bend.push_back(at(t.parse().unwrap(), v.parse().unwrap())),
                None => c.slide.push_back(at(0.0, 0.75)),
            }
        }
        if !c.is_empty() {
            let id = CurveId::new();
            n.expr.curves = Some(id);
            all.push((id, c));
        }
        notes.push(n);
    }
    notes.sort_by_key(|n| (n.start, n.pitch));
    (notes, all)
}

fn song(p: &Phrase) -> (Document, f64) {
    let (_, sound, bpm, knobs, text) = p;
    let mut doc = Document::new(1);
    let (t, op): (TrackId, Op) = Op::add_track("guitar", None, 0);
    let run = |doc: &mut Document, op: Op| drop(apply(doc, op).expect("an op that fits"));
    run(&mut doc, op);
    let lane = doc.tempo_lane;
    let point = Breakpoint { tick: Ticks::ZERO, value: *bpm as f32, curve: sat_doc::Curve::Hold };
    run(&mut doc, Op::SetLanePoints { id: lane, points: Vector::unit(point) });
    let s = sat_modules::library::SOUNDS.iter().find(|s| s.name == *sound).expect("a sound");
    s.ops(&doc, t).into_iter().for_each(|op| run(&mut doc, op));
    let any = sat_modules::library::PATTERNS.iter().find(|p| p.name == "held roots").expect("a pattern");
    let (clip, ops) = any.ops(&doc, t, ticks(4.0), (0.0, 0.0)).expect("a clip");
    ops.into_iter().for_each(|op| run(&mut doc, op));
    let (notes, curves) = read(text);
    let end = notes.iter().map(|n| n.start.0 + n.len.0).max().unwrap_or(0);
    let length = Ticks(end);
    curves.into_iter().for_each(|(id, curves)| run(&mut doc, Op::SetCurves { id, curves }));
    let module = sat_modules::clip_sources(&doc, clip)[0];
    let props = sat_doc::ClipProps { length: Some(length), ..Default::default() };
    run(&mut doc, Op::UpdateClip { id: clip, props });
    run(&mut doc, Op::WritePattern { module, clip, notes: notes.into_iter().collect::<Vector<_>>() });
    let guitar = doc.modules.values().find(|m| m.kind == sat_modules::instrument::GUITAR).expect("a guitar").id;
    for (k, v) in *knobs {
        let target = sat_doc::ParamTarget::Module { module: guitar, param: k.to_string() };
        run(&mut doc, Op::SetValue { target, value: *v });
    }
    let op = Op::AddPlacement { id: PlacementId::new(), clip, start: Ticks::ZERO, offset: Ticks::ZERO, length };
    run(&mut doc, op);
    (doc, end as f64 / PPQ as f64 * 60.0 / bpm + 2.0)
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = args.next().unwrap_or_else(|| ".".into());
    let only = args.next();
    for p in PHRASES.iter().filter(|p| only.as_deref().is_none_or(|o| o == p.0)) {
        let (doc, secs) = song(p);
        let c = sat_compile::compile(&doc, SR, BLOCK).expect("it compiles");
        let (mut e, mut h) = engine(c.schedule, 16);
        h.send(Command::Play).expect("room for a command");
        let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
        let mut out: Vec<u8> = Vec::new();
        let mut peak = 0.0f32;
        for _ in 0..(secs * SR) as usize / BLOCK {
            e.process(&mut l, &mut r);
            for (a, b) in l.iter().zip(&r) {
                peak = peak.max(a.abs()).max(b.abs());
                out.extend(a.to_le_bytes());
                out.extend(b.to_le_bytes());
            }
        }
        println!("{}: {secs:.1} s, peak {:.1} dB", p.0, 20.0 * peak.log10());
        let mut file = b"RIFF".to_vec();
        file.extend((out.len() as u32 + 36).to_le_bytes());
        file.extend(b"WAVEfmt \x10\0\0\0\x03\0\x02\0");
        file.extend((SR as u32).to_le_bytes());
        file.extend((SR as u32 * 8).to_le_bytes());
        file.extend(b"\x08\0\x20\0data");
        file.extend((out.len() as u32).to_le_bytes());
        file.extend(out);
        std::fs::write(format!("{folder}/{}.wav", p.0), file)?;
    }
    Ok(())
}
