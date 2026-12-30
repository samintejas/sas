//! What a track's clips share in its one instrument.
//!
//! Every clip has its own note modules, but only one clip plays at a time:
//! what the engine has a few of (note feeds, control lanes, clocks, live
//! knobs) is counted for the clips wired differently, not for every clip. A
//! copy of a clip is wired like the one it is a copy of, so it takes no
//! more.

use std::collections::{BTreeMap, HashMap};

use sat_doc::*;
use sat_engine::{CV_FEED, Clocked, MAX_CLOCKS, MAX_LANES};
use sat_modules::clocked::{CLOCK, RESET, clocked_by, pulses};
use sat_modules::live::{self, Space};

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
/// read, and those that clock another source, by lane (at most
/// [`MAX_LANES`], in a stable order).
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
    let mut out = alike(doc, items);
    out.truncate(MAX_LANES);
    out
}

/// What a clock or reset input hears, the same for clips wired alike.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Heard {
    Nothing,
    Lane(usize),
    Port(PortRef),
}

/// The feeds, clocks and live knobs of a track's clips.
pub(crate) struct Shares {
    feeds: HashMap<ModuleId, u8>,
    /// The clocked modules, one for each clock.
    pub clocks: Vec<ModuleId>,
    clock_of: HashMap<ModuleId, u8>,
    /// What the clocks play in the arrangement.
    pub parts: Vec<Clocked>,
    /// The clips' live knobs, those that are alike once.
    pub spaces: Vec<Space>,
    set_of: HashMap<ClipId, u16>,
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
            feed_of.insert(*m, i.min(CV_FEED as usize - 1) as u8);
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
        let mut clocks = alike(doc, clocked.into_iter().map(|m| (m, [CLOCK, RESET].map(|p| heard(m, p)))));
        clocks.truncate(MAX_CLOCKS);
        let clock_of = clocks.iter().enumerate().flat_map(|(i, v)| v.iter().map(move |m| (*m, i as u8))).collect();
        // the live knobs, one set for the clips that have the same
        let mut spaces: Vec<Space> = Vec::new();
        let mut set_of = HashMap::new();
        for c in doc.clips_on(tr.id) {
            let s = live::space(doc, c.id);
            if !s.is_live() {
                continue;
            }
            let i = spaces.iter().position(|x| same_knobs(doc, x, &s)).unwrap_or_else(|| {
                spaces.push(s);
                spaces.len() - 1
            });
            set_of.insert(c.id, i as u16);
        }
        Shares {
            feeds: feed_of,
            clocks: clocks.iter().map(|v| v[0]).collect(),
            clock_of,
            parts: Vec::new(),
            spaces,
            set_of,
        }
    }

    /// The feed index ([`sat_engine::NoteEvent::feed`]) of notes from
    /// `source`, if it feeds the instrument.
    pub fn feed(&self, source: ModuleId) -> Option<u8> {
        self.feeds.get(&source).copied()
    }

    /// The clock that steps module `m`.
    pub fn clock(&self, m: ModuleId) -> Option<u8> {
        self.clock_of.get(&m).copied()
    }

    /// Does a clock play the notes of `source`?
    pub fn steps(&self, doc: &Document, source: ModuleId) -> bool {
        !self.clock_of.is_empty() && clocked_by(doc, source).is_some_and(|m| self.clock_of.contains_key(&m))
    }

    /// The set of live knobs `clip`'s notes play by.
    pub fn set(&self, clip: ClipId) -> u16 {
        self.set_of.get(&clip).copied().unwrap_or(0)
    }
}

/// Do these knobs sit and move alike?
fn same_knobs(doc: &Document, a: &Space, b: &Space) -> bool {
    let from = |k: &live::LiveKnob| doc.mod_routes.get(&k.route).map(|r| &r.from);
    a.knobs.len() == b.knobs.len()
        && a.knobs.iter().zip(&b.knobs).all(|(x, y)| {
            from(x) == from(y)
                && (x.base, x.depth, x.scale, x.offset, x.stride) == (y.base, y.depth, y.scale, y.offset, y.stride)
                && x.edges == y.edges
        })
}
