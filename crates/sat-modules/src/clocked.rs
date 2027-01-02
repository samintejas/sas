//! Note sources a clock steps through.
//!
//! The euclid, the turing and the arp have a `clock` and a `reset` input.
//! With nothing cabled they step along the song's grid at their own rate.
//! With a cable in `clock`, each pulse plays the next step instead (at the
//! pace of the pulses), and each pulse at `reset` starts over. The note
//! processors after them reshape the steps as they do on the grid.

use im::Vector;
use sat_doc::sat_time::Ticks;
use sat_doc::{Block, ClipId, Document, ModuleId, Note, PortRef};

use crate::{EUCLID, PortKind, PortSpec, TURING, macros, notefx, spec};

/// The input whose pulses step a source.
pub const CLOCK: &str = "clock";
/// The input whose pulses start it over.
pub const RESET: &str = "reset";

pub(crate) const CLOCK_IN: PortSpec = PortSpec { key: CLOCK, kind: PortKind::Mod, input: true };
pub(crate) const RESET_IN: PortSpec = PortSpec { key: RESET, kind: PortKind::Mod, input: true };

/// Can a clock step through `kind`?
pub fn takes_clock(kind: &str) -> bool {
    [EUCLID, TURING, notefx::ARP].contains(&kind)
}

/// What is cabled into input `port` ([`CLOCK`], [`RESET`]) of `module`.
pub fn pulses(doc: &Document, module: ModuleId, port: &str) -> Option<PortRef> {
    let to = PortRef::new(module, port);
    doc.cables.values().find(|k| k.to == to).map(|k| k.from.clone())
}

/// The module whose clock plays the notes of `source`: itself, or the
/// nearest one feeding it through note processors. `None` on the grid.
pub fn clocked_by(doc: &Document, source: ModuleId) -> Option<ModuleId> {
    clocks(doc, source).next()
}

/// [`clocked_by`], for the notes `source` plays in `clip`: only what sends
/// notes there counts, so makers that take turns keep their own time.
pub fn clocked_in(doc: &Document, source: ModuleId, clip: ClipId) -> Option<ModuleId> {
    clocks(doc, source).find(|m| crate::blocks::sounds(doc, *m, clip))
}

/// The modules behind `source` a clock steps through, the nearest first.
pub fn clocks(doc: &Document, source: ModuleId) -> impl Iterator<Item = ModuleId> + '_ {
    let stepped =
        |m: &ModuleId| doc.modules.get(m).is_some_and(|x| takes_clock(&x.kind)) && pulses(doc, *m, CLOCK).is_some();
    crate::chain(doc, source).into_iter().filter(stepped)
}

/// A step of `module` on the song's grid (a euclid's first ring).
pub fn step_len(doc: &Document, module: ModuleId) -> Ticks {
    let rate = doc.modules.get(&module).map(|m| {
        let r = crate::params_of(&m.kind).iter().find(|s| s.key == "rate").map_or(1.0, |s| s.default);
        macros::resolved(doc, m).params.get("rate").copied().unwrap_or(r)
    });
    Ticks(spec::rate_ticks(rate.unwrap_or(1.0)).max(1))
}

/// The steps an arp plays while the same notes are held.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    /// Where in the clip they are held.
    pub from: Ticks,
    /// See `from`.
    pub until: Ticks,
    /// Nothing was held just before: the arp starts over.
    pub restart: bool,
    /// Steps in a round.
    pub count: u32,
    /// What `source` plays for one round, from 0, a step per
    /// [`step_len`].
    pub notes: Vec<Note>,
}

/// Steps in a round of a random arp.
const RANDOM_STEPS: usize = 64;

/// What `source` plays over `clip` when a clock steps through the arp
/// `arp` in its chain, the `cycle`th time round.
pub fn held(doc: &Document, source: ModuleId, arp: ModuleId, clip: ClipId, cycle: u64) -> Vec<Held> {
    let (Some(m), Some(c)) = (doc.modules.get(&arp), doc.clips.get(&clip)) else { return Vec::new() };
    let m = &macros::resolved(doc, m);
    let input = crate::sides_in(doc, arp, clip, cycle, 0, None).into_iter().flatten().collect::<Vec<_>>();
    let len = c.length.0;
    let mut edges: Vec<i64> =
        input.iter().flat_map(|n| [n.start.0, n.start.0 + n.len.0]).map(|t| t.clamp(0, len)).collect();
    let blocks = doc.blocks_of(arp, clip).unwrap_or_else(|| vec![Block::over(Ticks::ZERO, c.length)]);
    edges.extend(blocks.iter().flat_map(|b| [b.start.0, b.end().0]).map(|t| t.min(len)));
    edges.sort_unstable();
    edges.dedup();
    let step = step_len(doc, arp).0;
    let seed = crate::seed_for(doc, arp, clip, cycle);
    let mut out: Vec<Held> = Vec::new();
    for w in edges.windows(2) {
        let (from, until) = (w[0], w[1]);
        if !blocks.iter().any(|b| b.has(Ticks(from))) {
            continue;
        }
        let mut notes: Vec<Note> =
            input.iter().filter(|n| n.start.0 <= from && from < n.start.0 + n.len.0).copied().collect();
        if notes.is_empty() {
            continue;
        }
        let count = notefx::arp_round(m, notes.len()).unwrap_or(RANDOM_STEPS);
        let round = Ticks(count as i64 * step);
        for n in &mut notes {
            (n.start, n.len) = (Ticks::ZERO, round);
        }
        let own = seed ^ crate::turing::mix(from as u64);
        let steps = notefx::process(m, &[notes], round, own);
        // the processors after it see a clip as long as the round
        let mut d = doc.clone();
        if let Some(c) = d.clips.get_mut(&clip) {
            c.length = round;
            // (one enabled where the round is played is enabled for it all)
            let on = |v: &Vector<Block>| v.iter().any(|b| b.has(Ticks(from)));
            let whole = |v| if on(v) { Vector::unit(Block::over(Ticks::ZERO, round)) } else { Vector::new() };
            c.blocks = c.blocks.iter().map(|(m, v)| (*m, whole(v))).collect();
        }
        out.push(Held {
            from: Ticks(from),
            until: Ticks(until),
            restart: blocks.iter().any(|b| b.start.0 == from) || out.last().is_none_or(|h| h.until.0 < from),
            count: count as u32,
            notes: crate::effective_after(&d, source, clip, cycle, (arp, &steps)),
        });
    }
    // where it has no block, what it hears passes it a step at a time
    for g in crate::blocks::gaps(&blocks, c.length) {
        let mut d = doc.clone();
        if let Some(c) = d.clips.get_mut(&clip) {
            c.blocks.insert(arp, Vector::new());
        }
        let all = crate::effective_notes_at(&d, source, clip, cycle);
        let window = |n: &Note| crate::in_window(n, c.length, 0, g.start, g.len).map(|h| h.note);
        let notes: Vec<Note> = all.iter().filter_map(window).collect();
        if !notes.is_empty() {
            let count = (g.len.0 + step - 1) / step;
            out.push(Held { from: g.start, until: g.end(), restart: true, count: count as u32, notes });
        }
    }
    out.sort_by_key(|h| h.from);
    out
}
