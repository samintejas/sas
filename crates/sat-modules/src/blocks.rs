//! Which modules are enabled where: a track has one patch, and its regions
//! hold blocks for the modules with a row on the timeline
//! ([`Module::row`]), which are enabled only there.
//!
//! Note makers (piano roll, euclid, turing, chords) have a row as soon as a
//! track has two of them; a single one plays the whole region. Note effects,
//! effects and modulators get one when one is made ([`can_row`]). What makes
//! the sound has none: where it is silent is up to the notes.

use im::Vector;
use sat_doc::sat_time::Ticks;
use sat_doc::*;

use crate::{gives_notes, notefx};

/// All of a region, however long it is (the document cuts it).
pub const WHOLE: Block = Block { start: Ticks::ZERO, len: Ticks(i64::MAX / 4), from: Ticks::ZERO };

/// Is `m` a note module: on a source zone, and not the recorder, which is
/// the track's input?
pub fn is_note_module(doc: &Document, m: &Module) -> bool {
    m.kind != crate::RECORDER && doc.zones.get(&m.zone).is_some_and(|z| z.kind == ZoneKind::Source)
}

/// Does `kind` make notes of its own?
pub fn is_maker(kind: &str) -> bool {
    gives_notes(kind) && !notefx::is_processor(kind)
}

/// Can `module` have a row: is it a note module, an effect or a modulator
/// of a track with regions? Not what merges or splits signals, shows them,
/// or is part of the sound itself.
pub fn can_row(doc: &Document, module: ModuleId) -> bool {
    let Some(m) = doc.modules.get(&module) else { return false };
    let Some(z) = doc.zones.get(&m.zone) else { return false };
    doc.tracks.get(&z.track).is_some_and(|t| t.kind.has_clips()) && may_row(&m.kind, z.kind)
}

/// [`can_row`], for any module of `kind` in a zone of `zone`.
pub fn may_row(kind: &str, zone: ZoneKind) -> bool {
    match zone {
        ZoneKind::Source => gives_notes(kind) && kind != notefx::MERGE_NOTES && kind != crate::RECORDER,
        ZoneKind::Instrument => is_modulator(kind),
        ZoneKind::Fx => {
            crate::fx::bypassable(kind)
                && !crate::fx::shows_audio(kind)
                && ![crate::fx::MERGE, crate::fx::SPLIT].contains(&kind)
        }
    }
}

/// Is `kind`, of an instrument, a modulator with a time of its own?
fn is_modulator(kind: &str) -> bool {
    use crate::instrument::{CLOCK, FOLLOWER, LFO, RANDOM, STEPS};
    [LFO, RANDOM, CLOCK, STEPS, FOLLOWER].contains(&kind)
}

/// Does `c` play notes (it is not an audio clip)?
pub fn plays_notes(c: &Clip) -> bool {
    c.audio.is_none()
}

/// The note makers of `track`, from the left.
pub fn makers(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    let Some(zone) = doc.tracks.get(&track).and_then(|t| t.source_zone) else { return Vec::new() };
    let mut v: Vec<&Module> = doc.modules_on(zone).filter(|m| is_maker(&m.kind)).collect();
    v.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
    v.into_iter().map(|m| m.id).collect()
}

/// Is `module` enabled anywhere in `clip`?
pub fn enabled(doc: &Document, module: ModuleId, clip: ClipId) -> bool {
    doc.blocks_of(module, clip).is_none_or(|v| !v.is_empty())
}

/// Is `module` enabled at `t` in `clip`?
pub fn enabled_at(doc: &Document, module: ModuleId, clip: ClipId, t: Ticks) -> bool {
    doc.blocks_of(module, clip).is_none_or(|v| v.iter().any(|b| b.has(t)))
}

/// Does `module` send notes in `clip`: is a maker enabled there, itself or
/// behind it?
pub fn sounds(doc: &Document, module: ModuleId, clip: ClipId) -> bool {
    doc.clips.get(&clip).is_some_and(plays_notes)
        && crate::chain(doc, module)
            .into_iter()
            .any(|m| doc.modules.get(&m).is_some_and(|x| is_maker(&x.kind)) && enabled(doc, m, clip))
}

/// The regions on `track` that can hold blocks for `module`: for a note
/// module, those that play notes.
fn regions(doc: &Document, track: TrackId, module: ModuleId) -> Vec<ClipId> {
    let notes = doc.modules.get(&module).is_some_and(|m| is_note_module(doc, m));
    doc.clips_on(track).filter(|c| !notes || plays_notes(c)).map(|c| c.id).collect()
}

/// Ops that give `module` a row if it has none, with a block over every
/// region, so that nothing sounds different.
pub fn row_ops(doc: &Document, track: TrackId, module: ModuleId) -> Vec<Op> {
    if doc.modules.get(&module).is_none_or(|m| m.row) {
        return Vec::new();
    }
    let fill = |clip| Op::SetBlocks { clip, module, blocks: Vector::unit(WHOLE) };
    std::iter::once(Op::SetRow { module, on: true }).chain(regions(doc, track, module).into_iter().map(fill)).collect()
}

/// Ops that enable `module` in all of `clip`, or nowhere in it. Nothing
/// changes where it is as asked.
pub fn switch(doc: &Document, module: ModuleId, clip: ClipId, on: bool) -> Vec<Op> {
    if enabled(doc, module, clip) == on {
        return Vec::new();
    }
    let Some(track) = doc.clips.get(&clip).map(|c| c.track) else { return Vec::new() };
    let mut ops = row_ops(doc, track, module);
    ops.push(Op::SetBlocks { clip, module, blocks: if on { Vector::unit(WHOLE) } else { Vector::new() } });
    ops
}

/// Ops that make `module` play in `clip` (of `track`): cabled to the
/// instrument, beside what else plays it, and enabled there. Both may be
/// added in the same batch (the module is a piano roll then).
pub fn play_ops(doc: &Document, track: TrackId, module: ModuleId, clip: ClipId) -> Vec<Op> {
    play_new(doc, track, module, crate::PIANO_ROLL, clip)
}

/// [`play_ops`], for a module of `kind` if it is not in `doc` yet.
pub fn play_new(doc: &Document, track: TrackId, module: ModuleId, kind: &str, clip: ClipId) -> Vec<Op> {
    let mut ops = Vec::new();
    // (one that plays nowhere yet starts here only)
    let fed = || crate::wires::players(doc, track).iter().any(|f| crate::chain(doc, *f).contains(&module));
    let new = doc.modules.get(&module).is_none_or(|m| !m.row && !fed());
    let maker = is_maker(doc.modules.get(&module).map_or(kind, |m| &m.kind));
    let others: Vec<ModuleId> = makers(doc, track).into_iter().filter(|m| *m != module).collect();
    if maker && !others.is_empty() {
        ops.extend(others.iter().flat_map(|m| row_ops(doc, track, *m)));
        if new {
            ops.push(Op::SetRow { module, on: true });
        } else {
            ops.extend(row_ops(doc, track, module));
        }
    }
    let row = ops.iter().any(|o| matches!(o, Op::SetRow { module: m, .. } if *m == module))
        || doc.modules.get(&module).is_some_and(|m| m.row);
    if row && (new || !doc.clips.contains_key(&clip) || !enabled(doc, module, clip)) {
        ops.push(Op::SetBlocks { clip, module, blocks: Vector::unit(WHOLE) });
    }
    ops.extend(crate::wires::feed_new(doc, track, module, kind));
    ops
}

/// The notes of a maker in the blocks it is enabled in, `notes_at` giving
/// those of each time round `len` of what it makes.
pub(crate) fn cut(blocks: &[Block], len: Ticks, cycle: u64, mut notes_at: impl FnMut(u64) -> Vec<Note>) -> Vec<Note> {
    if let [b] = blocks
        && (b.start, b.from, b.len) == (Ticks::ZERO, Ticks::ZERO, len)
    {
        return notes_at(cycle);
    }
    let mut had: Option<(u64, Vec<Note>)> = None;
    let mut out = Vec::new();
    for b in blocks {
        let (first, from) = (b.from.0.div_euclid(len.0), b.from.0.rem_euclid(len.0));
        for k in 0..=(from + b.len.0 - 1) / len.0 {
            let c = (cycle as i64 + first + k).max(0) as u64;
            if had.as_ref().is_none_or(|h| h.0 != c) {
                had = Some((c, notes_at(c)));
            }
            let notes = had.as_ref().map(|h| h.1.as_slice()).unwrap_or_default();
            let heard = notes.iter().filter_map(|n| crate::in_window(n, len, k, Ticks(from), b.len));
            out.extend(heard.map(|h| Note { start: Ticks(h.note.start.0 + b.start.0), ..h.note }));
        }
    }
    out
}

/// The blocks of `module` as placement `p` of region `c` plays them, round
/// after round, on the timeline (where [`Block::start`] then is).
pub fn placed(c: &Clip, module: ModuleId, p: &Placement) -> Vec<Block> {
    let Some(blocks) = c.blocks.get(&module) else { return Vec::new() };
    let len = c.length.0.max(1);
    let (from, to) = (p.start.0, p.start.0 + p.length.0);
    let rounds = if c.looped { p.offset.0 / len..=(p.offset.0 + p.length.0) / len } else { 0..=0 };
    let mut out = Vec::new();
    for k in rounds {
        for b in blocks {
            let start = from - p.offset.0 + k * len + b.start.0;
            let (a, z) = (start.max(from), (start + b.len.0).min(to));
            if a < z {
                out.push(Block { start: Ticks(a), len: Ticks(z - a), from: Ticks(b.from.0 + a - start) });
            }
        }
    }
    out
}

/// What lies between `blocks` in a region `len` long.
pub(crate) fn gaps(blocks: &[Block], len: Ticks) -> Vec<Block> {
    let ends = std::iter::once(Ticks::ZERO).chain(blocks.iter().map(|b| b.end()));
    let starts = blocks.iter().map(|b| b.start).chain(std::iter::once(len));
    ends.zip(starts).filter(|(a, b)| a < b).map(|(a, b)| Block::over(a, b)).collect()
}

/// What processor `m` makes of `inputs` where it is enabled; its notes pass
/// it unchanged elsewhere. An arp starts and stops at a block's edges,
/// anything else takes the notes that start in one.
pub(crate) fn processed(
    m: &Module,
    inputs: &[Vec<Note>],
    blocks: Option<&[Block]>,
    len: Ticks,
    seed: u64,
) -> Vec<Note> {
    let Some(blocks) = blocks else { return notefx::process(m, inputs, len, seed) };
    if m.kind == notefx::ARP {
        // (each block starts it over, on what is held there)
        let held = |b: &Block| {
            let mut v: Vec<Vec<Note>> = Vec::new();
            for side in inputs {
                v.push(cut(&[Block::over(b.start, b.end())], len, 0, |_| side.clone()));
            }
            v
        };
        let mut out: Vec<Note> = blocks
            .iter()
            .flat_map(|b| cut(&[Block::over(b.start, b.end())], len, 0, |_| notefx::process(m, &held(b), len, seed)))
            .collect();
        out.extend(gaps(blocks, len).iter().flat_map(held).flatten());
        return notefx::tidy(out);
    }
    let mut out = Vec::new();
    for n in inputs.iter().flatten() {
        if blocks.iter().any(|b| b.has(n.start)) {
            notefx::each(m, *n, len, seed, &mut |n| out.push(n));
        } else {
            out.push(*n);
        }
    }
    notefx::tidy(out)
}

/// Ops that add module `m` to zone `grid` again as `id`, with all that is
/// set on it (but no cables).
pub fn add_again(m: &Module, id: ModuleId, grid: ZoneId) -> Vec<Op> {
    let (kind, name, params, pos) = (m.kind.clone(), m.name.clone(), m.params.clone(), m.pos);
    let mut ops = vec![Op::AddModule { id, grid, kind, name, params, pos }];
    if m.audio.is_some() {
        ops.push(Op::SetModuleAudio { module: id, audio: m.audio });
    }
    if !m.slices.is_empty() {
        ops.push(Op::SetModuleSlices { module: id, slices: m.slices.clone() });
    }
    if !m.map.is_empty() {
        ops.push(Op::SetModuleMap { module: id, map: (*m.map).clone() });
    }
    if m.plugin.is_some() {
        ops.push(Op::SetModulePlugin { module: id, plugin: m.plugin.clone() });
        ops.push(Op::SetPluginState { module: id, state: m.plugin_state.clone() });
        ops.push(Op::SetPluginKnobs { module: id, knobs: m.plugin_knobs.clone() });
    }
    if !m.text.is_empty() {
        ops.push(Op::SetModuleText { module: id, text: m.text.clone() });
    }
    ops
}

/// The modules of `track`'s instrument that notes play.
fn entries(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    let zone = doc.tracks.get(&track).and_then(|t| t.instrument_zone);
    zone.into_iter().flat_map(|z| doc.modules_on(z)).filter(|m| crate::takes_notes(&m.kind)).map(|m| m.id).collect()
}

/// Cables that keep a track playing after a change from `before` to `doc`
/// that swapped what takes the notes of its instrument: what played it is
/// cabled in again. When the instrument took none before, whatever ends in
/// nothing is cabled in.
fn rewire(before: &Document, doc: &Document) -> Vec<Op> {
    let mut ops = Vec::new();
    for t in doc.tracks.values().filter(|t| t.source_zone.is_some() && before.tracks.contains_key(&t.id)) {
        let (was, is) = (entries(before, t.id), entries(doc, t.id));
        if is.is_empty() || was == is || !doc.note_feeds(t.id).is_empty() {
            continue;
        }
        let played = crate::wires::players(before, t.id);
        let mut next = doc.clone();
        for m in played.into_iter().filter(|m| doc.modules.contains_key(m)) {
            for op in crate::feed_ops(&next, t.id, m) {
                if apply(&mut next, op.clone()).is_ok() {
                    ops.push(op);
                }
            }
        }
    }
    ops
}

/// Ops that give the note makers of tracks with several a row, as they need
/// to be told apart. One that is not in `before` plays in `likely` (or
/// everywhere, if that is no region of the track); the others go on playing
/// where they did.
fn rows(before: Option<&Document>, doc: &Document, likely: Option<ClipId>) -> Vec<Op> {
    let mut ops = Vec::new();
    for t in doc.tracks.values() {
        let makers = makers(doc, t.id);
        if makers.len() < 2 {
            continue;
        }
        let here = likely.filter(|c| doc.clips.get(c).is_some_and(|c| c.track == t.id && plays_notes(c)));
        for m in makers.into_iter().filter(|m| !doc.modules[m].row) {
            let new = before.is_some_and(|b| !b.modules.contains_key(&m));
            match here.filter(|_| new) {
                Some(clip) => {
                    ops.push(Op::SetRow { module: m, on: true });
                    ops.push(Op::SetBlocks { clip, module: m, blocks: Vector::unit(WHOLE) });
                }
                None => ops.extend(row_ops(doc, t.id, m)),
            }
        }
    }
    ops
}

/// Ops that enable in a new region `clip` what is in `like` (a region of
/// the same track), and if that says nothing of notes, the track's piano
/// roll, else its first maker.
fn furnish(doc: &Document, clip: ClipId, like: Option<ClipId>) -> Vec<Op> {
    let Some(c) = doc.clips.get(&clip).filter(|c| c.blocks.is_empty()) else { return Vec::new() };
    let like = like.and_then(|l| doc.clips.get(&l)).filter(|l| l.track == c.track && l.id != clip);
    let note = |m: &ModuleId| doc.modules.get(m).is_some_and(|m| is_note_module(doc, m));
    let mut on: Vec<ModuleId> = like.map(|l| l.blocks.keys().copied().collect()).unwrap_or_default();
    on.retain(|m| plays_notes(c) || !note(m));
    if plays_notes(c) && like.is_none_or(|l| !plays_notes(l) || l.blocks.is_empty()) {
        let makers = makers(doc, c.track);
        let roll = makers.iter().find(|m| doc.modules[m].kind == crate::PIANO_ROLL);
        on.extend(roll.or(makers.first()).filter(|m| doc.modules[m].row));
    }
    on.into_iter().map(|module| Op::SetBlocks { clip, module, blocks: Vector::unit(WHOLE) }).collect()
}

/// What follows from `ops` on `doc` for the note modules: several makers
/// get rows, a new region enables what the one in view (`likely`) does, and
/// a track stays cabled to an instrument that is swapped.
pub fn follow(doc: &Document, ops: &[Op], likely: Option<ClipId>) -> Vec<Op> {
    let shapes = |op: &Op| matches!(op, Op::AddModule { .. } | Op::RemoveModule { .. } | Op::AddClip { .. });
    if !ops.iter().any(shapes) {
        return Vec::new();
    }
    let mut after = doc.clone();
    if ops.iter().any(|op| apply(&mut after, op.clone()).is_err()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut add = |after: &mut Document, more: Vec<Op>| {
        for op in more {
            if apply(after, op.clone()).is_ok() {
                out.push(op);
            }
        }
    };
    let more = rewire(doc, &after);
    add(&mut after, more);
    // the first module of a track that plays nothing plays
    for op in ops {
        let Op::AddModule { id, .. } = op else { continue };
        let Some(m) = after.modules.get(id).filter(|m| is_note_module(&after, m) && gives_notes(&m.kind)) else {
            continue;
        };
        let track = after.zones[&m.zone].track;
        if crate::wires::has_entry(&after, track)
            && after.note_feeds(track).is_empty()
            && !after.cables.values().any(|k| k.from.module == *id)
        {
            let more = crate::feed_ops(&after, track, *id);
            add(&mut after, more);
        }
    }
    let new: Vec<ClipId> = ops
        .iter()
        .filter_map(|op| match op {
            Op::AddClip { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    let more = rows(Some(doc), &after, new.last().copied().or(likely));
    add(&mut after, more);
    for clip in new {
        let more = furnish(&after, clip, likely);
        add(&mut after, more);
    }
    out
}

/// Gives the note makers of `doc`'s tracks the rows they need; whether
/// anything changed.
pub fn settle_in(doc: &mut Document) -> bool {
    let ops = rows(None, doc, None);
    let any = !ops.is_empty();
    for op in ops {
        let _ = apply(doc, op);
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EUCLID, PIANO_ROLL, TURING, add_module, clip_sources, effective_notes, effective_notes_at};
    use sat_doc::sat_time::PPQ;

    fn region(h: &History, like: ClipId) -> (ClipId, Op) {
        let c = &h.doc().clips[&like];
        let id = ClipId::new();
        let (track, name, color, length) = (c.track, "r".into(), c.color, c.length);
        (id, Op::AddClip { id, track, name, color, length, looped: true, seed: 3 })
    }

    /// [`follow`]s `ops`, as the app does.
    fn edit(h: &mut History, mut ops: Vec<Op>, likely: ClipId) {
        ops.extend(follow(h.doc(), &ops, Some(likely)));
        h.apply("edit", ops).unwrap();
    }

    fn at(a: i64, b: i64) -> Block {
        Block::over(Ticks(a * PPQ), Ticks(b * PPQ))
    }

    fn set(h: &mut History, module: ModuleId, clip: ClipId, v: &[Block]) {
        h.apply("blocks", [Op::SetBlocks { clip, module, blocks: v.iter().copied().collect() }]).unwrap();
    }

    #[test]
    fn a_second_maker_gives_both_rows_and_nothing_sounds_different() {
        let (mut h, euclid, a) = crate::tests::setup(EUCLID);
        let (b, op) = region(&h, a);
        edit(&mut h, vec![op], a);
        h.apply("feed", crate::feed_ops(h.doc(), h.doc().clips[&a].track, euclid)).unwrap();
        assert!(!h.doc().modules[&euclid].row, "one maker plays every region");
        let was = effective_notes(h.doc(), euclid, b);
        let zone = h.doc().modules[&euclid].zone;
        let (roll, op) = add_module(h.doc(), zone, PIANO_ROLL, (0.0, 300.0));
        edit(&mut h, vec![op], b);
        assert!(h.doc().modules[&roll].row && h.doc().modules[&euclid].row);
        assert!(enabled(h.doc(), roll, b) && !enabled(h.doc(), roll, a), "the new one is on where one is looking");
        assert_eq!(effective_notes(h.doc(), euclid, b), was);
        // it plays beside the other through a merge
        let track = h.doc().clips[&a].track;
        h.apply("play", play_ops(h.doc(), track, roll, a)).unwrap();
        let feeds = h.doc().note_feeds(track);
        assert_eq!(feeds.len(), 1);
        assert_eq!(h.doc().modules[&feeds[0]].kind, notefx::MERGE_NOTES);
        assert!(enabled(h.doc(), roll, a));
        // the only one in a region: the others go on elsewhere
        h.apply("alone", crate::wire(h.doc(), roll, a)).unwrap();
        assert!(!enabled(h.doc(), euclid, a) && enabled(h.doc(), euclid, b));
        // a new region has on what the one in view has
        let (c, op) = region(&h, a);
        edit(&mut h, vec![op], a);
        assert!(enabled(h.doc(), roll, c) && !enabled(h.doc(), euclid, c));
        set(&mut h, roll, c, &[]);
        assert!(clip_sources(h.doc(), c).is_empty());
    }

    #[test]
    fn a_moved_block_takes_its_notes_along() {
        let (mut h, m, c) = crate::tests::setup(TURING);
        h.apply("row", [Op::SetRow { module: m, on: true }]).unwrap();
        set(&mut h, m, c, &[WHOLE]);
        let all = effective_notes(h.doc(), m, c);
        let of = |v: &[Note], a: i64, b: i64, by: i64| -> Vec<(i64, u8)> {
            let here = v.iter().filter(|n| (a * PPQ..b * PPQ).contains(&n.start.0));
            here.map(|n| (n.start.0 + by * PPQ, n.pitch)).collect()
        };
        set(&mut h, m, c, &[Block { start: Ticks(2 * PPQ), len: Ticks(PPQ), from: Ticks(0) }]);
        let v = effective_notes(h.doc(), m, c);
        assert_eq!(of(&v, 0, 4, 0), of(&all, 0, 1, 2));
        // stretched past the end of the phrase it goes on into the next round
        set(&mut h, m, c, &[Block { start: Ticks(0), len: Ticks(2 * PPQ), from: Ticks(3 * PPQ) }]);
        let next = effective_notes_at(&whole(h.doc(), m, c), m, c, 1);
        let mut want = of(&all, 3, 4, -3);
        want.extend(of(&next, 0, 1, 1));
        assert_eq!(of(&effective_notes(h.doc(), m, c), 0, 4, 0), want);
    }

    fn whole(doc: &Document, m: ModuleId, c: ClipId) -> Document {
        let mut d = doc.clone();
        apply(&mut d, Op::SetBlocks { clip: c, module: m, blocks: Vector::unit(WHOLE) }).unwrap();
        d
    }

    #[test]
    fn notes_pass_an_arp_where_it_has_no_block() {
        let (mut h, roll, c) = crate::tests::setup(PIANO_ROLL);
        let zone = h.doc().modules[&roll].zone;
        let (arp, op) = add_module(h.doc(), zone, notefx::ARP, (300.0, 0.0));
        let long = crate::step_note(Ticks(0), Ticks(4 * PPQ), 60, 0.8);
        h.apply("arp", [op, Op::WritePattern { module: roll, clip: c, notes: Vector::unit(long) }]).unwrap();
        h.apply("chain", crate::wires::chain_ops(h.doc(), roll, arp, "").unwrap()).unwrap();
        h.apply("row", [Op::SetRow { module: arp, on: true }]).unwrap();
        assert_eq!(effective_notes(h.doc(), arp, c).len(), 1, "off: the chord as it is");
        set(&mut h, arp, c, &[at(1, 2)]);
        let v = effective_notes(h.doc(), arp, c);
        assert_eq!(v[0].len, Ticks(PPQ), "held until the arp starts");
        let last = v.last().unwrap();
        assert_eq!((last.start, last.len), (Ticks(2 * PPQ), Ticks(2 * PPQ)), "and on after it");
        assert!(v.len() > 3);
    }
}
