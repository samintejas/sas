//! Generated notes as written ones: what a generator plays in a region,
//! copied into a piano roll that takes its place there.

use im::Vector;
use sat_doc::{CableId, ClipId, Document, ModuleId, Note, Op, PortRef, apply};

use crate::wires::{Sig, links};
use crate::{PIANO_ROLL, add_module, blocks, chain, notefx, run, wires};

/// Why a generator's notes can't be copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoCopy {
    /// It plays nowhere in the region.
    Silent,
    /// Its gate and pitch do not go on as they are (an euclid's rings are
    /// cabled one by one, say), so a piano roll can't stand in for it.
    Cables,
}

/// The piano roll that plays beside `module`, each into a side of the same
/// merge.
fn beside(doc: &Document, module: ModuleId) -> Option<ModuleId> {
    let merges = doc.cables.values().filter(|k| k.from == PortRef::new(module, "gate")).map(|k| k.to.module);
    let merges = merges.filter(|m| doc.modules.get(m).is_some_and(|m| m.kind == notefx::MERGE_NOTES));
    let into = |m: ModuleId| doc.cables.values().filter(move |k| k.to.module == m && k.to.port.starts_with("gate"));
    let roll = |m: &ModuleId| doc.modules.get(m).is_some_and(|m| m.kind == PIANO_ROLL);
    merges.flat_map(into).filter(|k| k.from.port == "gate").map(|k| k.from.module).find(roll)
}

/// Ops that put a new piano roll beside `module`: both go through a merge,
/// into all that `module` went into.
fn put_beside(doc: &Document, module: ModuleId) -> Result<(ModuleId, Vec<Op>), NoCopy> {
    let m = doc.modules.get(&module).ok_or(NoCopy::Silent)?;
    // its signals into note modules and instruments; knobs stay with it
    let track = doc.zones.get(&m.zone).ok_or(NoCopy::Silent)?.track;
    let entries = wires::entries(doc, track);
    let note_in = |to: &PortRef| {
        let kind = doc.modules.get(&to.module).map_or("", |m| m.kind.as_str());
        entries.iter().any(|(_, e)| e == to) || notefx::note_ins(kind).any(|p| p.key == to.port)
    };
    let on: Vec<_> = doc.cables.values().filter(|k| k.from.module == module && note_in(&k.to)).collect();
    let plain = |s: Sig| on.iter().any(|k| k.from.port == s.port());
    if on.iter().any(|k| wires::ring_of(&k.from.port).is_some()) || !plain(Sig::Gate) || !plain(Sig::Pitch) {
        return Err(NoCopy::Cables);
    }
    let (roll, op) = add_module(doc, m.zone, PIANO_ROLL, (m.pos.0, m.pos.1 + 220.0));
    let (merge, join) = add_module(doc, m.zone, notefx::MERGE_NOTES, (m.pos.0 + 300.0, m.pos.1 + 110.0));
    let mut ops = vec![op, join];
    let connect = |from: PortRef, to: PortRef| Op::Connect { id: CableId::new(), from, to };
    let outs = crate::ports(notefx::MERGE_NOTES);
    for k in on.iter().filter(|k| outs.iter().any(|p| !p.input && p.key == k.from.port)) {
        ops.push(Op::Disconnect { id: k.id });
        ops.push(connect(PortRef::new(merge, k.from.port.as_str()), k.to.clone()));
    }
    for (from, kind, side) in [(module, m.kind.as_str(), " 1"), (roll, PIANO_ROLL, " 2")] {
        for (a, b) in links(kind, notefx::MERGE_NOTES, side) {
            ops.push(connect(PortRef::new(from, a), PortRef::new(merge, b)));
        }
    }
    Ok((roll, ops))
}

/// Ops that write what generator `module` plays the `cycle`th time round
/// `clip` into a piano roll, which plays there in its place: the one beside
/// it, added if there is none, with the notes it plays there already. The
/// generator is off in that region and plays on in the others. Returns the
/// piano roll too.
pub fn to_roll(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64) -> Result<(ModuleId, Vec<Op>), NoCopy> {
    let c = doc.clips.get(&clip).ok_or(NoCopy::Silent)?;
    let played = wires::clip_sources(doc, clip).iter().any(|s| chain(doc, *s).contains(&module));
    if !played || !blocks::enabled(doc, module, clip) {
        return Err(NoCopy::Silent);
    }
    let mut next = doc.clone();
    let mut ops = Vec::new();
    let mut add = |next: &mut Document, more: Vec<Op>| {
        for op in more {
            if apply(next, op.clone()).is_ok() {
                ops.push(op);
            }
        }
    };
    let roll = match beside(doc, module) {
        Some(roll) => roll,
        None => {
            let (roll, more) = put_beside(doc, module)?;
            add(&mut next, more);
            // the other regions go on as they were
            let track = c.track;
            for m in blocks::makers(&next, track).into_iter().filter(|m| *m != roll) {
                let more = blocks::row_ops(&next, track, m);
                add(&mut next, more);
            }
            add(&mut next, vec![Op::SetRow { module: roll, on: true }]);
            roll
        }
    };
    let mut notes = run::seen_notes(doc, module, clip, cycle);
    let had: Vec<Note> = match doc.modules.contains_key(&roll) && blocks::enabled(doc, roll, clip) {
        true => crate::effective_notes(doc, roll, clip),
        false => Vec::new(),
    };
    notes.retain(|n| !had.iter().any(|h| h.start == n.start && h.pitch == n.pitch));
    notes.extend(had);
    notes.sort_by_key(|n| (n.start, n.pitch));
    add(&mut next, vec![Op::WritePattern { module: roll, clip, notes: Vector::from(notes) }]);
    if next.modules.get(&roll).is_some_and(|m| m.row) {
        let all = Vector::unit(blocks::WHOLE);
        add(&mut next, vec![Op::SetBlocks { clip, module: roll, blocks: all }]);
    }
    let off = blocks::switch(&next, module, clip, false);
    add(&mut next, off);
    Ok((roll, ops))
}

#[cfg(test)]
mod tests {
    use sat_doc::sat_time::Ticks;
    use sat_doc::{Breakpoint, Curve, ParamTarget};

    use super::*;
    use crate::EUCLID;
    use crate::tests::setup;

    /// What a region is heard to play.
    fn heard(doc: &Document, clip: ClipId) -> Vec<(i64, u8)> {
        let rows = wires::heard(doc, clip);
        let mut v: Vec<_> = rows.iter().flat_map(|h| h.notes_at(doc, clip, 0)).map(|n| (n.start.0, n.pitch)).collect();
        v.sort();
        v
    }

    #[test]
    fn a_generators_notes_go_into_a_piano_roll_for_one_region() {
        let (mut h, euclid, clip) = setup(EUCLID);
        let (track, zone) = (h.doc().clips[&clip].track, h.doc().modules[&euclid].zone);
        h.apply("play", crate::play_ops(h.doc(), track, euclid, clip)).unwrap();
        // what follows it follows the piano roll too
        let (up, op) = add_module(h.doc(), zone, notefx::TRANSPOSE, (300.0, 0.0));
        h.apply("up", [op]).unwrap();
        h.apply("off", wires::unplug_ops(h.doc(), euclid)).unwrap();
        h.apply("chain", wires::chain_ops(h.doc(), euclid, up, "").unwrap()).unwrap();
        h.apply("feed", crate::feed_ops(h.doc(), track, up)).unwrap();
        let knob = ParamTarget::Module { module: up, param: crate::notefx::params(notefx::TRANSPOSE)[0].key.into() };
        h.apply("up", [Op::SetValue { target: knob, value: 5.0 }]).unwrap();
        let other = ClipId::new();
        h.apply("copy", [Op::DuplicateClip { src: clip, id: other }]).unwrap();
        let before = heard(h.doc(), clip);
        assert!(!before.is_empty());

        let (roll, ops) = to_roll(h.doc(), euclid, clip, 0).unwrap();
        h.apply("copy", ops).unwrap();
        let doc = h.doc();
        assert_eq!(heard(doc, clip), before);
        assert_eq!(heard(doc, other), before);
        assert!(!blocks::enabled(doc, euclid, clip) && blocks::enabled(doc, euclid, other));
        assert!(blocks::enabled(doc, roll, clip) && !blocks::enabled(doc, roll, other));
        assert_eq!(doc.pattern(roll, clip).unwrap().notes.len(), before.len());
        assert_eq!(to_roll(doc, euclid, clip, 0), Err(NoCopy::Silent));

        // the other region goes into the same one, beside what is written there
        let extra = crate::step_note(Ticks(60), Ticks(60), 90, 0.5);
        let on = blocks::switch(doc, roll, other, true);
        h.apply("on", on).unwrap();
        h.apply("write", [Op::WritePattern { module: roll, clip: other, notes: im::vector![extra] }]).unwrap();
        let modules = h.doc().modules.len();
        let (again, ops) = to_roll(h.doc(), euclid, other, 0).unwrap();
        h.apply("copy", ops).unwrap();
        assert_eq!((again, h.doc().modules.len()), (roll, modules));
        assert_eq!(h.doc().pattern(roll, other).unwrap().notes.len(), before.len() + 1);
    }

    #[test]
    fn the_notes_written_down_are_the_automated_ones() {
        let (mut h, euclid, clip) = setup(EUCLID);
        let track = h.doc().clips[&clip].track;
        h.apply("play", crate::play_ops(h.doc(), track, euclid, clip)).unwrap();
        let half = Ticks(h.doc().clips[&clip].length.0 / 2);
        let pt = |tick, value| Breakpoint { tick, value, curve: Curve::Hold };
        let points = im::vector![pt(Ticks::ZERO, 50.0), pt(half, 60.0)];
        let target = ParamTarget::Module { module: euclid, param: "note".into() };
        h.apply("auto", [Op::SetClipEnvelope { clip, target, points }]).unwrap();
        let (roll, ops) = to_roll(h.doc(), euclid, clip, 0).unwrap();
        h.apply("copy", ops).unwrap();
        let notes = &h.doc().pattern(roll, clip).unwrap().notes;
        assert_eq!(notes.len(), 4);
        assert!(notes.iter().all(|n| n.pitch == if n.start < half { 50 } else { 60 }), "{notes:?}");
    }

    #[test]
    fn rings_cabled_one_by_one_stay_a_euclid() {
        let (mut h, euclid, clip) = setup(EUCLID);
        let track = h.doc().clips[&clip].track;
        h.apply("play", crate::play_ops(h.doc(), track, euclid, clip)).unwrap();
        let gate = h.doc().cables.values().find(|k| k.from.port == "gate").unwrap().clone();
        let ring = Op::Connect { id: CableId::new(), from: PortRef::new(euclid, "1"), to: gate.to };
        h.apply("ring", [Op::Disconnect { id: gate.id }, ring]).unwrap();
        assert_eq!(to_roll(h.doc(), euclid, clip, 0), Err(NoCopy::Cables));
    }
}
