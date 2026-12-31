//! Bringing music in: notes from a MIDI file or heard in an audio clip
//! become tracks of their own, and a sound file becomes an audio clip.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_dsp::transcribe::{self, Heard};
use sat_modules::rack::{self, Part};

use crate::midi_record::thinned;

/// A track to add, playing one clip of notes.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteTrack {
    /// The track's name.
    pub name: String,
    /// The clip's name.
    pub clip: String,
    /// The track's colour.
    pub color: Color,
    /// Its notes are drum hits (General MIDI), for a drum rack.
    pub drums: bool,
    /// The clip's length.
    pub length: Ticks,
    /// Whether the clip loops.
    pub looped: bool,
    /// The notes, from the clip's start.
    pub notes: Vec<Note>,
    /// The ops that add their curves.
    pub curves: Vec<Op>,
    /// Where the clip plays: (start, offset, length).
    pub places: Vec<(Ticks, Ticks, Ticks)>,
}

/// A bar of 4/4.
const BAR: Ticks = Ticks(4 * PPQ);

/// `t` up to a whole number of bars, at least one.
pub fn whole_bars(t: Ticks) -> Ticks {
    Ticks(((t.0 + BAR.0 - 1).div_euclid(BAR.0)).max(1) * BAR.0)
}

/// The ops that add `t` as child `index` of `parent`, with a voice patch
/// or a drum rack that has a pad for every note; the track, its clip and
/// the ops.
pub fn note_track_ops(
    doc: &Document,
    parent: Option<TrackId>,
    index: usize,
    t: NoteTrack,
) -> (TrackId, ClipId, Vec<Op>) {
    let (track, add) = Op::add_track(t.name, parent, index);
    let Op::AddTrack { grids, .. } = &add else { unreachable!() };
    let (src, ins, fx) = (grids.source, grids.instrument, grids.fx);
    let mut ops = vec![add, Op::SetTrackColor { id: track, color: t.color }];
    if let Some(ins) = ins {
        if t.drums {
            let (_, mut op) = sat_modules::add_module(doc, ins, sat_modules::instrument::DRUM_RACK, (0.0, 0.0));
            if let Op::AddModule { params, .. } = &mut op {
                for n in &t.notes {
                    let sound = sat_dsp::drums::Kind::of(n.pitch).index() as f32;
                    params.entry(rack::key(n.pitch, Part::Sound)).or_insert(sound);
                }
            }
            ops.push(op);
        } else {
            ops.extend(sat_modules::instrument::default_patch_ops(ins, &[]).0);
        }
    }
    ops.extend(sat_modules::fx::chain(fx, &[]));
    sat_modules::instrument::plug_in(doc, &mut ops);
    let clip = ClipId::new();
    ops.push(Op::AddClip {
        id: clip,
        track,
        name: t.clip,
        color: t.color,
        length: t.length,
        looped: t.looped,
        seed: 1,
    });
    if let Some(src) = src {
        let (roll, op) = sat_modules::add_module(doc, src, sat_modules::PIANO_ROLL, (0.0, 0.0));
        ops.push(op);
        ops.extend(sat_modules::play_ops(&crate::arrange_edit::Batch::after(doc, &ops), track, roll, clip));
        ops.extend(t.curves);
        ops.push(Op::WritePattern { module: roll, clip, notes: t.notes.into_iter().collect() });
    }
    ops.extend(t.places.into_iter().map(|(start, offset, length)| Op::AddPlacement {
        id: PlacementId::new(),
        clip,
        start,
        offset,
        length,
    }));
    (track, clip, ops)
}

/// What to listen for in an audio clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listen {
    /// One voice's notes, with how each bends if `bends`.
    Melody {
        /// Keep vibrato and slides as the notes' bend curves.
        bends: bool,
    },
    /// Several notes at once.
    Chords,
    /// Drum hits.
    Drums,
}

impl Listen {
    /// The ways to listen, in menu order.
    pub const ALL: [Listen; 4] =
        [Listen::Melody { bends: false }, Listen::Melody { bends: true }, Listen::Chords, Listen::Drums];

    /// Its name and what it is for.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Listen::Melody { bends: false } => ("melody", "one voice"),
            Listen::Melody { bends: true } => ("melody with bends", "one voice"),
            Listen::Chords => ("chords", "several"),
            Listen::Drums => ("drums", "hits"),
        }
    }
}

/// How far a kept bend may be from what was sung, in semitones.
const BEND_CLOSE: f32 = 0.08;
/// Bends smaller than this all through a note are left out.
const BEND_LEAST: f32 = 0.15;

/// The notes audio clip `clip` plays (its comp, through its warp and pitch
/// shift), in clip time, with the ops that add their bends.
pub fn hear(doc: &Document, sounds: &sat_disk::Pool, clip: ClipId, what: Listen) -> Option<(Vec<Note>, Vec<Op>)> {
    let c = doc.clips.get(&clip)?;
    let a = c.audio.as_ref()?;
    let tempo = doc.tempo_map().ok()?;
    let pl = crate::audio_edit::placement(doc, c);
    let shift = match &a.warp {
        // the pitch its speed gives it
        Some(w) if w.mode == WarpMode::Repitch => {
            (12.0 * (tempo.bpm_at(pl.start - pl.offset) / w.bpm as f64).log2()).round()
        }
        Some(w) => w.pitch.round() as f64,
        None => 0.0,
    } as i32;
    let (mut notes, mut curves) = (Vec::new(), Vec::new());
    for (k, s) in a.comp.iter().enumerate() {
        let end = a.comp.get(k + 1).map_or(c.length, |n| n.start.min(c.length));
        if end <= s.start {
            continue;
        }
        let Some(take) = a.takes.get(s.take as usize) else { continue };
        let Some(snd) = sounds.get(take.audio) else { continue };
        let rate = snd.rate as f64;
        let frame = |t: Ticks| {
            let f = take.offset as f64 + crate::audio_edit::take_secs(&tempo, &pl, a, t.0 as f64) * rate;
            (f.max(0.0) as usize).min(snd.frames())
        };
        let (f0, f1) = (frame(s.start), frame(end));
        if f1 <= f0 {
            continue;
        }
        let mono: Vec<f32> = snd.l[f0..f1].iter().zip(&snd.r[f0..f1]).map(|(l, r)| (l + r) * 0.5).collect();
        let hits: Vec<f64> = sounds
            .onsets(take.audio)
            .unwrap_or(&[])
            .iter()
            .filter(|&&f| (f0 as u64..f1 as u64).contains(&f))
            .map(|&f| (f - f0 as u64) as f64 / rate)
            .collect();
        let heard: Vec<Heard> = match what {
            Listen::Melody { .. } => transcribe::melody(&mono, rate, &hits),
            Listen::Chords => transcribe::chords(&mono, rate, &hits),
            Listen::Drums => transcribe::drums(&mono, rate, &hits),
        };
        let tick = |secs: f64| {
            let f = f0 as f64 + secs * rate;
            crate::slice::tick_of_frame(doc, &tempo, c, take, rate, f.round() as u64).round() as i64
        };
        for h in heard {
            let start = tick(h.start).clamp(s.start.0, end.0 - 1);
            let len = (tick(h.end).min(end.0) - start).max(crate::midi_record::MIN_NOTE.0);
            let shift = if what == Listen::Drums { 0 } else { shift };
            let mut expr = Expr::NONE;
            if what == (Listen::Melody { bends: true }) && h.bend.iter().any(|b| b.1.abs() >= BEND_LEAST) {
                let mut at = -1;
                let points: Vec<Breakpoint> = h
                    .bend
                    .iter()
                    .filter_map(|(t, v)| {
                        let t = (tick(h.start + t) - start).max(0);
                        (t > at).then(|| {
                            at = t;
                            Breakpoint { tick: Ticks(t), value: *v, curve: Curve::Linear }
                        })
                    })
                    .collect();
                let id = CurveId::new();
                let bend = thinned(&points, BEND_CLOSE).into();
                curves.push(Op::SetCurves { id, curves: NoteCurves { bend, ..NoteCurves::default() } });
                expr.curves = Some(id);
            }
            notes.push(Note {
                start: Ticks(start),
                len: Ticks(len),
                pitch: (h.pitch as i32 + shift).clamp(0, 127) as u8,
                velocity: h.velocity,
                chance: 1.0,
                expr,
            });
        }
    }
    notes.sort_by_key(|n| (n.start, n.pitch));
    Some((notes, curves))
}

/// The ops that write down what audio clip `clip` plays on a new track
/// after its own, in a clip that plays wherever it does. Nothing when no
/// notes were heard.
pub fn hear_to_track(
    doc: &Document,
    sounds: &sat_disk::Pool,
    clip: ClipId,
    what: Listen,
) -> Option<(TrackId, ClipId, Vec<Op>)> {
    let (notes, curves) = hear(doc, sounds, clip, what)?;
    if notes.is_empty() {
        return None;
    }
    let c = doc.clips.get(&clip)?;
    let tr = doc.tracks.get(&c.track)?;
    let (parent, index) = crate::tracks::position(doc, tr.id)?;
    let what = match what {
        Listen::Melody { .. } => "melody",
        Listen::Chords => "chords",
        Listen::Drums => "drums",
    };
    let placed = doc.placements.values().filter(|p| p.clip == clip);
    let t = NoteTrack {
        name: format!("{} {what}", tr.name),
        clip: format!("{} {what}", c.name),
        color: tr.color,
        drums: what == "drums",
        length: c.length,
        looped: c.looped,
        notes,
        curves,
        places: placed.map(|p| (p.start, p.offset, p.length)).collect(),
    };
    Some(note_track_ops(doc, parent, index + 1, t))
}

/// The tempo a sound's name gives, as in `break 124bpm` or `loop_96_bpm`.
pub fn bpm_in(name: &str) -> Option<f64> {
    let low = name.to_ascii_lowercase();
    let at = low.find("bpm")?;
    let before = low[..at].trim_end_matches([' ', '_', '-']);
    let from = before.rfind(|c: char| !c.is_ascii_digit() && c != '.').map_or(0, |i| i + 1);
    before[from..].parse::<f64>().ok().filter(|b| (20.0..=999.0).contains(b))
}

/// Where an imported sound went.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// Its track.
    pub track: TrackId,
    /// Its clip.
    pub clip: ClipId,
    /// Its place in the arrangement.
    pub placement: PlacementId,
    /// How long it plays there.
    pub length: Ticks,
    /// The ops that put it there.
    pub ops: Vec<Op>,
}

/// The ops that place sound `file` at `at` as an audio clip, whole: on
/// `near` if that track plays audio clips already (or nothing yet), else on
/// a new track after it. A tempo in the sound's name warps it.
pub fn audio_clip_ops(doc: &Document, file: &AudioFile, near: Option<TrackId>, at: Ticks) -> Option<Placed> {
    let tempo = doc.tempo_map().ok()?;
    let secs = file.frames as f64 / file.rate.max(1) as f64;
    let plain = |t: &TrackId| {
        let tr = &doc.tracks[t];
        let patched = tr.instrument_zone.is_some_and(|z| doc.modules_on(z).next().is_some());
        let mut clips = doc.clips_on(*t).filter(|c| !c.is_auto()).peekable();
        tr.kind == TrackKind::Track && if clips.peek().is_some() { clips.all(|c| c.audio.is_some()) } else { !patched }
    };
    // a sound that is in the project already is used again
    let new = !doc.audio.contains_key(&file.id);
    let mut ops: Vec<Op> = new.then(|| Op::AddAudio { file: file.clone() }).into_iter().collect();
    let near = near.filter(|t| doc.tracks.contains_key(t));
    let (track, color) = match near.filter(plain) {
        Some(t) => (t, doc.tracks[&t].color),
        None => {
            let roots = doc.root.iter().take_while(|t| !doc.tracks[*t].kind.top_level()).count();
            let (parent, index) = near
                .filter(|t| !doc.tracks[t].kind.top_level() && doc.tracks[t].kind != TrackKind::Master)
                .and_then(|t| crate::tracks::position(doc, t))
                .map_or((None, roots), |(p, i)| (p, i + 1));
            let (track, add) = Op::add_track(file.name.clone(), parent, index);
            let color = Color((doc.tracks.len() % 8) as u8);
            let fx = if let Op::AddTrack { grids, .. } = &add { grids.fx } else { unreachable!() };
            ops.extend([add, Op::SetTrackColor { id: track, color }]);
            ops.extend(sat_modules::fx::chain(fx, &[]));
            (track, color)
        }
    };
    let mut audio = AudioClip::single(Take { audio: file.id, name: file.name.clone(), offset: 0 });
    let length = match bpm_in(&file.name) {
        Some(bpm) => {
            audio.warp = Some(Warp::at(bpm as f32));
            // loops are cut on a beat, give or take the last few frames
            let beats = secs * bpm / 60.0;
            let whole = beats.round();
            let beats = if (beats - whole).abs() < 0.05 && whole >= 1.0 { whole } else { beats };
            (beats * PPQ as f64).ceil() as i64
        }
        None => {
            let from = tempo.tick_to_secs(at.0 as f64);
            (tempo.secs_to_tick(from + secs) - at.0 as f64).ceil() as i64
        }
    };
    let length = Ticks(length.max(1));
    let (clip, placement) = (ClipId::new(), PlacementId::new());
    ops.extend([
        Op::AddClip { id: clip, track, name: file.name.clone(), color, length, looped: false, seed: 1 },
        Op::SetClipAudio { clip, audio: Some(audio) },
        Op::AddPlacement { id: placement, clip, start: at, offset: Ticks::ZERO, length },
    ]);
    // as when pasting, what was there makes way
    let ops = crate::arrange_edit::with_room(doc, ops, &[placement].into());
    Some(Placed { track, clip, placement, length, ops })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(pool: &mut sat_disk::Pool, name: &str, notes: &[(f64, f64, f64)], secs: f64) -> AudioFile {
        let sr = 48_000.0;
        let mut l = vec![0.0f32; (secs * sr) as usize];
        for (a, b, p) in notes {
            let f = 440.0 * 2f64.powf((p - 69.0) / 12.0);
            for (i, o) in l.iter_mut().enumerate().take((b * sr) as usize).skip((a * sr) as usize) {
                let t = i as f64 / sr - a;
                let env = (t / 0.004).min(1.0) * ((b - a - t) / 0.01).clamp(0.0, 1.0);
                *o += (1..8).map(|h| (t * f * h as f64 * core::f64::consts::TAU).sin() / h as f64).sum::<f64>() as f32
                    * 0.2
                    * env as f32;
            }
        }
        pool.add(name, sat_disk::Sample { rate: sr as f32, r: l.clone(), l })
    }

    #[test]
    fn names_give_tempos() {
        assert_eq!(bpm_in("Break 124bpm"), Some(124.0));
        assert_eq!(bpm_in("loop_96.5_BPM_dry"), Some(96.5));
        assert_eq!(bpm_in("bpm"), None);
        assert_eq!(bpm_in("kick 01"), None);
    }

    #[test]
    fn a_sound_becomes_a_clip_and_its_notes_a_track() {
        let mut pool = sat_disk::Pool::new();
        let mut h = History::new(Document::new(1), 20);
        // four beats at 60 bpm in a project at another tempo
        let file = tone(&mut pool, "line 60 bpm", &[(0.0, 0.9, 57.0), (1.0, 1.9, 60.0), (2.0, 3.9, 64.0)], 4.0);
        let at = Ticks::quarters(8);
        let p = audio_clip_ops(h.doc(), &file, None, at).unwrap();
        h.apply("import", p.ops).unwrap();
        let c = h.doc().clips[&p.clip].clone();
        assert_eq!(c.length, Ticks::quarters(4), "warped: its own four beats");
        // a second one goes on the same track
        let next = tone(&mut pool, "hit", &[(0.0, 0.5, 69.0)], 1.0);
        let q = audio_clip_ops(h.doc(), &next, Some(p.track), Ticks::quarters(16)).unwrap();
        assert_eq!(q.track, p.track);
        // shifted up a fourth, its notes are too, on the clip's beats
        let up = crate::audio_edit::with_value(h.doc(), p.clip, crate::audio_edit::AudioField::Pitch, 5.0);
        h.apply("pitch", [Op::SetClipAudio { clip: p.clip, audio: up }]).unwrap();
        let (track, clip, ops) =
            hear_to_track(h.doc(), &pool, p.clip, Listen::Melody { bends: true }).expect("notes heard");
        h.apply("to midi", ops).unwrap();
        let notes = sat_modules::clip_notes(h.doc(), clip);
        let got: Vec<(i64, u8)> =
            notes.iter().map(|n| ((n.start.0 as f64 / PPQ as f64 * 10.0).round() as i64, n.pitch)).collect();
        assert_eq!(got, [(0, 62), (10, 65), (20, 69)]);
        assert!(notes.iter().all(|n| n.expr.curves.is_none()), "steady notes do not bend");
        let doc = h.doc();
        assert_eq!(crate::tracks::position(doc, track).map(|p| p.1), Some(1), "right after the audio");
        let place = doc.placements.values().find(|p| p.clip == clip).unwrap();
        assert_eq!((place.start, place.length), (at, Ticks::quarters(4)));
        // an instrument's track is left alone: the sound gets its own
        let r = audio_clip_ops(doc, &next, Some(track), Ticks::ZERO).unwrap();
        assert_ne!(r.track, track);
    }

    #[test]
    fn drum_notes_get_a_rack_with_every_pad() {
        let doc = Document::new(1);
        let hit =
            |pitch| Note { start: Ticks::ZERO, len: Ticks(60), pitch, velocity: 1.0, chance: 1.0, expr: Expr::NONE };
        let t = NoteTrack {
            name: "drums".into(),
            clip: "beat".into(),
            color: Color(1),
            drums: true,
            length: whole_bars(Ticks(5)),
            looped: true,
            notes: vec![hit(36), hit(51)],
            curves: Vec::new(),
            places: Vec::new(),
        };
        let (track, _, ops) = note_track_ops(&doc, None, 0, t);
        let mut h = History::new(doc, 5);
        h.apply("add", ops).unwrap();
        let m = rack::of_track(h.doc(), track).unwrap();
        let pads = rack::pads(h.doc(), m);
        assert!(pads.iter().any(|p| p.note == 51 && rack::SOUNDS[p.sound] == "cymbal"));
        assert!(pads.iter().any(|p| p.note == 36 && rack::SOUNDS[p.sound] == "kick"));
    }
}
