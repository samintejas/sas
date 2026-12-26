//! Drawing and editing how a note moves while it sounds: its bend,
//! pressure and slide curves, in the lane under the piano roll's notes,
//! each drawn across the note it belongs to.

use sat_doc::sat_time::Ticks;
use sat_doc::*;
use vello::kurbo::Point;

use crate::automation;
use crate::piano_roll::RollLayout;

/// Bend ranges the lane can show, in semitones either way.
pub const BEND_RANGES: [f32; 4] = [2.0, 12.0, 24.0, Dim::MAX_BEND];

/// The bend range the lane shows: `want`, or the next one that fits every
/// bend in `notes`.
pub fn bend_range(doc: &Document, notes: &[Note], want: f32) -> f32 {
    let far = notes
        .iter()
        .filter_map(|n| doc.curves_of(&n.expr))
        .flat_map(|c| c.bend.iter())
        .fold(want, |m, p| m.max(p.value.abs()));
    BEND_RANGES.into_iter().find(|r| *r >= far).unwrap_or(Dim::MAX_BEND)
}

/// The next bend range a click on its label picks.
pub fn next_range(range: f32) -> f32 {
    let i = BEND_RANGES.iter().position(|r| *r > range).unwrap_or(0);
    BEND_RANGES[i]
}

/// A value's height in the lane, 0–1.
pub fn pos_of(dim: Dim, value: f32, bend: f32) -> f64 {
    match dim {
        Dim::Bend => (value as f64 / bend as f64 + 1.0) / 2.0,
        _ => value as f64,
    }
}

/// The value at height `pos`; a bend lands on whole semitones unless `free`.
pub fn value_at(dim: Dim, pos: f64, bend: f32, free: bool) -> f32 {
    let pos = pos.clamp(0.0, 1.0) as f32;
    match dim {
        Dim::Bend if free => ((pos * 2.0 - 1.0) * bend * 100.0).round() / 100.0,
        Dim::Bend => ((pos * 2.0 - 1.0) * bend).round(),
        _ => (pos * 100.0).round() / 100.0,
    }
}

/// How a value reads.
pub fn fmt(dim: Dim, value: f32) -> String {
    match dim {
        Dim::Bend if value.fract() == 0.0 => format!("{value:+.0} st"),
        Dim::Bend => format!("{value:+.2} st"),
        _ => format!("{:.0}%", value * 100.0),
    }
}

/// The points of `note`'s curve.
pub fn points(doc: &Document, note: &Note, dim: Dim) -> Vec<Breakpoint> {
    doc.curves_of(&note.expr).map_or_else(Vec::new, |c| c.get(dim).iter().copied().collect())
}

/// Where the points of `note`'s curve are on screen: (index, place), only
/// those the note reaches.
pub fn on_screen(doc: &Document, l: &RollLayout, note: &Note, dim: Dim, bend: f32) -> Vec<(usize, Point)> {
    let skip = note.expr.skip;
    points(doc, note, dim)
        .iter()
        .enumerate()
        .filter(|(_, p)| p.tick >= skip && p.tick <= skip + note.len)
        .map(|(i, p)| {
            let y = automation::y_of(l.vel, pos_of(dim, p.value, bend));
            (i, Point::new(l.x_of(note.start + p.tick - skip), y))
        })
        .collect()
}

/// `note`'s curve as a line on screen, with height given by `y`.
pub fn line(doc: &Document, l: &RollLayout, note: &Note, dim: Dim, y: impl Fn(f32) -> f64) -> Vec<Point> {
    let Some(c) = doc.curves_of(&note.expr).filter(|c| !c.get(dim).is_empty()) else { return Vec::new() };
    let skip = note.expr.skip;
    // every few pixels, and at each point so corners stay sharp
    let step = ((3.0 / l.px_per_tick) as i64).max(1);
    let mut at: Vec<i64> = (0..note.len.0).step_by(step as usize).collect();
    for p in c.get(dim) {
        let t = (p.tick - skip).0;
        if (0..note.len.0).contains(&t) {
            // a held value jumps at the next point
            at.extend([(t - 1).max(0), t]);
        }
    }
    at.push(note.len.0);
    at.sort_unstable();
    at.dedup();
    at.into_iter().map(|t| Point::new(l.x_of(note.start + Ticks(t)), y(c.value(dim, skip + Ticks(t))))).collect()
}

/// The note a press in the lane at `x` is about: one sounding there, a
/// selected one first, then the last to start.
pub fn note_at(notes: &[Note], selected: &[usize], tick: Ticks) -> Option<usize> {
    let under = notes.iter().enumerate().filter(|(_, n)| n.start <= tick && tick < n.start + n.len);
    under.max_by_key(|(i, n)| (selected.contains(i), n.start)).map(|(i, _)| i)
}

/// `points` with one more at `tick`. The first bend of a note leaves it in
/// tune at its start.
pub fn insert(points: &[Breakpoint], dim: Dim, tick: Ticks, value: f32) -> (Vec<Breakpoint>, usize) {
    if dim == Dim::Bend && points.is_empty() && tick > Ticks::ZERO {
        let start = Breakpoint { tick: Ticks::ZERO, value: 0.0, curve: Curve::Linear };
        return automation::insert(&[start], tick, value);
    }
    automation::insert(points, tick, value)
}

/// The edits that give note `index` of `notes` (the pattern of `module` in
/// `clip`) these points, as curves of its own named `id`: other notes that
/// shared its curves keep theirs. A drag passes the same `id` throughout.
pub fn set_ops(
    doc: &Document,
    (module, clip): (ModuleId, ClipId),
    notes: &[Note],
    index: usize,
    id: CurveId,
    dim: Dim,
    points: &[Breakpoint],
) -> Vec<Op> {
    let Some(note) = notes.get(index) else { return Vec::new() };
    let mut curves = doc.curves_of(&note.expr).cloned().unwrap_or_default();
    // a flat zero is no curve at all
    let flat = points.iter().all(|p| p.value == 0.0);
    *curves.get_mut(dim) = if flat && points.len() < 2 { im::Vector::new() } else { points.iter().copied().collect() };
    let mut ops = Vec::new();
    let mut n = *note;
    if curves.is_empty() {
        (n.expr.curves, n.expr.skip) = (None, Ticks::ZERO);
    } else {
        ops.push(Op::SetCurves { id, curves });
        n.expr.curves = Some(id);
    }
    if n != *note {
        let mut all: im::Vector<Note> = notes.iter().copied().collect();
        all.set(index, n);
        ops.push(Op::WritePattern { module, clip, notes: all });
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_and_values_match() {
        assert_eq!(pos_of(Dim::Bend, 0.0, 12.0), 0.5);
        assert_eq!(value_at(Dim::Bend, 1.0, 12.0, false), 12.0);
        assert_eq!(value_at(Dim::Bend, pos_of(Dim::Bend, -5.0, 24.0), 24.0, false), -5.0);
        assert_eq!(value_at(Dim::Bend, 0.51, 12.0, false), 0.0, "lands on semitones");
        assert_eq!(value_at(Dim::Bend, 0.51, 12.0, true), 0.24);
        assert_eq!(value_at(Dim::Slide, 0.256, 12.0, false), 0.26);
        assert_eq!((next_range(2.0), next_range(12.0), next_range(48.0)), (12.0, 24.0, 2.0));
        assert_eq!((fmt(Dim::Bend, 2.0), fmt(Dim::Pressure, 0.5)), ("+2 st".into(), "50%".into()));
    }

    #[test]
    fn a_first_bend_starts_in_tune_and_edits_leave_copies_alone() {
        let d = crate::demo::demo();
        let mut doc = d.doc;
        let clip = d.selected;
        let module = sat_modules::editing_source(&doc, clip).unwrap();
        let n = Note { start: Ticks(0), len: Ticks(960), pitch: 60, velocity: 1.0, chance: 1.0, expr: Expr::NONE };
        let (v, i) = insert(&[], Dim::Bend, Ticks(480), 2.0);
        assert_eq!((v.len(), i, v[0].value), (2, 1, 0.0));
        assert_eq!(insert(&[], Dim::Pressure, Ticks(480), 0.5).0.len(), 1);
        let first = CurveId::new();
        let run = |doc: &mut Document, ops: Vec<Op>| ops.into_iter().for_each(|o| drop(apply(doc, o).unwrap()));
        let ops = set_ops(&doc, (module, clip), &[n], 0, first, Dim::Bend, &v);
        run(&mut doc, ops);
        let mut two: Vec<Note> = doc.pattern(module, clip).unwrap().notes.iter().copied().collect();
        // copied, then the copy bent further: the first keeps its bend
        two.push(Note { start: Ticks(960), ..two[0] });
        let (w, _) = insert(&v, Dim::Bend, Ticks(480), 5.0);
        let ops = set_ops(&doc, (module, clip), &two, 1, CurveId::new(), Dim::Bend, &w);
        run(&mut doc, ops);
        let notes: Vec<Note> = doc.pattern(module, clip).unwrap().notes.iter().copied().collect();
        assert_eq!(bend_range(&doc, &notes, 2.0), 12.0);
        let at = |k: usize| doc.curves_of(&notes[k].expr).unwrap().value(Dim::Bend, Ticks(480));
        assert_eq!((at(0), at(1)), (2.0, 5.0));
        // its last point gone, the note is plain again
        let ops = set_ops(&doc, (module, clip), &notes, 0, CurveId::new(), Dim::Bend, &[]);
        run(&mut doc, ops);
        assert!(doc.pattern(module, clip).unwrap().notes[0].expr.is_none());
        // a chord: the selected note first
        let chord = [n, Note { pitch: 64, ..n }];
        assert_eq!(note_at(&chord, &[0], Ticks(10)), Some(0));
        assert_eq!(note_at(&chord, &[], Ticks(2_000)), None);
    }
}
