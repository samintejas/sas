//! What the browser offers besides bare modules: ready-made settings for
//! them, whole sounds (an instrument and its effects) and note patterns.
//! All of it is made from the modules, so anything added can be changed.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{CableId, ClipId, Document, Expr, Key, Module, ModuleId, Note, Op, PortRef, TrackId, TrackKind, ZoneId};
use sat_dsp::scale;

use crate::keymap::{self, Instrument};
use crate::{chords, euclid, fx, instrument as ins, notefx};

/// Knobs that differ from their defaults.
pub type Knobs = &'static [(&'static str, f32)];

/// Ready-made knob values for one kind of module.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setting {
    /// The module kind.
    pub kind: &'static str,
    /// Its name.
    pub name: &'static str,
    /// The knobs it turns; the others go to their defaults.
    pub knobs: Knobs,
}

const fn set(kind: &'static str, name: &'static str, knobs: Knobs) -> Setting {
    Setting { kind, name, knobs }
}

/// Every ready-made setting, grouped by module.
pub const SETTINGS: &[Setting] = &[
    set(notefx::ARP, "up, one octave", &[("octaves", 1.0), ("gate", 0.5)]),
    set(notefx::ARP, "three octaves", &[("octaves", 3.0), ("gate", 0.4)]),
    set(notefx::ARP, "long notes", &[("octaves", 2.0), ("gate", 0.95), ("rate", 2.0)]),
    set(notefx::ARP, "scattered", &[("mode", 3.0), ("octaves", 2.0), ("gate", 0.3)]),
    set(notefx::VELOCITY, "loose hands", &[("random", 0.35)]),
    set(notefx::VELOCITY, "soft", &[("scale", 0.6)]),
    set(notefx::CHORD, "minor sevenths", &[("chord", 7.0)]),
    set(notefx::CHORD, "strummed triads", &[("chord", 10.0), ("strum", 2.0)]),
    set(notefx::CHORD, "power fifths", &[("chord", 1.0)]),
    set(ins::BASS_808, "clean sub", &[("drive", 0.0), ("punch", 4.0), ("decay", 2.2)]),
    set(ins::BASS_808, "knock", &[("punch", 18.0), ("decay", 0.7), ("drive", 0.5)]),
    set(ins::BASS_808, "long glide", &[("glide", 0.22), ("decay", 3.6)]),
    set(ins::GUITAR, "picked strings", &[]),
    set(ins::GUITAR, "sliding lead", &[("play", 1.0), ("legato", 1.0), ("glide", 0.12), ("vib", 34.0)]),
    set(ins::GUITAR, "bending lead", &[("play", 1.0), ("legato", 2.0), ("glide", 0.16), ("vib", 38.0)]),
    set(ins::GUITAR, "palm mutes", &[("mute", 0.75), ("pickup", 0.95), ("pick", 0.9), ("strum", 0.002)]),
    set(ins::GUITAR, "slow strum", &[("type", 1.0), ("strum", 0.03), ("pickup", 0.4)]),
    set(ins::GUITAR, "nylon fingers", &[("type", 2.0), ("pick", 0.25), ("pos", 0.2), ("pickup", 0.3)]),
    set(ins::GUITAR, "finger bass", &[("type", 3.0), ("play", 1.0), ("pick", 0.3), ("pos", 0.18)]),
    set(ins::SAMPLER, "tight one-shot", &[("mode", 1.0), ("release", 0.02)]),
    set(ins::SAMPLER, "soft pad", &[("attack", 0.6), ("release", 2.4)]),
    set(ins::SAMPLER, "tape loop", &[("mode", 2.0), ("loop", 0.2), ("release", 0.8)]),
    set(ins::MULTI, "one strength", &[("by", 1.0), ("dynamics", 0.5), ("blend", 1.0)]),
    set(ins::MULTI, "slow swell", &[("attack", 0.9), ("release", 1.8), ("vel", 0.3)]),
    set(ins::MULTI, "short", &[("release", 0.05)]),
    set(ins::VCO, "fat saw", &[("wave", 2.0), ("fine", -12.0)]),
    set(ins::VCO, "thin pulse", &[("wave", 3.0), ("pw", 0.12)]),
    set(ins::VCO, "sub sine", &[("wave", 0.0), ("tune", -12.0)]),
    set(ins::WAVETABLE, "glass", &[("table", 4.0), ("pos", 0.35), ("voices", 2.0), ("detune", 8.0)]),
    set(ins::WAVETABLE, "hollow", &[("table", 1.0), ("pos", 0.3)]),
    set(ins::WAVETABLE, "super wide", &[("pos", 0.6), ("voices", 9.0), ("detune", 38.0)]),
    set(ins::WAVETABLE, "vowel", &[("table", 2.0), ("pos", 0.5), ("voices", 3.0)]),
    set(
        ins::GRANULAR,
        "frozen pad",
        &[("speed", 0.0), ("size", 0.4), ("density", 16.0), ("spray", 0.08), ("spread", 0.9)],
    ),
    set(
        ins::GRANULAR,
        "drifting cloud",
        &[("speed", 0.1), ("size", 0.25), ("density", 12.0), ("spray", 0.4), ("scatter", 12.0), ("spread", 1.0)],
    ),
    set(
        ins::GRANULAR,
        "scattered rain",
        &[("size", 0.05), ("density", 1.5), ("spray", 1.5), ("scatter", 30.0), ("spread", 1.0)],
    ),
    set(ins::GRANULAR, "half speed", &[("pos", 0.0), ("speed", 0.5), ("size", 0.08), ("spray", 0.005)]),
    set(ins::GRANULAR, "backwards", &[("pos", 1.0), ("speed", -1.0), ("size", 0.08), ("spray", 0.005)]),
    set(ins::UNISON, "festival", &[("voices", 9.0), ("detune", 32.0)]),
    set(ins::UNISON, "gentle chorus", &[("voices", 3.0), ("detune", 9.0), ("blend", 0.5)]),
    set(ins::FM_OP, "bell", &[("ratio", 11.0), ("fm", 0.6)]),
    set(ins::FM_OP, "electric keys", &[("ratio", 3.0), ("fm", 0.25), ("feedback", 0.05)]),
    set(ins::FM_OP, "growl", &[("ratio", 1.0), ("feedback", 0.6)]),
    set(ins::STRING, "nylon", &[("pick", 0.14), ("bright", 0.35), ("decay", 1.6)]),
    set(ins::STRING, "steel", &[("pick", 0.08), ("bright", 0.9), ("decay", 6.0)]),
    set(ins::STRING, "muted", &[("decay", 0.25), ("bright", 0.4)]),
    set(ins::FILTER, "dark low pass", &[("cutoff", 420.0), ("res", 0.15), ("amount", 0.2)]),
    set(ins::FILTER, "squelch", &[("cutoff", 380.0), ("res", 0.82), ("amount", 0.85)]),
    set(ins::FILTER, "telephone", &[("mode", 1.0), ("cutoff", 1400.0), ("res", 0.5), ("amount", 0.0)]),
    set(ins::FILTER, "clear the lows", &[("mode", 2.0), ("cutoff", 180.0), ("res", 0.05), ("amount", 0.0)]),
    set(ins::ADSR, "pluck", &[("a", 0.002), ("d", 0.16), ("s", 0.05), ("r", 0.15)]),
    set(ins::ADSR, "organ", &[("a", 0.004), ("d", 0.1), ("s", 1.0), ("r", 0.06)]),
    set(ins::ADSR, "slow swell", &[("a", 1.2), ("d", 1.0), ("s", 0.8), ("r", 2.2)]),
    set(ins::ADSR, "stab", &[("a", 0.002), ("d", 0.3), ("s", 0.2), ("r", 0.08)]),
    set(ins::LFO, "vibrato", &[("wave", 0.0), ("rate", 5.5), ("depth", 0.12)]),
    set(ins::LFO, "slow drift", &[("wave", 1.0), ("rate", 0.12), ("depth", 0.6)]),
    set(
        ins::LFO,
        "trance gate",
        &[("wave", 3.0), ("rate", 8.0), ("sync", 2.0), ("len", sat_dsp::sync::length("1/16")), ("depth", 1.0)],
    ),
    set(fx::FX_FILTER, "dark low pass", &[("cutoff", 900.0), ("res", 0.15)]),
    set(fx::FX_FILTER, "clear the lows", &[("mode", 2.0), ("cutoff", 160.0), ("res", 0.05)]),
    set(fx::EQ, "air", &[("high", 6.0)]),
    set(fx::EQ, "warm", &[("low", 4.0), ("mid", -1.0), ("freq", 600.0), ("high", -3.0)]),
    set(fx::EQ, "scooped", &[("low", 4.0), ("mid", -7.0), ("freq", 700.0), ("high", 4.0)]),
    set(
        fx::PEQ,
        "room for the kick",
        &[("b1.on", 2.0), ("b1.freq", 35.0), ("b2.freq", 60.0), ("b2.shape", 0.0), ("b2.q", 1.4), ("b2.gain", -5.0)],
    ),
    set(fx::PEQ, "clear the mud", &[("b1.on", 2.0), ("b1.freq", 60.0), ("b3.freq", 280.0), ("b3.gain", -4.0)]),
    set(
        fx::PEQ,
        "vocal up front",
        &[
            ("b1.on", 2.0),
            ("b1.freq", 90.0),
            ("b3.gain", -2.5),
            ("b4.freq", 3200.0),
            ("b4.gain", 2.5),
            ("b5.gain", 2.0),
        ],
    ),
    set(
        fx::COMP,
        "drum glue",
        &[("thresh", -16.0), ("ratio", 2.0), ("attack", 0.03), ("release", 0.12), ("makeup", 2.0)],
    ),
    set(
        fx::COMP,
        "smash",
        &[("thresh", -36.0), ("ratio", 12.0), ("attack", 0.001), ("release", 0.06), ("makeup", 10.0)],
    ),
    set(
        fx::COMP,
        "vocal level",
        &[("thresh", -24.0), ("ratio", 3.5), ("attack", 0.006), ("release", 0.2), ("makeup", 5.0)],
    ),
    set(fx::AMP, "glassy clean", &[("type", 0.0), ("gain", 0.25), ("treble", 0.6), ("cab", 1.0)]),
    set(fx::AMP, "edge of breakup", &[("type", 1.0), ("gain", 0.2), ("cab", 2.0)]),
    set(fx::AMP, "singing lead", &[("type", 2.0), ("gain", 0.55), ("mid", 0.65)]),
    set(fx::AMP, "tight metal", &[("type", 2.0), ("gain", 0.45), ("bass", 0.6), ("mid", 0.35), ("presence", 0.6)]),
    set(fx::AMP, "bass stack", &[("type", 3.0), ("gain", 0.4), ("cab", 4.0)]),
    set(fx::DRIVE, "tape warmth", &[("drive", 6.0), ("tone", 7000.0)]),
    set(fx::DRIVE, "fuzz", &[("drive", 30.0), ("bias", 0.3), ("tone", 5000.0), ("level", -6.0)]),
    set(fx::DRIVE, "parallel dirt", &[("drive", 22.0), ("mix", 0.35)]),
    set(fx::TAPE, "new reel", &[("drive", 8.0), ("wow", 0.05), ("flutter", 0.05), ("wear", 0.1)]),
    set(
        fx::TAPE,
        "old cassette",
        &[("drive", 9.0), ("wow", 0.45), ("flutter", 0.4), ("wear", 0.6), ("drops", 0.15), ("hiss", -46.0)],
    ),
    set(
        fx::TAPE,
        "left in the sun",
        &[("drive", 12.0), ("wow", 1.0), ("flutter", 0.3), ("wear", 0.8), ("drops", 0.6), ("hiss", -42.0)],
    ),
    set(fx::TAPE, "only the wobble", &[("drive", 0.0), ("wow", 0.5), ("flutter", 0.25), ("wear", 0.0)]),
    set(fx::CRUSH, "old sampler", &[("bits", 12.0), ("rate", 26_000.0)]),
    set(fx::CRUSH, "broken toy", &[("bits", 5.0), ("rate", 5000.0)]),
    set(fx::DELAY, "dotted eighth", &[("sync", 1.0), ("len", sat_dsp::sync::length("1/8.")), ("feedback", 0.5)]),
    set(fx::DELAY, "slapback", &[("time", 0.09), ("feedback", 0.1), ("mix", 0.35)]),
    set(fx::DELAY, "dub", &[("time", 0.5), ("feedback", 0.82), ("tone", 1800.0), ("mix", 0.4)]),
    set(fx::REVERB, "small room", &[("size", 0.2), ("decay", 0.6), ("pre", 0.005), ("mix", 0.2)]),
    set(fx::REVERB, "plate", &[("size", 0.45), ("decay", 1.8), ("mix", 0.28)]),
    set(fx::HALL, "cathedral", &[("size", 0.95), ("decay", 9.0), ("pre", 0.06), ("damp", 4200.0), ("mix", 0.4)]),
    set(fx::HALL, "dark plate", &[("size", 0.4), ("decay", 2.2), ("damp", 2800.0)]),
    set(fx::CONVOLUTION, "small bedroom", &[("space", 0.0), ("mix", 0.25)]),
    set(fx::CONVOLUTION, "railway tunnel", &[("space", 1.0), ("size", 1.5), ("lowcut", 160.0), ("mix", 0.35)]),
    set(fx::CONVOLUTION, "frozen cathedral", &[("space", 4.0), ("size", 2.5), ("lowcut", 200.0), ("mix", 0.6)]),
    set(fx::CONVOLUTION, "vocal plate", &[("space", 5.0), ("decay", 0.6), ("pre", 0.03), ("lowcut", 220.0)]),
    set(fx::CONVOLUTION, "surf guitar", &[("space", 6.0), ("mix", 0.4)]),
    set(fx::CONVOLUTION, "swelling in", &[("space", 3.0), ("dir", 1.0), ("decay", 0.5), ("mix", 0.6)]),
    set(fx::CHORUS, "wide", &[("rate", 0.4), ("depth", 0.7), ("mix", 0.5)]),
    set(fx::CHORUS, "seasick", &[("rate", 2.6), ("depth", 1.0), ("mix", 0.7)]),
];

/// The settings of module kind `kind`, as indices into [`SETTINGS`].
pub fn settings_of(kind: &str) -> impl Iterator<Item = usize> {
    SETTINGS.iter().enumerate().filter(move |(_, s)| s.kind == kind).map(|(i, _)| i)
}

impl Setting {
    /// All of the module's knobs with this setting.
    pub fn params(&self) -> im::OrdMap<String, f32> {
        with(self.kind, self.knobs)
    }

    /// Ops that turn `module` (of the same kind) to this setting; a bypass
    /// and anything that is not a knob stay.
    pub fn load_ops(&self, module: ModuleId) -> Vec<Op> {
        let params = self.params();
        let op = |p: &crate::ParamSpec| {
            let value = params.get(p.key).copied().unwrap_or(p.default);
            Op::SetValue { target: sat_doc::ParamTarget::Module { module, param: p.key.into() }, value }
        };
        let bands = if self.kind == fx::PEQ { crate::peq::BANDS } else { 0 };
        // (a band that is not there needs no more than that)
        let band = |i: usize| {
            let n = if params.contains_key(crate::peq::key(i, crate::peq::ON)) { crate::peq::BAND.len() } else { 1 };
            crate::peq::BAND[..n].iter().filter_map(move |s| crate::peq::spec(crate::peq::key(i, s.key)))
        };
        crate::params_of(self.kind).iter().chain((0..bands).flat_map(band)).map(op).collect()
    }
}

fn with(kind: &str, knobs: Knobs) -> im::OrdMap<String, f32> {
    crate::params_with(kind, knobs)
}

/// A whole sound: what a track's instrument and effects become.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sound {
    /// Its name.
    pub name: &'static str,
    /// What it is for, then words that describe it.
    pub tags: &'static [&'static str],
    /// The recorded instrument its multisampler plays (see [`sat_library`]).
    pub recorded: Option<&'static str>,
    /// Its oscillators (mixed), or one instrument that plays notes itself.
    pub osc: &'static [(&'static str, Knobs)],
    /// The filter: cutoff, resonance and how far the envelope opens it.
    pub filter: [f32; 3],
    /// Attack, decay, sustain and release.
    pub env: [f32; 4],
    /// Its output level in dB, so that all of them are about as loud.
    pub level: f32,
    /// Its effects, in order.
    pub fx: &'static [(&'static str, Knobs)],
}

const PLAIN: [f32; 3] = [20_000.0, 0.0, 0.0];
const GATE: [f32; 4] = [0.002, 0.1, 1.0, 0.1];

/// The sounds, by what they are for.
pub const SOUNDS: &[Sound] = &[
    Sound {
        name: "rubber bass",
        tags: &["bass", "warm", "short"],
        recorded: None,
        osc: &[(ins::VCO, &[("wave", 2.0)])],
        filter: [380.0, 0.45, 0.7],
        env: [0.003, 0.16, 0.15, 0.08],
        level: 5.0,
        fx: &[],
    },
    Sound {
        name: "round sub",
        tags: &["bass", "dark", "long"],
        recorded: None,
        osc: &[(ins::VCO, &[("wave", 0.0)])],
        filter: [300.0, 0.1, 0.1],
        env: [0.01, 0.3, 0.9, 0.12],
        level: -3.0,
        fx: &[],
    },
    Sound {
        name: "reese",
        tags: &["bass", "dark", "wide"],
        recorded: None,
        osc: &[(ins::VCO, &[("fine", -14.0)]), (ins::VCO, &[("fine", 14.0), ("level", 0.9)])],
        filter: [700.0, 0.2, 0.15],
        env: [0.01, 0.3, 0.9, 0.2],
        level: -2.0,
        fx: &[(fx::DRIVE, &[("drive", 14.0), ("level", -4.0)])],
    },
    Sound {
        name: "long 808",
        tags: &["bass", "dark", "long"],
        recorded: None,
        osc: &[(ins::BASS_808, &[("decay", 3.0), ("punch", 12.0), ("drive", 0.5)])],
        filter: PLAIN,
        env: GATE,
        level: -9.0,
        fx: &[(fx::DRIVE, &[("drive", 4.0)])],
    },
    Sound {
        name: "acid line",
        tags: &["bass", "bright", "short"],
        recorded: None,
        osc: &[(ins::VCO, &[("wave", 3.0)])],
        filter: [520.0, 0.8, 0.9],
        env: [0.002, 0.2, 0.1, 0.06],
        level: 5.0,
        fx: &[(fx::DRIVE, &[("drive", 18.0), ("level", -8.0)])],
    },
    Sound {
        name: "picked bass guitar",
        tags: &["bass", "warm", "real"],
        osc: &[(ins::GUITAR, &[("type", 3.0), ("play", 1.0), ("pick", 0.5), ("pickup", 0.5), ("vib", 8.0)])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::AMP, &[("type", 3.0), ("gain", 0.4), ("cab", 4.0)])],
        recorded: None,
    },
    Sound {
        name: "singing lead guitar",
        tags: &["lead", "bright", "real"],
        osc: &[(ins::GUITAR, &[("play", 1.0), ("pickup", 0.75), ("pick", 0.7), ("vib", 34.0)])],
        filter: PLAIN,
        env: GATE,
        level: 3.0,
        fx: &[
            (fx::AMP, &[("type", 2.0), ("gain", 0.55), ("mid", 0.65), ("cab", 3.0)]),
            (fx::DELAY, &[("mix", 0.16), ("feedback", 0.3)]),
            (fx::REVERB, &[("mix", 0.14)]),
        ],
        recorded: None,
    },
    Sound {
        name: "heavy rhythm guitar",
        tags: &["pluck", "dark", "real"],
        osc: &[(ins::GUITAR, &[("pickup", 0.95), ("pick", 0.9), ("strum", 0.002), ("vib", 0.0)])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::AMP, &[("type", 2.0), ("gain", 0.4), ("bass", 0.6), ("mid", 0.4), ("cab", 3.0)])],
        recorded: None,
    },
    Sound {
        name: "clean electric guitar",
        tags: &["pluck", "warm", "real"],
        osc: &[(ins::GUITAR, &[("pickup", 0.2), ("pick", 0.55), ("vib", 10.0)])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[
            (fx::AMP, &[("type", 0.0), ("gain", 0.4), ("cab", 1.0)]),
            (fx::CHORUS, &[("rate", 0.5), ("mix", 0.2)]),
            (fx::REVERB, &[("mix", 0.2)]),
        ],
        recorded: None,
    },
    Sound {
        name: "steel acoustic guitar",
        tags: &["pluck", "bright", "real"],
        osc: &[(ins::GUITAR, &[("type", 1.0), ("pickup", 0.4), ("vib", 6.0)])],
        filter: PLAIN,
        env: GATE,
        level: 2.0,
        fx: &[(fx::REVERB, &[("mix", 0.1)])],
        recorded: None,
    },
    Sound {
        name: "nylon guitar",
        tags: &["pluck", "warm", "real"],
        osc: &[(ins::GUITAR, &[("type", 2.0), ("pickup", 0.3), ("pick", 0.35), ("pos", 0.2), ("vib", 10.0)])],
        filter: PLAIN,
        env: GATE,
        level: 4.0,
        fx: &[(fx::REVERB, &[("mix", 0.14)])],
        recorded: None,
    },
    Sound {
        name: "glass keys",
        tags: &["keys", "bright", "long"],
        recorded: None,
        osc: &[(ins::WAVETABLE, &[("table", 4.0), ("pos", 0.3)]), (ins::FM_OP, &[("ratio", 12.0), ("level", 0.4)])],
        filter: [5200.0, 0.1, 0.1],
        env: [0.002, 0.7, 0.25, 0.6],
        level: -3.0,
        fx: &[(fx::REVERB, &[])],
    },
    Sound {
        name: "felt keys",
        tags: &["keys", "warm", "short"],
        recorded: None,
        osc: &[(ins::STRING, &[("bright", 0.3)])],
        filter: [1300.0, 0.1, 0.3],
        env: [0.004, 0.5, 0.2, 0.3],
        level: 6.0,
        fx: &[(fx::REVERB, &[("mix", 0.2)])],
    },
    Sound {
        name: "tape organ",
        tags: &["keys", "warm", "long"],
        recorded: None,
        osc: &[(ins::VCO, &[("wave", 1.0)]), (ins::VCO, &[("wave", 3.0), ("tune", 12.0), ("level", 0.5)])],
        filter: [1500.0, 0.1, 0.0],
        env: [0.02, 0.2, 0.9, 0.15],
        level: -8.0,
        fx: &[(fx::CHORUS, &[("rate", 0.6), ("mix", 0.35)])],
    },
    Sound {
        name: "slow air",
        tags: &["pad", "warm", "wide"],
        recorded: None,
        osc: &[(ins::WAVETABLE, &[("pos", 0.15), ("voices", 5.0), ("detune", 26.0)])],
        filter: [1100.0, 0.1, 0.3],
        env: [0.7, 1.2, 0.8, 1.6],
        level: -5.0,
        fx: &[(fx::HALL, &[("mix", 0.35)])],
    },
    Sound {
        name: "night strings",
        tags: &["pad", "dark", "wide"],
        recorded: None,
        osc: &[(ins::UNISON, &[("voices", 7.0), ("detune", 24.0)])],
        filter: [620.0, 0.2, 0.4],
        env: [0.4, 1.0, 0.7, 1.2],
        level: -4.0,
        fx: &[(fx::HALL, &[("mix", 0.3)])],
    },
    Sound {
        name: "bright saw",
        tags: &["lead", "bright", "wide"],
        recorded: None,
        osc: &[(ins::VCO, &[("fine", -10.0)]), (ins::VCO, &[("fine", 10.0)])],
        filter: [5200.0, 0.2, 0.2],
        env: [0.004, 0.3, 0.7, 0.2],
        level: -2.0,
        fx: &[(fx::DELAY, &[("mix", 0.22)])],
    },
    Sound {
        name: "hollow square",
        tags: &["lead", "warm", "short"],
        recorded: None,
        osc: &[(ins::VCO, &[("wave", 3.0)])],
        filter: [1800.0, 0.3, 0.4],
        env: [0.004, 0.2, 0.5, 0.15],
        level: -1.0,
        fx: &[(fx::DELAY, &[("mix", 0.2)])],
    },
    Sound {
        name: "nylon pluck",
        tags: &["pluck", "warm", "short"],
        recorded: None,
        osc: &[(ins::STRING, &[("pick", 0.12), ("decay", 1.8)])],
        filter: [2600.0, 0.1, 0.5],
        env: [0.002, 0.6, 0.05, 0.2],
        level: 6.0,
        fx: &[(fx::DELAY, &[("mix", 0.18)])],
    },
    Sound {
        name: "bit pluck",
        tags: &["pluck", "bright", "short"],
        recorded: None,
        osc: &[(ins::VCO, &[("wave", 3.0), ("pw", 0.2)])],
        filter: [3600.0, 0.4, 0.6],
        env: [0.002, 0.09, 0.02, 0.05],
        level: 0.0,
        fx: &[(fx::CRUSH, &[("bits", 7.0)]), (fx::DELAY, &[("mix", 0.2)])],
    },
    Sound {
        name: "tight kit",
        tags: &["drums", "bright", "short"],
        recorded: None,
        osc: &[(ins::DRUM_RACK, &[("decay", 0.6)])],
        filter: PLAIN,
        env: GATE,
        level: -5.0,
        fx: &[(fx::COMP, &[("thresh", -16.0), ("ratio", 2.0), ("makeup", 2.0)])],
    },
    Sound {
        name: "dusty kit",
        tags: &["drums", "dark", "long"],
        recorded: None,
        osc: &[(ins::DRUM_RACK, &[("decay", 1.4), ("tune", -2.0)])],
        filter: PLAIN,
        env: GATE,
        level: 2.0,
        fx: &[(fx::DRIVE, &[("drive", 10.0), ("tone", 5000.0), ("level", -4.0)]), (fx::EQ, &[("high", -4.0)])],
    },
    Sound {
        name: "grand piano",
        tags: &["keys", "real", "long"],
        recorded: Some("grand piano"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::REVERB, &[("mix", 0.12)])],
    },
    Sound {
        name: "upright piano",
        tags: &["keys", "real", "warm"],
        recorded: Some("upright piano"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 3.0,
        fx: &[(fx::REVERB, &[("mix", 0.14)])],
    },
    Sound {
        name: "soft piano",
        tags: &["keys", "real", "dark"],
        recorded: Some("grand piano"),
        osc: &[(ins::MULTI, &[("vel", 0.25), ("by", 1.0), ("dynamics", 0.0), ("attack", 0.006), ("release", 0.6)])],
        filter: PLAIN,
        env: GATE,
        level: 3.0,
        fx: &[(fx::FX_FILTER, &[("cutoff", 2400.0), ("res", 0.05)]), (fx::HALL, &[("mix", 0.25)])],
    },
    Sound {
        name: "frozen piano",
        tags: &["texture", "real", "wide"],
        recorded: Some("frozen piano"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 2.0,
        fx: &[(fx::HALL, &[("mix", 0.4)])],
    },
    Sound {
        name: "string haze",
        tags: &["texture", "real", "dark"],
        recorded: Some("string haze"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::HALL, &[("mix", 0.4)])],
    },
    Sound {
        name: "string section",
        tags: &["strings", "real", "wide"],
        recorded: Some("string section"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::HALL, &[("mix", 0.22)])],
    },
    Sound {
        name: "slow strings",
        tags: &["strings", "real", "long"],
        recorded: Some("string section"),
        osc: &[(ins::MULTI, &[("attack", 0.9), ("release", 1.8), ("vel", 0.3)])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::HALL, &[("mix", 0.35)])],
    },
    Sound {
        name: "short cellos",
        tags: &["strings", "real", "short"],
        recorded: Some("short cellos"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: -4.0,
        fx: &[(fx::REVERB, &[("mix", 0.22)])],
    },
    Sound {
        name: "french horn",
        tags: &["brass", "real", "warm"],
        recorded: Some("french horn"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 3.0,
        fx: &[(fx::HALL, &[("mix", 0.22)])],
    },
    Sound {
        name: "harp",
        tags: &["pluck", "real", "warm"],
        recorded: Some("harp"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::HALL, &[("mix", 0.18)])],
    },
    Sound {
        name: "harp echoes",
        tags: &["pluck", "real", "wide"],
        recorded: Some("harp"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 2.0,
        fx: &[
            (fx::DELAY, &[("sync", 1.0), ("len", sat_dsp::sync::length("1/8.")), ("feedback", 0.45), ("mix", 0.3)]),
            (fx::HALL, &[("mix", 0.25)]),
        ],
    },
    Sound {
        name: "zither",
        tags: &["pluck", "real", "bright"],
        recorded: Some("zither"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::HALL, &[("mix", 0.15)])],
    },
    Sound {
        name: "marimba",
        tags: &["mallet", "real", "warm"],
        recorded: Some("marimba"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::REVERB, &[("mix", 0.16)])],
    },
    Sound {
        name: "glockenspiel",
        tags: &["bells", "real", "bright"],
        recorded: Some("glockenspiel"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::HALL, &[("mix", 0.22)])],
    },
    Sound {
        name: "erhu",
        tags: &["strings", "real", "bright"],
        recorded: Some("erhu"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::HALL, &[("mix", 0.2)])],
    },
    Sound {
        name: "flute",
        tags: &["winds", "real", "soft"],
        recorded: Some("flute"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::HALL, &[("mix", 0.22)])],
    },
    Sound {
        name: "classical guitar",
        tags: &["pluck", "real", "warm"],
        recorded: Some("classical guitar"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[(fx::REVERB, &[("mix", 0.14)])],
    },
    Sound {
        name: "electric bass",
        tags: &["bass", "real", "warm"],
        recorded: Some("electric bass"),
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 2.0,
        fx: &[(fx::COMP, &[("thresh", -18.0), ("ratio", 3.0), ("makeup", 3.0)])],
    },
    Sound {
        name: "real kit",
        tags: &["drums", "real", "short"],
        recorded: Some("drum kit"),
        osc: &[(ins::MULTI, &[("blend", 0.0)])],
        filter: PLAIN,
        env: GATE,
        level: 4.0,
        fx: &[(fx::COMP, &[("thresh", -14.0), ("ratio", 2.0), ("makeup", 1.0)]), (fx::REVERB, &[("mix", 0.08)])],
    },
];

/// Card width plus the gap between cards.
const STEP: f32 = 196.0;

fn add(ops: &mut Vec<Op>, grid: ZoneId, kind: &str, knobs: Knobs, pos: (f32, f32)) -> ModuleId {
    let id = ModuleId::new();
    let name = crate::label_of(kind).to_string();
    ops.push(Op::AddModule { id, grid, kind: kind.into(), name, params: with(kind, knobs), pos });
    id
}

fn cable(ops: &mut Vec<Op>, from: (ModuleId, &str), to: (ModuleId, &str)) {
    ops.push(Op::Connect { id: CableId::new(), from: PortRef::new(from.0, from.1), to: PortRef::new(to.0, to.1) });
}

/// Ops that make recorded instrument `x` the sound of `track`, as
/// [`Sound::ops`] does.
pub fn play_recorded(doc: &Document, track: TrackId, x: Instrument) -> Vec<Op> {
    let plain = Sound {
        name: "",
        tags: &[],
        recorded: None,
        osc: &[(ins::MULTI, &[])],
        filter: PLAIN,
        env: GATE,
        level: 0.0,
        fx: &[],
    };
    plain.build(doc, track, Some(x))
}

impl Sound {
    /// Is it played by one module that takes notes itself (a drum rack, an 808)?
    fn native(&self) -> bool {
        self.osc.first().is_some_and(|(k, _)| ins::plays(k))
    }

    /// Ops that make this the sound of `track`: its instrument and first
    /// effects make way for new ones, and whatever played the old
    /// instrument plays this one. The notes, clips and mixer stay.
    pub fn ops(&self, doc: &Document, track: TrackId) -> Vec<Op> {
        self.build(doc, track, self.recorded.and_then(keymap::recorded))
    }

    fn build(&self, doc: &Document, track: TrackId, recorded: Option<Instrument>) -> Vec<Op> {
        let Some(t) = doc.tracks.get(&track) else { return Vec::new() };
        let (Some(zone), Some(fx_zone)) = (t.instrument_zone, t.fx_zones.front().copied()) else {
            return Vec::new();
        };
        let old: Vec<ModuleId> = doc.modules_on(zone).chain(doc.modules_on(fx_zone)).map(|m| m.id).collect();
        // what played the old instrument
        let played_by = crate::feeds(doc, track);
        let mut ops: Vec<Op> = old.into_iter().map(|id| Op::RemoveModule { id }).collect();
        if self.native() {
            let (kind, knobs) = self.osc[0];
            let id = add(&mut ops, zone, kind, knobs, (0.0, 0.0));
            if let Some(mut x) = recorded {
                x.knobs.extend(knobs.iter().copied());
                x.name = if self.name.is_empty() { x.name } else { self.name.into() };
                ops.extend(keymap::load(doc, id, x));
            }
        } else {
            self.voice(&mut ops, zone);
        }
        for mut op in fx::chain(fx_zone, self.fx) {
            if let Op::AddModule { kind, params, .. } = &mut op
                && kind == fx::FX_OUT
            {
                params.insert("level".into(), self.level);
            }
            ops.push(op);
        }
        // plays this one
        let mut after = doc.clone();
        if ops.iter().all(|op| sat_doc::apply(&mut after, op.clone()).is_ok()) {
            let feeds = played_by.into_iter().flat_map(|m| crate::feed_ops(&after, track, m));
            ops.extend(feeds.collect::<Vec<_>>());
        }
        ins::plug_in(doc, &mut ops);
        ops
    }

    /// Adds its voice patch to `zone`.
    fn voice(&self, ops: &mut Vec<Op>, zone: ZoneId) {
        let at = |x: f32, y: f32| (x * STEP, y);
        let osc: Vec<ModuleId> = (self.osc.iter().enumerate())
            .map(|(i, (kind, knobs))| add(ops, zone, kind, knobs, at(0.0, i as f32 * 300.0)))
            .collect();
        let mut x = 1.0;
        let source = if osc.len() > 1 {
            let mix = add(ops, zone, ins::MIXER, &[("g2", 0.0)], at(x, 0.0));
            for (o, port) in osc.iter().zip(["1", "2", "3"]) {
                cable(ops, (*o, "out"), (mix, port));
            }
            x += 1.0;
            mix
        } else {
            osc[0]
        };
        let filter = add(ops, zone, ins::FILTER, &[], at(x, 0.0));
        let vca = add(ops, zone, ins::VCA, &[], at(x + 1.0, 0.0));
        let out = add(ops, zone, ins::VOICE_OUT, &[], at(x + 2.0, 0.0));
        let env = add(ops, zone, ins::ADSR, &[], at(x, 300.0));
        let values = |id: ModuleId, keys: &[&str], v: &[f32]| -> Vec<Op> {
            keys.iter()
                .zip(v)
                .map(|(k, v)| Op::SetValue {
                    target: sat_doc::ParamTarget::Module { module: id, param: k.to_string() },
                    value: *v,
                })
                .collect()
        };
        ops.extend(values(filter, &["cutoff", "res", "amount"], &self.filter));
        ops.extend(values(env, &["a", "d", "s", "r"], &self.env));
        cable(ops, (source, "out"), (filter, "in"));
        cable(ops, (filter, "out"), (vca, "in"));
        cable(ops, (vca, "out"), (out, "in"));
        cable(ops, (env, "env"), (vca, "cv"));
        cable(ops, (env, "env"), (filter, "cutoff"));
    }

    /// One cycle or so of what it sounds like, -1 to 1, for a picture:
    /// `n` points of its wave through its filter, fading if it is short.
    pub fn picture(&self, n: usize) -> Vec<f32> {
        let (kind, knobs) = self.osc[0];
        let get = |k: &str| {
            knobs
                .iter()
                .find(|(x, _)| *x == k)
                .map_or_else(|| crate::spec(kind, k).map_or(0.0, |s| s.default), |(_, v)| *v)
        };
        // drums and an 808 are hits
        let recorded = self.recorded.is_some();
        let held = ["strings", "brass", "winds", "texture"].contains(&self.tags[0]) && !self.tags.contains(&"short");
        let hit = self.native() && (!recorded || self.tags[0] == "drums");
        let fades = hit || recorded && !held || kind == ins::STRING || self.env[2] < 0.3;
        let wave = match kind {
            ins::VCO => get("wave").round() as u32,
            ins::BASS_808 | ins::DRUM_RACK => 0,
            ins::FM_OP | ins::MULTI => 4,
            ins::WAVETABLE if get("table") > 0.0 => 4,
            _ => 2,
        };
        let partial = |h: usize| -> f32 {
            let odd = h % 2 == 1;
            let a = match wave {
                2 => 1.0 / h as f32,
                3 if odd => 1.0 / h as f32,
                1 if odd => 1.0 / (h * h) as f32,
                4 => [1.0, 0.0, 0.5, 0.0, 0.0, 0.3].get(h - 1).copied().unwrap_or(0.0),
                _ if h == 1 => 1.0,
                _ => 0.0,
            };
            a / (1.0 + (h as f32 * 220.0 / self.filter[0]).powi(2))
        };
        let cycles = if hit { 9.0 } else { 4.0 };
        let mut out: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / n.max(1) as f32;
                // a hit falls in pitch
                let u = if hit { cycles * t.sqrt() } else { cycles * t };
                let y: f32 = (1..13).map(|h| partial(h) * (std::f32::consts::TAU * u * h as f32).sin()).sum();
                y * if fades { (-2.6 * t).exp() } else { 1.0 }
            })
            .collect();
        let top = out.iter().fold(1e-6f32, |a, v| a.max(v.abs()));
        out.iter_mut().for_each(|v| *v /= top);
        out
    }
}

/// How a [`Pattern`] makes its notes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Play {
    /// A euclid: note, pulses, rotation and accents of each lane, over 16 steps.
    Lanes(&'static [(u8, u8, u8, u8)]),
    /// A chord builder: degrees of the key as sevenths, rhythm and octave.
    Chords(&'static [u8], u8, u8),
    /// A turing machine: density, lowest note, range and chance to change.
    Turing(f32, u8, u8, f32),
    /// A piano roll: a bar of sixteenths as (step, length, scale degree,
    /// velocity), from the key's root in the second octave.
    Roll(&'static [(u8, u8, i8, f32)]),
}

/// A ready-made pattern of notes, in the song's scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pattern {
    /// Its name.
    pub name: &'static str,
    /// What it is for, then words that describe it.
    pub tags: &'static [&'static str],
    /// How many bars long it is.
    pub bars: i64,
    /// What makes the notes.
    pub play: Play,
}

const fn pat(name: &'static str, tags: &'static [&'static str], bars: i64, play: Play) -> Pattern {
    Pattern { name, tags, bars, play }
}

/// The patterns, by what they are for.
pub const PATTERNS: &[Pattern] = &[
    pat("four on the floor", &["drums", "steady"], 1, Play::Lanes(&[(36, 4, 0, 0), (38, 2, 4, 0), (42, 4, 2, 0)])),
    pat("tresillo", &["drums", "broken"], 1, Play::Lanes(&[(36, 3, 0, 1), (38, 2, 4, 0), (42, 8, 0, 4)])),
    pat("broken beat", &["drums", "broken"], 1, Play::Lanes(&[(36, 5, 3, 2), (38, 2, 4, 0), (42, 11, 0, 4)])),
    pat("half time", &["drums", "sparse"], 1, Play::Lanes(&[(36, 2, 0, 0), (38, 1, 8, 0), (42, 8, 0, 2)])),
    pat(
        "walking octaves",
        &["bass", "busy"],
        2,
        Play::Roll(&[
            (0, 2, 0, 0.9),
            (2, 1, 7, 0.6),
            (4, 2, 0, 0.8),
            (6, 1, 7, 0.6),
            (8, 2, 4, 0.85),
            (10, 1, 7, 0.6),
            (12, 2, 2, 0.8),
            (14, 1, 4, 0.7),
        ]),
    ),
    pat("held roots", &["bass", "sparse"], 2, Play::Roll(&[(0, 10, 0, 0.9), (10, 6, 4, 0.75)])),
    pat("slow sevenths", &["chords", "sparse"], 4, Play::Chords(&[0, 5, 2, 6], 0, 4)),
    pat("off-beat stabs", &["chords", "busy"], 4, Play::Chords(&[0, 3, 5, 4], 4, 4)),
    pat("rolling arp", &["chords", "busy"], 4, Play::Chords(&[0, 2, 5, 4], 7, 5)),
    pat("drifting line", &["melody", "sparse"], 2, Play::Turing(0.35, 69, 12, 0.1)),
    pat("restless line", &["melody", "busy"], 2, Play::Turing(0.85, 72, 19, 0.3)),
];

impl Pattern {
    /// The kind of module that plays it.
    pub fn kind(&self) -> &'static str {
        match self.play {
            Play::Lanes(_) => crate::EUCLID,
            Play::Chords(..) => chords::CHORD_BUILDER,
            Play::Turing(..) => crate::TURING,
            Play::Roll(_) => crate::PIANO_ROLL,
        }
    }

    /// Ops that add it to `track` as a new looping clip, in bars `bar` long.
    /// Its notes come from a module of its own at `pos` (or the piano roll
    /// no clip has yet). Returns the clip too.
    pub fn ops(&self, doc: &Document, track: TrackId, bar: Ticks, pos: (f32, f32)) -> Option<(ClipId, Vec<Op>)> {
        let t = doc.tracks.get(&track).filter(|t| t.kind == TrackKind::Track)?;
        let zone = t.source_zone?;
        let kind = self.kind();
        let length = Ticks(bar.0.max(1) * self.bars);
        let clip = ClipId::new();
        let mut ops = vec![Op::AddClip {
            id: clip,
            track,
            name: self.name.into(),
            color: t.color,
            length,
            looped: true,
            seed: 1,
        }];
        let roll = doc.modules_on(zone).find(|m| m.kind == crate::PIANO_ROLL).map(|m| m.id);
        let module = match roll.filter(|_| kind == crate::PIANO_ROLL) {
            Some(m) => m,
            None => {
                let id = ModuleId::new();
                let name =
                    if kind == crate::PIANO_ROLL { crate::label_of(kind).to_string() } else { self.name.to_string() };
                ops.push(Op::AddModule { id, grid: zone, kind: kind.into(), name, params: self.params(doc.key), pos });
                id
            }
        };
        ops.extend(crate::blocks::play_new(doc, track, module, kind, clip));
        match self.play {
            Play::Chords(degrees, ..) => {
                let steps: Vec<chords::Step> = degrees.iter().map(|d| chords::Step::Degree(*d, 4)).collect();
                ops.push(Op::WriteChords { module, clip, chords: chords::lay_out(&steps, length) });
            }
            Play::Roll(_) => {
                ops.push(Op::WritePattern { module, clip, notes: self.roll(doc.key, bar).into_iter().collect() });
            }
            _ => {}
        }
        Some((clip, ops))
    }

    fn params(&self, key: Key) -> im::OrdMap<String, f32> {
        let mut v = crate::default_params(self.kind());
        let mut put = |k: String, x: f32| {
            v.insert(k, x);
        };
        match self.play {
            Play::Lanes(lanes) => {
                put(euclid::LANES.into(), lanes.len() as f32);
                for (i, (note, hits, rot, acc)) in lanes.iter().enumerate() {
                    for (k, x) in [("note", *note), ("steps", 16), ("hits", *hits), ("rot", *rot), ("acc", *acc)] {
                        put(euclid::key(i, k), x as f32);
                    }
                }
            }
            Play::Chords(_, rhythm, octave) => {
                put("rhythm".into(), rhythm as f32);
                put("octave".into(), octave as f32);
            }
            Play::Turing(dens, low, range, change) => {
                let low = low as i32 - (low as i32 - key.root as i32).rem_euclid(12);
                for (k, x) in
                    [("dens", dens), ("low", low as f32), ("range", range as f32), ("change", change), ("steps", 16.0)]
                {
                    put(k.into(), x);
                }
            }
            Play::Roll(_) => {}
        }
        v
    }

    fn roll(&self, key: Key, bar: Ticks) -> Vec<Note> {
        let Play::Roll(steps) = self.play else { return Vec::new() };
        // a chromatic project reads as minor here: degrees need a scale
        let degrees = scale::degrees(if key.scale == 0 { 2 } else { key.scale as usize });
        let n = degrees.len() as i32;
        let sixteenth = PPQ / 4;
        let mut out = Vec::new();
        for b in 0..self.bars {
            for (at, len, degree, velocity) in steps {
                let start = *at as i64 * sixteenth;
                if start >= bar.0 {
                    continue;
                }
                let d = *degree as i32;
                // the seventh degree up is the octave, however many notes the scale has
                let up = if d == 7 { 12 } else { degrees[d.rem_euclid(n) as usize] as i32 + 12 * d.div_euclid(n) };
                out.push(Note {
                    start: Ticks(b * bar.0 + start),
                    len: Ticks((*len as i64 * sixteenth).min(bar.0 - start)),
                    pitch: (36 + key.root as i32 + up).clamp(0, 127) as u8,
                    velocity: *velocity,
                    chance: 1.0,
                    expr: Expr::default(),
                });
            }
        }
        out
    }

    /// The notes it plays on a track of its own in `key`, and its length:
    /// for a picture, and to hear it before adding it.
    pub fn notes(&self, key: Key, bar: Ticks) -> (Vec<Note>, Ticks) {
        let mut doc = Document::new(1);
        let (track, op) = Op::add_track("t", None, 0);
        let done = sat_doc::apply(&mut doc, op).and_then(|_| sat_doc::apply(&mut doc, Op::SetKey { key }));
        let Some((clip, ops)) = done.ok().and_then(|_| self.ops(&doc, track, bar, (0.0, 0.0))) else {
            return (Vec::new(), bar);
        };
        for op in ops {
            if sat_doc::apply(&mut doc, op).is_err() {
                return (Vec::new(), bar);
            }
        }
        (crate::clip_notes(&doc, clip), Ticks(bar.0 * self.bars))
    }
}

/// What a track is for, read from the notes of `clip`: "drums", "bass",
/// "pad" or "lead", or nothing when it plays none.
pub fn role(doc: &Document, clip: ClipId) -> Option<&'static str> {
    let c = doc.clips.get(&clip)?;
    let kinds =
        |k: &str| crate::clip_sources(doc, clip).iter().any(|m| doc.modules.get(m).is_some_and(|m| m.kind == k));
    let zone = doc.tracks.get(&c.track)?.instrument_zone;
    let rack = zone.is_some_and(|z| doc.modules_on(z).any(|m| m.kind == ins::DRUM_RACK));
    if rack || kinds(crate::EUCLID) {
        return Some("drums");
    }
    if kinds(chords::CHORD_BUILDER) {
        return Some("pad");
    }
    let notes = crate::clip_notes(doc, clip);
    if notes.is_empty() {
        return None;
    }
    let mean = notes.iter().map(|n| n.pitch as f32).sum::<f32>() / notes.len() as f32;
    Some(if mean < 50.0 { "bass" } else { "lead" })
}

/// Module kinds that often come after `kind` in a patch.
pub fn next_after(kind: &str) -> &'static [&'static str] {
    use notefx::{ARP, GROOVE, SCALE, VELOCITY};
    match kind {
        crate::PIANO_ROLL | crate::TURING => &[SCALE, GROOVE, ARP, VELOCITY],
        crate::EUCLID => &[GROOVE, VELOCITY, notefx::CHANCE],
        chords::CHORD_BUILDER => &[ARP, VELOCITY],
        SCALE | notefx::TRANSPOSE => &[ARP, VELOCITY],
        ARP | notefx::CHORD => &[VELOCITY, SCALE],
        ins::VCO | ins::UNISON | ins::NOISE => &[ins::FILTER, ins::MIXER, ins::FOLD],
        ins::WAVETABLE | ins::GRANULAR | ins::FM_OP | ins::STRING => &[ins::FILTER, ins::MIXER, ins::LFO],
        ins::MIXER => &[ins::FILTER, ins::FOLD],
        ins::FILTER => &[ins::ADSR, ins::LFO, ins::VCA],
        ins::ADSR => &[ins::VCA, ins::FILTER],
        ins::LFO | ins::RANDOM => &[ins::ATTEN, ins::SLEW],
        ins::CLOCK => &[ins::CLOCK_DIV, ins::COUNT, ins::ADSR],
        ins::CLOCK_DIV | ins::PULSE | ins::CHANCE_GATE => &[ins::ADSR, ins::SAMPLE_HOLD, ins::COUNT],
        ins::COUNT | ins::SAMPLE_HOLD => &[ins::QUANTIZE, ins::MATH],
        ins::MULTI => &[fx::EQ, fx::HALL, fx::DELAY],
        ins::DRUM_RACK | ins::SAMPLER => &[fx::COMP, fx::PEQ, fx::DRIVE],
        ins::BASS_808 => &[fx::DRIVE, fx::PEQ, fx::COMP],
        ins::GUITAR => &[fx::AMP, fx::DELAY, fx::REVERB],
        ins::VCA | ins::VOICE_OUT => &[fx::EQ, fx::DELAY, fx::REVERB],
        fx::EQ | fx::PEQ => &[fx::COMP, fx::REVERB],
        fx::COMP | fx::GATE => &[fx::EQ, fx::LIMITER],
        fx::DRIVE | fx::TAPE | fx::CRUSH => &[fx::EQ, fx::FX_FILTER],
        fx::AMP => &[fx::DELAY, fx::REVERB, fx::EQ],
        fx::DELAY | fx::FILTER_DELAY => &[fx::REVERB, fx::EQ],
        fx::REVERB | fx::HALL | fx::CONVOLUTION => &[fx::EQ, fx::UTILITY],
        fx::FX_IN => &[fx::EQ, fx::COMP],
        fx::CHORUS | fx::FLANGER | fx::PHASER | fx::TREMOLO => &[fx::DELAY, fx::REVERB],
        _ => &[],
    }
}

/// The ports a signal goes through `kind` by: the first audio input and
/// output.
fn through(kind: &str) -> Option<(&'static str, &'static str)> {
    // what is split into bands needs putting together again, and a voice out
    // is the end of the patch
    if [ins::BANDS, fx::BAND_SPLIT, ins::VOICE_OUT].contains(&kind) {
        return None;
    }
    let ports = crate::ports(kind);
    let input = ports.iter().find(|p| p.input && p.kind == crate::PortKind::Audio)?;
    let output = ports.iter().find(|p| !p.input && p.kind == input.kind)?;
    Some((input.key, output.key))
}

/// Ops that wire module `new` (of `kind`, added in the same batch to the
/// zone of `after`) in right behind `after`: it takes what `after` puts
/// out, and feeds whatever that fed in the zone. `None` when the signal
/// can't go through it.
pub fn insert_after(doc: &Document, after: &Module, new: ModuleId, kind: &str) -> Option<Vec<Op>> {
    if notefx::is_processor(kind) {
        return notes_after(doc, after, new, kind);
    }
    let (input, output) = through(kind)?;
    let sort = crate::ports(kind).iter().find(|p| p.key == input)?.kind;
    if after.kind == ins::VOICE_OUT {
        return None;
    }
    let from = crate::ports(&after.kind).iter().find(|p| !p.input && p.kind == sort)?;
    let out = PortRef::new(after.id, from.key);
    let mut ops = Vec::new();
    let new_out = PortRef::new(new, output);
    for k in doc.cables.values().filter(|k| k.from == out) {
        let to = &k.to;
        let Some(m) = doc.modules.get(&to.module) else { continue };
        // audio on its way to an effect of its own keeps its cable; on its way
        // into the effects (straight, or through a mix there) it goes through
        // the new module
        let kind_to = crate::ports(&m.kind).iter().find(|p| p.key == to.port).map(|p| p.kind);
        if kind_to == Some(sort) && (m.zone == after.zone || ins::enters(doc, m)) {
            ops.push(Op::Disconnect { id: k.id });
            ops.push(Op::Connect { id: CableId::new(), from: new_out.clone(), to: k.to.clone() });
        }
    }
    ops.push(Op::Connect { id: CableId::new(), from: out, to: PortRef::new(new, input) });
    Some(ops)
}

/// [`insert_after`] for a note processor: it takes the notes of `after`, and
/// its signals go wherever those of `after` went (a ring's gate stays).
fn notes_after(doc: &Document, after: &Module, new: ModuleId, kind: &str) -> Option<Vec<Op>> {
    let side = notefx::sides(kind).first()?;
    let links = crate::wires::links(&after.kind, kind, side);
    if links.is_empty() || !crate::gives_notes(&after.kind) {
        return None;
    }
    let mut ops = Vec::new();
    let connect = |from: PortRef, to: PortRef| Op::Connect { id: CableId::new(), from, to };
    for (out, input) in links {
        let from = PortRef::new(after.id, out);
        for k in doc.cables.values().filter(|k| k.from == from) {
            ops.push(Op::Disconnect { id: k.id });
            ops.push(connect(PortRef::new(new, out), k.to.clone()));
        }
        ops.push(connect(from, PortRef::new(new, input)));
    }
    Some(ops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::apply;

    fn track() -> (Document, TrackId) {
        let mut doc = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut doc, op).unwrap();
        (doc, t)
    }

    fn all(doc: &mut Document, ops: Vec<Op>) {
        for op in ops {
            apply(doc, op).unwrap();
        }
    }

    #[test]
    fn settings_only_turn_knobs_there_are() {
        for s in SETTINGS {
            for (k, v) in s.knobs {
                let spec = crate::spec(s.kind, k).unwrap_or_else(|| panic!("{} {}: no knob {k}", s.kind, s.name));
                assert_eq!(spec.clamp(*v), *v, "{} {} {k}", s.kind, s.name);
            }
        }
        for s in SOUNDS {
            for (kind, knobs) in s.osc.iter().chain(s.fx) {
                for (k, v) in *knobs {
                    let spec = crate::spec(kind, k).unwrap_or_else(|| panic!("{}: no knob {k}", s.name));
                    assert_eq!(spec.clamp(*v), *v, "{} {k}", s.name);
                }
            }
        }
    }

    #[test]
    fn a_sound_takes_over_a_track_and_keeps_its_notes() {
        let (mut doc, t) = track();
        let ops = SOUNDS[0].ops(&doc, t);
        all(&mut doc, ops);
        let (clip, ops) = PATTERNS[4].ops(&doc, t, Ticks(PPQ * 4), (0.0, 0.0)).unwrap();
        all(&mut doc, ops);
        let before = crate::clip_notes(&doc, clip);
        assert!(before.len() >= 8);
        for s in SOUNDS {
            let ops = s.ops(&doc, t);
            all(&mut doc, ops);
            assert_eq!(crate::clip_notes(&doc, clip), before, "{}", s.name);
            assert_eq!(doc.note_feeds(t).len(), 1, "{}: still cabled in", s.name);
            let n = doc.modules_on(doc.tracks[&t].instrument_zone.unwrap()).count();
            assert_eq!(n, if s.native() { 1 } else { 4 + s.osc.len() + usize::from(s.osc.len() > 1) });
            assert!(s.picture(64).iter().all(|v| v.abs() <= 1.0));
        }
    }

    #[test]
    fn patterns_play_in_key_and_leave_other_clips_alone() {
        let key = Key { root: 9, scale: 2 };
        let bar = Ticks(PPQ * 4);
        for p in PATTERNS {
            let (notes, len) = p.notes(key, bar);
            assert!(!notes.is_empty(), "{}", p.name);
            assert_eq!(len.0, bar.0 * p.bars);
            assert!(notes.iter().all(|n| n.start.0 < len.0));
            if p.tags[0] != "drums" {
                assert!(notes.iter().all(|n| scale::contains(n.pitch as i32, 9, 2)), "{}", p.name);
            }
            // three beats to the bar
            let (short, len) = p.notes(key, Ticks(PPQ * 3));
            assert!(short.iter().all(|n| n.start.0 < len.0), "{}", p.name);
        }
        let (mut doc, t) = track();
        let mut clips = Vec::new();
        for p in PATTERNS {
            let (c, ops) = p.ops(&doc, t, bar, (0.0, 0.0)).unwrap();
            all(&mut doc, ops);
            clips.push((c, crate::clip_notes(&doc, c)));
        }
        for (c, notes) in clips {
            assert_eq!(crate::clip_sources(&doc, c).len(), 1);
            assert_eq!(crate::clip_notes(&doc, c), notes);
        }
    }

    #[test]
    fn a_module_goes_in_behind_another() {
        let (mut doc, t) = track();
        let ops = SOUNDS[0].ops(&doc, t);
        all(&mut doc, ops);
        let (clip, ops) = PATTERNS[4].ops(&doc, t, Ticks(PPQ * 4), (0.0, 0.0)).unwrap();
        all(&mut doc, ops);
        let find = |doc: &Document, k: &str| doc.modules.values().find(|m| m.kind == k).cloned().unwrap();
        let put = |doc: &mut Document, after: &str, kind: &str| {
            let after = find(doc, after);
            let (id, op) = crate::add_module(doc, after.zone, kind, (0.0, 0.0));
            let mut ops = vec![op];
            ops.extend(insert_after(doc, &after, id, kind).unwrap());
            all(doc, ops);
            id
        };
        let into = |doc: &Document, m: ModuleId| -> Vec<ModuleId> {
            doc.cables.values().filter(|k| k.from.module == m).map(|k| k.to.module).collect()
        };
        // notes: the clip now plays the arp, which plays the roll
        let arp = put(&mut doc, crate::PIANO_ROLL, notefx::ARP);
        assert_eq!(crate::clip_sources(&doc, clip), vec![arp]);
        assert_eq!(into(&doc, find(&doc, crate::PIANO_ROLL).id), vec![arp; 3]);
        assert!(into(&doc, arp).contains(&find(&doc, ins::ADSR).id));
        assert!(!crate::clip_notes(&doc, clip).is_empty());
        // audio in a voice patch, and in the effects
        let fold = put(&mut doc, ins::VCO, ins::FOLD);
        assert_eq!(into(&doc, find(&doc, ins::VCO).id), vec![fold]);
        assert_eq!(into(&doc, fold), vec![find(&doc, ins::FILTER).id]);
        let eq = put(&mut doc, fx::FX_IN, fx::EQ);
        assert_eq!(into(&doc, eq), vec![find(&doc, fx::FX_OUT).id]);
        // an envelope has nothing to pass on
        let vco = find(&doc, ins::VCO);
        assert!(insert_after(&doc, &vco, ModuleId::new(), ins::ADSR).is_none());
    }
}
