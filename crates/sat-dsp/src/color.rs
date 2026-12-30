//! Sound colours: a ladder filter, vowels, a band splitter, wave shapes, a
//! drawn curve and a pitch shifter. The per-voice ones keep their memory in
//! a slice they are handed (zeros to start with).

use core::f32::consts::{FRAC_1_SQRT_2, PI, TAU};

use crate::{Svf, db_gain, flush};

/// Numbers a [`ladder`] keeps.
pub const LADDER: usize = 4;

/// One sample of a four-pole ladder filter with a saturating input: cutoff
/// `hz`, resonance `res` (0–1, singing by itself near 1) and `drive` (dB).
/// Modes: 24 dB low pass, 12 dB low pass, band pass, high pass.
pub fn ladder(z: &mut [f32], x: f32, hz: f32, res: f32, drive: f32, mode: usize, sr: f32) -> f32 {
    let g = Svf::g(hz, sr);
    let a = g / (1.0 + g);
    let b = 1.0 - a;
    let k = 4.2 * res.clamp(0.0, 1.0);
    // what the last pole will give, solved without a delay in the loop
    let s = b * (a * (a * (a * z[0] + z[1]) + z[2]) + z[3]);
    let u = (x * db_gain(drive) * (1.0 + 0.5 * k) - k * s) / (1.0 + k * a * a * a * a);
    let u = u.tanh();
    let mut y = [u; 5];
    for i in 0..4 {
        let v = (y[i] - z[i]) * a;
        y[i + 1] = v + z[i];
        z[i] = flush(y[i + 1] + v);
        if !z[i].is_finite() {
            z[..LADDER].fill(0.0);
            return 0.0;
        }
    }
    match mode {
        0 => y[4],
        1 => y[2],
        2 => 4.0 * (y[2] - 2.0 * y[3] + y[4]),
        _ => y[0] - 4.0 * y[1] + 6.0 * y[2] - 4.0 * y[3] + y[4],
    }
}

/// How loud a ladder in `mode` lets `ratio` × its cutoff through (without
/// its saturation).
pub fn ladder_gain(mode: usize, ratio: f32, res: f32) -> f32 {
    let k = 4.2 * res.clamp(0.0, 1.0);
    let mul = |a: (f32, f32), b: (f32, f32)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    let abs = |a: (f32, f32)| a.0.hypot(a.1);
    let p = (1.0, ratio);
    let p2 = mul(p, p);
    let p4 = mul(p2, p2);
    let top = match mode {
        0 => 1.0,
        1 => abs(p2),
        2 => 4.0 * ratio * ratio,
        _ => ratio.powi(4),
    };
    (1.0 + 0.5 * k) * top / abs((p4.0 + k, p4.1)).max(1e-3)
}

/// A two-pole filter's low, band and high outputs, its state in `z`.
fn svf(z: &mut [f32], x: f32, g: f32, k: f32) -> (f32, f32, f32) {
    let a1 = 1.0 / (1.0 + g * (g + k));
    let v3 = x - z[1];
    let v1 = a1 * (z[0] + g * v3);
    let v2 = z[1] + g * v1;
    z[0] = flush(2.0 * v1 - z[0]);
    z[1] = flush(2.0 * v2 - z[1]);
    if !z[0].is_finite() || !z[1].is_finite() {
        z[..2].fill(0.0);
        return (0.0, 0.0, 0.0);
    }
    (v2, v1, x - k * v1 - v2)
}

/// Numbers a [`vowel`] keeps.
pub const VOWEL: usize = 6;
/// The vowels, in the order [`vowel`] passes them.
pub const VOWELS: &[&str] = &["a", "e", "i", "o", "u"];
/// Their first three formants (Hz).
const FORMANTS: [[f32; 3]; 5] = [
    [730.0, 1090.0, 2440.0],
    [530.0, 1840.0, 2480.0],
    [270.0, 2290.0, 3010.0],
    [570.0, 840.0, 2410.0],
    [300.0, 870.0, 2240.0],
];
const FORMANT_GAINS: [f32; 3] = [1.0, 0.6, 0.35];

/// The formants (Hz) `at` 0–1 of the way from "a" to "u", moved by `shift`
/// semitones (a smaller or a larger mouth).
pub fn formants(at: f32, shift: f32) -> [f32; 3] {
    let at = at.clamp(0.0, 1.0) * 4.0;
    let i = (at as usize).min(3);
    let t = at - i as f32;
    let k = (shift / 12.0).exp2();
    core::array::from_fn(|j| FORMANTS[i][j] * (FORMANTS[i + 1][j] / FORMANTS[i][j]).powf(t) * k)
}

/// How narrow the formants are at `sharp` 0–1 (the damping).
fn damping(sharp: f32) -> f32 {
    0.5 * (0.06f32 / 0.5).powf(sharp.clamp(0.0, 1.0))
}

/// One sample sung on a vowel (see [`formants`]).
pub fn vowel(z: &mut [f32], x: f32, at: f32, shift: f32, sharp: f32, sr: f32) -> f32 {
    let k = damping(sharp);
    let f = formants(at, shift);
    (0..3).map(|j| svf(&mut z[2 * j..2 * j + 2], x, Svf::g(f[j], sr), k).1 * k * FORMANT_GAINS[j]).sum::<f32>() * 2.0
}

/// How loud a vowel lets `hz` through.
pub fn vowel_gain(hz: f32, at: f32, shift: f32, sharp: f32) -> f32 {
    let k = damping(sharp);
    let one = |(f, g): (f32, f32)| {
        let r = hz / f;
        2.0 * g * k * r / (1.0 - r * r).hypot(k * r).max(1e-6)
    };
    formants(at, shift).into_iter().zip(FORMANT_GAINS).map(one).fold(0.0, f32::max)
}

/// Numbers a [`split`] keeps.
pub const SPLIT: usize = 6;
/// Numbers a [`bands`] keeps.
pub const BANDS: usize = 2 * SPLIT + 2;
/// The damping of a Butterworth pair of poles.
const FLAT: f32 = 2.0 * FRAC_1_SQRT_2;

/// `x` below and above `hz` (24 dB an octave); together they are as loud
/// as `x` at every frequency.
pub fn split(z: &mut [f32], x: f32, hz: f32, sr: f32) -> (f32, f32) {
    let g = Svf::g(hz, sr);
    let (l, _, h) = svf(&mut z[0..2], x, g, FLAT);
    (svf(&mut z[2..4], l, g, FLAT).0, svf(&mut z[4..6], h, g, FLAT).2)
}

/// `x` in three bands, split at `lo` and `hi` (Hz).
pub fn bands(z: &mut [f32], x: f32, lo: f32, hi: f32, sr: f32) -> [f32; 3] {
    let hi = hi.max(lo);
    let (low, rest) = split(&mut z[0..SPLIT], x, lo, sr);
    let (mid, high) = split(&mut z[SPLIT..2 * SPLIT], rest, hi, sr);
    // the low band turns as the others do at the second split, so the
    // three add up again
    let (_, b, _) = svf(&mut z[2 * SPLIT..], low, Svf::g(hi, sr), FLAT);
    [low - 2.0 * FLAT * b, mid, high]
}

/// What [`shape`] can do.
pub const SHAPES: &[&str] = &["soft", "hard", "fold", "wrap", "sine", "full wave", "half wave", "steps", "octave"];

/// `x` through a wave shape; `amount` 0–1 is how hard. Always in -1–1.
pub fn shape(mode: usize, x: f32, amount: f32) -> f32 {
    let amount = amount.clamp(0.0, 1.0);
    let y = x * (1.0 + 15.0 * amount * amount);
    let c = x.clamp(-1.0, 1.0);
    let out = match mode {
        0 => y.tanh(),
        1 => y,
        // back and forth between -1 and 1
        2 => 1.0 - (((y + 1.0).rem_euclid(4.0)) - 2.0).abs(),
        3 => (y + 1.0).rem_euclid(2.0) - 1.0,
        4 => (0.5 * PI * y).sin(),
        5 => c + (c.abs() - c) * amount,
        6 => c.max(c * (1.0 - amount)),
        7 => {
            let n = (32.0f32 * (1.0f32 / 32.0).powf(amount)).max(1.0);
            (c * n).round() / n
        }
        // up an octave: a sine comes out at twice its pitch
        _ => c + (2.0 * c * c - 1.0 - c) * amount,
    };
    if out.is_finite() { out.clamp(-1.0, 1.0) } else { 0.0 }
}

/// Points of a [`curve`].
pub const POINTS: usize = 8;

/// A curve through `points` (evenly spread, 0–1 high) at `at` 0–1, in
/// straight lines or `smooth`.
pub fn curve(points: &[f32; POINTS], at: f32, smooth: bool) -> f32 {
    let x = at.clamp(0.0, 1.0) * (POINTS - 1) as f32;
    let i = (x as usize).min(POINTS - 2);
    let t = x - i as f32;
    let t = if smooth { t * t * (3.0 - 2.0 * t) } else { t };
    points[i] + (points[i + 1] - points[i]) * t
}

/// Longest grain of a [`PitchShift`], in seconds.
const MAX_GRAIN: f32 = 0.2;

/// Moves the pitch without changing the speed: two taps slide through a
/// short delay, one fading in as the other fades out. Params: semis, cents,
/// grain (s), mix.
#[derive(Debug, Clone)]
pub struct PitchShift {
    buf: [Vec<f32>; 2],
    at: usize,
    phase: f32,
}

impl PitchShift {
    /// A pitch shifter for sample rate `sr`.
    pub fn new(sr: f32) -> PitchShift {
        let n = ((MAX_GRAIN * sr) as usize + 4).next_power_of_two();
        PitchShift { buf: [vec![0.0; n], vec![0.0; n]], at: 0, phase: 0.0 }
    }

    /// Processes a block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], p: &[f32], sr: f32) {
        let ratio = ((p[0] + p[1] / 100.0) / 12.0).exp2();
        let mask = self.buf[0].len() - 1;
        let grain = (p[2].clamp(0.01, MAX_GRAIN) * sr).min((mask - 2) as f32);
        let mix = p[3].clamp(0.0, 1.0);
        for (l, r) in l.iter_mut().zip(r) {
            // the taps drift apart from the input by the ratio
            self.phase = (self.phase + (1.0 - ratio) / grain).rem_euclid(1.0);
            self.at = (self.at + 1) & mask;
            for (x, buf) in [l, r].into_iter().zip(&mut self.buf) {
                buf[self.at] = *x;
                let tap = |ph: f32| {
                    let d = 1.0 + ph * grain;
                    let (i, f) = (d as usize, d.fract());
                    let read = |i: usize| buf[self.at.wrapping_sub(i) & mask];
                    let w = 0.5 - 0.5 * (TAU * ph).cos();
                    (read(i) + (read(i + 1) - read(i)) * f) * w
                };
                let wet = tap(self.phase) + tap((self.phase + 0.5).fract());
                *x += (wet - *x) * mix;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn sine(hz: f32, n: usize) -> Vec<f32> {
        (0..n).map(|k| (TAU * hz * k as f32 / SR).sin()).collect()
    }

    /// The level of the last half of a signal.
    fn level(v: &[f32]) -> f32 {
        let v = &v[v.len() / 2..];
        (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32 * 2.0).sqrt()
    }

    fn db(a: f32) -> f32 {
        20.0 * a.max(1e-6).log10()
    }

    #[test]
    fn a_ladder_filters_as_drawn_and_sings() {
        for mode in 0..4 {
            for hz in [125.0, 1000.0, 4000.0] {
                let mut z = [0.0; LADDER];
                // quiet, so it does not saturate
                let y: Vec<f32> = sine(hz, 9600)
                    .into_iter()
                    .map(|x| ladder(&mut z, 0.001 * x, 1000.0, 0.4, 0.0, mode, SR) * 1000.0)
                    .collect();
                let (got, want) = (db(level(&y)), db(ladder_gain(mode, hz / 1000.0, 0.4)));
                assert!((got - want).abs() < 1.5, "{mode} {hz}: {got} {want}");
            }
        }
        // full resonance rings on by itself, and stays bounded driven hard
        let mut z = [0.0; LADDER];
        let ring: Vec<f32> =
            (0..48_000).map(|k| ladder(&mut z, if k == 0 { 1.0 } else { 0.0 }, 440.0, 1.0, 0.0, 0, SR)).collect();
        assert!(level(&ring) > 0.05, "{}", level(&ring));
        let mut z = [0.0; LADDER];
        assert!(
            sine(100.0, 48_000).into_iter().all(|x| ladder(&mut z, x * 10.0, 18_000.0, 1.0, 24.0, 0, SR).abs() < 4.0)
        );
    }

    #[test]
    fn vowels_let_their_formants_through() {
        for (i, f) in FORMANTS.iter().enumerate() {
            let at = i as f32 / 4.0;
            let gain = |hz: f32| {
                let mut z = [0.0; VOWEL];
                level(&sine(hz, 9600).into_iter().map(|x| vowel(&mut z, x, at, 0.0, 0.8, SR)).collect::<Vec<_>>())
            };
            assert!(gain(f[0]) > 4.0 * gain(8000.0) && gain(f[0]) > 4.0 * gain(60.0), "{i}");
            assert!((formants(at, 12.0)[0] - 2.0 * f[0]).abs() < 1.0);
        }
    }

    #[test]
    fn bands_add_up_to_the_sound() {
        for hz in [50.0, 200.0, 700.0, 2500.0, 9000.0] {
            let (mut z, mut two) = ([0.0; BANDS], [0.0; SPLIT]);
            let x = sine(hz, 19_200);
            let b: Vec<[f32; 3]> = x.iter().map(|x| bands(&mut z, *x, 200.0, 2500.0, SR)).collect();
            let sum: Vec<f32> = b.iter().map(|b| b.iter().sum()).collect();
            assert!((db(level(&sum))).abs() < 0.3, "{hz}: {}", db(level(&sum)));
            let halves: Vec<f32> = x.iter().map(|x| split(&mut two, *x, 700.0, SR)).map(|(l, h)| l + h).collect();
            assert!((db(level(&halves))).abs() < 0.3, "{hz}");
            let one = |j: usize| level(&b.iter().map(|b| b[j]).collect::<Vec<_>>());
            if hz == 50.0 {
                assert!(one(0) > 0.95 && one(1) < 0.02 && one(2) < 0.001);
            }
            if hz == 9000.0 {
                assert!(one(2) > 0.95 && one(1) < 0.02 && one(0) < 0.001);
            }
        }
    }

    #[test]
    fn shapes_stay_in_bounds_and_leave_small_sounds_alone_at_rest() {
        for mode in 0..SHAPES.len() {
            for a in [0.0, 0.3, 1.0] {
                for k in -400..=400 {
                    let y = shape(mode, k as f32 / 100.0, a);
                    assert!((-1.0..=1.0).contains(&y), "{mode} {a} {k}: {y}");
                }
            }
            assert_eq!(shape(mode, f32::NAN, 0.5).abs().min(1.0), shape(mode, f32::NAN, 0.5).abs());
        }
        for mode in [0, 1, 2, 3, 5, 6, 8] {
            assert!((shape(mode, 0.1, 0.0) - 0.1).abs() < 0.001, "{mode}");
        }
        assert_eq!(shape(5, -0.5, 1.0), 0.5);
        assert_eq!(shape(6, -0.5, 1.0), 0.0);
        assert!((shape(2, 1.5 / 16.0 * 1.0, 1.0) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_curve_goes_through_its_points() {
        let p = [0.0, 0.5, 1.0, 0.2, 0.2, 0.9, 0.1, 0.3];
        for smooth in [false, true] {
            for (i, y) in p.iter().enumerate() {
                assert!((curve(&p, i as f32 / 7.0, smooth) - y).abs() < 1e-3);
            }
            assert!((curve(&p, 0.5 / 7.0, smooth) - 0.25).abs() < 1e-3);
        }
    }

    #[test]
    fn a_pitch_shifter_moves_the_pitch() {
        for (semis, want) in [(12.0, 880.0), (-12.0, 220.0), (7.0, 659.3), (0.0, 440.0)] {
            let mut s = PitchShift::new(SR);
            let mut l = sine(440.0, 48_000);
            let mut r = l.clone();
            for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                s.process(l, r, &[semis, 0.0, 0.06, 1.0], SR);
            }
            let up = l[4800..].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32 / 0.9;
            assert!((up / want - 1.0).abs() < 0.05, "{semis}: {up}");
            assert!(level(&l) > 0.5 && l == r);
        }
    }
}
