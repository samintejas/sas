//! Writing down what a sound plays: a melody, chords, or drum hits, as
//! notes with times in seconds. Offline work on whole sounds.
//!
//! - [`melody`] follows the pitch of one voice (the YIN measure for each
//!   moment's candidates, and the smoothest way through them), then cuts it
//!   into notes where the pitch settles somewhere else or the voice comes
//!   in again.
//! - [`chords`] explains each moment's spectrum as a mix of notes, each
//!   with its harmonics, and follows how strong every note is.
//! - [`drums`] listens to the start of every hit: its lows, its middle and
//!   its top say whether it is a kick, a snare, a hat, or two at once.

use crate::fft::{C, Fft, hann, mul_conj, power, split};

/// A note heard in a sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    /// Where it starts, in seconds.
    pub start: f64,
    /// Where it ends, in seconds.
    pub end: f64,
    /// MIDI pitch.
    pub pitch: u8,
    /// How hard it is played, 0–1 (the loudest near 1).
    pub velocity: f32,
    /// How its pitch moves: (seconds from its start, semitones). Melodies
    /// only.
    pub bend: Vec<(f64, f32)>,
}

/// MIDI pitch of a frequency.
fn pitch_of(hz: f64) -> f64 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// `x` at about `want` Hz: every n-th frame of it, smoothed first so the
/// top does not fold back. Returns the new rate.
fn thin(x: &[f32], rate: f64, want: f64) -> (Vec<f32>, f64) {
    let n = (rate / want).floor().max(1.0) as usize;
    if n == 1 {
        return (x.to_vec(), rate);
    }
    let half = 8 * n as i64;
    let taps: Vec<f32> = (-half..=half)
        .map(|i| {
            let a = core::f64::consts::PI * i as f64 / n as f64 * 0.9;
            let sinc = if i == 0 { 1.0 } else { a.sin() / a };
            let w = 0.5 + 0.5 * (core::f64::consts::PI * i as f64 / (half + 1) as f64).cos();
            (sinc * w) as f32
        })
        .collect();
    let g = 1.0 / taps.iter().sum::<f32>();
    let out = (0..x.len().div_ceil(n))
        .map(|k| {
            let from = (k * n) as i64 - half;
            let skip = (-from).max(0) as usize;
            let xs = &x[(from.max(0) as usize).min(x.len())..];
            taps[skip..].iter().zip(xs).map(|(t, v)| t * v).sum::<f32>() * g
        })
        .collect();
    (out, rate / n as f64)
}

/// Velocity of a level against the loudest: 40 dB down is the quietest.
fn velocity(level: f32, top: f32) -> f32 {
    (0.95 + 20.0 * (level / top.max(1e-9)).max(1e-6).log10() / 45.0).clamp(0.1, 1.0)
}

/// Seconds between the moments a melody's pitch is read.
const STEP: f64 = 0.005;
/// The lowest and highest pitch a melody is followed to, in Hz.
const RANGE: (f64, f64) = (50.0, 1900.0);
/// How long a pitch must stay elsewhere to be a new note, in seconds.
const SETTLE: f64 = 0.065;
/// The shortest note kept, in seconds.
const SHORTEST: f64 = 0.06;

/// The pitch of `x` (in semitones; `None` where there is none) and its
/// level, every [`STEP`].
fn follow(x: &[f32], rate: f64) -> (Vec<Option<f64>>, Vec<f32>) {
    let (x, sr) = thin(x, rate, 16_000.0);
    let (lo, hi) = ((sr / RANGE.1) as usize, (sr / RANGE.0).ceil() as usize + 1);
    let w = (sr * 0.036) as usize;
    let n = (w + hi).next_power_of_two() * 2;
    let fft = Fft::new(n);
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0);
    let frames = (x.len() as f64 / sr / STEP).ceil() as usize;
    let mut buf = vec![(0.0f32, 0.0f32); n];
    // each moment's candidates: (semitones, cost)
    let mut seen: Vec<Vec<(f64, f32)>> = Vec::with_capacity(frames);
    let mut level = Vec::with_capacity(frames);
    for k in 0..frames {
        // the stretch compared with itself is centred on the moment
        let from = (k as f64 * STEP * sr) as i64 - (w + hi) as i64 / 2;
        buf.fill((0.0, 0.0));
        for (i, b) in buf.iter_mut().enumerate().take(w + hi) {
            let v = at(from + i as i64);
            *b = (if i < w { v } else { 0.0 }, v);
        }
        let energy: f32 = buf[..w].iter().map(|b| b.0 * b.0).sum();
        level.push((energy / w as f32).sqrt());
        // how far the stretch is from itself `t` later, from its
        // correlation and energies
        let ends: Vec<f32> = buf[..w + hi].iter().map(|b| b.1).collect();
        fft.forward(&mut buf);
        let mut cor: Vec<C> = (0..n)
            .map(|k| {
                let (a, b) = split(&buf, k);
                mul_conj(b, a)
            })
            .collect();
        fft.inverse(&mut cor);
        let (mut late, mut sum) = (energy, 0.0f32);
        let mut d = vec![1.0f32; hi];
        for t in 1..hi {
            late += ends[w + t - 1].powi(2) - ends[t - 1].powi(2);
            let raw = (energy + late - 2.0 * cor[t].0).max(0.0);
            sum += raw;
            d[t] = if sum > 1e-12 { raw * t as f32 / sum } else { 1.0 };
        }
        let mut found: Vec<(f64, f32)> = (lo.max(2)..hi - 1)
            .filter(|&t| d[t] < 0.5 && d[t] <= d[t - 1] && d[t] < d[t + 1])
            .map(|t| {
                let (a, b, c) = (d[t - 1], d[t], d[t + 1]);
                let bend = a - 2.0 * b + c;
                let off = if bend > 1e-9 { ((a - c) / (2.0 * bend)).clamp(-0.5, 0.5) } else { 0.0 };
                // twice the period fits as well: the shorter is the note
                let long = 0.03 * (t as f32 / lo.max(1) as f32).log2();
                (pitch_of(sr / (t as f64 + off as f64)), b + long)
            })
            .collect();
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
        found.truncate(6);
        seen.push(found);
    }
    let top = level.iter().copied().fold(0.0f32, f32::max);
    let floor = top * 0.01;
    // the cheapest way through: jumps cost, and so does losing the pitch
    const NONE: f32 = 0.38;
    const TURN: f32 = 0.18;
    let step = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => (0.05 * (a - b).abs() as f32).min(0.5),
        (None, None) => 0.0,
        _ => TURN,
    };
    let mut cost: Vec<f32> = vec![0.0];
    let mut from: Vec<Vec<usize>> = Vec::with_capacity(frames);
    let state = |k: usize, i: usize| -> Option<f64> { seen[k].get(i).map(|c| c.0) };
    for k in 0..frames {
        let quiet = if level[k] < floor { 1.0 } else { 0.0 };
        let n = seen[k].len();
        let (mut c, mut f) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
        for i in 0..=n {
            let own = seen[k].get(i).map_or(NONE, |c| c.1 + quiet);
            let to = state(k, i);
            let (j, best) = cost
                .iter()
                .enumerate()
                .map(|(j, c)| (j, c + if k == 0 { 0.0 } else { step(state(k - 1, j), to) }))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap_or((0, 0.0));
            c.push(best + own);
            f.push(j);
        }
        cost = c;
        from.push(f);
    }
    let mut i = cost.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |c| c.0);
    let mut out = vec![None; frames];
    for k in (0..frames).rev() {
        out[k] = state(k, i);
        i = from[k][i];
    }
    (out, level)
}

/// How far from the piano's tuning a sound is, in semitones (-0.5 to 0.5).
fn tuning(p: &[Option<f64>]) -> f64 {
    let (s, c) = p.iter().flatten().fold((0.0, 0.0), |(s, c), p| {
        let a = p * core::f64::consts::TAU;
        (s + a.sin(), c + a.cos())
    });
    // only where the pitches agree on it
    let n = p.iter().flatten().count().max(1) as f64;
    if f64::hypot(s, c) / n < 0.3 { 0.0 } else { s.atan2(c) / core::f64::consts::TAU }
}

/// The notes of one voice. `onsets` are the sound's transients in seconds.
pub fn melody(x: &[f32], rate: f64, onsets: &[f64]) -> Vec<Heard> {
    let (raw, level) = follow(x, rate);
    let tune = tuning(&raw);
    let n = raw.len();
    let frames = |secs: f64| (secs / STEP).round() as usize;
    // a median over 35 ms, so a stray moment does not cut a note
    let p: Vec<Option<f64>> = (0..n)
        .map(|k| {
            let mut near: Vec<f64> = raw[k.saturating_sub(3)..(k + 4).min(n)].iter().flatten().copied().collect();
            near.sort_by(f64::total_cmp);
            (near.len() >= 4).then(|| near[near.len() / 2] - tune)
        })
        .collect();
    let loudest = |a: usize, b: usize| level[a.min(n)..b.min(n)].iter().copied().fold(0.0f32, f32::max);
    // where the voice comes in again on the same pitch
    let back = frames(0.08);
    let mut again: Vec<usize> = onsets.iter().map(|t| frames(*t)).collect();
    again.extend((back..n.saturating_sub(back)).filter(|&k| {
        let near = &level[k - 4..k + 5];
        near.iter().all(|v| *v >= level[k])
            && level[k] < 0.45 * loudest(k - back, k)
            && level[k] < 0.45 * loudest(k, k + back)
    }));
    again.sort_unstable();
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    let mut k = 0;
    while k < n {
        let Some(first) = p[k] else {
            k += 1;
            continue;
        };
        // from here for as long as the pitch stays
        let (start, mut home) = (k, first.round());
        let mut away = 0;
        let mut end = k;
        while end < n {
            let Some(q) = p[end] else { break };
            // the note is where it settles, not what it slides in from
            if end - start <= frames(0.05) {
                home = q.round();
            }
            away = if (q - home).abs() > 0.65 { away + 1 } else { 0 };
            if away > frames(SETTLE) {
                end -= away - 1;
                break;
            }
            if end > start + frames(SHORTEST) && again.binary_search(&end).is_ok() {
                break;
            }
            end += 1;
        }
        let end = end.max(start + 1);
        cuts.push((start, end));
        k = end;
    }
    let top = loudest(0, n);
    let mut out: Vec<Heard> = Vec::new();
    for (a, b) in cuts {
        if b - a < frames(SHORTEST) {
            continue;
        }
        let mut in_it: Vec<f64> = p[a..b].iter().flatten().copied().collect();
        in_it.sort_by(f64::total_cmp);
        let pitch = in_it[in_it.len() / 2].round().clamp(0.0, 127.0);
        out.push(Heard {
            start: a as f64 * STEP,
            end: b as f64 * STEP,
            pitch: pitch as u8,
            velocity: velocity(loudest(a, b), top),
            bend: (a..b).filter_map(|k| Some(((k - a) as f64 * STEP, (p[k]? - pitch) as f32))).collect(),
        });
    }
    // a slide cut into two of the same note is one
    let fresh = |t: f64| again.iter().any(|k| (*k as f64 * STEP - t).abs() < 1.5 * STEP);
    let mut merged: Vec<Heard> = Vec::new();
    for h in out {
        match merged.last_mut() {
            Some(m) if m.pitch == h.pitch && h.start - m.end < 0.03 && !fresh(h.start) => {
                let by = h.start - m.start;
                m.bend.extend(h.bend.iter().map(|(t, v)| (t + by, *v)));
                m.end = h.end;
                m.velocity = m.velocity.max(h.velocity);
            }
            _ => merged.push(h),
        }
    }
    onto(&mut merged, onsets, 0.04);
    merged
}

/// Moves note starts onto the transient they belong to, within `near`
/// seconds; an end that met the start goes with it.
fn onto(notes: &mut [Heard], onsets: &[f64], near: f64) {
    for i in 0..notes.len() {
        let t = notes[i].start;
        let Some(o) = onsets
            .iter()
            .copied()
            .filter(|o| (o - t).abs() <= near && *o < notes[i].end - 0.02)
            .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
        else {
            continue;
        };
        for m in notes.iter_mut().filter(|m| m.start < t && (m.end - t).abs() < 1e-9) {
            m.end = o.max(m.start + 0.01);
        }
        notes[i].bend.iter_mut().for_each(|b| b.0 = (b.0 + t - o).max(0.0));
        notes[i].start = o;
    }
}

/// Seconds between the moments chords are read.
const HOP: f64 = 0.02;
/// The lowest and highest note of a chord.
const KEYS: (usize, usize) = (28, 96);
/// How a note's harmonics fall off, for dull, plain and bright sounds.
const SLOPES: [f64; 3] = [2.4, 1.2, 0.5];

/// The notes of a sound playing several at once. `onsets` are its
/// transients in seconds.
pub fn chords(x: &[f32], rate: f64, onsets: &[f64]) -> Vec<Heard> {
    let (x, sr) = thin(x, rate, 11_025.0);
    let n = (sr * 0.2) as usize;
    let n = n.next_power_of_two();
    let (fft, win) = (Fft::new(n), hann(n));
    let bins = n / 2;
    // what a pitch's harmonics look like through the window: (bin, weight),
    // weights summing to one
    let looks: Vec<Vec<(usize, f32)>> = (KEYS.0..KEYS.1)
        .flat_map(|key| {
            SLOPES.map(|slope| {
                let f0 = 440.0 * 2f64.powf((key as f64 - 69.0) / 12.0) / sr * n as f64;
                let mut w = vec![0.0f64; bins];
                for h in 1..=16 {
                    let c = f0 * h as f64;
                    for (b, w) in w.iter_mut().enumerate().skip((c - 2.0).ceil().max(0.0) as usize).take(5) {
                        let d = (b as f64 - c).abs();
                        if d < 2.0 {
                            // about the window's main lobe
                            *w += (h as f64).powf(-slope) * (core::f64::consts::PI * d / 4.0).cos().powi(2);
                        }
                    }
                }
                let sum: f64 = w.iter().sum();
                w.iter().enumerate().filter(|w| *w.1 > 0.0).map(|(b, v)| (b, (v / sum) as f32)).collect()
            })
        })
        .collect();
    // and broad bands, which take up breath, drums and the click of an
    // attack so that no notes are made up for them
    let bands = (0..).map(|i| 1.35f64.powi(i) * 4.0).take_while(|c| *c < bins as f64);
    let looks: Vec<Vec<(usize, f32)>> = looks
        .into_iter()
        .chain(bands.map(|c| {
            let (a, b) = ((c / 1.5) as usize, ((c * 1.5) as usize + 2).min(bins));
            (a..b).map(|i| (i, 1.0 / (b - a) as f32)).collect()
        }))
        .collect();
    let frames = (x.len() as f64 / sr / HOP).ceil() as usize;
    let count = KEYS.1 - KEYS.0;
    // how strong each key is at each moment, worked out on every core
    let one = |k: usize, buf: &mut Vec<C>| -> Vec<f32> {
        let from = (k as f64 * HOP * sr) as i64 - n as i64 / 2;
        for (i, (b, w)) in buf.iter_mut().zip(&win).enumerate() {
            let v = usize::try_from(from + i as i64).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0);
            *b = (v * w, 0.0);
        }
        fft.forward(buf);
        let v: Vec<f32> = buf[..bins].iter().map(|c| power(*c).sqrt()).collect();
        let total: f32 = v.iter().sum();
        let mut amt = vec![total / looks.len() as f32; looks.len()];
        if total <= 1e-6 {
            return vec![0.0; count];
        }
        let mut mix = vec![0.0f32; bins];
        for _ in 0..45 {
            mix.fill(total * 1e-6);
            for (l, a) in looks.iter().zip(&amt) {
                l.iter().for_each(|(b, w)| mix[*b] += w * a);
            }
            for (m, v) in mix.iter_mut().zip(&v) {
                *m = v / *m;
            }
            for (l, a) in looks.iter().zip(&mut amt) {
                // a little less than it takes, so weak guesses die out
                *a *= l.iter().map(|(b, w)| w * mix[*b]).sum::<f32>() * 0.995;
            }
        }
        amt.chunks_exact(SLOPES.len()).take(count).map(|a| a.iter().sum::<f32>() / n as f32 * 4.0).collect()
    };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let part = frames.div_ceil(cores).max(1);
    let act: Vec<Vec<f32>> = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..frames)
            .step_by(part)
            .map(|a| {
                let one = &one;
                s.spawn(move || {
                    let mut buf = vec![(0.0, 0.0); n];
                    (a..(a + part).min(frames)).map(|k| one(k, &mut buf)).collect::<Vec<_>>()
                })
            })
            .collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
    });
    let top = act.iter().flatten().copied().fold(0.0f32, f32::max);
    if top <= 0.0 {
        return Vec::new();
    }
    // the strongest key around each moment
    let peak: Vec<f32> = (0..frames)
        .map(|k| act[k.saturating_sub(3)..(k + 4).min(frames)].iter().flatten().copied().fold(0.0, f32::max))
        .collect();
    let mut out: Vec<Heard> = Vec::new();
    for key in 0..count {
        let a = |k: usize| act.get(k).map_or(0.0, |f| f[key]);
        let on = |k: usize| a(k) > (peak[k] * 0.22).max(top * 0.05);
        let stays = |k: usize| k < frames && a(k) > (peak[k] * 0.1).max(top * 0.025);
        let mut k = 0;
        while k < frames {
            if !(on(k) && (k + 1 >= frames || on(k + 1))) {
                k += 1;
                continue;
            }
            let start = k;
            let mut best = a(k);
            k += 1;
            while stays(k) || stays(k + 1) {
                let t = k as f64 * HOP;
                // struck again: a transient, and louder after it than before
                let hit = onsets.iter().any(|o| (o - t).abs() <= HOP / 2.0);
                if hit && k > start + 5 && a(k + 4) > 1.35 * a(k.saturating_sub(4)) {
                    break;
                }
                best = best.max(a(k));
                k += 1;
            }
            if (k - start) as f64 * HOP >= 0.08 {
                out.push(Heard {
                    start: start as f64 * HOP,
                    end: k as f64 * HOP,
                    pitch: (KEYS.0 + key) as u8,
                    velocity: velocity(best, top),
                    bend: Vec::new(),
                });
            }
        }
    }
    // a weak note sounding only while one an octave (or a twelfth, or two
    // octaves) below it does is that one's harmonic
    let level = |h: &Heard| -> f32 {
        let (a, b) = ((h.start / HOP) as usize, ((h.end / HOP) as usize).min(frames));
        act[a..b].iter().map(|f| f[h.pitch as usize - KEYS.0]).sum::<f32>() / (b - a).max(1) as f32
    };
    let ghosts: Vec<bool> = out
        .iter()
        .map(|h| {
            out.iter().any(|g| {
                [12, 19, 24, 28].contains(&(h.pitch as i32 - g.pitch as i32))
                    && h.start > g.start - 0.05
                    && h.end < g.end + 0.1
                    && level(h) < 0.3 * level(g)
            })
        })
        .collect();
    let mut keep = ghosts.iter().map(|g| !g);
    out.retain(|_| keep.next().unwrap_or(true));
    onto(&mut out, onsets, 0.09);
    out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    out
}

/// The notes [`drums`] writes, as General MIDI has them.
pub mod kit {
    /// Bass drum.
    pub const KICK: u8 = 36;
    /// Snare.
    pub const SNARE: u8 = 38;
    /// Closed hi-hat.
    pub const HAT: u8 = 42;
    /// Open hi-hat.
    pub const OPEN_HAT: u8 = 46;
}

/// The hits of a drum loop, one at each of its `onsets` (in seconds): kick,
/// snare, closed or open hat, or a drum with a hat over it.
pub fn drums(x: &[f32], rate: f64, onsets: &[f64]) -> Vec<Heard> {
    let n = ((rate * 0.04) as usize).next_power_of_two();
    let (fft, win) = (Fft::new(n), hann(n));
    let hz = rate / n as f64;
    // the level from `lo` to `hi` Hz around `secs`
    let mut buf = vec![(0.0f32, 0.0f32); n];
    let mut look = |secs: f64, ranges: &[(f64, f64)]| -> Vec<f32> {
        let from = (secs * rate) as i64;
        for (i, (b, w)) in buf.iter_mut().zip(&win).enumerate() {
            let v = usize::try_from(from + i as i64).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0);
            *b = (v * w, 0.0);
        }
        fft.forward(&mut buf);
        let band = |(lo, hi): &(f64, f64)| {
            let (a, b) = ((lo / hz).round() as usize, ((hi / hz) as usize).min(n / 2));
            buf[a..b.max(a)].iter().map(|c| power(*c)).sum::<f32>().sqrt() / n as f32
        };
        ranges.iter().map(band).collect()
    };
    const BANDS: [(f64, f64); 4] = [(30.0, 130.0), (160.0, 700.0), (1_000.0, 5_000.0), (7_000.0, 16_000.0)];
    // the attack, a little before the transient so the window opens on it
    let hits: Vec<[f32; 4]> = onsets
        .iter()
        .map(|t| {
            let v = look(t - 0.008, &BANDS);
            [v[0], v[1], v[2], v[3]]
        })
        .collect();
    let top = |i: usize| hits.iter().map(|h| h[i]).fold(1e-9f32, f32::max);
    let tops = [top(0), top(1), top(2), top(3)];
    let mut out = Vec::new();
    for (k, (&t, h)) in onsets.iter().zip(&hits).enumerate() {
        let gap = onsets.get(k + 1).map_or(0.25, |n| (n - t).min(0.25));
        let mut add = |pitch: u8, v: f32, len: f64| {
            let len = len.min(gap).max(0.02);
            out.push(Heard { start: t, end: t + len, pitch, velocity: v, bend: Vec::new() });
        };
        let [low, body, noise, air] = *h;
        let all = low + body + noise + air;
        let kick = low > 0.2 * tops[0] && low > 0.3 * all;
        // a snare is noise with a body under it, or mostly in the middle
        let bright = noise > 0.8 * air || (noise > 0.25 * air && body > 0.15 * all);
        let snare = bright && noise > 0.25 * tops[2] && noise > 0.12 * all && (!kick || noise > 0.5 * tops[2]);
        if kick {
            add(kit::KICK, velocity(low, tops[0]), 0.2);
        }
        if snare {
            add(kit::SNARE, velocity(noise, tops[2]), 0.2);
        }
        // over a kick, more top than its own click has
        let hat = !snare && air > 0.08 * tops[3] && (!kick || air > 0.06 * all);
        if hat || !(kick || snare) {
            // an open hat is still there a while later
            let later = look(t + gap.min(0.12) - 0.02, &BANDS)[3];
            let open = gap > 0.09 && later > 0.08 * air;
            let (pitch, len) = if open { (kit::OPEN_HAT, 0.25) } else { (kit::HAT, 0.08) };
            add(pitch, velocity(air, tops[3]), len);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::f64::consts::TAU;

    const SR: f64 = 48_000.0;

    /// Notes (start, end, pitch) played by a plain synth with harmonics
    /// falling off by `slope`.
    fn play(notes: &[(f64, f64, f64)], slope: f64, secs: f64) -> Vec<f32> {
        let mut out = vec![0.0f32; (secs * SR) as usize];
        for &(a, b, p) in notes {
            let f = 440.0 * 2f64.powf((p - 69.0) / 12.0);
            for (i, o) in out.iter_mut().enumerate().take((b * SR) as usize).skip((a * SR) as usize) {
                let t = i as f64 / SR - a;
                let env = (t / 0.005).min(1.0) * ((b - a - t) / 0.02).clamp(0.0, 1.0) * (-t * 0.8).exp();
                let v: f64 = (1..=12)
                    .filter(|h| f * (*h as f64) < 12_000.0)
                    .map(|h| (h as f64 * f * t * TAU).sin() * (h as f64).powf(-slope))
                    .sum();
                *o += (v * env * 0.15) as f32;
            }
        }
        out
    }

    fn check(got: &[Heard], want: &[(f64, f64, f64)], near: f64) {
        let short: Vec<_> = got.iter().map(|h| (h.pitch, (h.start * 100.0).round() / 100.0, h.end)).collect();
        assert_eq!(got.len(), want.len(), "{short:?}");
        for w in want {
            assert!(
                got.iter().any(|h| h.pitch as f64 == w.2 && (h.start - w.0).abs() < near && (h.end - w.1).abs() < 0.12),
                "{w:?} in {short:?}"
            );
        }
    }

    #[test]
    fn a_melody_comes_back_as_its_notes() {
        let notes = [
            (0.1, 0.4, 57.0),
            (0.4, 0.7, 60.0),
            (0.7, 0.85, 64.0),
            (0.85, 1.2, 69.0),
            (1.4, 1.7, 45.0),
            (1.7, 2.0, 45.0),
            (2.2, 2.6, 81.0),
        ];
        for slope in [0.6, 1.0, 2.0] {
            let x = play(&notes, slope, 2.8);
            check(&melody(&x, SR, &[0.1, 1.4, 1.7, 2.2]), &notes, 0.02);
        }
        assert!(melody(&vec![0.0; 48_000], SR, &[]).is_empty());
    }

    #[test]
    fn vibrato_and_slides_are_bends_not_notes() {
        // a sung-ish A3 with half a semitone of vibrato, 20 cents flat
        let mut ph = 0.0f64;
        let x: Vec<f32> = (0..72_000)
            .map(|i| {
                let t = i as f64 / SR;
                let p = 57.0 - 0.2 + if t > 0.4 { 0.5 * ((t - 0.4) * 5.5 * TAU).sin() } else { 0.0 };
                ph += 440.0 * 2f64.powf((p - 69.0) / 12.0) / SR;
                (1..8).map(|h| (ph * h as f64 * TAU).sin() / h as f64).sum::<f64>() as f32 * 0.2
            })
            .collect();
        let got = melody(&x, SR, &[]);
        assert_eq!(got.len(), 1, "{:?}", got.iter().map(|h| (h.start, h.pitch)).collect::<Vec<_>>());
        assert_eq!(got[0].pitch, 57);
        let far = got[0].bend.iter().map(|b| b.1.abs()).fold(0.0, f32::max);
        assert!((0.35..0.7).contains(&far), "{far}");
    }

    #[test]
    fn chords_come_back_as_their_notes() {
        let mut notes = Vec::new();
        for (k, chord) in
            [[48.0, 60.0, 64.0, 67.0], [45.0, 57.0, 60.0, 64.0], [41.0, 57.0, 60.0, 65.0]].iter().enumerate()
        {
            notes.extend(chord.map(|p| (0.1 + k as f64 * 0.8, 0.85 + k as f64 * 0.8, p)));
        }
        for slope in [1.0, 1.6] {
            let x = play(&notes, slope, 2.8);
            check(&chords(&x, SR, &[0.1, 0.9, 1.7]), &notes, 0.05);
        }
    }

    #[test]
    fn drum_hits_are_told_apart() {
        use crate::drums::Kind;
        // kick+hat, hat, snare, hat, kick, open hat, snare+hat, hat
        let bar: [&[(Kind, u8)]; 8] = [
            &[(Kind::Kick, kit::KICK), (Kind::ClosedHat, kit::HAT)],
            &[(Kind::ClosedHat, kit::HAT)],
            &[(Kind::Snare, kit::SNARE)],
            &[(Kind::ClosedHat, kit::HAT)],
            &[(Kind::Kick, kit::KICK)],
            &[(Kind::OpenHat, kit::OPEN_HAT)],
            &[(Kind::Snare, kit::SNARE)],
            &[(Kind::ClosedHat, kit::HAT)],
        ];
        let mut x = vec![0.0f32; (2.5 * SR) as usize];
        for (k, hits) in bar.iter().enumerate() {
            for (kind, pitch) in *hits {
                // hats sit lower in a beat than the drums
                let vel = if *pitch >= kit::HAT { 0.35 } else { 0.8 };
                let mut v = crate::drums::Voice::pad(*pitch, &crate::drums::Pad::of(*kind), vel, k as u32 + 1);
                let set = crate::drums::Kit::default();
                for o in x.iter_mut().skip((k as f64 * 0.25 * SR) as usize) {
                    if v.done(&set, SR as f32) {
                        break;
                    }
                    *o += v.next(&set, SR as f32);
                }
            }
        }
        let on: Vec<f64> = (0..8).map(|k| k as f64 * 0.25).collect();
        let got = drums(&x, SR, &on);
        for (k, want) in bar.iter().enumerate() {
            let mut a: Vec<u8> = got.iter().filter(|h| h.start == on[k]).map(|h| h.pitch).collect();
            a.sort_unstable();
            let b: Vec<u8> = want.iter().map(|w| w.1).collect();
            assert_eq!(a, b, "hit {k}");
        }
        // kicks alone bring no hats with them
        let mut x = vec![0.0f32; 48_000];
        for at in [0, 24_000] {
            let mut v = crate::drums::Voice::new(36, 0.9, 5);
            x[at..].iter_mut().take(20_000).for_each(|o| *o = v.next(&crate::drums::Kit::default(), SR as f32));
        }
        let got: Vec<u8> = drums(&x, SR, &[0.0, 0.5]).iter().map(|h| h.pitch).collect();
        assert_eq!(got, [kit::KICK, kit::KICK]);
    }
}
