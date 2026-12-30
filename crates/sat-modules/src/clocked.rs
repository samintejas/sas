//! Note sources a clock steps through.
//!
//! The euclid, the turing and the arp have a `clock` and a `reset` input.
//! With nothing cabled they step along the song's grid at their own rate.
//! With a cable in `clock`, each pulse plays the next step instead (at the
//! pace of the pulses), and each pulse at `reset` starts over. The note
//! processors after them reshape the steps as they do on the grid.

use sat_doc::sat_time::Ticks;
use sat_doc::{ClipId, Document, Endpoint, ModuleId, Note, PortRef};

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
    let to = Endpoint::Port(PortRef::new(module, port));
    doc.cables.values().find(|k| k.to == to).map(|k| k.from.clone())
}

/// The module whose clock plays the notes of `source`: itself, or the
/// nearest one feeding it through note processors. `None` on the grid.
pub fn clocked_by(doc: &Document, source: ModuleId) -> Option<ModuleId> {
    crate::chain(doc, source)
        .into_iter()
        .find(|m| doc.modules.get(m).is_some_and(|x| takes_clock(&x.kind)) && pulses(doc, *m, CLOCK).is_some())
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
    let input = crate::upstream(doc, arp, "in").map(|u| crate::effective_notes_at(doc, u, clip, cycle));
    let input = input.unwrap_or_default();
    let len = c.length.0;
    let mut edges: Vec<i64> =
        input.iter().flat_map(|n| [n.start.0, n.start.0 + n.len.0]).map(|t| t.clamp(0, len)).collect();
    edges.sort_unstable();
    edges.dedup();
    let step = step_len(doc, arp).0;
    let seed = crate::seed_for(doc, arp, clip, cycle);
    let mut out: Vec<Held> = Vec::new();
    for w in edges.windows(2) {
        let (from, until) = (w[0], w[1]);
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
        }
        out.push(Held {
            from: Ticks(from),
            until: Ticks(until),
            restart: from == 0 || out.last().is_none_or(|h| h.until.0 < from),
            count: count as u32,
            notes: crate::effective_after(&d, source, clip, cycle, (arp, &steps)),
        });
    }
    out
}
