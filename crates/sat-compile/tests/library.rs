//! Every sound and pattern the browser offers can be heard, and none of
//! them is far louder than the others.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Document, Op, PlacementId, TrackId, apply};
use sat_engine::{Command, engine};
use sat_modules::library::{PATTERNS, Pattern, SOUNDS, Sound};

const SR: f64 = 48_000.0;
const BLOCK: usize = 512;

/// Two bars of `p` on a track with sound `s`: the peak and the rms.
fn hear(s: &Sound, p: &Pattern) -> (f32, f32) {
    let mut doc = Document::new(1);
    let (t, op) = Op::add_track("t", None, 0);
    apply(&mut doc, op).unwrap();
    let all = |doc: &mut Document, ops: Vec<Op>| ops.into_iter().for_each(|op| drop(apply(doc, op).unwrap()));
    let ops = s.ops(&doc, t);
    all(&mut doc, ops);
    place(&mut doc, t, p);
    let c = sat_compile::compile(&doc, SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule, 16);
    assert!(h.send(Command::Play).is_ok());
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let (mut peak, mut sum, mut n) = (0f32, 0f32, 0);
    for _ in 0..(SR as usize * 4 / BLOCK) {
        e.process(&mut l, &mut r);
        for v in l.iter().chain(&r) {
            assert!(v.is_finite());
            peak = peak.max(v.abs());
            sum += v * v;
            n += 1;
        }
    }
    (peak, (sum / n as f32).sqrt())
}

fn place(doc: &mut Document, t: TrackId, p: &Pattern) {
    let bar = Ticks(PPQ * 4);
    let (clip, ops) = p.ops(doc, t, bar, (0.0, 0.0)).unwrap();
    for op in ops {
        apply(doc, op).unwrap();
    }
    let length = Ticks(bar.0 * 2);
    let op = Op::AddPlacement { id: PlacementId::new(), clip, start: Ticks::ZERO, offset: Ticks::ZERO, length };
    apply(doc, op).unwrap();
}

#[test]
fn every_sound_is_heard_at_a_sane_level() {
    let named = |n: &str| PATTERNS.iter().find(|p| p.name == n).unwrap();
    let mut bad = Vec::new();
    for s in SOUNDS {
        let p = match s.tags[0] {
            "drums" => named("four on the floor"),
            "bass" => named("walking octaves"),
            "lead" | "pluck" => named("restless line"),
            _ => named("slow sevenths"),
        };
        let (peak, rms) = hear(s, p);
        eprintln!("{:14} {:16} peak {peak:.2} rms {:.1} dB", s.name, p.name, 20.0 * rms.log10());
        if !(0.05..=1.0).contains(&peak) || rms < 0.006 {
            bad.push(s.name);
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn every_pattern_plays() {
    for p in PATTERNS {
        let s = if p.tags[0] == "drums" { "tight kit" } else { "bright saw" };
        let (peak, _) = hear(SOUNDS.iter().find(|x| x.name == s).unwrap(), p);
        assert!(peak > 0.03, "{}: {peak}", p.name);
    }
}
