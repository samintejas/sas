//! Every clip has a home: a slot in the launcher or a place in the
//! arrangement. A clip whose last copy goes is deleted with it (undo brings
//! both back), and a clip that turns up without a home gets a slot.

use std::collections::BTreeSet;

use sat_doc::*;

use crate::session::ColKey;

/// The clips that sit in a slot or play in the arrangement.
pub fn housed(doc: &Document) -> BTreeSet<ClipId> {
    let placed = doc.placements.values().map(|p| p.clip);
    placed.chain(doc.slots.values().copied()).chain(doc.auto_slots.values().copied()).collect()
}

/// Whether `op` can leave a clip without a home.
fn moves_out(op: &Op) -> bool {
    matches!(
        op,
        Op::AddClip { .. }
            | Op::DuplicateClip { .. }
            | Op::SetClipAuto { .. }
            | Op::RemovePlacement { .. }
            | Op::RemoveScene { .. }
            | Op::SetSlot { .. }
            | Op::SetAutoSlot { .. }
            | Op::RemoveLane { .. }
    )
}

/// What has to follow `ops` for every clip to have a home: clips that lose
/// theirs are deleted, and new ones without any go into the launcher.
/// Nothing when `ops` do not apply.
pub fn settle(doc: &Document, ops: &[Op]) -> Vec<Op> {
    if !ops.iter().any(moves_out) {
        return Vec::new();
    }
    let mut after = doc.clone();
    for op in ops {
        if apply(&mut after, op.clone()).is_err() {
            return Vec::new();
        }
    }
    let (had, has) = (housed(doc), housed(&after));
    let (gone, new): (Vec<ClipId>, Vec<ClipId>) =
        after.clips.keys().filter(|c| !has.contains(c)).partition(|c| had.contains(c));
    let mut out: Vec<Op> = gone.into_iter().map(|id| Op::RemoveClip { id }).collect();
    out.extend(house(&after, new));
    out
}

/// Ops that put every clip of `doc` without a home into the launcher: how
/// projects from when unused clips were kept in a clip bank open.
pub fn house_all(doc: &Document) -> Vec<Op> {
    let has = housed(doc);
    house(doc, doc.clips.keys().filter(|c| !has.contains(c)).copied().collect())
}

/// The first scene with room in column `k`; a new one, and the op that adds
/// it, when there is none.
pub fn free_scene(doc: &Document, k: &ColKey) -> (SceneId, Option<Op>) {
    match doc.scenes.iter().find(|s| k.slot(doc, s.id).is_none()) {
        Some(s) => (s.id, None),
        None => {
            let (id, n) = (SceneId::new(), doc.scenes.len());
            (id, Some(Op::AddScene { id, name: format!("scene {}", n + 1), index: n }))
        }
    }
}

/// Ops that put `clips` into their columns' first empty slots, by name.
fn house(doc: &Document, clips: Vec<ClipId>) -> Vec<Op> {
    let mut clips: Vec<&Clip> = clips.iter().filter_map(|c| doc.clips.get(c)).collect();
    clips.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    let mut d = doc.clone();
    let mut out = Vec::new();
    for c in clips {
        let k = ColKey::of(c);
        let mut ops = Vec::new();
        // an automation clip's slots are its lane's
        if let Some(x) = c.auto.as_ref().filter(|x| crate::automation::lane_of(&d, x).is_none()) {
            ops.push(Op::AddLane { id: LaneId::new(), target: x.clone() });
        }
        let (scene, add) = free_scene(&d, &k);
        ops.extend(add);
        ops.push(k.set_slot(scene, Some(c.id)));
        for op in ops {
            if apply(&mut d, op.clone()).is_ok() {
                out.push(op);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(doc: &Document, ops: Vec<Op>) -> Document {
        let mut d = doc.clone();
        ops.into_iter().for_each(|op| {
            apply(&mut d, op).unwrap();
        });
        d
    }

    #[test]
    fn a_clip_goes_with_its_last_copy() {
        let demo = crate::demo::demo();
        let (doc, clip) = (demo.doc, demo.selected);
        let k = ColKey::of(&doc.clips[&clip]);
        let mut out: Vec<Op> =
            doc.placements.values().filter(|p| p.clip == clip).map(|p| Op::RemovePlacement { id: p.id }).collect();
        out.extend(doc.slots.iter().filter(|(_, c)| **c == clip).map(|((s, _), _)| k.set_slot(*s, None)));
        assert!(out.len() > 1);
        let last = out.pop().unwrap();
        assert!(settle(&doc, &out).is_empty(), "one copy is left");
        let one = after(&doc, out);
        assert_eq!(settle(&one, std::slice::from_ref(&last)), vec![Op::RemoveClip { id: clip }]);
        // edits that move no clips are not looked into
        assert!(settle(&one, &[Op::SetValue { target: ParamTarget::Gain(doc.master), value: 1.0 }]).is_empty());
    }

    #[test]
    fn clips_kept_in_the_old_bank_open_in_the_launcher() {
        let demo = crate::demo::demo();
        let mut doc = demo.doc;
        doc.placements.clear();
        doc.slots.clear();
        doc.auto_slots.clear();
        let scenes = doc.scenes.len();
        let d = after(&doc, house_all(&doc));
        assert_eq!(housed(&d).len(), doc.clips.len(), "none is lost");
        assert_eq!(d.clips, doc.clips);
        let most = doc.tracks.keys().map(|t| doc.clips_on(*t).filter(|c| !c.is_auto()).count()).max().unwrap();
        assert!(d.scenes.len() >= scenes.max(most));
        assert!(house_all(&d).is_empty());
    }
}
