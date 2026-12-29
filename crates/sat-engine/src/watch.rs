//! What a scope, spectrum or level history shows: the sound going past, kept
//! in a ring the audio thread writes and the screen reads, without locks. A
//! read that races a write may show a few samples of the next sweep, which
//! no picture shows for longer than a frame.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};

/// Frames kept (a power of two): about a sixth of a second.
pub const WATCH_FRAMES: usize = 8192;
/// Levels kept.
pub const WATCH_LEVELS: usize = 512;
/// Frames each level covers.
pub const WATCH_STEP: usize = 1024;

/// The last of the sound at one point of a chain, and its levels over the
/// last several seconds.
#[derive(Debug)]
pub struct Watch {
    /// Left and right packed into one word per frame.
    ring: Box<[AtomicU64]>,
    /// Frames written.
    at: AtomicU64,
    /// Peak and RMS of each step, packed the same way.
    levels: Box<[AtomicU64]>,
    /// The step under way: peak and the sum of squares so far.
    peak: AtomicU32,
    sum: AtomicU32,
}

fn pack(a: f32, b: f32) -> u64 {
    (a.to_bits() as u64) << 32 | b.to_bits() as u64
}

fn unpack(x: u64) -> (f32, f32) {
    (f32::from_bits((x >> 32) as u32), f32::from_bits(x as u32))
}

impl Default for Watch {
    fn default() -> Watch {
        let ring = |n: usize| (0..n).map(|_| AtomicU64::new(0)).collect();
        Watch {
            ring: ring(WATCH_FRAMES),
            at: AtomicU64::new(0),
            levels: ring(WATCH_LEVELS),
            peak: AtomicU32::new(0),
            sum: AtomicU32::new(0),
        }
    }
}

impl Watch {
    /// Takes in a block (audio thread, one writer).
    pub fn write(&self, l: &[f32], r: &[f32]) {
        let mut at = self.at.load(Relaxed);
        let mut peak = f32::from_bits(self.peak.load(Relaxed));
        let mut sum = f32::from_bits(self.sum.load(Relaxed));
        for (&l, &r) in l.iter().zip(r) {
            self.ring[at as usize % WATCH_FRAMES].store(pack(l, r), Relaxed);
            at += 1;
            peak = peak.max(l.abs()).max(r.abs());
            sum += (l * l + r * r) * 0.5;
            if at as usize % WATCH_STEP == 0 {
                let step = (at as usize / WATCH_STEP - 1) % WATCH_LEVELS;
                self.levels[step].store(pack(peak, (sum / WATCH_STEP as f32).sqrt()), Relaxed);
                (peak, sum) = (0.0, 0.0);
            }
        }
        self.peak.store(peak.to_bits(), Relaxed);
        self.sum.store(sum.to_bits(), Relaxed);
        self.at.store(at, Release);
    }

    /// Frames written so far: nothing moved while it stays the same.
    pub fn written(&self) -> u64 {
        self.at.load(Acquire)
    }

    /// The last `n` frames (left, right), oldest first; silence where there
    /// was none yet.
    pub fn last(&self, n: usize) -> Vec<(f32, f32)> {
        let n = n.min(WATCH_FRAMES);
        let at = self.written() as usize + WATCH_FRAMES;
        (at - n..at).map(|i| unpack(self.ring[i % WATCH_FRAMES].load(Relaxed))).collect()
    }

    /// The last `n` levels (peak, RMS), oldest first.
    pub fn history(&self, n: usize) -> Vec<(f32, f32)> {
        let n = n.min(WATCH_LEVELS);
        let at = self.written() as usize / WATCH_STEP + WATCH_LEVELS;
        (at - n..at).map(|i| unpack(self.levels[i % WATCH_LEVELS].load(Relaxed))).collect()
    }

    /// Goes on from what `old` had, so a picture survives an edit
    /// (allocation-free).
    pub(crate) fn adopt(&self, old: &Watch) {
        for (a, b) in self.ring.iter().zip(&old.ring).chain(self.levels.iter().zip(&old.levels)) {
            a.store(b.load(Relaxed), Relaxed);
        }
        self.peak.store(old.peak.load(Relaxed), Relaxed);
        self.sum.store(old.sum.load(Relaxed), Relaxed);
        self.at.store(old.at.load(Relaxed), Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_the_last_frames_and_levels() {
        let w = Watch::default();
        assert_eq!(w.last(3), [(0.0, 0.0); 3]);
        for i in 0..100 {
            let x = vec![if i < 50 { 0.25 } else { 0.5 }; 256];
            w.write(&x, &x.iter().map(|v| -v).collect::<Vec<_>>());
        }
        assert_eq!(w.last(2), [(0.5, -0.5); 2]);
        let h = w.history(20);
        assert_eq!((h[19], h[0]), ((0.5, 0.5), (0.25, 0.25)));
        // a copy goes on where the old one was
        let n = Watch::default();
        n.adopt(&w);
        n.write(&[1.0], &[1.0]);
        assert_eq!(n.last(2), [(0.5, -0.5), (1.0, 1.0)]);
        assert_eq!(n.history(20), h);
    }
}
