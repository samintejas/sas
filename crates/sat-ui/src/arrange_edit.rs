//! Clip edits in the arrange view, as pure functions from a placement as it
//! was when the drag began to the span it has now. The app turns spans into
//! `UpdatePlacement` ops, so every drag replays from the same start.

use std::collections::BTreeSet;

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Clip, ClipId, Document, Op, ParamTarget, Placement, PlacementId, TrackId, TrackKind};

/// Where a placement plays: start on the timeline, offset into its clip, length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Start on the timeline.
    pub start: Ticks,
    /// Where in the clip playback starts.
    pub offset: Ticks,
    /// How long it plays.
    pub length: Ticks,
}

impl Span {
    /// The span of a placement.
    pub fn of(p: &Placement) -> Span {
        Span { start: p.start, offset: p.offset, length: p.length }
    }

    /// Where it ends.
    pub fn end(&self) -> Ticks {
        self.start + self.length
    }

    /// The op that gives placement `id` this span.
    pub fn op(&self, id: PlacementId) -> Op {
        Op::UpdatePlacement { id, start: self.start, offset: self.offset, length: self.length }
    }
}

/// `t` rounded to the nearest multiple of `snap` (unchanged when off).
pub fn snap_round(t: Ticks, snap: Option<Ticks>) -> Ticks {
    match snap {
        Some(s) if s.0 > 0 => Ticks(((t.0 as f64 / s.0 as f64).round() as i64) * s.0),
        _ => t,
    }
}

/// The shortest a placement can be trimmed to: one snap step, else a sixteenth.
pub fn min_len(snap: Option<Ticks>) -> Ticks {
    snap.filter(|s| s.0 > 0).unwrap_or(Ticks(PPQ / 4))
}

/// `from` moved by `delta` ticks, its start snapped and kept at or after zero.
pub fn moved(doc: &Document, from: Span, delta: i64, snap: Option<Ticks>) -> Span {
    let start = crate::song::snap_round(doc, Ticks(from.start.0 + delta), snap).max(Ticks::ZERO);
    Span { start, ..from }
}

/// `from` with an edge dragged by `delta` ticks, snapped.
///
/// The right edge sets the length; the left edge moves the start and shifts
/// the offset with it, so the music stays where it was on the timeline. A
/// looping clip can grow either way (its offset wraps); a one-shot clip
/// stops at its own start and end.
pub fn trimmed(doc: &Document, from: Span, clip: &Clip, right: bool, delta: i64, snap: Option<Ticks>) -> Span {
    let min = crate::song::snap_len(doc, from.start, snap).0.min(from.length.0);
    let len = clip.length.0.max(1);
    if right {
        let mut end = crate::song::snap_round(doc, Ticks(from.end().0 + delta), snap).0;
        if !clip.looped {
            end = end.min(from.start.0 + (len - from.offset.0));
        }
        let length = (end - from.start.0).max(min);
        return Span { length: Ticks(length), ..from };
    }
    let mut start = crate::song::snap_round(doc, Ticks(from.start.0 + delta), snap).0.max(0);
    start = start.min(from.end().0 - min);
    if !clip.looped {
        // the offset cannot go before the clip's start
        start = start.max(from.start.0 - from.offset.0);
    }
    let shift = start - from.start.0;
    let offset = (from.offset.0 + shift).rem_euclid(if clip.looped { len } else { i64::MAX });
    Span { start: Ticks(start), offset: Ticks(offset), length: Ticks(from.length.0 - shift) }
}

/// Ops that copy placement `p` into a new clip of its own, playing `span`:
/// the copy's id and the ops. The copy plays the same notes or audio but
/// edits to it no longer change the original.
pub fn copy_ops(doc: &Document, p: &Placement, span: Span) -> Option<(ClipId, PlacementId, Vec<Op>)> {
    doc.clips.get(&p.clip)?;
    let id = ClipId::new();
    let cable = doc.inlet_cable(p.clip).map(|_| sat_doc::CableId::new());
    let pid = PlacementId::new();
    // the copy keeps the clip's name, as in other DAWs
    let name = doc.clips[&p.clip].name.clone();
    let ops = vec![
        Op::DuplicateClip { src: p.clip, id, cable },
        Op::UpdateClip { id, props: sat_doc::ClipProps { name: Some(name), ..Default::default() } },
        Op::AddPlacement { id: pid, clip: id, start: span.start, offset: span.offset, length: span.length },
    ];
    Some((id, pid, ops))
}

/// Ops that remove placement `p` from the arrangement. The clip itself
/// stays in the clip bank (unused if nothing else plays it), so it can be
/// placed again; it is deleted for good from the bank.
pub fn remove_ops(doc: &Document, p: PlacementId) -> Vec<Op> {
    if doc.placements.contains_key(&p) { vec![Op::RemovePlacement { id: p }] } else { Vec::new() }
}

/// Ops gathered against a scratch copy of the document, so each step sees
/// what the steps before it did (a module the first moved clip added is
/// there for the second). The app applies [`Batch::ops`] as one edit.
pub struct Batch {
    doc: Document,
    /// The ops so far, in order.
    pub ops: Vec<Op>,
}

impl Batch {
    /// A batch over `doc`.
    pub fn new(doc: &Document) -> Batch {
        Batch { doc: doc.clone(), ops: Vec::new() }
    }

    /// The document with the ops so far applied.
    pub fn doc(&self) -> &Document {
        &self.doc
    }

    /// Adds `ops` if they all apply; else leaves the batch as it was.
    pub fn push(&mut self, ops: Vec<Op>) -> bool {
        let mut d = self.doc.clone();
        for op in &ops {
            if sat_doc::apply(&mut d, op.clone()).is_err() {
                return false;
            }
        }
        self.doc = d;
        self.ops.extend(ops);
        true
    }
}

/// `off` wrapped into a looping clip's length (unchanged for one-shots).
fn wrap(clip: &Clip, off: i64) -> Ticks {
    if clip.looped { Ticks(off.rem_euclid(clip.length.0.max(1))) } else { Ticks(off) }
}

/// The part of placement `p` that plays between `a` and `b`, if any.
pub fn crop(p: &Placement, clip: &Clip, a: Ticks, b: Ticks) -> Option<Span> {
    let s = Span::of(p);
    let (x0, x1) = (s.start.max(a), s.end().min(b));
    (x1 > x0).then(|| Span { start: x0, offset: wrap(clip, s.offset.0 + (x0 - s.start).0), length: x1 - x0 })
}

/// Ops that split placement `p` at `at`: it keeps the part before, and the
/// part after becomes a copy of its own (like Ableton and Bitwig, the halves
/// are separate clips). The right half's placement id and the ops; `None`
/// when `at` is not inside it.
pub fn split_ops(doc: &Document, p: &Placement, at: Ticks) -> Option<(PlacementId, Vec<Op>)> {
    let clip = doc.clips.get(&p.clip)?;
    let s = Span::of(p);
    if at <= s.start || at >= s.end() {
        return None;
    }
    let right = crop(p, clip, at, s.end())?;
    let (_, pid, mut ops) = copy_ops(doc, p, right)?;
    ops.insert(0, Span { length: at - s.start, ..s }.op(p.id));
    Some((pid, ops))
}

/// The tracks that hold clips, in display order.
pub fn clip_tracks(doc: &Document) -> Vec<TrackId> {
    doc.tracks_in_order().into_iter().filter(|t| doc.tracks[t].kind == TrackKind::Track).collect()
}

/// The clip track `rows` clip tracks below (above, if negative) `t`.
pub fn track_offset(doc: &Document, t: TrackId, rows: i32) -> Option<TrackId> {
    let order = clip_tracks(doc);
    let i = order.iter().position(|x| *x == t)? as i64 + rows as i64;
    usize::try_from(i).ok().and_then(|i| order.get(i)).copied()
}

/// The module on `track`'s source grid that a copied notes clip is written
/// into: one of the same kind as `like` (a piano roll or a generating
/// euclid), else a piano roll, else a euclid. `None` (with the op adding a
/// piano roll) when it has none.
fn notes_home(doc: &Document, track: TrackId, like: Option<&str>) -> Option<(sat_doc::ModuleId, Option<Op>)> {
    use sat_modules::{EUCLID, PIANO_ROLL};
    let grid = doc.tracks.get(&track)?.source_zone?;
    let mut kinds: Vec<&str> = like.into_iter().filter(|k| *k == PIANO_ROLL || *k == EUCLID).collect();
    kinds.extend([PIANO_ROLL, EUCLID]);
    for k in kinds {
        if let Some(m) = doc.modules_on(grid).find(|m| m.kind == k && (k != EUCLID || sat_modules::generating(m))) {
            return Some((m.id, None));
        }
    }
    let (id, op) = sat_modules::add_module(doc, grid, PIANO_ROLL, (40.0, 40.0));
    Some((id, Some(op)))
}

/// Ops that make `home` play `notes` for the new clip `clip`: a piano roll
/// stores them, a euclid fits them onto its lanes' steps.
fn write_home(doc: &Document, home: sat_doc::ModuleId, clip: ClipId, notes: Vec<sat_doc::Note>, len: Ticks) -> Vec<Op> {
    match doc.modules.get(&home) {
        Some(m) if m.kind == sat_modules::EUCLID => {
            let lanes = sat_modules::euclid::lanes(&sat_modules::macros::resolved(doc, m));
            let (steps, extra) = sat_modules::euclid::fit_notes(&lanes, &notes, len);
            vec![
                Op::SetSteps { module: home, clip, steps: steps.into() },
                Op::SetOverrides {
                    module: home,
                    clip,
                    overrides: sat_doc::Overrides { added: extra.into(), removed: Default::default() },
                },
            ]
        }
        _ => vec![Op::WritePattern { module: home, clip, notes: notes.into() }],
    }
}

/// Ops that copy placement `p` onto `target` as a new clip playing `span`.
/// On its own track this is [`copy_ops`]. On another track the copy keeps
/// the clip's audio, or the notes it plays (written into the target's piano
/// roll or euclid, a piano roll added if it has neither), and its gain and
/// pan envelopes, now for the target.
pub fn track_copy_ops(
    doc: &Document,
    p: &Placement,
    target: TrackId,
    span: Span,
) -> Option<(ClipId, PlacementId, Vec<Op>)> {
    let c = doc.clips.get(&p.clip)?;
    if c.track == target {
        return copy_ops(doc, p, span);
    }
    let tr = doc.tracks.get(&target).filter(|t| t.kind == TrackKind::Track)?;
    let id = ClipId::new();
    let mut ops = vec![Op::AddClip {
        id,
        track: target,
        name: c.name.clone(),
        color: tr.color,
        length: c.length,
        looped: c.looped,
        seed: c.seed,
    }];
    if let Some(a) = &c.audio {
        ops.push(Op::SetClipAudio { clip: id, audio: Some(a.clone()) });
    } else if let Some(src) = sat_modules::editing_source(doc, c.id) {
        let kind = doc.modules.get(&src).map(|m| m.kind.as_str());
        let notes = sat_modules::effective_notes(doc, src, c.id);
        let (home, add) = notes_home(doc, target, kind)?;
        ops.extend(add);
        ops.extend(sat_modules::play_ops(doc, target, home, id));
        ops.extend(write_home(doc, home, id, notes, c.length));
    }
    for (t, points) in &c.envelopes {
        let to = match t {
            ParamTarget::Gain(x) if *x == c.track => ParamTarget::Gain(target),
            ParamTarget::Pan(x) if *x == c.track => ParamTarget::Pan(target),
            _ => continue,
        };
        ops.push(Op::SetClipEnvelope { clip: id, target: to, points: points.clone() });
    }
    let pid = PlacementId::new();
    ops.push(Op::AddPlacement { id: pid, clip: id, start: span.start, offset: span.offset, length: span.length });
    Some((id, pid, ops))
}

/// Ops that move placement `p` to `span` on `target`. On its own track it
/// is an `UpdatePlacement`; on another it is copied there
/// ([`track_copy_ops`]) and removed here, with its clip when nothing else
/// plays it. The placement's id afterwards and the ops.
pub fn move_ops(doc: &Document, p: &Placement, target: TrackId, span: Span) -> Option<(PlacementId, Vec<Op>)> {
    let c = doc.clips.get(&p.clip)?;
    if c.track == target {
        return Some((p.id, vec![span.op(p.id)]));
    }
    let (_, pid, mut ops) = track_copy_ops(doc, p, target, span)?;
    ops.push(Op::RemovePlacement { id: p.id });
    let used =
        doc.placements.values().any(|q| q.clip == c.id && q.id != p.id) || doc.slots.values().any(|x| *x == c.id);
    if !used {
        ops.push(Op::RemoveClip { id: c.id });
    }
    Some((pid, ops))
}

/// The notes placement `p` plays, on the timeline from the placement's
/// start: its clip's notes, repeated as the clip loops, cut at its end.
pub fn played_notes(doc: &Document, p: &Placement) -> Option<Vec<sat_doc::Note>> {
    let c = doc.clips.get(&p.clip)?;
    if c.audio.is_some() {
        return None;
    }
    let Some(src) = sat_modules::editing_source(doc, c.id) else { return Some(Vec::new()) };
    let notes = sat_modules::effective_notes(doc, src, c.id);
    let len = c.length.0.max(1);
    let cycles = if c.looped { (p.offset.0 + p.length.0) / len + 1 } else { 1 };
    let mut out = Vec::new();
    for k in 0..cycles {
        for n in &notes {
            let at = n.start.0 + k * len - p.offset.0;
            if at < 0 || at >= p.length.0 || (!c.looped && n.start.0 >= len) {
                continue;
            }
            let cut = Ticks(n.len.0.min(p.length.0 - at).max(1));
            out.push(sat_doc::Note { start: Ticks(at), len: cut, ..*n });
        }
    }
    Some(out)
}

/// Ops that join notes placements on one track into a single new clip
/// spanning them all (the gaps stay silent), like Ableton's consolidate.
/// The new placement and the ops; `None` for audio clips, or placements on
/// more than one track.
pub fn consolidate_ops(doc: &Document, ids: &[PlacementId]) -> Option<(PlacementId, Vec<Op>)> {
    let ps: Vec<Placement> = ids.iter().filter_map(|id| doc.placements.get(id)).copied().collect();
    let first = ps.first()?;
    let track = doc.clips.get(&first.clip)?.track;
    if ps.iter().any(|p| doc.clips.get(&p.clip).is_none_or(|c| c.track != track)) {
        return None;
    }
    let start = ps.iter().map(|p| p.start).min()?;
    let end = ps.iter().map(|p| p.start + p.length).max()?;
    let mut notes = Vec::new();
    for p in &ps {
        let shift = p.start - start;
        notes.extend(played_notes(doc, p)?.into_iter().map(|n| sat_doc::Note { start: n.start + shift, ..n }));
    }
    let tr = doc.tracks.get(&track)?;
    let src = doc.clips.get(&first.clip).and_then(|c| sat_modules::editing_source(doc, c.id));
    let kind = src.and_then(|m| doc.modules.get(&m)).map(|m| m.kind.as_str());
    let (home, add) = notes_home(doc, track, kind)?;
    let id = ClipId::new();
    let mut ops = vec![Op::AddClip {
        id,
        track,
        name: doc.clips[&first.clip].name.clone(),
        color: tr.color,
        length: end - start,
        looped: true,
        seed: doc.clips[&first.clip].seed,
    }];
    ops.extend(add);
    ops.extend(sat_modules::play_ops(doc, track, home, id));
    ops.extend(write_home(doc, home, id, notes, end - start));
    ops.extend(ps.iter().map(|p| Op::RemovePlacement { id: p.id }));
    let pid = PlacementId::new();
    ops.push(Op::AddPlacement { id: pid, clip: id, start, offset: Ticks::ZERO, length: end - start });
    Some((pid, ops))
}

/// Placements on `tracks` that play somewhere between `a` and `b`.
pub fn placements_in(doc: &Document, tracks: &BTreeSet<TrackId>, a: Ticks, b: Ticks) -> Vec<Placement> {
    doc.placements
        .values()
        .filter(|p| doc.clips.get(&p.clip).is_some_and(|c| tracks.contains(&c.track)))
        .filter(|p| p.start < b && p.start + p.length > a)
        .copied()
        .collect()
}

/// Ops that clear `a`..`b` on `tracks`: clips inside go, clips across an
/// edge are trimmed to it, and a clip across both keeps its two ends (the
/// right one a copy). Nothing moves in time.
pub fn clear_range(doc: &Document, tracks: &BTreeSet<TrackId>, a: Ticks, b: Ticks) -> Vec<Op> {
    clear_range_except(doc, tracks, a, b, &BTreeSet::new())
}

/// [`clear_range`], leaving the placements in `keep` alone.
pub fn clear_range_except(
    doc: &Document,
    tracks: &BTreeSet<TrackId>,
    a: Ticks,
    b: Ticks,
    keep: &BTreeSet<PlacementId>,
) -> Vec<Op> {
    let mut batch = Batch::new(doc);
    for p in placements_in(doc, tracks, a, b).into_iter().filter(|p| !keep.contains(&p.id)) {
        let Some(clip) = doc.clips.get(&p.clip) else { continue };
        let s = Span::of(&p);
        let left = (s.start < a).then(|| Span { length: a - s.start, ..s });
        let right = (s.end() > b).then(|| crop(&p, clip, b, s.end())).flatten();
        let ops = match (left, right) {
            (None, None) => vec![Op::RemovePlacement { id: p.id }],
            (Some(l), None) => vec![l.op(p.id)],
            (None, Some(r)) => vec![r.op(p.id)],
            (Some(l), Some(r)) => {
                let Some((_, _, mut ops)) = copy_ops(batch.doc(), &p, r) else { continue };
                ops.insert(0, l.op(p.id));
                ops
            }
        };
        batch.push(ops);
    }
    batch.ops
}

/// `ops`, then the ops that make room for the placements in `placed` once
/// they have applied: whatever else is under them on their tracks is
/// trimmed or removed, as a clip dropped over another does in other DAWs.
pub fn with_room(doc: &Document, ops: Vec<Op>, placed: &BTreeSet<PlacementId>) -> Vec<Op> {
    let mut batch = Batch::new(doc);
    if !batch.push(ops) {
        return Vec::new();
    }
    for id in placed {
        let d = batch.doc();
        let Some(p) = d.placements.get(id).copied() else { continue };
        let Some((track, row)) = d.clips.get(&p.clip).map(|c| (c.track, c.auto.clone())) else { continue };
        // only its own row makes room: the track's clips, or one lane's
        // automation clips
        let mut keep = placed.clone();
        keep.extend(
            d.placements.values().filter(|q| d.clips.get(&q.clip).is_some_and(|c| c.auto != row)).map(|q| q.id),
        );
        let room = clear_range_except(d, &[track].into(), p.start, p.start + p.length, &keep);
        batch.push(room);
    }
    batch.ops
}

/// Ops that copy what plays in `a`..`b` on `tracks` to start at `to` (the
/// parts of clips across the edges are cropped); the new placements and
/// the ops. What is already at `to` stays (copies play on top).
pub fn copy_range(
    doc: &Document,
    tracks: &BTreeSet<TrackId>,
    a: Ticks,
    b: Ticks,
    to: Ticks,
) -> (Vec<PlacementId>, Vec<Op>) {
    let mut batch = Batch::new(doc);
    let mut made = Vec::new();
    for p in placements_in(doc, tracks, a, b) {
        let Some(clip) = doc.clips.get(&p.clip) else { continue };
        let Some(s) = crop(&p, clip, a, b) else { continue };
        let span = Span { start: to + (s.start - a), ..s };
        if let Some((_, pid, ops)) = copy_ops(batch.doc(), &p, span)
            && batch.push(ops)
        {
            made.push(pid);
        }
    }
    (made, batch.ops)
}

/// Copied placements, for paste: each with its track and its start
/// relative to the earliest one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clipboard {
    /// The placements as copied, with their track and relative start.
    pub items: Vec<(Placement, TrackId, Ticks)>,
}

impl Clipboard {
    /// Copies `ids` from `doc`.
    pub fn of(doc: &Document, ids: impl IntoIterator<Item = PlacementId>) -> Clipboard {
        let mut items: Vec<(Placement, TrackId)> = ids
            .into_iter()
            .filter_map(|id| {
                let p = doc.placements.get(&id)?;
                Some((*p, doc.clips.get(&p.clip)?.track))
            })
            .collect();
        let first = items.iter().map(|(p, _)| p.start).min().unwrap_or(Ticks::ZERO);
        items.sort_by_key(|(p, _)| p.start);
        Clipboard { items: items.into_iter().map(|(p, t)| (p, t, p.start - first)).collect() }
    }

    /// Copies what plays in `a`..`b` on `tracks`, cropped to the range; its
    /// items start relative to `a` (so a paste keeps the range's gaps).
    pub fn of_range(doc: &Document, tracks: &BTreeSet<TrackId>, a: Ticks, b: Ticks) -> Clipboard {
        let mut items: Vec<(Placement, TrackId, Ticks)> = placements_in(doc, tracks, a, b)
            .into_iter()
            .filter_map(|p| {
                let c = doc.clips.get(&p.clip)?;
                let s = crop(&p, c, a, b)?;
                let q = Placement { start: s.start, offset: s.offset, length: s.length, ..p };
                Some((q, c.track, s.start - a))
            })
            .collect();
        items.sort_by_key(|(p, _, _)| p.start);
        Clipboard { items }
    }

    /// Ops that paste it at `at`, shifted down from its topmost track to
    /// `onto` (kept on its own tracks with `None`); the new placements and
    /// the ops. Clips no longer in the project are skipped.
    pub fn paste(&self, doc: &Document, at: Ticks, onto: Option<TrackId>) -> (Vec<PlacementId>, Vec<Op>) {
        let order = clip_tracks(doc);
        let top = self.items.iter().filter_map(|(_, t, _)| order.iter().position(|x| x == t)).min();
        let shift = match (onto.and_then(|o| order.iter().position(|x| *x == o)), top) {
            (Some(o), Some(t)) => o as i32 - t as i32,
            _ => 0,
        };
        let mut batch = Batch::new(doc);
        let mut made = Vec::new();
        for (p, t, rel) in &self.items {
            let Some(target) = track_offset(doc, *t, shift).or(Some(*t)) else { continue };
            let span = Span { start: at + *rel, ..Span::of(p) };
            if let Some((_, pid, ops)) = track_copy_ops(batch.doc(), p, target, span)
                && batch.push(ops)
            {
                made.push(pid);
            }
        }
        (made, batch.ops)
    }
}

/// The value of `points` (sorted) at fractional tick `tick`, following each
/// segment's curve; held before the first point and after the last.
pub fn level_at(points: &[sat_doc::Breakpoint], tick: f64) -> Option<f32> {
    let first = points.first()?;
    if tick <= first.tick.0 as f64 {
        return Some(first.value);
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if tick < b.tick.0 as f64 {
            let span = (b.tick.0 - a.tick.0).max(1) as f64;
            let x = ((tick - a.tick.0 as f64) / span).clamp(0.0, 1.0);
            let f = match a.curve {
                sat_doc::Curve::Hold => 0.0,
                sat_doc::Curve::Bend(t) => x.powf(2f64.powf(3.0 * t as f64)),
                sat_doc::Curve::Linear => x,
            };
            return Some(a.value + (b.value - a.value) * f as f32);
        }
    }
    points.last().map(|p| p.value)
}

/// `points` cut to `start..end` and moved to start at zero, with a point at
/// each edge holding the value there.
pub fn cut_points(points: &[sat_doc::Breakpoint], start: Ticks, end: Ticks) -> Vec<sat_doc::Breakpoint> {
    let (Some(v0), Some(v1)) = (level_at(points, start.0 as f64), level_at(points, end.0 as f64)) else {
        return Vec::new();
    };
    // the segment the cut starts in keeps its shape
    let curve = points.iter().rev().find(|p| p.tick <= start).map_or(sat_doc::Curve::Linear, |p| p.curve);
    let curve = if matches!(curve, sat_doc::Curve::Hold) { curve } else { sat_doc::Curve::Linear };
    let mut out = vec![sat_doc::Breakpoint { tick: Ticks::ZERO, value: v0, curve }];
    out.extend(
        points
            .iter()
            .filter(|p| p.tick > start && p.tick < end)
            .map(|p| sat_doc::Breakpoint { tick: p.tick - start, ..*p }),
    );
    out.push(sat_doc::Breakpoint { tick: end - start, value: v1, curve: sat_doc::Curve::Linear });
    out
}

/// The name a new automation clip for `target` gets: the lane's name,
/// numbered after the first.
fn auto_clip_name(doc: &Document, target: &ParamTarget) -> String {
    let base = crate::automation::lane_name(doc, target);
    let base = match target {
        // "send a", not the return's name
        ParamTarget::SendLevel { .. } => base.split(" · ").next().unwrap_or(&base).to_string(),
        _ => base.rsplit(" · ").next().unwrap_or(&base).to_string(),
    };
    let n = doc.auto_clips(target).count();
    if n == 0 { base } else { format!("{base} {}", n + 1) }
}

/// Ops for a new automation clip driving `target` (gain, pan, a send, a macro
/// or a module parameter of a track): looping, `length` long, holding `points`
/// (clip-relative). The parameter gets an automation lane if it has none,
/// so the clip has a row to sit in. With `scene` the clip goes in the
/// lane's launcher slot there. The new clip's id and the ops.
pub fn auto_clip_ops(
    doc: &Document,
    target: &ParamTarget,
    length: Ticks,
    points: Vec<sat_doc::Breakpoint>,
    scene: Option<sat_doc::SceneId>,
) -> Option<(ClipId, Vec<Op>)> {
    let track = doc.target_track(target)?;
    let tr = doc.tracks.get(&track).filter(|t| t.kind == TrackKind::Track)?;
    if length <= Ticks::ZERO || matches!(target, ParamTarget::Tempo) {
        return None;
    }
    let id = ClipId::new();
    let mut ops = vec![
        Op::AddClip { id, track, name: auto_clip_name(doc, target), color: tr.color, length, looped: true, seed: 1 },
        Op::SetClipAuto { clip: id, target: Some(target.clone()) },
    ];
    let points: Vec<sat_doc::Breakpoint> = if points.is_empty() {
        // a new clip starts flat at the parameter's value
        let value = doc.base_value(target).unwrap_or(0.0);
        vec![sat_doc::Breakpoint { tick: Ticks::ZERO, value, curve: sat_doc::Curve::Linear }]
    } else {
        points
    };
    ops.push(Op::SetClipEnvelope { clip: id, target: target.clone(), points: points.into() });
    if crate::automation::lane_of(doc, target).is_none() {
        ops.push(Op::AddLane { id: sat_doc::LaneId::new(), target: target.clone() });
    }
    if let Some(scene) = scene {
        ops.push(Op::SetAutoSlot { scene, target: target.clone(), clip: Some(id) });
    }
    Some((id, ops))
}

/// Ops for automation clips of `track`'s arrangement automation from
/// `start` to `end`: one looping clip per lane that has points, cut to the
/// range, each in its own lane's launcher slot at `scene` (or the first
/// scene where every one of those slots is free; a new scene when none
/// is). The first new clip's id and the ops.
pub fn automation_clip_ops(
    doc: &Document,
    track: TrackId,
    start: Ticks,
    end: Ticks,
    scene: Option<sat_doc::SceneId>,
) -> Option<(ClipId, Vec<Op>)> {
    doc.tracks.get(&track).filter(|t| t.kind == TrackKind::Track)?;
    if end <= start {
        return None;
    }
    let lanes: Vec<(ParamTarget, Vec<sat_doc::Breakpoint>)> = crate::automation::track_lanes(doc, track)
        .into_iter()
        .filter(|l| !l.points.is_empty())
        .map(|l| (l.target.clone(), cut_points(&l.points.iter().copied().collect::<Vec<_>>(), start, end)))
        .collect();
    if lanes.is_empty() {
        return None;
    }
    let free = |s: sat_doc::SceneId| lanes.iter().all(|(x, _)| !doc.auto_slots.contains_key(&(s, x.clone())));
    let mut ops = Vec::new();
    let scene = match scene.filter(|s| free(*s)).or_else(|| doc.scenes.iter().map(|s| s.id).find(|s| free(*s))) {
        Some(s) => s,
        None => {
            let s = sat_doc::SceneId::new();
            let k = doc.scenes.len();
            ops.push(Op::AddScene { id: s, name: format!("scene {}", k + 1), index: k });
            s
        }
    };
    let mut first = None;
    let mut d = doc.clone();
    for (target, points) in lanes {
        let (id, more) = auto_clip_ops(&d, &target, end - start, points, Some(scene))?;
        // later names count the clips made before them
        for op in &more {
            let _ = sat_doc::apply(&mut d, op.clone());
        }
        first.get_or_insert(id);
        ops.extend(more);
    }
    Some((first?, ops))
}

/// Ops turning `lane`'s automation from `start` to `end` into an
/// automation clip placed there (the lane's points stay: the clip plays
/// over them). The clip, its placement and the ops.
pub fn lane_to_clip_ops(
    doc: &Document,
    lane: sat_doc::LaneId,
    start: Ticks,
    end: Ticks,
) -> Option<(ClipId, PlacementId, Vec<Op>)> {
    let l = doc.lanes.get(&lane)?;
    if end <= start {
        return None;
    }
    let pts: Vec<sat_doc::Breakpoint> = l.points.iter().copied().collect();
    let (id, mut ops) = auto_clip_ops(doc, &l.target, end - start, cut_points(&pts, start, end), None)?;
    let pid = PlacementId::new();
    ops.push(Op::AddPlacement { id: pid, clip: id, start, offset: Ticks::ZERO, length: end - start });
    Some((id, pid, ops))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(len: i64, looped: bool) -> Clip {
        let doc = crate::fixture::fixture().doc;
        let mut c = doc.clips.values().next().unwrap().clone();
        c.length = Ticks(len);
        c.looped = looped;
        c
    }

    const BAR: i64 = PPQ * 4;

    fn span(start: i64, offset: i64, length: i64) -> Span {
        Span { start: Ticks(start), offset: Ticks(offset), length: Ticks(length) }
    }

    #[test]
    fn moving_snaps_the_start_and_stops_at_zero() {
        let s = span(BAR * 2, 0, BAR);
        assert_eq!(moved(&Document::new(1), s, BAR + 100, Some(Ticks(BAR))).start, Ticks(BAR * 3));
        assert_eq!(moved(&Document::new(1), s, -BAR * 5, Some(Ticks(BAR))).start, Ticks::ZERO);
        assert_eq!(moved(&Document::new(1), s, 7, None).start, Ticks(BAR * 2 + 7));
    }

    #[test]
    fn a_looping_clip_grows_both_ways() {
        let c = clip(BAR, true);
        let s = span(BAR * 4, 0, BAR * 2);
        assert_eq!(trimmed(&Document::new(1), s, &c, true, BAR * 3, Some(Ticks(BAR))), span(BAR * 4, 0, BAR * 5));
        // the left edge pulled back a beat: the offset wraps to the last beat of the clip
        assert_eq!(
            trimmed(&Document::new(1), s, &c, false, -PPQ, Some(Ticks(PPQ))),
            span(BAR * 4 - PPQ, BAR - PPQ, BAR * 2 + PPQ)
        );
        // trimmed in from the left by a beat
        assert_eq!(
            trimmed(&Document::new(1), s, &c, false, PPQ, Some(Ticks(PPQ))),
            span(BAR * 4 + PPQ, PPQ, BAR * 2 - PPQ)
        );
    }

    #[test]
    fn a_one_shot_clip_stops_at_its_ends() {
        let c = clip(BAR * 2, false);
        let s = span(BAR, 0, BAR * 2);
        assert_eq!(trimmed(&Document::new(1), s, &c, true, BAR * 4, None).length, Ticks(BAR * 2));
        assert_eq!(trimmed(&Document::new(1), s, &c, false, -BAR, None), s);
        let t = trimmed(&Document::new(1), s, &c, false, PPQ, None);
        assert_eq!(t, span(BAR + PPQ, PPQ, BAR * 2 - PPQ));
    }

    #[test]
    fn trimming_keeps_a_minimum_length() {
        let c = clip(BAR, true);
        let s = span(0, 0, BAR);
        assert_eq!(trimmed(&Document::new(1), s, &c, true, -BAR * 2, Some(Ticks(PPQ))).length, Ticks(PPQ));
        assert_eq!(
            trimmed(&Document::new(1), s, &c, false, BAR * 2, Some(Ticks(PPQ))),
            span(BAR - PPQ, BAR - PPQ, PPQ)
        );
    }

    #[test]
    fn removing_the_last_placement_keeps_the_clip() {
        let doc = crate::fixture::fixture().doc;
        let p = doc.placements.values().next().unwrap();
        assert_eq!(remove_ops(&doc, p.id), vec![Op::RemovePlacement { id: p.id }]);
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("delete", remove_ops(&doc, p.id)).unwrap();
        assert!(h.doc().clips.contains_key(&p.clip));
    }

    #[test]
    fn a_copy_is_a_new_clip_that_plays_the_same_notes() {
        let doc = crate::fixture::fixture().doc;
        let p = *doc.placements.values().find(|p| !sat_modules::clip_sources(&doc, p.clip).is_empty()).unwrap();
        let to = Span { start: p.start + p.length, ..Span::of(&p) };
        let (id, pid, ops) = copy_ops(&doc, &p, to).unwrap();
        let mut h = sat_doc::History::new(doc, 10);
        h.apply("copy", ops).unwrap();
        let d = h.doc();
        assert_eq!(d.placements[&pid].start, to.start);
        let src = sat_doc::PortRef::new(sat_modules::clip_sources(d, p.clip)[0], "notes");
        assert_eq!(sat_modules::clip_sources(d, id), vec![src.module]);
        assert_eq!(
            sat_modules::effective_notes(d, src.module, id),
            sat_modules::effective_notes(d, src.module, p.clip)
        );
    }

    fn notes_placement(doc: &Document) -> Placement {
        *doc.placements
            .values()
            .find(|p| sat_modules::editing_source(doc, p.clip).is_some() && doc.clips[&p.clip].audio.is_none())
            .unwrap()
    }

    fn notes_of(doc: &Document, clip: ClipId) -> Vec<sat_doc::Note> {
        let src = sat_modules::editing_source(doc, clip).unwrap();
        sat_modules::effective_notes(doc, src, clip)
    }

    #[test]
    fn splitting_makes_two_clips_that_play_the_same_as_before() {
        let doc = crate::fixture::fixture().doc;
        let p = notes_placement(&doc);
        let at = p.start + Ticks(PPQ);
        assert!(split_ops(&doc, &p, p.start).is_none());
        let (right, ops) = split_ops(&doc, &p, at).unwrap();
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("split", ops).unwrap();
        let d = h.doc();
        assert_eq!(d.placements[&p.id].length, Ticks(PPQ));
        let r = d.placements[&right];
        assert_eq!((r.start, r.length), (at, p.length - Ticks(PPQ)));
        let clip = &doc.clips[&p.clip];
        assert_eq!(r.offset, wrap(clip, p.offset.0 + PPQ));
        assert_ne!(r.clip, p.clip);
        assert_eq!(notes_of(d, r.clip), notes_of(d, p.clip));
    }

    #[test]
    fn clearing_a_range_trims_and_keeps_both_ends() {
        let doc = crate::fixture::fixture().doc;
        let p = notes_placement(&doc);
        let track = doc.clips[&p.clip].track;
        let tracks: BTreeSet<TrackId> = [track].into();
        let (a, b) = (p.start + Ticks(PPQ), p.start + Ticks(PPQ * 2));
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("clear", clear_range(&doc, &tracks, a, b)).unwrap();
        let d = h.doc();
        assert!(placements_in(d, &tracks, a, b).is_empty());
        assert_eq!(d.placements[&p.id].start + d.placements[&p.id].length, a);
        let right: Vec<_> = placements_in(d, &tracks, b, b + Ticks(1));
        assert_eq!(right.len(), 1);
        assert_eq!(right[0].start + right[0].length, p.start + p.length);
    }

    #[test]
    fn copying_a_range_crops_at_its_edges() {
        let doc = crate::fixture::fixture().doc;
        let p = notes_placement(&doc);
        let track = doc.clips[&p.clip].track;
        let tracks: BTreeSet<TrackId> = [track].into();
        let (a, b) = (p.start + Ticks(PPQ), p.start + Ticks(PPQ * 2));
        let to = Ticks(BAR * 200);
        let (made, ops) = copy_range(&doc, &tracks, a, b, to);
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("dup", ops).unwrap();
        let d = h.doc();
        assert!(!made.is_empty());
        for id in made {
            let q = d.placements[&id];
            assert!(q.start >= to && q.start + q.length <= to + (b - a));
        }
    }

    #[test]
    fn a_notes_clip_moved_to_another_track_keeps_its_notes() {
        let doc = crate::fixture::fixture().doc;
        let p = notes_placement(&doc);
        let from = doc.clips[&p.clip].track;
        let order = clip_tracks(&doc);
        let target = *order.iter().find(|t| **t != from && doc.tracks[*t].source_zone.is_some()).unwrap();
        let before = notes_of(&doc, p.clip);
        let (pid, ops) = move_ops(&doc, &p, target, Span::of(&p)).unwrap();
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("move", ops).unwrap();
        let d = h.doc();
        assert!(!d.placements.contains_key(&p.id));
        let q = d.placements[&pid];
        assert_eq!(d.clips[&q.clip].track, target);
        assert_eq!((q.start, q.offset, q.length), (p.start, p.offset, p.length));
        let mut after = notes_of(d, q.clip);
        let mut want = before;
        after.sort_by_key(|n| (n.start, n.pitch));
        want.sort_by_key(|n| (n.start, n.pitch));
        assert_eq!(after.len(), want.len());
        assert!(after.iter().zip(&want).all(|(x, y)| x.start == y.start && x.pitch == y.pitch));
    }

    #[test]
    fn an_audio_clip_moves_across_tracks() {
        let doc = crate::fixture::fixture().doc;
        let p = *doc.placements.values().find(|p| doc.clips[&p.clip].audio.is_some()).unwrap();
        let from = doc.clips[&p.clip].track;
        let target = *clip_tracks(&doc).iter().find(|t| **t != from).unwrap();
        let (pid, ops) = move_ops(&doc, &p, target, Span::of(&p)).unwrap();
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("move", ops).unwrap();
        let d = h.doc();
        let c = &d.clips[&d.placements[&pid].clip];
        assert_eq!(c.track, target);
        assert_eq!(c.audio, doc.clips[&p.clip].audio);
    }

    #[test]
    fn pasting_onto_another_track_shifts_every_item_down_together() {
        let doc = crate::fixture::fixture().doc;
        let order = clip_tracks(&doc);
        let p = notes_placement(&doc);
        let from = doc.clips[&p.clip].track;
        let i = order.iter().position(|t| *t == from).unwrap();
        let onto = order[(i + 1) % order.len()];
        let cb = Clipboard::of(&doc, [p.id]);
        let (made, ops) = cb.paste(&doc, Ticks(BAR * 100), Some(onto));
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("paste", ops).unwrap();
        let d = h.doc();
        assert_eq!(made.len(), 1);
        let q = d.placements[&made[0]];
        assert_eq!(q.start, Ticks(BAR * 100));
        assert_eq!(d.clips[&q.clip].track, onto);
    }

    #[test]
    fn a_dropped_clip_trims_what_is_under_it() {
        let doc = crate::fixture::fixture().doc;
        let p = notes_placement(&doc);
        let track = doc.clips[&p.clip].track;
        // a copy dropped over the second half of p
        let to = Span { start: p.start + Ticks(p.length.0 / 2), ..Span::of(&p) };
        let (_, pid, ops) = copy_ops(&doc, &p, to).unwrap();
        let ops = with_room(&doc, ops, &[pid].into());
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("copy", ops).unwrap();
        let d = h.doc();
        let q = d.placements[&p.id];
        assert_eq!(q.start + q.length, to.start);
        let others = placements_in(d, &[track].into(), to.start, to.end());
        assert!(others.iter().all(|x| x.id == pid), "only the copy plays where it was dropped");
    }

    #[test]
    fn consolidating_keeps_every_note_where_it_played() {
        let doc = crate::fixture::fixture().doc;
        let p = notes_placement(&doc);
        let track = doc.clips[&p.clip].track;
        let ids: Vec<PlacementId> =
            doc.placements.values().filter(|q| doc.clips[&q.clip].track == track).map(|q| q.id).collect();
        let before: usize = ids.iter().map(|id| played_notes(&doc, &doc.placements[id]).unwrap().len()).sum();
        let (pid, ops) = consolidate_ops(&doc, &ids).unwrap();
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("join", ops).unwrap();
        let d = h.doc();
        assert_eq!(d.placements.values().filter(|q| d.clips[&q.clip].track == track).count(), 1);
        assert_eq!(played_notes(d, &d.placements[&pid]).unwrap().len(), before);
    }

    #[test]
    fn levels_follow_each_segments_curve() {
        use sat_doc::{Breakpoint, Curve};
        let bp = |t: i64, v: f32, curve: Curve| Breakpoint { tick: Ticks(t), value: v, curve };
        let pts = [bp(0, 0.0, Curve::Linear), bp(100, 1.0, Curve::Hold), bp(200, 0.0, Curve::Linear)];
        assert_eq!(level_at(&pts, -5.0), Some(0.0));
        assert_eq!(level_at(&pts, 50.0), Some(0.5));
        assert_eq!(level_at(&pts, 150.0), Some(1.0));
        assert_eq!(level_at(&pts, 900.0), Some(0.0));
        assert_eq!(level_at(&[], 0.0), None);
        // a cut starts at zero with the values at its edges
        let cut = cut_points(&pts, Ticks(50), Ticks(150));
        assert_eq!(cut.iter().map(|p| (p.tick.0, p.value)).collect::<Vec<_>>(), vec![(0, 0.5), (50, 1.0), (100, 1.0)]);
    }

    #[test]
    fn automation_clips_carry_each_lane_into_its_own_slot() {
        let doc = crate::fixture::fixture().doc;
        // the track whose module cutoff has an arrangement lane
        let lane = doc.lanes.values().find(|l| matches!(l.target, ParamTarget::Module { .. })).unwrap();
        let ParamTarget::Module { module, .. } = &lane.target else { unreachable!() };
        let track = doc.zones[&doc.modules[module].zone].track;
        let (start, end) = (Ticks(PPQ * 4 * 4), Ticks(PPQ * 4 * 8));
        let (id, ops) = automation_clip_ops(&doc, track, start, end, None).unwrap();
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("auto", ops).unwrap();
        let d = h.doc();
        let c = &d.clips[&id];
        assert_eq!((c.track, c.length, c.looped), (track, end - start, true));
        // one clip per lane, each an automation clip of its own lane
        let lanes: Vec<_> =
            crate::automation::track_lanes(&doc, track).into_iter().filter(|l| !l.points.is_empty()).collect();
        for l in &lanes {
            let clip = d.auto_clips(&l.target).next().expect("a clip per lane");
            assert!(d.auto_slots.values().any(|x| *x == clip.id), "in its lane's slot");
            assert!(d.inlet_cable(clip.id).is_none(), "plays no notes");
            assert!(!d.clips_on(track).any(|x| x.id == clip.id), "not one of the track's note clips");
        }
        let pts = d.auto_clips(&lane.target).next().unwrap().auto_points().unwrap();
        let want = level_at(&lane.points.iter().copied().collect::<Vec<_>>(), start.0 as f64).unwrap();
        assert_eq!(pts[0].value, want);
        // with every slot of the lane taken, a scene is added for it
        let mut d2 = d.clone();
        let n = d2.scenes.len();
        for _ in 0..n + 1 {
            let (_, ops) = automation_clip_ops(&d2, track, start, end, None).unwrap();
            let mut h = sat_doc::History::new(d2.clone(), 10);
            h.apply("auto", ops).unwrap();
            d2 = h.doc().clone();
        }
        assert!(d2.scenes.len() > n);
    }

    #[test]
    fn a_lane_range_becomes_a_placed_automation_clip() {
        let doc = crate::fixture::fixture().doc;
        let lane = doc.lanes.values().find(|l| matches!(l.target, ParamTarget::Module { .. })).unwrap();
        let (start, end) = (Ticks(PPQ * 4), Ticks(PPQ * 4 * 3));
        let (id, pid, ops) = lane_to_clip_ops(&doc, lane.id, start, end).unwrap();
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("auto", ops).unwrap();
        let d = h.doc();
        assert_eq!(d.clips[&id].auto.as_ref(), Some(&lane.target));
        assert_eq!((d.placements[&pid].start, d.placements[&pid].length), (start, end - start));
        assert_eq!(d.lanes[&lane.id].points, lane.points, "the lane keeps its points");
        // an empty new clip starts flat at the parameter's value
        let (c2, ops) = auto_clip_ops(d, &lane.target, Ticks(PPQ * 4), Vec::new(), None).unwrap();
        let mut h = sat_doc::History::new(d.clone(), 10);
        h.apply("auto", ops).unwrap();
        assert_eq!(h.doc().clips[&c2].auto_points().unwrap().len(), 1);
    }
}
