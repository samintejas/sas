//! How notes get from the note modules to the instrument: on plain pitch,
//! gate and velocity cables.
//!
//! A source's gate cabled into the instrument zone is what plays its notes
//! there: each note starts a voice, and in that voice the source's outputs
//! are that note's. Without a gate cable nothing plays.

use sat_doc::*;

use crate::instrument::{self, NOTE_SPLIT};
use crate::{gives_notes, notefx, ports};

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
    let pitched =
        [VCO, WAVETABLE, GRANULAR, UNISON, FM_OP, STRING, FILTER, LADDER, NOTE_SPLIT].contains(&kind) || plays(kind);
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

/// The note modules of `track` whose gate goes nowhere, from the left.
fn loose(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    let zone = doc.tracks.get(&track).and_then(|t| t.source_zone);
    let used = |m: ModuleId| doc.cables.values().any(|k| k.from.module == m && Sig::of(&k.from.port).is_some());
    let mut v: Vec<&Module> = zone
        .into_iter()
        .flat_map(|z| doc.modules_on(z))
        .filter(|m| gives_notes(&m.kind) && crate::gated(doc, m.id) && !used(m.id))
        .collect();
    v.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
    v.into_iter().map(|m| m.id).collect()
}

/// The note modules that play `track`: those that feed its instrument, or,
/// where that has nothing for notes to play, those that would.
pub(crate) fn players(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    let v = feeds(doc, track);
    if v.is_empty() && !has_entry(doc, track) { loose(doc, track) } else { v }
}

/// The sources a clip plays: the note modules that play its track and are
/// enabled somewhere in it.
pub fn clip_sources(doc: &Document, clip: ClipId) -> Vec<ModuleId> {
    let Some(c) = doc.clips.get(&clip) else { return Vec::new() };
    players(doc, c.track).into_iter().filter(|m| crate::blocks::sounds(doc, *m, clip)).collect()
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
/// it plays there already: straight, or through a merge where another
/// module does (a free side of one there is, else a new one). `module` may
/// be one the same batch adds: a piano roll then.
pub fn feed_ops(doc: &Document, track: TrackId, module: ModuleId) -> Vec<Op> {
    feed_new(doc, track, module, crate::PIANO_ROLL)
}

/// [`feed_ops`], for a module of `kind` if it is not in `doc` yet.
pub(crate) fn feed_new(doc: &Document, track: TrackId, module: ModuleId, kind: &str) -> Vec<Op> {
    let feeds = feeds(doc, track);
    if feeds.iter().any(|f| crate::chain(doc, *f).contains(&module)) {
        return Vec::new();
    }
    let kind = doc.modules.get(&module).map_or(kind, |m| &m.kind);
    let connect = |from: PortRef, to: PortRef| Op::Connect { id: CableId::new(), from, to };
    let join = |merge: ModuleId, side: &str, m: ModuleId, kind: &str| -> Vec<Op> {
        let links = links(kind, notefx::MERGE_NOTES, side).into_iter();
        links.map(|(a, b)| connect(PortRef::new(m, a), PortRef::new(merge, b))).collect()
    };
    // (what it feeds can't feed it)
    let after = |m: ModuleId| crate::chain(doc, module).contains(&m);
    for f in feeds.iter().filter(|f| !after(**f)) {
        for m in crate::chain(doc, *f) {
            let sides = notefx::sides(notefx::MERGE_NOTES);
            let free = |s: &&&str| {
                !notefx::note_ins(notefx::MERGE_NOTES)
                    .any(|p| p.key.ends_with(**s) && crate::upstream(doc, m, p.key).is_some())
            };
            if doc.modules[&m].kind == notefx::MERGE_NOTES
                && let Some(side) = sides.iter().find(free)
            {
                return join(m, side, module, kind);
            }
        }
        // its plain signals go on from a merge
        let plain = |k: &&Cable| {
            k.from.module == *f && carries(doc, k) && Sig::of(&k.from.port).is_some_and(|s| s.port() == k.from.port)
        };
        let on: Vec<&Cable> = doc.cables.values().filter(plain).collect();
        if !on.iter().any(|k| is_gate(&k.from.port)) {
            continue;
        }
        let m = &doc.modules[f];
        let at = doc.modules.get(&module).map_or((m.pos.0, m.pos.1 + 220.0), |x| x.pos);
        let pos = (m.pos.0.max(at.0) + 300.0, (m.pos.1 + at.1) / 2.0);
        let (merge, op) = crate::add_module(doc, m.zone, notefx::MERGE_NOTES, pos);
        let mut ops = vec![op];
        for k in on {
            ops.push(Op::Disconnect { id: k.id });
            ops.push(connect(PortRef::new(merge, k.from.port.as_str()), k.to.clone()));
        }
        let [a, b] = [" 1", " 2"];
        ops.extend(join(merge, a, *f, &m.kind));
        ops.extend(join(merge, b, module, kind));
        return ops;
    }
    // nothing plays there, or only single rings: it takes their place
    let has = |s: Sig| ports(kind).iter().any(|p| p.key == s.port() && !p.input);
    let mut ops = Vec::new();
    for (sig, to) in entries(doc, track).into_iter().filter(|(s, _)| has(*s)) {
        let from = PortRef::new(module, sig.port());
        ops.extend(doc.cables.values().filter(|k| k.to == to).map(|k| Op::Disconnect { id: k.id }));
        ops.push(connect(from, to));
    }
    once(ops)
}

/// Adds to `ops` the cables that bring notes to the instruments `ops` add:
/// where a track had nothing for notes to play, all it has; else an
/// instrument gets those of the note modules that play already. Nothing is
/// added to what `ops` cable themselves.
pub(crate) fn join_notes(doc: &Document, ops: &mut Vec<Op>) {
    let added: Vec<(ModuleId, ZoneId)> = ops
        .iter()
        .filter_map(|o| match o {
            Op::AddModule { id, grid, .. } => Some((*id, *grid)),
            _ => None,
        })
        .collect();
    let mut next = doc.clone();
    if added.is_empty() || ops.iter().any(|op| apply(&mut next, op.clone()).is_err()) {
        return;
    }
    let tracks: Vec<(TrackId, ZoneId)> = next
        .tracks
        .values()
        .filter_map(|t| Some((t.id, t.instrument_zone?)))
        .filter(|(_, z)| added.iter().any(|(_, a)| a == z))
        .collect();
    for (track, zone) in tracks {
        let mut add = |next: &mut Document, more: Vec<Op>| {
            for op in more {
                if apply(next, op.clone()).is_ok() {
                    ops.push(op);
                }
            }
        };
        if !has_entry(doc, track) {
            for m in loose(&next, track) {
                let more = feed_ops(&next, track, m);
                add(&mut next, more);
            }
            continue;
        }
        let from = feeds(&next, track);
        for (m, _) in added.iter().filter(|(_, z)| *z == zone) {
            let plays = next.modules.get(m).is_some_and(|m| instrument::plays(&m.kind));
            if !plays || ["pitch", "gate"].iter().any(|p| !into(&next, *m, p).is_empty()) {
                continue;
            }
            let more = from.iter().flat_map(|f| {
                [Sig::Pitch, Sig::Gate].map(|s| Op::Connect {
                    id: CableId::new(),
                    from: PortRef::new(*f, s.port()),
                    to: PortRef::new(*m, s.port()),
                })
            });
            let more = more.collect();
            add(&mut next, more);
        }
    }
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

/// The inputs of a voice patch that open it: the gates of its envelopes,
/// strings and curves, and of instruments that play inside.
fn opens(doc: &Document, m: &Module, port: &str) -> bool {
    use instrument::*;
    match (m.kind.as_str(), port) {
        (ADSR | STRING | CURVE, "gate") => true,
        (k, "gate") => plays_inside(k) && route(doc, m).is_none(),
        _ => false,
    }
}

/// The gates of note modules that start the voices of patch zone `zone`,
/// and whether anything opens them at all. Where nothing in the patch has a
/// gate coming in, the ones that open its vcas do; otherwise those only
/// turn voices up and down.
pub fn starters(doc: &Document, zone: ZoneId) -> (Vec<PortRef>, bool) {
    let opened = |ok: &dyn Fn(&Module, &str) -> bool| {
        let (mut out, mut any) = (Vec::new(), false);
        let mut seen: Vec<ModuleId> = Vec::new();
        let mut look: Vec<&Cable> =
            doc.cables_on(zone).filter(|k| doc.modules.get(&k.to.module).is_some_and(|m| ok(m, &k.to.port))).collect();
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
    };
    let (out, any) = opened(&|m, port| opens(doc, m, port));
    if any {
        return (out, any);
    }
    opened(&|m, port| m.kind == instrument::VCA && port == "cv")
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
        let with = || other.iter().filter(|o| o.start == at);
        let last = with().count().saturating_sub(1);
        for (k, g) in gate[i..i + n].iter_mut().enumerate() {
            let held = || other.iter().find(|o| o.start <= at && at < o.start + o.len);
            let before = || other.iter().rev().find(|o| o.start <= at);
            put(g, with().nth(k.min(last)).or_else(held).or_else(before));
        }
        i += n;
    }
}

/// Notes a clip plays on its track's instrument: those of one gate cabled
/// into it, with the pitch and velocity cabled in beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    /// The module the gate is of.
    pub module: ModuleId,
    /// Only this ring of it.
    pub ring: Option<usize>,
    /// The module their pitch comes from, if another.
    pub pitch: Option<ModuleId>,
    /// The module their velocity comes from, if another.
    pub vel: Option<ModuleId>,
    /// The inputs all of that goes into.
    pub to: Vec<(Sig, PortRef)>,
}

impl Heard {
    /// The notes the `cycle`th time round `clip`.
    pub fn notes_at(&self, doc: &Document, clip: ClipId, cycle: u64) -> Vec<Note> {
        let mut notes = crate::ring_notes_at(doc, self.module, self.ring, clip, cycle);
        if let Some(m) = self.pitch {
            tie(&mut notes, &crate::effective_notes_at(doc, m, clip, cycle), |n, o| {
                n.pitch = o.map_or(60, |o| o.pitch)
            });
        }
        if let Some(m) = self.vel {
            let other = crate::effective_notes_at(doc, m, clip, cycle);
            tie(&mut notes, &other, |n, o| n.velocity = o.map_or(0.0, |o| o.velocity));
        }
        notes
    }

    /// Does what it plays differ each time round?
    pub fn reseeds(&self, doc: &Document) -> bool {
        [Some(self.module), self.pitch, self.vel].into_iter().flatten().any(|m| crate::reseeds(doc, m))
    }
}

/// What `clip` plays, a row for each gate cabled into the instrument.
pub fn heard(doc: &Document, clip: ClipId) -> Vec<Heard> {
    let sources = clip_sources(doc, clip);
    // the cables of its modules into the instrument, by what they carry
    let cables: Vec<(Sig, &Cable)> =
        doc.cables.values().filter(|k| carries(doc, k)).filter_map(|k| Some((Sig::of(&k.from.port)?, k))).collect();
    let mut out = Vec::new();
    for m in sources.iter().copied() {
        let mut rings: Vec<Option<usize>> = cables
            .iter()
            .filter(|(s, k)| *s == Sig::Gate && k.from.module == m)
            .map(|(_, k)| ring_of(&k.from.port))
            .collect();
        rings.sort_unstable();
        rings.dedup();
        if rings.is_empty() {
            rings.push(None);
        }
        // its own, or the one other module's that says it
        let from = |sig: Sig| {
            let all = || cables.iter().filter(move |(s, _)| *s == sig).map(|(_, k)| k.from.module);
            let mut others = all().filter(|x| !sources.contains(x));
            let other = others.next().filter(|o| others.all(|x| x == *o));
            other.filter(|_| !all().any(|x| x == m))
        };
        let (pitch, vel) = (from(Sig::Pitch), from(Sig::Vel));
        for ring in rings {
            let goes = |(s, k): &&(Sig, &Cable)| match s {
                Sig::Gate => k.from.module == m && ring_of(&k.from.port) == ring,
                Sig::Pitch => k.from.module == pitch.unwrap_or(m),
                Sig::Vel => k.from.module == vel.unwrap_or(m),
            };
            let mut to: Vec<(Sig, PortRef)> = cables.iter().filter(goes).map(|(s, k)| (*s, k.to.clone())).collect();
            to.sort();
            to.dedup();
            out.push(Heard { module: m, ring, pitch, vel, to });
        }
    }
    out
}
