//! Note lengths, and where the song is: what modules that follow the
//! song's clock share.

/// The note lengths a module can follow, shortest first (`t` a triplet,
/// `.` dotted).
pub const LENGTHS: &[&str] = &[
    "1/64", "1/32", "1/16t", "1/16", "1/8t", "1/16.", "1/8", "1/4t", "1/8.", "1/4", "1/2t", "1/4.", "1/2", "1/2.",
    "1 bar", "2 bars", "4 bars", "8 bars",
];

/// The length's place in [`LENGTHS`], if it is one.
pub const fn length(name: &str) -> f32 {
    let mut i = 0;
    while i < LENGTHS.len() {
        let (a, b) = (LENGTHS[i].as_bytes(), name.as_bytes());
        let mut same = a.len() == b.len();
        let mut k = 0;
        while same && k < a.len() {
            same = a[k] == b[k];
            k += 1;
        }
        if same {
            return i as f32;
        }
        i += 1;
    }
    panic!("no such length")
}

/// Lengths below a bar, in quarter notes.
const BEATS: [f64; 14] =
    [1.0 / 16.0, 0.125, 1.0 / 6.0, 0.25, 1.0 / 3.0, 0.375, 0.5, 2.0 / 3.0, 0.75, 1.0, 4.0 / 3.0, 1.5, 2.0, 3.0];
/// The rest, in bars.
const BARS: [f64; 4] = [1.0, 2.0, 4.0, 8.0];

/// Where the song is over a stretch of samples: sample `k` of it is read
/// with the methods below. Every number comes from the position alone, so
/// however a render is cut into blocks (or wherever it starts) a sample of
/// the song reads the same.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SongAt {
    /// Quarter notes from the song's start, at sample `-from`.
    pub beat: f64,
    /// Bars from the song's start, with the way into this one.
    pub bar: f64,
    /// Quarter notes in this bar.
    pub bar_beats: f64,
    /// Quarter notes per sample.
    pub inc: f64,
    /// The song is playing (else its clock runs on by itself).
    pub playing: bool,
    /// Samples added to every sample asked for.
    pub from: i64,
}

impl Default for SongAt {
    fn default() -> SongAt {
        SongAt { beat: 0.0, bar: 0.0, bar_beats: 4.0, inc: 120.0 / 60.0 / 48_000.0, playing: false, from: 0 }
    }
}

/// Keeps a sample meant to be on a beat from falling just before it.
const EDGE: f64 = 1e-7;

impl SongAt {
    /// The stretch starting `n` samples later.
    pub fn at(mut self, n: i64) -> SongAt {
        self.from += n;
        self
    }

    /// Which cycle of length `len` (a place in [`LENGTHS`]) sample `k` is
    /// in, counted from the song's start, and how far through it, 0–1.
    /// Notes count quarter notes; bars count bars, so they stay on the bar
    /// line when the metre changes.
    pub fn cycle(&self, len: f32, k: usize) -> (i64, f32) {
        let beats = (self.from + k as i64) as f64 * self.inc;
        let i = index(len);
        let x = match BEATS.get(i) {
            Some(l) => (self.beat + beats) / l,
            None => (self.bar + beats / self.bar_beats) / BARS[i - BEATS.len()],
        } + EDGE;
        let n = x.floor();
        (n as i64, ((x - n) as f32).min(0.999_999_9))
    }

    /// Cycles of length `len` per sample.
    pub fn rate(&self, len: f32) -> f32 {
        (self.inc / self.beats(len)) as f32
    }

    /// Length `len` in quarter notes.
    pub fn beats(&self, len: f32) -> f64 {
        let i = index(len);
        BEATS.get(i).copied().unwrap_or_else(|| BARS[i - BEATS.len()] * self.bar_beats)
    }

    /// Quarter notes into the bar at sample `k`.
    pub fn into_bar(&self, k: usize) -> f64 {
        const BAR: f32 = length("1 bar");
        self.cycle(BAR, k).1 as f64 * self.bar_beats
    }
}

fn index(len: f32) -> usize {
    (len.round().max(0.0) as usize).min(LENGTHS.len() - 1)
}

/// A value from -1 to 1 that depends only on `step` and `seed`.
pub fn random_at(step: i64, seed: u32) -> f32 {
    let mut x = (step as u64) ^ ((seed as u64) << 32) ^ 0x9e37_79b9_7f4a_7c15;
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u32 << 23) as f32 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_rise_and_cycles_land_on_the_beat() {
        assert_eq!(LENGTHS.len(), BEATS.len() + BARS.len());
        let s = SongAt::default();
        for (i, name) in LENGTHS.iter().enumerate().skip(1) {
            assert!(s.beats(i as f32) > s.beats(i as f32 - 1.0), "{name}");
        }
        assert_eq!(s.beats(length("1/8.")), 0.75);
        // 24000 samples to the beat
        assert_eq!(s.cycle(length("1/4"), 24_000), (1, s.cycle(length("1/4"), 0).1));
        assert_eq!(s.cycle(length("1/4"), 23_999).0, 0);
        assert!((s.cycle(length("1/4"), 12_000).1 - 0.5).abs() < 1e-4);
        assert_eq!(s.at(96_000).cycle(length("1 bar"), 0).0, 1);
        // however it is reached
        assert_eq!(s.at(700).cycle(3.0, 5), s.cycle(3.0, 705));
    }

    #[test]
    fn bars_follow_the_metre() {
        // bar 5, in 3/4, one beat in
        let s = SongAt { beat: 17.0, bar: 5.0 + 1.0 / 3.0, bar_beats: 3.0, ..SongAt::default() };
        assert_eq!(s.cycle(length("1 bar"), 0).0, 5);
        assert_eq!(s.cycle(length("1 bar"), 48_000).0, 6);
        assert!((s.into_bar(0) - 1.0).abs() < 1e-3);
        assert_eq!(s.cycle(length("2 bars"), 0).0, 2);
    }

    #[test]
    fn random_values_repeat_and_spread() {
        let v: Vec<f32> = (-500..500).map(|i| random_at(i, 7)).collect();
        assert!(v.iter().all(|x| (-1.0..=1.0).contains(x)));
        assert!(v.iter().sum::<f32>().abs() / 1000.0 < 0.1);
        assert_eq!(random_at(3, 7), v[503]);
        assert_ne!(random_at(3, 8), v[503]);
    }
}
