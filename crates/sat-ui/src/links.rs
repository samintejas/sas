//! Linked copies: one clip in several launcher slots and places in the
//! arrangement. An edit to it shows in all of them, until one is made
//! unique: a clip of its own.

use std::collections::BTreeSet;

use sat_doc::*;

use crate::arrange_edit::Span;
use crate::session::{ColKey, slots_of};

/// How many slots and arrangement places play `clip`.
pub fn uses(doc: &Document, clip: ClipId) -> usize {
    slots_of(doc, clip) + doc.placements.values().filter(|p| p.clip == clip).count()
}

/// Ops that make a copy of `clip` that is its own, under the same name.
fn copy(doc: &Document, clip: ClipId) -> Option<(ClipId, Vec<Op>)> {
    let name = doc.clips.get(&clip)?.name.clone();
    let id = ClipId::new();
    let cable = doc.inlet_cable(clip).map(|_| CableId::new());
    let props = ClipProps { name: Some(name), ..Default::default() };
    Some((id, vec![Op::DuplicateClip { src: clip, id, cable }, Op::UpdateClip { id, props }]))
}

/// Ops that add `clip` of `from`, an earlier state of the song, to `doc`
/// again under its own id, with what it plays on the modules still there.
/// (A sound that is gone makes them not apply.)
pub fn bring_back(from: &Document, clip: ClipId, doc: &Document) -> Vec<Op> {
    let Some(c) = from.clips.get(&clip) else { return Vec::new() };
    let id = clip;
    let modules = sat_modules::own::bring_back(from, clip, doc);
    let back = |m: &ModuleId| from.modules.get(m).is_some_and(|m| m.clip == Some(clip));
    let there = |m: &ModuleId| doc.modules.contains_key(m) || back(m);
    let mut ops = vec![Op::AddClip {
        id,
        track: c.track,
        name: c.name.clone(),
        color: c.color,
        length: c.length,
        looped: c.looped,
        seed: c.seed,
    }];
    ops.extend(modules);
    if c.audio.is_some() {
        ops.push(Op::SetClipAudio { clip, audio: c.audio.clone() });
    }
    ops.push(Op::SetClipLaunch { clip, launch: c.launch });
    if c.auto.is_some() {
        ops.push(Op::SetClipAuto { clip, target: c.auto.clone() });
    }
    // (of a module that is gone, nothing is left to set)
    let has = |t: &ParamTarget| {
        doc.base_value(t).is_some() || matches!(t, ParamTarget::Module { module, .. } if back(module))
    };
    let envelopes = c.envelopes.iter().filter(|(t, _)| has(t));
    ops.extend(envelopes.map(|(t, p)| Op::SetClipEnvelope { clip, target: t.clone(), points: p.clone() }));
    let snapshot = c.snapshot.iter().filter(|(t, _)| has(t));
    ops.extend(snapshot.map(|(t, v)| Op::SetSnapshot { clip, target: t.clone(), value: Some(*v) }));
    for ((module, _), p) in from.patterns.iter().filter(|((m, c), _)| *c == clip && there(m)) {
        let module = *module;
        ops.push(Op::WritePattern { module, clip, notes: p.notes.clone() });
        if !p.overrides.is_empty() {
            ops.push(Op::SetOverrides { module, clip, overrides: p.overrides.clone() });
        }
        if !p.chords.is_empty() {
            ops.push(Op::WriteChords { module, clip, chords: p.chords.clone() });
        }
        if !p.steps.is_empty() {
            ops.push(Op::SetSteps { module, clip, steps: p.steps.clone() });
        }
    }
    ops.extend(c.sources.iter().filter(|m| there(m)).map(|m| Op::SetClipSource { clip, module: *m, on: true }));
    ops.extend(c.thru.iter().filter(|m| there(m)).map(|m| Op::SetClipThru { clip, module: *m, thru: true }));
    ops
}

/// Ops that put `clip`'s own copy in column `k`'s slot in `scene`: the copy
/// and the ops.
pub fn copy_to_slot(doc: &Document, k: &ColKey, scene: SceneId, clip: ClipId) -> Option<(ClipId, Vec<Op>)> {
    let (id, mut ops) = copy(doc, clip)?;
    ops.push(k.set_slot(scene, Some(id)));
    Some((id, ops))
}

/// Ops that duplicate the clip in column `k`'s slot in `scene` into the
/// next empty slot after it (in a new scene when there is none), as a
/// linked copy or a clip of its own: the clip there and the ops.
pub fn duplicate_slot(doc: &Document, k: &ColKey, scene: SceneId, linked: bool) -> Option<(ClipId, Vec<Op>)> {
    let clip = k.slot(doc, scene)?;
    let i = doc.scenes.iter().position(|s| s.id == scene)?;
    let empty = doc.scenes.iter().skip(i + 1).find(|s| k.slot(doc, s.id).is_none()).map(|s| s.id);
    let mut ops = Vec::new();
    let to = empty.unwrap_or_else(|| {
        let (id, n) = (SceneId::new(), doc.scenes.len());
        ops.push(Op::AddScene { id, name: format!("scene {}", n + 1), index: n });
        id
    });
    if linked {
        ops.push(k.set_slot(to, Some(clip)));
        return Some((clip, ops));
    }
    let (id, more) = copy_to_slot(doc, k, to, clip)?;
    ops.extend(more);
    Some((id, ops))
}

/// Ops that give column `k`'s slot in `scene` a clip of its own; `None` if
/// the clip there is used nowhere else.
pub fn unique_slot(doc: &Document, k: &ColKey, scene: SceneId) -> Option<(ClipId, Vec<Op>)> {
    let clip = k.slot(doc, scene).filter(|c| uses(doc, *c) > 1)?;
    copy_to_slot(doc, k, scene, clip)
}

/// Ops that give each of these places in the arrangement a clip of its own
/// (none for one that already has).
pub fn unique_placements(doc: &Document, which: &BTreeSet<PlacementId>) -> Vec<Op> {
    let mut left: std::collections::HashMap<ClipId, usize> = Default::default();
    let mut ops = Vec::new();
    for p in which.iter().filter_map(|p| doc.placements.get(p)) {
        let n = left.entry(p.clip).or_insert_with(|| uses(doc, p.clip));
        if *n <= 1 {
            // the last one keeps the clip
            continue;
        }
        *n -= 1;
        let Some((clip, more)) = copy(doc, p.clip) else { continue };
        ops.extend(more);
        ops.push(Op::RemovePlacement { id: p.id });
        ops.push(Op::AddPlacement { id: p.id, clip, start: p.start, offset: p.offset, length: p.length });
    }
    ops
}

/// Op that plays placement `p`'s clip again over `span`, linked to it.
pub fn linked_placement(p: &Placement, span: Span) -> (PlacementId, Op) {
    let id = PlacementId::new();
    (id, Op::AddPlacement { id, clip: p.clip, start: span.start, offset: span.offset, length: span.length })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::sat_time::Ticks;

    fn apply_all(doc: &Document, ops: Vec<Op>) -> Document {
        let mut d = doc.clone();
        for op in ops {
            apply(&mut d, op).unwrap();
        }
        d
    }

    /// The demo with one drum clip alone in the first scene.
    fn set() -> (Document, ColKey, SceneId, ClipId) {
        let demo = crate::demo::demo();
        let track = demo.doc.clips[&demo.selected].track;
        let k = ColKey::Track(track);
        let scenes: Vec<SceneId> = demo.doc.scenes.iter().map(|s| s.id).collect();
        let mut ops: Vec<Op> = scenes.iter().map(|s| k.set_slot(*s, None)).collect();
        ops.push(k.set_slot(scenes[0], Some(demo.selected)));
        (apply_all(&demo.doc, ops), k, scenes[0], demo.selected)
    }

    #[test]
    fn a_linked_copy_is_the_same_clip_and_a_plain_one_is_not() {
        let (doc, k, scene, clip) = set();
        let second = doc.scenes[1].id;
        let (c, ops) = duplicate_slot(&doc, &k, scene, true).unwrap();
        let linked = apply_all(&doc, ops);
        assert_eq!((c, k.slot(&linked, second)), (clip, Some(clip)));
        assert_eq!(slots_of(&linked, clip), 2);
        let (c, ops) = duplicate_slot(&doc, &k, scene, false).unwrap();
        let plain = apply_all(&doc, ops);
        assert_ne!(c, clip);
        assert_eq!(k.slot(&plain, second), Some(c));
        assert_eq!(plain.clips[&c].name, plain.clips[&clip].name);
        // with every later slot taken, a scene is added
        let mut full = doc.clone();
        for _ in 0..doc.scenes.len() {
            let ops = duplicate_slot(&full, &k, scene, true).unwrap().1;
            full = apply_all(&full, ops);
        }
        assert_eq!(full.scenes.len(), doc.scenes.len() + 1);
    }

    #[test]
    fn every_clip_of_the_demo_can_be_brought_back() {
        let doc = crate::demo::demo().doc;
        for id in doc.clips.keys() {
            let gone = apply_all(&doc, vec![Op::RemoveClip { id: *id }]);
            let back = apply_all(&gone, bring_back(&doc, *id, &gone));
            assert_eq!(back.clips, doc.clips);
            assert_eq!(back.patterns, doc.patterns);
        }
    }

    #[test]
    fn making_a_slot_unique_leaves_the_other_copies_alone() {
        let (doc, k, scene, clip) = set();
        let second = doc.scenes[1].id;
        let doc = apply_all(&doc, duplicate_slot(&doc, &k, scene, true).unwrap().1);
        let (own, ops) = unique_slot(&doc, &k, second).unwrap();
        let doc = apply_all(&doc, ops);
        assert_eq!((k.slot(&doc, scene), k.slot(&doc, second)), (Some(clip), Some(own)));
        assert!(unique_slot(&doc, &k, second).is_none(), "it is alone now");
    }

    #[test]
    fn placements_made_unique_keep_their_places() {
        let (doc, k, scene, clip) = set();
        let doc = apply_all(&doc, vec![k.set_slot(scene, None)]);
        let old: Vec<PlacementId> = doc.placements.values().filter(|p| p.clip == clip).map(|p| p.id).collect();
        let mut doc = apply_all(&doc, old.into_iter().map(|id| Op::RemovePlacement { id }).collect());
        let bar = Ticks::quarters(4);
        let first = PlacementId::new();
        let far = Ticks(bar.0 * 500);
        let add = Op::AddPlacement { id: first, clip, start: far, offset: Ticks::ZERO, length: bar };
        doc = apply_all(&doc, vec![add]);
        let (second, op) =
            linked_placement(&doc.placements[&first], Span { start: far + bar, offset: Ticks::ZERO, length: bar });
        doc = apply_all(&doc, vec![op]);
        assert_eq!(uses(&doc, clip), 2);
        let both: BTreeSet<PlacementId> = [first, second].into();
        let own = apply_all(&doc, unique_placements(&doc, &both));
        let (a, b) = (own.placements[&first], own.placements[&second]);
        assert_ne!(a.clip, b.clip);
        assert!(a.clip == clip || b.clip == clip, "one keeps the clip");
        assert_eq!((a.start, b.start), (far, far + bar));
        assert!(unique_placements(&own, &both).is_empty());
    }
}
