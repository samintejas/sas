//! Oscillators past the basic shapes: hard sync, wavetables, unison
//! stacks, an fm operator and a plucked string.
//!
//! Like the rest of the crate these are plain functions over plain state.
//! The ones that need more state than a few numbers (a unison stack's
//! phases, a string's delay line) keep it in a slice the caller owns, all
//! zero when a voice starts.

use core::f32::consts::{PI, TAU};
use std::sync::{Arc, OnceLock};

use crate::{Noise, Osc, Shape, pan_gains};

/// `osc` restarted each time `sync` rises through zero (hard sync). The
/// jump is band-limited, which takes a look at the sample after it, so the
/// sound comes out one sample late. `prev` holds the last `sync` sample
/// and `pend` the next sample out.
#[allow(clippy::too_many_arguments)]
pub fn synced(
    osc: &mut Osc,
    shape: Shape,
    inc: f32,
    pm: f32,
    pw: f32,
    sync: f32,
    prev: &mut f32,
    pend: &mut f32,
) -> f32 {
    let mut out = *pend;
    let rises = *prev <= 0.0 && sync > 0.0;
    if rises {
        let inc = inc.clamp(0.0, 0.49);
        // how long before this sample the edge was, in samples
        let d = (sync / (sync - *prev)).clamp(0.0, 1.0);
        let old = shape.at((osc.phase - d * inc + pm).rem_euclid(1.0), pw);
        let new = shape.at(pm.rem_euclid(1.0), pw);
        let h = (new - old) / 2.0;
        out += h * d * d;
        osc.phase = d * inc;
        *pend = shape.at((osc.phase + pm).rem_euclid(1.0), pw) + h * (2.0 * d - d * d - 1.0);
        osc.phase += inc;
    } else {
        *pend = osc.next_pw(shape, inc, pm, pw);
    }
    *prev = sync;
    out
}

/// Frequency ratios of an [`operator`]: names and values.
pub const RATIO_NAMES: &[&str] = &[
    "x 1/4", "x 1/2", "x 3/4", "x 1", "x 1.25", "x 1.33", "x 1.5", "x 1.75", "x 2", "x 2.5", "x 3", "x 3.5", "x 4",
    "x 5", "x 6", "x 7", "x 8", "x 9", "x 10", "x 11", "x 12", "x 14", "x 16",
];
const RATIOS: [f32; 23] = [
    0.25,
    0.5,
    0.75,
    1.0,
    1.25,
    4.0 / 3.0,
    1.5,
    1.75,
    2.0,
    2.5,
    3.0,
    3.5,
    4.0,
    5.0,
    6.0,
    7.0,
    8.0,
    9.0,
    10.0,
    11.0,
    12.0,
    14.0,
    16.0,
];

/// The ratio for a choice index (see [`RATIO_NAMES`]).
pub fn ratio(v: f32) -> f32 {
    RATIOS[(v.round().max(0.0) as usize).min(RATIOS.len() - 1)]
}

/// One sample of an fm operator: a sine with its phase moved by `pm` (in
/// cycles) and by its own last two samples (`y1`, `y2`), `feedback` 0–1,
/// times `amp`.
pub fn operator(osc: &mut Osc, inc: f32, pm: f32, feedback: f32, amp: f32, y1: &mut f32, y2: &mut f32) -> f32 {
    let y = osc.next(Shape::Sine, inc, pm + feedback * 0.2 * (*y1 + *y2)) * amp;
    *y2 = *y1;
    *y1 = y;
    y
}

/// Most oscillators in a unison stack.
pub const MAX_UNISON: usize = 16;
/// Numbers a unison stack keeps (see [`Unison`]).
pub const UNISON_AUX: usize = 4 * MAX_UNISON + 5;

/// A stack of detuned oscillators spread over the stereo field, over a
/// slice of [`UNISON_AUX`] numbers: phases, frequency ratios, left and
/// right gains, then the settings those were worked out for.
pub struct Unison<'a> {
    phase: &'a mut [f32],
    ratio: &'a [f32],
    gl: &'a [f32],
    gr: &'a [f32],
}

impl<'a> Unison<'a> {
    /// The stack in `aux` with `n` oscillators spread ±`detune` cents, the
    /// outer ones at `blend` (0–1) of the middle's level, `width` 0–1 across
    /// the stereo field. New stacks start at random phases from `noise`.
    pub fn new(aux: &'a mut [f32], n: f32, detune: f32, blend: f32, width: f32, noise: &mut Noise) -> Unison<'a> {
        let n = (n.round().max(1.0) as usize).min(MAX_UNISON);
        let (phase, rest) = aux.split_at_mut(MAX_UNISON);
        let (cached, set) = rest.split_at_mut(3 * MAX_UNISON);
        let want = [n as f32, detune, blend, width];
        if set[..4] != want {
            set[..4].copy_from_slice(&want);
            let (ratio, gains) = cached.split_at_mut(MAX_UNISON);
            let (gl, gr) = gains.split_at_mut(MAX_UNISON);
            let mut power = 0.0;
            for i in 0..n {
                // -1 (lowest) to 1 (highest), a little closer together near the middle
                let x = if n > 1 { i as f32 / (n - 1) as f32 * 2.0 - 1.0 } else { 0.0 };
                let x = x * (0.75 + 0.25 * x.abs());
                ratio[i] = (detune * x / 1200.0).exp2();
                let middle = i == n / 2 || i == (n - 1) / 2;
                let g = if middle { 1.0 } else { blend.clamp(0.0, 1.0) };
                power += g * g;
                // every other one on the other side, so neither side is sharp
                let side = if i % 2 == 0 { x } else { -x };
                let (l, r) = pan_gains(side * width);
                (gl[i], gr[i]) = (g * l, g * r);
            }
            let norm = 1.0 / power.sqrt();
            for g in gl[..n].iter_mut().chain(&mut gr[..n]) {
                *g *= norm;
            }
        }
        if set[4] == 0.0 {
            set[4] = 1.0;
            for p in phase.iter_mut() {
                *p = noise.sample() * 0.5 + 0.5;
            }
        }
        Unison { phase: &mut phase[..n], ratio: &cached[..n], gl: &cached[MAX_UNISON..], gr: &cached[2 * MAX_UNISON..] }
    }

    /// The next sample at `inc` cycles per sample, `wave(phase, inc)` giving
    /// each oscillator's: (both sides' middle, left, right).
    pub fn next(&mut self, inc: f32, pm: f32, mut wave: impl FnMut(f32, f32) -> f32) -> (f32, f32, f32) {
        let (mut l, mut r) = (0.0, 0.0);
        for (i, ph) in self.phase.iter_mut().enumerate() {
            let inc = (inc * self.ratio[i]).clamp(0.0, 0.49);
            let y = wave((*ph + pm).rem_euclid(1.0), inc);
            l += y * self.gl[i];
            r += y * self.gr[i];
            *ph += inc;
            if *ph >= 1.0 {
                *ph -= 1.0;
            }
        }
        ((l + r) * 0.5, l, r)
    }
}

/// Longest a string's delay line gets, in samples (it sets the lowest note).
pub const STRING_LINE: usize = 4096;
/// Numbers a string keeps: its delay line, then its place in it, its
/// pluck left to play, what it was last tuned to and its loss filter.
pub const STRING_AUX: usize = STRING_LINE + 9;

/// How a string sounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StringParams {
    /// Seconds to fall by 60 dB.
    pub decay: f32,
    /// How long the highs ring, 0–1.
    pub bright: f32,
    /// Where it is plucked and heard, as a share of its length (0–0.5).
    pub pick: f32,
}

/// One sample of a plucked string (a tuned delay line with losses) at `hz`:
/// `pluck` above 0 starts a pluck that loud, `x` excites it from outside.
pub fn string(aux: &mut [f32], p: &StringParams, hz: f32, sr: f32, pluck: f32, x: f32, noise: &mut Noise) -> f32 {
    let (line, s) = aux.split_at_mut(STRING_LINE);
    let hz = hz.clamp(sr / (STRING_LINE as f32 - 8.0), sr * 0.2);
    if s[3] != hz || s[4] != p.decay || s[5] != p.bright {
        (s[3], s[4], s[5]) = (hz, p.decay, p.bright);
        // the loss filter opens up for high notes, which go round more often
        let c = 0.05 + 0.95 * p.bright.clamp(0.0, 1.0);
        s[6] = 1.0 - (1.0 - c) / (1.0 + hz / 440.0);
        // the filter's own delay comes off the line's
        let w = TAU * hz / sr;
        let b = 1.0 - s[6];
        s[7] = sr / hz - (b * w.sin()).atan2(1.0 - b * w.cos()) / w;
    }
    let (delay, c) = (s[7].clamp(2.0, STRING_LINE as f32 - 4.0), s[6]);
    let n = s[0] as usize;
    let tap = |d: f32| {
        let whole = d.floor();
        let t = d - whole;
        let at = |k: usize| line[(n + STRING_LINE - k) % STRING_LINE];
        let k = whole as usize;
        let (a, b, c, d) = (at(k - 1), at(k), at(k + 1), at(k + 2));
        // four point hermite
        let (c1, c2) = (0.5 * (c - a), a - 2.5 * b + 2.0 * c - 0.5 * d);
        let c3 = 0.5 * (d - a) + 1.5 * (b - c);
        ((c3 * t + c2) * t + c1) * t + b
    };
    let y = tap(delay);
    // the two ends of the pick position cancel some harmonics
    let near = tap((delay * (1.0 - p.pick.clamp(0.01, 0.5))).max(2.0));
    if pluck > 0.0 {
        s[1] = (sr / hz).round();
        s[2] = pluck;
    }
    let loss = (-6.91 / (p.decay.max(0.01) * hz)).exp();
    // a long ring builds up what it is fed, so it is fed less
    let mut e = x * (1.0 - loss).sqrt();
    if s[1] > 0.0 {
        s[1] -= 1.0;
        e += noise.sample() * s[2];
    }
    s[8] += c * (y - s[8]);
    line[n] = s[8] * loss + e;
    s[0] = ((n + 1) % STRING_LINE) as f32;
    (y - near) * 0.7
}

/// Harmonics in a wavetable's fullest copy.
const HARMONICS: usize = 1024;
/// Copies of each frame, each with half the harmonics of the one before.
const MIPS: usize = 10;
/// Frames in a built-in table.
const FRAMES: usize = 32;
/// Most frames read from a sound.
const MAX_FRAMES: usize = 256;
/// Samples per frame in a wavetable file, as most synths write them.
pub const FILE_FRAME: usize = 2048;

/// The built-in wavetables, then `wav`: the module's own sound.
pub const TABLES: &[&str] = &["analog", "pulse", "vowel", "sync", "fm", "fold", "harmonic", "digital", "wav"];

/// Single cycles to morph through, each kept at several bandwidths so
/// that no note plays harmonics past half the sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Wavetable {
    frames: usize,
    /// Per bandwidth: samples per cycle (one more is stored, the first
    /// again), then every frame's cycle.
    mips: Vec<(usize, Vec<f32>)>,
}

/// Samples per cycle at mip `m`: four per cycle of its top harmonic.
fn mip_len(m: usize) -> usize {
    ((HARMONICS >> m) * 4).max(64)
}

impl Wavetable {
    /// A table whose frame cycles are `frames` (any length each).
    pub fn new(frames: &[Vec<f32>]) -> Wavetable {
        let mut mips: Vec<(usize, Vec<f32>)> = (0..MIPS).map(|m| (mip_len(m), Vec::new())).collect();
        for f in frames {
            let spec = spectrum(f);
            for (m, (len, data)) in mips.iter_mut().enumerate() {
                let start = data.len();
                data.extend(cycle(&spec[..=(HARMONICS >> m)], *len));
                data.push(data[start]);
            }
        }
        Wavetable { frames: frames.len(), mips }
    }

    /// The built-in table for a choice index (see [`TABLES`]), worked out
    /// the first time it is asked for (not on the audio thread).
    pub fn built_in(i: usize) -> Arc<Wavetable> {
        const N: usize = TABLES.len() - 1;
        static MADE: [OnceLock<Arc<Wavetable>>; N] = [const { OnceLock::new() }; N];
        let i = i.min(N - 1);
        MADE[i].get_or_init(|| Arc::new(Wavetable::new(&built_in_frames(i)))).clone()
    }

    /// The table in a sound: a file of [`FILE_FRAME`]-sample cycles, or one
    /// cycle if it is shorter than two of them.
    pub fn from_samples(x: &[f32]) -> Option<Wavetable> {
        if x.len() < 8 {
            return None;
        }
        let frames: Vec<Vec<f32>> = if x.len() < 2 * FILE_FRAME {
            vec![x.to_vec()]
        } else {
            x.chunks_exact(FILE_FRAME).take(MAX_FRAMES).map(<[f32]>::to_vec).collect()
        };
        Some(Wavetable::new(&frames))
    }

    /// Frames in the table.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// How to read the table for a note of `inc` cycles per sample at
    /// position `pos` (0–1).
    pub fn at(&self, pos: f32, inc: f32) -> Reader<'_> {
        let f = pos.clamp(0.0, 1.0) * (self.frames - 1) as f32;
        let a = (f as usize).min(self.frames - 1);
        let b = (a + 1).min(self.frames - 1);
        // the fullest copy whose harmonics fit (just past half the rate:
        // what folds back stays above hearing), fading over from the one
        // before so a glide does not step
        let lv = (HARMONICS as f32 * inc.max(1e-9) / 0.55).log2().max(0.0);
        let m = (lv.ceil() as usize).min(MIPS - 1);
        let over = if m > 0 { (1.0 - (lv - (m - 1) as f32) / 0.2).clamp(0.0, 1.0) } else { 0.0 };
        let part = |m: usize| {
            let (len, data) = &self.mips[m];
            let row = |i: usize| &data[i * (len + 1)..(i + 1) * (len + 1)];
            (row(a), row(b))
        };
        Reader { main: part(m), fuller: (over > 0.0).then(|| part(m - 1)), over, mix: f - a as f32 }
    }
}

/// A wavetable at one position and bandwidth.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a> {
    main: (&'a [f32], &'a [f32]),
    fuller: Option<(&'a [f32], &'a [f32])>,
    over: f32,
    mix: f32,
}

impl Reader<'_> {
    /// The wave at `phase` (0–1).
    pub fn get(&self, phase: f32) -> f32 {
        let read = |(a, b): (&[f32], &[f32])| {
            let x = phase * (a.len() - 1) as f32;
            let i = (x as usize).min(a.len() - 2);
            let t = x - i as f32;
            let y0 = a[i] + (a[i + 1] - a[i]) * t;
            let y1 = b[i] + (b[i + 1] - b[i]) * t;
            y0 + (y1 - y0) * self.mix
        };
        let y = read(self.main);
        match self.fuller {
            Some(f) => y + (read(f) - y) * self.over,
            None => y,
        }
    }
}

/// A complex number.
type C = (f64, f64);

/// In-place transform of a power-of-two length, `sign` -1 forward, 1 back.
fn fft(x: &mut [C], sign: f64) {
    let n = x.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            x.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let a = sign * std::f64::consts::TAU / len as f64;
        let tw: Vec<C> = (0..len / 2).map(|k| ((a * k as f64).cos(), (a * k as f64).sin())).collect();
        for block in x.chunks_exact_mut(len) {
            let (lo, hi) = block.split_at_mut(len / 2);
            for ((p, q), w) in lo.iter_mut().zip(hi).zip(&tw) {
                let v = (q.0 * w.0 - q.1 * w.1, q.0 * w.1 + q.1 * w.0);
                *q = (p.0 - v.0, p.1 - v.1);
                *p = (p.0 + v.0, p.1 + v.1);
            }
        }
        len *= 2;
    }
}

/// A cycle's harmonics 0 to [`HARMONICS`] (0, the offset, dropped).
fn spectrum(cycle: &[f32]) -> Vec<C> {
    // to a power of two at least twice as long as the top harmonic needs
    let n = cycle.len().next_power_of_two().max(2 * HARMONICS);
    let mut x: Vec<C> = (0..n)
        .map(|i| {
            let at = i as f64 * cycle.len() as f64 / n as f64;
            let (k, t) = (at as usize, at.fract());
            let (a, b) = (cycle[k] as f64, cycle[(k + 1) % cycle.len()] as f64);
            (a + (b - a) * t, 0.0)
        })
        .collect();
    fft(&mut x, -1.0);
    let mut out: Vec<C> = (0..=HARMONICS).map(|k| (x[k].0 / n as f64, x[k].1 / n as f64)).collect();
    out[0] = (0.0, 0.0);
    // the top bin of the shortest transform is shared with its mirror
    if n == 2 * HARMONICS {
        out[HARMONICS] = (0.0, 0.0);
    }
    out
}

/// `len` samples of a cycle with harmonics `spec`.
fn cycle(spec: &[C], len: usize) -> Vec<f32> {
    let mut x = vec![(0.0, 0.0); len];
    for (k, &(re, im)) in spec.iter().enumerate().skip(1) {
        x[k] = (re, im);
        x[len - k] = (re, -im);
    }
    fft(&mut x, 1.0);
    x.iter().map(|c| c.0 as f32).collect()
}

/// The cycles of built-in table `i`.
fn built_in_frames(i: usize) -> Vec<Vec<f32>> {
    // drawn long, so the harmonics kept are clean
    const N: usize = 8192;
    let draw = |f: &dyn Fn(f32) -> f32| (0..N).map(|k| f(k as f32 / N as f32)).collect::<Vec<f32>>();
    let sum = |amp: &dyn Fn(usize) -> (f32, f32), top: usize| {
        let mut spec = vec![(0.0, 0.0); HARMONICS + 1];
        for (k, s) in spec.iter_mut().enumerate().take(top + 1).skip(1) {
            let (a, ph) = amp(k);
            *s = ((a * ph.sin()) as f64 / 2.0, (-a * ph.cos()) as f64 / 2.0);
        }
        cycle(&spec, 4 * HARMONICS)
    };
    let saw = |t: f32| 2.0 * t - 1.0;
    let mut noise = Noise::new(0x5a7);
    // five random spectra to morph through
    let digital: Vec<Vec<(f32, f32)>> = (0..5)
        .map(|a| (0..64).map(|_| (noise.sample().abs().powi(2 + a), noise.sample() * PI)).collect::<Vec<(f32, f32)>>())
        .collect();
    (0..FRAMES)
        .map(|f| {
            let p = f as f32 / (FRAMES - 1) as f32;
            let mut c = match i {
                // sine, triangle, saw, square
                0 => {
                    let x = p * 3.0;
                    let (a, t) = ((x as usize).min(2), x - (x as usize).min(2) as f32);
                    let shapes = [Shape::Sine, Shape::Triangle, Shape::Saw, Shape::Square];
                    // in step with each other, so the morph does not hollow out
                    let y = |s: Shape, t: f32| match s {
                        Shape::Triangle => s.at((t + 0.25).rem_euclid(1.0), 0.5),
                        Shape::Saw => -s.at(t, 0.5),
                        _ => s.at(t, 0.5),
                    };
                    draw(&|x| y(shapes[a], x) * (1.0 - t) + y(shapes[a + 1], x) * t)
                }
                1 => draw(&|x| if x < 0.5 - 0.47 * p { 1.0 } else { -1.0 }),
                // a, e, i, o, u over a buzz near 110 Hz
                2 => {
                    const V: [[f32; 3]; 5] = [
                        [800.0, 1150.0, 2900.0],
                        [400.0, 1700.0, 2600.0],
                        [300.0, 2200.0, 3000.0],
                        [450.0, 800.0, 2830.0],
                        [325.0, 700.0, 2530.0],
                    ];
                    let x = p * 4.0;
                    let a = (x as usize).min(3);
                    let t = x - a as f32;
                    let peak = |j: usize| V[a][j] * (1.0 - t) + V[a + 1][j] * t;
                    sum(
                        &|k| {
                            let hz = 110.0 * k as f32;
                            let g = |j: usize, w: f32| (-((hz - peak(j)) / w).powi(2)).exp();
                            (g(0, 110.0) + 0.6 * g(1, 140.0) + 0.3 * g(2, 200.0) + 0.05 / k as f32, 0.0)
                        },
                        120,
                    )
                }
                3 => draw(&|x| saw((x * (1.0 + 6.0 * p)).fract())),
                4 => draw(&|x| (TAU * x + 7.0 * p * (TAU * 2.0 * x).sin()).sin()),
                5 => draw(&|x| ((1.0 + 11.0 * p) * (TAU * x).sin()).sin()),
                // a pair of harmonics climbing over the fundamental
                6 => {
                    let at = 1.0 + 23.0 * p;
                    sum(&|k| (if k == 1 { 0.5 } else { 0.0 } + (1.0 - (k as f32 - at).abs()).max(0.0), 0.0), 26)
                }
                _ => {
                    let x = p * 4.0;
                    let a = (x as usize).min(3);
                    let t = x - a as f32;
                    sum(
                        &|k| {
                            let ((g, ph), (g2, _)) = (digital[a][k - 1], digital[a + 1][k - 1]);
                            ((g * (1.0 - t) + g2 * t) / (k as f32).sqrt() + if k == 1 { 0.4 } else { 0.0 }, ph)
                        },
                        64,
                    )
                }
            };
            // no offset, and as loud as the other frames
            let mean = c.iter().sum::<f32>() / c.len() as f32;
            let peak = c.iter().fold(0.0f32, |m, y| m.max((y - mean).abs())).max(1e-6);
            for y in &mut c {
                *y = (*y - mean) / peak;
            }
            c
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// Level (dB) of `hz` in `x`, a sine of 1 being 0.
    fn level(x: &[f32], hz: f32) -> f32 {
        let (mut re, mut im, mut w) = (0.0f64, 0.0f64, 0.0f64);
        for (i, y) in x.iter().enumerate() {
            let win = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let a = std::f64::consts::TAU * hz as f64 * i as f64 / SR as f64;
            re += *y as f64 * a.cos() * win;
            im += *y as f64 * a.sin() * win;
            w += win;
        }
        (20.0 * (2.0 * (re * re + im * im).sqrt() / w).max(1e-9).log10()) as f32
    }

    #[test]
    fn a_wavetable_reads_its_waves_without_aliasing() {
        #[allow(clippy::needless_range_loop)]
        for i in 0..TABLES.len() - 1 {
            let t = Wavetable::built_in(i);
            assert_eq!(t.frames(), FRAMES);
            for pos in [0.0, 0.37, 1.0] {
                let r = t.at(pos, 0.001);
                let y: Vec<f32> = (0..500).map(|k| r.get(k as f32 / 500.0)).collect();
                assert!(y.iter().all(|x| x.abs() < 1.4), "{} {pos}", TABLES[i]);
                assert!(y.iter().any(|x| x.abs() > 0.3), "{} {pos}", TABLES[i]);
            }
        }
        // the saw frame high up: its harmonics are there, what would fold is not
        let t = Wavetable::built_in(0);
        let hz = 3100.0;
        let r = t.at(2.0 / 3.0, hz / SR);
        let mut ph = 0.0f32;
        let y: Vec<f32> = (0..16_384)
            .map(|_| {
                let v = r.get(ph);
                ph = (ph + hz / SR).fract();
                v
            })
            .collect();
        assert!(level(&y, hz) > -6.0 && level(&y, 2.0 * hz) > -14.0);
        // the 9th harmonic would land at 48000 - 27900
        assert!(level(&y, SR - 9.0 * hz) < -60.0, "{}", level(&y, SR - 9.0 * hz));
        // a sound: 2048-sample cycles, or one short cycle
        let two: Vec<f32> = (0..4096).map(|k| if k < 2048 { (TAU * k as f32 / 2048.0).sin() } else { 0.0 }).collect();
        let t = Wavetable::from_samples(&two).unwrap();
        assert_eq!(t.frames(), 2);
        assert!((t.at(0.0, 0.01).get(0.25) - 1.0).abs() < 0.01);
        assert!(t.at(1.0, 0.01).get(0.25).abs() < 0.01);
        assert_eq!(Wavetable::from_samples(&two[..600]).unwrap().frames(), 1);
        assert!(Wavetable::from_samples(&[]).is_none());
    }

    #[test]
    fn synced_oscillators_follow_the_master_and_alias_less() {
        let run = |blep: bool| {
            let (mut m, mut o) = (Osc::default(), Osc::default());
            let (mut prev, mut pend) = (0.0, 0.0);
            let (mi, si) = (1234.5 / SR, 3210.0 / SR);
            (0..32_768)
                .map(|_| {
                    let s = m.next(Shape::Sine, mi, 0.0);
                    if blep {
                        return synced(&mut o, Shape::Saw, si, 0.0, 0.5, s, &mut prev, &mut pend);
                    }
                    if prev <= 0.0 && s > 0.0 {
                        o.phase = 0.0;
                    }
                    prev = s;
                    o.next(Shape::Saw, si, 0.0)
                })
                .collect::<Vec<f32>>()
        };
        let (good, bad) = (run(true), run(false));
        assert!(good.iter().all(|x| x.abs() < 1.6));
        // the pitch is the master's
        assert!(level(&good, 1234.5) > -20.0);
        // folded harmonics (30 to 34 of the master) are well down
        let fold = |x: &[f32]| (30..35).map(|k| level(x, (k as f32 * 1234.5 - SR).abs())).fold(-200.0, f32::max);
        assert!(fold(&good) < fold(&bad) - 6.0, "{} {}", fold(&good), fold(&bad));
    }

    #[test]
    fn unison_spreads_and_keeps_its_level() {
        let mut noise = Noise::new(3);
        let run = |n: f32, width: f32, noise: &mut Noise| {
            let mut aux = vec![0.0; UNISON_AUX];
            (0..48_000)
                .map(|_| {
                    Unison::new(&mut aux, n, 20.0, 0.8, width, noise)
                        .next(220.0 / SR, 0.0, |t, inc| Shape::Saw.at(t, 0.5) - crate::blep(t, inc))
                })
                .collect::<Vec<(f32, f32, f32)>>()
        };
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
        let one: Vec<f32> = run(1.0, 1.0, &mut noise).iter().map(|x| x.0).collect();
        let wide = run(7.0, 1.0, &mut noise);
        let (l, r): (Vec<f32>, Vec<f32>) = wide.iter().map(|x| (x.1, x.2)).unzip();
        assert!((rms(&l) / rms(&one)).log2().abs() < 0.5, "{} {}", rms(&l), rms(&one));
        assert!((rms(&l) / rms(&r)).log2().abs() < 0.3);
        assert!(l.iter().zip(&r).any(|(a, b)| (a - b).abs() > 0.2), "the sides differ");
        assert!(run(7.0, 0.0, &mut noise).iter().all(|x| (x.1 - x.2).abs() < 1e-4), "no width is mono");
    }

    #[test]
    fn a_string_rings_in_tune_and_dies_away() {
        for hz in [55.0, 220.0, 1760.0] {
            let mut aux = vec![0.0; STRING_AUX];
            let mut noise = Noise::new(9);
            let p = StringParams { decay: 4.0, bright: 0.7, pick: 0.2 };
            let y: Vec<f32> = (0..96_000)
                .map(|k| string(&mut aux, &p, hz, SR, if k == 0 { 1.0 } else { 0.0 }, 0.0, &mut noise))
                .collect();
            let late = &y[12_000..45_000];
            // the strongest spot near the note is the note, within 3 cents
            let cents: i32 = (-60..=60)
                .map(|c| (c, level(late, hz * (c as f32 / 1200.0).exp2())))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap()
                .0;
            assert!(cents.abs() <= 3, "{hz} Hz is {cents} cents off");
            let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
            assert!(rms(&y[..4_000]) > 0.05, "{hz}");
            assert!(rms(&y[90_000..]) < rms(&y[..4_000]) * 0.3, "{hz}");
        }
    }

    #[test]
    fn an_operator_with_feedback_stays_bounded() {
        assert_eq!(RATIO_NAMES.len(), RATIOS.len());
        assert_eq!(ratio(3.0), 1.0);
        let (mut o, mut a, mut b) = (Osc::default(), 0.0, 0.0);
        let y: Vec<f32> = (0..9_600).map(|_| operator(&mut o, 220.0 / SR, 0.0, 1.0, 1.0, &mut a, &mut b)).collect();
        assert!(y.iter().all(|x| x.abs() <= 1.0));
        assert!(level(&y, 440.0) > -30.0, "feedback adds harmonics");
    }
}
