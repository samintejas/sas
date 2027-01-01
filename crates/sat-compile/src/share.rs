//! What a track's clips share in its one instrument.
//!
//! Every clip has its own note modules, but only one clip plays at a time:
//! what the engine keeps running (note feeds, control lanes, clocks, live
//! knobs) is there for the clips wired differently, not for every clip. A
//! copy of a clip is wired like the one it is a copy of, so it takes no
//! more.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use sat_doc::*;
use sat_engine::{Clocked, LivePart, ModTap, Node};
use sat_modules::clocked::{CLOCK, RESET, clocked_by, pulses};
use sat_modules::instrument as ins;
use sat_modules::live::{self, LiveKnob, Pull};

use crate::Link;

/// A place in what a clip has: whose it is, how it is wired, and the how
/// manieth of the clip's that are wired so.
type Place<K> = (Option<ModuleId>, K, usize);

/// Groups `items` (a module and how it is wired) so that no two of one clip
/// are together. A module nobody owns is on its own.
fn alike<K: Ord + Clone>(doc: &Document, items: impl IntoIterator<Item = (ModuleId, K)>) -> Vec<Vec<ModuleId>> {
    let mut seen: BTreeMap<(ClipId, K), usize> = BTreeMap::new();
    let mut out: BTreeMap<Place<K>, Vec<ModuleId>> = BTreeMap::new();
    for (m, k) in items {
        let place = match doc.modules.get(&m).and_then(|m| m.clip) {
            None => (Some(m), k, 0),
            Some(c) => {
                let n = seen.entry((c, k.clone())).or_default();
                *n += 1;
                (None, k, *n)
            }
        };
        out.entry(place).or_default().push(m);
    }
    let mut out: Vec<Vec<ModuleId>> = out.into_values().collect();
    out.sort();
    out
}

/// One of the note outputs of a group of source modules: which group, and
/// which ring for a euclid's ring gates (none for what all its notes give).
pub(crate) type Out = (usize, Option<usize>);

/// Source modules wired alike, at most one of them in a clip.
#[derive(Debug, Clone)]
pub(crate) struct Group {
    /// The first stands for them all.
    pub members: Vec<ModuleId>,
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

impl Group {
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
    pub groups: Vec<Group>,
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
        let source = |p: &PortRef| doc.modules.get(&p.module).is_some_and(|m| m.zone == sg);
        // how each module is wired, and what is read of it
        let mut wired: BTreeMap<ModuleId, Vec<String>> = BTreeMap::new();
        let mut read: Vec<PortRef> = Vec::new();
        let mut always: Vec<PortRef> = Vec::new();
        let mut add = |p: &PortRef, to: String| {
            if source(p) {
                wired.entry(p.module).or_default().push(format!("{} {to}", p.port));
            }
        };
        let straight = |m: ModuleId| {
            doc.modules.get(&m).filter(|m| ins::plays(&m.kind)).and_then(|m| sat_modules::wires::route(doc, m))
        };
        for k in doc.cables_on(ig) {
            add(&k.from, format!("{} {}", k.to.module, k.to.port));
            if straight(k.to.module).is_none() {
                read.push(k.from.clone());
            }
        }
        for r in doc.routes_on(ig) {
            let by = format!("{} {} {} {:?}", r.module, r.param, r.depth, r.polarity);
            add(&r.from, format!("{by} {:?}", r.via.as_ref().map(|v| &v.port)));
            read.push(r.from.clone());
            if let Some(v) = &r.via {
                add(v, format!("via {by} {}", r.from.port));
                read.push(v.clone());
            }
        }
        // what one source moves the knobs of another with
        for r in doc.routes_on(sg) {
            for p in std::iter::once(&r.from).chain(r.via.as_ref()) {
                add(p, "knob".into());
                always.push(p.clone());
            }
        }
        // and what one source clocks another with
        for k in doc.cables_on(sg) {
            if [CLOCK, RESET].contains(&k.to.port.as_str()) {
                add(&k.from, "clock".into());
                always.push(k.from.clone());
            }
        }
        let items = wired.into_iter().map(|(m, mut v)| {
            v.sort();
            v.dedup();
            (m, v)
        });
        let groups = alike(doc, items);
        let out = |p: &PortRef| -> Option<Out> {
            Some((groups.iter().position(|g| g.contains(&p.module))?, sat_modules::wires::ring_of(&p.port)))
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
        // made of the same notes, in a clip that has both
        let linked = |a: &[ModuleId], b: &[ModuleId]| {
            let clip = |m: &ModuleId| doc.modules.get(m).and_then(|m| m.clip);
            let meets = |(x, y): (&ModuleId, &ModuleId)| {
                clip(x) == clip(y) && {
                    let other = sat_modules::chain(doc, *y);
                    sat_modules::chain(doc, *x).iter().any(|m| other.contains(m))
                }
            };
            a.iter().flat_map(|x| b.iter().map(move |y| (x, y))).any(meets)
        };
        let mut next = 0;
        let made: Vec<Group> = groups
            .iter()
            .enumerate()
            .map(|(i, members)| {
                let most = members.iter().filter_map(|m| doc.modules.get(m)).map(|m| rings(doc, m)).max();
                let n = if split(i) { most.unwrap_or(1).max(1) as u16 } else { 1 };
                next += n;
                Group {
                    feeds: (next - n, next),
                    plays: plays.iter().filter(|(g, _)| *g == i).map(|(_, r)| *r).collect(),
                    gated: members.iter().any(|m| sat_modules::gated(doc, *m)),
                    with: starts.iter().any(|(s, _)| *s == i || linked(members, &groups[*s])),
                    members: members.clone(),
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
        Wiring { free: starts.is_empty() && any, groups: made, lanes: read, starts }
    }

    /// The group `module` is in.
    pub fn group(&self, module: ModuleId) -> Option<usize> {
        self.groups.iter().position(|g| g.members.contains(&module))
    }

    /// The control lane output `p` is read on.
    pub fn lane(&self, p: &PortRef) -> Option<usize> {
        let out = (self.group(p.module)?, sat_modules::wires::ring_of(&p.port));
        self.lanes.iter().position(|l| *l == out)
    }

    /// The module that stands for `p`'s, and its output.
    pub fn stand_in(&self, p: &PortRef) -> PortRef {
        let module = self.group(p.module).map_or(p.module, |g| self.groups[g].members[0]);
        PortRef { module, ..p.clone() }
    }

    /// What a voice reads of an output (or, with `control`, what the control
    /// patch does, where no note plays).
    pub fn node(&self, (g, ring): Out, control: bool) -> Node {
        let group = &self.groups[g];
        let lane = self.lanes.iter().position(|l| *l == (g, ring)).map_or(0, |i| i as u16 + 1);
        let starts = !control && self.starts.contains(&(g, ring));
        let feeds = match ring {
            _ if control => (0, 0),
            Some(r) => (group.feeds.0 + r as u16, group.feeds.0 + r as u16 + 1),
            None => group.feeds,
        };
        // (with no gate coming in, none goes out)
        Node { feeds, lane, starts: starts || !group.gated, with: !control && group.with && !starts, out: None }
    }

    /// The feeds of the notes gate `p` plays.
    pub fn feeds(&self, p: &PortRef) -> Option<std::ops::Range<u16>> {
        let g = &self.groups[self.group(p.module)?];
        match sat_modules::wires::ring_of(&p.port) {
            Some(r) => Some(g.feeds.0 + r as u16..g.feeds.0 + r as u16 + 1),
            None => Some(g.feeds.0..g.feeds.1),
        }
    }

    /// Every row of notes `clip` gives: those that play, then those on the
    /// control lanes.
    pub fn lines(&self, doc: &Document, clip: ClipId) -> Vec<Line> {
        if self.groups.is_empty() {
            // (an instrument with no inputs for notes plays them all)
            let all = sat_modules::clip_sources(doc, clip).into_iter();
            return all.map(|source| Line { source, ring: None, lane: 0, feed: 0 }).collect();
        }
        let here = |g: usize| self.groups[g].members.iter().copied().find(|m| doc.in_clip(*m, clip));
        let mut out = Vec::new();
        for (i, g) in self.groups.iter().enumerate().filter(|(_, g)| g.gated && !g.plays.is_empty()) {
            let Some(source) = here(i) else { continue };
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
            if let Some(source) = here(*g) {
                out.push(Line { source, ring: *ring, lane: i as u16 + 1, feed: 0 });
            }
        }
        out
    }
}

/// What a clock or reset input hears, the same for clips wired alike.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Heard {
    Nothing,
    Lane(usize),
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
    set_of: BTreeMap<(ClipId, ModuleId), usize>,
}

impl Shares {
    pub fn of(doc: &Document, tr: &Track, link: &Link) -> Shares {
        // the clocked modules, by what their clock and reset hear
        let sources = link.wiring.groups.iter().flat_map(|g| &g.members);
        let mut clocked: Vec<ModuleId> = sources.filter_map(|m| clocked_by(doc, *m)).collect();
        clocked.sort();
        clocked.dedup();
        let heard = |m: ModuleId, port: &str| match pulses(doc, m, port) {
            None => Heard::Nothing,
            Some(p) => link.wiring.lane(&p).map_or(Heard::Port(p), Heard::Lane),
        };
        let clocks = alike(doc, clocked.into_iter().map(|m| (m, [CLOCK, RESET].map(|p| heard(m, p)))));
        let clock_of = clocks.iter().enumerate().flat_map(|(i, v)| v.iter().map(move |m| (*m, i as u16))).collect();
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
                    all.push(knobs);
                    all.len() - 1
                });
                set_of.insert((c.id, m), i);
            }
        }
        let tap = Arc::new(ModTap::new(all.iter().map(Vec::len).sum(), 1));
        Shares {
            clocks: clocks.iter().map(|v| v[0]).collect(),
            clock_of,
            parts: Vec::new(),
            running: Vec::new(),
            knobs: all,
            tap,
            set_of,
        }
    }

    /// The clock that steps module `m`.
    pub fn clock(&self, m: ModuleId) -> Option<u16> {
        self.clock_of.get(&m).copied()
    }

    /// Does a clock play the notes of `source`?
    pub fn steps(&self, doc: &Document, source: ModuleId) -> bool {
        !self.clock_of.is_empty() && clocked_by(doc, source).is_some_and(|m| self.clock_of.contains_key(&m))
    }

    /// The live knobs the notes of `source` in `clip` play by, if it has
    /// any, and how many of the track's are before them.
    pub fn live(&self, clip: ClipId, source: ModuleId) -> Option<(&[LiveKnob], usize)> {
        let i = *self.set_of.get(&(clip, source))?;
        Some((&self.knobs[i], self.knobs[..i].iter().map(Vec::len).sum()))
    }

    /// Are the notes of `source` in `clip` worked out ahead, on the song's
    /// grid?
    pub fn ahead(&self, doc: &Document, clip: ClipId, source: ModuleId) -> bool {
        !self.steps(doc, source) && !self.set_of.contains_key(&(clip, source))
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
        && a.iter().zip(b).all(|(x, y)| x.base == y.base && x.pulls.iter().map(pull).eq(y.pulls.iter().map(pull)))
}
