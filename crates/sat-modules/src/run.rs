//! Note modules running as the song plays.
//!
//! A clip's notes are worked out ahead ([`crate::effective_notes`]) as long
//! as nothing moves the knobs of its note modules. When a signal does, the
//! modules run with the song instead: a [`Runner`] holds the chain behind
//! one source and works out, a moment at a time, which notes start, with the
//! knobs where they are then. There are as many knobs as there are, and
//! each moves as finely as the signal does.
//!
//! Nothing here allocates once a runner is built: it runs on the audio
//! thread. With the knobs at rest it plays what is worked out ahead.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Block, Breakpoint, ChordSlot, ClipId, Document, Module, ModuleId, Note, PortRef, Step};

use crate::live::{self, LiveKnob};
use crate::spec::ParamSpec;
use crate::{EUCLID, TURING, chords, clocked, euclid, macros, notefx, turing};

/// A module of the chain.
#[derive(Debug, Clone)]
struct Node {
    kind: Kind,
    /// The module, its knobs as they are now.
    module: Module,
    /// The only ring of a euclid whose notes come out, if it is one.
    ring: Option<usize>,
    /// What feeds it, a row of notes each.
    inputs: Vec<Input>,
    /// Its dice, before the time round and the take are rolled in.
    dice: u64,
    /// Where it is enabled and, for a processor, what lies between; `None`
    /// everywhere.
    blocks: Option<(Vec<Block>, Vec<Block>)>,
    /// The notes taken out of it and put in by hand.
    removed: Vec<(Ticks, u8)>,
    added: Vec<Note>,
}

/// A row of notes cabled into a module: nodes giving the gate (else what
/// else is there), and the pitch and velocity where they are others; no
/// pitch at all leaves middle C.
#[derive(Debug, Clone, Copy)]
struct Input {
    base: usize,
    pitch: Option<usize>,
    pitched: bool,
    vel: Option<usize>,
}

#[derive(Debug, Clone)]
enum Kind {
    /// Notes as they are written, by start, and the longest one's length.
    Notes(Vec<Note>, i64),
    Euclid(Vec<euclid::Params>, Vec<Step>),
    Turing(turing::Params, Turning),
    /// The progression, and what each chord plays.
    Chords(chords::Params, Vec<ChordSlot>, Vec<chords::Voiced>),
    /// Takes notes one by one.
    Each,
    Arp(Trail),
}

/// Where a turing is.
#[derive(Debug, Clone, Default)]
struct Turning {
    now: Option<Round>,
}

/// A turing's register at step `at` of a round, and as the round began.
#[derive(Debug, Clone, Copy)]
struct Round {
    what: Drift,
    start: turing::Register,
    at: usize,
    reg: turing::Register,
}

/// Which round: of what phrase, with what dice, and how many came before.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drift {
    seed: u64,
    dice: u64,
    rounds: u64,
}

/// The steps an arp has just played: when, and the how manieth since notes
/// were held (`None` when none were).
#[derive(Debug, Clone)]
struct Trail {
    steps: Box<[(i64, Option<usize>)]>,
    next: usize,
    cycle: u64,
}

/// Steps an arp remembers.
const TRAIL: usize = 128;
/// No step.
const NEVER: i64 = i64::MIN;

impl Trail {
    fn new() -> Trail {
        Trail { steps: vec![(NEVER, None); TRAIL].into(), next: 0, cycle: 0 }
    }

    fn clear(&mut self) {
        self.steps.fill((NEVER, None));
    }

    fn put(&mut self, t: i64, i: Option<usize>) {
        self.steps[self.next] = (t, i);
        self.next = (self.next + 1) % self.steps.len();
    }

    fn at(&self, t: i64) -> Option<Option<usize>> {
        self.steps.iter().find(|s| s.0 == t).map(|s| s.1)
    }

    /// The last step before `t`, if it is at most a beat ago and since
    /// `zero`.
    fn before(&self, t: i64, zero: i64) -> Option<Option<usize>> {
        self.steps.iter().filter(|s| s.0 < t && s.0 >= zero.max(t - PPQ)).max_by_key(|s| s.0).map(|s| s.1)
    }
}

/// A clock stepping through an arp: the notes held at `at` in the clip play,
/// and the arp's own time counts steps.
#[derive(Debug, Clone, Copy)]
struct Stepped {
    arp: usize,
    at: i64,
}

/// What a run of the chain is asked about.
#[derive(Debug, Clone, Copy)]
struct Ask {
    len: i64,
    cycle: u64,
    stepped: Option<Stepped>,
    /// The clip's own length, before a clocked arp.
    clip: i64,
}

/// A knob of the chain.
#[derive(Debug, Clone)]
struct Knob {
    nodes: Vec<usize>,
    /// The lane of a euclid, and its parameter there.
    lane: usize,
    key: String,
    spec: &'static ParamSpec,
    value: f32,
    /// The clip's automation of it, and the position it is in place of.
    auto: Vec<Breakpoint>,
    base: f32,
}

/// The modules behind one source of a clip, running.
#[derive(Debug)]
pub struct Runner {
    /// Each after what feeds it: the last is the source.
    nodes: Vec<Node>,
    knobs: Vec<Knob>,
    len: i64,
    looped: bool,
    /// What the notes' chances draw from, and what the take adds to seeds.
    dice: u64,
    salt: u64,
    /// The arp a clock steps through, and where its count started.
    arp: Option<usize>,
    from: u32,
    /// Where the module a clock steps through is enabled, if not everywhere.
    on: Option<Vec<Block>>,
    room: Vec<Note>,
}

impl Clone for Runner {
    /// One with room and knobs of its own, so that running it allocates
    /// nothing.
    fn clone(&self) -> Runner {
        let mut nodes = self.nodes.clone();
        nodes.iter_mut().for_each(Node::part);
        let (knobs, room) = (self.knobs.clone(), Vec::with_capacity(self.room.capacity()));
        Runner { nodes, knobs, room, on: self.on.clone(), ..*self }
    }
}

fn push(out: &mut Vec<Note>, n: Note) {
    // (the room is made for the most there can be)
    debug_assert!(out.len() < out.capacity(), "no room for a note");
    if out.len() < out.capacity() {
        out.push(n);
    }
}

/// Does `n` sound in the window?
fn sounds(n: &Note, a: i64, b: i64) -> bool {
    n.start.0 < b && n.start.0 + n.len.0 > a
}

/// Sorts by start then pitch and keeps the first of each, without room of
/// its own (there are only ever a few).
fn tidy(out: &mut Vec<Note>, from: usize) {
    let key = |n: &Note| (n.start.0, n.pitch);
    for i in from + 1..out.len() {
        let mut j = i;
        while j > from && key(&out[j - 1]) > key(&out[j]) {
            out.swap(j - 1, j);
            j -= 1;
        }
    }
    let mut kept = from;
    for i in from..out.len() {
        if kept == from || key(&out[kept - 1]) != key(&out[i]) {
            out.swap(kept, i);
            kept += 1;
        }
    }
    out.truncate(kept);
}

/// Keeps of the notes from `from` on what sounds in ticks `a..b`: one that
/// began before goes on from `a`, unless little is left of it.
fn trim(out: &mut Vec<Note>, from: usize, a: i64, b: i64) {
    retain(out, from, |n| n.start.0 < b && (n.start.0 >= a || n.start.0 + n.len.0 - a >= crate::CHASE_MIN));
    for n in &mut out[from..] {
        let end = (n.start.0 + n.len.0).min(b);
        let late = (a - n.start.0).max(0);
        if late > 0 {
            n.expr = n.expr.from(Ticks(late));
        }
        n.start.0 += late;
        n.len = Ticks((end - n.start.0).max(1));
    }
}

/// Keeps the notes from `from` on that `keep` says to.
fn retain(out: &mut Vec<Note>, from: usize, keep: impl Fn(&Note) -> bool) {
    let mut kept = from;
    for i in from..out.len() {
        if keep(&out[i]) {
            out.swap(kept, i);
            kept += 1;
        }
    }
    out.truncate(kept);
}

/// The most notes of `v` that sound within any two bars.
fn most(v: &[Note]) -> usize {
    let long = v.iter().map(|n| n.len.0).max().unwrap_or(0) + 8 * PPQ;
    let mut first = 0;
    let mut most = 0;
    for (i, n) in v.iter().enumerate() {
        while v[first].start.0 + long < n.start.0 {
            first += 1;
        }
        most = most.max(i + 1 - first);
    }
    most
}

impl Runner {
    /// The chain behind what `source` (or only its ring `ring`, for a euclid)
    /// plays in `clip`, its `knobs` moved by signals. `None` if there is no such clip or source.
    pub fn new(
        doc: &Document,
        clip: ClipId,
        source: ModuleId,
        ring: Option<usize>,
        knobs: &[LiveKnob],
    ) -> Option<Runner> {
        let c = doc.clips.get(&clip)?;
        doc.modules.get(&source)?;
        let mut ids: Vec<(ModuleId, Option<usize>)> = Vec::new();
        let mut nodes: Vec<Node> = Vec::new();
        add(doc, clip, (source, ring), &mut ids, &mut nodes, 0);
        // the knobs a signal moves are all there to be set
        let mut moved = Vec::new();
        for k in knobs {
            let Some(spec) = doc.modules.get(&k.module).and_then(|m| crate::spec(&m.kind, &k.param)) else { continue };
            let mut on = Vec::new();
            // (the rings of a euclid may be nodes of their own)
            for node in (0..ids.len()).filter(|i| ids[*i].0 == k.module) {
                let m = &mut nodes[node].module;
                let value = m.params.get(&k.param).copied().unwrap_or(spec.default);
                m.params.insert(k.param.clone(), value);
                on.push(node);
            }
            let (lane, key) = match doc.modules[&k.module].kind.as_str() {
                EUCLID => euclid::parse(&k.param).map_or((0, ""), |(l, k)| (l, k)),
                _ => (0, k.param.as_str()),
            };
            moved.push(Knob {
                nodes: on,
                lane,
                key: key.into(),
                spec,
                value: f32::NAN,
                auto: k.auto.clone(),
                base: k.base,
            });
        }
        nodes.iter_mut().for_each(Node::part);
        // (the steps of a clock lie where its pulses are, not on the grid)
        let clocked = clocked::clocked_in(doc, source, clip);
        let mut on = None;
        for i in (0..ids.len()).filter(|i| Some(ids[*i].0) == clocked) {
            on = nodes[i].blocks.take().map(|b| b.0).or(on);
        }
        let arp = clocked
            .filter(|m| doc.modules[m].kind == notefx::ARP && crate::processes(doc, *m, clip))
            .and_then(|m| ids.iter().position(|i| i.0 == m));
        let room = nodes.iter().map(|n| 4 * n.most()).sum::<usize>();
        // (what a chord makes of what it is given)
        let chords = nodes.iter().filter(|n| n.module.kind == notefx::CHORD).count() as u32;
        let room = (room + 64).saturating_mul(4usize.saturating_pow(chords)).min(1 << 16);
        Some(Runner {
            nodes,
            knobs: moved,
            len: c.length.0.max(1),
            looped: c.looped,
            dice: crate::dice::clip_salt(doc, c),
            salt: crate::dice::salt_in(doc, clip),
            arp,
            from: 0,
            on,
            room: Vec::with_capacity(room),
        })
    }

    /// The curves its notes may follow.
    pub fn curves(&self) -> impl Iterator<Item = sat_doc::CurveId> + '_ {
        let written = self.nodes.iter().flat_map(|n| match &n.kind {
            Kind::Notes(v, _) => v.as_slice(),
            _ => &[],
        });
        let steps = self.nodes.iter().flat_map(|n| match &n.kind {
            Kind::Euclid(_, s) => s.as_slice(),
            _ => &[],
        });
        let added = self.nodes.iter().flat_map(|n| &n.added);
        written.chain(added).map(|n| n.expr).chain(steps.map(|s| s.expr)).filter_map(|e| e.curves)
    }

    /// Turns the `i`th knob to position `pos` (0–1), or as far from where its
    /// automation has it at tick `at`, counted on from the clip's first time
    /// round, as `pos` is from where it was set.
    pub fn turn(&mut self, i: usize, pos: f32, at: i64) {
        let Some(k) = self.knobs.get_mut(i) else { return };
        let pos = match k.auto.is_empty() {
            true => pos,
            false => {
                let at = if self.looped { at.rem_euclid(self.len) } else { at };
                live::level_at(&k.auto, at) + pos - k.base
            }
        };
        let v = if k.spec.whole() {
            k.spec.at(pos as f64)
        } else {
            k.spec.min + (k.spec.max - k.spec.min) * pos.clamp(0.0, 1.0)
        };
        if v == k.value {
            return;
        }
        k.value = v;
        for node in &k.nodes {
            self.nodes[*node].set(k.lane, &k.key, v);
        }
    }

    /// Forgets what it has played: the song is somewhere else now.
    pub fn restart(&mut self) {
        // (the count starts with the first step to come)
        self.from = u32::MAX;
        for n in &mut self.nodes {
            if let Kind::Arp(trail) = &mut n.kind {
                trail.clear();
            }
        }
    }

    /// The most notes it may play at once.
    pub fn most(&self) -> usize {
        self.room.capacity()
    }

    /// Calls `out` with the notes that start at clip ticks `a..b`, counted
    /// on from the clip's first time round (`cycle` more times round are
    /// behind it). With `begun`, those already sounding at `a` start there.
    /// A note stops where the clip comes round.
    pub fn play(&mut self, cycle: u64, a: i64, b: i64, begun: bool, mut out: impl FnMut(Note)) {
        let len = self.len;
        let (first, last) = (a.div_euclid(len), (b - 1).div_euclid(len));
        for k in first.max(0)..=last {
            if k > 0 && !self.looped {
                break;
            }
            let zero = k * len;
            let (from, to) = ((a - zero).max(0), (b - zero).min(len));
            let cycle = cycle + k as u64;
            let ask = Ask { len, cycle, stepped: None, clip: len };
            let mut room = std::mem::take(&mut self.room);
            room.clear();
            self.ask(self.nodes.len() - 1, from, to, &ask, &mut room);
            for (i, n) in room.iter().enumerate() {
                let end = (n.start.0 + n.len.0).min(len);
                let late = from - n.start.0;
                if late > 0 && !(begun && k == first && end - from >= crate::CHASE_MIN) || !self.rolls(&room, i, cycle)
                {
                    continue;
                }
                let (start, expr) = if late > 0 { (from, n.expr.from(Ticks(late))) } else { (n.start.0, n.expr) };
                out(Note { start: Ticks(zero + start), len: Ticks((end - start).max(1)), expr, ..*n });
            }
            self.room = room;
        }
    }

    /// Is what a clock steps through enabled at tick `t`, counted on from the
    /// clip's first time round?
    pub fn on_at(&self, t: i64) -> bool {
        self.on.as_ref().is_none_or(|v| v.iter().any(|b| b.has(Ticks(t.rem_euclid(self.len)))))
    }

    /// Does a clock step through an arp here, rather than through what the
    /// modules play on the song's grid?
    pub fn steps_arp(&self) -> bool {
        self.arp.is_some()
    }

    /// What step `n` of a clock plays when it steps through an arp, at tick
    /// `at` of the clip: notes from 0, a step being `step` long.
    pub fn step(&mut self, cycle: u64, at: i64, n: u32, step: i64, mut out: impl FnMut(Note)) {
        let Some(arp) = self.arp else { return };
        if at >= self.len && !self.looped {
            return;
        }
        let (cycle, at) = (cycle + at.div_euclid(self.len).max(0) as u64, at.rem_euclid(self.len));
        let mut room = std::mem::take(&mut self.room);
        room.clear();
        // with nothing held the arp waits at its first step
        let before = Ask { len: self.len, cycle, stepped: None, clip: self.len };
        for i in 0..self.nodes[arp].inputs.len() {
            self.given(self.nodes[arp].inputs[i], at, at + 1, &before, &mut room);
        }
        if room.is_empty() || n < self.from {
            self.from = n + room.is_empty() as u32;
        }
        if !room.is_empty() {
            room.clear();
            let k = (n - self.from) as i64;
            let ask = Ask { len: i64::MAX / 4, stepped: Some(Stepped { arp, at }), ..before };
            self.ask(self.nodes.len() - 1, k * step, (k + 1) * step, &ask, &mut room);
            for (i, n) in room.iter().enumerate().filter(|(_, n)| n.start.0 >= k * step) {
                if self.rolls(&room, i, turing::mix(cycle) ^ at as u64) {
                    out(Note { start: Ticks(n.start.0 - k * step), ..*n });
                }
            }
        }
        self.room = room;
    }

    /// Does note `i` of `row` (by start, then pitch) play this time, by its
    /// chance?
    fn rolls(&self, row: &[Note], i: usize, cycle: u64) -> bool {
        row[i].chance >= 1.0 || crate::dice::plays(self.dice, cycle, row, i)
    }

    /// Adds the notes of node `i` that sound in ticks `a..b` to `out`, by
    /// start and pitch.
    fn ask(&mut self, i: usize, a: i64, b: i64, ask: &Ask, out: &mut Vec<Note>) {
        // (in the steps of a clocked arp there is no place in the clip)
        let blocks = match ask.stepped {
            None => self.nodes[i].blocks.take(),
            Some(_) => None,
        };
        let Some((on, off)) = blocks else { return self.made(i, a, b, ask, out) };
        let base = out.len();
        match &self.nodes[i].kind {
            Kind::Each => self.each(i, a, b, Some(&on), ask, out),
            Kind::Arp(_) => {
                let seed = crate::roll(self.nodes[i].dice, ask.cycle) ^ self.salt;
                for v in [&on, &off] {
                    for w in v.iter().filter(|w| w.start.0 < b && w.end().0 > a) {
                        let (from, x, y) = (out.len(), a.max(w.start.0), b.min(w.end().0));
                        if std::ptr::eq(v, &on) {
                            self.arp(i, (x, y, w.start.0), ask, seed, out);
                        } else {
                            self.held_over(i, x, y, ask, out);
                        }
                        trim(out, from, w.start.0, w.end().0);
                    }
                }
            }
            _ => {
                for w in on.iter().filter(|w| w.start.0 < b && w.end().0 > a) {
                    // what it makes from `from` on, round by round
                    let into = w.from.0 - w.start.0;
                    let (x, y) = (a.max(w.start.0) + into, b.min(w.end().0) + into);
                    for k in x.div_euclid(ask.len)..=(y - 1).div_euclid(ask.len) {
                        let zero = k * ask.len;
                        let (x, y) = ((x - zero).max(0), (y - zero).min(ask.len));
                        let from = out.len();
                        let round = Ask { cycle: (ask.cycle as i64 + k).max(0) as u64, ..*ask };
                        self.made(i, x, y, &round, out);
                        // (a note ends where its round does)
                        trim(out, from, (w.from.0 - zero).max(0), (w.end().0 + into - zero).min(ask.len));
                        out[from..].iter_mut().for_each(|n| n.start.0 += zero - into);
                    }
                }
            }
        }
        self.nodes[i].blocks = Some((on, off));
        tidy(out, base);
    }

    /// Adds the notes that come into node `i` and sound in ticks `a..b`.
    fn held_over(&mut self, i: usize, a: i64, b: i64, ask: &Ask, out: &mut Vec<Note>) {
        for j in 0..self.nodes[i].inputs.len() {
            self.given(self.nodes[i].inputs[j], a, b, ask, out);
        }
    }

    /// [`Self::ask`] of a node that takes notes one by one: those that start
    /// in `blocks` (or all) are shaped, the others pass.
    fn each(&mut self, i: usize, a: i64, b: i64, blocks: Option<&[Block]>, ask: &Ask, out: &mut Vec<Note>) {
        let base = out.len();
        let seed = crate::roll(self.nodes[i].dice, ask.cycle) ^ self.salt;
        let (early, late) = notefx::reach(&self.nodes[i].module.kind);
        self.held_over(i, a - late, b + early, ask, out);
        // what it makes goes after what it is given, then in its place
        let given = out.len();
        for j in base..given {
            let n = out[j];
            if blocks.is_some_and(|v| !v.iter().any(|w| w.has(n.start))) {
                if sounds(&n, a, b) {
                    push(out, n);
                }
                continue;
            }
            notefx::each(&self.nodes[i].module, n, Ticks(ask.len), seed, &mut |n| {
                if sounds(&n, a, b) {
                    push(out, n);
                }
            });
        }
        out.drain(base..given);
    }

    /// [`Self::ask`], were the node enabled everywhere.
    fn made(&mut self, i: usize, a: i64, b: i64, ask: &Ask, out: &mut Vec<Note>) {
        let base = out.len();
        // what feeds an arp a clock steps through is heard where the clip is
        let seed = crate::roll(self.nodes[i].dice, ask.cycle) ^ self.salt;
        match &self.nodes[i].kind {
            Kind::Each => self.each(i, a, b, None, ask, out),
            Kind::Arp(_) => self.arp(i, (a, b, 0), ask, seed, out),
            Kind::Notes(..) | Kind::Euclid(..) | Kind::Turing(..) | Kind::Chords(..) => {
                self.nodes[i].generate(a, b, ask, seed, self.salt, out)
            }
        }
        self.edit(i, a, b, base, out);
    }

    /// Adds the notes that come in at `from` and sound in ticks `a..b`, each
    /// with its pitch and velocity (see [`crate::wires::tie`]).
    fn given(&mut self, from: Input, a: i64, b: i64, ask: &Ask, out: &mut Vec<Note>) {
        let base = out.len();
        self.ask(from.base, a, b, ask, out);
        let end = out.len();
        if !from.pitched {
            out[base..].iter_mut().for_each(|n| n.pitch = 60);
        }
        // what goes with a note started with it, or was the last before it
        // (looked for as far back as a bar)
        let first = out[base..].iter().map(|n| n.start.0).fold(a, i64::min) - 4 * PPQ;
        for (node, pitch) in [(from.pitch, true), (from.vel, false)] {
            let Some(node) = node.filter(|_| end > base) else { continue };
            self.ask(node, first, b, ask, out);
            let (gate, other) = out[base..].split_at_mut(end - base);
            crate::wires::tie(gate, other, |n, o| match pitch {
                true => n.pitch = o.map_or(60, |o| o.pitch),
                false => n.velocity = o.map_or(0.0, |o| o.velocity),
            });
            out.truncate(end);
        }
    }

    /// Takes out and puts in what was by hand, and puts the notes of node
    /// `i` from `base` on in order.
    fn edit(&self, i: usize, a: i64, b: i64, base: usize, out: &mut Vec<Note>) {
        let Node { removed, added, .. } = &self.nodes[i];
        let same = |n: &Note, x: &Note| (x.start, x.pitch) == (n.start, n.pitch);
        if !removed.is_empty() || !added.is_empty() {
            retain(out, base, |n| !removed.contains(&(n.start, n.pitch)) && !added.iter().any(|x| same(n, x)));
            for n in added.iter().filter(|n| sounds(n, a, b)) {
                push(out, *n);
            }
        }
        tidy(out, base);
    }

    /// What arp `i`, enabled since `zero`, plays in ticks `a..b`.
    fn arp(&mut self, i: usize, (a, b, zero): (i64, i64, i64), ask: &Ask, seed: u64, out: &mut Vec<Note>) {
        let stepped = ask.stepped.filter(|s| s.arp == i);
        let base = out.len();
        let rate = crate::spec::rate_ticks(self.nodes[i].module.params.get("rate").copied().unwrap_or(1.0));
        let (long, upto) = (notefx::arp_len(&self.nodes[i].module).0, b.min(ask.len));
        let mut t = (a - long + 1).max(zero);
        t += (rate - t % rate) % rate;
        while t < upto {
            let from = out.len();
            let step = match stepped {
                Some(s) => {
                    let ask = Ask { len: ask.clip, stepped: None, ..*ask };
                    self.held(i, s.at, &ask, out);
                    Some((t / rate) as usize)
                }
                None => {
                    let step = self.count(i, (t, zero), rate, ask, out);
                    self.held(i, t, ask, out);
                    step
                }
            };
            let note = step.and_then(|n| notefx::arp_step(&self.nodes[i].module, &mut out[from..], t, n, seed));
            out.truncate(from);
            if let Some(n) = note.filter(|n| sounds(n, a, b)) {
                push(out, n);
            }
            t += rate;
        }
        debug_assert!(out.len() >= base);
    }

    /// Adds what arp `i` has held at `t` to `out`.
    fn held(&mut self, i: usize, t: i64, ask: &Ask, out: &mut Vec<Note>) {
        self.held_over(i, t, t + 1, ask, out);
    }

    /// The how manieth step since notes were held arp `i` plays at `t`:
    /// one on from the step before, or counted back where it comes in.
    fn count(&mut self, i: usize, (t, zero): (i64, i64), rate: i64, ask: &Ask, out: &mut Vec<Note>) -> Option<usize> {
        /// Steps counted back at most: a whole number of most rounds.
        const BACK: usize = 240;
        let base = out.len();
        let Kind::Arp(trail) = &mut self.nodes[i].kind else { return None };
        if trail.cycle != ask.cycle {
            trail.cycle = ask.cycle;
            trail.clear();
        }
        if let Some(n) = trail.at(t) {
            return n;
        }
        let before = trail.before(t, zero);
        let mut holds = |me: &mut Runner, t: i64| {
            me.held(i, t, ask, out);
            let any = out.len() > base;
            out.truncate(base);
            any
        };
        let n = if !holds(self, t) {
            None
        } else if let Some(n) = before {
            Some(n.map_or(0, |n| n + 1))
        } else {
            let mut n = 0;
            while n < BACK && t - (n as i64 + 1) * rate >= zero && holds(self, t - (n as i64 + 1) * rate) {
                n += 1;
            }
            Some(n)
        };
        if let Kind::Arp(trail) = &mut self.nodes[i].kind {
            trail.put(t, n);
        }
        n
    }
}

impl Node {
    /// Sets a knob (of ring `lane` of a euclid).
    fn set(&mut self, lane: usize, key: &str, v: f32) {
        let Node { kind, module, .. } = self;
        if let Kind::Euclid(lanes, _) = kind {
            if let Some(l) = lanes.get_mut(lane) {
                l.set(key, v);
            }
            return;
        }
        if let Some(x) = module.params.get_mut(key) {
            *x = v;
        }
        match kind {
            Kind::Turing(p, now) => {
                let was = p.steps;
                *p = turing::Params::of(module);
                // (a new chance of change changes what comes, not what was)
                if was != p.steps
                    && let Some(r) = &mut now.now
                {
                    (r.at, r.reg) = (0, r.start);
                }
            }
            Kind::Chords(p, slots, voices) => {
                *p = chords::Params::of(module);
                for (v, x) in voices.iter_mut().zip(chords::voicings(p, slots)) {
                    *v = x;
                }
            }
            _ => {}
        }
    }

    /// Gives it knobs that nothing else shares, so that setting one copies
    /// nothing.
    fn part(&mut self) {
        self.module.params = self.module.params.iter().map(|(k, v)| (k.clone(), *v)).collect();
    }

    /// The most notes it adds at once.
    fn most(&self) -> usize {
        let own = match &self.kind {
            Kind::Notes(v, _) => most(v),
            // (a step, its neighbours, and all they are cut into)
            Kind::Euclid(l, _) => l.len() * 8 * (Step::MAX_RATCHET as usize + 1),
            Kind::Turing(..) => 64,
            Kind::Chords(..) => 1024,
            Kind::Arp(_) => 64,
            Kind::Each => 0,
        };
        own + most(&self.added)
    }

    /// The notes a generator plays in ticks `a..b`, in no order.
    fn generate(&mut self, a: i64, b: i64, ask: &Ask, seed: u64, salt: u64, out: &mut Vec<Note>) {
        let (len, ring) = (ask.len, self.ring);
        match &mut self.kind {
            Kind::Notes(v, long) => {
                let first = v.partition_point(|n| n.start.0 + *long <= a);
                for n in v[first..].iter().take_while(|n| n.start.0 < b).filter(|n| sounds(n, a, b)) {
                    push(out, *n);
                }
            }
            Kind::Euclid(lanes, edits) => {
                let base = out.len();
                for (l, p) in
                    lanes.iter().enumerate().filter(|(l, p)| ring.is_none_or(|r| r == *l) && !p.mute && p.rate.0 > 0)
                {
                    let (l, rate) = (l as u16, p.rate.0);
                    // (a step may start half a step early, with a grace
                    // note before it, or a whole one late, and last one)
                    let first = (a.div_euclid(rate) - 3).max(0) as usize;
                    let last = ((b + euclid::FLAM.0).div_euclid(rate) + 1).max(0) as usize;
                    for k in first..(last + 1).min(p.count(Ticks(len))) {
                        let e = edits.binary_search_by_key(&(l, k as u32), |e| (e.lane, e.step)).ok();
                        let st = p.step_state(p.hit(k), l, k, e.map(|i| &edits[i]));
                        if st.on {
                            p.step_notes(k, &st, Ticks(len), &mut |n| {
                                if sounds(&n, a, b) {
                                    push(out, n);
                                }
                            });
                        }
                    }
                }
                // the louder of two on the same pitch is first
                out[base..].sort_unstable_by(|x, y| y.velocity.total_cmp(&x.velocity));
            }
            Kind::Turing(p, now) => {
                let (rate, long) = (p.rate.0, p.note_len().0);
                let what = if p.reseed {
                    Drift { seed, dice: seed, rounds: 0 }
                } else {
                    let seed = crate::roll(self.dice, 0);
                    let (dice, rounds) = turing::drift(seed ^ salt, ask.cycle);
                    Drift { seed, dice, rounds }
                };
                let n = ((len + rate - 1) / rate) as usize;
                let first = ((a - long).div_euclid(rate) + 1).max(0) as usize;
                for k in first.. {
                    let start = k as i64 * rate;
                    if start >= b.min(len) {
                        break;
                    }
                    let s = p.read(&now.to(p, what, n, k));
                    let n = Note {
                        start: Ticks(start),
                        len: Ticks(long.min(len - start).max(1)),
                        pitch: s.pitch,
                        velocity: p.vel,
                        chance: 1.0,
                        expr: sat_doc::Expr::NONE,
                    };
                    if s.on && sounds(&n, a, b) {
                        push(out, n);
                    }
                }
            }
            Kind::Chords(p, slots, voices) => {
                chords::play(p, slots, voices, Ticks(len), (a, b), &mut |n| push(out, n));
            }
            Kind::Each | Kind::Arp(_) => {}
        }
    }
}

impl Turning {
    /// The register at step `k` of round `what`, of `n` steps.
    fn to(&mut self, p: &turing::Params, what: Drift, n: usize, k: usize) -> turing::Register {
        let begin = |start| Round { what, start, at: 0, reg: start };
        let mut r = match self.now {
            Some(r) if r.what == what && r.at <= k => r,
            Some(r) if r.what == what => begin(r.start),
            // the next round goes on from the last
            Some(r) if (Drift { rounds: r.what.rounds + 1, ..r.what }) == what => {
                let (at, mut reg) = if r.at <= n { (r.at, r.reg) } else { (0, r.start) };
                (at..n).for_each(|_| p.turn(&mut reg));
                p.home(n, &mut reg);
                begin(reg)
            }
            _ => begin(p.round(n, what.seed, what.dice, what.rounds)),
        };
        // (two bars of steps behind, as what comes after asks for them again)
        let keep = k.saturating_sub(32);
        (r.at..keep).for_each(|_| p.turn(&mut r.reg));
        r.at = r.at.max(keep);
        self.now = Some(r);
        let mut reg = r.reg;
        (r.at..k).for_each(|_| p.turn(&mut reg));
        reg
    }
}

/// Adds `id` (only its ring, if it says one) and what feeds it, and says
/// which node it is.
fn add(
    doc: &Document,
    clip: ClipId,
    (id, ring): (ModuleId, Option<usize>),
    ids: &mut Vec<(ModuleId, Option<usize>)>,
    nodes: &mut Vec<Node>,
    depth: usize,
) -> Option<usize> {
    if let Some(i) = ids.iter().position(|m| *m == (id, ring)) {
        return Some(i);
    }
    let m = doc.modules.get(&id)?;
    let module = macros::resolved(doc, m);
    let pattern = doc.pattern(id, clip);
    let mut inputs = Vec::new();
    let kind = if notefx::is_processor(&m.kind) {
        if depth >= crate::MAX_CHAIN {
            return None;
        }
        let sides = notefx::sides(&m.kind);
        for side in sides {
            let up = |sig: &str| crate::upstream(doc, id, &format!("{sig}{side}"));
            let ups = [up("gate"), up("pitch"), up("vel")];
            // (one of several no gate comes into plays nothing)
            let gated = ups[0].as_ref().is_some_and(|u| crate::gated(doc, u.module));
            let Some(base) = ups.iter().flatten().next().filter(|_| gated || sides.len() == 1).cloned() else {
                continue;
            };
            let mut node =
                |p: &PortRef| add(doc, clip, (p.module, crate::wires::ring_of(&p.port)), ids, nodes, depth + 1);
            let Some(at) = node(&base) else { continue };
            let mut beside = |p: &Option<PortRef>| p.as_ref().filter(|p| p.module != base.module).and_then(&mut node);
            let (pitch, vel) = (beside(&ups[1]), beside(&ups[2]));
            inputs.push(Input { base: at, pitch, pitched: ups[1].is_some(), vel });
        }
        match m.kind.as_str() {
            notefx::ARP => Kind::Arp(Trail::new()),
            _ => Kind::Each,
        }
    } else if crate::is_generator(&m.kind) {
        match m.kind.as_str() {
            EUCLID => {
                let mut steps: Vec<Step> = pattern.map(|p| p.steps.iter().copied().collect()).unwrap_or_default();
                steps.sort_by_key(|s| (s.lane, s.step));
                steps.dedup_by_key(|s| (s.lane, s.step));
                Kind::Euclid(euclid::lanes(&module), steps)
            }
            TURING => Kind::Turing(turing::Params::of(&module), Turning::default()),
            _ => {
                let (p, slots) = (chords::Params::of(&module), chords::progression(doc, id, clip));
                let voices = chords::voiced(&p, &slots);
                Kind::Chords(p, slots, voices)
            }
        }
    } else {
        let mut v: Vec<Note> = pattern.map(|p| p.notes.iter().copied().collect()).unwrap_or_default();
        if let Some(i) = ring {
            v.retain(|n| euclid::ring_at(m, n.pitch) == i);
        }
        crate::sort(&mut v);
        let long = v.iter().map(|n| n.len.0).max().unwrap_or(0);
        Kind::Notes(v, long)
    };
    let edits = pattern.map(|p| &p.overrides);
    let mut added: Vec<Note> = edits.map(|o| o.added.iter().copied().collect()).unwrap_or_default();
    crate::sort(&mut added);
    nodes.push(Node {
        kind,
        module,
        ring,
        inputs,
        dice: crate::dice_for(doc, id, clip),
        blocks: doc.blocks_of(id, clip).map(|v| {
            let off = crate::blocks::gaps(&v, doc.clips[&clip].length);
            (v, off)
        }),
        removed: edits.map(|o| o.removed.iter().copied().collect()).unwrap_or_default(),
        added,
    });
    ids.push((id, ring));
    Some(nodes.len() - 1)
}

/// What `module` plays the `cycle`th time round `clip` with its region's
/// automation of the knobs behind it, and no signal moving any: what there is
/// to look at, or to write down.
pub fn seen_notes(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64) -> Vec<Note> {
    /// How often the knobs are looked at, in ticks.
    const STEP: i64 = 30;
    let mut knobs = live::knobs(doc, clip, module);
    knobs.retain(|k| !k.auto.is_empty());
    let runner = if knobs.is_empty() { None } else { Runner::new(doc, clip, module, None, &knobs) };
    let Some(mut r) = runner else { return crate::effective_notes_at(doc, module, clip, cycle) };
    let mut out = Vec::new();
    for a in (0..r.len).step_by(STEP as usize) {
        for (i, k) in knobs.iter().enumerate() {
            r.turn(i, k.base, a);
        }
        r.play(cycle, a, (a + STEP).min(r.len), false, |n| out.push(n));
    }
    out.sort_by_key(|n| (n.start, n.pitch));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{add_module, euclid, live};
    use sat_doc::{History, ModRoute, ModRouteId, Op, Overrides, ParamTarget, PortRef};

    /// A module's kind and what its knobs are at.
    type Set<'a> = (&'a str, &'a [(&'a str, f32)]);

    /// A clip of two bars fed by `kinds` in a row (the first a source).
    fn chained(kinds: &[Set]) -> (History, Vec<ModuleId>, ClipId) {
        let (mut h, first, clip) = crate::tests::setup(kinds[0].0);
        let zone = h.doc().modules[&first].zone;
        let mut ids = vec![first];
        for (i, (kind, set)) in kinds.iter().enumerate() {
            if i > 0 {
                let (m, op) = add_module(h.doc(), zone, kind, (300.0 * i as f32, 0.0));
                h.apply("add", [op]).unwrap();
                let side = notefx::sides(kind)[0];
                let ops = crate::wires::chain_ops(h.doc(), ids[i - 1], m, side).unwrap();
                h.apply("cable", ops).unwrap();
                ids.push(m);
            }
            let set = set.iter().map(|(k, v)| Op::SetValue {
                target: ParamTarget::Module { module: ids[i], param: (*k).into() },
                value: *v,
            });
            h.apply("set", set.collect::<Vec<_>>()).unwrap();
        }
        h.apply(
            "long",
            [Op::UpdateClip {
                id: clip,
                props: sat_doc::ClipProps { length: Some(Ticks(8 * PPQ)), ..Default::default() },
            }],
        )
        .unwrap();
        let track = h.doc().clips[&clip].track;
        let ops = crate::play_ops(h.doc(), track, *ids.last().unwrap(), clip);
        h.apply("play", ops).unwrap();
        (h, ids, clip)
    }

    /// What it plays over the clip, asked about `step` ticks at a time.
    fn ran(r: &mut Runner, cycle: u64, step: i64) -> Vec<Note> {
        let mut out = Vec::new();
        let mut a = 0;
        while a < r.len {
            r.play(cycle, a, (a + step).min(r.len), false, |n| out.push(n));
            a += step;
        }
        out.sort_by_key(|n| (n.start, n.pitch));
        out
    }

    #[test]
    fn at_rest_it_plays_what_is_worked_out_ahead() {
        let n = |at: i64, len: i64, pitch| Note {
            start: Ticks(at),
            len: Ticks(len),
            pitch,
            velocity: 0.6,
            chance: 1.0,
            expr: sat_doc::Expr::NONE,
        };
        let written = [n(0, 4000, 60), n(0, 900, 64), n(500, 3000, 67), n(3840, 3840, 62), n(7000, 700, 72)];
        let gen_sets: [Set; 7] = [
            (crate::PIANO_ROLL, &[]),
            (EUCLID, &[("steps", 7.0), ("hits", 5.0), ("rot", 2.0), ("acc", 2.0), ("swing", 0.8), ("gate", 1.0)]),
            (TURING, &[("change", 0.5), ("gate", 0.9), ("reseed", 1.0)]),
            (TURING, &[("change", 0.3), ("steps", 7.0)]),
            (chords::CHORD_BUILDER, &[("rhythm", 6.0), ("strum", 2.0), ("swing", 0.4), ("bass", 1.0)]),
            (chords::CHORD_BUILDER, &[("rhythm", 9.0), ("gate", 1.0), ("swing", 0.6)]),
            (chords::CHORD_BUILDER, &[("rhythm", 0.0)]),
        ];
        let tails: [&[Set]; 5] = [
            &[],
            &[(notefx::TRANSPOSE, &[("semis", 5.0)]), (notefx::SCALE, &[("shift", 2.0)])],
            &[(notefx::CHORD, &[("strum", 3.0), ("inversion", 1.0)]), (notefx::VELOCITY, &[("random", 0.5)])],
            &[(notefx::ARP, &[("mode", 2.0), ("octaves", 2.0), ("gate", 1.0)]), (notefx::GROOVE, &[("random", 0.5)])],
            &[
                (notefx::GROOVE, &[("quantize", 0.5)]),
                (notefx::ARP, &[("mode", 3.0), ("rate", 0.0)]),
                (notefx::CHORD, &[]),
                (notefx::ARP, &[("mode", 1.0), ("rate", 2.0)]),
            ],
        ];
        for head in gen_sets {
            for tail in tails {
                let all: Vec<_> = std::iter::once(head).chain(tail.iter().copied()).collect();
                let (mut h, ids, clip) = chained(&all);
                match head.0 {
                    crate::PIANO_ROLL => {
                        let notes = written.into_iter().collect();
                        h.apply("notes", [Op::WritePattern { module: ids[0], clip, notes }]).unwrap();
                    }
                    EUCLID => {
                        h.apply("ring", euclid::add_lane(h.doc(), ids[0], 55, 5).unwrap()).unwrap();
                        let edit = Step { force: 1, ratchet: 3, flam: true, nudge: -0.4, ..Step::at(1, 4) };
                        h.apply("step", euclid::set_step(h.doc(), ids[0], clip, edit)).unwrap();
                    }
                    chords::CHORD_BUILDER => {
                        let chords = chords::lay_out(chords::preset(5), Ticks(8 * PPQ));
                        h.apply("chords", [Op::WriteChords { module: ids[0], clip, chords }]).unwrap();
                    }
                    _ => {}
                }
                let source = *ids.last().unwrap();
                h.set_take(sat_doc::Performance { play: 5, lap: 0 });
                for blocks in [false, true] {
                    // enabled here and there: moved, cut short and on past its end
                    let b = |start: i64, len: i64, from: i64| sat_doc::Block {
                        start: Ticks(start),
                        len: Ticks(len),
                        from: Ticks(from),
                    };
                    for (i, m) in ids.iter().enumerate().filter(|_| blocks) {
                        let blocks = match i {
                            0 => im::vector![b(480, 2500, 100), b(3000, 4000, 6000)],
                            _ => im::vector![b(0, 1100, 0), b(1920 + 100 * i as i64, 3000, 1920 + 100 * i as i64)],
                        };
                        h.apply(
                            "row",
                            [Op::SetRow { module: *m, on: true }, Op::SetBlocks { clip, module: *m, blocks }],
                        )
                        .unwrap();
                    }
                    let mut r = Runner::new(h.doc(), clip, source, None, &[]).unwrap();
                    for cycle in [0, 1, 4, 300] {
                        let want: Vec<(i64, i64, u8, f32)> = crate::effective_notes_at(h.doc(), source, clip, cycle)
                            .iter()
                            .map(|n| (n.start.0, n.len.0.min(8 * PPQ - n.start.0).max(1), n.pitch, n.velocity))
                            .collect();
                        assert!(!want.is_empty(), "{all:?}");
                        for step in [23, 960] {
                            let got = ran(&mut r, cycle, step);
                            let got: Vec<_> = got.iter().map(|n| (n.start.0, n.len.0, n.pitch, n.velocity)).collect();
                            assert!(got == want, "{all:?} at {step}, {blocks}:\n{got:?}\n{want:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_region_automates_the_knobs_behind_its_notes() {
        let (mut h, ids, clip) = chained(&[(EUCLID, &[("note", 40.0)])]);
        let target = sat_doc::ParamTarget::Module { module: ids[0], param: "note".into() };
        let half = h.doc().clips[&clip].length.0 / 2;
        let pt = |t: i64, value| Breakpoint { tick: Ticks(t), value, curve: sat_doc::Curve::Hold };
        let points = im::vector![pt(0, 50.0), pt(half, 60.0)];
        h.apply("auto", [Op::SetClipEnvelope { clip, target, points }]).unwrap();
        let knobs = live::knobs(h.doc(), clip, ids[0]);
        assert!(knobs.len() == 1 && knobs[0].pulls.is_empty() && live::clip_is_live(h.doc(), clip));
        let mut r = Runner::new(h.doc(), clip, ids[0], None, &knobs).unwrap();
        // the same on the second time round, and a signal adds to it
        let more = 12.0 / 127.0;
        for (at, add, pitch) in [(0, 0.0, 50), (half, 0.0, 60), (2 * half, 0.0, 50), (0, more, 62)] {
            r.turn(0, knobs[0].base + add, at);
            let notes = ran(&mut r, 0, 960);
            assert!(!notes.is_empty() && notes.iter().all(|n| n.pitch.abs_diff(pitch) <= 1), "{at} {notes:?}");
        }
    }

    #[test]
    fn a_knob_moves_as_finely_as_it_is_turned_and_there_are_as_many_as_there_are() {
        let (mut h, ids, clip) = chained(&[(EUCLID, &[]), (notefx::ARP, &[("rate", 0.0)])]);
        h.apply("ring", euclid::add_lane(h.doc(), ids[0], 55, 5).unwrap()).unwrap();
        let track = h.doc().clips[&clip].track;
        let ig = h.doc().tracks[&track].instrument_zone.unwrap();
        let (lfo, op) = add_module(h.doc(), ig, crate::instrument::LFO, (0.0, 0.0));
        h.apply("lfo", [op]).unwrap();
        let zone = h.doc().modules[&ids[0]].zone;
        let moved: Vec<(usize, &str)> =
            ["note", "hits", "gate", "vel", "rot", "l1.note", "l1.hits", "l1.gate", "l1.vel"]
                .into_iter()
                .map(|k| (0, k))
                .chain([(1, "gate"), (1, "mode"), (1, "octaves")])
                .collect();
        for (m, k) in &moved {
            let id = ModRouteId::new();
            let route = ModRoute::new(id, zone, PortRef::new(lfo, "out"), ids[*m], *k, 0.5);
            h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
        }
        let knobs = live::knobs(h.doc(), clip, ids[1]);
        assert_eq!(knobs.len(), moved.len());
        let mut r = Runner::new(h.doc(), clip, ids[1], None, &knobs).unwrap();
        for (i, k) in knobs.iter().enumerate() {
            r.turn(i, k.base, 0);
        }
        let rest = ran(&mut r, 0, 30);
        let gate = knobs.iter().position(|k| k.module == ids[1] && k.param == "gate").unwrap();
        let mut lens: Vec<i64> = (0..60)
            .map(|i| {
                r.turn(gate, 0.1 + i as f32 / 100.0, 0);
                ran(&mut r, 0, 960)[0].len.0
            })
            .collect();
        lens.dedup();
        assert!(lens.len() > 50, "every position is its own length");
        r.turn(gate, knobs[gate].base, 0);
        let last = knobs.iter().position(|k| k.param == "l1.note").unwrap();
        r.turn(last, 1.0, 0);
        assert_ne!(ran(&mut r, 0, 30), rest);
    }

    #[test]
    fn notes_edited_by_hand_and_ones_under_way_are_heard() {
        let (mut h, ids, clip) = chained(&[(EUCLID, &[("hits", 4.0), ("gate", 1.0)])]);
        let first = crate::effective_notes(h.doc(), ids[0], clip)[0];
        let add = Note { start: Ticks(100), len: Ticks(2000), pitch: 90, ..first };
        let overrides = Overrides { removed: im::ordset![(first.start, first.pitch)], added: im::vector![add] };
        h.apply("none", [Op::WritePattern { module: ids[0], clip, notes: im::vector![] }]).unwrap();
        h.apply("edit", [Op::SetOverrides { module: ids[0], clip, overrides }]).unwrap();
        let mut r = Runner::new(h.doc(), clip, ids[0], None, &[]).unwrap();
        let all = ran(&mut r, 0, 50);
        assert_eq!((all[0].start, all[0].pitch), (add.start, 90));
        let mut begun = Vec::new();
        r.play(0, 600, 610, true, |n| begun.push((n.start.0, n.len.0, n.pitch)));
        assert_eq!(begun, [(600, 1500, 90)]);
        r.play(0, 600, 610, false, |_| panic!("nothing starts here"));
    }

    #[test]
    fn a_ring_and_a_pitch_from_elsewhere_run_as_they_are_worked_out_ahead() {
        // the gates of one ring, with the pitches a scale makes of a turing
        let (mut h, ids, clip) = chained(&[(EUCLID, &[]), (notefx::VELOCITY, &[("random", 0.3)])]);
        h.apply("ring", euclid::add_lane(h.doc(), ids[0], 55, 5).unwrap()).unwrap();
        let zone = h.doc().modules[&ids[0]].zone;
        let (tu, a) = add_module(h.doc(), zone, TURING, (0.0, 300.0));
        h.apply("turing", [a]).unwrap();
        let (sc, b) = add_module(h.doc(), zone, notefx::SCALE, (200.0, 300.0));
        h.apply("scale", [b]).unwrap();
        for (from, port, to, into) in
            [(tu, "pitch", sc, "pitch"), (sc, "pitch", ids[1], "pitch"), (ids[0], "2", ids[1], "gate")]
        {
            let ops = crate::patch(h.doc(), &PortRef::new(from, port), &PortRef::new(to, into), None).unwrap();
            h.apply("cable", ops).unwrap();
        }
        let ahead = |h: &History, m, ring| crate::ring_notes_at(h.doc(), m, ring, clip, 1);
        let same = |m, ring| {
            let want: Vec<_> = ahead(&h, m, ring).iter().map(|n| (n.start, n.pitch, n.velocity)).collect();
            let mut r = Runner::new(h.doc(), clip, m, ring, &[]).unwrap();
            let got: Vec<_> = ran(&mut r, 1, 100).iter().map(|n| (n.start, n.pitch, n.velocity)).collect();
            assert!(!want.is_empty() && got == want, "{got:?}\n{want:?}");
        };
        same(ids[1], None);
        same(ids[0], Some(1));
        assert!(ahead(&h, ids[0], Some(1)).len() < ahead(&h, ids[0], None).len());
    }
}
