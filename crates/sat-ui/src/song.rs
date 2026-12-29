//! Whole-song edits in the arrange view: song sections (arranger markers)
//! and time edits that move everything after a point, on every track at
//! once: clips, automation (tempo included), sections, the loop and time
//! signature changes. Pure functions from a document to ops.

use std::collections::BTreeSet;

use im::Vector;
use sat_doc::sat_time::{MeterChange, PPQ, Ticks, TimeSig};
use sat_doc::{Breakpoint, Color, Curve, Document, LoopRange, Op, PlacementId, SceneId, Section, SectionId, TrackId};

use crate::arrange_edit::{self as ae, Batch, Span};

/// The names new sections get, in order (then numbered).
pub const NAMES: [&str; 6] = ["intro", "verse", "chorus", "verse", "bridge", "outro"];

/// The name for the `n`th section (from zero).
pub fn default_name(n: usize) -> String {
    NAMES.get(n).map_or_else(|| format!("section {}", n + 1), |s| s.to_string())
}

/// The section at `t`, if any.
pub fn section_at(doc: &Document, t: Ticks) -> Option<&Section> {
    doc.sections.iter().find(|s| s.start <= t && t < s.end())
}

/// The slowest and fastest tempo the top bar sets, in bpm.
pub const TEMPOS: (f32, f32) = (20.0, 400.0);

/// The tempo at `t` set to `bpm`: the tempo point in force there changes,
/// the rest of the song's tempo stays as it is.
pub fn set_tempo(doc: &Document, t: Ticks, bpm: f32) -> Op {
    let lane = doc.tempo_lane();
    let mut points = lane.points.clone();
    let i = points.iter().take_while(|p| p.tick <= t).count().saturating_sub(1);
    if let Some(p) = points.get_mut(i) {
        p.value = (bpm.clamp(TEMPOS.0, TEMPOS.1) * 100.0).round() / 100.0;
    }
    Op::SetLanePoints { id: lane.id, points }
}

/// The metres the top bar offers.
pub const METRES: [(u16, u16); 11] =
    [(2, 4), (3, 4), (4, 4), (5, 4), (6, 4), (7, 4), (5, 8), (6, 8), (7, 8), (9, 8), (12, 8)];

/// The metre at `t` set to `sig`: the change in force there gets it. Later
/// changes stay where they are, or move on to the next bar line when the
/// new bars no longer meet them.
pub fn set_metre(doc: &Document, t: Ticks, sig: TimeSig) -> Op {
    let i = doc.meter.iter().take_while(|m| m.tick <= t).count().saturating_sub(1);
    let mut out: Vec<MeterChange> = Vec::new();
    for (k, m) in doc.meter.iter().enumerate() {
        let mut m = *m;
        if k == i {
            m.sig = sig;
        }
        if let Some(prev) = out.last() {
            let bar = prev.sig.bar_len().0;
            let bars = (m.tick.0 - prev.tick.0 + bar - 1).div_euclid(bar).max(1);
            m.tick = Ticks(prev.tick.0 + bars * bar);
        }
        out.push(m);
    }
    Op::SetMeter { changes: out.into() }
}

/// The snap that means "a bar": it follows the metre, whatever its bars hold.
pub const BAR_SNAP: Ticks = Ticks(PPQ * 4);

/// The bar line at or before `t`, and the length of the bar it starts.
pub fn bar_at(doc: &Document, t: Ticks) -> (Ticks, Ticks) {
    let Ok(m) = doc.meter_map() else {
        return (Ticks(t.0.div_euclid(BAR_SNAP.0) * BAR_SNAP.0), BAR_SNAP);
    };
    let start = m.bar_start(m.bar_beat(t).bar);
    (start, m.sig_at(t).bar_len())
}

/// How long one step of `snap` is at `t`; a sixteenth when off.
pub fn snap_len(doc: &Document, t: Ticks, snap: Option<Ticks>) -> Ticks {
    match snap {
        Some(BAR_SNAP) => bar_at(doc, t).1,
        s => ae::min_len(s),
    }
}

/// The grid line of `snap` at or before `t` (`t` itself when off).
pub fn snap_floor(doc: &Document, t: Ticks, snap: Option<Ticks>) -> Ticks {
    match snap {
        Some(BAR_SNAP) => bar_at(doc, t).0,
        Some(s) if s.0 > 0 => Ticks(t.0.div_euclid(s.0) * s.0),
        _ => t,
    }
}

/// The grid line of `snap` nearest `t` (`t` itself when off).
pub fn snap_round(doc: &Document, t: Ticks, snap: Option<Ticks>) -> Ticks {
    match snap {
        Some(BAR_SNAP) => {
            let (start, len) = bar_at(doc, t);
            if (t - start).0 * 2 >= len.0 { start + len } else { start }
        }
        _ => ae::snap_round(t, snap),
    }
}

/// Every clip track.
fn all_tracks(doc: &Document) -> BTreeSet<TrackId> {
    ae::clip_tracks(doc).into_iter().collect()
}

/// A lane's value at `t`, shaped like the engine shapes it (hold, linear or
/// bent), held flat before the first point and after the last.
pub fn lane_value(points: &Vector<Breakpoint>, t: Ticks) -> Option<f32> {
    let first = points.front()?;
    if t <= first.tick {
        return Some(first.value);
    }
    let i = points.iter().take_while(|p| p.tick <= t).count() - 1;
    let a = points[i];
    let Some(b) = points.get(i + 1) else { return Some(a.value) };
    let x = ((t - a.tick).0 as f32 / (b.tick - a.tick).0.max(1) as f32).clamp(0.0, 1.0);
    let y = match a.curve {
        Curve::Hold => 0.0,
        Curve::Linear => x,
        Curve::Bend(k) => x.powf(2f32.powf(3.0 * k.clamp(-1.0, 1.0))),
    };
    Some(a.value + (b.value - a.value) * y)
}

/// Ops that give every lane the points `f` makes of its current ones (for
/// lanes whose points change).
fn map_lanes(doc: &Document, mut f: impl FnMut(&Vector<Breakpoint>) -> Vector<Breakpoint>) -> Vec<Op> {
    doc.lanes
        .values()
        .filter_map(|l| {
            let after = f(&l.points);
            (after != l.points).then(|| Op::SetLanePoints { id: l.id, points: after })
        })
        .collect()
}

/// Ops that open `len` of silence at `at`: clips across it are split, and
/// everything at or after it moves later. A section or loop across it grows.
pub fn insert_time(doc: &Document, at: Ticks, len: Ticks) -> Vec<Op> {
    if len.0 <= 0 {
        return Vec::new();
    }
    let mut b = Batch::new(doc);
    for p in doc.placements.values() {
        if let Some((_, ops)) = ae::split_ops(b.doc(), p, at) {
            b.push(ops);
        }
    }
    let moves: Vec<Op> = b
        .doc()
        .placements
        .values()
        .filter(|p| p.start >= at)
        .map(|p| Span { start: p.start + len, ..Span::of(p) }.op(p.id))
        .collect();
    b.push(moves);
    let lanes = map_lanes(b.doc(), |pts| {
        let Some(v) = lane_value(pts, at) else { return pts.clone() };
        if !pts.iter().any(|p| p.tick >= at) {
            return pts.clone();
        }
        let mut out: Vector<Breakpoint> =
            pts.iter().map(|p| if p.tick >= at { Breakpoint { tick: p.tick + len, ..*p } } else { *p }).collect();
        // the value at `at` holds through the gap, and after it a step
        // stays a step
        let step = pts.iter().rfind(|p| p.tick < at).is_some_and(|p| p.curve == Curve::Hold);
        let curve = if step { Curve::Hold } else { Curve::Linear };
        for t in [at, at + len] {
            if !out.iter().any(|p| p.tick == t) {
                out.push_back(Breakpoint { tick: t, value: v, curve });
            }
        }
        out.sort_by(|x, y| x.tick.cmp(&y.tick));
        out
    });
    b.push(lanes);
    let sections = b
        .doc()
        .sections
        .iter()
        .map(|s| match () {
            _ if s.start >= at => Section { start: s.start + len, ..s.clone() },
            _ if s.end() > at => Section { length: s.length + len, ..s.clone() },
            _ => s.clone(),
        })
        .collect();
    b.push(vec![Op::SetSections { sections }]);
    let lr = b.doc().loop_range;
    let range = match () {
        _ if lr.start >= at => LoopRange { start: lr.start + len, end: lr.end + len, ..lr },
        _ if lr.end > at => LoopRange { end: lr.end + len, ..lr },
        _ => lr,
    };
    if range != lr {
        b.push(vec![Op::SetLoop { range }]);
    }
    let meter: Vector<_> = b
        .doc()
        .meter
        .iter()
        .map(|m| {
            if m.tick >= at && m.tick > Ticks::ZERO {
                sat_doc::sat_time::MeterChange { tick: m.tick + len, ..*m }
            } else {
                *m
            }
        })
        .collect();
    if meter != b.doc().meter {
        // only works when the gap is whole bars; otherwise the signatures stay
        b.push(vec![Op::SetMeter { changes: meter }]);
    }
    b.ops
}

/// Ops that cut `a`..`b` out of the song: what plays there goes, and
/// everything after moves earlier to close the gap.
pub fn delete_time(doc: &Document, a: Ticks, b: Ticks) -> Vec<Op> {
    if b <= a {
        return Vec::new();
    }
    let len = b - a;
    let mut batch = Batch::new(doc);
    batch.push(ae::clear_range(doc, &all_tracks(doc), a, b));
    let moves: Vec<Op> = batch
        .doc()
        .placements
        .values()
        .filter(|p| p.start >= b)
        .map(|p| Span { start: p.start - len, ..Span::of(p) }.op(p.id))
        .collect();
    batch.push(moves);
    let lanes = map_lanes(batch.doc(), |pts| {
        if !pts.iter().any(|p| p.tick >= a) {
            return pts.clone();
        }
        let after = lane_value(pts, b);
        let mut out: Vector<Breakpoint> = pts
            .iter()
            .filter(|p| p.tick < a || p.tick >= b)
            .map(|p| if p.tick >= b { Breakpoint { tick: p.tick - len, ..*p } } else { *p })
            .collect();
        // the lane lands at the cut where it was at the end of the range
        if let Some(v) = after
            && !out.iter().any(|p| p.tick == a)
        {
            out.push_back(Breakpoint { tick: a, value: v, curve: Curve::Linear });
            out.sort_by(|x, y| x.tick.cmp(&y.tick));
        }
        out
    });
    batch.push(lanes);
    let sections = batch
        .doc()
        .sections
        .iter()
        .filter_map(|s| {
            let (s0, s1) = (cut(s.start, a, b), cut(s.end(), a, b));
            (s1 > s0).then(|| Section { start: s0, length: s1 - s0, ..s.clone() })
        })
        .collect();
    batch.push(vec![Op::SetSections { sections }]);
    let lr = batch.doc().loop_range;
    let (l0, l1) = (cut(lr.start, a, b), cut(lr.end, a, b));
    if l1 > l0 && (l0, l1) != (lr.start, lr.end) {
        batch.push(vec![Op::SetLoop { range: LoopRange { start: l0, end: l1, ..lr } }]);
    }
    let meter: Vector<_> = batch
        .doc()
        .meter
        .iter()
        .filter(|m| m.tick == Ticks::ZERO || m.tick < a || m.tick >= b)
        .map(|m| if m.tick >= b { sat_doc::sat_time::MeterChange { tick: m.tick - len, ..*m } } else { *m })
        .collect();
    if meter != batch.doc().meter {
        batch.push(vec![Op::SetMeter { changes: meter }]);
    }
    batch.ops
}

/// Where `t` lands once `a`..`b` is cut out.
fn cut(t: Ticks, a: Ticks, b: Ticks) -> Ticks {
    if t <= a {
        t
    } else if t >= b {
        t - (b - a)
    } else {
        a
    }
}

/// Ops that copy everything in `a`..`b` to `to`, on every track and every
/// automation lane (replacing the lanes' points in the target range). The
/// target should be empty: [`duplicate_time`] opens room first.
pub fn copy_time(doc: &Document, a: Ticks, b: Ticks, to: Ticks) -> Vec<Op> {
    let len = b - a;
    let mut batch = Batch::new(doc);
    batch.push(ae::copy_range(doc, &all_tracks(doc), a, b, to).1);
    let lanes = map_lanes(batch.doc(), |pts| {
        if pts.is_empty() {
            return pts.clone();
        }
        let (va, vb, after) = (lane_value(pts, a), lane_value(pts, b), lane_value(pts, to + len));
        let mut out: Vector<Breakpoint> = pts.iter().filter(|p| p.tick < to || p.tick > to + len).copied().collect();
        out.extend(
            pts.iter().filter(|p| p.tick >= a && p.tick < b).map(|p| Breakpoint { tick: p.tick - a + to, ..*p }),
        );
        // the copy starts and ends where the original did, then the lane picks up after it
        let end = to + len - Ticks(1);
        for (t, v) in [(to, va), (end, vb), (to + len, after)] {
            if let Some(v) = v
                && !out.iter().any(|p| p.tick == t)
            {
                out.push_back(Breakpoint { tick: t, value: v, curve: Curve::Linear });
            }
        }
        out.sort_by(|x, y| x.tick.cmp(&y.tick));
        out
    });
    batch.push(lanes);
    batch.ops
}

/// Ops that repeat `a`..`b` right after itself, moving the rest of the song
/// later to make room (Ableton's duplicate time).
pub fn duplicate_time(doc: &Document, a: Ticks, b: Ticks) -> Vec<Op> {
    let mut batch = Batch::new(doc);
    batch.push(insert_time(doc, b, b - a));
    let ops = copy_time(batch.doc(), a, b, b);
    batch.push(ops);
    batch.ops
}

/// Ops that add a section at `at` (snapped to a bar by the caller) up to
/// the next section, or `len` long if that is nearer; `None` when `at` is
/// inside a section. Its id and the ops.
pub fn add_section(doc: &Document, at: Ticks, len: Ticks) -> Option<(SectionId, Vec<Op>)> {
    if section_at(doc, at).is_some() {
        return None;
    }
    let next = doc.sections.iter().map(|s| s.start).filter(|s| *s > at).min();
    let end = next.map_or(at + len, |n| n.min(at + len));
    let id = SectionId::new();
    let n = doc.sections.iter().filter(|s| s.start < at).count();
    let mut sections = doc.sections.clone();
    sections.push_back(Section { id, name: default_name(n), start: at, length: end - at, color: Color(n as u8 % 8) });
    Some((id, vec![Op::SetSections { sections }]))
}

/// Sections with `id`'s replaced by `f` of it.
fn with_section(doc: &Document, id: SectionId, f: impl FnOnce(&Section) -> Option<Section>) -> Option<Vec<Op>> {
    let s = doc.sections.iter().find(|s| s.id == id)?;
    let mut sections: Vector<Section> = doc.sections.iter().filter(|x| x.id != id).cloned().collect();
    sections.extend(f(s));
    Some(vec![Op::SetSections { sections }])
}

/// Ops that rename a section.
pub fn rename_section(doc: &Document, id: SectionId, name: &str) -> Option<Vec<Op>> {
    with_section(doc, id, |s| Some(Section { name: name.trim().to_string(), ..s.clone() }))
}

/// Ops that remove a section's marker, leaving the music.
pub fn remove_section(doc: &Document, id: SectionId) -> Option<Vec<Op>> {
    with_section(doc, id, |_| None)
}

/// Ops that move a section's end to `end` (kept after its start, and before
/// the next section). The music stays.
pub fn resize_section(doc: &Document, id: SectionId, end: Ticks) -> Option<Vec<Op>> {
    let s = doc.sections.iter().find(|s| s.id == id)?;
    let next = doc.sections.iter().map(|x| x.start).filter(|x| *x > s.start).min();
    let end = end.max(s.start + Ticks(PPQ)).min(next.unwrap_or(Ticks(i64::MAX)));
    with_section(doc, id, |s| Some(Section { length: end - s.start, ..s.clone() }))
}

/// Ops that delete a section and its music, closing the gap.
pub fn delete_section(doc: &Document, id: SectionId) -> Option<Vec<Op>> {
    let s = doc.sections.iter().find(|s| s.id == id)?;
    Some(delete_time(doc, s.start, s.end()))
}

/// Ops that duplicate a section and its music right after it (the rest of
/// the song moves later); the copy's id and the ops.
pub fn duplicate_section(doc: &Document, id: SectionId) -> Option<(SectionId, Vec<Op>)> {
    let s = doc.sections.iter().find(|s| s.id == id)?.clone();
    let mut batch = Batch::new(doc);
    batch.push(duplicate_time(doc, s.start, s.end()));
    // insert_time grew the section over its copy: give the copy its own marker
    let copy = SectionId::new();
    let mut sections: Vector<Section> = batch.doc().sections.iter().filter(|x| x.id != id).cloned().collect();
    sections.push_back(s.clone());
    sections.push_back(Section { id: copy, start: s.end(), ..s.clone() });
    batch.push(vec![Op::SetSections { sections }]);
    Some((copy, batch.ops))
}

/// Ops that move a section and its music to start at `to` (a section
/// boundary or bar line outside the section), closing the gap it leaves
/// and opening room where it lands.
pub fn move_section(doc: &Document, id: SectionId, to: Ticks) -> Option<Vec<Op>> {
    let s = doc.sections.iter().find(|s| s.id == id)?.clone();
    if to >= s.start && to <= s.end() {
        return None;
    }
    let len = s.length;
    let mut batch = Batch::new(doc);
    batch.push(insert_time(doc, to, len));
    let from = if to <= s.start { s.start + len } else { s.start };
    let ops = copy_time(batch.doc(), from, from + len, to);
    batch.push(ops);
    let ops = delete_time(batch.doc(), from, from + len);
    batch.push(ops);
    // the marker goes with the music
    let landed = if to <= s.start { to } else { to - len };
    let mut sections: Vector<Section> = batch.doc().sections.iter().filter(|x| x.id != id).cloned().collect();
    sections.push_back(Section { start: landed, ..s });
    batch.push(vec![Op::SetSections { sections }]);
    Some(batch.ops)
}

/// Where a section (`moving`, or a new one) dropped at `t` lands: the
/// section boundary nearest it, or the bar line when no boundary is within
/// half a bar. Never inside another section, and never past the end of the
/// song, so that nothing leaves a hole.
pub fn landing(doc: &Document, t: Ticks, moving: Option<SectionId>) -> Option<Ticks> {
    let t = t.max(Ticks::ZERO);
    let bar = bar_at(doc, t).1.0;
    let own = moving.and_then(|id| doc.sections.iter().find(|s| s.id == id));
    let edges: Vec<Ticks> = doc.sections.iter().flat_map(|x| [x.start, x.end()]).collect();
    let mut options = edges.clone();
    options.push(snap_round(doc, t, Some(BAR_SNAP)));
    if own.is_none() {
        let end = end_of(doc);
        options.push(end);
        options.retain(|o| *o <= end);
    }
    options
        .into_iter()
        .filter(|o| own.is_none_or(|s| *o < s.start || *o > s.end()))
        .filter(|o| doc.sections.iter().all(|x| *o <= x.start || *o >= x.end()))
        .min_by_key(|o| {
            let d = (o.0 - t.0).abs();
            if edges.contains(o) && d < bar / 2 { d - bar } else { d }
        })
}

/// The bar line the song's clips and sections have ended by.
fn end_of(doc: &Document) -> Ticks {
    let clips = doc.placements.values().map(|p| p.start + p.length);
    let end = clips.chain(doc.sections.iter().map(|s| s.end())).max().unwrap_or(Ticks::ZERO);
    let (start, bar) = bar_at(doc, end);
    if start == end { end } else { start + bar }
}

/// How long a scene is in the song: its longest clip, over and over, for
/// eight bars or the first time around past them.
pub fn scene_len(doc: &Document, scene: SceneId, at: Ticks) -> Ticks {
    let bar = bar_at(doc, at).1.0.max(1);
    let longest = scene_clips(doc, scene).iter().map(|c| c.length.0).max().unwrap_or(bar);
    // whole bars, whatever the clips are
    let round = ((longest + bar - 1) / bar).max(1);
    Ticks(bar * round * ((8 + round - 1) / round))
}

/// The clips of a scene: its tracks', and those of automation lanes the
/// arrangement has.
fn scene_clips(doc: &Document, scene: SceneId) -> Vec<&sat_doc::Clip> {
    let notes = doc.slots.iter().filter(|((s, _), _)| *s == scene).map(|(_, c)| *c);
    let lanes = doc
        .auto_slots
        .iter()
        .filter(|((s, x), _)| *s == scene && crate::automation::lane_of(doc, x).is_some())
        .map(|(_, c)| *c);
    notes.chain(lanes).filter_map(|c| doc.clips.get(&c)).collect()
}

/// Ops that write a scene into the song at `at` (see [`landing`]) as a
/// section with its name: every clip of it plays for the section's length,
/// and what was there moves later. The section and the ops, or `None` for a
/// scene without clips.
pub fn place_scene(doc: &Document, scene: SceneId, at: Ticks) -> Option<(SectionId, Vec<Op>)> {
    let i = doc.scenes.iter().position(|s| s.id == scene)?;
    let name = doc.scenes[i].name.clone();
    let clips = scene_clips(doc, scene);
    if clips.is_empty() {
        return None;
    }
    let len = scene_len(doc, scene, at);
    let mut b = Batch::new(doc);
    // the first of a song moves nothing along, the loop least of all
    if !doc.placements.is_empty() || !doc.sections.is_empty() {
        b.push(insert_time(doc, at, len));
    }
    let ops = clips.iter().map(|c| Op::AddPlacement {
        id: PlacementId::new(),
        clip: c.id,
        start: at,
        offset: Ticks::ZERO,
        length: if c.looped { len } else { c.length.min(len) },
    });
    b.push(ops.collect());
    // the same scene again looks the same
    let color = doc.sections.iter().find(|s| s.name == name).map_or(Color((i % 8) as u8), |s| s.color);
    let id = SectionId::new();
    let mut sections = b.doc().sections.clone();
    sections.push_back(Section { id, name, start: at, length: len, color });
    b.push(vec![Op::SetSections { sections }]);
    Some((id, b.ops))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: i64 = PPQ * 4;

    fn apply(doc: &Document, ops: Vec<Op>) -> Document {
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("t", ops).unwrap();
        h.doc().clone()
    }

    fn ends(doc: &Document) -> Vec<(Ticks, Ticks)> {
        let mut v: Vec<_> = doc.placements.values().map(|p| (p.start, p.start + p.length)).collect();
        v.sort();
        v
    }

    #[test]
    fn setting_the_tempo_changes_the_point_in_force() {
        let mut h = sat_doc::History::new(Document::new(1), 10);
        let id = h.doc().tempo_lane;
        let at = |t: i64, v: f32| Breakpoint { tick: Ticks(t), value: v, curve: Curve::Hold };
        let points = Vector::from(vec![at(0, 100.0), at(PPQ * 16, 140.0)]);
        h.apply("tempo", vec![Op::SetLanePoints { id, points }]).unwrap();
        let op = set_tempo(h.doc(), Ticks(PPQ), 96.004);
        h.apply("tempo", vec![op]).unwrap();
        let map = h.doc().tempo_map().unwrap();
        assert!((map.bpm_at(Ticks(PPQ)) - 96.0).abs() < 1e-3);
        assert!((map.bpm_at(Ticks(PPQ * 20)) - 140.0).abs() < 1e-3);
        let op = set_tempo(h.doc(), Ticks(PPQ * 20), 9000.0);
        h.apply("tempo", vec![op]).unwrap();
        assert_eq!(h.doc().tempo_map().unwrap().bpm_at(Ticks(PPQ * 20)) as f32, TEMPOS.1);
    }

    #[test]
    fn the_metre_changes_and_the_grid_follows_it() {
        let mut h = sat_doc::History::new(Document::new(1), 10);
        let sig = |num, den| TimeSig { num, den };
        let change = |t: i64, sig| MeterChange { tick: Ticks(t), sig };
        let later = Vector::from(vec![change(0, sig(4, 4)), change(BAR * 4, sig(7, 8))]);
        h.apply("metre", vec![Op::SetMeter { changes: later }]).unwrap();
        // 16 beats do not divide into bars of three: the later change moves on
        let op = set_metre(h.doc(), Ticks(PPQ), sig(3, 4));
        h.apply("metre", vec![op]).unwrap();
        let d = h.doc();
        assert_eq!(d.meter[0], change(0, sig(3, 4)));
        assert_eq!(d.meter[1], change(PPQ * 18, sig(7, 8)));
        assert_eq!(bar_at(d, Ticks(PPQ * 4)), (Ticks(PPQ * 3), Ticks(PPQ * 3)));
        assert_eq!(snap_round(d, Ticks(PPQ * 5), Some(BAR_SNAP)), Ticks(PPQ * 6));
        assert_eq!(snap_floor(d, Ticks(PPQ * 5), Some(BAR_SNAP)), Ticks(PPQ * 3));
        assert_eq!(snap_round(d, Ticks(PPQ * 5 + 3), Some(Ticks(PPQ))), Ticks(PPQ * 5));
        assert_eq!(snap_len(d, Ticks(PPQ * 20), Some(BAR_SNAP)), Ticks(PPQ * 7 / 2));
        assert_eq!(snap_round(d, Ticks(PPQ * 5 + 3), None), Ticks(PPQ * 5 + 3));
        // every metre offered is one the document takes
        for (num, den) in METRES {
            let op = set_metre(h.doc(), Ticks::ZERO, sig(num, den));
            h.apply("metre", vec![op]).unwrap();
        }
    }

    #[test]
    fn the_demo_has_sections() {
        let doc = crate::fixture::fixture().doc;
        assert_eq!(doc.sections.len(), 3);
        assert_eq!(section_at(&doc, Ticks(BAR * 5)).unwrap().name, "verse");
    }

    #[test]
    fn inserting_time_moves_everything_after_and_splits_across() {
        let doc = crate::fixture::fixture().doc;
        let at = Ticks(BAR * 6);
        let len = Ticks(BAR * 2);
        let d = apply(&doc, insert_time(&doc, at, len));
        // nothing plays in the gap
        assert!(d.placements.values().all(|p| p.start >= at + len || p.start + p.length <= at));
        assert_eq!(d.sections[1].length, Ticks(BAR * 10), "the verse grew");
        assert_eq!(d.sections[2].start, Ticks(BAR * 14));
        assert_eq!(d.loop_range.end, Ticks(BAR * 14));
        let tempo = d.tempo_lane();
        let ticks: Vec<_> = tempo.points.iter().map(|p| p.tick).collect();
        assert!(ticks.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_step_in_a_lane_stays_a_step_after_inserted_time() {
        let point = |t: i64, value, curve| Breakpoint { tick: Ticks(BAR * t), value, curve };
        let mut doc = Document::new(1);
        let id = doc.tempo_lane;
        let points = Vector::from(vec![point(0, 100.0, Curve::Hold), point(8, 140.0, Curve::Linear)]);
        sat_doc::apply(&mut doc, Op::SetLanePoints { id, points }).unwrap();
        let d = apply(&doc, insert_time(&doc, Ticks(BAR * 4), Ticks(BAR * 2)));
        let at = |t: i64| lane_value(&d.tempo_lane().points, Ticks(BAR * t));
        assert_eq!([at(5), at(9), at(10)], [Some(100.0), Some(100.0), Some(140.0)]);
    }

    #[test]
    fn deleting_time_undoes_inserting_it() {
        let doc = crate::fixture::fixture().doc;
        let (at, len) = (Ticks(BAR * 6), Ticks(BAR * 2));
        let d = apply(&doc, insert_time(&doc, at, len));
        let back = apply(&d, delete_time(&d, at, at + len));
        // the same spans play (split clips stay split, end to end)
        let mut merged: Vec<(Ticks, Ticks)> = Vec::new();
        let mut want = ends(&doc);
        want.sort();
        for (a, b) in ends(&back) {
            match merged.iter_mut().find(|(_, e)| *e == a && want.iter().all(|(x, _)| *x != a)) {
                Some(m) => m.1 = b,
                None => merged.push((a, b)),
            }
        }
        merged.sort();
        assert_eq!(merged, want);
        assert_eq!(back.sections, doc.sections);
        assert_eq!(back.loop_range, doc.loop_range);
    }

    #[test]
    fn duplicating_a_section_repeats_its_music_and_pushes_the_rest_later() {
        let doc = crate::fixture::fixture().doc;
        let verse = doc.sections[1].clone();
        let (copy, ops) = duplicate_section(&doc, verse.id).unwrap();
        let d = apply(&doc, ops);
        let c = d.sections.iter().find(|s| s.id == copy).unwrap();
        assert_eq!((c.start, c.length, c.name.as_str()), (verse.end(), verse.length, "verse"));
        assert_eq!(d.sections.iter().find(|s| s.name == "break").unwrap().start, Ticks(BAR * 20));
        let count = |d: &Document, a: Ticks, b: Ticks| {
            d.placements.values().filter(|p| p.start < b && p.start + p.length > a).count()
        };
        // everything that played in the verse plays in the copy (cropped to it)
        let inside = |d: &Document, a: Ticks, b: Ticks| {
            d.placements.values().filter(|p| p.start >= a && p.start + p.length <= b).count()
        };
        assert_eq!(inside(&d, c.start, c.end()), count(&doc, verse.start, verse.end()));
    }

    #[test]
    fn deleting_a_section_closes_the_gap() {
        let doc = crate::fixture::fixture().doc;
        let verse = doc.sections[1].clone();
        let d = apply(&doc, delete_section(&doc, verse.id).unwrap());
        assert_eq!(d.sections.len(), 2);
        assert_eq!(d.sections[1].start, Ticks(BAR * 4));
        assert!(d.placements.values().all(|p| p.start < Ticks(BAR * 8)));
    }

    #[test]
    fn moving_a_section_swaps_it_with_its_neighbour() {
        let doc = crate::fixture::fixture().doc;
        let intro = doc.sections[0].clone();
        let ops = move_section(&doc, intro.id, doc.sections[1].end()).unwrap();
        let d = apply(&doc, ops);
        let names: Vec<_> = d.sections.iter().map(|s| (s.name.as_str(), s.start.0 / BAR)).collect();
        assert_eq!(names, vec![("verse", 0), ("intro", 8), ("break", 12)]);
        // the intro's drums (the first clip in the song) now start at bar 9
        let first = doc.placements.values().min_by_key(|p| p.start).unwrap();
        let name = &doc.clips[&first.clip].name;
        assert!(
            d.placements
                .values()
                .any(|p| p.start == Ticks(BAR * 8) && d.clips[&p.clip].name.starts_with(name.as_str()))
        );
    }

    #[test]
    fn sections_cannot_overlap() {
        let doc = crate::fixture::fixture().doc;
        assert!(add_section(&doc, Ticks(BAR * 5), Ticks(BAR * 4)).is_none());
        let (_, ops) = add_section(&doc, Ticks(BAR * 16), Ticks(BAR * 8)).unwrap();
        let d = apply(&doc, ops);
        assert_eq!(d.sections[3].name, "verse");
        let mut bad = d.sections.clone();
        bad[0].length = Ticks(BAR * 6);
        assert!(sat_doc::History::new(d, 1).apply("x", vec![Op::SetSections { sections: bad }]).is_err());
    }

    #[test]
    fn a_song_from_scenes() {
        use sat_doc::{ClipId, Op, SceneId};
        let mut h = sat_doc::History::new(Document::new(1), 50);
        let [(a, ta), (b, tb)] = [Op::add_track("a", None, 0), Op::add_track("b", None, 1)];
        let [long, short, once] = [ClipId::new(), ClipId::new(), ClipId::new()];
        let clip = |id, track, bars: i64, looped| Op::AddClip {
            id,
            track,
            name: "c".into(),
            color: Color(0),
            length: Ticks(BAR * bars),
            looped,
            seed: 0,
        };
        let [verse, drop, none] = [SceneId::new(), SceneId::new(), SceneId::new()];
        let scene = |id, name: &str, index| Op::AddScene { id, name: name.into(), index };
        let slot = |scene, track, clip| Op::SetSlot { scene, track, clip: Some(clip) };
        h.apply("t", [ta, tb, clip(long, a, 4, true), clip(short, b, 1, true), clip(once, b, 2, false)]).unwrap();
        h.apply("s", [scene(verse, "verse", 0), scene(drop, "drop", 1), scene(none, "none", 2)]).unwrap();
        h.apply("c", [slot(verse, a, long), slot(verse, b, short), slot(drop, b, once)]).unwrap();
        let put = |h: &mut sat_doc::History, s, t| {
            let at = landing(h.doc(), Ticks(t), None).unwrap();
            let (_, ops) = place_scene(h.doc(), s, at).unwrap();
            h.apply("place", ops).unwrap();
        };
        let form = |h: &sat_doc::History| {
            let mut v: Vec<_> =
                h.doc().sections.iter().map(|s| (s.start.0 / BAR, s.length.0 / BAR, s.name.clone())).collect();
            v.sort();
            v.into_iter().map(|(at, len, n)| format!("{at}+{len} {n}")).collect::<Vec<_>>()
        };
        // the first starts the song wherever it is dropped, the next follows it
        put(&mut h, verse, BAR * 30);
        put(&mut h, drop, BAR * 90);
        assert_eq!(form(&h), ["0+8 verse", "8+8 drop"]);
        // dropped between two, it goes there and the rest moves on
        put(&mut h, verse, BAR * 7);
        assert_eq!(form(&h), ["0+8 verse", "8+8 verse", "16+8 drop"]);
        assert_eq!(
            ends(h.doc()),
            [(0, 8), (0, 8), (8, 16), (8, 16), (16, 18)].map(|(a, b)| (Ticks(BAR * a), Ticks(BAR * b))),
            "loops fill the section, a one-shot plays once"
        );
        let colors: Vec<_> = h.doc().sections.iter().filter(|s| s.name == "verse").map(|s| s.color).collect();
        assert_eq!(colors[0], colors[1]);
        assert!(place_scene(h.doc(), none, Ticks::ZERO).is_none());
        // a scene of three bars comes around whole
        let props = sat_doc::ClipProps { length: Some(Ticks(BAR * 3)), ..Default::default() };
        h.apply("l", [Op::UpdateClip { id: long, props }]).unwrap();
        assert_eq!(scene_len(h.doc(), verse, Ticks::ZERO), Ticks(BAR * 9));
    }
}
