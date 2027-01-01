//! Every clip has its own note modules: which ones a clip uses, and handing
//! out the ones a track's clips still share.

use sat_doc::*;

use crate::clocked::{CLOCK, RESET};

/// Whether `m` is a module clips own: anything on a source zone but the
/// recorder, which is the track's input.
pub fn owned(doc: &Document, m: &Module) -> bool {
    m.kind != crate::RECORDER && doc.zones.get(&m.zone).is_some_and(|z| z.kind == ZoneKind::Source)
}

/// Does `c` play notes (it is not an audio or an automation clip)?
pub fn plays_notes(c: &Clip) -> bool {
    c.audio.is_none() && !c.is_auto()
}

/// The note modules of `track` nobody owns.
fn shared(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    let Some(zone) = doc.tracks.get(&track).and_then(|t| t.source_zone) else { return Vec::new() };
    doc.modules_on(zone).filter(|m| m.clip.is_none() && owned(doc, m)).map(|m| m.id).collect()
}

/// Those of `among` heard whether or not their notes play: what they send
/// out moves the instrument, or clocks another source.
pub fn signals(doc: &Document, among: &[ModuleId]) -> Vec<ModuleId> {
    let to_note = |k: &Cable| doc.modules.get(&k.to.module).is_some_and(|m| owned(doc, m));
    // (what plays notes is heard where it plays)
    let plays: Vec<ModuleId> = doc.tracks.keys().flat_map(|t| doc.note_feeds(*t)).collect();
    let cables = doc.cables.values().filter(|k| {
        let p = &k.to;
        if to_note(k) { [CLOCK, RESET].contains(&p.port.as_str()) } else { !plays.contains(&k.from.module) }
    });
    let routes = doc.mod_routes.values().flat_map(|r| std::iter::once(&r.from).chain(r.via.as_ref()));
    let mut out: Vec<ModuleId> =
        cables.map(|k| &k.from).chain(routes).map(|p| p.module).filter(|m| among.contains(m)).collect();
    out.sort();
    out.dedup();
    out
}

/// Ops that give each clip its own of the note modules clips still share
/// (or nobody has yet), so that every clip sounds as it did. What no clip
/// uses goes to `likely` where that is a clip of the track, else to its
/// first clip; without any clip it waits for one. With `fresh`, one that is
/// wired up plays there (it was just added); else it was off in every clip,
/// and stays so.
pub fn settle(doc: &Document, likely: Option<ClipId>, fresh: bool) -> Vec<Op> {
    let mut out = Vec::new();
    for t in doc.tracks.values().filter(|t| t.source_zone.is_some()) {
        let among = shared(doc, t.id);
        if among.is_empty() {
            continue;
        }
        let clips: Vec<&Clip> = doc.clips_on(t.id).filter(|c| plays_notes(c)).collect();
        if clips.is_empty() {
            continue;
        }
        let wired = !doc.note_feeds(t.id).is_empty();
        let signals = signals(doc, &among);
        let mut uses: Vec<ClipNotes> = Vec::new();
        let mut feeds: Vec<(ClipId, ModuleId)> = Vec::new();
        for c in &clips {
            let plays: Vec<ModuleId> =
                crate::clip_sources(doc, c.id).into_iter().filter(|m| among.contains(m)).collect();
            let mut has: Vec<ModuleId> = Vec::new();
            // what it wrote on a module that is off is kept, unplugged
            let written = doc.patterns.iter().filter(|((_, x), p)| *x == c.id && **p != Pattern::default());
            let written = written.map(|((m, _), _)| *m).filter(|m| among.contains(m));
            for m in plays.iter().chain(&signals).copied().chain(written) {
                for m in crate::chain(doc, m) {
                    if among.contains(&m) && !has.contains(&m) {
                        has.push(m);
                    }
                }
            }
            if !wired {
                feeds.extend(plays.iter().map(|m| (c.id, *m)));
            }
            uses.push(ClipNotes { clip: c.id, modules: has.into(), plays: plays.into() });
        }
        let first = likely.and_then(|l| clips.iter().position(|c| c.id == l)).unwrap_or(0);
        for m in &among {
            if !uses.iter().any(|u| u.modules.contains(m)) {
                uses[first].modules.push_back(*m);
                if fresh && doc.note_feeds(t.id).contains(m) {
                    uses[first].plays.push_back(*m);
                }
            }
        }
        let op = Op::OwnNotes { track: t.id, uses: uses.clone().into() };
        // with nothing cabled in, they all played: now by a cable
        let mut after = doc.clone();
        if apply(&mut after, op.clone()).is_err() {
            continue;
        }
        out.push(op);
        for (clip, m) in feeds {
            let id = if after.modules.get(&m).is_some_and(|m| m.clip == Some(clip)) { m } else { copy_of(m, clip) };
            out.extend(crate::feed_ops(&after, t.id, id));
        }
    }
    out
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

/// Ops that give `clip`, just added to `doc` again, the note modules it had
/// in `from`, an earlier state of the song, wired to what is still there.
pub fn bring_back(from: &Document, clip: ClipId, doc: &Document) -> Vec<Op> {
    let mine = |m: &ModuleId| from.modules.get(m).is_some_and(|m| m.clip == Some(clip));
    let there = |m: &ModuleId| mine(m) || doc.modules.contains_key(m);
    let mut ops = Vec::new();
    for m in from.notes_of(clip).filter(|m| !doc.modules.contains_key(&m.id) && doc.zones.contains_key(&m.zone)) {
        ops.extend(add_again(m, m.id, m.zone));
        ops.push(Op::SetModuleClip { module: m.id, clip: Some(clip) });
    }
    if ops.is_empty() {
        return ops;
    }
    for k in from.cables.values().filter(|k| !doc.cables.contains_key(&k.id)) {
        let to = &k.to;
        if (mine(&k.from.module) || mine(&to.module)) && there(&k.from.module) && there(&to.module) {
            ops.push(Op::Connect { id: k.id, from: k.from.clone(), to: k.to.clone() });
        }
    }
    for r in from.mod_routes.values().filter(|r| !doc.mod_routes.contains_key(&r.id)) {
        let via = r.via.as_ref().is_none_or(|v| there(&v.module));
        if (mine(&r.from.module) || mine(&r.module)) && there(&r.from.module) && there(&r.module) && via {
            ops.push(Op::SetModRoute { id: r.id, route: Some(r.clone()) });
        }
    }
    ops
}

/// The modules of `track`'s instrument that notes play.
fn entries(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    let zone = doc.tracks.get(&track).and_then(|t| t.instrument_zone);
    zone.into_iter().flat_map(|z| doc.modules_on(z)).filter(|m| crate::takes_notes(&m.kind)).map(|m| m.id).collect()
}

/// Cables that keep the clips playing after a change from `before` to
/// `doc` that swapped what takes the notes of a track's instrument: a clip
/// whose notes no longer go anywhere gets the ones it played cabled in
/// again. When the instrument took none before, whatever ends in nothing
/// is cabled in.
pub fn rewire(before: &Document, doc: &Document) -> Vec<Op> {
    let mut ops = Vec::new();
    for t in doc.tracks.values().filter(|t| t.source_zone.is_some() && before.tracks.contains_key(&t.id)) {
        let (was, is) = (entries(before, t.id), entries(doc, t.id));
        if is.is_empty() || was == is {
            continue;
        }
        let fed = doc.note_feeds(t.id);
        for c in doc.clips_on(t.id).filter(|c| plays_notes(c)) {
            if doc.notes_of(c.id).any(|m| fed.contains(&m.id)) {
                continue;
            }
            // (with nothing there for notes to play, the loose ends count as played)
            let played = crate::clip_sources(before, c.id);
            let lost = played.into_iter().filter(|m| doc.modules.get(m).is_some_and(|m| m.clip == Some(c.id)));
            ops.extend(lost.flat_map(|m| crate::feed_ops(doc, t.id, m)));
        }
    }
    ops
}

/// The module of `clip` that stands where `m`, another clip's, does: the
/// copy of the same one, else one of its kind and name.
pub fn like(doc: &Document, m: &Module, clip: ClipId) -> Option<ModuleId> {
    let same = |x: &&Module| x.kind == m.kind && x.id.0.as_u128() >> 64 == m.id.0.as_u128() >> 64;
    let named = |x: &&Module| x.kind == m.kind && x.name == m.name;
    doc.notes_of(clip).find(same).or_else(|| doc.notes_of(clip).find(named)).map(|x| x.id)
}

/// The knobs `ops` turn on a note module of one of `clips`, turned the same
/// on the others of them that have such a module.
pub fn mirror(doc: &Document, ops: &[Op], clips: &[ClipId]) -> Vec<Op> {
    let set = |op: &Op| match op {
        Op::SetValue { target: ParamTarget::Module { module, param }, value } => Some((*module, param.clone(), *value)),
        _ => None,
    };
    if clips.len() < 2 {
        return Vec::new();
    }
    let turned: Vec<(ModuleId, String, f32)> = ops.iter().filter_map(set).collect();
    let mut out = Vec::new();
    for (id, param, value) in &turned {
        let Some(m) = doc.modules.get(id) else { continue };
        let Some(own) = m.clip.filter(|c| clips.contains(c)) else { continue };
        for c in clips.iter().filter(|c| **c != own) {
            let Some(module) = like(doc, m, *c) else { continue };
            if !turned.iter().any(|(x, p, _)| *x == module && p == param) {
                out.push(Op::SetValue { target: ParamTarget::Module { module, param: param.clone() }, value: *value });
            }
        }
    }
    out
}

/// What follows from `ops` on `doc` for the note modules: those that come
/// without a clip go to `likely`, or to a clip that comes with them, and
/// clips stay cabled to an instrument that is swapped.
pub fn follow(doc: &Document, ops: &[Op], likely: Option<ClipId>) -> Vec<Op> {
    let shapes = |op: &Op| {
        matches!(op, Op::AddModule { .. } | Op::RemoveModule { .. } | Op::AddClip { .. } | Op::DuplicateClip { .. })
    };
    if !ops.iter().any(shapes) {
        return Vec::new();
    }
    let mut after = doc.clone();
    if ops.iter().any(|op| apply(&mut after, op.clone()).is_err()) {
        return Vec::new();
    }
    let new = ops.iter().rev().find_map(|op| match op {
        Op::AddClip { id, .. } => Some(*id),
        _ => None,
    });
    let mut out = settle(&after, new.or(likely), true);
    for op in &out {
        let _ = apply(&mut after, op.clone());
    }
    let more = rewire(doc, &after);
    for op in &more {
        let _ = apply(&mut after, op.clone());
    }
    out.extend(more);
    // the first module of a clip that plays nothing plays
    for op in ops {
        let Op::AddModule { id, .. } = op else { continue };
        let Some(m) = after.modules.get(id).filter(|m| owned(&after, m) && crate::gives_notes(&m.kind)) else {
            continue;
        };
        let Some(c) = m.clip.and_then(|c| after.clips.get(&c)) else { continue };
        if crate::wires::has_entry(&after, c.track)
            && crate::clip_sources(&after, c.id).is_empty()
            && !after.cables.values().any(|k| k.from.module == *id)
        {
            let feed = crate::feed_ops(&after, c.track, *id);
            for op in &feed {
                let _ = apply(&mut after, op.clone());
            }
            out.extend(feed);
        }
    }
    out
}

/// [`settle`], done to `doc`; whether anything changed.
pub fn settle_in(doc: &mut Document) -> bool {
    let ops = settle(doc, None, false);
    let any = !ops.is_empty();
    for op in ops {
        let _ = apply(doc, op);
    }
    any
}
