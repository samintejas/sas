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

/// Pairs the messages into notes at timeline ticks. The pedal holds notes
/// released while it is down until it comes up; notes still held at `end`
/// stop there. With a loop, a note held across the wrap stops at the loop end.
pub fn notes(played: &[Played], end: Ticks, looping: Option<(Ticks, Ticks)>) -> Vec<Note> {
    let mut out = Vec::new();
    let mut held: BTreeMap<u8, (Ticks, f32)> = BTreeMap::new();
    let mut sustained: BTreeSet<u8> = BTreeSet::new();
    let mut pedal = false;
    let finish = |out: &mut Vec<Note>, pitch: u8, (start, velocity): (Ticks, f32), at: Ticks| {
        let at = match looping {
            Some((_, b)) if at < start => b,
            _ => at,
        };
        let len = Ticks((at - start).0.max(MIN_NOTE.0));
        out.push(Note { start, len, pitch, velocity, chance: 1.0, expr: Expr::NONE });
    };
    for p in played {
        match p.msg {
            MidiIn::Note { pitch, velocity, on: true } => {
                if let Some(h) = held.remove(&pitch) {
                    finish(&mut out, pitch, h, p.at);
                }
                sustained.remove(&pitch);
                held.insert(pitch, (p.at, velocity));
            }
            MidiIn::Note { pitch, on: false, .. } => {
                if pedal {
                    sustained.insert(pitch);
                } else if let Some(h) = held.remove(&pitch) {
                    finish(&mut out, pitch, h, p.at);
                }
            }
            MidiIn::Sustain(on) => {
                pedal = on;
                if !on {
                    for pitch in std::mem::take(&mut sustained) {
                        if let Some(h) = held.remove(&pitch) {
                            finish(&mut out, pitch, h, p.at);
                        }
                    }
                }
            }
            MidiIn::AllOff => {
                for (pitch, h) in std::mem::take(&mut held) {
                    finish(&mut out, pitch, h, p.at);
                }
                sustained.clear();
                pedal = false;
            }
        }
    }
    let end = looping.map_or(end, |(_, b)| end.min(b));
    for (pitch, h) in held {
        finish(&mut out, pitch, h, end.max(h.0));
    }
    out.sort_by_key(|n| (n.start, n.pitch));
    out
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

/// The piano roll on a track's source grid that new recorded clips are
/// wired to, if it has one.
pub fn track_roll(doc: &Document, track: TrackId) -> Option<ModuleId> {
    let g = doc.tracks.get(&track)?.source_grid?;
    doc.modules_on(g).find(|m| m.kind == sat_modules::PIANO_ROLL).map(|m| m.id)
}

/// Whether `track` records notes rather than audio: a track with an
/// instrument and no audio recorder.
pub fn records_notes(doc: &Document, track: TrackId) -> bool {
    doc.tracks.get(&track).is_some_and(|t| t.kind == TrackKind::Track && t.instrument_grid.is_some())
        && sat_modules::recorder(doc, track).is_none()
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
    let mut played = notes(&take.played, take.end, take.looping);
    if let Some(q) = take.quantize {
        played = quantized(played, q);
    }
    if played.is_empty() {
        return (None, Vec::new());
    }
    let mut ops = Vec::new();
    // the piano roll new clips are wired to, added to the source grid if missing
    let roll = match (track_roll(doc, track), tr.source_grid) {
        (Some(m), _) => m,
        (None, Some(g)) => {
            let y = doc.modules_on(g).map(|m| m.pos.1 + 160.0).fold(40.0f32, f32::max);
            let (id, op) = sat_modules::add_module(doc, g, sat_modules::PIANO_ROLL, (40.0, y));
            ops.push(op);
            id
        }
        (None, None) => return (None, Vec::new()),
    };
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
        Op::Connect { id: CableId::new(), from: PortRef::new(roll, "notes"), to: Endpoint::Inlet(id) },
        Op::AddPlacement { id: pid, clip: id, start: a, offset: Ticks::ZERO, length: b - a },
    ];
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
/// timeline ticks, the loop unwrapped), relative to `start` and quantized.
pub fn slot_notes(played: &[Played], start: Ticks, end: Ticks, quantize: Option<Ticks>) -> Vec<Note> {
    let mut out: Vec<Note> = notes(played, end, None)
        .into_iter()
        .filter(|n| n.start >= start - EARLY && n.start < end)
        .map(|n| {
            let s = n.start.max(start);
            Note { start: s - start, len: n.len.min(end - s), ..n }
        })
        .collect();
    if let Some(q) = quantize {
        out = quantized(out, q).into_iter().map(|n| Note { start: n.start.min(end - start - MIN_NOTE), ..n }).collect();
    }
    out
}

/// A track's piano roll, and the op that adds one to its source grid if it
/// has none.
fn roll_for(doc: &Document, track: TrackId) -> Option<(ModuleId, Option<Op>)> {
    if let Some(m) = track_roll(doc, track) {
        return Some((m, None));
    }
    let g = doc.tracks.get(&track)?.source_grid?;
    let y = doc.modules_on(g).map(|m| m.pos.1 + 160.0).fold(40.0f32, f32::max);
    let (id, op) = sat_modules::add_module(doc, g, sat_modules::PIANO_ROLL, (40.0, y));
    Some((id, Some(op)))
}

/// The ops for a new looping clip in launcher slot (`scene`, `track`),
/// `len` long, holding `notes` (relative to its start); its id and the ops.
pub fn slot_clip_ops(
    doc: &Document,
    track: TrackId,
    scene: SceneId,
    notes: Vec<Note>,
    len: Ticks,
) -> Option<(ClipId, Vec<Op>)> {
    let tr = doc.tracks.get(&track).filter(|t| t.kind == TrackKind::Track)?;
    let (roll, add) = roll_for(doc, track)?;
    let id = ClipId::new();
    let n = doc.clips_on(track).count();
    let mut ops: Vec<Op> = add.into_iter().collect();
    ops.extend([
        Op::AddClip { id, track, name: format!("rec {}", n + 1), color: tr.color, length: len, looped: true, seed: 1 },
        Op::Connect { id: CableId::new(), from: PortRef::new(roll, "notes"), to: Endpoint::Inlet(id) },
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
    let mut add = notes(played, end, None);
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
    vec![Op::WritePattern { module: m, clip, notes: all.into_iter().collect() }]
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
        let n = notes(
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
        let n = notes(&[on(500, 67)], Ticks(800), None);
        assert_eq!((n[0].start.0, n[0].len.0), (500, 300));
        // held across the loop's wrap: stops at the loop end
        let n = notes(&[on(3000, 60), off(100, 60)], Ticks(4000), Some((Ticks(0), Ticks(3840))));
        assert_eq!((n[0].start.0, n[0].len.0), (3000, 840));
        // a quick tap still has some length
        let n = notes(&[on(10, 60), off(10, 60)], Ticks(100), None);
        assert_eq!(n[0].len, MIN_NOTE);
    }

    #[test]
    fn quantize_snaps_starts_to_the_nearest_step() {
        let n = notes(&[on(130, 60), off(400, 60), on(350, 62), off(500, 62)], Ticks(1000), None);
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
        assert_eq!(track_roll(&doc, t), roll_of(&doc, c), "the track got a piano roll");
        // nothing played: nothing changes
        assert_eq!(record_ops(&doc, t, &take(vec![], 0, BAR)), (None, vec![]));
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
        assert_eq!(n.iter().map(|n| (n.start.0, n.pitch)).collect::<Vec<_>>(), vec![(0, 60), (BAR, 62)]);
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
