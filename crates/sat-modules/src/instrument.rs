//! Instrument-grid modules: a voice patch (oscillators, noise, mixer,
//! filter, envelope, vca, lfo, voice out, wavetable, unison, fm and string
//! oscillators, plus audio shapers and control
//! utilities: ring mod, folder, cv mix, attenuverter, quantizer, sample and
//! hold, slew, random, comparator, logic, clock divider) that every voice runs, a drum
//! rack that maps each note to a drum sound (see [`crate::rack`]), an 808 bass, or a sampler that plays a
//! sound from the audio pool repitched by note.
//!
//! Parameter order here is the order the engine reads them in.

use crate::spec::{FX_SYNCS, ParamSpec, SYNCS, Unit, len, p, sync};
use crate::{PortKind, PortSpec};

/// Oscillator.
pub const VCO: &str = "vco";
/// Noise source.
pub const NOISE: &str = "noise";
/// Three-input audio mixer.
pub const MIXER: &str = "mixer";
/// State-variable filter.
pub const FILTER: &str = "filter";
/// ADSR envelope.
pub const ADSR: &str = "adsr";
/// Voltage-controlled amplifier.
pub const VCA: &str = "vca";
/// Low-frequency oscillator.
pub const LFO: &str = "lfo";
/// Voice out: where each voice's audio leaves the patch.
pub const VOICE_OUT: &str = "voice_out";
/// Sends a control signal (voices summed) to a bus every track can hear.
pub const BUS_SEND: &str = "bus_send";
/// Hears a bus, a block late, as a control signal.
pub const BUS_RECEIVE: &str = "bus_receive";
/// The drum rack: each note it maps plays a drum sound (see [`crate::rack`]).
pub const DRUM_RACK: &str = "drum_rack";
/// A self-contained 808 bass: punchy sine, long tail, glide, drive.
pub const BASS_808: &str = "bass_808";
/// A modelled guitar: strings picked, slid and bent, heard through a pickup
/// or a wooden body.
pub const GUITAR: &str = "guitar";
/// A self-contained sampler: plays its module's sound (see `Module::audio`).
pub const SAMPLER: &str = "sampler";
/// A multisampler: an instrument recorded note by note (see `Module::map`).
pub const MULTI: &str = "multi_sampler";
/// A hosted plugin instrument: `level` and seven knobs that turn plugin
/// parameters, as the plugin effect's do (see [`crate::fx::PLUGIN`]).
pub const PLUGIN_SYNTH: &str = "plugin_synth";
/// Control-voltage mixer: adds up to three signals (an adder).
pub const CV_MIX: &str = "cv_mix";
/// Attenuverter: scales, inverts and offsets a signal.
pub const ATTEN: &str = "atten";
/// Pitch quantizer: snaps a pitch to a scale.
pub const QUANTIZE: &str = "quantize";
/// Sample and hold.
pub const SAMPLE_HOLD: &str = "sample_hold";
/// Slew limiter (glide, lag).
pub const SLEW: &str = "slew";
/// Stepped and smooth random.
pub const RANDOM: &str = "random";
/// Comparator.
pub const COMPARE: &str = "compare";
/// Gate logic: and, or, xor.
pub const LOGIC: &str = "logic";
/// The song's clock: a pulse every length, a ramp through it, a pulse at
/// each bar, and whether the song plays.
pub const CLOCK: &str = "clock";
/// Clock divider.
pub const CLOCK_DIV: &str = "clock_div";
/// A ladder filter.
pub const LADDER: &str = "ladder";
/// A filter that sings vowels.
pub const VOWEL: &str = "vowel";
/// A wave shaper.
pub const SHAPER: &str = "shaper";
/// Splits a sound into three bands.
pub const BANDS: &str = "bands";
/// A drawn curve.
pub const CURVE: &str = "curve";
/// Math on two signals.
pub const MATH: &str = "math";
/// Up to eight values, a step at a time.
pub const STEPS: &str = "steps";
/// Reshapes a phase.
pub const PHASE: &str = "phase";
/// Picks one of two signals, with a fade.
pub const SWITCH: &str = "switch";
/// Turns a gate into another: one length, later, a run, or on the clock.
pub const PULSE: &str = "pulse";
/// Counts a clock's pulses in steps.
pub const COUNT: &str = "step_count";
/// Remembers a gate until another.
pub const LATCH: &str = "latch";
/// Lets some gates through, at random.
pub const CHANCE_GATE: &str = "chance_gate";
/// Turns a sound's level into a signal.
pub const FOLLOWER: &str = "follower";
/// Ring modulator.
pub const RING: &str = "ring";
/// Wavefolder.
pub const FOLD: &str = "fold";
/// Voice spread: offsets a signal by each voice's place in the chord,
/// from -amount on the lowest voice to +amount on the highest.
pub const SPREAD: &str = "spread";
/// Wavetable oscillator: morphs through the cycles of a built-in table or
/// of a WAV file (its module's sound), alone or as a unison stack.
pub const WAVETABLE: &str = "wavetable";
/// The wavetable oscillator's parameter that picks its table (its last
/// choice, [`OWN_TABLE`], is the module's own sound).
pub const TABLE: &str = "table";
/// [`TABLE`]'s value for the module's own sound.
pub const OWN_TABLE: usize = sat_dsp::osc::TABLES.len() - 1;
/// Granular oscillator: a cloud of short pieces of the module's sound.
pub const GRANULAR: &str = "granular";
/// Unison oscillator: a stack of detuned basic shapes in stereo.
pub const UNISON: &str = "unison";
/// Fm operator: a sine at a ratio of the pitch, with feedback.
pub const FM_OP: &str = "fm_op";
/// Plucked string, or a tuned resonator for whatever is cabled in.
pub const STRING: &str = "string";
/// Splits notes by key: a pitch and a gate in, [`SPLIT_OUTS`] gates out,
/// each high with the gate while the pitch is in its own range (parameters
/// `lo1`/`hi1` to `lo16`/`hi16`), to play each part on a sampler or 808 of
/// its own.
pub const NOTE_SPLIT: &str = "note_split";
/// A voice out's parameter: how many notes sound at once.
pub const VOICES: &str = "voices";
/// Outputs of a note split.
pub const SPLIT_OUTS: usize = 16;
/// The parameter that says how many of them a note split shows.
pub const OUTPUTS: &str = "outs";
/// The most voices an instrument can be set to: one for each key.
pub const MAX_VOICES: f32 = 128.0;

/// Does [`VOICES`] say how many notes `kind` plays at once?
pub fn has_voices(kind: &str) -> bool {
    matches!(kind, VOICE_OUT | SAMPLER | MULTI | DRUM_RACK)
}

/// How many outputs the note split `m` has.
pub fn split_outs(m: &sat_doc::Module) -> usize {
    m.params.get(OUTPUTS).map_or(4, |v| v.round().clamp(1.0, SPLIT_OUTS as f32) as usize)
}

/// The output of a note split that knob `key` sets a range of (0-based).
pub fn split_knob(key: &str) -> Option<usize> {
    let n = key.strip_prefix("lo").or_else(|| key.strip_prefix("hi"))?;
    n.parse::<usize>().ok()?.checked_sub(1)
}

/// Can `kind` be one of several instruments layered on a track (a
/// sampler, an 808 or a plugin)?
pub fn ranged(kind: &str) -> bool {
    matches!(kind, SAMPLER | MULTI | BASS_808 | GUITAR | PLUGIN_SYNTH)
}

/// Does `kind` play a sound from the audio pool (see `Module::audio`)?
pub fn takes_sound(kind: &str) -> bool {
    matches!(kind, SAMPLER | MULTI | GRANULAR) || own_sound(kind).is_some()
}

/// The choice of `kind` that picks its own sound over a built-in one: the
/// parameter and its value.
pub fn own_sound(kind: &str) -> Option<(&'static str, usize)> {
    match kind {
        WAVETABLE => Some((TABLE, OWN_TABLE)),
        crate::fx::CONVOLUTION => Some((crate::fx::SPACE, crate::fx::OWN_SPACE)),
        _ => None,
    }
}

/// Is `kind` an instrument with an audio output of its own (rather than a
/// module of the voice patch)?
pub fn plays(kind: &str) -> bool {
    ranged(kind) || kind == DRUM_RACK
}

/// Can the instrument `kind` play inside the voice patch, a voice to each
/// note, so its sound goes into any module there? (A plugin plays all its
/// notes at once, so its sound only goes to the effects.)
pub fn plays_inside(kind: &str) -> bool {
    plays(kind) && kind != PLUGIN_SYNTH
}

/// Does instrument `m` play inside its zone's voice patch: is its sound
/// cabled into a module there, or does a signal made there play it?
pub fn inside(doc: &sat_doc::Document, m: &sat_doc::Module) -> bool {
    plays_inside(&m.kind)
        && (doc.cables_on(m.zone).any(|k| k.from.module == m.id) || crate::wires::route(doc, m).is_none())
}

/// Does cable `k` run from a track's instrument straight into the fx `in`,
/// where it is what the track itself plays?
pub fn joins(doc: &sat_doc::Document, k: &sat_doc::Cable) -> bool {
    let Some(to) = doc.modules.get(&k.to.module).filter(|m| m.kind == crate::fx::FX_IN) else { return false };
    doc.modules.get(&k.from.module).is_some_and(|m| m.zone != to.zone)
}

/// Is `m` on the way into the effects: an fx `in`, or a mix that leads
/// there, straight or through others?
pub fn enters(doc: &sat_doc::Document, m: &sat_doc::Module) -> bool {
    use crate::fx::{FX_IN, MERGE};
    let mut seen = vec![m.id];
    let mut i = 0;
    while let Some(m) = seen.get(i).and_then(|m| doc.modules.get(m)) {
        i += 1;
        match m.kind.as_str() {
            FX_IN => return true,
            MERGE => {}
            _ => continue,
        }
        for k in doc.cables_on(m.zone).filter(|k| k.from.module == m.id) {
            if !seen.contains(&k.to.module) {
                seen.push(k.to.module);
            }
        }
    }
    false
}

/// Does the voice out `m` play into the effects without a cable? It does
/// until its `out` is cabled, or something else is cabled into the way in.
pub fn falls_in(doc: &sat_doc::Document, m: &sat_doc::Module) -> bool {
    if m.kind != VOICE_OUT || doc.cables.values().any(|k| k.from.module == m.id) {
        return false;
    }
    let fx = doc.zones.get(&m.zone).and_then(|z| doc.tracks.get(&z.track)).and_then(|t| t.fx_zones.front());
    fx.is_none_or(|fx| {
        doc.modules_on(*fx).filter(|m| m.kind == crate::fx::FX_IN).all(|m| ways_in(doc, m.id).is_empty())
    })
}

/// The cables into the fx `in` module `entry`.
fn ways_in(doc: &sat_doc::Document, entry: sat_doc::ModuleId) -> Vec<&sat_doc::Cable> {
    let to = sat_doc::PortRef::new(entry, "in");
    doc.cables.values().filter(|k| k.to == to).collect()
}

/// Puts a mix where `ops` leave several sounds going into an fx `in`, or
/// the rest into the mix that is already there, each at 0 dB. A voice out
/// heard without a cable (see [`falls_in`]), or a new one, is one of them.
pub fn join_up(doc: &sat_doc::Document, ops: &mut Vec<sat_doc::Op>) {
    let mut after = doc.clone();
    for op in ops.iter() {
        // (they fail as a whole when they are applied)
        if sat_doc::apply(&mut after, op.clone()).is_err() {
            return;
        }
    }
    let fell = |m: &sat_doc::Module| doc.modules.get(&m.id).is_none_or(|m| falls_in(doc, m));
    for op in joined(&after, &fell) {
        ops.push(op);
    }
}

/// The ops that leave one sound going into each track's fx `in`; `fell`
/// says which voice outs without a cable are heard.
fn joined(doc: &sat_doc::Document, fell: &dyn Fn(&sat_doc::Module) -> bool) -> Vec<sat_doc::Op> {
    use crate::fx::{FX_IN, INPUTS, MERGE, MIX_INS, mix_ins};
    use sat_doc::{CableId, Module, ModuleId, Op, ParamTarget, PortRef};
    /// Room for a mix's card in front of the way in.
    const ROOM: f32 = 250.0;
    let mut out = Vec::new();
    for t in doc.tracks.values() {
        let Some(fx) = t.fx_zones.front().copied() else { continue };
        // (with two ways in, each hears what goes into either)
        let mut ends = doc.modules_on(fx).filter(|m| m.kind == FX_IN);
        let (Some(entry), None) = (ends.next(), ends.next()) else { continue };
        let ways = ways_in(doc, entry.id);
        if ways.is_empty() {
            continue;
        }
        let uncabled = |m: &&Module| m.kind == VOICE_OUT && !doc.cables.values().any(|k| k.from.module == m.id);
        let voices = t.instrument_zone.into_iter().flat_map(|z| doc.modules_on(z)).filter(uncabled);
        let mut lines: Vec<(PortRef, Option<CableId>)> =
            voices.filter(|m| fell(m)).map(|m| (PortRef::new(m.id, "out"), None)).collect();
        lines.extend(ways.iter().map(|k| (k.from.clone(), Some(k.id))));
        if lines.len() < 2 {
            continue;
        }
        // as they stand on the canvas, top to bottom
        let pos = |p: &PortRef| doc.modules.get(&p.module).map_or((0.0, 0.0), |m| m.pos);
        lines.sort_by(|(a, _), (b, _)| {
            let (p, q) = (pos(a), pos(b));
            p.1.total_cmp(&q.1).then(p.0.total_cmp(&q.0)).then(a.cmp(b))
        });
        let set = |module: ModuleId, n: usize| Op::SetValue {
            target: ParamTarget::Module { module, param: INPUTS.into() },
            value: n as f32,
        };
        let cable = |from: &PortRef, module: ModuleId, i: usize| Op::Connect {
            id: CableId::new(),
            from: from.clone(),
            to: PortRef::new(module, (i + 1).to_string()),
        };
        // a mix that leads in already takes what it has room for
        let mix = |p: &PortRef| doc.modules.get(&p.module).filter(|m| m.kind == MERGE && m.zone == fx);
        if let Some(i) = lines.iter().position(|(p, _)| mix(p).is_some()) {
            let m = mix(&lines[i].0).expect("it is one");
            let taken = |i: &usize| {
                let to = PortRef::new(m.id, (i + 1).to_string());
                doc.cables.values().any(|k| k.to == to)
            };
            let free: Vec<usize> = (0..MIX_INS).filter(|i| !taken(i)).collect();
            let mut rest = lines.clone();
            let kept = rest.remove(i);
            let n = free.len().min(rest.len());
            if let Some(last) = free[..n].last().filter(|i| **i >= mix_ins(m)) {
                out.push(set(m.id, last + 1));
            }
            for ((from, id), i) in rest.drain(..n).zip(free) {
                out.extend(id.map(|id| Op::Disconnect { id }));
                out.push(cable(&from, m.id, i));
            }
            lines = rest;
            lines.insert(0, kept);
        }
        // what is left meets in new ones, one after another
        let mut x = entry.pos.0;
        while lines.len() > 1 {
            let n = lines.len().min(MIX_INS);
            let (id, op) = crate::add_module(doc, fx, MERGE, (x, entry.pos.1));
            x += ROOM;
            out.push(op);
            out.push(set(id, n));
            for (i, (from, old)) in lines.drain(..n).enumerate() {
                out.extend(old.map(|id| Op::Disconnect { id }));
                out.push(cable(&from, id, i));
            }
            lines.insert(0, (PortRef::new(id, "out"), None));
            if lines.len() == 1 {
                let to = PortRef::new(entry.id, "in");
                out.push(Op::Connect { id: CableId::new(), from: lines[0].0.clone(), to });
            }
        }
        // the way in and what comes after make room
        let wide = x - entry.pos.0;
        let right = doc.modules_on(fx).filter(|m| wide > 0.0 && m.pos.0 >= entry.pos.0);
        out.extend(right.map(|m| Op::MoveModule { id: m.id, pos: (m.pos.0 + wide, m.pos.1) }));
    }
    out
}

/// Cables the instruments that `ops` add into their track's fx `in`, unless
/// `ops` cable them somewhere already; and where `ops` add that `in`, the
/// instruments the track already has. Where that makes several, they meet
/// in a mix (see [`join_up`]). And cables the notes of the track's note
/// modules into them, if nothing else is.
pub fn plug_in(doc: &sat_doc::Document, ops: &mut Vec<sat_doc::Op>) {
    use crate::fx::FX_IN;
    use sat_doc::{CableId, ModuleId, Op, PortRef, ZoneId};
    let gone = |id: ModuleId| ops.iter().any(|o| matches!(o, Op::RemoveModule { id: x } if *x == id));
    let made = |zone: ZoneId, ok: &dyn Fn(&str) -> bool| -> Vec<ModuleId> {
        let of = |o: &Op| match o {
            Op::AddModule { id, grid, kind, .. } if *grid == zone && ok(kind) => Some(*id),
            _ => None,
        };
        ops.iter().filter_map(of).collect()
    };
    // each track's instrument zone and fx zone
    let new = ops.iter().filter_map(|o| match o {
        Op::AddTrack { grids, .. } => Some((grids.instrument?, grids.fx)),
        _ => None,
    });
    let old = doc.tracks.values().filter_map(|t| Some((t.instrument_zone?, *t.fx_zones.front()?)));
    let mut cables = Vec::new();
    for (zone, fx) in new.chain(old) {
        let mut from = made(zone, &plays);
        let entry = match made(fx, &|k| k == FX_IN).first() {
            Some(id) => {
                let there = || doc.modules_on(zone).filter(|m| !gone(m.id));
                if !there().any(|m| m.kind == VOICE_OUT) {
                    let loose = |m: &&sat_doc::Module| !doc.cables.values().any(|k| k.from.module == m.id);
                    from.extend(there().filter(|m| plays(&m.kind)).filter(loose).map(|m| m.id));
                }
                Some(*id)
            }
            None => doc.modules_on(fx).find(|m| m.kind == FX_IN && !gone(m.id)).map(|m| m.id),
        };
        let Some(entry) = entry else { continue };
        for m in from {
            if ops.iter().any(|o| matches!(o, Op::Connect { from, .. } if from.module == m)) {
                continue;
            }
            let (from, to) = (PortRef::new(m, "out"), PortRef::new(entry, "in"));
            cables.push(Op::Connect { id: CableId::new(), from, to });
        }
    }
    ops.extend(cables);
    join_up(doc, ops);
    crate::wires::join_notes(doc, ops);
}

/// Bits `lo..=hi` (pitches).
pub fn pitch_mask(lo: u8, hi: u8) -> u128 {
    let (lo, hi) = (lo.min(127), hi.min(127));
    if lo > hi {
        return 0;
    }
    let top = if hi == 127 { u128::MAX } else { (1u128 << (hi + 1)) - 1 };
    top & !((1u128 << lo) - 1)
}

/// The key range of output `out` ("1" and up) of a note split.
pub fn split_range(m: &sat_doc::Module, out: &str) -> Option<(u8, u8)> {
    let i: usize = out.parse().ok().filter(|i| (1..=split_outs(m)).contains(i))?;
    let spec = params(NOTE_SPLIT);
    let get = |k: usize| {
        let s = &spec[k];
        s.clamp(m.params.get(s.key).copied().unwrap_or(s.default)).round() as u8
    };
    let (lo, hi) = (get(2 * (i - 1)), get(2 * (i - 1) + 1));
    Some((lo.min(hi), lo.max(hi)))
}

/// Sampler play modes, in engine order.
pub const PLAY_MODES: &[&str] = &["gate", "one shot", "loop"];

const fn input(key: &'static str, kind: PortKind) -> PortSpec {
    PortSpec { key, kind, input: true }
}

const fn output(key: &'static str, kind: PortKind) -> PortSpec {
    PortSpec { key, kind, input: false }
}

const WAVES: &[&str] = &["sine", "tri", "saw", "square"];

/// Instrument modules that can be added: kind and label.
pub const MODULES: [(&str, &str); 49] = [
    (VCO, "vco"),
    (WAVETABLE, "wavetable"),
    (GRANULAR, "granular"),
    (UNISON, "unison"),
    (FM_OP, "fm op"),
    (STRING, "string"),
    (NOISE, "noise"),
    (MIXER, "mixer"),
    (FILTER, "filter"),
    (ADSR, "adsr"),
    (VCA, "vca"),
    (LFO, "lfo"),
    (VOICE_OUT, "voice out"),
    (RING, "ring mod"),
    (FOLD, "folder"),
    (SPREAD, "spread"),
    (CV_MIX, "cv mix"),
    (ATTEN, "attenuvert"),
    (QUANTIZE, "quantizer"),
    (SAMPLE_HOLD, "s & h"),
    (SLEW, "slew"),
    (RANDOM, "random"),
    (COMPARE, "compare"),
    (LOGIC, "logic"),
    (CLOCK, "song clock"),
    (CLOCK_DIV, "clock div"),
    (PULSE, "pulse"),
    (COUNT, "step counter"),
    (STEPS, "steps"),
    (CURVE, "curve"),
    (LADDER, "ladder"),
    (VOWEL, "vowel"),
    (SHAPER, "shaper"),
    (BANDS, "bands"),
    (PHASE, "phase"),
    (LATCH, "latch"),
    (CHANCE_GATE, "chance gate"),
    (MATH, "math"),
    (SWITCH, "switch"),
    (FOLLOWER, "follower"),
    (BUS_SEND, "send"),
    (BUS_RECEIVE, "receive"),
    (NOTE_SPLIT, "note split"),
    (DRUM_RACK, "drum rack"),
    (BASS_808, "808"),
    (GUITAR, "guitar"),
    (SAMPLER, "sampler"),
    (MULTI, "multisampler"),
    (PLUGIN_SYNTH, "plugin instrument"),
];

/// A follower's ports, in either zone.
pub(crate) const FOLLOWER_PORTS: [PortSpec; 2] = [input("in", PortKind::Audio), output("env", PortKind::Mod)];

/// A follower's parameters, in either zone.
pub(crate) const FOLLOWER_P: [ParamSpec; 3] = [
    p("attack", "attack", 0.0005, 1.0, 0.005, Unit::Seconds),
    p("release", "release", 0.005, 5.0, 0.15, Unit::Seconds),
    p("gain", "gain", -24.0, 36.0, 0.0, Unit::Db),
];

/// What picks the layer a multisampler plays, in engine order.
pub const LAYERS_BY: &[&str] = &["velocity", "dynamics"];

/// How a multisampler's takes of a note alternate, in engine order.
pub const TAKES: &[&str] = &["by turns", "shuffled", "neighbours", "first only"];

/// What a math module can do, in engine order.
pub const MATHS: &[&str] = &[
    "a + b",
    "a - b",
    "a × b",
    "a ÷ b",
    "lower",
    "higher",
    "average",
    "distance",
    "remainder",
    "a to the b",
    "round to b",
    "size of a",
    "- a",
    "1 - a",
    "sine of a",
];

/// What a phase module makes of a phase, in engine order.
pub const PHASES: &[&str] = &["shift", "faster", "slower", "reverse", "bend", "there and back", "in steps"];

/// What a pulse module makes of a gate, in engine order.
pub const PULSES: &[&str] = &["length", "delay", "repeat", "quantize"];

/// Ports of an instrument module kind.
pub fn ports(kind: &str) -> &'static [PortSpec] {
    use PortKind::*;
    // instruments that play notes themselves
    const OWN_OUT: [PortSpec; 4] = [input("pitch", Mod), input("gate", Mod), input("vel", Mod), output("out", Audio)];
    const VCO_PORTS: [PortSpec; 4] =
        [input("pitch", Mod), input("fm", Mod), input("sync", Audio), output("out", Audio)];
    const WAVETABLE_PORTS: [PortSpec; 6] = [
        input("pitch", Mod),
        input("fm", Mod),
        input("pos", Mod),
        output("out", Audio),
        output("left", Audio),
        output("right", Audio),
    ];
    const GRANULAR_PORTS: [PortSpec; 5] =
        [input("pitch", Mod), input("pos", Mod), output("out", Audio), output("left", Audio), output("right", Audio)];
    const UNISON_PORTS: [PortSpec; 5] =
        [input("pitch", Mod), input("fm", Mod), output("out", Audio), output("left", Audio), output("right", Audio)];
    const FM_OP_PORTS: [PortSpec; 4] = [input("pitch", Mod), input("fm", Mod), input("amp", Mod), output("out", Audio)];
    const STRING_PORTS: [PortSpec; 4] =
        [input("in", Audio), input("pitch", Mod), input("gate", Mod), output("out", Audio)];
    const OUT_ONLY: [PortSpec; 1] = [output("out", Audio)];
    const MIXER_PORTS: [PortSpec; 4] = [input("1", Audio), input("2", Audio), input("3", Audio), output("out", Audio)];
    const FILTER_PORTS: [PortSpec; 4] =
        [input("in", Audio), input("cutoff", Mod), input("pitch", Mod), output("out", Audio)];
    const ADSR_PORTS: [PortSpec; 2] = [input("gate", Mod), output("env", Mod)];
    const VCA_PORTS: [PortSpec; 3] = [input("in", Audio), input("cv", Mod), output("out", Audio)];
    const LFO_PORTS: [PortSpec; 5] =
        [input("rate", Mod), input("sync", Mod), input("phase", Mod), output("out", Mod), output("uni", Mod)];
    const VOWEL_PORTS: [PortSpec; 3] = [input("in", Audio), input("vowel", Mod), output("out", Audio)];
    const SHAPER_PORTS: [PortSpec; 3] = [input("in", Audio), input("amount", Mod), output("out", Audio)];
    const BANDS_PORTS: [PortSpec; 4] =
        [input("in", Audio), output("low", Audio), output("mid", Audio), output("high", Audio)];
    const CURVE_PORTS: [PortSpec; 4] =
        [input("phase", Mod), input("gate", Mod), output("out", Mod), output("both", Mod)];
    const STEPS_PORTS: [PortSpec; 6] = [
        input("clock", Mod),
        input("reset", Mod),
        input("phase", Mod),
        output("out", Mod),
        output("gate", Mod),
        output("end", Mod),
    ];
    const PHASE_PORTS: [PortSpec; 3] = [input("phase", Mod), input("amount", Mod), output("out", Mod)];
    const VOICE_OUT_PORTS: [PortSpec; 3] = [input("in", Audio), input("right", Audio), output("out", Audio)];
    const CV_MIX_PORTS: [PortSpec; 4] = [input("1", Mod), input("2", Mod), input("3", Mod), output("out", Mod)];
    const ATTEN_PORTS: [PortSpec; 3] = [input("in", Mod), input("cv", Mod), output("out", Mod)];
    const QUANT_PORTS: [PortSpec; 4] = [input("pitch", Mod), input("cv", Mod), output("out", Mod), output("trig", Mod)];
    const SH_PORTS: [PortSpec; 3] = [input("in", Mod), input("trig", Mod), output("out", Mod)];
    const SLEW_PORTS: [PortSpec; 2] = [input("in", Mod), output("out", Mod)];
    const RANDOM_PORTS: [PortSpec; 2] = [output("step", Mod), output("smooth", Mod)];
    const COMPARE_PORTS: [PortSpec; 4] = [input("a", Mod), input("b", Mod), output("gt", Mod), output("lt", Mod)];
    const LOGIC_PORTS: [PortSpec; 6] = [
        input("a", Mod),
        input("b", Mod),
        output("and", Mod),
        output("or", Mod),
        output("xor", Mod),
        output("not", Mod),
    ];
    const MATH_PORTS: [PortSpec; 3] = [input("a", Mod), input("b", Mod), output("out", Mod)];
    const SWITCH_PORTS: [PortSpec; 4] = [input("a", Mod), input("b", Mod), input("pick", Mod), output("out", Mod)];
    const PULSE_PORTS: [PortSpec; 3] = [input("gate", Mod), input("clock", Mod), output("out", Mod)];
    const COUNT_PORTS: [PortSpec; 5] =
        [input("clock", Mod), input("reset", Mod), output("out", Mod), output("number", Mod), output("end", Mod)];
    const LATCH_PORTS: [PortSpec; 4] = [input("set", Mod), input("reset", Mod), output("on", Mod), output("off", Mod)];
    const CHANCE_PORTS: [PortSpec; 3] = [input("gate", Mod), output("yes", Mod), output("no", Mod)];
    const CLOCK_PORTS: [PortSpec; 4] =
        [output("pulse", Mod), output("ramp", Mod), output("bar", Mod), output("playing", Mod)];
    const DIV_PORTS: [PortSpec; 3] = [input("clock", Mod), input("reset", Mod), output("out", Mod)];
    const RING_PORTS: [PortSpec; 3] = [input("in", Audio), input("carrier", Audio), output("out", Audio)];
    const FOLD_PORTS: [PortSpec; 3] = [input("in", Audio), input("fold", Mod), output("out", Audio)];
    const SPREAD_PORTS: [PortSpec; 3] = [input("in", Mod), output("out", Mod), output("place", Mod)];
    const SPLIT_PORTS: [PortSpec; SPLIT_OUTS + 2] = [
        input("pitch", Mod),
        input("gate", Mod),
        output("1", Mod),
        output("2", Mod),
        output("3", Mod),
        output("4", Mod),
        output("5", Mod),
        output("6", Mod),
        output("7", Mod),
        output("8", Mod),
        output("9", Mod),
        output("10", Mod),
        output("11", Mod),
        output("12", Mod),
        output("13", Mod),
        output("14", Mod),
        output("15", Mod),
        output("16", Mod),
    ];
    const SEND_PORTS: [PortSpec; 1] = [input("in", Mod)];
    const RECEIVE_PORTS: [PortSpec; 1] = [output("out", Mod)];
    match kind {
        VCO => &VCO_PORTS,
        WAVETABLE => &WAVETABLE_PORTS,
        GRANULAR => &GRANULAR_PORTS,
        UNISON => &UNISON_PORTS,
        FM_OP => &FM_OP_PORTS,
        STRING => &STRING_PORTS,
        NOISE => &OUT_ONLY,
        MIXER => &MIXER_PORTS,
        FILTER => &FILTER_PORTS,
        ADSR => &ADSR_PORTS,
        VCA => &VCA_PORTS,
        LFO => &LFO_PORTS,
        VOICE_OUT => &VOICE_OUT_PORTS,
        CV_MIX => &CV_MIX_PORTS,
        ATTEN => &ATTEN_PORTS,
        QUANTIZE => &QUANT_PORTS,
        SAMPLE_HOLD => &SH_PORTS,
        SLEW => &SLEW_PORTS,
        RANDOM => &RANDOM_PORTS,
        COMPARE => &COMPARE_PORTS,
        LOGIC => &LOGIC_PORTS,
        CLOCK => &CLOCK_PORTS,
        CLOCK_DIV => &DIV_PORTS,
        LADDER => &FILTER_PORTS,
        VOWEL => &VOWEL_PORTS,
        SHAPER => &SHAPER_PORTS,
        BANDS => &BANDS_PORTS,
        CURVE => &CURVE_PORTS,
        STEPS => &STEPS_PORTS,
        PHASE => &PHASE_PORTS,
        MATH => &MATH_PORTS,
        SWITCH => &SWITCH_PORTS,
        PULSE => &PULSE_PORTS,
        COUNT => &COUNT_PORTS,
        LATCH => &LATCH_PORTS,
        CHANCE_GATE => &CHANCE_PORTS,
        FOLLOWER => &FOLLOWER_PORTS,
        RING => &RING_PORTS,
        FOLD => &FOLD_PORTS,
        SPREAD => &SPREAD_PORTS,
        NOTE_SPLIT => &SPLIT_PORTS,
        DRUM_RACK | BASS_808 | GUITAR | SAMPLER | MULTI | PLUGIN_SYNTH => &OWN_OUT,
        BUS_SEND => &SEND_PORTS,
        BUS_RECEIVE => &RECEIVE_PORTS,
        _ => &[],
    }
}

/// A plugin instrument's parameters; a plugin effect has all but the level.
pub(crate) const PLUGIN_P: [ParamSpec; 8] = [
    p("level", "level", -60.0, 12.0, 0.0, Unit::Db),
    p("p1", "p1", 0.0, 1.0, 0.5, Unit::Percent),
    p("p2", "p2", 0.0, 1.0, 0.5, Unit::Percent),
    p("p3", "p3", 0.0, 1.0, 0.5, Unit::Percent),
    p("p4", "p4", 0.0, 1.0, 0.5, Unit::Percent),
    p("p5", "p5", 0.0, 1.0, 0.5, Unit::Percent),
    p("p6", "p6", 0.0, 1.0, 0.5, Unit::Percent),
    p("p7", "p7", 0.0, 1.0, 0.5, Unit::Percent),
];

/// How many knobs a plugin module has for its plugin's parameters.
pub const PLUGIN_KNOBS: usize = 7;

/// Does `kind` host a plugin, as an effect or an instrument?
pub fn hosts_plugin(kind: &str) -> bool {
    kind == PLUGIN_SYNTH || kind == crate::fx::PLUGIN
}

/// Which of a plugin module's knobs `param` is, if it is one.
pub fn plugin_knob(param: &str) -> Option<usize> {
    let n: usize = param.strip_prefix('p')?.parse().ok()?;
    (1..=PLUGIN_KNOBS).contains(&n).then(|| n - 1)
}

/// Parameters of an instrument module kind, in engine order.
pub fn params(kind: &str) -> &'static [ParamSpec] {
    const VCO_P: [ParamSpec; 6] = [
        p("wave", "wave", 0.0, 3.0, 2.0, Unit::Choice(WAVES)),
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
        p("fine", "fine", -100.0, 100.0, 0.0, Unit::Cents),
        p("fm", "fm", 0.0, 1.0, 0.0, Unit::Percent),
        p("level", "level", 0.0, 1.0, 0.8, Unit::Percent),
        p("pw", "width", 0.03, 0.97, 0.5, Unit::Percent),
    ];
    const WAVETABLE_P: [ParamSpec; 9] = [
        p(TABLE, "table", 0.0, OWN_TABLE as f32, 0.0, Unit::Choice(sat_dsp::osc::TABLES)),
        p("pos", "position", 0.0, 1.0, 0.0, Unit::Percent),
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
        p("fine", "fine", -100.0, 100.0, 0.0, Unit::Cents),
        p("fm", "fm", 0.0, 1.0, 0.0, Unit::Percent),
        p("voices", "unison", 1.0, 16.0, 1.0, Unit::Int),
        p("detune", "detune", 0.0, 100.0, 15.0, Unit::Cents),
        p("width", "width", 0.0, 1.0, 1.0, Unit::Percent),
        p("level", "level", 0.0, 1.0, 0.8, Unit::Percent),
    ];
    const GRANULAR_P: [ParamSpec; 10] = [
        p("pos", "position", 0.0, 1.0, 0.1, Unit::Percent),
        p("speed", "speed", -2.0, 2.0, 0.25, Unit::Bipolar),
        p("size", "size", 0.005, 1.0, 0.12, Unit::Seconds),
        p("density", "density", 1.0, 24.0, 8.0, Unit::Number),
        p("spray", "spray", 0.001, 2.0, 0.03, Unit::Seconds),
        p("scatter", "scatter", 0.0, 1200.0, 0.0, Unit::Cents),
        p("spread", "spread", 0.0, 1.0, 0.5, Unit::Percent),
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
        p("root", "root", 0.0, 127.0, 60.0, Unit::Note),
        p("level", "level", 0.0, 1.0, 0.8, Unit::Percent),
    ];
    const UNISON_P: [ParamSpec; 8] = [
        p("wave", "wave", 0.0, 3.0, 2.0, Unit::Choice(WAVES)),
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
        p("fine", "fine", -100.0, 100.0, 0.0, Unit::Cents),
        p("voices", "voices", 1.0, 16.0, 7.0, Unit::Int),
        p("detune", "detune", 0.0, 100.0, 20.0, Unit::Cents),
        p("blend", "blend", 0.0, 1.0, 0.8, Unit::Percent),
        p("width", "width", 0.0, 1.0, 1.0, Unit::Percent),
        p("level", "level", 0.0, 1.0, 0.8, Unit::Percent),
    ];
    const FM_OP_P: [ParamSpec; 5] = [
        p("ratio", "ratio", 0.0, 22.0, 3.0, Unit::Choice(sat_dsp::osc::RATIO_NAMES)),
        p("fine", "fine", -100.0, 100.0, 0.0, Unit::Cents),
        p("fm", "fm", 0.0, 1.0, 0.3, Unit::Percent),
        p("feedback", "feedback", 0.0, 1.0, 0.0, Unit::Percent),
        p("level", "level", 0.0, 1.0, 0.8, Unit::Percent),
    ];
    const STRING_P: [ParamSpec; 7] = [
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
        p("fine", "fine", -100.0, 100.0, 0.0, Unit::Cents),
        p("decay", "decay", 0.05, 20.0, 4.0, Unit::Seconds),
        p("bright", "bright", 0.0, 1.0, 0.7, Unit::Percent),
        p("pick", "pick at", 0.01, 0.5, 0.2, Unit::Percent),
        p("pluck", "pluck", 0.0, 1.0, 0.8, Unit::Percent),
        p("level", "level", 0.0, 1.0, 0.8, Unit::Percent),
    ];
    const NOISE_P: [ParamSpec; 2] = [
        p("level", "level", 0.0, 1.0, 0.3, Unit::Percent),
        p("color", "color", 0.0, 2.0, 0.0, Unit::Choice(&["white", "pink", "brown"])),
    ];
    const MIXER_P: [ParamSpec; 3] = [
        p("g1", "1", -60.0, 6.0, 0.0, Unit::Db),
        p("g2", "2", -60.0, 6.0, -6.0, Unit::Db),
        p("g3", "3", -60.0, 6.0, -12.0, Unit::Db),
    ];
    const FILTER_P: [ParamSpec; 5] = [
        p("mode", "mode", 0.0, 2.0, 0.0, Unit::Choice(&["lp", "bp", "hp"])),
        p("cutoff", "cutoff", 20.0, 20_000.0, 1200.0, Unit::Hz),
        p("res", "res", 0.0, 1.0, 0.2, Unit::Percent),
        p("amount", "env amt", -1.0, 1.0, 0.4, Unit::Bipolar),
        p("track", "key trk", 0.0, 1.0, 0.5, Unit::Percent),
    ];
    const ADSR_P: [ParamSpec; 5] = [
        p("a", "a", 0.001, 5.0, 0.005, Unit::Seconds),
        p("d", "d", 0.001, 5.0, 0.2, Unit::Seconds),
        p("s", "s", 0.0, 1.0, 0.6, Unit::Percent),
        p("r", "r", 0.001, 8.0, 0.15, Unit::Seconds),
        p("loop", "loop", 0.0, 1.0, 0.0, Unit::Choice(&["once", "loop"])),
    ];
    const VCA_P: [ParamSpec; 1] = [p("level", "level", -60.0, 6.0, 0.0, Unit::Db)];
    const LFO_P: [ParamSpec; 5] = [
        p("rate", "rate", 0.05, 30.0, 2.0, Unit::Hz),
        p("wave", "wave", 0.0, 3.0, 0.0, Unit::Choice(WAVES)),
        p("depth", "depth", 0.0, 1.0, 0.3, Unit::Percent),
        sync(SYNCS),
        len("1/4"),
    ];
    const CV_MIX_P: [ParamSpec; 4] = [
        p("g1", "1", -1.0, 1.0, 1.0, Unit::Bipolar),
        p("g2", "2", -1.0, 1.0, 1.0, Unit::Bipolar),
        p("g3", "3", -1.0, 1.0, 1.0, Unit::Bipolar),
        p("offset", "offset", -1.0, 1.0, 0.0, Unit::Bipolar),
    ];
    const ATTEN_P: [ParamSpec; 2] =
        [p("amount", "amount", -1.0, 1.0, 1.0, Unit::Bipolar), p("offset", "offset", -1.0, 1.0, 0.0, Unit::Bipolar)];
    const QUANT_P: [ParamSpec; 5] = [
        p("root", "root", 0.0, 11.0, 0.0, Unit::Choice(sat_dsp::scale::ROOTS)),
        p("scale", "scale", 0.0, 13.0, 1.0, Unit::Choice(sat_dsp::scale::NAMES)),
        p("transpose", "transpose", -24.0, 24.0, 0.0, Unit::Semis),
        p("range", "range", 0.0, 48.0, 12.0, Unit::Semis),
        p(crate::shared::SHARE, "uses", 0.0, crate::shared::WHOSE_MAX, 0.0, Unit::Choice(crate::shared::WHOSE)),
    ];
    const SLEW_P: [ParamSpec; 2] =
        [p("rise", "rise", 0.0005, 5.0, 0.05, Unit::Seconds), p("fall", "fall", 0.0005, 5.0, 0.05, Unit::Seconds)];
    const RANDOM_P: [ParamSpec; 4] = [
        p("rate", "rate", 0.05, 50.0, 4.0, Unit::Hz),
        p("depth", "depth", 0.0, 1.0, 1.0, Unit::Percent),
        sync(SYNCS),
        len("1/16"),
    ];
    const LADDER_P: [ParamSpec; 6] = [
        p("mode", "mode", 0.0, 3.0, 0.0, Unit::Choice(&["24", "12", "bp", "hp"])),
        p("cutoff", "cutoff", 20.0, 20_000.0, 1200.0, Unit::Hz),
        p("res", "res", 0.0, 1.0, 0.3, Unit::Percent),
        p("amount", "env amt", -1.0, 1.0, 0.4, Unit::Bipolar),
        p("track", "key trk", 0.0, 1.0, 0.5, Unit::Percent),
        p("drive", "drive", 0.0, 24.0, 0.0, Unit::Db),
    ];
    const VOWEL_P: [ParamSpec; 4] = [
        p("vowel", "a e i o u", 0.0, 1.0, 0.0, Unit::Percent),
        p("amount", "cv amt", -1.0, 1.0, 1.0, Unit::Bipolar),
        p("size", "size", -12.0, 12.0, 0.0, Unit::Semis),
        p("sharp", "sharp", 0.0, 1.0, 0.6, Unit::Percent),
    ];
    const SHAPER_P: [ParamSpec; 4] = [
        p("mode", "mode", 0.0, 8.0, 0.0, Unit::Choice(sat_dsp::color::SHAPES)),
        p("amount", "amount", 0.0, 1.0, 0.3, Unit::Percent),
        p("bias", "bias", -1.0, 1.0, 0.0, Unit::Bipolar),
        p("mix", "mix", 0.0, 1.0, 1.0, Unit::Percent),
    ];
    const BANDS_P: [ParamSpec; 2] = [
        p("low", "low · mid", 30.0, 8_000.0, 250.0, Unit::Hz),
        p("high", "mid · high", 100.0, 16_000.0, 2500.0, Unit::Hz),
    ];
    // it starts as a hit that falls away
    const CURVE_P: [ParamSpec; 10] = [
        p("c1", "1", 0.0, 1.0, 1.0, Unit::Percent),
        p("c2", "2", 0.0, 1.0, 0.6, Unit::Percent),
        p("c3", "3", 0.0, 1.0, 0.36, Unit::Percent),
        p("c4", "4", 0.0, 1.0, 0.22, Unit::Percent),
        p("c5", "5", 0.0, 1.0, 0.13, Unit::Percent),
        p("c6", "6", 0.0, 1.0, 0.07, Unit::Percent),
        p("c7", "7", 0.0, 1.0, 0.03, Unit::Percent),
        p("c8", "8", 0.0, 1.0, 0.0, Unit::Percent),
        p("shape", "shape", 0.0, 1.0, 0.0, Unit::Choice(&["straight", "smooth"])),
        len("1/4"),
    ];
    const STEPS_P: [ParamSpec; 10] = [
        p("s1", "1", 0.0, 1.0, 0.0, Unit::Percent),
        p("s2", "2", 0.0, 1.0, 0.0, Unit::Percent),
        p("s3", "3", 0.0, 1.0, 0.0, Unit::Percent),
        p("s4", "4", 0.0, 1.0, 0.0, Unit::Percent),
        p("steps", "steps", 1.0, 8.0, 8.0, Unit::Int),
        p("s5", "5", 0.0, 1.0, 0.0, Unit::Percent),
        p("s6", "6", 0.0, 1.0, 0.0, Unit::Percent),
        p("s7", "7", 0.0, 1.0, 0.0, Unit::Percent),
        p("s8", "8", 0.0, 1.0, 0.0, Unit::Percent),
        len("1/16"),
    ];
    const PHASE_P: [ParamSpec; 2] =
        [p("mode", "mode", 0.0, 6.0, 0.0, Unit::Choice(PHASES)), p("amount", "amount", 0.0, 1.0, 0.0, Unit::Percent)];
    const MATH_P: [ParamSpec; 2] =
        [p("mode", "mode", 0.0, 14.0, 0.0, Unit::Choice(MATHS)), p("b", "b", -24.0, 24.0, 0.0, Unit::Number)];
    const SWITCH_P: [ParamSpec; 2] = [
        p("pick", "pick", 0.0, 1.0, 0.0, Unit::Choice(&["a", "b"])),
        p("fade", "fade", 0.0005, 5.0, 0.005, Unit::Seconds),
    ];
    const PULSE_P: [ParamSpec; 5] = [
        p("mode", "mode", 0.0, 3.0, 0.0, Unit::Choice(PULSES)),
        p("time", "time", 0.001, 4.0, 0.1, Unit::Seconds),
        p("repeats", "repeats", 1.0, 32.0, 4.0, Unit::Int),
        sync(FX_SYNCS),
        len("1/16"),
    ];
    const COUNT_P: [ParamSpec; 2] = [
        p("steps", "steps", 1.0, 64.0, 8.0, Unit::Int),
        p("order", "order", 0.0, 3.0, 0.0, Unit::Choice(&["up", "down", "both", "random"])),
    ];
    const LATCH_P: [ParamSpec; 1] = [p("mode", "mode", 0.0, 1.0, 0.0, Unit::Choice(&["set", "toggle"]))];
    const CHANCE_P: [ParamSpec; 1] = [p("chance", "chance", 0.0, 1.0, 0.5, Unit::Percent)];
    const HOLD_P: [ParamSpec; 1] = [p("mode", "mode", 0.0, 1.0, 0.0, Unit::Choice(&["sample", "track"]))];
    const CLOCK_P: [ParamSpec; 2] = [len("1/16"), p("width", "width", 0.05, 0.95, 0.5, Unit::Percent)];
    const COMPARE_P: [ParamSpec; 1] = [p("thresh", "threshold", -1.0, 1.0, 0.0, Unit::Bipolar)];
    const DIV_P: [ParamSpec; 1] = [p("div", "divide by", 1.0, 32.0, 2.0, Unit::Int)];
    const RING_P: [ParamSpec; 1] = [p("mix", "mix", 0.0, 1.0, 1.0, Unit::Percent)];
    const FOLD_P: [ParamSpec; 3] = [
        p("fold", "fold", 0.0, 1.0, 0.3, Unit::Percent),
        p("bias", "bias", -1.0, 1.0, 0.0, Unit::Bipolar),
        p("amount", "mod amt", -1.0, 1.0, 0.5, Unit::Bipolar),
    ];
    const SPREAD_P: [ParamSpec; 1] = [p("amount", "amount", -1.0, 1.0, 0.1, Unit::Bipolar)];
    // a kick, a snare, a closed hat and everything above
    const SPLIT_P: [ParamSpec; 2 * SPLIT_OUTS + 1] = [
        p("lo1", "1 from", 0.0, 127.0, 36.0, Unit::Note),
        p("hi1", "1 to", 0.0, 127.0, 36.0, Unit::Note),
        p("lo2", "2 from", 0.0, 127.0, 38.0, Unit::Note),
        p("hi2", "2 to", 0.0, 127.0, 38.0, Unit::Note),
        p("lo3", "3 from", 0.0, 127.0, 42.0, Unit::Note),
        p("hi3", "3 to", 0.0, 127.0, 42.0, Unit::Note),
        p("lo4", "4 from", 0.0, 127.0, 43.0, Unit::Note),
        p("hi4", "4 to", 0.0, 127.0, 127.0, Unit::Note),
        // the ones added later pass every note until they are set
        p("lo5", "5 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi5", "5 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo6", "6 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi6", "6 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo7", "7 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi7", "7 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo8", "8 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi8", "8 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo9", "9 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi9", "9 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo10", "10 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi10", "10 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo11", "11 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi11", "11 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo12", "12 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi12", "12 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo13", "13 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi13", "13 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo14", "14 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi14", "14 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo15", "15 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi15", "15 to", 0.0, 127.0, 127.0, Unit::Note),
        p("lo16", "16 from", 0.0, 127.0, 0.0, Unit::Note),
        p("hi16", "16 to", 0.0, 127.0, 127.0, Unit::Note),
        p(OUTPUTS, "outputs", 1.0, SPLIT_OUTS as f32, 4.0, Unit::Int),
    ];
    const VOICE_OUT_P: [ParamSpec; 3] = [
        p("level", "level", -60.0, 6.0, -6.0, Unit::Db),
        p("pan", "pan", -1.0, 1.0, 0.0, Unit::Pan),
        p(VOICES, "voices", 1.0, MAX_VOICES, 8.0, Unit::Int),
    ];
    const DRUM_P: [ParamSpec; 4] = [
        p("level", "level", -60.0, 6.0, -3.0, Unit::Db),
        p("tune", "tune", -12.0, 12.0, 0.0, Unit::Semis),
        p("decay", "decay", 0.25, 4.0, 1.0, Unit::Percent),
        p(VOICES, "voices", 1.0, MAX_VOICES, 16.0, Unit::Int),
    ];
    const BASS_808_P: [ParamSpec; 7] = [
        p("level", "level", -60.0, 6.0, -4.0, Unit::Db),
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
        p("decay", "decay", 0.05, 6.0, 1.6, Unit::Seconds),
        p("glide", "glide", 0.0, 0.5, 0.06, Unit::Seconds),
        p("punch", "punch", 0.0, 24.0, 7.0, Unit::Semis),
        p("drive", "drive", 0.0, 1.0, 0.3, Unit::Percent),
        p("tone", "tone", 80.0, 16_000.0, 2400.0, Unit::Hz),
    ];
    const GUITAR_P: [ParamSpec; 16] = [
        p("level", "level", -60.0, 12.0, 0.0, Unit::Db),
        p("type", "type", 0.0, 3.0, 0.0, Unit::Choice(sat_dsp::guitar::TYPES)),
        p("play", "play", 0.0, 1.0, 0.0, Unit::Choice(sat_dsp::guitar::PLAYS)),
        p("legato", "legato", 0.0, 2.0, 0.0, Unit::Choice(sat_dsp::guitar::LEGATOS)),
        p("glide", "glide", 0.01, 0.6, 0.09, Unit::Seconds),
        p("pickup", "pickup", 0.0, 1.0, 0.7, Unit::Percent),
        p("pos", "pick at", 0.03, 0.5, 0.13, Unit::Percent),
        p("pick", "pick", 0.0, 1.0, 0.6, Unit::Percent),
        p("ring", "ring", 0.1, 3.0, 1.0, Unit::Percent),
        p("mute", "mute", 0.0, 1.0, 0.0, Unit::Percent),
        p("vib", "vibrato", 0.0, 100.0, 25.0, Unit::Cents),
        p("rate", "vib rate", 2.0, 9.0, 5.4, Unit::Hz),
        p("strum", "strum", 0.0, 0.08, 0.012, Unit::Seconds),
        p("human", "human", 0.0, 1.0, 0.5, Unit::Percent),
        p("noise", "noise", 0.0, 1.0, 0.4, Unit::Percent),
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
    ];
    const SAMPLER_P: [ParamSpec; 10] = [
        p("level", "level", -60.0, 6.0, -6.0, Unit::Db),
        p("root", "root", 0.0, 127.0, 60.0, Unit::Note),
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
        p("start", "start", 0.0, 0.99, 0.0, Unit::Percent),
        p("mode", "mode", 0.0, 2.0, 0.0, Unit::Choice(PLAY_MODES)),
        p("attack", "attack", 0.0005, 2.0, 0.002, Unit::Seconds),
        p("release", "release", 0.002, 8.0, 0.08, Unit::Seconds),
        p("vel", "vel sens", 0.0, 1.0, 0.7, Unit::Percent),
        p("loop", "loop from", 0.0, 0.95, 0.0, Unit::Percent),
        p(VOICES, "voices", 1.0, MAX_VOICES, 16.0, Unit::Int),
    ];
    const MULTI_P: [ParamSpec; 10] = [
        p("level", "level", -60.0, 6.0, -6.0, Unit::Db),
        p("tune", "tune", -24.0, 24.0, 0.0, Unit::Semis),
        p("attack", "attack", 0.0005, 4.0, 0.002, Unit::Seconds),
        p("release", "release", 0.002, 12.0, 0.3, Unit::Seconds),
        p("vel", "vel sens", 0.0, 1.0, 0.5, Unit::Percent),
        p("by", "layers by", 0.0, 1.0, 0.0, Unit::Choice(LAYERS_BY)),
        p("dynamics", "dynamics", 0.0, 1.0, 0.5, Unit::Percent),
        p("blend", "blend", 0.0, 1.0, 0.5, Unit::Percent),
        p("takes", "takes", 0.0, 3.0, 1.0, Unit::Choice(TAKES)),
        p(VOICES, "voices", 1.0, MAX_VOICES, 32.0, Unit::Int),
    ];
    match kind {
        VCO => &VCO_P,
        WAVETABLE => &WAVETABLE_P,
        GRANULAR => &GRANULAR_P,
        UNISON => &UNISON_P,
        FM_OP => &FM_OP_P,
        STRING => &STRING_P,
        NOISE => &NOISE_P,
        MIXER => &MIXER_P,
        FILTER => &FILTER_P,
        ADSR => &ADSR_P,
        VCA => &VCA_P,
        LFO => &LFO_P,
        VOICE_OUT => &VOICE_OUT_P,
        DRUM_RACK => &DRUM_P,
        BASS_808 => &BASS_808_P,
        GUITAR => &GUITAR_P,
        SAMPLER => &SAMPLER_P,
        MULTI => &MULTI_P,
        PLUGIN_SYNTH => &PLUGIN_P,
        CV_MIX => &CV_MIX_P,
        ATTEN => &ATTEN_P,
        QUANTIZE => &QUANT_P,
        SLEW => &SLEW_P,
        RANDOM => &RANDOM_P,
        COMPARE => &COMPARE_P,
        CLOCK => &CLOCK_P,
        CLOCK_DIV => &DIV_P,
        LADDER => &LADDER_P,
        VOWEL => &VOWEL_P,
        SHAPER => &SHAPER_P,
        BANDS => &BANDS_P,
        CURVE => &CURVE_P,
        STEPS => &STEPS_P,
        PHASE => &PHASE_P,
        MATH => &MATH_P,
        SWITCH => &SWITCH_P,
        PULSE => &PULSE_P,
        COUNT => &COUNT_P,
        LATCH => &LATCH_P,
        CHANCE_GATE => &CHANCE_P,
        SAMPLE_HOLD => &HOLD_P,
        FOLLOWER => &FOLLOWER_P,
        RING => &RING_P,
        FOLD => &FOLD_P,
        SPREAD => &SPREAD_P,
        NOTE_SPLIT => &SPLIT_P,
        BUS_SEND | BUS_RECEIVE => &crate::bus::BUS_P,
        _ => &[],
    }
}

/// Is `kind` an instrument-grid module?
pub fn is_instrument(kind: &str) -> bool {
    MODULES.iter().any(|(k, _)| *k == kind)
}

/// How an instrument grid reads in a track header: "synth patch" for a voice
/// patch, the drum rack's name, the sampler's sound, or the first module's
/// name (in the order the compiler picks an instrument).
pub fn label(doc: &sat_doc::Document, grid: sat_doc::ZoneId) -> Option<String> {
    let mods: Vec<&sat_doc::Module> = doc.modules_on(grid).collect();
    if mods.iter().any(|m| m.kind == VOICE_OUT) {
        return Some("synth patch".into());
    }
    if let Some(m) =
        mods.iter().find(|m| matches!(m.kind.as_str(), DRUM_RACK | BASS_808 | GUITAR | MULTI | PLUGIN_SYNTH))
    {
        return Some(m.name.clone());
    }
    if let Some(m) = mods.iter().find(|m| m.kind == SAMPLER) {
        return Some(sound_name(doc, m).map_or_else(|| "sampler".into(), |n| format!("sampler · {n}")));
    }
    mods.first().map(|m| m.name.clone())
}

/// The name of the sound a module plays, if it has one in the pool.
pub fn sound_name<'a>(doc: &'a sat_doc::Document, m: &sat_doc::Module) -> Option<&'a str> {
    m.audio.and_then(|a| doc.audio.get(&a)).map(|f| f.name.as_str())
}

/// A starting patch: (kind, name, position, param overrides) per module and
/// cables as (from module index, port, to module index, port).
#[allow(clippy::type_complexity)]
pub fn default_patch() -> (Vec<(&'static str, (f32, f32))>, Vec<(usize, &'static str, usize, &'static str)>) {
    let mods = vec![
        (VCO, (0.0, 0.0)),
        (FILTER, (196.0, 0.0)),
        (VCA, (392.0, 0.0)),
        (VOICE_OUT, (588.0, 0.0)),
        (ADSR, (0.0, 270.0)),
    ];
    let cables = vec![
        (0, "out", 1, "in"),
        (1, "out", 2, "in"),
        (2, "out", 3, "in"),
        (4, "env", 2, "cv"),
        (4, "env", 1, "cutoff"),
    ];
    (mods, cables)
}

/// Ops that add [`default_patch`] to `grid`, with `overrides` applied to
/// matching (kind, parameter) pairs. Returns the ops and the new module ids,
/// in [`default_patch`] order.
pub fn default_patch_ops(
    grid: sat_doc::ZoneId,
    overrides: &[(&str, &str, f32)],
) -> (Vec<sat_doc::Op>, Vec<sat_doc::ModuleId>) {
    use sat_doc::{CableId, ModuleId, Op, PortRef};
    let (mods, cables) = default_patch();
    let ids: Vec<ModuleId> = mods.iter().map(|_| ModuleId::new()).collect();
    let mut ops: Vec<Op> = mods
        .iter()
        .zip(&ids)
        .map(|((kind, pos), id)| {
            let mut params = crate::default_params(kind);
            for (k, key, v) in overrides {
                if k == kind {
                    params.insert(key.to_string(), *v);
                }
            }
            Op::AddModule {
                id: *id,
                grid,
                kind: kind.to_string(),
                name: crate::label_of(kind).to_string(),
                params,
                pos: *pos,
            }
        })
        .collect();
    for (a, pa, b, pb) in cables {
        ops.push(Op::Connect { id: CableId::new(), from: PortRef::new(ids[a], pa), to: PortRef::new(ids[b], pb) });
    }
    (ops, ids)
}

/// Whether a patch module's output swings both ways (-1 to 1, like an
/// lfo or audio) rather than one way (0 to 1, like an envelope, a gate or
/// velocity): how a modulation route reads it by default.
pub fn bipolar_out(kind: &str, port: &str) -> bool {
    !crate::sends_cv(kind)
        && !matches!(
            (kind, port),
            (ADSR, _)
                | (LFO, "uni")
                | (NOTE_SPLIT, _)
                | (COMPARE, _)
                | (LOGIC, _)
                | (CURVE, "out")
                | (CLOCK | CLOCK_DIV | STEPS | PHASE | PULSE | COUNT | LATCH | CHANCE_GATE | FOLLOWER, _)
                | (crate::fx::FX_LFO, "uni")
                | (crate::fx::FX_FOLLOWER, _)
                | (QUANTIZE, "trig")
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_has_ports_or_params_and_unique_keys() {
        for (k, _) in MODULES {
            assert!(!ports(k).is_empty() || !params(k).is_empty(), "{k}");
            let mut keys: Vec<&str> = ports(k).iter().map(|p| p.key).collect();
            keys.sort();
            let n = keys.len();
            keys.dedup();
            assert_eq!(n, keys.len(), "{k} ports");
            for s in params(k) {
                assert!(s.min < s.max && (s.min..=s.max).contains(&s.default), "{k}.{}", s.key);
            }
        }
        let (mods, cables) = default_patch();
        for (a, pa, b, pb) in cables {
            assert!(ports(mods[a].0).iter().any(|p| p.key == pa && !p.input));
            assert!(ports(mods[b].0).iter().any(|p| p.key == pb && p.input));
        }
    }
}

#[cfg(test)]
mod join_tests {
    use super::*;
    use crate::fx::{self, FX_IN, MERGE};
    use sat_doc::*;

    fn all(d: &mut Document, ops: Vec<Op>) {
        for op in ops {
            apply(d, op).unwrap();
        }
    }

    #[test]
    fn the_way_into_the_effects_takes_one_cable_and_mixes_take_the_rest() {
        let mut d = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut d, op).unwrap();
        let (zone, fxz) = (d.tracks[&t].instrument_zone.unwrap(), d.tracks[&t].fx_zones[0]);
        all(&mut d, fx::chain(fxz, &[]));
        let entry = d.modules_on(fxz).find(|m| m.kind == FX_IN).unwrap().id;
        let into = |d: &Document, m: ModuleId| d.cables.values().filter(|k| k.to.module == m).count();
        let mixes = |d: &Document| d.modules_on(fxz).filter(|m| m.kind == MERGE).cloned().collect::<Vec<_>>();
        let plug = |d: &mut Document, n: usize| {
            let mut ops = Vec::new();
            for i in 0..n {
                ops.push(crate::add_module(d, zone, SAMPLER, (0.0, i as f32 * 300.0)).1);
            }
            plug_in(d, &mut ops);
            all(d, ops);
        };
        plug(&mut d, 1);
        assert!(mixes(&d).is_empty(), "one sound needs none");
        plug(&mut d, 1);
        plug(&mut d, 2);
        let [mix] = &mixes(&d)[..] else { panic!("one mix") };
        assert_eq!((fx::mix_ins(mix), into(&d, mix.id), into(&d, entry)), (4, 4, 1));
        assert_eq!((crate::ports_shown(mix).len(), crate::params_shown(mix).count()), (5, 5));
        // more than it has room for go on into another
        plug(&mut d, 6);
        let two = mixes(&d);
        assert_eq!((two.len(), into(&d, entry)), (2, 1));
        assert_eq!(two.iter().map(|m| into(&d, m.id)).sum::<usize>(), 11, "ten samplers and the first mix");
        assert!(two.iter().all(|m| enters(&d, m)));
        let mut at: Vec<(f32, f32)> = d.modules_on(fxz).map(|m| m.pos).collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(at.windows(2).all(|w| w[1].0 - w[0].0 > 100.0), "no card on another: {at:?}");
        // a cable pulled out stays out when something else is added
        let k = d.cables.values().find(|k| k.to == PortRef::new(entry, "in")).unwrap().id;
        apply(&mut d, Op::Disconnect { id: k }).unwrap();
        plug(&mut d, 1);
        assert_eq!((mixes(&d).len(), into(&d, entry)), (2, 1));
        // no circle through the way in
        let mix = two[0].id;
        assert!(crate::patch(&d, &PortRef::new(entry, "out"), &PortRef::new(mix, "1"), None).is_some());
        let eq = crate::add_module(&d, fxz, fx::EQ, (0.0, 500.0));
        apply(&mut d, eq.1).unwrap();
        let ops = crate::patch(&d, &PortRef::new(entry, "out"), &PortRef::new(eq.0, "in"), None).unwrap();
        all(&mut d, ops);
        assert!(crate::patch(&d, &PortRef::new(eq.0, "out"), &PortRef::new(entry, "in"), None).is_none());
    }

    #[test]
    fn a_voice_out_falls_in_until_something_is_cabled() {
        let mut d = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut d, op).unwrap();
        let (zone, fxz) = (d.tracks[&t].instrument_zone.unwrap(), d.tracks[&t].fx_zones[0]);
        all(&mut d, fx::chain(fxz, &[]));
        all(&mut d, default_patch_ops(zone, &[]).0);
        let voice = d.modules_on(zone).find(|m| m.kind == VOICE_OUT).unwrap().clone();
        assert!(falls_in(&d, &voice));
        let (_, op) = crate::add_module(&d, zone, SAMPLER, (0.0, 900.0));
        let mut ops = vec![op];
        plug_in(&d, &mut ops);
        all(&mut d, ops);
        assert!(!falls_in(&d, &voice));
        let k = d.cables.values().find(|k| k.from.module == voice.id).expect("cabled into the mix").clone();
        // pulled out of the mix it is silent, and stays so
        apply(&mut d, Op::Disconnect { id: k.id }).unwrap();
        assert!(!falls_in(&d, &voice));
        let (_, op) = crate::add_module(&d, zone, SAMPLER, (0.0, 1200.0));
        let mut ops = vec![op];
        plug_in(&d, &mut ops);
        all(&mut d, ops);
        assert!(!d.cables.values().any(|k| k.from.module == voice.id));
        // it only goes to effects, and moves no knob
        let out = PortRef::new(voice.id, "out");
        let vca = d.modules_on(zone).find(|m| m.kind == VCA).unwrap().id;
        assert!(crate::patch(&d, &out, &PortRef::new(vca, "in"), None).is_none());
        assert!(crate::route_zone(&d, &out, vca).is_none());
    }
}
