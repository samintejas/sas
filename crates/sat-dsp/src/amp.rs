//! A valve guitar amplifier and its loudspeaker: a few gain stages that
//! clip unevenly, the tone controls between them, a power stage that sags
//! under load, and the cabinet with a microphone in front of it.

use core::f32::consts::TAU;

use crate::fx::Biquad;
use crate::{db_gain, flush};

/// The amplifiers.
pub const AMPS: &[&str] = &["clean", "crunch", "lead", "bass"];
/// The cabinets; the first is none.
pub const CABS: &[&str] = &["none", "1x12", "2x12", "4x12", "bass"];

/// Poles of a half-band filter made of two rows of all-passes.
const HALF: [[f32; 4]; 2] =
    [[0.035_832_79, 0.272_040_14, 0.572_057_2, 0.827_124_8], [0.134_090_14, 0.424_324_87, 0.706_292_14, 0.941_503_1]];

/// Doubles or halves the sample rate.
#[derive(Debug, Clone, Copy, Default)]
struct Half {
    x: [[f32; 4]; 2],
    y: [[f32; 4]; 2],
}

impl Half {
    fn row(&mut self, k: usize, x: f32) -> f32 {
        let mut v = x;
        for (i, a) in HALF[k].iter().enumerate() {
            let y = flush(a * (v - self.y[k][i]) + self.x[k][i]);
            (self.x[k][i], self.y[k][i]) = (v, y);
            v = y;
        }
        v
    }

    fn up(&mut self, x: f32) -> [f32; 2] {
        [self.row(0, x), self.row(1, x)]
    }

    fn down(&mut self, x: [f32; 2]) -> f32 {
        // the later of the two goes through the row without the delay
        0.5 * (self.row(0, x[1]) + self.row(1, x[0]))
    }
}

/// A one-pole filter's memory.
#[derive(Debug, Clone, Copy, Default)]
struct One(f32);

impl One {
    fn low(&mut self, x: f32, c: f32) -> f32 {
        self.0 = flush(self.0 + c * (x - self.0));
        self.0
    }

    fn high(&mut self, x: f32, c: f32) -> f32 {
        x - self.low(x, c)
    }
}

fn coef(hz: f32, sr: f32) -> f32 {
    1.0 - (-TAU * hz / sr).exp()
}

/// `tanh`, near enough and smooth.
fn soft(x: f32) -> f32 {
    let x = x.clamp(-4.5, 4.5);
    let x2 = x * x;
    (x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2))) / (135_135.0 + x2 * (62_370.0 + x2 * (3_150.0 + 28.0 * x2))))
        .clamp(-1.0, 1.0)
}

/// A valve: it gives way sooner on one side than on the other.
fn valve(x: f32) -> f32 {
    const BIAS: f32 = 0.35;
    const REST: f32 = 0.336_375_54;
    (soft(x + BIAS) - REST) * 1.127_6
}

/// How one amplifier is built.
struct Build {
    /// Gain into it in dB with the knob down and up.
    gain: (f32, f32),
    /// What the first stage lets through: lowest Hz, and the hump it adds
    /// (Hz, dB).
    tight: f32,
    hump: (f32, f32),
    /// Gains into the second and the third stage (0: there is none).
    second: f32,
    third: f32,
    /// How hard the power stage is driven.
    power: f32,
    /// How far the supply gives way, 0–1.
    sag: f32,
    /// Tone controls: R1, R2, R3, R4 (kΩ), C1 (pF), C2 and C3 (nF).
    stack: [f32; 7],
    /// Level that makes them all as loud.
    level: f32,
}

const FENDER: [f32; 7] = [250.0, 1000.0, 25.0, 56.0, 250.0, 20.0, 20.0];
const MARSHALL: [f32; 7] = [220.0, 1000.0, 22.0, 33.0, 470.0, 22.0, 22.0];

const BUILDS: [Build; 4] = [
    Build {
        gain: (-28.0, 12.0),
        tight: 60.0,
        hump: (700.0, 0.0),
        second: 0.0,
        third: 0.0,
        power: 3.6,
        sag: 0.25,
        stack: FENDER,
        level: 0.85,
    },
    Build {
        gain: (-8.0, 28.0),
        tight: 110.0,
        hump: (800.0, 3.0),
        second: 3.0,
        third: 0.0,
        power: 2.6,
        sag: 0.4,
        stack: MARSHALL,
        level: 0.25,
    },
    Build {
        gain: (0.0, 38.0),
        tight: 190.0,
        hump: (900.0, 6.0),
        second: 4.0,
        third: 2.5,
        power: 1.8,
        sag: 0.25,
        stack: MARSHALL,
        level: 0.18,
    },
    Build {
        gain: (-4.0, 30.0),
        tight: 25.0,
        hump: (600.0, 2.0),
        second: 1.2,
        third: 0.0,
        power: 1.6,
        sag: 0.3,
        stack: FENDER,
        level: 0.38,
    },
];

/// The bass, middle and treble knobs: one network of a few parts, in which
/// each knob moves the others, as they do in the real thing.
#[derive(Debug, Clone, Copy, Default)]
struct Stack {
    b: [f64; 4],
    a: [f64; 3],
    z: [f64; 3],
}

impl Stack {
    /// `parts` with the knobs at `b`, `m` and `t` (0–1).
    fn set(&mut self, parts: &[f32; 7], b: f32, m: f32, t: f32, sr: f32) {
        let p = parts.map(f64::from);
        let (r1, r2, r3, r4) = (p[0] * 1e3, p[1] * 1e3, p[2] * 1e3, p[3] * 1e3);
        let (c1, c2, c3) = (p[4] * 1e-12, p[5] * 1e-9, p[6] * 1e-9);
        let (t, m) = (f64::from(t), f64::from(m));
        // (the bass knob is a logarithmic one)
        let l = (3.4 * (f64::from(b) - 1.0)).exp();
        let c123 = c1 * c2 * c3;
        let b1 = t * c1 * r1 + m * c3 * r3 + l * (c1 * r2 + c2 * r2) + c1 * r3 + c2 * r3;
        let b2 = t * (c1 * c2 * r1 * r4 + c1 * c3 * r1 * r4) - m * m * (c1 * c3 * r3 * r3 + c2 * c3 * r3 * r3)
            + m * (c1 * c3 * r1 * r3 + c1 * c3 * r3 * r3 + c2 * c3 * r3 * r3)
            + l * (c1 * c2 * r1 * r2 + c1 * c2 * r2 * r4 + c1 * c3 * r2 * r4)
            + l * m * (c1 * c3 * r2 * r3 + c2 * c3 * r2 * r3)
            + c1 * c2 * r1 * r3
            + c1 * c2 * r3 * r4
            + c1 * c3 * r3 * r4;
        let b3 = l * m * c123 * (r1 * r2 * r3 + r2 * r3 * r4) - m * m * c123 * (r1 * r3 * r3 + r3 * r3 * r4)
            + m * c123 * (r1 * r3 * r3 + r3 * r3 * r4)
            + t * c123 * r1 * r3 * r4
            - t * m * c123 * r1 * r3 * r4
            + t * l * c123 * r1 * r2 * r4;
        let a1 = c1 * r1 + c1 * r3 + c2 * r3 + c2 * r4 + c3 * r4 + m * c3 * r3 + l * (c1 * r2 + c2 * r2);
        let a2 = m * (c1 * c3 * r1 * r3 - c2 * c3 * r3 * r4 + c1 * c3 * r3 * r3 + c2 * c3 * r3 * r3)
            + l * m * (c1 * c3 * r2 * r3 + c2 * c3 * r2 * r3)
            - m * m * (c1 * c3 * r3 * r3 + c2 * c3 * r3 * r3)
            + l * (c1 * c2 * r2 * r4 + c1 * c2 * r1 * r2 + c1 * c3 * r2 * r4 + c2 * c3 * r2 * r4)
            + c1 * c2 * r1 * r4
            + c1 * c3 * r1 * r4
            + c1 * c2 * r3 * r4
            + c1 * c2 * r1 * r3
            + c1 * c3 * r3 * r4
            + c2 * c3 * r3 * r4;
        let a3 = l * m * c123 * (r1 * r2 * r3 + r2 * r3 * r4) - m * m * c123 * (r1 * r3 * r3 + r3 * r3 * r4)
            + m * c123 * (r3 * r3 * r4 + r1 * r3 * r3 - r1 * r3 * r4)
            + l * c123 * r1 * r2 * r4
            + c123 * r1 * r3 * r4;
        // from s to z
        let c = 2.0 * f64::from(sr);
        let (c2, c3) = (c * c, c * c * c);
        let d = 1.0 + a1 * c + a2 * c2 + a3 * c3;
        self.b = [
            (b1 * c + b2 * c2 + b3 * c3) / d,
            (b1 * c - b2 * c2 - 3.0 * b3 * c3) / d,
            (-b1 * c - b2 * c2 + 3.0 * b3 * c3) / d,
            (-b1 * c + b2 * c2 - b3 * c3) / d,
        ];
        self.a = [
            (3.0 + a1 * c - a2 * c2 - 3.0 * a3 * c3) / d,
            (3.0 - a1 * c - a2 * c2 + 3.0 * a3 * c3) / d,
            (1.0 - a1 * c + a2 * c2 - a3 * c3) / d,
        ];
    }

    fn gain(&self, hz: f32, sr: f32) -> f32 {
        let w = f64::from(TAU * hz / sr);
        let size = |k: [f64; 4]| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, k) in k.iter().enumerate() {
                let (s, c) = (w * i as f64).sin_cos();
                (re, im) = (re + k * c, im - k * s);
            }
            re.hypot(im)
        };
        (size(self.b) / size([1.0, self.a[0], self.a[1], self.a[2]])) as f32
    }

    fn next(&mut self, x: f32) -> f32 {
        let x = f64::from(x);
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y + self.z[2];
        self.z[2] = self.b[3] * x - self.a[2] * y;
        if self.z[0].abs() < 1e-30 {
            self.z = [0.0; 3];
        }
        y as f32
    }
}

/// Echoes inside a cabinet and off the floor: samples at 48 kHz, level.
const TAPS: [[(f32, f32); 5]; 4] = [
    [(11.3, 0.17), (23.9, -0.14), (41.2, 0.10), (67.7, -0.07), (103.1, 0.05)],
    [(9.1, -0.16), (17.3, 0.15), (38.9, -0.10), (59.3, 0.08), (91.7, -0.05)],
    [(8.3, -0.20), (19.7, 0.17), (31.1, 0.12), (53.9, -0.10), (83.3, 0.07)],
    [(14.9, 0.14), (33.7, -0.12), (61.1, 0.08), (97.3, -0.06), (141.7, 0.04)],
];
/// Samples a cabinet remembers.
const ROOM: usize = 1024;

/// One side.
#[derive(Debug, Clone, Copy)]
struct Side {
    input: [One; 2],
    hump: Biquad,
    up: [Half; 2],
    down: [Half; 2],
    /// Between the stages: what lets no direct current through, and what
    /// dulls it.
    dc: [One; 3],
    dull: [One; 3],
    stack: Stack,
    presence: Biquad,
    load: f32,
    cab: [Biquad; 7],
    line: [f32; ROOM],
    out: One,
}

impl Side {
    fn new() -> Side {
        Side {
            input: Default::default(),
            hump: Biquad::default(),
            up: Default::default(),
            down: Default::default(),
            dc: Default::default(),
            dull: Default::default(),
            stack: Stack::default(),
            presence: Biquad::default(),
            load: 0.0,
            cab: Default::default(),
            line: [0.0; ROOM],
            out: One::default(),
        }
    }
}

/// A guitar amplifier. Params: a place in [`AMPS`], gain (0–1), bass,
/// middle, treble, presence (0–1), a place in [`CABS`], microphone (0 at the
/// edge of the speaker – 1 at its middle), level (dB), mix (0–1).
#[derive(Debug, Clone)]
pub struct Amp {
    side: [Side; 2],
    at: usize,
    /// Both sides have been the same so far: one is enough.
    twin: bool,
    /// Knobs the filters are set to.
    set: [f32; 8],
}

impl Default for Amp {
    fn default() -> Self {
        Amp { side: [Side::new(), Side::new()], at: 0, twin: true, set: [f32::NAN; 8] }
    }
}

impl Amp {
    fn tune(&mut self, p: &[f32], sr: f32) {
        let now = [p[0], p[2], p[3], p[4], p[5], p[6], p[7], sr];
        if now == self.set {
            return;
        }
        self.set = now;
        let b = &BUILDS[(p[0].round().max(0.0) as usize).min(BUILDS.len() - 1)];
        let mic = p[7].clamp(0.0, 1.0);
        for s in &mut self.side {
            s.hump.peak(b.hump.0, b.hump.1, 0.5, sr);
            s.stack.set(&b.stack, p[2].clamp(0.0, 1.0), p[3].clamp(0.0, 1.0), p[4].clamp(0.0, 1.0), sr);
            s.presence.high_shelf(3000.0, 10.0 * p[5].clamp(0.0, 1.0) - 2.0, sr);
            let c = &mut s.cab;
            match p[6].round() as i32 {
                1 => {
                    c[0].high_pass(85.0, sr);
                    c[1].peak(130.0, 3.0, 1.0, sr);
                    c[2].peak(450.0, -2.5, 0.8, sr);
                    c[3].peak(2300.0, 2.0 + 3.0 * mic, 0.9, sr);
                }
                2 => {
                    c[0].high_pass(78.0, sr);
                    c[1].peak(120.0, 3.5, 1.1, sr);
                    c[2].peak(480.0, -3.5, 0.8, sr);
                    c[3].peak(2600.0, 2.0 + 4.0 * mic, 1.0, sr);
                }
                4 => {
                    c[0].high_pass(42.0, sr);
                    c[1].peak(75.0, 3.0, 1.0, sr);
                    c[2].peak(350.0, -2.5, 0.7, sr);
                    c[3].peak(1800.0, 1.0 + 4.0 * mic, 0.9, sr);
                }
                _ => {
                    c[0].high_pass(72.0, sr);
                    c[1].peak(112.0, 5.0, 1.3, sr);
                    c[2].peak(420.0, -4.5, 0.8, sr);
                    c[3].peak(2900.0, 2.5 + 4.5 * mic, 1.1, sr);
                }
            }
            let small = if p[6].round() as i32 == 4 { 0.8 } else { 1.0 };
            let top = small * (3600.0 + 2000.0 * mic);
            // it falls steeply past the cone's last resonance
            c[4].peak(top * 1.28, -7.0, 2.2, sr);
            c[5].low_pass_q(top, 0.95, sr);
            c[6].low_pass_q(top * 1.15, 0.75, sr);
        }
    }

    /// The tone it gives a quiet sound with its knobs at `p`, in dB at each of
    /// `hz`, 0 in the middle.
    pub fn tone(p: &[f32], hz: &[f32]) -> Vec<f32> {
        const SR: f32 = 48_000.0;
        let mut amp = Amp::default();
        amp.tune(p, SR);
        let s = &amp.side[0];
        let cab = p[6].round() > 0.0;
        let at = |hz: f32| {
            let knobs = s.hump.gain(hz, SR) * s.stack.gain(hz, SR) * s.presence.gain(hz, SR);
            let box_ = if cab { s.cab.iter().map(|c| c.gain(hz, SR)).product() } else { 1.0 };
            20.0 * (knobs * box_).max(1e-6).log10()
        };
        hz.iter().map(|f| at(*f) + 8.0).collect()
    }

    /// Processes a block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], p: &[f32], sr: f32) {
        self.tune(p, sr);
        if self.twin && l != r {
            self.twin = false;
            self.side[1] = self.side[0];
        }
        let kind = (p[0].round().max(0.0) as usize).min(BUILDS.len() - 1);
        let b = &BUILDS[kind];
        let cab = (p[6].round().max(0.0) as usize).min(CABS.len() - 1);
        let knob = p[1].clamp(0.0, 1.0);
        let gain = db_gain(b.gain.0 + (b.gain.1 - b.gain.0) * knob);
        let level = db_gain(p[8]) * b.level * if cab == 0 { 0.7 } else { 1.0 };
        let mix = p[9].clamp(0.0, 1.0);
        let fast = sr * 4.0;
        let (tight, dc, sag) = (coef(b.tight, sr), coef(22.0, fast), coef(9.0, sr));
        let dull = [coef(9000.0, fast), coef(7500.0, fast), coef(9500.0, fast)];
        let (end, scale) = (coef(12.0, sr), sr / 48_000.0);
        let (start, n) = (self.at, l.len());
        let sides = if self.twin { 1 } else { 2 };
        for (buf, s) in [&mut *l, &mut *r].into_iter().zip(&mut self.side).take(sides) {
            let mut at = start;
            for x in buf.iter_mut() {
                let dry = *x;
                let y = s.input[0].high(dry, tight);
                let y = s.hump.process(y) * gain;
                let [a, c] = s.up[0].up(y);
                let mut y = [0.0; 2];
                for (k, v) in [a, c].into_iter().enumerate() {
                    let mut pair = s.up[1].up(v);
                    for v in &mut pair {
                        let mut u = s.dc[0].high(valve(*v), dc);
                        if b.second > 0.0 {
                            // (each stage turns the wave over, so that both
                            // sides give way)
                            u = s.dull[0].low(u, dull[0]) * -b.second * (0.6 + 0.8 * knob);
                            u = s.dc[1].high(valve(u), dc);
                        }
                        if b.third > 0.0 {
                            u = s.dull[1].low(u, dull[1]) * -b.third;
                            u = s.dc[2].high(valve(u), dc);
                        }
                        *v = s.dull[2].low(u, dull[2]);
                    }
                    y[k] = s.down[1].down(pair);
                }
                let y = s.down[0].down(y);
                // the knobs, then the power stage: the harder it works, the
                // less its supply gives
                let y = s.stack.next(y) * 3.0;
                let give = 1.0 / (1.0 + b.sag * 1.6 * s.load);
                let y = soft(y * b.power * give) * give.sqrt();
                s.load += sag * (y.abs() - s.load);
                let mut y = s.presence.process(y);
                if cab > 0 {
                    y = s.cab[0].process(y);
                    s.line[at] = y;
                    for (d, g) in TAPS[cab - 1] {
                        let d = d * scale;
                        let i = d as usize;
                        let f = d - i as f32;
                        let old = |i: usize| s.line[(at + ROOM - i) % ROOM];
                        y += g * (old(i) * (1.0 - f) + old(i + 1) * f);
                    }
                    for c in &mut s.cab[1..] {
                        y = c.process(y);
                    }
                }
                let y = s.out.high(y, end) * level;
                *x = flush(dry * (1.0 - mix) + y * mix);
                at = (at + 1) % ROOM;
            }
        }
        if self.twin {
            r.copy_from_slice(l);
        }
        self.at = (start + n) % ROOM;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;
    const KNOBS: [f32; 10] = [1.0, 0.5, 0.5, 0.5, 0.5, 0.4, 3.0, 0.5, 0.0, 1.0];

    fn sine(hz: f32, level: f32) -> Vec<f32> {
        (0..24_000).map(|i| level * (TAU * hz * i as f32 / SR).sin()).collect()
    }

    fn play(x: &[f32], p: &[f32]) -> Vec<f32> {
        let (mut amp, mut l, mut r) = (Amp::default(), x.to_vec(), x.to_vec());
        for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            amp.process(l, r, p, SR);
        }
        assert_eq!(l, r);
        l
    }

    fn at(x: &[f32], hz: f32) -> f32 {
        let x = &x[4800..];
        let (mut c, mut s) = (0.0f32, 0.0f32);
        for (i, v) in x.iter().enumerate() {
            let (sin, cos) = (TAU * (hz * i as f32 / SR).fract()).sin_cos();
            (c, s) = (c + v * cos, s + v * sin);
        }
        2.0 * c.hypot(s) / x.len() as f32
    }

    #[test]
    fn it_clips_more_the_more_it_is_driven() {
        let grit = |kind: f32, gain: f32| {
            let y = play(&sine(200.0, 0.1), &[&[kind, gain], &KNOBS[2..6], &[0.0], &KNOBS[7..]].concat());
            at(&y, 600.0) / at(&y, 200.0)
        };
        assert!(grit(0.0, 0.1) < 0.02, "{}", grit(0.0, 0.1));
        assert!(grit(1.0, 0.2) > grit(0.0, 0.2) * 2.0);
        assert!(grit(2.0, 0.6) > 0.15 && grit(0.0, 0.9) > grit(0.0, 0.3));
    }

    #[test]
    fn the_clean_one_is_clean() {
        // two loud notes at once add nothing of their own up to half way
        let x: Vec<f32> = sine(330.0, 0.12).iter().zip(sine(440.0, 0.12)).map(|(a, b)| a + b).collect();
        let y = play(&x, &[0.0, 0.4, 0.5, 0.5, 0.5, 0.4, 0.0, 0.5, 0.0, 1.0]);
        for hz in [110.0, 220.0, 550.0, 770.0, 990.0] {
            assert!(at(&y, hz) < at(&y, 440.0) * 0.03, "{hz}: {}", at(&y, hz) / at(&y, 440.0));
        }
    }

    #[test]
    fn what_it_adds_is_in_tune() {
        // a high note through the most gain there is: what folds back from
        // above stays far below the note
        let y = play(&sine(3000.0, 0.3), &[2.0, 1.0, 0.5, 0.5, 0.5, 0.4, 0.0, 0.5, 0.0, 1.0]);
        for hz in [1000.0, 2000.0, 4000.0, 5000.0] {
            assert!(at(&y, hz) < at(&y, 3000.0) * 0.05, "{hz}: {}", at(&y, hz) / at(&y, 3000.0));
        }
    }

    #[test]
    fn a_cabinet_takes_the_top_off_and_its_picture_says_so() {
        let quiet = |hz: f32, cab: f32| {
            let mut p = KNOBS;
            (p[0], p[1], p[6]) = (0.0, 0.1, cab);
            at(&play(&sine(hz, 0.002), &p), hz)
        };
        assert!(quiet(9000.0, 3.0) < quiet(2500.0, 3.0) * 0.06);
        assert!(quiet(9000.0, 0.0) > quiet(2500.0, 0.0) * 0.5);
        let mut p = KNOBS;
        p[0] = 0.0;
        for cab in [0.0, 1.0, 2.0, 3.0, 4.0] {
            p[6] = cab;
            let t = Amp::tone(&p, &[110.0, 400.0, 2500.0, 9000.0]);
            let real = [110.0, 400.0, 2500.0, 9000.0].map(|hz| 20.0 * quiet(hz, cab).log10());
            for i in 1..4 {
                // (the picture leaves the echoes in the box out)
                let (a, b) = (t[i] - t[0], real[i] - real[0]);
                assert!((a - b).abs() < 7.0, "cab {cab}: {a} {b}");
            }
        }
    }

    #[test]
    fn two_sides_go_their_own_way_once_they_differ() {
        let (x, y) = (sine(200.0, 0.1), sine(330.0, 0.1));
        let (mut amp, mut l, mut r) = (Amp::default(), x.clone(), x.clone());
        r[12_000..].copy_from_slice(&y[12_000..]);
        for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            amp.process(l, r, &KNOBS, SR);
        }
        assert_eq!(l, play(&x, &KNOBS));
        assert_eq!(l[..11_968], r[..11_968]);
        assert!(at(&r[12_000..], 330.0) > 10.0 * at(&l[12_000..], 330.0));
        // silence in, silence out
        assert!(play(&[0.0; 4800], &KNOBS).iter().all(|x| x.abs() < 1e-6));
    }
}
