//! Live sources: a note generator with a cable on a knob.
//!
//! A generator's notes are worked out ahead, from its knobs. When a
//! modulation output (an lfo, a random) moves one of its knobs, the clip
//! plays live: each note the generator could play, at any setting the
//! cable can reach, is worked out ahead too, and the engine plays a note
//! only if the knob, read when the note starts, is at a setting that plays
//! it (sample and hold per note, like hardware sequencers do with CV on a
//! knob).
//!
//! A clip's live knobs (at most [`MAX_KNOBS`]) span one space of
//! settings, at most [`MAX_VARIANTS`] together: each knob's reach split into
//! fewer levels the more there are (the whole numbers it reaches, or evenly spread positions).

use sat_doc::{ClipId, Document, ModRouteId, ModuleId, Op, ParamTarget, Polarity, ZoneKind};

use crate::spec::ParamSpec;

/// Most settings of a clip's live knobs together (bits of a note's mask).
pub const MAX_VARIANTS: usize = 256;
/// Most settings of one or two: more would take longer to work out and
/// not be heard.
const FEW_VARIANTS: usize = 64;
/// Most live knobs in a clip, two levels each.
pub const MAX_KNOBS: usize = 8;
/// Most levels a continuous knob is split into.
const CONTINUOUS_LEVELS: usize = 16;

/// One live knob: a route from a modulation output onto a generator's knob.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveKnob {
    /// The route.
    pub route: ModRouteId,
    /// The generator.
    pub module: ModuleId,
    /// Its knob.
    pub param: &'static str,
    /// The values the knob takes, in rising knob position.
    pub values: Vec<f32>,
    /// Knob positions between neighbouring values: the level is the number
    /// of edges at or below the knob's position.
    pub edges: Vec<f32>,
    /// The knob's own position, before modulation.
    pub base: f32,
    /// Knob positions per unit of source.
    pub depth: f32,
    /// The source is read as `source × scale + offset`.
    pub scale: f32,
    /// See `scale`.
    pub offset: f32,
    /// Settings index step: index = Σ level × stride.
    pub stride: usize,
}

/// A clip's live knobs and how many settings they span.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Space {
    /// The knobs.
    pub knobs: Vec<LiveKnob>,
    /// How many settings (1 when nothing is live).
    pub total: usize,
}

/// Is `kind`'s knob `param` one a cable can make live?
pub fn takes_live(kind: &str, param: &str) -> bool {
    crate::is_generator(kind) && crate::params_of(kind).iter().any(|s| s.key == param)
}

/// How a route reads its source: (scale, offset) making it one-way or
/// both-ways as the route asks.
pub fn polarity(doc: &Document, r: &sat_doc::ModRoute) -> (f32, f32) {
    let natural =
        doc.modules.get(&r.from.module).is_some_and(|m| crate::instrument::bipolar_out(&m.kind, &r.from.port));
    let want = match r.polarity {
        Polarity::Auto => natural,
        Polarity::Uni => false,
        Polarity::Bi => true,
    };
    match (natural, want) {
        (true, false) => (0.5, 0.5),
        (false, true) => (2.0, -1.0),
        _ => (1.0, 0.0),
    }
}

/// The live knobs of `clip`: routes onto the knobs of the generators it
/// has.
pub fn space(doc: &Document, clip: ClipId) -> Space {
    let track = doc.clips.get(&clip).map(|c| c.track);
    let Some(zone) = track.and_then(|t| doc.tracks.get(&t)).and_then(|t| t.source_zone) else { return one() };
    let mut routes: Vec<&sat_doc::ModRoute> = doc
        .routes_on(zone)
        .filter(|r| doc.in_clip(r.module, clip))
        .filter(|r| doc.modules.get(&r.module).is_some_and(|m| crate::generating(m) && takes_live(&m.kind, &r.param)))
        .collect();
    routes.sort_by_key(|r| r.id);
    // one route per knob
    let mut seen: Vec<(ModuleId, &str)> = Vec::new();
    routes.retain(|r| {
        let k = (r.module, r.param.as_str());
        let fresh = !seen.contains(&k);
        seen.push(k);
        fresh
    });
    routes.truncate(MAX_KNOBS);
    let budget = match routes.len() {
        0 => return one(),
        1 => FEW_VARIANTS,
        2 => FEW_VARIANTS.isqrt(),
        // the most levels that fit
        n => (2..).take_while(|l: &usize| l.pow(n as u32) <= MAX_VARIANTS).last().unwrap_or(2),
    };
    let mut knobs = Vec::new();
    let mut stride = 1;
    for r in routes {
        let m = &doc.modules[&r.module];
        let Some(spec) = crate::params_of(&m.kind).iter().find(|s| s.key == r.param) else { continue };
        let resolved = crate::macros::resolved(doc, m);
        let v = resolved.params.get(spec.key).copied().unwrap_or(spec.default);
        let base = spec.pos(v) as f32;
        let (scale, offset) = polarity(doc, r);
        // the source swings 0–1 or −1–1 once read
        let lo = if two_way(doc, r) { -1.0 } else { 0.0 };
        let (a, b) = (base + r.depth * lo, base + r.depth);
        let (p0, p1) = (a.min(b).clamp(0.0, 1.0), a.max(b).clamp(0.0, 1.0));
        let values = levels(spec, p0, p1, budget);
        let pos: Vec<f32> = values.iter().map(|v| spec.pos(*v) as f32).collect();
        let edges = pos.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
        let n = values.len();
        knobs.push(LiveKnob {
            route: r.id,
            module: r.module,
            param: spec.key,
            values,
            edges,
            base,
            depth: r.depth,
            scale,
            offset,
            stride,
        });
        stride *= n;
    }
    Space { knobs, total: stride.max(1) }
}

fn one() -> Space {
    Space { knobs: Vec::new(), total: 1 }
}

/// Does the route read its source both ways (−1–1)?
fn two_way(doc: &Document, r: &sat_doc::ModRoute) -> bool {
    match r.polarity {
        Polarity::Auto => {
            doc.modules.get(&r.from.module).is_some_and(|m| crate::instrument::bipolar_out(&m.kind, &r.from.port))
        }
        Polarity::Uni => false,
        Polarity::Bi => true,
    }
}

/// The values a knob takes between positions `p0` and `p1`: the whole
/// numbers there, or evenly spread values, at most `budget`.
fn levels(spec: &ParamSpec, p0: f32, p1: f32, budget: usize) -> Vec<f32> {
    let (v0, v1) = (spec.at(p0 as f64), spec.at(p1 as f64));
    let mut out: Vec<f32> = if spec.whole() {
        let (a, b) = (v0.min(v1) as i64, v0.max(v1) as i64);
        let n = (b - a + 1) as usize;
        if n <= budget {
            (a..=b).map(|v| v as f32).collect()
        } else {
            (0..budget).map(|i| (a as f64 + (b - a) as f64 * i as f64 / (budget - 1) as f64).round() as f32).collect()
        }
    } else {
        let n = budget.clamp(1, CONTINUOUS_LEVELS);
        (0..n).map(|i| spec.at(p0 as f64 + (p1 - p0) as f64 * i as f64 / (n - 1).max(1) as f64)).collect()
    };
    out.sort_by(|a, b| spec.pos(*a).total_cmp(&spec.pos(*b)));
    out.dedup();
    if out.is_empty() {
        out.push(spec.clamp(v0));
    }
    out
}

impl Space {
    /// Is anything live?
    pub fn is_live(&self) -> bool {
        !self.knobs.is_empty()
    }

    /// Does `module` have a live knob?
    pub fn moves(&self, module: ModuleId) -> bool {
        self.knobs.iter().any(|k| k.module == module)
    }

    /// Do `module`'s notes change with the live knobs (it has one, or it
    /// processes notes from a generator that has one)?
    pub fn plays_live(&self, doc: &Document, module: ModuleId) -> bool {
        self.is_live() && (self.moves(module) || feeds_live(doc, module, self, &mut Vec::new()))
    }

    /// `doc` with the live knobs set as at settings index `i`.
    pub fn at(&self, doc: &Document, i: usize) -> Document {
        let mut d = doc.clone();
        for k in &self.knobs {
            let module = k.module;
            let v = k.values[(i / k.stride) % k.values.len()];
            let target = ParamTarget::Module { module, param: k.param.into() };
            let _ = sat_doc::apply(&mut d, Op::SetValue { target, value: v });
            // a macro bound to the knob would set it back: the cable wins
            if let Some(z) = d.modules.get(&module).map(|m| m.zone)
                && let Some(zone) = d.zones.get_mut(&z)
            {
                let slots: Vec<u8> = zone.slots.keys().copied().collect();
                for n in slots {
                    if let Some(s) = zone.slots.get_mut(&n) {
                        s.binds.retain(|b| !(b.module == module && b.param == k.param));
                    }
                }
            }
        }
        d
    }
}

/// Does `clip` play live (a source it plays has a live knob, or a clock
/// steps through it)?
pub fn clip_is_live(doc: &Document, clip: ClipId) -> bool {
    let s = space(doc, clip);
    crate::clip_sources(doc, clip)
        .into_iter()
        .any(|m| s.plays_live(doc, m) || crate::clocked::clocked_by(doc, m).is_some())
}

/// Does `module` (a note processor) take notes from a live generator?
fn feeds_live(doc: &Document, module: ModuleId, s: &Space, seen: &mut Vec<ModuleId>) -> bool {
    let Some(m) = doc.modules.get(&module) else { return false };
    if seen.contains(&module) || !crate::notefx::is_processor(&m.kind) {
        return false;
    }
    seen.push(module);
    crate::notefx::note_ins(&m.kind)
        .filter_map(|p| crate::upstream(doc, module, p.key))
        .any(|u| s.moves(u) || feeds_live(doc, u, s, seen))
}

/// Is `zone` a source zone? (Live knobs only live there.)
pub fn is_source_zone(doc: &Document, zone: sat_doc::ZoneId) -> bool {
    doc.zones.get(&zone).is_some_and(|z| z.kind == ZoneKind::Source)
}
