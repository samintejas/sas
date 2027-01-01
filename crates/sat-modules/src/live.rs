//! Live knobs: a signal on a knob of a note module.
//!
//! A clip's notes are worked out ahead, from the knobs of its note modules.
//! When a signal (an lfo, a random, another source's pitch) moves one of
//! those knobs, the modules run with the song instead (see [`crate::run`]),
//! with the knobs where the signals have them as each note starts.

use sat_doc::{ClipId, Document, ModRoute, ModuleId, Polarity, PortRef, ZoneKind};

/// A signal moving a live knob.
#[derive(Debug, Clone, PartialEq)]
pub struct Pull {
    /// The output it comes from.
    pub from: PortRef,
    /// What scales it, if anything.
    pub via: Option<PortRef>,
    /// Knob positions per unit of source.
    pub depth: f32,
    /// The source is read as `source × scale + offset`.
    pub scale: f32,
    /// See `scale`.
    pub offset: f32,
}

/// One live knob: a knob of a note module that signals move.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveKnob {
    /// The module.
    pub module: ModuleId,
    /// Its knob.
    pub param: String,
    /// What moves it, added together.
    pub pulls: Vec<Pull>,
    /// The knob's own position, before modulation.
    pub base: f32,
}

/// Is `kind`'s knob `param` one a signal can move as the clip plays? All
/// that shape a note module's notes are, but for whose scale or groove it
/// uses.
pub fn takes_live(kind: &str, param: &str) -> bool {
    crate::makes_notes(kind)
        && ![crate::FIXED, crate::euclid::LANES].contains(&param)
        && crate::shared::uses_key(kind) != Some(param)
        && crate::spec(kind, param).is_some()
}

/// How a route reads its source: (scale, offset) making it one-way or
/// both-ways as the route asks.
pub fn polarity(doc: &Document, r: &ModRoute) -> (f32, f32) {
    match (bipolar(doc, &r.from), two_way(doc, r)) {
        (true, false) => (0.5, 0.5),
        (false, true) => (2.0, -1.0),
        _ => (1.0, 0.0),
    }
}

/// The live knobs behind what `source` plays in `clip`: its own, and those
/// of the modules that feed it.
pub fn knobs(doc: &Document, clip: ClipId, source: ModuleId) -> Vec<LiveKnob> {
    if doc.mod_routes.is_empty() {
        return Vec::new();
    }
    let live = |m: &ModuleId| {
        doc.in_clip(*m, clip)
            && doc.modules.get(m).is_some_and(|x| match crate::is_generator(&x.kind) {
                true => crate::generating(x),
                false => crate::notefx::is_processor(&x.kind) && crate::processes(doc, *m, clip),
            })
    };
    let chain: Vec<ModuleId> = crate::chain(doc, source).into_iter().filter(live).collect();
    let mut routes: Vec<&ModRoute> = doc
        .mod_routes
        .values()
        .filter(|r| chain.contains(&r.module))
        .filter(|r| takes_live(&doc.modules[&r.module].kind, &r.param))
        // a clock sets the pace of what it steps through
        .filter(|r| {
            let rate = r.param == "rate" || r.param.ends_with(".rate");
            !(rate && crate::clocked::pulses(doc, r.module, crate::clocked::CLOCK).is_some())
        })
        .collect();
    routes.sort_by_key(|r| r.id);
    let mut out: Vec<LiveKnob> = Vec::new();
    for r in routes {
        let (scale, offset) = polarity(doc, r);
        let pull = Pull { from: r.from.clone(), via: r.via.clone(), depth: r.depth, scale, offset };
        if let Some(k) = out.iter_mut().find(|k| k.module == r.module && k.param == r.param) {
            k.pulls.push(pull);
            continue;
        }
        let Some(spec) = crate::spec(&doc.modules[&r.module].kind, &r.param) else { continue };
        let v = crate::macros::value(doc, r.module, &r.param).unwrap_or(spec.default);
        out.push(LiveKnob { module: r.module, param: r.param.clone(), pulls: vec![pull], base: spec.pos(v) as f32 });
    }
    out
}

/// Does output `p` swing both ways (−1–1)?
fn bipolar(doc: &Document, p: &PortRef) -> bool {
    doc.modules.get(&p.module).is_some_and(|m| crate::instrument::bipolar_out(&m.kind, &p.port))
}

/// Does the route read its source both ways (−1–1)?
fn two_way(doc: &Document, r: &ModRoute) -> bool {
    match r.polarity {
        Polarity::Auto => bipolar(doc, &r.from),
        Polarity::Uni => false,
        Polarity::Bi => true,
    }
}

/// Does `clip` play live (signals move what a source of it plays, or a clock
/// steps through it)?
pub fn clip_is_live(doc: &Document, clip: ClipId) -> bool {
    crate::clip_sources(doc, clip)
        .into_iter()
        .any(|m| !knobs(doc, clip, m).is_empty() || crate::clocked::clocked_by(doc, m).is_some())
}

/// Is `zone` a source zone? (Live knobs only live there.)
pub fn is_source_zone(doc: &Document, zone: sat_doc::ZoneId) -> bool {
    doc.zones.get(&zone).is_some_and(|z| z.kind == ZoneKind::Source)
}
