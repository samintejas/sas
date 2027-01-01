//! Automation lanes in the arrange view: which lanes a track shows, how a
//! value maps to a height in its lane, and breakpoint edits as pure functions.

use sat_doc::sat_time::Ticks;
use sat_doc::{Breakpoint, ClipId, Curve, Document, Lane, LaneId, Op, ParamTarget, TrackId, TrackKind};
use vello::kurbo::Rect;

use crate::controls;

/// One time round a region in the arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Round {
    /// The region.
    pub clip: ClipId,
    /// Where its own start falls, were it not trimmed.
    pub origin: Ticks,
    /// Where it can be seen from.
    pub start: Ticks,
    /// Where it can be seen to.
    pub end: Ticks,
}

/// A curve of automation on the timeline: a lane's, or for the knobs of a
/// track with regions, the one a region has for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurveAt {
    /// The lane: the row it is in.
    pub lane: LaneId,
    /// The region, and the time round it.
    pub round: Option<Round>,
}

impl CurveAt {
    /// Its points, at their place on the timeline.
    pub fn points(&self, doc: &Document) -> Vec<Breakpoint> {
        let Some(lane) = doc.lanes.get(&self.lane) else { return Vec::new() };
        match self.round {
            None => lane.points.iter().copied().collect(),
            Some(r) => {
                let pts = doc.clips.get(&r.clip).and_then(|c| c.envelopes.get(&lane.target));
                pts.into_iter().flatten().map(|p| Breakpoint { tick: p.tick + r.origin, ..*p }).collect()
            }
        }
    }

    /// The op that gives it `points` (at their place on the timeline).
    pub fn set(&self, doc: &Document, points: Vec<Breakpoint>) -> Option<Op> {
        let lane = doc.lanes.get(&self.lane)?;
        Some(match self.round {
            None => Op::SetLanePoints { id: self.lane, points: points.into() },
            Some(r) => {
                let len = doc.clips.get(&r.clip)?.length;
                let mut points: Vec<Breakpoint> = points
                    .into_iter()
                    .map(|p| Breakpoint { tick: (p.tick - r.origin).clamp(Ticks::ZERO, len), ..p })
                    .collect();
                points.dedup_by(|b, a| a.tick == b.tick);
                Op::SetClipEnvelope { clip: r.clip, target: lane.target.clone(), points: points.into() }
            }
        })
    }

    /// Where its points can go.
    pub fn span(&self, doc: &Document) -> (Ticks, Ticks) {
        match self.round.and_then(|r| Some((r, doc.clips.get(&r.clip)?))) {
            Some((r, c)) => (r.origin, r.origin + c.length),
            None => (Ticks::ZERO, Ticks(i64::MAX)),
        }
    }
}

/// Is `target` a knob whose automation the regions of its track hold? (The
/// mixer's volume, pan and sends keep theirs in lanes along the song, and so
/// do tracks without regions.)
pub fn in_regions(doc: &Document, target: &ParamTarget) -> bool {
    matches!(target, ParamTarget::Module { .. } | ParamTarget::Macro { .. })
        && doc.target_track(target).and_then(|t| doc.tracks.get(&t)).is_some_and(|t| t.kind.has_clips())
}

/// Whether `lane` has no automation, in itself or in any region.
pub fn is_empty(doc: &Document, lane: &Lane) -> bool {
    lane.points.is_empty() && !doc.clips.values().any(|c| c.envelopes.contains_key(&lane.target))
}

/// Every time round of every region of track `t` in the arrangement.
pub fn rounds(doc: &Document, t: TrackId) -> Vec<Round> {
    let mut out = Vec::new();
    for p in doc.placements.values() {
        let Some(c) = doc.clips.get(&p.clip).filter(|c| c.track == t) else { continue };
        let (len, end) = (c.length.max(Ticks(1)), p.start + p.length);
        let mut origin = p.start - p.offset;
        if c.looped {
            origin += Ticks(p.offset.0.div_euclid(len.0) * len.0);
        }
        while origin < end {
            let (a, b) = (origin.max(p.start), (origin + len).min(end));
            if b > a {
                out.push(Round { clip: c.id, origin, start: a, end: b });
            }
            if !c.looped {
                break;
            }
            origin += len;
        }
    }
    out
}

/// The op that gives `target` a row under its track, if it is a knob whose
/// automation regions hold and it has none: what moves is always in sight.
pub fn missing_row(doc: &Document, target: &ParamTarget) -> Option<Op> {
    (in_regions(doc, target) && lane_of(doc, target).is_none())
        .then(|| Op::AddLane { id: LaneId::new(), target: target.clone() })
}

/// Ops that automate `target` through `points` along the song: a lane, or
/// for a knob whose automation regions hold, what each of them plays the
/// first time it comes up. A region that has some already keeps it.
pub fn along_song(doc: &Document, target: &ParamTarget, points: &[Breakpoint]) -> Vec<Op> {
    let id = LaneId::new();
    let mut ops = vec![Op::AddLane { id, target: target.clone() }];
    let Some(track) = doc.target_track(target).filter(|_| in_regions(doc, target)) else {
        ops.push(Op::SetLanePoints { id, points: points.iter().copied().collect() });
        return ops;
    };
    let mut placed: Vec<Round> = rounds(doc, track);
    placed.sort_by_key(|r| r.start);
    let mut done = std::collections::BTreeSet::new();
    for r in placed {
        let Some(c) = doc.clips.get(&r.clip).filter(|c| !c.envelopes.contains_key(target) && done.insert(c.id)) else {
            continue;
        };
        let pts = crate::arrange_edit::cut_points(points, r.origin, r.origin + c.length);
        ops.push(Op::SetClipEnvelope { clip: c.id, target: target.clone(), points: pts.into() });
    }
    ops
}

/// The mixer lanes every track can show under its row, in order.
pub fn lane_targets(t: TrackId) -> [ParamTarget; 2] {
    [ParamTarget::Gain(t), ParamTarget::Pan(t)]
}

/// The sends `t` has or could have, one per return in order. A send is made
/// (silent) when its lane is added.
pub fn send_targets(doc: &Document, t: TrackId) -> Vec<ParamTarget> {
    let sends = doc.tracks.get(&t).is_some_and(|x| matches!(x.kind, TrackKind::Track | TrackKind::Group));
    if !sends {
        return Vec::new();
    }
    crate::mixer::returns(doc).into_iter().map(|r| ParamTarget::SendLevel { track: t, target: r }).collect()
}

/// What the send to `ret` is called: its letter in the mixer and the
/// return's name, "send a · hall".
pub fn send_name(doc: &Document, ret: TrackId) -> String {
    let i = crate::mixer::returns(doc).iter().position(|r| *r == ret).unwrap_or(0);
    let name = doc.tracks.get(&ret).map_or("", |t| t.name.as_str());
    format!("send {} · {name}", crate::mixer::send_letter(i))
}

/// The op that gives `target` something to drive, if it is a send its track
/// does not have yet: the send, silent.
pub fn missing_send(doc: &Document, target: &ParamTarget) -> Option<Op> {
    match target {
        ParamTarget::SendLevel { track, target: ret } if doc.base_value(target).is_none() => {
            Some(Op::AddSend { track: *track, target: *ret, level_db: controls::SILENT_DB, pre_fader: false })
        }
        _ => None,
    }
}

/// Everything on track `t` an arrangement lane can drive, as (target or
/// heading, label), in order: gain, pan and sends, then the track's macros
/// and the parameters of its instrument and fx modules.
pub fn track_targets(doc: &Document, t: TrackId) -> Vec<(Option<ParamTarget>, String)> {
    let mut out: Vec<(Option<ParamTarget>, String)> =
        lane_targets(t).into_iter().map(|x| (Some(x.clone()), target_name(&x).to_string())).collect();
    out.extend(send_targets(doc, t).into_iter().map(|x| {
        let name = lane_name(doc, &x);
        (Some(x), name)
    }));
    // the sends it has are among these too
    let rest = crate::piano_roll::cc_targets(doc, t);
    out.extend(rest.into_iter().filter(|(x, l)| match x {
        Some(x) => !matches!(x, ParamTarget::SendLevel { .. }),
        None => l != crate::piano_roll::SENDS,
    }));
    out
}

/// The lanes shown under track `t`, in [`track_targets`] order.
pub fn track_lanes(doc: &Document, t: TrackId) -> Vec<&Lane> {
    track_targets(doc, t).iter().filter_map(|(x, _)| x.as_ref()).filter_map(|x| lane_of(doc, x)).collect()
}

/// Whether track `t` has any lane.
pub fn has_lanes(doc: &Document, t: TrackId) -> bool {
    !track_lanes(doc, t).is_empty()
}

/// What a lane header calls its lane: "gain", a macro's name, or
/// "module · param".
pub fn lane_name(doc: &Document, target: &ParamTarget) -> String {
    crate::piano_roll::cc_name(doc, target)
}

/// A parameter's name with its track's in front ("lead · pan"), for
/// places that list parameters from every track.
pub fn full_name(doc: &Document, target: &ParamTarget) -> String {
    let track = match target {
        ParamTarget::Gain(t) | ParamTarget::Pan(t) => Some(*t),
        ParamTarget::SendLevel { track, .. } => Some(*track),
        ParamTarget::Macro { zone: grid, .. } => doc.zones.get(grid).map(|g| g.track),
        ParamTarget::Module { module, .. } => {
            doc.modules.get(module).and_then(|m| doc.zones.get(&m.zone)).map(|g| g.track)
        }
        _ => None,
    };
    let name = lane_name(doc, target);
    match track.and_then(|t| doc.tracks.get(&t)) {
        Some(t) => format!("{} · {name}", t.name),
        None => name,
    }
}

/// The tension of a bend dragged `dy` px (up is positive) over a segment
/// that rises (`rising`) or falls: dragging up bows the line up.
pub fn bend_for(start: f32, dy: f64, rising: bool) -> f32 {
    let k = (start as f64 + dy / 120.0 * if rising { -1.0 } else { 1.0 }).clamp(-1.0, 1.0);
    if k.abs() < 0.03 { 0.0 } else { (k * 100.0).round() as f32 / 100.0 }
}

/// The index of the point that starts the segment holding `tick`, if
/// `tick` is between two points.
pub fn segment_at(points: &[Breakpoint], tick: Ticks) -> Option<usize> {
    let i = points.partition_point(|p| p.tick <= tick);
    (i > 0 && i < points.len()).then(|| i - 1)
}

/// `points` with the segments starting at `which` given `curve`.
pub fn set_curve(points: &[Breakpoint], which: &[usize], curve: Curve) -> Vec<Breakpoint> {
    let mut v = points.to_vec();
    for &i in which {
        if let Some(p) = v.get_mut(i) {
            p.curve = curve;
        }
    }
    v
}

/// `points` without the points in `which`.
pub fn remove_all(points: &[Breakpoint], which: &[usize]) -> Vec<Breakpoint> {
    points.iter().enumerate().filter(|(i, _)| !which.contains(i)).map(|(_, p)| *p).collect()
}

/// `from` (a lane's points) with the points in `which` moved by `dt` and
/// `dpos` (in lane heights), each value moved on its target's own scale.
/// The moved points keep their order and stay between the points that
/// did not move, and in `span`; the result is sorted and returns the new indices of the
/// moved points.
pub fn move_points(
    doc: &Document,
    target: &ParamTarget,
    from: &[Breakpoint],
    which: &[usize],
    dt: Ticks,
    dpos: f64,
    span: (Ticks, Ticks),
) -> (Vec<Breakpoint>, Vec<usize>) {
    let mut sel: Vec<usize> = which.iter().copied().filter(|i| *i < from.len()).collect();
    sel.sort_unstable();
    sel.dedup();
    let (Some(&lo_i), Some(&hi_i)) = (sel.first(), sel.last()) else { return (from.to_vec(), Vec::new()) };
    // the block moves no further than the unmoved points either side of it
    let lo = from[..lo_i].last().map_or(span.0, |p| p.tick + Ticks(1));
    let hi = from.get(hi_i + 1).map_or(span.1, |p| p.tick - Ticks(1));
    let first = from[lo_i].tick;
    let last = from[hi_i].tick;
    let dt = dt.max(lo - first).min(hi - last);
    let mut v = from.to_vec();
    for &i in &sel {
        v[i].tick += dt;
        v[i].value = value_at(doc, target, pos_of(doc, target, v[i].value) + dpos);
    }
    // points between the moved ones that were not selected keep their place
    let mut tagged: Vec<(Breakpoint, bool)> = v.into_iter().enumerate().map(|(i, p)| (p, sel.contains(&i))).collect();
    tagged.sort_by_key(|(p, moved)| (p.tick, !*moved));
    tagged.dedup_by(|b, a| a.0.tick == b.0.tick);
    let idx = tagged.iter().enumerate().filter(|(_, (_, m))| *m).map(|(i, _)| i).collect();
    (tagged.into_iter().map(|(p, _)| p).collect(), idx)
}

/// The lane driving `target`, if there is one.
pub fn lane_of<'a>(doc: &'a Document, target: &ParamTarget) -> Option<&'a Lane> {
    doc.lanes.values().find(|l| &l.target == target)
}

/// What a lane header calls its target.
pub fn target_name(target: &ParamTarget) -> &'static str {
    match target {
        ParamTarget::Gain(_) => "gain",
        ParamTarget::Pan(_) => "pan",
        ParamTarget::SendLevel { .. } => "send",
        ParamTarget::Module { .. } => "param",
        ParamTarget::Macro { .. } => "macro",
        ParamTarget::Tempo => "tempo",
    }
}

/// A value's height in its lane, 0 (bottom) to 1 (top), on the same scale
/// as the target's control (a fader's dB curve, a pan knob).
pub fn pos_of(doc: &Document, target: &ParamTarget, value: f32) -> f64 {
    match target {
        ParamTarget::Gain(_) | ParamTarget::SendLevel { .. } => controls::fader_pos(value),
        ParamTarget::Pan(_) => controls::pan_pos(value),
        ParamTarget::Module { module, param } => doc
            .modules
            .get(module)
            .and_then(|m| sat_modules::spec(&m.kind, param))
            .map_or(0.5, |s| s.pos(s.clamp(value))),
        ParamTarget::Macro { .. } => value.clamp(0.0, 1.0) as f64,
        ParamTarget::Tempo => ((value - 20.0) / 280.0).clamp(0.0, 1.0) as f64,
    }
}

/// The value at height `pos` (0–1) in a lane.
pub fn value_at(doc: &Document, target: &ParamTarget, pos: f64) -> f32 {
    let pos = pos.clamp(0.0, 1.0);
    match target {
        ParamTarget::Gain(_) | ParamTarget::SendLevel { .. } => (controls::fader_db(pos) * 10.0).round() / 10.0,
        ParamTarget::Pan(_) => (controls::pan_at(pos) * 100.0).round() / 100.0,
        ParamTarget::Module { module, param } => {
            doc.modules.get(module).and_then(|m| sat_modules::spec(&m.kind, param)).map_or(0.0, |s| s.at(pos))
        }
        ParamTarget::Macro { .. } => pos as f32,
        ParamTarget::Tempo => 20.0 + pos as f32 * 280.0,
    }
}

/// How a value reads in a lane, for the point being dragged.
pub fn fmt_value(target: &ParamTarget, value: f32) -> String {
    match target {
        ParamTarget::Gain(_) | ParamTarget::SendLevel { .. } => controls::fmt_db(value),
        ParamTarget::Pan(_) if value.abs() < 0.005 => "c".into(),
        ParamTarget::Pan(_) => format!("{}{:.0}", if value < 0.0 { "l" } else { "r" }, value.abs() * 100.0),
        _ => format!("{value:.2}"),
    }
}

/// Vertical inset of a lane's drawing area.
pub const LANE_PAD: f64 = 5.0;

/// Screen y of height `pos` in lane rect `r`.
pub fn y_of(r: Rect, pos: f64) -> f64 {
    r.y1 - LANE_PAD - (r.height() - 2.0 * LANE_PAD) * pos.clamp(0.0, 1.0)
}

/// Height (0–1) at screen y in lane rect `r`.
pub fn pos_at(r: Rect, y: f64) -> f64 {
    ((r.y1 - LANE_PAD - y) / (r.height() - 2.0 * LANE_PAD).max(1.0)).clamp(0.0, 1.0)
}

/// `points` with a new point at `tick`, and its index. A point already at
/// that tick takes the new value instead.
pub fn insert(points: &[Breakpoint], tick: Ticks, value: f32) -> (Vec<Breakpoint>, usize) {
    let mut v = points.to_vec();
    if let Some(i) = v.iter().position(|p| p.tick == tick) {
        v[i].value = value;
        return (v, i);
    }
    let i = v.partition_point(|p| p.tick < tick);
    // the new point takes the curve of the segment it splits
    let curve = i.checked_sub(1).map_or(Curve::Linear, |k| v[k].curve);
    v.insert(i, Breakpoint { tick, value, curve });
    (v, i)
}

/// `points` with point `i` moved to `tick` and `value`, kept between its
/// neighbours so the order (and its index) stays.
pub fn move_point(points: &[Breakpoint], i: usize, tick: Ticks, value: f32) -> Vec<Breakpoint> {
    let mut v = points.to_vec();
    if i >= v.len() {
        return v;
    }
    let lo = i.checked_sub(1).map_or(Ticks::ZERO, |k| v[k].tick + Ticks(1));
    let hi = v.get(i + 1).map_or(Ticks(i64::MAX), |p| p.tick - Ticks(1));
    v[i].tick = tick.max(lo).min(hi.max(lo));
    v[i].value = value;
    v
}

/// `points` without point `i`.
pub fn remove(points: &[Breakpoint], i: usize) -> Vec<Breakpoint> {
    let mut v = points.to_vec();
    if i < v.len() {
        v.remove(i);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bp(t: i64, v: f32) -> Breakpoint {
        Breakpoint { tick: Ticks(t), value: v, curve: Curve::Linear }
    }

    #[test]
    fn inserting_keeps_ticks_sorted() {
        let pts = [bp(0, 0.0), bp(100, 1.0)];
        let (v, i) = insert(&pts, Ticks(50), 0.5);
        assert_eq!(i, 1);
        assert_eq!(v.iter().map(|p| p.tick.0).collect::<Vec<_>>(), [0, 50, 100]);
        let (v, i) = insert(&v, Ticks(100), -1.0);
        assert_eq!((v.len(), i, v[2].value), (3, 2, -1.0));
    }

    #[test]
    fn a_moved_point_stays_between_its_neighbours() {
        let pts = [bp(0, 0.0), bp(100, 1.0), bp(200, 0.0)];
        assert_eq!(move_point(&pts, 1, Ticks(500), 2.0)[1], bp(199, 2.0));
        assert_eq!(move_point(&pts, 1, Ticks(-5), 2.0)[1], bp(1, 2.0));
        assert_eq!(move_point(&pts, 0, Ticks(-5), 3.0)[0], bp(0, 3.0));
        assert_eq!(remove(&pts, 1), vec![bp(0, 0.0), bp(200, 0.0)]);
    }

    #[test]
    fn segments_and_curves() {
        let pts = [bp(0, 0.0), bp(100, 1.0), bp(200, 0.0)];
        assert_eq!(segment_at(&pts, Ticks(50)), Some(0));
        assert_eq!(segment_at(&pts, Ticks(150)), Some(1));
        assert_eq!(segment_at(&pts, Ticks(250)), None);
        let v = set_curve(&pts, &[1], Curve::Hold);
        assert_eq!(v[1].curve, Curve::Hold);
        assert_eq!(remove_all(&pts, &[0, 2]).len(), 1);
        assert!(bend_for(0.0, 60.0, true) < 0.0 && bend_for(0.0, 60.0, false) > 0.0);
        assert_eq!(bend_for(0.0, 1.0, true), 0.0);
    }

    #[test]
    fn moved_points_stay_between_the_unmoved_ones() {
        let doc = Document::new(1);
        let t = ParamTarget::Tempo;
        let song = (Ticks::ZERO, Ticks(i64::MAX));
        let pts = [bp(0, 100.0), bp(100, 120.0), bp(200, 130.0), bp(300, 100.0)];
        let (v, idx) = move_points(&doc, &t, &pts, &[1, 2], Ticks(500), 0.0, song);
        assert_eq!(v.iter().map(|p| p.tick.0).collect::<Vec<_>>(), vec![0, 199, 299, 300]);
        assert_eq!(idx, vec![1, 2]);
        let (v, _) = move_points(&doc, &t, &pts, &[1, 2], Ticks(-20), 0.0, song);
        assert_eq!(v[1].tick, Ticks(80));
    }

    #[test]
    fn heights_round_trip_through_values() {
        let doc = crate::fixture::fixture().doc;
        let t = doc.master;
        for pos in [0.25, 0.5, 0.8] {
            let pan = ParamTarget::Pan(t);
            assert!((pos_of(&doc, &pan, value_at(&doc, &pan, pos)) - pos).abs() < 0.01);
            let gain = ParamTarget::Gain(t);
            assert!((pos_of(&doc, &gain, value_at(&doc, &gain, pos)) - pos).abs() < 0.01);
        }
        let r = Rect::new(0.0, 100.0, 10.0, 130.0);
        assert!((pos_at(r, y_of(r, 0.3)) - 0.3).abs() < 1e-9);
    }
}
