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
use sat_engine::{Clocked, ModTap};
use sat_modules::clocked::{CLOCK, RESET, clocked_by, pulses};
use sat_modules::live::{self, Pull, Space};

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

/// The source modules whose CV the instrument zone's cables and routes
/// read, and those that clock another source, by lane (in
/// a stable order).
pub(crate) fn lanes_of(doc: &Document, tr: &Track) -> Vec<Vec<ModuleId>> {
    let (Some(sg), Some(ig)) = (tr.source_zone, tr.instrument_zone) else { return Vec::new() };
    let mut wired: BTreeMap<ModuleId, Vec<String>> = BTreeMap::new();
    let mut add = |p: &PortRef, to: String| {
        if doc.modules.get(&p.module).is_some_and(|m| m.zone == sg) {
            wired.entry(p.module).or_default().push(format!("{} {to}", p.port));
        }
    };
    for k in doc.cables_on(ig) {
        if let Endpoint::Port(p) = &k.to
            && p.port != "notes"
        {
            add(&k.from, format!("{} {}", p.module, p.port));
        }
    }
    for r in doc.routes_on(ig) {
        let by = format!("{} {} {} {:?}", r.module, r.param, r.depth, r.polarity);
        add(&r.from, format!("{by} {:?}", r.via.as_ref().map(|v| &v.port)));
        if let Some(v) = &r.via {
            add(v, format!("via {by} {}", r.from.port));
        }
    }
    // what one source moves the knobs of another with
    for r in doc.routes_on(sg) {
        for p in std::iter::once(&r.from).chain(r.via.as_ref()) {
            add(p, "knob".into());
        }
    }
    // and what one source clocks another with
    for k in doc.cables_on(sg) {
        if matches!(&k.to, Endpoint::Port(p) if [CLOCK, RESET].contains(&p.port.as_str())) {
            add(&k.from, "clock".into());
        }
    }
    let items = wired.into_iter().map(|(m, mut v)| {
        v.sort();
        v.dedup();
        (m, v)
    });
    alike(doc, items)
}

/// What a clock or reset input hears, the same for clips wired alike.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Heard {
    Nothing,
    Lane(usize),
    On(usize, String),
    Port(PortRef),
}

/// The feeds, clocks and live knobs of a track's clips.
pub(crate) struct Shares {
    feeds: HashMap<ModuleId, u16>,
    /// The clocked modules, one for each clock.
    pub clocks: Vec<ModuleId>,
    clock_of: HashMap<ModuleId, u16>,
    /// What the clocks play in the arrangement.
    pub parts: Vec<Clocked>,
    /// The live knobs behind each source, those that are alike once.
    pub spaces: Vec<Space>,
    /// Where those knobs are, one after the other.
    pub tap: Arc<ModTap>,
    set_of: BTreeMap<(ClipId, ModuleId), u16>,
}

impl Shares {
    pub fn of(doc: &Document, tr: &Track, link: &Link) -> Shares {
        let feeds = sat_modules::feeds(doc, tr.id);
        // sources cabled into the same inputs are one feed
        let mut inputs: Vec<Vec<&PortRef>> = Vec::new();
        let mut feed_of = HashMap::new();
        for m in &feeds {
            let cables = tr.instrument_zone.into_iter().flat_map(|z| doc.cables_on(z));
            let mut to: Vec<&PortRef> = cables
                .filter(|k| k.from.module == *m)
                .filter_map(|k| match &k.to {
                    Endpoint::Port(p) if p.port == "notes" => Some(p),
                    _ => None,
                })
                .collect();
            to.sort();
            let i = inputs.iter().position(|x| *x == to).unwrap_or_else(|| {
                inputs.push(to);
                inputs.len() - 1
            });
            feed_of.insert(*m, i as u16);
        }
        // the clocked modules, by what their clock and reset hear
        let sources = feeds.iter().chain(link.members.iter().flatten());
        let mut clocked: Vec<ModuleId> = sources.filter_map(|m| clocked_by(doc, *m)).collect();
        clocked.sort();
        clocked.dedup();
        let heard = |m: ModuleId, port: &str| match pulses(doc, m, port) {
            None => Heard::Nothing,
            Some(p) => link.lane(p.module).map_or(Heard::Port(p), Heard::Lane),
        };
        let clocks = alike(doc, clocked.into_iter().map(|m| (m, [CLOCK, RESET].map(|p| heard(m, p)))));
        let clock_of = clocks.iter().enumerate().flat_map(|(i, v)| v.iter().map(move |m| (*m, i as u16))).collect();
        // the live knobs, one set for the sources that have the same
        let mut spaces: Vec<Space> = Vec::new();
        let mut set_of = BTreeMap::new();
        for c in doc.clips_on(tr.id) {
            let mut sources = sat_modules::clip_sources(doc, c.id);
            sources.extend((0..link.lanes.len()).filter_map(|i| link.lane_in(doc, i, c.id)));
            for m in sources {
                let s = live::space(doc, c.id, m);
                if !s.is_live() {
                    continue;
                }
                let i = spaces.iter().position(|x| same_knobs(link, x, &s)).unwrap_or_else(|| {
                    spaces.push(s);
                    spaces.len() - 1
                });
                set_of.insert((c.id, m), i as u16);
            }
        }
        let tap = Arc::new(ModTap::new(spaces.iter().map(|s| s.knobs.len()).sum(), 1));
        Shares {
            feeds: feed_of,
            clocks: clocks.iter().map(|v| v[0]).collect(),
            clock_of,
            parts: Vec::new(),
            spaces,
            tap,
            set_of,
        }
    }

    /// The feed index ([`sat_engine::NoteEvent::feed`]) of notes from
    /// `source`, if it feeds the instrument.
    pub fn feed(&self, source: ModuleId) -> Option<u16> {
        self.feeds.get(&source).copied()
    }

    /// The clock that steps module `m`.
    pub fn clock(&self, m: ModuleId) -> Option<u16> {
        self.clock_of.get(&m).copied()
    }

    /// Does a clock play the notes of `source`?
    pub fn steps(&self, doc: &Document, source: ModuleId) -> bool {
        !self.clock_of.is_empty() && clocked_by(doc, source).is_some_and(|m| self.clock_of.contains_key(&m))
    }

    /// The set of live knobs the notes of `source` in `clip` play by.
    pub fn set(&self, clip: ClipId, source: ModuleId) -> u16 {
        self.set_of.get(&(clip, source)).copied().unwrap_or(0)
    }

    /// Every source with live knobs: its clip, it, and their set.
    pub fn sets(&self) -> impl Iterator<Item = (ClipId, ModuleId, usize)> {
        self.set_of.iter().map(|((c, m), i)| (*c, *m, *i as usize))
    }
}

/// Do these knobs sit and move alike?
fn same_knobs(link: &Link, a: &Space, b: &Space) -> bool {
    let from = |p: &PortRef| link.lane(p.module).map_or(Heard::Port(p.clone()), |l| Heard::On(l, p.port.clone()));
    let pull = |p: &Pull| (from(&p.from), p.via.as_ref().map(from), [p.depth, p.scale, p.offset].map(f32::to_bits));
    a.knobs.len() == b.knobs.len()
        && a.knobs.iter().zip(&b.knobs).all(|(x, y)| {
            (x.base, x.stride) == (y.base, y.stride)
                && x.edges == y.edges
                && x.pulls.iter().map(pull).eq(y.pulls.iter().map(pull))
        })
}
