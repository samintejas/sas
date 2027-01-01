//! The demo song: generative modern electronic music in D major at 124 bpm,
//! built from the DAW's own document ops so it opens, plays and exports like
//! any project. Little of it is written down: a chord builder holds the
//! progression, and the pads, the arps and the glassy bells all play from
//! their own copy of it through arps, chance and velocity modules. A turing
//! machine scatters sparks over the top, and euclids play the drums, a ring
//! to each sampler, with the percussion's rings of odd lengths drifting
//! against the bar. Only the bass, the lead and the builds' rolls are drawn.
//! The screenshot tool, the tests and the app all open it.

use im::{OrdMap, Vector};
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::chords::{self, CHORD_BUILDER, Step};
use sat_modules::fx::{
    CHORUS, COMP, DRIVE, EQ, FILTER_DELAY, FX_FILTER, FX_RECEIVE, FX_SEND, HALL, LIMITER, PHASER, REVERB, UTILITY,
};
use sat_modules::instrument::{
    ADSR, ATTEN, CV_MIX, FILTER, FM_OP, LADDER, LFO, MATH, MIXER, NOTE_IN, NOTE_SPLIT, OUTPUTS, RANDOM, SAMPLER, SLEW,
    STRING, UNISON, VCA, VCO, VOICE_OUT, WAVETABLE,
};
use sat_modules::notefx::{ARP, CHANCE, TRANSPOSE, VELOCITY};
use sat_modules::{EUCLID, PIANO_ROLL, TURING};

use crate::demo_sounds;

/// The demo's tempo.
pub const BPM: f32 = 124.0;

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

/// Where a track's clips go: the track, the grid its note modules sit on and
/// the module of its instrument that takes their notes.
#[derive(Clone, Copy)]
struct Seat {
    track: TrackId,
    notes: ZoneId,
    entry: ModuleId,
}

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

    /// A track; returns it, its source grid and its instrument grid.
    fn track(&mut self, name: &str, color: u8, parent: Option<TrackId>) -> (TrackId, ZoneId, ZoneId) {
        let (id, op) = Op::add_track(name, parent, 99);
        let Op::AddTrack { grids, .. } = &op else { unreachable!() };
        let (src, ins) = (grids.source.unwrap(), grids.instrument.unwrap());
        self.ops.push(op);
        self.ops.push(Op::SetTrackColor { id, color: Color(color) });
        (id, src, ins)
    }

    /// Note modules on `grid`, each feeding the next; returns their ids.
    fn notes(&mut self, grid: ZoneId, chain: Chain) -> Vec<ModuleId> {
        let ids: Vec<ModuleId> = chain
            .iter()
            .enumerate()
            .map(|(i, (kind, tweaks))| {
                let id = ModuleId::from_u128(self.fixed_id());
                let params = sat_modules::params_with(kind, tweaks);
                let name = sat_modules::label_of(kind).to_string();
                let pos = (220.0 * i as f32, 0.0);
                self.ops.push(Op::AddModule { id, grid, kind: kind.to_string(), name, params, pos });
                id
            })
            .collect();
        for w in ids.windows(2) {
            self.cable(w[0], "notes", w[1], "in");
        }
        ids
    }

    /// A euclid with a ring for each of `rings`: note, steps, hits, turn,
    /// velocity and accents.
    fn rings(&mut self, grid: ZoneId, rings: &[(u8, u8, u8, u8, f32, u8)], swing: f32, then: Chain) -> Vec<ModuleId> {
        let mut params: Vec<(String, f32)> = vec![(sat_modules::euclid::LANES.into(), rings.len() as f32)];
        for (i, (note, steps, hits, turn, vel, acc)) in rings.iter().enumerate() {
            let set = [
                ("note", *note as f32),
                ("steps", *steps as f32),
                ("hits", *hits as f32),
                ("rot", *turn as f32),
                ("vel", *vel),
                ("acc", *acc as f32),
                ("swing", swing),
            ];
            params.extend(set.map(|(k, v)| (sat_modules::euclid::key(i, k), v)));
        }
        let params: Vec<(&str, f32)> = params.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let chain: Vec<(&str, &[(&str, f32)])> =
            std::iter::once((EUCLID, &params[..])).chain(then.iter().copied()).collect();
        self.notes(grid, &chain)
    }

    /// A note split with a sampler behind each output: note, sound, level.
    /// Returns the split.
    fn samplers(&mut self, grid: ZoneId, pads: &[(u8, AudioId, f32)]) -> ModuleId {
        let mut params: Vec<(String, f32)> = vec![(OUTPUTS.into(), pads.len() as f32)];
        for (i, (note, ..)) in pads.iter().enumerate() {
            params.extend([(format!("lo{}", i + 1), *note as f32), (format!("hi{}", i + 1), *note as f32)]);
        }
        let params: Vec<(&str, f32)> = params.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let split = self.module(grid, NOTE_SPLIT, (0.0, 0.0), &params);
        for (i, (note, sound, level)) in pads.iter().enumerate() {
            let pos = (220.0 + 240.0 * (i / 2) as f32, 300.0 * (i % 2) as f32);
            let tweaks = [
                ("root", *note as f32),
                ("mode", 1.0),
                ("attack", 0.0005),
                ("release", 0.05),
                ("vel", 0.8),
                ("level", *level),
            ];
            let id = self.module(grid, SAMPLER, pos, &tweaks);
            self.ops.push(Op::SetModuleAudio { module: id, audio: Some(*sound) });
            self.cable(split, &(i + 1).to_string(), id, "notes");
        }
        split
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

    /// Sends what leaves `from` on `track`'s fx grid to side-chain bus `bus`,
    /// through a low-pass at `cutoff` if one is given.
    fn key(&mut self, doc: &Document, track: TrackId, from: ModuleId, bus: usize, cutoff: Option<f32>) {
        let grid = self.fx_grid(doc, track);
        let mut from = from;
        if let Some(hz) = cutoff {
            let low = self.module(grid, FX_FILTER, (392.0, 330.0 + 200.0 * bus as f32), &[("cutoff", hz)]);
            self.cable(from, "out", low, "in");
            from = low;
        }
        let send = self.module(grid, FX_SEND, (588.0, 330.0 + 200.0 * bus as f32), &[("bus", bus as f32)]);
        self.cable(from, "out", send, "in");
    }

    /// Turns `comp`, on `track`'s fx grid, down by what side-chain bus `bus`
    /// carries instead of by what goes through it.
    fn ducked_by(&mut self, doc: &Document, track: TrackId, comp: ModuleId, bus: usize) {
        let grid = self.fx_grid(doc, track);
        let hear = self.module(grid, FX_RECEIVE, (0.0, 330.0 + 200.0 * bus as f32), &[("bus", bus as f32)]);
        self.cable(hear, "out", comp, "side");
    }

    fn cable(&mut self, from: ModuleId, out: &str, to: ModuleId, port: &str) {
        self.ops.push(Op::Connect {
            id: CableId::new(),
            from: PortRef::new(from, out),
            to: Endpoint::Port(PortRef::new(to, port)),
        });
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

    /// A clip of `len_bars` with the note modules `chain`, the last of them
    /// cabled into the instrument, placed at each (start bar, bars) of `at`
    /// (looping); no places: a launcher clip.
    fn clip(
        &mut self,
        on: Seat,
        chain: &[ModuleId],
        name: &str,
        color: u8,
        len_bars: i64,
        at: &[(i64, i64)],
    ) -> ClipId {
        let id = ClipId::from_u128(self.fixed_id());
        self.ops.push(Op::AddClip {
            id,
            track: on.track,
            name: name.into(),
            color: Color(color),
            length: bars(len_bars),
            looped: true,
            seed: 1,
        });
        self.ops.extend(chain.iter().map(|m| Op::SetModuleClip { module: *m, clip: Some(id) }));
        self.cable(*chain.last().expect("a note module"), "notes", on.entry, "notes");
        self.place(id, at);
        id
    }

    /// A clip of chords: a chord builder holding `changes`, through `then`.
    #[allow(clippy::too_many_arguments)]
    fn chords(
        &mut self,
        on: Seat,
        name: &str,
        color: u8,
        changes: &[Change],
        builder: &[(&str, f32)],
        then: Chain,
        at: &[(i64, i64)],
    ) -> ClipId {
        let chain: Vec<(&str, &[(&str, f32)])> =
            std::iter::once((CHORD_BUILDER, builder)).chain(then.iter().copied()).collect();
        let ids = self.notes(on.notes, &chain);
        let len = changes.iter().map(|c| c.0 + c.1).max().unwrap_or(1);
        let clip = self.clip(on, &ids, name, color, len, at);
        let slots = changes.iter().map(|(s, l, c)| c.slot(bars(*s), bars(*l))).collect();
        self.ops.push(chords::write(ids[0], clip, slots));
        clip
    }

    /// A clip of drawn notes.
    fn drawn(&mut self, on: Seat, name: &str, color: u8, len_bars: i64, notes: Vec<Note>, at: &[(i64, i64)]) -> ClipId {
        let roll = self.notes(on.notes, &[(PIANO_ROLL, &[])]);
        let clip = self.clip(on, &roll, name, color, len_bars, at);
        self.ops.push(Op::WritePattern { module: roll[0], clip, notes: Vector::from(notes) });
        clip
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

/// Note modules in a row, from where the notes start: kind and parameter tweaks.
type Chain<'a> = &'a [(&'a str, &'a [(&'a str, f32)])];

/// A chord and when it sounds: start and length in bars.
type Change = (i64, i64, Step);

/// Lush pads: wide stacked saws with a choir-like wavetable that slowly
/// changes its vowel, each side through a filter that breathes over eight
/// bars, all of it drifting a little in pitch.
const PADS: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 12.0)]),
        (LFO, (0.0, 330.0), &[("rate", 0.27), ("depth", 0.05)]),
        (CV_MIX, (196.0, 0.0), &[("g1", 1.0), ("g2", 1.0)]),
        (UNISON, (392.0, 0.0), &[("voices", 5.0), ("detune", 17.0), ("level", 0.55)]),
        (LFO, (196.0, 330.0), &[("depth", 0.5), ("sync", 2.0), ("len", 17.0)]),
        (WAVETABLE, (392.0, 400.0), &[("table", 2.0), ("pos", 0.35), ("voices", 2.0), ("detune", 9.0), ("level", 0.4)]),
        (ADSR, (588.0, 600.0), &[("a", 0.9), ("d", 2.0), ("s", 0.8), ("r", 2.4)]),
        (CV_MIX, (784.0, 600.0), &[("g1", 0.6), ("g2", 0.35)]),
        (MIXER, (588.0, 0.0), &[("g1", 0.0), ("g2", -2.0), ("g3", -60.0)]),
        (MIXER, (588.0, 300.0), &[("g1", 0.0), ("g2", -2.0), ("g3", -60.0)]),
        (FILTER, (784.0, 0.0), &[("cutoff", 1100.0), ("res", 0.12), ("amount", 0.4), ("track", 0.35)]),
        (FILTER, (784.0, 300.0), &[("cutoff", 1250.0), ("res", 0.12), ("amount", 0.4), ("track", 0.35)]),
        (VCA, (980.0, 0.0), &[]),
        (VCA, (980.0, 300.0), &[]),
        (VOICE_OUT, (1176.0, 0.0), &[("level", -12.0)]),
    ],
    &[
        (0, "pitch", 2, "1"),
        (1, "out", 2, "2"),
        (2, "out", 3, "pitch"),
        (2, "out", 5, "pitch"),
        (4, "out", 5, "pos"),
        (0, "gate", 6, "gate"),
        (6, "env", 7, "1"),
        (4, "out", 7, "2"),
        (3, "left", 8, "1"),
        (5, "left", 8, "2"),
        (3, "right", 9, "1"),
        (5, "right", 9, "2"),
        (8, "out", 10, "in"),
        (9, "out", 11, "in"),
        (7, "out", 10, "cutoff"),
        (7, "out", 11, "cutoff"),
        (10, "out", 12, "in"),
        (11, "out", 13, "in"),
        (6, "env", 12, "cv"),
        (6, "env", 13, "cv"),
        (12, "out", 14, "in"),
        (13, "out", 14, "right"),
    ],
);

/// The sci-fi arp: a saw and a narrow pulse an octave up through a ringing
/// ladder filter, plucked by its envelope while a smooth random walk in time
/// with the song opens and closes it.
const PULSAR: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 8.0)]),
        (VCO, (196.0, 0.0), &[("wave", 2.0), ("level", 0.55)]),
        (VCO, (196.0, 330.0), &[("wave", 3.0), ("tune", 12.0), ("fine", 6.0), ("level", 0.3), ("pw", 0.28)]),
        (MIXER, (392.0, 0.0), &[("g1", 0.0), ("g2", 0.0), ("g3", -60.0)]),
        (RANDOM, (196.0, 640.0), &[("depth", 1.0), ("sync", 2.0), ("len", 12.0)]),
        (ADSR, (392.0, 300.0), &[("a", 0.001), ("d", 0.24), ("s", 0.06), ("r", 0.22)]),
        (CV_MIX, (588.0, 300.0), &[("g1", 1.0), ("g2", 0.22)]),
        (LADDER, (588.0, 0.0), &[("cutoff", 700.0), ("res", 0.42), ("amount", 0.55), ("track", 0.5), ("drive", 4.0)]),
        (VCA, (784.0, 0.0), &[]),
        (VOICE_OUT, (980.0, 0.0), &[("level", 4.0)]),
        (MATH, (784.0, 300.0), &[("mode", 2.0)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "pitch", 2, "pitch"),
        (1, "out", 3, "1"),
        (2, "out", 3, "2"),
        (0, "gate", 5, "gate"),
        (5, "env", 6, "1"),
        (4, "smooth", 6, "2"),
        (3, "out", 7, "in"),
        (6, "out", 7, "cutoff"),
        (7, "out", 8, "in"),
        (5, "env", 10, "a"),
        (0, "vel", 10, "b"),
        (10, "out", 8, "cv"),
        (8, "out", 9, "in"),
    ],
);

/// Glass: one fm operator strikes another, far brighter when the key is hit
/// harder, and dies away before it: a bell with a soft body.
const GLASS: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 10.0)]),
        (ADSR, (0.0, 330.0), &[("a", 0.001), ("d", 0.35), ("s", 0.0), ("r", 0.3)]),
        (FM_OP, (196.0, 330.0), &[("ratio", 15.0), ("level", 0.5)]),
        (FM_OP, (392.0, 0.0), &[("ratio", 3.0), ("fm", 0.3), ("level", 0.8)]),
        (VCA, (588.0, 0.0), &[]),
        (VOICE_OUT, (784.0, 0.0), &[("level", -6.0)]),
        (ADSR, (392.0, 400.0), &[("a", 0.002), ("d", 1.3), ("s", 0.0), ("r", 1.1)]),
        (MATH, (588.0, 400.0), &[("mode", 2.0)]),
    ],
    &[
        (0, "pitch", 2, "pitch"),
        (0, "pitch", 3, "pitch"),
        (0, "gate", 1, "gate"),
        (1, "env", 2, "amp"),
        (2, "out", 3, "fm"),
        (3, "out", 4, "in"),
        (4, "out", 5, "in"),
        (0, "gate", 6, "gate"),
        (6, "env", 7, "a"),
        (0, "vel", 7, "b"),
        (7, "out", 4, "cv"),
    ],
);

/// Sparks: short, bright plucked strings, as if struck with a pin.
const SPARKS: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 8.0)]),
        (STRING, (196.0, 0.0), &[("decay", 2.2), ("bright", 0.75), ("pick", 0.09), ("pluck", 0.9)]),
        (ATTEN, (196.0, 330.0), &[("amount", 0.9), ("offset", -0.3)]),
        (FILTER, (392.0, 0.0), &[("cutoff", 2600.0), ("res", 0.15), ("amount", 0.7), ("track", 0.4)]),
        (VCA, (588.0, 0.0), &[]),
        (VOICE_OUT, (784.0, 0.0), &[("level", 0.0)]),
        (ADSR, (392.0, 330.0), &[("a", 0.001), ("d", 0.8), ("s", 0.4), ("r", 0.9)]),
        (MATH, (588.0, 330.0), &[("mode", 2.0)]),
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
        (6, "env", 7, "a"),
        (0, "vel", 7, "b"),
        (7, "out", 4, "cv"),
    ],
);

/// The bass: a saw and a square over a pure sine an octave down, driven into
/// a ladder filter that snaps shut, gliding between notes that touch.
const BASS: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 1.0)]),
        (SLEW, (196.0, 0.0), &[("rise", 0.018), ("fall", 0.018)]),
        (VCO, (392.0, 0.0), &[("wave", 2.0), ("level", 0.5)]),
        (VCO, (392.0, 330.0), &[("wave", 3.0), ("fine", 5.0), ("level", 0.3), ("pw", 0.4)]),
        (VCO, (392.0, 660.0), &[("wave", 0.0), ("level", 0.9)]),
        (MIXER, (588.0, 0.0), &[("g1", 0.0), ("g2", 0.0), ("g3", -60.0)]),
        (LADDER, (784.0, 0.0), &[("cutoff", 420.0), ("res", 0.25), ("amount", 0.45), ("track", 0.4), ("drive", 9.0)]),
        (MIXER, (980.0, 0.0), &[("g1", 2.0), ("g2", 0.0), ("g3", -60.0)]),
        (VCA, (1176.0, 0.0), &[]),
        (VOICE_OUT, (1372.0, 0.0), &[("level", -4.0)]),
        (ADSR, (588.0, 330.0), &[("a", 0.002), ("d", 0.22), ("s", 0.25), ("r", 0.06)]),
        (ADSR, (980.0, 330.0), &[("a", 0.003), ("d", 0.3), ("s", 0.8), ("r", 0.05)]),
        (MATH, (1176.0, 330.0), &[("mode", 2.0)]),
    ],
    &[
        (0, "pitch", 1, "in"),
        (1, "out", 2, "pitch"),
        (1, "out", 3, "pitch"),
        (1, "out", 4, "pitch"),
        (2, "out", 5, "1"),
        (3, "out", 5, "2"),
        (5, "out", 6, "in"),
        (0, "gate", 10, "gate"),
        (10, "env", 6, "cutoff"),
        (6, "out", 7, "1"),
        (4, "out", 7, "2"),
        (7, "out", 8, "in"),
        (0, "gate", 11, "gate"),
        (11, "env", 12, "a"),
        (0, "vel", 12, "b"),
        (12, "out", 8, "cv"),
        (8, "out", 9, "in"),
    ],
);

/// The drops' wall of chords: seven saws to a note, spread from side to side.
const WALL: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 10.0)]),
        (UNISON, (196.0, 0.0), &[("voices", 7.0), ("detune", 24.0), ("level", 0.6)]),
        (ADSR, (196.0, 400.0), &[("a", 0.006), ("d", 0.5), ("s", 0.8), ("r", 0.25)]),
        (FILTER, (392.0, 0.0), &[("cutoff", 5200.0), ("res", 0.15), ("amount", 0.25), ("track", 0.3)]),
        (FILTER, (392.0, 300.0), &[("cutoff", 5200.0), ("res", 0.15), ("amount", 0.25), ("track", 0.3)]),
        (VCA, (588.0, 0.0), &[]),
        (VCA, (588.0, 300.0), &[]),
        (VOICE_OUT, (784.0, 0.0), &[("level", -10.0)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "gate", 2, "gate"),
        (1, "left", 3, "in"),
        (1, "right", 4, "in"),
        (2, "env", 3, "cutoff"),
        (2, "env", 4, "cutoff"),
        (3, "out", 5, "in"),
        (4, "out", 6, "in"),
        (2, "env", 5, "cv"),
        (2, "env", 6, "cv"),
        (5, "out", 7, "in"),
        (6, "out", 7, "right"),
    ],
);

/// The lead, played like a voice: stacked saws and a narrow pulse that glide
/// from note to note. A note's pressure brings in the vibrato and opens the
/// filter.
const LEAD: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 1.0)]),
        (SLEW, (196.0, 0.0), &[("rise", 0.04), ("fall", 0.04)]),
        (LFO, (0.0, 330.0), &[("rate", 5.2), ("depth", 0.3)]),
        (ATTEN, (196.0, 230.0), &[("amount", 1.0)]),
        (CV_MIX, (392.0, 0.0), &[("g1", 1.0), ("g2", 1.0)]),
        (UNISON, (588.0, 0.0), &[("voices", 5.0), ("detune", 14.0), ("width", 0.5), ("level", 0.65)]),
        (VCO, (588.0, 300.0), &[("wave", 3.0), ("fine", -7.0), ("level", 0.35), ("pw", 0.24)]),
        (MIXER, (784.0, 0.0), &[("g1", 0.0), ("g2", -3.0), ("g3", -60.0)]),
        (ADSR, (392.0, 300.0), &[("a", 0.015), ("d", 0.5), ("s", 0.75), ("r", 0.3)]),
        (CV_MIX, (784.0, 300.0), &[("g1", 0.6), ("g2", 0.5)]),
        (FILTER, (980.0, 0.0), &[("cutoff", 3200.0), ("res", 0.22), ("amount", 0.45), ("track", 0.6)]),
        (VCA, (1176.0, 0.0), &[]),
        (VOICE_OUT, (1372.0, 0.0), &[("level", -3.0)]),
    ],
    &[
        (0, "pitch", 1, "in"),
        (2, "out", 3, "in"),
        (0, "pressure", 3, "cv"),
        (1, "out", 4, "1"),
        (3, "out", 4, "2"),
        (4, "out", 5, "pitch"),
        (4, "out", 6, "pitch"),
        (5, "out", 7, "1"),
        (6, "out", 7, "2"),
        (0, "gate", 8, "gate"),
        (8, "env", 9, "1"),
        (0, "pressure", 9, "2"),
        (7, "out", 10, "in"),
        (9, "out", 10, "cutoff"),
        (10, "out", 11, "in"),
        (8, "env", 11, "cv"),
        (11, "out", 12, "in"),
    ],
);

/// The song's chords over eight bars: gmaj9, dmaj9, bm9, and asus4 opening
/// into a.
const LIFT: [Change; 5] = [
    (0, 2, Step::Degree(3, 5)),
    (2, 2, Step::Degree(0, 5)),
    (4, 2, Step::Degree(5, 5)),
    (6, 1, Step::Fixed(7, chords::quality::SUS4)),
    (7, 1, Step::Degree(4, 3)),
];

/// The same chords bare, for the wall: ninths that thick would only blur.
const BARE: [Change; 5] = [
    (0, 2, Step::Degree(3, 3)),
    (2, 2, Step::Degree(0, 3)),
    (4, 2, Step::Degree(5, 3)),
    (6, 1, Step::Fixed(7, chords::quality::SUS4)),
    (7, 1, Step::Degree(4, 3)),
];

/// The break's: em9 first, so the way home is longer.
const DRIFT: [Change; 5] = [
    (0, 2, Step::Degree(1, 5)),
    (2, 2, Step::Degree(3, 5)),
    (4, 2, Step::Degree(5, 5)),
    (6, 1, Step::Fixed(7, chords::quality::SUS4)),
    (7, 1, Step::Degree(4, 3)),
];

/// The builds': two chords that want to go somewhere.
const RISE: [Change; 2] = [(0, 2, Step::Degree(1, 5)), (2, 2, Step::Fixed(7, chords::quality::SUS4))];

/// The bass notes under [`LIFT`], two bars each.
const ROOTS: [u8; 4] = [31, 38, 35, 33];

/// The lead's tune over [`LIFT`] twice: (start, length) in sixteenths, pitch.
const TUNE: [(i64, i64, u8); 27] = [
    (0, 12, 71),
    (12, 4, 74),
    (16, 12, 78),
    (28, 4, 76),
    (32, 16, 81),
    (48, 8, 78),
    (56, 8, 76),
    (64, 12, 74),
    (76, 4, 76),
    (80, 12, 78),
    (92, 4, 74),
    (96, 20, 76),
    (116, 4, 73),
    (120, 8, 69),
    (128, 12, 83),
    (140, 4, 81),
    (144, 12, 78),
    (156, 4, 76),
    (160, 14, 78),
    (174, 2, 79),
    (176, 16, 81),
    (192, 12, 83),
    (204, 4, 85),
    (208, 12, 86),
    (220, 4, 85),
    (224, 20, 81),
    (244, 12, 76),
];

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
    let club: Vec<(&str, AudioId)> =
        snd.club.iter().enumerate().map(|(i, (name, s))| (*name, pool(&mut b, 0xa0 + i as u128, name, s))).collect();
    let drum = |name: &str| club.iter().find(|c| c.0 == name).expect("a drum").1;

    // ---- drums: a euclid's rings, a sampler to each
    let drums = b.group("drums", 0, None);
    let (kick, src, ins) = b.track("kick", 0, Some(drums));
    let entry = b.samplers(ins, &[(36, drum("club kick"), -1.0)]);
    let on = Seat { track: kick, notes: src, entry };
    let four = b.rings(src, &[(36, 16, 4, 0, 1.0, 0)], 0.0, &[]);
    let k_main = b.clip(on, &four, "four", 0, 1, &[(24, 16), (44, 16), (80, 16)]);
    // the builds' kick runs out of breath, then stops for a bar
    let pushes: Vec<Note> =
        (0..8).map(|q| q * 4).chain((32..48).step_by(2)).map(|s| n(s, 1, 36, 0.85 - 0.005 * s as f32)).collect();
    let k_rise = b.drawn(on, "kick build", 0, 4, pushes, &[(40, 4), (76, 4)]);

    let (kit, src, ins) = b.track("kit", 0, Some(drums));
    let entry = b.samplers(
        ins,
        &[
            (38, drum("club clap"), -5.0),
            (42, drum("tight hat"), -11.0),
            (46, drum("airy hat"), -12.0),
            (70, drum("shaker"), -12.0),
            (40, drum("club snare"), -7.0),
        ],
    );
    let on = Seat { track: kit, notes: src, entry };
    let human: Chain = &[(VELOCITY, &[("random", 0.22)])];
    let hats = b.rings(src, &[(42, 16, 11, 2, 0.7, 4), (70, 16, 16, 0, 0.6, 4)], 0.12, human);
    let t_light = b.clip(on, &hats, "hats", 0, 1, &[(16, 8)]);
    let all: &[(u8, u8, u8, u8, f32, u8)] =
        &[(38, 16, 2, 4, 0.95, 0), (42, 16, 11, 2, 0.75, 4), (46, 16, 4, 2, 0.85, 0), (70, 16, 16, 0, 0.6, 4)];
    let full = b.rings(src, all, 0.12, human);
    let t_main = b.clip(on, &full, "kit", 0, 1, &[(24, 16), (44, 16), (80, 16)]);
    let roll: Vec<i64> = (0..32).step_by(4).chain((32..48).step_by(2)).chain(48..62).collect();
    let roll = roll.into_iter().map(|s| n(s, 1, 40, 0.25 + 0.7 * s as f32 / 62.0)).collect();
    let t_rise = b.drawn(on, "snare roll", 0, 4, roll, &[(40, 4), (76, 4)]);

    // rings of 7, 11, 13 and 23 steps that meet again only after weeks, each
    // hit with a chance to stay away
    let (perc, src, ins) = b.track("percussion", 2, Some(drums));
    let entry = b.samplers(
        ins,
        &[(37, drum("click"), -9.0), (60, drum("blip"), -11.0), (45, drum("fm tom"), -7.0), (75, drum("zap"), -14.0)],
    );
    let on = Seat { track: perc, notes: src, entry };
    let odd: &[(u8, u8, u8, u8, f32, u8)] =
        &[(37, 7, 3, 0, 0.7, 1), (60, 11, 4, 3, 0.65, 1), (45, 13, 3, 6, 0.75, 0), (75, 23, 1, 14, 0.6, 0)];
    let maybe = |keep: f32| [("chance", keep)];
    let (often, rarely) = (maybe(0.85), maybe(0.5));
    let drifting = b.rings(src, odd, 0.12, &[(CHANCE, &often), (VELOCITY, &[("random", 0.35)])]);
    let p_main = b.clip(on, &drifting, "odd rings", 2, 8, &[(24, 16), (44, 16), (80, 16)]);
    let thin = b.rings(src, odd, 0.12, &[(CHANCE, &rarely), (VELOCITY, &[("random", 0.35)])]);
    let p_thin = b.clip(on, &thin, "odd rings thin", 2, 8, &[(16, 8), (68, 8), (96, 4)]);

    // ---- bass, drawn: rolling between the kicks
    let (bass, src, ins) = b.track("bass", 1, None);
    let bass_mods = b.patch(ins, BASS);
    let on = Seat { track: bass, notes: src, entry: bass_mods[0] };
    let rolling = |busy: bool| -> Vec<Note> {
        let mut out = Vec::new();
        for (i, root) in (0..8).map(|bar| (bar, ROOTS[bar / 2])) {
            let o = i as i64 * 16;
            for s in 0..16 {
                let (beat, last) = (s % 4, i % 2 == 1 && s >= 14);
                if beat == 0 || (!busy && beat != 2) {
                    continue;
                }
                let up = if last || (busy && s == 7) { 12 } else { 0 };
                out.push(rnd(n(o + s, 1, root + up, if beat == 2 { 0.95 } else { 0.72 }), 1.0, 0.08, 0.0, 0.0));
            }
        }
        out
    };
    let b_groove = b.drawn(on, "offbeats", 1, 8, rolling(false), &[(24, 16)]);
    let b_drop = b.drawn(on, "rolling", 1, 8, rolling(true), &[(44, 16), (80, 16)]);
    let long = [28, 31, 35, 33].iter().enumerate().map(|(i, r)| n(i as i64 * 32, 31, *r, 0.2)).collect();
    let b_break = b.drawn(on, "long notes", 1, 8, long, &[(68, 8)]);
    for clip in [b_groove, b_drop] {
        let (lo, hi) = if clip == b_groove { (260.0, 650.0) } else { (450.0, 1100.0) };
        b.cc(
            clip,
            bass_mods[6],
            "cutoff",
            &[(0.0, lo, Curve::Bend(0.3)), (7.0, hi, Curve::Linear), (8.0, lo, Curve::Hold)],
        );
    }

    // ---- synths: everything here grows out of the chords
    let music = b.group("synths", 6, None);
    let (pads, src, ins) = b.track("pads", 6, Some(music));
    let pad_ins = ins;
    let entry = b.patch(ins, PADS)[0];
    let held = [("octave", 3.0), ("voicing", 3.0), ("gate", 1.0), ("vel", 0.7), ("bass", 1.0)];
    let on = Seat { track: pads, notes: src, entry };
    let c_lift = b.chords(on, "lift", 6, &LIFT, &held, &[], &[(0, 40), (44, 16), (80, 16)]);
    let c_drift = b.chords(on, "drift", 6, &DRIFT, &held, &[], &[(60, 16)]);
    let c_rise = b.chords(on, "rise", 6, &RISE, &held, &[], &[(40, 4), (76, 4)]);
    let c_home = b.chords(on, "home", 6, &[(0, 8, Step::Degree(0, 5))], &held, &[], &[(96, 8)]);

    // the arp runs up five chord tones over two octaves: ten steps, so it
    // never lands the same way in two bars running
    let (arp, src, ins) = b.track("arp", 5, Some(music));
    let arp_ins = ins;
    let arp_mods = b.patch(ins, PULSAR);
    let close = [("octave", 4.0), ("gate", 1.0), ("vel", 0.75)];
    let on = Seat { track: arp, notes: src, entry: arp_mods[0] };
    let up2 = [("octaves", 2.0), ("gate", 0.45)];
    let (most, nearly, drift) = (maybe(0.72), maybe(0.93), [("random", 0.4)]);
    let wander: Chain = &[(ARP, &up2), (CHANCE, &most), (VELOCITY, &drift)];
    let selected = b.chords(on, "arp wanders", 5, &LIFT, &close, wander, &[(8, 16)]);
    let run: Chain = &[(ARP, &up2), (CHANCE, &nearly), (VELOCITY, &drift)];
    let a_main = b.chords(on, "arp runs", 5, &LIFT, &close, run, &[(24, 16), (44, 16), (80, 16)]);
    let up3 = [("octaves", 3.0), ("gate", 0.4)];
    let climb: Chain = &[(ARP, &up3), (VELOCITY, &drift)];
    let a_rise = b.chords(on, "arp climbs", 5, &RISE, &close, climb, &[(40, 4), (76, 4)]);
    let a_drift = b.chords(on, "arp drifts", 5, &DRIFT, &close, wander, &[(68, 8)]);
    let a_home = b.chords(on, "arp leaves", 5, &[(0, 4, Step::Degree(0, 5))], &close, wander, &[(96, 4)]);
    b.cc(a_rise, arp_mods[7], "cutoff", &[(0.0, 500.0, Curve::Bend(0.5)), (4.0, 3800.0, Curve::Linear)]);

    // bells pick chord tones at random, every other one left out
    let (glass, src, ins) = b.track("glass", 3, Some(music));
    let on = Seat { track: glass, notes: src, entry: b.patch(ins, GLASS)[0] };
    let pick = [("rate", 2.0), ("mode", 3.0), ("octaves", 1.0), ("gate", 0.9)];
    let (half, soft) = (maybe(0.5), [("random", 0.5)]);
    let scatter: Chain = &[(TRANSPOSE, &[("octave", 1.0)]), (ARP, &pick), (CHANCE, &half), (VELOCITY, &soft)];
    let g_lift = b.chords(on, "bells", 3, &LIFT, &close, scatter, &[(16, 24), (44, 16), (80, 16)]);
    let g_drift = b.chords(on, "bells drift", 3, &DRIFT, &close, scatter, &[(60, 16)]);

    // a turing machine on the pentatonic scale, which fits every chord; a new
    // phrase each time round
    let (sparks, src, ins) = b.track("sparks", 7, Some(music));
    let on = Seat { track: sparks, notes: src, entry: b.patch(ins, SPARKS)[0] };
    let machine = [
        ("steps", 16.0),
        ("change", 0.25),
        ("low", 74.0),
        ("range", 24.0),
        ("key", 1.0),
        ("root", 2.0),
        ("scale", 10.0),
        ("dens", 0.34),
        ("rate", 1.0),
        ("gate", 0.9),
        ("vel", 0.7),
        ("reseed", 1.0),
    ];
    let turing = b.notes(src, &[(TURING, &machine), (VELOCITY, &soft)]);
    let s_main = b.clip(on, &turing, "sparks", 7, 4, &[(0, 16), (52, 24), (88, 16)]);

    let (wall, src, ins) = b.track("wall", 4, Some(music));
    let wall_ins = ins;
    let wall_mods = b.patch(ins, WALL);
    let on = Seat { track: wall, notes: src, entry: wall_mods[0] };
    let big = [("octave", 3.0), ("voicing", 4.0), ("gate", 0.97), ("vel", 0.85)];
    let w_drop = b.chords(on, "wall", 4, &BARE, &big, &[], &[(44, 16), (80, 16)]);
    let pumping = [("octave", 4.0), ("rhythm", 3.0), ("gate", 0.55), ("vel", 0.8)];
    let w_rise = b.chords(on, "wall build", 4, &RISE, &pumping, &[], &[(40, 4), (76, 4)]);
    for f in [3, 4] {
        b.cc(w_rise, wall_mods[f], "cutoff", &[(0.0, 300.0, Curve::Bend(0.5)), (4.0, 7000.0, Curve::Linear)]);
    }

    // ---- the lead, drawn and phrased as a singer would: long notes are
    // scooped into from below, then swell, and the vibrato comes with the swell
    let (lead, src, ins) = b.track("lead", 7, Some(music));
    let lead_ins = ins;
    let lead_mods = b.patch(ins, LEAD);
    let on = Seat { track: lead, notes: src, entry: lead_mods[0] };
    let mut sung = Vec::new();
    for (s, l, p) in TUNE {
        let mut note = n(s, l, p, if l >= 8 { 0.9 } else { 0.78 });
        if l >= 8 {
            let (id, end) = (CurveId::from_u128(b.fixed_id()), l as f64 / 16.0);
            let curves = NoteCurves {
                bend: [bp(0.0, -1.0, Curve::Bend(-0.4)), bp(0.05, 0.0, Curve::Linear)].into_iter().collect(),
                pressure: [
                    bp(0.0, 0.1, Curve::Hold),
                    bp(end * 0.35, 0.1, Curve::Bend(0.3)),
                    bp(end * 0.8, 0.8, Curve::Linear),
                    bp(end, 0.3, Curve::Linear),
                ]
                .into_iter()
                .collect(),
                ..NoteCurves::default()
            };
            b.ops.push(Op::SetCurves { id, curves });
            note.expr.curves = Some(id);
        }
        sung.push(note);
    }
    let first: Vec<Note> = sung.iter().filter(|x| x.start < bars(8)).copied().collect();
    let l_half = b.drawn(on, "first line", 7, 8, first, &[(52, 8)]);
    let l_full = b.drawn(on, "tune", 7, 16, sung, &[(80, 16)]);

    // ---- ear candy: risers, impacts, a downlifter, a reversed crash
    let (fx, _, _) = b.track("fx", 5, None);
    let ids = [
        pool(&mut b, 0xc1, "riser", &snd.riser),
        pool(&mut b, 0xc2, "impact", &snd.impact),
        pool(&mut b, 0xc3, "downlifter", &snd.downlifter),
        pool(&mut b, 0xc4, "reverse crash", &snd.reverse),
    ];
    let one = |i: usize, name: &str| AudioClip::single(Take { audio: ids[i], name: name.into(), offset: 0 });
    let secs = |s: &sat_disk::Sample| s.l.len() as f32 / s.rate;
    for at in [40, 76] {
        b.audio_clip(fx, "riser", 5, bars(at), ticks_of(secs(&snd.riser)).min(bars(4)), one(0, "riser"));
    }
    for at in [24, 44, 80, 96] {
        b.audio_clip(fx, "impact", 5, bars(at), ticks_of(secs(&snd.impact)), one(1, "impact"));
    }
    b.audio_clip(fx, "downlifter", 5, bars(60), ticks_of(secs(&snd.downlifter)), one(2, "downlifter"));
    let rev = ticks_of(secs(&snd.reverse));
    for end in [8, 16, 24, 52, 60, 88] {
        b.audio_clip(fx, "reverse crash", 5, bars(end) - rev, rev, one(3, "reverse crash"));
    }

    // ---- the launcher: the same clips as scenes
    let scenes: [(&str, Vec<(TrackId, ClipId)>); 8] = [
        ("intro", vec![(pads, c_lift), (sparks, s_main)]),
        ("arps", vec![(kit, t_light), (perc, p_thin), (pads, c_lift), (arp, selected), (glass, g_lift)]),
        (
            "groove",
            vec![(kick, k_main), (kit, t_main), (perc, p_main), (bass, b_groove), (pads, c_lift), (arp, a_main)],
        ),
        ("build", vec![(kick, k_rise), (kit, t_rise), (pads, c_rise), (arp, a_rise), (wall, w_rise)]),
        (
            "drop",
            vec![
                (kick, k_main),
                (kit, t_main),
                (perc, p_main),
                (bass, b_drop),
                (pads, c_lift),
                (arp, a_main),
                (glass, g_lift),
                (wall, w_drop),
                (lead, l_half),
            ],
        ),
        (
            "break",
            vec![(perc, p_thin), (bass, b_break), (pads, c_drift), (arp, a_drift), (glass, g_drift), (sparks, s_main)],
        ),
        (
            "drop 2",
            vec![
                (kick, k_main),
                (kit, t_main),
                (perc, p_main),
                (bass, b_drop),
                (pads, c_lift),
                (arp, a_main),
                (glass, g_lift),
                (sparks, s_main),
                (wall, w_drop),
                (lead, l_full),
            ],
        ),
        ("outro", vec![(pads, c_home), (arp, a_home), (sparks, s_main)]),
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
        (pads, hall, -7.0),
        (arp, hall, -14.0),
        (arp, echo, -9.0),
        (glass, hall, -7.0),
        (glass, echo, -8.0),
        (sparks, hall, -6.0),
        (sparks, echo, -5.0),
        (wall, hall, -14.0),
        (lead, hall, -11.0),
        (lead, echo, -11.0),
        (kit, room, -14.0),
        (kit, hall, -24.0),
        (perc, room, -12.0),
        (perc, echo, -16.0),
        (fx, hall, -10.0),
    ] {
        b.ops.push(Op::AddSend { track: t, target, level_db: db, pre_fader: false });
    }
    for (t, db) in LEVELS {
        let track = match *t {
            "drums" => drums,
            "kick" => kick,
            "kit" => kit,
            "percussion" => perc,
            "bass" => bass,
            "synths" => music,
            "pads" => pads,
            "arp" => arp,
            "glass" => glass,
            "sparks" => sparks,
            "wall" => wall,
            "lead" => lead,
            "fx" => fx,
            "hall" => hall,
            "echo" => echo,
            _ => room,
        };
        b.ops.push(Op::SetValue { target: ParamTarget::Gain(track), value: *db });
    }
    b.ops.push(Op::SetValue { target: ParamTarget::Pan(glass), value: -0.2 });
    b.ops.push(Op::SetValue { target: ParamTarget::Pan(sparks), value: 0.25 });
    b.ops.push(Op::SetValue { target: ParamTarget::Pan(perc), value: 0.12 });

    // ---- fx: the kick (bus a) pushes everything that holds out of its way,
    // and the lead (bus b) what is behind it
    const KICK: usize = 0;
    const TUNES: usize = 1;
    let kick_fx = b.fx(
        &doc,
        kick,
        &[
            (EQ, &[("mid", -2.0), ("high", 2.0), ("freq", 350.0)]),
            (DRIVE, &[("drive", 4.0), ("level", -2.0), ("mix", 0.4)]),
        ],
    );
    b.key(&doc, kick, kick_fx[1], KICK, None);
    b.fx(
        &doc,
        kit,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 180.0), ("res", 0.1)]),
            (COMP, &[("thresh", -18.0), ("ratio", 2.5), ("attack", 0.012), ("release", 0.08), ("makeup", 2.0)]),
        ],
    );
    b.fx(&doc, perc, &[(FX_FILTER, &[("mode", 2.0), ("cutoff", 150.0), ("res", 0.1)]), (UTILITY, &[("width", 1.4)])]);
    let drum_bus = b.fx(
        &doc,
        drums,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 20.0), ("res", 0.2)]),
            (COMP, &[("thresh", -12.0), ("ratio", 2.0), ("attack", 0.02), ("release", 0.12), ("makeup", 1.0)]),
        ],
    );
    let pump =
        |ratio: f32, release: f32| [("thresh", -30.0), ("ratio", ratio), ("attack", 0.001), ("release", release)];
    let (hard, easy, some) = (pump(3.5, 0.12), pump(2.2, 0.16), pump(1.7, 0.1));
    let bass_fx = b.fx(
        &doc,
        bass,
        &[
            (DRIVE, &[("drive", 8.0), ("tone", 6000.0), ("level", -2.0), ("mix", 0.4)]),
            (COMP, &[("thresh", -16.0), ("ratio", 3.0), ("attack", 0.008), ("release", 0.08), ("makeup", 2.0)]),
            (COMP, &hard),
            (UTILITY, &[("width", 0.0)]),
        ],
    );
    b.ducked_by(&doc, bass, bass_fx[2], KICK);
    let behind = [("thresh", -26.0), ("ratio", 1.3), ("attack", 0.008), ("release", 0.2)];
    let pad_fx = b.fx(
        &doc,
        pads,
        &[
            (CHORUS, &[("rate", 0.35), ("depth", 0.55), ("delay", 0.016), ("mix", 0.4)]),
            (FX_FILTER, &[("mode", 0.0), ("cutoff", 900.0), ("res", 0.1)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 130.0), ("res", 0.0)]),
            (EQ, &[("mid", -2.5), ("high", 2.5), ("freq", 450.0)]),
            (COMP, &hard),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, pads, pad_fx[4], KICK);
    b.ducked_by(&doc, pads, pad_fx[5], TUNES);
    let arp_fx = b.fx(
        &doc,
        arp,
        &[
            (PHASER, &[("sync", 1.0), ("len", 17.0), ("depth", 0.6), ("feedback", 0.35), ("mix", 0.35)]),
            (
                FILTER_DELAY,
                &[("sync", 1.0), ("len", 8.0), ("feedback", 0.45), ("mode", 2.0), ("cutoff", 700.0), ("mix", 0.28)],
            ),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 180.0), ("res", 0.1)]),
            (COMP, &easy),
        ],
    );
    b.ducked_by(&doc, arp, arp_fx[3], KICK);
    b.fx(
        &doc,
        glass,
        &[
            (CHORUS, &[("rate", 0.5), ("depth", 0.35), ("mix", 0.35)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 350.0), ("res", 0.0)]),
        ],
    );
    b.fx(
        &doc,
        sparks,
        &[(
            FILTER_DELAY,
            &[("sync", 1.0), ("len", 11.0), ("feedback", 0.55), ("mode", 1.0), ("cutoff", 2400.0), ("mix", 0.35)],
        )],
    );
    let wall_fx = b.fx(
        &doc,
        wall,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 170.0), ("res", 0.1)]),
            (DRIVE, &[("drive", 6.0), ("tone", 14_000.0), ("level", -2.0), ("mix", 0.4)]),
            (EQ, &[("mid", -2.0), ("high", 2.0), ("freq", 500.0)]),
            (COMP, &hard),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, wall, wall_fx[3], KICK);
    b.ducked_by(&doc, wall, wall_fx[4], TUNES);
    let lead_fx = b.fx(
        &doc,
        lead,
        &[
            (DRIVE, &[("drive", 14.0), ("tone", 10_000.0), ("level", -3.0), ("mix", 0.6)]),
            (COMP, &[("thresh", -20.0), ("ratio", 3.0), ("attack", 0.01), ("release", 0.12), ("makeup", 3.0)]),
            (CHORUS, &[("rate", 0.5), ("depth", 0.3), ("mix", 0.35)]),
            (EQ, &[("low", -5.0), ("mid", 2.5), ("high", 2.5), ("freq", 2400.0)]),
            (COMP, &some),
            (sat_modules::fx::SCOPE, &[]),
            (sat_modules::fx::SPECTRUM, &[]),
        ],
    );
    b.ducked_by(&doc, lead, lead_fx[4], KICK);
    b.key(&doc, lead, lead_fx[3], TUNES, None);
    b.fx(&doc, fx, &[(EQ, &[("low", -2.0)])]);
    let hall_fx = b.fx(
        &doc,
        hall,
        &[
            (HALL, &[("size", 0.85), ("decay", 4.5), ("pre", 0.03), ("damp", 9000.0), ("mod", 0.5), ("mix", 1.0)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 380.0), ("res", 0.0)]),
            (COMP, &easy),
        ],
    );
    b.ducked_by(&doc, hall, hall_fx[2], KICK);
    let echo_fx = b.fx(
        &doc,
        echo,
        &[
            (
                FILTER_DELAY,
                &[
                    ("sync", 1.0),
                    ("len", 8.0),
                    ("feedback", 0.5),
                    ("mode", 1.0),
                    ("cutoff", 1900.0),
                    ("res", 0.15),
                    ("mix", 1.0),
                ],
            ),
            (UTILITY, &[("width", 1.3)]),
        ],
    );
    b.fx(&doc, room, &[(REVERB, &[("size", 0.25), ("decay", 0.6), ("pre", 0.01), ("lowcut", 400.0), ("mix", 1.0)])]);
    b.fx(
        &doc,
        doc.master,
        &[
            (EQ, &[("high", 1.0)]),
            (COMP, &[("thresh", -12.0), ("ratio", 1.6), ("attack", 0.03), ("release", 0.15), ("makeup", 1.0)]),
            (UTILITY, &[("gain", 3.0)]),
            (LIMITER, &[("ceiling", -1.5), ("release", 0.1)]),
        ],
    );

    // ---- macros
    b.macro_slot(pad_ins, 0, "tone", &[(FILTER, "cutoff", 0.3, 0.8)]);
    b.macro_slot(pad_ins, 1, "swell", &[(ADSR, "a", 0.0, 0.8), (ADSR, "r", 0.2, 0.8)]);
    b.macro_slot(pad_ins, 2, "choir", &[(WAVETABLE, "level", 0.0, 0.9)]);
    b.macro_slot(arp_ins, 0, "open", &[(LADDER, "cutoff", 0.3, 0.9)]);
    b.macro_slot(arp_ins, 1, "ring", &[(LADDER, "res", 0.0, 0.85)]);
    b.macro_slot(arp_ins, 2, "tail", &[(ADSR, "d", 0.4, 0.8), (ADSR, "r", 0.4, 0.8)]);
    b.macro_slot(wall_ins, 0, "wide", &[(UNISON, "detune", 0.0, 0.6)]);
    b.macro_slot(lead_ins, 0, "tone", &[(FILTER, "cutoff", 0.3, 1.0)]);
    b.macro_slot(lead_ins, 1, "glide", &[(SLEW, "rise", 0.0, 0.7), (SLEW, "fall", 0.0, 0.7)]);

    // ---- arrangement automation, with curves
    let m = |module: ModuleId, param: &str| ParamTarget::Module { module, param: param.into() };
    // the pads surface slowly, and sink again in the break
    b.lane(
        m(pad_fx[1], "cutoff"),
        &[
            (0.0, 400.0, Curve::Bend(0.3)),
            (24.0, 7000.0, Curve::Hold),
            (40.0, 7000.0, Curve::Bend(-0.3)),
            (43.9, 900.0, Curve::Hold),
            (44.0, 16_000.0, Curve::Hold),
            (60.0, 1100.0, Curve::Bend(0.4)),
            (76.0, 9000.0, Curve::Bend(-0.3)),
            (79.9, 900.0, Curve::Hold),
            (80.0, 16_000.0, Curve::Hold),
            (96.0, 12_000.0, Curve::Bend(-0.3)),
            (104.0, 300.0, Curve::Linear),
        ],
    );
    // the arp's filter opens over each half of the song
    b.lane(
        m(arp_mods[7], "res"),
        &[
            (0.0, 0.3, Curve::Hold),
            (24.0, 0.3, Curve::Linear),
            (44.0, 0.5, Curve::Hold),
            (60.0, 0.35, Curve::Linear),
            (80.0, 0.5, Curve::Hold),
        ],
    );
    b.lane(
        m(arp_mods[7], "cutoff"),
        &[
            (0.0, 300.0, Curve::Hold),
            (8.0, 300.0, Curve::Bend(0.3)),
            (24.0, 1000.0, Curve::Hold),
            (32.0, 1000.0, Curve::Bend(0.3)),
            (40.0, 1500.0, Curve::Hold),
            (44.0, 1000.0, Curve::Bend(0.3)),
            (60.0, 2200.0, Curve::Hold),
            (68.0, 350.0, Curve::Bend(0.3)),
            (76.0, 1200.0, Curve::Hold),
            (80.0, 1300.0, Curve::Bend(0.3)),
            (96.0, 2800.0, Curve::Bend(-0.3)),
            (100.0, 400.0, Curve::Linear),
        ],
    );
    // the builds thin the drums out with a rising high-pass, the drops snap back
    b.lane(
        m(drum_bus[0], "cutoff"),
        &[
            (40.0, 20.0, Curve::Bend(0.6)),
            (43.95, 700.0, Curve::Hold),
            (44.0, 20.0, Curve::Hold),
            (76.0, 20.0, Curve::Bend(0.6)),
            (79.95, 900.0, Curve::Hold),
            (80.0, 20.0, Curve::Hold),
        ],
    );
    // the hall blooms through the break, and at the end
    b.lane(
        m(hall_fx[0], "decay"),
        &[
            (0.0, 6.0, Curve::Hold),
            (24.0, 3.0, Curve::Hold),
            (60.0, 4.0, Curve::Bend(0.4)),
            (76.0, 11.0, Curve::Hold),
            (80.0, 3.0, Curve::Hold),
            (96.0, 9.0, Curve::Linear),
        ],
    );
    // dub throws: the echo feeds back hard into the break and at the end
    b.lane(
        m(echo_fx[0], "feedback"),
        &[
            (0.0, 0.5, Curve::Hold),
            (59.0, 0.82, Curve::Hold),
            (61.0, 0.6, Curve::Hold),
            (80.0, 0.45, Curve::Hold),
            (95.0, 0.82, Curve::Bend(0.4)),
            (102.0, 0.4, Curve::Linear),
        ],
    );
    // the lead leans in on the last time round
    b.lane(
        m(lead_mods[10], "cutoff"),
        &[(0.0, 2600.0, Curve::Hold), (80.0, 3000.0, Curve::Bend(0.3)), (96.0, 6000.0, Curve::Linear)],
    );

    // ---- song settings: key, tempo, sections, loop over the first drop
    b.ops.push(Op::SetKey { key: Key { root: 2, scale: 1 } });
    let tempo = doc.tempo_lane;
    b.ops.push(Op::SetLanePoints {
        id: tempo,
        points: Vector::unit(Breakpoint { tick: Ticks::ZERO, value: BPM, curve: Curve::Hold }),
    });
    b.ops.push(Op::SetLoop { range: LoopRange { start: bars(44), end: bars(52), enabled: true } });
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
            section("arps", 8, 16, 5),
            section("groove", 24, 16, 1),
            section("build", 40, 4, 4),
            section("drop", 44, 16, 3),
            section("break", 60, 16, 6),
            section("build 2", 76, 4, 4),
            section("drop 2", 80, 16, 3),
            section("outro", 96, 8, 6),
        ]
        .into_iter()
        .collect(),
    });
    sat_modules::instrument::plug_in(&doc, &mut b.ops);
    for op in b.ops {
        apply(&mut doc, op).expect("demo ops are valid");
    }
    crate::patch::part_all(&mut doc);
    Demo { doc, selected, sounds }
}

/// The faders, in db.
const LEVELS: &[(&str, f32)] = &[
    ("drums", 0.0),
    ("kick", -3.5),
    ("kit", 1.5),
    ("percussion", -2.5),
    ("bass", -3.0),
    ("synths", 0.0),
    ("pads", 0.0),
    ("arp", -1.5),
    ("glass", -6.0),
    ("sparks", -3.0),
    ("wall", 0.0),
    ("lead", -1.0),
    ("fx", -9.0),
    ("hall", -5.0),
    ("echo", -8.0),
    ("room", -9.0),
];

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
