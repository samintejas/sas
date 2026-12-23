//! Buses between tracks: a send on one track writes a signal that a
//! receive on any track reads [`BUS_DELAY`] samples later. The delay lets
//! every track run in any order (and on any thread): within one job of at
//! most [`BUS_DELAY`] samples, the samples read were all written by an
//! earlier job.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::instrument::POLY_BLOCK;

/// Buses a project has.
pub const BUSES: usize = 8;
/// Most sends writing to the buses, over all tracks.
pub const MAX_BUS_SENDS: usize = 32;
/// How late a receive hears its bus, in samples: one internal block. The
/// schedule runs at most this many samples at a time while buses are used.
pub const BUS_DELAY: usize = POLY_BLOCK;
/// Samples each send keeps: what is read now and what is written now.
const RING: usize = 2 * BUS_DELAY;

/// The buses of a schedule. Each send writes its own lane (both channels),
/// so what a bus sums comes out the same whatever order the tracks run in;
/// a receive sums the lanes of its bus in lane order. Samples are indexed
/// by their count since the schedule started (`at`, advanced by the
/// schedule between jobs).
#[derive(Debug)]
pub struct Buses {
    /// The bus of each lane.
    lanes: Box<[u8]>,
    data: Box<[AtomicU32]>,
    at: AtomicU64,
}

impl Buses {
    /// Buses written by sends to `lanes` (the bus of each send, at most
    /// [`MAX_BUS_SENDS`]), all silent.
    pub fn new(mut lanes: Vec<u8>) -> Buses {
        lanes.truncate(MAX_BUS_SENDS);
        let data = (0..lanes.len() * 2 * RING).map(|_| AtomicU32::new(0)).collect();
        Buses { lanes: lanes.into(), data, at: AtomicU64::new(0) }
    }

    /// Sends writing to the buses.
    pub fn sends(&self) -> usize {
        self.lanes.len()
    }

    /// Samples run so far: the count of the first sample of the open job.
    pub fn at(&self) -> u64 {
        self.at.load(Ordering::Relaxed)
    }

    fn slot(&self, lane: usize, ch: usize, t: u64) -> Option<&AtomicU32> {
        self.data.get((lane * 2 + ch) * RING + (t % RING as u64) as usize)
    }

    /// Channel `ch` (0 left, 1 right) of `bus` heard at sample `t`: what
    /// its sends wrote [`BUS_DELAY`] samples earlier, summed.
    pub fn get(&self, bus: usize, ch: usize, t: u64) -> f32 {
        let Some(t) = t.checked_sub(BUS_DELAY as u64) else { return 0.0 };
        let mut v = 0.0;
        for (lane, b) in self.lanes.iter().enumerate() {
            if *b as usize == bus
                && let Some(a) = self.slot(lane, ch, t)
            {
                v += f32::from_bits(a.load(Ordering::Relaxed));
            }
        }
        v
    }

    /// `bus` heard at sample `t`, its two channels averaged.
    pub fn mono(&self, bus: usize, t: u64) -> f32 {
        (self.get(bus, 0, t) + self.get(bus, 1, t)) * 0.5
    }

    /// Writes sample `t` of `lane`.
    pub(crate) fn set(&self, lane: usize, t: u64, l: f32, r: f32) {
        for (ch, v) in [(0, l), (1, r)] {
            if let Some(a) = self.slot(lane, ch, t) {
                a.store(v.to_bits(), Ordering::Relaxed);
            }
        }
    }

    /// Silences the next `n` samples of every lane, ahead of a job (a send
    /// that does not run then writes nothing).
    pub(crate) fn clear(&self, n: usize) {
        let at = self.at();
        for lane in 0..self.lanes.len() {
            for t in at..at + n.min(BUS_DELAY) as u64 {
                self.set(lane, t, 0.0, 0.0);
            }
        }
    }

    /// Counts `n` more samples run.
    pub(crate) fn advance(&self, n: usize) {
        self.at.fetch_add(n as u64, Ordering::Relaxed);
    }

    /// New, silent buses with the same sends (for a copied schedule).
    pub(crate) fn fresh(&self) -> Arc<Buses> {
        Arc::new(Buses::new(self.lanes.to_vec()))
    }
}

impl PartialEq for Buses {
    fn eq(&self, other: &Self) -> bool {
        self.lanes == other.lanes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_receive_hears_its_sends_summed_a_block_late() {
        let b = Buses::new(vec![2, 5, 2]);
        for t in 0..300u64 {
            if t % BUS_DELAY as u64 == 0 {
                b.clear(BUS_DELAY);
            }
            let want = if t >= BUS_DELAY as u64 { 3.0 * (t - BUS_DELAY as u64) as f32 } else { 0.0 };
            assert_eq!(b.get(2, 0, t), want);
            assert_eq!(b.get(5, 1, t), if t >= BUS_DELAY as u64 { -1.0 } else { 0.0 });
            assert_eq!(b.get(0, 0, t), 0.0);
            b.set(0, t, t as f32, 0.0);
            b.set(2, t, 2.0 * t as f32, 0.0);
            b.set(1, t, 0.0, -1.0);
            if t % BUS_DELAY as u64 == BUS_DELAY as u64 - 1 {
                b.advance(BUS_DELAY);
            }
        }
    }

    #[test]
    fn a_send_that_stops_falls_silent() {
        let b = Buses::new(vec![0]);
        b.clear(BUS_DELAY);
        for t in 0..BUS_DELAY as u64 {
            b.set(0, t, 1.0, 1.0);
        }
        b.advance(BUS_DELAY);
        b.clear(BUS_DELAY);
        assert_eq!(b.mono(0, BUS_DELAY as u64), 1.0);
        b.advance(BUS_DELAY);
        b.clear(BUS_DELAY);
        assert_eq!(b.mono(0, 2 * BUS_DELAY as u64), 0.0);
    }
}
