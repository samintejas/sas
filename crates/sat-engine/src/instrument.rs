//! Instrument nodes: a voice patch that every voice runs, a drum rack, an
//! 808 bass, or a sampler.
//!
//! A [`Patch`] is a list of modules in dependency order. Each module reads
//! its inputs from, and writes its outputs to, a small per-voice register
//! file, so running a patch is a loop over modules per voice per sample with
//! no allocation. Unconnected inputs fall back to sensible defaults: an
//! oscillator's pitch follows the voice, a vca's cv is 1, an envelope's gate
//! is the voice's gate.
//!
//! Control signals are plain numbers: pitch in MIDI notes, gates and
//! envelopes 0–1, lfos and random -1–1 (scaled by depth). A signal is "high"
//! (for gates, triggers and logic) while it is above 0.

use sat_dsp::bass808::{self, Bass808};
use sat_dsp::drums::{self, Kit, Pad};
use sat_dsp::granular::{self, Cloud};
use sat_dsp::guitar::{self, Guitar};
use sat_dsp::osc::{self, StringParams, Unison, Wavetable};
use sat_dsp::sync::{SongAt, random_at};
use sat_dsp::{Adsr, AdsrParams, Mode, Noise, NoiseColor, Osc, Shape, Svf, db_gain, pan_gains, scale};

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};

use crate::bits::Bits;
use crate::control::{self, is_control};
use crate::latency::Line;
use crate::multi::{KeyMap, Multi};
use crate::plugged::{Late, Plugged};
use crate::rows::{On, Turn, control_step};
use crate::running::LivePart;
use crate::sampler::{Sample, Sampler};
use crate::sequencer::{Clocked, Cue, LOOK, Sequencer, SessionClip};
use crate::synth::NoteEvent;
use crate::touch::{Touch, TouchCurves};
use crate::transport::Transport;

/// A register: where a connected output is kept. A patch has as many as it
/// needs; every buffer is made to its size when it is built.
pub type Reg = u16;
/// Most parameters per module.
pub const MAX_PARAMS: usize = 16;
/// Voices a drum rack or a sampler has, and the fewest a patch has room for
/// (see [`Patch::room`]).
pub const MAX_VOICES: usize = 16;

/// How many voices a knob at `v` asks for ([`MAX_VOICES`] when it isn't set).
pub(crate) fn voices_set(v: f32) -> usize {
    if v < 1.0 { MAX_VOICES } else { v.round() as usize }
}
/// An unconnected input.
pub const NONE: Reg = Reg::MAX;
/// Most outputs per module.
pub const MAX_OUTS: usize = 7;
/// The parameter of a [`VKind::VoiceOut`] that keeps it out of the
/// instrument's output (> 0.5), so it is only heard in its own outputs.
pub const ASIDE: usize = 3;
/// Samples between modulation updates; values glide linearly in between.
pub const MOD_TICK: u32 = 16;

/// What a control lane (a source module sending CV) reads now.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cv {
    /// Gate (0/1), pitch (MIDI) and velocity.
    v: [f32; 3],
    /// Which of the lanes' notes it started last, counted from 1.
    at: u32,
}

impl Default for Cv {
    fn default() -> Cv {
        Cv { v: [0.0, 60.0, 0.0], at: 0 }
    }
}

/// A note source read in a patch (see [`VKind::Source`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    /// Its first feed (see [`NoteEvent::feed`]) and the one after its last.
    pub feeds: (u16, u16),
    /// Its control lane, counted from 1 (0: none).
    pub lane: u16,
    /// Its notes start voices.
    pub starts: bool,
    /// Its notes are made from the same ones as those that start voices (a
    /// scale on the pitch cable alone, say): a voice keeps to the one that
    /// started with its own, rather than hear whichever played last.
    pub with: bool,
    /// Only this one of its outputs is read, as the first (for an input
    /// cabled from a source of each clip); [`PITCH_UNIT`] is its pitch too.
    pub out: Option<u8>,
}

/// [`Node::out`] for the pitch as a knob hears it: 0–1 over C2–C7.
pub const PITCH_UNIT: u8 = 7;

fn unit_pitch(pitch: f32) -> f32 {
    ((pitch - 36.0) / 60.0).clamp(0.0, 1.0)
}

impl Node {
    /// Does a voice playing a note of `feed` play one of its notes?
    fn plays(&self, feed: u16) -> bool {
        (self.feeds.0..self.feeds.1).contains(&feed) || (feed == ANY_FEED && (self.starts || self.with))
    }

    fn at(&self, cv: &[Cv]) -> Option<Cv> {
        cv.get((self.lane as usize).checked_sub(1)?).copied()
    }

    /// Its signals in the voices that play others' notes.
    fn lane(&self, cv: &[Cv]) -> [f32; 8] {
        let c = self.at(cv).unwrap_or_default().v;
        let gate = if self.starts { 0.0 } else { c[0] * strength(c[2]) };
        [c[1], gate, c[2], 0.0, 1.0, 0.0, 0.0, unit_pitch(c[1])]
    }

    /// [`Node::lane`] in a voice that keeps to a note of `tied` (its pitch
    /// and velocity), bent by `bend`.
    fn kept(&self, cv: &[Cv], tied: Option<(f32, f32)>, bend: f32) -> [f32; 8] {
        let mut y = self.lane(cv);
        if let Some((pitch, vel)) = tied.filter(|_| self.with) {
            (y[0], y[2], y[7]) = (pitch + bend, vel, unit_pitch(pitch + bend));
        }
        y
    }

    /// Where output `j` of its module finds its signal.
    fn signal(&self, j: usize) -> usize {
        self.out.map_or(j, |o| o as usize % 8)
    }
}

/// The one of `nodes` a voice playing a note of `feed` reads: the note's
/// own (and true), else the one that played last.
fn node(nodes: &[Node], feed: u16, cv: &[Cv]) -> Option<(Node, bool)> {
    let last = || nodes.iter().rev().max_by_key(|n| n.at(cv).map_or(0, |c| c.at));
    let own = nodes.iter().find(|n| n.plays(feed));
    own.map(|n| (*n, true)).or_else(|| last().map(|n| (*n, false)))
}

/// Signals a patch sends to its track's fx: each one block long, the
/// voices summed. The patch writes them before the fx node reads them (the
/// two run one after the other in the track's task). Kept in atomics so a
/// stray reader can never block or tear the audio thread.
#[derive(Debug)]
pub struct Taps {
    len: usize,
    data: Box<[AtomicU32]>,
}

impl Taps {
    /// `n` signals of `len` samples (the schedule's largest block), all 0.
    pub fn new(n: usize, len: usize) -> Taps {
        Taps { len, data: (0..n * len).map(|_| AtomicU32::new(0)).collect() }
    }

    /// Signal `i` at sample `k`.
    pub fn get(&self, i: usize, k: usize) -> f32 {
        self.data.get(i * self.len + k).map_or(0.0, |a| f32::from_bits(a.load(Ordering::Relaxed)))
    }

    /// Signals it carries.
    pub fn signals(&self) -> usize {
        self.data.len() / self.len.max(1)
    }

    fn set(&self, i: usize, k: usize, v: f32) {
        if let Some(a) = self.data.get(i * self.len + k) {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
    }

    /// A new set of the same size (for a copied schedule).
    pub(crate) fn fresh(&self) -> Arc<Taps> {
        Arc::new(Taps::new(self.data.len() / self.len.max(1), self.len))
    }
}

/// Added to a bus's place in [`Patch::bus_reads`] to read it rather than a
/// signal sent back from the track's fx (see [`VKind::BackIn`]).
pub const BUS_SIGNAL: usize = 1 << 16;
/// How late a signal sent back from a track's fx reaches its patch, in
/// samples: one internal block. The schedule runs such tracks at most this
/// many samples at a time, so the fx has always written the sample read.
pub const BACK_DELAY: usize = POLY_BLOCK;

/// Signals a track's fx sends back to its patch: each the last
/// [`BACK_DELAY`] samples, a ring indexed by the sample's count since the
/// schedule started (`at`, the samples the fx has written so far). The
/// patch, which runs first, reads sample `t` before the fx writes it, so it
/// gets what was written for `t - BACK_DELAY`.
#[derive(Debug)]
pub struct Returns {
    data: Box<[AtomicU32]>,
    at: AtomicU64,
}

impl Returns {
    /// `n` signals, all 0.
    pub fn new(n: usize) -> Returns {
        Returns { data: (0..n * BACK_DELAY).map(|_| AtomicU32::new(0)).collect(), at: AtomicU64::new(0) }
    }

    /// Signals in the ring.
    pub fn len(&self) -> usize {
        self.data.len() / BACK_DELAY
    }

    /// Whether it carries no signals.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Samples written so far: the count of the next sample to come.
    pub fn at(&self) -> u64 {
        self.at.load(Ordering::Relaxed)
    }

    /// Signal `i` at sample `t` (before sample `t` is written: what was
    /// written [`BACK_DELAY`] samples earlier).
    pub fn get(&self, i: usize, t: u64) -> f32 {
        self.data
            .get(i * BACK_DELAY + (t % BACK_DELAY as u64) as usize)
            .map_or(0.0, |a| f32::from_bits(a.load(Ordering::Relaxed)))
    }

    /// Writes signal `i` at sample `t`.
    pub(crate) fn set(&self, i: usize, t: u64, v: f32) {
        if let Some(a) = self.data.get(i * BACK_DELAY + (t % BACK_DELAY as u64) as usize) {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
    }

    /// Counts `n` more samples written.
    pub(crate) fn advance(&self, n: usize) {
        self.at.fetch_add(n as u64, Ordering::Relaxed);
    }

    /// A new ring of the same size (for a copied schedule).
    pub(crate) fn fresh(&self) -> Arc<Returns> {
        Arc::new(Returns::new(self.len()))
    }
}

impl PartialEq for Returns {
    fn eq(&self, other: &Self) -> bool {
        self.data.len() == other.data.len()
    }
}

impl PartialEq for Taps {
    fn eq(&self, other: &Self) -> bool {
        self.data.len() == other.data.len()
    }
}

/// What a patch module does. Inputs, outputs and parameters are listed in
/// the order they appear in [`VModule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VKind {
    /// A note source's signals, with no inputs. Out: pitch (MIDI,
    /// fractional, with the note's bend), a gate as high as the note is
    /// strong, velocity, the note's pan (-1–1) and gain expressions, and its
    /// pressure and slide (0–1). In a voice playing one of its notes they are that note's; in the others
    /// they are what its control lane reads, if it has one, but the gate of
    /// one whose notes start voices stays low there. Params: which of
    /// [`Patch::sources`] it reads.
    Source,
    /// In: pitch, gate. Out: the gate, while the pitch is in the range.
    /// Params: lowest and highest pitch.
    Range,
    /// In: pitch, fm, sync (audio; restarts on a rise through zero, one
    /// sample late). Out: audio. Params: wave, tune (st), fine (cents), fm
    /// amount, level, pulse width.
    Vco,
    /// In: pitch, fm, position. Out: audio, left, right. Params: table
    /// (fixed when built, see [`Patch::tables`]), position, tune, fine, fm
    /// amount, unison voices, detune (cents), width, level.
    Wavetable,
    /// In: pitch, position. Out: audio, left, right. Params: position,
    /// speed, grain size (s), density, spray (s), scatter (cents), spread,
    /// tune, root, level. Plays its sound in [`Patch::sounds`].
    Grains,
    /// In: pitch, fm. Out: audio, left, right. Params: wave, tune, fine,
    /// voices, detune (cents), blend, width, level.
    Unison,
    /// In: pitch, fm, amp (default 1). Out: audio. Params: ratio (index),
    /// fine, fm amount, feedback, level.
    FmOp,
    /// In: audio, pitch, gate (plucks on a rising edge and when the voice
    /// starts a note). Out: audio. Params: tune, fine, decay (s), bright,
    /// pick position, pluck, level.
    Pluck,
    /// Out: audio. Params: level, color.
    Noise,
    /// In: 1, 2, 3. Out: audio. Params: gain 1, 2, 3 (dB).
    Mixer,
    /// In: audio, cutoff mod, pitch. Out: audio. Params: mode, cutoff
    /// (Hz), res, mod amount (±1 = ±5 oct), how far it follows the pitch.
    Filter,
    /// In: gate. Out: env. Params: a, d, s, r, loop (> 0.5: while the gate
    /// holds, it starts over when it reaches the sustain level).
    Adsr,
    /// In: audio, cv. Out: audio. Params: level (dB).
    Vca,
    /// In: rate mod (±1 = ±4 oct), sync (restarts on a rising edge). Out:
    /// -1–1 scaled by depth, 0–1 scaled by depth. Params: rate (Hz), wave,
    /// depth, sync (0 free at the rate, 1 restarting with each note, 2 on the
    /// song's grid, where the rate mod does nothing), length (a place in
    /// [`sat_dsp::sync::LENGTHS`], used in place of the rate by 1 and 2).
    Lfo,
    /// In: audio, right (then the first is the left, and pan a balance).
    /// Out: what it plays, left and right, for exports only.
    /// Params: level (dB), pan, voices, [`ASIDE`].
    VoiceOut,
    /// In: 1, 2, 3. Out: their sum. Params: gain 1, 2, 3 (-1–1), offset.
    CvMix,
    /// In: signal, cv (default 1). Out: signal × amount × cv + offset.
    /// Params: amount (-1–1), offset.
    Atten,
    /// In: pitch, cv. Out: pitch snapped to a scale, a
    /// trigger whenever the note changes. Params: root, scale, transpose (st),
    /// cv range (st).
    Quantize,
    /// In: signal (default noise), trigger. Out: the
    /// signal as it was at the last rising edge. Params: track (> 0.5: it
    /// follows the signal while the trigger is high, and holds after).
    SampleHold,
    /// In: signal. Out: the signal, smoothed. Params: rise (s), fall (s).
    Slew,
    /// Out: a new random value `rate` times a second (stepped and smoothly
    /// joined). Params: rate (Hz), depth, sync and length (as [`VKind::Lfo`];
    /// on the song's grid every voice gets the same values), seed.
    Random,
    /// The song's clock: no inputs. Out: a pulse every length, 0–1 through
    /// that length, a pulse at each bar, 1 while the song plays. Params:
    /// length (a place in [`sat_dsp::sync::LENGTHS`]), pulse width (0–1).
    Clock,
    /// In: a, b (default 0). Out: 1 while a > b + threshold, its inverse.
    /// Params: threshold.
    Compare,
    /// In: a, b. Out: and, or, xor, not a.
    Logic,
    /// In: clock, reset. Out: high with every `div`th clock pulse. Params: div.
    ClockDiv,
    /// In: a, b (default the param). Out: what the mode makes of them.
    /// Params: mode (add, subtract, multiply, divide, min, max, average,
    /// distance, modulo, power, round to b, size, negate, 1 - a, sine), b.
    Math,
    /// A four-pole ladder filter.
    Ladder,
    /// Formants: sings a vowel.
    Vowel,
    /// A wave shaper.
    Shaper,
    /// Splits a sound into three bands.
    Bands,
    /// A curve read by a phase, the song or once for each gate.
    Curve,
    /// Up to eight values in a row, stepped by a clock, a phase or the song.
    Steps,
    /// Reshapes a phase (a ramp from 0 to 1).
    Phase,
    /// In: a, b, pick (high: b; default the param). Out: the one picked.
    /// Params: pick, fade (s) between them.
    Switch,
    /// In: gate, clock. Out: a gate made from it. Params: mode (0 one
    /// length, 1 later, 2 a run of pulses, 3 waiting for the clock's next
    /// pulse, or the time's), time (s), repeats, sync (> 0.5: the length in
    /// place of the time, on the song's grid), length.
    Pulse,
    /// In: clock, reset. Out: the step (0-1), its number, high with the
    /// clock on the last. Params: steps, order (up, down, both, random).
    Count,
    /// In: set, reset. Out: on, off. Params: toggle (> 0.5: a set while on
    /// turns it off).
    Latch,
    /// In: gate. Out: the gate when it wins its draw, and when it loses.
    /// Params: chance.
    Chance,
    /// In: audio. Out: its level, 0-1. Params: attack (s), release (s),
    /// gain (dB).
    Follower,
    /// In: audio, carrier (audio). Out: audio × carrier, blended. Params: mix.
    Ring,
    /// In: audio, fold mod. Out: folded audio. Params: fold, bias, mod amount.
    Fold,
    /// In: signal (default 0). Out: the signal plus amount × the voice's
    /// place among the voices (-1 for the first, 1 for the last), and that
    /// place on its own. Spreads a detune or a pan across the voices.
    /// Params: amount.
    Spread,
    /// Signals sent back from the track's fx, [`BACK_DELAY`] samples late:
    /// no inputs. Out `j`: signal `params[j]` of the patch's
    /// [`Patch::returns`] (negative: none); a signal [`BUS_SIGNAL`]` + i` is
    /// bus [`Patch::bus_reads`]`[i]`, heard [`crate::BUS_DELAY`] samples late.
    BackIn,
    /// A sampler, an 808 or a drum rack playing in the voice (see
    /// [`Player`]). Out: both sides summed.
    Player,
}

/// One module of a patch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VModule {
    /// What it does.
    pub kind: VKind,
    /// Input registers ([`NONE`] if unconnected).
    pub ins: [Reg; 4],
    /// Output registers ([`NONE`] if unused).
    pub outs: [Reg; MAX_OUTS],
    /// Parameter values.
    pub params: [f32; MAX_PARAMS],
    /// Whether it works here (see [`crate::TrackRows`]): a modulator puts
    /// out nothing while it is off.
    pub(crate) on: On,
}

impl VModule {
    /// A module with no connections and all parameters zero.
    pub fn new(kind: VKind) -> VModule {
        VModule { kind, ins: [NONE; 4], outs: [NONE; MAX_OUTS], params: [0.0; MAX_PARAMS], on: On::default() }
    }
}

/// Per-voice state of one module.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ModState {
    pub(crate) osc: Osc,
    svf: Svf,
    adsr: Adsr,
    pub(crate) noise: Noise,
    color: NoiseColor,
    /// Held or smoothed values.
    pub(crate) a: f32,
    pub(crate) b: f32,
    /// A counter (clock div pulses, trigger samples left, started flag).
    pub(crate) n: u32,
    /// The last input was high (for rising edges).
    pub(crate) hi: bool,
    pub(crate) hi2: bool,
}

/// Is a control signal high?
pub(crate) fn high(x: f32) -> bool {
    x > 0.0
}

/// One-pole smoothing coefficient that gets about 99% of the way in `secs`.
pub(crate) fn smooth_coef(secs: f32, sr: f32) -> f32 {
    (-4.6 / (secs.max(1e-5) * sr)).exp()
}

/// One voice of a patch, with room for the patch's own registers, modules,
/// routes and feedback cables (see [`PVoice::new`]).
#[derive(Debug, Clone)]
struct PVoice {
    active: bool,
    /// Samples of gate left; negative once released.
    remaining: i64,
    /// The note's pitch, before any bend.
    pitch: f32,
    touch: Touch,
    vel: f32,
    /// This play's pan offset and linear gain.
    pan: f32,
    gain: f32,
    age: u64,
    /// Declick fade for patches without an envelope, 0–1.
    fade: f32,
    regs: Box<[f32]>,
    st: Box<[ModState]>,
    /// Samples since the voice started, for the modulation tick.
    tick: u32,
    /// Each route group's value (at its first route) and its per-sample glide.
    mv: Box<[f32]>,
    md: Box<[f32]>,
    /// What each feedback cable carried on the sample before.
    fb: Box<[f32]>,
    /// Its own copy of each of [`Patch::players`].
    play: Box<[Engine]>,
    /// The pitch and velocity it keeps to of each of [`Patch::sources`]
    /// (see [`Node::with`]).
    tied: Box<[Option<(f32, f32)>]>,
    /// Which source played the note (see [`NoteEvent::feed`]).
    feed: u16,
    /// The note.
    ev: NoteEvent,
    /// Where in the song it started.
    began: i64,
}

/// How late a feedback cable delivers, in samples: the modules in a loop run
/// a sample at a time, so a cable back reads the sample before.
pub const FEEDBACK_DELAY: usize = 1;

impl PVoice {
    /// A voice for `patch`, which has `regs` registers.
    fn new(patch: &Patch, regs: usize) -> PVoice {
        let zeros = |n: usize| vec![0.0; n].into_boxed_slice();
        PVoice {
            active: false,
            remaining: 0,
            pitch: 60.0,
            touch: Touch::default(),
            vel: 0.0,
            pan: 0.0,
            gain: 1.0,
            age: 0,
            fade: 0.0,
            regs: zeros(regs),
            st: vec![ModState::default(); patch.mods.len()].into(),
            tick: 0,
            mv: zeros(patch.routes.len()),
            md: zeros(patch.routes.len()),
            fb: zeros(patch.feedback.len()),
            play: patch.players.iter().map(Player::copy).collect(),
            tied: vec![None; patch.sources.len()].into(),
            feed: 0,
            ev: NoteEvent::new(0, 1, 60, 0.0),
            began: i64::MIN,
        }
    }

    /// Whether one of its players still sounds.
    fn sounds(&self) -> bool {
        self.play.iter().any(sounding)
    }

    /// Carries on from `old`, a voice of a patch with the same modules
    /// writing the same registers (without allocating: what has the same
    /// size is swapped, the rest copied as far as both go).
    fn adopt(&mut self, old: &mut PVoice) {
        std::mem::swap(self, old);
        // the players keep the sounds and settings of the new patch
        std::mem::swap(&mut self.play, &mut old.play);
        for (a, b) in self.play.iter_mut().zip(old.play.iter_mut()) {
            adopt(a, b);
        }
        for (a, b) in [
            (&mut self.regs, &mut old.regs),
            (&mut self.mv, &mut old.mv),
            (&mut self.md, &mut old.md),
            (&mut self.fb, &mut old.fb),
        ] {
            if a.len() != b.len() {
                std::mem::swap(a, b);
                fit(a, b);
            }
        }
        if self.tied.len() != old.tied.len() {
            std::mem::swap(&mut self.tied, &mut old.tied);
            fit(&mut self.tied, &old.tied);
        }
    }
}

/// Copies `from` into `to`, as far as both go.
fn fit<T: Copy>(to: &mut [T], from: &[T]) {
    let n = to.len().min(from.len());
    to[..n].copy_from_slice(&from[..n]);
}

/// A modulation route: a register (a module output) moving one parameter
/// of a module, per voice. The parameter's own value is the base; routes on
/// the same parameter add up in knob positions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Route {
    /// The module moved (its index in [`Patch::mods`]).
    pub module: u16,
    /// Its parameter index.
    pub param: u8,
    /// The source register.
    pub src: Reg,
    /// Knob positions per unit of source.
    pub depth: f32,
    /// The parameter's knob curve.
    pub curve: crate::ModCurve,
    /// The source is read as `source × scale + offset` (to make a one-way
    /// source swing both ways, or the other way round).
    pub scale: f32,
    /// See `scale`.
    pub offset: f32,
    /// A register that scales the term ([`NONE`] for none).
    pub via: Reg,
}

impl Route {
    /// A route reading its source as it comes, with no via.
    pub fn new(module: u16, param: u8, src: Reg, depth: f32, curve: crate::ModCurve) -> Route {
        Route { module, param, src, depth, curve, scale: 1.0, offset: 0.0, via: NONE }
    }
}

/// Live knob positions of a patch's modulated parameters, per voice, for
/// the UI to draw: one row per route group (routes sorted by module, then
/// parameter), written on every modulation tick.
#[derive(Debug)]
pub struct ModTap {
    voices: usize,
    pos: Box<[AtomicU32]>,
}

impl PartialEq for ModTap {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl ModTap {
    /// Room for `groups` rows of `voices` voices each.
    pub fn new(groups: usize, voices: usize) -> ModTap {
        ModTap { voices, pos: (0..groups * voices).map(|_| AtomicU32::new(f32::NAN.to_bits())).collect() }
    }

    /// Group `group`'s knob position on each sounding voice.
    pub fn voices(&self, group: usize) -> impl Iterator<Item = f32> + '_ {
        self.pos
            .chunks(self.voices.max(1))
            .nth(group)
            .into_iter()
            .flatten()
            .map(|a| f32::from_bits(a.load(Ordering::Relaxed)))
            .filter(|v| !v.is_nan())
    }

    pub(crate) fn set(&self, group: usize, voice: usize, pos: f32) {
        if voice < self.voices
            && let Some(a) = self.pos.get(group * self.voices + voice)
        {
            a.store(pos.to_bits(), Ordering::Relaxed);
        }
    }

    fn clear(&self, voice: usize) {
        for a in self.pos.iter().skip(voice).step_by(self.voices.max(1)) {
            a.store(f32::NAN.to_bits(), Ordering::Relaxed);
        }
    }
}

/// A voice patch.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Patch {
    /// Modules in dependency order.
    pub mods: Vec<VModule>,
    /// Modulation routes, grouped by (module, parameter).
    pub routes: Vec<Route>,
    /// Voices to make room for: its voices knob can be turned up to this
    /// while it plays (at least what the knob is at, and [`MAX_VOICES`]).
    pub room: usize,
    /// Where the voices publish their modulated values, if anyone watches.
    pub tap: Option<Arc<ModTap>>,
    /// Registers sent to the track's fx, voices summed, into `taps`.
    pub exports: Vec<Reg>,
    /// Where the exports go.
    pub taps: Option<Arc<Taps>>,
    /// Feedback cables, each (register written, register read): a cable
    /// back to an earlier module (or the module itself) reads what was
    /// written [`FEEDBACK_DELAY`] samples before (the read register is
    /// written by no module). The modules from the
    /// first that reads one to the last that writes one run a sample at a
    /// time; the rest of the patch still runs a block at a time.
    pub feedback: Vec<(Reg, Reg)>,
    /// Where the track's fx sends signals back, read by [`VKind::BackIn`]
    /// modules.
    pub returns: Option<Arc<Returns>>,
    /// Buses the patch hears, read by [`VKind::BackIn`] signals from
    /// [`BUS_SIGNAL`] on.
    pub bus_reads: Vec<u16>,
    /// Exports sent to the buses: (export, lane of `buses`).
    pub sends: Vec<(u16, u16)>,
    /// The project's buses, if the patch sends or receives.
    pub buses: Option<Arc<crate::Buses>>,
    /// The wavetable each [`VKind::Wavetable`] plays, by module index.
    pub tables: Vec<(u16, Arc<Wavetable>)>,
    /// The sound each [`VKind::Grains`] plays, by module index.
    pub sounds: Vec<(u16, Arc<Sample>)>,
    /// The curves its notes follow (kept by [`Instrument::with_curves`]).
    pub curves: Arc<[TouchCurves]>,
    /// The ports it can show, and the pictures it shows them in (set by
    /// [`crate::Schedule::set_probes`]).
    pub ports: Vec<crate::ProbePort>,
    /// See `ports`.
    pub probes: Option<Arc<crate::Probes>>,
    /// The samplers, 808s and drum racks its voices play, one for each
    /// [`VKind::Player`], in module order.
    pub players: Vec<Player>,
    /// What each [`VKind::Source`] reads.
    pub sources: Vec<Vec<Node>>,
    /// No note starts its voices: one of them plays as long as the song
    /// does, for gates its own modules make.
    pub free: bool,
}

/// An instrument that plays inside a patch: each voice has one of its own,
/// playing the voice's note, whose sound is a signal like any other there.
#[derive(Debug, Clone)]
pub struct Player {
    module: u16,
    keys: Keys,
    /// It plays what its inputs (pitch, gate, velocity) say rather than the
    /// notes of `keys`, and this pitch with none cabled.
    driven: bool,
    note: f32,
    /// The parameter that says how many notes it plays at once, if one does.
    voices: Option<u8>,
    /// What each voice starts out with a copy of (never locked while
    /// playing).
    engine: Arc<Mutex<Engine>>,
}

impl PartialEq for Player {
    fn eq(&self, other: &Self) -> bool {
        self.module == other.module && self.keys == other.keys && self.driven == other.driven && self.note == other.note
    }
}

impl Player {
    /// Module `module` of the patch playing the notes of `keys` as `i`, a
    /// sampler, an 808 or a drum rack, does.
    pub fn new(module: u16, i: Instrument, keys: Keys) -> Player {
        let mut engine = i.engine;
        // one note to a voice
        match &mut engine {
            Engine::Sampler(s) => s.voices = vec![Default::default()].into(),
            Engine::Multi(s) => s.voices = vec![Default::default()].into(),
            Engine::Drums { voices, on, ages, lr, count, .. } => {
                *voices = vec![drums::Voice::default()].into();
                *on = vec![false].into();
                *ages = vec![0].into();
                *lr = vec![(1.0, 1.0)].into();
                *count = 1;
            }
            Engine::Guitar { guitar, .. } => **guitar = guitar.single(),
            _ => {}
        }
        let voices = match &engine {
            Engine::Sampler(_) => Some(9),
            Engine::Multi(_) => Some(crate::multi::VOICES as u8),
            Engine::Drums { .. } => Some(3),
            _ => None,
        };
        Player { module, keys, driven: false, note: MIDDLE, voices, engine: Arc::new(Mutex::new(engine)) }
    }

    /// Module `module` playing `i` as the signals in its inputs say: a note
    /// each time its gate goes up, of the pitch and velocity there then. With
    /// no pitch cabled it plays `note`, with no velocity it is as strong as
    /// the gate is high.
    pub fn driven(module: u16, i: Instrument, note: f32) -> Player {
        Player { driven: true, note, ..Player::new(module, i, Keys::NONE) }
    }

    /// Notes it plays at once on its own, with its knobs at `p`.
    fn voices(&self, p: &[f32; MAX_PARAMS]) -> usize {
        self.voices.map_or(1, |v| voices_set(p[v as usize]))
    }

    /// A copy for one voice.
    fn copy(&self) -> Engine {
        self.engine.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

/// Sets what a player's knobs are at.
fn tune(engine: &mut Engine, p: &[f32; MAX_PARAMS], sr: f32) {
    match engine {
        Engine::Sampler(s) => {
            s.params = *p;
            s.refresh(sr);
        }
        Engine::Multi(s) => {
            let retuned = s.params[1] != p[1];
            s.params = *p;
            if retuned {
                s.refresh(sr);
            }
        }
        Engine::Drums { kit, level, .. } => {
            *level = db_gain(p[0]);
            (kit.tune, kit.decay) = (p[1], p[2]);
        }
        Engine::Bass { params, .. } | Engine::Guitar { params, .. } => *params = *p,
        _ => {}
    }
}

/// The next sample of a player.
fn sound(engine: &mut Engine, curves: &[TouchCurves], sr: f32) -> (f32, f32) {
    match engine {
        Engine::Sampler(s) => s.next(curves, sr),
        Engine::Multi(s) => s.next(curves, sr),
        Engine::Drums { kit, level, voices, on, lr, .. } if on[0] => {
            let y = voices[0].next(kit, sr) * *level;
            on[0] = !voices[0].done(kit, sr);
            (y * lr[0].0, y * lr[0].1)
        }
        Engine::Bass { voice, params, lr, touch } => {
            voice.bend = touch.next(curves)[0];
            let y = voice.next(&bass_params(params), sr) * db_gain(params[0]);
            (y * lr.0, y * lr.1)
        }
        Engine::Guitar { guitar, params, touch } => {
            let g = db_gain(params[0]);
            let (l, r) = strum(guitar, &guitar_params(params), touch, curves, sr);
            (l * g, r * g)
        }
        _ => (0.0, 0.0),
    }
}

/// Whether a player still sounds.
fn sounding(engine: &Engine) -> bool {
    match engine {
        Engine::Sampler(s) => s.sounding(),
        Engine::Multi(s) => s.sounding(),
        Engine::Drums { on, .. } => on.contains(&true),
        Engine::Bass { voice, .. } => voice.sounding(),
        Engine::Guitar { guitar, .. } => guitar.sounding(),
        _ => false,
    }
}

/// Stops a player at once.
fn silence(engine: &mut Engine) {
    match engine {
        Engine::Sampler(s) => s.voices.fill(Default::default()),
        Engine::Multi(s) => s.voices.fill(Default::default()),
        Engine::Drums { on, .. } => on.fill(false),
        Engine::Bass { voice, .. } => *voice = Bass808::default(),
        Engine::Guitar { guitar, .. } => guitar.silence(),
        _ => {}
    }
}

fn bass_params(p: &[f32; MAX_PARAMS]) -> bass808::Params {
    bass808::Params { tune: p[1], decay: p[2], glide: p[3], punch: p[4], drive: p[5], tone: p[6] }
}

fn guitar_params(p: &[f32; MAX_PARAMS]) -> guitar::Params {
    let choice = |v: f32| v.round().max(0.0) as usize;
    guitar::Params {
        kind: choice(p[1]),
        lead: p[2] > 0.5,
        legato: choice(p[3]),
        glide: p[4],
        pickup: p[5],
        pos: p[6],
        pick: p[7],
        ring: p[8],
        mute: p[9],
        vibrato: p[10],
        rate: p[11],
        strum: p[12],
        human: p[13],
        noise: p[14],
        tune: p[15],
    }
}

/// The next sample of a guitar, each string bent by its own note.
fn strum(
    guitar: &mut Guitar,
    p: &guitar::Params,
    touch: &mut [Touch; guitar::STRINGS],
    curves: &[TouchCurves],
    sr: f32,
) -> (f32, f32) {
    for (i, t) in touch.iter_mut().enumerate().filter(|(_, t)| t.on) {
        guitar.touch(i, t.next(curves));
    }
    guitar.next(p, sr)
}

impl Patch {
    /// What a [`VKind::Source`] with parameters `p` reads.
    fn source(&self, p: &[f32; MAX_PARAMS]) -> &[Node] {
        self.sources.get(p[0] as usize).map_or(&[], |v| v)
    }

    /// Does a note of `feed` start a voice?
    fn hears(&self, feed: u16) -> bool {
        feed == FREE_FEED || self.sources.iter().flatten().any(|n| n.starts && n.plays(feed))
    }

    /// The voices its knob asks for.
    fn wants(&self) -> usize {
        let outs = self.mods.iter().filter(|m| m.kind == VKind::VoiceOut && m.params[2] > 0.0);
        let set = outs.map(|m| m.params[2].round() as usize).max();
        // with no voice out, as many as its players would play
        let of = |p: &Player| Some(p.voices(&self.mods.get(p.module as usize)?.params));
        set.or_else(|| self.players.iter().filter_map(of).max()).unwrap_or(8)
    }

    fn voices(&self) -> usize {
        self.wants().clamp(1, self.room.max(1))
    }

    fn table(&self, module: usize) -> Option<&Wavetable> {
        self.tables.iter().find(|(m, _)| *m as usize == module).map(|(_, t)| &**t)
    }

    fn sound(&self, module: usize) -> Option<&Sample> {
        self.sounds.iter().find(|(m, _)| *m as usize == module).map(|(_, s)| &**s)
    }

    /// The pictures of its ports somebody is looking at.
    fn wanted(&self) -> Option<(&crate::Probes, crate::probe::Wanted)> {
        let p = self.probes.as_deref()?;
        Some((p, p.wanted(&self.ports)?))
    }

    fn has_env(&self) -> bool {
        self.mods.iter().any(|m| m.kind == VKind::Adsr)
    }
}

#[derive(Debug, Clone)]
enum Engine {
    Patch(Voices),
    Drums {
        kit: Kit,
        level: f32,
        /// What each note plays.
        pads: Box<[Pad; 128]>,
        voices: Box<[drums::Voice]>,
        on: Box<[bool]>,
        ages: Box<[u64]>,
        /// Each voice's left and right gain from its note's pan and gain.
        lr: Box<[(f32, f32)]>,
        /// How many of them play.
        count: usize,
    },
    Sampler(Sampler),
    Multi(Multi),
    Bass {
        voice: Bass808,
        params: [f32; MAX_PARAMS],
        /// Gain from the playing note's gain expression and pan.
        lr: (f32, f32),
        touch: Touch,
    },
    Guitar {
        guitar: Box<Guitar>,
        params: [f32; MAX_PARAMS],
        /// What the note on each string moves.
        touch: Box<[Touch; guitar::STRINGS]>,
    },
    /// A hosted plugin (only ever as a layer, see [`Instrument::plugged`]).
    Plugged(Plugged),
    /// Several instruments side by side, each playing the notes in its
    /// key range from the sources it listens to, summed.
    Layers(Box<[Layer]>),
}

/// One instrument of a layered set.
#[derive(Debug, Clone)]
struct Layer {
    engine: Engine,
    keys: Keys,
    /// Where it plays instead of the instrument's own output, if it has
    /// an out of its own.
    out: Option<LayerOut>,
    /// Set on a plugin and on whatever waits for one.
    late: Option<Late>,
}

/// A layer's own audio out: channels `2 × index` (left) and
/// `2 × index + 1` (right) of `taps`, which the track's fx reads.
#[derive(Debug, Clone)]
struct LayerOut {
    taps: Arc<Taps>,
    index: u16,
    /// It plays into the instrument's output too.
    main: bool,
    buf: crate::Buf,
}

/// Which notes a layer plays, by where they come from (see
/// [`NoteEvent::feed`]): bit `p` set plays pitch `p`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Keys {
    /// Pitches played of each of the track's sources.
    pub by_feed: Vec<u128>,
    /// Pitches played of the sources past those.
    pub rest: u128,
    /// What it plays for every one of them, if not the note's own pitch.
    pub note: Option<u8>,
}

impl Keys {
    /// Every note from every source.
    pub const ALL: Keys = Keys { by_feed: Vec::new(), rest: u128::MAX, note: None };
    /// Nothing.
    pub const NONE: Keys = Keys { by_feed: Vec::new(), rest: 0, note: None };

    /// Adds pitches of source `feed`.
    pub fn add(&mut self, feed: u16, pitches: u128) {
        let i = feed as usize;
        if self.by_feed.len() <= i {
            self.by_feed.resize(i + 1, self.rest);
        }
        self.by_feed[i] |= pitches;
    }

    /// Adds pitches from anywhere.
    pub fn add_all(&mut self, pitches: u128) {
        self.by_feed.iter_mut().chain([&mut self.rest]).for_each(|k| *k |= pitches);
    }

    fn plays(&self, e: &NoteEvent) -> bool {
        let keys = match e.feed {
            ANY_FEED => self.by_feed.iter().fold(self.rest, |a, k| a | k),
            i => self.by_feed.get(i as usize).copied().unwrap_or(self.rest),
        };
        keys >> e.pitch.min(127) & 1 == 1
    }

    /// The note it plays for `e`, if it plays it.
    fn hear(&self, e: &NoteEvent) -> Option<NoteEvent> {
        self.plays(e).then(|| NoteEvent { pitch: self.note.unwrap_or(e.pitch), ..*e })
    }
}

/// Bits `lo..=hi` (pitches).
pub fn pitch_range(lo: u8, hi: u8) -> u128 {
    let (lo, hi) = (lo.min(127), hi.min(127));
    if lo > hi {
        return 0;
    }
    let top = if hi == 127 { u128::MAX } else { (1u128 << (hi + 1)) - 1 };
    top & !((1u128 << lo) - 1)
}

/// [`NoteEvent::feed`] of a note every layer hears (played live).
pub const ANY_FEED: u16 = u16::MAX;
/// [`NoteEvent::feed`] of the one note of a patch that plays by itself (see
/// [`Patch::free`]).
const FREE_FEED: u16 = u16::MAX - 1;

/// An instrument node: plays note events through a patch, the drum rack or the sampler.
#[derive(Debug, Clone)]
pub struct Instrument {
    seq: Sequencer,
    clock: u64,
    engine: Engine,
    /// The curves its notes follow.
    curves: Arc<[TouchCurves]>,
    lanes: Lanes,
    /// A control patch moving the live knobs and driving the clocks.
    ctl: Option<Box<Control>>,
    /// The track's live knobs (see [`LiveKnob`]).
    knobs: Box<[LiveKnob]>,
    /// Where they are, for the UI: a row for each.
    knob_tap: Option<Arc<ModTap>>,
    /// What the clock inputs of the track's sources hear.
    clocks: Box<[ClockIn]>,
    /// Where the song is, running on while it is stopped.
    song: Transport,
    /// Layers playing next to a patch (see [`Instrument::with_beside`]).
    beside: Option<Box<Engine>>,
    /// The patch, held back to line up with the latest plugin beside it.
    hold: Option<Box<Late>>,
    /// Some module turns on and off (see [`crate::TrackRows`]).
    rows: bool,
}

/// A signal on a [`LiveKnob`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pull {
    /// The control patch's register it comes from.
    pub reg: Reg,
    /// Knob positions per unit of source.
    pub depth: f32,
    /// The source is read as `source × scale + offset`.
    pub scale: f32,
    /// See `scale`.
    pub offset: f32,
    /// The register that scales it, or [`NONE`].
    pub via: Reg,
}

/// A knob of the track's note modules moved by signals of its control
/// patch: [`LiveNotes`](crate::LiveNotes) read it as their notes start.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveKnob {
    /// What moves it, added together.
    pub pulls: Vec<Pull>,
    /// The knob's own position, 0–1.
    pub base: f32,
    /// What reads it puts its automation in place of `base`, so what moves
    /// it may be more than the knob has room for here.
    pub auto: bool,
}

impl LiveKnob {
    /// The knob's position, its signals read with `read` (a register, and
    /// what to take for none).
    pub fn pos(&self, read: impl Fn(Reg, f32) -> f32) -> f32 {
        let pull = |p: &Pull| p.depth * (read(p.reg, 0.0) * p.scale + p.offset) * read(p.via, 1.0);
        let pos = self.base + self.pulls.iter().map(pull).sum::<f32>();
        if self.auto { pos } else { pos.clamp(0.0, 1.0) }
    }
}

/// What the registers that move live knobs held over a block, every
/// [`LOOK`] samples.
#[derive(Debug, Clone, Default)]
struct Track {
    regs: Vec<Reg>,
    /// A row of them for each time.
    was: Vec<f32>,
    /// How far into its [`LOOK`] samples the block started.
    into: usize,
}

impl Track {
    fn new(knobs: &[LiveKnob], max_block: usize) -> Track {
        let pulls = knobs.iter().flat_map(|k| &k.pulls);
        let mut regs: Vec<Reg> = pulls.flat_map(|p| [p.reg, p.via]).filter(|r| *r != NONE).collect();
        regs.sort_unstable();
        regs.dedup();
        let was = vec![0.0; regs.len() * (max_block / LOOK as usize + 2)];
        Track { regs, was, into: 0 }
    }

    /// Notes what they hold in samples `k0..k0 + n` of a block.
    fn note(&mut self, sc: &Scratch, k0: usize, n: usize) {
        if self.regs.is_empty() {
            return;
        }
        const EACH: usize = LOOK as usize;
        let first = (EACH - self.into) % EACH;
        let on = (k0..k0 + n).filter(|k| *k == 0 || (*k >= first && (*k - first) % EACH == 0));
        for k in on {
            let row = (k + self.into) / EACH;
            let to = self.was.chunks_exact_mut(self.regs.len()).nth(row);
            for (x, r) in to.into_iter().flatten().zip(&self.regs) {
                *x = reg_at(sc, *r, k - k0, 0.0);
            }
        }
    }

    /// What register `r` held at sample `k` of the block.
    fn at(&self, r: Reg, k: usize, none: f32) -> f32 {
        let Ok(i) = self.regs.binary_search(&r) else { return none };
        self.was.get((k + self.into) / LOOK as usize * self.regs.len() + i).copied().unwrap_or(none)
    }
}

/// Where live knob `i` is at sample `k` of the block.
fn knob_at(knobs: &[LiveKnob], ctl: Option<&Control>, i: usize, k: usize) -> f32 {
    let Some(knob) = knobs.get(i) else { return 0.0 };
    ctl.map_or(knob.base, |c| knob.pos(|r, none| c.track.at(r, k, none)))
}

/// What a source's clock (or reset) input hears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pulse {
    /// Nothing is cabled.
    #[default]
    None,
    /// A register of the control patch: each time it rises above 0.
    Reg(Reg),
    /// The notes of another source, by their control lane.
    Lane(u16),
}

/// A source's clock and reset inputs (see [`crate::Clocked`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClockIn {
    /// Each pulse plays the next step.
    pub clock: Pulse,
    /// Each pulse starts over.
    pub reset: Pulse,
}

impl ClockIn {
    /// The register input `i` (clock, reset) reads, if it reads one.
    fn reg(&self, i: usize) -> Option<Reg> {
        match [self.clock, self.reset][i] {
            Pulse::Reg(r) => Some(r),
            _ => None,
        }
    }
}

/// Hands the pulses at sample `k` to the sequencer, from `next` in the
/// control patch's list on.
fn clock_ticks(seq: &mut Sequencer, ctl: Option<&Control>, next: &mut usize, k: usize) {
    let Some(c) = ctl else { return };
    while let Some(&(at, clock, input)) = c.pulses[..c.np].get(*next).filter(|p| p.0 as usize <= k) {
        debug_assert!(at as usize == k);
        if input == 0 {
            seq.tick(clock as usize)
        } else {
            seq.reset(clock as usize)
        }
        *next += 1;
    }
}

/// The note `e` starts: the clocks that hear its lane have a pulse. One
/// that starts later this sample plays with the next.
fn lane_ticks(seq: &mut Sequencer, clocks: &[ClockIn], heard: &mut [bool]) {
    for (i, c) in clocks.iter().enumerate() {
        let hears = |p: Pulse| matches!(p, Pulse::Lane(l) if heard.get(l as usize) == Some(&true));
        if hears(c.reset) {
            seq.reset(i);
        }
        if hears(c.clock) {
            seq.tick(i);
        }
    }
    heard.fill(false);
}

/// A track's control patch: its modulation modules running as one voice
/// that never stops, moving the live knobs and driving the clocks. All its memory is allocated when it
/// is built.
#[derive(Debug, Clone)]
pub struct Control {
    patch: Patch,
    plan: Plan,
    voice: PVoice,
    aux: Vec<f32>,
    sc: Box<Scratch>,
    /// The clocks it drives, whether each one's inputs were high, and this
    /// block's pulses: (sample, clock, input). Each input can have one
    /// every second sample.
    clocks: Vec<ClockIn>,
    high: Box<[[bool; 2]]>,
    pulses: Box<[(u32, u16, u8)]>,
    np: usize,
    /// The last sample of the last stretch run (where registers are read).
    track: Track,
}

impl Control {
    /// A control patch that drives `clocks`. It runs blocks of up to
    /// `max_block` samples, its dice seeded with `dice`.
    fn new(patch: Patch, clocks: Vec<ClockIn>, max_block: usize, dice: u64) -> Control {
        let plan = Plan::of(&patch);
        let mut voice = PVoice { active: true, remaining: crate::LIVE_HOLD, ..PVoice::new(&patch, plan.regs) };
        // every module draws its own numbers
        for (i, s) in voice.st.iter_mut().enumerate() {
            s.noise = Noise::new(crate::dice(dice, i));
        }
        let inputs = clocks.iter().map(|c| [0, 1].iter().filter(|i| c.reg(**i).is_some()).count()).sum::<usize>();
        let sc = Box::new(Scratch::new(&patch, &plan));
        Control {
            aux: vec![0.0; plan.aux_len],
            plan,
            patch,
            voice,
            sc,
            high: vec![[false; 2]; clocks.len()].into(),
            clocks,
            pulses: vec![(0, 0, 0); inputs * (max_block / 2 + 1)].into(),
            np: 0,
            track: Track::default(),
        }
    }

    /// Runs `len` samples and lists the pulses in them.
    fn run(&mut self, sr: f32, len: usize, cv: &[Cv], now: &SongAt) {
        self.np = 0;
        fit(&mut self.sc.cv, cv);
        let heard = self.patch.buses.as_ref().map_or(0, |b| b.at());
        let mut k0 = 0;
        while k0 < len {
            let n = (len - k0).min(POLY_BLOCK);
            self.voice.remaining = crate::LIVE_HOLD;
            self.sc.song = now.at(k0 as i64);
            if let Some(buses) = &self.patch.buses {
                for (b, &bus) in self.sc.back[self.plan.backs..].iter_mut().zip(&self.patch.bus_reads) {
                    for (k, x) in b[..n].iter_mut().enumerate() {
                        *x = buses.mono(bus as usize, heard + (k0 + k) as u64);
                    }
                }
            }
            run_voice(&self.patch, &self.plan, &mut self.voice, 0, &mut self.sc, &mut self.aux, sr, n);
            if let Some((probes, wanted)) = self.patch.wanted() {
                for (i, reg) in wanted.iter() {
                    for (k, v) in self.sc.regs[reg as usize][..n].iter().enumerate() {
                        probes.put(i, k, *v);
                    }
                    probes.advance(i, n, &now.at((k0 + n) as i64));
                }
            }
            self.voice.active = true;
            self.track.note(&self.sc, k0, n);
            for (k, c) in (0..n).flat_map(|k| (0..self.clocks.len()).map(move |c| (k, c))) {
                for input in [1, 0] {
                    let Some(r) = self.clocks[c].reg(input) else { continue };
                    let now = high(reg_at(&self.sc, r, k, 0.0));
                    let was = std::mem::replace(&mut self.high[c][input], now);
                    if now
                        && !was
                        && let Some(p) = self.pulses.get_mut(self.np)
                    {
                        *p = ((k0 + k) as u32, c as u16, input as u8);
                        self.np += 1;
                    }
                }
            }
            k0 += n;
        }
    }

    /// Carries on from `old`, with the modules' state if the patch kept its
    /// shape.
    fn adopt(&mut self, old: &mut Control) {
        fit(&mut self.high, &old.high);
        let (p, op) = (&mut self.patch.mods, &old.patch.mods);
        if p.len() == op.len() && p.iter().zip(op).all(|(a, b)| a.kind == b.kind && a.outs == b.outs) {
            p.iter_mut().zip(op).for_each(|(a, b)| a.on.adopt(&b.on));
            self.voice.adopt(&mut old.voice);
            self.voice.tick = 0;
        }
    }
}

/// Notes held on each control lane, and what the lanes read now.
#[derive(Debug, Clone, Default)]
struct Lanes {
    held: Box<[Held]>,
    /// What each lane reads, holding its last pitch once its notes end.
    now: Box<[Cv]>,
    /// The lanes with a note that started this sample.
    heard: Box<[bool]>,
    /// Notes started on any lane.
    count: u32,
}

/// The notes a control lane holds: for each pitch, the sample it ends at
/// and its velocity.
#[derive(Debug, Clone)]
struct Held {
    notes: Box<[(i64, f32); 128]>,
    /// The pitches held, a bit each.
    on: u128,
    /// Those that started last, and when.
    new: (i64, u128),
}

impl Default for Held {
    fn default() -> Held {
        Held { notes: Box::new([(0, 0.0); 128]), on: 0, new: (0, 0) }
    }
}

impl Held {
    /// The pitches held, lowest first.
    fn pitches(&self) -> impl Iterator<Item = usize> + use<> {
        let mut on = self.on;
        std::iter::from_fn(move || {
            let p = (on != 0).then(|| on.trailing_zeros() as usize)?;
            on &= on - 1;
            Some(p)
        })
    }
}

impl Lanes {
    /// Makes room for `n` lanes (before it plays).
    fn grow(&mut self, n: usize) {
        if n > self.now.len() {
            self.held = vec![Held::default(); n].into();
            self.now = vec![Cv::default(); n].into();
            self.heard = vec![false; n].into();
        }
    }

    /// A lane note starts at `t`.
    fn start(&mut self, e: &NoteEvent, t: i64) {
        let i = e.lane as usize - 1;
        let Some(lane) = self.held.get_mut(i) else { return };
        let (p, end) = (e.pitch.min(127) as usize, t + e.len.max(1));
        let was = if lane.on >> p & 1 == 1 { lane.notes[p].0 } else { end };
        lane.notes[p] = (end.max(was), e.velocity);
        lane.on |= 1 << p;
        if lane.new.0 != t {
            lane.new = (t, 0);
        }
        lane.new.1 |= 1 << p;
        self.heard[i] = true;
        self.count = self.count.wrapping_add(1);
        self.now[i].at = self.count;
        self.update(t);
    }

    /// The pitch and velocity of the `rank`th note (lowest first) that
    /// started at `t` on `lane` (counted from 1), or of the last of them.
    fn started(&self, lane: u16, t: i64, rank: usize) -> Option<(f32, f32)> {
        let held = self.held.get((lane as usize).checked_sub(1)?)?;
        let mut on = if held.new.0 == t { held.new.1 } else { 0 };
        for _ in 0..rank.min((on.count_ones() as usize).saturating_sub(1)) {
            on &= on - 1;
        }
        let p = (on != 0).then(|| on.trailing_zeros() as usize)?;
        Some((p as f32, held.notes[p].1))
    }

    /// Every lane note stops.
    fn cut(&mut self) {
        self.held.iter_mut().for_each(|h| (h.on, h.new.1) = (0, 0));
        self.now.iter_mut().for_each(|c| c.v[0] = 0.0);
    }

    /// Drops the notes ended by `t` and works out the lanes: the gate is
    /// high while a note holds; pitch and velocity are the lowest held
    /// note's (a chord's root).
    fn update(&mut self, t: i64) {
        for (lane, now) in self.held.iter_mut().zip(&mut self.now) {
            for p in lane.pitches() {
                if lane.notes[p].0 <= t {
                    lane.on &= !(1 << p);
                }
            }
            match lane.pitches().next() {
                Some(p) => now.v = [1.0, p as f32, lane.notes[p].1],
                None => now.v[0] = 0.0,
            }
        }
    }

    /// The first sample after `t` where a held note ends.
    fn next_end(&self) -> Option<i64> {
        self.held.iter().flat_map(|h| h.pitches().map(|p| h.notes[p].0)).min()
    }
}

fn reg(r: &[f32], i: Reg, default: f32) -> f32 {
    if i == NONE { default } else { r[i as usize] }
}

impl Instrument {
    fn with(events: Vec<NoteEvent>, engine: Engine) -> Instrument {
        Instrument {
            seq: Sequencer::new(events),
            clock: 0,
            engine,
            curves: Arc::from([]),
            lanes: Lanes::default(),
            ctl: None,
            knobs: Box::default(),
            knob_tap: None,
            clocks: Box::default(),
            song: Transport::default(),
            rows: false,
            beside: None,
            hold: None,
        }
        .with_lanes()
    }

    /// With room for the control lanes its notes play on.
    fn with_lanes(mut self) -> Instrument {
        self.lanes.grow(self.seq.lanes());
        self
    }

    /// The same instrument with session clips it can launch.
    pub fn with_clips(mut self, clips: Vec<SessionClip>) -> Instrument {
        self.seq.set_clips(clips);
        self.with_lanes()
    }

    /// The same instrument rolling the dice numbered `dice` for all that is
    /// random in it. Comes before [`Instrument::with_control`]; one that
    /// takes over from another goes on with the other's.
    pub fn with_dice(mut self, dice: u32) -> Instrument {
        self.clock = dice as u64;
        self
    }

    /// The same instrument with the curves its notes follow (see
    /// [`NoteEvent::curves`]).
    pub fn with_curves(mut self, curves: Arc<[TouchCurves]>) -> Instrument {
        if let Engine::Patch(v) = &self.engine {
            write(&v.0.program).patch.curves = curves.clone();
        }
        self.curves = curves;
        self
    }

    pub(crate) fn seq_mut(&mut self) -> &mut Sequencer {
        &mut self.seq
    }

    /// The key of the session clip playing, if any.
    pub fn playing_clip(&self) -> Option<u64> {
        self.seq.playing()
    }

    /// An instrument running `patch`, with room for all it has.
    pub fn patch(events: Vec<NoteEvent>, mut patch: Patch) -> Instrument {
        sanitize(&mut patch);
        Instrument::with(events, Engine::Patch(Voices(Arc::new(Bank::new(patch)))))
    }

    /// The same instrument with a control patch (see [`Control`]), whose
    /// registers can move `knobs` (see [`LiveKnob`]) and drive clocks; with
    /// neither it is dropped. It plays blocks of up to `max_block` samples.
    pub fn with_control(mut self, mut patch: Patch, max_block: usize) -> Instrument {
        sanitize(&mut patch);
        let on_reg = |c: &ClockIn| c.reg(0).is_some() || c.reg(1).is_some();
        let clocks = if self.clocks.iter().any(on_reg) { self.clocks.to_vec() } else { Vec::new() };
        let mut c = Control::new(patch, clocks, max_block, self.clock);
        c.track = Track::new(&self.knobs, max_block);
        self.ctl = (!self.knobs.is_empty() || !c.clocks.is_empty()).then(|| Box::new(c));
        self
    }

    /// The same instrument with sources a clock steps through: what each
    /// clock hears, and what it plays in the arrangement (session clips
    /// bring their own). Comes before [`Instrument::with_control`].
    pub fn with_clocks(mut self, clocks: Vec<ClockIn>, parts: Vec<Clocked>) -> Instrument {
        self.clocks = clocks.into_boxed_slice();
        self.seq.set_clocked(parts);
        self.with_lanes()
    }

    /// The same instrument with what is worked out as the arrangement plays
    /// (session clips bring their own).
    pub fn with_live(mut self, parts: Vec<LivePart>) -> Instrument {
        self.seq.set_live(parts);
        self.with_lanes()
    }

    /// The same instrument with live knobs, moved by the control patch
    /// given after (see [`Instrument::with_control`]), which show where they
    /// are in `tap`.
    pub fn with_knobs(mut self, knobs: Vec<LiveKnob>, tap: Arc<ModTap>) -> Instrument {
        self.knob_tap = (!knobs.is_empty()).then_some(tap);
        self.knobs = knobs.into_boxed_slice();
        self
    }
}

/// Tidies a patch: routes grouped and to what it has, sends of exports it
/// has, room for its voices.
fn sanitize(patch: &mut Patch) {
    let n = patch.mods.len();
    patch.routes.retain(|r| (r.module as usize) < n && (r.param as usize) < MAX_PARAMS && r.depth.is_finite());
    patch.routes.sort_by_key(|r| (r.module, r.param));
    patch.room = patch.room.max(MAX_VOICES);
    patch.room = patch.room.max(patch.wants());
    if patch.buses.is_none() {
        patch.sends.clear();
        patch.bus_reads.clear();
    }
    let ne = patch.exports.len();
    patch.sends.retain(|(e, _)| (*e as usize) < ne);
    if patch.taps.is_none() && patch.sends.is_empty() {
        patch.exports.clear();
    }
}

impl Instrument {
    /// Where a patch sends signals to its track's fx.
    pub(crate) fn taps(&self) -> Option<Arc<Taps>> {
        match &self.engine {
            Engine::Patch(v) => read(&v.0.program).patch.taps.clone(),
            _ => None,
        }
    }

    /// Sends the patch's signals to `taps` instead (for a copied schedule).
    pub(crate) fn set_taps(&mut self, taps: Arc<Taps>) {
        if let Engine::Patch(v) = &mut self.engine {
            write(&v.0.program).patch.taps = Some(taps);
        }
    }

    /// Where the track's fx sends signals back to the patch.
    pub(crate) fn returns(&self) -> Option<Arc<Returns>> {
        match &self.engine {
            Engine::Patch(v) => read(&v.0.program).patch.returns.clone(),
            _ => None,
        }
    }

    /// Reads the signals sent back from `returns` instead (for a copied
    /// schedule).
    pub(crate) fn set_returns(&mut self, returns: Arc<Returns>) {
        if let Engine::Patch(v) = &mut self.engine {
            write(&v.0.program).patch.returns = Some(returns);
        }
    }

    /// The buses the patch sends to or hears.
    pub(crate) fn buses(&self) -> Option<Arc<crate::Buses>> {
        let own = match &self.engine {
            Engine::Patch(v) => read(&v.0.program).patch.buses.clone(),
            _ => None,
        };
        own.or_else(|| self.ctl.as_ref()?.patch.buses.clone())
    }

    /// Uses `buses` instead (for a copied schedule).
    pub(crate) fn set_buses(&mut self, buses: Arc<crate::Buses>) {
        if let Some(b) = self.ctl.as_mut().and_then(|c| c.patch.buses.as_mut()) {
            *b = buses.clone();
        }
        if let Engine::Patch(v) = &mut self.engine {
            write(&v.0.program).patch.buses = Some(buses);
        }
    }

    /// The voices of a patch that runs a block at a time, which other
    /// threads can help run.
    pub(crate) fn bank(&self) -> Option<&Arc<Bank>> {
        match &self.engine {
            Engine::Patch(v) if v.0.blockwise() => Some(&v.0),
            _ => None,
        }
    }

    /// The drum rack, with `level` in dB, `tune` in semitones and `decay` as
    /// a length multiplier, every note on its General MIDI pad (see
    /// [`Instrument::with_pads`]).
    pub fn drums(events: Vec<NoteEvent>, level_db: f32, tune: f32, decay: f32) -> Instrument {
        Instrument::with(
            events,
            Engine::Drums {
                kit: Kit { tune, decay },
                level: db_gain(level_db),
                pads: Box::new(std::array::from_fn(|n| Pad::gm(n as u8))),
                voices: vec![drums::Voice::default(); MAX_VOICES].into(),
                on: vec![false; MAX_VOICES].into(),
                ages: vec![0; MAX_VOICES].into(),
                lr: vec![(1.0, 1.0); MAX_VOICES].into(),
                count: MAX_VOICES,
            },
        )
    }

    /// This drum rack or sampler playing `count` notes at once, with room for
    /// `room` where the knob can go up mid-song.
    pub fn with_voices(mut self, count: usize, room: usize) -> Instrument {
        let room = room.max(count).max(1);
        match &mut self.engine {
            Engine::Drums { voices, on, ages, lr, count: c, .. } => {
                *voices = vec![drums::Voice::default(); room].into();
                *on = vec![false; room].into();
                *ages = vec![0; room].into();
                *lr = vec![(1.0, 1.0); room].into();
                *c = count.max(1);
            }
            Engine::Sampler(s) => s.make_room(room),
            Engine::Multi(s) => s.make_room(room),
            _ => {}
        }
        self
    }

    /// The sampler playing `sample` (silent without one). Parameters: level
    /// (dB), root note, tune (semitones), start (0–1), mode ([`crate::PlayMode`]
    /// index), attack (s), release (s), velocity sensitivity (0–1), loop start (0–1),
    /// voices (16 when 0).
    pub fn sampler(events: Vec<NoteEvent>, sample: Option<Arc<Sample>>, params: [f32; MAX_PARAMS]) -> Instrument {
        Instrument::with(events, Engine::Sampler(Sampler::new(sample, params)))
    }

    /// The multisampler playing the recordings of `map`. Parameters: level
    /// (dB), tune (semitones), attack (s), release (s), velocity sensitivity
    /// (0–1), what picks the layer (0 velocity, 1 dynamics), dynamics (0–1),
    /// blend (0–1), takes ([`crate::Takes`] index), voices (16 when 0).
    pub fn multi(events: Vec<NoteEvent>, map: KeyMap, params: [f32; MAX_PARAMS]) -> Instrument {
        Instrument::with(events, Engine::Multi(Multi::new(Arc::new(map), params)))
    }

    /// The 808 bass. Parameters: level (dB), tune (semitones), decay (s),
    /// glide (s), punch (semitones), drive (0–1), tone (Hz).
    pub fn bass_808(events: Vec<NoteEvent>, params: [f32; MAX_PARAMS]) -> Instrument {
        Instrument::with(
            events,
            Engine::Bass { voice: Bass808::default(), params, lr: (1.0, 1.0), touch: Touch::default() },
        )
    }

    /// The guitar. Parameters: level (dB), type, play, legato, glide (s),
    /// pickup, pick position, pick, ring, mute, vibrato (cents), its rate
    /// (Hz), strum (s), human, noise, tune (semitones); see
    /// [`guitar::Params`].
    pub fn guitar(events: Vec<NoteEvent>, params: [f32; MAX_PARAMS]) -> Instrument {
        let guitar = Box::new(Guitar::new(guitar::STRINGS));
        Instrument::with(events, Engine::Guitar { guitar, params, touch: Default::default() })
    }

    /// The instruments of `layers` side by side, each playing the notes
    /// its [`Keys`] let through (their own note events are dropped).
    /// Parameters of layer `i` are slot `i` (see [`Instrument::set_param`]).
    pub fn layered(events: Vec<NoteEvent>, layers: Vec<(Instrument, Keys)>) -> Instrument {
        let layers =
            layers.into_iter().map(|(i, keys)| Layer { engine: i.engine, keys, out: None, late: None }).collect();
        Instrument::with(events, Engine::Layers(layers))
    }

    /// This patch with the instruments of `layers` next to it, which play
    /// the same notes, each those its [`Keys`] let through. The layers'
    /// parameters are at the slots of [`Instrument::layered`] from
    /// [`BESIDE`] on.
    pub fn with_beside(mut self, layers: Vec<(Instrument, Keys)>) -> Instrument {
        self.beside = Some(Box::new(Instrument::layered(Vec::new(), layers).engine));
        self
    }

    /// Its layers: what it is, or what plays next to its patch.
    fn layers_mut(&mut self) -> Option<&mut Engine> {
        let e = match self.beside.as_deref_mut() {
            Some(e) => e,
            None => &mut self.engine,
        };
        matches!(e, Engine::Layers(_)).then_some(e)
    }

    /// A hosted plugin (`key` names it across schedules), to play as one
    /// layer of [`Instrument::layered`]; without a processor it is silent.
    /// Parameters: level (dB), then the plugin's knobs.
    pub fn plugged(key: u64, ext: Option<Box<dyn crate::External>>, params: [f32; MAX_PARAMS]) -> Instrument {
        Instrument::with(Vec::new(), Engine::Plugged(Plugged::new(key, ext, params)))
    }

    /// These layers with room for the plugins among them to play blocks of
    /// up to `max_block`, and the others held back to line up with the
    /// latest plugin.
    pub fn with_plugins(mut self, max_block: usize) -> Instrument {
        let latest = self.latency();
        if self.beside.is_some() && latest > 0 {
            self.hold = Some(Box::new(Late { buf: crate::Buf::new(max_block), line: Line::new(latest), at: 0 }));
        }
        if let Some(Engine::Layers(layers)) = self.layers_mut()
            && layers.iter().any(|l| matches!(l.engine, Engine::Plugged(_)))
        {
            for l in layers.iter_mut() {
                let own = own_latency(&l.engine);
                if matches!(l.engine, Engine::Plugged(_)) || own < latest {
                    l.late = Some(Late { buf: crate::Buf::new(max_block), line: Line::new(latest - own), at: 0 });
                }
            }
        }
        self
    }

    /// How late its output is, in samples: as late as its latest plugin.
    pub fn latency(&self) -> usize {
        match self.beside.as_deref().unwrap_or(&self.engine) {
            Engine::Layers(layers) => layers.iter().map(|l| own_latency(&l.engine)).max().unwrap_or(0),
            _ => 0,
        }
    }

    /// These layers playing into outs of their own instead of the
    /// instrument's output: each (layer, out) sends out `i` as channels
    /// `2i` and `2i + 1` of `taps` (sized for the schedule's largest block).
    /// With `main` set, a layer plays into the instrument's output as well.
    pub fn with_outs(mut self, taps: Arc<Taps>, outs: &[(usize, u16, bool)]) -> Instrument {
        if let Some(Engine::Layers(layers)) = self.layers_mut() {
            let n = taps.len;
            for &(layer, index, main) in outs {
                if let Some(l) = layers.get_mut(layer)
                    && (2 * index as usize + 1) < taps.signals()
                {
                    l.out = Some(LayerOut { taps: taps.clone(), index, main, buf: crate::Buf::new(n) });
                }
            }
        }
        self
    }

    /// Where its layers' own outs go.
    pub(crate) fn outs(&self) -> Option<Arc<Taps>> {
        match self.beside.as_deref().unwrap_or(&self.engine) {
            Engine::Layers(layers) => layers.iter().find_map(|l| l.out.as_ref().map(|o| o.taps.clone())),
            _ => None,
        }
    }

    /// Sends its layers' own outs to `taps` instead (for a copied schedule).
    pub(crate) fn set_outs(&mut self, taps: Arc<Taps>) {
        if let Some(Engine::Layers(layers)) = self.layers_mut() {
            for o in layers.iter_mut().filter_map(|l| l.out.as_mut()) {
                o.taps = taps.clone();
            }
        }
    }

    /// This drum rack playing `pads` (by note; notes past the end play
    /// nothing). Other instruments are unchanged.
    pub fn with_pads(mut self, map: &[Pad]) -> Instrument {
        if let Engine::Drums { pads, .. } = &mut self.engine {
            for (n, p) in pads.iter_mut().enumerate() {
                *p = map.get(n).copied().unwrap_or_default();
            }
        }
        self
    }

    /// This sampler cut at `slices` (frames, rising): each note from
    /// [`crate::SLICE_BASE`] up plays one slice. Other instruments are unchanged.
    pub fn with_slices(mut self, slices: Arc<[u64]>) -> Instrument {
        if let Engine::Sampler(s) = &mut self.engine {
            s.slices = slices;
        }
        self
    }

    /// Sets parameter `index` of module `slot` (the drum rack and the
    /// sampler are slot 0; the drum rack's parameters are level dB, tune,
    /// decay, and the pad of note `n` is slot `n + 1`, its parameters sound
    /// (an index into [`drums::Kind::ALL`], below 0 for unmapped), level dB,
    /// tune, decay and pan). Returns false if there is no such parameter.
    ///
    /// Of a rack that is a layer or plays in a patch, the pad of note `n` is
    /// slot [`pad_slot`].
    pub fn set_param(&mut self, slot: u16, index: u8, v: f32) -> bool {
        match (slot & BESIDE, self.beside.as_deref_mut()) {
            (0, _) => set_param(&mut self.engine, slot, index, v),
            (_, Some(e)) => set_param(e, slot & !BESIDE, index, v),
            _ => false,
        }
    }

    pub(crate) fn adopt(&mut self, old: &mut Instrument) {
        self.clock = old.clock;
        self.song = old.song;
        self.rows |= old.rows;
        self.seq.adopt(&old.seq);
        if let (Some(c), Some(o)) = (self.ctl.as_deref_mut(), old.ctl.as_deref_mut()) {
            c.adopt(o);
        }
        adopt(&mut self.engine, &mut old.engine);
        remap(&mut self.engine, &old.curves, &self.curves);
        // layers carry on whether or not a patch plays next to them now
        let curves = self.curves.clone();
        let moved = self.beside.is_some() || old.beside.is_some();
        if moved && let (Some(a), Some(b)) = (self.layers_mut(), old.layers_mut()) {
            adopt(a, b);
            remap(a, &old.curves, &curves);
        }
        if let (Some(a), Some(b)) = (&mut self.hold, &mut old.hold) {
            a.line.adopt(&mut b.line);
        }
    }

    /// Turns a module of the patch (or of the `control` patch) on or off
    /// from the next sample on.
    pub(crate) fn turn(&mut self, control: bool, slot: usize, turn: Turn, song: &Transport, sr: f32) {
        self.rows = true;
        if control {
            let Some(c) = self.ctl.as_deref_mut() else { return };
            let Some(m) = c.patch.mods.get_mut(slot) else { return };
            if let (true, Turn::On(age)) = (m.on.turn(turn), turn) {
                restart(&mut c.voice.st[slot], m.kind, &m.params, age, song, sr);
            }
        } else if let Engine::Patch(voices) = &self.engine {
            let mut program = write(&voices.0.program);
            let Some(m) = program.patch.mods.get_mut(slot) else { return };
            if let (true, Turn::On(age)) = (m.on.turn(turn), turn) {
                for v in voices.0.all().each() {
                    restart(&mut v.st[slot], m.kind, &m.params, age, song, sr);
                }
            }
        }
    }

    /// `len` samples have run: the modules that turn on and off went on.
    fn advance_rows(&mut self, len: usize, sr: f32) {
        let go = |m: &mut VModule| {
            if !m.on.plain() {
                m.on.advance(len, control_step(sr), true);
            }
        };
        if let Some(c) = self.ctl.as_deref_mut() {
            c.patch.mods.iter_mut().for_each(go);
        }
        if let Engine::Patch(voices) = &self.engine {
            write(&voices.0.program).patch.mods.iter_mut().for_each(go);
        }
    }

    pub(crate) fn release_all(&mut self) {
        release(&mut self.engine);
        release_free(&mut self.engine);
        self.beside.iter_mut().for_each(|b| release(b));
        self.lanes.cut();
        self.publish();
        self.seq.invalidate();
    }

    /// Starts (`on`) or releases a note played live, held until released.
    pub(crate) fn live(&mut self, pitch: u8, velocity: f32, on: bool, sr: f64) {
        let beside = self.beside.as_deref_mut();
        play_live(&mut self.engine, beside, &mut self.clock, pitch, velocity, on, sr as f32);
    }

    /// Moves dimension `dim` (bend, pressure, slide) of the live note at `pitch`.
    pub(crate) fn touch(&mut self, pitch: u8, dim: usize, v: f32) {
        let e = NoteEvent { feed: ANY_FEED, ..NoteEvent::new(0, 0, pitch, 0.0) };
        touch_live(&mut self.engine, &e, dim, v);
        self.beside.iter_mut().for_each(|b| touch_live(b, &e, dim, v));
    }
}

/// Added to the slot of a layer that plays next to a patch.
pub const BESIDE: u16 = 1 << 15;
/// Marks the slot of a drum rack's pad.
const PADS: u16 = 1 << 14;

/// The slot of the pad of `note` of the drum rack at slot `rack` (a layer,
/// or a patch's module), if it has one: the first 128 slots do.
pub fn pad_slot(rack: u16, note: u8) -> Option<u16> {
    let (beside, rack) = (rack & BESIDE, rack & !BESIDE);
    (rack < 128 && note < 128).then_some(beside | PADS | rack << 7 | note as u16)
}

/// The rack and the slot in it that a [`pad_slot`] names.
fn pad_of(slot: u16) -> Option<(usize, u16)> {
    (slot & PADS != 0).then_some(((slot >> 7 & 127) as usize, (slot & 127) + 1))
}

fn own_latency(engine: &Engine) -> usize {
    match engine {
        Engine::Plugged(p) => p.latency(),
        _ => 0,
    }
}

/// [`Instrument::set_param`] on an engine.
fn set_param(engine: &mut Engine, slot: u16, index: u8, v: f32) -> bool {
    match engine {
        Engine::Patch(voices) if slot & PADS != 0 => {
            let Some((module, pad)) = pad_of(slot) else { return false };
            let program = read(&voices.0.program);
            let Some(i) = program.patch.players.iter().position(|p| p.module as usize == module) else { return false };
            let mut ok = true;
            for voice in voices.0.all().each() {
                ok &= set_param(&mut voice.play[i], pad, index, v);
            }
            ok
        }
        Engine::Patch(voices) => match write(&voices.0.program).patch.mods.get_mut(slot as usize) {
            Some(m) if (index as usize) < MAX_PARAMS => {
                m.params[index as usize] = v;
                true
            }
            _ => false,
        },
        Engine::Drums { pads, .. } if slot > 0 => {
            let Some(p) = pads.get_mut(slot as usize - 1) else { return false };
            match index {
                0 => {
                    p.on = v >= 0.0;
                    p.kind = drums::Kind::from_index(v);
                }
                1 => p.gain = db_gain(v),
                2 => p.tune = v,
                3 => p.decay = v,
                4 => p.pan = v,
                _ => return false,
            }
            true
        }
        Engine::Drums { kit, level, count, voices, .. } => match (slot, index) {
            (0, 3) => {
                *count = voices_set(v).min(voices.len());
                true
            }
            (0, 0) => {
                *level = db_gain(v);
                true
            }
            (0, 1) => {
                kit.tune = v;
                true
            }
            (0, 2) => {
                kit.decay = v;
                true
            }
            _ => false,
        },
        Engine::Sampler(Sampler { params, .. }) | Engine::Multi(Multi { params, .. }) => match (slot, index as usize) {
            (0, i) if i < MAX_PARAMS => {
                params[i] = v;
                true
            }
            _ => false,
        },
        Engine::Bass { params, .. } => match (slot, index as usize) {
            (0, i) if i < 7 => {
                params[i] = v;
                true
            }
            _ => false,
        },
        Engine::Guitar { params, .. } => match (slot, params.get_mut(index as usize)) {
            (0, Some(x)) => {
                *x = v;
                true
            }
            _ => false,
        },
        Engine::Plugged(p) => match p.params.get_mut(index as usize) {
            Some(x) if slot == 0 => {
                *x = v;
                true
            }
            _ => false,
        },
        Engine::Layers(layers) => {
            let (layer, slot) = pad_of(slot).unwrap_or((slot as usize, 0));
            layers.get_mut(layer).is_some_and(|l| set_param(&mut l.engine, slot, index, v))
        }
    }
}

/// Carries the sounding voices of `old` over into `engine`, where they
/// still fit.
fn adopt(engine: &mut Engine, old: &mut Engine) {
    match (engine, old) {
        // voices carry over only if the patch kept its shape
        (Engine::Patch(voices), Engine::Patch(ov)) => {
            let (mut p, op) = (write(&voices.0.program), read(&ov.0.program));
            let (p, op) = (&mut p.patch, &op.patch);
            if p.mods.len() == op.mods.len()
                && p.mods.iter().zip(&op.mods).all(|(a, b)| a.kind == b.kind && a.outs == b.outs)
            {
                p.mods.iter_mut().zip(&op.mods).for_each(|(a, b)| a.on.adopt(&b.on));
                let (mut to, mut from) = (voices.0.all(), ov.0.all());
                for (a, b) in to.0.iter_mut().zip(&mut from.0) {
                    for (x, y) in a.voices.iter_mut().zip(b.voices.iter_mut()) {
                        x.adopt(y);
                        if p.routes != op.routes {
                            x.tick = 0;
                        }
                    }
                    // the same modules, so the same layout for each voice
                    if a.aux.len() == b.aux.len() {
                        std::mem::swap(&mut a.aux, &mut b.aux);
                    } else {
                        fit(&mut a.aux, &b.aux);
                    }
                }
            }
        }
        (Engine::Drums { voices, on, ages, lr, .. }, Engine::Drums { voices: v2, on: o2, ages: a2, lr: l2, .. }) => {
            let n = v2.len();
            if n <= voices.len() {
                voices[..n].copy_from_slice(v2);
                on[..n].copy_from_slice(o2);
                ages[..n].copy_from_slice(a2);
                lr[..n].copy_from_slice(l2);
                return;
            }
            let mut n = 0;
            for i in (0..v2.len()).filter(|&i| o2[i]) {
                // the newest, where there is room for fewer
                let to = if n < voices.len() {
                    n += 1;
                    n - 1
                } else {
                    match (0..n).min_by_key(|&k| ages[k]).filter(|&k| ages[k] < a2[i]) {
                        Some(k) => k,
                        None => continue,
                    }
                };
                (voices[to], on[to], ages[to], lr[to]) = (v2[i], true, a2[i], l2[i]);
            }
        }
        (Engine::Sampler(s), Engine::Sampler(o)) if s.same_sound(o) => {
            s.adopt(o);
        }
        (Engine::Multi(s), Engine::Multi(o)) => s.adopt(o),
        (Engine::Bass { voice, lr, touch, .. }, Engine::Bass { voice: v2, lr: l2, touch: t2, .. }) => {
            *voice = *v2;
            *lr = *l2;
            *touch = *t2;
        }
        (Engine::Guitar { guitar, touch, .. }, Engine::Guitar { guitar: g2, touch: t2, .. }) => {
            guitar.adopt(g2);
            **touch = **t2;
        }
        (Engine::Layers(a), Engine::Layers(b)) => {
            for (i, x) in a.iter_mut().enumerate() {
                // a plugin is its own wherever it moved: its notes must end
                let y = match &x.engine {
                    Engine::Plugged(p) => {
                        b.iter_mut().find(|y| matches!(&y.engine, Engine::Plugged(q) if q.key == p.key))
                    }
                    _ => b.get_mut(i),
                };
                let Some(y) = y else { continue };
                adopt(&mut x.engine, &mut y.engine);
                if let (Some(a), Some(b)) = (&mut x.late, &mut y.late) {
                    a.line.adopt(&mut b.line);
                }
            }
        }
        (Engine::Plugged(p), Engine::Plugged(o)) => p.adopt(o),
        _ => {}
    }
}

/// Starts (`on`) or releases a note held until released.
#[allow(clippy::too_many_arguments)]
fn play_live(
    engine: &mut Engine,
    beside: Option<&mut Engine>,
    clock: &mut u64,
    pitch: u8,
    velocity: f32,
    on: bool,
    sr: f32,
) {
    let e = NoteEvent { feed: ANY_FEED, ..NoteEvent::new(0, crate::LIVE_HOLD, pitch, velocity) };
    if on {
        *clock += 1;
    }
    for engine in std::iter::once(engine).chain(beside) {
        if on {
            start_at(engine, *clock, &e, sr);
        } else {
            stop_live(engine, &e);
        }
    }
}

/// Releases the live note `e` started.
fn stop_live(engine: &mut Engine, e: &NoteEvent) {
    let pitch = e.pitch;
    {
        match engine {
            Engine::Patch(voices) => {
                let mut all = voices.0.all();
                for v in all.each() {
                    if v.active && v.feed == ANY_FEED && v.pitch == pitch as f32 && v.remaining > crate::LIVE_HOLD / 2 {
                        v.remaining = -1;
                        v.play.iter_mut().for_each(release);
                    }
                }
            }
            Engine::Sampler(s) => s.release_live(pitch),
            Engine::Multi(s) => s.release_live(pitch),
            Engine::Plugged(p) => p.release_live(pitch),
            Engine::Bass { voice, .. } => voice.release(),
            Engine::Guitar { guitar, .. } => guitar.release(Some(pitch as f32)),
            Engine::Drums { .. } => {}
            Engine::Layers(layers) => {
                for l in layers.iter_mut() {
                    if let Some(e) = l.keys.hear(e) {
                        stop_live(&mut l.engine, &e);
                    }
                }
            }
        }
    }
}

/// Moves dimension `dim` of the live note `e` started.
fn touch_live(engine: &mut Engine, e: &NoteEvent, dim: usize, x: f32) {
    match engine {
        Engine::Patch(voices) => {
            let program = read(&voices.0.program);
            let mut all = voices.0.all();
            for v in all.each() {
                if v.active && v.feed == ANY_FEED && v.pitch == e.pitch as f32 && v.remaining > crate::LIVE_HOLD / 2 {
                    v.touch.set(dim, x);
                    for (p, play) in program.patch.players.iter().zip(v.play.iter_mut()) {
                        if let Some(e) = p.keys.hear(e) {
                            touch_live(play, &e, dim, x);
                        }
                    }
                }
            }
        }
        Engine::Sampler(s) => s.touch_live(e.pitch, dim, x),
        Engine::Multi(s) => s.touch_live(e.pitch, dim, x),
        Engine::Plugged(p) => p.touch_live(e.pitch, dim, x),
        Engine::Bass { voice, touch, .. } => {
            // one voice: only the note it is playing now moves it
            if voice.plays(e.pitch as f32) {
                touch.set(dim, x);
            }
        }
        Engine::Guitar { guitar, touch, .. } => {
            if let Some(i) = guitar.playing(e.pitch as f32) {
                touch[i].set(dim, x);
            }
        }
        Engine::Drums { .. } => {}
        Engine::Layers(layers) => {
            for l in layers.iter_mut() {
                if let Some(e) = l.keys.hear(e) {
                    touch_live(&mut l.engine, &e, dim, x);
                }
            }
        }
    }
}

/// Points every voice's touch at the same curves in `new`.
fn remap(engine: &mut Engine, old: &[TouchCurves], new: &[TouchCurves]) {
    if old.is_empty() && new.is_empty() {
        return;
    }
    match engine {
        Engine::Patch(voices) => {
            voices.0.all().each().for_each(|v| {
                v.touch.remap(old, new);
                v.play.iter_mut().for_each(|p| remap(p, old, new));
            });
        }
        Engine::Sampler(s) => s.remap(old, new),
        Engine::Multi(s) => s.remap(old, new),
        Engine::Plugged(p) => p.remap(old, new),
        Engine::Bass { touch, .. } => touch.remap(old, new),
        Engine::Guitar { touch, .. } => touch.iter_mut().for_each(|t| t.remap(old, new)),
        Engine::Drums { .. } => {}
        Engine::Layers(layers) => layers.iter_mut().for_each(|l| remap(&mut l.engine, old, new)),
    }
}

/// Releases every held note.
fn release(engine: &mut Engine) {
    match engine {
        Engine::Patch(voices) => release_voices(&mut voices.0.all()),
        Engine::Sampler(s) => s.release_all(),
        Engine::Multi(s) => s.release_all(),
        Engine::Plugged(p) => p.release_all(),
        Engine::Bass { voice, .. } => voice.release(),
        Engine::Guitar { guitar, .. } => guitar.release(None),
        Engine::Drums { .. } => {}
        Engine::Layers(layers) => {
            for l in layers.iter_mut() {
                release(&mut l.engine);
            }
        }
    }
}

/// Releases a patch's held notes.
fn release_voices(voices: &mut Locked) {
    for v in voices.each().filter(|v| v.active && v.remaining >= 0 && v.feed != FREE_FEED) {
        v.remaining = -1;
        v.play.iter_mut().for_each(release);
    }
}

/// Starts a note on a patch's free (or oldest) voice; `clock` is this
/// start's count. Says which voice.
fn start_voice(patch: &Patch, voices: &mut Locked, clock: u64, e: &NoteEvent, sr: f32) -> Option<usize> {
    if !patch.hears(e.feed) && !patch.players.iter().any(|p| p.keys.plays(e)) {
        return None;
    }
    let rolled = e.expr.roll(e.velocity, clock, e.pitch);
    let n = patch.voices();
    let slot = (0..n)
        .find(|&i| !voices.get(i).active)
        .unwrap_or_else(|| (0..n).min_by_key(|&i| voices.get(i).age).unwrap_or(0));
    for (i, p) in patch.players.iter().enumerate() {
        if let Some(e) = p.keys.hear(e) {
            hand_over(voices, i, slot, &e);
        }
    }
    let (v, aux) = voices.split(slot);
    let fresh = !v.active;
    v.tied.fill(None);
    v.feed = e.feed;
    v.ev = *e;
    for (p, play) in patch.players.iter().zip(v.play.iter_mut()) {
        if let Some(e) = &p.keys.hear(e) {
            // the way out of the patch pans and scales the note
            let plain = crate::Rolled { pan: 0.0, gain: 1.0, ..rolled };
            if let Some(m) = patch.mods.get(p.module as usize) {
                tune(play, &m.params, sr);
            }
            start_rolled(play, clock, e, plain, sr);
        } else if !p.driven || fresh {
            silence(play);
        }
    }
    v.active = true;
    v.remaining = e.len.max(1);
    v.pitch = e.pitch as f32;
    v.touch = Touch::start(e);
    v.vel = rolled.velocity;
    v.pan = rolled.pan;
    v.gain = rolled.gain;
    v.age = clock;
    v.fade = if fresh { 0.0 } else { v.fade };
    v.tick = 0;
    if fresh {
        v.regs.fill(0.0);
        v.fb.fill(0.0);
        aux.fill(0.0);
        for (i, s) in v.st.iter_mut().enumerate() {
            *s = ModState { noise: Noise::new(crate::dice(clock, i)), ..ModState::default() };
        }
    }
    Some(slot)
}

/// Starts a note of the song at `t`: in a patch, the how manieth of its
/// source's there it is says which notes beside it go with it (see
/// [`Node::with`]).
fn start_song(engine: &mut Engine, clock: &mut u64, e: &NoteEvent, sr: f32, lanes: &Lanes, t: i64) {
    let Engine::Patch(bank) = engine else { return start(engine, clock, e, sr) };
    *clock += 1;
    let (program, mut voices) = (read(&bank.0.program), bank.0.all());
    let patch = &program.patch;
    let Some(slot) = start_voice(patch, &mut voices, *clock, e, sr) else { return };
    voices.split(slot).0.began = t;
    if !patch.sources.iter().flatten().any(|n| n.with) {
        return;
    }
    let alongside = |v: &&mut PVoice| v.active && v.began == t && v.feed == e.feed && v.remaining >= 0;
    let rank = voices.each().filter(alongside).count() - 1;
    let v = voices.split(slot).0;
    for (tied, nodes) in v.tied.iter_mut().zip(&patch.sources) {
        let other = nodes.iter().find(|n| n.with && !n.plays(e.feed));
        *tied = other.and_then(|n| lanes.started(n.lane, t, rank));
    }
}

/// Lets go of the voice that plays by itself.
fn release_free(engine: &mut Engine) {
    let Engine::Patch(bank) = engine else { return };
    if read(&bank.0.program).patch.free {
        bank.0.all().each().filter(|v| v.feed == FREE_FEED).for_each(|v| v.remaining = v.remaining.min(-1));
    }
}

/// Starts the voice that plays by itself while the song does, if the patch
/// is for one and it isn't there yet.
fn start_free(engine: &mut Engine, clock: &mut u64, sr: f32) {
    let Engine::Patch(bank) = engine else { return };
    let program = read(&bank.0.program);
    if !program.patch.free {
        return;
    }
    let mut voices = bank.0.all();
    if let Some(v) = voices.each().find(|v| v.active && v.feed == FREE_FEED && v.remaining >= 0) {
        v.remaining = crate::LIVE_HOLD;
        return;
    }
    *clock += 1;
    let e = NoteEvent { feed: FREE_FEED, ..NoteEvent::new(0, crate::LIVE_HOLD, MIDDLE as u8, 1.0) };
    start_voice(&program.patch, &mut voices, *clock, &e, sr);
}

/// Before voice `to` plays `e` on player `i`: an 808 is one voice, and so is
/// a guitar's melody, so the note it is on moves there, to slide from; a
/// closed hat chokes the open ones.
fn hand_over(voices: &mut Locked, i: usize, to: usize, e: &NoteEvent) {
    let mut carried = None;
    let mut string = None;
    for vi in (0..voices.len()).filter(|vi| *vi != to) {
        match &mut voices.split(vi).0.play[i] {
            Engine::Bass { voice, .. } if voice.sounding() => carried = Some(std::mem::take(voice)),
            Engine::Guitar { guitar, params, .. } if params[2] > 0.5 && guitar.holding() => string = Some(vi),
            Engine::Drums { pads, voices, on, .. } => {
                let pad = &pads[(e.pitch as usize).min(127)];
                if pad.on && pad.kind == drums::Kind::ClosedHat && voices[0].kind == drums::Kind::OpenHat {
                    on[0] = false;
                }
            }
            _ => {}
        }
    }
    if let (Some(from), Engine::Bass { voice, .. }) = (carried, &mut voices.split(to).0.play[i]) {
        *voice = from;
    }
    // the two guitars change places (nothing is made: an empty set of layers
    // stands in for the one on its way)
    if let Some(from) = string {
        let moving = std::mem::replace(&mut voices.split(from).0.play[i], Engine::Layers(Box::default()));
        let idle = std::mem::replace(&mut voices.split(to).0.play[i], moving);
        voices.split(from).0.play[i] = idle;
    }
}

/// Starts a note on a free (or the oldest) voice.
fn start(engine: &mut Engine, clock: &mut u64, e: &NoteEvent, sr: f32) {
    *clock += 1;
    start_at(engine, *clock, e, sr);
}

/// [`start`] at a clock already counted.
fn start_at(engine: &mut Engine, clock: u64, e: &NoteEvent, sr: f32) {
    start_rolled(engine, clock, e, e.expr.roll(e.velocity, clock, e.pitch), sr);
}

/// [`start_at`] with the note's velocity, pan and gain for this play.
fn start_rolled(engine: &mut Engine, clock: u64, e: &NoteEvent, rolled: crate::Rolled, sr: f32) {
    match engine {
        Engine::Patch(voices) => {
            start_voice(&read(&voices.0.program).patch, &mut voices.0.all(), clock, e, sr);
        }
        Engine::Drums { pads, voices, on, ages, lr, count, .. } => {
            let pad = pads[(e.pitch as usize).min(127)];
            if !pad.on {
                return;
            }
            let kind = pad.kind;
            // a closed hat chokes an open one
            if kind == drums::Kind::ClosedHat {
                for i in 0..voices.len() {
                    if on[i] && voices[i].kind == drums::Kind::OpenHat {
                        on[i] = false;
                    }
                }
            }
            let slot =
                (0..*count).find(|&i| !on[i]).unwrap_or_else(|| (0..*count).min_by_key(|&i| ages[i]).unwrap_or(0));
            voices[slot] = drums::Voice::pad(e.pitch, &pad, rolled.velocity, clock as u32);
            let (gl, gr) = sat_dsp::pan_gains((rolled.pan + pad.pan).clamp(-1.0, 1.0));
            let g = rolled.gain * pad.gain;
            lr[slot] = (gl * g, gr * g);
            on[slot] = true;
            ages[slot] = clock;
        }
        Engine::Sampler(s) => s.start(e, rolled, clock, sr),
        Engine::Multi(s) => s.start(e, rolled, clock, sr),
        Engine::Plugged(p) => p.start(e, rolled),
        Engine::Bass { voice, lr, touch, .. } => {
            *touch = Touch::start(e);
            let (gl, gr) = sat_dsp::pan_gains(rolled.pan);
            *lr = (gl * rolled.gain, gr * rolled.gain);
            voice.note(e.pitch as f32, rolled.velocity, e.len);
        }
        Engine::Guitar { guitar, params, touch } => {
            let (gl, gr) = sat_dsp::pan_gains(rolled.pan);
            let lr = (gl * rolled.gain, gr * rolled.gain);
            let p = guitar_params(params);
            let i = guitar.note(e.pitch as f32, rolled.velocity, e.len, lr, &p, sr);
            touch[i] = Touch::start(e);
        }
        Engine::Layers(layers) => {
            for l in layers.iter_mut() {
                if let Some(e) = l.keys.hear(e) {
                    start_at(&mut l.engine, clock, &e, sr);
                }
            }
        }
    }
}

impl Instrument {
    pub(crate) fn process(
        &mut self,
        out: &mut crate::Buf,
        off: usize,
        len: usize,
        pos: Option<i64>,
        sr: f64,
        song: &Transport,
    ) {
        self.play(out, off, len, pos, sr, song);
        if self.rows {
            self.advance_rows(len, sr as f32);
        }
    }

    fn play(&mut self, out: &mut crate::Buf, off: usize, len: usize, pos: Option<i64>, sr: f64, song: &Transport) {
        if self.seq.starts(pos)
            && let Some(c) = self.ctl.as_deref_mut()
        {
            // a clock that is high where the song starts is a pulse
            c.high.fill([false; 2]);
        }
        if self.seq.begin(pos, len) {
            self.release_all();
            self.seq.keep();
        }
        let now = self.song.follow(song, len, sr);
        let sr = sr as f32;
        if pos.is_some() {
            start_free(&mut self.engine, &mut self.clock, sr);
        }
        refresh(&mut self.engine, sr);
        self.beside.iter_mut().for_each(|b| refresh(b, sr));
        if let Engine::Patch(voices) = &self.engine {
            voices.0.set_origin(off, &now);
        }
        // a patch runs a block at a time between the notes that start in
        // it (and the control lane notes that end in it)
        if let Some(c) = self.ctl.as_deref_mut() {
            c.track.into = pos.unwrap_or(0).rem_euclid(LOOK) as usize;
        }
        if let Some(tap) = &self.knob_tap {
            (0..self.knobs.len()).for_each(|i| tap.set(i, 0, knob_at(&self.knobs, self.ctl.as_deref(), i, 0)));
        }
        if let Engine::Patch(voices) = &self.engine
            && voices.0.blockwise()
        {
            let Instrument { seq, clock, engine, curves, lanes, ctl, knobs, clocks, beside, hold, .. } = self;
            let curves = &**curves;
            if let (Some(c), Some(_)) = (ctl.as_deref_mut(), pos) {
                c.run(sr, len, &lanes.now, &now);
            }
            let Engine::Patch(voices) = engine else { unreachable!() };
            let bank = voices.0.clone();
            let mut run = |beside: &mut Option<Box<Engine>>, from: usize, to: usize| {
                let into = match hold.as_deref_mut() {
                    Some(h) => {
                        h.buf.l[off + from..off + to].fill(0.0);
                        h.buf.r[off + from..off + to].fill(0.0);
                        &mut h.buf
                    }
                    None => &mut *out,
                };
                bank.run(into, off + from, to - from, sr);
                if let Some(b) = beside {
                    run_native(b, curves, sr, out, off + from, to - from);
                }
            };
            let mut from = 0;
            let mut pulse = 0;
            let mut ends = lanes.next_end();
            for k in 0..len {
                let Some(t0) = pos else { break };
                let t = t0 + k as i64;
                if ends.is_some_and(|e| e <= t) {
                    run(beside, from, k);
                    from = k;
                    lanes.update(t);
                    bank.set_cv(&lanes.now);
                    ends = lanes.next_end();
                }
                let mut touched = false;
                clock_ticks(seq, ctl.as_deref(), &mut pulse, k);
                seq.step(t, &|i| knob_at(knobs, ctl.as_deref(), i, k), |c| {
                    if from < k {
                        run(beside, from, k);
                        from = k;
                    }
                    match c {
                        Cue::Cut => {
                            release_voices(&mut bank.all());
                            beside.iter_mut().for_each(|b| release(b));
                            lanes.cut();
                            bank.set_cv(&lanes.now);
                            touched = true;
                        }
                        Cue::Start(ev) if ev.lane > 0 => {
                            lanes.start(ev, t);
                            bank.set_cv(&lanes.now);
                            touched = true;
                        }
                        Cue::Start(ev) => {
                            start_song(engine, clock, ev, sr, lanes, t);
                            if let Some(b) = beside {
                                start_at(b, *clock, ev, sr);
                            }
                        }
                    }
                });
                if touched {
                    ends = lanes.next_end();
                    lane_ticks(seq, clocks, &mut lanes.heard);
                }
            }
            run(beside, from, len);
            if let Some(b) = beside {
                finish(b, out, off, len, song);
            }
            if let Some(h) = hold {
                for k in 0..len {
                    let (l, r) = h.line.step(h.buf.l[off + k], h.buf.r[off + k]);
                    out.l[off + k] += l;
                    out.r[off + k] += r;
                }
            }
            return;
        }
        // the drum rack, the sampler, the 808 and a patch with feedback run
        // a stretch at a time too, between the notes that start in it
        let Instrument { seq, clock, engine, curves, lanes, ctl, knobs, clocks, .. } = self;
        let curves = &**curves;
        if let (Some(c), Some(_)) = (ctl.as_deref_mut(), pos) {
            c.run(sr, len, &lanes.now, &now);
        }
        let mut from = 0;
        let mut pulse = 0;
        let mut ends = lanes.next_end();
        for k in 0..len {
            let Some(t0) = pos else { break };
            let t = t0 + k as i64;
            if ends.is_some_and(|e| e <= t) {
                run_native(engine, curves, sr, out, off + from, k - from);
                from = k;
                lanes.update(t);
                set_cv(engine, &lanes.now);
                ends = lanes.next_end();
            }
            let mut touched = false;
            clock_ticks(seq, ctl.as_deref(), &mut pulse, k);
            seq.step(t, &|i| knob_at(knobs, ctl.as_deref(), i, k), |c| {
                if from < k {
                    run_native(engine, curves, sr, out, off + from, k - from);
                    from = k;
                }
                match c {
                    Cue::Cut => {
                        release(engine);
                        lanes.cut();
                        set_cv(engine, &lanes.now);
                        touched = true;
                    }
                    Cue::Start(e) if e.lane > 0 => {
                        lanes.start(e, t);
                        set_cv(engine, &lanes.now);
                        touched = true;
                    }
                    Cue::Start(e) => start_song(engine, clock, e, sr, lanes, t),
                }
            });
            if touched {
                ends = lanes.next_end();
                lane_ticks(seq, clocks, &mut lanes.heard);
            }
        }
        run_native(engine, curves, sr, out, off + from, len - from);
        finish(engine, out, off, len, song);
    }

    /// Shows its ports in `probes`.
    pub(crate) fn set_probes(&mut self, probes: &Arc<crate::Probes>) {
        if let Engine::Patch(voices) = &self.engine {
            write(&voices.0.program).patch.probes = Some(probes.clone());
        }
        if let Some(c) = &mut self.ctl {
            c.patch.probes = Some(probes.clone());
        }
    }

    /// Hands the control lanes to the patch.
    fn publish(&self) {
        set_cv(&self.engine, &self.lanes.now);
    }
}

/// At the end of a block: the plugins play it, and the layers that waited
/// for it are heard.
fn finish(engine: &mut Engine, out: &mut crate::Buf, off: usize, len: usize, song: &Transport) {
    let Engine::Layers(layers) = engine else { return };
    for Layer { engine, out: own, late, .. } in layers.iter_mut() {
        let Some(Late { buf, line, at }) = late else { continue };
        *at = 0;
        if let Engine::Plugged(p) = engine {
            p.play(buf, len, song);
        }
        for k in 0..len {
            let (l, r) = line.step(buf.l[k], buf.r[k]);
            if let Some(o) = own {
                o.taps.set(2 * o.index as usize, off + k, l);
                o.taps.set(2 * o.index as usize + 1, off + k, r);
            }
            if own.as_ref().is_none_or(|o| o.main) {
                out.l[off + k] += l;
                out.r[off + k] += r;
            }
        }
    }
}

/// Brings samplers up to date with the sample rate.
fn refresh(engine: &mut Engine, sr: f32) {
    match engine {
        Engine::Sampler(s) => s.refresh(sr),
        Engine::Multi(s) => s.refresh(sr),
        Engine::Layers(layers) => {
            for l in layers.iter_mut() {
                refresh(&mut l.engine, sr);
            }
        }
        _ => {}
    }
}

/// Sets a patch's control lanes (nothing for other instruments).
fn set_cv(engine: &Engine, cv: &[Cv]) {
    if let Engine::Patch(voices) = engine {
        voices.0.set_cv(cv);
    }
}

/// Runs `len` samples of an instrument that is not a block-run patch into
/// `out` from `off`.
fn run_native(engine: &mut Engine, curves: &[TouchCurves], sr: f32, out: &mut crate::Buf, off: usize, len: usize) {
    let (ol, or) = (&mut out.l[off..off + len], &mut out.r[off..off + len]);
    match engine {
        Engine::Patch(voices) => {
            let program = read(&voices.0.program);
            let mut all = voices.0.all();
            all.0.iter_mut().for_each(|g| voices.0.cv(&mut g.scratch.cv));
            let now = all.0[0].song;
            for (k, (a, b)) in ol.iter_mut().zip(or.iter_mut()).enumerate() {
                all.0.iter_mut().for_each(|g| voices.0.back_at(&program.patch, off + k, &mut g.scratch.back));
                let (l, r) = run_patch(&program.patch, &program.plan, &mut all, sr, &now, off + k);
                let sent = |e: usize| all.0.iter().fold(0.0, |s, g| s + g.scratch.ex[e][0]);
                *a += l;
                *b += r;
                if let Some(t) = &program.patch.taps {
                    for e in 0..program.patch.exports.len() {
                        t.set(e, off + k, sent(e));
                    }
                }
                if let Some(b) = &program.patch.buses {
                    let t = voices.0.bus_t(off + k);
                    for &(e, lane) in &program.patch.sends {
                        let x = sent(e as usize);
                        b.set(lane as usize, t, x, x);
                    }
                }
            }
        }
        Engine::Drums { kit, level, voices, on, lr, .. } => {
            for (a, b) in ol.iter_mut().zip(or.iter_mut()) {
                let (mut sl, mut sr_) = (0.0, 0.0);
                for i in 0..voices.len() {
                    if on[i] {
                        let s = voices[i].next(kit, sr);
                        sl += s * lr[i].0;
                        sr_ += s * lr[i].1;
                        if voices[i].done(kit, sr) {
                            on[i] = false;
                        }
                    }
                }
                *a += sl * *level;
                *b += sr_ * *level;
            }
        }
        Engine::Sampler(s) => {
            for (a, b) in ol.iter_mut().zip(or.iter_mut()) {
                let (l, r) = s.next(curves, sr);
                *a += l;
                *b += r;
            }
        }
        Engine::Multi(s) => {
            for (a, b) in ol.iter_mut().zip(or.iter_mut()) {
                let (l, r) = s.next(curves, sr);
                *a += l;
                *b += r;
            }
        }
        Engine::Bass { voice, params, lr, touch } => {
            let p = bass_params(params);
            let g = db_gain(params[0]);
            for (a, b) in ol.iter_mut().zip(or.iter_mut()) {
                voice.bend = touch.next(curves)[0];
                let y = voice.next(&p, sr) * g;
                *a += y * lr.0;
                *b += y * lr.1;
            }
        }
        Engine::Guitar { guitar, params, touch } => {
            let p = guitar_params(params);
            let g = db_gain(params[0]);
            for (a, b) in ol.iter_mut().zip(or.iter_mut()) {
                let (l, r) = strum(guitar, &p, touch, curves, sr);
                *a += l * g;
                *b += r * g;
            }
        }
        // plays at the end of the block
        Engine::Plugged(p) => p.pass(curves, len),
        Engine::Layers(layers) => {
            for Layer { engine, out: own, late, .. } in layers.iter_mut() {
                // heard once the block is over
                if let Some(Late { buf, at, .. }) = late {
                    if let Engine::Plugged(p) = engine {
                        p.pass(curves, len);
                    } else {
                        buf.l[*at..*at + len].fill(0.0);
                        buf.r[*at..*at + len].fill(0.0);
                        run_native(engine, curves, sr, buf, *at, len);
                    }
                    *at += len;
                    continue;
                }
                let Some(o) = own else {
                    run_native(engine, curves, sr, out, off, len);
                    continue;
                };
                let r = off..off + len;
                o.buf.l[r.clone()].fill(0.0);
                o.buf.r[r.clone()].fill(0.0);
                run_native(engine, curves, sr, &mut o.buf, off, len);
                let i = 2 * o.index as usize;
                for k in r {
                    o.taps.set(i, k, o.buf.l[k]);
                    o.taps.set(i + 1, k, o.buf.r[k]);
                    if o.main {
                        out.l[k] += o.buf.l[k];
                        out.r[k] += o.buf.r[k];
                    }
                }
            }
        }
    }
}

fn same_target(a: &Route, b: &Route) -> bool {
    a.module == b.module && a.param == b.param
}

/// Each route group's new target: its parameter's knob position plus each
/// route's depth times its source register. `jump` sets the value at once;
/// otherwise it glides there over the next [`MOD_TICK`] samples. Whole
/// number parameters always step.
fn mod_targets(patch: &Patch, v: &mut PVoice, voice: usize, jump: bool) {
    let routes = &patch.routes;
    let (mut j, mut group) = (0, 0);
    while j < routes.len() {
        let r = routes[j];
        let base = patch.mods[r.module as usize].params[r.param as usize];
        let mut pos = r.curve.pos(base);
        let mut k = j;
        while k < routes.len() && same_target(&routes[k], &r) {
            let q = &routes[k];
            let x = reg(&v.regs, q.src, 0.0) * q.scale + q.offset;
            pos += q.depth * x * reg(&v.regs, q.via, 1.0);
            k += 1;
        }
        if let Some(t) = &patch.tap {
            t.set(group, voice, pos.clamp(0.0, 1.0));
        }
        group += 1;
        let to = r.curve.raw(pos);
        if jump || r.curve.whole {
            v.mv[j] = to;
            v.md[j] = 0.0;
        } else {
            v.md[j] = (to - v.mv[j]) / MOD_TICK as f32;
        }
        j = k;
    }
}

/// Before a voice's sample: its modulated values glide one sample on (on
/// its first sample, which has no sources yet, they start at their bases).
fn mod_before(patch: &Patch, v: &mut PVoice, voice: usize) {
    if v.tick == 0 {
        mod_targets(patch, v, voice, true);
    } else {
        for (m, d) in v.mv.iter_mut().zip(&v.md) {
            *m += d;
        }
    }
}

/// After a voice's sample: every [`MOD_TICK`] samples the routes read
/// their sources (as this sample left them) for new targets; the first
/// sample's jump straight there.
fn mod_after(patch: &Patch, v: &mut PVoice, voice: usize) {
    if v.tick % MOD_TICK == 0 {
        mod_targets(patch, v, voice, v.tick == 0);
    }
    v.tick = v.tick.wrapping_add(1);
}

/// A MIDI pitch's frequency, with the fast `exp2` (the patch runners use
/// it in place of [`sat_dsp::midi_hz`]).
fn hz(pitch: f32) -> f32 {
    440.0 * ((pitch - 69.0) / 12.0).exp2()
}

/// A vco's pulse width.
fn pulse(p: &[f32; MAX_PARAMS]) -> f32 {
    p[5].clamp(0.03, 0.97)
}

/// A vco's next sample, restarted by `sync` if it is cabled.
fn vco(st: &mut ModState, shape: Shape, inc: f32, pm: f32, pw: f32, sync: Option<f32>) -> f32 {
    match sync {
        Some(s) => osc::synced(&mut st.osc, shape, inc, pm, pw, s, &mut st.a, &mut st.b),
        None => st.osc.next_pw(shape, inc, pm, pw),
    }
}

/// One sample of an lfo; `now` is the song and `k` the sample in it, `note`
/// the voice's note.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lfo(
    st: &mut ModState,
    p: &[f32; MAX_PARAMS],
    rate: f32,
    sync: f32,
    phase: Option<f32>,
    now: &SongAt,
    k: usize,
    note: u64,
    sr: f32,
) -> (f32, f32, f32) {
    let sync = high(sync);
    let edge = sync && !st.hi;
    st.hi = sync;
    let shape = Shape::from_index(p[1]);
    let mult = || (rate.clamp(-2.0, 2.0) * 4.0).exp2();
    let y = match p[3].round() as i32 {
        // a phase cabled in is where it is
        _ if phase.is_some() => shape.smooth(phase.unwrap_or(0.0).rem_euclid(1.0), 0.0, 0.5),
        2 => {
            let at = now.cycle(p[4], k).1;
            // a restart counts from where the song was
            if edge {
                st.a = at;
            }
            shape.smooth((at - st.a).rem_euclid(1.0), now.rate(p[4]), 0.5)
        }
        1 => {
            if edge || st.n != note as u32 {
                st.osc.phase = 0.0;
                st.n = note as u32;
            }
            st.osc.next(shape, now.rate(p[4]) * mult(), 0.0)
        }
        _ => {
            if edge {
                st.osc.phase = 0.0;
            }
            st.osc.next(shape, p[0] * mult() / sr, 0.0)
        }
    };
    (y * p[2], (y + 1.0) * 0.5 * p[2], 0.0)
}

/// A modulator comes on `age` samples into a block: it starts over at the
/// block's left edge, so it is brought to where it then is.
pub(crate) fn restart(st: &mut ModState, kind: VKind, p: &[f32], age: i64, song: &Transport, sr: f32) {
    let now = Transport::default().follow(song, 0, sr as f64);
    match kind {
        VKind::Lfo => {
            let rate = if p[3] < 0.5 { (p[0] / sr) as f64 } else { now.rate(p[4]) as f64 };
            st.osc.phase = (rate * age as f64).rem_euclid(1.0) as f32;
            st.a = 0.0;
        }
        VKind::Random => st.n = 0,
        VKind::Steps => (st.n, st.hi, st.hi2) = (0, false, false),
        _ => {}
    }
}

/// One sample of a random module (see [`lfo`]); `salt` (0 for none) makes
/// it draw other numbers on the song's grid.
pub(crate) fn random(
    st: &mut ModState,
    p: &[f32; MAX_PARAMS],
    salt: u32,
    now: &SongAt,
    k: usize,
    note: u64,
    sr: f32,
) -> (f32, f32, f32) {
    let sync = p[2].round() as i32;
    if sync == 2 {
        let (n, at) = now.cycle(p[3], k);
        let seed = p[4] as u32 ^ salt;
        (st.a, st.b, st.osc.phase) = (random_at(n - 1, seed), random_at(n, seed), at);
        st.n = 1;
    } else {
        // the note it runs for; 0 before its first sample
        let id = if sync == 1 { (note as u32).wrapping_add(1).max(1) } else { st.n.max(1) };
        if st.n != id {
            st.a = st.noise.sample();
            st.b = st.noise.sample();
            st.osc.phase = 0.0;
            st.n = id;
        }
        st.osc.phase += if sync == 1 { now.rate(p[3]) } else { p[0].max(0.0) / sr };
        if st.osc.phase >= 1.0 {
            st.osc.phase -= st.osc.phase.floor();
            st.a = st.b;
            st.b = st.noise.sample();
        }
    }
    let t = st.osc.phase;
    let q = t * t * (3.0 - 2.0 * t);
    (st.b * p[1], (st.a + (st.b - st.a) * q) * p[1], 0.0)
}

/// How long the song clock's bar pulse lasts, in quarter notes.
const BAR_PULSE: f64 = 0.125;

/// The song clock at sample `k`: pulse, phase, bar pulse, playing.
fn clock(p: &[f32; MAX_PARAMS], now: &SongAt, k: usize) -> [f32; 4] {
    let at = now.cycle(p[0], k).1;
    let f = |x: bool| if x { 1.0 } else { 0.0 };
    [f(at < p[1]), at, f(now.into_bar(k) < BAR_PULSE), f(now.playing)]
}

/// One sample of the bigger oscillators, for both runners: `ins(j, d)`
/// reads input `j` (or `d` with nothing cabled), `aux` starts at the
/// module's own memory.
#[allow(clippy::too_many_arguments)]
fn source(
    kind: VKind,
    st: &mut ModState,
    aux: &mut [f32],
    p: &[f32; MAX_PARAMS],
    ins: impl Fn(usize, f32) -> f32,
    table: Option<&Wavetable>,
    sound: Option<&Sample>,
    note: u64,
    sr: f32,
) -> (f32, f32, f32) {
    match kind {
        VKind::Wavetable => {
            let Some(t) = table else { return (0.0, 0.0, 0.0) };
            let inc = hz(ins(0, MIDDLE) + p[2] + p[3] / 100.0) / sr;
            let pm = ins(1, 0.0) * p[4];
            // one bandwidth for the stack: that of its highest voice
            let wave = t.at(p[1] + ins(2, 0.0), inc * (p[6] / 1200.0).exp2());
            let aux = &mut aux[..osc::UNISON_AUX];
            let y = Unison::new(aux, p[5], p[6], 1.0, p[7], &mut st.noise).next(inc, pm, |ph, _| wave.get(ph));
            (y.0 * p[8], y.1 * p[8], y.2 * p[8])
        }
        VKind::Grains => {
            let Some(s) = sound else { return (0.0, 0.0, 0.0) };
            let c = Cloud {
                pos: p[0] + ins(1, 0.0),
                speed: p[1],
                size: p[2],
                density: p[3],
                spray: p[4],
                scatter: p[5],
                spread: p[6],
            };
            // a new note starts where the knob says
            let fresh = st.n != note as u32;
            st.n = note as u32;
            let ratio = ((ins(0, MIDDLE) + p[7] - p[8]) / 12.0).exp2();
            let aux = &mut aux[..granular::AUX];
            let (l, r) = granular::next(aux, &c, (&s.l, &s.r), s.rate, ratio, fresh, sr, &mut st.noise);
            ((l + r) * 0.5 * p[9], l * p[9], r * p[9])
        }
        VKind::Unison => {
            let inc = hz(ins(0, MIDDLE) + p[1] + p[2] / 100.0) / sr;
            let shape = Shape::from_index(p[0]);
            let aux = &mut aux[..osc::UNISON_AUX];
            let y = Unison::new(aux, p[3], p[4], p[5], p[6], &mut st.noise)
                .next(inc, ins(1, 0.0), |ph, inc| shape.smooth(ph, inc, 0.5));
            (y.0 * p[7], y.1 * p[7], y.2 * p[7])
        }
        VKind::FmOp => {
            let inc = hz(ins(0, MIDDLE) + p[1] / 100.0) * osc::ratio(p[0]) / sr;
            let y = osc::operator(&mut st.osc, inc, ins(1, 0.0) * p[2] * 2.0, p[3], ins(2, 1.0), &mut st.a, &mut st.b);
            (y * p[4], 0.0, 0.0)
        }
        _ => {
            // a new note plucks even if the gate never fell (a stolen voice)
            let gate = high(ins(2, 0.0));
            let struck = gate && (!st.hi || st.n != note as u32);
            st.hi = gate;
            st.n = note as u32;
            let sp = StringParams { decay: p[2], bright: p[3], pick: p[4] };
            let f = hz(ins(1, MIDDLE) + p[0] + p[1] / 100.0);
            let pluck = if struck { p[5] } else { 0.0 };
            (osc::string(aux, &sp, f, sr, pluck, ins(0, 0.0), &mut st.noise) * p[6], 0.0, 0.0)
        }
    }
}

/// Voice `vi`'s place among `n` voices: -1 for the first, 1 for the last.
fn place(vi: usize, n: usize) -> f32 {
    if n > 1 { vi as f32 / (n - 1) as f32 * 2.0 - 1.0 } else { 0.0 }
}

/// One sample of every active voice, sample `k` of `now`; returns the stereo
/// sum, and leaves each group's sum of the exports in its scratch.
fn run_patch(patch: &Patch, plan: &Plan, voices: &mut Locked, sr: f32, now: &SongAt, k: usize) -> (f32, f32) {
    let env = patch.has_env();
    let nv = patch.voices();
    // summed per voice group, then group by group, as the block runner does
    let mut sums = [(0.0f32, 0.0f32); GROUPS];
    for g in voices.0.iter_mut() {
        g.scratch.ex.iter_mut().for_each(|e| e[0] = 0.0);
    }
    for vi in 0..voices.len() {
        let (v, aux, sc) = voices.with_scratch(vi);
        let Scratch { cv, back, ex, .. } = sc;
        if !v.active {
            continue;
        }
        let (l, r) = &mut sums[vi % GROUPS];
        let gate = v.remaining >= 0;
        if gate {
            v.remaining -= 1;
        }
        // (the voice that plays by itself may never end by itself)
        let alone = v.feed == FREE_FEED;
        let env = env && !alone;
        v.fade = faded(v.fade, gate, env || !alone && v.sounds(), sr);
        let g = if gate { 1.0 } else { 0.0 };
        let t = v.touch.next(&patch.curves);
        let pitch = v.pitch + t[0];
        let routed = !patch.routes.is_empty();
        if routed {
            mod_before(patch, v, vi);
        }
        for (f, &(_, to)) in patch.feedback.iter().enumerate() {
            v.regs[to as usize] = v.fb[f];
        }
        let mut alive = false;
        let mut pm: [f32; MAX_PARAMS];
        for (i, m) in patch.mods.iter().enumerate() {
            let p = if plan.moved(i) {
                pm = m.params;
                for &(j, param) in plan.knobs(i) {
                    pm[param as usize] = v.mv[j as usize];
                }
                &pm
            } else {
                &m.params
            };
            let st = &mut v.st[i];
            let (here, salt);
            let (now, salt) = if m.on.plain() {
                (now, 0)
            } else {
                (here, salt) = (m.on.song(now), m.on.salt(now));
                (&here, salt)
            };
            let g_on = if m.on.plain() { 1.0 } else { m.on.control(now.from + k as i64, control_step(sr)) };
            if g_on == 0.0 {
                m.outs.iter().filter(|o| **o != NONE).for_each(|o| v.regs[*o as usize] = 0.0);
                continue;
            }
            let ins = |j: usize, d: f32| reg(&v.regs, m.ins[j], d);
            let mut fourth = 0.0;
            let (o0, o1, o2) = match m.kind {
                VKind::Source => {
                    if let Some((n, own)) = node(patch.source(p), v.feed, cv) {
                        let y = match own {
                            true => [pitch, g * strength(v.vel), v.vel, v.pan, v.gain, t[1], t[2], unit_pitch(pitch)],
                            false => n.kept(cv, v.tied[p[0] as usize], t[0]),
                        };
                        for (j, &o) in m.outs.iter().enumerate().filter(|(_, o)| **o != NONE) {
                            v.regs[o as usize] = y[n.signal(j)];
                        }
                    }
                    continue;
                }
                VKind::Range => (range(p, ins(0, MIDDLE), ins(1, 0.0)), 0.0, 0.0),
                VKind::Player => match patch.players.iter().position(|q| q.module as usize == i) {
                    Some(j) => {
                        tune(&mut v.play[j], p, sr);
                        if patch.players[j].driven {
                            let (pitch, gate) = (ins(0, patch.players[j].note), ins(1, 0.0));
                            drive(&mut v.play[j], st, &v.ev, v.age, [pitch, gate, ins(2, gate)], sr);
                        }
                        let (l, r) = sound(&mut v.play[j], &patch.curves, sr);
                        alive |= sounding(&v.play[j]);
                        ((l + r) * 0.5, 0.0, 0.0)
                    }
                    None => (0.0, 0.0, 0.0),
                },
                VKind::Vco => {
                    let pitch = ins(0, MIDDLE) + p[1] + p[2] / 100.0;
                    let pm = ins(1, 0.0) * p[3];
                    let sync = (m.ins[2] != NONE).then(|| ins(2, 0.0));
                    (vco(st, Shape::from_index(p[0]), hz(pitch) / sr, pm, pulse(p), sync) * p[4], 0.0, 0.0)
                }
                VKind::Wavetable | VKind::Grains | VKind::Unison | VKind::FmOp | VKind::Pluck => {
                    let aux = &mut aux[plan.aux[i] as usize..];
                    source(m.kind, st, aux, p, ins, patch.table(i), patch.sound(i), v.age, sr)
                }
                VKind::Noise => {
                    let x = st.noise.sample();
                    (st.color.next(x, p[1], sr) * p[0], 0.0, 0.0)
                }
                VKind::Mixer => {
                    (ins(0, 0.0) * db_gain(p[0]) + ins(1, 0.0) * db_gain(p[1]) + ins(2, 0.0) * db_gain(p[2]), 0.0, 0.0)
                }
                VKind::Filter => {
                    let oct = ins(1, 0.0) * p[3] * 5.0 + (ins(2, MIDDLE) - MIDDLE) / 12.0 * p[4];
                    let hz = p[1] * oct.exp2();
                    (st.svf.process_g(ins(0, 0.0), Svf::g(hz, sr), p[2], Mode::from_index(p[0])), 0.0, 0.0)
                }
                VKind::Adsr => {
                    let ap = AdsrParams { a: p[0], d: p[1], s: p[2], r: p[3], looped: p[4] > 0.5 };
                    let e = st.adsr.next(high(ins(0, 0.0)), &ap, sr);
                    alive |= !st.adsr.done();
                    (e, 0.0, 0.0)
                }
                VKind::Vca => (ins(0, 0.0) * ins(1, 1.0) * db_gain(p[0]), 0.0, 0.0),
                VKind::Lfo => {
                    lfo(st, p, ins(0, 0.0), ins(1, 0.0), (m.ins[2] != NONE).then(|| ins(2, 0.0)), now, k, v.age, sr)
                }
                VKind::VoiceOut => {
                    let s = ins(0, 0.0) * db_gain(p[0]) * v.fade.max(0.0) * v.gain;
                    let (gl, gr) = pan_gains((p[1] + v.pan).clamp(-1.0, 1.0));
                    let right =
                        if m.ins[1] == NONE { s } else { ins(1, 0.0) * db_gain(p[0]) * v.fade.max(0.0) * v.gain };
                    if p[ASIDE] <= 0.5 {
                        *l += s * gl;
                        *r += right * gr;
                    }
                    (s * gl, right * gr, 0.0)
                }
                VKind::CvMix => (ins(0, 0.0) * p[0] + ins(1, 0.0) * p[1] + ins(2, 0.0) * p[2] + p[3], 0.0, 0.0),
                VKind::Atten => (ins(0, 0.0) * p[0] * ins(1, 1.0) + p[1], 0.0, 0.0),
                VKind::Quantize => {
                    let x = ins(0, MIDDLE) + ins(1, 0.0) * p[3] + p[2];
                    let q = scale::quantize(x, p[0].round() as i32, p[1].round().max(0.0) as usize);
                    // a 1 ms trigger when the note changes (and on the first sample)
                    if st.n == 0 || q != st.a {
                        st.a = q;
                        st.b = (0.001 * sr).max(1.0);
                    }
                    st.n = 1;
                    let trig = if st.b > 0.0 {
                        st.b -= 1.0;
                        1.0
                    } else {
                        0.0
                    };
                    (q, trig, 0.0)
                }
                VKind::SampleHold => {
                    let x = if m.ins[0] == NONE { st.noise.sample() } else { ins(0, 0.0) };
                    let t = high(ins(1, 0.0));
                    if t && (!st.hi || p[0] > 0.5) {
                        st.a = x;
                    }
                    st.hi = t;
                    (st.a, 0.0, 0.0)
                }
                VKind::Slew => {
                    let x = ins(0, 0.0);
                    if st.n == 0 {
                        st.a = x;
                        st.n = 1;
                    }
                    let c = smooth_coef(if x > st.a { p[0] } else { p[1] }, sr);
                    st.a = x + (st.a - x) * c;
                    (st.a, 0.0, 0.0)
                }
                VKind::Random => random(st, p, salt, now, k, v.age, sr),
                VKind::Clock => {
                    let c = clock(p, now, k);
                    (c[0], c[1], c[2])
                }
                VKind::Compare => {
                    let gt = ins(0, 0.0) > ins(1, 0.0) + p[0];
                    (if gt { 1.0 } else { 0.0 }, if gt { 0.0 } else { 1.0 }, 0.0)
                }
                VKind::Logic => {
                    let (a, b) = (high(ins(0, 0.0)), high(ins(1, 0.0)));
                    let f = |x: bool| if x { 1.0 } else { 0.0 };
                    (f(a && b), f(a || b), f(a ^ b))
                }
                VKind::ClockDiv => {
                    let reset = high(ins(1, 0.0));
                    if reset && !st.hi2 {
                        st.n = 0;
                    }
                    st.hi2 = reset;
                    let clk = high(ins(0, 0.0));
                    let div = p[0].round().max(1.0) as u32;
                    if clk && !st.hi {
                        // the first pulse after a reset passes
                        st.a = if st.n % div == 0 { 1.0 } else { 0.0 };
                        st.n = st.n.wrapping_add(1);
                    }
                    st.hi = clk;
                    (if clk { st.a } else { 0.0 }, 0.0, 0.0)
                }
                VKind::Ring => {
                    let a = ins(0, 0.0);
                    let mix = p[0].clamp(0.0, 1.0);
                    (a * (1.0 - mix) + a * ins(1, 0.0) * mix, 0.0, 0.0)
                }
                VKind::Fold => {
                    let gain = 1.0 + 7.0 * (p[0] + ins(1, 0.0) * p[2]).clamp(0.0, 1.0);
                    let y = (core::f32::consts::FRAC_PI_2 * (ins(0, 0.0) * gain + p[1])).sin();
                    (y, 0.0, 0.0)
                }
                VKind::Spread => {
                    let at = place(vi, nv);
                    (ins(0, 0.0) + p[0] * at, at, 0.0)
                }
                VKind::Math
                | VKind::Ladder
                | VKind::Vowel
                | VKind::Shaper
                | VKind::Bands
                | VKind::Curve
                | VKind::Steps
                | VKind::Phase
                | VKind::Switch
                | VKind::Pulse
                | VKind::Count
                | VKind::Latch
                | VKind::Chance
                | VKind::Follower => {
                    let aux = &mut aux[plan.aux[i] as usize..];
                    let aux = &mut aux[..aux_of(m.kind)];
                    let y = control::step(m.kind, st, aux, p, ins, |j| m.ins[j] != NONE, now, k, sr);
                    fourth = y[3];
                    (y[0], y[1], y[2])
                }
                VKind::BackIn => {
                    let b = |j: usize| plan.back(p[j]).and_then(|i| back.get(i)).map_or(0.0, |b| b[0]);
                    (b(0), b(1), b(2))
                }
            };
            let (o3, o4) = match m.kind {
                VKind::Clock => (clock(p, now, k)[3], 0.0),
                VKind::Logic => (if high(reg(&v.regs, m.ins[0], 0.0)) { 0.0 } else { 1.0 }, 0.0),
                _ if is_control(m.kind) => (fourth, 0.0),
                _ => (0.0, 0.0),
            };
            for (j, o) in [o0, o1, o2, o3, o4].into_iter().enumerate() {
                if m.outs[j] != NONE {
                    v.regs[m.outs[j] as usize] = o * g_on;
                }
            }
        }
        for (f, &(from, _)) in patch.feedback.iter().enumerate() {
            v.fb[f] = v.regs[from as usize];
        }
        if routed {
            mod_after(patch, v, vi);
        }
        for (e, &rg) in patch.exports.iter().enumerate() {
            ex[e][0] += reg(&v.regs, rg, 0.0);
        }
        let done = if env { !gate && !alive } else { !gate && v.fade <= 0.0 };
        if done {
            v.active = false;
            if let Some(t) = &patch.tap {
                t.clear(vi);
            }
        }
    }
    sums.iter().fold((0.0, 0.0), |(l, r), (a, b)| (l + a, r + b))
}

/// Samples the block runner takes at a time.
pub(crate) const POLY_BLOCK: usize = 64;

/// How a patch runs. Modules come in dependency order, so each one can run
/// a whole block for a voice before the next one starts, reading the block
/// its inputs wrote: the same numbers as running every module a sample at
/// a time. A patch where a module reads a register that it or a later
/// module writes (feedback, a sample late) runs a sample at a time.
#[derive(Debug, Clone, Default, PartialEq)]
struct Plan {
    /// The patch can run a block at a time.
    block: bool,
    /// Registers it has.
    regs: usize,
    /// Control lanes it reads.
    lanes: usize,
    /// Signals the track's fx sends back to it; the buses it hears follow.
    backs: usize,
    /// Registers some module reads and none writes: they hold their value.
    held: Vec<Reg>,
    /// The same, as a set.
    holds: Bits,
    /// Registers some module writes.
    written: Vec<Reg>,
    /// The knobs that routes move, module by module: where each one's value
    /// is (at its first route), and its parameter.
    knobs: Vec<(u32, u8)>,
    /// Where each module's start and end in `knobs`.
    moved: Vec<(u32, u32)>,
    /// The modules a feedback loop runs through (from the first that reads
    /// a feedback cable to the last that writes one), run a sample at a
    /// time; empty without feedback.
    looped: (usize, usize),
    /// Where each module's own memory starts in its voice's share of
    /// [`Group::aux`], and how much a voice needs in all.
    aux: Vec<u32>,
    aux_len: usize,
}

/// The pitch an input with nothing cabled reads: middle C.
const MIDDLE: f32 = 60.0;

/// What a [`VKind::Range`] lets through of `gate`.
fn range(p: &[f32; MAX_PARAMS], pitch: f32, gate: f32) -> f32 {
    if (p[0]..=p[1]).contains(&pitch.round()) { gate } else { 0.0 }
}

/// Plays a note on a player of a voice (at its note `ev`, its `age`th) each
/// time the gate of `[pitch, gate, velocity]` goes up, until it goes down.
fn drive(play: &mut Engine, st: &mut ModState, ev: &NoteEvent, age: u64, now: [f32; 3], sr: f32) {
    let [pitch, gate, vel] = now;
    let gate = high(gate);
    // (a voice taken for another note plays it even if the gate stayed up)
    if gate && (!st.hi || st.n != age as u32) {
        // (an lfo's edge takes two samples: the note is as strong as where
        // it ends)
        if vel > std::mem::replace(&mut st.a, vel) && st.b < 2.0 {
            st.b += 1.0;
            return;
        }
        let pitch = pitch.round().clamp(0.0, 127.0) as u8;
        let e = NoteEvent { pitch, velocity: vel, len: crate::LIVE_HOLD, ..*ev };
        // the way out of the patch pans and scales the note
        start_rolled(play, age, &e, crate::Rolled { velocity: vel.clamp(0.0, 1.0), pan: 0.0, gain: 1.0 }, sr);
    } else if !gate && st.hi {
        release(play);
    }
    (st.hi, st.n, st.a, st.b) = (gate, age as u32, vel, 0.0);
}

/// How high the gate of a note of velocity `vel` is: never so low that it
/// reads as no gate.
fn strength(vel: f32) -> f32 {
    vel.clamp(0.001, 1.0)
}

/// Numbers of its own module kind `k` keeps per voice.
fn aux_of(k: VKind) -> usize {
    match k {
        VKind::Wavetable | VKind::Unison => osc::UNISON_AUX,
        VKind::Grains => granular::AUX,
        VKind::Pluck => osc::STRING_AUX,
        VKind::Pulse => control::PULSE_AUX,
        VKind::Ladder => sat_dsp::color::LADDER,
        VKind::Vowel => sat_dsp::color::VOWEL,
        VKind::Bands => sat_dsp::color::BANDS,
        _ => 0,
    }
}

impl Plan {
    fn of(patch: &Patch) -> Plan {
        let mods = &patch.mods;
        let on = |r: &&Reg| **r != NONE;
        let routed = patch.routes.iter().flat_map(|r| [&r.src, &r.via]);
        let regs = mods
            .iter()
            .flat_map(|m| m.ins.iter().chain(&m.outs))
            .chain(patch.exports.iter())
            .chain(patch.feedback.iter().flat_map(|(a, b)| [a, b]))
            .chain(patch.ports.iter().map(|(_, r)| r))
            .chain(routed)
            .filter(on)
            .map(|r| *r as usize + 1)
            .max()
            .unwrap_or(0);
        // the last module that writes each register
        let mut writer: Vec<Option<usize>> = vec![None; regs];
        for (i, m) in mods.iter().enumerate() {
            m.outs.iter().filter(on).for_each(|r| writer[*r as usize] = Some(i));
        }
        let mut read = vec![false; regs];
        let mut block = true;
        for (i, m) in mods.iter().enumerate() {
            for &r in m.ins.iter().filter(on) {
                read[r as usize] = true;
                block &= writer[r as usize].is_none_or(|w| w < i);
            }
        }
        // feedback registers are filled from what the voice kept
        let mut fed = vec![false; regs];
        let mut feeds = vec![false; regs];
        for &(w, r) in &patch.feedback {
            feeds[w as usize] = true;
            fed[r as usize] = true;
        }
        let of = |rs: &[Reg], set: &[bool]| rs.iter().filter(on).any(|r| set[*r as usize]);
        let looped = match mods.iter().position(|m| of(&m.ins, &fed)) {
            Some(a) => {
                let b = mods.iter().rposition(|m| of(&m.outs, &feeds)).unwrap_or(a);
                (a, b.max(a) + 1)
            }
            None => (0, 0),
        };
        let all = |keep: &dyn Fn(usize) -> bool| (0..regs).filter(|r| keep(*r)).map(|r| r as Reg).collect::<Vec<_>>();
        let held = all(&|r| read[r] && writer[r].is_none() && !fed[r]);
        let mut holds = Bits::new(regs);
        held.iter().for_each(|r| holds.add(*r as usize));
        let mut aux = Vec::with_capacity(mods.len());
        let mut aux_len = 0;
        for m in mods {
            aux.push(aux_len as u32);
            aux_len += aux_of(m.kind);
        }
        let rs = &patch.routes;
        let first = |j: &usize| *j == 0 || !same_target(&rs[j - 1], &rs[*j]);
        let firsts: Vec<usize> = (0..rs.len()).filter(first).collect();
        let moved = (0..mods.len()).map(|i| {
            let to = |k: usize| firsts.partition_point(|j| (rs[*j].module as usize) < k) as u32;
            (to(i), to(i + 1))
        });
        let lanes = patch.sources.iter().flatten().map(|n| n.lane as usize);
        Plan {
            block,
            regs,
            lanes: lanes.max().unwrap_or(0),
            backs: patch.returns.as_ref().map_or(0, |r| r.len()),
            held,
            holds,
            written: all(&|r| writer[r].is_some()),
            moved: moved.collect(),
            knobs: firsts.iter().map(|j| (*j as u32, rs[*j].param)).collect(),
            looped,
            aux,
            aux_len,
        }
    }

    /// Does a route move a knob of module `i`?
    #[inline]
    fn moved(&self, i: usize) -> bool {
        self.moved[i].0 < self.moved[i].1
    }

    /// The knobs of module `i` that routes move (see `knobs`).
    #[inline]
    fn knobs(&self, i: usize) -> &[(u32, u8)] {
        &self.knobs[self.moved[i].0 as usize..self.moved[i].1 as usize]
    }

    /// Which of [`Scratch::back`] holds signal `sig` of a [`VKind::BackIn`].
    fn back(&self, sig: f32) -> Option<usize> {
        let i = (sig >= 0.0).then_some(sig as usize)?;
        match i.checked_sub(BUS_SIGNAL) {
            Some(bus) => Some(self.backs + bus),
            None => (i < self.backs).then_some(i),
        }
    }
}

/// The block runner's buffers: one block of each register, the gate, the
/// declick fade and whether an envelope still sounds, each modulated
/// parameter's value, and the voices' stereo sum.
#[derive(Debug, Clone)]
struct Scratch {
    regs: Box<[[f32; POLY_BLOCK]]>,
    gate: [bool; POLY_BLOCK],
    fade: [f32; POLY_BLOCK],
    alive: [bool; POLY_BLOCK],
    /// The voice's pitch, with its bend, and its pressure and slide.
    pitch: [f32; POLY_BLOCK],
    press: [f32; POLY_BLOCK],
    slide: [f32; POLY_BLOCK],
    /// The voice's touch moves (else the three above hold one value).
    moving: bool,
    /// The registers that hold one value over this stretch.
    cst: Bits,
    pv: Box<[[f32; POLY_BLOCK]]>,
    l: [f32; POLY_BLOCK],
    r: [f32; POLY_BLOCK],
    ex: Box<[[f32; POLY_BLOCK]]>,
    /// The control lanes over this stretch.
    cv: Box<[Cv]>,
    /// The signals sent back from the track's fx over this stretch, then
    /// the buses it hears.
    back: Box<[[f32; POLY_BLOCK]]>,
    /// Where the song is over this stretch.
    song: SongAt,
}

impl Scratch {
    /// Buffers for `patch`, which runs as `plan` says.
    fn new(patch: &Patch, plan: &Plan) -> Scratch {
        let rows = |n: usize| vec![[0.0; POLY_BLOCK]; n].into_boxed_slice();
        Scratch {
            regs: rows(plan.regs),
            gate: [false; POLY_BLOCK],
            fade: [0.0; POLY_BLOCK],
            alive: [false; POLY_BLOCK],
            pitch: [60.0; POLY_BLOCK],
            press: [0.0; POLY_BLOCK],
            slide: [0.0; POLY_BLOCK],
            moving: false,
            cst: Bits::new(plan.regs),
            pv: rows(patch.routes.len()),
            l: [0.0; POLY_BLOCK],
            r: [0.0; POLY_BLOCK],
            ex: rows(patch.exports.len()),
            cv: vec![Cv { v: [0.0; 3], at: 0 }; plan.lanes].into(),
            back: rows(plan.backs + patch.bus_reads.len()),
            song: SongAt::default(),
        }
    }
}

/// Voice groups: a patch's voices are split into this many groups (voice
/// `vi` in group `vi % GROUPS`, so the first few voices land in different
/// groups) that other threads can run while the node's own thread runs
/// the rest. Each group sums its voices, and the groups are summed in
/// order, so the sound does not depend on who ran what.
pub(crate) const GROUPS: usize = 4;
/// Most samples the groups run before their sums are collected.
const CHUNK: usize = 4 * POLY_BLOCK;

/// A voice group: its voices, the block runner's buffers, and its sum of
/// the last stretch.
#[derive(Debug, Clone)]
struct Group {
    voices: Box<[PVoice]>,
    scratch: Scratch,
    l: [f32; CHUNK],
    r: [f32; CHUNK],
    /// Its sum of each export.
    ex: Box<[[f32; CHUNK]]>,
    /// Where the song is over this block's buffers.
    song: SongAt,
    /// Some voice played in the last stretch.
    sounding: bool,
    /// Memory for modules that need more than a [`ModState`] (delay lines,
    /// unison phases): each voice's share in turn (see [`Plan::aux`]).
    aux: Vec<f32>,
}

impl Group {
    /// One of the groups of `program`.
    fn new(program: &Program) -> Group {
        let Program { patch, plan } = program;
        let n = patch.room.div_ceil(GROUPS);
        Group {
            voices: (0..n).map(|_| PVoice::new(patch, plan.regs)).collect(),
            scratch: Scratch::new(patch, plan),
            l: [0.0; CHUNK],
            r: [0.0; CHUNK],
            ex: vec![[0.0; CHUNK]; patch.exports.len()].into(),
            song: SongAt::default(),
            sounding: false,
            aux: vec![0.0; n * plan.aux_len],
        }
    }
}

/// A patch and how it runs.
#[derive(Debug, Clone)]
struct Program {
    patch: Patch,
    plan: Plan,
}

/// A patch's voices, shared with the threads that help run them.
///
/// The node's thread opens a stretch; it and any helper (see
/// [`Bank::help`]) claim groups off a counter and run them; once every
/// group is done the node's thread adds up their sums. Nothing blocks:
/// a group's cell is only claimed through the counter, and the patch is
/// written only between stretches (a collision is a bug and panics).
#[derive(Debug)]
pub(crate) struct Bank {
    program: RwLock<Program>,
    groups: [Mutex<Box<Group>>; GROUPS],
    /// A stretch is open to helpers.
    open: AtomicBool,
    /// The next group to claim.
    next: AtomicUsize,
    /// Groups of the open stretch not finished yet.
    left: AtomicUsize,
    /// Where the open stretch starts in the block's buffers.
    from: AtomicUsize,
    /// The open stretch's length and sample rate (f32 bits).
    len: AtomicUsize,
    sr: AtomicU32,
    /// The control lanes now (f32 bits, then [`Cv::at`]), set between
    /// stretches.
    cv: Box<[[AtomicU32; 4]]>,
    /// The sample count (see [`Returns`]) at offset 0 of the buffers this
    /// block, and at the open stretch's start.
    origin: AtomicU64,
    at: AtomicU64,
    /// The same for the buses (see [`crate::Buses`]).
    bus_origin: AtomicU64,
    bus_at: AtomicU64,
    /// The voice whose signals are shown in the open stretch
    /// ([`usize::MAX`]: none).
    shown: AtomicUsize,
    /// The open stretch goes into the pictures.
    looking: AtomicBool,
}

/// An instrument's handle on its voices; a clone copies them.
#[derive(Debug)]
struct Voices(Arc<Bank>);

impl Clone for Voices {
    fn clone(&self) -> Voices {
        let b = &self.0;
        let program = b.program.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let copy = Bank::with(program);
        for (to, from) in copy.groups.iter().zip(&b.groups) {
            *lock(to) = from.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        }
        Voices(Arc::new(copy))
    }
}

/// Every voice group of a bank, locked.
struct Locked<'a>([MutexGuard<'a, Box<Group>>; GROUPS]);

impl Locked<'_> {
    /// How many voices there is room for.
    fn len(&self) -> usize {
        GROUPS * self.0[0].voices.len()
    }

    /// Every voice, group by group.
    fn each(&mut self) -> impl Iterator<Item = &mut PVoice> {
        self.0.iter_mut().flat_map(|g| g.voices.iter_mut())
    }

    fn get(&self, vi: usize) -> &PVoice {
        &self.0[vi % GROUPS].voices[vi / GROUPS]
    }

    /// A voice and its share of the group's memory.
    fn split(&mut self, vi: usize) -> (&mut PVoice, &mut [f32]) {
        let (v, aux, _) = self.with_scratch(vi);
        (v, aux)
    }

    /// The same, and the group's buffers.
    fn with_scratch(&mut self, vi: usize) -> (&mut PVoice, &mut [f32], &mut Scratch) {
        let g = &mut **self.0[vi % GROUPS];
        let n = g.aux.len() / g.voices.len();
        let j = vi / GROUPS;
        (&mut g.voices[j], &mut g.aux[j * n..(j + 1) * n], &mut g.scratch)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    match m.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => panic!("a voice group runs on one thread at a time"),
    }
}

fn read<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    match l.try_read() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => panic!("a patch is not changed while it runs"),
    }
}

fn write<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    match l.try_write() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => panic!("a patch is not changed while it runs"),
    }
}

impl Bank {
    fn new(patch: Patch) -> Bank {
        let plan = Plan::of(&patch);
        Bank::with(Program { patch, plan })
    }

    fn with(program: Program) -> Bank {
        let b = Bank {
            groups: std::array::from_fn(|_| Mutex::new(Box::new(Group::new(&program)))),
            open: AtomicBool::new(false),
            next: AtomicUsize::new(GROUPS),
            left: AtomicUsize::new(0),
            from: AtomicUsize::new(0),
            len: AtomicUsize::new(0),
            sr: AtomicU32::new(0),
            cv: (0..program.plan.lanes).map(|_| std::array::from_fn(|_| AtomicU32::new(0))).collect(),
            program: RwLock::new(program),
            origin: AtomicU64::new(0),
            at: AtomicU64::new(0),
            bus_origin: AtomicU64::new(0),
            bus_at: AtomicU64::new(0),
            shown: AtomicUsize::new(usize::MAX),
            looking: AtomicBool::new(false),
        };
        // locked once here: on some platforms (macOS) a lock allocates on
        // first use, which must not happen on the audio thread
        drop(b.program.write());
        drop(b.program.read());
        for g in &b.groups {
            drop(g.lock());
        }
        b
    }

    /// Sets the control lanes for the stretches that follow.
    fn set_cv(&self, cv: &[Cv]) {
        for (to, from) in self.cv.iter().zip(cv) {
            for (a, x) in to.iter().zip(&from.v) {
                a.store(x.to_bits(), Ordering::Relaxed);
            }
            to[3].store(from.at, Ordering::Relaxed);
        }
    }

    /// Sets where the signals sent back from the track's fx stand: the
    /// sample count at offset `off` of this block (see [`Returns`]); the
    /// song is at `now` there.
    fn set_origin(&self, off: usize, now: &SongAt) {
        for g in &self.groups {
            lock(g).song = now.at(-(off as i64));
        }
        let program = read(&self.program);
        let at = program.patch.returns.as_ref().map_or(0, |r| r.at());
        self.origin.store(at.wrapping_sub(off as u64), Ordering::Relaxed);
        let at = program.patch.buses.as_ref().map_or(0, |b| b.at());
        self.bus_origin.store(at.wrapping_sub(off as u64), Ordering::Relaxed);
    }

    /// The buses' sample count at buffer offset `o`.
    fn bus_t(&self, o: usize) -> u64 {
        self.bus_origin.load(Ordering::Relaxed).wrapping_add(o as u64)
    }

    /// The signals sent back, and the buses heard, at buffer offset `o`,
    /// into the first sample of `back`.
    fn back_at(&self, patch: &Patch, o: usize, back: &mut [[f32; POLY_BLOCK]]) {
        let t = self.origin.load(Ordering::Relaxed).wrapping_add(o as u64);
        let bt = self.bus_t(o);
        let backs = patch.returns.as_ref().map_or(0, |r| r.len());
        for (i, b) in back.iter_mut().enumerate() {
            b[0] = match i.checked_sub(backs) {
                None => patch.returns.as_ref().map_or(0.0, |r| r.get(i, t)),
                Some(j) => match (&patch.buses, patch.bus_reads.get(j)) {
                    (Some(b), Some(&bus)) => b.mono(bus as usize, bt),
                    _ => 0.0,
                },
            };
        }
    }

    /// Copies the control lanes out.
    fn cv(&self, out: &mut [Cv]) {
        for (to, from) in out.iter_mut().zip(&self.cv) {
            to.v = std::array::from_fn(|j| f32::from_bits(from[j].load(Ordering::Relaxed)));
            to.at = from[3].load(Ordering::Relaxed);
        }
    }

    fn blockwise(&self) -> bool {
        read(&self.program).plan.block
    }

    fn all(&self) -> Locked<'_> {
        Locked(std::array::from_fn(|g| lock(&self.groups[g])))
    }

    /// Runs one voice group of the open stretch, if one is left to claim.
    /// Returns whether it ran one.
    pub(crate) fn help(&self) -> bool {
        if !self.open.load(Ordering::Acquire) || self.next.load(Ordering::Relaxed) >= GROUPS {
            return false;
        }
        let g = self.next.fetch_add(1, Ordering::AcqRel);
        if g >= GROUPS {
            return false;
        }
        // whoever is helping, the patch must not wait for this group for ever
        if catch_unwind(AssertUnwindSafe(|| self.run_group(g))).is_err() {
            // heard by nobody: the node is shut off for it
            let mut group = lock(&self.groups[g]);
            group.sounding = true;
            group.l[0] = f32::NAN;
        }
        self.left.fetch_sub(1, Ordering::Release);
        true
    }

    fn run_group(&self, g: usize) {
        let program = read(&self.program);
        let mut group = lock(&self.groups[g]);
        let n = self.len.load(Ordering::Relaxed);
        let sr = f32::from_bits(self.sr.load(Ordering::Relaxed));
        let Group { voices, scratch: sc, l, r, ex, song, sounding, aux } = &mut **group;
        let share = aux.len() / voices.len();
        *sounding = voices.iter().any(|v| v.active);
        if !*sounding {
            return;
        }
        let nex = program.patch.exports.len();
        self.cv(&mut sc.cv);
        let backs = program.plan.backs;
        let at = self.at.load(Ordering::Relaxed);
        let bat = self.bus_at.load(Ordering::Relaxed);
        let shown = self.shown.load(Ordering::Relaxed);
        let from = self.from.load(Ordering::Relaxed);
        let mut done = 0;
        while done < n {
            let k = (n - done).min(POLY_BLOCK);
            sc.song = song.at((from + done) as i64);
            if let Some(ret) = &program.patch.returns {
                for (i, b) in sc.back.iter_mut().enumerate().take(ret.len()) {
                    for (j, x) in b[..k].iter_mut().enumerate() {
                        *x = ret.get(i, at + (done + j) as u64);
                    }
                }
            }
            if let Some(buses) = &program.patch.buses {
                for (b, &bus) in sc.back[backs..].iter_mut().zip(&program.patch.bus_reads) {
                    for (j, x) in b[..k].iter_mut().enumerate() {
                        *x = buses.mono(bus as usize, bat + (done + j) as u64);
                    }
                }
            }
            sc.l[..k].fill(0.0);
            sc.r[..k].fill(0.0);
            for e in &mut sc.ex[..nex] {
                e[..k].fill(0.0);
            }
            for (j, v) in voices.iter_mut().enumerate().filter(|(_, v)| v.active) {
                let aux = &mut aux[j * share..(j + 1) * share];
                let ran = run_voice(&program.patch, &program.plan, v, g + GROUPS * j, sc, aux, sr, k);
                if g + GROUPS * j == shown
                    && let Some((probes, wanted)) = program.patch.wanted()
                {
                    for (i, reg) in wanted.iter() {
                        for (s, x) in sc.regs[reg as usize][..ran].iter().enumerate() {
                            probes.put(i, done + s, *x);
                        }
                    }
                }
            }
            l[done..done + k].copy_from_slice(&sc.l[..k]);
            r[done..done + k].copy_from_slice(&sc.r[..k]);
            for (to, from) in ex.iter_mut().zip(&sc.ex).take(nex) {
                to[done..done + k].copy_from_slice(&from[..k]);
            }
            done += k;
        }
    }

    /// Picks the voice whose signals are shown in the stretch about to open,
    /// the newest one held (else the newest), if any are looked at. The
    /// pictures start out empty, for when it ends or there is none.
    fn look(&self, n: usize) {
        self.shown.store(usize::MAX, Ordering::Relaxed);
        let program = read(&self.program);
        let Some((probes, wanted)) = program.patch.wanted() else { return };
        let playing = lock(&self.groups[0]).song.playing;
        let all = self.all();
        let newest = (0..all.len()).filter(|vi| all.get(*vi).active).max_by_key(|vi| {
            let v = all.get(*vi);
            (v.remaining >= 0, v.age)
        });
        // stopped, the last note's stay until there is another
        if newest.is_none() && !playing {
            return;
        }
        for (i, _) in wanted.iter() {
            (0..n).for_each(|k| probes.put(i, k, f32::NAN));
            if let Some(vi) = newest {
                probes.note(i, all.get(vi).age);
            }
        }
        self.looking.store(true, Ordering::Relaxed);
        self.shown.store(newest.unwrap_or(usize::MAX), Ordering::Relaxed);
    }

    /// Ends the stretch in the pictures, at offset `end` of the block.
    fn looked(&self, n: usize, end: usize) {
        if self.looking.swap(false, Ordering::Relaxed)
            && let Some((probes, wanted)) = read(&self.program).patch.wanted()
        {
            let song = lock(&self.groups[0]).song.at(end as i64);
            wanted.iter().for_each(|(i, _)| probes.advance(i, n, &song));
        }
    }

    /// Runs `len` samples of every active voice into `out` from `off`,
    /// with whichever threads help.
    fn run(&self, out: &mut crate::Buf, off: usize, len: usize, sr: f32) {
        let mut done = 0;
        while done < len {
            let n = (len - done).min(CHUNK);
            self.len.store(n, Ordering::Relaxed);
            self.from.store(off + done, Ordering::Relaxed);
            self.at.store(self.origin.load(Ordering::Relaxed).wrapping_add((off + done) as u64), Ordering::Relaxed);
            self.bus_at.store(self.bus_t(off + done), Ordering::Relaxed);
            self.sr.store(sr.to_bits(), Ordering::Relaxed);
            self.left.store(GROUPS, Ordering::Relaxed);
            self.look(n);
            // a claim reads the counter, so it sees everything stored before it
            self.next.store(0, Ordering::Release);
            self.open.store(true, Ordering::Release);
            while self.help() {}
            while self.left.load(Ordering::Acquire) != 0 {
                std::hint::spin_loop();
            }
            self.open.store(false, Ordering::Relaxed);
            self.looked(n, off + done + n);
            let o = off + done;
            let all = self.all();
            for g in &all.0 {
                if g.sounding {
                    for (a, x) in out.l[o..o + n].iter_mut().zip(&g.l[..n]) {
                        *a += x;
                    }
                    for (a, x) in out.r[o..o + n].iter_mut().zip(&g.r[..n]) {
                        *a += x;
                    }
                }
            }
            let program = read(&self.program);
            let sum = |e: usize, k: usize| all.0.iter().filter(|g| g.sounding).fold(0.0, |v, g| v + g.ex[e][k]);
            if let Some(taps) = &program.patch.taps {
                for e in 0..program.patch.exports.len() {
                    for k in 0..n {
                        taps.set(e, o + k, sum(e, k));
                    }
                }
            }
            if let Some(buses) = &program.patch.buses {
                let t = self.bus_t(o);
                for &(e, lane) in &program.patch.sends {
                    for k in 0..n {
                        let v = sum(e as usize, k);
                        buses.set(lane as usize, t + k as u64, v, v);
                    }
                }
            }
            done += n;
        }
    }
}

/// Runs `n` samples of one voice, adding what it plays to the scratch sum.
/// With modulation the block is cut after every modulation tick, where the
/// routes read their sources. Returns how many samples it played before it
/// ended.
#[allow(clippy::too_many_arguments)]
fn run_voice(
    patch: &Patch,
    plan: &Plan,
    v: &mut PVoice,
    vi: usize,
    sc: &mut Scratch,
    aux: &mut [f32],
    sr: f32,
    n: usize,
) -> usize {
    // (the voice that plays by itself may never end by itself)
    let alone = v.feed == FREE_FEED;
    let env = patch.has_env() && !alone;
    // players sound on once the note is over; the fade out waits for them
    let waits = !env && !alone && !patch.players.is_empty();
    for k in 0..n {
        let gate = v.remaining >= 0;
        if gate {
            v.remaining -= 1;
        }
        if !waits {
            v.fade = faded(v.fade, gate, env, sr);
        }
        sc.gate[k] = gate;
        sc.fade[k] = v.fade;
        sc.alive[k] = false;
    }
    sc.moving = v.touch.on;
    if sc.moving {
        for k in 0..n {
            let t = v.touch.next(&patch.curves);
            sc.pitch[k] = v.pitch + t[0];
            sc.press[k] = t[1];
            sc.slide[k] = t[2];
        }
    } else {
        sc.pitch[..n].fill(v.pitch);
        sc.press[..n].fill(0.0);
        sc.slide[..n].fill(0.0);
    }
    let routed = !patch.routes.is_empty();
    let mut cst = std::mem::take(&mut sc.cst);
    let mut s0 = 0;
    while s0 < n {
        let s1 = if routed { (s0 + ((MOD_TICK - v.tick % MOD_TICK) % MOD_TICK) as usize + 1).min(n) } else { n };
        if routed {
            for k in s0..s1 {
                if k == s0 && v.tick == 0 {
                    mod_targets(patch, v, vi, true);
                } else {
                    for (m, d) in v.mv.iter_mut().zip(&v.md) {
                        *m += d;
                    }
                }
                for (row, m) in sc.pv.iter_mut().zip(&v.mv) {
                    row[k] = *m;
                }
            }
        }
        // registers that hold one value over this stretch
        cst.set_to(&plan.holds);
        for &r in &plan.held {
            sc.regs[r as usize][s0..s1].fill(v.regs[r as usize]);
        }
        let (a, b) = plan.looped;
        for (i, m) in patch.mods.iter().enumerate().take(a) {
            run_module(patch, plan, i, m, v, vi, sc, aux, sr, s0, s1, &mut cst);
        }
        if a < b {
            // a feedback loop: its modules run a sample at a time, each cable
            // back reading what was written the sample before
            for k in s0..s1 {
                for (f, &(_, to)) in patch.feedback.iter().enumerate() {
                    sc.regs[to as usize][k] = v.fb[f];
                }
                for (i, m) in patch.mods.iter().enumerate().take(b).skip(a) {
                    run_module(patch, plan, i, m, v, vi, sc, aux, sr, k, k + 1, &mut cst);
                }
                for (f, &(from, _)) in patch.feedback.iter().enumerate() {
                    v.fb[f] = sc.regs[from as usize][k];
                }
            }
            // what the loop wrote changes sample by sample
            for m in &patch.mods[a..b] {
                for r in m.outs.iter().filter(|&&r| r != NONE) {
                    cst.drop(*r as usize);
                }
            }
        }
        for (i, m) in patch.mods.iter().enumerate().skip(b.max(a)) {
            run_module(patch, plan, i, m, v, vi, sc, aux, sr, s0, s1, &mut cst);
        }
        for &r in &plan.written {
            v.regs[r as usize] = sc.regs[r as usize][s1 - 1];
        }
        if routed {
            let last = v.tick.wrapping_add((s1 - s0 - 1) as u32);
            if last % MOD_TICK == 0 {
                mod_targets(patch, v, vi, last == 0);
            }
            v.tick = v.tick.wrapping_add((s1 - s0) as u32);
        }
        if waits {
            for k in s0..s1 {
                v.fade = faded(v.fade, sc.gate[k], sc.alive[k], sr);
                sc.fade[k] = v.fade;
            }
        }
        // the voice ends on the first sample with its gate off and its
        // envelopes (or declick) done; that sample still sounds
        let end = (s0..s1).find(|&k| !sc.gate[k] && if env { !sc.alive[k] } else { sc.fade[k] <= 0.0 });
        let upto = end.map_or(s1, |k| k + 1);
        for (i, m) in patch.mods.iter().enumerate().filter(|(_, m)| m.kind == VKind::VoiceOut) {
            if !plan.moved(i) {
                // level and pan hold: worked out once
                let lvl = db_gain(m.params[0]);
                let (gl, gr) = pan_gains((m.params[1] + v.pan).clamp(-1.0, 1.0));
                for k in s0..upto {
                    let s = reg_at(sc, m.ins[0], k, 0.0) * lvl * sc.fade[k].max(0.0) * v.gain;
                    let right = if m.ins[1] == NONE {
                        s
                    } else {
                        reg_at(sc, m.ins[1], k, 0.0) * lvl * sc.fade[k].max(0.0) * v.gain
                    };
                    voice_out(sc, m, k, s * gl, right * gr);
                }
                continue;
            }
            for k in s0..upto {
                let p = params(plan.knobs(i), m, sc, k);
                let s = reg_at(sc, m.ins[0], k, 0.0) * db_gain(p[0]) * sc.fade[k].max(0.0) * v.gain;
                let right = if m.ins[1] == NONE {
                    s
                } else {
                    reg_at(sc, m.ins[1], k, 0.0) * db_gain(p[0]) * sc.fade[k].max(0.0) * v.gain
                };
                let (gl, gr) = pan_gains((p[1] + v.pan).clamp(-1.0, 1.0));
                voice_out(sc, m, k, s * gl, right * gr);
            }
        }
        for (e, &reg) in patch.exports.iter().enumerate() {
            for k in s0..upto {
                sc.ex[e][k] += reg_at(sc, reg, k, 0.0);
            }
        }
        if end.is_some() {
            v.active = false;
            if let Some(t) = &patch.tap {
                t.clear(vi);
            }
            sc.cst = cst;
            return upto;
        }
        s0 = s1;
    }
    sc.cst = cst;
    n
}

/// What voice out `m` plays at sample `k`: into the voices' sum, unless it
/// plays aside, and into its own outputs.
#[inline]
fn voice_out(sc: &mut Scratch, m: &VModule, k: usize, l: f32, r: f32) {
    if m.params[ASIDE] <= 0.5 {
        sc.l[k] += l;
        sc.r[k] += r;
    }
    for (reg, x) in [(m.outs[0], l), (m.outs[1], r)] {
        if reg != NONE {
            sc.regs[reg as usize][k] = x;
        }
    }
}

/// The declick fade a sample on: up with the gate, down without it unless
/// something else ends the voice (`rings`).
fn faded(fade: f32, gate: bool, rings: bool, sr: f32) -> f32 {
    match gate {
        true => (fade + 1.0 / (0.002 * sr)).min(1.0),
        false if rings => fade,
        false => fade - 1.0 / (0.01 * sr),
    }
}

fn reg_at(sc: &Scratch, i: Reg, k: usize, default: f32) -> f32 {
    if i == NONE { default } else { sc.regs[i as usize][k] }
}

/// Module `i`'s parameters at sample `k`: its own, with the modulated ones
/// at their value there.
#[inline]
fn params(knobs: &[(u32, u8)], m: &VModule, sc: &Scratch, k: usize) -> [f32; MAX_PARAMS] {
    let mut p = m.params;
    for &(j, param) in knobs {
        p[param as usize] = sc.pv[j as usize][k];
    }
    p
}

/// Runs module `i` of a voice over samples `s0..s1` (a voice out is summed
/// afterwards, once the voice's end is known). `cst` marks the registers
/// that hold one value over the stretch; where a module's parameters and
/// inputs hold, what they work out to (a frequency, a gain) is worked out
/// once, with the same arithmetic as per sample.
#[allow(clippy::too_many_arguments)]
fn run_module(
    patch: &Patch,
    plan: &Plan,
    i: usize,
    m: &VModule,
    v: &mut PVoice,
    vi: usize,
    sc: &mut Scratch,
    aux: &mut [f32],
    sr: f32,
    s0: usize,
    s1: usize,
    cst: &mut Bits,
) {
    if m.on.plain() {
        return run_module_on(patch, plan, i, m, v, vi, sc, aux, sr, s0, s1, cst, 0);
    }
    let outs = m.outs.iter().filter(|o| **o != NONE).map(|o| *o as usize);
    if m.on.holds() == Some(0.0) {
        for o in outs {
            sc.regs[o][s0..s1].fill(0.0);
            cst.add(o);
        }
        return;
    }
    // in a block of its row it counts the song from there
    let song = sc.song;
    sc.song = m.on.song(&song);
    run_module_on(patch, plan, i, m, v, vi, sc, aux, sr, s0, s1, cst, m.on.salt(&song));
    sc.song = song;
    if m.on.holds().is_none() {
        for o in outs {
            for (k, x) in (s0..s1).zip(&mut sc.regs[o][s0..s1]) {
                *x *= m.on.control(song.from + k as i64, control_step(sr));
            }
        }
    }
}

/// [`run_module`] of one that is on; `salt` is for [`random`].
#[allow(clippy::too_many_arguments)]
fn run_module_on(
    patch: &Patch,
    plan: &Plan,
    i: usize,
    m: &VModule,
    v: &mut PVoice,
    vi: usize,
    sc: &mut Scratch,
    aux: &mut [f32],
    sr: f32,
    s0: usize,
    s1: usize,
    cst: &mut Bits,
    salt: u32,
) {
    let st = &mut v.st[i];
    let (vel, pan, gain, note, feed) = (v.vel, v.pan, v.gain, v.age, v.feed);
    // the voice's pitch at the stretch's start, and whether it holds
    let (pitch, still) = (sc.pitch[s0], !sc.moving);
    let knobs = plan.knobs(i);
    let fixed = knobs.is_empty();
    let before = m.ins.map(|r| r == NONE || cst.has(r as usize));
    let holds = |j: usize| before[j];
    // the input's value at the stretch's start (for inputs that hold)
    let at0 = |j: usize, d: f32| reg_at(sc, m.ins[j], s0, d);
    let mark = |cst: &mut Bits, outs: &[usize]| {
        for &j in outs {
            if m.outs[j] != NONE {
                cst.add(m.outs[j] as usize);
            }
        }
    };
    for r in m.outs.iter().filter(|&&r| r != NONE) {
        cst.drop(*r as usize);
    }
    let p = &m.params;
    match m.kind {
        VKind::Source => {
            let Some((n, own)) = node(patch.source(p), feed, &sc.cv) else { return };
            let gate = sc.gate[s0];
            let high = strength(vel);
            let tied = v.tied[p[0] as usize];
            let lane = n.kept(&sc.cv, tied, 0.0);
            let bends = !still && n.with && tied.is_some();
            for (j, &o) in m.outs.iter().enumerate().filter(|(_, o)| **o != NONE) {
                let (k, o) = (n.signal(j), o as usize);
                let hold = match (own, k) {
                    (false, 0 | 7) if bends => None,
                    (false, _) => Some(lane[k]),
                    (_, 1) if sc.gate[s0..s1].iter().all(|&g| g == gate) => Some(if gate { high } else { 0.0 }),
                    (_, 1) => None,
                    (_, 2) => Some(vel),
                    (_, 3) => Some(pan),
                    (_, 4) => Some(gain),
                    (_, 0) if still => Some(pitch),
                    (_, 7) if still => Some(unit_pitch(pitch)),
                    _ if still => Some(0.0),
                    _ => None,
                };
                if let Some(x) = hold {
                    sc.regs[o][s0..s1].fill(x);
                    cst.add(o);
                    continue;
                }
                for i in s0..s1 {
                    sc.regs[o][i] = match k {
                        0 if own => sc.pitch[i],
                        0 => lane[0] + (sc.pitch[i] - v.pitch),
                        7 if own => unit_pitch(sc.pitch[i]),
                        7 => unit_pitch(lane[0] + (sc.pitch[i] - v.pitch)),
                        1 if sc.gate[i] => high,
                        1 => 0.0,
                        5 => sc.press[i],
                        _ => sc.slide[i],
                    };
                }
            }
            return;
        }
        VKind::Vco if fixed && holds(0) && holds(1) && m.ins[2] == NONE => {
            let pitch = at0(0, MIDDLE) + p[1] + p[2] / 100.0;
            let pm = at0(1, 0.0) * p[3];
            let (shape, inc) = (Shape::from_index(p[0]), hz(pitch) / sr);
            if m.outs[0] != NONE {
                for y in &mut sc.regs[m.outs[0] as usize][s0..s1] {
                    *y = st.osc.next_pw(shape, inc, pm, pulse(p)) * p[4];
                }
            } else {
                for _ in s0..s1 {
                    st.osc.next(shape, inc, pm);
                }
            }
            return;
        }
        VKind::Vco if fixed && holds(0) && m.ins[2] == NONE => {
            let pitch = at0(0, MIDDLE) + p[1] + p[2] / 100.0;
            let (shape, inc) = (Shape::from_index(p[0]), hz(pitch) / sr);
            for k in s0..s1 {
                let pm = reg_at(sc, m.ins[1], k, 0.0) * p[3];
                let y = st.osc.next_pw(shape, inc, pm, pulse(p)) * p[4];
                if m.outs[0] != NONE {
                    sc.regs[m.outs[0] as usize][k] = y;
                }
            }
            return;
        }
        VKind::Mixer | VKind::Vca if fixed => {
            let all = (0..4).all(holds);
            let y = |k: usize| match m.kind {
                VKind::Mixer => {
                    reg_at(sc, m.ins[0], k, 0.0) * db_gain(p[0])
                        + reg_at(sc, m.ins[1], k, 0.0) * db_gain(p[1])
                        + reg_at(sc, m.ins[2], k, 0.0) * db_gain(p[2])
                }
                _ => reg_at(sc, m.ins[0], k, 0.0) * reg_at(sc, m.ins[1], k, 1.0) * db_gain(p[0]),
            };
            if m.outs[0] == NONE {
                return;
            }
            let o = m.outs[0] as usize;
            if all {
                let x = y(s0);
                sc.regs[o][s0..s1].fill(x);
                mark(cst, &[0]);
                return;
            }
            match m.kind {
                VKind::Mixer => {
                    let g = [db_gain(p[0]), db_gain(p[1]), db_gain(p[2])];
                    for k in s0..s1 {
                        sc.regs[o][k] = reg_at(sc, m.ins[0], k, 0.0) * g[0]
                            + reg_at(sc, m.ins[1], k, 0.0) * g[1]
                            + reg_at(sc, m.ins[2], k, 0.0) * g[2];
                    }
                }
                _ => {
                    let g = db_gain(p[0]);
                    for k in s0..s1 {
                        sc.regs[o][k] = reg_at(sc, m.ins[0], k, 0.0) * reg_at(sc, m.ins[1], k, 1.0) * g;
                    }
                }
            }
            return;
        }
        VKind::Filter if fixed && (holds(2) || p[4] == 0.0) => {
            let key = (at0(2, MIDDLE) - MIDDLE) / 12.0 * p[4];
            let mode = Mode::from_index(p[0]);
            let fixed_g = holds(1).then(|| Svf::g(p[1] * (at0(1, 0.0) * p[3] * 5.0 + key).exp2(), sr));
            for k in s0..s1 {
                let g = match fixed_g {
                    Some(g) => g,
                    None => Svf::g(p[1] * (reg_at(sc, m.ins[1], k, 0.0) * p[3] * 5.0 + key).exp2(), sr),
                };
                let y = st.svf.process_g(reg_at(sc, m.ins[0], k, 0.0), g, p[2], mode);
                if m.outs[0] != NONE {
                    sc.regs[m.outs[0] as usize][k] = y;
                }
            }
            return;
        }
        _ => {}
    }
    // each sample: the parameters, the inputs, then the outputs it writes
    macro_rules! each {
        (|$k:ident, $p:ident, $ins:ident| $body:expr) => {
            for $k in s0..s1 {
                let $p = params(knobs, m, sc, $k);
                let $ins = |j: usize, d: f32| reg_at(sc, m.ins[j], $k, d);
                let (o0, o1, o2): (f32, f32, f32) = $body;
                for (j, o) in [o0, o1, o2].into_iter().enumerate() {
                    if m.outs[j] != NONE {
                        sc.regs[m.outs[j] as usize][$k] = o;
                    }
                }
            }
        };
    }
    match m.kind {
        VKind::Source => {}
        VKind::Player => {
            let Some(j) = patch.players.iter().position(|q| q.module as usize == i) else { return };
            let play = &mut v.play[j];
            for k in s0..s1 {
                if k == s0 || !fixed {
                    tune(play, &params(knobs, m, sc, k), sr);
                }
                if patch.players[j].driven {
                    let (pitch, gate) = (reg_at(sc, m.ins[0], k, patch.players[j].note), reg_at(sc, m.ins[1], k, 0.0));
                    drive(play, st, &v.ev, note, [pitch, gate, reg_at(sc, m.ins[2], k, gate)], sr);
                }
                let (l, r) = sound(play, &patch.curves, sr);
                sc.alive[k] |= sounding(play);
                if m.outs[0] != NONE {
                    sc.regs[m.outs[0] as usize][k] = (l + r) * 0.5;
                }
            }
        }
        VKind::BackIn => {
            for (&o, &sig) in m.outs.iter().zip(p.iter()) {
                if o != NONE {
                    match plan.back(sig).and_then(|i| sc.back.get(i)) {
                        Some(b) => {
                            let b = *b;
                            sc.regs[o as usize][s0..s1].copy_from_slice(&b[s0..s1]);
                        }
                        None => sc.regs[o as usize][s0..s1].fill(0.0),
                    }
                }
            }
        }
        VKind::Spread => {
            let at = place(vi, patch.voices());
            each!(|k, p, ins| (ins(0, 0.0) + p[0] * at, at, 0.0))
        }
        VKind::Vco => each!(|k, p, ins| {
            let pitch = ins(0, MIDDLE) + p[1] + p[2] / 100.0;
            let pm = ins(1, 0.0) * p[3];
            let sync = (m.ins[2] != NONE).then(|| ins(2, 0.0));
            (vco(st, Shape::from_index(p[0]), hz(pitch) / sr, pm, pulse(&p), sync) * p[4], 0.0, 0.0)
        }),
        VKind::Wavetable | VKind::Grains | VKind::Unison | VKind::FmOp | VKind::Pluck => {
            let aux = &mut aux[plan.aux[i] as usize..];
            let (table, sound) = (patch.table(i), patch.sound(i));
            each!(|k, p, ins| source(m.kind, st, aux, &p, ins, table, sound, note, sr))
        }
        VKind::Noise => each!(|k, p, _ins| {
            let x = st.noise.sample();
            (st.color.next(x, p[1], sr) * p[0], 0.0, 0.0)
        }),
        VKind::Mixer => each!(|k, p, ins| (
            ins(0, 0.0) * db_gain(p[0]) + ins(1, 0.0) * db_gain(p[1]) + ins(2, 0.0) * db_gain(p[2]),
            0.0,
            0.0
        )),
        VKind::Range => each!(|k, p, ins| (range(&p, ins(0, MIDDLE), ins(1, 0.0)), 0.0, 0.0)),
        VKind::Filter => each!(|k, p, ins| {
            let oct = ins(1, 0.0) * p[3] * 5.0 + (ins(2, MIDDLE) - MIDDLE) / 12.0 * p[4];
            let hz = p[1] * oct.exp2();
            (st.svf.process_g(ins(0, 0.0), Svf::g(hz, sr), p[2], Mode::from_index(p[0])), 0.0, 0.0)
        }),
        VKind::Adsr => {
            for k in s0..s1 {
                let p = params(knobs, m, sc, k);
                let ap = AdsrParams { a: p[0], d: p[1], s: p[2], r: p[3], looped: p[4] > 0.5 };
                let e = st.adsr.next(high(reg_at(sc, m.ins[0], k, 0.0)), &ap, sr);
                sc.alive[k] |= !st.adsr.done();
                for (j, o) in [e, 0.0, 0.0].into_iter().enumerate() {
                    if m.outs[j] != NONE {
                        sc.regs[m.outs[j] as usize][k] = o;
                    }
                }
            }
        }
        VKind::Vca => each!(|k, p, ins| (ins(0, 0.0) * ins(1, 1.0) * db_gain(p[0]), 0.0, 0.0)),
        VKind::Lfo => each!(|k, p, ins| lfo(
            st,
            &p,
            ins(0, 0.0),
            ins(1, 0.0),
            (m.ins[2] != NONE).then(|| ins(2, 0.0)),
            &sc.song,
            k,
            note,
            sr
        )),
        VKind::VoiceOut => {}
        VKind::CvMix => {
            each!(|k, p, ins| (ins(0, 0.0) * p[0] + ins(1, 0.0) * p[1] + ins(2, 0.0) * p[2] + p[3], 0.0, 0.0))
        }
        VKind::Atten => each!(|k, p, ins| (ins(0, 0.0) * p[0] * ins(1, 1.0) + p[1], 0.0, 0.0)),
        VKind::Quantize => each!(|k, p, ins| {
            let x = ins(0, MIDDLE) + ins(1, 0.0) * p[3] + p[2];
            let q = scale::quantize(x, p[0].round() as i32, p[1].round().max(0.0) as usize);
            if st.n == 0 || q != st.a {
                st.a = q;
                st.b = (0.001 * sr).max(1.0);
            }
            st.n = 1;
            let trig = if st.b > 0.0 {
                st.b -= 1.0;
                1.0
            } else {
                0.0
            };
            (q, trig, 0.0)
        }),
        VKind::SampleHold => each!(|k, p, ins| {
            let x = if m.ins[0] == NONE { st.noise.sample() } else { ins(0, 0.0) };
            let t = high(ins(1, 0.0));
            if t && (!st.hi || p[0] > 0.5) {
                st.a = x;
            }
            st.hi = t;
            (st.a, 0.0, 0.0)
        }),
        VKind::Slew => each!(|k, p, ins| {
            let x = ins(0, 0.0);
            if st.n == 0 {
                st.a = x;
                st.n = 1;
            }
            let c = smooth_coef(if x > st.a { p[0] } else { p[1] }, sr);
            st.a = x + (st.a - x) * c;
            (st.a, 0.0, 0.0)
        }),
        VKind::Random => each!(|k, p, _ins| random(st, &p, salt, &sc.song, k, note, sr)),
        VKind::Clock => {
            for k in s0..s1 {
                let c = clock(&params(knobs, m, sc, k), &sc.song, k);
                for (j, o) in c.into_iter().enumerate() {
                    if m.outs[j] != NONE {
                        sc.regs[m.outs[j] as usize][k] = o;
                    }
                }
            }
        }
        VKind::Compare => each!(|k, p, ins| {
            let gt = ins(0, 0.0) > ins(1, 0.0) + p[0];
            (if gt { 1.0 } else { 0.0 }, if gt { 0.0 } else { 1.0 }, 0.0)
        }),
        VKind::Logic => {
            let f = |x: bool| if x { 1.0 } else { 0.0 };
            for k in s0..s1 {
                let (a, b) = (high(reg_at(sc, m.ins[0], k, 0.0)), high(reg_at(sc, m.ins[1], k, 0.0)));
                for (j, o) in [f(a && b), f(a || b), f(a ^ b), f(!a)].into_iter().enumerate() {
                    if m.outs[j] != NONE {
                        sc.regs[m.outs[j] as usize][k] = o;
                    }
                }
            }
        }
        VKind::Math
        | VKind::Ladder
        | VKind::Vowel
        | VKind::Shaper
        | VKind::Bands
        | VKind::Curve
        | VKind::Steps
        | VKind::Phase
        | VKind::Switch
        | VKind::Pulse
        | VKind::Count
        | VKind::Latch
        | VKind::Chance
        | VKind::Follower => {
            let aux = &mut aux[plan.aux[i] as usize..];
            let aux = &mut aux[..aux_of(m.kind)];
            for k in s0..s1 {
                let p = params(knobs, m, sc, k);
                let ins = |j: usize, d: f32| reg_at(sc, m.ins[j], k, d);
                let y = control::step(m.kind, st, aux, &p, ins, |j| m.ins[j] != NONE, &sc.song, k, sr);
                for (j, o) in y.into_iter().enumerate() {
                    if m.outs[j] != NONE {
                        sc.regs[m.outs[j] as usize][k] = o;
                    }
                }
            }
        }
        VKind::ClockDiv => each!(|k, p, ins| {
            let reset = high(ins(1, 0.0));
            if reset && !st.hi2 {
                st.n = 0;
            }
            st.hi2 = reset;
            let clk = high(ins(0, 0.0));
            let div = p[0].round().max(1.0) as u32;
            if clk && !st.hi {
                st.a = if st.n % div == 0 { 1.0 } else { 0.0 };
                st.n = st.n.wrapping_add(1);
            }
            st.hi = clk;
            (if clk { st.a } else { 0.0 }, 0.0, 0.0)
        }),
        VKind::Ring => each!(|k, p, ins| {
            let a = ins(0, 0.0);
            let mix = p[0].clamp(0.0, 1.0);
            (a * (1.0 - mix) + a * ins(1, 0.0) * mix, 0.0, 0.0)
        }),
        VKind::Fold => each!(|k, p, ins| {
            let gain = 1.0 + 7.0 * (p[0] + ins(1, 0.0) * p[2]).clamp(0.0, 1.0);
            let y = (core::f32::consts::FRAC_PI_2 * (ins(0, 0.0) * gain + p[1])).sin();
            (y, 0.0, 0.0)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Buf;

    /// A source that hears every note.
    fn all() -> Vec<Vec<Node>> {
        vec![vec![Node { feeds: (0, 100), lane: 0, starts: true, with: false, out: None }]]
    }

    fn simple_patch() -> Patch {
        // source -> vco -> vca <- adsr ; vca -> voice out
        let note = note_in();
        let mut vco = VModule::new(VKind::Vco);
        vco.ins[0] = 0;
        vco.outs[0] = 3;
        vco.params[..5].copy_from_slice(&[0.0, 0.0, 0.0, 0.0, 1.0]);
        let mut env = VModule::new(VKind::Adsr);
        env.ins[0] = 1;
        env.outs[0] = 4;
        env.params[..4].copy_from_slice(&[0.001, 0.05, 0.5, 0.02]);
        let mut vca = VModule::new(VKind::Vca);
        vca.ins = [3, 4, NONE, NONE];
        vca.outs[0] = 5;
        let mut out = VModule::new(VKind::VoiceOut);
        out.ins[0] = 5;
        out.params[2] = 4.0;
        Patch { mods: vec![note, vco, env, vca, out], sources: all(), ..Patch::default() }
    }

    fn render(i: &mut Instrument, frames: usize) -> Vec<f32> {
        let mut b = Buf { l: vec![0.0; 256], r: vec![0.0; 256] };
        let mut v = Vec::new();
        let mut pos = 0;
        while v.len() < frames {
            b.l.fill(0.0);
            b.r.fill(0.0);
            i.process(&mut b, 0, 256, Some(pos), 48_000.0, &Transport::default());
            v.extend_from_slice(&b.l);
            pos += 256;
        }
        v
    }

    /// Two sources: what comes out is the first's gate times the second's
    /// pitch. With `lanes` each has a control lane.
    fn two_sources(lanes: bool) -> Patch {
        let source = |i: u16| {
            let mut m = VModule::new(VKind::Source);
            (m.outs[0], m.outs[1]) = (2 * i, 2 * i + 1);
            m.params[0] = i as f32;
            m
        };
        let of = |i: u16| {
            vec![Node {
                feeds: (i, i + 1),
                lane: if lanes { i + 1 } else { 0 },
                starts: i == 0,
                with: false,
                out: None,
            }]
        };
        let mut vca = VModule::new(VKind::Vca);
        vca.ins = [1, 2, NONE, NONE];
        vca.outs[0] = 4;
        let mut out = VModule::new(VKind::VoiceOut);
        out.ins[0] = 4;
        Patch { mods: vec![source(0), source(1), vca, out], sources: vec![of(0), of(1)], ..Patch::default() }
    }

    #[test]
    fn a_sources_gate_is_its_own_and_as_high_as_the_hit() {
        let note = |feed, lane, velocity, pitch| NoteEvent { feed, lane, ..NoteEvent::new(0, 4_000, pitch, velocity) };
        let level = |patch: Patch, e: Vec<NoteEvent>| {
            let (a, b) = both_ways(patch, e, 3_000);
            assert_eq!(a, b, "a block and a sample at a time");
            a[3_000]
        };
        let hit = |v| level(two_sources(false), vec![note(0, 0, v, 60)]);
        assert!(hit(1.0) > 0.1);
        assert!((hit(0.5) / hit(1.0) - 0.5).abs() < 1e-3, "half as hard, half as high");
        assert_eq!(level(two_sources(false), vec![note(1, 0, 1.0, 60)]), 0.0, "the other source starts no voice");
        // with a lane, the first's voice hears what the second plays
        let over = vec![note(0, 0, 1.0, 60), note(1, 2, 1.0, 30)];
        assert!((level(two_sources(true), over) / hit(1.0) - 0.5).abs() < 1e-3, "an octave number half as high");
    }

    #[test]
    fn a_drum_plays_when_its_gate_goes_up_in_its_range() {
        // source -> range -> drum rack, whose pitch is not cabled
        let patch = |note: f32| {
            let mut source = VModule::new(VKind::Source);
            (source.outs[0], source.outs[1]) = (0, 1);
            let mut split = VModule::new(VKind::Range);
            (split.ins[0], split.ins[1], split.outs[0]) = (0, 1, 2);
            (split.params[0], split.params[1]) = (40.0, 50.0);
            let mut drum = VModule::new(VKind::Player);
            (drum.ins[1], drum.outs[0]) = (2, 3);
            let mut out = VModule::new(VKind::VoiceOut);
            out.ins[0] = 3;
            Patch {
                mods: vec![source, split, drum, out],
                sources: vec![vec![Node { feeds: (0, 1), lane: 0, starts: true, with: false, out: None }]],
                players: vec![Player::driven(2, Instrument::drums(Vec::new(), 0.0, 0.0, 1.0), note)],
                ..Patch::default()
            }
        };
        let play = |note, pitch, vel| {
            let (a, b) = both_ways(patch(note), vec![NoteEvent::new(0, 2_000, pitch, vel)], 3_000);
            assert_eq!(a, b, "a block and a sample at a time");
            a.iter().map(|x| x * x).sum::<f32>()
        };
        assert!(play(36.0, 45, 1.0) > 0.0);
        assert_eq!(play(36.0, 60, 1.0), 0.0, "out of range");
        assert_eq!(play(36.0, 45, 1.0), play(36.0, 48, 1.0), "the pitch is not cabled");
        assert!(play(36.0, 45, 0.4) < play(36.0, 45, 1.0) * 0.5, "a softer hit is a lower gate");
    }

    /// Renders the patch twice, a block at a time and a sample at a time,
    /// in uneven host blocks; both must give the same numbers.
    fn both_ways(patch: Patch, events: Vec<NoteEvent>, frames: usize) -> (Vec<f32>, Vec<f32>) {
        assert!(Plan::of(&patch).block, "the patch runs a block at a time");
        let run = |block: bool| {
            let mut i = Instrument::patch(events.clone(), patch.clone());
            if let Engine::Patch(voices) = &mut i.engine {
                write(&voices.0.program).plan.block &= block;
            }
            let mut b = Buf { l: vec![0.0; 300], r: vec![0.0; 300] };
            let (mut v, mut pos, mut step) = (Vec::new(), 0i64, 0usize);
            while v.len() < frames {
                let len = [300, 37, 129, 1, 64, 200][step % 6];
                step += 1;
                b.l.fill(0.0);
                b.r.fill(0.0);
                i.process(&mut b, 0, len, Some(pos), 48_000.0, &Transport::default());
                for k in 0..len {
                    v.push(b.l[k]);
                    v.push(b.r[k]);
                }
                pos += len as i64;
            }
            v
        };
        (run(true), run(false))
    }

    fn chord(at: i64, len: i64) -> Vec<NoteEvent> {
        (0..6)
            .map(|k| NoteEvent {
                at: at + k * 700,
                len: len + k * 300,
                pitch: 48 + k as u8 * 4,
                velocity: 0.5 + k as f32 * 0.1,
                expr: if k == 3 {
                    crate::NoteExpr { pan: 0.5, ..crate::NoteExpr::NONE }
                } else {
                    crate::NoteExpr::NONE
                },
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            })
            .collect()
    }

    #[test]
    fn the_block_runner_matches_the_sample_runner_exactly() {
        // the simple patch, voices stolen (4 voices, 6 notes), notes starting mid-block
        let (a, b) = both_ways(simple_patch(), chord(10, 9_000), 40_000);
        assert!(a.iter().any(|x| *x != 0.0));
        assert_eq!(a, b);
        // modulation: an lfo and the envelope on the vco's level and fm, a
        // via, and two voice outs, one of them panned and modulated
        let mut p = simple_patch();
        p.mods[4].params[2] = 8.0;
        let mut lfo = VModule::new(VKind::Lfo);
        lfo.outs = [6, 7, NONE, NONE, NONE, NONE, NONE];
        lfo.params[..3].copy_from_slice(&[5.0, 0.0, 1.0]);
        let mut rnd = VModule::new(VKind::Random);
        rnd.outs = [8, 9, NONE, NONE, NONE, NONE, NONE];
        rnd.params[..2].copy_from_slice(&[9.0, 1.0]);
        let mut q = VModule::new(VKind::Quantize);
        q.ins = [0, 9, NONE, NONE];
        q.outs = [10, 11, NONE, NONE, NONE, NONE, NONE];
        q.params[..4].copy_from_slice(&[0.0, 1.0, 0.0, 12.0]);
        let mut sh = VModule::new(VKind::SampleHold);
        sh.ins = [NONE, 11, NONE, NONE];
        sh.outs[0] = 12;
        let mut vco2 = VModule::new(VKind::Vco);
        vco2.ins = [10, 12, NONE, NONE];
        vco2.outs[0] = 13;
        vco2.params[..5].copy_from_slice(&[2.0, 0.0, 3.0, 0.3, 0.5]);
        let mut out2 = VModule::new(VKind::VoiceOut);
        out2.ins[0] = 13;
        out2.params[..2].copy_from_slice(&[-6.0, -0.4]);
        p.mods.splice(1..1, [lfo, rnd, q, sh, vco2]);
        p.mods.push(out2);
        let lin = |min, max| crate::ModCurve { min, max, log: false, whole: false };
        let curve = lin(-60.0, 6.0);
        p.routes = vec![
            Route::new(6, 4, 7, 0.4, lin(0.0, 1.0)),
            Route { via: 4, ..Route::new(6, 4, 6, -0.2, lin(0.0, 1.0)) },
            Route::new(10, 1, 6, 0.3, lin(-1.0, 1.0)),
            Route::new(10, 0, 9, 0.2, curve),
        ];
        let (a, b) = both_ways(p, chord(130, 6_000), 50_000);
        assert!(a.iter().any(|x| *x != 0.0));
        assert_eq!(a, b);
    }

    #[test]
    fn modules_on_the_song_run_the_same_both_ways() {
        for (sync, len) in [(2.0, 3.0), (1.0, 6.0), (2.0, 14.0)] {
            let mut p = simple_patch();
            let mut lfo = VModule::new(VKind::Lfo);
            lfo.outs = [6, 7, NONE, NONE, NONE, NONE, NONE];
            lfo.params[..5].copy_from_slice(&[5.0, 0.0, 1.0, sync, len]);
            let mut rnd = VModule::new(VKind::Random);
            rnd.outs = [8, 9, NONE, NONE, NONE, NONE, NONE];
            rnd.params[..5].copy_from_slice(&[9.0, 1.0, sync, len, 77.0]);
            let mut clk = VModule::new(VKind::Clock);
            clk.outs = [10, 11, 12, 13, NONE, NONE, NONE];
            clk.params[..2].copy_from_slice(&[len, 0.3]);
            let mut mix = VModule::new(VKind::CvMix);
            mix.ins = [6, 9, 10, NONE];
            mix.outs[0] = 14;
            mix.params[..4].copy_from_slice(&[0.3, 0.3, 0.3, 0.0]);
            p.mods[1].ins[1] = 14;
            p.mods[1].params[3] = 0.5;
            p.mods.splice(1..1, [lfo, rnd, clk, mix]);
            let (a, b) = both_ways(p, chord(130, 6_000), 40_000);
            assert!(a.iter().any(|x| *x != 0.0));
            assert_eq!(a, b, "{sync} {len}");
        }
    }

    #[test]
    fn control_modules_run_the_same_both_ways() {
        for mode in 0..4 {
            let mut p = simple_patch();
            let m = |kind, ins: &[Reg], outs: &[Reg], params: &[f32]| {
                let mut m = VModule::new(kind);
                m.ins[..ins.len()].copy_from_slice(ins);
                m.outs[..outs.len()].copy_from_slice(outs);
                m.params[..params.len()].copy_from_slice(params);
                m
            };
            let song = (mode % 2) as f32;
            let len = sat_dsp::sync::length("1/32");
            let new = [
                m(VKind::Lfo, &[], &[6, 7], &[23.0, 3.0, 1.0]),
                m(VKind::Pulse, &[7], &[8], &[mode as f32, 0.012, 3.0, song, len]),
                m(VKind::Count, &[8], &[9, 10, 11], &[5.0, mode as f32]),
                m(VKind::Latch, &[8, 11], &[12, 13], &[song]),
                m(VKind::Chance, &[8], &[14, 15], &[0.5]),
                m(VKind::Logic, &[14, 12], &[16, 17, 18, 19], &[]),
                m(VKind::SampleHold, &[6, 19], &[20], &[song]),
                m(VKind::Math, &[9, 20], &[21], &[mode as f32]),
                m(
                    VKind::Steps,
                    &[8, 11, if song > 0.0 { 9 } else { NONE }],
                    &[24, 25],
                    &[0.1, 0.9, 0.3, 0.7, 4.0, 0.0, 0.0, 0.0, 0.0, len],
                ),
                m(VKind::Phase, &[9, 24], &[26], &[mode as f32 + 2.0 * song, 0.2]),
                m(VKind::Lfo, &[NONE, NONE, 26], &[27], &[1.0, 0.0, 1.0]),
                m(VKind::Switch, &[21, 27, 13], &[22], &[0.0, 0.003]),
                m(VKind::Follower, &[22], &[23], &[0.002, 0.03, 3.0]),
                m(
                    VKind::Curve,
                    &[if song > 0.0 { 9 } else { NONE }, 8],
                    &[28, 29],
                    &[0.0, 1.0, 0.3, 0.8, 0.2, 0.9, 0.5, 0.0, song, len],
                ),
                m(VKind::Shaper, &[6, 28], &[30], &[mode as f32 * 2.0, 0.5, 0.1, 0.8]),
                m(VKind::Ladder, &[30, 29], &[31], &[mode as f32, 900.0, 0.8, 0.5, 0.5, 6.0]),
                m(VKind::Vowel, &[31, 28], &[32], &[0.2, 0.5, 3.0, 0.6]),
                m(VKind::Bands, &[32], &[33, 34, 35], &[300.0, 2000.0]),
                m(VKind::Math, &[34, 23], &[36], &[0.0, 0.0]),
            ];
            p.mods[1].ins[1] = 36;
            p.mods[1].params[3] = 0.5;
            let env = p.mods.iter_mut().find(|m| m.kind == VKind::Adsr).unwrap();
            env.params[4] = song;
            p.mods.splice(1..1, new);
            let (a, b) = both_ways(p, chord(130, 6_000), 40_000);
            assert!(a.iter().any(|x| *x != 0.0));
            assert_eq!(a, b, "{mode}");
        }
    }

    #[test]
    fn the_clock_and_a_synced_lfo_read_the_song_wherever_it_starts() {
        // the module's first output, straight to the voice's out
        let out = |m: VModule, start: i64, frames: usize| {
            let mut note = note_in();
            note.outs[1] = 2;
            let mut env = VModule::new(VKind::Adsr);
            env.ins[0] = 2;
            env.params[..4].copy_from_slice(&[0.001, 0.05, 1.0, 0.02]);
            let mut vo = VModule::new(VKind::VoiceOut);
            vo.ins[0] = 1;
            let patch = Patch { mods: vec![note, env, m, vo], sources: all(), ..Patch::default() };
            let mut i = Instrument::patch(vec![NoteEvent::new(start, 400_000, 60, 1.0)], patch);
            let mut v = Vec::new();
            while v.len() < frames {
                let pos = start + v.len() as i64;
                let beat = pos as f64 / 24_000.0;
                let song = Transport {
                    beat,
                    bar_beat: (beat / 4.0).floor() * 4.0,
                    bar: (beat / 4.0) as i32,
                    playing: 1,
                    ..Transport::default()
                };
                let mut b = Buf { l: vec![0.0; 100], r: vec![0.0; 100] };
                i.process(&mut b, 0, 100, Some(pos), 48_000.0, &song);
                v.extend_from_slice(&b.l);
            }
            v
        };
        // an eighth's pulse: up for a quarter of 12000 samples, on the beat
        let mut clk = VModule::new(VKind::Clock);
        clk.outs[0] = 1;
        clk.params[..2].copy_from_slice(&[sat_dsp::sync::length("1/8"), 0.25]);
        let v = out(clk, 0, 30_000);
        assert!(v[1000] > 0.5 && v[2990] > 0.5 && v[3010] == 0.0 && v[11_990] == 0.0 && v[12_010] > 0.5);
        // from the middle of the song it is where it would have been
        let mut lfo = VModule::new(VKind::Lfo);
        lfo.outs[0] = 1;
        lfo.params[..5].copy_from_slice(&[5.0, 0.0, 1.0, 2.0, sat_dsp::sync::length("2 bars")]);
        let (whole, late) = (out(lfo, 0, 120_000), out(lfo, 100_000, 20_000));
        for k in 500..20_000 {
            assert!((whole[100_000 + k] - late[k]).abs() < 1e-3, "{k}");
        }
        // with each note it starts at the note
        lfo.params[3] = 1.0;
        let noted = out(lfo, 100_000, 20_000);
        assert!(noted[500].abs() < 0.05 && (noted[19_000] - late[19_000]).abs() > 0.05);
    }

    #[test]
    fn spread_and_note_expressions_run_the_same_both_ways() {
        // the notes' pitch through a spread to the vco, its gain on a second vca
        let mut p = simple_patch();
        p.mods[0].outs = [0, 1, 2, 6, 7, NONE, NONE];
        let mut spread = VModule::new(VKind::Spread);
        spread.ins[0] = 0;
        spread.outs = [8, 9, NONE, NONE, NONE, NONE, NONE];
        spread.params[0] = 0.5;
        p.mods[1].ins[0] = 8;
        let mut vca2 = VModule::new(VKind::Vca);
        vca2.ins = [5, 7, NONE, NONE];
        vca2.outs[0] = 10;
        p.mods[4].ins[0] = 10;
        p.mods.insert(1, spread);
        p.mods.insert(5, vca2);
        let (a, b) = both_ways(p.clone(), chord(10, 9_000), 30_000);
        assert!(a.iter().any(|x| *x != 0.0));
        assert_eq!(a, b);
        // the spread moves the sound; without it the patch plays as before
        p.mods[1].params[0] = 0.0;
        let (c, _) = both_ways(p, chord(10, 9_000), 30_000);
        assert_ne!(a, c);
        assert_eq!(place(0, 4), -1.0);
        assert_eq!(place(3, 4), 1.0);
        assert_eq!(place(0, 1), 0.0);
    }

    fn line(points: &[(i64, f32)]) -> crate::Automation {
        let p = |&(at, value)| crate::AutoPoint { at, value, curve: crate::AutoCurve::Linear };
        crate::Automation::new(points.iter().map(p).collect())
    }

    /// Rises through zero in `v`.
    fn cycles(v: &[f32]) -> usize {
        v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    #[test]
    fn note_curves_run_the_same_both_ways() {
        // the vco and a key-tracked filter follow the pitch; pressure drives a second vca, slide the cutoff
        let mut p = simple_patch();
        p.mods[0].outs = [0, 1, 2, NONE, NONE, 6, 7];
        let mut filter = VModule::new(VKind::Filter);
        filter.ins = [5, 7, 0, NONE];
        filter.outs[0] = 8;
        filter.params[..5].copy_from_slice(&[0.0, 800.0, 0.3, 0.4, 1.0]);
        let mut vca2 = VModule::new(VKind::Vca);
        vca2.ins = [8, 6, NONE, NONE];
        vca2.outs[0] = 9;
        p.mods[4].ins[0] = 9;
        p.mods.insert(4, filter);
        p.mods.insert(5, vca2);
        p.curves = Arc::from([TouchCurves {
            key: 1,
            dims: [
                line(&[(0, 0.0), (3_000, 7.0), (5_000, -2.0)]),
                line(&[(100, 1.0), (4_000, 0.3)]),
                line(&[(0, 0.0), (2_000, 1.0)]),
            ],
        }]);
        // half the notes move, half hold
        let mut notes = chord(130, 6_000);
        notes.iter_mut().step_by(2).for_each(|n| n.curves = 1);
        let (a, b) = both_ways(p, notes, 20_000);
        assert!(a.iter().any(|x| *x != 0.0));
        assert_eq!(a, b);
    }

    #[test]
    fn a_bend_moves_every_instrument_and_live_touches_reach_held_notes() {
        let sine: Vec<f32> = (0..480).map(|k| (k as f32 / 48.0 * std::f32::consts::TAU).sin()).collect();
        let sound = Arc::new(Sample::from_interleaved(48_000.0, 1, &sine));
        let mut params = [0.0; MAX_PARAMS];
        (params[1], params[4], params[6]) = (60.0, 2.0, 0.1);
        let mut bass = [0.0; MAX_PARAMS];
        (bass[2], bass[6]) = (8.0, 20_000.0);
        let make: [&dyn Fn(Vec<NoteEvent>) -> Instrument; 3] = [
            &|e| Instrument::patch(e, simple_patch()),
            &|e| Instrument::sampler(e, Some(sound.clone()), params),
            &|e| Instrument::bass_808(e, bass),
        ];
        let octave: Arc<[TouchCurves]> =
            Arc::from([TouchCurves { key: 9, dims: [line(&[(0, 12.0)]), Default::default(), Default::default()] }]);
        for (i, m) in make.iter().enumerate() {
            let note = NoteEvent::new(0, 40_000, 60, 1.0);
            let flat = cycles(&render(&mut m(vec![note]), 24_000));
            let up = m(vec![NoteEvent { curves: 1, ..note }]).with_curves(octave.clone());
            let up = cycles(&render(&mut up.clone(), 24_000));
            assert!(flat > 50 && up.abs_diff(2 * flat) <= 4, "instrument {i}: {flat} to {up}");
            // the same from a controller, on the held note only
            let mut live = m(vec![]);
            live.live(60, 1.0, true, 48_000.0);
            live.touch(61, 0, 12.0);
            live.touch(60, 0, 12.0);
            let n = cycles(&render(&mut live, 24_000));
            assert!(n.abs_diff(2 * flat) <= 4, "instrument {i} live: {flat} to {n}");
            // and it still stops, though it sounds elsewhere
            live.live(60, 0.0, false, 48_000.0);
            render(&mut live, 48_000);
            assert!(render(&mut live, 1_000).iter().all(|x| x.abs() < 1e-3), "instrument {i} ends");
        }
    }

    #[test]
    fn the_bigger_oscillators_run_the_same_both_ways() {
        // each on its own, its position or amount moved by the envelope, its
        // sides on both voice out inputs, over a stolen voice
        for kind in [VKind::Wavetable, VKind::Grains, VKind::Unison, VKind::FmOp, VKind::Pluck] {
            let mut p = simple_patch();
            let mut osc = VModule::new(kind);
            osc.outs = [6, 7, 8, NONE, NONE, NONE, NONE];
            osc.params[..9].copy_from_slice(match kind {
                VKind::Wavetable => &[0.0, 0.2, 0.0, 3.0, 0.1, 3.0, 12.0, 1.0, 0.8],
                VKind::Grains => &[0.1, 0.5, 0.05, 6.0, 0.1, 20.0, 1.0, 0.0, 60.0],
                VKind::Unison => &[2.0, 0.0, 0.0, 7.0, 25.0, 0.7, 1.0, 0.8, 0.0],
                VKind::FmOp => &[8.0, 4.0, 0.5, 0.4, 0.8, 0.0, 0.0, 0.0, 0.0],
                _ => &[0.0, 0.0, 2.0, 0.7, 0.2, 0.8, 0.8, 0.0, 0.0],
            });
            if kind == VKind::Grains {
                osc.params[9] = 0.8;
            }
            // the vco into its fm (a string's input, a cloud's position)
            osc.ins[if kind == VKind::Pluck { 0 } else { 1 }] = 3;
            p.mods.insert(3, osc);
            p.mods[4].ins[0] = 6;
            if kind == VKind::Grains {
                let x: Vec<f32> = (0..30_000).map(|i| (i as f32 * 0.03).sin()).collect();
                p.sounds = vec![(3, Arc::new(Sample { rate: 44_100.0, l: x.clone(), r: x }))];
            }
            if kind == VKind::Wavetable {
                p.mods[3].ins[2] = 4;
                p.tables = vec![(3, Wavetable::built_in(3))];
            }
            if matches!(kind, VKind::Wavetable | VKind::Grains | VKind::Unison) {
                p.mods[5].ins[1] = 8;
            }
            p.routes = vec![Route::new(3, 3, 4, 0.3, crate::ModCurve { min: 0.0, max: 1.0, log: false, whole: false })];
            let (a, b) = both_ways(p, chord(10, 9_000), 30_000);
            assert!(a.iter().any(|x| x.abs() > 0.01), "{kind:?}");
            assert!(a.iter().all(|x| x.abs() < 16.0), "{kind:?}");
            assert_eq!(a, b, "{kind:?}");
        }
        // a synced, narrow pulse and brown noise
        let mut p = simple_patch();
        let mut slave = VModule::new(VKind::Vco);
        slave.ins = [NONE, NONE, 3, NONE];
        slave.outs[0] = 6;
        slave.params[..6].copy_from_slice(&[3.0, 9.0, 0.0, 0.0, 1.0, 0.2]);
        let mut noise = VModule::new(VKind::Noise);
        noise.outs[0] = 7;
        noise.params[..2].copy_from_slice(&[0.2, 2.0]);
        let mut mix = VModule::new(VKind::Mixer);
        mix.ins = [6, 7, NONE, NONE];
        mix.outs[0] = 8;
        p.mods.splice(2..2, [slave, noise, mix]);
        p.mods[6].ins[0] = 8;
        let (a, b) = both_ways(p, chord(10, 9_000), 30_000);
        assert!(a.iter().any(|x| x.abs() > 0.01));
        assert_eq!(a, b);
    }

    #[test]
    fn helper_threads_running_voice_groups_change_nothing() {
        let events = || {
            let mut ev = chord(10, 9_000);
            ev.extend(chord(4_000, 3_000).into_iter().map(|e| NoteEvent { pitch: e.pitch + 12, ..e }));
            ev
        };
        let mut p = simple_patch();
        p.mods[4].params[2] = 8.0;
        let alone = render(&mut Instrument::patch(events(), p.clone()), 30_000);
        assert!(alone.iter().any(|x| *x != 0.0));
        let mut i = Instrument::patch(events(), p);
        let bank = i.bank().expect("runs a block at a time").clone();
        let stop = Arc::new(AtomicBool::new(false));
        let ran = Arc::new(AtomicUsize::new(0));
        let helpers: Vec<_> = (0..3)
            .map(|_| {
                let (bank, stop, ran) = (bank.clone(), stop.clone(), ran.clone());
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        if bank.help() {
                            ran.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                })
            })
            .collect();
        let helped = render(&mut i, 30_000);
        stop.store(true, Ordering::Relaxed);
        for h in helpers {
            h.join().expect("helper");
        }
        assert_eq!(alone, helped);
        // whether helpers got a group depends on timing; usually they do
        println!("helpers ran {} groups", ran.load(Ordering::Relaxed));
    }

    #[test]
    fn a_patch_with_feedback_runs_a_sample_at_a_time() {
        let mut p = simple_patch();
        // the vco's fm reads the vca's output, a sample late
        p.mods[1].ins[1] = 5;
        p.mods[1].params[3] = 0.5;
        assert!(!Plan::of(&p).block);
        assert!(Plan::of(&simple_patch()).block);
        let mut i = Instrument::patch(chord(0, 4_000), p);
        assert!(render(&mut i, 8_000).iter().any(|x| *x != 0.0));
    }

    #[test]
    fn signals_sent_back_arrive_one_block_late() {
        let r = Returns::new(2);
        for t in 0..300u64 {
            let got = r.get(1, t);
            let want = if t >= BACK_DELAY as u64 { (t - BACK_DELAY as u64) as f32 } else { 0.0 };
            assert_eq!(got, want, "sample {t}");
            r.set(1, t, t as f32);
            r.advance(1);
        }
        assert_eq!(r.at(), 300);
        assert_eq!(r.get(0, 299), 0.0);
        assert_eq!(Returns::new(9).len(), 9);
    }

    #[test]
    fn a_feedback_loop_runs_a_sample_at_a_time_inside_the_block_runner() {
        // the same fm loop as above, once read straight from the register the
        // vca writes (the whole patch a sample at a time) and once as a
        // feedback cable (only the loop a sample at a time)
        let mut p = simple_patch();
        p.mods[1].ins[1] = 5;
        p.mods[1].params[3] = 0.5;
        let mut q = p.clone();
        q.mods[1].ins[1] = 40;
        q.feedback = vec![(5, 40)];
        let plan = Plan::of(&q);
        assert!(plan.block);
        assert_eq!(plan.looped, (1, q.mods.iter().rposition(|m| m.outs.contains(&5)).unwrap() + 1));
        assert_eq!(Plan::of(&simple_patch()).looped, (0, 0));
        let a = render(&mut Instrument::patch(chord(0, 4_000), p), 8_000);
        let mut i = Instrument::patch(chord(0, 4_000), q);
        assert!(i.bank().is_some(), "runs on the block runner");
        let b = render(&mut i, 8_000);
        assert!(a.iter().any(|x| *x != 0.0));
        let worst = a.iter().zip(&b).fold(0.0f32, |w, (x, y)| w.max((x - y).abs()));
        assert!(worst < 1e-4, "a sample late either way: {worst}");
    }

    #[test]
    fn a_patch_plays_its_notes_and_its_voices_end() {
        let ev = vec![NoteEvent {
            at: 100,
            len: 4800,
            pitch: 69,
            velocity: 1.0,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed: 0,
            curves: 0,
            into: 0,
        }];
        let mut i = Instrument::patch(ev, simple_patch());
        let v = render(&mut i, 48_000);
        assert!(v[..100].iter().all(|x| *x == 0.0));
        let held = &v[2400..4800];
        let peak = held.iter().fold(0.0f32, |a, x| a.max(x.abs()));
        assert!((0.3..0.8).contains(&peak), "sustain ~0.5: {peak}");
        let ups = held.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((21..=23).contains(&ups), "440 Hz over 50 ms: {ups}");
        assert!(v[20_000..].iter().all(|x| x.abs() < 1e-6), "released and silent");
        let Engine::Patch(voices) = &i.engine else { panic!() };
        let all = voices.0.all();
        assert!((0..all.len()).all(|vi| !all.get(vi).active));
    }

    #[test]
    fn voices_are_limited_and_params_change_live() {
        let ev: Vec<NoteEvent> = (0..6)
            .map(|k| NoteEvent {
                at: 0,
                len: 48_000,
                pitch: 60 + k,
                velocity: 0.5,
                expr: crate::NoteExpr::NONE,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            })
            .collect();
        let mut i = Instrument::patch(ev, simple_patch());
        render(&mut i, 1024);
        let Engine::Patch(voices) = &i.engine else { panic!() };
        let all = voices.0.all();
        assert_eq!((0..all.len()).filter(|&vi| all.get(vi).active).count(), 4, "voices param is 4");
        drop(all);
        // vca level to -inf-ish silences the output
        assert!(i.set_param(3, 0, -120.0));
        assert!(!i.set_param(40, 0, 0.0));
        let v = render(&mut i, 1024);
        assert!(v.iter().all(|x| x.abs() < 1e-4));
    }

    #[test]
    fn routes_move_knobs_per_voice_from_their_base() {
        let ev = || {
            vec![NoteEvent {
                at: 0,
                len: 9600,
                pitch: 57,
                velocity: 1.0,
                expr: crate::NoteExpr::NONE,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            }]
        };
        let tune = crate::ModCurve { min: -24.0, max: 24.0, log: false, whole: false };
        // the vco tuned up an octave by hand
        let mut up = simple_patch();
        up.mods[1].params[1] = 12.0;
        let want = render(&mut Instrument::patch(ev(), up), 4096);
        // the same octave from a constant source: base 0 (position 0.5) + 0.25 × 1
        let mut p = simple_patch();
        let mut one = VModule::new(VKind::CvMix);
        one.outs[0] = 6;
        one.params[3] = 1.0;
        p.mods.insert(0, one);
        p.routes.push(Route::new(2, 1, 6, 0.25, tune));
        let mut i = Instrument::patch(ev(), p);
        let got = render(&mut i, 4096);
        // (the voice's first sample plays at the base, so compare after it settles, by pitch)
        let ups = |v: &[f32]| v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert_eq!(ups(&want[1200..3600]), ups(&got[1200..3600]), "routed tune matches the hand-set one");
        let diff = want[..1024].iter().zip(&got).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
        assert!(diff < 0.05, "and no glide in from the base: {diff}");
        // the base still moves under the modulation: base +12 then +12 more
        assert!(i.set_param(2, 1, 12.0));
        let held = render(&mut i, 2400);
        let ups = held.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((45..=48).contains(&ups), "880 Hz over 2560 samples: {ups}");
        // a second route on the same knob adds up; no routes leave it alone
        let mut p = simple_patch();
        let mut one = VModule::new(VKind::CvMix);
        one.outs[0] = 6;
        one.params[3] = 1.0;
        p.mods.insert(0, one);
        p.routes.push(Route::new(2, 1, 6, 0.125, tune));
        p.routes.push(Route::new(2, 1, 6, 0.125, tune));
        let two = render(&mut Instrument::patch(ev(), p), 4096);
        let diff = got.iter().zip(&two).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
        assert!(diff < 1e-4, "two routes add: {diff}");
    }

    /// Plays one note of `pitch` held for a second through `mods`, with a
    /// voice out reading register `probe`; returns the left channel.
    fn probe(mut mods: Vec<VModule>, probe: Reg, pitch: u8, frames: usize) -> Vec<f32> {
        let mut out = VModule::new(VKind::VoiceOut);
        out.ins[0] = probe;
        mods.push(out);
        let ev = vec![NoteEvent {
            at: 0,
            len: 48_000,
            pitch,
            velocity: 1.0,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed: 0,
            curves: 0,
            into: 0,
        }];
        render(&mut Instrument::patch(ev, Patch { mods, sources: all(), ..Patch::default() }), frames)
    }

    fn note_in() -> VModule {
        let mut n = VModule::new(VKind::Source);
        n.outs = [0, 1, 2, NONE, NONE, NONE, NONE];
        n
    }

    fn rising(v: &[f32]) -> usize {
        v.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
    }

    #[test]
    fn the_quantizer_snaps_pitch_and_triggers_on_change() {
        let mut q = VModule::new(VKind::Quantize);
        q.ins[0] = 0;
        q.outs = [3, 4, NONE, NONE, NONE, NONE, NONE];
        q.params[..4].copy_from_slice(&[0.0, 1.0, 0.0, 12.0]); // c major
        let v = probe(vec![note_in(), q], 3, 61, 512);
        assert!((v[300] - 60.0).abs() < 1e-4, "c# to c: {}", v[300]);
        // the cv input adds up to the range: +0.5 of 12 st from an atten offset
        let mut a = VModule::new(VKind::Atten);
        a.outs[0] = 5;
        a.params[..2].copy_from_slice(&[1.0, 0.5]);
        let mut q2 = q;
        q2.ins[1] = 5;
        let v = probe(vec![note_in(), a, q2], 3, 60, 512);
        assert!((v[300] - 65.0).abs() < 1e-4, "c + 6 st to f: {}", v[300]);
        // the trigger fires once, for about a millisecond
        let t = probe(vec![note_in(), q], 4, 61, 4096);
        assert!(t[20] > 0.0 && t[2000] == 0.0);
    }

    #[test]
    fn sample_and_hold_holds_noise_until_the_next_trigger() {
        // an lfo square as the trigger, 100 Hz
        let mut lfo = VModule::new(VKind::Lfo);
        lfo.outs = [3, NONE, NONE, NONE, NONE, NONE, NONE];
        lfo.params[..3].copy_from_slice(&[100.0, 3.0, 1.0]);
        let mut sh = VModule::new(VKind::SampleHold);
        sh.ins[1] = 3;
        sh.outs[0] = 4;
        let v = probe(vec![note_in(), lfo, sh], 4, 60, 9600);
        let mut levels = v[200..].to_vec();
        levels.dedup();
        // 0.2 s of 100 Hz: about 20 held values, each held for 480 samples
        assert!((15..=25).contains(&levels.len()), "{}", levels.len());
        assert!(v.iter().all(|x| x.abs() <= 1.0));
    }

    #[test]
    fn slew_glides_and_random_steps_at_its_rate() {
        let mut sl = VModule::new(VKind::Slew);
        sl.ins[0] = 1; // the gate, 0 to 1
        sl.outs[0] = 3;
        sl.params[..2].copy_from_slice(&[0.01, 0.01]);
        let v = probe(vec![note_in(), sl], 3, 60, 4096);
        // starts where its input starts (the gate, 1)
        assert!((v[1000] - 1.0).abs() < 1e-3);
        let mut sl2 = sl;
        sl2.ins[0] = 5;
        let mut lfo = VModule::new(VKind::Lfo);
        lfo.outs = [NONE, 5, NONE, NONE, NONE, NONE, NONE];
        lfo.params[..3].copy_from_slice(&[10.0, 3.0, 1.0]); // square, 0–1
        let v = probe(vec![note_in(), lfo, sl2], 3, 60, 4800);
        // the square drops at 2400; half the fall time later the slew is about 10% of the way down
        assert!((v[2399] - 1.0).abs() < 1e-3);
        assert!(v[2400 + 240] > 0.05 && v[2400 + 240] < 0.2, "{}", v[2640]);
        let mut rnd = VModule::new(VKind::Random);
        rnd.outs = [3, 4, NONE, NONE, NONE, NONE, NONE];
        rnd.params[..2].copy_from_slice(&[10.0, 1.0]);
        let step = probe(vec![note_in(), rnd], 3, 60, 48_000);
        let mut held = step[200..47_000].to_vec();
        held.dedup();
        assert!((9..=11).contains(&held.len()), "10 hz: {}", held.len());
        let smooth = probe(vec![note_in(), rnd], 4, 60, 48_000);
        let jump = smooth[200..47_000].windows(2).fold(0f32, |a, w| a.max((w[1] - w[0]).abs()));
        assert!(jump < 0.01, "smooth: {jump}");
    }

    #[test]
    fn clock_division_and_logic() {
        let mut lfo = VModule::new(VKind::Lfo);
        lfo.outs = [3, NONE, NONE, NONE, NONE, NONE, NONE];
        lfo.params[..3].copy_from_slice(&[100.0, 3.0, 1.0]);
        let mut div = VModule::new(VKind::ClockDiv);
        div.ins[0] = 3;
        div.outs[0] = 4;
        div.params[0] = 4.0;
        let clock = probe(vec![note_in(), lfo, div], 3, 60, 48_000);
        let divided = probe(vec![note_in(), lfo, div], 4, 60, 48_000);
        let (c, d) = (rising(&clock), rising(&divided));
        assert!((99..=101).contains(&c) && (24..=26).contains(&d), "{c} {d}");
        // clock and divided: and is the divided pulses, xor the rest
        let mut lg = VModule::new(VKind::Logic);
        lg.ins = [3, 4, NONE, NONE];
        lg.outs = [5, 6, 7, NONE, NONE, NONE, NONE];
        let and = probe(vec![note_in(), lfo, div, lg], 5, 60, 48_000);
        let xor = probe(vec![note_in(), lfo, div, lg], 7, 60, 48_000);
        assert_eq!(rising(&and), d);
        assert_eq!(rising(&xor), c - d);
        // cv mix adds with gains and an offset: gate·0.5 + vel·0.25 + 0.1
        let mut mx = VModule::new(VKind::CvMix);
        mx.ins = [1, 2, NONE, NONE];
        mx.outs[0] = 3;
        mx.params[..4].copy_from_slice(&[0.5, 0.25, 1.0, 0.1]);
        let v = probe(vec![note_in(), mx], 3, 60, 512);
        assert!((v[300] - 0.85).abs() < 1e-5, "{}", v[300]);
    }

    #[test]
    fn ring_mod_and_folder_shape_audio() {
        let mut a = VModule::new(VKind::Vco);
        a.ins[0] = 0;
        a.outs[0] = 3;
        a.params[..5].copy_from_slice(&[0.0, 0.0, 0.0, 0.0, 1.0]);
        let mut b = a;
        b.outs[0] = 4;
        b.params[1] = 7.0;
        let mut ring = VModule::new(VKind::Ring);
        ring.ins = [3, 4, NONE, NONE];
        ring.outs[0] = 5;
        ring.params[0] = 1.0;
        let v = probe(vec![note_in(), a, b, ring], 5, 69, 4800);
        let peak = v[480..].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.5 && peak <= 1.0, "{peak}");
        let mut f = VModule::new(VKind::Fold);
        f.ins[0] = 3;
        f.outs[0] = 6;
        f.params[..3].copy_from_slice(&[1.0, 0.0, 0.0]);
        let folded = probe(vec![note_in(), a, f], 6, 69, 4800);
        let plain = probe(vec![note_in(), a], 3, 69, 4800);
        // folding adds zero crossings (harmonics) and stays bounded
        assert!(rising(&folded[480..]) > rising(&plain[480..]) * 2);
        assert!(folded.iter().all(|x| x.abs() <= 1.0));
    }

    #[test]
    fn drums_sound_and_hats_choke() {
        let ev = vec![
            NoteEvent {
                at: 0,
                len: 10,
                pitch: 36,
                velocity: 1.0,
                expr: crate::NoteExpr::NONE,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            },
            NoteEvent {
                at: 0,
                len: 10,
                pitch: 46,
                velocity: 1.0,
                expr: crate::NoteExpr::NONE,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            },
            NoteEvent {
                at: 2000,
                len: 10,
                pitch: 42,
                velocity: 1.0,
                expr: crate::NoteExpr::NONE,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            },
        ];
        let mut i = Instrument::drums(ev, 0.0, 0.0, 1.0);
        let v = render(&mut i, 4096);
        assert!(v.iter().fold(0.0f32, |a, x| a.max(x.abs())) > 0.3);
        let Engine::Drums { on, voices, .. } = &i.engine else { panic!() };
        assert!(!(0..voices.len()).any(|k| on[k] && voices[k].kind == drums::Kind::OpenHat), "open hat choked");
        assert!(i.set_param(0, 2, 2.0));
    }

    #[test]
    fn a_patch_without_notes_plays_by_itself_while_the_song_does() {
        // a 10 Hz square plays a kick on every rising edge
        let mut lfo = VModule::new(VKind::Lfo);
        lfo.outs[1] = 0;
        lfo.params[..3].copy_from_slice(&[10.0, 3.0, 1.0]);
        let mut drum = VModule::new(VKind::Player);
        (drum.ins[1], drum.outs[0]) = (0, 1);
        let mut out = VModule::new(VKind::VoiceOut);
        out.ins[0] = 1;
        let kit = Instrument::drums(Vec::new(), 0.0, 0.0, 1.0);
        let patch = |free| Patch {
            mods: vec![lfo, drum, out],
            players: vec![Player::driven(1, kit.clone(), 36.0)],
            free,
            ..Patch::default()
        };
        let peak = |x: &[f32]| x.iter().fold(0f32, |m, y| m.max(y.abs()));
        assert_eq!(peak(&render(&mut Instrument::patch(vec![], patch(false)), 9600)), 0.0);
        let (a, b) = both_ways(patch(true), vec![], 9600);
        assert_eq!(a, b);
        let mut i = Instrument::patch(vec![], patch(true));
        let v = render(&mut i, 9600);
        for k in 0..2 {
            assert!(peak(&v[k * 4800..k * 4800 + 480]) > 0.1, "hit {k}");
        }
        // it stops with the song
        i.release_all();
        let mut b = Buf { l: vec![0.0; 256], r: vec![0.0; 256] };
        let mut last = 0.0;
        for _ in 0..400 {
            b.l.fill(0.0);
            i.process(&mut b, 0, 256, None, 48_000.0, &Transport::default());
            last = peak(&b.l);
        }
        assert_eq!(last, 0.0);
    }

    #[test]
    fn a_pitch_made_beside_the_gate_goes_to_the_voice_of_its_own_note() {
        // the first source's gate, times the pitch the second made of it
        let out = |with: bool, events: Vec<NoteEvent>| {
            let mut p = two_sources(true);
            p.sources[1][0].with = with;
            p.mods[3].params[2] = 4.0;
            let (a, b) = both_ways(p, events, 2_000);
            assert_eq!(a, b);
            a[2_000]
        };
        let on = |feed, lane, pitch| NoteEvent { feed, lane, ..NoteEvent::new(0, 4_000, pitch, 1.0) };
        let chord = || vec![on(1, 2, 40), on(1, 2, 50), on(0, 0, 60), on(0, 0, 64)];
        let one = out(true, vec![on(1, 2, 45), on(0, 0, 60)]);
        assert!(one > 0.0);
        assert!((out(true, chord()) / one - 2.0).abs() < 1e-3, "40 and 50 make twice 45");
        assert!((out(false, chord()) / one - 80.0 / 45.0).abs() < 1e-3, "a cable on its own carries the lowest");
    }

    #[test]
    fn signals_on_a_live_knob_add_up() {
        let pull = |depth, via| Pull { reg: 0, depth, scale: 1.0, offset: 0.0, via };
        let knob = |pulls| LiveKnob { pulls, base: 0.0, auto: false };
        // (the second scales the first)
        let regs = [0.5f32, 0.25];
        let read = |r: Reg, none: f32| regs.get(r as usize).copied().unwrap_or(none);
        assert_eq!(knob(vec![pull(1.0, NONE)]).pos(read), 0.5);
        assert_eq!(knob(vec![pull(1.0, NONE), pull(0.4, 1)]).pos(read), 0.55);
        assert_eq!(knob(vec![pull(-1.0, NONE)]).pos(read), 0.0);
        // no control patch: a knob sits where it is set
        assert_eq!(knob_at(&[LiveKnob { pulls: vec![pull(1.0, NONE)], base: 0.3, auto: false }], None, 0, 0), 0.3);
    }

    #[test]
    fn layers_play_their_keys_and_feeds() {
        let mut p = [0.0; MAX_PARAMS];
        p[..10].copy_from_slice(&[-4.0, 0.0, 1.6, 0.06, 7.0, 0.3, 2400.0, 0.0, 0.0, 0.0]);
        let note = |at, pitch, feed| NoteEvent {
            at,
            len: 4800,
            pitch,
            velocity: 1.0,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed,
            curves: 0,
            into: 0,
        };
        let ev = || vec![note(0, 36, 0), note(9600, 48, 1)];
        let bass = || Instrument::bass_808(Vec::new(), p);
        let peak = |x: &[f32]| x.iter().fold(0f32, |m, y| m.max(y.abs()));
        // one layer hearing everything is the plain 808
        let plain = render(&mut Instrument::bass_808(ev(), p), 19_200);
        assert_eq!(render(&mut Instrument::layered(ev(), vec![(bass(), Keys::ALL)]), 19_200), plain);
        // a key range: only the low note
        let low = Keys { rest: pitch_range(0, 40), ..Keys::NONE };
        let v = render(&mut Instrument::layered(ev(), vec![(bass(), low.clone())]), 19_200);
        assert!(peak(&v[..4800]) > 0.1 && peak(&v[12_000..]) < 1e-3);
        // a feed: only the second source's note
        let mut second = Keys::NONE;
        second.add(1, u128::MAX);
        let v = render(&mut Instrument::layered(ev(), vec![(bass(), second.clone())]), 19_200);
        assert_eq!(peak(&v[..9600]), 0.0);
        assert!(peak(&v[9600..]) > 0.1);
        // two layers sum, and each knob reaches its own layer
        let mut two = Instrument::layered(ev(), vec![(bass(), low), (bass(), second)]);
        assert!(two.set_param(1, 0, -60.0) && !two.set_param(2, 0, 0.0));
        let v = render(&mut two, 19_200);
        assert!(peak(&v[..4800]) > 0.1 && peak(&v[12_000..]) < 0.01);
    }

    #[test]
    fn a_drum_rack_plays_only_its_pads() {
        let ev = |p| {
            vec![NoteEvent {
                at: 0,
                len: 10,
                pitch: p,
                velocity: 1.0,
                expr: crate::NoteExpr::NONE,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            }]
        };
        let peak = |x: &[f32]| x.iter().fold(0f32, |m, y| m.max(y.abs()));
        let mut map = vec![Pad::default(); 128];
        map[60] = Pad::of(drums::Kind::Kick);
        // note 60 plays a kick; the General MIDI kick note plays nothing
        let kick60 = render(&mut Instrument::drums(ev(60), 0.0, 0.0, 1.0).with_pads(&map), 4096);
        let kick36 = render(&mut Instrument::drums(ev(36), 0.0, 0.0, 1.0), 4096);
        assert_eq!(kick60, kick36, "the same sound on another note");
        assert_eq!(peak(&render(&mut Instrument::drums(ev(36), 0.0, 0.0, 1.0).with_pads(&map), 4096)), 0.0);
        // pads change live: mapped, quieter, then unmapped
        let mut i = Instrument::drums(ev(50), 0.0, 0.0, 1.0).with_pads(&map);
        assert!(i.set_param(51, 0, drums::Kind::Snare.index() as f32) && i.set_param(51, 1, -6.0));
        assert!(peak(&render(&mut i, 4096)) > 0.1);
        let mut i = Instrument::drums(ev(36), 0.0, 0.0, 1.0);
        assert!(i.set_param(37, 0, -1.0));
        assert_eq!(peak(&render(&mut i, 4096)), 0.0);
        assert!(!i.set_param(37, 9, 0.0) && !i.set_param(200, 0, 0.0));
    }

    #[test]
    fn note_ranges_are_rolled_every_play_and_pan_moves_the_sound() {
        // the same kick eight times with a wide velocity range: the hits differ
        let wide = crate::NoteExpr { vel_range: 0.5, ..crate::NoteExpr::NONE };
        let ev: Vec<NoteEvent> = (0..8)
            .map(|k| NoteEvent {
                at: k * 4800,
                len: 10,
                pitch: 36,
                velocity: 0.5,
                expr: wide,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            })
            .collect();
        let mut i = Instrument::drums(ev, 0.0, 0.0, 1.0);
        let v = render(&mut i, 8 * 4800);
        let peaks: Vec<f32> =
            (0..8).map(|k| v[k * 4800..k * 4800 + 2400].iter().fold(0f32, |m, x| m.max(x.abs()))).collect();
        let (lo, hi) = peaks.iter().fold((f32::MAX, 0f32), |(a, b), p| (a.min(*p), b.max(*p)));
        assert!(hi > lo * 1.2, "{peaks:?}");
        // a fresh render rolls the same way
        let ev2: Vec<NoteEvent> = (0..8)
            .map(|k| NoteEvent {
                at: k * 4800,
                len: 10,
                pitch: 36,
                velocity: 0.5,
                expr: wide,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            })
            .collect();
        assert_eq!(render(&mut Instrument::drums(ev2, 0.0, 0.0, 1.0), 8 * 4800), v);
        // hard left: the right side is silent
        let left = crate::NoteExpr { pan: -1.0, ..crate::NoteExpr::NONE };
        let mut i = Instrument::drums(
            vec![NoteEvent {
                at: 0,
                len: 10,
                pitch: 36,
                velocity: 1.0,
                expr: left,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            }],
            0.0,
            0.0,
            1.0,
        );
        let mut b = Buf { l: vec![0.0; 2048], r: vec![0.0; 2048] };
        i.process(&mut b, 0, 2048, Some(0), 48_000.0, &Transport::default());
        let peak = |x: &[f32]| x.iter().fold(0f32, |m, y| m.max(y.abs()));
        assert!(peak(&b.l) > 0.3 && peak(&b.r) < 1e-4, "{} {}", peak(&b.l), peak(&b.r));
        // the roll stays inside the range
        for n in 0..200 {
            let r = crate::NoteExpr { vel_range: 0.2, pan_range: 0.3, gain_range: 6.0, ..crate::NoteExpr::NONE }
                .roll(0.5, n, 60);
            assert!((0.3..=0.7).contains(&r.velocity) && r.pan.abs() <= 0.3);
            assert!((0.5..=2.0).contains(&r.gain));
        }
    }
}
