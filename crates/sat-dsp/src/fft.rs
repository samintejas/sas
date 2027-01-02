//! A fast Fourier transform, for offline work on sounds (stretching,
//! transcribing) and for convolving live: only making a plan allocates.

/// A complex number (real, imaginary).
pub type C = (f32, f32);

/// `a * b`.
pub fn mul(a: C, b: C) -> C {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

/// `a * conj(b)`.
pub fn mul_conj(a: C, b: C) -> C {
    (a.0 * b.0 + a.1 * b.1, a.1 * b.0 - a.0 * b.1)
}

/// The square of a number's size.
pub fn power(a: C) -> f32 {
    a.0 * a.0 + a.1 * a.1
}

/// Transforms of one power-of-two length, with their constants worked out.
#[derive(Debug, Clone)]
pub struct Fft {
    n: usize,
    /// Twiddles of every stage, one after the other (1 + 2 + 4 + ...).
    tw: Vec<C>,
    rev: Vec<u32>,
}

impl Fft {
    /// A plan for transforms of `n` numbers, a power of two of at least 2.
    pub fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two() && n >= 2, "fft of {n}");
        let mut tw = Vec::with_capacity(n);
        let mut half = 1;
        while half < n {
            for k in 0..half {
                let a = -core::f64::consts::PI * k as f64 / half as f64;
                tw.push((a.cos() as f32, a.sin() as f32));
            }
            half *= 2;
        }
        let bits = n.trailing_zeros();
        let rev = (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect();
        Fft { n, tw, rev }
    }

    /// The length it transforms.
    pub fn size(&self) -> usize {
        self.n
    }

    /// The transform of `x`, in place.
    pub fn forward(&self, x: &mut [C]) {
        assert_eq!(x.len(), self.n);
        for (i, &j) in self.rev.iter().enumerate() {
            if i < j as usize {
                x.swap(i, j as usize);
            }
        }
        let mut half = 1;
        while half < self.n {
            let tw = &self.tw[half - 1..2 * half - 1];
            for block in x.chunks_exact_mut(2 * half) {
                let (lo, hi) = block.split_at_mut(half);
                for ((p, q), w) in lo.iter_mut().zip(hi).zip(tw) {
                    let v = mul(*q, *w);
                    *q = (p.0 - v.0, p.1 - v.1);
                    *p = (p.0 + v.0, p.1 + v.1);
                }
            }
            half *= 2;
        }
    }

    /// The inverse of [`Fft::forward`], in place, scaled to undo it.
    pub fn inverse(&self, x: &mut [C]) {
        // the forward transform with real and imaginary swapped
        x.iter_mut().for_each(|c| *c = (c.1, c.0));
        self.forward(x);
        let g = 1.0 / self.n as f32;
        x.iter_mut().for_each(|c| *c = (c.1 * g, c.0 * g));
    }
}

/// A periodic Hann window of `n` points.
pub fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| (core::f64::consts::PI * i as f64 / n as f64).sin().powi(2) as f32).collect()
}

/// Splits the transform of `a + ib` (two real signals) at bin `k` into
/// the transforms of `a` and of `b`.
pub fn split(x: &[C], k: usize) -> (C, C) {
    let n = x.len();
    let (p, q) = (x[k], x[(n - k) % n]);
    let a = ((p.0 + q.0) * 0.5, (p.1 - q.1) * 0.5);
    let b = ((p.1 + q.1) * 0.5, (q.0 - p.0) * 0.5);
    (a, b)
}

/// The other way round: bins `k` and `n - k` of `a + ib` from bin `k` of
/// the transforms of the real signals `a` and `b`.
pub fn join(x: &mut [C], k: usize, a: C, b: C) {
    let n = x.len();
    x[k] = (a.0 - b.1, a.1 + b.0);
    if k != 0 && k != n / 2 {
        x[n - k] = (a.0 + b.1, b.0 - a.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tones_land_in_their_bins_and_come_back() {
        let n = 256;
        let f = Fft::new(n);
        let tone = |k: usize, i: usize| (core::f32::consts::TAU * (k * i % n) as f32 / n as f32).cos();
        // two real signals at once
        let x: Vec<C> = (0..n).map(|i| (tone(5, i), 0.5 * tone(20, i))).collect();
        let mut y = x.clone();
        f.forward(&mut y);
        let (a, b) = split(&y, 5);
        assert!((a.0 - n as f32 / 2.0).abs() < 1e-2 && power(b) < 1e-4);
        let (a, b) = split(&y, 20);
        assert!((b.0 - n as f32 / 4.0).abs() < 1e-2 && power(a) < 1e-4);
        let mut z = vec![(0.0, 0.0); n];
        for k in 0..=n / 2 {
            let (a, b) = split(&y, k);
            join(&mut z, k, a, b);
        }
        f.inverse(&mut z);
        for (p, q) in x.iter().zip(&z) {
            assert!((p.0 - q.0).abs() < 1e-5 && (p.1 - q.1).abs() < 1e-5);
        }
    }
}
