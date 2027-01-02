//! A worn tape machine: its speed wanders, it saturates, loses its highs,
//! hisses and drops out.

use core::f32::consts::TAU;

use crate::fx::Biquad;
use crate::{Noise, db_gain, flush};

/// The most the slow wander (wow) and the fast one (flutter) hold the sound
/// back, in seconds: about a fifth and a tenth of a semitone.
const WOW: f32 = 0.0025;
const FLUTTER: f32 = 0.000_12;
/// How fast they go, in Hz.
const WOW_HZ: f64 = 0.55;
const FLUTTER_HZ: f64 = 7.3;
/// The level (dB) the hiss knob reads as none.
const NO_HISS: f32 = -60.0;

/// How much of 20 Hz to 20 kHz a tape worn by `wear` (0–1) still plays: its
/// highest frequency.
pub fn highest(wear: f32) -> f32 {
    20_000.0 * 0.1f32.powf(wear.clamp(0.0, 1.0))
}

/// Where the tape is, -1–1, `t` wows from its start: two swings that meet
/// again only after 330 of the first.
pub fn wander(t: f64) -> f32 {
    let swing = |t: f64| (TAU * t.fract() as f32).sin();
    0.65 * swing(t) + 0.35 * swing(t * 203.0 / 330.0)
}

/// What the tape makes of a level `x` recorded `gain` times as loud.
pub fn saturate(x: f32, gain: f32) -> f32 {
    (x * gain).tanh() / gain.sqrt()
}

/// A tape machine. Params: drive (dB), wow, flutter, wear, dropouts, hiss
/// (dB), level (dB).
#[derive(Debug, Clone)]
pub struct Tape {
    buf: [Vec<f32>; 2],
    pos: usize,
    /// Where the two wanders are, in seconds (after ten minutes
    /// both are where they began).
    secs: f64,
    /// How far they reach, in samples, gliding.
    reach: [f32; 2],
    /// The flutter's own unsteadiness.
    jitter: [f32; 2],
    before: [Biquad; 2],
    after: [Biquad; 2],
    lows: [Biquad; 2],
    highs: [[Biquad; 2]; 2],
    noise: Noise,
    hiss: [f32; 2],
    /// Samples until the next dropout or its end, whether it is in one, how
    /// loud that leaves it and how loud it is.
    wait: f32,
    dropped: bool,
    to: f32,
    gain: f32,
}

impl Tape {
    /// A tape machine for sample rate `sr`.
    pub fn new(sr: f32) -> Tape {
        let n = (2.0 * (WOW + 2.0 * FLUTTER) * sr) as usize + 8;
        Tape {
            buf: [vec![0.0; n], vec![0.0; n]],
            pos: 0,
            secs: 0.0,
            reach: [0.0; 2],
            jitter: [0.0; 2],
            before: Default::default(),
            after: Default::default(),
            lows: Default::default(),
            highs: Default::default(),
            noise: Noise::new(0x7a9e),
            hiss: [0.0; 2],
            wait: 0.0,
            dropped: false,
            to: 1.0,
            gain: 1.0,
        }
    }

    /// Processes a block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], p: &[f32], sr: f32) {
        let amount = |i: usize| p[i].clamp(0.0, 1.0);
        let (drive, wear, drops, level) = (db_gain(p[0]), amount(3), amount(4), db_gain(p[6]));
        let reach = [amount(1) * WOW * sr, amount(2) * FLUTTER * sr];
        let hiss = if p[5] <= NO_HISS { 0.0 } else { db_gain(p[5]) };
        let top = highest(wear).min(0.45 * sr);
        for ch in 0..2 {
            // highs are recorded louder, so they saturate first
            self.before[ch].high_shelf(4000.0, 5.0, sr);
            self.after[ch].high_shelf(4000.0, -5.0, sr);
            self.lows[ch].peak(90.0, 1.0 + 2.5 * wear, 0.8, sr);
            self.highs[ch].iter_mut().for_each(|f| f.low_pass(top, sr));
        }
        let n = self.buf[0].len();
        let glide = 1.0 - (-1.0 / (0.03 * sr)).exp();
        let fade = 1.0 - (-1.0 / (0.012 * sr)).exp();
        for (l, r) in l.iter_mut().zip(r) {
            self.secs += 1.0 / sr as f64;
            if self.secs >= 600.0 {
                self.secs -= 600.0;
            }
            for (x, to) in self.reach.iter_mut().zip(reach) {
                *x += (to - *x) * glide;
            }
            self.jitter[0] += (self.noise.sample() - self.jitter[0]) * 0.002;
            self.jitter[1] += (self.jitter[0] - self.jitter[1]) * 0.002;
            let slow = wander(self.secs * WOW_HZ);
            let fast = ((self.secs * FLUTTER_HZ).fract() as f32 * TAU).sin() + 16.0 * self.jitter[1];
            // never ahead of the sound, and not behind it when still
            let back = self.reach[0] * (1.0 + slow) + self.reach[1] * (1.0 + fast.clamp(-1.0, 1.0));
            let back = back.clamp(0.0, (n - 4) as f32);
            let (k, t) = (back as usize, back.fract());

            if drops > 0.0 || self.dropped {
                self.wait -= 1.0;
                if self.wait <= 0.0 {
                    self.dropped = !self.dropped && drops > 0.0;
                    let dice = self.noise.sample() * 0.5 + 0.5;
                    (self.wait, self.to) = if self.dropped {
                        ((0.02 + 0.12 * dice) * sr, 1.0 - drops * (0.4 + 0.5 * dice))
                    } else {
                        ((0.15 + 2.5 * dice * dice) / (0.25 + drops) * sr, 1.0)
                    };
                }
            }
            self.gain += (self.to - self.gain) * fade;

            for (ch, x) in [l, r].into_iter().enumerate() {
                let loud = self.before[ch].process(*x);
                self.buf[ch][self.pos] = flush(self.after[ch].process(saturate(loud, drive)));
                let b = &self.buf[ch];
                // (nothing comes after the newest)
                let at = |d: usize| b[(self.pos + n - d) % n];
                let (y0, y1, y2, y3) = (at(k.saturating_sub(1)), at(k), at(k + 1), at(k + 2));
                let c1 = 0.5 * (y2 - y0);
                let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
                let y = ((c3 * t + c2) * t + c1) * t + y1;
                let white = self.noise.sample();
                self.hiss[ch] += (white - self.hiss[ch]) * 0.15;
                let y = y * self.gain + (white - self.hiss[ch]) * hiss;
                let y = self.highs[ch].iter_mut().fold(self.lows[ch].process(y), |y, f| f.process(y));
                *x = flush(y) * level;
            }
            self.pos = (self.pos + 1) % n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;
    /// Nothing on.
    const CLEAN: [f32; 7] = [0.0, 0.0, 0.0, 0.0, 0.0, -60.0, 0.0];

    fn run(p: [f32; 7], x: &[f32]) -> Vec<f32> {
        let (mut l, mut r) = (x.to_vec(), x.to_vec());
        let mut t = Tape::new(SR);
        for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            t.process(l, r, &p, SR);
        }
        assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() < 4.0));
        l
    }

    fn tone(hz: f32, level: f32) -> Vec<f32> {
        (0..96_000).map(|i| level * (TAU * hz * i as f32 / SR).sin()).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// The shortest and longest time between two rises through zero, as a
    /// ratio of the first to the second.
    fn steadiness(y: &[f32]) -> f32 {
        let up: Vec<f32> = (1..y.len())
            .filter(|&i| y[i - 1] < 0.0 && y[i] >= 0.0)
            .map(|i| i as f32 - y[i] / (y[i] - y[i - 1]))
            .collect();
        let gaps = up[20..].windows(2).map(|w| w[1] - w[0]);
        gaps.clone().fold(f32::MAX, f32::min) / gaps.fold(0.0, f32::max)
    }

    #[test]
    fn a_still_new_tape_is_nearly_clean_and_on_time() {
        let x = tone(1000.0, 0.1);
        let y = run(CLEAN, &x);
        let off: Vec<f32> = x.iter().zip(&y).map(|(a, b)| a - b).collect();
        assert!(rms(&off[4800..]) < 0.15 * rms(&x), "{}", rms(&off[4800..]) / rms(&x));
        assert!(steadiness(&y) > 0.9995);
        // silent without hiss, as loud as its knob says with it
        assert_eq!(rms(&run(CLEAN, &[0.0; 9600])), 0.0);
        let hiss = rms(&run([0.0, 0.0, 0.0, 0.0, 0.0, -30.0, 0.0], &[0.0; 48_000]));
        assert!((0.008..0.04).contains(&hiss), "{hiss}");
    }

    #[test]
    fn each_knob_wears_it_its_own_way() {
        let set = |i: usize, v: f32| {
            let mut p = CLEAN;
            p[i] = v;
            p
        };
        let x = tone(500.0, 0.1);
        // the pitch moves, up to about a quarter tone
        for i in [1, 2] {
            let s = steadiness(&run(set(i, 1.0), &x));
            assert!((0.965..0.992).contains(&s), "{i}: {s}");
        }
        // the highs go, the rest stays
        let high = tone(9000.0, 0.1);
        assert!(rms(&run(set(3, 1.0), &high)) < 0.1 * rms(&run(CLEAN, &high)));
        assert!(rms(&run(set(3, 1.0), &x)) > 0.9 * rms(&x));
        // the level dips now and then
        let y = run(set(4, 1.0), &x);
        let parts: Vec<f32> = y[960..].chunks(960).map(rms).collect();
        let (lo, hi) = parts.iter().fold((9.0f32, 0.0f32), |(a, b), x| (a.min(*x), b.max(*x)));
        assert!(lo < 0.6 * hi, "{lo} {hi}");
        // driven, a loud sound comes out flatter
        let peak = |y: &[f32]| y[4800..].iter().fold(0.0f32, |a, x| a.max(x.abs())) / rms(&y[4800..]);
        let loud = tone(200.0, 0.8);
        assert!(peak(&run(set(0, 18.0), &loud)) < 0.85 * peak(&loud));
    }
}
