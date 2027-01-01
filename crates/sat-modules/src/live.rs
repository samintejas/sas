//! Live knobs: a signal on a knob of a note module.
//!
//! A clip's notes are worked out ahead, from the knobs of its note modules.
//! When a signal (an lfo, a random, another source's pitch) moves one of
//! those knobs, the modules run with the song instead (see [`crate::run`]),
//! with the knobs where the signals have them as each note starts. So they do
//! for a knob the clip automates.

use sat_doc::{Breakpoint, ClipId, Curve, Document, ModRoute, ModuleId, ParamTarget, Polarity, PortRef, ZoneKind};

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

/// One live knob: a knob of a note module that signals or the clip's
/// automation move.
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
    /// The clip's automation of it, as knob positions, in place of `base`
    /// (none: it has none).
    pub auto: Vec<Breakpoint>,
}

/// The level of `points` at clip tick `t`: held before the first and after
/// the last. Zero for none.
pub fn level_at(points: &[Breakpoint], t: i64) -> f32 {
    let i = points.partition_point(|p| p.tick.0 <= t);
    match (i.checked_sub(1).and_then(|k| points.get(k)), points.get(i)) {
        (Some(a), Some(b)) => {
            let x = (t - a.tick.0) as f64 / (b.tick.0 - a.tick.0).max(1) as f64;
            let x = match a.curve {
                Curve::Hold => 0.0,
                Curve::Linear => x,
                Curve::Bend(k) => x.powf(2f64.powf(3.0 * k as f64)),
            };
            a.value + (b.value - a.value) * x as f32
        }
        (Some(p), None) | (None, Some(p)) => p.value,
        (None, None) => 0.0,
    }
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
    let envelopes = doc.clips.get(&clip).map(|c| &c.envelopes).filter(|e| !e.is_empty());
    if doc.mod_routes.is_empty() && envelopes.is_none() {
        return Vec::new();
    }
    let live = |m: &ModuleId| {
        crate::blocks::enabled(doc, *m, clip)
            && doc.modules.get(m).is_some_and(|x| match crate::is_generator(&x.kind) {
                true => crate::generating(x),
                false => crate::notefx::is_processor(&x.kind),
            })
    };
    let chain: Vec<ModuleId> = crate::chain(doc, source).into_iter().filter(live).collect();
    let moves = |m: ModuleId, param: &str| {
        // a clock sets the pace of what it steps through
        let rate = param == "rate" || param.ends_with(".rate");
        chain.contains(&m)
            && takes_live(&doc.modules[&m].kind, param)
            && !(rate && crate::clocked::pulses(doc, m, crate::clocked::CLOCK).is_some())
    };
    let mut routes: Vec<&ModRoute> = doc.mod_routes.values().filter(|r| moves(r.module, &r.param)).collect();
    routes.sort_by_key(|r| r.id);
    let mut out: Vec<LiveKnob> = Vec::new();
    for r in routes {
        let (scale, offset) = polarity(doc, r);
        let pull = Pull { from: r.from.clone(), via: r.via.clone(), depth: r.depth, scale, offset };
        if let Some(k) = out.iter_mut().find(|k| k.module == r.module && k.param == r.param) {
            k.pulls.push(pull);
            continue;
        }
        out.extend(knob(doc, r.module, &r.param, vec![pull]));
    }
    // what the clip automates: knobs, and those its macros turn
    for (target, points) in envelopes.into_iter().flatten() {
        let mut auto = |m: ModuleId, param: &str, pos: &dyn Fn(f32) -> f32| {
            if !moves(m, param) {
                return;
            }
            let i = out.iter().position(|k| k.module == m && k.param == param).or_else(|| {
                out.push(knob(doc, m, param, Vec::new())?);
                Some(out.len() - 1)
            });
            if let Some(i) = i {
                out[i].auto = points.iter().map(|p| Breakpoint { value: pos(p.value), ..*p }).collect();
            }
        };
        match target {
            ParamTarget::Module { module, param } if crate::macros::bound(doc, *module, param).is_none() => {
                let Some(spec) = doc.modules.get(module).and_then(|m| crate::spec(&m.kind, param)) else { continue };
                auto(*module, param, &|v| spec.pos(v) as f32);
            }
            ParamTarget::Macro { zone, index } => {
                let slot = doc.zones.get(zone).and_then(|z| z.slots.get(index));
                for b in slot.into_iter().flat_map(|s| &s.binds) {
                    auto(b.module, &b.param, &|v| b.lo + (b.hi - b.lo) * v);
                }
            }
            _ => {}
        }
    }
    out
}

/// Knob `param` of `module`, moved by `pulls`.
fn knob(doc: &Document, module: ModuleId, param: &str, pulls: Vec<Pull>) -> Option<LiveKnob> {
    let spec = crate::spec(&doc.modules.get(&module)?.kind, param)?;
    let v = crate::macros::value(doc, module, param).unwrap_or(spec.default);
    Some(LiveKnob { module, param: param.into(), pulls, base: spec.pos(v) as f32, auto: Vec::new() })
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

/// Does `clip` play live (signals or automation move what a source of it plays, or a clock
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
