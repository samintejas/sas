//! Several signals in one scope, spectrum or level history: what each of
//! its inputs hears, and the send and receive that bring it another track.

use sat_doc::*;

use crate::{bus, fx};

/// The parameter that says how many inputs it shows.
pub const INPUTS: &str = "ins";
/// The parameter that names the input in front (0-based, -1: none).
pub const FOCUS: &str = "focus";
/// The parameter that shows each signal at its track's fader (the default)
/// or as it comes in.
pub const FADER: &str = "fader";
/// The parameter that lays the curve of [`eq`] over a spectrum (the default)
/// or leaves it out.
pub const EQ: &str = "eq";

/// How many inputs `m` shows: one more than it uses, as far as it has them.
pub fn shown(m: &Module) -> usize {
    m.params.get(INPUTS).map_or(2, |v| v.round().clamp(1.0, fx::MIX_INS as f32) as usize)
}

/// The input of `m` in front of the others.
pub fn focus(m: &Module) -> Option<usize> {
    let i = m.params.get(FOCUS).copied().unwrap_or(0.0).round();
    (i >= 0.0).then_some(i as usize)
}

/// Does `m` show its signals at their tracks' faders?
pub fn at_faders(m: &Module) -> bool {
    m.params.get(FADER).is_none_or(|v| *v > 0.5)
}

/// Its input `j`.
fn port(j: usize) -> String {
    if j == 0 { "in".into() } else { (j + 1).to_string() }
}

fn set(module: ModuleId, param: &str, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module, param: param.into() }, value }
}

/// The op that shows one more input once `m`'s input `key` is used, if it
/// was the last.
pub(crate) fn room(m: &Module, key: &str) -> Option<Op> {
    let n = shown(m);
    (fx::compares(&m.kind) && key == port(n - 1) && n < fx::MIX_INS).then(|| set(m.id, INPUTS, n as f32 + 1.0))
}

/// A signal a module shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// Which of its inputs that is.
    pub slot: usize,
    /// The output it comes from.
    pub from: PortRef,
    /// The track it comes from, unless several share its bus.
    pub track: Option<TrackId>,
    /// What to call it: its track, or its module where that is no help.
    pub name: String,
}

fn track_of(doc: &Document, m: ModuleId) -> Option<TrackId> {
    Some(doc.zones.get(&doc.modules.get(&m)?.zone)?.track)
}

/// The tracks that send to `bus`.
fn senders(doc: &Document, bus: usize) -> Vec<TrackId> {
    let mut v: Vec<_> = bus::sends_to(doc, bus).into_iter().filter_map(|m| track_of(doc, m)).collect();
    v.sort();
    v.dedup();
    v
}

/// The input of `m` its sound comes in by, if that is one sound.
fn main_in(doc: &Document, m: &Module) -> Option<PortRef> {
    if m.kind == fx::FX_IN {
        return None;
    }
    if m.kind == fx::MERGE {
        let mut into = doc.cables.values().filter(|k| k.to.module == m.id);
        return into.next().filter(|_| into.next().is_none()).map(|k| k.to.clone());
    }
    // (what steers a compressor is not heard)
    crate::ports(&m.kind).iter().find(|p| p.input).map(|p| PortRef::new(m.id, p.key))
}

fn cable_into<'a>(doc: &'a Document, to: &PortRef) -> Option<&'a Cable> {
    doc.cables.values().find(|k| k.to == *to)
}

/// Where the sound of output `from` comes from: back through the effects,
/// as far as it is one sound.
fn origin(doc: &Document, from: &PortRef) -> Result<TrackId, usize> {
    let own = || track_of(doc, from.module).ok_or(0);
    let mut at = from.module;
    for _ in 0..doc.modules.len() {
        let Some(m) = doc.modules.get(&at) else { break };
        if bus::is_receive(&m.kind) {
            let b = bus::bus_of(m);
            return match senders(doc, b)[..] {
                [t] => Ok(t),
                _ => Err(b),
            };
        }
        match main_in(doc, m).and_then(|to| cable_into(doc, &to)) {
            Some(k) => at = k.from.module,
            None => break,
        }
    }
    own()
}

/// The signals `module` shows, in the order of its inputs.
pub fn inputs(doc: &Document, module: ModuleId) -> Vec<Input> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let heard: Vec<_> = (0..shown(m))
        .filter_map(|j| {
            let from = crate::signals::into(doc, module, &port(j))?;
            let of = origin(doc, &from);
            Some((j, from, of))
        })
        .collect();
    let name = |from: &PortRef, of: &Result<TrackId, usize>| match of {
        // two of one track go by their modules
        Ok(_) if heard.iter().filter(|(_, _, o)| o == of).count() > 1 => {
            doc.modules.get(&from.module).map_or_else(String::new, |m| m.name.clone())
        }
        Ok(t) => doc.tracks.get(t).map_or_else(String::new, |t| t.name.clone()),
        Err(b) => format!("bus {}", b + 1),
    };
    heard
        .iter()
        .map(|(j, from, of)| Input { slot: *j, from: from.clone(), track: of.ok(), name: name(from, of) })
        .collect()
}

/// The tracks whose faders a sound of `track` goes through on its way to
/// the master: its own, and those of the groups around it.
pub fn faders(doc: &Document, track: TrackId) -> Vec<TrackId> {
    let up = |t: &TrackId| doc.tracks.get(t).and_then(|t| t.parent);
    std::iter::successors(Some(track), up).take_while(|t| *t != doc.master).collect()
}

/// The tracks that could be shown in `module` beside what it shows.
pub fn others(doc: &Document, module: ModuleId) -> Vec<TrackId> {
    let there: Vec<_> = inputs(doc, module).into_iter().filter_map(|i| i.track).chain(track_of(doc, module)).collect();
    let fits = |t: &TrackId| {
        let tr = &doc.tracks[t];
        *t != doc.master && !tr.fx_zones.is_empty() && tr.kind != TrackKind::Vca && !there.contains(t)
    };
    doc.tracks_in_order().into_iter().filter(fits).collect()
}

/// Ops that show `track` in `module` too: a send at the end of the track's
/// effects and a receive cabled to a free input, both there to see in the
/// patches. `None` when no input or no bus is free.
pub fn add(doc: &Document, module: ModuleId, track: TrackId) -> Option<Vec<Op>> {
    let m = doc.modules.get(&module).filter(|m| fx::compares(&m.kind))?;
    let tr = doc.tracks.get(&track)?;
    let free = |j: &usize| crate::signals::into(doc, module, &port(*j)).is_none();
    // what goes through it comes in at the first
    let slot = (1..fx::MIX_INS).chain([0]).find(free)?;
    let zone = tr.fx_zones.front().copied()?;
    let mut ops = Vec::new();
    // one that hears the whole track and nothing else is there already
    let plain = |m: &Module| !fx::bypassed(m) && m.params.get("level").is_none_or(|v| *v == 0.0);
    let last = |s: &Module| {
        let ends = |k: &Cable| k.from.module == s.id && doc.modules[&k.to.module].kind == fx::FX_OUT;
        doc.cables.values().any(ends) && bus::sends_to(doc, bus::bus_of(s)).len() == 1
    };
    let bus = match doc.modules_on(zone).find(|s| s.kind == fx::FX_SEND && plain(s) && last(s)) {
        Some(s) => bus::bus_of(s),
        None => {
            let used = |b: &usize| {
                let on = |m: &Module| (bus::is_send(&m.kind) || bus::is_receive(&m.kind)) && bus::bus_of(m) == *b;
                doc.modules.values().any(on)
            };
            let b = (0..bus::BUSES).find(|b| !used(b))?;
            let (id, more) = fx::insert(doc, zone, fx::FX_SEND);
            ops.extend(more);
            ops.push(set(id, bus::BUS, b as f32));
            b
        }
    };
    let hears = |r: &&Module| r.kind == fx::FX_RECEIVE && plain(r) && bus::bus_of(r) == bus;
    let receive = match doc.modules_on(m.zone).find(hears) {
        Some(r) => r.id,
        None => {
            // left of the card, one under the other, clear of the chain
            let pos = (m.pos.0 - 210.0, m.pos.1 + 190.0 + 120.0 * slot.saturating_sub(1) as f32);
            let (id, mut op) = crate::add_module(doc, m.zone, fx::FX_RECEIVE, pos);
            if let Op::AddModule { name, .. } = &mut op {
                *name = format!("from {}", tr.name);
            }
            ops.extend([op, set(id, bus::BUS, bus as f32)]);
            id
        }
    };
    let to = PortRef::new(module, port(slot));
    ops.push(Op::Connect { id: CableId::new(), from: PortRef::new(receive, "out"), to });
    if slot + 1 >= shown(m) && shown(m) < fx::MIX_INS {
        ops.push(set(module, INPUTS, (slot + 2).min(fx::MIX_INS) as f32));
    }
    Some(ops)
}

/// Ops that stop showing input `slot` in `module`, and take away the
/// receive and the send nothing else uses.
pub fn remove(doc: &Document, module: ModuleId, slot: usize) -> Vec<Op> {
    let to = PortRef::new(module, port(slot));
    let Some(cable) = doc.cables.values().find(|k| k.to == to) else { return Vec::new() };
    let mut ops = vec![Op::Disconnect { id: cable.id }];
    let from = cable.from.module;
    let used = doc.cables.values().filter(|k| k.from.module == from).count() > 1
        || doc.mod_routes.values().any(|r| r.from.module == from);
    if let Some(r) = doc.modules.get(&from).filter(|m| m.kind == fx::FX_RECEIVE && !used) {
        let b = bus::bus_of(r);
        ops = vec![Op::RemoveModule { id: from }];
        let heard = doc.modules.values().any(|m| m.id != from && bus::is_receive(&m.kind) && bus::bus_of(m) == b);
        if let ([send], false) = (&bus::sends_to(doc, b)[..], heard) {
            ops.extend(fx::take_out(doc, *send));
        }
    }
    ops
}

/// Does `m` show the curve of its [`eq`]?
pub fn shows_eq(m: &Module) -> bool {
    m.kind == fx::SPECTRUM && m.params.get(EQ).is_none_or(|v| *v > 0.5)
}

/// Back along the sound in front of spectrum `module` (without one, what
/// goes through it): the last parametric eq it went through, and the input
/// where another would shape it. On another track that is before its send,
/// so that the track is heard through it and not just seen.
fn shaped(doc: &Document, module: ModuleId) -> (Option<ModuleId>, Option<PortRef>) {
    let Some(m) = doc.modules.get(&module).filter(|m| m.kind == fx::SPECTRUM) else { return (None, None) };
    let cabled = |j: &usize| cable_into(doc, &PortRef::new(module, port(*j))).is_some();
    let Some(slot) = focus(m).filter(cabled).or_else(|| Some(0).filter(cabled)) else { return (None, None) };
    let mut at = PortRef::new(module, port(slot));
    let (mut last, mut place) = (None, Some(at.clone()));
    for _ in 0..doc.modules.len() {
        let Some(m) = cable_into(doc, &at).and_then(|k| doc.modules.get(&k.from.module)) else { break };
        if bus::is_receive(&m.kind) {
            if slot > 0 {
                // what it goes through on this side is only seen
                (last, place) = (None, None);
                if let [send] = bus::sends_to(doc, bus::bus_of(m))[..] {
                    place = main_in(doc, &doc.modules[&send]).filter(|to| cable_into(doc, to).is_some());
                }
            }
            match place.clone().filter(|_| slot > 0) {
                Some(to) => at = to,
                None => break,
            }
            continue;
        }
        if m.kind == fx::PEQ && last.is_none() {
            last = Some(m.id);
        }
        match main_in(doc, m) {
            Some(to) => at = to,
            None => break,
        }
    }
    (last, place)
}

/// The parametric eq that shapes the sound in front of spectrum `module`.
pub fn eq(doc: &Document, module: ModuleId) -> Option<ModuleId> {
    shaped(doc, module).0
}

/// Ops that put a parametric eq where it shapes the sound in front of
/// spectrum `module`. `None` when that sound has no one place to do so.
pub fn add_eq(doc: &Document, module: ModuleId) -> Option<(ModuleId, Vec<Op>)> {
    let to = shaped(doc, module).1?;
    let cable = cable_into(doc, &to)?;
    let after = doc.modules.get(&to.module)?;
    let (id, op) = crate::add_module(doc, after.zone, fx::PEQ, after.pos);
    // what stands from there on makes room
    let mut ops: Vec<Op> = doc
        .modules_on(after.zone)
        .filter(|m| m.pos.0 >= after.pos.0)
        .map(|m| Op::MoveModule { id: m.id, pos: (m.pos.0 + fx::STEP, m.pos.1) })
        .collect();
    let connect = |from: PortRef, to: PortRef| Op::Connect { id: CableId::new(), from, to };
    ops.extend([op, Op::Disconnect { id: cable.id }]);
    ops.extend([connect(cable.from.clone(), PortRef::new(id, "in")), connect(PortRef::new(id, "out"), to)]);
    Some((id, ops))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(doc: &mut Document, ops: Vec<Op>) {
        ops.into_iter().for_each(|op| {
            apply(doc, op).unwrap();
        });
    }

    /// Two returns with a fx chain each, and a spectrum on the second.
    fn two() -> (Document, [TrackId; 2], ModuleId) {
        let mut doc = Document::new(1);
        let t = ["drums", "bass"].map(|name| {
            let (t, op) = Op::add_bus(TrackKind::Return, name, None, 0);
            run(&mut doc, vec![op]);
            t
        });
        let (m, ops) = fx::insert(&doc, doc.tracks[&t[1]].fx_zones[0], fx::SPECTRUM);
        run(&mut doc, ops);
        (doc, t, m)
    }

    #[test]
    fn a_track_comes_in_through_a_send_and_a_receive() {
        let (mut doc, [drums, bass], m) = two();
        let names = |doc: &Document| inputs(doc, m).into_iter().map(|i| (i.slot, i.track, i.name)).collect::<Vec<_>>();
        assert_eq!(names(&doc), [(0, Some(bass), "bass".to_string())]);
        assert_eq!(others(&doc, m), [drums]);
        let modules = doc.modules.len();
        let ops = add(&doc, m, drums).unwrap();
        run(&mut doc, ops);
        assert_eq!(names(&doc)[1], (1, Some(drums), "drums".to_string()));
        assert!(others(&doc, m).is_empty());
        // there is always an input to cable the next one to
        assert_eq!(shown(&doc.modules[&m]), 3);
        // a second spectrum uses the send that is there
        let (n, ops) = fx::insert(&doc, doc.modules[&m].zone, fx::SPECTRUM);
        run(&mut doc, ops);
        let ops = add(&doc, n, drums).unwrap();
        run(&mut doc, ops);
        assert_eq!(doc.modules.values().filter(|m| bus::is_send(&m.kind) || bus::is_receive(&m.kind)).count(), 2);
        // which stays until neither needs it
        for (x, left) in [(m, 2), (n, 0)] {
            let ops = remove(&doc, x, 1);
            run(&mut doc, ops);
            assert_eq!(doc.modules.values().filter(|m| m.name == "send" || m.name == "from drums").count(), left);
        }
        // (the drums' chain got its two ends)
        assert_eq!(doc.modules.len(), modules + 3);
        let ends = |k: &&Cable| doc.modules[&k.to.module].kind == fx::FX_OUT;
        assert_eq!(doc.cables.values().filter(ends).count(), 2);
    }

    #[test]
    fn cabling_the_last_input_makes_room_for_another() {
        let (mut doc, _, m) = two();
        let zone = doc.modules[&m].zone;
        let (r, op) = crate::add_module(&doc, zone, fx::FX_RECEIVE, (0.0, 300.0));
        run(&mut doc, vec![op]);
        for j in 1..fx::MIX_INS {
            let ops = crate::patch(&doc, &PortRef::new(r, "out"), &PortRef::new(m, port(j)), None).unwrap();
            run(&mut doc, ops);
            assert_eq!(shown(&doc.modules[&m]), (j + 2).min(fx::MIX_INS));
        }
        // nobody sends there: it goes by the bus
        assert_eq!(inputs(&doc, m)[1].name, "bus 1");
    }

    #[test]
    fn the_eq_is_the_one_of_the_sound_in_front() {
        let (mut doc, [drums, bass], m) = two();
        let on = |doc: &Document, e: ModuleId| track_of(doc, e);
        assert_eq!(eq(&doc, m), None);
        let (own, ops) = add_eq(&doc, m).unwrap();
        run(&mut doc, ops);
        assert_eq!((eq(&doc, m), on(&doc, own)), (Some(own), Some(bass)));
        // it stands in the chain: in, eq, spectrum, out
        assert_eq!(doc.cables_on(doc.modules[&m].zone).count(), 3);
        let ops = add(&doc, m, drums).unwrap();
        run(&mut doc, ops);
        assert_eq!(eq(&doc, m), Some(own));
        // the drums in front have none yet: theirs goes on their own track
        run(&mut doc, vec![set(m, FOCUS, 1.0)]);
        assert_eq!(eq(&doc, m), None);
        let (theirs, ops) = add_eq(&doc, m).unwrap();
        run(&mut doc, ops);
        assert_eq!((eq(&doc, m), on(&doc, theirs)), (Some(theirs), Some(drums)));
        // with none in front it is what goes through
        run(&mut doc, vec![set(m, FOCUS, -1.0)]);
        assert_eq!(eq(&doc, m), Some(own));
        // a bus two tracks play on has no one eq
        let (s, op) = crate::add_module(&doc, doc.modules[&m].zone, fx::FX_SEND, (0.0, 300.0));
        let b = bus::bus_of(doc.modules.values().find(|m| m.kind == fx::FX_SEND).unwrap());
        run(&mut doc, vec![op, set(s, bus::BUS, b as f32), set(m, FOCUS, 1.0)]);
        assert!(eq(&doc, m).is_none() && add_eq(&doc, m).is_none());
    }

    #[test]
    fn faders_run_up_to_the_master() {
        let mut doc = Document::new(1);
        let (g, op) = Op::add_bus(TrackKind::Group, "all", None, 0);
        run(&mut doc, vec![op]);
        let (t, op) = Op::add_bus(TrackKind::Group, "drums", Some(g), 0);
        run(&mut doc, vec![op]);
        assert_eq!(faders(&doc, t), [t, g]);
        assert!(faders(&doc, doc.master).is_empty());
    }
}
