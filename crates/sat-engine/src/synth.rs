//! A small built-in polyphonic synth, so the engine can make sound before
//! the instrument grid exists. Deterministic: same events, same samples.

use core::f32::consts::TAU;

/// A note to play, already placed on the timeline in samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteEvent {
    /// Timeline sample where it starts.
    pub at: i64,
    /// Length in samples.
    pub len: i64,
    /// MIDI pitch.
    pub pitch: u8,
    /// Velocity 0–1.
    pub velocity: f32,
    /// Pan and gain, and the ranges rolled each time it plays.
    pub expr: NoteExpr,
    /// 0 for a note to play; `n` for a note of the `n`th control lane,
    /// which a patch reads as CV instead.
    pub lane: u16,
    /// Which of the track's note sources played it, for layers
    /// that listen to some sources only; see [`crate::ANY_FEED`].
    pub feed: u16,
    /// For a live source's note: the settings of the track's live knobs at
    /// which it plays, one bit each (see [`crate::LiveKnob`]); 0 plays always.
    pub live: crate::Live,
    /// Which live knobs those are (see [`crate::LiveKnob::set`]).
    pub set: u16,
    /// How it moves while it sounds: its curves in the instrument's list
    /// (see [`crate::Instrument::with_curves`]), counted from 1; 0 for none.
    pub curves: u32,
    /// How many samples into those curves it starts.
    pub into: i64,
}

impl NoteEvent {
    /// A plain note.
    pub fn new(at: i64, len: i64, pitch: u8, velocity: f32) -> NoteEvent {
        NoteEvent {
            at,
            len,
            pitch,
            velocity,
            expr: NoteExpr::NONE,
            lane: 0,
            feed: 0,
            live: Default::default(),
            set: 0,
            curves: 0,
            into: 0,
        }
    }
}

/// A note's pan and gain, and the random ranges around its velocity, pan
/// and gain: each time the note starts, a value is picked anywhere in
/// value ± range.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NoteExpr {
    /// Pan offset, −1 to 1.
    pub pan: f32,
    /// Gain offset in dB.
    pub gain_db: f32,
    /// Velocity ± this much.
    pub vel_range: f32,
    /// Pan ± this much.
    pub pan_range: f32,
    /// Gain ± this many dB.
    pub gain_range: f32,
}

/// One play of a note: velocity, pan and linear gain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rolled {
    /// Velocity, 0–1.
    pub velocity: f32,
    /// Pan offset, −1 to 1.
    pub pan: f32,
    /// Linear gain.
    pub gain: f32,
}

impl NoteExpr {
    /// No expression, no randomness.
    pub const NONE: NoteExpr = NoteExpr { pan: 0.0, gain_db: 0.0, vel_range: 0.0, pan_range: 0.0, gain_range: 0.0 };

    /// Picks this play's values; `n` is a counter that moves on with every
    /// note started (so each play differs, and a fresh render repeats).
    pub fn roll(&self, velocity: f32, n: u64, pitch: u8) -> Rolled {
        let mut h = n.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ ((pitch as u64) << 48);
        let mut next = || {
            h = h.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = h;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            ((z >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
        };
        let (a, b, c) = (next(), next(), next());
        let velocity = if self.vel_range > 0.0 { velocity + a * self.vel_range } else { velocity };
        let pan = if self.pan_range > 0.0 { self.pan + b * self.pan_range } else { self.pan };
        let db = if self.gain_range > 0.0 { self.gain_db + c * self.gain_range } else { self.gain_db };
        Rolled {
            velocity: velocity.clamp(1.0 / 127.0, 1.0),
            pan: pan.clamp(-1.0, 1.0),
            gain: if db == 0.0 { 1.0 } else { 10f32.powf(db / 20.0) },
        }
    }
}

/// A seed for a module's own noise: `n` counts on from small numbers, and the
/// noise source gives much the same first values for seeds close together,
/// so they are scrambled (splitmix64).
pub(crate) fn dice(n: u64, module: usize) -> u32 {
    let mut z = n.wrapping_mul(64).wrapping_add(module as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z >> 32) as u32 ^ z as u32
}

/// Oscillator shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wave {
    /// Sine.
    Sine,
    /// Naive saw.
    Saw,
}

/// Synth parameters reachable by commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SynthParam {
    /// Output level, linear.
    Level,
    /// Attack time in seconds.
    Attack,
    /// Release time in seconds.
    Release,
    /// 0 = sine, 1 = saw.
    Wave,
}

const VOICES: usize = 16;

#[derive(Debug, Clone, Copy, Default)]
struct Voice {
    active: bool,
    phase: f32,
    inc: f32,
    /// Samples until release starts; negative once releasing.
    remaining: i64,
    env: f32,
    vel: f32,
    age: u64,
    pitch: u8,
}

/// The synth node.
#[derive(Debug, Clone)]
pub struct Synth {
    seq: crate::sequencer::Sequencer,
    voices: [Voice; VOICES],
    clock: u64,
    level: f32,
    attack_s: f32,
    release_s: f32,
    wave: Wave,
}

fn release(voices: &mut [Voice; VOICES]) {
    for v in voices.iter_mut().filter(|v| v.active && v.remaining >= 0) {
        v.remaining = -1;
    }
}

fn start(voices: &mut [Voice; VOICES], clock: &mut u64, e: &NoteEvent, sr: f64) {
    *clock += 1;
    let slot = match voices.iter().position(|v| !v.active) {
        Some(i) => i,
        None => (0..VOICES).min_by_key(|&i| voices[i].age).unwrap_or(0),
    };
    voices[slot] = Voice {
        active: true,
        phase: 0.0,
        inc: pitch_to_hz(e.pitch) / sr as f32,
        remaining: e.len.max(1),
        env: 0.0,
        vel: {
            let r = e.expr.roll(e.velocity, *clock, e.pitch);
            r.velocity * r.gain
        },
        age: *clock,
        pitch: e.pitch,
    };
}

fn pitch_to_hz(p: u8) -> f32 {
    440.0 * 2f32.powf((p as f32 - 69.0) / 12.0)
}

impl Synth {
    /// A synth that plays `events` (sorted here by start).
    pub fn new(events: Vec<NoteEvent>, wave: Wave, level: f32) -> Synth {
        Synth {
            seq: crate::sequencer::Sequencer::new(events),
            voices: [Voice::default(); VOICES],
            clock: 0,
            level,
            attack_s: 0.002,
            release_s: 0.05,
            wave,
        }
    }

    /// The same synth with session clips it can launch.
    pub fn with_clips(mut self, clips: Vec<crate::SessionClip>) -> Synth {
        self.seq.set_clips(clips);
        self
    }

    pub(crate) fn seq_mut(&mut self) -> &mut crate::sequencer::Sequencer {
        &mut self.seq
    }

    /// Sets a parameter directly (off the audio thread, before the synth runs).
    pub fn set_param(&mut self, p: SynthParam, v: f32) {
        match p {
            SynthParam::Level => self.level = v,
            SynthParam::Attack => self.attack_s = v.max(0.0),
            SynthParam::Release => self.release_s = v.max(0.0),
            SynthParam::Wave => self.wave = if v >= 0.5 { Wave::Saw } else { Wave::Sine },
        }
    }

    pub(crate) fn adopt(&mut self, old: &Synth) {
        self.voices = old.voices;
        self.clock = old.clock;
        self.seq.adopt(&old.seq);
    }

    /// Starts (`on`) or releases a note played live, held until released.
    pub(crate) fn live(&mut self, pitch: u8, velocity: f32, on: bool, sr: f64) {
        if on {
            let e = NoteEvent {
                at: 0,
                len: crate::LIVE_HOLD,
                pitch,
                velocity,
                expr: NoteExpr::NONE,
                lane: 0,
                feed: crate::ANY_FEED,
                live: Default::default(),
                set: 0,
                curves: 0,
                into: 0,
            };
            start(&mut self.voices, &mut self.clock, &e, sr);
        } else {
            for v in
                self.voices.iter_mut().filter(|v| v.active && v.pitch == pitch && v.remaining > crate::LIVE_HOLD / 2)
            {
                v.remaining = -1;
            }
        }
    }

    pub(crate) fn release_all(&mut self) {
        for v in &mut self.voices {
            if v.active && v.remaining >= 0 {
                v.remaining = -1;
            }
        }
        self.seq.invalidate();
    }

    pub(crate) fn process(&mut self, out: &mut crate::Buf, off: usize, len: usize, pos: Option<i64>, sr: f64) {
        if self.seq.begin(pos, len) {
            // a jump: cut what was playing
            self.release_all();
        }
        let att = 1.0 / (self.attack_s * sr as f32).max(1.0);
        let rel = 1.0 / (self.release_s * sr as f32).max(1.0);
        for k in 0..len {
            if let Some(t0) = pos {
                let t = t0 + k as i64;
                let (voices, clock) = (&mut self.voices, &mut self.clock);
                self.seq.step(t, |c| match c {
                    crate::sequencer::Cue::Cut => release(voices),
                    crate::sequencer::Cue::Start(e) if e.lane == 0 => start(voices, clock, e, sr),
                    crate::sequencer::Cue::Start(_) => {}
                });
            }
            let mut s = 0.0;
            for v in self.voices.iter_mut().filter(|v| v.active) {
                if v.remaining >= 0 {
                    v.env = (v.env + att).min(1.0);
                    v.remaining -= 1;
                } else {
                    v.env -= rel;
                    if v.env <= 0.0 {
                        v.active = false;
                        continue;
                    }
                }
                let osc = match self.wave {
                    Wave::Sine => (v.phase * TAU).sin(),
                    Wave::Saw => 2.0 * v.phase - 1.0,
                };
                v.phase += v.inc;
                if v.phase >= 1.0 {
                    v.phase -= 1.0;
                }
                s += osc * v.env * v.vel;
            }
            let i = off + k;
            out.l[i] += s * self.level;
            out.r[i] += s * self.level;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::dice;

    #[test]
    fn the_first_value_of_every_note_and_module_is_anywhere() {
        // one module note after note, and modules side by side
        let first = |n, m| sat_dsp::Noise::new(dice(n, m)).sample();
        for v in [(1..201).map(|n| first(n, 2)).collect::<Vec<f32>>(), (0..200).map(|m| first(0, m)).collect()] {
            let mean = v.iter().sum::<f32>() / v.len() as f32;
            assert!(mean.abs() < 0.2, "{mean}");
            for quarter in [-1.0, -0.5, 0.0, 0.5] {
                let n = v.iter().filter(|x| (quarter..quarter + 0.5).contains(*x)).count();
                assert!((25..75).contains(&n), "{n} from {quarter}");
            }
        }
    }
}
