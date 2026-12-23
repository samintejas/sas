//! Loudness and true peak of a stereo mix, as ITU-R BS.1770 and EBU R 128
//! measure them: momentary (400 ms), short-term (3 s) and gated integrated
//! loudness in LUFS, and the peak of the signal between its samples.
//!
//! Everything is allocated in [`Loudness::new`]; measuring never allocates.

/// The loudness of silence, and of what has not been measured yet.
pub const QUIET: f32 = f32::NEG_INFINITY;

/// Taps per phase of the interpolator that finds peaks between samples.
const TAPS: usize = 12;
/// Points looked at between two samples (4x oversampling).
const BETWEEN: usize = 3;
/// 100 ms parts in a short-term window.
const SHORT: usize = 30;
/// 100 ms parts in a momentary window, which is also a gating block.
const MOMENTARY: usize = 4;
/// Blocks quieter than this (LUFS) never count.
const GATE: f64 = -70.0;
/// Histogram bins of a tenth of a LU, from [`GATE`] up to +10 LUFS.
const BINS: usize = 800;

/// A biquad in transposed direct form.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The K weighting for sample rate `sr`: a high shelf for the head, then a
/// high pass.
fn weighting(sr: f64) -> [Biquad; 2] {
    let (q, k) = (0.707_175_236_955_419_6, (core::f64::consts::PI * 1_681.974_450_955_533 / sr).tan());
    let vh = 10f64.powf(3.999_843_853_973_347 / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let n = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [(vh + vb * k / q + k * k) / n, 2.0 * (k * k - vh) / n, (vh - vb * k / q + k * k) / n],
        a: [2.0 * (k * k - 1.0) / n, (1.0 - k / q + k * k) / n],
        z: [0.0; 2],
    };
    let (q, k) = (0.500_327_037_323_877_3, (core::f64::consts::PI * 38.135_470_876_024_44 / sr).tan());
    let n = 1.0 + k / q + k * k;
    let pass = Biquad { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / n, (1.0 - k / q + k * k) / n], z: [0.0; 2] };
    [shelf, pass]
}

/// Loudness (LUFS) of a mean square summed over the channels.
fn lufs(ms: f64) -> f64 {
    if ms <= 1e-15 { f64::NEG_INFINITY } else { -0.691 + 10.0 * ms.log10() }
}

/// What [`Loudness`] reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessReading {
    /// Over the last 400 ms, in LUFS.
    pub momentary: f32,
    /// Over the last 3 s, in LUFS.
    pub short: f32,
    /// Since the last reset, gated, in LUFS.
    pub integrated: f32,
    /// The highest true peak since the last reset, in dBTP.
    pub peak: f32,
}

impl Default for LoudnessReading {
    fn default() -> Self {
        LoudnessReading { momentary: QUIET, short: QUIET, integrated: QUIET, peak: QUIET }
    }
}

/// Measures a stereo signal as it goes by.
#[derive(Debug, Clone)]
pub struct Loudness {
    filters: [[Biquad; 2]; 2],
    /// Samples per 100 ms part, and how many of the current one are in.
    part: usize,
    filled: usize,
    sum: f64,
    /// Mean squares of the last parts, the newest at `at - 1`.
    parts: [f64; SHORT],
    at: usize,
    /// Parts in a row that counted toward the integrated loudness.
    run: usize,
    /// Gating blocks by loudness: how many, and their energy.
    bins: Vec<(u64, f64)>,
    /// The interpolator's phases and each channel's last samples.
    phases: [[f32; TAPS]; BETWEEN],
    past: [[f32; TAPS]; 2],
    past_at: usize,
    /// Samples to go in which the signal between them can pass the peak.
    near: usize,
    peak: f32,
    reading: LoudnessReading,
}

impl Loudness {
    /// A meter for sample rate `sr`.
    pub fn new(sr: f64) -> Loudness {
        let f = weighting(sr);
        // a windowed sinc between the two middle taps
        let phases = core::array::from_fn(|p| {
            let frac = (p + 1) as f64 / (BETWEEN + 1) as f64;
            let mut h: [f64; TAPS] = core::array::from_fn(|i| {
                let x = i as f64 - (TAPS / 2 - 1) as f64 - frac;
                let px = core::f64::consts::PI * x;
                let w = (core::f64::consts::PI * x / TAPS as f64).cos().powi(2);
                if x == 0.0 { 1.0 } else { px.sin() / px * w }
            });
            let sum: f64 = h.iter().sum();
            h.iter_mut().for_each(|x| *x /= sum);
            h.map(|x| x as f32)
        });
        Loudness {
            filters: [f; 2],
            part: ((sr / 10.0).round() as usize).max(1),
            filled: 0,
            sum: 0.0,
            parts: [0.0; SHORT],
            at: 0,
            run: 0,
            bins: vec![(0, 0.0); BINS],
            phases,
            past: [[0.0; TAPS]; 2],
            past_at: 0,
            near: 0,
            peak: 0.0,
            reading: LoudnessReading::default(),
        }
    }

    /// Starts the integrated loudness and the true peak again.
    pub fn reset(&mut self) {
        self.bins.fill((0, 0.0));
        self.run = 0;
        self.peak = 0.0;
        self.reading.integrated = QUIET;
        self.reading.peak = QUIET;
    }

    /// Measures a block. With `count` off it moves only the momentary and
    /// short-term loudness (nothing is playing).
    pub fn process(&mut self, l: &[f32], r: &[f32], count: bool) {
        if !count {
            self.run = 0;
        }
        for (&l, &r) in l.iter().zip(r) {
            for (f, x) in self.filters.iter_mut().zip([l, r]) {
                let y = f[0].run(x as f64);
                let y = f[1].run(y);
                self.sum += y * y;
            }
            self.true_peak([l, r], count);
            self.filled += 1;
            if self.filled == self.part {
                self.end_part(count);
            }
        }
        self.reading.peak = if self.peak > 0.0 { 20.0 * self.peak.log10() } else { QUIET };
    }

    fn true_peak(&mut self, x: [f32; 2], count: bool) {
        self.past[0][self.past_at] = x[0];
        self.past[1][self.past_at] = x[1];
        self.past_at = (self.past_at + 1) % TAPS;
        if !count {
            return;
        }
        // the interpolator gains less than two: far under the peak, it can
        // be left out
        self.near = self.near.saturating_sub(1);
        if x[0].abs().max(x[1].abs()) * 2.0 > self.peak {
            self.near = TAPS;
        }
        if self.near == 0 {
            return;
        }
        for (past, x) in self.past.iter().zip(x) {
            self.peak = self.peak.max(x.abs());
            let (new, old) = past.split_at(self.past_at);
            for h in &self.phases {
                let mut y = 0.0;
                for (h, x) in h.iter().zip(old.iter().chain(new)) {
                    y += h * x;
                }
                self.peak = self.peak.max(y.abs());
            }
        }
    }

    /// A 100 ms part is full: every reading moves on.
    fn end_part(&mut self, count: bool) {
        self.parts[self.at] = self.sum / self.part as f64;
        self.at = (self.at + 1) % SHORT;
        (self.sum, self.filled) = (0.0, 0);
        let mean = |n: usize| (1..=n).map(|b| self.parts[(self.at + SHORT - b) % SHORT]).sum::<f64>() / n as f64;
        let (block, short) = (mean(MOMENTARY), mean(SHORT));
        self.reading.momentary = lufs(block) as f32;
        self.reading.short = lufs(short) as f32;
        if !count {
            return;
        }
        self.run += 1;
        let at = lufs(block);
        if self.run < MOMENTARY || at < GATE {
            return;
        }
        let bin = &mut self.bins[(((at - GATE) * 10.0) as usize).min(BINS - 1)];
        *bin = (bin.0 + 1, bin.1 + block);
        // the mean of the blocks no more than 10 LU under the mean of all
        let mean_from = |from: usize| {
            let (n, e) = self.bins[from..].iter().fold((0u64, 0.0), |(n, e), b| (n + b.0, e + b.1));
            if n == 0 { 0.0 } else { e / n as f64 }
        };
        let gate = ((lufs(mean_from(0)) - 10.0 - GATE) * 10.0).max(0.0) as usize;
        self.reading.integrated = lufs(mean_from(gate.min(BINS - 1))) as f32;
    }

    /// What it reads now.
    pub fn reading(&self) -> LoudnessReading {
        self.reading
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(m: &mut Loudness, sr: f64, hz: f64, db: f64, secs: f64) {
        let a = 10f64.powf(db / 20.0);
        let x: Vec<f32> = (0..(sr * secs) as usize)
            .map(|i| (a * (core::f64::consts::TAU * hz * i as f64 / sr).sin()) as f32)
            .collect();
        for b in x.chunks(500) {
            m.process(b, b, true);
        }
    }

    #[test]
    fn a_1_khz_tone_reads_its_level() {
        // EBU Tech 3341, cases 1 and 2: a stereo sine at -23 dBFS is -23 LUFS
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            for db in [-23.0, -33.0] {
                let mut m = Loudness::new(sr);
                sine(&mut m, sr, 1000.0, db, 5.0);
                let r = m.reading();
                for v in [r.momentary, r.short, r.integrated] {
                    assert!((v as f64 - db).abs() < 0.1, "{sr} Hz, {db}: {v}");
                }
                assert!((r.peak as f64 - db).abs() < 0.1);
            }
        }
    }

    #[test]
    fn quiet_parts_are_gated_out() {
        // EBU Tech 3341, case 3: 10 s at -36, 60 s at -23, 10 s at -36
        let mut m = Loudness::new(48_000.0);
        for (db, secs) in [(-36.0, 10.0), (-23.0, 60.0), (-36.0, 10.0)] {
            sine(&mut m, 48_000.0, 1000.0, db, secs);
        }
        let r = m.reading();
        assert!((r.integrated + 23.0).abs() < 0.1, "{}", r.integrated);
        assert!((r.momentary + 36.0).abs() < 0.1);
        m.reset();
        assert_eq!((m.reading().integrated, m.reading().peak), (QUIET, QUIET));
        // stopped: the live readings fall, nothing counts
        m.process(&[0.0; 48_000 * 4], &[0.0; 48_000 * 4], false);
        assert!(m.reading().short < -70.0 && m.reading().integrated == QUIET);
    }

    #[test]
    fn the_true_peak_lies_between_the_samples() {
        for h in Loudness::new(48_000.0).phases {
            assert!(h.iter().map(|x| x.abs()).sum::<f32>() < 2.0);
        }
        // a quarter of the sample rate, sampled off its crests: samples reach -3 dB
        let mut m = Loudness::new(48_000.0);
        let x: Vec<f32> =
            (0..4800).map(|i| (core::f32::consts::FRAC_PI_2 * i as f32 + core::f32::consts::FRAC_PI_4).sin()).collect();
        assert!(x.iter().all(|v| v.abs() < 0.708));
        // past the onset, whose edge rings higher
        let mut from = 0;
        for (i, b) in x.chunks(48).enumerate() {
            m.process(b, b, i > 0);
            from += b.len();
        }
        assert_eq!(from, x.len());
        assert!(m.reading().peak.abs() < 0.4, "{}", m.reading().peak);
    }
}
