//! Standard MIDI files, in and out.
//!
//! Reading: every channel of every track that plays notes becomes a track
//! with one clip, channel 10 a drum rack. Pitch wheel, aftertouch and the
//! sustain pedal go through the same [`Reader`] as a controller's, so they
//! end up in the notes; a track that announces an MPE zone is read whole.
//! The file's tempo and time signatures are taken over by a project that
//! holds no clips yet.
//!
//! Writing: one file track per track that plays notes, over the whole
//! arrangement or for one clip, generated notes included. A track whose
//! notes bend, press or slide is written as MPE, a channel for each note
//! sounding, so that nothing of it is lost.

use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, PitchBend, Smf, Timing, Track, TrackEvent, TrackEventKind};
use sat_compile::TimelineNote;
use sat_doc::sat_time::{MeterChange, PPQ, Ticks, TimeSig};
use sat_doc::*;
use sat_ui::import::{NoteTrack, note_track_ops, whole_bars};
use sat_ui::midi_record::{Played, notes};

use crate::midi::Reader;

/// The channel drums are on, counted from 0.
const DRUMS: u8 = 9;

/// What one channel (or one MPE track) of a file plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The track's name in the file, or what it is.
    pub name: String,
    /// On the drum channel.
    pub drums: bool,
    /// Its notes, from the file's start.
    pub notes: Vec<Note>,
    /// The ops that add their curves.
    pub curves: Vec<Op>,
}

/// A MIDI file read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Song {
    /// Its parts, in file order.
    pub parts: Vec<Part>,
    /// Tempo changes, in bpm.
    pub tempo: Vec<(Ticks, f64)>,
    /// Time signatures.
    pub meter: Vec<MeterChange>,
}

/// Reads a MIDI file.
pub fn read(bytes: &[u8]) -> Result<Song, String> {
    let smf = Smf::parse(bytes).map_err(|e| e.to_string())?;
    // file ticks to ours
    let scale = match smf.header.timing {
        Timing::Metrical(ppq) => PPQ as f64 / ppq.as_int().max(1) as f64,
        // frames of film: seconds, laid out at the default 120 bpm
        Timing::Timecode(fps, sub) => 2.0 * PPQ as f64 / (fps.as_f32() as f64 * sub.max(1) as f64),
    };
    let mut song = Song::default();
    for (i, track) in smf.tracks.iter().enumerate() {
        let mut name = None;
        let mut at = 0u64;
        // (tick, channel, message as sent)
        let mut msgs: Vec<(Ticks, u8, Vec<u8>)> = Vec::new();
        for ev in track {
            at += ev.delta.as_int() as u64;
            let tick = Ticks((at as f64 * scale).round() as i64);
            match ev.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(n)) => {
                    let n = String::from_utf8_lossy(n).trim().to_string();
                    name = name.or((!n.is_empty()).then_some(n));
                }
                TrackEventKind::Meta(MetaMessage::Tempo(us)) => {
                    song.tempo.push((tick, 60e6 / us.as_int().max(1) as f64));
                }
                TrackEventKind::Meta(MetaMessage::TimeSignature(num, pow, ..)) if num > 0 && pow <= 6 => {
                    song.meter.push(MeterChange { tick, sig: TimeSig { num: num as u16, den: 1 << pow } });
                }
                TrackEventKind::Midi { channel, message } => {
                    let mut raw = Vec::with_capacity(3);
                    let live = midly::live::LiveEvent::Midi { channel, message };
                    if live.write_std(&mut raw).is_ok() {
                        msgs.push((tick, channel.as_int(), raw));
                    }
                }
                _ => {}
            }
        }
        // registered parameter 6 on an outer channel sets up an MPE zone
        let zone = |m: &(Ticks, u8, Vec<u8>)| matches!(m.1, 0 | 15) && m.2.get(1..) == Some(&[100, 6]);
        let mpe = msgs.iter().any(zone);
        let mut channels: Vec<u8> = msgs.iter().filter(|m| m.2[0] & 0xf0 == 0x90).map(|m| m.1).collect();
        channels.sort_unstable();
        channels.dedup();
        if mpe {
            channels.truncate(1);
        }
        for &ch in &channels {
            let mut reader = Reader::default();
            let mut played = Vec::new();
            for (at, c, raw) in msgs.iter().filter(|m| mpe || m.1 == ch) {
                let mut raw = raw.clone();
                if !mpe {
                    // alone, any channel is a plain keyboard
                    raw[0] &= 0xf0;
                }
                debug_assert!(*c < 16);
                reader.read(&raw, &mut |msg| played.push(Played { at: *at, msg }));
            }
            let end = msgs.last().map_or(Ticks::ZERO, |m| m.0);
            let (notes, curves) = notes(&played, end, None);
            if notes.is_empty() {
                continue;
            }
            let drums = ch == DRUMS && !mpe;
            let own = match (&name, drums) {
                (Some(n), _) if channels.len() == 1 => n.clone(),
                (_, true) => "drums".into(),
                (Some(n), _) => format!("{n} {}", ch + 1),
                (None, _) if channels.len() == 1 => format!("midi {}", i + 1),
                (None, _) => format!("midi {}", ch + 1),
            };
            song.parts.push(Part { name: own, drums, notes, curves });
        }
    }
    song.tempo.sort_by_key(|t| t.0);
    song.meter.sort_by_key(|m| m.tick);
    Ok(song)
}

/// The ops that lay `song` out from `at`, on new tracks after `near` (or
/// after the last), and the first new clip. An empty project takes its
/// tempo and time signatures too, and starts it at the beginning.
pub fn import_ops(doc: &Document, song: Song, near: Option<TrackId>, at: Ticks) -> (Option<ClipId>, Vec<Op>) {
    let mut ops = Vec::new();
    let fresh = doc.clips.is_empty();
    let at = if fresh { Ticks::ZERO } else { at };
    if fresh {
        let mut points: Vec<Breakpoint> = Vec::new();
        for (tick, bpm) in &song.tempo {
            points.retain(|p| p.tick != *tick);
            points.push(Breakpoint { tick: *tick, value: bpm.clamp(20.0, 999.0) as f32, curve: Curve::Hold });
        }
        if let Some(first) = points.first_mut() {
            first.tick = Ticks::ZERO;
            ops.push(Op::SetLanePoints { id: doc.tempo_lane().id, points: points.into_iter().collect() });
        }
        let mut meter: Vec<MeterChange> = Vec::new();
        for m in &song.meter {
            meter.retain(|x| x.tick != m.tick);
            meter.push(*m);
        }
        if let Some(first) = meter.first_mut() {
            first.tick = Ticks::ZERO;
            // a file may change metre in mid bar, which a project cannot
            if sat_doc::sat_time::MeterMap::new(&meter).is_err() {
                meter.truncate(1);
            }
            ops.push(Op::SetMeter { changes: meter.into_iter().collect() });
        }
    }
    let roots = doc.root.iter().take_while(|t| !doc.tracks[*t].kind.top_level()).count();
    let (parent, index) = near
        .filter(|t| doc.tracks.get(t).is_some_and(|x| matches!(x.kind, TrackKind::Track | TrackKind::Group)))
        .and_then(|t| sat_ui::tracks::position(doc, t))
        .map_or((None, roots), |(p, i)| (p, i + 1));
    let mut first = None;
    for (k, p) in song.parts.into_iter().enumerate() {
        // the clip spans the bars the part plays in
        let bar = 4 * PPQ;
        let start = p.notes.iter().map(|n| n.start.0).min().unwrap_or(0).div_euclid(bar) * bar;
        let end = p.notes.iter().map(|n| n.start.0 + n.len.0).max().unwrap_or(bar);
        let length = whole_bars(Ticks(end - start));
        let t = NoteTrack {
            clip: p.name.clone(),
            name: p.name,
            color: Color(((doc.tracks.len() + k) % 8) as u8),
            drums: p.drums,
            length,
            looped: false,
            notes: p.notes.into_iter().map(|n| Note { start: n.start - Ticks(start), ..n }).collect(),
            curves: p.curves,
            places: vec![(at + Ticks(start), Ticks::ZERO, length)],
        };
        let (_, clip, more) = note_track_ops(doc, parent, index + k, t);
        first = first.or(Some(clip));
        ops.extend(more);
    }
    (first, ops)
}

/// An event waiting for its place: its tick, its rank among those at the
/// same tick, and what it is.
type Due<'a> = (i64, u8, TrackEventKind<'a>);

fn midi<'a>(ch: u8, message: MidiMessage) -> TrackEventKind<'a> {
    TrackEventKind::Midi { channel: u4::new(ch), message }
}

fn cc<'a>(ch: u8, controller: u8, value: u8) -> TrackEventKind<'a> {
    midi(ch, MidiMessage::Controller { controller: u7::new(controller), value: u7::new(value) })
}

fn unit(v: f32) -> u7 {
    u7::new((v * 127.0).round().clamp(0.0, 127.0) as u8)
}

/// A file track of `events`, named `name`.
fn track<'a>(name: &'a str, mut events: Vec<Due<'a>>) -> Track<'a> {
    events.sort_by_key(|e| (e.0, e.1));
    let mut out =
        vec![TrackEvent { delta: u28::new(0), kind: TrackEventKind::Meta(MetaMessage::TrackName(name.as_bytes())) }];
    let mut at = 0;
    for (t, _, kind) in events {
        let t = t.max(at);
        out.push(TrackEvent { delta: u28::new((t - at) as u32), kind });
        at = t;
    }
    out.push(TrackEvent { delta: u28::new(0), kind: TrackEventKind::Meta(MetaMessage::EndOfTrack) });
    out
}

/// Bends reach this far on an MPE channel, in semitones.
const MPE_BEND: f32 = 48.0;
/// How often a moving note is written, in ticks.
const MOVE_STEP: i64 = PPQ / 32;

/// The events of `notes`: on channel `ch`, or as MPE if any of them moves.
fn note_events<'a>(doc: &Document, notes: &[TimelineNote], ch: u8) -> Vec<Due<'a>> {
    let mut out: Vec<Due<'a>> = Vec::new();
    let mpe = ch != DRUMS && notes.iter().any(|n| doc.curves_of(&n.expr).is_some());
    if mpe {
        // the lower zone, all fifteen members, bending 48 semitones
        out.extend([(0, 0, cc(0, 101, 0)), (0, 0, cc(0, 100, 6)), (0, 0, cc(0, 6, 15))]);
        out.extend([(0, 0, cc(1, 101, 0)), (0, 0, cc(1, 100, 0)), (0, 0, cc(1, 6, MPE_BEND as u8))]);
    }
    // when each member channel is free again
    let mut free = [i64::MIN; 15];
    for n in notes {
        let (a, b) = (n.start.0, n.end.0.max(n.start.0 + 1));
        let ch = if mpe {
            let c = (0..15).min_by_key(|c| free[*c]).unwrap_or(0);
            free[c] = b;
            c as u8 + 1
        } else {
            ch
        };
        let key = u7::new(n.pitch.min(127));
        if mpe {
            let curves = doc.curves_of(&n.expr);
            let mut last = [None; 3];
            let mut t = a;
            while t < b {
                for (k, dim) in Dim::ALL.into_iter().enumerate() {
                    let v = curves.map_or(0.0, |c| c.value(dim, n.expr.skip + Ticks(t - a)));
                    if last[k] == Some(v) {
                        continue;
                    }
                    last[k] = Some(v);
                    let kind = match dim {
                        Dim::Bend => {
                            let bend = PitchBend::from_f32((v / MPE_BEND).clamp(-1.0, 1.0));
                            midi(ch, MidiMessage::PitchBend { bend })
                        }
                        Dim::Pressure => midi(ch, MidiMessage::ChannelAftertouch { vel: unit(v) }),
                        Dim::Slide => cc(ch, 74, unit(v).as_int()),
                    };
                    out.push((t, 2, kind));
                }
                t += MOVE_STEP;
            }
        }
        // a note at no velocity would be a release
        let vel = unit(n.velocity).max(u7::new(1));
        out.push((a, 3, midi(ch, MidiMessage::NoteOn { key, vel })));
        out.push((b, 1, midi(ch, MidiMessage::NoteOff { key, vel: u7::new(0) })));
    }
    out
}

/// Whether a track plays a drum rack.
fn is_drums(doc: &Document, t: TrackId) -> bool {
    sat_modules::rack::of_track(doc, t).is_some()
}

/// The notes `p` plays, as they are with the track's live knobs at rest.
fn heard(doc: &Document, p: &Placement) -> Vec<TimelineNote> {
    sat_compile::placement_notes(doc, p).into_iter().filter(|n| n.live.is_none() || n.live.has(0)).collect()
}

fn file(tracks: Vec<Track<'_>>) -> Result<Vec<u8>, String> {
    let timing = Timing::Metrical(u15::new(PPQ as u16));
    let smf = Smf { header: Header::new(Format::Parallel, timing), tracks };
    let mut out = Vec::new();
    smf.write_std(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn tempo_event<'a>(bpm: f64) -> TrackEventKind<'a> {
    TrackEventKind::Meta(MetaMessage::Tempo(u24::new((60e6 / bpm).round().clamp(1.0, 16_777_215.0) as u32)))
}

/// The arrangement of `doc` as a MIDI file: its tempo, time signatures and
/// sections, and every track's notes.
pub fn write_song(doc: &Document, name: &str) -> Result<Vec<u8>, String> {
    let tempo = doc.tempo_map().map_err(|e| e.to_string())?;
    let mut lead: Vec<Due<'_>> = Vec::new();
    let points: Vec<Breakpoint> = doc.tempo_lane().points.iter().copied().collect();
    for (i, p) in points.iter().enumerate() {
        lead.push((p.tick.0, 1, tempo_event(tempo.bpm_at(p.tick))));
        // a ramp in steps of a beat
        if let Some(q) = points.get(i + 1)
            && p.curve != Curve::Hold
            && p.value != q.value
        {
            let beats = (p.tick.0 + PPQ..q.tick.0).step_by(PPQ as usize);
            lead.extend(beats.map(|t| (t, 1, tempo_event(tempo.bpm_at(Ticks(t))))));
        }
    }
    for m in &doc.meter {
        let den = m.sig.den.max(1).trailing_zeros() as u8;
        lead.push((
            m.tick.0,
            0,
            TrackEventKind::Meta(MetaMessage::TimeSignature(m.sig.num.min(255) as u8, den, 24, 8)),
        ));
    }
    for s in &doc.sections {
        lead.push((s.start.0, 2, TrackEventKind::Meta(MetaMessage::Marker(s.name.as_bytes()))));
    }
    let mut tracks = vec![track(name, lead)];
    let mut next = 0u8;
    for t in doc.tracks_in_order() {
        let mut notes: Vec<TimelineNote> = doc
            .placements
            .values()
            .filter(|p| doc.clips.get(&p.clip).is_some_and(|c| c.track == t))
            .flat_map(|p| heard(doc, p))
            .collect();
        if notes.is_empty() {
            continue;
        }
        notes.sort_by_key(|n| (n.start, n.pitch));
        let ch = if is_drums(doc, t) {
            DRUMS
        } else {
            let ch = next;
            // round the sixteen, past the drums
            next = (next + 1) % 16;
            next += (next == DRUMS) as u8;
            ch
        };
        tracks.push(track(&doc.tracks[&t].name, note_events(doc, &notes, ch)));
    }
    if tracks.len() == 1 {
        return Err("no notes in the arrangement".into());
    }
    file(tracks)
}

/// One time round clip `clip` as a MIDI file.
pub fn write_clip(doc: &Document, clip: ClipId) -> Result<Vec<u8>, String> {
    let c = doc.clips.get(&clip).ok_or("no such clip")?;
    let id = PlacementId::from_u128(0);
    let p = Placement { id, clip, start: Ticks::ZERO, offset: Ticks::ZERO, length: c.length };
    let notes = heard(doc, &p);
    if notes.is_empty() {
        return Err("the clip has no notes".into());
    }
    let ch = if is_drums(doc, c.track) { DRUMS } else { 0 };
    let bpm = doc.tempo_map().map_err(|e| e.to_string())?.bpm_at(Ticks::ZERO);
    let mut events = note_events(doc, &notes, ch);
    events.push((0, 0, tempo_event(bpm)));
    file(vec![track(&c.name, events)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: i64, len: i64, pitch: u8, velocity: f32) -> Note {
        Note { start: Ticks(start), len: Ticks(len), pitch, velocity, chance: 1.0, expr: Expr::NONE }
    }

    fn part(name: &str, drums: bool, notes: Vec<Note>) -> Part {
        Part { name: name.into(), drums, notes, curves: Vec::new() }
    }

    #[test]
    fn a_song_comes_back_from_its_own_file() {
        let bend = CurveId::new();
        let p = |tick, value| Breakpoint { tick: Ticks(tick), value, curve: Curve::Linear };
        let curves = NoteCurves { bend: im::vector![p(0, 0.0), p(960, 2.0)], ..NoteCurves::default() };
        let mut lead = part("lead", false, vec![note(3840, 960, 60, 0.5), note(4320, 960, 67, 1.0)]);
        lead.notes[1].expr.curves = Some(bend);
        lead.curves = vec![Op::SetCurves { id: bend, curves }];
        let song = Song {
            parts: vec![
                part("bass", false, vec![note(0, 480, 36, 0.8), note(480, 480, 36, 0.8), note(1920, 1920, 43, 0.6)]),
                part("beat", true, vec![note(0, 120, 36, 1.0), note(960, 120, 51, 0.7)]),
                lead,
            ],
            tempo: vec![(Ticks::ZERO, 90.0), (Ticks(7680), 140.0)],
            meter: vec![MeterChange { tick: Ticks::ZERO, sig: TimeSig { num: 3, den: 4 } }],
        };
        let mut h = History::new(Document::new(1), 5);
        let (clip, ops) = import_ops(h.doc(), song.clone(), None, Ticks::quarters(4));
        h.apply("import", ops).unwrap();
        let doc = h.doc();
        assert_eq!(doc.clips[&clip.unwrap()].name, "bass");
        assert_eq!(doc.tempo_map().unwrap().bpm_at(Ticks(8000)), 140.0, "an empty project takes the tempo");
        let names: Vec<&str> = doc.root.iter().take(3).map(|t| doc.tracks[t].name.as_str()).collect();
        assert_eq!(names, ["bass", "beat", "lead"]);

        let back = read(&write_song(doc, "song").unwrap()).unwrap();
        assert_eq!(back.meter, song.meter);
        assert!((back.tempo[1].1 - 140.0).abs() < 0.01 && back.tempo[1].0 == Ticks(7680));
        assert_eq!(back.parts.len(), 3);
        for (a, b) in song.parts.iter().zip(&back.parts) {
            assert_eq!((&a.name, a.drums, a.notes.len()), (&b.name, b.drums, b.notes.len()));
            for (x, y) in a.notes.iter().zip(&b.notes) {
                assert_eq!((x.start, x.len, x.pitch), (y.start, y.len, y.pitch), "{}", a.name);
                assert!((x.velocity - y.velocity).abs() < 0.01);
                assert_eq!(x.expr.curves.is_some(), y.expr.curves.is_some());
            }
        }
        // the bend came through, on its own note only
        let Op::SetCurves { curves, .. } = &back.parts[2].curves[0] else { panic!() };
        assert!((curves.value(Dim::Bend, Ticks(480)) - 1.0).abs() < 0.1, "{curves:?}");

        // into a project with music, the tempo stays and the notes go where asked
        let (_, ops) = import_ops(doc, back, None, Ticks::quarters(16));
        assert!(!ops.iter().any(|o| matches!(o, Op::SetLanePoints { .. } | Op::SetMeter { .. })));
        let starts: Vec<i64> = ops
            .iter()
            .filter_map(|o| if let Op::AddPlacement { start, .. } = o { Some(start.0) } else { None })
            .collect();
        assert_eq!(starts, [16 * PPQ, 16 * PPQ, 20 * PPQ]);
    }

    #[test]
    fn a_one_track_file_splits_by_channel() {
        let on = |ch, key, vel| midi(ch, MidiMessage::NoteOn { key: u7::new(key), vel: u7::new(vel) });
        // released with a note on at no velocity, as many files do; the
        // pedal holds the second note
        let events = vec![
            (0, 0, on(0, 60, 100)),
            (0, 0, on(9, 38, 90)),
            (120, 0, on(0, 60, 0)),
            (120, 0, on(9, 38, 0)),
            (240, 0, cc(0, 64, 127)),
            (240, 1, on(0, 64, 100)),
            (300, 0, on(0, 64, 0)),
            (480, 0, cc(0, 64, 0)),
        ];
        let smf = Smf {
            header: Header::new(Format::SingleTrack, Timing::Metrical(u15::new(120))),
            tracks: vec![track("", events)],
        };
        let mut raw = Vec::new();
        smf.write_std(&mut raw).unwrap();
        let s = read(&raw).unwrap();
        let got: Vec<_> = s.parts.iter().map(|p| (p.name.as_str(), p.drums, p.notes.len())).collect();
        assert_eq!(got, [("midi 1", false, 2), ("drums", true, 1)]);
        // 120 ticks a beat in the file, 960 here
        assert_eq!((s.parts[0].notes[1].start, s.parts[0].notes[1].len), (Ticks(1920), Ticks(1920)));
        assert!(read(b"not midi").is_err());
    }

    #[test]
    fn the_demo_exports_every_note_track() {
        let d = sat_ui::demo::demo();
        let s = read(&write_song(&d.doc, "demo").unwrap()).unwrap();
        assert!(s.parts.len() >= 5, "{}", s.parts.len());
        // a drum rack goes out on the drum channel
        let f = read(&write_song(&sat_ui::fixture::fixture().doc, "fixture").unwrap()).unwrap();
        assert!(f.parts.iter().any(|p| p.drums));
        let clip = d.doc.clips.values().find(|c| !sat_modules::clip_notes(&d.doc, c.id).is_empty()).unwrap();
        assert_eq!(read(&write_clip(&d.doc, clip.id).unwrap()).unwrap().parts.len(), 1);
    }
}
