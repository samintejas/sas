//! Live pictures of signals inside a track: the screen names the ports it
//! wants to see and the nodes that make them write them down as they go by.
//! A schedule carries the list of its ports, so nothing is compiled again
//! when a picture opens or closes, and while none is open a node only looks
//! at one flag per stretch.
//!
//! Each picture is a ring one node writes and the screen reads, without
//! locks. A read that races a write, or a picture just pointed at another
//! port, may show a few wrong samples for a frame.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};

/// Most ports seen at once.
pub const PROBES: usize = 64;
/// Samples kept of each (a power of two): about a sixth of a second.
pub const PROBE_FRAMES: usize = 8192;
/// Spans kept of each, for slow signals.
pub const PROBE_SPANS: usize = 1024;
/// Samples each span covers.
pub const PROBE_STEP: usize = 256;

/// A port a node can show: its key (never 0) and the register it is in.
pub type ProbePort = (u64, crate::Reg);

/// Which pictures a node writes in a stretch: (picture, register).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wanted {
    list: [(u8, crate::Reg); PROBES],
    n: usize,
}

impl Wanted {
    pub(crate) fn iter(&self) -> impl Iterator<Item = (usize, crate::Reg)> + '_ {
        self.list[..self.n].iter().map(|(p, r)| (*p as usize, *r))
    }
}

/// The last of one signal. NaN is where nothing made it: no voice sounded.
#[derive(Debug)]
pub struct Probe {
    /// The port shown (0: none).
    key: AtomicU64,
    /// Samples written, ever.
    at: AtomicU64,
    /// `at` when it was pointed at this port: what is older is another's.
    since: AtomicU64,
    ring: Box<[AtomicU32]>,
    /// The lowest and highest of each span, packed into one word.
    spans: Box<[AtomicU64]>,
}

impl Probe {
    fn new() -> Probe {
        Probe {
            key: AtomicU64::new(0),
            at: AtomicU64::new(0),
            since: AtomicU64::new(0),
            ring: (0..PROBE_FRAMES).map(|_| AtomicU32::new(0)).collect(),
            spans: (0..PROBE_SPANS).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    /// Writes sample `k` of the stretch under way.
    fn put(&self, k: usize, v: f32) {
        let at = self.at.load(Relaxed) as usize + k;
        self.ring[at % PROBE_FRAMES].store(v.to_bits(), Relaxed);
    }

    /// Ends a stretch of `n` samples.
    fn advance(&self, n: usize) {
        let from = self.at.load(Relaxed) as usize;
        let to = from + n;
        for s in from / PROBE_STEP..to / PROBE_STEP {
            let a = s * PROBE_STEP;
            // a comparison with NaN is false, so it never counts
            let (mut lo, mut hi) = (f32::NAN, f32::NAN);
            for i in a..a + PROBE_STEP {
                let v = f32::from_bits(self.ring[i % PROBE_FRAMES].load(Relaxed));
                lo = lo.min(v);
                hi = hi.max(v);
            }
            let packed = (lo.to_bits() as u64) << 32 | hi.to_bits() as u64;
            self.spans[s % PROBE_SPANS].store(packed, Relaxed);
        }
        self.at.store(to as u64, Release);
    }

    /// Samples written so far: nothing moved while it stays the same.
    pub fn written(&self) -> u64 {
        self.at.load(Acquire)
    }

    /// The last `n` samples, oldest first; NaN where nothing made it.
    pub fn last(&self, n: usize) -> Vec<f32> {
        // the oldest few may be written over while they are read
        let n = n.min(PROBE_FRAMES);
        let (at, since) = (self.written() as i64, self.since.load(Relaxed) as i64);
        (at - n as i64..at)
            .map(|i| match i >= since {
                true => f32::from_bits(self.ring[i as usize % PROBE_FRAMES].load(Relaxed)),
                false => f32::NAN,
            })
            .collect()
    }

    /// The lowest and highest of the last `n` spans, oldest first; NaN
    /// where nothing made it.
    pub fn spans(&self, n: usize) -> Vec<(f32, f32)> {
        let n = n.min(PROBE_SPANS);
        let at = (self.written() / PROBE_STEP as u64) as i64;
        let since = self.since.load(Relaxed).div_ceil(PROBE_STEP as u64) as i64;
        (at - n as i64..at)
            .map(|i| match i >= since {
                true => {
                    let x = self.spans[i as usize % PROBE_SPANS].load(Relaxed);
                    (f32::from_bits((x >> 32) as u32), f32::from_bits(x as u32))
                }
                false => (f32::NAN, f32::NAN),
            })
            .collect()
    }

    /// The value now, if something makes it.
    pub fn now(&self) -> Option<f32> {
        self.last(1).first().copied().filter(|v| !v.is_nan())
    }
}

/// The pictures of a project, shared by the screen and the nodes.
#[derive(Debug)]
pub struct Probes {
    /// Pictures in use, a bit each.
    on: AtomicU64,
    all: Box<[Probe]>,
}

impl Default for Probes {
    fn default() -> Probes {
        Probes { on: AtomicU64::new(0), all: (0..PROBES).map(|_| Probe::new()).collect() }
    }
}

impl PartialEq for Probes {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Probes {
    /// Shows these ports and no others (at most [`PROBES`]; one thread).
    /// Those already shown carry on.
    pub fn show(&self, keys: &[u64]) {
        let mut on = 0u64;
        for (i, p) in self.all.iter().enumerate() {
            let key = p.key.load(Relaxed);
            if key != 0 && keys.contains(&key) {
                on |= 1 << i;
            } else if key != 0 {
                p.key.store(0, Relaxed);
            }
        }
        for &key in keys.iter().filter(|k| **k != 0) {
            if self.all.iter().any(|p| p.key.load(Relaxed) == key) {
                continue;
            }
            let Some(i) = self.all.iter().position(|p| p.key.load(Relaxed) == 0) else { break };
            let p = &self.all[i];
            p.since.store(p.at.load(Relaxed), Relaxed);
            p.key.store(key, Release);
            on |= 1 << i;
        }
        if self.on.load(Relaxed) != on {
            self.on.store(on, Release);
        }
    }

    /// The picture of port `key`, if it is shown.
    pub fn get(&self, key: u64) -> Option<&Probe> {
        self.all.iter().find(|p| key != 0 && p.key.load(Relaxed) == key)
    }

    /// Which of `ports` are shown (audio thread).
    #[inline]
    pub(crate) fn wanted(&self, ports: &[ProbePort]) -> Option<Wanted> {
        let mut on = self.on.load(Relaxed);
        if on == 0 || ports.is_empty() {
            return None;
        }
        let mut w = Wanted { list: [(0, 0); PROBES], n: 0 };
        while on != 0 {
            let i = on.trailing_zeros() as usize;
            on &= on - 1;
            let key = self.all[i].key.load(Acquire);
            if let Some((_, reg)) = ports.iter().find(|(k, _)| key != 0 && *k == key) {
                w.list[w.n] = (i as u8, *reg);
                w.n += 1;
            }
        }
        (w.n > 0).then_some(w)
    }

    /// Writes `v` as sample `k` of the stretch under way on picture `i`.
    #[inline]
    pub(crate) fn put(&self, i: usize, k: usize, v: f32) {
        self.all[i].put(k, v);
    }

    /// Ends a stretch of `n` samples on picture `i`.
    pub(crate) fn advance(&self, i: usize, n: usize) {
        self.all[i].advance(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_the_ports_asked_for() {
        let p = Probes::default();
        let ports = [(7, 3), (9, 4)];
        assert!(p.wanted(&ports).is_none(), "nothing is shown");
        p.show(&[9, 11]);
        let w = p.wanted(&ports).unwrap();
        let (i, reg) = w.iter().next().unwrap();
        assert_eq!((w.iter().count(), reg), (1, 4));
        for block in 0..8 {
            for k in 0..128 {
                p.put(i, k, if block < 4 { k as f32 } else { f32::NAN });
            }
            p.advance(i, 128);
        }
        let s = p.get(9).unwrap();
        assert_eq!(s.written(), 1024);
        assert_eq!(s.now(), None);
        // two spans of the signal, two of nothing, and none from before
        let v = s.spans(5);
        assert!(v[0].0.is_nan() && v[3].1.is_nan() && v[4].0.is_nan());
        assert_eq!(v[1..3], [(0.0, 127.0); 2]);
        // another port in its place starts empty, one that stays carries on
        p.show(&[9]);
        assert_eq!(p.get(9).unwrap().written(), 1024);
        assert!(p.get(11).is_none());
        p.show(&[7]);
        assert!(p.get(7).unwrap().last(2000).iter().all(|v| v.is_nan()));
        p.show(&[]);
        assert!(p.wanted(&ports).is_none());
    }

    #[test]
    fn more_ports_than_pictures_shows_the_first() {
        let p = Probes::default();
        let keys: Vec<u64> = (1..=PROBES as u64 + 40).collect();
        p.show(&keys);
        assert!(p.get(PROBES as u64).is_some() && p.get(PROBES as u64 + 1).is_none());
    }
}
