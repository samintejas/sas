//! Note processors: source modules that take the pitch, gate and velocity of
//! notes and reshape them before they reach a clip (or another processor).
//!
//! A clip fed through a chain of processors plays the chain's output, while
//! its editor edits the notes at the head of the chain, the way a clip runs
//! through note effects. Processors work on one cycle of the clip at a time,
//! so they follow a reseeding generator upstream.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Module, Note};
use sat_dsp::scale;

use crate::spec::{ParamSpec, RATE_LABELS, Unit, p, rate_ticks};
use crate::{PortKind, PortSpec, shared};

/// Shifts pitch by semitones and octaves.
pub const TRANSPOSE: &str = "transpose";
/// Snaps notes to a scale, and moves them along it.
pub const SCALE: &str = "scale";
/// Plays notes late, early, louder and softer over the steps of a bar.
pub const GROOVE: &str = "groove";
/// Turns each note into a chord.
pub const CHORD: &str = "chord";
/// Plays held notes one at a time.
pub const ARP: &str = "arp";
/// Lets each note through with a probability, new each time round.
pub const CHANCE: &str = "chance";
/// Scales, offsets and randomises velocity.
pub const VELOCITY: &str = "velocity";
/// Adds two note streams together.
pub const MERGE_NOTES: &str = "merge_notes";

/// Note processors that can be added to a source grid: kind and label.
pub const MODULES: [(&str, &str); 8] = [
    (TRANSPOSE, "transpose"),
    (SCALE, "scale"),
    (GROOVE, "groove"),
    (CHORD, "chord"),
    (ARP, "arp"),
    (CHANCE, "chance"),
    (VELOCITY, "velocity"),
    (MERGE_NOTES, "merge"),
];

/// Is `kind` a note processor?
pub fn is_processor(kind: &str) -> bool {
    MODULES.iter().any(|(k, _)| *k == kind)
}

const fn into(key: &'static str) -> PortSpec {
    PortSpec { key, kind: PortKind::Mod, input: true }
}

/// Ports of a merge before those its [`crate::MORE`] switch shows.
pub(crate) const MERGE_FIRST: usize = 9;

/// The ports of a processor: pitch, gate and velocity in and out.
pub fn ports(kind: &str) -> &'static [PortSpec] {
    use crate::out;
    const ONE: [PortSpec; 6] = [into("pitch"), into("gate"), into("vel"), out("pitch"), out("gate"), out("vel")];
    const TWO: [PortSpec; 18] = [
        into("pitch 1"),
        into("gate 1"),
        into("vel 1"),
        into("pitch 2"),
        into("gate 2"),
        into("vel 2"),
        out("pitch"),
        out("gate"),
        out("vel"),
        into("pan 1"),
        into("pressure 1"),
        into("slide 1"),
        into("pan 2"),
        into("pressure 2"),
        into("slide 2"),
        out("pan"),
        out("pressure"),
        out("slide"),
    ];
    const CLOCKED: [PortSpec; 8] =
        [ONE[0], ONE[1], ONE[2], crate::clocked::CLOCK_IN, crate::clocked::RESET_IN, ONE[3], ONE[4], ONE[5]];
    match kind {
        MERGE_NOTES => &TWO,
        ARP => &CLOCKED,
        k if is_processor(k) => &ONE,
        _ => &[],
    }
}

/// The rows of notes a processor takes, each by what its ports' keys end in.
pub fn sides(kind: &str) -> &'static [&'static str] {
    match kind {
        MERGE_NOTES => &[" 1", " 2"],
        k if is_processor(k) => &[""],
        _ => &[],
    }
}

/// The inputs of a processor that take notes, in order: of each side the
/// gate, then the pitch and the velocity.
pub fn note_ins(kind: &str) -> impl Iterator<Item = &'static PortSpec> {
    let ports = ports(kind);
    let of = move |side: &'static str, sig: &str| {
        let key = format!("{sig}{side}");
        ports.iter().find(move |p| p.input && p.key == key)
    };
    sides(kind).iter().flat_map(move |s| ["gate", "pitch", "vel"].into_iter().filter_map(move |k| of(s, k)))
}

/// Chord shapes, in choice order.
pub const CHORDS: &[&str] =
    &["octave", "fifth", "major", "minor", "sus2", "sus4", "maj7", "min7", "dom7", "dim", "triad"];
const SHAPES: [&[i32]; 10] = [
    &[0, 12],
    &[0, 7],
    &[0, 4, 7],
    &[0, 3, 7],
    &[0, 2, 7],
    &[0, 5, 7],
    &[0, 4, 7, 11],
    &[0, 3, 7, 10],
    &[0, 4, 7, 10],
    &[0, 3, 6],
];

/// Arp orders, in choice order.
pub const ARP_MODES: &[&str] = &["up", "down", "up-down", "random", "as played"];

/// Strum offsets between chord notes, in choice order.
pub const STRUMS: &[&str] = &["off", "1/64", "1/32", "1/16"];

/// The parameters of a processor, in knob order.
pub fn params(kind: &str) -> &'static [ParamSpec] {
    const TRANSPOSE_P: [ParamSpec; 2] =
        [p("semis", "semis", -24.0, 24.0, 0.0, Unit::Semis), p("octave", "octave", -3.0, 3.0, 0.0, Unit::Int)];
    const SCALE_P: [ParamSpec; 5] = [
        p(shared::SHARE, "uses", 0.0, shared::WHOSE_MAX, 0.0, Unit::Choice(shared::WHOSE)),
        p("root", "root", 0.0, 11.0, 0.0, Unit::Choice(scale::ROOTS)),
        p("scale", "scale", 0.0, 13.0, 1.0, Unit::Choice(scale::NAMES)),
        p("shift", "degrees", -14.0, 14.0, 0.0, Unit::Int),
        p(shared::MOVE, "notes", 0.0, 1.0, 0.0, Unit::Choice(&["stay", "move"])),
    ];
    const GROOVE_P: [ParamSpec; 6] = {
        let k = crate::groove::KNOBS;
        let uses = p(shared::SHARE, "uses", 0.0, shared::WHOSE_MAX, 0.0, Unit::Choice(shared::WHOSE));
        [uses, k[0], k[1], k[2], k[3], k[4]]
    };
    const CHORD_P: [ParamSpec; 6] = [
        p("chord", "chord", 0.0, 10.0, 2.0, Unit::Choice(CHORDS)),
        p("inversion", "inversion", 0.0, 3.0, 0.0, Unit::Int),
        p("strum", "strum", 0.0, 3.0, 0.0, Unit::Choice(STRUMS)),
        p("root", "key root", 0.0, 11.0, 0.0, Unit::Choice(scale::ROOTS)),
        p("scale", "key", 0.0, 13.0, 1.0, Unit::Choice(scale::NAMES)),
        p(shared::SHARE, "uses", 0.0, shared::WHOSE_MAX, 0.0, Unit::Choice(shared::WHOSE)),
    ];
    const ARP_P: [ParamSpec; 4] = [
        p("rate", "rate", 0.0, 3.0, 1.0, Unit::Choice(&RATE_LABELS)),
        p("mode", "mode", 0.0, 4.0, 0.0, Unit::Choice(ARP_MODES)),
        p("octaves", "octaves", 1.0, 4.0, 1.0, Unit::Int),
        p("gate", "gate", 0.05, 1.0, 0.5, Unit::Percent),
    ];
    const CHANCE_P: [ParamSpec; 1] = [p("chance", "chance", 0.0, 1.0, 0.5, Unit::Percent)];
    const VELOCITY_P: [ParamSpec; 3] = [
        p("scale", "scale", 0.0, 2.0, 1.0, Unit::Percent),
        p("offset", "offset", -1.0, 1.0, 0.0, Unit::Bipolar),
        p("random", "random", 0.0, 1.0, 0.0, Unit::Percent),
    ];
    match kind {
        TRANSPOSE => &TRANSPOSE_P,
        SCALE => &SCALE_P,
        GROOVE => &GROOVE_P,
        CHORD => &CHORD_P,
        ARP => &ARP_P,
        CHANCE => &CHANCE_P,
        VELOCITY => &VELOCITY_P,
        MERGE_NOTES => &[crate::MORE_P],
        _ => &[],
    }
}

fn get(m: &Module, key: &str) -> f32 {
    let s = params(&m.kind).iter().find(|s| s.key == key);
    s.map_or(0.0, |s| s.clamp(m.params.get(key).copied().unwrap_or(s.default)))
}

fn pitch(p: i32) -> u8 {
    p.clamp(0, 127) as u8
}

/// Sorts by start then pitch and keeps one note per (start, pitch).
pub(crate) fn tidy(mut v: Vec<Note>) -> Vec<Note> {
    v.sort_by(|a, b| a.start.cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    v.dedup_by(|b, a| a.start == b.start && a.pitch == b.pitch);
    v
}

/// A random number in 0–1 from a seed and a counter.
pub(crate) fn unit(seed: u64, i: u64) -> f32 {
    (crate::turing::mix(seed ^ crate::turing::mix(i)) >> 40) as f32 / (1u64 << 24) as f32
}

/// Calls `out` with what processor `m` (with macros resolved) makes of note
/// `n` in a clip of length `len`: for those that take one note at a time.
/// Nothing here allocates.
pub(crate) fn each(m: &Module, n: Note, len: Ticks, seed: u64, out: &mut impl FnMut(Note)) {
    match m.kind.as_str() {
        TRANSPOSE => {
            let d = get(m, "semis") as i32 + 12 * get(m, "octave") as i32;
            out(Note { pitch: pitch(n.pitch as i32 + d), ..n });
        }
        SCALE => {
            let (root, sc, shift) = (get(m, "root") as i32, get(m, "scale") as usize, get(m, "shift") as i32);
            out(Note { pitch: pitch(scale::step(n.pitch as i32, shift, root, sc)), ..n });
        }
        CHORD => {
            let shape = get(m, "chord") as usize;
            let strum = [0, PPQ / 16, PPQ / 8, PPQ / 4][get(m, "strum") as usize];
            let (root, sc) = (get(m, "root") as i32, get(m, "scale") as usize);
            let inv = get(m, "inversion") as usize;
            let (mut iv, size) = ([0; 4], SHAPES.get(shape).map_or(3, |s| s.len()));
            for (k, d) in iv[..size].iter_mut().enumerate() {
                *d = match SHAPES.get(shape) {
                    Some(s) => s[k],
                    // a triad built from the key: root, third and fifth degrees
                    None => scale::step(n.pitch as i32, 2 * k as i32, root, sc) - n.pitch as i32,
                };
            }
            let iv = &mut iv[..size];
            // each inversion lifts the lowest note an octave
            for _ in 0..inv.min(iv.len() - 1) {
                iv[0] += 12;
                iv.sort_unstable();
            }
            // an inverted chord drops an octave, so it stays around the played note
            let drop = if inv > 0 { 12 } else { 0 };
            for (k, d) in iv.iter().enumerate() {
                let start = Ticks((n.start.0 + strum * k as i64).min(len.0 - 1).max(0));
                let len_k = Ticks((n.len.0 - (start.0 - n.start.0)).max(1));
                out(Note { start, len: len_k, pitch: pitch(n.pitch as i32 + d - drop), ..n });
            }
        }
        GROOVE => out(crate::groove::played(m, n, len, seed)),
        CHANCE => out(Note { chance: n.chance * get(m, "chance"), ..n }),
        VELOCITY => {
            let (k, off, rnd) = (get(m, "scale"), get(m, "offset"), get(m, "random"));
            let jitter = (unit(seed, (n.start.0 as u64) << 7 | n.pitch as u64) * 2.0 - 1.0) * rnd;
            out(Note { velocity: (n.velocity * k + off + jitter).clamp(0.01, 1.0), ..n });
        }
        _ => out(n),
    }
}

/// How far from a note what [`each`] makes of it may start: earlier, later.
pub(crate) fn reach(kind: &str) -> (i64, i64) {
    match kind {
        // (half a sixteenth to the step it is on, and the most that shifts)
        GROOVE => (PPQ / 4, PPQ / 2),
        CHORD => (0, 3 * PPQ / 4),
        _ => (0, 0),
    }
}

/// The notes processor `m` (with macros resolved) makes from `inputs` (one
/// list per input port, in port order) for a clip of length `len`. `seed`
/// is the clip's seed for this cycle.
pub fn process(m: &Module, inputs: &[Vec<Note>], len: Ticks, seed: u64) -> Vec<Note> {
    if m.kind == ARP {
        return inputs.first().map(|n| arp(m, n, len, seed)).unwrap_or_default();
    }
    let mut out = Vec::new();
    for n in inputs.iter().flatten() {
        each(m, *n, len, seed, &mut |n| out.push(n));
    }
    tidy(out)
}

/// Steps before an arp plays `held` notes over again; `None` when it never
/// does (random).
pub(crate) fn arp_round(m: &Module, held: usize) -> Option<usize> {
    let n = held * get(m, "octaves") as usize;
    match get(m, "mode") as usize {
        2 if n > 1 => Some(2 * n - 2),
        3 => None,
        _ => Some(n.max(1)),
    }
}

fn arp(m: &Module, input: &[Note], len: Ticks, seed: u64) -> Vec<Note> {
    let rate = rate_ticks(get(m, "rate"));
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut t = 0;
    while t < len.0 {
        let mut held: Vec<Note> = input.iter().filter(|n| n.start.0 <= t && t < n.start.0 + n.len.0).copied().collect();
        match arp_step(m, &mut held, t, i, seed) {
            Some(n) => {
                out.push(n);
                i += 1;
            }
            None => i = 0,
        }
        t += rate;
    }
    out
}

/// What an arp plays at `t`, its `i`th step since notes were `held`.
pub(crate) fn arp_step(m: &Module, held: &mut [Note], t: i64, i: usize, seed: u64) -> Option<Note> {
    let mode = get(m, "mode") as usize;
    // as played: by start; otherwise low to high, then repeated up the octaves
    if mode != 4 {
        held.sort_unstable_by_key(|n| (n.pitch, n.start.0));
    }
    let n = held.len() * get(m, "octaves") as usize;
    if n == 0 {
        return None;
    }
    let k = match mode {
        1 => n - 1 - i % n,
        2 if n > 1 => {
            let period = 2 * n - 2;
            let j = i % period;
            if j < n { j } else { period - j }
        }
        3 => (unit(seed, t as u64) * n as f32) as usize % n,
        _ => i % n,
    };
    // each step keeps its held note's velocity and expressions
    let from = held[k % held.len()];
    let up = 12 * (k / held.len()) as i32;
    Some(Note { start: Ticks(t), len: arp_len(m), pitch: pitch(from.pitch as i32 + up), chance: 1.0, ..from })
}

/// How long an arp's notes are.
pub(crate) fn arp_len(m: &Module) -> Ticks {
    Ticks(((rate_ticks(get(m, "rate")) as f32 * get(m, "gate")).round() as i64).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::ModuleId;

    fn module(kind: &str, set: &[(&str, f32)]) -> Module {
        let mut params = crate::default_params(kind);
        for (k, v) in set {
            params.insert(k.to_string(), *v);
        }
        Module {
            id: ModuleId::new(),
            zone: sat_doc::ZoneId::new(),
            kind: kind.into(),
            name: kind.into(),
            params,
            pos: (0.0, 0.0),
            audio: None,
            plugin: None,
            plugin_state: None,
            plugin_knobs: Default::default(),
            slices: Default::default(),
            map: Default::default(),
            text: String::new(),
            watch: None,
            row: false,
        }
    }

    fn n(start16: i64, len16: i64, pitch: u8) -> Note {
        Note {
            start: Ticks::sixteenths(start16),
            len: Ticks::sixteenths(len16),
            pitch,
            velocity: 0.8,
            chance: 1.0,
            expr: sat_doc::Expr::NONE,
        }
    }

    fn pitches(v: &[Note]) -> Vec<u8> {
        v.iter().map(|n| n.pitch).collect()
    }

    const BAR: Ticks = Ticks(PPQ * 4);

    #[test]
    fn transpose_and_scale_move_pitches() {
        let t = module(TRANSPOSE, &[("semis", 2.0), ("octave", -1.0)]);
        assert_eq!(pitches(&process(&t, &[vec![n(0, 1, 60)]], BAR, 0)), vec![50]);
        // c# and f# into c major, then up two degrees
        let s = module(SCALE, &[("shift", 2.0)]);
        assert_eq!(pitches(&process(&s, &[vec![n(0, 1, 61), n(1, 1, 66)]], BAR, 0)), vec![64, 69]);
        // pitches stay in range
        let t = module(TRANSPOSE, &[("octave", 3.0)]);
        assert_eq!(pitches(&process(&t, &[vec![n(0, 1, 120)]], BAR, 0)), vec![127]);
    }

    #[test]
    fn chords_stack_invert_and_strum() {
        let c = module(CHORD, &[]);
        assert_eq!(pitches(&process(&c, &[vec![n(0, 4, 60)]], BAR, 0)), vec![60, 64, 67]);
        let c = module(CHORD, &[("inversion", 1.0)]);
        assert_eq!(pitches(&process(&c, &[vec![n(0, 4, 60)]], BAR, 0)), vec![52, 55, 60]);
        // a key triad on d in c major is d minor
        let c = module(CHORD, &[("chord", 10.0)]);
        assert_eq!(pitches(&process(&c, &[vec![n(0, 4, 62)]], BAR, 0)), vec![62, 65, 69]);
        let c = module(CHORD, &[("strum", 3.0)]);
        let v = process(&c, &[vec![n(0, 4, 60)]], BAR, 0);
        assert_eq!(v.iter().map(|n| n.start.0).collect::<Vec<_>>(), vec![0, 240, 480]);
        assert_eq!(v[2].len, Ticks(480), "strummed notes end together");
    }

    #[test]
    fn the_arp_steps_through_held_notes() {
        let chord = [vec![n(0, 8, 64), n(0, 8, 60), n(0, 8, 67)]];
        let a = module(ARP, &[]);
        let v = process(&a, &chord, BAR, 0);
        assert_eq!(pitches(&v), vec![60, 64, 67, 60, 64, 67, 60, 64], "up, 1/16, only while held");
        assert_eq!(v[1].start, Ticks::sixteenths(1));
        let a = module(ARP, &[("mode", 2.0), ("octaves", 2.0)]);
        assert_eq!(pitches(&process(&a, &chord, BAR, 0)), vec![60, 64, 67, 72, 76, 79, 76, 72]);
        let a = module(ARP, &[("mode", 1.0), ("rate", 2.0)]);
        assert_eq!(pitches(&process(&a, &chord, BAR, 0)), vec![67, 64, 60, 67]);
        let a = module(ARP, &[("mode", 3.0)]);
        let r1 = process(&a, &chord, BAR, 1);
        assert_eq!(r1, process(&a, &chord, BAR, 1), "seeded");
        assert!(r1.iter().all(|n| [60, 64, 67].contains(&n.pitch)));
    }

    #[test]
    fn chance_velocity_and_merge() {
        let c = module(CHANCE, &[("chance", 0.5)]);
        let v = process(&c, &[vec![Note { chance: 0.5, ..n(0, 1, 60) }]], BAR, 0);
        assert_eq!(v[0].chance, 0.25);
        let vel = module(VELOCITY, &[("scale", 0.5), ("offset", 0.1)]);
        assert!((process(&vel, &[vec![n(0, 1, 60)]], BAR, 0)[0].velocity - 0.5).abs() < 1e-6);
        let vel = module(VELOCITY, &[("random", 0.3)]);
        let v = process(&vel, &[(0..16).map(|i| n(i, 1, 60)).collect()], BAR, 7);
        assert!(v.iter().any(|n| n.velocity != 0.8) && v.iter().all(|n| (n.velocity - 0.8).abs() <= 0.3 + 1e-6));
        let m = module(MERGE_NOTES, &[]);
        let v = process(&m, &[vec![n(0, 1, 60), n(2, 1, 62)], vec![n(0, 1, 60), n(1, 1, 64)]], BAR, 0);
        assert_eq!(pitches(&v), vec![60, 64, 62]);
    }
}
