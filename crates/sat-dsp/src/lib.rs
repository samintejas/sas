//! Signal building blocks for sat's built-in modules: band-limited
//! oscillators, a state-variable filter, envelopes, noise and drum voices.
//!
//! Everything here is plain state plus a per-sample `next`/`process` call:
//! no allocation, no locks, deterministic for the same inputs.

#![warn(missing_docs)]

pub mod amp;
pub mod bass808;
pub mod color;
pub mod convolve;
pub mod drums;
pub mod fft;
pub mod fx;
pub mod granular;
pub mod guitar;
pub mod loudness;
pub mod osc;
pub mod peq;
pub mod pitch;
pub mod scale;
pub mod spaces;
pub mod stretch;
pub mod sync;
pub mod tape;
pub mod transcribe;

use core::f32::consts::{PI, TAU};

/// The frequency of a (fractional) MIDI pitch.
pub fn midi_hz(p: f32) -> f32 {
    440.0 * 2f32.powf((p - 69.0) / 12.0)
}

/// Decibels to linear gain.
pub fn db_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Oscillator shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    /// Sine.
    #[default]
    Sine,
    /// Triangle.
    Triangle,
    /// Band-limited saw.
    Saw,
    /// Band-limited square.
    Square,
}

impl Shape {
    /// The shape for a choice index (0 sine, 1 triangle, 2 saw, 3 square).
    pub fn from_index(v: f32) -> Shape {
        match v.round() as i32 {
            1 => Shape::Triangle,
            2 => Shape::Saw,
            3 => Shape::Square,
            _ => Shape::Sine,
        }
    }
}

impl Shape {
    /// The shape at `phase` (0–1) as drawn, not band-limited; `pw` is a
    /// square's pulse width (0–1), kept free of offset.
    pub fn at(self, phase: f32, pw: f32) -> f32 {
        match self {
            Shape::Sine => (phase * TAU).sin(),
            Shape::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
            Shape::Saw => 2.0 * phase - 1.0,
            Shape::Square => (if phase < pw { 1.0 } else { -1.0 }) + (1.0 - 2.0 * pw),
        }
    }

    /// The shape at `phase`, band-limited for `inc` cycles per sample.
    pub fn smooth(self, phase: f32, inc: f32, pw: f32) -> f32 {
        let y = self.at(phase, pw);
        match self {
            Shape::Saw => y - blep(phase, inc),
            Shape::Square => y + blep(phase, inc) - blep((phase + (1.0 - pw)).rem_euclid(1.0), inc),
            _ => y,
        }
    }
}

/// PolyBLEP residual for a discontinuity at phase 0, `dt` = phase increment.
fn blep(t: f32, dt: f32) -> f32 {
    if dt <= 0.0 {
        0.0
    } else if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// A phase-accumulating oscillator.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Osc {
    /// Phase, 0–1.
    pub phase: f32,
}

impl Osc {
    /// The next sample of `shape` at `inc` cycles per sample (`hz / sr`),
    /// with `pm` added to the phase (phase modulation, in cycles).
    pub fn next(&mut self, shape: Shape, inc: f32, pm: f32) -> f32 {
        self.next_pw(shape, inc, pm, 0.5)
    }

    /// [`Osc::next`] with a square's pulse width `pw` (0–1).
    pub fn next_pw(&mut self, shape: Shape, inc: f32, pm: f32, pw: f32) -> f32 {
        let inc = inc.clamp(0.0, 0.49);
        let y = shape.smooth((self.phase + pm).rem_euclid(1.0), inc, pw);
        self.phase += inc;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        y
    }
}

/// Filter modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Low-pass.
    #[default]
    LowPass,
    /// Band-pass.
    BandPass,
    /// High-pass.
    HighPass,
}

impl Mode {
    /// The mode for a choice index (0 lp, 1 bp, 2 hp).
    pub fn from_index(v: f32) -> Mode {
        match v.round() as i32 {
            1 => Mode::BandPass,
            2 => Mode::HighPass,
            _ => Mode::LowPass,
        }
    }
}

/// A trapezoidal state-variable filter (Simper / Zavalishin), stable under
/// fast modulation.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
}

/// Values too small to matter become zero. A filter fed silence would
/// otherwise ring down into numbers so small (denormals) that computing
/// with them takes many times longer.
pub(crate) fn flush(x: f32) -> f32 {
    if x.abs() < 1e-20 { 0.0 } else { x }
}

/// `tan(x)` for `0 <= x < 1.42` (a filter's warped cutoff), by a 7/6 Padé
/// approximant: within a few parts in a billion, and much cheaper.
pub fn fast_tan(x: f32) -> f32 {
    let x2 = x * x;
    x * (135135.0 - x2 * (17325.0 - x2 * (378.0 - x2))) / (135135.0 - x2 * (62370.0 - x2 * (3150.0 - 28.0 * x2)))
}

impl Svf {
    /// The coefficient [`Svf::process_g`] takes for cutoff `hz`, worked out
    /// with [`fast_tan`].
    pub fn g(hz: f32, sr: f32) -> f32 {
        fast_tan(PI * hz.clamp(10.0, sr * 0.45) / sr)
    }

    /// Filters one sample with cutoff `hz` and resonance `res` (0–1).
    pub fn process(&mut self, x: f32, hz: f32, res: f32, sr: f32, mode: Mode) -> f32 {
        self.process_g(x, Svf::exact_g(hz, sr), res, mode)
    }

    /// The coefficient [`Svf::process`] works out for every sample: with a
    /// cutoff that stands still, work it out once and use
    /// [`Svf::process_g`].
    pub(crate) fn exact_g(hz: f32, sr: f32) -> f32 {
        (PI * hz.clamp(10.0, sr * 0.45) / sr).tan()
    }

    /// [`Svf::process`] with the cutoff given as its coefficient (see [`Svf::g`]).
    #[inline]
    pub fn process_g(&mut self, x: f32, g: f32, res: f32, mode: Mode) -> f32 {
        let k = 2.0 - 1.98 * res.clamp(0.0, 1.0);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = flush(2.0 * v1 - self.ic1);
        self.ic2 = flush(2.0 * v2 - self.ic2);
        if !self.ic1.is_finite() || !self.ic2.is_finite() {
            *self = Svf::default();
            return 0.0;
        }
        match mode {
            Mode::LowPass => v2,
            Mode::BandPass => v1,
            Mode::HighPass => x - k * v1 - v2,
        }
    }
}

/// Envelope stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stage {
    /// Silent, finished.
    #[default]
    Idle,
    /// Rising.
    Attack,
    /// Falling to sustain.
    Decay,
    /// Holding.
    Sustain,
    /// Falling to zero.
    Release,
}

/// An ADSR envelope: linear attack, exponential decay and release.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Adsr {
    /// Current stage.
    pub stage: Stage,
    /// Current level, 0–1.
    pub level: f32,
    gate: bool,
}

/// Times and level for [`Adsr::next`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdsrParams {
    /// Attack, seconds.
    pub a: f32,
    /// Decay, seconds.
    pub d: f32,
    /// Sustain level, 0–1.
    pub s: f32,
    /// Release, seconds.
    pub r: f32,
    /// Start over at the sustain level while the gate holds.
    pub looped: bool,
}

fn coef(seconds: f32, sr: f32) -> f32 {
    // time to fall to about -60 dB
    (-6.9 / (seconds.max(0.0005) * sr)).exp()
}

impl Adsr {
    /// Advances one sample with `gate` held or not; rising edges retrigger.
    pub fn next(&mut self, gate: bool, p: &AdsrParams, sr: f32) -> f32 {
        if gate && !self.gate {
            self.stage = Stage::Attack;
        } else if !gate && self.gate && self.stage != Stage::Idle {
            self.stage = Stage::Release;
        }
        self.gate = gate;
        let s = p.s.clamp(0.0, 1.0);
        match self.stage {
            Stage::Idle => self.level = 0.0,
            Stage::Attack => {
                self.level += 1.0 / (p.a.max(0.0005) * sr);
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                let c = coef(p.d, sr);
                self.level = s + (self.level - s) * c;
                if (self.level - s).abs() < 1e-4 {
                    self.level = s;
                    // (with nowhere to fall it would never stop starting)
                    self.stage = if p.looped && s < 1.0 { Stage::Attack } else { Stage::Sustain };
                }
            }
            Stage::Sustain => self.level = s,
            Stage::Release => {
                self.level *= coef(p.r, sr);
                if self.level < 1e-4 {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }

    /// Finished (idle with the gate off).
    pub fn done(&self) -> bool {
        self.stage == Stage::Idle && !self.gate
    }
}

/// A small deterministic noise source (xorshift32).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    state: u32,
}

impl Default for Noise {
    fn default() -> Self {
        Noise { state: 0x9e37_79b9 }
    }
}

impl Noise {
    /// A source seeded with `seed` (0 is replaced).
    pub fn new(seed: u32) -> Noise {
        Noise { state: if seed == 0 { 0x9e37_79b9 } else { seed } }
    }

    /// White noise in -1–1.
    pub fn sample(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        (x >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

/// White noise turned pink or brown, keeping about the same loudness.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NoiseColor {
    s: [f32; 3],
}

impl NoiseColor {
    /// `white` in `color` (0 white, 1 pink, 2 brown).
    pub fn next(&mut self, white: f32, color: f32, sr: f32) -> f32 {
        match color.round() as i32 {
            1 => {
                // three one-poles spaced along the slope (Paul Kellet's)
                self.s[0] = 0.99765 * self.s[0] + white * 0.099_046;
                self.s[1] = 0.963 * self.s[1] + white * 0.296_516_4;
                self.s[2] = 0.57 * self.s[2] + white * 1.052_691_3;
                (self.s[0] + self.s[1] + self.s[2] + white * 0.1848) * 0.25
            }
            2 => {
                let c = (-TAU * 20.0 / sr).exp();
                self.s[0] = c * self.s[0] + (1.0 - c * c).sqrt() * white;
                self.s[0]
            }
            _ => white,
        }
    }
}

/// Equal-power pan gains (left, right) for `pan` in -1–1, unity at centre.
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * core::f32::consts::FRAC_PI_4;
    (a.cos() * core::f32::consts::SQRT_2, a.sin() * core::f32::consts::SQRT_2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_fed_silence_comes_to_rest() {
        for mode in [Mode::LowPass, Mode::BandPass, Mode::HighPass] {
            let mut f = Svf::default();
            f.process(1.0, 60.0, 0.1, 48_000.0, mode);
            for _ in 0..48_000 {
                f.process(0.0, 60.0, 0.1, 48_000.0, mode);
            }
            assert_eq!(f, Svf::default());
        }
    }

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt()
    }

    #[test]
    fn oscillators_stay_bounded_and_hit_their_pitch() {
        let sr = 48_000.0;
        for shape in [Shape::Sine, Shape::Triangle, Shape::Saw, Shape::Square] {
            let mut o = Osc::default();
            let v: Vec<f32> = (0..4800).map(|_| o.next(shape, 440.0 / sr, 0.0)).collect();
            assert!(v.iter().all(|x| x.abs() <= 1.2), "{shape:?}");
            // count rising zero crossings over 0.1 s: 44 cycles
            let ups = v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            assert!((43..=45).contains(&ups), "{shape:?} {ups}");
        }
        assert!((midi_hz(69.0) - 440.0).abs() < 1e-3);
        assert!((midi_hz(81.0) - 880.0).abs() < 1e-2);
    }

    #[test]
    fn the_filter_passes_lows_and_cuts_highs() {
        let sr = 48_000.0;
        let tone = |hz: f32, mode: Mode| {
            let (mut o, mut f) = (Osc::default(), Svf::default());
            let v: Vec<f32> =
                (0..9600).map(|_| f.process(o.next(Shape::Sine, hz / sr, 0.0), 1000.0, 0.0, sr, mode)).collect();
            rms(&v[4800..])
        };
        assert!(tone(100.0, Mode::LowPass) > 0.6);
        assert!(tone(8000.0, Mode::LowPass) < 0.05);
        assert!(tone(8000.0, Mode::HighPass) > 0.6);
        assert!(tone(100.0, Mode::HighPass) < 0.05);
        assert!(tone(1000.0, Mode::BandPass) > tone(8000.0, Mode::BandPass) * 4.0);
    }

    #[test]
    fn envelopes_run_their_stages() {
        let sr = 1000.0;
        let p = AdsrParams { a: 0.01, d: 0.05, s: 0.5, r: 0.05, looped: false };
        let mut e = Adsr::default();
        let up: Vec<f32> = (0..10).map(|_| e.next(true, &p, sr)).collect();
        assert!((up[9] - 1.0).abs() < 1e-6);
        for _ in 0..200 {
            e.next(true, &p, sr);
        }
        assert_eq!(e.stage, Stage::Sustain);
        assert!((e.level - 0.5).abs() < 1e-3);
        for _ in 0..200 {
            e.next(false, &p, sr);
        }
        assert!(e.done());
    }

    #[test]
    fn coloured_noise_loses_its_highs_but_not_its_level() {
        let run = |color: f32| {
            let (mut n, mut c) = (Noise::new(5), NoiseColor::default());
            (0..96_000).map(|_| c.next(n.sample(), color, 48_000.0)).collect::<Vec<f32>>()
        };
        // how much changes from one sample to the next, against the level
        let rough = |v: &[f32]| rms(&v.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>()) / rms(v);
        let (w, p, b) = (run(0.0), run(1.0), run(2.0));
        assert!(rough(&w) > rough(&p) * 1.5 && rough(&p) > rough(&b) * 3.0);
        for v in [&p, &b] {
            assert!((rms(v) / rms(&w)).log2().abs() < 1.0, "{} {}", rms(v), rms(&w));
        }
    }

    #[test]
    fn noise_is_deterministic_and_centred() {
        let (mut a, mut b) = (Noise::new(7), Noise::new(7));
        let v: Vec<f32> = (0..10_000).map(|_| a.sample()).collect();
        assert!(v.iter().zip((0..10_000).map(|_| b.sample())).all(|(x, y)| *x == y));
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        assert!(mean.abs() < 0.05 && v.iter().all(|x| x.abs() <= 1.0));
        let (l, r) = pan_gains(0.0);
        assert!((l - 1.0).abs() < 1e-6 && (r - 1.0).abs() < 1e-6);
        assert!(pan_gains(-1.0).1.abs() < 1e-6);
    }
}
