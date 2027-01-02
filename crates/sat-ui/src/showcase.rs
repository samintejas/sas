//! The showcase song, "carrier": four minutes in F minor made only from what
//! the app has built in. One short tune is heard first through a bad radio,
//! then over minor chords, then cut up over a broken beat and major ones, and
//! at last under the long tune that the lead sings in the break.

mod mothlight;

use im::{OrdMap, Vector};
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::chords::quality::{ADD9, DOM7, MAJ, MAJ7, SUS4};
use sat_modules::chords::{self, CHORD_BUILDER, Step};
use sat_modules::fx::{
    CHORUS, COMP, CRUSH, DRIVE, EQ, FILTER_DELAY, FLANGER, FX_FILTER, FX_FOLLOWER, FX_RECEIVE, FX_SEND, GATE, HALL,
    LIMITER, PHASER, REVERB, TREMOLO, UTILITY,
};
use sat_modules::instrument::{
    ADSR, ATTEN, BASS_808, BUS_RECEIVE, BUS_SEND, CV_MIX, FILTER, FM_OP, FOLD, LADDER, LFO, MATH, MIXER, NOISE,
    NOTE_SPLIT, OUTPUTS, RANDOM, SAMPLER, SHAPER, SLEW, STEPS, STRING, UNISON, VCA, VCO, VOICE_OUT, VOWEL, WAVETABLE,
};
use sat_modules::notefx::{ARP, CHANCE, GROOVE, VELOCITY};
use sat_modules::{EUCLID, PIANO_ROLL, TURING};

pub use mothlight::song as mothlight;

use crate::demo::Demo;
use crate::showcase_sounds;

/// The song's tempo in its first drop; it breathes around it.
pub const BPM: f32 = 124.0;

/// The song that SAT_SHOWCASE names ("mothlight", or anything else for
/// "carrier"), or the app's demo without it. For the examples.
pub fn picked() -> Demo {
    match std::env::var("SAT_SHOWCASE").as_deref() {
        Ok("mothlight") => mothlight(),
        Ok(_) => song(),
        Err(_) => crate::demo::demo(),
    }
}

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

    /// The same between modules of one patch or one chain of effects.
    fn route(&mut self, zone: ZoneId, from: ModuleId, out: &str, to: ModuleId, param: &str, depth: f32) {
        let id = ModRouteId::from_u128(self.fixed_id());
        let route = ModRoute::new(id, zone, PortRef::new(from, out), to, param, depth);
        self.ops.push(Op::SetModRoute { id, route: Some(route) });
    }

    /// Puts `members` on one card called `name`, with `knobs` on its face.
    fn card(&mut self, name: &str, members: &[ModuleId], knobs: &[(ModuleId, &str)]) {
        let id = GroupId::from_u128(self.fixed_id());
        let mut group = Group::new(id, name, members.iter().copied());
        group.open = true;
        group.knobs = knobs.iter().map(|(m, k)| (*m, k.to_string())).collect();
        self.ops.push(Op::SetGroup { id, group: Some(group) });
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

    /// A clip of `audio`, `len` bars long, over each (start bar, bars): an
    /// audio region plays once, so copy after copy.
    fn sound(
        &mut self,
        track: TrackId,
        name: &str,
        color: u8,
        len: i64,
        audio: AudioClip,
        at: &[(i64, i64)],
    ) -> ClipId {
        let id = ClipId::from_u128(self.fixed_id());
        self.ops.extend([
            Op::AddClip { id, track, name: name.into(), color: Color(color), length: bars(len), looped: true, seed: 1 },
            Op::SetClipAudio { clip: id, audio: Some(audio) },
        ]);
        for (start, long) in at {
            let copies: Vec<(i64, i64)> =
                (0..*long).step_by(len as usize).map(|i| (start + i, len.min(long - i))).collect();
            self.place(id, &copies);
        }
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

/// The bus the arp's highest notes are heard on by the bells, and the lowest of them.
const PEAKS: f32 = 10.0;
const PEAK: f32 = 86.0;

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
/// filter that a smooth random walk in time with the song opens and closes. It
/// tells the bells when it reaches its highest notes, and a row of steps turns
/// it round in every fourth bar.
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
        (NOTE_SPLIT, P, &[("lo1", PEAK), ("hi1", 127.0), ("outs", 1.0)]),
        (BUS_SEND, P, &[("bus", PEAKS)]),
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
        (0, "pitch", 12, "pitch"),
        (0, "gate", 12, "gate"),
        (12, "1", 13, "in"),
    ],
);

/// Bells: one fm operator strikes another and dies away before it.
const GLASS: Patch = (
    &[
        (ADSR, P, &[("a", 0.001), ("d", 0.35), ("s", 0.0), ("r", 0.3)]),
        (FM_OP, P, &[("ratio", 15.0), ("level", 0.5)]),
        (FM_OP, P, &[("ratio", 3.0), ("fm", 0.3), ("level", 0.8)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 10.0), ("level", -6.0)]),
        (ADSR, P, &[("a", 0.002), ("d", 1.3), ("s", 0.0), ("r", 1.1)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
        (BUS_RECEIVE, P, &[("bus", PEAKS)]),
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

/// Strings that are plucked: two of them, the second an octave up and nearer
/// the bridge, brighter the harder they are played.
const HARP: Patch = (
    &[
        (STRING, P, &[("decay", 3.2), ("bright", 0.55), ("pick", 0.16), ("pluck", 0.8)]),
        (STRING, P, &[("tune", 12.0), ("decay", 1.6), ("bright", 0.8), ("pick", 0.07), ("pluck", 0.7)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -9.0), ("g3", -60.0)]),
        (ATTEN, P, &[("amount", 0.9), ("offset", -0.3)]),
        (FILTER, P, &[("cutoff", 2400.0), ("res", 0.1), ("amount", 0.6), ("track", 0.4)]),
        (ADSR, P, &[("a", 0.001), ("d", 1.2), ("s", 0.5), ("r", 1.1)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 10.0), ("level", 0.0)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "pitch", 2, "pitch"),
        (0, "gate", 1, "gate"),
        (0, "gate", 2, "gate"),
        (1, "out", 3, "1"),
        (2, "out", 3, "2"),
        (0, "vel", 4, "in"),
        (3, "out", 5, "in"),
        (4, "out", 5, "cutoff"),
        (0, "pitch", 5, "pitch"),
        (0, "gate", 6, "gate"),
        (6, "env", 7, "a"),
        (0, "vel", 7, "b"),
        (5, "out", 8, "in"),
        (7, "out", 8, "cv"),
        (8, "out", 9, "in"),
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

/// The second drop's bass: detuned saws that beat against each other, folded
/// over, then spoken through two vowels by a row of steps and an lfo in time.
const REESE: Patch = (
    &[
        (SLEW, P, &[("rise", 0.03), ("fall", 0.05)]),
        (UNISON, P, &[("voices", 2.0), ("detune", 26.0), ("width", 0.0), ("level", 0.6)]),
        (VCO, P, &[("wave", 2.0), ("fine", 13.0), ("level", 0.5)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -3.0), ("g3", -60.0)]),
        (FOLD, P, &[("fold", 0.4)]),
        (
            STEPS,
            P,
            &[
                ("s1", 0.9),
                ("s2", 0.35),
                ("s3", 0.6),
                ("s4", 0.1),
                ("s5", 0.75),
                ("s6", 0.2),
                ("s7", 1.0),
                ("s8", 0.45),
                ("len", 6.0),
            ],
        ),
        (SLEW, P, &[("rise", 0.012), ("fall", 0.07)]),
        (LFO, P, &[("sync", 2.0), ("len", 4.0), ("depth", 0.25)]),
        (ADSR, P, &[("a", 0.004), ("d", 0.5), ("s", 0.7), ("r", 0.08)]),
        (CV_MIX, P, &[("g1", 0.6), ("g2", 0.4), ("g3", 0.35)]),
        (LADDER, P, &[("cutoff", 950.0), ("res", 0.34), ("amount", 0.7), ("track", 0.3), ("drive", 10.0)]),
        (VOWEL, P, &[("vowel", 0.2), ("amount", 0.7), ("sharp", 0.55)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -5.0), ("g3", -60.0)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 1.0), ("level", 4.0)]),
    ],
    &[
        (0, "pitch", 1, "in"),
        (1, "out", 2, "pitch"),
        (1, "out", 3, "pitch"),
        (2, "out", 4, "1"),
        (3, "out", 4, "2"),
        (4, "out", 5, "in"),
        (6, "out", 7, "in"),
        (0, "gate", 9, "gate"),
        (7, "out", 10, "1"),
        (8, "out", 10, "2"),
        (9, "env", 10, "3"),
        (5, "out", 11, "in"),
        (10, "out", 11, "cutoff"),
        (1, "out", 11, "pitch"),
        (11, "out", 12, "in"),
        (7, "out", 12, "vowel"),
        (11, "out", 13, "1"),
        (12, "out", 13, "2"),
        (13, "out", 14, "in"),
        (9, "env", 14, "cv"),
        (14, "out", 15, "in"),
    ],
);

/// What is under it: one 808, tuned by the notes.
const SUB: Patch = (
    &[(
        BASS_808,
        P,
        &[("level", 0.0), ("decay", 1.1), ("punch", 3.0), ("drive", 0.25), ("glide", 0.05), ("tone", 900.0)],
    )],
    &[(0, "pitch", 1, "pitch"), (0, "gate", 1, "gate"), (0, "vel", 1, "vel")],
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

/// The lead, played like a voice: stacked saws and a narrow pulse that glide
/// from note to note. A note's pressure brings in the vibrato and opens the
/// filter.
const LEAD: Patch = (
    &[
        (SLEW, P, &[("rise", 0.04), ("fall", 0.04)]),
        (LFO, P, &[("rate", 5.2), ("depth", 0.3)]),
        (ATTEN, P, &[("amount", 1.0)]),
        (CV_MIX, P, &[("g1", 1.0), ("g2", 1.0)]),
        (UNISON, P, &[("voices", 5.0), ("detune", 13.0), ("width", 0.5), ("level", 0.65)]),
        (VCO, P, &[("wave", 3.0), ("fine", -7.0), ("level", 0.35), ("pw", 0.24)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -3.0), ("g3", -60.0)]),
        (ADSR, P, &[("a", 0.015), ("d", 0.5), ("s", 0.75), ("r", 0.3)]),
        (CV_MIX, P, &[("g1", 0.6), ("g2", 0.5)]),
        (FILTER, P, &[("cutoff", 3000.0), ("res", 0.2), ("amount", 0.45), ("track", 0.6)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 1.0), ("level", -3.0)]),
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
        (1, "out", 10, "pitch"),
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

/// The chords under the tune at first: fm9, dbmaj9, bbm9, ab, eb9. The bass
/// climbs c, eb, f home.
const DARK: [Change; 5] =
    [(0, 2, deg(0, 5)), (2, 2, deg(5, 5)), (4, 2, deg(3, 5)), (6, 1, deg(2, 3)), (7, 1, deg(6, 5))];
const DARK_ROOTS: [u8; 8] = [29, 29, 25, 25, 34, 34, 36, 27];
/// The same without ninths, for thick sounds.
const DARK_BARE: [Change; 5] =
    [(0, 2, deg(0, 4)), (2, 2, deg(5, 3)), (4, 2, deg(3, 3)), (6, 1, deg(2, 3)), (7, 1, deg(6, 3))];

/// The chords that lift it: dbmaj9, eb, fm9, ab, eb. Every note of the tune
/// fits them too, and means something else.
const LIGHT: [Change; 5] =
    [(0, 2, deg(5, 5)), (2, 2, fixed(10, ADD9)), (4, 2, deg(0, 5)), (6, 1, deg(2, 5)), (7, 1, deg(6, 3))];
const LIGHT_ROOTS: [u8; 8] = [25, 25, 27, 27, 29, 29, 36, 34];
const LIGHT_BARE: [Change; 5] =
    [(0, 2, deg(5, 3)), (2, 2, deg(6, 3)), (4, 2, deg(0, 3)), (6, 1, deg(2, 3)), (7, 1, deg(6, 3))];

/// The last time round: gbmaj7, from outside the key, before home.
const LAST: [Change; 6] = [
    (0, 2, deg(5, 5)),
    (2, 2, fixed(10, ADD9)),
    (4, 1, deg(0, 5)),
    (5, 1, deg(2, 5)),
    (6, 1, fixed(1, MAJ7)),
    (7, 1, deg(6, 3)),
];
const LAST_BARE: [Change; 6] = [
    (0, 2, deg(5, 3)),
    (2, 2, deg(6, 3)),
    (4, 1, deg(0, 3)),
    (5, 1, deg(2, 3)),
    (6, 1, fixed(1, MAJ)),
    (7, 1, deg(6, 3)),
];
const LAST_ROOTS: [u8; 8] = [25, 25, 27, 27, 29, 36, 30, 27];

/// The break's way down: gbmaj7, then c with a fourth that falls to its e.
const FALL: [Change; 5] = [
    (0, 2, deg(5, 5)),
    (2, 2, fixed(10, ADD9)),
    (4, 2, fixed(1, MAJ7)),
    (6, 1, fixed(7, SUS4)),
    (7, 1, fixed(7, DOM7)),
];

/// The first build: up by step, to the c7 that wants fm.
const RISE: [Change; 5] =
    [(0, 2, deg(5, 5)), (2, 2, fixed(10, ADD9)), (4, 2, deg(3, 5)), (6, 1, fixed(7, SUS4)), (7, 1, fixed(7, DOM7))];
/// The second: to the ab7 that wants db.
const RISE_2: [Change; 4] = [(0, 1, deg(0, 4)), (1, 1, deg(4, 4)), (2, 1, deg(3, 5)), (3, 1, fixed(3, DOM7))];

/// The end: db, eb, and f major after four minutes of minor.
const HOME: [Change; 3] = [(0, 4, deg(5, 5)), (4, 4, fixed(10, ADD9)), (8, 4, fixed(0, ADD9))];

/// The tune, over eight bars: (start, length) in sixteenths, pitch. Every line
/// of it sets out from the same c.
const TUNE: [[(i64, i64, u8); 9]; 4] = [
    [(0, 3, 72), (3, 3, 75), (6, 4, 77), (10, 2, 79), (12, 4, 75), (16, 3, 72), (19, 3, 70), (22, 5, 72), (0, 0, 0)],
    [(0, 3, 72), (3, 3, 75), (6, 4, 77), (10, 2, 80), (12, 4, 79), (16, 3, 77), (19, 3, 75), (22, 5, 77), (0, 0, 0)],
    [(0, 3, 72), (3, 3, 77), (6, 4, 80), (10, 2, 82), (12, 4, 80), (16, 3, 77), (19, 3, 75), (22, 5, 77), (0, 0, 0)],
    [(0, 3, 72), (3, 3, 75), (6, 4, 80), (10, 2, 79), (12, 4, 75), (16, 3, 77), (19, 3, 79), (22, 4, 82), (26, 5, 79)],
];
/// Its last line over gbmaj7, without the g.
const TUNE_LAST: [(i64, i64, u8); 9] =
    [(0, 3, 73), (3, 3, 77), (6, 4, 80), (10, 2, 82), (12, 4, 77), (16, 3, 75), (19, 3, 79), (22, 4, 82), (26, 5, 79)];

/// The long tune the lead sings, over [`LIGHT`] and then [`FALL`] or
/// [`LAST`], sixteen bars.
const SONG: [(i64, i64, u8); 27] = [
    (0, 10, 77),
    (10, 6, 80),
    (16, 12, 84),
    (28, 4, 82),
    (32, 14, 82),
    (46, 2, 80),
    (48, 8, 79),
    (56, 8, 75),
    (64, 12, 80),
    (76, 4, 79),
    (80, 10, 77),
    (90, 6, 72),
    (96, 8, 75),
    (104, 8, 80),
    (112, 12, 79),
    (124, 4, 82),
    (128, 10, 84),
    (138, 6, 85),
    (144, 8, 84),
    (152, 8, 80),
    (160, 10, 82),
    (170, 6, 84),
    (176, 14, 87),
    (190, 2, 85),
    (192, 12, 84),
    (204, 4, 82),
    (208, 16, 80),
];
/// How it ends in the break: the fourth falls to the third of c7.
const SIGH: [(i64, i64, u8); 2] = [(224, 16, 77), (240, 14, 76)];
/// And in the last drop.
const CRY: [(i64, i64, u8); 3] = [(224, 10, 82), (234, 6, 80), (240, 14, 79)];

/// The bars where each part starts.
const GROOVE_AT: i64 = 16;
const BUILD_AT: i64 = 32;
const DROP_AT: i64 = 40;
const BREAK_AT: i64 = 56;
const BUILD_2_AT: i64 = 72;
const DROP_2_AT: i64 = 76;
const FINAL_AT: i64 = 92;
const OUTRO_AT: i64 = 108;
const END: i64 = 120;

/// The tempo along the song: it eases into the first drop, lets go in the
/// break, pulls up through the build and slows down to stop.
const TEMPO: [(f64, f32, Curve); 8] = [
    (0.0, 120.0, Curve::Linear),
    (16.0, BPM, Curve::Hold),
    (56.0, BPM, Curve::Linear),
    (60.0, 118.0, Curve::Hold),
    (72.0, 118.0, Curve::Linear),
    (76.0, 126.0, Curve::Hold),
    (108.0, 126.0, Curve::Linear),
    (120.0, 110.0, Curve::Linear),
];

/// Ticks a sound of `secs` lasts at the song's tempo, rounded up to a sixteenth.
fn ticks_of(secs: f32) -> Ticks {
    let sixteenths = (secs * BPM / 60.0 * 4.0).ceil() as i64;
    Ticks::sixteenths(sixteenths.max(1))
}

/// Seconds in a bar at the song's tempo.
pub fn bar_secs() -> f32 {
    60.0 / BPM * 4.0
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

/// `notes` as a singer would phrase them: long ones are scooped into from
/// below, then swell, and their pressure comes with the swell.
fn sung(b: &mut B, notes: &[(i64, i64, u8)]) -> Vec<Note> {
    let mut out = Vec::new();
    for (s, l, p) in notes {
        let mut note = n(*s, *l, *p, if *l >= 8 { 0.9 } else { 0.78 });
        if *l >= 8 {
            let (id, end) = (CurveId::from_u128(b.fixed_id()), *l as f64 / 16.0);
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
        out.push(note);
    }
    out
}

/// Builds the song.
pub fn song() -> Demo {
    let mut doc = Document::new(42);
    let mut b = B { ops: Vec::new(), ids: 0x1000, plays: Vec::new(), clocks: Vec::new(), lanes: Vec::new() };
    let mut sounds = sat_disk::Pool::new();
    let snd = showcase_sounds::sounds(bar_secs());
    let mut pool = |b: &mut B, id: u128, name: &str, s: &sat_disk::Sample| -> AudioId {
        let f = sounds.add_with_id(AudioId::from_u128(id), name, s.clone());
        b.ops.push(Op::AddAudio { file: f.clone() });
        f.id
    };
    let club: Vec<(&str, AudioId)> =
        snd.club.iter().enumerate().map(|(i, (name, s))| (*name, pool(&mut b, 0xa0 + i as u128, name, s))).collect();
    let drum = |name: &str| club.iter().find(|c| c.0 == name).expect("a drum").1;
    let crash = pool(&mut b, 0xbf, "crash", &showcase_sounds::hit("crash"));
    // groove, and hands that are never quite even
    let human: Chain = &[(GROOVE, &[("random", 0.06)]), (VELOCITY, &[("random", 0.18)])];

    // ---- drums
    let drums = b.group("drums", 0, None);
    let (kick, src, ins) = b.track("kick", 0, Some(drums));
    let on = b.samplers(kick, src, ins, &[(36, drum("club kick"), -1.0)]);
    let low = b.roll(&on);
    let hit = |s: i64, v: f32| n(s, 1, 36, v);
    let four = [0, 4, 8, 12].map(|s| hit(s, 1.0)).to_vec();
    let k_four = b.drawn(
        &on,
        &low,
        "four",
        0,
        1,
        four,
        &[(16, 7), (24, 7), (32, 4), (40, 7), (48, 7), (92, 7), (100, 7), (108, 7)],
    );
    let trip = [0, 4, 8, 11, 14].map(|s| hit(s, if s % 4 == 0 { 1.0 } else { 0.72 })).to_vec();
    b.drawn(&on, &low, "four, tripping", 0, 1, trip, &[(23, 1), (31, 1), (47, 1), (99, 1)]);
    // the builds run out of breath and stop two beats short
    let rush: Vec<i64> = (0..32).step_by(4).chain((32..48).step_by(2)).chain(48..56).collect();
    let rush = rush.into_iter().map(|s| hit(s, 0.9 - 0.006 * s as f32)).collect();
    let k_rush = b.drawn(&on, &low, "kick build", 0, 4, rush, &[(36, 4), (72, 4)]);
    let broken = [(0, 1.0), (10, 0.9), (16, 1.0), (19, 0.75), (26, 0.95)].map(|(s, v)| hit(s, v)).to_vec();
    let k_broken = b.drawn(&on, &low, "broken", 0, 2, broken, &[(76, 8), (88, 4)]);
    let half = [(0, 1.0), (6, 0.7), (16, 1.0), (22, 0.7), (27, 0.85)].map(|(s, v)| hit(s, v)).to_vec();
    b.drawn(&on, &low, "half time", 0, 2, half, &[(84, 4)]);

    let (kit, src, ins) = b.track("kit", 0, Some(drums));
    let on = b.samplers(
        kit,
        src,
        ins,
        &[
            (38, drum("club clap"), -5.0),
            (42, drum("tight hat"), -11.0),
            (46, drum("airy hat"), -12.0),
            (70, drum("shaker"), -13.0),
            (40, drum("club snare"), -6.0),
            (49, crash, -13.0),
        ],
    );
    let few = b.rings(src, &[(70, 16, 16, 0, 0.55, 4), (42, 16, 5, 2, 0.6, 2)], 0.0, human);
    let t_few = b.clip(&on, &few, "shaker", 0, 1, &[(8, 8), (108, 8)]);
    let some = b.rings(src, &[(38, 16, 2, 4, 0.95, 0), (42, 16, 11, 2, 0.7, 4), (70, 16, 16, 0, 0.5, 4)], 0.0, human);
    let t_some = b.clip(&on, &some, "kit, light", 0, 1, &[(16, 7), (32, 4)]);
    let all: &[(u8, u8, u8, u8, f32, u8)] =
        &[(38, 16, 2, 4, 0.95, 0), (42, 16, 11, 2, 0.75, 4), (46, 16, 4, 2, 0.85, 0), (70, 16, 16, 0, 0.6, 4)];
    let full = b.rings(src, all, 0.0, human);
    let t_full = b.clip(&on, &full, "kit", 0, 1, &[(24, 7), (40, 7), (48, 7), (92, 7), (100, 7)]);
    // (the second drop's hats run in threes against the break)
    let odd: &[(u8, u8, u8, u8, f32, u8)] =
        &[(40, 16, 2, 4, 0.9, 0), (42, 12, 7, 0, 0.95, 3), (46, 16, 2, 6, 0.85, 0), (70, 16, 16, 0, 0.6, 4)];
    let odd = b.rings(src, odd, 0.0, human);
    let t_odd = b.clip(&on, &odd, "kit, broken", 0, 3, &[(76, 7), (88, 3)]);
    let slow = b.rings(src, &[(40, 16, 1, 8, 1.0, 0), (38, 16, 1, 8, 0.8, 0), (42, 24, 15, 0, 0.6, 5)], 0.0, human);
    b.clip(&on, &slow, "kit, half time", 0, 3, &[(84, 3)]);
    let sticks = b.roll(&on);
    let roll: Vec<i64> = (0..32).step_by(4).chain((32..48).step_by(2)).chain(48..56).collect();
    let roll = roll.into_iter().map(|s| n(s, 1, 40, 0.2 + 0.7 * s as f32 / 56.0)).collect();
    let t_roll = b.drawn(&on, &sticks, "snare roll", 0, 4, roll, &[(36, 4), (72, 4)]);
    let fill = |last: &[(i64, u8, f32)]| -> Vec<Note> {
        let bar = [(2, 46, 0.8), (4, 38, 0.95), (6, 46, 0.8), (8, 42, 0.6), (10, 46, 0.7)];
        bar.iter().chain(last).map(|(s, p, v)| n(*s, 1, *p, *v)).collect()
    };
    let one = fill(&[(12, 38, 0.9), (13, 40, 0.5), (14, 40, 0.7), (15, 40, 0.9)]);
    b.drawn(&on, &sticks, "fill", 0, 1, one, &[(23, 1), (55, 1), (99, 1)]);
    let two = fill(&[(7, 40, 0.5), (10, 40, 0.7), (13, 40, 0.9), (14, 38, 0.8)]);
    b.drawn(&on, &sticks, "fill 2", 0, 1, two, &[(31, 1), (47, 1), (91, 1), (107, 1)]);
    let three = (0..12).map(|i| n(i, 1, if i % 3 == 0 { 40 } else { 42 }, 0.5 + 0.04 * i as f32)).collect();
    b.drawn(&on, &sticks, "fill in threes", 0, 1, three, &[(83, 1), (87, 1)]);

    // the crash sits on its own track so it can ring over the fills
    let (ring, src, ins) = b.track("crash", 0, Some(drums));
    let on = b.samplers(ring, src, ins, &[(49, crash, -6.0)]);
    let hand = b.roll(&on);
    let once = vec![n(0, 8, 49, 0.9)];
    b.drawn(
        &on,
        &hand,
        "crash",
        0,
        4,
        once,
        &[(16, 4), (40, 4), (48, 4), (56, 4), (76, 4), (84, 4), (92, 4), (100, 4), (108, 4)],
    );

    // small tuned sounds in loops of three beats and four, echoing in time
    let (perc, src, ins) = b.track("percussion", 2, Some(drums));
    let pads =
        [(37, drum("click"), -9.0), (60, drum("blip"), -11.0), (45, drum("fm tom"), -7.0), (62, drum("wood"), -10.0)];
    let on = b.samplers(perc, src, ins, &pads);
    let odd: &[(u8, u8, u8, u8, f32, u8)] = &[(37, 12, 5, 0, 0.7, 1), (60, 16, 3, 3, 0.55, 1), (45, 16, 3, 6, 0.75, 0)];
    let loops = b.rings(src, odd, 0.0, human);
    let p_main = b.clip(&on, &loops, "three and four", 2, 3, &[(24, 8), (40, 16), (92, 16)]);
    let thin = b.rings(src, &[(37, 12, 5, 0, 0.55, 1), (62, 20, 7, 2, 0.5, 2)], 0.0, human);
    let p_thin = b.clip(&on, &thin, "three and five", 2, 15, &[(4, 12), (60, 12), (84, 8), (108, 8)]);

    // the break: two takes, comped, following the tempo
    let (brk, _, _) = b.track("break", 0, Some(drums));
    let takes =
        [pool(&mut b, 0xb0, "break, take 1", &snd.breaks[0]), pool(&mut b, 0xb1, "break, take 2", &snd.breaks[1])];
    let drummer = |comp: &[(i64, u16)], pitch: f32| AudioClip {
        takes: takes
            .iter()
            .enumerate()
            .map(|(i, a)| Take { audio: *a, name: format!("take {}", i + 1), offset: 0 })
            .collect(),
        comp: comp.iter().map(|(s, t)| CompSegment { start: Ticks::sixteenths(*s), take: *t }).collect(),
        xfade_ms: 4.0,
        warp: Some(Warp { pitch, ..Warp::at(showcase_sounds::BREAK_BPM) }),
        ..AudioClip::single(Take { audio: takes[0], name: "take 1".into(), offset: 0 })
    };
    let straight = b.sound(brk, "break", 0, 2, drummer(&[(0, 0)], 0.0), &[(76, 6), (88, 2), (92, 6), (100, 6)]);
    b.sound(
        brk,
        "break, turning",
        0,
        2,
        drummer(&[(0, 0), (8, 1), (12, 0), (20, 1)], 0.0),
        &[(82, 2), (90, 2), (98, 2), (106, 2)],
    );
    b.sound(brk, "break, low", 0, 2, drummer(&[(0, 1)], -5.0), &[(72, 3)]);

    // ---- bass
    let low_end = b.group("low", 1, None);
    let (bass, src, ins) = b.track("bass", 1, Some(low_end));
    let bass_ins = ins;
    let bass_on = b.patch(bass, src, ins, BASS);
    let under = b.roll(&bass_on);
    let walk = [
        (2, 2, 0, 0.9),
        (6, 2, 0, 0.8),
        (10, 2, 0, 0.9),
        (14, 2, 12, 0.7),
        (18, 2, 0, 0.9),
        (22, 2, 0, 0.8),
        (26, 2, 0, 0.9),
        (30, 1, 12, 0.7),
        (31, 1, 7, 0.6),
    ];
    let b_walk = b.drawn(&bass_on, &under, "offbeats", 1, 8, line(&DARK_ROOTS, &walk), &[(16, 16)]);
    let roll = [
        (2, 1, 0, 0.95),
        (3, 1, 0, 0.7),
        (6, 2, 0, 0.95),
        (9, 1, 12, 0.65),
        (10, 1, 0, 0.95),
        (11, 1, 0, 0.7),
        (14, 2, 7, 0.85),
        (18, 1, 0, 0.95),
        (19, 1, 0, 0.7),
        (21, 1, 12, 0.6),
        (22, 2, 0, 0.95),
        (25, 1, 0, 0.7),
        (26, 1, 0, 0.95),
        (28, 1, 12, 0.7),
        (29, 1, 7, 0.65),
        (30, 2, 0, 0.9),
    ];
    let b_roll = b.drawn(&bass_on, &under, "rolling", 1, 8, line(&DARK_ROOTS, &roll), &[(40, 16)]);
    let b_last = b.drawn(&bass_on, &under, "rolling, lifted", 1, 8, line(&LIGHT_ROOTS, &roll), &[(92, 8)]);
    b.drawn(&bass_on, &under, "rolling, last", 1, 8, line(&LAST_ROOTS, &roll), &[(100, 8)]);
    let leave: Vec<Note> = (0..8)
        .flat_map(|i| {
            walk.iter()
                .filter(|w| w.0 < 16)
                .map(move |(s, l, up, v)| n(i * 16 + s, *l, (if i < 4 { 25 } else { 27 }) + *up as u8, *v))
        })
        .collect();
    b.drawn(&bass_on, &under, "offbeats, leaving", 1, 8, leave, &[(108, 7)]);
    for (clip, lo, hi) in [(b_walk, 300.0, 800.0), (b_roll, 600.0, 1700.0), (b_last, 700.0, 2000.0)] {
        b.cc(
            clip,
            bass_on.at(6),
            "cutoff",
            &[(0.0, lo, Curve::Bend(0.3)), (7.0, hi, Curve::Linear), (8.0, lo, Curve::Hold)],
        );
    }

    // the second drop's: a question from the bass, an answer from the tune
    let (reese, src, ins) = b.track("reese", 4, Some(low_end));
    let reese_ins = ins;
    let reese_on = b.patch(reese, src, ins, REESE);
    let growl = b.roll(&reese_on);
    let mid: [u8; 8] = LIGHT_ROOTS.map(|r| r + 12);
    let ask = [
        (0, 5, 0, 1.0),
        (13, 3, 0, 0.8),
        (16, 3, 0, 0.95),
        (19, 2, 12, 0.8),
        (27, 1, 0, 0.7),
        (28, 2, 7, 0.9),
        (30, 2, 12, 0.85),
    ];
    let r_ask = b.drawn(&reese_on, &growl, "asking", 4, 8, line(&mid, &ask), &[(76, 8)]);
    let long = [(0, 11, 0, 1.0), (12, 4, 12, 0.8), (16, 10, 0, 1.0), (26, 3, 7, 0.85), (29, 3, 12, 0.9)];
    let mut half = line(&mid, &long);
    half.retain(|x| x.start < bars(4));
    b.drawn(&reese_on, &growl, "half time", 4, 4, half, &[(84, 4)]);
    let mut back = line(&mid, &ask);
    back.retain(|x| x.start >= bars(4));
    back.iter_mut().for_each(|x| x.start = Ticks(x.start.0 - bars(4).0));
    b.drawn(&reese_on, &growl, "asking again", 4, 4, back, &[(88, 4)]);

    let (sub, src, ins) = b.track("sub", 1, Some(low_end));
    let sub_on = b.patch(sub, src, ins, SUB);
    let deep = b.roll(&sub_on);
    let push = [(0, 7, 0, 1.0), (10, 5, 0, 0.85), (16, 3, 0, 1.0), (19, 5, 0, 0.8), (26, 6, 0, 0.9)];
    let s_push = b.drawn(&sub_on, &deep, "under the break", 1, 8, line(&LIGHT_ROOTS, &push), &[(76, 8)]);
    let mut slow =
        line(&LIGHT_ROOTS, &[(0, 6, 0, 1.0), (6, 9, 0, 0.8), (16, 6, 0, 1.0), (22, 5, 0, 0.8), (27, 5, 0, 0.9)]);
    slow.retain(|x| x.start < bars(4));
    b.drawn(&sub_on, &deep, "half time", 1, 4, slow, &[(84, 4)]);
    let mut again = line(&LIGHT_ROOTS, &push);
    again.retain(|x| x.start >= bars(4));
    again.iter_mut().for_each(|x| x.start = Ticks(x.start.0 - bars(4).0));
    b.drawn(&sub_on, &deep, "under the break again", 1, 4, again, &[(88, 4)]);
    let roots = [25, 27, 30, 36];
    let long = roots.iter().enumerate().map(|(i, r)| n(i as i64 * 32, 30, *r, 0.42)).collect();
    let s_long = b.drawn(&sub_on, &deep, "long notes", 1, 8, long, &[(64, 8)]);

    // ---- synths
    let music = b.group("synths", 6, None);
    let (pad, src, ins) = b.track("pads", 6, Some(music));
    let pad_ins = ins;
    let on = b.patch(pad, src, ins, PADS);
    let held = [("octave", 3.0), ("voicing", 3.0), ("gate", 1.0), ("vel", 0.7), ("bass", 1.0)];
    let ids_p = b.builder(&on, &held, &[]);
    let c_dark = b.chords(&on, &ids_p, "dark", 6, &DARK, &[(0, 8), (8, 8), (16, 8), (24, 8), (40, 8), (48, 8)])[2];
    let c_light = b.chords(&on, &ids_p, "light", 6, &LIGHT, &[(56, 8), (76, 8), (84, 8), (92, 8)])[0];
    b.chords(&on, &ids_p, "falling", 6, &FALL, &[(64, 8)]);
    b.chords(&on, &ids_p, "last", 6, &LAST, &[(100, 8)]);
    let c_rise = b.chords(&on, &ids_p, "rising", 6, &RISE, &[(32, 8)])[0];
    b.chords(&on, &ids_p, "rising again", 6, &RISE_2, &[(72, 4)]);
    b.chords(&on, &ids_p, "home", 6, &HOME, &[(108, 12)]);

    // the chords again as an arp; each part has its own way with it
    let (arp, src, ins) = b.track("arp", 5, Some(music));
    let arp_ins = ins;
    let arp_on = b.patch(arp, src, ins, PULSAR);
    let close = [("octave", 4.0), ("gate", 1.0), ("vel", 0.75)];
    let wide = [("octave", 4.0), ("voicing", 1.0), ("gate", 1.0), ("vel", 0.75)];
    type Knobs = &'static [(&'static str, f32)];
    let (drift, in_time): (Knobs, Knobs) = (&[("random", 0.22)], &[]);
    let up2 = [("octaves", 2.0), ("gate", 0.45)];
    let turn = [("octaves", 2.0), ("mode", 2.0), ("gate", 0.6)];
    let up3 = [("octaves", 3.0), ("gate", 0.4)];
    let wander = b.builder(
        &arp_on,
        &close,
        &[(ARP, &turn), (CHANCE, &[("chance", 0.85)]), (GROOVE, in_time), (VELOCITY, drift)],
    );
    let skip = b.builder(&arp_on, &wide, &[(ARP, &up2), (GROOVE, in_time), (VELOCITY, drift)]);
    let run = b.builder(&arp_on, &close, &[(ARP, &up2), (GROOVE, in_time), (VELOCITY, drift)]);
    let climb = b.builder(&arp_on, &wide, &[(ARP, &up3), (GROOVE, in_time), (VELOCITY, drift)]);
    let selected = b.chords(&arp_on, &wander, "arp wanders", 5, &DARK, &[(8, 8)])[0];
    let skips = b.chords(&arp_on, &skip, "arp skips", 5, &DARK, &[(16, 8), (48, 8)]);
    let skips_2 = b.chords(&arp_on, &skip, "arp skips, lifted", 5, &LIGHT, &[(84, 8)]);
    let a_run = b.chords(&arp_on, &run, "arp runs", 5, &DARK, &[(24, 8), (40, 8)])[1];
    let a_rise = b.chords(&arp_on, &climb, "arp climbs", 5, &RISE, &[(32, 8)])[0];
    b.chords(&arp_on, &climb, "arp climbs again", 5, &RISE_2, &[(72, 4)]);
    let a_soar = b.chords(&arp_on, &climb, "arp soars", 5, &LIGHT, &[(92, 8)])[0];
    b.chords(&arp_on, &climb, "arp soars, last", 5, &LAST, &[(100, 8)]);
    let a_drift = b.chords(&arp_on, &wander, "arp drifts", 5, &FALL, &[(64, 8)])[0];
    b.chords(&arp_on, &wander, "arp leaves", 5, &HOME, &[(108, 10)]);
    for ids in [&wander, &run, &skip] {
        b.moves(&arp_on, arp_on.at(11), "out", ids[1], "mode", 0.25);
    }
    // skipping: eleven hits in sixteen steps clock it
    let hits = b.notes(src, &[(EUCLID, &[("steps", 16.0), ("hits", 11.0)])])[0];
    b.cable(hits, "gate", skip[1], "clock");
    b.clocks.extend(skips.iter().chain(&skips_2).map(|c| (*c, hits)));

    // each time the arp reaches its top a bell answers with a note of the
    // chord; in the break, without it, they ring on their own
    let (glass, src, ins) = b.track("bells", 3, Some(music));
    let on = b.patch(glass, src, ins, GLASS);
    let high = [("octave", 5.0), ("gate", 1.0), ("vel", 0.75)];
    let soft = [("random", 0.35)];
    let pick = [("rate", 2.0), ("mode", 3.0), ("octaves", 1.0), ("gate", 0.9)];
    let answer = b.builder(&on, &high, &[(ARP, &pick), (VELOCITY, &soft)]);
    b.cable(on.at(8), "out", answer[1], "clock");
    let alone =
        b.builder(&on, &high, &[(ARP, &pick), (CHANCE, &[("chance", 0.4)]), (GROOVE, in_time), (VELOCITY, &soft)]);
    let g_answer = b.chords(&on, &answer, "bells answer", 3, &DARK, &[(8, 8), (24, 8), (48, 8)])[1];
    b.chords(&on, &answer, "bells answer, lifted", 3, &LIGHT, &[(84, 8), (92, 8)]);
    b.chords(&on, &answer, "bells answer, last", 3, &LAST, &[(100, 8)]);
    let g_alone = b.chords(&on, &alone, "bells alone", 3, &FALL, &[(64, 8)])[0];
    b.chords(&on, &alone, "bells leave", 3, &HOME, &[(108, 12)]);

    // plucked strings, for the parts without drums
    let (harp, src, ins) = b.track("harp", 2, Some(music));
    let on = b.patch(harp, src, ins, HARP);
    let broken = [("octave", 3.0), ("voicing", 4.0), ("rhythm", 9.0), ("gate", 0.95), ("vel", 0.72)];
    let ids_h = b.builder(&on, &broken, &[(GROOVE, in_time), (VELOCITY, &soft)]);
    let h_light = b.chords(&on, &ids_h, "harp", 2, &LIGHT, &[(56, 8)])[0];
    b.chords(&on, &ids_h, "harp falls", 2, &FALL, &[(64, 8)]);
    b.chords(&on, &ids_h, "harp home", 2, &HOME, &[(108, 11)]);
    let strum = [("octave", 3.0), ("voicing", 4.0), ("rhythm", 5.0), ("strum", 2.0), ("gate", 0.9), ("vel", 0.7)];
    let strum = b.builder(&on, &strum, &[(VELOCITY, &soft)]);
    b.chords(&on, &strum, "harp strums", 2, &DARK_BARE, &[(24, 8)]);

    // a turing machine on f minor pentatonic that is not allowed to change:
    // one figure of its own, like a beacon
    let (spark, src, ins) = b.track("beacon", 7, Some(music));
    let spark_on = b.patch(spark, src, ins, GLASS);
    let machine = [
        ("steps", 16.0),
        ("change", 0.0),
        ("low", 72.0),
        ("range", 20.0),
        ("key", 2.0),
        ("dens", 0.3),
        ("rate", 1.0),
        ("gate", 0.6),
        ("vel", 0.6),
    ];
    let turing = b.notes(src, &[(TURING, &machine), (GROOVE, in_time), (VELOCITY, &soft)]);
    let s_main = b.clip(&spark_on, &turing, "beacon", 7, 4, &[(0, 16), (56, 8), (108, 11)]);

    // the wall: stabs in the first drop, held in the last
    let (wall, src, ins) = b.track("wall", 4, Some(music));
    let wall_ins = ins;
    let wall_on = b.patch(wall, src, ins, WALL);
    let pushy = [("octave", 4.0), ("rhythm", 6.0), ("gate", 0.6), ("vel", 0.85)];
    let stabs = b.builder(&wall_on, &pushy, &[(GROOVE, in_time)]);
    let w_stabs = b.chords(&wall_on, &stabs, "stabs", 4, &DARK_BARE, &[(40, 8), (48, 8)])[0];
    let big = [("octave", 3.0), ("voicing", 4.0), ("gate", 0.97), ("vel", 0.85)];
    let held = b.builder(&wall_on, &big, &[]);
    let w_held = b.chords(&wall_on, &held, "wall", 4, &LIGHT_BARE, &[(92, 8)])[0];
    b.chords(&wall_on, &held, "wall, last", 4, &LAST_BARE, &[(100, 8)]);
    let pump = [("octave", 4.0), ("rhythm", 3.0), ("gate", 0.55), ("vel", 0.8)];
    let pump = b.builder(&wall_on, &pump, &[(GROOVE, in_time)]);
    let rise = b.chords(&wall_on, &pump, "wall rises", 4, &RISE, &[(32, 8)])[0];
    let again = b.chords(&wall_on, &pump, "wall rises again", 4, &RISE_2, &[(72, 4)])[0];
    for (clip, len, f) in [(rise, 8.0, 3), (rise, 8.0, 4), (again, 4.0, 3), (again, 4.0, 4)] {
        b.cc(clip, wall_on.at(f), "cutoff", &[(0.0, 260.0, Curve::Bend(0.5)), (len, 6500.0, Curve::Linear)]);
    }

    // ---- the tune
    let (signal, src, ins) = b.track("signal", 7, Some(music));
    let sig_ins = ins;
    let sig_on = b.patch(signal, src, ins, SIGNAL);
    let hand = b.roll(&sig_on);
    let [l1, l2, l3, l4] = &TUNE;
    let (whole, last) = (tune(&[l1, l2, l3, l4], 0, 0.95), tune(&[l1, l2, l3, &TUNE_LAST], -12, 0.9));
    // far away at first: a line, a rest, another
    let mut far = tune(&[l1, l2, l3, l4], 0, 0.8);
    far.retain(|x| (x.start.0 / bars(2).0) % 2 == 0);
    let f_far = b.drawn(&sig_on, &hand, "signal, far", 7, 8, far, &[(0, 8)]);
    let mut near = tune(&[l1, l2, l3, l4], 0, 0.8);
    near.retain(|x| (x.start.0 / Ticks::sixteenths(1).0) % 32 < 12);
    b.drawn(&sig_on, &hand, "signal, coming", 7, 8, near, &[(24, 8)]);
    let f_whole = b.drawn(&sig_on, &hand, "signal", 7, 8, whole.clone(), &[(40, 8)]);
    // the second time some of its notes stutter, each time by chance
    let mut more = whole;
    for (at, p) in [(24, 75), (26, 72), (27, 75), (88, 80), (90, 77), (91, 80)] {
        more.push(Note { chance: 0.9, ..n(at, 1, p, 0.7) });
    }
    for at in [28, 60, 92] {
        more.push(Note { chance: 0.6, expr: Expr { pan: 0.5, pan_range: 0.5, ..Expr::NONE }, ..n(at, 1, 84, 0.55) });
    }
    b.drawn(&sig_on, &hand, "signal, again", 7, 8, more, &[(48, 8)]);
    // cut up over the break, where the bass leaves room
    let mut cut: Vec<Note> = Vec::new();
    for (i, l) in TUNE.iter().enumerate() {
        let o = i as i64 * 32;
        cut.extend(
            [(6, l[2].2), (8, l[2].2), (10, l[3].2), (12, l[4].2)]
                .map(|(s, p)| n(o + s, if s == 12 { 2 } else { 1 }, p, 0.9)),
        );
        cut.extend(
            [(22, l[7].2), (23, l[7].2), (24, l[7].2), (25, l[7].2 + 12)]
                .map(|(s, p)| n(o + s, 1, p, 0.6 + 0.1 * (s - 22) as f32)),
        );
    }
    let f_cut = b.drawn(&sig_on, &hand, "signal, cut", 7, 8, cut, &[(76, 8), (84, 8)]);
    let low = tune(&[l1, l2, l3, l4], -12, 0.9);
    let f_low = b.drawn(&sig_on, &hand, "signal, under", 7, 8, low, &[(92, 8)]);
    b.drawn(&sig_on, &hand, "signal, under, last", 7, 8, last, &[(100, 8)]);
    // and the last thing heard: it finds the major third
    let bye = [
        (0, 3, 72),
        (3, 3, 75),
        (6, 4, 77),
        (10, 2, 79),
        (12, 4, 75),
        (64, 3, 72),
        (67, 3, 77),
        (70, 4, 79),
        (74, 12, 81),
    ];
    let bye = bye.map(|(s, l, p)| n(s, l, p, 0.8)).to_vec();
    let f_bye = b.drawn(&sig_on, &hand, "signal, lost", 7, 8, bye, &[(112, 8)]);
    // the build takes its first three notes round and round, higher and higher
    let mut wind: Vec<Note> = Vec::new();
    for s in 0..56 {
        let p = [72, 75, 77][s % 3] + if s >= 32 { 12 } else { 0 };
        wind.push(n(64 + s as i64, 1, p, 0.45 + 0.008 * s as f32));
    }
    let f_wind = b.drawn(&sig_on, &hand, "signal, winding", 7, 8, wind, &[(32, 8)]);

    // ---- the lead, phrased as a singer would: long notes are scooped into
    // from below, then swell, and the vibrato comes with the swell
    let (lead, src, ins) = b.track("lead", 3, Some(music));
    let lead_ins = ins;
    let lead_on = b.patch(lead, src, ins, LEAD);
    let voice = b.notes(src, &[(PIANO_ROLL, &[(sat_modules::MORE, 1.0)])]);
    let sigh = sung(&mut b, &[&SONG[..], &SIGH[..]].concat());
    let l_song = b.drawn(&lead_on, &voice, "song", 3, 16, sigh, &[(56, 16)]);
    let cry = sung(&mut b, &[&SONG[..], &CRY[..]].concat());
    let l_cry = b.drawn(&lead_on, &voice, "song, last", 3, 16, cry, &[(92, 16)]);

    // the machine answers in the rests of the tune
    let (talk, src, ins) = b.track("machine", 1, Some(music));
    let talk_on = b.patch(talk, src, ins, TALK);
    let mouth = b.notes(src, &[(PIANO_ROLL, &[(sat_modules::MORE, 1.0)])]);
    let speak = |b: &mut B, pitches: [u8; 4]| -> Vec<Note> {
        let mut out = Vec::new();
        for (i, p) in pitches.iter().enumerate() {
            let o = i as i64 * 32;
            let words: [(i64, i64, u8, f32, f32); 4] =
                [(14, 2, *p, 0.1, 0.7), (28, 1, *p, 0.9, 0.5), (29, 1, *p, 0.3, 0.6), (30, 2, *p + 12, 0.2, 1.0)];
            for (s, l, p, from, to) in words.into_iter().skip(1 - i % 2) {
                let (id, end) = (CurveId::from_u128(b.fixed_id()), l as f64 / 16.0);
                let slide = [bp(0.0, from, Curve::Linear), bp(end, to, Curve::Linear)].into_iter().collect();
                b.ops.push(Op::SetCurves { id, curves: NoteCurves { slide, ..NoteCurves::default() } });
                let mut note = n(o + s, l, p, 0.9);
                note.expr.curves = Some(id);
                out.push(note);
            }
        }
        out
    };
    let words = speak(&mut b, [48, 49, 53, 51]);
    let m_dark = b.drawn(&talk_on, &mouth, "machine", 1, 8, words, &[(48, 8)]);
    let words = speak(&mut b, [49, 51, 53, 51]);
    b.drawn(&talk_on, &mouth, "machine, lifted", 1, 8, words, &[(76, 8), (100, 8)]);

    // ---- sounds that are only recordings
    let (fx, _, _) = b.track("transitions", 5, None);
    let sweeps = [
        pool(&mut b, 0xc1, "riser", &snd.riser),
        pool(&mut b, 0xc2, "impact", &snd.impact),
        pool(&mut b, 0xc3, "downlifter", &snd.downlifter),
        pool(&mut b, 0xc4, "reverse crash", &snd.reverse),
    ];
    let one = |i: usize, name: &str| AudioClip::single(Take { audio: sweeps[i], name: name.into(), offset: 0 });
    let secs = |s: &sat_disk::Sample| s.l.len() as f32 / s.rate;
    // (on tape, so that they arrive on the beat however the tempo bends)
    let tape = || Some(Warp { mode: WarpMode::Repitch, ..Warp::at(BPM) });
    for at in [36, 72] {
        let clip = AudioClip { warp: tape(), ..one(0, "riser") };
        b.audio_clip(fx, "riser", 5, bars(at), bars(4) - Ticks::quarters(2), clip);
    }
    for at in [16, 40, 56, 76, 92, 108] {
        b.audio_clip(fx, "impact", 5, bars(at), ticks_of(secs(&snd.impact)), one(1, "impact"));
    }
    for at in [58, 110] {
        b.audio_clip(fx, "downlifter", 5, bars(at), ticks_of(secs(&snd.downlifter)), one(2, "downlifter"));
    }
    let rev = ticks_of(secs(&snd.reverse));
    for end in [8, 16, 24, 48, 64, 92, 100] {
        let clip = AudioClip { warp: tape(), ..one(3, "reverse crash") };
        b.audio_clip(fx, "reverse crash", 5, bars(end) - rev, rev, clip);
    }

    // small things that happen once: (bar, sixteenth, what)
    let (candy, _, _) = b.track("details", 2, None);
    let small: Vec<(&str, AudioId, f32)> = snd
        .candy
        .iter()
        .enumerate()
        .map(|(i, (name, s))| (*name, pool(&mut b, 0xd0 + i as u128, name, s), secs(s)))
        .collect();
    let once = [
        (7, 0, "bell swell"),
        (15, 12, "stutter"),
        (19, 12, "bubbles"),
        (23, 12, "glitch"),
        (30, 8, "chimes"),
        (39, 8, "stutter"),
        (43, 12, "bubbles"),
        (47, 12, "glitch"),
        (51, 10, "laser"),
        (55, 8, "sub drop"),
        (63, 0, "bell swell"),
        (70, 0, "whoosh"),
        (75, 8, "stutter"),
        (79, 12, "bubbles"),
        (83, 12, "glitch"),
        (87, 8, "sub drop"),
        (91, 0, "whoosh"),
        (95, 12, "bubbles"),
        (99, 8, "chimes"),
        (103, 12, "glitch"),
        (107, 0, "bell swell"),
        (115, 8, "chimes"),
    ];
    for (bar, s, name) in once {
        let (_, id, long) = small.iter().find(|x| x.0 == name).expect("a sound");
        let take = AudioClip::single(Take { audio: *id, name: name.into(), offset: 0 });
        b.audio_clip(candy, name, 2, bars(bar) + Ticks::sixteenths(s), ticks_of(*long), take);
    }

    // the air the first signal comes through
    let (bed, _, _) = b.track("air", 6, None);
    let (crackle, wind) = (pool(&mut b, 0xe0, "crackle", &snd.vinyl), pool(&mut b, 0xe1, "wind", &snd.air));
    let bed_of = |audio: AudioId, name: &str, fade_in: i64, fade_out: i64| AudioClip {
        fade_in: bars(fade_in),
        fade_out: bars(fade_out),
        ..AudioClip::single(Take { audio, name: name.into(), offset: 0 })
    };
    for (at, i, o) in [(0, 0, 0), (4, 0, 0), (8, 0, 0), (12, 0, 4), (108, 4, 0), (112, 0, 0), (116, 0, 2)] {
        b.audio_clip(bed, "crackle", 6, bars(at), bars(4), bed_of(crackle, "crackle", i, o));
    }
    b.audio_clip(bed, "wind", 6, bars(56), bars(14), bed_of(wind, "wind", 2, 4));

    // ---- the launcher: the same regions as scenes
    let scenes: [(&str, Vec<(TrackId, ClipId)>); 8] = [
        ("signal", vec![(pad, c_dark), (signal, f_far), (spark, s_main)]),
        ("waking", vec![(kit, t_few), (perc, p_thin), (pad, c_dark), (arp, selected), (spark, s_main)]),
        (
            "groove",
            vec![
                (kick, k_four),
                (kit, t_some),
                (perc, p_main),
                (bass, b_walk),
                (pad, c_dark),
                (arp, skips[0]),
                (glass, g_answer),
            ],
        ),
        ("build", vec![(kick, k_rush), (kit, t_roll), (pad, c_rise), (arp, a_rise), (wall, rise), (signal, f_wind)]),
        (
            "drop",
            vec![
                (kick, k_four),
                (kit, t_full),
                (perc, p_main),
                (bass, b_roll),
                (pad, c_dark),
                (arp, a_run),
                (glass, g_answer),
                (wall, w_stabs),
                (signal, f_whole),
                (talk, m_dark),
            ],
        ),
        (
            "break",
            vec![
                (perc, p_thin),
                (sub, s_long),
                (pad, c_light),
                (arp, a_drift),
                (glass, g_alone),
                (harp, h_light),
                (lead, l_song),
            ],
        ),
        (
            "broken",
            vec![
                (kick, k_broken),
                (kit, t_odd),
                (brk, straight),
                (reese, r_ask),
                (sub, s_push),
                (pad, c_light),
                (signal, f_cut),
            ],
        ),
        (
            "both",
            vec![
                (kick, k_four),
                (kit, t_full),
                (perc, p_main),
                (brk, straight),
                (bass, b_last),
                (pad, c_light),
                (arp, a_soar),
                (wall, w_held),
                (signal, f_low),
                (lead, l_cry),
            ],
        ),
    ];
    for (i, (name, slots)) in scenes.into_iter().enumerate() {
        let id = SceneId::from_u128(b.fixed_id());
        b.ops.push(Op::AddScene { id, name: name.into(), index: i });
        for (track, clip) in slots {
            b.ops.push(Op::SetSlot { scene: id, track, clip: Some(clip) });
        }
    }
    // left alone, the far signal moves on by itself; the machine only now and
    // then, and it takes over mid phrase
    let follow =
        |after: FollowAfter, a: FollowAction, b: FollowAction, chance: f32| Some(Follow { after, a, b, chance });
    b.ops.push(Op::SetClipLaunch {
        clip: f_far,
        launch: ClipLaunch {
            follow: follow(FollowAfter::Loops(2), FollowAction::Next, FollowAction::None, 1.0),
            ..Default::default()
        },
    });
    b.ops.push(Op::SetClipLaunch {
        clip: m_dark,
        launch: ClipLaunch {
            mode: LaunchMode::Toggle,
            quant: Some(LaunchQuant::HalfBar),
            legato: true,
            follow: follow(FollowAfter::Bars(8), FollowAction::Stop, FollowAction::Again, 0.6),
        },
    });

    // ---- returns and sends
    let hall = b.ret("hall", 6);
    let echo = b.ret("echo", 3);
    let room = b.ret("room", 0);
    let smash = b.ret("smash", 4);
    for (t, target, db) in [
        (pad, hall, -8.0),
        (arp, hall, -17.0),
        (arp, echo, -15.0),
        (glass, hall, -7.0),
        (glass, echo, -8.0),
        (harp, hall, -9.0),
        (harp, echo, -16.0),
        (spark, hall, -6.0),
        (spark, echo, -5.0),
        (wall, hall, -13.0),
        (signal, hall, -15.0),
        (signal, echo, -16.0),
        (lead, hall, -10.0),
        (lead, echo, -11.0),
        (talk, echo, -12.0),
        (talk, room, -10.0),
        (reese, room, -22.0),
        (kit, room, -14.0),
        (kit, hall, -24.0),
        (ring, hall, -14.0),
        (perc, room, -12.0),
        (perc, echo, -16.0),
        (brk, room, -18.0),
        (candy, hall, -10.0),
        (candy, echo, -6.0),
        (fx, hall, -10.0),
        (kick, smash, -12.0),
        (kit, smash, -8.0),
        (brk, smash, -6.0),
    ] {
        b.ops.push(Op::AddSend { track: t, target, level_db: db, pre_fader: false });
    }
    // one fader for all the synths, above their group, for the builds to lean on
    let (vca, op) = Op::add_bus(TrackKind::Vca, "music", None, 99);
    b.ops.push(op);
    for t in [pad, arp, glass, harp, spark, wall, signal, lead] {
        b.ops.push(Op::SetVca { id: t, vca: Some(vca) });
    }
    let all = [
        drums, kick, kit, ring, perc, brk, low_end, bass, reese, sub, music, pad, arp, glass, harp, spark, wall,
        signal, lead, talk, fx, candy, bed, hall, echo, room, smash,
    ];
    for (track, db) in all.into_iter().zip(LEVELS) {
        b.ops.push(Op::SetValue { target: ParamTarget::Gain(track), value: db.1 });
    }
    for (t, pan) in [(glass, -0.25), (spark, 0.3), (perc, 0.12), (harp, 0.12), (ring, -0.1)] {
        b.ops.push(Op::SetValue { target: ParamTarget::Pan(t), value: pan });
    }

    // ---- fx: the kick (bus a) pushes what holds out of its way, the lead and
    // the tune (bus b) what is behind them, and the percussion (bus c) opens
    // the pads' filter
    const KICK: usize = 0;
    const TUNES: usize = 1;
    const TICKS: usize = 2;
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
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 190.0), ("res", 0.1)]),
            (DRIVE, &[("drive", 7.0), ("tone", 18_000.0), ("level", -4.0)]),
            (COMP, &[("thresh", -18.0), ("ratio", 2.5), ("attack", 0.008), ("release", 0.08), ("makeup", 2.0)]),
            (LIMITER, &[("ceiling", -6.0), ("release", 0.04)]),
        ],
    );
    b.fx(&doc, ring, &[(FX_FILTER, &[("mode", 2.0), ("cutoff", 500.0), ("res", 0.0)])]);
    let perc_fx = b.fx(
        &doc,
        perc,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 180.0), ("res", 0.1)]),
            (
                FILTER_DELAY,
                &[("sync", 1.0), ("len", 5.0), ("feedback", 0.5), ("mode", 1.0), ("cutoff", 2200.0), ("mix", 0.38)],
            ),
            (UTILITY, &[("width", 1.3)]),
        ],
    );
    b.key(&doc, perc, perc_fx[0], TICKS, None);
    let brk_fx = b.fx(
        &doc,
        brk,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 130.0), ("res", 0.1)]),
            (GATE, &[("thresh", -34.0), ("hold", 0.03), ("release", 0.09), ("range", -14.0)]),
            (EQ, &[("mid", 2.0), ("freq", 2200.0), ("high", 4.5)]),
            (COMP, &[("thresh", -24.0), ("ratio", 2.0), ("attack", 0.001), ("release", 0.07)]),
        ],
    );
    b.ducked_by(&doc, brk, brk_fx[3], KICK);
    let drum_bus = b.fx(
        &doc,
        drums,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 20.0), ("res", 0.2)]),
            (COMP, &[("thresh", -12.0), ("ratio", 2.0), ("attack", 0.02), ("release", 0.12), ("makeup", 1.0)]),
        ],
    );
    let pumped =
        |ratio: f32, release: f32| [("thresh", -30.0), ("ratio", ratio), ("attack", 0.001), ("release", release)];
    let (hard, easy, some) = (pumped(2.4, 0.13), pumped(1.7, 0.15), pumped(1.3, 0.1));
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
    let reese_fx = b.fx(
        &doc,
        reese,
        &[
            (DRIVE, &[("drive", 14.0), ("bias", 0.15), ("tone", 7000.0), ("level", -5.0), ("mix", 0.6)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 105.0), ("res", 0.1)]),
            (EQ, &[("mid", 4.0), ("freq", 1600.0), ("high", 2.0)]),
            (PHASER, &[("rate", 0.11), ("depth", 0.5), ("feedback", 0.3), ("stages", 4.0), ("mix", 0.3)]),
            (CHORUS, &[("rate", 0.3), ("depth", 0.35), ("delay", 0.009), ("mix", 0.3)]),
            (COMP, &hard),
        ],
    );
    b.ducked_by(&doc, reese, reese_fx[5], KICK);
    let sub_fx = b.fx(
        &doc,
        sub,
        &[(FX_FILTER, &[("mode", 0.0), ("cutoff", 160.0), ("res", 0.0)]), (COMP, &hard), (UTILITY, &[("width", 0.0)])],
    );
    b.ducked_by(&doc, sub, sub_fx[1], KICK);
    b.fx(&doc, low_end, &[(COMP, &[("thresh", -12.0), ("ratio", 2.0), ("attack", 0.02), ("release", 0.1)])]);
    let behind = [("thresh", -26.0), ("ratio", 1.4), ("attack", 0.008), ("release", 0.2)];
    let pad_fx = b.fx(
        &doc,
        pad,
        &[
            (CHORUS, &[("rate", 0.35), ("depth", 0.55), ("delay", 0.016), ("mix", 0.4)]),
            (FX_FILTER, &[("mode", 0.0), ("cutoff", 900.0), ("res", 0.1)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 180.0), ("res", 0.0)]),
            (EQ, &[("mid", -3.5), ("high", 1.5), ("freq", 420.0)]),
            (COMP, &hard),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, pad, pad_fx[4], KICK);
    b.ducked_by(&doc, pad, pad_fx[5], TUNES);
    let grid = b.fx_grid(&doc, pad);
    let hear = b.module(grid, FX_RECEIVE, P, &[("bus", TICKS as f32)]);
    let hands = b.module(grid, FX_FOLLOWER, P, &[("attack", 0.002), ("release", 0.18), ("gain", 14.0)]);
    b.cable(hear, "out", hands, "in");
    b.route(grid, hands, "env", pad_fx[1], "cutoff", 0.12);
    let arp_fx = b.fx(
        &doc,
        arp,
        &[
            (TREMOLO, &[("sync", 1.0), ("len", 1.0), ("wave", 2.0), ("depth", 0.9)]),
            (PHASER, &[("rate", 0.13), ("depth", 0.6), ("feedback", 0.35), ("mix", 0.35)]),
            (
                FILTER_DELAY,
                &[("sync", 1.0), ("len", 8.0), ("feedback", 0.45), ("mode", 2.0), ("cutoff", 700.0), ("mix", 0.28)],
            ),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 320.0), ("res", 0.05)]),
            (COMP, &easy),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, arp, arp_fx[4], KICK);
    b.ducked_by(&doc, arp, arp_fx[5], TUNES);
    let bells =
        |len: f32| [("sync", 1.0), ("len", len), ("feedback", 0.5), ("mode", 1.0), ("cutoff", 3000.0), ("mix", 0.35)];
    b.fx(
        &doc,
        glass,
        &[
            (CHORUS, &[("rate", 0.5), ("depth", 0.35), ("mix", 0.35)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 700.0), ("res", 0.0)]),
            (FILTER_DELAY, &bells(9.0)),
        ],
    );
    b.fx(
        &doc,
        spark,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 600.0), ("res", 0.0)]),
            (FILTER_DELAY, &bells(11.0)),
            (TREMOLO, &[("rate", 0.2), ("depth", 0.6), ("stereo", 1.0)]),
        ],
    );
    let harp_fx = b.fx(
        &doc,
        harp,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 160.0), ("res", 0.0)]),
            (EQ, &[("mid", -2.0), ("freq", 500.0), ("high", 2.0)]),
            (CHORUS, &[("rate", 0.25), ("depth", 0.3), ("mix", 0.3)]),
            (COMP, &[("thresh", -22.0), ("ratio", 2.5), ("attack", 0.012), ("release", 0.15), ("makeup", 3.0)]),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, harp, harp_fx[4], TUNES);
    let wall_fx = b.fx(
        &doc,
        wall,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 230.0), ("res", 0.05)]),
            (DRIVE, &[("drive", 6.0), ("tone", 14_000.0), ("level", -2.0), ("mix", 0.4)]),
            (EQ, &[("mid", -3.5), ("high", 1.5), ("freq", 900.0)]),
            (COMP, &hard),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, wall, wall_fx[3], KICK);
    b.ducked_by(&doc, wall, wall_fx[4], TUNES);
    let sig_fx = b.fx(
        &doc,
        signal,
        &[
            // the radio, only in the regions that are far away
            (FX_FILTER, &[("mode", 1.0), ("cutoff", 1500.0), ("res", 0.3)]),
            (CRUSH, &[("bits", 7.0), ("rate", 9000.0), ("mix", 0.5)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 170.0), ("res", 0.0)]),
            (COMP, &[("thresh", -22.0), ("ratio", 4.0), ("attack", 0.002), ("release", 0.09), ("makeup", 8.0)]),
            (EQ, &[("mid", 2.0), ("freq", 1800.0), ("high", 2.0)]),
            (
                FILTER_DELAY,
                &[("sync", 1.0), ("len", 8.0), ("feedback", 0.35), ("mode", 1.0), ("cutoff", 2400.0), ("mix", 0.22)],
            ),
            (CHORUS, &[("rate", 0.6), ("depth", 0.3), ("mix", 0.3)]),
            (COMP, &some),
            (LIMITER, &[("ceiling", -6.0), ("release", 0.05)]),
        ],
    );
    b.ducked_by(&doc, signal, sig_fx[7], KICK);
    b.key(&doc, signal, sig_fx[4], TUNES, None);
    let lead_fx = b.fx(
        &doc,
        lead,
        &[
            (DRIVE, &[("drive", 12.0), ("tone", 10_000.0), ("level", -3.0), ("mix", 0.55)]),
            (COMP, &[("thresh", -20.0), ("ratio", 3.0), ("attack", 0.01), ("release", 0.12), ("makeup", 3.0)]),
            (CHORUS, &[("rate", 0.5), ("depth", 0.3), ("mix", 0.35)]),
            (EQ, &[("low", -5.0), ("mid", 2.5), ("high", 2.0), ("freq", 2400.0)]),
            (COMP, &some),
            (sat_modules::fx::SCOPE, &[]),
            (sat_modules::fx::SPECTRUM, &[]),
        ],
    );
    b.ducked_by(&doc, lead, lead_fx[4], KICK);
    b.key(&doc, lead, lead_fx[3], TUNES, None);
    b.fx(
        &doc,
        talk,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 220.0), ("res", 0.0)]),
            (FLANGER, &[("rate", 0.2), ("depth", 0.5), ("feedback", 0.4), ("mix", 0.3)]),
            (COMP, &[("thresh", -22.0), ("ratio", 4.0), ("attack", 0.002), ("release", 0.08), ("makeup", 4.0)]),
        ],
    );
    b.fx(&doc, fx, &[(EQ, &[("low", -2.0)])]);
    b.fx(&doc, bed, &[(FX_FILTER, &[("mode", 2.0), ("cutoff", 300.0), ("res", 0.0)])]);
    let hall_fx = b.fx(
        &doc,
        hall,
        &[
            (HALL, &[("size", 0.85), ("decay", 4.5), ("pre", 0.03), ("damp", 9000.0), ("mod", 0.5), ("mix", 1.0)]),
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 450.0), ("res", 0.0)]),
            (COMP, &easy),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, hall, hall_fx[2], KICK);
    b.ducked_by(&doc, hall, hall_fx[3], TUNES);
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
        smash,
        &[
            (COMP, &[("thresh", -36.0), ("ratio", 10.0), ("attack", 0.002), ("release", 0.06), ("makeup", 14.0)]),
            (DRIVE, &[("drive", 8.0), ("tone", 8000.0), ("level", -4.0)]),
            (EQ, &[("low", 1.0), ("mid", -3.0), ("freq", 500.0), ("high", 1.0)]),
        ],
    );
    b.fx(
        &doc,
        doc.master,
        &[
            (COMP, &[("thresh", -12.0), ("ratio", 1.6), ("attack", 0.03), ("release", 0.15)]),
            (EQ, &[("low", -0.5), ("mid", -1.5), ("freq", 800.0), ("high", 2.5)]),
            (UTILITY, &[("gain", 5.0)]),
            (LIMITER, &[("ceiling", -3.0), ("release", 0.1)]),
        ],
    );

    // ---- what a card of several modules is for, and the macros (none on a
    // knob that also moves by itself below)
    let m = |module: ModuleId, param: &str| ParamTarget::Module { module, param: param.into() };
    b.card("voices", &[1, 2, 3, 4].map(|i| sig_on.at(i)), &[(sig_on.at(1), "detune"), (sig_on.at(4), "g3")]);
    b.card("growl", &[6, 7, 8, 9, 10].map(|i| reese_on.at(i)), &[(reese_on.at(6), "len"), (reese_on.at(8), "depth")]);
    b.macro_slot(pad_ins, 0, "tone", &[(FILTER, "cutoff", 0.3, 0.8)]);
    b.macro_slot(pad_ins, 1, "swell", &[(ADSR, "a", 0.0, 0.8), (ADSR, "r", 0.2, 0.8)]);
    b.macro_slot(pad_ins, 2, "choir", &[(WAVETABLE, "level", 0.0, 0.9)]);
    b.macro_slot(arp_ins, 0, "tail", &[(ADSR, "d", 0.4, 0.8), (ADSR, "r", 0.4, 0.8)]);
    b.macro_slot(bass_ins, 0, "bite", &[(LADDER, "drive", 0.0, 1.0)]);
    b.macro_slot(reese_ins, 0, "mouth", &[(VOWEL, "sharp", 0.2, 0.9)]);
    b.macro_slot(wall_ins, 0, "wide", &[(UNISON, "detune", 0.0, 0.6)]);
    b.macro_slot(sig_ins, 0, "snap", &[(LADDER, "amount", 0.5, 1.0)]);
    b.macro_slot(lead_ins, 0, "glide", &[(SLEW, "rise", 0.0, 0.7), (SLEW, "fall", 0.0, 0.7)]);

    // ---- automation along the song
    let hold = Curve::Hold;
    b.lane(
        m(pad_fx[1], "cutoff"),
        &[
            (0.0, 420.0, Curve::Bend(0.3)),
            (16.0, 2200.0, Curve::Linear),
            (32.0, 5000.0, Curve::Bend(-0.3)),
            (39.5, 700.0, hold),
            (40.0, 6000.0, hold),
            (56.0, 1400.0, Curve::Bend(0.3)),
            (72.0, 8000.0, Curve::Bend(-0.3)),
            (75.5, 700.0, hold),
            (76.0, 2600.0, hold),
            (92.0, 9000.0, hold),
            (108.0, 7000.0, Curve::Bend(-0.3)),
            (120.0, 500.0, Curve::Linear),
        ],
    );
    b.lane(
        m(arp_on.at(7), "cutoff"),
        &[
            (8.0, 380.0, Curve::Bend(0.3)),
            (16.0, 900.0, hold),
            (24.0, 800.0, Curve::Linear),
            (32.0, 1300.0, hold),
            (32.1, 500.0, Curve::Bend(0.5)),
            (40.0, 3800.0, hold),
            (40.1, 900.0, Curve::Linear),
            (48.0, 1500.0, hold),
            (56.0, 1800.0, hold),
            (64.0, 420.0, Curve::Bend(0.3)),
            (76.0, 3200.0, hold),
            (84.0, 700.0, Curve::Linear),
            (92.0, 1400.0, Curve::Linear),
            (108.0, 2400.0, Curve::Bend(-0.3)),
            (118.0, 350.0, Curve::Linear),
        ],
    );
    b.lane(
        m(arp_on.at(7), "res"),
        &[(8.0, 0.25, Curve::Linear), (40.0, 0.5, hold), (64.0, 0.3, Curve::Linear), (92.0, 0.45, hold)],
    );
    b.lane(
        m(sig_on.at(7), "cutoff"),
        &[
            (0.0, 1400.0, hold),
            (24.0, 300.0, Curve::Bend(0.4)),
            (32.0, 800.0, hold),
            (36.0, 300.0, Curve::Bend(0.5)),
            (39.5, 4000.0, hold),
            (40.0, 1700.0, Curve::Linear),
            (56.0, 3200.0, hold),
            (76.0, 2200.0, Curve::Linear),
            (92.0, 2600.0, hold),
            (112.0, 1200.0, hold),
        ],
    );
    // the lead is close and quiet in the break, and open at the end
    b.lane(
        m(lead_on.at(10), "cutoff"),
        &[
            (56.0, 1100.0, Curve::Linear),
            (64.0, 1900.0, Curve::Linear),
            (72.0, 2800.0, hold),
            (92.0, 2800.0, Curve::Bend(0.3)),
            (108.0, 5500.0, Curve::Linear),
        ],
    );
    // the builds thin the drums out with a rising high-pass, the drops snap back
    b.lane(
        m(drum_bus[0], "cutoff"),
        &[
            (0.0, 20.0, hold),
            (34.0, 20.0, Curve::Bend(0.6)),
            (39.9, 600.0, hold),
            (40.0, 20.0, hold),
            (72.0, 150.0, Curve::Bend(0.5)),
            (75.9, 900.0, hold),
            (76.0, 20.0, hold),
            (112.0, 20.0, Curve::Bend(0.4)),
            (116.0, 900.0, Curve::Linear),
        ],
    );
    b.lane(
        m(hall_fx[0], "decay"),
        &[
            (0.0, 6.0, hold),
            (16.0, 3.0, hold),
            (56.0, 5.0, Curve::Bend(0.4)),
            (72.0, 11.0, hold),
            (76.0, 2.4, hold),
            (92.0, 3.0, hold),
            (108.0, 8.0, Curve::Linear),
        ],
    );
    // the echo feeds back hard into the break and at the end
    b.lane(
        m(echo_fx[0], "feedback"),
        &[
            (0.0, 0.55, hold),
            (16.0, 0.45, hold),
            (55.0, 0.82, hold),
            (57.0, 0.55, hold),
            (76.0, 0.42, hold),
            (107.0, 0.8, Curve::Bend(0.4)),
            (118.0, 0.4, Curve::Linear),
        ],
    );
    // throws: the end of a line is sent off into the echo
    let throws = |bars: &[f64]| -> Vec<(f64, f32, Curve)> {
        let mut out = vec![(0.0, -16.0, hold)];
        for b in bars {
            out.extend([(*b, -3.0, hold), (*b + 0.3, -16.0, hold)]);
        }
        out
    };
    b.lane(
        ParamTarget::SendLevel { track: signal, target: echo },
        &throws(&[3.38, 43.38, 47.6, 51.38, 55.6, 79.5, 83.5, 91.5, 99.6, 107.6]),
    );
    // every build leans back, and for two beats before its drop all is still
    b.lane(
        ParamTarget::Gain(vca),
        &[
            (0.0, -2.0, hold),
            (24.0, -1.5, hold),
            (36.0, -1.0, Curve::Linear),
            (39.49, -3.0, hold),
            (39.5, -18.0, hold),
            (40.0, 0.0, hold),
            (56.0, -1.0, hold),
            (64.0, -2.0, hold),
            (72.0, -1.0, Curve::Linear),
            (75.49, -3.0, hold),
            (75.5, -18.0, hold),
            (76.0, 0.0, hold),
            (108.0, -1.0, hold),
            (118.0, -1.0, Curve::Bend(0.3)),
            (120.0, -10.0, Curve::Linear),
        ],
    );
    // the first groove keeps something back for the drop
    for t in [drums, low_end] {
        b.lane(ParamTarget::Gain(t), &[(0.0, -2.0, hold), (40.0, 0.0, hold), (108.0, -1.5, hold)]);
    }
    b.lane(
        ParamTarget::Gain(signal),
        &[(0.0, -6.5, hold), (16.0, -3.0, hold), (40.0, -0.5, hold), (92.0, -2.0, hold), (112.0, -5.0, hold)],
    );
    b.lane(ParamTarget::Gain(lead), &[(56.0, -6.5, Curve::Linear), (72.0, -4.5, hold), (92.0, -1.5, hold)]);
    b.lane(
        ParamTarget::Pan(spark),
        &[
            (0.0, 0.3, Curve::Linear),
            (16.0, -0.3, hold),
            (56.0, -0.4, Curve::Linear),
            (64.0, 0.4, hold),
            (108.0, 0.3, Curve::Linear),
            (119.0, -0.3, Curve::Linear),
        ],
    );

    // ---- song settings
    b.ops.push(Op::SetKey { key: Key { root: 5, scale: 2 } });
    b.ops.push(Op::SetGroove { groove: sat_modules::groove::named("mpc 16-54").expect("a groove") });
    b.ops.push(Op::SetNamedScale {
        slot: 0,
        scale: Some(NamedScale { name: "beacon".into(), key: Key { root: 5, scale: 11 } }),
    });
    let tempo = doc.tempo_lane;
    b.ops.push(Op::SetLanePoints { id: tempo, points: TEMPO.iter().map(|(x, v, c)| bp(*x, *v, *c)).collect() });
    b.ops.push(Op::SetLoop { range: LoopRange { start: bars(DROP_AT), end: bars(DROP_AT + 8), enabled: true } });
    let parts: [(&str, i64, u8); 9] = [
        ("signal", 0, 6),
        ("groove", GROOVE_AT, 1),
        ("build", BUILD_AT, 4),
        ("drop", DROP_AT, 3),
        ("song", BREAK_AT, 6),
        ("build 2", BUILD_2_AT, 4),
        ("broken", DROP_2_AT, 5),
        ("both", FINAL_AT, 3),
        ("home", OUTRO_AT, 6),
    ];
    b.sections(&parts, END);

    b.settle(&mut doc);
    // the radio is on only where the signal is far away
    let done = carry_out;
    for (clip, _, _) in b.plays.iter().filter(|p| doc.clips[&p.0].track == signal).cloned().collect::<Vec<_>>() {
        for m in [sig_fx[0], sig_fx[1]] {
            let ops = sat_modules::blocks::switch(&doc, m, clip, clip == f_far || clip == f_bye);
            done(&mut doc, ops);
        }
    }
    // the arp is chopped only at the end of the first build
    for (clip, _, _) in b.plays.iter().filter(|p| doc.clips[&p.0].track == arp).cloned().collect::<Vec<_>>() {
        let ops = sat_modules::blocks::switch(&doc, arp_fx[0], clip, false);
        done(&mut doc, ops);
    }
    done(
        &mut doc,
        vec![Op::SetBlocks { clip: a_rise, module: arp_fx[0], blocks: Vector::unit(Block::over(bars(6), bars(8))) }],
    );
    b.finish(&mut doc);
    Demo { doc, selected, sounds }
}

/// The faders, in db, in the order the tracks are listed above.
const LEVELS: [(&str, f32); 27] = [
    ("drums", 0.0),
    ("kick", -4.0),
    ("kit", 2.0),
    ("crash", -8.0),
    ("percussion", -3.0),
    ("break", -4.0),
    ("low", 0.0),
    ("bass", -2.0),
    ("reese", -3.5),
    ("sub", -1.5),
    ("synths", 0.0),
    ("pads", 1.5),
    ("arp", -1.5),
    ("bells", -7.0),
    ("harp", -3.0),
    ("beacon", -10.0),
    ("wall", 0.0),
    ("signal", -0.5),
    ("lead", -2.0),
    ("machine", -8.0),
    ("transitions", -10.0),
    ("details", -9.0),
    ("air", -18.0),
    ("hall", -5.0),
    ("echo", -8.0),
    ("room", -9.0),
    ("smash", -14.0),
];
