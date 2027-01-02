//! The demo song, "ember tide", and what builds it: tracks, regions, patches
//! and effects as document operations. The song itself is in [`song`].

mod song;

use im::{OrdMap, Vector};
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::chords::quality::ADD9;
use sat_modules::chords::{self, CHORD_BUILDER, Step};
use sat_modules::fx::{
    CHORUS, COMP, DRIVE, EQ, FILTER_DELAY, FLANGER, FX_FILTER, FX_RECEIVE, FX_SEND, HALL, LIMITER, PHASER, REVERB,
    TREMOLO, UTILITY,
};
use sat_modules::instrument::{
    ADSR, BASS_808, CV_MIX, FILTER, FM_OP, LADDER, LFO, MATH, MIXER, NOISE, NOTE_SPLIT, OUTPUTS, RANDOM, SAMPLER,
    SHAPER, SLEW, STEPS, UNISON, VCA, VCO, VOICE_OUT, VOWEL, WAVETABLE,
};
use sat_modules::notefx::{ARP, CHANCE, GROOVE, VELOCITY};
use sat_modules::{EUCLID, PIANO_ROLL};

pub use song::{BPM, demo};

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

/// A modular patch: modules (kind, position, parameter tweaks) and cables
/// (from module, port, to module, port). Modules count from 1; 0 is the note
/// module that plays it.
type Patch<'a> = (&'a [(&'a str, (f32, f32), &'a [(&'a str, f32)])], &'a [(usize, &'a str, usize, &'a str)]);

/// Where a track's clips go: the track, the grid its note modules sit on,
/// the modules of its instrument (from 1, as a [`Patch`] counts them) and the
/// inputs that take their signals: output of the note module, input.
struct Seat {
    track: TrackId,
    notes: ZoneId,
    mods: Vec<ModuleId>,
    entry: Vec<(String, PortRef)>,
}

impl Seat {
    /// Module `i` of the patch.
    fn at(&self, i: usize) -> ModuleId {
        self.mods[i - 1]
    }
}

struct B {
    ops: Vec<Op>,
    /// Counts the fixed ids handed out, so clips and sources keep their ids
    /// (and generators their seeds) from one run to the next.
    ids: u128,
    /// The note makers each clip plays, and the last module of their row.
    plays: Vec<(ClipId, ModuleId, ModuleId)>,
    /// What clocks a row of a clip's, and plays with it.
    clocks: Vec<(ClipId, ModuleId)>,
    /// Automation along the song, for when its regions are placed.
    lanes: Vec<(ParamTarget, Vec<Breakpoint>)>,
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
        for (w, k) in ids.windows(2).zip(chain.windows(2)) {
            for (from, to) in sat_modules::wires::links(k[0].0, k[1].0, "") {
                self.cable(w[0], from, w[1], to);
            }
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

    /// A note split with a sampler behind each output: note, sound, level. A
    /// single sampler needs no split.
    fn samplers(&mut self, track: TrackId, notes: ZoneId, grid: ZoneId, pads: &[(u8, AudioId, f32)]) -> Seat {
        let mut params: Vec<(String, f32)> = vec![(OUTPUTS.into(), pads.len() as f32)];
        for (i, (note, ..)) in pads.iter().enumerate() {
            params.extend([(format!("lo{}", i + 1), *note as f32), (format!("hi{}", i + 1), *note as f32)]);
        }
        let params: Vec<(&str, f32)> = params.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let split = (pads.len() > 1).then(|| self.module(grid, NOTE_SPLIT, (0.0, 0.0), &params));
        let mut seat = Seat { track, notes, mods: Vec::new(), entry: Vec::new() };
        for (i, (_, sound, level)) in pads.iter().enumerate() {
            let pos = (220.0 + 240.0 * (i / 2) as f32, 300.0 * (i % 2) as f32);
            let tweaks = [("mode", 1.0), ("attack", 0.0005), ("release", 0.05), ("vel", 0.8), ("level", *level)];
            let id = self.module(grid, SAMPLER, pos, &tweaks);
            self.ops.push(Op::SetModuleAudio { module: id, audio: Some(*sound) });
            match split {
                Some(split) => self.cable(split, &(i + 1).to_string(), id, "gate"),
                None => seat.entry.push(("gate".into(), PortRef::new(id, "gate"))),
            }
            seat.mods.push(id);
        }
        if let Some(split) = split {
            seat.entry.extend(["pitch", "gate"].map(|p| (p.to_string(), PortRef::new(split, p))));
        }
        seat
    }

    /// Adds a module of `kind` with `tweaks` to `grid`.
    fn module(&mut self, grid: ZoneId, kind: &str, pos: (f32, f32), tweaks: &[(&str, f32)]) -> ModuleId {
        let id = ModuleId::from_u128(self.fixed_id());
        let params = sat_modules::params_with(kind, tweaks);
        let name = sat_modules::label_of(kind).to_string();
        self.ops.push(Op::AddModule { id, grid, kind: kind.into(), name, params, pos });
        id
    }

    /// Builds `patch` on `grid`, for the note modules `track` has on `notes`.
    fn patch(&mut self, track: TrackId, notes: ZoneId, grid: ZoneId, (mods, cables): Patch) -> Seat {
        let mods = mods.iter().map(|(k, pos, t)| self.module(grid, k, *pos, t)).collect();
        let mut seat = Seat { track, notes, mods, entry: Vec::new() };
        for (a, pa, b, pb) in cables {
            match a {
                0 => seat.entry.push((pa.to_string(), PortRef::new(seat.at(*b), *pb))),
                _ => self.cable(seat.at(*a), pa, seat.at(*b), pb),
            }
        }
        seat
    }

    /// Lets output `out` of `from` move `param` of the note module `to` on
    /// `seat`'s track by up to `depth` of its knob.
    fn moves(&mut self, seat: &Seat, from: ModuleId, out: &str, to: ModuleId, param: &str, depth: f32) {
        let id = ModRouteId::from_u128(self.fixed_id());
        let route = ModRoute::new(id, seat.notes, PortRef::new(from, out), to, param, depth);
        self.ops.push(Op::SetModRoute { id, route: Some(route) });
    }

    /// A clip's own curve for `module`'s `param` through (bar in the clip, value) points.
    fn cc(&mut self, clip: ClipId, module: ModuleId, param: &str, points: &[(f64, f32, Curve)]) {
        self.ops.push(Op::SetClipEnvelope {
            clip,
            target: ParamTarget::Module { module, param: param.into() },
            points: points.iter().map(|(b, v, c)| bp(*b, *v, *c)).collect(),
        });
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
        self.ops.push(Op::Connect { id: CableId::new(), from: PortRef::new(from, out), to: PortRef::new(to, port) });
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
        on: &Seat,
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
        let last = *chain.last().expect("a note module");
        // (the first to play the track is cabled in here, the others beside it)
        let played =
            |b: &B| b.ops.iter().any(|op| matches!(op, Op::Connect { to, .. } if on.entry.iter().any(|e| e.1 == *to)));
        if !played(self) {
            self.feed(on, last);
        }
        self.plays.push((id, chain[0], last));
        self.place(id, at);
        id
    }

    /// Cables the signals of `module` into the instrument.
    fn feed(&mut self, on: &Seat, module: ModuleId) {
        let kind = self.ops.iter().find_map(|op| match op {
            Op::AddModule { id, kind, .. } if *id == module => Some(kind.clone()),
            _ => None,
        });
        let outs = sat_modules::ports(&kind.expect("module added"));
        for (out, to) in &on.entry {
            if outs.iter().any(|p| !p.input && p.key == out) {
                self.cable(module, out, to.module, &to.port);
            }
        }
    }

    /// A row of note modules that starts with a chord builder.
    fn builder(&mut self, on: &Seat, builder: &[(&str, f32)], then: Chain) -> Vec<ModuleId> {
        let chain: Vec<(&str, &[(&str, f32)])> =
            std::iter::once((CHORD_BUILDER, builder)).chain(then.iter().copied()).collect();
        self.notes(on.notes, &chain)
    }

    /// Clips of chords for the builder `ids` starts with, one for each place
    /// (see [`B::parts`]).
    fn chords(
        &mut self,
        on: &Seat,
        ids: &[ModuleId],
        name: &str,
        color: u8,
        changes: &[Change],
        at: &[(i64, i64)],
    ) -> Vec<ClipId> {
        let len = changes.iter().map(|c| c.0 + c.1).max().unwrap_or(1);
        let clips = self.parts(on, ids, name, color, len, at);
        for clip in &clips {
            let slots = changes.iter().map(|(s, l, c)| c.slot(bars(*s), bars(*l))).collect();
            self.ops.push(chords::write(ids[0], *clip, slots));
        }
        clips
    }

    /// A clip for each of `at` rather than one for them all, so what moves
    /// slowly over the song can be different in each.
    fn parts(
        &mut self,
        on: &Seat,
        ids: &[ModuleId],
        name: &str,
        color: u8,
        len: i64,
        at: &[(i64, i64)],
    ) -> Vec<ClipId> {
        at.iter()
            .enumerate()
            .map(|(i, p)| self.clip(on, ids, &format!("{name} {}", i + 1), color, len, &[*p]))
            .collect()
    }

    /// A piano roll for `on` that plays in the song's groove.
    fn roll(&mut self, on: &Seat) -> Vec<ModuleId> {
        self.notes(on.notes, &[(PIANO_ROLL, &[]), (GROOVE, &[])])
    }

    /// A clip of notes drawn on `roll`.
    #[allow(clippy::too_many_arguments)]
    fn drawn(
        &mut self,
        on: &Seat,
        roll: &[ModuleId],
        name: &str,
        color: u8,
        len_bars: i64,
        notes: Vec<Note>,
        at: &[(i64, i64)],
    ) -> ClipId {
        let clip = self.clip(on, roll, name, color, len_bars, at);
        self.ops.push(Op::WritePattern { module: roll[0], clip, notes: Vector::from(notes) });
        clip
    }

    /// Places `clip` at each (start bar, bars) of `at`, looping
    /// from its start.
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

    /// The song's sections: name, the bar it starts at and a colour; the
    /// last one ends at `end`.
    fn sections(&mut self, parts: &[(&str, i64, u8)], end: i64) {
        let ends = parts.iter().skip(1).map(|p| p.1).chain([end]);
        let sections = parts.iter().zip(ends).map(|((name, start, color), end)| sat_doc::Section {
            id: sat_doc::SectionId::from_u128(*start as u128 + 1),
            name: (*name).into(),
            start: bars(*start),
            length: bars(end - start),
            color: Color(*color),
        });
        self.ops.push(Op::SetSections { sections: sections.collect() });
    }

    /// Carries the ops out on `doc`. Of several makers on a track each then
    /// plays in its own regions.
    fn settle(&mut self, doc: &mut Document) {
        sat_modules::instrument::plug_in(doc, &mut self.ops);
        carry_out(doc, std::mem::take(&mut self.ops));
        for (clip, _, last) in &self.plays {
            let ops = sat_modules::feed_ops(doc, doc.clips[clip].track, *last);
            carry_out(doc, ops);
        }
        sat_modules::blocks::settle_in(doc);
        for (clip, first, _) in &self.plays {
            for m in sat_modules::blocks::makers(doc, doc.clips[clip].track) {
                let on = m == *first || self.clocks.contains(&(*clip, m));
                let ops = sat_modules::blocks::switch(doc, m, *clip, on);
                carry_out(doc, ops);
            }
        }
    }

    /// Tidies the patches and lays the automation along the song: the last
    /// thing to do.
    fn finish(self, doc: &mut Document) {
        crate::patch::tidy_all(doc);
        for (target, points) in self.lanes {
            let ops = crate::automation::along_song(doc, &target, &points);
            carry_out(doc, ops);
        }
    }

    /// Automation of `target` along the song through (bar, value, curve) points.
    fn lane(&mut self, target: ParamTarget, points: &[(f64, f32, Curve)]) {
        self.lanes.push((target, points.iter().map(|(b, v, c)| bp(*b, *v, *c)).collect()));
    }
}

/// Carries `ops` out on `doc`.
fn carry_out(doc: &mut Document, ops: Vec<Op>) {
    for op in ops {
        apply(doc, op).expect("the song's ops are valid");
    }
}

/// A breakpoint at `bar` (fractions allowed).
fn bp(bar: f64, value: f32, curve: Curve) -> Breakpoint {
    Breakpoint { tick: Ticks((bar * 4.0 * PPQ as f64).round() as i64), value, curve }
}

/// Note modules in a row, from where the notes start: kind and parameter tweaks.
type Chain<'a> = &'a [(&'a str, &'a [(&'a str, f32)])];

/// A chord and when it sounds: start and length in bars.
type Change = (i64, i64, Step);

/// Where a module sits before the patch is tidied.
const P: (f32, f32) = (0.0, 0.0);

/// The tune's sound: three saws over a square an octave down and a sine
/// operator an octave up, snapped shut by a ladder filter. How hard a note is
/// hit says how far the filter opens.
const SIGNAL: Patch = (
    &[
        (UNISON, P, &[("voices", 3.0), ("detune", 10.0), ("level", 0.55)]),
        (VCO, P, &[("wave", 3.0), ("tune", -12.0), ("level", 0.34), ("pw", 0.42)]),
        (FM_OP, P, &[("ratio", 8.0), ("feedback", 0.12), ("level", 0.6)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -2.0), ("g3", -6.0)]),
        (ADSR, P, &[("a", 0.001), ("d", 0.36), ("s", 0.2), ("r", 0.25)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
        (LADDER, P, &[("cutoff", 900.0), ("res", 0.3), ("amount", 0.6), ("track", 0.5), ("drive", 5.0)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 8.0), ("level", 2.0)]),
        (ADSR, P, &[("a", 0.001), ("d", 0.6), ("s", 0.4), ("r", 0.25)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "pitch", 2, "pitch"),
        (0, "pitch", 3, "pitch"),
        (0, "pitch", 7, "pitch"),
        (1, "out", 4, "1"),
        (2, "out", 4, "2"),
        (3, "out", 4, "3"),
        (0, "gate", 5, "gate"),
        (5, "env", 3, "amp"),
        (5, "env", 6, "a"),
        (0, "vel", 6, "b"),
        (4, "out", 7, "in"),
        (6, "out", 7, "cutoff"),
        (7, "out", 8, "in"),
        (0, "gate", 10, "gate"),
        (10, "env", 11, "a"),
        (0, "vel", 11, "b"),
        (11, "out", 8, "cv"),
        (8, "out", 9, "in"),
    ],
);

/// Pads: wide saws with a choir-like wavetable that slowly changes its vowel,
/// each side through a filter that breathes, drifting a little in pitch.
const PADS: Patch = (
    &[
        (LFO, P, &[("rate", 0.27), ("depth", 0.05)]),
        (CV_MIX, P, &[("g1", 1.0), ("g2", 1.0)]),
        (UNISON, P, &[("voices", 5.0), ("detune", 17.0), ("level", 0.55)]),
        (LFO, P, &[("depth", 0.5), ("sync", 2.0), ("len", 17.0)]),
        (WAVETABLE, P, &[("table", 2.0), ("pos", 0.35), ("voices", 2.0), ("detune", 9.0), ("level", 0.45)]),
        (ADSR, P, &[("a", 0.7), ("d", 2.0), ("s", 0.8), ("r", 2.2)]),
        (CV_MIX, P, &[("g1", 0.6), ("g2", 0.35)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -2.0), ("g3", -60.0)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -2.0), ("g3", -60.0)]),
        (FILTER, P, &[("cutoff", 1100.0), ("res", 0.12), ("amount", 0.4), ("track", 0.35)]),
        (FILTER, P, &[("cutoff", 1250.0), ("res", 0.12), ("amount", 0.4), ("track", 0.35)]),
        (VCA, P, &[]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 12.0), ("level", -12.0)]),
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
        (0, "pitch", 10, "pitch"),
        (0, "pitch", 11, "pitch"),
    ],
);

/// The arp: a saw and a narrow pulse an octave up, plucked through a ladder
/// filter that a smooth random walk in time with the song opens and closes. A
/// row of steps turns it round in every fourth bar.
const PULSAR: Patch = (
    &[
        (VCO, P, &[("wave", 2.0), ("level", 0.55)]),
        (VCO, P, &[("wave", 3.0), ("tune", 12.0), ("fine", 6.0), ("level", 0.3), ("pw", 0.28)]),
        (MIXER, P, &[("g1", 0.0), ("g2", 0.0), ("g3", -60.0)]),
        (RANDOM, P, &[("depth", 1.0), ("sync", 2.0), ("len", 12.0)]),
        (ADSR, P, &[("a", 0.001), ("d", 0.22), ("s", 0.06), ("r", 0.2)]),
        (CV_MIX, P, &[("g1", 1.0), ("g2", 0.22)]),
        (LADDER, P, &[("cutoff", 700.0), ("res", 0.42), ("amount", 0.55), ("track", 0.5), ("drive", 4.0)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 8.0), ("level", 4.0)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
        (STEPS, P, &[("s4", 1.0), ("s8", 1.0), ("len", 14.0)]),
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
        (0, "pitch", 7, "pitch"),
    ],
);

/// The bass: a saw and a square over a pure sine, driven into a ladder filter
/// that snaps shut, gliding between notes that touch.
const BASS: Patch = (
    &[
        (SLEW, P, &[("rise", 0.018), ("fall", 0.018)]),
        (VCO, P, &[("wave", 2.0), ("tune", 12.0), ("level", 0.5)]),
        (VCO, P, &[("wave", 3.0), ("fine", 5.0), ("level", 0.3), ("pw", 0.4)]),
        (VCO, P, &[("wave", 0.0), ("level", 0.9)]),
        (MIXER, P, &[("g1", 0.0), ("g2", 0.0), ("g3", -60.0)]),
        (LADDER, P, &[("cutoff", 420.0), ("res", 0.3), ("amount", 0.5), ("track", 0.4), ("drive", 9.0)]),
        (MIXER, P, &[("g1", 5.5), ("g2", -2.5), ("g3", -60.0)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 1.0), ("level", -4.0)]),
        (ADSR, P, &[("a", 0.002), ("d", 0.2), ("s", 0.2), ("r", 0.06)]),
        (ADSR, P, &[("a", 0.003), ("d", 0.3), ("s", 0.8), ("r", 0.05)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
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
        (1, "out", 6, "pitch"),
    ],
);

/// The wall of chords: seven saws to a note, spread from side to side.
const WALL: Patch = (
    &[
        (UNISON, P, &[("voices", 7.0), ("detune", 24.0), ("level", 0.6)]),
        (ADSR, P, &[("a", 0.004), ("d", 0.5), ("s", 0.8), ("r", 0.22)]),
        (FILTER, P, &[("cutoff", 4200.0), ("res", 0.15), ("amount", 0.3), ("track", 0.3)]),
        (FILTER, P, &[("cutoff", 4200.0), ("res", 0.15), ("amount", 0.3), ("track", 0.3)]),
        (VCA, P, &[]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 10.0), ("level", -4.0)]),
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
        (0, "pitch", 3, "pitch"),
        (0, "pitch", 4, "pitch"),
    ],
);

/// A machine that talks: a narrow saw through a mouth. Where a note's slide is
/// says which vowel it speaks.
const TALK: Patch = (
    &[
        (SLEW, P, &[("rise", 0.02), ("fall", 0.03)]),
        (UNISON, P, &[("voices", 3.0), ("detune", 7.0), ("width", 0.0), ("level", 0.7)]),
        (NOISE, P, &[("level", 0.05)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -6.0), ("g3", -60.0)]),
        (VOWEL, P, &[("amount", 1.0), ("sharp", 0.7)]),
        (SHAPER, P, &[("amount", 0.3)]),
        (ADSR, P, &[("a", 0.006), ("d", 0.2), ("s", 0.8), ("r", 0.06)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 1.0), ("level", 0.0)]),
    ],
    &[
        (0, "pitch", 1, "in"),
        (1, "out", 2, "pitch"),
        (2, "out", 4, "1"),
        (3, "out", 4, "2"),
        (4, "out", 5, "in"),
        (0, "slide", 5, "vowel"),
        (5, "out", 6, "in"),
        (0, "gate", 7, "gate"),
        (6, "out", 8, "in"),
        (7, "env", 8, "cv"),
        (8, "out", 9, "in"),
    ],
);

const fn deg(d: u8, size: u8) -> Step {
    Step::Degree(d, size)
}

const fn fixed(above: u8, quality: u8) -> Step {
    Step::Fixed(above, quality)
}

/// The lines of the tune as notes, `up` semitones higher, as hard as `vel`.
fn tune(lines: &[&[(i64, i64, u8); 9]], up: i8, vel: f32) -> Vec<Note> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        for (k, (s, l, p)) in line.iter().filter(|x| x.1 > 0).enumerate() {
            // the long notes lean, the last one lets go
            let lean = [0.9, 0.75, 1.0, 0.7, 0.85, 0.8, 0.7, 0.95, 0.8][k];
            out.push(n(i as i64 * 32 + s, *l, (*p as i8 + up) as u8, vel * lean));
        }
    }
    out
}

/// A bass line: for each two bars the notes of `riff` (sixteenth, length,
/// semitones above the root, strength), on that bar's root.
fn line(roots: &[u8; 8], riff: &[(i64, i64, i8, f32)]) -> Vec<Note> {
    (0..4)
        .flat_map(|two| {
            riff.iter().map(move |(s, l, up, v)| {
                let root = roots[(two * 2 + s / 16) as usize];
                n(two * 32 + s, *l, (root as i8 + up) as u8, *v)
            })
        })
        .collect()
}

/// The demo project and the clip that starts selected.
pub struct Demo {
    /// The document.
    pub doc: Document,
    /// The clip shown in the bottom panel.
    pub selected: ClipId,
    /// The sounds its samplers play (made in code, or recordings that come with the app).
    pub sounds: sat_disk::Pool,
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
