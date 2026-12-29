//! Whole-song edits in the arrange view: song sections (arranger markers)
//! and time edits that move everything after a point, on every track at
//! once: clips, automation (tempo included), sections, the loop and time
//! signature changes. Pure functions from a document to ops.

use std::collections::BTreeSet;

use im::Vector;
use sat_doc::sat_time::{MeterChange, PPQ, Ticks, TimeSig};
use sat_doc::{Breakpoint, Color, Curve, Document, LoopRange, Op, Section, SectionId, TrackId};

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
        // the value at `at` holds through the gap
        for t in [at, at + len] {
            if !out.iter().any(|p| p.tick == t) {
                out.push_back(Breakpoint { tick: t, value: v, curve: Curve::Linear });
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
}
