//! Grooves: how sixteen steps play, each a little late or early and a
//! little louder or softer. A groove module applies one to the notes that
//! pass through it: the song's, one saved under a name, or its own (see
//! [`crate::shared`]). How strongly is up to the module's knobs.

use im::OrdMap;
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{ClipId, Document, Groove, Module, ModuleId, Note, Op, ParamTarget};

use crate::notefx::GROOVE;
use crate::spec::{ParamSpec, Unit, p};

/// Steps in a groove: a bar of sixteenths.
pub const STEPS: usize = 16;
/// How far a step may play before or after its place, in sixteenths.
pub const SHIFT: (f32, f32) = (-0.45, 0.9);
/// The groove a song starts with.
pub const FIRST: &str = "mpc 16-57";

const fn shift(key: &'static str) -> ParamSpec {
    p(key, "shift", SHIFT.0, SHIFT.1, 0.0, Unit::Bipolar)
}

const fn loud(key: &'static str) -> ParamSpec {
    p(key, "accent", -1.0, 1.0, 0.0, Unit::Bipolar)
}

/// Each step's shift.
static SHIFTS: [ParamSpec; STEPS] = [
    shift("s0"),
    shift("s1"),
    shift("s2"),
    shift("s3"),
    shift("s4"),
    shift("s5"),
    shift("s6"),
    shift("s7"),
    shift("s8"),
    shift("s9"),
    shift("s10"),
    shift("s11"),
    shift("s12"),
    shift("s13"),
    shift("s14"),
    shift("s15"),
];

/// Each step's accent.
static ACCENTS: [ParamSpec; STEPS] = [
    loud("v0"),
    loud("v1"),
    loud("v2"),
    loud("v3"),
    loud("v4"),
    loud("v5"),
    loud("v6"),
    loud("v7"),
    loud("v8"),
    loud("v9"),
    loud("v10"),
    loud("v11"),
    loud("v12"),
    loud("v13"),
    loud("v14"),
    loud("v15"),
];

/// The groove's knobs.
pub const KNOBS: [ParamSpec; 5] = [
    p("quantize", "quantize", 0.0, 1.0, 0.0, Unit::Percent),
    p("timing", "timing", 0.0, 1.0, 1.0, Unit::Percent),
    p("velocity", "velocity", -1.0, 1.0, 0.6, Unit::Bipolar),
    p("random", "random", 0.0, 1.0, 0.0, Unit::Percent),
    p("amount", "amount", 0.0, 1.3, 1.0, Unit::Percent),
];

/// The spec of a step's shift (`s0`–`s15`) or accent (`v0`–`v15`).
pub fn step_spec(key: &str) -> Option<&'static ParamSpec> {
    SHIFTS.iter().chain(ACCENTS.iter()).find(|s| s.key == key)
}

/// The spec of any value a groove has.
pub fn value_spec(key: &str) -> Option<&'static ParamSpec> {
    KNOBS.iter().find(|s| s.key == key).or_else(|| step_spec(key))
}

/// The specs of what a groove is made of: each step's shift and accent.
pub fn step_specs() -> impl Iterator<Item = &'static ParamSpec> {
    SHIFTS.iter().chain(ACCENTS.iter())
}

/// The keys of step `i`'s shift and accent.
pub fn step_keys(i: usize) -> (&'static str, &'static str) {
    (SHIFTS[i % STEPS].key, ACCENTS[i % STEPS].key)
}

/// A ready-made groove.
struct Ready {
    name: &'static str,
    /// Shifts and accents, repeated over the bar.
    shifts: &'static [f32],
    accents: &'static [f32],
}

const fn ready(name: &'static str, shifts: &'static [f32], accents: &'static [f32]) -> Ready {
    Ready { name, shifts, accents }
}

/// Loud on the beat, softer on the off sixteenths.
const BEATS: &[f32] = &[0.25, -0.25, 0.0, -0.25];

static READY: [Ready; 10] = [
    ready("straight", &[0.0], &[0.0]),
    ready("mpc 16-54", &[0.0, 0.08], BEATS),
    ready("mpc 16-57", &[0.0, 0.16], BEATS),
    ready("mpc 16-62", &[0.0, 0.26], BEATS),
    ready("mpc 16-66", &[0.0, 0.34], BEATS),
    ready("swing 8-60", &[0.0, 0.1, 0.4, 0.2], &[0.15, -0.05, -0.05, -0.05]),
    ready("swing 8-66", &[0.0, 0.16, 0.64, 0.3], &[0.2, -0.1, -0.1, -0.1]),
    ready("late snare", &[0.0, 0.05, 0.0, 0.05, 0.2, 0.05, 0.0, 0.05], &[0.0, 0.0, 0.0, 0.0, 0.3, 0.0, 0.0, 0.0]),
    Ready {
        name: "drunk",
        shifts: &[0.0, 0.22, 0.07, 0.3, 0.12, 0.1, -0.05, 0.26],
        accents: &[0.2, -0.3, 0.0, -0.15, 0.1, -0.35, 0.05, -0.2],
    },
    ready("push", &[0.0, -0.08, -0.16, -0.08], &[0.0, 0.0, 0.3, 0.0]),
];

/// The names of the ready-made grooves.
pub fn names() -> impl Iterator<Item = &'static str> {
    READY.iter().map(|r| r.name)
}

/// A ready-made groove by name, with every value spelled out.
pub fn named(name: &str) -> Option<Groove> {
    let r = READY.iter().find(|r| r.name == name)?;
    let mut values: OrdMap<String, f32> = OrdMap::new();
    for i in 0..STEPS {
        let (s, v) = step_keys(i);
        values.insert(s.into(), r.shifts[i % r.shifts.len()]);
        values.insert(v.into(), r.accents[i % r.accents.len()]);
    }
    Some(Groove { name: r.name.into(), values })
}

/// The song's groove: the first one until something is chosen.
pub fn of_song(doc: &Document) -> Groove {
    if doc.groove.is_default() { named(FIRST).expect("a ready-made groove") } else { doc.groove.clone() }
}

/// The groove module `m` plays, whether it picked one or has its own.
pub fn of(doc: &Document, m: &Module) -> Groove {
    if let Some(g) = crate::shared::uses(doc, m).and_then(|u| crate::shared::groove_of(doc, u)) {
        return g;
    }
    let values = step_specs().filter_map(|s| m.params.get(s.key).map(|v| (s.key.to_string(), *v))).collect();
    Groove { name: m.text.clone(), values }
}

/// The velocity knob's default.
pub const VELOCITY: f32 = KNOBS[2].default;

/// A groove module (of no document) that plays `groove`, to draw it.
pub fn module_of(groove: &Groove) -> Module {
    Module {
        id: ModuleId::new(),
        zone: sat_doc::ZoneId::new(),
        kind: GROOVE.into(),
        name: groove.name.clone(),
        params: groove.values.clone(),
        pos: (0.0, 0.0),
        audio: None,
        plugin: None,
        plugin_state: None,
        plugin_knobs: Default::default(),
        slices: Default::default(),
        text: String::new(),
        watch: None,
        clip: None,
    }
}

fn value(m: &Module, key: &str) -> f32 {
    let s = value_spec(key).expect("a groove value");
    s.clamp(m.params.get(key).copied().unwrap_or(s.default))
}

/// How a step plays: how late in sixteenths, and what its velocity is
/// multiplied by. `m` has its values resolved.
pub fn step(m: &Module, i: usize) -> (f32, f32) {
    let (s, v) = step_keys(i);
    let amount = value(m, "amount");
    let late = (value(m, s) * value(m, "timing") * amount).clamp(SHIFT.0, SHIFT.1);
    let loud = (1.0 + value(m, v) * value(m, "velocity") * amount).clamp(0.1, 1.6);
    (late, loud)
}

/// The notes groove `m` (with its values resolved) makes of `input` in a
/// clip `len` long. `seed` picks the random part.
pub fn play(m: &Module, input: Vec<Note>, len: Ticks, seed: u64) -> Vec<Note> {
    const SIXTEENTH: i64 = PPQ / 4;
    let (quantize, random, amount) = (value(m, "quantize"), value(m, "random"), value(m, "amount"));
    let steps: Vec<(f32, f32)> = (0..STEPS).map(|i| step(m, i)).collect();
    let mut out: Vec<Note> = input
        .into_iter()
        .map(|n| {
            // the step the note is nearest to, and how far off it is
            let i = (n.start.0 + SIXTEENTH / 2).div_euclid(SIXTEENTH);
            let off = n.start.0 - i * SIXTEENTH;
            let (late, loud) = steps[i.rem_euclid(STEPS as i64) as usize];
            // notes on one step move together
            let dice = crate::notefx::unit(seed, i as u64) - 0.5;
            let late = (late + dice * random * amount).clamp(SHIFT.0, SHIFT.1);
            let start = i * SIXTEENTH
                + (off as f32 * (1.0 - quantize)).round() as i64
                + (late * SIXTEENTH as f32).round() as i64;
            let start = start.clamp(0, (len.0 - 1).max(0));
            Note {
                start: Ticks(start),
                len: Ticks(n.len.0.min(len.0 - start).max(1)),
                velocity: (n.velocity * loud).clamp(0.01, 1.0),
                ..n
            }
        })
        .collect();
    out.sort_by(|a, b| a.start.cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    out.dedup_by(|b, a| a.start == b.start && a.pitch == b.pitch);
    out
}

/// Ops that make module `m` play `groove`, as its own.
pub fn set_ops(m: ModuleId, groove: &Groove) -> Vec<Op> {
    let mut ops: Vec<Op> = step_specs()
        .map(|s| Op::SetValue {
            target: ParamTarget::Module { module: m, param: s.key.into() },
            value: s.clamp(groove.values.get(s.key).copied().unwrap_or(s.default)),
        })
        .collect();
    ops.push(Op::SetModuleText { module: m, text: groove.name.clone() });
    ops
}

/// The groove of `notes` as they were played: for each step of the bar, how
/// late its notes are on average and how loud next to the rest. `None`
/// without notes.
pub fn taken_from(name: &str, notes: &[Note]) -> Option<Groove> {
    if notes.is_empty() {
        return None;
    }
    const SIXTEENTH: i64 = PPQ / 4;
    let mean = notes.iter().map(|n| n.velocity).sum::<f32>() / notes.len() as f32;
    let mut sum = [(0.0f32, 0.0f32, 0u32); STEPS];
    for n in notes {
        let i = (n.start.0 + SIXTEENTH / 2).div_euclid(SIXTEENTH);
        let s = &mut sum[i.rem_euclid(STEPS as i64) as usize];
        s.0 += (n.start.0 - i * SIXTEENTH) as f32 / SIXTEENTH as f32;
        s.1 += n.velocity / mean.max(0.01) - 1.0;
        s.2 += 1;
    }
    let mut g = named("straight")?;
    g.name = format!("{name} feel");
    // the accents as they were, at the velocity knob's default
    let k = VELOCITY;
    for (i, (late, loud, n)) in sum.into_iter().enumerate().filter(|(_, s)| s.2 > 0) {
        let (s, v) = step_keys(i);
        g.values.insert(s.into(), (late / n as f32).clamp(SHIFT.0, SHIFT.1));
        g.values.insert(v.into(), (loud / n as f32 / k).clamp(-1.0, 1.0));
    }
    Some(g)
}

/// The groove modules a clip plays through that have written notes right
/// behind them (a piano roll's), with the module holding the notes.
fn committable(doc: &Document, clip: ClipId) -> Vec<(ModuleId, ModuleId)> {
    let Some(c) = doc.clips.get(&clip) else { return Vec::new() };
    let mut out = Vec::new();
    for s in crate::clip_sources(doc, clip) {
        for m in crate::chain(doc, s) {
            let Some(g) = doc.modules.get(&m).filter(|g| g.kind == GROOVE && !c.thru.contains(&m)) else { continue };
            let Some(up) = crate::upstream(doc, g.id, "gate").and_then(|u| doc.modules.get(&u.module)) else {
                continue;
            };
            let written = crate::edits_notes(&up.kind) && !crate::generating(up);
            if written && doc.pattern(up.id, clip).is_some_and(|p| !p.notes.is_empty()) {
                out.push((m, up.id));
            }
        }
    }
    out
}

/// Ops that write the groove a clip plays with into its notes, and switch
/// the groove off for that clip. `None` when no groove plays on written
/// notes there.
pub fn commit(doc: &Document, clip: ClipId) -> Option<Vec<Op>> {
    let len = doc.clips.get(&clip)?.length;
    let mut ops = Vec::new();
    for (g, notes) in committable(doc, clip) {
        let m = crate::macros::resolved(doc, &doc.modules[&g]);
        let played = play(&m, crate::effective_notes(doc, notes, clip), len, crate::seed_for(doc, g, clip, 0));
        ops.push(Op::WritePattern { module: notes, clip, notes: played.into_iter().collect() });
        ops.push(Op::SetClipThru { clip, module: g, thru: true });
    }
    (!ops.is_empty()).then_some(ops)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: i64, velocity: f32) -> Note {
        Note { start: Ticks(start), len: Ticks(200), pitch: 60, velocity, chance: 1.0, expr: sat_doc::Expr::NONE }
    }

    fn module(name: &str, set: &[(&str, f32)]) -> Module {
        let mut m = module_of(&named(name).unwrap());
        for (k, v) in set {
            m.params.insert(k.to_string(), *v);
        }
        m
    }

    const BAR: Ticks = Ticks(PPQ * 4);

    #[test]
    fn a_groove_moves_the_off_steps_and_accents_the_beat() {
        let notes: Vec<Note> = (0..16).map(|i| note(i * 240, 0.8)).collect();
        let straight = play(&module("straight", &[]), notes.clone(), BAR, 0);
        assert_eq!(straight, notes, "straight changes nothing");
        let v = play(&module("mpc 16-66", &[]), notes.clone(), BAR, 0);
        assert_eq!(v[0].start.0, 0);
        assert_eq!(v[1].start.0, 240 + 82);
        assert!(v[0].velocity > 0.8 && v[1].velocity < 0.8);
        let off = play(&module("mpc 16-66", &[("amount", 0.0)]), notes.clone(), BAR, 0);
        assert_eq!(off, notes);
        // early steps stay in the clip, and the last note ends with it
        let push = play(&module("push", &[]), notes, BAR, 0);
        assert!(push.iter().all(|n| n.start.0 >= 0 && n.start.0 + n.len.0 <= BAR.0));
        assert_eq!(push[2].start.0, 480 - 38);
    }

    #[test]
    fn quantize_pulls_notes_onto_the_steps_first() {
        let v = play(&module("straight", &[("quantize", 1.0)]), vec![note(270, 0.8)], BAR, 0);
        assert_eq!(v[0].start.0, 240);
        let v = play(&module("straight", &[("quantize", 0.5)]), vec![note(270, 0.8)], BAR, 0);
        assert_eq!(v[0].start.0, 255);
    }

    #[test]
    fn a_groove_taken_from_notes_plays_like_them() {
        let played: Vec<Note> = (0..16)
            .map(|i| note(i * 240 + if i % 2 == 1 { 60 } else { 0 }, if i % 4 == 0 { 0.9 } else { 0.6 }))
            .collect();
        let g = taken_from("hook", &played).unwrap();
        assert_eq!(g.name, "hook feel");
        let m = Module { params: g.values, ..module("straight", &[]) };
        let mean = played.iter().map(|n| n.velocity).sum::<f32>() / 16.0;
        let v = play(&m, (0..16).map(|i| note(i * 240, mean)).collect(), BAR, 0);
        for (a, b) in v.iter().zip(&played) {
            assert_eq!(a.start, b.start);
            assert!((a.velocity - b.velocity).abs() < 0.02, "{} {}", a.velocity, b.velocity);
        }
        assert!(taken_from("x", &[]).is_none());
    }
}
