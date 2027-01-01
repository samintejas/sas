//! The euclidean sequencer: any number of lanes, each spreading `hits`
//! onsets as evenly as possible over its own `steps`, rotated, with an
//! evenly spread subset accented, at its own note, rate and swing. A lane
//! with no hits is a plain step row.
//!
//! Lane 0's parameters are `steps`, `hits` and so on; lane `i > 0` uses `l{i}.steps` and so on. `lanes` holds how many there are.
//!
//! Each clip can force steps on or off and give any step its own velocity,
//! chance, ratchet, flam and nudge (see [`sat_doc::Step`]).

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Module, Note, Step};

pub use crate::spec::{ParamSpec, note_name};
use crate::spec::{RATE_LABELS, Unit, p, rate_ticks};

/// Step lengths the rate parameter picks from: 1/32, 1/16, 1/8, 1/4.
pub const RATES: [Ticks; 4] = [Ticks(PPQ / 8), Ticks(PPQ / 4), Ticks(PPQ / 2), Ticks(PPQ)];

/// Most lanes one euclid holds.
pub const MAX_LANES: usize = 128;

/// The lane-count parameter.
pub const LANES: &str = "lanes";

/// How far before its hit a flam's grace note sounds.
pub const FLAM: Ticks = Ticks(PPQ / 32);

/// A flam grace note's velocity, relative to the hit.
pub const FLAM_VEL: f32 = 0.55;

/// One lane's parameters, in the order its editor shows them.
pub const PARAMS: [ParamSpec; 10] = [
    p("note", "note", 0.0, 127.0, 48.0, Unit::Note),
    p("steps", "steps", 1.0, 64.0, 16.0, Unit::Int),
    p("hits", "hits", 0.0, 64.0, 4.0, Unit::Int),
    p("rot", "turn", 0.0, 63.0, 0.0, Unit::Int),
    p("acc", "acc", 0.0, 64.0, 0.0, Unit::Int),
    p("rate", "rate", 0.0, 3.0, 1.0, Unit::Choice(&RATE_LABELS)),
    p("gate", "gate", 0.05, 1.0, 0.5, Unit::Percent),
    p("vel", "vel", 0.0, 1.0, 0.7, Unit::Percent),
    p("swing", "swing", 0.0, 1.0, 0.0, Unit::Percent),
    p("mute", "mute", 0.0, 1.0, 0.0, Unit::Int),
];

/// The lane-count spec.
pub const LANES_SPEC: ParamSpec = p(LANES, "lanes", 1.0, MAX_LANES as f32, 1.0, Unit::Int);

/// The spec for a parameter key: a lane's (`steps`, `l3.hits`) or `lanes`.
pub fn spec(key: &str) -> Option<&'static ParamSpec> {
    if key == LANES {
        return Some(&LANES_SPEC);
    }
    let (_, k) = parse(key)?;
    PARAMS.iter().find(|p| p.key == k)
}

/// The lane and lane parameter a key names.
pub fn parse(key: &str) -> Option<(usize, &str)> {
    match key.strip_prefix('l').and_then(|r| r.split_once('.')) {
        Some((n, k)) => {
            let i: usize = n.parse().ok()?;
            (i > 0 && i < MAX_LANES).then_some((i, k))
        }
        None => Some((0, key)),
    }
}

/// The key of lane parameter `k` on lane `lane`.
pub fn key(lane: usize, k: &str) -> String {
    if lane == 0 { k.to_string() } else { format!("l{lane}.{k}") }
}

/// [`key`] for one of the lane parameters, without making a string.
pub fn key_of(lane: usize, k: &str) -> Option<&'static str> {
    static KEYS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let i = PARAMS.iter().position(|p| p.key == k)?;
    let all = || (0..MAX_LANES).flat_map(|l| PARAMS.iter().map(move |p| key(l, p.key))).collect();
    KEYS.get_or_init(all).get(lane * PARAMS.len() + i).map(String::as_str)
}

/// `hits` onsets over `steps`, as evenly as possible, starting on a hit.
pub fn rhythm(steps: usize, hits: usize) -> Vec<bool> {
    let hits = hits.min(steps);
    (0..steps).map(|i| hits > 0 && (i * hits) % steps < hits).collect()
}

/// [`rhythm`] rotated right by `rot` steps.
pub fn rotated(steps: usize, hits: usize, rot: usize) -> Vec<bool> {
    let base = rhythm(steps, hits);
    if steps == 0 {
        return base;
    }
    (0..steps).map(|i| base[(i + steps - rot % steps) % steps]).collect()
}

/// How many lanes `m` has.
pub fn lane_count(m: &Module) -> usize {
    LANES_SPEC.clamp(m.params.get(LANES).copied().unwrap_or(1.0)) as usize
}

/// All of `m`'s lanes.
pub fn lanes(m: &Module) -> Vec<Params> {
    (0..lane_count(m)).map(|i| Params::lane(m, i)).collect()
}

/// One lane's parameters, read from its module with defaults filled in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Steps in one cycle.
    pub steps: usize,
    /// Onsets per cycle.
    pub hits: usize,
    /// Rotation in steps.
    pub rot: usize,
    /// Accented onsets per cycle.
    pub acc: usize,
    /// Pitch.
    pub note: u8,
    /// Step length.
    pub rate: Ticks,
    /// Note length as a fraction of a step.
    pub gate: f32,
    /// Velocity of unaccented notes; accents play at full velocity.
    pub vel: f32,
    /// How far every second step is late, as a fraction of half a step.
    pub swing: f32,
    /// Muted: the lane plays nothing.
    pub mute: bool,
}

/// How one step of a lane plays for a clip, after its hand edits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepState {
    /// It plays.
    pub on: bool,
    /// The generator puts a hit here.
    pub generated: bool,
    /// The generator accents it.
    pub accent: bool,
    /// Its velocity.
    pub velocity: f32,
    /// The clip's edit of it (plain when there is none).
    pub edit: Step,
}

impl Params {
    /// Reads lane 0 of `m`.
    pub fn of(m: &Module) -> Params {
        Params::lane(m, 0)
    }

    /// Reads lane `lane` of `m`.
    pub fn lane(m: &Module, lane: usize) -> Params {
        let get = |k: &str| {
            let s = spec(k).expect("known parameter");
            s.clamp(m.params.get(&key(lane, k)).copied().unwrap_or(s.default))
        };
        Params {
            steps: get("steps") as usize,
            hits: get("hits") as usize,
            rot: get("rot") as usize,
            acc: get("acc") as usize,
            note: get("note") as u8,
            rate: Ticks(rate_ticks(get("rate"))),
            gate: get("gate"),
            vel: get("vel"),
            swing: get("swing"),
            mute: get("mute") >= 0.5,
        }
    }

    /// Steps across a clip of length `len`.
    pub fn count(&self, len: Ticks) -> usize {
        ((len.0 + self.rate.0 - 1) / self.rate.0.max(1)).max(1) as usize
    }

    /// Step `k` of the clip with its `edit` (if any) applied, given the
    /// lane's `cycle`.
    pub fn state(&self, cycle: &[(bool, bool)], lane: u16, k: usize, edit: Option<&Step>) -> StepState {
        self.step_state(if cycle.is_empty() { (false, false) } else { cycle[k % cycle.len()] }, lane, k, edit)
    }

    /// [`Params::state`], given whether the step is a hit and an accent.
    pub(crate) fn step_state(&self, hit: (bool, bool), lane: u16, k: usize, edit: Option<&Step>) -> StepState {
        let (generated, accent) = hit;
        let edit = edit.copied().unwrap_or(Step::at(lane, k as u32));
        let on = match edit.force {
            1 => true,
            -1 => false,
            _ => generated,
        };
        let velocity = edit.velocity.unwrap_or(if accent { 1.0 } else { self.vel });
        StepState { on, generated, accent, velocity, edit }
    }

    /// Where step `k` starts, swung and nudged, before it is clamped.
    pub fn start_of(&self, k: usize, nudge: f32) -> i64 {
        let swing = if k % 2 == 1 { self.swing * 0.5 } else { 0.0 };
        k as i64 * self.rate.0 + ((swing + nudge) * self.rate.0 as f32).round() as i64
    }

    /// One cycle: (hit, accent) per step.
    pub fn cycle(&self) -> Vec<(bool, bool)> {
        (0..self.steps).map(|i| self.hit(i)).collect()
    }

    /// Whether step `k` is a hit, and an accent.
    pub(crate) fn hit(&self, k: usize) -> (bool, bool) {
        let (steps, hits) = (self.steps, self.hits.min(self.steps));
        if hits == 0 {
            return (false, false);
        }
        let on = |i: usize| ((i + steps - self.rot % steps) % steps * hits) % steps < hits;
        let k = k % steps;
        if !on(k) {
            return (false, false);
        }
        let nth = (0..k).filter(|i| on(*i)).count();
        let acc = self.acc.min(hits);
        (true, acc > 0 && (nth * acc) % hits < acc)
    }

    /// Sets lane parameter `k` (as in [`PARAMS`]) to `v`.
    pub(crate) fn set(&mut self, k: &str, v: f32) {
        let Some(s) = PARAMS.iter().find(|s| s.key == k) else { return };
        let v = s.clamp(v);
        match k {
            "steps" => self.steps = v as usize,
            "hits" => self.hits = v as usize,
            "rot" => self.rot = v as usize,
            "acc" => self.acc = v as usize,
            "note" => self.note = v as u8,
            "rate" => self.rate = Ticks(rate_ticks(v)),
            "gate" => self.gate = v,
            "vel" => self.vel = v,
            "swing" => self.swing = v,
            _ => self.mute = v >= 0.5,
        }
    }

    /// Note length.
    pub fn note_len(&self) -> Ticks {
        Ticks(((self.rate.0 as f32 * self.gate).round() as i64).max(1))
    }

    /// The notes for a clip of length `len`: the cycle repeats from the start
    /// of the clip until its end.
    pub fn generate(&self, len: Ticks) -> Vec<Note> {
        self.generate_lane(0, &[], len)
    }

    /// The notes this lane (lane `lane`) plays over a clip of length `len`,
    /// with the clip's step `edits` (any lane's; sorted or not) applied.
    pub fn generate_lane(&self, lane: u16, edits: &[Step], len: Ticks) -> Vec<Note> {
        let cycle = self.cycle();
        if self.mute || self.rate.0 <= 0 || len.0 <= 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for k in 0..self.count(len) {
            let edit = edits.iter().find(|e| e.lane == lane && e.step as usize == k);
            let st = self.state(&cycle, lane, k, edit);
            if st.on {
                self.step_notes(k, &st, len, &mut |n| out.push(n));
            }
        }
        out
    }

    /// The notes step `k` plays in state `st` (on or not), over a clip of
    /// length `len`: its hit, ratchets and flam, swung and nudged.
    pub fn step_notes(&self, k: usize, st: &StepState, len: Ticks, out: &mut impl FnMut(Note)) {
        if len.0 <= 0 {
            return;
        }
        let e = st.edit;
        let start = self.start_of(k, e.nudge).clamp(0, len.0 - 1);
        let n = e.ratchet.clamp(1, Step::MAX_RATCHET) as i64;
        let sub = (self.rate.0 / n).max(1);
        let note_len = ((sub as f32 * self.gate).round() as i64).max(1);
        let note = |at: i64, velocity: f32| Note {
            start: Ticks(at),
            len: Ticks(note_len.min(len.0 - at).max(1)),
            pitch: self.note,
            velocity: velocity.clamp(0.0, 1.0),
            chance: e.chance,
            expr: e.expr,
        };
        let mut first = start;
        if e.flam {
            // the grace note goes just before; at the clip start the hit moves
            let grace = start - FLAM.0;
            if grace >= 0 {
                out(note(grace, st.velocity * FLAM_VEL));
            } else {
                out(note(start, st.velocity * FLAM_VEL));
                first = (start + FLAM.0).min(len.0 - 1);
            }
        }
        for j in 0..n {
            let at = first + j * sub;
            if at < len.0 {
                out(note(at, st.velocity));
            }
        }
    }
}

/// Every lane's notes over a clip of length `len` with the clip's step
/// `edits`, sorted by start then pitch; where lanes play the same pitch at
/// the same tick the louder note wins.
pub fn generate(m: &Module, edits: &[Step], len: Ticks) -> Vec<Note> {
    generate_lanes(&lanes(m), edits, len)
}

/// [`generate`] for lanes already read.
pub fn generate_lanes(lanes: &[Params], edits: &[Step], len: Ticks) -> Vec<Note> {
    let mut v: Vec<Note> = lanes.iter().enumerate().flat_map(|(i, l)| l.generate_lane(i as u16, edits, len)).collect();
    v.sort_by(|a, b| a.start.cmp(&b.start).then(a.pitch.cmp(&b.pitch)).then(b.velocity.total_cmp(&a.velocity)));
    v.dedup_by(|b, a| a.start == b.start && a.pitch == b.pitch);
    v
}

// --- editing a clip's lanes ---

use im::Vector;
use sat_doc::{ClipId, Document, ModuleId, Op, ParamTarget};

/// The ring a note of `pitch` nobody's hit made belongs to: the first that
/// plays that pitch, else the first.
pub fn ring_at(m: &Module, pitch: u8) -> usize {
    (0..lane_count(m)).find(|i| Params::lane(m, *i).note == pitch).unwrap_or(0)
}

/// A clip's step edits on `module`.
pub fn edits(doc: &Document, module: ModuleId, clip: ClipId) -> Vec<Step> {
    doc.pattern(module, clip).map(|p| p.steps.iter().copied().collect()).unwrap_or_default()
}

/// How step `step` of lane `lane` plays for `clip`.
pub fn step_state(doc: &Document, module: ModuleId, clip: ClipId, lane: usize, step: usize) -> Option<StepState> {
    let m = crate::macros::resolved(doc, doc.modules.get(&module)?);
    let l = Params::lane(&m, lane);
    let e = doc
        .pattern(module, clip)
        .and_then(|p| p.steps.iter().find(|s| s.lane as usize == lane && s.step as usize == step).copied());
    Some(l.state(&l.cycle(), lane as u16, step, e.as_ref()))
}

/// Ops that replace the clip's edit of one step with `edit` (a plain step
/// removes it).
pub fn set_step(doc: &Document, module: ModuleId, clip: ClipId, edit: Step) -> Vec<Op> {
    let mut v = edits(doc, module, clip);
    v.retain(|s| (s.lane, s.step) != (edit.lane, edit.step));
    if !edit.is_plain() {
        v.push(edit);
    }
    let v: Vector<Step> = v.into_iter().filter(|s| !s.is_plain()).collect();
    if doc.pattern(module, clip).is_some_and(|p| p.steps == v) {
        return Vec::new();
    }
    vec![Op::SetSteps { module, clip, steps: v }]
}

/// Ops that turn step `step` of lane `lane` on or off for `clip`. While the
/// euclid generates, the step is forced (or let go back to the generator);
/// when it is baked, the fixed pattern's note is added or removed.
pub fn toggle(doc: &Document, module: ModuleId, clip: ClipId, lane: usize, step: usize) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let l = Params::lane(&crate::macros::resolved(doc, m), lane);
    if !crate::generating(m) {
        let at = Ticks(step as i64 * l.rate.0);
        let note = crate::step_note(at, l.note_len(), l.note, l.vel);
        return crate::toggle_step(doc, module, clip, note);
    }
    let Some(st) = step_state(doc, module, clip, lane, step) else { return Vec::new() };
    let want = !st.on;
    let force = if want == st.generated {
        0
    } else if want {
        1
    } else {
        -1
    };
    set_step(doc, module, clip, Step { force, ..st.edit })
}

/// Ops that turn lane `lane` by `by` steps, later when it is above 0. Its
/// hand edits turn with it, in every clip; steps set by hand on a lane that
/// generates none turn in `clip` alone, whose steps they are.
pub fn turn(doc: &Document, module: ModuleId, clip: ClipId, lane: usize, by: i64) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let l = Params::lane(&crate::macros::resolved(doc, m), lane);
    if by == 0 || lane >= lane_count(m) || l.rate.0 <= 0 {
        return Vec::new();
    }
    let mut ops = Vec::new();
    let plain = l.hits == 0;
    if !plain {
        let param = key(lane, "rot");
        let value = (l.rot as i64 + by).rem_euclid(l.steps.max(1) as i64) as f32;
        ops.push(Op::SetValue { target: ParamTarget::Module { module, param }, value });
    }
    for ((pm, c), pat) in doc.patterns.iter() {
        if *pm != module || pat.steps.is_empty() || plain && *c != clip {
            continue;
        }
        let Some(n) = doc.clips.get(c).map(|c| l.count(c.length).max(1) as i64) else { continue };
        let steps: Vector<Step> = pat
            .steps
            .iter()
            .map(|s| match s.lane as usize == lane {
                true => Step { step: (s.step as i64 + by).rem_euclid(n) as u32, ..*s },
                false => *s,
            })
            .collect();
        if steps != pat.steps {
            ops.push(Op::SetSteps { module, clip: *c, steps });
        }
    }
    ops
}

/// Ops that make `module` a plain step sequencer: a lane with no hits for
/// each of `notes`, a sixteenth a step.
pub fn step_rows(module: ModuleId, notes: &[u8]) -> Vec<Op> {
    let set = |param: String, value: f32| Op::SetValue { target: ParamTarget::Module { module, param }, value };
    let mut ops = vec![set(LANES.into(), notes.len().max(1) as f32)];
    for (i, note) in notes.iter().enumerate() {
        ops.extend(PARAMS.iter().map(|p| {
            let v = match p.key {
                "note" => *note as f32,
                "hits" => 0.0,
                "gate" => 1.0,
                "vel" => 0.8,
                _ => p.default,
            };
            set(key(i, p.key), v)
        }));
    }
    ops
}

/// Ops that add a lane playing `note`, set up as a euclid of `hits` over 16
/// sixteenths. `None` when the euclid is full.
pub fn add_lane(doc: &Document, module: ModuleId, note: u8, hits: usize) -> Option<Vec<Op>> {
    let m = doc.modules.get(&module)?;
    let n = lane_count(m);
    if n >= MAX_LANES {
        return None;
    }
    let set = |param: String, value: f32| Op::SetValue { target: ParamTarget::Module { module, param }, value };
    let mut ops: Vec<Op> = PARAMS
        .iter()
        .map(|p| {
            let v = match p.key {
                "note" => note as f32,
                "hits" => hits as f32,
                _ => p.default,
            };
            set(key(n, p.key), v)
        })
        .collect();
    ops.push(set(LANES.into(), (n + 1) as f32));
    Some(ops)
}

/// Ops that remove lane `lane`: the lanes after it move up, with their
/// step edits in every clip. The last lane cannot be removed.
pub fn remove_lane(doc: &Document, module: ModuleId, lane: usize) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let n = lane_count(m);
    if n <= 1 || lane >= n {
        return Vec::new();
    }
    let set = |param: String, value: f32| Op::SetValue { target: ParamTarget::Module { module, param }, value };
    let mut ops = Vec::new();
    for j in lane..n - 1 {
        for p in PARAMS.iter() {
            let v = m.params.get(&key(j + 1, p.key)).copied().unwrap_or(p.default);
            ops.push(set(key(j, p.key), v));
        }
    }
    ops.push(set(LANES.into(), (n - 1) as f32));
    for ((pm, clip), pat) in doc.patterns.iter() {
        if *pm != module || pat.steps.is_empty() {
            continue;
        }
        let steps: Vector<Step> = pat
            .steps
            .iter()
            .filter(|s| s.lane as usize != lane)
            .map(|s| Step { lane: if s.lane as usize > lane { s.lane - 1 } else { s.lane }, ..*s })
            .collect();
        if steps != pat.steps {
            ops.push(Op::SetSteps { module, clip: *clip, steps });
        }
    }
    ops
}

/// The step edits (and hand-added notes, for what no step can play) that
/// make `lanes` play exactly `notes` over a clip of length `len`: a note a
/// lane plays on one of its steps becomes that step, forced on and with its
/// velocity and chance; every other generated hit is forced off.
pub fn fit_notes(lanes: &[Params], notes: &[Note], len: Ticks) -> (Vec<Step>, Vec<Note>) {
    let mut steps: Vec<Step> = Vec::new();
    let mut extra = Vec::new();
    let cycles: Vec<Vec<(bool, bool)>> = lanes.iter().map(|l| l.cycle()).collect();
    let mut buf = Vec::new();
    for n in notes {
        let hit = lanes.iter().enumerate().find_map(|(i, l)| {
            if l.mute || l.note != n.pitch || l.rate.0 <= 0 || n.start.0 % l.rate.0 != 0 {
                return None;
            }
            let k = (n.start.0 / l.rate.0) as usize;
            if k >= l.count(len) || steps.iter().any(|s| s.lane as usize == i && s.step as usize == k) {
                return None;
            }
            let st = l.state(&cycles[i], i as u16, k, None);
            let edit = Step {
                force: if st.generated { 0 } else { 1 },
                velocity: (n.velocity != st.velocity).then_some(n.velocity),
                chance: n.chance,
                expr: n.expr,
                ..Step::at(i as u16, k as u32)
            };
            let st = l.state(&cycles[i], i as u16, k, Some(&edit));
            buf.clear();
            l.step_notes(k, &st, len, &mut |n| buf.push(n));
            (buf.len() == 1 && buf[0] == *n).then_some(edit)
        });
        match hit {
            Some(e) => steps.push(e),
            None => extra.push(*n),
        }
    }
    for (i, l) in lanes.iter().enumerate() {
        for k in 0..l.count(len) {
            let taken = steps.iter().any(|s| s.lane as usize == i && s.step as usize == k);
            if !taken && !cycles[i].is_empty() && cycles[i][k % cycles[i].len()].0 {
                steps.push(Step { force: -1, ..Step::at(i as u16, k as u32) });
            }
        }
    }
    steps.retain(|s| !s.is_plain());
    steps.sort_by_key(|s| (s.lane, s.step));
    (steps, extra)
}

/// Ops that make `module` play `notes` for `clip` (see [`fit_notes`]).
pub fn write_notes(doc: &Document, module: ModuleId, clip: ClipId, notes: &[Note]) -> Vec<Op> {
    let (Some(m), Some(c)) = (doc.modules.get(&module), doc.clips.get(&clip)) else { return Vec::new() };
    let (steps, extra) = fit_notes(&lanes(&crate::macros::resolved(doc, m)), notes, c.length);
    vec![
        Op::SetSteps { module, clip, steps: steps.into() },
        Op::SetOverrides {
            module,
            clip,
            overrides: sat_doc::Overrides { added: extra.into(), removed: Default::default() },
        },
    ]
}

/// Ops that clear a clip's step edits on every lane, and its hand-added notes.
pub fn clear(doc: &Document, module: ModuleId, clip: ClipId) -> Vec<Op> {
    let mut ops = crate::clear_edits(doc, module, clip);
    if doc.pattern(module, clip).is_some_and(|p| !p.steps.is_empty()) {
        ops.push(Op::SetSteps { module, clip, steps: Vector::new() });
    }
    ops
}

/// How many steps of the clip are edited (plus hand-added notes).
pub fn edit_count(doc: &Document, module: ModuleId, clip: ClipId) -> usize {
    let (a, r) = crate::edit_counts(doc, module, clip);
    a + r + doc.pattern(module, clip).map_or(0, |p| p.steps.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[bool]) -> String {
        v.iter().map(|b| if *b { 'x' } else { '.' }).collect()
    }

    #[test]
    fn rhythms_spread_evenly() {
        assert_eq!(s(&rhythm(8, 3)), "x..x..x.");
        assert_eq!(s(&rhythm(16, 4)), "x...x...x...x...");
        assert_eq!(s(&rhythm(5, 0)), ".....");
        assert_eq!(s(&rhythm(4, 9)), "xxxx");
        assert_eq!(s(&rotated(8, 3, 2)), "x.x..x..");
        assert_eq!(s(&rotated(8, 3, 10)), s(&rotated(8, 3, 2)));
        assert_eq!(rhythm(16, 7).iter().filter(|b| **b).count(), 7);
    }

    #[test]
    fn generate_repeats_the_cycle_over_the_clip() {
        let p = Params {
            steps: 3,
            hits: 1,
            rot: 0,
            acc: 1,
            note: 40,
            rate: RATES[1],
            gate: 0.5,
            vel: 0.6,
            swing: 0.0,
            mute: false,
        };
        let notes = p.generate(Ticks(PPQ * 4));
        let starts: Vec<i64> = notes.iter().map(|n| n.start.0 / 240).collect();
        assert_eq!(starts, vec![0, 3, 6, 9, 12, 15]);
        assert!(notes.iter().all(|n| n.len == Ticks(120) && n.pitch == 40 && n.velocity == 1.0));
        // two accents over four hits fall on the first and third
        let p = Params { steps: 16, hits: 4, acc: 2, ..p };
        let v: Vec<f32> = p.generate(Ticks(PPQ * 4)).iter().map(|n| n.velocity).collect();
        assert_eq!(v, vec![1.0, 0.6, 1.0, 0.6]);
    }

    #[test]
    fn specs_clamp_and_show() {
        let rate = spec("rate").unwrap();
        assert_eq!(rate.show(1.0), "1/16");
        assert_eq!(rate.at(1.0), 3.0);
        assert_eq!(spec("note").unwrap().show(48.0), "c3");
        assert_eq!(spec("gate").unwrap().show(0.5), "50%");
        assert_eq!(spec("hits").unwrap().clamp(70.4), 64.0);
        let steps = spec("steps").unwrap();
        assert_eq!(steps.at(steps.pos(16.0)), 16.0);
    }

    #[test]
    fn lanes_swing_ratchet_flam_and_nudge() {
        let base = Params {
            steps: 4,
            hits: 2,
            rot: 0,
            acc: 0,
            note: 36,
            rate: RATES[1],
            gate: 1.0,
            vel: 0.8,
            swing: 0.0,
            mute: false,
        };
        let bar = Ticks(PPQ);
        let starts = |v: &[Note]| v.iter().map(|n| n.start.0).collect::<Vec<_>>();
        assert_eq!(starts(&base.generate_lane(0, &[], bar)), vec![0, 480]);
        // force step 1 on (swung late), step 2 off; ratchet step 0, flam a step
        let sw = Params { swing: 0.5, ..base };
        let edits = [
            Step { ratchet: 2, ..Step::at(0, 0) },
            Step { force: 1, velocity: Some(0.3), ..Step::at(0, 1) },
            Step { force: -1, ..Step::at(0, 2) },
            Step { force: 1, flam: true, nudge: 0.25, chance: 0.5, ..Step::at(0, 3) },
            Step { force: 1, ..Step::at(1, 3) },
        ];
        let v = sw.generate_lane(0, &edits, bar);
        assert_eq!(starts(&v), vec![0, 120, 240 + 60, 720 + 60 + 60 - FLAM.0, 720 + 120]);
        assert_eq!(v[0].len, Ticks(120), "a ratchet splits the step");
        assert_eq!(v[2].velocity, 0.3);
        assert!((v[3].velocity - 0.8 * FLAM_VEL).abs() < 1e-6);
        assert_eq!(v[4].chance, 0.5);
        // a muted lane is silent; lanes merge, sorted
        assert!(Params { mute: true, ..base }.generate_lane(0, &[], bar).is_empty());
        let hat = Params { note: 42, hits: 4, ..base };
        let all = generate_lanes(&[base, hat], &[], bar);
        assert_eq!(all.len(), 6);
        assert_eq!((all[0].pitch, all[1].pitch), (36, 42));
        // a flam on the very first step moves the hit after its grace note
        let v = base.generate_lane(0, &[Step { flam: true, ..Step::at(0, 0) }], bar);
        assert_eq!(starts(&v)[..2], [0, FLAM.0]);
    }

    #[test]
    fn turning_a_ring_takes_its_hand_edits_along() {
        use sat_doc::*;
        let mut h = History::new(Document::new(1), 50);
        let (track, op) = Op::add_track("t", None, 0);
        let Op::AddTrack { grids, .. } = &op else { unreachable!() };
        let grid = grids.source.unwrap();
        let (eu, add) = {
            h.apply("t", [op]).unwrap();
            crate::add_module(h.doc(), grid, crate::EUCLID, (0.0, 0.0))
        };
        let [a, b] = [ClipId::new(), ClipId::new()];
        let clip = |id| Op::AddClip {
            id,
            track,
            name: "c".into(),
            color: Color(0),
            length: Ticks(PPQ * 4),
            looped: true,
            seed: 0,
        };
        h.apply("m", [add, clip(a), clip(b)]).unwrap();
        let set =
            |k: &str, v: f32| Op::SetValue { target: ParamTarget::Module { module: eu, param: k.into() }, value: v };
        h.apply("p", [set("steps", 16.0), set("hits", 4.0), set("rot", 15.0)]).unwrap();
        let steps = |h: &History, c| -> Vec<u32> { super::edits(h.doc(), eu, c).iter().map(|s| s.step).collect() };
        for (c, at) in [(a, 15), (b, 3)] {
            h.apply("e", set_step(h.doc(), eu, c, Step { force: 1, ..Step::at(0, at) })).unwrap();
        }
        // a generated ring turns in every clip, round the end
        let ops = turn(h.doc(), eu, a, 0, 2);
        h.apply("turn", ops).unwrap();
        assert_eq!(Params::lane(&h.doc().modules[&eu], 0).rot, 1);
        assert_eq!((steps(&h, a), steps(&h, b)), (vec![1], vec![5]));
        // plain steps belong to their clip
        h.apply("plain", [set("hits", 0.0)]).unwrap();
        let ops = turn(h.doc(), eu, a, 0, -2);
        h.apply("turn", ops).unwrap();
        assert_eq!((steps(&h, a), steps(&h, b)), (vec![15], vec![5]));
        assert!(turn(h.doc(), eu, a, 0, 0).is_empty() && turn(h.doc(), eu, a, 9, 1).is_empty());
    }

    #[test]
    fn keys_name_lanes() {
        assert_eq!((key_of(0, "hits"), key_of(3, "hits")), (Some("hits"), Some("l3.hits")));
        assert_eq!((key_of(MAX_LANES, "hits"), key_of(1, "no")), (None, None));
        assert_eq!(key(0, "hits"), "hits");
        assert_eq!(key(3, "hits"), "l3.hits");
        assert_eq!(parse("l3.hits"), Some((3, "hits")));
        assert_eq!(parse("rot"), Some((0, "rot")));
        assert_eq!(spec("l2.swing").unwrap().label, "swing");
        assert_eq!(spec(LANES).unwrap().max, MAX_LANES as f32);
        assert!(spec("l0.hits").is_none() && spec("l128.hits").is_none());
    }
}
