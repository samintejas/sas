//! Live knobs: a signal on a knob of a note module.
//!
//! A clip's notes are worked out ahead, from the knobs of its note modules.
//! When a signal (an lfo, a random, another source's pitch) moves one of
//! those knobs, the clip plays live: each note the modules could play, at any
//! setting the signals can reach, is worked out ahead too, and the engine
//! plays a note only if the knobs, read when the note starts, are at a setting
//! that plays it (sample and hold per note, like hardware sequencers do with
//! CV on a knob).
//!
//! The live knobs behind what one source plays (its own and those of the
//! modules feeding it, at most [`MAX_KNOBS`]) span one space of settings, at
//! most [`MAX_VARIANTS`] together: a knob that reaches few values gets them
//! all, and the others share what is left evenly.

use sat_doc::{ClipId, Document, ModRoute, ModuleId, Op, ParamTarget, Polarity, PortRef, ZoneKind};

use crate::spec::ParamSpec;

/// Most settings of a source's live knobs together (bits of a note's mask).
pub const MAX_VARIANTS: usize = 256;
/// Most live knobs behind a source, two levels each.
pub const MAX_KNOBS: usize = 8;
/// Most levels a continuous knob is split into.
const CONTINUOUS_LEVELS: usize = 16;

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
    /// The values the knob takes, in rising knob position.
    pub values: Vec<f32>,
    /// Knob positions between neighbouring values: the level is the number
    /// of edges at or below the knob's position.
    pub edges: Vec<f32>,
    /// The knob's own position, before modulation.
    pub base: f32,
    /// Settings index step: index = Σ level × stride.
    pub stride: usize,
}

/// The live knobs behind a source and how many settings they span.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Space {
    /// The knobs.
    pub knobs: Vec<LiveKnob>,
    /// How many settings (1 when nothing is live).
    pub total: usize,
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
pub fn space(doc: &Document, clip: ClipId, source: ModuleId) -> Space {
    if doc.mod_routes.is_empty() {
        return one();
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
    let mut moved: Vec<(ModuleId, &str)> = Vec::new();
    for r in &routes {
        let k = (r.module, r.param.as_str());
        if !moved.contains(&k) && moved.len() < MAX_KNOBS {
            moved.push(k);
        }
    }
    // how far each goes, and how many values it has there
    let mut reach = Vec::new();
    for &(module, param) in &moved {
        let m = &doc.modules[&module];
        let Some(spec) = crate::spec(&m.kind, param) else { continue };
        let v = crate::macros::value(doc, module, param).unwrap_or(spec.default);
        let base = spec.pos(v) as f32;
        let (mut lo, mut hi) = (base, base);
        let mut pulls = Vec::new();
        for r in routes.iter().filter(|r| r.module == module && r.param == param) {
            let (scale, offset) = polarity(doc, r);
            // the source swings 0–1 or −1–1 once read, and what scales it may
            // turn it over
            let over = r.via.as_ref().is_some_and(|v| bipolar(doc, v));
            let a = if two_way(doc, r) || over { -r.depth } else { 0.0 };
            lo += a.min(r.depth).min(0.0);
            hi += a.max(r.depth).max(0.0);
            pulls.push(Pull { from: r.from.clone(), via: r.via.clone(), depth: r.depth, scale, offset });
        }
        let (p0, p1) = (lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0));
        let need = if spec.whole() {
            (spec.at(p1 as f64) - spec.at(p0 as f64)).abs() as usize + 1
        } else if p1 > p0 {
            CONTINUOUS_LEVELS
        } else {
            1
        };
        reach.push((module, param, spec, base, pulls, p0, p1, need));
    }
    let counts = share_out(&reach.iter().map(|r| r.7).collect::<Vec<_>>());
    let mut knobs = Vec::new();
    let mut stride = 1;
    for ((module, param, spec, base, pulls, p0, p1, _), n) in reach.into_iter().zip(counts) {
        let values = levels(spec, p0, p1, n);
        let pos: Vec<f32> = values.iter().map(|v| spec.pos(*v) as f32).collect();
        let edges = pos.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
        let n = values.len();
        knobs.push(LiveKnob { module, param: param.into(), pulls, values, edges, base, stride });
        stride *= n;
    }
    Space { knobs, total: stride }
}

/// How many levels each knob gets of the `needs` they have, at most
/// [`MAX_VARIANTS`] settings together: all it needs while there is room,
/// else as many as the others.
fn share_out(needs: &[usize]) -> Vec<usize> {
    let mut out = vec![1; needs.len()];
    loop {
        let total: usize = out.iter().product();
        let fits = |i: &usize| out[*i] < needs[*i] && total / out[*i] * (out[*i] + 1) <= MAX_VARIANTS;
        let Some(i) = (0..needs.len()).filter(fits).min_by_key(|i| out[*i]) else { return out };
        out[i] += 1;
    }
}

fn one() -> Space {
    Space { knobs: Vec::new(), total: 1 }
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

/// The values a knob takes between positions `p0` and `p1`: the whole
/// numbers there, or evenly spread values, at most `budget`.
fn levels(spec: &ParamSpec, p0: f32, p1: f32, budget: usize) -> Vec<f32> {
    let (v0, v1) = (spec.at(p0 as f64), spec.at(p1 as f64));
    let mut out: Vec<f32> = if spec.whole() {
        let (a, b) = (v0.min(v1) as i64, v0.max(v1) as i64);
        let n = (b - a + 1) as usize;
        if n <= budget {
            (a..=b).map(|v| v as f32).collect()
        } else if budget < 2 {
            vec![((a + b) / 2) as f32]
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

    /// Can its settings bring in dice of their own (see [`crate::reseeds`])?
    pub fn rolls(&self) -> bool {
        self.knobs.iter().any(|k| ["mode", "random", "reseed"].contains(&k.param.as_str()))
    }

    /// `doc` with the live knobs set as at settings index `i`.
    pub fn at(&self, doc: &Document, i: usize) -> Document {
        let mut d = doc.clone();
        for k in &self.knobs {
            let module = k.module;
            let v = k.values[(i / k.stride) % k.values.len()];
            let target = ParamTarget::Module { module, param: k.param.clone() };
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

/// Does `clip` play live (signals move what a source of it plays, or a clock
/// steps through it)?
pub fn clip_is_live(doc: &Document, clip: ClipId) -> bool {
    crate::clip_sources(doc, clip)
        .into_iter()
        .any(|m| space(doc, clip, m).is_live() || crate::clocked::clocked_by(doc, m).is_some())
}

/// Is `zone` a source zone? (Live knobs only live there.)
pub fn is_source_zone(doc: &Document, zone: sat_doc::ZoneId) -> bool {
    doc.zones.get(&zone).is_some_and(|z| z.kind == ZoneKind::Source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knobs_share_the_settings_there_are() {
        assert_eq!(share_out(&[17]), [17]);
        assert_eq!(share_out(&[4, 64]), [4, 64], "the small one gets all it needs");
        assert_eq!(share_out(&[64, 64]), [16, 16]);
        assert_eq!(share_out(&[14, 13, 26, 16, 16]), [3; 5]);
        assert_eq!(share_out(&[9; 8]), [2; 8]);
    }
}
