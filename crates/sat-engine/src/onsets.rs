//! Transient detection: where the hits in a sound start.
//!
//! The sound is cut into short hops; each hop's energy of the first
//! difference (which leans on the highs, where attacks live) is compared
//! with the hops just before it. A hop several times louder than its recent
//! past starts a transient, which is then placed on the first frame that
//! rises clearly in that hop. Hits closer than [`MIN_GAP_S`] merge.

use crate::sampler::Sample;

/// Hop length, in frames at 48 kHz (scaled for other rates).
const HOP_48K: usize = 256;
/// Hops of history a hop is compared with.
const HISTORY: usize = 6;
/// How much louder than its history a hop must be.
const RISE: f32 = 4.0;
/// Hits closer than this, in seconds, count once.
pub const MIN_GAP_S: f64 = 0.06;

/// Frames where transients start, rising. `sensitivity` from 0 to 1 lowers
/// the threshold (0.5 is the default).
pub fn onsets(s: &Sample, sensitivity: f32) -> Vec<u64> {
    let n = s.frames();
    let hop = ((HOP_48K as f64 * s.rate as f64 / 48_000.0).round() as usize).max(32);
    if n < hop * 2 {
        return Vec::new();
    }
    let mono = |i: usize| (s.l[i] + s.r.get(i).copied().unwrap_or(s.l[i])) * 0.5;
    let diff = |i: usize| if i == 0 { mono(0) } else { mono(i) - mono(i - 1) };
    let hops = n / hop;
    let energy: Vec<f32> = (0..hops).map(|k| (k * hop..(k + 1) * hop).map(|i| diff(i).powi(2)).sum()).collect();
    let peak = energy.iter().fold(0.0f32, |m, e| m.max(*e));
    if peak <= 0.0 {
        return Vec::new();
    }
    let floor = peak * 1e-4;
    let rise = RISE * (1.5 - sensitivity.clamp(0.0, 1.0));
    let gap = (MIN_GAP_S * s.rate as f64) as u64;
    let mut out: Vec<u64> = Vec::new();
    for k in 0..hops {
        let past = &energy[k.saturating_sub(HISTORY)..k];
        let mean = if past.is_empty() { 0.0 } else { past.iter().sum::<f32>() / past.len() as f32 };
        if energy[k] < floor || energy[k] < mean * rise + floor * 0.1 {
            continue;
        }
        // the first frame in this hop that rises clearly
        let span = k * hop..(k + 1) * hop;
        let top = span.clone().map(|i| diff(i).abs()).fold(0.0f32, f32::max);
        let at = span.clone().find(|&i| diff(i).abs() >= top * 0.3).unwrap_or(span.start) as u64;
        if out.last().is_none_or(|&p| at >= p + gap) {
            out.push(at);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_are_found_where_they_start() {
        // a decaying noise-ish hit every 12_345 frames over a quiet hum
        let n = 100_000;
        let mut l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.01).sin() * 0.01).collect();
        let hits = [1_000usize, 13_345, 25_690, 38_035, 70_000];
        for &h in &hits {
            for j in 0..4_000 {
                let v = ((j * 7919 % 97) as f32 / 48.0 - 1.0) * (-(j as f32) / 600.0).exp();
                l[h + j] += v * 0.8;
            }
        }
        let s = Sample { rate: 48_000.0, r: l.clone(), l };
        let got = onsets(&s, 0.5);
        assert_eq!(got.len(), hits.len(), "{got:?}");
        for (g, h) in got.iter().zip(hits) {
            assert!(g.abs_diff(h as u64) < 8, "{g} vs {h}");
        }
    }

    #[test]
    fn silence_and_steady_tones_have_none() {
        let s = Sample { rate: 48_000.0, l: vec![0.0; 48_000], r: vec![0.0; 48_000] };
        assert!(onsets(&s, 0.5).is_empty());
        let l: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let s = Sample { rate: 48_000.0, r: l.clone(), l };
        // only the very start may count
        assert!(onsets(&s, 0.5).len() <= 1);
    }
}
