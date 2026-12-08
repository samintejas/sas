//! The drum rack: the instrument-grid module that turns notes into drum
//! sounds. Each note it maps is a pad playing one synthesised drum sound
//! (see `sat_dsp::drums`) with its own level, tune, decay and pan; a note
//! with no pad plays nothing. Source modules (the drum sequencer among them)
//! only make notes: which sound a note makes is decided here.
//!
//! Pads live in the module's parameters: `pad{N}` is note `N`'s sound (an
//! index into [`SOUNDS`], below 0 when unmapped) and `pad{N}.level`,
//! `pad{N}.tune`, `pad{N}.decay` and `pad{N}.pan` its mix. [`MAPPED`] marks a
//! rack whose pads are spelled out; a rack without it (saved before pads
//! existed) plays the General MIDI map on every note, as it always did, and
//! spells its pads out on the first pad edit.

use sat_doc::*;
use sat_dsp::drums::{Kind, Pad as DspPad};

use crate::instrument::DRUM_RACK;
use crate::spec::{ParamSpec, Unit, p};

/// Set to 1 once a rack's pads are spelled out in its parameters.
pub const MAPPED: &str = "pads";

/// The sounds a pad can play, by index (the order of `Kind::ALL`).
pub const SOUNDS: [&str; 9] = ["kick", "rim", "snare", "clap", "ch hat", "op hat", "tom", "cymbal", "blip"];

/// A new rack's pads: note and sound index, lowest note first.
pub const KIT: [(u8, usize); 8] = [(36, 0), (37, 1), (38, 2), (39, 3), (42, 4), (45, 6), (46, 5), (49, 7)];

/// The parts of a pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    /// Its sound.
    Sound,
    /// Level in dB.
    Level,
    /// Tuning in semitones.
    Tune,
    /// Length multiplier.
    Decay,
    /// Pan.
    Pan,
}

impl Part {
    /// The knobs of a pad row, in order.
    pub const KNOBS: [Part; 4] = [Part::Level, Part::Tune, Part::Decay, Part::Pan];

    /// The engine's parameter index for this part.
    pub fn index(self) -> u8 {
        match self {
            Part::Sound => 0,
            Part::Level => 1,
            Part::Tune => 2,
            Part::Decay => 3,
            Part::Pan => 4,
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Part::Sound => "",
            Part::Level => ".level",
            Part::Tune => ".tune",
            Part::Decay => ".decay",
            Part::Pan => ".pan",
        }
    }

    /// The spec of this part.
    pub fn spec(self) -> &'static ParamSpec {
        const SOUND: ParamSpec = p("sound", "sound", 0.0, 8.0, 0.0, Unit::Choice(&SOUNDS));
        const LEVEL: ParamSpec = p("level", "level", -60.0, 6.0, 0.0, Unit::Db);
        const TUNE: ParamSpec = p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis);
        const DECAY: ParamSpec = p("decay", "decay", 0.25, 4.0, 1.0, Unit::Percent);
        const PAN: ParamSpec = p("pan", "pan", -1.0, 1.0, 0.0, Unit::Pan);
        match self {
            Part::Sound => &SOUND,
            Part::Level => &LEVEL,
            Part::Tune => &TUNE,
            Part::Decay => &DECAY,
            Part::Pan => &PAN,
        }
    }
}

/// The parameter key of `part` of note `note`'s pad.
pub fn key(note: u8, part: Part) -> String {
    format!("pad{note}{}", part.suffix())
}

/// The note and part a parameter key names, if it is a pad's.
pub fn parse(key: &str) -> Option<(u8, Part)> {
    let rest = key.strip_prefix("pad")?;
    let (n, part) = match rest.split_once('.') {
        None => (rest, Part::Sound),
        Some((n, s)) => {
            (n, [Part::Level, Part::Tune, Part::Decay, Part::Pan].into_iter().find(|p| &p.suffix()[1..] == s)?)
        }
    };
    let note: u8 = n.parse().ok()?;
    (note < 128 && !n.is_empty()).then_some((note, part))
}

/// The spec of a pad parameter key.
pub fn spec(key: &str) -> Option<&'static ParamSpec> {
    parse(key).map(|(_, part)| part.spec())
}

/// One mapped note.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pad {
    /// The note.
    pub note: u8,
    /// Its sound, an index into [`SOUNDS`].
    pub sound: usize,
    /// Level in dB.
    pub level: f32,
    /// Tuning in semitones.
    pub tune: f32,
    /// Length multiplier.
    pub decay: f32,
    /// Pan, -1 to 1.
    pub pan: f32,
}

impl Pad {
    fn new(note: u8, sound: usize) -> Pad {
        Pad { note, sound, level: 0.0, tune: 0.0, decay: 1.0, pan: 0.0 }
    }

    /// The value of `part`.
    pub fn get(&self, part: Part) -> f32 {
        match part {
            Part::Sound => self.sound as f32,
            Part::Level => self.level,
            Part::Tune => self.tune,
            Part::Decay => self.decay,
            Part::Pan => self.pan,
        }
    }

    /// Its name: its sound's.
    pub fn name(&self) -> &'static str {
        SOUNDS[self.sound.min(SOUNDS.len() - 1)]
    }

    /// What the engine plays for it.
    pub fn dsp(&self) -> DspPad {
        DspPad {
            on: true,
            kind: Kind::from_index(self.sound as f32),
            gain: 10f32.powf(self.level / 20.0),
            tune: self.tune,
            decay: self.decay,
            pan: self.pan,
        }
    }
}

/// Is `m` a drum rack?
pub fn is_rack(m: &Module) -> bool {
    m.kind == DRUM_RACK
}

/// Are `m`'s pads spelled out (rather than the General MIDI map)?
pub fn mapped(m: &Module) -> bool {
    m.params.get(MAPPED).is_some_and(|v| *v > 0.5)
}

/// Default parameters of a new rack: its pads spelled out from [`KIT`].
pub fn default_pads() -> impl Iterator<Item = (String, f32)> {
    std::iter::once((MAPPED.to_string(), 1.0)).chain(KIT.iter().map(|(n, s)| (key(*n, Part::Sound), *s as f32)))
}

/// `m`'s pads, lowest note first. A rack with no map yet shows the default
/// kit's notes plus every other note its track's clips play, each on its
/// General MIDI sound (what it plays).
pub fn pads(doc: &Document, m: &Module) -> Vec<Pad> {
    if !mapped(m) {
        let mut notes: Vec<u8> = KIT.iter().map(|(n, _)| *n).chain(played(doc, m.grid)).collect();
        notes.sort_unstable();
        notes.dedup();
        return notes.into_iter().map(|n| Pad::new(n, Kind::of(n).index())).collect();
    }
    (0..128u8)
        .filter_map(|n| {
            let v = *m.params.get(&key(n, Part::Sound))?;
            (v >= 0.0).then(|| {
                let get = |part: Part| m.params.get(&key(n, part)).copied().unwrap_or(part.spec().default);
                Pad {
                    note: n,
                    sound: (v.round() as usize).min(SOUNDS.len() - 1),
                    level: get(Part::Level),
                    tune: get(Part::Tune),
                    decay: get(Part::Decay),
                    pan: get(Part::Pan),
                }
            })
        })
        .collect()
}

/// The pitches the clips of the track playing instrument grid `grid` use.
fn played(doc: &Document, grid: GridId) -> Vec<u8> {
    let Some(t) = doc.tracks.values().find(|t| t.instrument_grid == Some(grid)) else { return Vec::new() };
    doc.clips_on(t.id)
        .filter_map(|c| crate::editing_source(doc, c.id).map(|s| (s, c.id)))
        .flat_map(|(s, c)| crate::effective_notes(doc, s, c))
        .map(|n| n.pitch)
        .collect()
}

/// What the engine plays for every note of `m`: its pads, or the General
/// MIDI map for a rack with no map yet.
pub fn engine_map(doc: &Document, m: &Module) -> Vec<DspPad> {
    if !mapped(m) {
        return (0..128u8).map(DspPad::gm).collect();
    }
    let mut map = vec![DspPad::default(); 128];
    for p in pads(doc, m) {
        map[p.note as usize] = p.dsp();
    }
    map
}

/// The rack on the instrument grid of `track`, if any.
pub fn of_track(doc: &Document, track: TrackId) -> Option<&Module> {
    let g = doc.tracks.get(&track)?.instrument_grid?;
    doc.modules_on(g).find(|m| is_rack(m))
}

/// Ops spelling out rack `module`'s map, when it has none yet (so a pad
/// edit doesn't change what the other notes play).
pub fn spell_out(doc: &Document, module: ModuleId) -> Vec<Op> {
    doc.modules.get(&module).map_or_else(Vec::new, |m| spell(doc, m))
}

fn spell(doc: &Document, m: &Module) -> Vec<Op> {
    if mapped(m) {
        return Vec::new();
    }
    let set = |param: String, value: f32| Op::SetValue { target: ParamTarget::Module { module: m.id, param }, value };
    let mut ops = vec![set(MAPPED.into(), 1.0)];
    ops.extend(pads(doc, m).into_iter().map(|p| set(key(p.note, Part::Sound), p.sound as f32)));
    ops
}

fn set(module: ModuleId, note: u8, part: Part, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module, param: key(note, part) }, value }
}

/// Ops giving note `note` of rack `module` sound `sound`.
pub fn set_sound(doc: &Document, module: ModuleId, note: u8, sound: usize) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let mut ops = spell(doc, m);
    ops.push(set(module, note, Part::Sound, sound.min(SOUNDS.len() - 1) as f32));
    ops
}

/// Ops cycling note `note`'s sound to the next (or previous) one.
pub fn step_sound(doc: &Document, module: ModuleId, note: u8, up: bool) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let Some(p) = pads(doc, m).into_iter().find(|p| p.note == note) else { return Vec::new() };
    let n = SOUNDS.len();
    set_sound(doc, module, note, if up { (p.sound + 1) % n } else { (p.sound + n - 1) % n })
}

/// Ops moving note `from`'s pad to note `to` (when `to` is free).
pub fn move_pad(doc: &Document, module: ModuleId, from: u8, to: u8) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let pads = pads(doc, m);
    let Some(p) = pads.iter().find(|p| p.note == from).copied() else { return Vec::new() };
    if to > 127 || pads.iter().any(|q| q.note == to) {
        return Vec::new();
    }
    let mut ops = spell(doc, m);
    ops.push(set(module, from, Part::Sound, -1.0));
    for part in [Part::Sound, Part::Level, Part::Tune, Part::Decay, Part::Pan] {
        ops.push(set(module, to, part, p.get(part)));
    }
    ops
}

/// Ops mapping a new pad: the note after the highest pad (or 36), on its
/// General MIDI sound. Returns the note too.
pub fn add_pad(doc: &Document, module: ModuleId) -> Option<(u8, Vec<Op>)> {
    let m = doc.modules.get(&module)?;
    let pads = pads(doc, m);
    let note = match pads.iter().map(|p| p.note).max() {
        Some(127) => (0..128u8).find(|n| !pads.iter().any(|p| p.note == *n))?,
        Some(hi) => hi + 1,
        None => 36,
    };
    let mut ops = spell(doc, m);
    ops.push(set(module, note, Part::Sound, Kind::of(note).index() as f32));
    for part in Part::KNOBS {
        ops.push(set(module, note, part, part.spec().default));
    }
    Some((note, ops))
}

/// Ops unmapping note `note` (it plays nothing after).
pub fn remove_pad(doc: &Document, module: ModuleId, note: u8) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let mut ops = spell(doc, m);
    ops.push(set(module, note, Part::Sound, -1.0));
    ops
}

/// Does changing `target` change which notes a rack maps (so the schedule
/// must be recompiled)?
pub fn remaps(doc: &Document, target: &ParamTarget) -> bool {
    match target {
        ParamTarget::Module { module, param } => param == MAPPED && doc.modules.get(module).is_some_and(is_rack),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rack(params: &[(&str, f32)]) -> (Document, ModuleId) {
        let mut d = Document::new(1);
        let (t, op) = Op::add_track("drums", None, 0);
        let Op::AddTrack { grids, .. } = &op else { unreachable!() };
        let g = grids.instrument.unwrap();
        apply(&mut d, op).unwrap();
        let id = ModuleId::new();
        let _ = t;
        let params = params.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        let op =
            Op::AddModule { id, grid: g, kind: DRUM_RACK.into(), name: "drum rack".into(), params, pos: (0.0, 0.0) };
        apply(&mut d, op).unwrap();
        (d, id)
    }

    #[test]
    fn keys_round_trip() {
        for part in [Part::Sound, Part::Level, Part::Tune, Part::Decay, Part::Pan] {
            assert_eq!(parse(&key(60, part)), Some((60, part)));
        }
        assert_eq!(parse("pads"), None);
        assert_eq!(parse("pad200"), None);
        assert_eq!(parse("pad3.x"), None);
        assert_eq!(spec("pad36.tune").unwrap().key, "tune");
    }

    #[test]
    fn a_new_rack_maps_the_kit_and_edits_spell_out_old_racks() {
        let defaults: Vec<(String, f32)> = default_pads().collect();
        let (d, id) = rack(&defaults.iter().map(|(k, v)| (k.as_str(), *v)).collect::<Vec<_>>());
        let ps = pads(&d, &d.modules[&id]);
        assert_eq!(ps.iter().map(|p| p.note).collect::<Vec<_>>(), [36, 37, 38, 39, 42, 45, 46, 49]);
        assert_eq!(ps[4].name(), "ch hat");
        let map = engine_map(&d, &d.modules[&id]);
        assert!(map[36].on && !map[40].on, "only pads play");

        // a rack from before pads plays the General MIDI map
        let (mut d, id) = rack(&[]);
        assert!(engine_map(&d, &d.modules[&id]).iter().all(|p| p.on));
        assert_eq!(pads(&d, &d.modules[&id]).len(), KIT.len());
        // editing one pad spells the rest out first
        for op in set_sound(&d, id, 36, 2) {
            apply(&mut d, op).unwrap();
        }
        let m = &d.modules[&id];
        assert!(mapped(m));
        let ps = pads(&d, m);
        assert_eq!(ps.len(), KIT.len());
        assert_eq!((ps[0].note, ps[0].name()), (36, "snare"));
        // add, move and remove
        let (note, ops) = add_pad(&d, id).unwrap();
        assert_eq!(note, 50);
        ops.into_iter().for_each(|op| drop(apply(&mut d, op).unwrap()));
        for op in move_pad(&d, id, 50, 60) {
            apply(&mut d, op).unwrap();
        }
        for op in remove_pad(&d, id, 37) {
            apply(&mut d, op).unwrap();
        }
        let notes: Vec<u8> = pads(&d, &d.modules[&id]).iter().map(|p| p.note).collect();
        assert_eq!(notes, [36, 38, 39, 42, 45, 46, 49, 60]);
        assert!(move_pad(&d, id, 60, 36).is_empty(), "taken");
        for op in step_sound(&d, id, 60, true) {
            apply(&mut d, op).unwrap();
        }
        let p60 = pads(&d, &d.modules[&id]).into_iter().find(|p| p.note == 60).unwrap();
        assert_eq!(p60.sound, (Kind::of(50).index() + 1) % SOUNDS.len());
    }
}
