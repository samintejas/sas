//! A parametric eq: as many bands as it is given, each a bell, a shelf, a cut
//! or a notch at a frequency of its own. [`gain`] is the curve it has, for
//! pictures.

use core::f32::consts::PI;

use crate::{db_gain, flush};

/// What a band can be.
pub const SHAPES: &[&str] = &["bell", "low shelf", "high shelf", "low cut", "high cut", "notch"];
/// The places of some of them in [`SHAPES`].
pub const BELL: usize = 0;
/// Lifts or lowers what is below it.
pub const LOW_SHELF: usize = 1;
/// Lifts or lowers what is above it.
pub const HIGH_SHELF: usize = 2;
/// Takes out what is below it.
pub const LOW_CUT: usize = 3;
/// Takes out what is above it.
pub const HIGH_CUT: usize = 4;
/// Takes out what is at it.
pub const NOTCH: usize = 5;
/// How steep a cut can be.
pub const SLOPES: &[&str] = &["12 db", "24 db", "36 db", "48 db"];
/// The `q` at which a cut stays flat up to its corner.
pub const FLAT: f32 = core::f32::consts::FRAC_1_SQRT_2;

/// Parameters of a band, in order: on (> 1.5), shape, freq (Hz), gain (dB),
/// q, slope.
pub const PARTS: usize = 6;
/// Filters in the steepest cut.
const STAGES: usize = 4;
/// Samples between looks at the knobs.
const STEP: u32 = 16;

/// Does a band of this shape have a gain?
pub fn has_gain(shape: usize) -> bool {
    shape <= HIGH_SHELF
}

/// Does it have a slope?
pub fn has_slope(shape: usize) -> bool {
    shape == LOW_CUT || shape == HIGH_CUT
}

/// One filter: how fast it is (`g`), how damped (`k`) and how much of its
/// input, its band and its low output it puts out.
#[derive(Debug, Clone, Copy, Default)]
struct Coefs {
    g: f32,
    k: f32,
    m: [f32; 3],
}

/// The q of filter `i` of `n` in a cut that is flat up to its corner.
fn flat_q(i: usize, n: usize) -> f32 {
    let order = 2 * n;
    1.0 / (2.0 * (PI * (2 * i + 1) as f32 / (2 * order) as f32).sin())
}

/// How many filters a band takes.
fn stages(shape: usize, slope: f32) -> usize {
    if has_slope(shape) { (slope.round().max(0.0) as usize + 1).min(STAGES) } else { 1 }
}

/// Filter `i` of `n` of a band.
fn coefs(shape: usize, hz: f32, db: f32, q: f32, (i, n): (usize, usize), sr: f32) -> Coefs {
    let g = (PI * (hz / sr).clamp(1e-5, 0.49)).tan();
    let q = q.max(0.05);
    let a = 10f32.powf(db / 40.0);
    let k = 1.0 / q;
    // the least damped filter of a cut takes its resonance
    let cut = || if i == 0 { 1.0 / (flat_q(0, n) * q / FLAT) } else { 1.0 / flat_q(i, n) };
    match shape {
        LOW_SHELF => Coefs { g: g / a.sqrt(), k, m: [1.0, k * (a - 1.0), a * a - 1.0] },
        HIGH_SHELF => Coefs { g: g * a.sqrt(), k, m: [a * a, k * (1.0 - a) * a, 1.0 - a * a] },
        LOW_CUT => Coefs { g, k: cut(), m: [1.0, -cut(), -1.0] },
        HIGH_CUT => Coefs { g, k: cut(), m: [0.0, 0.0, 1.0] },
        NOTCH => Coefs { g, k, m: [1.0, -k, 0.0] },
        _ => Coefs { g, k: k / a, m: [1.0, k / a * (a * a - 1.0), 0.0] },
    }
}

impl Coefs {
    /// Its gain squared at `hz`.
    fn power(&self, hz: f32, sr: f32) -> f32 {
        let w = (PI * (hz / sr).clamp(0.0, 0.499)).tan() / self.g;
        // (jw)² + k·jw + 1 under each of its outputs
        let (re, im) = (1.0 - w * w, self.k * w);
        let [x, b, l] = self.m;
        let (nr, ni) = (x * re + l, x * im + b * w);
        (nr * nr + ni * ni) / (re * re + im * im).max(1e-12)
    }
}

/// The gain in dB at `hz` of a band with parameters `p` (see [`PARTS`]), at
/// sample rate `sr`; 0 when it is off.
pub fn gain(p: &[f32], hz: f32, sr: f32) -> f32 {
    if p[0] < 1.5 {
        return 0.0;
    }
    let shape = p[1].round().max(0.0) as usize;
    let n = stages(shape, p[5]);
    let power: f32 = (0..n).map(|i| coefs(shape, p[2], p[3], p[4], (i, n), sr).power(hz, sr)).product();
    10.0 * power.max(1e-12).log10()
}

/// A band as it sounds now: its knobs glide, and it fades in, out and from
/// one shape to another.
#[derive(Debug, Clone, Copy, Default)]
struct Band {
    /// How much of it is heard, 0-1.
    mix: f32,
    shape: usize,
    /// The frequency's logarithm, gain and q, where the filters are set.
    at: [f32; 3],
    n: usize,
    slope: f32,
    c: [Coefs; STAGES],
    /// What they put out at the start of the step: it turns along it.
    was: [[f32; 3]; STAGES],
    /// Each filter's memory, left and right.
    z: [[[f32; 2]; 2]; STAGES],
}

impl Band {
    /// Goes one step towards `p`; the mix it starts and ends the step at.
    fn follow(&mut self, p: &[f32], first: bool, sr: f32) -> (f32, f32) {
        let on = p[0] > 1.5;
        let shape = p[1].round().max(0.0) as usize;
        let want = [p[2].max(1.0).ln(), p[3], p[4]];
        let was = self.mix;
        if !on && was <= 0.0 {
            return (0.0, 0.0);
        }
        self.was = self.c.map(|c| c.m);
        let same = self.shape == shape && self.slope == p[5];
        let mut set = false;
        if was <= 0.0 {
            // silent: it starts where its knobs are
            *self = Band { shape, slope: p[5], n: stages(shape, p[5]), at: want, ..Band::default() };
            set = true;
        } else if same && self.at != want {
            // most of the way in 20 ms
            let k = 1.0 - (-(STEP as f32) / (0.01 * sr)).exp();
            for (a, b) in self.at.iter_mut().zip(want) {
                *a += (b - *a) * k;
                if (*a - b).abs() < 1e-4 {
                    *a = b;
                }
            }
            set = true;
        }
        if set {
            let [hz, db, q] = self.at;
            for i in 0..self.n {
                self.c[i] = coefs(self.shape, hz.exp(), db, q, (i, self.n), sr);
            }
            if was <= 0.0 {
                self.was = self.c.map(|c| c.m);
            }
        }
        // in or out in 5 ms, and out first to change its shape
        let by = STEP as f32 / (0.005 * sr);
        self.mix = if on && (same || was <= 0.0) { (was + by).min(1.0) } else { (was - by).max(0.0) };
        if first && on {
            self.mix = 1.0;
            return (1.0, 1.0);
        }
        (was, self.mix)
    }

    /// Runs `x` through its filters on side `ch`.
    fn run(&mut self, x: &mut [f32], ch: usize, from: f32, to: f32, offset: u32) {
        for ((c, was), z) in self.c.iter().zip(&self.was).zip(&mut self.z).take(self.n) {
            let turns = c.m != *was;
            let a1 = 1.0 / (1.0 + c.g * (c.g + c.k));
            let (a2, a3) = (c.g * a1, c.g * c.g * a1);
            let [mut s1, mut s2] = z[ch];
            for (i, x) in x.iter_mut().enumerate() {
                let v3 = *x - s2;
                let v1 = a1 * s1 + a2 * v3;
                let v2 = s2 + a2 * s1 + a3 * v3;
                s1 = 2.0 * v1 - s1;
                s2 = 2.0 * v2 - s2;
                let t = (offset + i as u32 + 1) as f32 / STEP as f32;
                let m = if turns { core::array::from_fn(|j| was[j] + (c.m[j] - was[j]) * t) } else { c.m };
                let y = m[0] * *x + m[1] * v1 + m[2] * v2;
                let mix = if from == to { to } else { from + (to - from) * t };
                *x += (y - *x) * mix;
            }
            z[ch] = [flush(s1), flush(s2)];
        }
    }
}

/// A stereo parametric eq with room for a number of bands.
#[derive(Debug, Clone)]
pub struct Peq {
    bands: Box<[Band]>,
    /// The fade each band is in the middle of.
    fades: Box<[(f32, f32)]>,
    /// Samples into the step.
    at: u32,
    level: f32,
    started: bool,
}

impl Peq {
    /// An eq with room for `bands`.
    pub fn new(bands: usize) -> Peq {
        Peq {
            bands: vec![Band::default(); bands].into(),
            fades: vec![(0.0, 0.0); bands].into(),
            at: 0,
            level: 1.0,
            started: false,
        }
    }

    /// Processes a block: `level` in dB, and [`PARTS`] parameters for each
    /// band in turn.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], level: f32, p: &[f32], sr: f32) {
        let mut a = 0;
        while a < l.len() {
            if self.at == 0 {
                for ((b, f), p) in self.bands.iter_mut().zip(&mut self.fades).zip(p.chunks_exact(PARTS)) {
                    *f = b.follow(p, !self.started, sr);
                }
                if !self.started {
                    self.level = db_gain(level);
                }
                self.started = true;
            }
            let n = ((STEP - self.at) as usize).min(l.len() - a);
            let (l, r) = (&mut l[a..a + n], &mut r[a..a + n]);
            for (b, (from, to)) in self.bands.iter_mut().zip(&self.fades) {
                if *from > 0.0 || *to > 0.0 {
                    b.run(l, 0, *from, *to, self.at);
                    b.run(r, 1, *from, *to, self.at);
                }
            }
            let want = db_gain(level);
            for (l, r) in l.iter_mut().zip(r) {
                if self.level != want {
                    self.level += (want - self.level) * 0.005;
                    if (self.level - want).abs() < 1e-5 {
                        self.level = want;
                    }
                }
                *l *= self.level;
                *r *= self.level;
            }
            self.at = (self.at + n as u32) % STEP;
            a += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// What the eq makes of a sine at `hz`, in dB.
    fn heard(p: &[f32], hz: f32) -> f32 {
        let mut eq = Peq::new(p.len() / PARTS);
        let x: Vec<f32> = (0..48_000).map(|i| (2.0 * PI * hz * i as f32 / SR).sin()).collect();
        let (mut l, mut r) = (x.clone(), x.clone());
        for (l, r) in l.chunks_mut(100).zip(r.chunks_mut(100)) {
            eq.process(l, r, 0.0, p, SR);
        }
        assert_eq!(l, r);
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        20.0 * (rms(&l[24_000..]) / rms(&x[24_000..])).log10()
    }

    #[test]
    fn every_shape_sounds_as_its_curve_says() {
        for (shape, name) in SHAPES.iter().enumerate() {
            for (db, q, slope) in [(9.0, 0.7, 0.0), (-12.0, 3.0, 1.0), (6.0, 1.0, 3.0)] {
                let p = [2.0, shape as f32, 1000.0, db, q, slope];
                for hz in [200.0, 800.0, 1300.0, 5000.0] {
                    let (a, b) = (heard(&p, hz), gain(&p, hz, SR));
                    if b > -40.0 {
                        assert!((a - b).abs() < 0.1, "{name} {db} {q} {slope} at {hz}: {a} not {b}");
                    }
                }
            }
        }
    }

    #[test]
    fn curves_go_where_they_should() {
        let at = |shape: usize, q: f32, slope: f32, hz: f32| gain(&[2.0, shape as f32, 1000.0, 12.0, q, slope], hz, SR);
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.5, "{a} not {b}");
        near(at(BELL, 1.0, 0.0, 1000.0), 12.0);
        near(at(BELL, 1.0, 0.0, 20.0), 0.0);
        near(at(LOW_SHELF, FLAT, 0.0, 20.0), 12.0);
        near(at(LOW_SHELF, FLAT, 0.0, 15_000.0), 0.0);
        near(at(HIGH_SHELF, FLAT, 0.0, 20.0), 0.0);
        near(at(HIGH_SHELF, FLAT, 0.0, 18_000.0), 12.0);
        // a cut is 3 dB down at its corner, then falls by its slope
        for slope in 0..4 {
            let s = slope as f32;
            near(at(LOW_CUT, FLAT, s, 1000.0), -3.0);
            near(at(HIGH_CUT, FLAT, s, 1000.0), -3.0);
            near(at(LOW_CUT, FLAT, s, 250.0), -24.0 * (s + 1.0));
        }
        assert!(at(NOTCH, 2.0, 0.0, 1000.0) < -60.0);
        // off, or not there
        assert_eq!(gain(&[1.0, 0.0, 1000.0, 12.0, 1.0, 0.0], 1000.0, SR), 0.0);
    }

    #[test]
    fn flat_bands_change_nothing_and_blocks_of_any_size_agree() {
        let flat = [[2.0, 0.0, 300.0, 0.0, 1.0, 0.0], [2.0, 1.0, 100.0, 0.0, 0.7, 0.0]].concat();
        let x: Vec<f32> = (0..4000).map(|i| ((i * 7919) % 2001) as f32 / 1000.0 - 1.0).collect();
        let run = |p: &[f32], q: &[f32], block: usize| {
            let mut eq = Peq::new(2);
            let (mut l, mut r) = (x.clone(), x.clone());
            for (i, (l, r)) in l.chunks_mut(block).zip(r.chunks_mut(block)).enumerate() {
                eq.process(l, r, 0.0, if i * block < 2000 { p } else { q }, SR);
            }
            l
        };
        assert_eq!(run(&flat, &flat, 64), x);
        let loud = [[2.0, 3.0, 900.0, 0.0, 2.0, 2.0], [0.0, 1.0, 100.0, 9.0, 0.7, 0.0]].concat();
        assert_eq!(run(&flat, &loud, 1), run(&flat, &loud, 50));
    }

    #[test]
    fn nothing_clicks_when_a_band_comes_goes_turns_or_changes() {
        let band = |on: f32, shape: usize, hz: f32, db: f32| [on, shape as f32, hz, db, 1.0, 0.0];
        let steps = [
            band(0.0, BELL, 200.0, 12.0),
            band(2.0, BELL, 200.0, 12.0),
            band(2.0, BELL, 2000.0, -18.0),
            band(2.0, HIGH_CUT, 2000.0, 0.0),
            band(1.0, HIGH_CUT, 2000.0, 0.0),
        ];
        let mut eq = Peq::new(1);
        let (mut last, mut t) = (0.0f32, 0);
        for p in steps {
            for _ in 0..40 {
                let mut l: Vec<f32> = (t..t + 64).map(|i| (2.0 * PI * 100.0 * i as f32 / SR).sin()).collect();
                let mut r = l.clone();
                eq.process(&mut l, &mut r, 0.0, &p, SR);
                t += 64;
                for y in l {
                    // a full sine at 100 Hz moves 0.013 a sample
                    assert!((y - last).abs() < 0.05, "{} at {t}", y - last);
                    last = y;
                }
            }
        }
    }
}
