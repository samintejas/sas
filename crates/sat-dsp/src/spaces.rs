//! Impulse responses: what a space answers to a single click. Three are
//! recordings of real rooms, the others are worked out here (see
//! `spaces/README.md`).

use core::f32::consts::{PI, TAU};
use std::sync::{Arc, OnceLock};

use crate::Noise;

/// The built-in spaces, then `wav`: the module's own sound.
pub const SPACES: &[&str] = &["bedroom", "tunnel", "church", "hall", "cathedral", "plate", "spring", "wav"];

/// The recorded ones, in the order of [`SPACES`].
const RECORDED: [&[u8]; 3] = [
    include_bytes!("../spaces/bedroom.wav"),
    include_bytes!("../spaces/tunnel.wav"),
    include_bytes!("../spaces/church.wav"),
];

/// The rate of the spaces that are worked out.
const RATE: f32 = 48_000.0;

/// An impulse response in stereo.
#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    /// Its sample rate in Hz.
    pub rate: f32,
    /// Left channel.
    pub l: Vec<f32>,
    /// Right channel, as long as `l`.
    pub r: Vec<f32>,
}

impl Space {
    /// Built-in space `i` of [`SPACES`], made the first time it is asked for.
    pub fn built_in(i: usize) -> Arc<Space> {
        const N: usize = SPACES.len() - 1;
        static MADE: [OnceLock<Arc<Space>>; N] = [const { OnceLock::new() }; N];
        let i = i.min(N - 1);
        let make = || match RECORDED.get(i) {
            Some(file) => read(file),
            None => match SPACES[i] {
                "hall" => room(2.6, 1.0, 0.012, 9000.0, 1800.0, 11),
                "cathedral" => room(6.5, 1.6, 0.05, 6500.0, 900.0, 12),
                "plate" => plate(),
                _ => spring(),
            },
        };
        MADE[i].get_or_init(|| Arc::new(make())).clone()
    }
}

/// One of the recordings: 16 bit stereo, samples from byte 44.
fn read(file: &[u8]) -> Space {
    let rate = u32::from_le_bytes([file[24], file[25], file[26], file[27]]) as f32;
    let at = |f: &[u8], i: usize| i16::from_le_bytes([f[i], f[i + 1]]) as f32 / 32_768.0;
    let (l, r) = file[44..].chunks_exact(4).map(|f| (at(f, 0), at(f, 2))).unzip();
    Space { rate, l, r }
}

/// A big room: first echoes off the walls, `far` times as far apart as a
/// hall's, then a tail falling 60 dB in `secs` that builds up over `build`
/// seconds and darkens from `top` to `end` Hz.
fn room(secs: f32, far: f32, build: f32, top: f32, end: f32, seed: u32) -> Space {
    let n = (secs * 1.05 * RATE) as usize;
    let side = |s: u32| {
        let mut noise = Noise::new(seed * 97 + s);
        let (mut a, mut b, mut low) = (0.0f32, 0.0f32, 0.0f32);
        let mut out: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / RATE;
                let hz = end + (top - end) * (-5.0 * t / secs).exp();
                let k = 1.0 - (-TAU * hz / RATE).exp();
                a += k * (noise.sample() - a);
                b += k * (a - b);
                low += 0.004 * (b - low);
                // a darker tail of the same noise is quieter: make up for it
                let level = (top / hz).sqrt();
                let env = (-6.908 * t / secs).exp() * (1.0 - (-t / build).exp());
                (b - 0.7 * low) * level * env
            })
            .collect();
        // the walls, each echo a short smear
        for e in 0..14 {
            let t = far * (0.004 + 0.0065 * e as f32 + 0.0045 * noise.sample().abs());
            let g = 0.55 * (-(e as f32) * 0.16).exp() * if noise.sample() > 0.0 { 1.0 } else { -1.0 };
            let at = (t * RATE) as usize;
            for (j, x) in out.iter_mut().skip(at).take(40).enumerate() {
                *x += g * (-(j as f32) / 7.0).exp() * if j == 0 { 1.0 } else { 0.5 * noise.sample() };
            }
        }
        out
    };
    Space { rate: RATE, l: side(1), r: side(2) }
}

/// A steel plate: its bending modes, heard at two places. They lie equally
/// dense all the way up, so it is bright and has no early echoes.
fn plate() -> Space {
    const SECS: f32 = 3.0;
    let n = (SECS * RATE) as usize;
    let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
    // 2 m x 1 m, thin: f = c (m²/a² + n²/b²)
    let (a, b, c) = (2.0f32, 1.0f32, 4.0f32);
    let at = |p: (f32, f32), m: f32, k: f32| (PI * m * p.0).sin() * (PI * k * p.1).sin();
    let (hit, left, right) = ((0.41, 0.37), (0.13, 0.69), (0.83, 0.57));
    // pitch, and its level on the left and the right
    let mut modes: Vec<[f32; 3]> = Vec::new();
    for (m, k) in (1..=100).flat_map(|m| (1..=50).map(move |k| (m as f32, k as f32))) {
        let hz = c * (m * m / (a * a) + k * k / (b * b));
        let g = at(hit, m, k);
        if (40.0..10_000.0).contains(&hz) {
            modes.push([hz, g * at(left, m, k), g * at(right, m, k)]);
        }
    }
    modes.sort_by(|a, b| a[0].total_cmp(&b[0]));
    // the highs die sooner
    let secs = |hz: f32| 2.9 / (1.0 + hz / 2600.0);
    // eight at a time
    for lane in modes.chunks(8) {
        let (mut x, mut y) = ([0.0f32; 8], [0.0f32; 8]);
        let (mut s, mut co, mut gl, mut gr) = ([0.0f32; 8], [0.0f32; 8], [0.0f32; 8], [0.0f32; 8]);
        for (j, [hz, a, b]) in lane.iter().enumerate() {
            let fall = (-6.908 / (secs(*hz) * RATE)).exp();
            let (sin, cos) = (TAU * hz / RATE).sin_cos();
            (x[j], s[j], co[j], gl[j], gr[j]) = (1.0, sin * fall, cos * fall, *a, *b);
        }
        // down to -70 dB
        let len = ((secs(lane[0][0]) * 1.17 * RATE) as usize).min(n);
        for (l, r) in l[..len].iter_mut().zip(&mut r[..len]) {
            let (mut a, mut b) = (0.0, 0.0);
            for j in 0..8 {
                let (p, q) = (x[j], y[j]);
                x[j] = p * co[j] - q * s[j];
                y[j] = p * s[j] + q * co[j];
            }
            for j in 0..8 {
                a += y[j] * gl[j];
                b += y[j] * gr[j];
            }
            *l += a;
            *r += b;
        }
    }
    Space { rate: RATE, l, r }
}

/// A spring tank: in each spring a click runs to and fro, its lows slower
/// than its highs, so every echo is a drip.
fn spring() -> Space {
    let n = (2.6 * RATE) as usize;
    let coil = |secs: f32, fall: f32, seed: u32| {
        let mut noise = Noise::new(seed);
        let mut out = vec![0.0f32; n];
        let mut wave = vec![0.0f32; (0.3 * RATE) as usize];
        wave[0] = 1.0;
        let smear = |w: &mut [f32], times: usize| {
            // all-passes stretched over four samples spread a click's pitches
            for _ in 0..times {
                let (mut x4, mut y4) = ([0.0f32; 4], [0.0f32; 4]);
                for s in w.chunks_exact_mut(4) {
                    for j in 0..4 {
                        let y = crate::flush(0.62 * s[j] + x4[j] - 0.62 * y4[j]);
                        (x4[j], y4[j]) = (s[j], y);
                        s[j] = y;
                    }
                }
            }
        };
        smear(&mut wave, 60);
        let mut g = 1.0f32;
        for e in 0..40 {
            let at = ((secs * (1.0 + 2.0 * e as f32)) * (1.0 + 0.004 * noise.sample()) * RATE) as usize;
            if at >= n || g.abs() < 1e-3 {
                break;
            }
            for (o, w) in out[at..].iter_mut().zip(&wave) {
                *o += w * g;
            }
            // each way back smears it more and loses highs
            smear(&mut wave, 16);
            let mut low = 0.0;
            for w in &mut wave {
                low += 0.55 * (*w - low);
                *w = low;
            }
            g *= -fall;
        }
        // a tank lets little through above 5 kHz
        let mut z = [0.0f32; 2];
        for x in &mut out {
            z[0] += 0.42 * (*x - z[0]);
            z[1] += 0.42 * (z[0] - z[1]);
            *x = z[1];
        }
        out
    };
    let (a, b, c) = (coil(0.0165, 0.82, 1), coil(0.0205, 0.8, 2), coil(0.0235, 0.78, 3));
    let mix = |x: f32, y: f32, z: f32| {
        a.iter().zip(&b).zip(&c).map(|((p, q), s)| p * x + q * y + s * z).collect::<Vec<f32>>()
    };
    Space { rate: RATE, l: mix(1.0, 0.25, 0.7), r: mix(0.25, 1.0, -0.7) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_space_rings_out_in_stereo() {
        for (i, name) in SPACES[..SPACES.len() - 1].iter().enumerate() {
            let s = Space::built_in(i);
            assert_eq!(s.l.len(), s.r.len(), "{name}");
            let power = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
            let n = s.l.len();
            let (all, end) = (power(&s.l) + power(&s.r), power(&s.l[n * 9 / 10..]) + power(&s.r[n * 9 / 10..]));
            assert!(all.is_finite() && all > 0.0, "{name}");
            assert!(end < all * 1e-3, "{name} does not stop: {}", end / all);
            let both: f32 = s.l.iter().zip(&s.r).map(|(a, b)| a * b).sum();
            assert!(both.abs() < 0.95 * (power(&s.l) * power(&s.r)).sqrt(), "{name} is mono");
        }
    }
}
