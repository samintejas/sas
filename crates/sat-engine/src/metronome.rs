//! The metronome: a click on every beat, accented on the downbeat, mixed
//! after the master so effects never colour it. Also plays the count-in
//! before recording.
//!
//! The compiler lays the beats out on the timeline ([`ClickGrid`]), so
//! tempo and metre changes are followed exactly; past the last laid-out
//! beat the grid carries on at its last spacing.

/// Where the beats fall, in timeline samples.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClickGrid {
    /// Beats in order: sample, and whether it starts a bar.
    beats: Vec<(i64, bool)>,
    /// Samples per beat after the last one.
    step: f64,
    /// Beats per bar after the last one.
    per_bar: u32,
    /// The last beat's place in its bar (0 = downbeat).
    last_in_bar: u32,
    /// Each beat's place in the song, for plugins: quarter notes from the
    /// start, how many it lasts, its bar and place in it, beats to the bar.
    /// As many as `beats`, or none.
    places: Vec<(f64, f64, i32, u32, u32)>,
}

/// The beat a position is in.
pub(crate) struct BeatAt {
    /// Where it starts and how long it is, in samples.
    pub start: f64,
    pub len: f64,
    /// Quarter notes before it, and in it.
    pub quarter: f64,
    pub quarters: f64,
    pub bar: i32,
    pub in_bar: u32,
    pub per_bar: u32,
}

impl ClickGrid {
    /// The same grid knowing each beat's place in the song: (quarter notes
    /// before it, its length in quarter notes, its bar, its place in the
    /// bar, beats to the bar).
    pub fn with_places(mut self, places: Vec<(f64, f64, i32, u32, u32)>) -> ClickGrid {
        if places.len() == self.beats.len() {
            self.places = places;
        }
        self
    }

    pub(crate) fn at_or_before(&self, pos: i64) -> Option<BeatAt> {
        let i = self.beats.partition_point(|(s, _)| *s <= pos).saturating_sub(1);
        let (start, _) = *self.beats.get(i)?;
        let &(quarter, quarters, bar, in_bar, per_bar) = self.places.get(i)?;
        let start = start as f64;
        if let Some((next, _)) = self.beats.get(i + 1) {
            return Some(BeatAt { start, len: *next as f64 - start, quarter, quarters, bar, in_bar, per_bar });
        }
        let k = ((pos as f64 - start) / self.step).floor().max(0.0);
        let beats = in_bar as u64 + k as u64;
        Some(BeatAt {
            start: start + k * self.step,
            len: self.step,
            quarter: quarter + k * quarters,
            quarters,
            bar: bar + (beats / per_bar.max(1) as u64) as i32,
            in_bar: (beats % per_bar.max(1) as u64) as u32,
            per_bar,
        })
    }

    /// A grid of `beats` (sample, downbeat), carrying on after the last at
    /// `step` samples per beat, `per_bar` beats to the bar, the last beat
    /// being number `last_in_bar` of its bar.
    pub fn new(beats: Vec<(i64, bool)>, step: f64, per_bar: u32, last_in_bar: u32) -> ClickGrid {
        ClickGrid { beats, step: step.max(1.0), per_bar: per_bar.max(1), last_in_bar, places: Vec::new() }
    }

    /// The first beat at or after `pos`: its sample and whether it starts a bar.
    pub fn next_at(&self, pos: i64) -> Option<(i64, bool)> {
        let i = self.beats.partition_point(|(s, _)| *s < pos);
        if let Some(b) = self.beats.get(i) {
            return Some(*b);
        }
        let (last, _) = *self.beats.last()?;
        let k = ((pos - last) as f64 / self.step).ceil().max(1.0);
        let mut s = last + (k * self.step).round() as i64;
        let mut k = k as u64;
        if s < pos {
            k += 1;
            s = last + (k as f64 * self.step).round() as i64;
        }
        Some((s, (self.last_in_bar as u64 + k) % self.per_bar as u64 == 0))
    }
}

/// Most clicks started inside one block.
pub(crate) const MAX_CLICKS: usize = 8;

/// The click's length in seconds.
const CLICK_SECS: f64 = 0.04;

/// A click that is sounding.
#[derive(Debug, Default)]
pub(crate) struct Click {
    phase: f32,
    step: f32,
    amp: f32,
    decay: f32,
    left: u32,
}

impl Click {
    /// Starts a click (higher and louder on a downbeat).
    pub(crate) fn start(&mut self, accent: bool, level: f32, sr: f64) {
        let hz = if accent { 1568.0 } else { 1046.5 };
        self.phase = 0.0;
        self.step = (hz / sr) as f32;
        self.amp = level * if accent { 1.0 } else { 0.6 };
        // down 60 dB over the click
        self.decay = (-6.9 / (CLICK_SECS * sr)).exp() as f32;
        self.left = (CLICK_SECS * sr) as u32;
    }

    /// Adds the click to `l` and `r`.
    pub(crate) fn mix(&mut self, l: &mut [f32], r: &mut [f32]) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            if self.left == 0 {
                return;
            }
            let s = (self.phase * core::f32::consts::TAU).sin() * self.amp;
            self.phase = (self.phase + self.step).fract();
            self.amp *= self.decay;
            self.left -= 1;
            *a += s;
            *b += s;
        }
    }
}

/// The count-in in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CountIn {
    /// Samples still to go.
    pub left: i64,
    /// Samples done.
    pub done: i64,
    /// Samples per beat.
    pub step: f64,
    /// Beats per bar.
    pub per_bar: u32,
}

impl CountIn {
    /// Beats starting in the next `n` samples: (offset, downbeat).
    pub(crate) fn beats(&self, n: i64, out: &mut [(usize, bool); MAX_CLICKS]) -> usize {
        let mut k = (self.done as f64 / self.step).ceil() as u64;
        let mut count = 0;
        while count < MAX_CLICKS {
            let s = (k as f64 * self.step).round() as i64;
            if s >= self.done + n {
                break;
            }
            if s >= self.done {
                out[count] = ((s - self.done) as usize, k % self.per_bar as u64 == 0);
                count += 1;
            }
            k += 1;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_carries_on_past_its_last_beat() {
        let g = ClickGrid::new(vec![(0, true), (100, false), (200, false), (300, false)], 100.0, 4, 3);
        assert_eq!(g.next_at(0), Some((0, true)));
        assert_eq!(g.next_at(1), Some((100, false)));
        assert_eq!(g.next_at(301), Some((400, true)), "the next bar");
        assert_eq!(g.next_at(400), Some((400, true)));
        assert_eq!(g.next_at(450), Some((500, false)));
        assert_eq!(ClickGrid::default().next_at(0), None);
    }

    #[test]
    fn count_in_beats_land_on_their_samples() {
        let c = CountIn { left: 800, done: 0, step: 100.0, per_bar: 4 };
        let mut out = [(0, false); MAX_CLICKS];
        assert_eq!(c.beats(250, &mut out), 3);
        assert_eq!(&out[..3], &[(0, true), (100, false), (200, false)]);
        let c = CountIn { done: 350, ..c };
        assert_eq!(c.beats(100, &mut out), 1);
        assert_eq!(out[0], (50, true));
    }
}
