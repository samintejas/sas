//! Turning notes played on a controller into clips.
//!
//! While recording, the engine hands back every controller message with
//! the timeline position it played at. When recording stops, the messages
//! become notes (the sustain pedal lengthens the notes it holds, since the
//! piano roll has no pedal lane), optionally quantized, and land on each
//! armed track that plays notes, as in Live's arrangement recording:
//!
//! - **replace** (the default): a new clip covering the recorded bars,
//!   placed over whatever was there;
//! - **overdub**: notes go into the clips already under them; only notes
//!   where there is no clip get a new one.
//!
//! What a finger does to a note while holding it (bend, pressure, slide)
//! becomes the note's own curves, thinned to the points that matter.
//!
//! With the loop on, every pass round the loop lands in the same clip
//! (the loop's range), so a part can be built up pass by pass.

use std::collections::{BTreeMap, BTreeSet};

use sat_doc::sat_time::{MeterMap, Ticks};
use sat_doc::*;
use sat_engine::MidiIn;

/// The shortest note a quick tap records as.
pub const MIN_NOTE: Ticks = Ticks(sat_doc::sat_time::PPQ / 32);

/// A controller message at a timeline position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Played {
    /// Where it played.
    pub at: Ticks,
    /// The message.
    pub msg: MidiIn,
}

/// What was recorded and how to lay it down.
#[derive(Debug, Clone, PartialEq)]
pub struct Take {
    /// The messages in the order they came.
    pub played: Vec<Played>,
    /// Where recording started.
    pub start: Ticks,
    /// Where it stopped (past the loop end if it went round the loop).
    pub end: Ticks,
    /// The loop, if the transport looped and recording went round it.
    pub looping: Option<(Ticks, Ticks)>,
    /// Snap note starts to this grid (`None`: as played).
    pub quantize: Option<Ticks>,
    /// Add to the clips there instead of replacing them.
    pub overdub: bool,
}

/// How far a recorded curve may be from what was played, per [`Dim`].
const CLOSE: [f32; 3] = [0.03, 0.01, 0.01];
/// A value held longer than this before it moves is held in the curve too,
/// rather than sloping all the way to the next one.
const STILL: Ticks = Ticks(sat_doc::sat_time::PPQ / 48);

/// A note being played.
struct Held {
    start: Ticks,
    velocity: f32,
    /// Each dimension's values so far, from the note's start.
    moves: [Vec<Breakpoint>; 3],
}

impl Held {
    fn new(start: Ticks, velocity: f32) -> Held {
        Held { start, velocity, moves: Default::default() }
    }

    fn touch(&mut self, dim: u8, at: Ticks, value: f32) {
        let Some(m) = self.moves.get_mut(dim as usize) else { return };
        let (lo, hi) = Dim::ALL[dim as usize].range();
        let value = value.clamp(lo, hi);
        let tick = Ticks((at - self.start).0.max(0));
        let point = |tick, value| Breakpoint { tick, value, curve: Curve::Linear };
        if m.is_empty() && tick.0 > 0 {
            m.push(point(Ticks::ZERO, 0.0));
        }
        match m.last().copied() {
            // the last of several values at one time counts
            Some(l) if tick <= l.tick => {
                m.pop();
                m.push(point(l.tick, value));
            }
            Some(l) if (tick - l.tick) > STILL => {
                m.push(point(tick - STILL, l.value));
                m.push(point(tick, value));
            }
            _ => m.push(point(tick, value)),
        }
    }

    /// Its curves, if it moved at all.
    fn curves(self) -> Option<NoteCurves> {
        let mut c = NoteCurves::default();
        for ((dim, m), close) in Dim::ALL.into_iter().zip(&self.moves).zip(CLOSE) {
            if m.iter().any(|p| p.value.abs() > close) {
                *c.get_mut(dim) = thinned(m, close).into();
            }
        }
        (!c.is_empty()).then_some(c)
    }
}

/// The fewest of `points` whose straight lines stay within `close` of all of
/// them (Ramer–Douglas–Peucker, in value only).
pub fn thinned(points: &[Breakpoint], close: f32) -> Vec<Breakpoint> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((a, b)) = spans.pop() {
        let (p, q) = (points[a], points[b]);
        let span = (q.tick - p.tick).0.max(1) as f32;
        let off = |i: usize| {
            let x = (points[i].tick - p.tick).0 as f32 / span;
            (points[i].value - (p.value + (q.value - p.value) * x)).abs()
        };
        if let Some(far) = (a + 1..b).max_by(|i, j| off(*i).total_cmp(&off(*j)))
            && off(far) > close
        {
            keep[far] = true;
            spans.extend([(a, far), (far, b)]);
        }
    }
    let mut out: Vec<Breakpoint> = points.iter().zip(&keep).filter(|(_, k)| **k).map(|(p, _)| *p).collect();
    // one value throughout is one point
    if out.iter().all(|p| (p.value - out[0].value).abs() <= close) {
        out.truncate(1);
    }
    out
}

/// Pairs the messages into notes at timeline ticks, and the ops that add
/// the curves those notes play. The pedal holds notes released while it is
/// down until it comes up; notes still held at `end` stop there. With a
/// loop, a note held across the wrap stops at the loop end.
pub fn notes(played: &[Played], end: Ticks, looping: Option<(Ticks, Ticks)>) -> (Vec<Note>, Vec<Op>) {
    let (mut out, mut curves) = (Vec::new(), Vec::new());
    let mut held: BTreeMap<u8, Held> = BTreeMap::new();
    let mut sustained: BTreeSet<u8> = BTreeSet::new();
    let mut pedal = false;
    let mut finish = |pitch: u8, h: Held, at: Ticks| {
        let (start, velocity) = (h.start, h.velocity);
        let at = match looping {
            Some((_, b)) if at < start => b,
            _ => at,
        };
        let len = Ticks((at - start).0.max(MIN_NOTE.0));
        let id = h.curves().map(|c| {
            let id = CurveId::new();
            curves.push(Op::SetCurves { id, curves: c });
            id
        });
        out.push(Note { start, len, pitch, velocity, chance: 1.0, expr: Expr { curves: id, ..Expr::NONE } });
    };
    for p in played {
        match p.msg {
            MidiIn::Note { pitch, velocity, on: true } => {
                if let Some(h) = held.remove(&pitch) {
                    finish(pitch, h, p.at);
                }
                sustained.remove(&pitch);
                held.insert(pitch, Held::new(p.at, velocity));
            }
            MidiIn::Note { pitch, on: false, .. } => {
                if pedal {
                    sustained.insert(pitch);
                } else if let Some(h) = held.remove(&pitch) {
                    finish(pitch, h, p.at);
                }
            }
            MidiIn::Touch { pitch, dim, value } => {
                // (a note held past the loop's end stops there)
                if let Some(h) = held.get_mut(&pitch)
                    && p.at >= h.start
                {
                    h.touch(dim, p.at, value);
                }
            }
            MidiIn::Sustain(on) => {
                pedal = on;
                if !on {
                    for pitch in std::mem::take(&mut sustained) {
                        if let Some(h) = held.remove(&pitch) {
                            finish(pitch, h, p.at);
                        }
                    }
                }
            }
            MidiIn::AllOff => {
                for (pitch, h) in std::mem::take(&mut held) {
                    finish(pitch, h, p.at);
                }
                sustained.clear();
                pedal = false;
            }
        }
    }
    let end = looping.map_or(end, |(_, b)| end.min(b));
    for (pitch, h) in held {
        let at = end.max(h.start);
        finish(pitch, h, at);
    }
    out.sort_by_key(|n| (n.start, n.pitch));
    (out, curves)
}

/// Note starts snapped to the nearest step of `grid`, lengths kept.
pub fn quantized(mut notes: Vec<Note>, grid: Ticks) -> Vec<Note> {
    let g = grid.0.max(1);
    for n in &mut notes {
        n.start = Ticks(((n.start.0 as f64 / g as f64).round() as i64) * g);
    }
    notes.sort_by_key(|n| (n.start, n.pitch));
    notes
}

/// The module that holds a clip's notes, if it is a piano roll.
fn roll_of(doc: &Document, clip: ClipId) -> Option<ModuleId> {
    let m = sat_modules::editing_source(doc, clip)?;
    (doc.modules.get(&m)?.kind == sat_modules::PIANO_ROLL).then_some(m)
}

/// The piano roll on a track's source grid that waits for its first clip,
/// if it has one.
fn track_roll(doc: &Document, track: TrackId) -> Option<ModuleId> {
    let g = doc.tracks.get(&track)?.source_zone?;
    doc.modules_on(g).find(|m| m.kind == sat_modules::PIANO_ROLL && m.clip.is_none()).map(|m| m.id)
}

/// Whether `track` records notes rather than audio: a track with an
/// place for an instrument and no audio recorder, unless it has audio
/// clips and no instrument.
pub fn records_notes(doc: &Document, track: TrackId) -> bool {
    let Some(t) = doc.tracks.get(&track).filter(|t| t.kind == TrackKind::Track) else { return false };
    let Some(zone) = t.instrument_zone else { return false };
    if sat_modules::recorder(doc, track).is_some() {
        return false;
    }
    // one with audio clips and nothing to play notes on goes on with audio
    doc.modules_on(zone).next().is_some() || !doc.clips_on(track).any(|c| c.audio.is_some())
}

fn bar_floor(m: &MeterMap, t: Ticks) -> Ticks {
    m.bar_start(m.bar_beat(t).bar)
}

fn bar_ceil(m: &MeterMap, t: Ticks) -> Ticks {
    let f = bar_floor(m, t);
    if f == t { t } else { m.bar_start(m.bar_beat(t).bar + 1) }
}

/// The edits that lay `take` down on `track`, and the clip it made (if any).
pub fn record_ops(doc: &Document, track: TrackId, take: &Take) -> (Option<ClipId>, Vec<Op>) {
    let Some(tr) = doc.tracks.get(&track).filter(|t| t.kind == TrackKind::Track) else { return (None, Vec::new()) };
    let Ok(meter) = doc.meter_map() else { return (None, Vec::new()) };
    let (mut played, mut ops) = notes(&take.played, take.end, take.looping);
    if let Some(q) = take.quantize {
        played = quantized(played, q);
    }
    if played.is_empty() {
        return (None, Vec::new());
    }
    let mut left = Vec::new();
    if take.overdub {
        // each note into the clip under it, at the clip's own time
        let mut into: BTreeMap<(ModuleId, ClipId), Vec<Note>> = BTreeMap::new();
        for n in played {
            let under = doc.placements.values().find_map(|p| {
                let c = doc.clips.get(&p.clip).filter(|c| c.track == track && c.audio.is_none())?;
                if n.start < p.start || n.start >= p.start + p.length {
                    return None;
                }
                let m = roll_of(doc, c.id)?;
                let mut rel = (n.start - p.start + p.offset).0;
                if c.looped && c.length.0 > 0 {
                    rel = rel.rem_euclid(c.length.0);
                }
                Some(((m, c.id), Ticks(rel)))
            });
            match under {
                Some((k, rel)) => into.entry(k).or_default().push(Note { start: rel, ..n }),
                None => left.push(n),
            }
        }
        for ((m, c), add) in into {
            let mut all: Vec<Note> = doc.pattern(m, c).map(|p| p.notes.iter().copied().collect()).unwrap_or_default();
            all.extend(add);
            all.sort_by_key(|n| (n.start, n.pitch));
            ops.push(Op::WritePattern { module: m, clip: c, notes: all.into_iter().collect() });
        }
        if left.is_empty() {
            return (None, ops);
        }
    } else {
        left = played;
    }
    // a new clip over the recorded bars (the loop, when it went round)
    let (a, b) = match take.looping {
        Some(lp) => lp,
        None => {
            let first = left.iter().map(|n| n.start).min().unwrap_or(take.start).min(take.start);
            let last = left.iter().map(|n| n.start + n.len).max().unwrap_or(take.end).max(take.end);
            (bar_floor(&meter, first), bar_ceil(&meter, last))
        }
    };
    let (a, b) = if take.overdub {
        // only the bars the notes need
        let first = left.iter().map(|n| n.start).min().unwrap_or(a);
        let last = left.iter().map(|n| n.start + n.len).max().unwrap_or(b);
        (bar_floor(&meter, first.max(a)), bar_ceil(&meter, last.min(b).max(first + MIN_NOTE)))
    } else {
        (a, b)
    };
    if b <= a {
        return (None, ops);
    }
    // its notes go into a piano roll of its own
    let Some((roll, add)) = roll_for(doc, track) else { return (None, Vec::new()) };
    ops.extend(add);
    let id = ClipId::new();
    let n = doc.clips_on(track).count();
    let pid = PlacementId::new();
    let mut new = vec![
        Op::AddClip {
            id,
            track,
            name: format!("rec {}", n + 1),
            color: tr.color,
            length: b - a,
            looped: false,
            seed: 1,
        },
        Op::AddPlacement { id: pid, clip: id, start: a, offset: Ticks::ZERO, length: b - a },
    ];
    new.extend(sat_modules::play_ops(doc, track, roll, id));
    let notes: im::Vector<Note> = left
        .into_iter()
        .filter(|n| n.start >= a && n.start < b)
        .map(|n| Note { start: n.start - a, len: n.len.min(b - n.start), ..n })
        .collect();
    new.push(Op::WritePattern { module: roll, clip: id, notes });
    let mut batch = crate::arrange_edit::Batch::new(doc);
    if !batch.push(ops) || !batch.push(new) {
        return (None, Vec::new());
    }
    if !take.overdub {
        // what was under the new clip makes room for it
        let d = batch.doc();
        let room = crate::arrange_edit::clear_range_except(d, &[track].into(), a, b, &[pid].into());
        batch.push(room);
    }
    (Some(id), batch.ops)
}

/// Notes played a little before a launcher recording starts still land
/// on its first beat (players often come in early).
pub const EARLY: Ticks = Ticks(sat_doc::sat_time::PPQ / 8);

/// The notes of a launcher recording from `start` to `end` (linear
/// timeline ticks, the loop unwrapped), relative to `start` and quantized,
/// and the ops that add their curves.
pub fn slot_notes(played: &[Played], start: Ticks, end: Ticks, quantize: Option<Ticks>) -> (Vec<Note>, Vec<Op>) {
    let (all, curves) = notes(played, end, None);
    let mut out: Vec<Note> = all
        .into_iter()
        .filter(|n| n.start >= start - EARLY && n.start < end)
        .map(|n| {
            let s = n.start.max(start);
            Note { start: s - start, len: n.len.min(end - s), expr: n.expr.from(s - n.start), ..n }
        })
        .collect();
    if let Some(q) = quantize {
        out = quantized(out, q).into_iter().map(|n| Note { start: n.start.min(end - start - MIN_NOTE), ..n }).collect();
    }
    (out, curves)
}

/// A piano roll for a new clip on `track`, and the op that adds it unless
/// one is there waiting for a clip.
fn roll_for(doc: &Document, track: TrackId) -> Option<(ModuleId, Option<Op>)> {
    if let Some(m) = track_roll(doc, track) {
        return Some((m, None));
    }
    let g = doc.tracks.get(&track)?.source_zone?;
    // (nothing else of the new clip's is there to number it after)
    let (id, op) = sat_modules::add_module_in(doc, g, sat_modules::PIANO_ROLL, (40.0, 40.0), Some(ClipId::new()));
    Some((id, Some(op)))
}

/// Ops that give `clip`, new on `track`, something to play: the first note
/// module there that waits for a clip, else a piano roll of its own. None
/// on a track without an instrument, or on an audio track.
pub fn first_source(doc: &Document, track: TrackId, clip: ClipId) -> Vec<Op> {
    let zone = doc.tracks.get(&track).and_then(|t| t.source_zone);
    let mut waits = zone.into_iter().flat_map(|z| doc.modules_on(z));
    if let Some(m) = waits.find(|m| m.clip.is_none() && sat_modules::gives_notes(&m.kind)) {
        return sat_modules::play_ops(doc, track, m.id, clip);
    }
    if !records_notes(doc, track) {
        return Vec::new();
    }
    let Some((roll, add)) = roll_for(doc, track) else { return Vec::new() };
    add.into_iter().chain(sat_modules::play_ops(doc, track, roll, clip)).collect()
}

/// The ops for a new looping clip in launcher slot (`scene`, `track`),
/// `len` long, holding `notes` (relative to its start, with the ops that
/// add their curves); its id and the ops.
pub fn slot_clip_ops(
    doc: &Document,
    track: TrackId,
    scene: SceneId,
    (notes, curves): (Vec<Note>, Vec<Op>),
    len: Ticks,
) -> Option<(ClipId, Vec<Op>)> {
    let tr = doc.tracks.get(&track).filter(|t| t.kind == TrackKind::Track)?;
    let (roll, add) = roll_for(doc, track)?;
    let id = ClipId::new();
    let n = doc.clips_on(track).count();
    let mut ops: Vec<Op> = curves.into_iter().chain(add).collect();
    ops.extend([Op::AddClip {
        id,
        track,
        name: format!("rec {}", n + 1),
        color: tr.color,
        length: len,
        looped: true,
        seed: 1,
    }]);
    ops.extend(sat_modules::play_ops(doc, track, roll, id));
    ops.extend([
        Op::WritePattern { module: roll, clip: id, notes: notes.into_iter().collect() },
        Op::SetSlot { scene, track, clip: Some(id) },
    ]);
    Some((id, ops))
}

/// The op that adds `notes` played over a launched clip (linear ticks,
/// the clip having started at `started`) into it, wrapped round its length.
pub fn overdub_clip_ops(
    doc: &Document,
    clip: ClipId,
    started: Ticks,
    played: &[Played],
    end: Ticks,
    quantize: Option<Ticks>,
) -> Vec<Op> {
    let Some(c) = doc.clips.get(&clip) else { return Vec::new() };
    let Some(m) = roll_of(doc, clip) else { return Vec::new() };
    let len = c.length.0.max(1);
    let (mut add, mut ops) = notes(played, end, None);
    if let Some(q) = quantize {
        // on the clip's own grid
        add = quantized(add.into_iter().map(|n| Note { start: n.start - started, ..n }).collect(), q)
            .into_iter()
            .map(|n| Note { start: n.start + started, ..n })
            .collect();
    }
    if add.is_empty() {
        return Vec::new();
    }
    let mut all: Vec<Note> = doc.pattern(m, clip).map(|p| p.notes.iter().copied().collect()).unwrap_or_default();
    for n in add {
        let rel = (n.start - started).0.rem_euclid(len);
        all.push(Note { start: Ticks(rel), len: Ticks(n.len.0.min(len)), ..n });
    }
    all.sort_by_key(|n| (n.start, n.pitch));
    ops.push(Op::WritePattern { module: m, clip, notes: all.into_iter().collect() });
    ops
}

/// Turns loop-wrapped timeline positions back into a straight line: each
/// time a position jumps back by more than half the loop, a loop length
/// is added from then on.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Unwrap {
    /// The loop's length (zero: no loop).
    pub loop_len: Ticks,
    off: i64,
    prev: Option<i64>,
}

impl Unwrap {
    /// For a loop `loop_len` long (zero: none).
    pub fn new(loop_len: Ticks) -> Unwrap {
        Unwrap { loop_len, off: 0, prev: None }
    }

    /// `t` on the straight line.
    pub fn at(&mut self, t: Ticks) -> Ticks {
        let l = self.loop_len.0;
        if let Some(p) = self.prev
            && l > 0
            && t.0 + self.off < p - l / 2
        {
            self.off += l;
        }
        let v = t.0 + self.off;
        self.prev = Some(self.prev.map_or(v, |p| p.max(v)));
        Ticks(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(at: i64, pitch: u8) -> Played {
        Played { at: Ticks(at), msg: MidiIn::Note { pitch, velocity: 0.5, on: true } }
    }

    fn off(at: i64, pitch: u8) -> Played {
        Played { at: Ticks(at), msg: MidiIn::Note { pitch, velocity: 0.0, on: false } }
    }

    fn pedal(at: i64, down: bool) -> Played {
        Played { at: Ticks(at), msg: MidiIn::Sustain(down) }
    }

    #[test]
    fn messages_pair_into_notes_and_the_pedal_holds_them() {
        let (n, _) = notes(
            &[on(0, 60), on(100, 64), off(200, 60), pedal(250, true), off(300, 64), pedal(900, false)],
            Ticks(2000),
            None,
        );
        assert_eq!(
            n.iter().map(|n| (n.start.0, n.len.0, n.pitch)).collect::<Vec<_>>(),
            vec![(0, 200, 60), (100, 800, 64)]
        );
        assert_eq!(n[0].velocity, 0.5);
        // still held when recording stops
        let (n, _) = notes(&[on(500, 67)], Ticks(800), None);
        assert_eq!((n[0].start.0, n[0].len.0), (500, 300));
        // held across the loop's wrap: stops at the loop end
        let (n, _) = notes(&[on(3000, 60), off(100, 60)], Ticks(4000), Some((Ticks(0), Ticks(3840))));
        assert_eq!((n[0].start.0, n[0].len.0), (3000, 840));
        // a quick tap still has some length
        let (n, _) = notes(&[on(10, 60), off(10, 60)], Ticks(100), None);
        assert_eq!(n[0].len, MIN_NOTE);
    }

    fn touch(at: i64, pitch: u8, dim: u8, value: f32) -> Played {
        Played { at: Ticks(at), msg: MidiIn::Touch { pitch, dim, value } }
    }

    #[test]
    fn what_a_finger_does_becomes_the_notes_curves() {
        // two notes held together, each moved on its own: one bends up in a
        // straight line after a while, one is only pressed
        let mut p = vec![on(100, 60), on(100, 64), touch(100, 64, 1, 0.5)];
        p.extend((0..=100).map(|k| touch(1_000 + k * 4, 60, 0, k as f32 * 0.02)));
        p.extend([touch(1_500, 64, 1, 0.503), touch(1_600, 70, 0, 9.0), off(2_000, 60), off(2_000, 64)]);
        let (n, ops) = notes(&p, Ticks(4_000), None);
        assert_eq!((n.len(), ops.len()), (2, 2));
        let of = |n: &Note| {
            let id = n.expr.curves.unwrap();
            ops.iter().find(|o| matches!(o, Op::SetCurves { id: i, .. } if *i == id)).cloned()
        };
        let Some(Op::SetCurves { curves: a, .. }) = of(&n[0]) else { panic!() };
        assert!((3..6).contains(&a.bend.len()), "a straight bend is a few points: {}", a.bend.len());
        assert!(a.pressure.is_empty() && a.slide.is_empty());
        assert!(a.value(Dim::Bend, Ticks(850)).abs() < 0.05, "flat until it bends");
        assert!((a.value(Dim::Bend, Ticks(1_100)) - 1.0).abs() < 0.05);
        assert!((a.value(Dim::Bend, Ticks(1_500)) - 2.0).abs() < 0.05);
        let Some(Op::SetCurves { curves: b, .. }) = of(&n[1]) else { panic!() };
        assert_eq!((b.pressure.len(), b.pressure[0].value), (1, 0.5), "held pressure is one point");
        // a recording keeps them, and one that starts late starts part way in
        let (cut, _) = slot_notes(&p, Ticks(150), Ticks(4_000), None);
        assert_eq!((cut[0].start.0, cut[0].expr.skip.0), (0, 50));
    }

    #[test]
    fn quantize_snaps_starts_to_the_nearest_step() {
        let (n, _) = notes(&[on(130, 60), off(400, 60), on(350, 62), off(500, 62)], Ticks(1000), None);
        let q = quantized(n, Ticks(240));
        assert_eq!(q.iter().map(|n| (n.start.0, n.len.0)).collect::<Vec<_>>(), vec![(240, 270), (240, 150)]);
    }

    fn doc_with_track() -> (Document, TrackId) {
        let mut doc = Document::new(5);
        let (t, op) = Op::add_track("keys", None, 0);
        apply(&mut doc, op).unwrap();
        (doc, t)
    }

    fn run(doc: &mut Document, ops: Vec<Op>) {
        for op in ops {
            apply(doc, op).unwrap();
        }
    }

    fn take(played: Vec<Played>, start: i64, end: i64) -> Take {
        Take { played, start: Ticks(start), end: Ticks(end), looping: None, quantize: None, overdub: false }
    }

    fn clip_notes(doc: &Document, c: ClipId) -> Vec<(i64, u8)> {
        let m = roll_of(doc, c).expect("a piano roll");
        doc.pattern(m, c).unwrap().notes.iter().map(|n| (n.start.0, n.pitch)).collect()
    }

    const BAR: i64 = sat_doc::sat_time::PPQ * 4;

    #[test]
    fn a_take_becomes_a_clip_over_the_bars_it_played_in() {
        let (mut doc, t) = doc_with_track();
        assert!(records_notes(&doc, t));
        let (c, ops) = record_ops(
            &doc,
            t,
            &take(vec![on(BAR + 100, 60), off(BAR + 400, 60), on(BAR * 2 + 10, 64)], BAR, BAR * 2 + 500),
        );
        run(&mut doc, ops);
        let c = c.expect("a clip");
        let p = doc.placements.values().find(|p| p.clip == c).unwrap();
        assert_eq!((p.start.0, p.length.0), (BAR, BAR * 2), "bars 2 and 3");
        assert_eq!(clip_notes(&doc, c), vec![(100, 60), (BAR + 10, 64)]);
        let roll = roll_of(&doc, c).expect("a piano roll");
        assert_eq!(doc.modules[&roll].clip, Some(c), "of its own");
        // nothing played: nothing changes
        assert_eq!(record_ops(&doc, t, &take(vec![], 0, BAR)), (None, vec![]));
    }

    #[test]
    fn a_track_with_audio_and_no_instrument_records_audio() {
        let d = crate::demo::demo();
        let named = |n: &str| d.doc.tracks.values().find(|t| t.name == n).unwrap().id;
        assert!(!records_notes(&d.doc, named("fx")));
        assert!(records_notes(&d.doc, named("lead")) && records_notes(&d.doc, named("voice")));
    }

    #[test]
    fn replace_clears_the_bars_and_overdub_adds_to_the_clip_there() {
        let (mut doc, t) = doc_with_track();
        let (c1, ops) = record_ops(&doc, t, &take(vec![on(0, 60), off(100, 60)], 0, BAR * 2));
        run(&mut doc, ops);
        let c1 = c1.unwrap();
        // overdub inside the clip: same clip, both notes
        let mut od = take(vec![on(BAR + 50, 67), off(BAR + 90, 67)], BAR, BAR * 2);
        od.overdub = true;
        let (none, ops) = record_ops(&doc, t, &od);
        assert_eq!(none, None, "no new clip");
        run(&mut doc, ops);
        assert_eq!(clip_notes(&doc, c1), vec![(0, 60), (BAR + 50, 67)]);
        // overdub past the clip: only those notes get a clip
        let mut od = take(vec![on(BAR * 3 + 5, 70), off(BAR * 3 + 50, 70)], BAR * 2, BAR * 4);
        od.overdub = true;
        let (c2, ops) = record_ops(&doc, t, &od);
        run(&mut doc, ops);
        let p2 = doc.placements.values().find(|p| Some(p.clip) == c2).unwrap();
        assert_eq!((p2.start.0, p2.length.0), (BAR * 3, BAR));
        // replace over bar 2: the first clip is trimmed to bar 1
        let (c3, ops) = record_ops(&doc, t, &take(vec![on(BAR + 1, 72), off(BAR + 9, 72)], BAR, BAR * 2));
        run(&mut doc, ops);
        let p1 = doc.placements.values().find(|p| p.clip == c1).unwrap();
        assert_eq!(p1.length.0, BAR, "made room");
        assert!(doc.placements.values().any(|p| Some(p.clip) == c3 && p.start.0 == BAR));
    }

    #[test]
    fn loop_passes_land_in_one_clip_over_the_loop() {
        let (mut doc, t) = doc_with_track();
        let mut tk = take(vec![on(BAR + 10, 60), off(BAR + 50, 60), on(BAR + 20, 62), off(BAR + 60, 62)], BAR, BAR * 5);
        tk.looping = Some((Ticks(BAR), Ticks(BAR * 3)));
        tk.quantize = Some(Ticks(sat_doc::sat_time::PPQ / 4));
        let (c, ops) = record_ops(&doc, t, &tk);
        run(&mut doc, ops);
        let c = c.unwrap();
        let p = doc.placements.values().find(|p| p.clip == c).unwrap();
        assert_eq!((p.start.0, p.length.0), (BAR, BAR * 2));
        assert_eq!(clip_notes(&doc, c), vec![(0, 60), (0, 62)], "both passes, quantized");
    }

    #[test]
    fn launcher_recordings_make_looping_slot_clips() {
        let (mut doc, t) = doc_with_track();
        let scene = SceneId::new();
        apply(&mut doc, Op::AddScene { id: scene, name: "a".into(), index: 0 }).unwrap();
        // one early note, one inside, one past the end
        let played =
            vec![on(BAR - 50, 60), off(BAR + 100, 60), on(BAR * 2, 62), off(BAR * 2 + 80, 62), on(BAR * 3 + 1, 64)];
        let n = slot_notes(&played, Ticks(BAR), Ticks(BAR * 3), None);
        assert_eq!(n.0.iter().map(|n| (n.start.0, n.pitch)).collect::<Vec<_>>(), vec![(0, 60), (BAR, 62)]);
        let (c, ops) = slot_clip_ops(&doc, t, scene, n, Ticks(BAR * 2)).unwrap();
        run(&mut doc, ops);
        assert_eq!(doc.slots.get(&(scene, t)), Some(&c));
        assert!(doc.clips[&c].looped);
        assert_eq!(clip_notes(&doc, c), vec![(0, 60), (BAR, 62)]);
        // overdub while it plays from bar 5: wraps round its two bars
        let ops = overdub_clip_ops(
            &doc,
            c,
            Ticks(BAR * 4),
            &[on(BAR * 7 + 30, 67), off(BAR * 7 + 90, 67)],
            Ticks(BAR * 8),
            None,
        );
        run(&mut doc, ops);
        assert_eq!(clip_notes(&doc, c), vec![(0, 60), (BAR, 62), (BAR + 30, 67)]);
    }

    #[test]
    fn unwrap_straightens_loop_wraps() {
        let mut u = Unwrap::new(Ticks(1000));
        let got: Vec<i64> = [100, 900, 980, 20, 500, 990, 5].iter().map(|t| u.at(Ticks(*t)).0).collect();
        assert_eq!(got, vec![100, 900, 980, 1020, 1500, 1990, 2005]);
        // a note stamped a little earlier than the last one stays put
        let mut u = Unwrap::new(Ticks(1000));
        assert_eq!((u.at(Ticks(500)).0, u.at(Ticks(480)).0), (500, 480));
        let mut none = Unwrap::new(Ticks::ZERO);
        assert_eq!((none.at(Ticks(900)).0, none.at(Ticks(10)).0), (900, 10));
    }
}
