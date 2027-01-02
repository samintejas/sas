//! Fx-grid modules: the track's audio comes in at `in`, runs through effects
//! wired in any order (splits and mixes included) and leaves at `out`, ahead
//! of the mixer strip. A grid without both ends passes audio through.
//!
//! Parameter order here is the order the engine reads them in; every effect
//! also has a `bypass` switch, read as engine parameter [`BYPASS_INDEX`].

use sat_doc::{CableId, Document, ModuleId, Op, PortRef, ZoneId};

use crate::spec::{FX_SYNCS, ParamSpec, Unit, len, p, sync, synced};
use crate::{PortKind, PortSpec};

/// Where the track's audio enters.
pub const FX_IN: &str = "fx_in";
/// Where the audio leaves for the mixer strip.
pub const FX_OUT: &str = "fx_out";
/// Three-band eq.
pub const EQ: &str = "eq";
/// Parametric eq: as many bands as wanted, see [`crate::peq`].
pub const PEQ: &str = "parametric_eq";
/// Compressor with a side-chain input.
pub const COMP: &str = "comp";
/// Stereo delay.
pub const DELAY: &str = "delay";
/// Reverb.
pub const REVERB: &str = "reverb";
/// Lush hall reverb (feedback delay network).
pub const HALL: &str = "hall";
/// Convolution reverb: a recorded space, or the module's own sound as one.
pub const CONVOLUTION: &str = "convolution";
/// Its parameter that picks the space (the last choice, [`OWN_SPACE`], is
/// the module's own sound).
pub const SPACE: &str = "space";
/// [`SPACE`]'s value for the module's own sound.
pub const OWN_SPACE: usize = sat_dsp::spaces::SPACES.len() - 1;
/// Ping-pong delay with a resonant filter on the echoes.
pub const FILTER_DELAY: &str = "filter_delay";
/// Saturation.
pub const DRIVE: &str = "drive";
/// A guitar amplifier and its cabinet.
pub const AMP: &str = "amp";
/// A worn tape machine: wobble, soft saturation, dull highs, dropouts, hiss.
pub const TAPE: &str = "tape";
/// Peak limiter.
pub const LIMITER: &str = "limiter";
/// Stereo filter.
pub const FX_FILTER: &str = "fx_filter";
/// Chorus.
pub const CHORUS: &str = "chorus";
/// Flanger.
pub const FLANGER: &str = "flanger";
/// Phaser.
pub const PHASER: &str = "phaser";
/// Tremolo and auto-pan.
pub const TREMOLO: &str = "tremolo";
/// Bit crusher.
pub const CRUSH: &str = "crush";
/// Noise gate with a side-chain input.
pub const GATE: &str = "gate";
/// Gain, pan, width and polarity.
pub const UTILITY: &str = "utility";
/// Ring modulator with a carrier input.
pub const RING_MOD: &str = "ring_mod";
/// One input to two outputs.
pub const SPLIT: &str = "split";
/// Up to [`MIX_INS`] inputs to one output, each with a level. One that leads
/// into the way in is part of it (see [`crate::instrument::enters`]).
pub const MERGE: &str = "merge";
/// Most inputs of a mix.
pub const MIX_INS: usize = 8;
/// The parameter that says how many of them a mix shows.
pub const INPUTS: &str = "ins";

/// How many inputs the mix `m` shows.
pub fn mix_ins(m: &sat_doc::Module) -> usize {
    m.params.get(INPUTS).map_or(2, |v| v.round().clamp(1.0, MIX_INS as f32) as usize)
}

/// The input of a mix that knob `key` is the level of (0-based).
pub fn mix_knob(key: &str) -> Option<usize> {
    key.strip_prefix('g')?.parse::<usize>().ok()?.checked_sub(1)
}

/// Passes audio through and sends it to a bus every track can hear.
pub const FX_SEND: &str = "fx_send";
/// Hears a bus, a block late.
pub const FX_RECEIVE: &str = "fx_receive";
/// A hosted plugin (its path is the module's `plugin`). Its seven
/// knobs drive the plugin parameters named by `plugin_knobs` (none named:
/// its first seven), 0–1 across each one's
/// range.
pub const PLUGIN: &str = "clap";

/// Splits a sound into what is below and above a frequency.
pub const BAND_SPLIT: &str = "band_split";
/// Moves the pitch.
pub const PITCH: &str = "pitch_shift";
/// An lfo that moves the effects' knobs.
pub const FX_LFO: &str = "fx_lfo";
/// Random values that move them.
pub const FX_RANDOM: &str = "fx_random";
/// The level of the audio going in, to move them.
pub const FX_FOLLOWER: &str = "fx_follower";

/// Is it a modulator among the effects?
pub fn modulates(kind: &str) -> bool {
    [FX_LFO, FX_RANDOM, FX_FOLLOWER].contains(&kind)
}

/// Shows the wave of the audio passing through.
pub const SCOPE: &str = "scope";
/// Shows its spectrum.
pub const SPECTRUM: &str = "spectrum";
/// Shows its level over the last seconds.
pub const HISTORY: &str = "level_history";
/// Shows how wide the audio is, where in the field it sits and whether its
/// sides agree.
pub const STEREO: &str = "stereo_image";
/// Shows the note the audio is at, and how far off it is.
pub const TUNER: &str = "tuner";
/// Text to remember things by; no audio goes through it.
pub const NOTES: &str = "notes";

/// A scope pinned to the panel: it shows the output its `watch` names, of
/// any module on the track. It is not in the patch, and nothing goes
/// through it.
pub const SIGNAL: &str = "signal";

/// Is it one of the modules the quick-tweak panel can show? None of them
/// changes the sound, so their order never matters.
pub fn for_panel(kind: &str) -> bool {
    shows_audio(kind) || kind == NOTES || kind == SIGNAL
}

/// Does it show several signals over each other?
pub fn compares(kind: &str) -> bool {
    [SCOPE, SPECTRUM, HISTORY].contains(&kind)
}

/// Does it show the audio passing through?
pub fn shows_audio(kind: &str) -> bool {
    [SCOPE, SPECTRUM, HISTORY, STEREO, TUNER].contains(&kind)
}

/// The parameter key of the bypass switch.
pub const BYPASS: &str = "bypass";
/// The engine parameter index the bypass switch is sent to.
pub const BYPASS_INDEX: u8 = 15;

/// Fx modules that can be added: kind and label.
pub const MODULES: [(&str, &str); 39] = [
    (FX_IN, "in"),
    (EQ, "eq"),
    (PEQ, "parametric eq"),
    (COMP, "comp"),
    (GATE, "gate"),
    (DRIVE, "drive"),
    (AMP, "amp"),
    (TAPE, "tape"),
    (CRUSH, "crush"),
    (FX_FILTER, "filter"),
    (CHORUS, "chorus"),
    (FLANGER, "flanger"),
    (PHASER, "phaser"),
    (TREMOLO, "tremolo"),
    (RING_MOD, "ring mod"),
    (DELAY, "delay"),
    (FILTER_DELAY, "filter delay"),
    (REVERB, "reverb"),
    (HALL, "hall"),
    (CONVOLUTION, "convolution"),
    (UTILITY, "utility"),
    (BAND_SPLIT, "band split"),
    (PITCH, "pitch shift"),
    (FX_LFO, "fx lfo"),
    (FX_RANDOM, "fx random"),
    (FX_FOLLOWER, "fx follower"),
    (LIMITER, "limiter"),
    (SPLIT, "split"),
    (MERGE, "mix"),
    (FX_SEND, "send"),
    (FX_RECEIVE, "receive"),
    (SCOPE, "scope"),
    (SPECTRUM, "spectrum"),
    (HISTORY, "level history"),
    (STEREO, "stereo image"),
    (TUNER, "tuner"),
    (NOTES, "notes"),
    (PLUGIN, "plugin"),
    (FX_OUT, "out"),
];

const fn input(key: &'static str) -> PortSpec {
    PortSpec { key, kind: PortKind::Audio, input: true }
}

const fn output(key: &'static str) -> PortSpec {
    PortSpec { key, kind: PortKind::Audio, input: false }
}

/// Ports of an fx module kind.
pub fn ports(kind: &str) -> &'static [PortSpec] {
    // it takes one cable: several are joined in a mix before it
    const IN_PORTS: [PortSpec; 2] = [input("in"), output("out")];
    const OUT_ONLY: [PortSpec; 1] = [output("out")];
    const OUT_PORTS: [PortSpec; 1] = [input("in")];
    const THROUGH: [PortSpec; 2] = [input("in"), output("out")];
    const LFO_PORTS: [PortSpec; 4] = {
        const fn port(key: &'static str, input: bool) -> PortSpec {
            PortSpec { key, kind: crate::PortKind::Mod, input }
        }
        [port("rate", true), port("sync", true), port("out", false), port("uni", false)]
    };
    // the first goes through, the others are only shown
    const COMPARE_PORTS: [PortSpec; MIX_INS + 1] = [
        output("out"),
        input("in"),
        input("2"),
        input("3"),
        input("4"),
        input("5"),
        input("6"),
        input("7"),
        input("8"),
    ];
    const COMP_PORTS: [PortSpec; 3] = [input("in"), input("side"), output("out")];
    const RING_PORTS: [PortSpec; 3] = [input("in"), input("carrier"), output("out")];
    const BAND_PORTS: [PortSpec; 3] = [input("in"), output("low"), output("high")];
    const SPLIT_PORTS: [PortSpec; 3] = [input("in"), output("a"), output("b")];
    const MERGE_PORTS: [PortSpec; MIX_INS + 1] =
        [output("out"), input("1"), input("2"), input("3"), input("4"), input("5"), input("6"), input("7"), input("8")];
    match kind {
        FX_IN => &IN_PORTS,
        FX_OUT => &OUT_PORTS,
        EQ | PEQ | DELAY | REVERB | HALL | CONVOLUTION | FILTER_DELAY | DRIVE | AMP | TAPE | LIMITER | FX_FILTER
        | CHORUS | FLANGER | PHASER | TREMOLO | CRUSH | PITCH | UTILITY | PLUGIN | FX_SEND | STEREO | TUNER => &THROUGH,
        SCOPE | SPECTRUM | HISTORY => &COMPARE_PORTS,
        FX_RECEIVE => &OUT_ONLY,
        COMP | GATE => &COMP_PORTS,
        RING_MOD => &RING_PORTS,
        SPLIT => &SPLIT_PORTS,
        BAND_SPLIT => &BAND_PORTS,
        MERGE => &MERGE_PORTS,
        FX_LFO => &LFO_PORTS,
        FX_RANDOM => crate::instrument::ports(crate::instrument::RANDOM),
        FX_FOLLOWER => &crate::instrument::FOLLOWER_PORTS,
        _ => &[],
    }
}

/// Parameters of an fx module kind, in engine order.
pub fn params(kind: &str) -> &'static [ParamSpec] {
    const IN_P: [ParamSpec; 2] =
        [p("trim", "trim", -24.0, 24.0, 0.0, Unit::Db), p("width", "width", 0.0, 2.0, 1.0, Unit::Percent)];
    const OUT_P: [ParamSpec; 1] = [p("level", "level", -24.0, 6.0, 0.0, Unit::Db)];
    const EQ_P: [ParamSpec; 4] = [
        p("low", "low", -15.0, 15.0, 0.0, Unit::Db),
        p("mid", "mid", -15.0, 15.0, 0.0, Unit::Db),
        p("high", "high", -15.0, 15.0, 0.0, Unit::Db),
        p("freq", "freq", 200.0, 8000.0, 1000.0, Unit::Hz),
    ];
    const PEQ_P: [ParamSpec; 1] = [p("level", "level", -24.0, 24.0, 0.0, Unit::Db)];
    const COMP_P: [ParamSpec; 5] = [
        p("thresh", "thresh", -50.0, 0.0, -18.0, Unit::Db),
        p("ratio", "ratio", 1.0, 20.0, 4.0, Unit::Ratio),
        p("attack", "attack", 0.0005, 0.1, 0.01, Unit::Seconds),
        p("release", "release", 0.01, 2.0, 0.15, Unit::Seconds),
        p("makeup", "makeup", 0.0, 24.0, 0.0, Unit::Db),
    ];
    const DELAY_P: [ParamSpec; 6] = [
        p("time", "time", 0.01, 2.0, 0.375, Unit::Seconds),
        p("feedback", "feedback", 0.0, 0.95, 0.35, Unit::Percent),
        p("tone", "tone", 500.0, 20_000.0, 6000.0, Unit::Hz),
        p("mix", "mix", 0.0, 1.0, 0.3, Unit::Percent),
        synced(FX_SYNCS),
        len("1/8."),
    ];
    const REVERB_P: [ParamSpec; 5] = [
        p("size", "size", 0.0, 1.0, 0.6, Unit::Percent),
        p("decay", "decay", 0.2, 10.0, 2.4, Unit::Seconds),
        p("pre", "pre", 0.001, 0.25, 0.02, Unit::Seconds),
        p("lowcut", "lowcut", 20.0, 1000.0, 300.0, Unit::Hz),
        p("mix", "mix", 0.0, 1.0, 0.3, Unit::Percent),
    ];
    const HALL_P: [ParamSpec; 7] = [
        p("size", "size", 0.0, 1.0, 0.7, Unit::Percent),
        p("decay", "decay", 0.3, 20.0, 3.5, Unit::Seconds),
        p("pre", "pre", 0.0, 0.25, 0.025, Unit::Seconds),
        p("damp", "damp", 500.0, 20_000.0, 6500.0, Unit::Hz),
        p("mod", "mod", 0.0, 1.0, 0.5, Unit::Percent),
        p("width", "width", 0.0, 1.0, 1.0, Unit::Percent),
        p("mix", "mix", 0.0, 1.0, 0.3, Unit::Percent),
    ];
    const CONVOLUTION_P: [ParamSpec; 9] = [
        p(SPACE, "space", 0.0, OWN_SPACE as f32, 2.0, Unit::Choice(sat_dsp::spaces::SPACES)),
        p("size", "size", 0.25, 4.0, 1.0, Unit::Percent),
        p("decay", "decay", 0.1, 1.0, 1.0, Unit::Percent),
        p("pre", "pre", 0.0, sat_dsp::convolve::MAX_PRE, 0.0, Unit::Seconds),
        p("lowcut", "lowcut", 20.0, 1000.0, 100.0, Unit::Hz),
        p("damp", "damp", 500.0, 20_000.0, 20_000.0, Unit::Hz),
        p("width", "width", 0.0, 2.0, 1.0, Unit::Percent),
        p("dir", "direction", 0.0, 1.0, 0.0, Unit::Choice(&["forward", "backward"])),
        p("mix", "mix", 0.0, 1.0, 0.3, Unit::Percent),
    ];
    const FILTER_DELAY_P: [ParamSpec; 9] = [
        p("time", "time", 0.01, 2.0, 0.375, Unit::Seconds),
        p("feedback", "feedback", 0.0, 1.1, 0.45, Unit::Percent),
        p("mode", "mode", 0.0, 2.0, 1.0, Unit::Choice(&["lp", "bp", "hp"])),
        p("cutoff", "cutoff", 20.0, 20_000.0, 1500.0, Unit::Hz),
        p("res", "res", 0.0, 0.95, 0.3, Unit::Percent),
        p("ping", "ping-pong", 0.0, 1.0, 1.0, Unit::Percent),
        p("mix", "mix", 0.0, 1.0, 0.3, Unit::Percent),
        synced(FX_SYNCS),
        len("1/8."),
    ];
    const AMP_P: [ParamSpec; 10] = [
        p("type", "type", 0.0, 3.0, 1.0, Unit::Choice(sat_dsp::amp::AMPS)),
        p("gain", "gain", 0.0, 1.0, 0.5, Unit::Percent),
        p("bass", "bass", 0.0, 1.0, 0.5, Unit::Percent),
        p("mid", "mid", 0.0, 1.0, 0.5, Unit::Percent),
        p("treble", "treble", 0.0, 1.0, 0.5, Unit::Percent),
        p("presence", "presence", 0.0, 1.0, 0.4, Unit::Percent),
        p("cab", "cabinet", 0.0, 4.0, 3.0, Unit::Choice(sat_dsp::amp::CABS)),
        p("mic", "mic", 0.0, 1.0, 0.5, Unit::Percent),
        p("level", "level", -36.0, 12.0, 0.0, Unit::Db),
        p("mix", "mix", 0.0, 1.0, 1.0, Unit::Percent),
    ];
    const TAPE_P: [ParamSpec; 7] = [
        p("drive", "drive", 0.0, 24.0, 6.0, Unit::Db),
        p("wow", "wow", 0.0, 1.0, 0.25, Unit::Percent),
        p("flutter", "flutter", 0.0, 1.0, 0.2, Unit::Percent),
        p("wear", "wear", 0.0, 1.0, 0.3, Unit::Percent),
        p("drops", "dropouts", 0.0, 1.0, 0.0, Unit::Percent),
        p("hiss", "hiss", -60.0, -20.0, -60.0, Unit::Db),
        p("level", "level", -24.0, 12.0, 0.0, Unit::Db),
    ];
    const DRIVE_P: [ParamSpec; 5] = [
        p("drive", "drive", 0.0, 36.0, 6.0, Unit::Db),
        p("bias", "bias", -1.0, 1.0, 0.0, Unit::Bipolar),
        p("tone", "tone", 500.0, 20_000.0, 12_000.0, Unit::Hz),
        p("level", "level", -24.0, 6.0, 0.0, Unit::Db),
        p("mix", "mix", 0.0, 1.0, 1.0, Unit::Percent),
    ];
    const LIMITER_P: [ParamSpec; 2] =
        [p("ceiling", "ceiling", -12.0, 0.0, -0.3, Unit::Db), p("release", "release", 0.01, 1.0, 0.08, Unit::Seconds)];
    const FILTER_P: [ParamSpec; 3] = [
        p("mode", "mode", 0.0, 2.0, 0.0, Unit::Choice(&["lp", "bp", "hp"])),
        p("cutoff", "cutoff", 20.0, 20_000.0, 8000.0, Unit::Hz),
        p("res", "res", 0.0, 1.0, 0.1, Unit::Percent),
    ];
    const CHORUS_P: [ParamSpec; 7] = [
        p("rate", "rate", 0.05, 5.0, 0.8, Unit::Hz),
        p("depth", "depth", 0.0, 1.0, 0.5, Unit::Percent),
        p("delay", "delay", 0.002, 0.04, 0.012, Unit::Seconds),
        p("spread", "spread", 0.0, 1.0, 1.0, Unit::Percent),
        p("mix", "mix", 0.0, 1.0, 0.5, Unit::Percent),
        sync(FX_SYNCS),
        len("1/2"),
    ];
    const FLANGER_P: [ParamSpec; 7] = [
        p("rate", "rate", 0.05, 5.0, 0.25, Unit::Hz),
        p("depth", "depth", 0.0, 1.0, 0.7, Unit::Percent),
        p("delay", "delay", 0.0005, 0.01, 0.002, Unit::Seconds),
        p("feedback", "feedback", -0.95, 0.95, 0.6, Unit::Bipolar),
        p("mix", "mix", 0.0, 1.0, 0.5, Unit::Percent),
        sync(FX_SYNCS),
        len("2 bars"),
    ];
    const PHASER_P: [ParamSpec; 8] = [
        p("rate", "rate", 0.05, 5.0, 0.4, Unit::Hz),
        p("depth", "depth", 0.0, 1.0, 0.8, Unit::Percent),
        p("freq", "freq", 100.0, 4000.0, 800.0, Unit::Hz),
        p("feedback", "feedback", 0.0, 0.95, 0.5, Unit::Percent),
        p("stages", "stages", 2.0, 12.0, 6.0, Unit::Int),
        p("mix", "mix", 0.0, 1.0, 1.0, Unit::Percent),
        sync(FX_SYNCS),
        len("1 bar"),
    ];
    const TREMOLO_P: [ParamSpec; 6] = [
        p("rate", "rate", 0.1, 20.0, 4.0, Unit::Hz),
        p("depth", "depth", 0.0, 1.0, 0.5, Unit::Percent),
        p("wave", "wave", 0.0, 2.0, 0.0, Unit::Choice(&["sine", "tri", "square"])),
        p("stereo", "pan", 0.0, 1.0, 0.0, Unit::Percent),
        sync(FX_SYNCS),
        len("1/8"),
    ];
    const CRUSH_P: [ParamSpec; 3] = [
        p("bits", "bits", 1.0, 16.0, 8.0, Unit::Int),
        p("rate", "rate", 200.0, 48_000.0, 12_000.0, Unit::Hz),
        p("mix", "mix", 0.0, 1.0, 1.0, Unit::Percent),
    ];
    const GATE_P: [ParamSpec; 5] = [
        p("thresh", "thresh", -80.0, 0.0, -40.0, Unit::Db),
        p("attack", "attack", 0.0001, 0.05, 0.001, Unit::Seconds),
        p("hold", "hold", 0.001, 0.5, 0.02, Unit::Seconds),
        p("release", "release", 0.005, 2.0, 0.1, Unit::Seconds),
        p("range", "range", -80.0, 0.0, -80.0, Unit::Db),
    ];
    const UTILITY_P: [ParamSpec; 4] = [
        p("gain", "gain", -60.0, 24.0, 0.0, Unit::Db),
        p("pan", "pan", -1.0, 1.0, 0.0, Unit::Pan),
        p("width", "width", 0.0, 2.0, 1.0, Unit::Percent),
        p("invert", "invert", 0.0, 3.0, 0.0, Unit::Choice(&["off", "left", "right", "both"])),
    ];
    const RING_P: [ParamSpec; 2] =
        [p("freq", "freq", 1.0, 5000.0, 200.0, Unit::Hz), p("mix", "mix", 0.0, 1.0, 0.5, Unit::Percent)];
    const BAND_P: [ParamSpec; 1] = [p("freq", "freq", 30.0, 16_000.0, 200.0, Unit::Hz)];
    const PITCH_P: [ParamSpec; 4] = [
        p("semis", "semis", -24.0, 24.0, 12.0, Unit::Semis),
        p("cents", "cents", -100.0, 100.0, 0.0, Unit::Number),
        p("grain", "grain", 0.01, 0.2, 0.06, Unit::Seconds),
        p("mix", "mix", 0.0, 1.0, 1.0, Unit::Percent),
    ];
    const SPLIT_P: [ParamSpec; 1] = [p("balance", "a · b", 0.0, 1.0, 0.5, Unit::Percent)];
    const MERGE_P: [ParamSpec; MIX_INS + 1] = [
        p("g1", "1", -60.0, 6.0, 0.0, Unit::Db),
        p("g2", "2", -60.0, 6.0, 0.0, Unit::Db),
        p("g3", "3", -60.0, 6.0, 0.0, Unit::Db),
        p("g4", "4", -60.0, 6.0, 0.0, Unit::Db),
        p("g5", "5", -60.0, 6.0, 0.0, Unit::Db),
        p("g6", "6", -60.0, 6.0, 0.0, Unit::Db),
        p("g7", "7", -60.0, 6.0, 0.0, Unit::Db),
        p("g8", "8", -60.0, 6.0, 0.0, Unit::Db),
        p(INPUTS, "inputs", 1.0, MIX_INS as f32, 2.0, Unit::Int),
    ];
    use crate::instrument::PLUGIN_P;
    const LFO_P: [ParamSpec; 5] = [
        p("rate", "rate", 0.05, 30.0, 1.0, Unit::Hz),
        p("wave", "wave", 0.0, 3.0, 0.0, Unit::Choice(&["sine", "tri", "saw", "square"])),
        p("depth", "depth", 0.0, 1.0, 1.0, Unit::Percent),
        sync(FX_SYNCS),
        len("1 bar"),
    ];
    const RANDOM_P: [ParamSpec; 4] = [
        p("rate", "rate", 0.05, 50.0, 4.0, Unit::Hz),
        p("depth", "depth", 0.0, 1.0, 1.0, Unit::Percent),
        sync(FX_SYNCS),
        len("1/8"),
    ];
    match kind {
        FX_IN => &IN_P,
        FX_OUT => &OUT_P,
        EQ => &EQ_P,
        PEQ => &PEQ_P,
        COMP => &COMP_P,
        DELAY => &DELAY_P,
        REVERB => &REVERB_P,
        HALL => &HALL_P,
        CONVOLUTION => &CONVOLUTION_P,
        FILTER_DELAY => &FILTER_DELAY_P,
        DRIVE => &DRIVE_P,
        AMP => &AMP_P,
        TAPE => &TAPE_P,
        LIMITER => &LIMITER_P,
        FX_FILTER => &FILTER_P,
        SPLIT => &SPLIT_P,
        BAND_SPLIT => &BAND_P,
        PITCH => &PITCH_P,
        MERGE => &MERGE_P,
        CHORUS => &CHORUS_P,
        FLANGER => &FLANGER_P,
        PHASER => &PHASER_P,
        TREMOLO => &TREMOLO_P,
        CRUSH => &CRUSH_P,
        GATE => &GATE_P,
        UTILITY => &UTILITY_P,
        RING_MOD => &RING_P,
        FX_LFO => &LFO_P,
        FX_RANDOM => &RANDOM_P,
        FX_FOLLOWER => &crate::instrument::FOLLOWER_P,
        PLUGIN => &PLUGIN_P[1..],
        FX_SEND | FX_RECEIVE => &crate::bus::FX_BUS_P,
        _ => &[],
    }
}

/// Is `kind` an fx-grid module?
pub fn is_fx(kind: &str) -> bool {
    MODULES.iter().any(|(k, _)| *k == kind)
}

/// Can `kind` be bypassed (every fx module but the two ends)?
pub fn bypassable(kind: &str) -> bool {
    is_fx(kind) && ![FX_IN, FX_OUT, NOTES].contains(&kind)
}

/// Is the module bypassed?
pub fn bypassed(m: &sat_doc::Module) -> bool {
    m.params.get(BYPASS).is_some_and(|v| *v > 0.5)
}

/// Card width plus the gap between cards, for laying out chains.
pub(crate) const STEP: f32 = 196.0;

/// Ops that add an fx module of `kind` to `grid` and wire it into the chain
/// just before `out` (a modulator goes beside it). An empty grid first gets its `in` and `out`. Returns
/// the new module's id.
pub fn insert(doc: &Document, grid: ZoneId, kind: &str) -> (ModuleId, Vec<Op>) {
    let mut ops = Vec::new();
    let add = |ops: &mut Vec<Op>, kind: &str, pos: (f32, f32)| -> ModuleId {
        let id = ModuleId::new();
        let name = crate::label_of(kind).to_string();
        ops.push(Op::AddModule { id, grid, kind: kind.into(), name, params: crate::default_params(kind), pos });
        id
    };
    let find = |k: &str| doc.modules_on(grid).find(|m| m.kind == k).map(|m| (m.id, m.pos));
    let (fin, fout) = (find(FX_IN), find(FX_OUT));
    if modulates(kind) {
        // no part of the chain: under it, a follower hearing what comes in
        let row = doc.modules_on(grid).filter(|m| modulates(&m.kind)).map(|m| m.pos);
        let last = row.reduce(|a, b| if b.0 > a.0 { b } else { a });
        let under = fin.map_or((0.0, 270.0), |(_, (x, y))| (x, y + 270.0));
        let pos = last.map_or(under, |(x, y)| (x + 1.6 * STEP, y));
        let id = add(&mut ops, kind, pos);
        if let Some((fin, _)) = fin.filter(|_| kind == FX_FOLLOWER) {
            let to = PortRef::new(id, "in");
            ops.push(Op::Connect { id: CableId::new(), from: PortRef::new(fin, "out"), to });
        }
        return (id, ops);
    }
    if kind == FX_IN || kind == FX_OUT || ports(kind).is_empty() || (fin.is_none() && fout.is_some()) {
        // an end of its own, one no audio goes through, or a grid whose input
        // was removed: just add it
        let x = doc.modules_on(grid).map(|m| m.pos.0 + STEP).fold(0.0f32, f32::max);
        let id = add(&mut ops, kind, (x, 0.0));
        crate::instrument::plug_in(doc, &mut ops);
        return (id, ops);
    }
    let (fin, fin_new) = match fin {
        Some((id, _)) => (id, false),
        None => (add(&mut ops, FX_IN, (0.0, 0.0)), true),
    };
    let (out, out_pos) = match fout {
        Some(f) => f,
        None => {
            let id = add(&mut ops, FX_OUT, (STEP * 2.0, 0.0));
            (id, (STEP, 0.0))
        }
    };
    let id = add(&mut ops, kind, out_pos);
    // the bands of a split meet again in a merge
    let merge = (kind == BAND_SPLIT).then(|| add(&mut ops, MERGE, (out_pos.0 + STEP, out_pos.1)));
    let new_out = (out_pos.0 + if merge.is_some() { 2.0 * STEP } else { STEP }, out_pos.1);
    if fout.is_some() {
        ops.push(Op::MoveModule { id: out, pos: new_out });
    } else if let Some(Op::AddModule { pos, .. }) =
        ops.iter_mut().find(|o| matches!(o, Op::AddModule { id: i, .. } if *i == out))
    {
        *pos = new_out;
    }
    let first = |input: bool| ports(kind).iter().find(|p| p.input == input).map(|p| p.key).unwrap_or("in");
    let into_out = PortRef::new(out, "in");
    let feed = if fin_new || fout.is_none() {
        None
    } else {
        doc.cables_on(grid).find(|k| k.to == into_out).map(|k| (k.id, k.from.clone()))
    };
    let from = match feed {
        Some((cable, from)) => {
            ops.push(Op::Disconnect { id: cable });
            from
        }
        None => PortRef::new(fin, "out"),
    };
    ops.push(Op::Connect { id: CableId::new(), from, to: PortRef::new(id, first(true)) });
    let mut last = PortRef::new(id, first(false));
    if let Some(m) = merge {
        for (band, port) in [("low", "1"), ("high", "2")] {
            let to = PortRef::new(m, port);
            ops.push(Op::Connect { id: CableId::new(), from: PortRef::new(id, band), to });
        }
        last = PortRef::new(m, "out");
    }
    ops.push(Op::Connect { id: CableId::new(), from: last, to: into_out });
    crate::instrument::plug_in(doc, &mut ops);
    (id, ops)
}

/// Ops that remove module `id` and join up what it stood between: what fed
/// its first input feeds whatever its outputs did.
pub fn take_out(doc: &Document, id: ModuleId) -> Vec<Op> {
    let mut ops = vec![Op::RemoveModule { id }];
    let Some(m) = doc.modules.get(&id).filter(|m| !modulates(&m.kind)) else { return ops };
    let main = ports(&m.kind).iter().find(|p| p.input).map(|p| p.key);
    let on = || doc.cables.values().filter(|k| k.from.module != id);
    let feed: Vec<&PortRef> =
        on().filter(|k| k.to.module == id && Some(k.to.port.as_str()) == main).map(|k| &k.from).collect();
    for k in doc.cables.values().filter(|k| k.from.module == id) {
        if k.to.module != id {
            let join = |f: &&PortRef| Op::Connect { id: CableId::new(), from: (*f).clone(), to: k.to.clone() };
            ops.extend(feed.iter().map(join));
        }
    }
    ops
}

/// Ops that fill an empty fx `grid` with `in`, then `effects` (kind and
/// parameter overrides) in series, then `out`, laid out left to right.
#[allow(clippy::type_complexity)]
pub fn chain(grid: ZoneId, effects: &[(&str, &[(&str, f32)])]) -> Vec<Op> {
    let mut ops = Vec::new();
    let mut prev: Option<ModuleId> = None;
    let all =
        std::iter::once((FX_IN, &[][..])).chain(effects.iter().copied()).chain(std::iter::once((FX_OUT, &[][..])));
    for (i, (kind, overrides)) in all.enumerate() {
        let id = ModuleId::new();
        let params = crate::params_with(kind, overrides);
        let name = crate::label_of(kind).to_string();
        ops.push(Op::AddModule { id, grid, kind: kind.into(), name, params, pos: (i as f32 * STEP, 0.0) });
        if let Some(p) = prev {
            let from_port = if prev_kind_is_split(&ops, p) { "a" } else { "out" };
            let to_port = ports(kind).iter().find(|p| p.input).map_or("in", |p| p.key);
            ops.push(Op::Connect {
                id: CableId::new(),
                from: PortRef::new(p, from_port),
                to: PortRef::new(id, to_port),
            });
        }
        prev = Some(id);
    }
    ops
}

fn prev_kind_is_split(ops: &[Op], id: ModuleId) -> bool {
    ops.iter().any(|o| matches!(o, Op::AddModule { id: i, kind, .. } if *i == id && kind == SPLIT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::{TrackKind, apply};

    fn names(doc: &Document, grid: ZoneId) -> Vec<(String, String)> {
        let n = |id: ModuleId| doc.modules[&id].name.clone();
        let mut v: Vec<_> = doc.cables_on(grid).map(|k| (n(k.from.module), n(k.to.module))).collect();
        v.sort();
        v
    }

    #[test]
    fn chains_wire_in_series() {
        let mut doc = Document::new(1);
        let grid = doc.tracks[&doc.master].fx_zones[0];
        for op in chain(grid, &[(COMP, &[("ratio", 2.0)]), (LIMITER, &[])]) {
            apply(&mut doc, op).unwrap();
        }
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(names(&doc, grid), vec![s("comp", "limiter"), s("in", "comp"), s("limiter", "out")]);
        let comp = doc.modules_on(grid).find(|m| m.kind == COMP).unwrap();
        assert_eq!(comp.params["ratio"], 2.0);
    }

    #[test]
    fn inserting_builds_a_chain_before_out() {
        let mut doc = Document::new(1);
        let (t, op) = Op::add_bus(TrackKind::Return, "hall", None, 0);
        apply(&mut doc, op).unwrap();
        let grid = doc.tracks[&t].fx_zones[0];
        let (eq, ops) = insert(&doc, grid, EQ);
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(names(&doc, grid), vec![s("eq", "out"), s("in", "eq")]);
        let (_, ops) = insert(&doc, grid, REVERB);
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        assert_eq!(names(&doc, grid), vec![s("eq", "reverb"), s("in", "eq"), s("reverb", "out")]);
        // left to right, no overlaps
        let x = |k: &str| doc.modules_on(grid).find(|m| m.kind == k).unwrap().pos.0;
        assert!(x(FX_IN) < x(EQ) && x(EQ) < x(REVERB) && x(REVERB) < x(FX_OUT));
        assert_eq!(doc.modules[&eq].pos.0, STEP);
        // a comp goes in through its main input, not the side chain
        let (c, ops) = insert(&doc, grid, COMP);
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        assert!(doc.cables.values().any(|k| k.to == PortRef::new(c, "in")));
        // a band split brings a merge, so nothing is lost on the way
        let (b, ops) = insert(&doc, grid, BAND_SPLIT);
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        let merge = doc.modules_on(grid).find(|m| m.kind == MERGE).unwrap().id;
        assert_eq!(doc.cables.values().filter(|k| k.from.module == b).count(), 2);
        assert!(names(&doc, grid).contains(&s(&doc.modules[&merge].name, "out")));
        for k in doc.cables_on(grid) {
            let has = |p: &PortRef, input| {
                ports(&doc.modules[&p.module].kind).iter().any(|q| q.key == p.port && q.input == input)
            };
            let to = &k.to;
            assert!(has(&k.from, false) && has(to, true), "{k:?}");
        }
        for (k, _) in MODULES {
            for s in params(k) {
                assert!(s.min < s.max && (s.min..=s.max).contains(&s.default), "{k}.{}", s.key);
            }
            assert!(params(k).len() <= BYPASS_INDEX as usize, "{k}");
            assert_eq!(ports(k).is_empty(), k == NOTES, "{k}");
        }
    }
}
