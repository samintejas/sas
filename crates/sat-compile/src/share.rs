//! What a track's patch keeps running for its regions: note feeds, control
//! lanes, clocks and live knobs, one for each of its note modules that has
//! any.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use sat_doc::*;
use sat_engine::{Clocked, LivePart, ModTap, Node};
use sat_modules::clocked::{CLOCK, RESET, clocked_in, clocks};
use sat_modules::instrument as ins;
use sat_modules::live::{self, LiveKnob, Pull};

use crate::Link;

/// One of the note outputs of a source module: which of them, and
/// which ring for a euclid's ring gates (none for what all its notes give).
pub(crate) type Out = (usize, Option<usize>);

/// A source module the instrument reads.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub module: ModuleId,
    /// The feeds of its notes ([`NoteEvent::feed`](sat_engine::NoteEvent)),
    /// and the one after: one, or one for each ring where those are read
    /// one by one.
    pub feeds: (u16, u16),
    /// The gates of it that play notes of the instrument.
    plays: Vec<Option<usize>>,
    /// A gate comes into it, if it needs one.
    gated: bool,
    /// Its notes are made from the same ones as those that start voices.
    with: bool,
}

impl Source {
    fn split(&self) -> bool {
        self.feeds.1 - self.feeds.0 > 1
    }
}

/// A row of notes a clip gives the instrument.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Line {
    /// The module, and the one ring of it, if it is of one.
    pub source: ModuleId,
    pub ring: Option<usize>,
    /// The control lane it is on, or 0 for notes that play.
    pub lane: u16,
    pub feed: u16,
}

/// How a track's source modules are cabled into its patch.
#[derive(Debug, Clone, Default)]
pub(crate) struct Wiring {
    pub sources: Vec<Source>,
    /// What is read while other notes play, or by no voice: a control lane
    /// each.
    pub lanes: Vec<Out>,
    /// The gates that start voices.
    pub starts: Vec<Out>,
    /// Something opens the voices, though no note starts them.
    pub free: bool,
}

/// The rings of `m`, if it is a euclid.
fn rings(doc: &Document, m: &Module) -> usize {
    let euclid = m.kind == sat_modules::EUCLID;
    if euclid { sat_modules::euclid::lane_count(&sat_modules::macros::resolved(doc, m)) } else { 1 }
}

impl Wiring {
    pub fn of(doc: &Document, tr: &Track) -> Wiring {
        let (Some(sg), Some(ig)) = (tr.source_zone, tr.instrument_zone) else { return Wiring::default() };
        // the modules something is read of, and what
        let mut wired: BTreeSet<ModuleId> = BTreeSet::new();
        let mut read: Vec<PortRef> = Vec::new();
        let mut always: Vec<PortRef> = Vec::new();
        let straight = |m: ModuleId| {
            doc.modules.get(&m).filter(|m| ins::plays(&m.kind)).and_then(|m| sat_modules::wires::route(doc, m))
        };
        for k in doc.cables_on(ig) {
            wired.insert(k.from.module);
            if straight(k.to.module).is_none() {
                read.push(k.from.clone());
            }
        }
        read.extend(doc.routes_on(ig).flat_map(|r| std::iter::once(&r.from).chain(&r.via)).cloned());
        // what one source moves the knobs of another with, or clocks it with
        always.extend(doc.routes_on(sg).flat_map(|r| std::iter::once(&r.from).chain(&r.via)).cloned());
        let clocks = |k: &&Cable| [CLOCK, RESET].contains(&k.to.port.as_str());
        always.extend(doc.cables_on(sg).filter(clocks).map(|k| k.from.clone()));
        wired.extend(read.iter().chain(&always).map(|p| p.module));
        wired.retain(|m| doc.modules.get(m).is_some_and(|m| m.zone == sg));
        let modules: Vec<ModuleId> = wired.into_iter().collect();
        let out = |p: &PortRef| -> Option<Out> {
            Some((modules.iter().position(|m| *m == p.module)?, sat_modules::wires::ring_of(&p.port)))
        };
        let (gates, any) = sat_modules::wires::starters(doc, ig);
        let set = |ports: &mut dyn Iterator<Item = &PortRef>| -> Vec<Out> {
            let mut v: Vec<Out> = ports.filter_map(out).collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        let starts = set(&mut gates.iter());
        let routes: Vec<PortRef> =
            doc.modules_on(ig).filter_map(|m| straight(m.id)).flat_map(|r| r.from).map(|(g, _)| g).collect();
        let plays = set(&mut gates.iter().chain(&routes));
        let (mut read, always) = (set(&mut read.iter()), set(&mut always.iter()));
        // what makes signals for clocks and knobs hears everything
        let control = !always.is_empty() || doc.routes_on(sg).next().is_some() || {
            doc.cables_on(sg).any(|k| [CLOCK, RESET].contains(&k.to.port.as_str()))
        };
        let split = |g: usize| plays.iter().chain(&read).any(|(i, r)| *i == g && r.is_some());
        // made of the same notes
        let linked = |a: ModuleId, b: ModuleId| {
            let other = sat_modules::chain(doc, b);
            sat_modules::chain(doc, a).iter().any(|m| other.contains(m))
        };
        let mut next = 0;
        let made: Vec<Source> = modules
            .iter()
            .enumerate()
            .map(|(i, &module)| {
                let n = if split(i) { rings(doc, &doc.modules[&module]).max(1) as u16 } else { 1 };
                next += n;
                Source {
                    feeds: (next - n, next),
                    plays: plays.iter().filter(|(g, _)| *g == i).map(|(_, r)| *r).collect(),
                    gated: sat_modules::gated(doc, module),
                    with: starts.iter().any(|(s, _)| *s == i || linked(module, modules[*s])),
                    module,
                }
            })
            .collect();
        // a voice hears the notes of the source it plays; where it may play
        // another's, this one is on a lane
        let alone =
            |(g, ring): &Out| !starts.is_empty() && starts.iter().all(|(s, r)| s == g && (ring.is_none() || ring == r));
        read.retain(|o| control || !alone(o));
        read.extend(always);
        read.sort_unstable();
        read.dedup();
        Wiring { free: starts.is_empty() && any, sources: made, lanes: read, starts }
    }

    /// Which of them `module` is.
    pub fn source(&self, module: ModuleId) -> Option<usize> {
        self.sources.iter().position(|g| g.module == module)
    }

    /// The control lane output `p` is read on.
    pub fn lane(&self, p: &PortRef) -> Option<usize> {
        let out = (self.source(p.module)?, sat_modules::wires::ring_of(&p.port));
        self.lanes.iter().position(|l| *l == out)
    }

    /// What a voice reads of an output (or, with `control`, what the control
    /// patch does, where no note plays).
    pub fn node(&self, (g, ring): Out, control: bool) -> Node {
        let source = &self.sources[g];
        let lane = self.lanes.iter().position(|l| *l == (g, ring)).map_or(0, |i| i as u16 + 1);
        let starts = !control && self.starts.contains(&(g, ring));
        let feeds = match ring {
            _ if control => (0, 0),
            Some(r) => (source.feeds.0 + r as u16, source.feeds.0 + r as u16 + 1),
            None => source.feeds,
        };
        // (with no gate coming in, none goes out)
        Node { feeds, lane, starts: starts || !source.gated, with: !control && source.with && !starts, out: None }
    }

    /// The feeds of the notes gate `p` plays.
    pub fn feeds(&self, p: &PortRef) -> Option<std::ops::Range<u16>> {
        let g = &self.sources[self.source(p.module)?];
        match sat_modules::wires::ring_of(&p.port) {
            Some(r) => Some(g.feeds.0 + r as u16..g.feeds.0 + r as u16 + 1),
            None => Some(g.feeds.0..g.feeds.1),
        }
    }

    /// Every row of notes `clip` gives: those that play, then those on the
    /// control lanes.
    pub fn lines(&self, doc: &Document, clip: ClipId) -> Vec<Line> {
        if self.sources.is_empty() {
            // (an instrument with no inputs for notes plays them all)
            let all = sat_modules::clip_sources(doc, clip).into_iter();
            return all.map(|source| Line { source, ring: None, lane: 0, feed: 0 }).collect();
        }
        // (one that is off gives nothing)
        let on = |m: ModuleId| sat_modules::blocks::sounds(doc, m, clip);
        let mut out = Vec::new();
        for g in self.sources.iter().filter(|g| g.gated && !g.plays.is_empty() && on(g.module)) {
            let source = g.module;
            if !g.split() && !g.plays.iter().any(Option::is_some) {
                out.push(Line { source, ring: None, lane: 0, feed: g.feeds.0 });
                continue;
            }
            let n = rings(doc, &doc.modules[&source]);
            for r in (0..n).filter(|r| g.plays.contains(&None) || g.plays.contains(&Some(*r))) {
                out.push(Line { source, ring: Some(r), lane: 0, feed: g.feeds.0 + r as u16 });
            }
        }
        for (i, (g, ring)) in self.lanes.iter().enumerate() {
            let source = self.sources[*g].module;
            if on(source) {
                out.push(Line { source, ring: *ring, lane: i as u16 + 1, feed: 0 });
            }
        }
        out
    }
}

/// Where a live knob hears a signal.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Heard {
    On(usize, String),
    Port(PortRef),
}

/// The clocks and live knobs of a track's clips.
pub(crate) struct Shares {
    /// The clocked modules, one for each clock.
    pub clocks: Vec<ModuleId>,
    clock_of: HashMap<ModuleId, u16>,
    /// What the clocks play in the arrangement.
    pub parts: Vec<Clocked>,
    /// What is worked out as the arrangement plays.
    pub running: Vec<LivePart>,
    /// The live knobs behind each source, those that are alike once.
    pub knobs: Vec<Vec<LiveKnob>>,
    /// Where those knobs are, one after the other.
    pub tap: Arc<ModTap>,
    /// Of each source in each clip: its set, and its own knobs (a set others
    /// share names the modules of the first).
    set_of: BTreeMap<(ClipId, ModuleId), (usize, Vec<LiveKnob>)>,
}

impl Shares {
    pub fn of(doc: &Document, tr: &Track, link: &Link) -> Shares {
        // the clocked modules, by what their clock and reset hear
        let sources = link.wiring.sources.iter().map(|g| g.module);
        let mut stepped: Vec<ModuleId> = sources.flat_map(|m| clocks(doc, m)).collect();
        stepped.sort();
        stepped.dedup();
        let clock_of = stepped.iter().enumerate().map(|(i, m)| (*m, i as u16)).collect();
        // the live knobs, one set for the sources that have the same
        let mut all: Vec<Vec<LiveKnob>> = Vec::new();
        let mut set_of = BTreeMap::new();
        for c in doc.clips_on(tr.id) {
            for Line { source: m, .. } in link.wiring.lines(doc, c.id) {
                if set_of.contains_key(&(c.id, m)) {
                    continue;
                }
                let knobs = live::knobs(doc, c.id, m);
                if knobs.is_empty() {
                    continue;
                }
                let i = all.iter().position(|x| same_knobs(link, x, &knobs)).unwrap_or_else(|| {
                    all.push(knobs.clone());
                    all.len() - 1
                });
                set_of.insert((c.id, m), (i, knobs));
            }
        }
        let tap = Arc::new(ModTap::new(all.iter().map(Vec::len).sum(), 1));
        Shares { clocks: stepped, clock_of, parts: Vec::new(), running: Vec::new(), knobs: all, tap, set_of }
    }

    /// The clock that steps module `m`.
    pub fn clock(&self, m: ModuleId) -> Option<u16> {
        self.clock_of.get(&m).copied()
    }

    /// Does a clock play the notes of `source` in `clip`?
    pub fn steps(&self, doc: &Document, clip: ClipId, source: ModuleId) -> bool {
        !self.clock_of.is_empty() && clocked_in(doc, source, clip).is_some_and(|m| self.clock_of.contains_key(&m))
    }

    /// The live knobs the notes of `source` in `clip` play by, if it has
    /// any, and how many of the track's are before them.
    pub fn live(&self, clip: ClipId, source: ModuleId) -> Option<(&[LiveKnob], usize)> {
        let (i, own) = self.set_of.get(&(clip, source))?;
        Some((own, self.knobs[..*i].iter().map(Vec::len).sum()))
    }

    /// Are the notes of `source` in `clip` worked out ahead, on the song's
    /// grid?
    pub fn ahead(&self, doc: &Document, clip: ClipId, source: ModuleId) -> bool {
        !self.steps(doc, clip, source) && !self.set_of.contains_key(&(clip, source))
    }

    /// Every source with live knobs, and its clip.
    pub fn sets(&self) -> impl Iterator<Item = (ClipId, ModuleId)> {
        self.set_of.keys().copied()
    }
}

/// Do these knobs sit and move alike?
fn same_knobs(link: &Link, a: &[LiveKnob], b: &[LiveKnob]) -> bool {
    let from = |p: &PortRef| link.wiring.lane(p).map_or(Heard::Port(p.clone()), |l| Heard::On(l, p.port.clone()));
    let pull = |p: &Pull| (from(&p.from), p.via.as_ref().map(from), [p.depth, p.scale, p.offset].map(f32::to_bits));
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.base == y.base && x.auto == y.auto && x.pulls.iter().map(pull).eq(y.pulls.iter().map(pull)))
}
