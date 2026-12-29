//! Ready-made tracks: an instrument, a first clip that plays it, and the
//! knobs worth turning on macros. Built from the same sounds and patterns
//! the browser has. Pure functions from a document to ops.

use sat_doc::{AudioId, ClipId, ClipProps, Document, Op, ParamTarget, SceneId, TrackId};
use sat_modules::instrument::{BASS_808, SAMPLER};
use sat_modules::library::{PATTERNS, SOUNDS, Sound};
use sat_modules::{fx, notefx};

use crate::arrange_edit::Batch;

/// A ready-made track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Starter {
    /// What it is, and the new track's name.
    pub name: &'static str,
    /// What it is made of, for the menu.
    pub made_of: &'static str,
    /// Its pattern, by name.
    pattern: &'static str,
    /// Its sound.
    sound: Make,
    /// The knobs on its macros: module kind and parameter.
    macros: &'static [(&'static str, &'static str)],
    /// The module its notes go through on their way.
    through: Option<&'static str>,
    /// The track's fader in dB, so that all of them together stay under
    /// full scale.
    gain: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Make {
    /// One of the browser's sounds.
    Library(&'static str),
    /// A sampler with the drum kit in slices.
    Kit(Sound),
}

/// The ready-made tracks.
pub const STARTERS: [Starter; 4] = [
    Starter {
        name: "drums",
        made_of: "euclid, sampler",
        pattern: "four on the floor",
        sound: Make::Kit(Sound {
            name: "kit",
            tags: &["drums"],
            osc: &[(SAMPLER, &[("mode", 1.0), ("attack", 0.0005), ("release", 0.05), ("vel", 0.6), ("level", -3.0)])],
            filter: [20_000.0, 0.0, 0.0],
            env: [0.002, 0.1, 1.0, 0.1],
            level: -7.0,
            fx: &[(fx::COMP, &[("thresh", -18.0), ("ratio", 3.0), ("makeup", 2.0)])],
        }),
        macros: &[(SAMPLER, "tune"), (SAMPLER, "release"), (fx::COMP, "thresh")],
        through: Some(notefx::GROOVE),
        gain: 0.0,
    },
    Starter {
        name: "bass",
        made_of: "piano roll, 808",
        pattern: "held roots",
        sound: Make::Library("long 808"),
        macros: &[(BASS_808, "decay"), (BASS_808, "punch"), (BASS_808, "glide"), (fx::DRIVE, "drive")],
        through: None,
        gain: -3.0,
    },
    Starter {
        name: "chords",
        made_of: "chord builder, wavetable",
        pattern: "slow sevenths",
        sound: Make::Library("slow air"),
        macros: &[
            (sat_modules::instrument::WAVETABLE, "pos"),
            (sat_modules::instrument::FILTER, "cutoff"),
            (sat_modules::instrument::ADSR, "a"),
            (fx::HALL, "mix"),
        ],
        through: None,
        gain: -5.0,
    },
    Starter {
        name: "melody",
        made_of: "turing, string",
        pattern: "drifting line",
        sound: Make::Library("nylon pluck"),
        macros: &[
            (sat_modules::TURING, "change"),
            (sat_modules::TURING, "dens"),
            (sat_modules::instrument::STRING, "decay"),
            (fx::DELAY, "mix"),
        ],
        through: Some(notefx::SCALE),
        gain: -5.0,
    },
];

impl Starter {
    /// Does it need the drum kit's sound?
    pub fn takes_kit(&self) -> bool {
        matches!(self.sound, Make::Kit(_))
    }

    /// Ops that make this of `track` (a new one): its name, its sound, and
    /// a clip in `scene`, or in the first scene with none named. `kit` is
    /// the drum kit's sound and where its slices start. Returns the clip.
    pub fn ops(
        &self,
        doc: &Document,
        track: TrackId,
        scene: Option<SceneId>,
        kit: Option<(AudioId, &[u64])>,
    ) -> Option<(ClipId, Vec<Op>)> {
        let mut b = Batch::new(doc);
        let same = |t: &&sat_doc::Track| t.id != track && t.name.split(' ').next() == Some(self.name);
        let name = match doc.tracks.values().filter(same).count() {
            0 => self.name.to_string(),
            n => format!("{} {}", self.name, n + 1),
        };
        let gain = Op::SetValue { target: ParamTarget::Gain(track), value: self.gain };
        b.push(vec![Op::RenameTrack { id: track, name: name.clone() }, gain]);
        let sound = match self.sound {
            Make::Library(s) => *SOUNDS.iter().find(|x| x.name == s)?,
            Make::Kit(s) => s,
        };
        b.push(sound.ops(b.doc(), track));
        let zones = b.doc().tracks.get(&track).map(|t| (t.source_zone, t.instrument_zone))?;
        let (source, instrument) = (zones.0?, zones.1?);
        if let Some((audio, slices)) = kit.filter(|_| self.takes_kit()) {
            let module = b.doc().modules_on(instrument).find(|m| m.kind == SAMPLER)?.id;
            b.push(vec![
                Op::SetModuleAudio { module, audio: Some(audio) },
                Op::SetModuleSlices { module, slices: slices.iter().copied().collect() },
            ]);
        }
        let bar = crate::song::bar_at(doc, sat_doc::sat_time::Ticks::ZERO).1;
        let pattern = PATTERNS.iter().find(|p| p.name == self.pattern)?;
        let (clip, ops) = pattern.ops(b.doc(), track, bar, (0.0, 0.0))?;
        b.push(ops);
        let props = ClipProps { name: Some(format!("{name} 1")), ..Default::default() };
        b.push(vec![Op::UpdateClip { id: clip, props }]);
        if let Some(kind) = self.through {
            let from = b.doc().modules_on(source).find(|m| m.kind == pattern.kind())?.clone();
            let x = from.pos.0 + crate::patch::card_w(&from) as f32 + 24.0;
            let (id, op) = sat_modules::add_module(b.doc(), source, kind, (x, from.pos.1));
            b.push(vec![op]);
            let ops = sat_modules::library::insert_after(b.doc(), &from, id, kind)?;
            b.push(ops);
        }
        let scene = scene.filter(|s| doc.scenes.iter().any(|x| x.id == *s)).or(doc.scenes.front().map(|s| s.id));
        let scene = match scene {
            Some(s) => s,
            None => {
                let id = SceneId::new();
                b.push(vec![Op::AddScene { id, name: "scene 1".into(), index: 0 }]);
                id
            }
        };
        b.push(vec![Op::SetSlot { scene, track, clip: Some(clip) }]);
        for (kind, key) in self.macros {
            let on =
                |m: &&sat_doc::Module| m.kind == *kind && b.doc().zones.get(&m.zone).is_some_and(|z| z.track == track);
            let ops = b.doc().modules.values().find(on).and_then(|m| sat_modules::macros::learn(b.doc(), m.id, key));
            if let Some((_, ops)) = ops {
                b.push(ops);
            }
        }
        Some((clip, b.ops))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(doc: &Document, s: &Starter) -> (Document, TrackId, ClipId) {
        let mut b = Batch::new(doc);
        let (t, op) = Op::add_track("t", None, 0);
        b.push(vec![op]);
        let mut pool = sat_disk::Pool::new();
        let kit = crate::demo_sounds::kit();
        let file = pool.add("kit", kit.0.clone());
        let audio = file.id;
        b.push(vec![Op::AddAudio { file }]);
        let (clip, ops) = s.ops(b.doc(), t, None, Some((audio, kit.1))).unwrap();
        assert!(b.push(ops), "{} applies", s.name);
        (b.doc().clone(), t, clip)
    }

    #[test]
    fn every_ready_made_track_plays_at_once() {
        for s in &STARTERS {
            let (doc, t, clip) = build(&Document::new(1), s);
            assert!(!sat_modules::clip_notes(&doc, clip).is_empty(), "{} has notes", s.name);
            assert_eq!(doc.scenes.len(), 1, "a song without scenes gets one");
            assert!(doc.slots.values().any(|c| *c == clip));
            assert_eq!(doc.tracks[&t].name, s.name);
            // what made the notes reaches the instrument
            let entry = sat_modules::note_entry(&doc, t).unwrap();
            assert!(!sat_modules::feeds(&doc, t).is_empty() && doc.modules.contains_key(&entry));
            // all of its macros found their knob, and made nothing jump
            let on = |z: Option<sat_doc::ZoneId>| z.map_or(0, |z| doc.zones[&z].slots.len());
            let track = &doc.tracks[&t];
            let bound = on(track.source_zone) + on(track.instrument_zone) + on(track.fx_zones.front().copied());
            assert_eq!(bound, s.macros.len(), "{}", s.name);
            // its cards, added with the track, get room
            let mut ops = vec![Op::add_track("t", None, 0).1];
            let Op::AddTrack { id, .. } = &ops[0] else { unreachable!() };
            let (t, mut laid) = (*id, Document::new(1));
            sat_doc::apply(&mut laid, ops[0].clone()).unwrap();
            ops.extend(s.ops(&laid, t, None, None).unwrap().1);
            ops.extend(crate::patch::part_new(&Document::new(1), &ops));
            let mut laid = Document::new(1);
            for op in ops {
                sat_doc::apply(&mut laid, op).unwrap();
            }
            assert!(crate::patch::part(&laid, t).is_empty(), "{}", s.name);
            assert_eq!(s.takes_kit(), doc.modules.values().any(|m| m.audio.is_some()));
        }
    }

    #[test]
    fn all_of_them_together_stay_under_full_scale() {
        let mut pool = sat_disk::Pool::new();
        let (sound, slices) = crate::demo_sounds::kit();
        let file = pool.add("kit", sound.clone());
        let mut b = Batch::new(&Document::new(1));
        let audio = file.id;
        b.push(vec![Op::AddAudio { file }]);
        for s in &STARTERS {
            let (t, op) = Op::add_track("t", None, 0);
            b.push(vec![op]);
            let (_, ops) = s.ops(b.doc(), t, None, Some((audio, slices))).unwrap();
            assert!(b.push(ops));
        }
        let zero = sat_doc::sat_time::Ticks::ZERO;
        let (_, ops) = crate::song::place_scene(b.doc(), b.doc().scenes[0].id, zero).unwrap();
        b.push(ops);
        // two bars: every pattern has come in
        let end = sat_doc::sat_time::Ticks(sat_doc::sat_time::PPQ * 8);
        let (l, r) = sat_compile::render_range(b.doc(), pool.sounds(), 48_000.0, zero, end, false).unwrap();
        let peak = l.iter().chain(&r).fold(0.0f32, |a, x| a.max(x.abs()));
        assert!((0.2..1.0).contains(&peak), "peak {peak}");
    }

    #[test]
    fn a_second_one_gets_its_own_name_and_the_scene_asked_for() {
        let (doc, _, _) = build(&Document::new(1), &STARTERS[1]);
        let mut b = Batch::new(&doc);
        let (t, op) = Op::add_track("t", None, 1);
        let scene = SceneId::new();
        b.push(vec![op, Op::AddScene { id: scene, name: "drop".into(), index: 1 }]);
        let (clip, ops) = STARTERS[1].ops(b.doc(), t, Some(scene), None).unwrap();
        assert!(b.push(ops));
        assert_eq!(b.doc().tracks[&t].name, "bass 2");
        assert_eq!(b.doc().slots.get(&(scene, t)), Some(&clip));
    }
}
