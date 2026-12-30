//! The demo song: a modern rock take on the traditional "House of the
//! Rising Sun", in A minor at 165 bpm, sung by a real singer (see
//! `assets/README.md` for whose recording it is) and built
//! from the DAW's own document ops so it opens, plays and exports like any
//! project. Drop-tuned guitars (plucked strings into two drives and a
//! cabinet filter) and a big kit in half time trade with a chopped
//! breakbeat, an 808 and vapor pads. It shows off song sections,
//! arrangement automation with curves, clip CC lanes, per-note
//! randomisation, the chord builder, sliced samplers, warped vocals, the
//! string, unison and fm oscillators and the wavefolder. The screenshot
//! tool, the tests and the app all open it.

use im::{OrdMap, Vector};
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::chords::{self, Step};
use sat_modules::fx::{
    CHORUS, COMP, CRUSH, DRIVE, EQ, FILTER_DELAY, FX_FILTER, HALL, LIMITER, PHASER, REVERB, TREMOLO, UTILITY,
};
use sat_modules::instrument::{
    ADSR, ATTEN, BASS_808, CV_MIX, FILTER, FM_OP, FOLD, LFO, MIXER, NOTE_IN, SAMPLER, SLEW, STRING, UNISON, VCA, VCO,
    VOICE_OUT,
};

use crate::demo_sounds::{self, pad};

/// The demo's tempo.
pub const BPM: f32 = 165.0;

/// Bars → ticks in 4/4.
pub fn bars(n: i64) -> Ticks {
    Ticks::quarters(n * 4)
}

fn n(start16: i64, len16: i64, pitch: u8, vel: f32) -> Note {
    Note {
        start: Ticks::sixteenths(start16),
        len: Ticks::sixteenths(len16),
        pitch,
        velocity: vel,
        chance: 1.0,
        expr: sat_doc::Expr::NONE,
    }
}

/// A note that plays with `chance` and picks its velocity, pan and gain
/// anew each time from the given ranges (Bitwig-style randomisation).
fn rnd(note: Note, chance: f32, vel_range: f32, pan_range: f32, gain_range: f32) -> Note {
    Note { chance, expr: Expr { vel_range, pan_range, gain_range, ..Expr::NONE }, ..note }
}

/// A modular patch: modules (kind, position, parameter tweaks) and cables
/// (from module index, port, to module index, port).
type Patch<'a> = (&'a [(&'a str, (f32, f32), &'a [(&'a str, f32)])], &'a [(usize, &'a str, usize, &'a str)]);

struct B {
    ops: Vec<Op>,
    /// Counts the fixed ids handed out, so clips and sources keep their ids
    /// (and generators their seeds) from one run to the next.
    ids: u128,
}

impl B {
    /// A fixed id, the same every run.
    fn fixed_id(&mut self) -> u128 {
        self.ids += 1;
        0xde70_0000_0000_0000_0000_0000_0000_0000 | self.ids
    }

    fn group(&mut self, name: &str, color: u8, parent: Option<TrackId>) -> TrackId {
        let (id, op) = Op::add_bus(TrackKind::Group, name, parent, 99);
        self.ops.push(op);
        self.ops.push(Op::SetTrackColor { id, color: Color(color) });
        id
    }

    fn ret(&mut self, name: &str, color: u8) -> TrackId {
        let (id, op) = Op::add_bus(TrackKind::Return, name, None, 99);
        self.ops.push(op);
        self.ops.push(Op::SetTrackColor { id, color: Color(color) });
        id
    }

    /// A track with a source module of `kind` named `src` (none for a track
    /// of audio clips only). Returns the track, the source and the
    /// instrument grid.
    fn track(
        &mut self,
        name: &str,
        color: u8,
        parent: Option<TrackId>,
        src: Option<(&str, &str)>,
    ) -> (TrackId, ModuleId, ZoneId) {
        let (id, op) = Op::add_track(name, parent, 99);
        let Op::AddTrack { grids, .. } = &op else { unreachable!() };
        let (sgrid, ins) = (grids.source.unwrap(), grids.instrument.unwrap());
        self.ops.push(op);
        self.ops.push(Op::SetTrackColor { id, color: Color(color) });
        let seq = ModuleId::from_u128(self.fixed_id());
        if let Some((kind, label)) = src {
            self.ops.push(Op::AddModule {
                id: seq,
                grid: sgrid,
                kind: kind.into(),
                name: label.into(),
                params: sat_modules::default_params(kind),
                pos: (0.0, 0.0),
            });
        }
        (id, seq, ins)
    }

    /// Adds a module of `kind` with `tweaks` to `grid`.
    fn module(&mut self, grid: ZoneId, kind: &str, pos: (f32, f32), tweaks: &[(&str, f32)]) -> ModuleId {
        let id = ModuleId::new();
        let mut params = sat_modules::default_params(kind);
        for (k, v) in tweaks {
            params.insert(k.to_string(), *v);
        }
        let name = sat_modules::label_of(kind).to_string();
        self.ops.push(Op::AddModule { id, grid, kind: kind.into(), name, params, pos });
        id
    }

    /// Builds `patch` on `grid`; returns its modules' ids in order.
    fn patch(&mut self, grid: ZoneId, (mods, cables): Patch) -> Vec<ModuleId> {
        let ids: Vec<ModuleId> = mods.iter().map(|(k, pos, t)| self.module(grid, k, *pos, t)).collect();
        for (a, pa, b, pb) in cables {
            self.ops.push(Op::Connect {
                id: CableId::new(),
                from: PortRef::new(ids[*a], *pa),
                to: Endpoint::Port(PortRef::new(ids[*b], *pb)),
            });
        }
        ids
    }

    /// Sets a source module's parameter.
    fn set(&mut self, module: ModuleId, param: &str, value: f32) {
        self.ops.push(Op::SetValue { target: ParamTarget::Module { module, param: param.into() }, value });
    }

    /// The fx grid of a track added by these ops.
    fn fx_grid(&self, doc: &Document, track: TrackId) -> ZoneId {
        self.ops
            .iter()
            .find_map(|op| match op {
                Op::AddTrack { id, grids, .. } if *id == track => Some(grids.fx),
                _ => None,
            })
            .unwrap_or_else(|| doc.tracks[&track].fx_zones[0])
    }

    /// Fills a track's fx grid with `effects` in series; returns their ids.
    #[allow(clippy::type_complexity)]
    fn fx(&mut self, doc: &Document, track: TrackId, effects: &[(&str, &[(&str, f32)])]) -> Vec<ModuleId> {
        let grid = self.fx_grid(doc, track);
        let ops = sat_modules::fx::chain(grid, effects);
        let ids = ops
            .iter()
            .filter_map(|op| match op {
                Op::AddModule { id, kind, .. } if kind != sat_modules::fx::FX_IN && kind != sat_modules::fx::FX_OUT => {
                    Some(*id)
                }
                _ => None,
            })
            .collect();
        self.ops.extend(ops);
        ids
    }

    /// The first module of `kind` added to `grid`, with its parameters.
    fn module_on(&self, grid: ZoneId, kind: &str) -> (ModuleId, OrdMap<String, f32>) {
        self.ops
            .iter()
            .find_map(|op| match op {
                Op::AddModule { id, grid: g, kind: k, params, .. } if *g == grid && k == kind => {
                    Some((*id, params.clone()))
                }
                _ => None,
            })
            .expect("module added")
    }

    /// Assigns macro `index` of `grid`: `name`, driving (module kind,
    /// parameter, knob range) on that grid, set where the first one sits now.
    fn macro_slot(&mut self, grid: ZoneId, index: u8, name: &str, binds: &[(&str, &str, f32, f32)]) {
        let mut value = 0.0;
        let mut out = Vector::new();
        for (k, (kind, param, lo, hi)) in binds.iter().enumerate() {
            let (module, params) = self.module_on(grid, kind);
            if k == 0 {
                let spec = sat_modules::spec(kind, param).expect("known parameter");
                let pos = spec.pos(params.get(*param).copied().unwrap_or(spec.default)) as f32;
                value = ((pos - lo) / (hi - lo)).clamp(0.0, 1.0);
            }
            out.push_back(MacroBind { module, param: param.to_string(), lo: *lo, hi: *hi });
        }
        self.ops.push(Op::SetMacroSlot { grid, index, slot: Some(MacroSlot { name: name.into(), binds: out }) });
        self.ops.push(Op::SetValue { target: ParamTarget::Macro { zone: grid, index }, value });
    }

    /// A clip of `len_bars` fed by `seq` playing `notes`, placed at each
    /// (start bar, bars) of `at` (looping); no places: a launcher clip.
    #[allow(clippy::too_many_arguments)]
    fn clip(
        &mut self,
        track: TrackId,
        seq: ModuleId,
        name: &str,
        color: u8,
        len_bars: i64,
        notes: Vec<Note>,
        at: &[(i64, i64)],
    ) -> ClipId {
        let id = ClipId::from_u128(self.fixed_id());
        self.ops.extend([
            Op::AddClip {
                id,
                track,
                name: name.into(),
                color: Color(color),
                length: bars(len_bars),
                looped: true,
                seed: 1,
            },
            Op::Connect { id: CableId::new(), from: PortRef::new(seq, "notes"), to: Endpoint::Inlet(id) },
            Op::WritePattern { module: seq, clip: id, notes: Vector::from(notes) },
        ]);
        self.place(id, at);
        id
    }

    fn place(&mut self, clip: ClipId, at: &[(i64, i64)]) {
        for (start, len) in at {
            self.ops.push(Op::AddPlacement {
                id: PlacementId::new(),
                clip,
                start: bars(*start),
                offset: Ticks::ZERO,
                length: bars(*len),
            });
        }
    }

    /// An audio clip `len` long, placed whole at `start` (both in ticks).
    fn audio_clip(
        &mut self,
        track: TrackId,
        name: &str,
        color: u8,
        start: Ticks,
        len: Ticks,
        audio: AudioClip,
    ) -> ClipId {
        let id = ClipId::from_u128(self.fixed_id());
        self.ops.extend([
            Op::AddClip { id, track, name: name.into(), color: Color(color), length: len, looped: false, seed: 1 },
            Op::SetClipAudio { clip: id, audio: Some(audio) },
            Op::AddPlacement { id: PlacementId::new(), clip: id, start, offset: Ticks::ZERO, length: len },
        ]);
        id
    }

    /// An automation lane on `target` through (bar, value, curve) points.
    fn lane(&mut self, target: ParamTarget, points: &[(f64, f32, Curve)]) {
        let id = LaneId::new();
        self.ops.push(Op::AddLane { id, target });
        self.ops.push(Op::SetLanePoints { id, points: points.iter().map(|(b, v, c)| bp(*b, *v, *c)).collect() });
    }

    /// A clip CC lane: `module`'s `param` through (bar in the clip, value) points.
    fn cc(&mut self, clip: ClipId, module: ModuleId, param: &str, points: &[(f64, f32, Curve)]) {
        self.ops.push(Op::SetClipEnvelope {
            clip,
            target: ParamTarget::Module { module, param: param.into() },
            points: points.iter().map(|(b, v, c)| bp(*b, *v, *c)).collect(),
        });
    }
}

/// A breakpoint at `bar` (fractions allowed).
fn bp(bar: f64, value: f32, curve: Curve) -> Breakpoint {
    Breakpoint { tick: Ticks((bar * 4.0 * PPQ as f64).round() as i64), value, curve }
}

/// The demo project and the clip that starts selected.
pub struct Demo {
    /// The document.
    pub doc: Document,
    /// The clip shown in the bottom panel.
    pub selected: ClipId,
    /// The sounds its samplers play (generated, so the demo needs no files).
    pub sounds: sat_disk::Pool,
}

/// Detuned saws and a triangle an octave up through a slowly breathing
/// low-pass, all of it drifting in pitch like a worn tape: vapor pads.
const PADS: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 8.0)]),
        (LFO, (0.0, 330.0), &[("rate", 0.35), ("depth", 0.12)]),
        (CV_MIX, (196.0, 0.0), &[("g1", 1.0), ("g2", 1.0)]),
        (UNISON, (392.0, 0.0), &[("voices", 5.0), ("detune", 18.0), ("level", 0.6)]),
        (VCO, (392.0, 330.0), &[("wave", 1.0), ("tune", 12.0), ("level", 0.35)]),
        (MIXER, (588.0, 0.0), &[("g1", 0.0), ("g2", -3.0), ("g3", -60.0)]),
        (FILTER, (784.0, 0.0), &[("cutoff", 1400.0), ("res", 0.15), ("amount", 0.35), ("track", 0.3)]),
        (VCA, (980.0, 0.0), &[]),
        (VOICE_OUT, (1176.0, 0.0), &[("level", -14.0)]),
        (ADSR, (588.0, 330.0), &[("a", 0.7), ("d", 1.6), ("s", 0.75), ("r", 1.6)]),
    ],
    &[
        (0, "pitch", 2, "1"),
        (1, "out", 2, "2"),
        (2, "out", 3, "pitch"),
        (2, "out", 4, "pitch"),
        (3, "out", 5, "1"),
        (4, "out", 5, "2"),
        (5, "out", 6, "in"),
        (6, "out", 7, "in"),
        (7, "out", 8, "in"),
        (0, "gate", 9, "gate"),
        (9, "env", 7, "cv"),
        (9, "env", 6, "cutoff"),
    ],
);

/// A mono lead: a hard-synced saw over a square, with glide and vibrato.
const LEAD: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 1.0)]),
        (SLEW, (196.0, 0.0), &[("rise", 0.035), ("fall", 0.035)]),
        (LFO, (196.0, 230.0), &[("rate", 5.4), ("depth", 0.2)]),
        (CV_MIX, (392.0, 0.0), &[("g1", 1.0), ("g2", 1.0)]),
        (VCO, (588.0, 0.0), &[("wave", 2.0), ("level", 0.6)]),
        (VCO, (588.0, 300.0), &[("wave", 3.0), ("fine", 8.0), ("level", 0.35), ("pw", 0.3)]),
        (MIXER, (784.0, 0.0), &[("g1", 0.0), ("g2", -2.0), ("g3", -60.0)]),
        (FILTER, (980.0, 0.0), &[("cutoff", 2600.0), ("res", 0.3), ("amount", 0.35), ("track", 0.5)]),
        (VCA, (1176.0, 0.0), &[]),
        (VOICE_OUT, (1372.0, 0.0), &[("level", -2.0)]),
        (ADSR, (784.0, 300.0), &[("a", 0.008), ("d", 0.4), ("s", 0.65), ("r", 0.25)]),
    ],
    &[
        (0, "pitch", 1, "in"),
        (1, "out", 3, "1"),
        (2, "out", 3, "2"),
        (3, "out", 4, "pitch"),
        (3, "out", 5, "pitch"),
        (4, "out", 6, "1"),
        (5, "out", 6, "2"),
        (6, "out", 7, "in"),
        (7, "out", 8, "in"),
        (8, "out", 9, "in"),
        (0, "gate", 10, "gate"),
        (10, "env", 8, "cv"),
        (10, "env", 7, "cutoff"),
    ],
);

/// An electric guitar before its amp: a plucked string whose highs open up
/// with velocity, so soft notes are palm mutes. The amp is in the fx.
const GUITAR: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 8.0)]),
        (STRING, (196.0, 0.0), &[("decay", 7.0), ("bright", 0.8), ("pick", 0.13), ("pluck", 1.0)]),
        (ATTEN, (196.0, 330.0), &[("amount", 1.0), ("offset", -0.6)]),
        (FILTER, (392.0, 0.0), &[("cutoff", 1500.0), ("res", 0.1), ("amount", 1.0), ("track", 0.2)]),
        (VCA, (588.0, 0.0), &[]),
        (VOICE_OUT, (784.0, 0.0), &[("level", 0.0)]),
        (ADSR, (392.0, 330.0), &[("a", 0.001), ("d", 0.1), ("s", 1.0), ("r", 0.035)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "gate", 1, "gate"),
        (0, "vel", 2, "in"),
        (1, "out", 3, "in"),
        (2, "out", 3, "cutoff"),
        (3, "out", 4, "in"),
        (4, "out", 5, "in"),
        (0, "gate", 6, "gate"),
        (6, "env", 4, "cv"),
    ],
);

/// A reese bass: a stack of detuned saws, folded and filtered.
const REESE: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 1.0)]),
        (UNISON, (196.0, 0.0), &[("voices", 4.0), ("detune", 22.0), ("width", 0.4), ("level", 0.8)]),
        (LFO, (196.0, 400.0), &[("rate", 1.375), ("depth", 0.35)]),
        (FOLD, (392.0, 0.0), &[("fold", 0.18), ("amount", 0.3)]),
        (FILTER, (588.0, 0.0), &[("cutoff", 900.0), ("res", 0.25), ("amount", 0.3), ("track", 0.3)]),
        (VCA, (784.0, 0.0), &[]),
        (VOICE_OUT, (980.0, 0.0), &[("level", -4.0)]),
        (ADSR, (392.0, 330.0), &[("a", 0.003), ("d", 0.25), ("s", 0.8), ("r", 0.06)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (1, "out", 3, "in"),
        (2, "out", 3, "fold"),
        (3, "out", 4, "in"),
        (4, "out", 5, "in"),
        (5, "out", 6, "in"),
        (0, "gate", 7, "gate"),
        (7, "env", 5, "cv"),
        (7, "env", 4, "cutoff"),
    ],
);

/// Two fm operators, one modulating the other as hard as the key is struck:
/// a glassy electric piano.
const KEYS: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 10.0)]),
        (FM_OP, (196.0, 330.0), &[("ratio", 3.0), ("level", 0.55)]),
        (FM_OP, (392.0, 0.0), &[("ratio", 3.0), ("fm", 0.22), ("level", 0.8)]),
        (VCA, (588.0, 0.0), &[]),
        (VOICE_OUT, (784.0, 0.0), &[("level", -8.0)]),
        (ADSR, (392.0, 400.0), &[("a", 0.002), ("d", 1.6), ("s", 0.12), ("r", 0.7)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "pitch", 2, "pitch"),
        (1, "out", 2, "fm"),
        (2, "out", 3, "in"),
        (3, "out", 4, "in"),
        (0, "gate", 5, "gate"),
        (5, "env", 3, "cv"),
    ],
);

/// A narrow pulse and a saw an octave up, plucked by a snappy filter
/// envelope: the trance-gated arp.
const PLUCK: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 8.0)]),
        (VCO, (196.0, 0.0), &[("wave", 3.0), ("level", 0.5), ("pw", 0.25)]),
        (VCO, (196.0, 300.0), &[("wave", 2.0), ("tune", 12.0), ("level", 0.3)]),
        (MIXER, (392.0, 0.0), &[("g1", 0.0), ("g2", 0.0), ("g3", -60.0)]),
        (FILTER, (588.0, 0.0), &[("cutoff", 900.0), ("res", 0.35), ("amount", 0.65), ("track", 0.4)]),
        (VCA, (784.0, 0.0), &[]),
        (VOICE_OUT, (980.0, 0.0), &[("level", -4.0)]),
        (ADSR, (392.0, 300.0), &[("a", 0.001), ("d", 0.2), ("s", 0.0), ("r", 0.2)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "pitch", 2, "pitch"),
        (1, "out", 3, "1"),
        (2, "out", 3, "2"),
        (3, "out", 4, "in"),
        (4, "out", 5, "in"),
        (5, "out", 6, "in"),
        (0, "gate", 7, "gate"),
        (7, "env", 5, "cv"),
        (7, "env", 4, "cutoff"),
    ],
);

/// The guitars' riff in drop a, over four bars: (start, length) in
/// sixteenths, root, and struck open (loud and bright) or palm muted.
const RIFF: [(i64, i64, u8, bool); 26] = [
    (0, 3, 33, true),
    (3, 1, 33, false),
    (4, 1, 33, false),
    (6, 1, 33, false),
    (7, 1, 33, false),
    (8, 2, 36, true),
    (10, 1, 33, false),
    (11, 1, 33, false),
    (12, 4, 38, true),
    (16, 3, 33, true),
    (19, 1, 33, false),
    (20, 1, 33, false),
    (22, 1, 33, false),
    (23, 1, 33, false),
    (24, 2, 36, true),
    (26, 2, 33, false),
    (28, 4, 43, true),
    (32, 3, 33, true),
    (35, 1, 33, false),
    (36, 1, 33, false),
    (38, 1, 33, false),
    (39, 1, 33, false),
    (40, 4, 36, true),
    (44, 4, 38, true),
    (48, 8, 41, true),
    (56, 8, 40, true),
];

/// A power chord: the root, its fifth and the octave.
fn power(start: i64, len: i64, root: u8, open: bool) -> impl Iterator<Item = Note> {
    let vel = if open { 1.0 } else { 0.42 };
    let tones: &[u8] = if open { &[0, 7, 12] } else { &[0, 7] };
    tones.iter().map(move |t| rnd(n(start, len, root + t, vel), 1.0, 0.06, 0.0, 0.0))
}

/// The song's chords, a bar each over the sixteen bars of a verse:
/// (chord, its root in the guitars). The classic changes, with an e major
/// where the tune has its g sharp.
const CHANGES: [(Step, u8); 16] = {
    const AM: (Step, u8) = (Step::Degree(0, 3), 33);
    const C: (Step, u8) = (Step::Degree(2, 3), 36);
    const DM: (Step, u8) = (Step::Degree(3, 4), 38);
    const F: (Step, u8) = (Step::Degree(5, 4), 41);
    const E: (Step, u8) = (Step::Fixed(7, chords::quality::MAJ), 40);
    [AM, C, DM, F, AM, C, E, E, AM, C, F, E, E, AM, AM, E]
};

/// The sung verse: where each syllable that matters starts in the
/// recording (seconds) and the beat it lands on, counted from a beat ahead
/// of the first bar.
const SUNG: [(f64, f64); 22] = [
    (0.08, 1.0),
    (1.47, 5.0),
    (2.51, 8.0),
    (3.21, 10.0),
    (3.85, 12.0),
    (4.93, 16.0),
    (5.35, 17.0),
    (6.58, 20.0),
    (7.58, 23.0),
    (8.33, 25.0),
    // the end of "sun": the breath after it takes up the slack
    (8.95, 26.7),
    (9.78, 31.5),
    (10.35, 33.0),
    (11.13, 35.0),
    (11.93, 37.0),
    (12.85, 39.5),
    (13.54, 41.0),
    (14.16, 43.0),
    (15.18, 46.0),
    (16.38, 49.0),
    (17.53, 52.0),
    (17.90, 53.0),
];

/// The vocal, decoded once per process.
fn vocal() -> &'static sat_disk::Sample {
    static VOCAL: std::sync::OnceLock<sat_disk::Sample> = std::sync::OnceLock::new();
    VOCAL.get_or_init(|| {
        sat_disk::decode_bytes(include_bytes!("../../../assets/vocals/rising_sun.wav")).expect("a wav file")
    })
}

/// A quarter-note position, fractions allowed.
fn beat(b: f64) -> Ticks {
    Ticks((b * PPQ as f64).round() as i64)
}

/// Ticks a sound of `secs` lasts at the demo tempo, rounded up to a sixteenth.
fn ticks_of(secs: f32) -> Ticks {
    let sixteenths = (secs * BPM / 60.0 * 4.0).ceil() as i64;
    Ticks::sixteenths(sixteenths.max(1))
}

/// Seconds in a bar at the demo tempo.
pub fn bar_secs() -> f32 {
    60.0 / BPM * 4.0
}

/// Builds the demo project.
pub fn demo() -> Demo {
    let mut doc = Document::new(42);
    let mut b = B { ops: Vec::new(), ids: 0 };
    let mut sounds = sat_disk::Pool::new();
    let snd = demo_sounds::sounds(bar_secs());
    let mut pool = |b: &mut B, id: u128, name: &str, s: &sat_disk::Sample| -> AudioId {
        let f = sounds.add_with_id(AudioId::from_u128(id), name, s.clone());
        b.ops.push(Op::AddAudio { file: f.clone() });
        f.id
    };
    let hits = |p: u8, steps: &[i64], vel: f32| -> Vec<Note> { steps.iter().map(|s| n(*s, 1, p, vel)).collect() };
    let human = |v: Vec<Note>, chance: f32, vel: f32| v.into_iter().map(move |x| rnd(x, chance, vel, 0.0, 0.0));

    // ---- drums: a big rock kit in half time, a chopped breakbeat at full speed
    let drums = b.group("drums", 0, None);
    let (kit, kseq, kins) = b.track("kit", 0, Some(drums), Some((sat_modules::DRUM_SEQ, "drum seq")));
    let kit_snd = pool(&mut b, 0xa0, "rock kit", &snd.rock);
    let sampler = b.module(
        kins,
        SAMPLER,
        (0.0, 0.0),
        &[("mode", 1.0), ("attack", 0.0005), ("release", 0.08), ("vel", 0.6), ("level", -3.0)],
    );
    b.ops.push(Op::SetModuleAudio { module: sampler, audio: Some(kit_snd) });
    b.ops.push(Op::SetModuleSlices { module: sampler, slices: snd.rock_slices.iter().copied().collect() });
    let (kick, snare, ghost, ohat, crash, ride) =
        (pad("kick"), pad("snare"), pad("ghost"), pad("op hat"), pad("crash"), pad("ride"));
    let fill = |at: i64| -> Vec<Note> {
        [snare, snare, pad("hi tom"), pad("hi tom"), pad("mid tom"), pad("low tom"), pad("floor tom"), pad("floor tom")]
            .into_iter()
            .enumerate()
            .map(|(i, p)| n(at + i as i64, 1, p, 0.7 + 0.04 * i as f32))
            .collect()
    };
    // the riff: kicks locked to the guitars' open chords, snare on three
    let mut riff = vec![n(0, 1, crash, 1.0)];
    riff.extend(hits(kick, &[0, 3, 6, 12, 16, 19, 22, 28, 32, 35, 38, 44, 48, 50, 54], 1.0));
    riff.extend(hits(snare, &[8, 24, 40], 1.0));
    riff.extend(hits(ohat, &(1..14).map(|q| q * 4).collect::<Vec<_>>(), 0.75));
    riff.extend(fill(56));
    let k_riff = b.clip(kit, kseq, "kit riff", 0, 4, riff, &[(8, 8), (52, 8)]);
    // the drop: crashes riding, a kick that pushes, toms at the turn
    let mut drop: Vec<Note> = [0, 32, 64, 96].iter().map(|s| n(*s, 1, crash, 1.0)).collect();
    for bar in 0..8 {
        let s = bar * 16;
        drop.extend(
            hits(kick, if bar % 2 == 0 { &[0, 6, 10] } else { &[0, 3, 6, 14] }, 1.0)
                .into_iter()
                .map(|x| Note { start: x.start + bars(bar), ..x }),
        );
        if bar < 7 {
            drop.push(n(s + 8, 1, snare, 1.0));
        }
        for q in (0..if bar == 7 { 8 } else { 16 }).step_by(4) {
            if !(q == 0 && bar % 2 == 0) {
                drop.push(rnd(n(s + q, 1, ride, if q % 8 == 0 { 0.95 } else { 0.75 }), 1.0, 0.1, 0.1, 0.0));
            }
        }
        drop.extend(human(hits(ghost, &[s + 5, s + 13], 0.35), 0.45, 0.15));
    }
    drop.extend(fill(120));
    let k_drop = b.clip(kit, kseq, "kit drop", 0, 8, drop, &[(36, 16), (72, 16)]);
    // builds: a snare roll that doubles up and swells
    let mut build = hits(kick, &(0..14).map(|q| q * 4).collect::<Vec<_>>(), 0.85);
    let roll: Vec<i64> = (0..32).step_by(4).chain((32..48).step_by(2)).chain(48..60).collect();
    build.extend(roll.into_iter().map(|s| n(s, 1, snare, 0.3 + 0.7 * s as f32 / 60.0)));
    let k_build = b.clip(kit, kseq, "kit build", 0, 4, build, &[(32, 4), (68, 4)]);
    let k_end = b.clip(kit, kseq, "kit end", 0, 1, vec![n(0, 1, crash, 1.0), n(0, 1, kick, 1.0)], &[(88, 1)]);

    let (brk, xseq, xins) = b.track("breakbeat", 2, Some(drums), Some((sat_modules::DRUM_SEQ, "drum seq")));
    let break_snd = pool(&mut b, 0xa1, "break kit", &snd.kit);
    let breaker = b.module(
        xins,
        SAMPLER,
        (0.0, 0.0),
        &[("mode", 1.0), ("tune", 2.0), ("attack", 0.0005), ("release", 0.03), ("vel", 0.8), ("level", -3.0)],
    );
    b.ops.push(Op::SetModuleAudio { module: breaker, audio: Some(break_snd) });
    b.ops.push(Op::SetModuleSlices { module: breaker, slices: snd.slices.iter().copied().collect() });
    // two bars of breakbeat, then the same with the snare displaced and rolled
    let mut amen = Vec::new();
    for half in 0..2 {
        let o = half * 32;
        let at = |v: &[i64]| v.iter().map(|s| s + o).collect::<Vec<_>>();
        amen.extend(hits(
            kick,
            &at(if half == 0 { &[0, 2, 10, 11, 16, 18, 26] } else { &[0, 2, 10, 18, 26, 27] }),
            0.95,
        ));
        amen.extend(human(
            hits(snare, &at(if half == 0 { &[4, 12, 20, 28] } else { &[4, 14, 20, 30] }), 0.95),
            1.0,
            0.06,
        ));
        amen.extend(human(hits(ghost, &at(&[7, 9, 15, 23, 25]), 0.45), 0.8, 0.2));
        for s in (0..32).step_by(2) {
            amen.push(rnd(n(o + s, 1, ride, if s % 4 == 0 { 0.6 } else { 0.42 }), 1.0, 0.15, 0.2, 0.0));
        }
    }
    let roll: Vec<Note> = (0..6).map(|i| n(58 + i, 1, ghost, 0.45 + 0.09 * i as f32)).collect();
    amen.extend(roll);
    let x_main = b.clip(brk, xseq, "breakbeat", 2, 4, amen.clone(), &[(16, 16), (52, 8), (80, 8)]);
    let x_thin = b.clip(brk, xseq, "break thin", 2, 4, amen, &[(4, 4), (64, 4)]);

    // ---- low end: the 808 under the verses, a reese under the guitars
    let low = b.group("low end", 1, None);
    let (sub, bseq, bins) = b.track("808", 1, Some(low), Some((sat_modules::PIANO_ROLL, "piano roll")));
    let bass = b.module(
        bins,
        BASS_808,
        (0.0, 0.0),
        &[("level", -5.0), ("decay", 1.6), ("glide", 0.06), ("punch", 9.0), ("drive", 0.35), ("tone", 1600.0)],
    );
    // the 808 stays off the sub-bass cellar: roots below g go up an octave
    let low_root = |r: u8| if r > 38 { r - 12 } else { r };
    let mut sv = Vec::new();
    for (i, (_, r)) in CHANGES.iter().enumerate() {
        let o = i as i64 * 16;
        let r = low_root(*r);
        let hits: &[(i64, i64, u8, f32)] = if i % 2 == 0 {
            &[(0, 7, 0, 0.95), (10, 5, 0, 0.8)]
        } else {
            &[(0, 6, 0, 0.9), (6, 3, 12, 0.75), (10, 6, 0, 0.9)]
        };
        sv.extend(hits.iter().map(|(s, l, up, v)| n(o + s, *l, r + up, *v)));
    }
    let s_verse = b.clip(sub, bseq, "808 verse", 1, 16, sv, &[(16, 16)]);
    let long = |vel: f32| -> Vec<Note> {
        CHANGES.iter().enumerate().map(|(i, (_, r))| n(i as i64 * 16, 15, low_root(*r), vel)).collect()
    };
    let s_break = b.clip(sub, bseq, "808 break", 1, 16, long(0.75), &[(60, 8)]);
    let s_drop = b.clip(sub, bseq, "808 drop", 1, 16, long(0.9), &[(36, 16), (72, 16)]);

    let (reese, rseq, rins) = b.track("reese", 1, Some(low), Some((sat_modules::PIANO_ROLL, "piano roll")));
    let reese_mods = b.patch(rins, REESE);
    let riff_bass: Vec<Note> = RIFF
        .iter()
        .map(|(s, l, r, open)| n(*s, *l, if *r > 38 { r - 12 } else { *r }, if *open { 0.95 } else { 0.7 }))
        .collect();
    let r_riff = b.clip(reese, rseq, "reese riff", 1, 4, riff_bass, &[(8, 8), (52, 8)]);
    let mut rd = Vec::new();
    for (i, (_, r)) in CHANGES.iter().enumerate() {
        for e in 0..8 {
            let s = i as i64 * 16 + e * 2;
            let r = low_root(*r);
            rd.push(n(s, 2, if e == 7 { r + 12 } else { r }, if e % 4 == 0 { 0.95 } else { 0.8 }));
        }
    }
    let r_drop = b.clip(reese, rseq, "reese drop", 1, 16, rd, &[(36, 16), (72, 16)]);
    b.cc(
        r_drop,
        reese_mods[3],
        "fold",
        &[(0.0, 0.12, Curve::Bend(0.3)), (12.0, 0.3, Curve::Linear), (16.0, 0.5, Curve::Linear)],
    );

    // ---- guitars: the riff played twice, once each side
    let guitars = b.group("guitars", 4, None);
    let riff_notes: Vec<Note> = RIFF.iter().flat_map(|(s, l, r, o)| power(*s, *l, *r, *o)).collect();
    let mut wall = Vec::new();
    let mut chug = Vec::new();
    for (i, (_, r)) in CHANGES.iter().enumerate() {
        let o = i as i64 * 16;
        let strums: &[(i64, i64)] =
            if i % 2 == 0 { &[(0, 6), (6, 4), (10, 6)] } else { &[(0, 6), (6, 2), (8, 4), (12, 4)] };
        for (s, l) in strums {
            wall.extend(power(o + s, *l, *r, true));
        }
        for s in [0, 3, 6, 8, 11, 14] {
            chug.extend(power(o + s, 1, *r, false));
        }
    }
    // the second take is a hair late here and early there, as a player is
    let loose = |v: &[Note], by: i64| -> Vec<Note> {
        v.iter()
            .map(|x| {
                let k = x.start.0 / Ticks::sixteenths(1).0;
                Note { start: Ticks((x.start.0 + (k * 7 % 5 - 1) * by).max(0)), ..*x }
            })
            .collect()
    };
    let mut gtrs = Vec::new();
    for (i, (name, pick, tone, pan)) in
        [("guitar l", 0.12, 0.8, -0.9), ("guitar r", 0.17, 0.74, 0.9)].into_iter().enumerate()
    {
        let (g, gseq, gins) = b.track(name, 4, Some(guitars), Some((sat_modules::PIANO_ROLL, "piano roll")));
        let m = b.patch(gins, GUITAR);
        b.set(m[1], "pick", pick);
        b.set(m[1], "bright", tone);
        let by = i as i64 * 5;
        let c_riff = b.clip(g, gseq, "riff", 4, 4, loose(&riff_notes, by), &[(8, 8), (52, 8)]);
        let c_wall = b.clip(g, gseq, "wall", 4, 16, loose(&wall, by), &[(36, 16), (72, 16)]);
        let c_chug = b.clip(g, gseq, "chug", 4, 16, loose(&chug, by), &[(16, 16)]);
        let c_end = b.clip(g, gseq, "last chord", 4, 4, power(0, 60, 33, true).collect(), &[(88, 4)]);
        b.ops.push(Op::SetValue { target: ParamTarget::Pan(g), value: pan });
        gtrs.push((g, c_riff, c_wall, c_chug, c_end));
    }

    // ---- synths: vapor pads from the chord builder, glassy keys, an arp, the lead
    let music = b.group("synths", 6, None);
    let (pads, cb, pins) = b.track("pads", 6, Some(music), Some((chords::CHORD_BUILDER, "chord builder")));
    for (k, v) in [("octave", 3.0), ("voicing", 3.0), ("rhythm", 0.0), ("gate", 1.0), ("vel", 0.6)] {
        b.set(cb, k, v);
    }
    b.patch(pins, PADS);
    let changes: Vec<ChordSlot> =
        CHANGES.iter().enumerate().map(|(i, (c, _))| c.slot(bars(i as i64), bars(1))).collect();
    let c_pads = b.clip(pads, cb, "chords", 6, 16, Vec::new(), &[(0, 8), (16, 16), (36, 16), (60, 8), (72, 16)]);
    b.ops.push(chords::write(cb, c_pads, changes));
    let c_rise = b.clip(pads, cb, "chords build", 6, 4, Vec::new(), &[(32, 4), (68, 4)]);
    b.ops.push(chords::write(
        cb,
        c_rise,
        vec![CHANGES[3].0.slot(bars(0), bars(2)), CHANGES[7].0.slot(bars(2), bars(2))],
    ));
    let c_out = b.clip(pads, cb, "last chord", 6, 8, Vec::new(), &[(88, 8)]);
    b.ops.push(chords::write(cb, c_out, vec![Step::Degree(0, 5).slot(bars(0), bars(8))]));

    // the keys' figure: a broken chord a bar, thinned by chance
    let (keys, yseq, yins) = b.track("keys", 6, Some(music), Some((sat_modules::PIANO_ROLL, "piano roll")));
    b.patch(yins, KEYS);
    // the tones of each chord, close to one another
    let tones = |root: u8| -> [u8; 4] {
        match root {
            33 => [57, 64, 69, 72],
            36 => [60, 64, 67, 72],
            38 => [57, 62, 65, 69],
            41 => [57, 60, 65, 69],
            _ => [56, 59, 64, 71],
        }
    };
    let mut figure = Vec::new();
    for (i, (_, r)) in CHANGES.iter().enumerate() {
        let (o, t) = (i as i64 * 16, tones(*r));
        for (s, l, k, v) in [(0, 8, 0, 0.7), (4, 6, 1, 0.5), (6, 6, 3, 0.65), (10, 4, 2, 0.5), (14, 3, 1, 0.45)] {
            figure.push(rnd(n(o + s, l, t[k], v), 1.0, 0.1, 0.25, 0.0));
        }
    }
    let y_main = b.clip(keys, yseq, "keys", 6, 16, figure, &[(0, 8), (16, 16), (60, 8), (88, 1)]);

    let (arp, aseq, ains) = b.track("arp", 5, Some(music), Some((sat_modules::PIANO_ROLL, "piano roll")));
    let pluck = b.patch(ains, PLUCK);
    let order = [0usize, 2, 1, 3, 2, 1, 3, 2, 0, 3, 1, 2, 3, 1, 2, 3];
    let run = |chords: &[(Step, u8)], up: u8| -> Vec<Note> {
        (0..chords.len() as i64 * 16)
            .map(|s| {
                let pitch = tones(chords[(s / 16) as usize].1)[order[(s % 16) as usize]] + up;
                let note = n(s, 1, pitch, if s % 4 == 0 { 0.7 } else { 0.5 });
                rnd(note, if s % 2 == 1 { 0.7 } else { 1.0 }, 0.2, 0.4, 0.0)
            })
            .collect()
    };
    let rise = [CHANGES[3], CHANGES[3], CHANGES[7], CHANGES[7]];
    let a_main = b.clip(arp, aseq, "arp", 5, 16, run(&CHANGES, 0), &[(16, 16)]);
    let a_drop = b.clip(arp, aseq, "arp drop", 5, 16, run(&CHANGES, 12), &[(36, 16), (72, 16)]);
    let a_rise = b.clip(arp, aseq, "arp build", 5, 4, run(&rise, 12), &[(32, 4), (68, 4)]);
    b.cc(a_main, pluck[4], "cutoff", &[(0.0, 350.0, Curve::Bend(0.4)), (16.0, 3200.0, Curve::Linear)]);

    let (lead, lseq, lins) = b.track("lead", 3, Some(music), Some((sat_modules::PIANO_ROLL, "piano roll")));
    let lead_mods = b.patch(lins, LEAD);
    let hook_notes: [(i64, i64, u8); 27] = [
        (0, 6, 69),
        (6, 4, 72),
        (10, 6, 76),
        (16, 6, 74),
        (22, 4, 72),
        (26, 6, 71),
        (32, 6, 69),
        (38, 4, 72),
        (42, 6, 81),
        (48, 8, 77),
        (56, 4, 76),
        (60, 4, 80),
        (64, 6, 81),
        (70, 4, 79),
        (74, 6, 76),
        (80, 6, 79),
        (86, 4, 77),
        (90, 6, 74),
        (96, 6, 76),
        (102, 4, 81),
        (106, 6, 84),
        (112, 6, 84),
        (118, 2, 83),
        (120, 2, 80),
        (122, 2, 76),
        (124, 2, 71),
        (126, 2, 68),
    ];
    let hook: Vec<Note> = hook_notes.iter().map(|(s, l, p)| rnd(n(*s, *l, *p, 0.8), 1.0, 0.08, 0.0, 0.0)).collect();
    let selected = b.clip(lead, lseq, "hook", 3, 8, hook, &[(8, 8), (52, 8)]);
    // in the drops it answers the singer, in the gaps between the lines
    let gaps = [
        (52, 4, 81),
        (56, 4, 84),
        (60, 4, 81),
        (104, 4, 80),
        (108, 4, 83),
        (112, 6, 88),
        (118, 6, 86),
        (124, 4, 83),
        (222, 4, 76),
        (226, 6, 81),
        (232, 4, 84),
        (236, 4, 86),
        (240, 8, 88),
        (248, 4, 83),
        (252, 4, 80),
    ];
    let answer = gaps.iter().map(|(s, l, p)| n(*s, *l, *p, 0.75)).collect();
    let l_answer = b.clip(lead, lseq, "answers", 3, 16, answer, &[(36, 16), (72, 16)]);
    b.cc(
        selected,
        lead_mods[2],
        "depth",
        &[(0.0, 0.12, Curve::Hold), (6.5, 0.12, Curve::Bend(0.5)), (8.0, 0.5, Curve::Linear)],
    );

    // ---- vocals
    let vocals = b.group("vocals", 7, None);
    let (vox, _, _) = b.track("vox", 7, Some(vocals), None);
    let (dubs, _, _) = b.track("vox dubs", 7, Some(vocals), None);
    let (tape, _, _) = b.track("vox tape", 7, Some(vocals), None);
    let sung = pool(&mut b, 0xb0, "rising sun vocal", vocal());
    let take = AudioClip::single(Take { audio: sung, name: "take 1".into(), offset: 0 });
    // the verse on the grid, every syllable pinned to its beat
    let verse = |pitch: f32, gain_db: f32| AudioClip {
        gain_db,
        fade_in: Ticks::sixteenths(1),
        fade_out: Ticks::sixteenths(4),
        warp: Some(Warp {
            mode: WarpMode::Tones,
            pitch,
            markers: SUNG.iter().map(|(secs, at)| WarpMarker { tick: beat(*at), secs: *secs }).collect(),
            ..Warp::at(BPM)
        }),
        ..take.clone()
    };
    for (at, name, gain) in [(16, "verse", -3.0), (36, "chorus", 0.0), (72, "chorus 2", 0.0)] {
        b.audio_clip(vox, name, 7, bars(at) - beat(1.0), beat(57.0), verse(0.0, gain));
    }
    // the drops double it an octave down, the last one an octave up as well
    b.audio_clip(dubs, "octave down", 7, bars(36) - beat(1.0) + Ticks(12), beat(57.0), verse(-12.0, 0.0));
    b.audio_clip(dubs, "octave up", 7, bars(72) - beat(1.0) + Ticks(9), beat(57.0), verse(12.0, -3.0));
    // the vapor: a line at half speed and an octave down, as off a slowed tape
    let slowed = |secs: f64| AudioClip {
        fade_in: Ticks::sixteenths(2),
        fade_out: beat(2.0),
        warp: Some(Warp {
            mode: WarpMode::Repitch,
            markers: Vector::unit(WarpMarker { tick: Ticks::ZERO, secs }),
            ..Warp::at(BPM * 2.0)
        }),
        ..take.clone()
    };
    b.audio_clip(tape, "slowed", 7, bars(1), beat(23.0), slowed(0.0));
    b.audio_clip(tape, "slowed 2", 7, bars(61), beat(21.0), slowed(14.95));
    b.audio_clip(tape, "slowed 3", 7, bars(89), beat(20.0), slowed(16.3));

    let (chops, cseq, cins) = b.track("chops", 7, Some(vocals), Some((sat_modules::PIANO_ROLL, "piano roll")));
    let chopper =
        b.module(cins, SAMPLER, (0.0, 0.0), &[("mode", 0.0), ("release", 0.04), ("vel", 0.5), ("level", -4.0)]);
    b.ops.push(Op::SetModuleAudio { module: chopper, audio: Some(sung) });
    // a slice at every pinned syllable
    let rate = vocal().rate as f64;
    b.ops.push(Op::SetModuleSlices { module: chopper, slices: SUNG.iter().map(|(s, _)| (s * rate) as u64).collect() });
    let sl = |k: u8| sat_engine::SLICE_BASE + k;
    // "sun", "call" and "god" cut up against the riff
    let stabs: Vec<Note> = [
        (4, 2, 9),
        (7, 1, 9),
        (10, 2, 9),
        (14, 2, 6),
        (20, 2, 9),
        (23, 1, 9),
        (26, 4, 18),
        (36, 2, 9),
        (39, 1, 9),
        (42, 2, 6),
        (44, 3, 6),
        (52, 1, 9),
        (53, 1, 9),
        (54, 1, 9),
        (56, 6, 18),
    ]
    .iter()
    .map(|(s, l, k)| rnd(n(*s, *l, sl(*k), 0.8), 1.0, 0.1, 0.35, 0.0))
    .collect();
    let c_chops = b.clip(chops, cseq, "chops", 7, 4, stabs, &[(52, 8)]);
    // the builds stutter one syllable faster and faster
    let stutter: Vec<Note> = [0, 4, 8, 12, 16, 20, 24, 28]
        .into_iter()
        .chain((32..48).step_by(2))
        .chain(48..60)
        .map(|s| n(s, if s < 32 { 2 } else { 1 }, sl(9), 0.4 + 0.5 * s as f32 / 60.0))
        .collect();
    let c_stutter = b.clip(chops, cseq, "stutter", 7, 4, stutter, &[(32, 4), (68, 4)]);

    // ---- ear candy: vinyl, risers, impacts, a reversed crash
    let (fx, _, _) = b.track("fx", 5, None, None);
    let ids = [
        pool(&mut b, 0xc0, "vinyl", &snd.vinyl),
        pool(&mut b, 0xc1, "riser", &snd.riser),
        pool(&mut b, 0xc2, "impact", &snd.impact),
        pool(&mut b, 0xc3, "downlifter", &snd.downlifter),
        pool(&mut b, 0xc4, "reverse crash", &snd.reverse),
    ];
    let one = |i: usize, name: &str| AudioClip::single(Take { audio: ids[i], name: name.into(), offset: 0 });
    let secs = |s: &sat_disk::Sample| s.l.len() as f32 / s.rate;
    let vinyl_len = ticks_of(secs(&snd.vinyl)).min(bars(4));
    for (at, fade_in, fade_out) in
        [(0, 1, 0), (4, 0, 1), (16, 1, 0), (20, 0, 1), (60, 1, 0), (64, 0, 1), (88, 1, 0), (92, 0, 3)]
    {
        let clip = AudioClip { fade_in: bars(fade_in), fade_out: bars(fade_out), ..one(0, "vinyl") };
        b.audio_clip(fx, "vinyl", 5, bars(at), vinyl_len, clip);
    }
    for at in [32, 68] {
        b.audio_clip(fx, "riser", 5, bars(at), ticks_of(secs(&snd.riser)).min(bars(4)), one(1, "riser"));
    }
    let hit = ticks_of(secs(&snd.impact));
    for at in [8, 36, 72, 88] {
        b.audio_clip(fx, "impact", 5, bars(at), hit, one(2, "impact"));
    }
    b.audio_clip(fx, "downlifter", 5, bars(60), ticks_of(secs(&snd.downlifter)), one(3, "downlifter"));
    let rev = ticks_of(secs(&snd.reverse));
    for end in [8, 16, 52, 60] {
        b.audio_clip(fx, "reverse crash", 5, bars(end) - rev, rev, one(4, "reverse crash"));
    }

    // ---- the launcher: the same clips as scenes
    let (gl, gr) = (gtrs[0], gtrs[1]);
    let scenes: [(&str, Vec<(TrackId, ClipId)>); 7] = [
        ("intro", vec![(brk, x_thin), (pads, c_pads), (keys, y_main)]),
        ("riff", vec![(kit, k_riff), (reese, r_riff), (gl.0, gl.1), (gr.0, gr.1), (lead, selected), (chops, c_chops)]),
        (
            "verse",
            vec![
                (brk, x_main),
                (sub, s_verse),
                (gl.0, gl.3),
                (gr.0, gr.3),
                (pads, c_pads),
                (keys, y_main),
                (arp, a_main),
            ],
        ),
        ("build", vec![(kit, k_build), (pads, c_rise), (arp, a_rise), (chops, c_stutter)]),
        (
            "drop",
            vec![
                (kit, k_drop),
                (brk, x_main),
                (sub, s_drop),
                (reese, r_drop),
                (gl.0, gl.2),
                (gr.0, gr.2),
                (pads, c_pads),
                (arp, a_drop),
                (lead, l_answer),
            ],
        ),
        ("break", vec![(brk, x_thin), (sub, s_break), (pads, c_pads), (keys, y_main), (arp, a_main)]),
        ("outro", vec![(kit, k_end), (gl.0, gl.4), (gr.0, gr.4), (pads, c_out)]),
    ];
    for (i, (name, slots)) in scenes.into_iter().enumerate() {
        let id = SceneId::new();
        b.ops.push(Op::AddScene { id, name: name.into(), index: i });
        for (track, clip) in slots {
            b.ops.push(Op::SetSlot { scene: id, track, clip: Some(clip) });
        }
    }

    // ---- returns and sends
    let hall = b.ret("hall", 6);
    let echo = b.ret("echo", 3);
    let room = b.ret("room", 0);
    for (t, target, db) in [
        (pads, hall, -8.0),
        (keys, hall, -8.0),
        (keys, echo, -12.0),
        (lead, hall, -11.0),
        (lead, echo, -9.0),
        (arp, echo, -12.0),
        (arp, hall, -14.0),
        (gl.0, room, -16.0),
        (gr.0, room, -16.0),
        (chops, hall, -9.0),
        (chops, echo, -10.0),
        (vox, hall, -13.0),
        (dubs, hall, -14.0),
        (tape, hall, -4.0),
        (tape, echo, -8.0),
        (vox, echo, -15.0),
        (kit, room, -8.0),
        (kit, hall, -24.0),
        (brk, room, -14.0),
        (fx, hall, -10.0),
    ] {
        b.ops.push(Op::AddSend { track: t, target, level_db: db, pre_fader: false });
    }
    for (t, db) in [
        (drums, -2.0),
        (kit, -0.5),
        (brk, -3.5),
        (low, -2.0),
        (sub, -10.0),
        (reese, -8.0),
        (guitars, -4.0),
        (gl.0, -3.0),
        (gr.0, -3.0),
        (music, -3.0),
        (pads, -4.0),
        (keys, -5.0),
        (arp, -9.0),
        (lead, -7.0),
        (vocals, 0.0),
        (vox, -2.0),
        (dubs, -9.0),
        (tape, -5.0),
        (chops, -6.0),
        (fx, -9.0),
        (hall, -6.0),
        (echo, -9.0),
        (room, -9.0),
        (doc.master, 0.0),
    ] {
        b.ops.push(Op::SetValue { target: ParamTarget::Gain(t), value: db });
    }
    b.ops.push(Op::SetValue { target: ParamTarget::Pan(arp), value: 0.15 });

    // ---- fx
    b.fx(
        &doc,
        kit,
        &[
            (COMP, &[("thresh", -18.0), ("ratio", 4.0), ("attack", 0.012), ("release", 0.09), ("makeup", 4.0)]),
            (EQ, &[("low", 2.5), ("mid", -3.0), ("high", 3.0), ("freq", 450.0)]),
            (DRIVE, &[("drive", 7.0), ("tone", 11_000.0), ("level", -2.0), ("mix", 0.4)]),
        ],
    );
    // the break: crunched and squashed, as if off an old sampler
    let brk_fx = b.fx(
        &doc,
        brk,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 60.0), ("res", 0.1)]),
            (CRUSH, &[("bits", 12.0), ("rate", 22_000.0), ("mix", 0.6)]),
            (COMP, &[("thresh", -24.0), ("ratio", 6.0), ("attack", 0.004), ("release", 0.07), ("makeup", 7.0)]),
            (DRIVE, &[("drive", 8.0), ("tone", 10_000.0), ("level", -3.0), ("mix", 0.5)]),
        ],
    );
    let drum_bus = b.fx(
        &doc,
        drums,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 20.0), ("res", 0.2)]),
            (COMP, &[("thresh", -12.0), ("ratio", 2.0), ("attack", 0.015), ("release", 0.15), ("makeup", 1.5)]),
        ],
    );
    b.fx(&doc, sub, &[(EQ, &[("low", 1.5), ("high", -3.0)])]);
    b.fx(
        &doc,
        reese,
        &[
            (DRIVE, &[("drive", 14.0), ("bias", 0.2), ("tone", 5000.0), ("level", -2.0), ("mix", 0.7)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 60.0), ("res", 0.1)]),
            (EQ, &[("mid", 2.0), ("high", -2.0), ("freq", 800.0)]),
            (COMP, &[("thresh", -18.0), ("ratio", 4.0), ("attack", 0.01), ("release", 0.1), ("makeup", 3.0)]),
        ],
    );
    // each guitar's rig: a tight low end into two gain stages and a cabinet
    for (g, mid) in [(gl.0, 2200.0), (gr.0, 1700.0)] {
        b.fx(
            &doc,
            g,
            &[
                (FX_FILTER, &[("mode", 2.0), ("cutoff", 110.0), ("res", 0.1)]),
                (EQ, &[("low", -2.0), ("mid", 3.0), ("freq", 800.0)]),
                (DRIVE, &[("drive", 26.0), ("bias", 0.15), ("tone", 7000.0), ("level", -3.0)]),
                (DRIVE, &[("drive", 14.0), ("bias", -0.1), ("tone", 5200.0), ("level", -4.0)]),
                (FX_FILTER, &[("mode", 0.0), ("cutoff", 5000.0), ("res", 0.25)]),
                (EQ, &[("low", 6.0), ("mid", 1.0), ("freq", mid)]),
            ],
        );
    }
    let gtr_bus = b.fx(
        &doc,
        guitars,
        &[
            (FX_FILTER, &[("mode", 0.0), ("cutoff", 20_000.0), ("res", 0.2)]),
            (COMP, &[("thresh", -16.0), ("ratio", 2.0), ("attack", 0.02), ("release", 0.12), ("makeup", 1.0)]),
            (EQ, &[("low", 1.0), ("mid", -2.0), ("freq", 450.0)]),
        ],
    );
    let pad_fx = b.fx(
        &doc,
        pads,
        &[
            (CHORUS, &[("rate", 0.4), ("depth", 0.6), ("delay", 0.015), ("mix", 0.5)]),
            (FX_FILTER, &[("mode", 0.0), ("cutoff", 600.0), ("res", 0.15)]),
            (EQ, &[("low", -7.0), ("high", 1.5), ("freq", 1200.0)]),
        ],
    );
    b.fx(
        &doc,
        keys,
        &[
            (CHORUS, &[("rate", 0.7), ("depth", 0.4), ("mix", 0.4)]),
            (TREMOLO, &[("rate", 2.75), ("depth", 0.35), ("stereo", 1.0)]),
            (CRUSH, &[("bits", 11.0), ("rate", 15_000.0), ("mix", 0.35)]),
            (EQ, &[("low", -4.0), ("high", 2.0)]),
        ],
    );
    b.fx(
        &doc,
        arp,
        &[
            (
                FILTER_DELAY,
                &[
                    ("time", 60.0 / BPM * 0.75),
                    ("feedback", 0.35),
                    ("mode", 2.0),
                    ("cutoff", 900.0),
                    ("res", 0.2),
                    ("mix", 0.22),
                ],
            ),
            (PHASER, &[("rate", 0.15), ("depth", 0.6), ("mix", 0.35)]),
        ],
    );
    b.fx(
        &doc,
        lead,
        &[
            (DRIVE, &[("drive", 10.0), ("tone", 7000.0), ("level", -4.0), ("mix", 0.6)]),
            (CHORUS, &[("rate", 0.6), ("depth", 0.3), ("mix", 0.25)]),
            (EQ, &[("low", -5.0), ("high", 1.0)]),
            (sat_modules::fx::SCOPE, &[]),
            (sat_modules::fx::SPECTRUM, &[]),
        ],
    );
    b.fx(
        &doc,
        chops,
        &[(EQ, &[("low", -8.0), ("high", 2.0)]), (CRUSH, &[("bits", 10.0), ("rate", 16_000.0), ("mix", 0.3)])],
    );
    b.fx(
        &doc,
        vox,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 110.0), ("res", 0.1)]),
            (COMP, &[("thresh", -22.0), ("ratio", 4.0), ("attack", 0.004), ("release", 0.09), ("makeup", 6.0)]),
            (DRIVE, &[("drive", 8.0), ("tone", 9000.0), ("level", -2.0), ("mix", 0.25)]),
            (EQ, &[("low", -4.0), ("mid", 2.0), ("high", 6.0), ("freq", 3200.0)]),
        ],
    );
    b.fx(
        &doc,
        dubs,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 180.0), ("res", 0.1)]),
            (COMP, &[("thresh", -24.0), ("ratio", 5.0), ("attack", 0.003), ("release", 0.08), ("makeup", 6.0)]),
            (CHORUS, &[("rate", 0.5), ("depth", 0.5), ("mix", 0.6)]),
        ],
    );
    b.fx(
        &doc,
        tape,
        &[
            (CRUSH, &[("bits", 12.0), ("rate", 14_000.0), ("mix", 0.5)]),
            (CHORUS, &[("rate", 0.3), ("depth", 0.7), ("mix", 0.5)]),
            (FX_FILTER, &[("mode", 0.0), ("cutoff", 3800.0), ("res", 0.1)]),
        ],
    );
    b.fx(&doc, fx, &[(EQ, &[("low", -2.0)])]);
    b.fx(
        &doc,
        music,
        &[(COMP, &[("thresh", -16.0), ("ratio", 1.8), ("attack", 0.02), ("release", 0.3), ("makeup", 1.0)])],
    );
    let hall_fx = b.fx(
        &doc,
        hall,
        &[(HALL, &[("size", 0.75), ("decay", 3.2), ("pre", 0.03), ("damp", 6000.0), ("mod", 0.6), ("mix", 1.0)])],
    );
    let echo_fx = b.fx(
        &doc,
        echo,
        &[
            (
                FILTER_DELAY,
                &[
                    ("time", 60.0 / BPM * 1.5),
                    ("feedback", 0.4),
                    ("mode", 1.0),
                    ("cutoff", 1600.0),
                    ("res", 0.3),
                    ("mix", 1.0),
                ],
            ),
            (UTILITY, &[("width", 1.3)]),
        ],
    );
    b.fx(&doc, room, &[(REVERB, &[("size", 0.35), ("decay", 0.9), ("pre", 0.008), ("lowcut", 180.0), ("mix", 1.0)])]);
    b.fx(
        &doc,
        doc.master,
        &[
            (EQ, &[("low", 1.0), ("high", 1.5)]),
            (COMP, &[("thresh", -14.0), ("ratio", 2.0), ("attack", 0.02), ("release", 0.2), ("makeup", 2.0)]),
            (UTILITY, &[("gain", 3.0)]),
            (LIMITER, &[("ceiling", -1.6), ("release", 0.1)]),
        ],
    );

    // ---- macros
    b.macro_slot(bins, 0, "drive", &[(BASS_808, "drive", 0.0, 1.0)]);
    b.macro_slot(bins, 1, "decay", &[(BASS_808, "decay", 0.05, 0.6)]);
    b.macro_slot(bins, 2, "glide", &[(BASS_808, "glide", 0.0, 0.5)]);
    b.macro_slot(rins, 0, "growl", &[(FOLD, "fold", 0.0, 0.8), (FILTER, "cutoff", 0.4, 0.8)]);
    b.macro_slot(rins, 1, "spread", &[(UNISON, "detune", 0.0, 0.6)]);
    b.macro_slot(pins, 0, "tone", &[(FILTER, "cutoff", 0.3, 0.8)]);
    b.macro_slot(pins, 1, "swell", &[(ADSR, "a", 0.0, 0.6), (ADSR, "r", 0.2, 0.7)]);
    b.macro_slot(pins, 2, "tape wow", &[(LFO, "depth", 0.0, 0.6)]);
    b.macro_slot(lins, 0, "tone", &[(FILTER, "cutoff", 0.3, 1.0)]);
    b.macro_slot(lins, 1, "bite", &[(FILTER, "res", 0.0, 0.8), (FILTER, "amount", 0.6, 0.8)]);
    b.macro_slot(lins, 2, "soft", &[(ADSR, "a", 0.0, 0.7)]);

    // ---- arrangement automation, with curves
    let m = |module: ModuleId, param: &str| ParamTarget::Module { module, param: param.into() };
    // the pads start under water and surface into the riff, sink in the break
    b.lane(
        m(pad_fx[1], "cutoff"),
        &[
            (0.0, 350.0, Curve::Bend(0.5)),
            (8.0, 9000.0, Curve::Hold),
            (16.0, 2500.0, Curve::Bend(0.4)),
            (32.0, 16_000.0, Curve::Hold),
            (60.0, 1200.0, Curve::Bend(0.5)),
            (72.0, 16_000.0, Curve::Hold),
            (88.0, 9000.0, Curve::Bend(-0.3)),
            (96.0, 250.0, Curve::Linear),
        ],
    );
    // the intro's break comes from the room next door
    b.lane(
        m(brk_fx[0], "cutoff"),
        &[
            (0.0, 900.0, Curve::Hold),
            (4.0, 1400.0, Curve::Bend(-0.3)),
            (7.9, 300.0, Curve::Hold),
            (8.0, 60.0, Curve::Hold),
            (64.0, 1600.0, Curve::Bend(-0.3)),
            (67.9, 200.0, Curve::Hold),
            (68.0, 60.0, Curve::Hold),
        ],
    );
    // the builds thin the drums out with a rising high-pass, the drops snap back
    b.lane(
        m(drum_bus[0], "cutoff"),
        &[
            (32.0, 20.0, Curve::Bend(0.6)),
            (35.95, 900.0, Curve::Hold),
            (36.0, 20.0, Curve::Hold),
            (68.0, 20.0, Curve::Bend(0.6)),
            (71.95, 1200.0, Curve::Hold),
            (72.0, 20.0, Curve::Hold),
        ],
    );
    // the chugs under the verse open up from behind a closed door
    b.lane(
        m(gtr_bus[0], "cutoff"),
        &[
            (0.0, 20_000.0, Curve::Hold),
            (16.0, 350.0, Curve::Bend(0.6)),
            (31.9, 6000.0, Curve::Hold),
            (36.0, 20_000.0, Curve::Hold),
            (88.5, 20_000.0, Curve::Bend(-0.3)),
            (92.0, 400.0, Curve::Linear),
        ],
    );
    // dub throws: the echo feeds back hard going into the break and at the end
    b.lane(
        m(echo_fx[0], "feedback"),
        &[
            (0.0, 0.4, Curve::Hold),
            (59.0, 0.85, Curve::Hold),
            (61.0, 0.5, Curve::Hold),
            (72.0, 0.4, Curve::Hold),
            (87.5, 0.88, Curve::Bend(0.4)),
            (94.0, 0.4, Curve::Linear),
        ],
    );
    // the hall blooms through the break
    b.lane(
        m(hall_fx[0], "decay"),
        &[
            (0.0, 3.2, Curve::Hold),
            (60.0, 3.2, Curve::Bend(0.4)),
            (67.0, 8.0, Curve::Hold),
            (72.0, 3.2, Curve::Hold),
            (88.0, 5.0, Curve::Linear),
        ],
    );
    // the 808 gets dirtier in the drops
    b.lane(
        m(bass, "drive"),
        &[(0.0, 0.3, Curve::Hold), (36.0, 0.5, Curve::Hold), (52.0, 0.3, Curve::Hold), (72.0, 0.6, Curve::Hold)],
    );

    // ---- song settings: key, tempo, sections, loop over the drop
    b.ops.push(Op::SetKey { key: Key { root: 9, scale: 2 } });
    let tempo = doc.tempo_lane;
    b.ops.push(Op::SetLanePoints {
        id: tempo,
        points: Vector::unit(Breakpoint { tick: Ticks::ZERO, value: BPM, curve: Curve::Hold }),
    });
    b.ops.push(Op::SetLoop { range: LoopRange { start: bars(36), end: bars(44), enabled: true } });
    let section = |name: &str, start: i64, len: i64, color: u8| sat_doc::Section {
        id: sat_doc::SectionId::new(),
        name: name.into(),
        start: bars(start),
        length: bars(len),
        color: Color(color),
    };
    b.ops.push(Op::SetSections {
        sections: [
            section("intro", 0, 8, 6),
            section("riff", 8, 8, 4),
            section("verse", 16, 16, 1),
            section("build", 32, 4, 5),
            section("drop", 36, 16, 3),
            section("riff 2", 52, 8, 4),
            section("break", 60, 8, 6),
            section("build 2", 68, 4, 5),
            section("drop 2", 72, 16, 3),
            section("outro", 88, 8, 6),
        ]
        .into_iter()
        .collect(),
    });
    for op in b.ops {
        apply(&mut doc, op).expect("demo ops are valid");
    }
    // built with the old drum sequencer: converted like an old project
    sat_modules::upgrade::upgrade(&mut doc);
    crate::patch::part_all(&mut doc);
    Demo { doc, selected, sounds }
}

/// The demo's sung phrase: (start, length) in sixteenths at 124 bpm, and pitch.
pub const PHRASE: [(f32, f32, f32); 8] = [
    (0.0, 6.0, 69.0),
    (8.0, 4.0, 72.0),
    (12.0, 4.0, 71.0),
    (16.0, 12.0, 67.0),
    (32.0, 6.0, 69.0),
    (40.0, 4.0, 74.0),
    (44.0, 4.0, 72.0),
    (48.0, 14.0, 71.0),
];

/// One take of [`PHRASE`] sung on "ah" (24 kHz, mono): a little early or
/// late, a little louder or softer on each note, and note `flat` sung most
/// of a semitone flat, so takes are worth comping.
pub fn sung(take: u32, flat: usize) -> sat_disk::Sample {
    const RATE: f32 = 24_000.0;
    const SIXTEENTH: f32 = 60.0 / 124.0 / 4.0;
    const FORMANTS: [(f32, f32, f32); 3] = [(730.0, 90.0, 1.0), (1090.0, 110.0, 0.5), (2440.0, 170.0, 0.22)];
    let mut seed = 0x9e37_79b9u32.wrapping_mul(take + 1);
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    // each note: start, end (s), pitch, level
    let notes: Vec<(f32, f32, f32, f32)> = PHRASE
        .iter()
        .enumerate()
        .map(|(i, (s, l, p))| {
            let start = s * SIXTEENTH + 0.02 + rnd() * 0.02;
            let pitch = p - if i == flat { 0.7 } else { 0.0 };
            (start, start + l * SIXTEENTH - 0.03, pitch, 1.0 + rnd() * 0.15)
        })
        .collect();
    let frames = (64.0 * SIXTEENTH * RATE) as usize;
    let vib_rate = 5.2 + rnd() * 0.4;
    let (mut phase, mut f0) = (0.0f64, 440.0f32);
    let mut out = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = i as f32 / RATE;
        // the note sounding (or the last one, for its release)
        let k = notes.iter().rposition(|n| n.0 <= t).unwrap_or(0);
        let (s, e, pitch, level) = notes[k];
        let env = ((t - s) / 0.04).clamp(0.0, 1.0) * ((e + 0.08 - t) / 0.08).clamp(0.0, 1.0) * level;
        let depth = ((t - s - 0.2) / 0.4).clamp(0.0, 1.0) * 0.3;
        let target = 440.0 * 2f32.powf((pitch - 69.0 + depth * (t * vib_rate * std::f32::consts::TAU).sin()) / 12.0);
        // a quick glide into each note
        f0 += (target - f0) * 0.004;
        phase += f0 as f64 / RATE as f64;
        let mut v = 0.0;
        if env > 0.0 {
            for h in 1..=14 {
                let f = h as f32 * f0;
                if f > 5_000.0 {
                    break;
                }
                let shape: f32 = FORMANTS.iter().map(|(c, bw, g)| g / (1.0 + ((f - c) / (bw * 0.5)).powi(2))).sum();
                v += (shape + 0.02) / (h as f32).sqrt()
                    * ((phase * h as f64).fract() as f32 * std::f32::consts::TAU).sin();
            }
        }
        out.push(v * env);
    }
    let peak = out.iter().fold(0.0f32, |a, x| a.max(x.abs())).max(1e-6);
    let l: Vec<f32> = out.iter().map(|x| x / peak * 0.6).collect();
    sat_disk::Sample { rate: RATE, r: l.clone(), l }
}

/// Plausible meter levels for screenshots: each strip reads a little below
/// its fader, armed and silent tracks read nothing.
pub fn levels(doc: &Document) -> crate::mixer::Levels {
    let tracks = doc
        .tracks
        .values()
        .filter(|t| !t.armed && !t.mixer.mute)
        .map(|t| {
            let peak = 10f32.powf((t.mixer.gain_db - 3.0) / 20.0);
            // the 808 has gone over
            let hot = if t.name == "808" { 5.6 } else { 1.0 };
            (t.id, crate::mixer::Level::at(peak * hot, peak * hot * 0.84))
        })
        .collect();
    let loudness = sat_engine::LoudnessReading { momentary: -10.8, short: -11.6, integrated: -12.4, peak: -0.4 };
    crate::mixer::Levels { tracks, loudness }
}
