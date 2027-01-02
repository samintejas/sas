//! Time stretching and pitch shifting of whole sounds, offline.
//!
//! Two ways to change a sound's speed without its pitch:
//!
//! - [`Kind::Voice`] cuts it into grains of about 40 ms and lays them down
//!   again closer or further apart, each slid by up to half a period of a
//!   low note so that it carries on the wave before it (WSOLA). Clean on
//!   one voice at a time: singing, bass, a lead.
//! - [`Kind::Full`] is a phase vocoder: every partial is found in the
//!   spectrum and carried on at its own frequency, with the bins around a
//!   peak kept in step with it, and both channels turned together so the
//!   stereo image stays. It copes with chords and whole mixes.
//!
//! Around each transient the sound runs at its own speed for a moment, and
//! the stretching is made up for between them, so hits are neither smeared
//! nor doubled. The phase vocoder also starts the partials that a hit
//! brings in afresh there.
//!
//! Pitch is changed by stretching further (or less) and then resampling
//! with a windowed sinc.

use crate::fft::{C, Fft, hann, join, mul, mul_conj, power, split};

/// How to stretch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Aligned grains, for one voice at a time.
    Voice,
    /// A phase vocoder, for chords and mixes.
    Full,
}

/// What to render: `len` samples of a sound, read along a map.
pub struct Job<'a> {
    /// The left channel.
    pub l: &'a [f32],
    /// The right channel, as long.
    pub r: &'a [f32],
    /// The sound's sample rate in Hz.
    pub rate: f64,
    /// The sound frame heard at each output sample, rising.
    pub map: &'a (dyn Fn(f64) -> f64 + Sync),
    /// Output samples to render.
    pub len: usize,
    /// Sound frames per output sample at the sound's own speed.
    pub ratio: f64,
    /// Frequency factor: 2 is an octave up.
    pub pitch: f64,
    /// Transients as (output sample, sound frame), rising in both.
    pub onsets: &'a [(f64, f64)],
    /// How to stretch.
    pub kind: Kind,
}

/// Renders `job`, both channels. `cancel` is asked now and then whether the
/// result is still wanted; if not, there is none.
pub fn stretch(job: &Job<'_>, cancel: &dyn Fn() -> bool) -> Option<(Vec<f32>, Vec<f32>)> {
    // first at the sound's own pitch and rate, `k` frames for each output
    // sample, then resampled down (or up) to one
    let k = job.ratio * job.pitch;
    // rounded so a sound at its own rate and pitch is not resampled
    let k = if (k - 1.0).abs() < 1e-9 { 1.0 } else { k };
    let size = |ms: f64| ((job.rate * ms / 1000.0) as usize).next_power_of_two().max(256);
    let w = match job.kind {
        Kind::Voice => size(25.0),
        Kind::Full => size(45.0),
    };
    let n = (job.len as f64 * k).ceil() as usize + TAPS;
    let path = Path::new(job, k, n as f64, w as f64 / 2.0);
    let (l, r) = match job.kind {
        Kind::Voice => voice(job, &path, n, w, cancel)?,
        Kind::Full => full(job, &path, n, w, cancel)?,
    };
    Some(if k == 1.0 { (l[..job.len].to_vec(), r[..job.len].to_vec()) } else { resample(&l, &r, k, job.len) })
}

/// A stretch around a transient that runs at the sound's own speed, in
/// stretched frames: `half` either side of `u`, where frame `f` is heard.
#[derive(Debug, Clone, Copy)]
struct Hold {
    u: f64,
    f: f64,
    half: f64,
}

/// Where in the sound each stretched frame reads: the job's map, held at
/// the sound's own speed around transients.
struct Path<'a> {
    job: &'a Job<'a>,
    k: f64,
    end: f64,
    holds: Vec<Hold>,
}

impl<'a> Path<'a> {
    fn new(job: &'a Job<'a>, k: f64, end: f64, half: f64) -> Path<'a> {
        let on: Vec<(f64, f64)> =
            job.onsets.iter().map(|&(t, f)| (t * k, f)).filter(|(u, _)| (0.0..end).contains(u)).collect();
        let holds = on
            .iter()
            .enumerate()
            .map(|(i, &(u, f))| {
                // room for the stretching between this one and its neighbours
                let gap = |o: Option<&(f64, f64)>| o.map_or(f64::INFINITY, |o| (o.0 - u).abs().min((o.1 - f).abs()));
                let near = gap(i.checked_sub(1).and_then(|p| on.get(p))).min(gap(on.get(i + 1)));
                let at = |x: f64| (job.map)(x / k);
                let edge = (u - 0.0).min(f - at(0.0)).min(end - u).min(at(end) - f).max(0.0);
                Hold { u, f, half: half.min(near / 3.0).min(edge / 2.0) }
            })
            .collect();
        Path { job, k, end, holds }
    }

    fn map(&self, u: f64) -> f64 {
        (self.job.map)(u / self.k)
    }

    /// The transient at or before `u`, and the one after.
    fn around(&self, u: f64) -> (Option<&Hold>, Option<&Hold>) {
        let i = self.holds.partition_point(|h| h.u <= u);
        (i.checked_sub(1).map(|p| &self.holds[p]), self.holds.get(i))
    }

    /// The sound frame at stretched frame `u`.
    fn at(&self, u: f64) -> f64 {
        let (a, b) = self.around(u);
        if a.is_none() && b.is_none() {
            return self.map(u);
        }
        for h in [a, b].into_iter().flatten() {
            if (u - h.u).abs() <= h.half {
                return h.f + u - h.u;
            }
        }
        // the map between the two holds, scaled to meet both
        let (u0, f0) = a.map_or((0.0, self.map(0.0)), |h| (h.u + h.half, h.f + h.half));
        let (u1, f1) = b.map_or((self.end, self.map(self.end)), |h| (h.u - h.half, h.f - h.half));
        let (m0, m1) = (self.map(u0), self.map(u1));
        if u < u0 || u > u1 || m1 - m0 <= 0.0 {
            return self.map(u);
        }
        f0 + (self.map(u) - m0) * (f1 - f0) / (m1 - m0)
    }
}

/// Sample `i` of `x`, silent outside it.
fn get(x: &[f32], i: i64) -> f32 {
    usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0)
}

/// Coarse step of the search for a grain's place, in frames.
const COARSE: i64 = 4;

fn voice(
    job: &Job<'_>,
    path: &Path<'_>,
    n: usize,
    w: usize,
    cancel: &dyn Fn() -> bool,
) -> Option<(Vec<f32>, Vec<f32>)> {
    let hop = w / 2;
    let win = hann(w);
    let (mut l, mut r) = (vec![0.0f32; n + w], vec![0.0f32; n + w]);
    let mono: Vec<f32> = job.l.iter().zip(job.r).map(|(a, b)| a + b).collect();
    // each coarse search reads every fourth frame, of the sound smoothed to suit
    let smooth: Vec<f32> = (0..mono.len()).map(|i| (0..COARSE).map(|j| get(&mono, i as i64 + j)).sum()).collect();
    // how alike `len` frames at `a` and at `b` are, from -1 to 1
    let alike = |x: &[f32], a: i64, b: i64, step: usize| {
        let (mut ab, mut aa, mut bb) = (0.0f32, 1e-9f32, 1e-9f32);
        for i in (0..hop as i64).step_by(step) {
            let (p, q) = (get(x, a + i), get(x, b + i));
            ab += p * q;
            aa += p * p;
            bb += q * q;
        }
        ab / (aa * bb).sqrt()
    };
    let half = w as i64 / 2;
    let mut last: Option<i64> = None;
    for g in 0..=n.div_ceil(hop) {
        if g % 64 == 0 && cancel() {
            return None;
        }
        // the grain is centred on `u`
        let u = g as f64 * hop as f64;
        let want = path.at(u).round() as i64 - half;
        let hit = path.holds.iter().any(|h| (h.u - u).abs() < hop as f64);
        // a hit is kept near its place, anything else follows the wave
        let reach = if hit { w as i64 / 16 } else { w as i64 / 4 };
        let at = match last {
            None => want,
            Some(p) => {
                let on = p + hop as i64;
                let steady = (path.at(u) - path.at((u - hop as f64).max(0.0)) - hop as f64).abs() < 1.0;
                if steady && (on - want).abs() <= reach {
                    on
                } else {
                    // a little for being on time, so a steady tie goes to the nearest
                    let late = |d: i64| 0.003 * (d as f32 / reach as f32).powi(2);
                    let best = |ds: &mut dyn Iterator<Item = i64>, x: &[f32], step: usize| {
                        ds.map(|d| (alike(x, on, want + d, step) - late(d), d))
                            .max_by(|a, b| a.0.total_cmp(&b.0))
                            .map_or(0, |b| b.1)
                    };
                    let d = best(&mut (-reach..=reach).step_by(COARSE as usize), &smooth, COARSE as usize);
                    want + best(&mut (d - COARSE + 1..d + COARSE), &mono, 1)
                }
            }
        };
        last = Some(at);
        let to = g as i64 * hop as i64 - half;
        for (i, w) in win.iter().enumerate() {
            let (o, s) = (to + i as i64, at + i as i64);
            if o >= 0 && (o as usize) < l.len() {
                l[o as usize] += get(job.l, s) * w;
                r[o as usize] += get(job.r, s) * w;
            }
        }
    }
    Some((l, r))
}

/// How much louder a partial must have grown in a hop to count as new.
const NEW: f32 = 3.0;

fn full(job: &Job<'_>, path: &Path<'_>, n: usize, w: usize, cancel: &dyn Fn() -> bool) -> Option<(Vec<f32>, Vec<f32>)> {
    let (hop, bins, half) = (w / 4, w / 2 + 1, w as i64 / 2);
    let win = hann(w);
    let fft = Fft::new(w);
    let (mut l, mut r) = (vec![0.0f32; n + w], vec![0.0f32; n + w]);
    let mut sum = vec![0.0f32; n + w];
    let mut buf = vec![(0.0f32, 0.0f32); w];
    // spectra of both channels: here, a hop earlier in the sound, and what
    // was last put out
    let blank = vec![((0.0f32, 0.0f32), (0.0f32, 0.0f32)); bins];
    let (mut now, mut before, mut out) = (blank.clone(), blank.clone(), blank);
    let mut size = vec![0.0f32; bins];
    let mut peaks: Vec<usize> = Vec::new();
    let mut read_at: Option<i64> = None;
    let mut look = |to: &mut Vec<(C, C)>, centre: i64| {
        for (i, (b, w)) in buf.iter_mut().zip(&win).enumerate() {
            let s = centre - half + i as i64;
            *b = (get(job.l, s) * w, get(job.r, s) * w);
        }
        fft.forward(&mut buf);
        for (k, t) in to.iter_mut().enumerate() {
            *t = split(&buf, k);
        }
    };
    let mut spec = vec![(0.0f32, 0.0f32); w];
    for g in 0..=n.div_ceil(hop) {
        if g % 16 == 0 && cancel() {
            return None;
        }
        let u = g as f64 * hop as f64;
        let at = path.at(u).round() as i64;
        // what a hop earlier in the sound looked like: the last frame, if
        // the sound runs at its own speed here
        if read_at == Some(at - hop as i64) {
            std::mem::swap(&mut now, &mut before);
        } else {
            look(&mut before, at - hop as i64);
        }
        look(&mut now, at);
        read_at = Some(at);
        for (s, (a, b)) in size.iter_mut().zip(&now) {
            *s = power(*a) + power(*b);
        }
        peaks.clear();
        peaks.extend((0..bins).filter(|&k| {
            let near = &size[k.saturating_sub(2)..(k + 3).min(bins)];
            size[k] > 0.0 && near.iter().all(|s| *s <= size[k])
        }));
        let hit = path.holds.iter().any(|h| u > h.u - half as f64 && u < h.u + hop as f64);
        let mut from = 0;
        for (i, &p) in peaks.iter().enumerate() {
            // up to the quietest bin before the next peak
            let to = peaks.get(i + 1).map_or(bins, |&q| {
                (p..=q).min_by(|a, b| size[*a].total_cmp(&size[*b])).unwrap_or(q).max(from + 1).min(bins)
            });
            let (b, o) = (&before[p], &out[p]);
            let new = hit && size[p] > NEW * (power(b.0) + power(b.1));
            // turned by as much as the last frame put out was from the
            // sound a hop ago, so the partial goes on where it was
            let (x, y) = (mul_conj(o.0, b.0), mul_conj(o.1, b.1));
            let z = (x.0 + y.0, x.1 + y.1);
            let m = power(z).sqrt();
            let z = if new || m <= 1e-20 { (1.0, 0.0) } else { (z.0 / m, z.1 / m) };
            for k in from..to {
                out[k] = (mul(now[k].0, z), mul(now[k].1, z));
            }
            from = to;
        }
        for o in &mut out[from..] {
            *o = Default::default();
        }
        for (k, (a, b)) in out.iter().enumerate() {
            // the ends of the spectrum of a real signal are real
            let real = k == 0 || k == bins - 1;
            let f = |c: C| if real { (c.0, 0.0) } else { c };
            join(&mut spec, k, f(*a), f(*b));
        }
        fft.inverse(&mut spec);
        let to = g as i64 * hop as i64 - half;
        for (i, (s, w)) in spec.iter().zip(&win).enumerate() {
            let o = to + i as i64;
            if o >= 0 && (o as usize) < l.len() {
                l[o as usize] += s.0 * w;
                r[o as usize] += s.1 * w;
                sum[o as usize] += w * w;
            }
        }
    }
    for ((l, r), s) in l.iter_mut().zip(&mut r).zip(&sum) {
        let g = if *s > 1e-3 { 1.0 / s } else { 0.0 };
        *l *= g;
        *r *= g;
    }
    Some((l, r))
}

/// Length of the resampler's filter, in frames.
const TAPS: usize = 32;
/// Places between two frames it is worked out for.
const PHASES: usize = 512;

/// `len` samples of a sound read every `k` frames from its start.
pub(crate) fn resample(l: &[f32], r: &[f32], k: f64, len: usize) -> (Vec<f32>, Vec<f32>) {
    let half = TAPS as f64 / 2.0;
    // read faster than one frame at a time, the top would fold back
    let cut = (1.0 / k).min(1.0) * 0.97;
    let table: Vec<f32> = (0..=PHASES)
        .flat_map(|p| {
            let t = p as f64 / PHASES as f64;
            let row: Vec<f64> = (0..TAPS)
                .map(|i| {
                    let x = i as f64 - half + 1.0 - t;
                    let a = core::f64::consts::PI * x * cut;
                    let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                    let w = 0.42
                        + 0.5 * (core::f64::consts::PI * x / half).cos()
                        + 0.08 * (2.0 * core::f64::consts::PI * x / half).cos();
                    if x.abs() < half { sinc * w } else { 0.0 }
                })
                .collect();
            let g = 1.0 / row.iter().sum::<f64>();
            row.into_iter().map(move |v| (v * g) as f32)
        })
        .collect();
    (0..len)
        .map(|i| {
            let x = i as f64 * k;
            let (at, t) = (x as i64, x.fract() * PHASES as f64);
            let (p, mix) = (t as usize, t.fract() as f32);
            let (a, b) = (&table[p * TAPS..(p + 1) * TAPS], &table[(p + 1) * TAPS..(p + 2) * TAPS]);
            let from = at - TAPS as i64 / 2 + 1;
            let (mut sl, mut sr) = (0.0, 0.0);
            for (j, (a, b)) in a.iter().zip(b).enumerate() {
                let g = a + (b - a) * mix;
                sl += get(l, from + j as i64) * g;
                sr += get(r, from + j as i64) * g;
            }
            (sl, sr)
        })
        .unzip()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::f64::consts::TAU;

    const SR: f64 = 48_000.0;

    fn tone(hz: &[f64], n: usize) -> Vec<f32> {
        (0..n).map(|i| hz.iter().map(|h| (i as f64 * h * TAU / SR).sin() * 0.3).sum::<f64>() as f32).collect()
    }

    fn run(x: &[f32], speed: f64, pitch: f64, kind: Kind, onsets: &[(f64, f64)]) -> Vec<f32> {
        let len = (x.len() as f64 / speed) as usize;
        let map = |t: f64| t * speed;
        stretch(&Job { l: x, r: x, rate: SR, map: &map, len, ratio: 1.0, pitch, onsets, kind }, &|| false).unwrap().0
    }

    /// How much of `x` (in dB) is anything but tones at `hz`, after the
    /// best fit of each tone's level and phase.
    fn dirt(x: &[f32], hz: &[f64]) -> f64 {
        let mut y: Vec<f64> = x.iter().map(|v| *v as f64).collect();
        let e0: f64 = y.iter().map(|v| v * v).sum();
        for _ in 0..8 {
            for h in hz {
                let (mut s, mut c) = (0.0, 0.0);
                for (i, v) in y.iter().enumerate() {
                    let a = i as f64 * h * TAU / SR;
                    s += v * a.sin();
                    c += v * a.cos();
                }
                let g = 2.0 / y.len() as f64;
                for (i, v) in y.iter_mut().enumerate() {
                    let a = i as f64 * h * TAU / SR;
                    *v -= g * (s * a.sin() + c * a.cos());
                }
            }
        }
        10.0 * (y.iter().map(|v| v * v).sum::<f64>() / e0).log10()
    }

    /// The dirtiest fifth of a second of `x`: grains may drift a little
    /// against a steady tone, which is not heard, but each must be clean.
    fn worst(x: &[f32], hz: &[f64]) -> f64 {
        x.chunks_exact(9_600).map(|c| dirt(c, hz)).fold(f64::NEG_INFINITY, f64::max)
    }

    #[test]
    fn at_its_own_speed_a_sound_comes_through_unchanged() {
        let x = tone(&[220.0, 331.0, 1870.0], 30_000);
        for kind in [Kind::Voice, Kind::Full] {
            let y = run(&x, 1.0, 1.0, kind, &[(9_000.0, 9_000.0)]);
            assert_eq!(y.len(), x.len());
            let worst = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst < 1e-3, "{kind:?} {worst}");
        }
    }

    #[test]
    fn a_voice_stays_clean_at_any_speed() {
        // a note with its harmonics
        let hz = [147.0, 294.0, 441.0, 588.0];
        let x = tone(&hz, 96_000);
        for speed in [0.5, 0.8, 0.93, 1.07, 1.3, 2.0] {
            let y = run(&x, speed, 1.0, Kind::Voice, &[]);
            let d = worst(&y[4_096..y.len() - 4_096], &hz);
            assert!(d < -22.0, "{speed}: {d:.1} dB");
        }
    }

    #[test]
    fn a_chord_stays_clean_at_any_speed() {
        let hz = [196.0, 247.3, 293.9, 1046.0, 3200.0];
        let x = tone(&hz, 96_000);
        for speed in [0.5, 0.8, 0.93, 1.07, 1.3, 2.0] {
            let y = run(&x, speed, 1.0, Kind::Full, &[]);
            let d = dirt(&y[8_192..y.len() - 8_192], &hz);
            assert!(d < -28.0, "{speed}: {d:.1} dB");
            let level = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
            let g = level(&y[8_192..y.len() - 8_192]) / level(&x);
            assert!((0.95..1.05).contains(&g), "{speed}: level {g}");
        }
    }

    #[test]
    fn pitch_moves_without_the_speed() {
        for (kind, semis) in [(Kind::Voice, 3.0), (Kind::Voice, -5.0), (Kind::Full, 3.0), (Kind::Full, -5.0)] {
            let q = 2f64.powf(semis / 12.0);
            let hz = [220.0, 440.0, 660.0];
            let x = tone(&hz, 72_000);
            let y = run(&x, 1.0, q, kind, &[]);
            assert_eq!(y.len(), x.len(), "as long as it was");
            let d = worst(&y[8_192..y.len() - 8_192], &hz.map(|h| h * q));
            assert!(d < -28.0, "{kind:?} {semis}: {d:.1} dB");
        }
    }

    #[test]
    fn hits_land_where_the_map_puts_them_and_stay_sharp() {
        // clicks with a short decay, over a quiet pad
        let mut x = tone(&[330.0, 415.0], 96_000);
        x.iter_mut().for_each(|v| *v *= 0.1);
        let hits = [12_000usize, 36_000, 60_000, 84_000];
        for h in hits {
            for i in 0..1_500 {
                let v = ((i * 7919 % 97) as f32 / 48.0 - 1.0) * (-(i as f32) / 250.0).exp();
                x[h + i] += v * 0.9;
            }
        }
        for kind in [Kind::Voice, Kind::Full] {
            for speed in [0.7, 1.4] {
                let on: Vec<(f64, f64)> = hits.iter().map(|h| (*h as f64 / speed, *h as f64)).collect();
                let y = run(&x, speed, 1.0, kind, &on);
                let e = |a: usize, b: usize| y[a..b].iter().map(|v| v * v).sum::<f32>();
                for (t, _) in &on {
                    let t = *t as usize;
                    // nothing of it before it, and the attack is all there
                    let (pre, post) = (e(t - 2_000, t - 200), e(t.saturating_sub(200), t + 800));
                    let was: f32 = x[hits[0]..hits[0] + 800].iter().map(|v| v * v).sum();
                    assert!(pre < post * 0.12, "{kind:?} {speed} at {t}: {pre} before, {post} after");
                    assert!((0.7..1.4).contains(&(post / was)), "{kind:?} {speed} at {t}: {post} of {was}");
                }
            }
        }
    }

    #[test]
    fn a_job_no_longer_wanted_stops() {
        let x = tone(&[220.0], 48_000);
        let map = |t: f64| t;
        for kind in [Kind::Voice, Kind::Full] {
            let job = Job { l: &x, r: &x, rate: SR, map: &map, len: 48_000, ratio: 1.0, pitch: 1.0, onsets: &[], kind };
            assert!(stretch(&job, &|| true).is_none());
        }
    }
}
