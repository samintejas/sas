//! How long the cycles of a sound are: the pitch a tuner shows, and what
//! makes a scope stand still.

use crate::fft::{C, Fft, power};

/// The lowest and highest pitch found, in Hz.
pub const RANGE: (f64, f64) = (24.0, 4_000.0);

/// Finds the cycle of a sound in windows of one size. It allocates.
pub struct Pitch {
    fft: Fft,
    n: usize,
}

impl Pitch {
    /// For windows of `n` samples (a power of two); a cycle longer than half
    /// of one is not found.
    pub fn new(n: usize) -> Pitch {
        Pitch { fft: Fft::new(n * 2), n }
    }

    /// Samples in one cycle of the last window of `x`, at `rate`; `None`
    /// for silence, noise and chords without a common one.
    pub fn period(&self, x: &[f32], rate: f64) -> Option<f64> {
        let x = &x[x.len().checked_sub(self.n)?..];
        let mean = x.iter().sum::<f32>() / self.n as f32;
        let mut f: Vec<C> = x.iter().map(|v| (v - mean, 0.0)).collect();
        let mut square = f.iter().map(|v| v.0 * v.0).sum::<f32>() * 2.0;
        if !square.is_finite() || square < self.n as f32 * 1e-8 {
            return None;
        }
        // how like itself it is, moved by each lag: 1 is the same again
        let ends: Vec<f32> = f.iter().map(|v| v.0 * v.0).collect();
        f.resize(self.n * 2, (0.0, 0.0));
        self.fft.forward(&mut f);
        f.iter_mut().for_each(|v| *v = (power(*v), 0.0));
        self.fft.forward(&mut f);
        let scale = 1.0 / (2 * self.n) as f32;
        let like: Vec<f32> = (0..self.n / 2)
            .map(|lag| {
                if lag > 0 {
                    square -= ends[lag - 1] + ends[self.n - lag];
                }
                2.0 * f[lag].0 * scale / square.max(1e-12)
            })
            .collect();
        let (short, long) = ((rate / RANGE.1).max(2.0) as usize, (rate / RANGE.0) as usize);
        let end = long.min(like.len() - 2);
        // past the first dip, or every lag near none would do
        let from = like.iter().position(|v| *v < 0.0)?.max(short);
        let peaks: Vec<usize> = (from..end).filter(|i| like[*i] > like[i - 1] && like[*i] >= like[i + 1]).collect();
        let best = peaks.iter().map(|i| like[*i]).fold(0.0, f32::max);
        if best < 0.8 {
            return None;
        }
        // the first that is about as good: twice the cycle is one too
        let i = *peaks.iter().find(|i| like[**i] >= best * 0.93)?;
        let (a, b, c) = (like[i - 1] as f64, like[i] as f64, like[i + 1] as f64);
        let bend = a - 2.0 * b + c;
        Some(i as f64 + if bend < 0.0 { 0.5 * (a - c) / bend } else { 0.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_finds_the_pitch_of_what_has_one() {
        let p = Pitch::new(4096);
        let sr = 48_000.0;
        for hz in [41.2, 110.0, 440.0, 987.77, 2500.0] {
            for saw in [false, true] {
                let x: Vec<f32> = (0..5000)
                    .map(|i| {
                        let t = (i as f64 * hz / sr) % 1.0;
                        (if saw { t * 2.0 - 1.0 } else { (t * std::f64::consts::TAU).sin() }) as f32 * 0.3
                    })
                    .collect();
                let got = sr / p.period(&x, sr).unwrap();
                assert!((1200.0 * (got / hz).log2()).abs() < 8.0, "{hz} {saw}: {got}");
            }
        }
        let mut s = 1u32;
        let noise: Vec<f32> = (0..4096)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 16) as f32 / 32_768.0 - 1.0
            })
            .collect();
        assert_eq!(p.period(&noise, sr), None);
        assert_eq!(p.period(&[0.0; 4096], sr), None);
        assert_eq!(p.period(&[0.5; 10], sr), None);
    }
}
