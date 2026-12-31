//! Live pictures of signals inside a track: the screen names the ports it
//! wants to see and the nodes that make them write them down as they go by.
//! A schedule carries the list of its ports, so nothing is compiled again
//! when a picture opens or closes, and while none is open a node only looks
//! at one flag per stretch.
//!
//! Each picture is a ring one node writes and the screen reads, without
//! locks. A read that races a write, or a picture just pointed at another
//! port, may show a few wrong samples for a frame.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::*, fence};

use sat_dsp::sync::SongAt;

/// Most ports seen at once.
pub const PROBES: usize = 64;
/// Samples kept of each (a power of two): about a sixth of a second.
pub const PROBE_FRAMES: usize = 8192;
/// Spans kept of each, for slow signals.
pub const PROBE_SPANS: usize = 16_384;
/// Samples each span covers.
pub const PROBE_STEP: usize = 64;
/// Note starts kept of each.
const NOTES: usize = 8;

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
    /// Where the song was at sample `song_at`: beat, bar, beats to the bar
    /// and beats a sample.
    song: [AtomicU64; 4],
    /// Stored before `song`, as `at` is after it: the two agree when what
    /// was read between them belongs together.
    song_at: AtomicU64,
    /// Samples at which the last notes shown started, and how many did.
    notes: [AtomicU64; NOTES],
    started: AtomicU64,
    /// The age of the newest of them.
    age: AtomicU64,
}

impl Probe {
    fn new() -> Probe {
        Probe {
            key: AtomicU64::new(0),
            at: AtomicU64::new(0),
            since: AtomicU64::new(0),
            ring: (0..PROBE_FRAMES).map(|_| AtomicU32::new(0)).collect(),
            spans: (0..PROBE_SPANS).map(|_| AtomicU64::new(0)).collect(),
            song: Default::default(),
            song_at: AtomicU64::new(0),
            notes: Default::default(),
            started: AtomicU64::new(0),
            age: AtomicU64::new(0),
        }
    }

    /// Writes sample `k` of the stretch under way.
    fn put(&self, k: usize, v: f32) {
        let at = self.at.load(Relaxed) as usize + k;
        self.ring[at % PROBE_FRAMES].store(v.to_bits(), Relaxed);
    }

    /// A note of this `age` is shown from here on; a new one starts here.
    fn note(&self, age: u64) {
        if age <= self.age.load(Relaxed) {
            return;
        }
        self.age.store(age, Relaxed);
        let (at, n) = (self.at.load(Relaxed), self.started.load(Relaxed));
        // the notes of a chord start one picture
        if n == 0 || self.notes[(n as usize - 1) % NOTES].load(Relaxed) != at {
            self.notes[n as usize % NOTES].store(at, Relaxed);
            self.started.store(n + 1, Release);
        }
    }

    /// Ends a stretch of `n` samples, after which the song is at `song`.
    fn advance(&self, n: usize, song: &SongAt) {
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
        self.song_at.store(to as u64, Relaxed);
        fence(Release);
        let gone = song.from as f64 * song.inc;
        let now = [song.beat + gone, song.bar + gone / song.bar_beats, song.bar_beats, song.inc];
        for (a, v) in self.song.iter().zip(now) {
            a.store(v.to_bits(), Relaxed);
        }
        self.at.store(to as u64, Release);
    }

    /// Samples written so far, and where the song is there.
    pub fn song(&self) -> (u64, SongAt) {
        let mut out = (0, SongAt::default());
        for _ in 0..8 {
            let at = self.at.load(Acquire);
            let [beat, bar, bar_beats, inc] = [0, 1, 2, 3].map(|i| f64::from_bits(self.song[i].load(Relaxed)));
            fence(Acquire);
            if at > 0 && inc > 0.0 {
                out = (at, SongAt { beat, bar, bar_beats, inc, ..SongAt::default() });
            }
            if self.song_at.load(Relaxed) == at {
                break;
            }
        }
        out
    }

    /// The samples the last notes started at, newest first.
    pub fn notes(&self) -> Vec<u64> {
        let (n, since) = (self.started.load(Acquire) as usize, self.since.load(Relaxed));
        let last = (n.saturating_sub(NOTES - 1)..n).rev().map(|i| self.notes[i % NOTES].load(Relaxed));
        last.filter(|at| *at >= since).collect()
    }

    /// The first sample that is this port's.
    pub fn since(&self) -> u64 {
        self.since.load(Relaxed)
    }

    /// The lowest and highest of samples `from..to` (as counted by
    /// [`Probe::written`]), to a span or so; NaN where nothing made it or
    /// it is not kept any more.
    pub fn range(&self, from: i64, to: i64) -> (f32, f32) {
        let (at, since) = (self.written() as i64, self.since.load(Relaxed) as i64);
        let mut out = (f32::NAN, f32::NAN);
        let step = PROBE_STEP as i64;
        let to = to.min(at);
        if to - from < step && from >= at - PROBE_FRAMES as i64 + 1024 {
            for i in from.max(since)..to {
                let v = f32::from_bits(self.ring[i as usize % PROBE_FRAMES].load(Relaxed));
                out = (out.0.min(v), out.1.max(v));
            }
            return out;
        }
        let first = (from.max(since) + step - 1).div_euclid(step).max(at / step - PROBE_SPANS as i64 + 16);
        // at least one, however short the stretch
        let last = (to + step - 1).div_euclid(step).max(from.div_euclid(step) + 1).min(at / step);
        for i in first..last {
            let x = self.spans[i as usize % PROBE_SPANS].load(Relaxed);
            out = (out.0.min(f32::from_bits((x >> 32) as u32)), out.1.max(f32::from_bits(x as u32)));
        }
        out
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
    /// Those already shown carry on, but the ones in `held` stay as they are.
    pub fn show(&self, keys: &[u64], held: &[u64]) {
        let (was, mut on) = (self.on.load(Relaxed), 0u64);
        for (i, p) in self.all.iter().enumerate() {
            let key = p.key.load(Relaxed);
            if key != 0 && keys.contains(&key) {
                let run = !held.contains(&key);
                if run && was & 1 << i == 0 {
                    // let go again: the song has gone on without it
                    p.since.store(p.at.load(Relaxed), Relaxed);
                }
                on |= u64::from(run) << i;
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
            p.age.store(0, Relaxed);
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

    /// The note of this `age` is on picture `i` from here on.
    pub(crate) fn note(&self, i: usize, age: u64) {
        self.all[i].note(age);
    }

    /// Ends a stretch of `n` samples on picture `i`; the song is at `song`
    /// after it.
    pub(crate) fn advance(&self, i: usize, n: usize, song: &SongAt) {
        self.all[i].advance(n, song);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_the_ports_asked_for() {
        let p = Probes::default();
        let song = SongAt { beat: 3.0, ..SongAt::default() };
        let ports = [(7, 3), (9, 4)];
        assert!(p.wanted(&ports).is_none(), "nothing is shown");
        p.show(&[9, 11], &[]);
        let w = p.wanted(&ports).unwrap();
        let (i, reg) = w.iter().next().unwrap();
        assert_eq!((w.iter().count(), reg), (1, 4));
        for block in 0..8 {
            for k in 0..128 {
                p.put(i, k, if block < 4 { k as f32 } else { f32::NAN });
            }
            p.advance(i, 128, &song.at((block + 1) * 128));
        }
        let s = p.get(9).unwrap();
        assert_eq!(s.written(), 1024);
        assert_eq!(s.now(), None);
        // the signal, then nothing, and none from before
        assert_eq!((s.range(0, 512), s.range(64, 128)), ((0.0, 127.0), (64.0, 127.0)));
        assert!(s.range(512, 1024).0.is_nan() && s.range(-900, 0).0.is_nan() && s.range(1024, 2000).0.is_nan());
        // and where the song was at its end
        let (at, now) = s.song();
        assert_eq!((at, now.beat), (1024, 3.0 + 1024.0 * song.inc));
        // notes start pictures: a chord one, the same note none
        for (age, n) in [(5, 64), (5, 0), (6, 0), (4, 64), (8, 64)] {
            p.note(i, age);
            p.advance(i, n, &song);
        }
        assert_eq!(s.notes(), [1152, 1088, 1024]);
        // held, it stays as it is
        p.show(&[9], &[9]);
        assert!(p.wanted(&ports).is_none() && !p.get(9).unwrap().notes().is_empty());
        p.show(&[9], &[]);
        assert!(p.wanted(&ports).is_some() && p.get(9).unwrap().notes().is_empty(), "it starts again");
        // another port in its place starts empty, one that stays carries on
        p.show(&[9], &[]);
        assert_eq!(p.get(9).unwrap().written(), 1216);
        assert!(p.get(11).is_none());
        p.show(&[7], &[]);
        assert!(p.get(7).unwrap().last(2000).iter().all(|v| v.is_nan()));
        p.show(&[], &[]);
        assert!(p.wanted(&ports).is_none());
    }

    #[test]
    fn more_ports_than_pictures_shows_the_first() {
        let p = Probes::default();
        let keys: Vec<u64> = (1..=PROBES as u64 + 40).collect();
        p.show(&keys, &[]);
        assert!(p.get(PROBES as u64).is_some() && p.get(PROBES as u64 + 1).is_none());
    }
}
