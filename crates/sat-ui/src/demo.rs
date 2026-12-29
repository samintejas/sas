//! The demo song: a fully arranged indie-electronic beat in A minor at 104
//! bpm, built from the DAW's own document ops so it opens, plays and
//! exports like any project. It shows off song sections, arrangement
//! automation with curves, clip CC lanes, per-note randomisation, the
//! chord builder, a drum rack, a sliced sampler kit, warped and comped
//! vocals, an 808, a lush hall and a filter delay. The screenshot tool, the
//! tests and the app all open it.

use im::{OrdMap, Vector};
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::chords::{self, Step};
use sat_modules::fx::{CHORUS, COMP, DRIVE, EQ, FILTER_DELAY, FX_FILTER, HALL, LIMITER, REVERB, TREMOLO, UTILITY};
use sat_modules::instrument::{
    ADSR, BASS_808, CV_MIX, DRUM_RACK, FILTER, LFO, MIXER, NOTE_IN, SAMPLER, SLEW, VCA, VCO, VOICE_OUT,
};
use sat_modules::rack::{self, Part};

use crate::demo_sounds::{self, pad};

/// The demo's tempo.
pub const BPM: f32 = 104.0;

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
/// low-pass: lush pads.
const PADS: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 8.0)]),
        (VCO, (196.0, 0.0), &[("wave", 2.0), ("fine", -9.0), ("level", 0.6)]),
        (VCO, (196.0, 265.0), &[("wave", 2.0), ("fine", 9.0), ("level", 0.6)]),
        (VCO, (196.0, 530.0), &[("wave", 1.0), ("tune", 12.0), ("level", 0.35)]),
        (MIXER, (392.0, 0.0), &[("g1", 0.0), ("g2", 0.0), ("g3", -4.0)]),
        (FILTER, (588.0, 0.0), &[("cutoff", 1500.0), ("res", 0.15), ("amount", 0.3), ("track", 0.3)]),
        (VCA, (784.0, 0.0), &[]),
        (VOICE_OUT, (980.0, 0.0), &[("level", -15.0)]),
        (ADSR, (392.0, 260.0), &[("a", 1.2), ("d", 2.0), ("s", 0.75), ("r", 2.4)]),
        (LFO, (588.0, 260.0), &[("rate", 0.18), ("depth", 0.25)]),
        (CV_MIX, (784.0, 260.0), &[("g1", 1.0), ("g2", 0.4)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "pitch", 2, "pitch"),
        (0, "pitch", 3, "pitch"),
        (1, "out", 4, "1"),
        (2, "out", 4, "2"),
        (3, "out", 4, "3"),
        (4, "out", 5, "in"),
        (5, "out", 6, "in"),
        (6, "out", 7, "in"),
        (0, "gate", 8, "gate"),
        (8, "env", 6, "cv"),
        (8, "env", 10, "1"),
        (9, "out", 10, "2"),
        (10, "out", 5, "cutoff"),
    ],
);

/// A mono lead: two oscillators, glide and vibrato.
const LEAD: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 1.0)]),
        (SLEW, (196.0, 0.0), &[("rise", 0.045), ("fall", 0.045)]),
        (LFO, (196.0, 230.0), &[("rate", 5.2), ("depth", 0.22)]),
        (CV_MIX, (392.0, 0.0), &[("g1", 1.0), ("g2", 1.0)]),
        (VCO, (588.0, 0.0), &[("wave", 2.0), ("level", 0.6)]),
        (VCO, (588.0, 265.0), &[("wave", 3.0), ("fine", 7.0), ("level", 0.3)]),
        (MIXER, (784.0, 0.0), &[("g1", 0.0), ("g2", -3.0), ("g3", -60.0)]),
        (FILTER, (980.0, 0.0), &[("cutoff", 2200.0), ("res", 0.3), ("amount", 0.35), ("track", 0.5)]),
        (VCA, (1176.0, 0.0), &[]),
        (VOICE_OUT, (1372.0, 0.0), &[("level", -2.0)]),
        (ADSR, (784.0, 260.0), &[("a", 0.01), ("d", 0.4), ("s", 0.6), ("r", 0.3)]),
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

/// A square and a saw an octave up, plucked by a snappy filter envelope.
const PLUCK: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 8.0)]),
        (VCO, (196.0, 0.0), &[("wave", 3.0), ("level", 0.5)]),
        (VCO, (196.0, 265.0), &[("wave", 2.0), ("tune", 12.0), ("level", 0.3)]),
        (MIXER, (392.0, 0.0), &[("g1", 0.0), ("g2", 0.0), ("g3", -60.0)]),
        (FILTER, (588.0, 0.0), &[("cutoff", 700.0), ("res", 0.35), ("amount", 0.65), ("track", 0.4)]),
        (VCA, (784.0, 0.0), &[]),
        (VOICE_OUT, (980.0, 0.0), &[("level", -4.0)]),
        (ADSR, (392.0, 260.0), &[("a", 0.001), ("d", 0.25), ("s", 0.0), ("r", 0.25)]),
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

/// Two sines, one frequency-modulating the other: glassy bells.
const BELL: Patch = (
    &[
        (NOTE_IN, (0.0, 0.0), &[("voices", 8.0)]),
        (VCO, (196.0, 0.0), &[("wave", 0.0), ("fm", 0.35), ("level", 0.7)]),
        (VCO, (196.0, 265.0), &[("wave", 0.0), ("tune", 19.0), ("level", 1.0)]),
        (VCA, (392.0, 0.0), &[]),
        (VOICE_OUT, (588.0, 0.0), &[("level", -6.0)]),
        (ADSR, (392.0, 230.0), &[("a", 0.001), ("d", 0.7), ("s", 0.0), ("r", 0.9)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "pitch", 2, "pitch"),
        (2, "out", 1, "fm"),
        (1, "out", 3, "in"),
        (3, "out", 4, "in"),
        (0, "gate", 5, "gate"),
        (5, "env", 3, "cv"),
    ],
);

/// The progression, one chord a bar: Fmaj7, G, Dm9, Am9 (VI VII iv i in a
/// minor).
const PROGRESSION: [Step; 4] = [Step::Degree(5, 4), Step::Degree(6, 3), Step::Degree(3, 5), Step::Degree(0, 5)];

/// Ticks a sound of `secs` lasts at the demo tempo, rounded up to a sixteenth.
fn ticks_of(secs: f32) -> Ticks {
    let sixteenths = (secs * BPM / 60.0 * 4.0).ceil() as i64;
    Ticks::sixteenths(sixteenths.max(1))
}

/// Seconds in a bar at the demo tempo.
pub fn bar_secs() -> f32 {
    60.0 / BPM * 4.0
}

/// The sung takes, made once per process.
fn takes() -> &'static [sat_disk::Sample; 4] {
    static TAKES: std::sync::OnceLock<[sat_disk::Sample; 4]> = std::sync::OnceLock::new();
    // three takes that each flub a note, and a clean one for the chops
    TAKES.get_or_init(|| [sung(0, 1), sung(1, 3), sung(2, 7), sung(3, 99)])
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

    // ---- drums: a sliced acoustic kit and a drum rack for claps and shakers
    let drums = b.group("drums", 0, None);
    let (kit, kseq, kins) = b.track("kit", 0, Some(drums), Some((sat_modules::DRUM_SEQ, "drum seq")));
    let kit_snd = pool(&mut b, 0xa0, "indie kit", &snd.kit);
    let sampler = b.module(
        kins,
        SAMPLER,
        (0.0, 0.0),
        &[("mode", 1.0), ("attack", 0.0005), ("release", 0.05), ("vel", 0.6), ("level", -3.0)],
    );
    b.ops.push(Op::SetModuleAudio { module: sampler, audio: Some(kit_snd) });
    b.ops.push(Op::SetModuleSlices { module: sampler, slices: snd.slices.iter().copied().collect() });
    let (kick, snare, ghost, hat, ohat, crash, ride) =
        (pad("kick"), pad("snare"), pad("ghost"), pad("ch hat"), pad("op hat"), pad("crash"), pad("ride"));
    let hits = |p: u8, steps: &[i64], vel: f32| -> Vec<Note> { steps.iter().map(|s| n(*s, 1, p, vel)).collect() };
    // verse: straight eighths on the hats, ghosts that come and go
    let mut verse = hits(kick, &[0, 6, 8, 16, 22, 24, 27], 0.95);
    verse.extend(hits(snare, &[4, 12, 20, 28], 0.95).into_iter().map(|x| rnd(x, 1.0, 0.05, 0.0, 0.0)));
    verse.extend(hits(ghost, &[7, 14, 23, 30], 0.35).into_iter().map(|x| rnd(x, 0.6, 0.15, 0.0, 0.0)));
    for s in (0..32).step_by(2) {
        verse.push(rnd(n(s, 1, hat, if s % 4 == 0 { 0.75 } else { 0.55 }), 1.0, 0.12, 0.0, 0.0));
    }
    verse.extend(hits(hat, &[15, 31], 0.4).into_iter().map(|x| rnd(x, 0.5, 0.1, 0.0, 0.0)));
    let k_verse = b.clip(kit, kseq, "kit verse", 0, 2, verse, &[(8, 8)]);
    // build: four on the floor under a snare roll that speeds up and swells
    let mut build = hits(kick, &(0..15).map(|q| q * 4).collect::<Vec<_>>(), 0.9);
    let roll: Vec<i64> = [4, 12].into_iter().chain((16..32).step_by(2)).chain(32..60).collect();
    for s in roll {
        build.push(n(s, 1, snare, 0.35 + 0.65 * s as f32 / 60.0));
    }
    let k_build = b.clip(kit, kseq, "kit build", 0, 4, build, &[(16, 4)]);
    // drop: crash, ride eighths, a tom fill into the next phrase
    let mut drop = vec![n(0, 1, crash, 1.0)];
    drop.extend(hits(kick, &[0, 3, 8, 10, 16, 22, 24, 27, 30, 32, 35, 40, 42, 48], 1.0));
    drop.extend(hits(snare, &[4, 12, 20, 28, 36, 44, 52], 1.0).into_iter().map(|x| rnd(x, 1.0, 0.05, 0.0, 0.0)));
    drop.extend(hits(ghost, &[15, 23, 39, 47], 0.35).into_iter().map(|x| rnd(x, 0.6, 0.15, 0.0, 0.0)));
    for s in (2..48).step_by(2) {
        drop.push(rnd(n(s, 1, ride, if s % 4 == 0 { 0.7 } else { 0.5 }), 1.0, 0.12, 0.1, 0.0));
    }
    drop.extend(hits(ohat, &[14, 30, 46], 0.6));
    let fill = [
        (54, snare),
        (55, snare),
        (56, pad("hi tom")),
        (57, pad("hi tom")),
        (58, pad("mid tom")),
        (59, pad("mid tom")),
        (60, pad("low tom")),
        (61, pad("low tom")),
        (62, pad("floor tom")),
        (63, pad("floor tom")),
    ];
    drop.extend(fill.iter().enumerate().map(|(i, (s, p))| n(*s, 1, *p, 0.6 + 0.04 * i as f32)));
    drop.push(n(56, 1, kick, 0.9));
    let k_drop = b.clip(kit, kseq, "kit drop", 0, 4, drop, &[(20, 8), (32, 8)]);
    let k_end = b.clip(kit, kseq, "kit end", 0, 1, vec![n(0, 1, crash, 1.0), n(0, 1, kick, 1.0)], &[(40, 1)]);

    let (perc, pseq, pins) = b.track("perc", 2, Some(drums), Some((sat_modules::DRUM_SEQ, "drum seq")));
    let mut params = sat_modules::default_params(DRUM_RACK);
    params.insert("level".into(), 6.0);
    for (note, part, v) in
        [(42u8, Part::Decay, 0.45), (42, Part::Level, 0.0), (39, Part::Level, 2.0), (37, Part::Pan, 0.3)]
    {
        params.insert(rack::key(note, part), v);
    }
    b.ops.push(Op::AddModule {
        id: ModuleId::new(),
        grid: pins,
        kind: DRUM_RACK.into(),
        name: sat_modules::label_of(DRUM_RACK).into(),
        params,
        pos: (0.0, 0.0),
    });
    // a shaker of synth hats that never plays the same way twice
    let shaker = |chance: f32| -> Vec<Note> {
        (0..32).filter(|s| s % 2 == 1).map(|s| rnd(n(s, 1, 42, 0.35), chance, 0.25, 0.7, 2.0)).collect()
    };
    let mut pv = shaker(0.7);
    pv.extend([n(10, 1, 37, 0.5), n(26, 1, 37, 0.5)]);
    let p_verse = b.clip(perc, pseq, "shaker", 2, 2, pv, &[(8, 8)]);
    let mut pd = shaker(0.85);
    pd.extend([4, 12, 20, 28].map(|s| rnd(n(s, 1, 39, 0.85), 1.0, 0.08, 0.15, 0.0)));
    let p_drop = b.clip(perc, pseq, "claps", 2, 2, pd, &[(20, 8), (32, 8)]);

    // ---- low end: the 808
    let (sub, bseq, bins) = b.track("808", 1, None, Some((sat_modules::PIANO_ROLL, "piano roll")));
    let bass = b.module(
        bins,
        BASS_808,
        (0.0, 0.0),
        &[("level", -5.0), ("decay", 1.8), ("glide", 0.07), ("punch", 9.0), ("drive", 0.3), ("tone", 1800.0)],
    );
    let notes =
        |v: &[(i64, i64, u8, f32)]| -> Vec<Note> { v.iter().map(|(s, l, p, vel)| n(*s, *l, *p, *vel)).collect() };
    // f g d a, sliding up an octave into each new chord
    let b_verse = [
        (0, 6, 29, 0.95),
        (6, 2, 29, 0.7),
        (8, 8, 29, 0.9),
        (16, 6, 31, 0.95),
        (22, 2, 31, 0.7),
        (24, 7, 31, 0.9),
        (30, 2, 43, 0.8),
        (32, 6, 38, 0.95),
        (38, 2, 38, 0.7),
        (40, 8, 38, 0.9),
        (48, 6, 33, 0.95),
        (54, 2, 33, 0.7),
        (56, 5, 33, 0.9),
        (60, 4, 45, 0.85),
    ];
    let s_verse = b.clip(sub, bseq, "808 verse", 1, 4, notes(&b_verse), &[(8, 8)]);
    let s_build = b.clip(sub, bseq, "808 build", 1, 4, notes(&b_verse[..7]), &[(16, 4)]);
    let b_drop = [
        (0, 3, 29, 1.0),
        (3, 3, 29, 0.8),
        (6, 2, 29, 0.7),
        (8, 4, 29, 0.9),
        (11, 4, 41, 0.85),
        (14, 2, 29, 0.8),
        (16, 3, 31, 1.0),
        (19, 3, 31, 0.8),
        (22, 2, 31, 0.7),
        (24, 4, 31, 0.9),
        (27, 4, 43, 0.85),
        (30, 2, 31, 0.8),
        (32, 3, 38, 1.0),
        (35, 3, 38, 0.8),
        (38, 2, 38, 0.7),
        (40, 4, 38, 0.9),
        (43, 4, 41, 0.85),
        (46, 2, 38, 0.8),
        (48, 3, 33, 1.0),
        (51, 3, 33, 0.8),
        (54, 2, 33, 0.7),
        (56, 4, 33, 0.9),
        (59, 3, 45, 0.85),
        (62, 2, 40, 0.8),
    ];
    let s_drop = b.clip(sub, bseq, "808 drop", 1, 4, notes(&b_drop), &[(20, 8), (32, 8)]);
    let s_break = b.clip(
        sub,
        bseq,
        "808 break",
        1,
        4,
        notes(&[(0, 16, 29, 0.7), (16, 16, 31, 0.7), (32, 16, 38, 0.7), (48, 16, 33, 0.7)]),
        &[(28, 4)],
    );

    // ---- music: pads from the chord builder, an arp, the lead, bells
    let music = b.group("music", 6, None);
    let (pads, cb, pins) = b.track("pads", 6, Some(music), Some((chords::CHORD_BUILDER, "chord builder")));
    for (k, v) in [("octave", 3.0), ("voicing", 3.0), ("rhythm", 0.0), ("gate", 1.0), ("vel", 0.6)] {
        b.set(cb, k, v);
    }
    b.patch(pins, PADS);
    let c_pads = b.clip(pads, cb, "chords", 6, 4, Vec::new(), &[(0, 44)]);
    b.ops.push(chords::write(cb, c_pads, chords::lay_out(&PROGRESSION, bars(4)).into_iter().collect()));

    let (arp, aseq, ains) = b.track("arp", 5, Some(music), Some((sat_modules::PIANO_ROLL, "piano roll")));
    let pluck = b.patch(ains, PLUCK);
    let tones: [[u8; 4]; 4] = [[65, 69, 72, 76], [67, 71, 74, 79], [62, 65, 69, 76], [64, 69, 71, 72]];
    let order = [0usize, 1, 2, 3, 1, 2, 3, 2, 0, 1, 2, 3, 1, 2, 3, 2];
    let arp_notes: Vec<Note> = (0..64)
        .map(|s| {
            let pitch = tones[(s / 16) as usize][order[(s % 16) as usize]];
            let note = n(s, 1, pitch, if s % 4 == 0 { 0.7 } else { 0.5 });
            rnd(note, if s % 2 == 1 { 0.75 } else { 1.0 }, 0.2, 0.3, 0.0)
        })
        .collect();
    let a_main = b.clip(arp, aseq, "arp", 5, 4, arp_notes.clone(), &[(8, 8), (20, 8), (32, 8)]);
    let a_build = b.clip(arp, aseq, "arp build", 5, 4, arp_notes, &[(16, 4)]);
    // cc lanes: the pluck opens up over each pass, wide open through the build
    b.cc(a_main, pluck[4], "cutoff", &[(0.0, 550.0, Curve::Bend(0.4)), (4.0, 2400.0, Curve::Linear)]);
    b.cc(a_build, pluck[4], "cutoff", &[(0.0, 400.0, Curve::Bend(0.6)), (4.0, 6500.0, Curve::Linear)]);
    b.cc(a_build, pluck[4], "res", &[(0.0, 0.3, Curve::Linear), (4.0, 0.7, Curve::Linear)]);

    let (lead, lseq, lins) = b.track("lead", 3, Some(music), Some((sat_modules::PIANO_ROLL, "piano roll")));
    let lead_mods = b.patch(lins, LEAD);
    let hook_a: [(i64, i64, u8); 17] = [
        (0, 3, 76),
        (4, 2, 72),
        (6, 2, 74),
        (8, 6, 76),
        (14, 2, 79),
        (16, 4, 81),
        (20, 2, 79),
        (22, 2, 76),
        (24, 8, 74),
        (32, 3, 77),
        (36, 2, 76),
        (38, 2, 74),
        (40, 6, 72),
        (46, 2, 74),
        (48, 10, 76),
        (60, 2, 72),
        (62, 2, 71),
    ];
    let hook_b: [(i64, i64, u8); 7] =
        [(32, 3, 77), (36, 2, 79), (38, 2, 81), (40, 6, 84), (46, 2, 83), (48, 4, 81), (52, 12, 76)];
    let mut hook: Vec<Note> = hook_a.iter().map(|(s, l, p)| rnd(n(*s, *l, *p, 0.8), 1.0, 0.08, 0.0, 0.0)).collect();
    hook.extend(hook_a[..9].iter().chain(&hook_b).map(|(s, l, p)| rnd(n(64 + s, *l, *p, 0.85), 1.0, 0.08, 0.0, 0.0)));
    let selected = b.clip(lead, lseq, "hook", 3, 8, hook, &[(20, 8), (32, 8)]);
    let hint: Vec<Note> = hook_a[..4].iter().map(|(s, l, p)| n(*s, *l, *p, 0.55)).collect();
    let l_hint = b.clip(lead, lseq, "hint", 3, 2, hint, &[(4, 4), (40, 4)]);
    // the lead's vibrato deepens over the hook's last bar
    b.cc(
        selected,
        lead_mods[2],
        "depth",
        &[(0.0, 0.15, Curve::Hold), (7.0, 0.15, Curve::Bend(0.5)), (8.0, 0.5, Curve::Linear)],
    );

    let (bells, eseq, eins) = b.track("bells", 4, Some(music), Some((sat_modules::PIANO_ROLL, "piano roll")));
    b.patch(eins, BELL);
    let sparkle: Vec<Note> = [(2, 81), (5, 88), (9, 84), (13, 93), (18, 86), (21, 91), (26, 88), (30, 96)]
        .iter()
        .map(|(s, p)| rnd(n(*s, 2, *p, 0.5), 0.6, 0.3, 0.9, 3.0))
        .collect();
    let e_main = b.clip(bells, eseq, "sparkle", 4, 2, sparkle, &[(4, 4), (20, 12), (32, 12)]);

    // ---- vocals: comped takes warped from 124 to 104 bpm, and sliced chops
    let vocals = b.group("vocals", 7, None);
    let (vox, _, _) = b.track("vox", 7, Some(vocals), None);
    let takes_v: Vec<Take> = (0..3)
        .map(|i| {
            let name = format!("take {}", i + 1);
            let id = pool(&mut b, 0xb0 + i as u128, &format!("vox {name}"), &takes()[i]);
            Take { audio: id, name, offset: 0 }
        })
        .collect();
    // each take flubs a different note: the comp keeps the good ones
    let mut sung_clip = AudioClip::single(takes_v[2].clone());
    sung_clip.takes = takes_v.iter().cloned().collect();
    sung_clip.comp = Vector::unit(CompSegment { start: Ticks::ZERO, take: 2 });
    let sung_clip = sung_clip.comped(Ticks::sixteenths(30), Ticks::sixteenths(47), 0, bars(4)).comped(
        Ticks::sixteenths(47),
        bars(4),
        1,
        bars(4),
    );
    let warped = AudioClip {
        fade_in: Ticks::sixteenths(1),
        fade_out: Ticks::sixteenths(2),
        warp: Some(Warp::at(124.0)),
        ..sung_clip
    };
    b.audio_clip(vox, "vox", 7, bars(8), bars(4), warped.clone());
    let alt = AudioClip { comp: Vector::unit(CompSegment { start: Ticks::ZERO, take: 0 }), ..warped.clone() };
    let alt = alt.comped(Ticks::sixteenths(16), Ticks::sixteenths(30), 2, bars(4));
    b.audio_clip(vox, "vox 2", 7, bars(12), bars(4), alt);
    b.audio_clip(vox, "vox 3", 7, bars(28), bars(4), warped);

    let (chops, cseq, cins) = b.track("chops", 7, Some(vocals), Some((sat_modules::PIANO_ROLL, "piano roll")));
    let clean = pool(&mut b, 0xb3, "vox clean", &takes()[3]);
    let chopper =
        b.module(cins, SAMPLER, (0.0, 0.0), &[("mode", 0.0), ("release", 0.05), ("vel", 0.5), ("level", -4.0)]);
    b.ops.push(Op::SetModuleAudio { module: chopper, audio: Some(clean) });
    // a slice at every sung note (24 kHz, 124 bpm, sung a touch late)
    let sixteenth = 60.0 / 124.0 / 4.0;
    let cuts: Vector<u64> = PHRASE.iter().map(|(s, _, _)| ((s * sixteenth + 0.01) * 24_000.0) as u64).collect();
    b.ops.push(Op::SetModuleSlices { module: chopper, slices: cuts });
    let sl = |k: u8| sat_engine::SLICE_BASE + k;
    let chop_notes: Vec<Note> = [
        (0, 2, 1),
        (3, 1, 1),
        (6, 2, 0),
        (10, 2, 0),
        (12, 4, 1),
        (16, 2, 3),
        (19, 1, 3),
        (22, 2, 5),
        (26, 2, 3),
        (28, 4, 2),
        (32, 2, 5),
        (35, 1, 5),
        (38, 2, 0),
        (42, 2, 6),
        (44, 4, 5),
        (48, 2, 0),
        (51, 1, 0),
        (54, 2, 1),
        (58, 2, 2),
        (60, 4, 0),
    ]
    .iter()
    .map(|(s, l, k)| rnd(n(*s, *l, sl(*k), 0.8), 1.0, 0.1, 0.25, 0.0))
    .collect();
    let c_chops = b.clip(chops, cseq, "chops", 7, 4, chop_notes, &[(28, 4), (32, 8)]);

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
    b.audio_clip(fx, "vinyl", 5, bars(0), vinyl_len, AudioClip { fade_in: bars(1), ..one(0, "vinyl") });
    b.audio_clip(fx, "vinyl", 5, bars(4), vinyl_len, AudioClip { fade_out: bars(1), ..one(0, "vinyl") });
    b.audio_clip(
        fx,
        "vinyl",
        5,
        bars(40),
        vinyl_len,
        AudioClip { fade_in: bars(1), fade_out: bars(2), ..one(0, "vinyl") },
    );
    b.audio_clip(fx, "riser", 5, bars(16), ticks_of(secs(&snd.riser)).min(bars(4)), one(1, "riser"));
    let hit = ticks_of(secs(&snd.impact));
    b.audio_clip(fx, "impact", 5, bars(20), hit, one(2, "impact"));
    b.audio_clip(fx, "impact", 5, bars(32), hit, one(2, "impact"));
    b.audio_clip(fx, "downlifter", 5, bars(28), ticks_of(secs(&snd.downlifter)), one(3, "downlifter"));
    let rev = ticks_of(secs(&snd.reverse));
    for end in [8, 32] {
        b.audio_clip(
            fx,
            "reverse crash",
            5,
            bars(end) - Ticks::sixteenths(rev.0 / Ticks::sixteenths(1).0),
            rev,
            one(4, "reverse crash"),
        );
    }

    // ---- the launcher: the same clips as scenes
    let scenes: [(&str, Vec<(TrackId, ClipId)>); 5] = [
        ("intro", vec![(pads, c_pads), (lead, l_hint), (bells, e_main)]),
        ("verse", vec![(kit, k_verse), (perc, p_verse), (sub, s_verse), (pads, c_pads), (arp, a_main)]),
        ("build", vec![(kit, k_build), (sub, s_build), (pads, c_pads), (arp, a_build)]),
        (
            "drop",
            vec![
                (kit, k_drop),
                (perc, p_drop),
                (sub, s_drop),
                (pads, c_pads),
                (arp, a_main),
                (lead, selected),
                (bells, e_main),
                (chops, c_chops),
            ],
        ),
        ("break", vec![(kit, k_end), (sub, s_break), (pads, c_pads), (bells, e_main), (chops, c_chops)]),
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
        (lead, hall, -10.0),
        (lead, echo, -8.0),
        (arp, echo, -13.0),
        (arp, hall, -14.0),
        (bells, hall, -5.0),
        (bells, echo, -8.0),
        (chops, hall, -9.0),
        (chops, echo, -11.0),
        (vox, hall, -8.0),
        (vox, echo, -13.0),
        (kit, room, -9.0),
        (kit, hall, -22.0),
        (perc, hall, -15.0),
        (fx, hall, -10.0),
    ] {
        b.ops.push(Op::AddSend { track: t, target, level_db: db, pre_fader: false });
    }
    for (t, db) in [
        (drums, -2.0),
        (kit, -1.0),
        (perc, -3.0),
        (sub, -12.0),
        (music, -2.0),
        (pads, -3.0),
        (arp, -5.0),
        (lead, -4.0),
        (bells, -4.0),
        (vocals, -2.0),
        (vox, -6.0),
        (chops, -4.0),
        (fx, -9.0),
        (hall, -6.0),
        (echo, -9.0),
        (room, -10.0),
        (doc.master, 0.0),
    ] {
        b.ops.push(Op::SetValue { target: ParamTarget::Gain(t), value: db });
    }
    b.ops.push(Op::SetValue { target: ParamTarget::Pan(arp), value: -0.15 });
    b.ops.push(Op::SetValue { target: ParamTarget::Pan(bells), value: 0.2 });

    // ---- fx
    b.fx(
        &doc,
        kit,
        &[
            (COMP, &[("thresh", -18.0), ("ratio", 3.5), ("attack", 0.008), ("release", 0.12), ("makeup", 3.0)]),
            (EQ, &[("low", 2.0), ("mid", -1.5), ("high", 2.5), ("freq", 900.0)]),
            (DRIVE, &[("drive", 4.0), ("tone", 9000.0), ("level", -2.0), ("mix", 0.4)]),
        ],
    );
    let drum_bus = b.fx(
        &doc,
        drums,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 20.0), ("res", 0.2)]),
            (COMP, &[("thresh", -12.0), ("ratio", 2.0), ("attack", 0.01), ("release", 0.2), ("makeup", 1.5)]),
        ],
    );
    b.fx(&doc, perc, &[(EQ, &[("low", -9.0), ("high", 2.0)])]);
    b.fx(&doc, sub, &[(EQ, &[("low", 1.5), ("high", -3.0)])]);
    let pad_fx = b.fx(
        &doc,
        pads,
        &[
            (CHORUS, &[("rate", 0.4), ("depth", 0.6), ("delay", 0.015), ("mix", 0.45)]),
            (FX_FILTER, &[("mode", 0.0), ("cutoff", 300.0), ("res", 0.15)]),
            (EQ, &[("low", -5.0), ("high", 1.5), ("freq", 1200.0)]),
        ],
    );
    b.fx(
        &doc,
        arp,
        &[
            (
                FILTER_DELAY,
                &[
                    ("time", 60.0 / BPM / 2.0),
                    ("feedback", 0.35),
                    ("mode", 2.0),
                    ("cutoff", 900.0),
                    ("res", 0.2),
                    ("mix", 0.22),
                ],
            ),
            (TREMOLO, &[("rate", 0.25), ("depth", 0.4), ("stereo", 1.0)]),
        ],
    );
    b.fx(
        &doc,
        lead,
        &[
            (DRIVE, &[("drive", 6.0), ("tone", 7000.0), ("level", -3.0), ("mix", 0.5)]),
            (CHORUS, &[("rate", 0.6), ("depth", 0.3), ("mix", 0.25)]),
            (EQ, &[("low", -4.0), ("high", 1.0)]),
            (sat_modules::fx::SCOPE, &[]),
            (sat_modules::fx::SPECTRUM, &[]),
        ],
    );
    b.fx(
        &doc,
        bells,
        &[(
            FILTER_DELAY,
            &[("time", 60.0 / BPM * 0.75), ("feedback", 0.5), ("mode", 1.0), ("cutoff", 2500.0), ("mix", 0.35)],
        )],
    );
    b.fx(
        &doc,
        chops,
        &[
            (EQ, &[("low", -6.0), ("high", 2.0)]),
            (sat_modules::fx::CRUSH, &[("bits", 10.0), ("rate", 16_000.0), ("mix", 0.3)]),
        ],
    );
    b.fx(
        &doc,
        vox,
        &[(EQ, &[("low", -6.0), ("high", 3.0)]), (COMP, &[("thresh", -20.0), ("ratio", 3.0), ("makeup", 3.0)])],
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
        &[(HALL, &[("size", 0.75), ("decay", 3.8), ("pre", 0.03), ("damp", 6000.0), ("mod", 0.6), ("mix", 1.0)])],
    );
    let echo_fx = b.fx(
        &doc,
        echo,
        &[
            (
                FILTER_DELAY,
                &[
                    ("time", 60.0 / BPM * 0.75),
                    ("feedback", 0.45),
                    ("mode", 1.0),
                    ("cutoff", 1500.0),
                    ("res", 0.35),
                    ("mix", 1.0),
                ],
            ),
            (UTILITY, &[("width", 1.3)]),
        ],
    );
    b.fx(&doc, room, &[(REVERB, &[("size", 0.3), ("decay", 0.8), ("pre", 0.005), ("lowcut", 200.0), ("mix", 1.0)])]);
    b.fx(
        &doc,
        doc.master,
        &[
            (EQ, &[("low", 1.0), ("high", 1.5)]),
            (COMP, &[("thresh", -14.0), ("ratio", 2.0), ("attack", 0.02), ("release", 0.25), ("makeup", 2.0)]),
            (UTILITY, &[("gain", 4.0)]),
            (LIMITER, &[("ceiling", -0.5), ("release", 0.12)]),
        ],
    );

    // ---- macros: the 808's grit, the pads' tone and swell, the lead's face
    b.macro_slot(bins, 0, "drive", &[(BASS_808, "drive", 0.0, 1.0)]);
    b.macro_slot(bins, 1, "decay", &[(BASS_808, "decay", 0.05, 0.6)]);
    b.macro_slot(bins, 2, "glide", &[(BASS_808, "glide", 0.0, 0.5)]);
    b.macro_slot(pins, 0, "tone", &[(FILTER, "cutoff", 0.3, 0.8)]);
    b.macro_slot(pins, 1, "swell", &[(ADSR, "a", 0.0, 0.6), (ADSR, "r", 0.2, 0.7)]);
    b.macro_slot(lins, 0, "tone", &[(FILTER, "cutoff", 0.3, 1.0)]);
    b.macro_slot(lins, 1, "bite", &[(FILTER, "res", 0.0, 0.8), (FILTER, "amount", 0.6, 0.8)]);
    b.macro_slot(lins, 2, "soft", &[(ADSR, "a", 0.0, 0.7)]);

    // ---- arrangement automation, with curves
    let m = |module: ModuleId, param: &str| ParamTarget::Module { module, param: param.into() };
    // the pads open up over the intro, dip in the break, close at the end
    b.lane(
        m(pad_fx[1], "cutoff"),
        &[
            (0.0, 300.0, Curve::Bend(0.55)),
            (8.0, 16_000.0, Curve::Hold),
            (28.0, 16_000.0, Curve::Bend(-0.5)),
            (29.0, 1800.0, Curve::Bend(0.5)),
            (32.0, 16_000.0, Curve::Hold),
            (40.0, 16_000.0, Curve::Bend(0.3)),
            (44.0, 250.0, Curve::Linear),
        ],
    );
    // the build thins the drums out with a rising high-pass, the drop snaps back
    b.lane(
        m(drum_bus[0], "cutoff"),
        &[
            (16.0, 20.0, Curve::Bend(0.6)),
            (19.95, 900.0, Curve::Hold),
            (20.0, 20.0, Curve::Hold),
            (39.0, 20.0, Curve::Bend(0.5)),
            (39.95, 600.0, Curve::Hold),
            (40.0, 20.0, Curve::Hold),
        ],
    );
    // the echo's band sweeps up the build and wanders through the break
    b.lane(
        m(echo_fx[0], "cutoff"),
        &[
            (0.0, 1500.0, Curve::Hold),
            (16.0, 400.0, Curve::Bend(0.5)),
            (19.95, 6000.0, Curve::Hold),
            (20.0, 1500.0, Curve::Hold),
            (28.0, 800.0, Curve::Bend(0.3)),
            (30.0, 3500.0, Curve::Bend(-0.3)),
            (32.0, 1500.0, Curve::Hold),
        ],
    );
    // dub throws: the echo feeds back hard at the end of each drop
    b.lane(
        m(echo_fx[0], "feedback"),
        &[
            (0.0, 0.45, Curve::Hold),
            (27.5, 0.88, Curve::Hold),
            (28.5, 0.45, Curve::Hold),
            (39.5, 0.92, Curve::Bend(0.4)),
            (44.0, 0.5, Curve::Linear),
        ],
    );
    // the hall blooms through the break
    b.lane(
        m(hall_fx[0], "decay"),
        &[
            (0.0, 3.8, Curve::Hold),
            (28.0, 3.8, Curve::Bend(0.4)),
            (31.0, 9.0, Curve::Hold),
            (32.0, 3.8, Curve::Hold),
            (40.0, 3.8, Curve::Bend(0.3)),
            (44.0, 8.0, Curve::Linear),
        ],
    );
    // the 808 gets dirtier in the drops
    b.lane(
        m(bass, "drive"),
        &[(8.0, 0.25, Curve::Hold), (20.0, 0.55, Curve::Hold), (28.0, 0.2, Curve::Hold), (32.0, 0.6, Curve::Hold)],
    );

    // ---- song settings: key, tempo, sections, loop over the drop
    b.ops.push(Op::SetKey { key: Key { root: 9, scale: 2 } });
    let tempo = doc.tempo_lane;
    b.ops.push(Op::SetLanePoints {
        id: tempo,
        points: Vector::unit(Breakpoint { tick: Ticks::ZERO, value: BPM, curve: Curve::Hold }),
    });
    b.ops.push(Op::SetLoop { range: LoopRange { start: bars(20), end: bars(28), enabled: true } });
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
            section("verse", 8, 8, 1),
            section("build", 16, 4, 5),
            section("drop", 20, 8, 3),
            section("break", 28, 4, 4),
            section("drop 2", 32, 8, 3),
            section("outro", 40, 4, 6),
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
