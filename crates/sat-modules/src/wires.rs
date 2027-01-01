//! How notes get from the note modules to the instrument: on plain pitch,
//! gate and velocity cables.
//!
//! A source's gate cabled into the instrument zone is what plays its notes
//! there: each note starts a voice, and in that voice the source's outputs
//! are that note's. Without a gate cable nothing plays.

use sat_doc::*;

use crate::instrument::{self, NOTE_SPLIT};
use crate::{gives_notes, ports};

/// A signal of a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sig {
    /// Its pitch.
    Pitch,
    /// Its gate.
    Gate,
    /// Its velocity.
    Vel,
}

impl Sig {
    /// The one output `port` of a note module carries, if it is of these.
    pub fn of(port: &str) -> Option<Sig> {
        match port {
            "pitch" => Some(Sig::Pitch),
            "vel" => Some(Sig::Vel),
            p if is_gate(p) => Some(Sig::Gate),
            _ => None,
        }
    }

    /// The output of a note module that carries it.
    pub fn port(self) -> &'static str {
        match self {
            Sig::Pitch => "pitch",
            Sig::Gate => "gate",
            Sig::Vel => "vel",
        }
    }
}

/// The ring of an euclid (0-based) whose gate output `port` is.
pub fn ring_of(port: &str) -> Option<usize> {
    port.parse::<usize>().ok()?.checked_sub(1)
}

fn zone_kind(doc: &Document, m: ModuleId) -> Option<ZoneKind> {
    Some(doc.zones.get(&doc.modules.get(&m)?.zone)?.kind)
}

/// Does `k` carry a signal from a note module into an instrument zone?
fn carries(doc: &Document, k: &Cable) -> bool {
    zone_kind(doc, k.from.module) == Some(ZoneKind::Source) && zone_kind(doc, k.to.module) == Some(ZoneKind::Instrument)
}

/// Does a module of `kind` play notes by itself from a gate input?
pub fn takes_notes(kind: &str) -> bool {
    instrument::plays(kind) || matches!(kind, instrument::ADSR | instrument::STRING | NOTE_SPLIT)
}

/// The signal a note source is cabled into input `port` of `kind` with when
/// nothing says otherwise.
fn wants(kind: &str, port: &str) -> Option<Sig> {
    use instrument::*;
    let pitched = [VCO, WAVETABLE, UNISON, FM_OP, STRING, FILTER, LADDER, NOTE_SPLIT].contains(&kind) || plays(kind);
    match port {
        "pitch" if pitched => Some(Sig::Pitch),
        "gate" if takes_notes(kind) => Some(Sig::Gate),
        _ => None,
    }
}

/// The inputs of `track`'s instrument its notes go into: those cabled from
/// its note modules, else those nothing is cabled into that are for notes.
pub fn entries(doc: &Document, track: TrackId) -> Vec<(Sig, PortRef)> {
    let Some(zone) = doc.tracks.get(&track).and_then(|t| t.instrument_zone) else { return Vec::new() };
    let mut out: Vec<(Sig, PortRef)> = doc
        .cables_on(zone)
        .filter(|k| carries(doc, k))
        .filter_map(|k| Some((Sig::of(&k.from.port)?, k.to.clone())))
        .collect();
    if !out.iter().any(|(s, _)| *s == Sig::Gate) {
        let free = |p: &PortRef| !doc.cables_on(zone).any(|k| k.to == *p && !carries(doc, k));
        for m in doc.modules_on(zone) {
            for p in ports(&m.kind).iter().filter(|p| p.input) {
                let to = PortRef::new(m.id, p.key);
                // (a filter that follows no keys needs no pitch)
                let follows = m.params.get("track").is_none_or(|v| *v != 0.0);
                if let Some(s) = wants(&m.kind, p.key).filter(|_| follows && free(&to)) {
                    out.push((s, to));
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Can notes play `track`'s instrument: has it a gate input for them?
pub fn has_entry(doc: &Document, track: TrackId) -> bool {
    entries(doc, track).iter().any(|(s, _)| *s == Sig::Gate)
}

/// The note modules that play `track`'s instrument: those whose gate is
/// cabled into it.
pub fn feeds(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    doc.note_feeds(track)
}

/// The note modules of `clip` whose gate goes nowhere.
fn loose(doc: &Document, clip: &Clip) -> Vec<ModuleId> {
    let zone = doc.tracks.get(&clip.track).and_then(|t| t.source_zone);
    let used = |m: ModuleId| doc.cables.values().any(|k| k.from.module == m && Sig::of(&k.from.port).is_some());
    let mut v: Vec<&Module> = zone
        .into_iter()
        .flat_map(|z| doc.modules_on(z))
        .filter(|m| gives_notes(&m.kind) && m.clip.is_none_or(|c| c == clip.id) && !used(m.id))
        .collect();
    v.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
    v.into_iter().map(|m| m.id).collect()
}

/// The sources a clip plays: its own modules that feed its track's
/// instrument, and those of nobody that are on in it. Where the instrument
/// has nothing for notes to play, those that would.
pub fn clip_sources(doc: &Document, clip: ClipId) -> Vec<ModuleId> {
    let Some(c) = doc.clips.get(&clip) else { return Vec::new() };
    let plays = |m: &ModuleId| match doc.modules.get(m).and_then(|m| m.clip) {
        Some(owner) => owner == clip,
        None => c.sources.contains(m),
    };
    let v = feeds(doc, c.track);
    if v.is_empty() && !has_entry(doc, c.track) {
        return loose(doc, c).into_iter().filter(plays).collect();
    }
    v.into_iter().filter(plays).collect()
}

/// `ops` without a cable taken out twice.
pub(crate) fn once(mut ops: Vec<Op>) -> Vec<Op> {
    let mut out = Vec::new();
    ops.retain(|op| match op {
        Op::Disconnect { id } if out.contains(id) => false,
        Op::Disconnect { id } => {
            out.push(*id);
            true
        }
        _ => true,
    });
    ops
}

/// The ops that cable `module`'s signals into `track`'s instrument, unless
/// it plays there already, in place of what else its clip has cabled there
/// (`module` may be one the same batch adds).
pub fn feed_ops(doc: &Document, track: TrackId, module: ModuleId) -> Vec<Op> {
    if feeds(doc, track).contains(&module) {
        return Vec::new();
    }
    let clip = |m: ModuleId| doc.modules.get(&m).and_then(|m| m.clip);
    let has =
        |s: Sig| doc.modules.get(&module).is_none_or(|m| ports(&m.kind).iter().any(|p| p.key == s.port() && !p.input));
    let mut ops = Vec::new();
    for (sig, to) in entries(doc, track).into_iter().filter(|(s, _)| has(*s)) {
        let from = PortRef::new(module, sig.port());
        let there: Vec<&Cable> = doc.cables.values().filter(|k| k.to == to).collect();
        if there.iter().any(|k| k.from == from) {
            continue;
        }
        // (a clip's own take no other clip's place)
        let same = |k: &&&Cable| clip(k.from.module).is_none() || clip(k.from.module) == clip(module);
        ops.extend(there.iter().filter(same).map(|k| Op::Disconnect { id: k.id }));
        ops.push(Op::Connect { id: CableId::new(), from, to });
    }
    ops
}

/// Ops that take `module`'s signals off its track's instrument.
pub fn unplug_ops(doc: &Document, module: ModuleId) -> Vec<Op> {
    let feed = |k: &&Cable| k.from.module == module && Sig::of(&k.from.port).is_some() && carries(doc, k);
    doc.cables.values().filter(feed).map(|k| Op::Disconnect { id: k.id }).collect()
}

/// The cables that take all the notes of a module of `from` into `side` of a
/// processor of `to` (see [`crate::notefx::sides`]): output and input.
pub fn links(from: &str, to: &str, side: &str) -> Vec<(&'static str, &'static str)> {
    let sigs = [Sig::Pitch, Sig::Gate, Sig::Vel].into_iter();
    sigs.filter_map(|s| {
        let key = format!("{}{side}", s.port());
        let a = ports(from).iter().find(|p| !p.input && p.key == s.port())?;
        let b = ports(to).iter().find(|p| p.input && p.key == key)?;
        Some((a.key, b.key))
    })
    .collect()
}

/// Ops that cable [`links`] from note module `from` into `side` of processor
/// `to`, in place of what was there; `None` where that can't be.
pub fn chain_ops(doc: &Document, from: ModuleId, to: ModuleId, side: &str) -> Option<Vec<Op>> {
    let kind = |m| doc.modules.get(&m).map(|m| m.kind.as_str());
    let mut ops = Vec::new();
    for (a, b) in links(kind(from)?, kind(to)?, side) {
        ops.extend(crate::patch(doc, &PortRef::new(from, a), &PortRef::new(to, b), None)?);
    }
    (!ops.is_empty()).then_some(ops)
}

/// How notes reach an instrument straight, or through note splits alone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Route {
    /// The gates that play it, and which pitches of theirs (a bit each).
    pub from: Vec<(PortRef, u128)>,
    /// It plays the notes' own pitches; otherwise none is cabled in.
    pub pitched: bool,
}

/// The cables into input `port` of `m`.
fn into<'a>(doc: &'a Document, m: ModuleId, port: &str) -> Vec<&'a Cable> {
    let to = PortRef::new(m, port);
    doc.cables.values().filter(|k| k.to == to).collect()
}

/// The gates of note modules cabled into `port` of `m`, straight or through
/// note splits of the same notes; `None` when something else is there.
fn gates(doc: &Document, m: ModuleId, port: &str, depth: usize) -> Option<Vec<(PortRef, u128)>> {
    let mut out = Vec::new();
    for k in into(doc, m, port) {
        let from = doc.modules.get(&k.from.module)?;
        if gives_notes(&from.kind) {
            is_gate(&k.from.port).then(|| out.push((k.from.clone(), u128::MAX)))?;
            continue;
        }
        if from.kind != NOTE_SPLIT || depth > 64 {
            return None;
        }
        let Some((lo, hi)) = instrument::split_range(from, &k.from.port) else { continue };
        let range = instrument::pitch_mask(lo, hi);
        let gates = gates(doc, from.id, "gate", depth + 1)?;
        let pitches = into(doc, from.id, "pitch");
        for (g, mask) in gates {
            if !pitches.iter().any(|k| k.from.module == g.module && k.from.port == "pitch") {
                return None;
            }
            out.push((g, mask & range));
        }
    }
    Some(out)
}

/// How notes reach instrument `m`, if it plays them as they are; `None`
/// when a signal made in the patch plays it.
pub fn route(doc: &Document, m: &Module) -> Option<Route> {
    let from = gates(doc, m.id, "gate", 0)?;
    let of = |port: &str| {
        let ks = into(doc, m.id, port);
        let own = |k: &&Cable| k.from.port == port && from.iter().any(|(g, _)| g.module == k.from.module);
        // none, or one from each that plays it
        let all = ks.iter().all(own) && from.iter().all(|(g, _)| ks.iter().any(|k| k.from.module == g.module));
        if ks.is_empty() { Some(false) } else { all.then_some(true) }
    };
    of("vel")?;
    Some(Route { pitched: of("pitch")?, from })
}

/// The pitches of `source`'s notes that instrument `m` plays.
pub fn plays_from(doc: &Document, m: &Module, source: ModuleId) -> u128 {
    let from = route(doc, m).unwrap_or_default().from;
    from.iter().filter(|(g, _)| g.module == source).fold(0, |a, (_, p)| a | p)
}

/// Does a gate go through `kind` and come out as one?
fn passes(kind: &str) -> bool {
    use instrument::*;
    [CHANCE_GATE, PULSE, LOGIC, SWITCH, MATH, ATTEN, CV_MIX, SLEW, COMPARE, LATCH, NOTE_SPLIT].contains(&kind)
}

/// The inputs of a voice patch that open it: its envelopes', strings',
/// curves' and vcas', and the gates of instruments that play inside.
fn opens(doc: &Document, m: &Module, port: &str) -> bool {
    use instrument::*;
    match (m.kind.as_str(), port) {
        (ADSR | STRING | CURVE, "gate") | (VCA, "cv") => true,
        (k, "gate") => plays_inside(k) && route(doc, m).is_none(),
        _ => false,
    }
}

/// The gates of note modules that start the voices of patch zone `zone`,
/// and whether anything opens them at all.
pub fn starters(doc: &Document, zone: ZoneId) -> (Vec<PortRef>, bool) {
    let (mut out, mut any) = (Vec::new(), false);
    let mut seen: Vec<ModuleId> = Vec::new();
    let mut look: Vec<&Cable> = doc
        .cables_on(zone)
        .filter(|k| doc.modules.get(&k.to.module).is_some_and(|m| opens(doc, m, &k.to.port)))
        .collect();
    while let Some(k) = look.pop() {
        let Some(from) = doc.modules.get(&k.from.module) else { continue };
        if gives_notes(&from.kind) {
            any = true;
            if is_gate(&k.from.port) && !out.contains(&k.from) {
                out.push(k.from.clone());
            }
            continue;
        }
        // (a vca's cv may be anything; a gate in the patch opens it)
        any |= k.to.port == "gate";
        if passes(&from.kind) && !seen.contains(&from.id) {
            seen.push(from.id);
            look.extend(doc.cables_on(zone).filter(|k| k.to.module == from.id));
        }
    }
    out.sort();
    (out, any)
}

/// The notes of `gate` with what the cables beside it say: each takes the
/// pitch (and velocity) of the note of `pitch` (and `vel`) that starts with
/// it, lowest first where several do; else of the one sounding then, or the
/// last before. An empty one leaves middle C.
pub fn tie(gate: &mut [Note], other: &[Note], put: impl Fn(&mut Note, Option<&Note>)) {
    let mut i = 0;
    while i < gate.len() {
        let at = gate[i].start;
        let n = gate[i..].iter().take_while(|g| g.start == at).count();
        let with: Vec<&Note> = other.iter().filter(|o| o.start == at).collect();
        for (k, g) in gate[i..i + n].iter_mut().enumerate() {
            let o = match with.get(k.min(with.len().saturating_sub(1))) {
                Some(o) => Some(*o),
                None => {
                    let held = other.iter().find(|o| o.start <= at && at < o.start + o.len);
                    held.or_else(|| other.iter().rev().find(|o| o.start <= at))
                }
            };
            put(g, o);
        }
        i += n;
    }
}
