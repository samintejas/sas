//! Delay compensation.
//!
//! A module that looks ahead (a limiter, many plugins) gives its audio back
//! late. The schedule adds up how late each node's output is, and every
//! input that would arrive early at a node waits in a [`Line`] for the
//! latest one, so tracks stay lined up wherever a delay is. A node behind
//! by some samples reads its automation that much earlier in the song (see
//! [`Behind`]), so a move still lands on the audio it was drawn over.

use crate::schedule::Buf;

/// A stereo delay of a fixed number of samples.
#[derive(Debug, Clone, Default)]
pub(crate) struct Line {
    l: Vec<f32>,
    r: Vec<f32>,
    /// The oldest sample, and where the next one goes.
    at: usize,
}

impl Line {
    /// A silent line of `n` samples.
    pub(crate) fn new(n: usize) -> Line {
        Line { l: vec![0.0; n], r: vec![0.0; n], at: 0 }
    }

    /// Its delay in samples.
    pub(crate) fn len(&self) -> usize {
        self.l.len()
    }

    /// Takes one sample in and gives the one from `len` samples ago.
    pub(crate) fn step(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.l.is_empty() {
            return (l, r);
        }
        let out = (self.l[self.at], self.r[self.at]);
        self.l[self.at] = l;
        self.r[self.at] = r;
        self.at += 1;
        if self.at == self.l.len() {
            self.at = 0;
        }
        out
    }

    /// Writes `src` delayed into `out`, over the same range.
    pub(crate) fn run(&mut self, src: &Buf, out: &mut Buf, off: usize, len: usize) {
        for k in off..off + len {
            (out.l[k], out.r[k]) = self.step(src.l[k], src.r[k]);
        }
    }

    /// Goes on from `old`: its newest samples, as many as fit. Never
    /// allocates.
    pub(crate) fn adopt(&mut self, old: &mut Line) {
        if self.len() == old.len() {
            return core::mem::swap(self, old);
        }
        let (n, m) = (self.len(), old.len());
        for back in 1..=n.min(m) {
            let (to, from) = ((self.at + n - back) % n, (old.at + m - back) % m);
            self.l[to] = old.l[from];
            self.r[to] = old.r[from];
        }
    }
}

/// How far behind the playhead a node's audio is, and the loop the
/// playhead last came back round, if it did: just after that the node is
/// still playing the loop's end.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Behind {
    pub(crate) lat: i64,
    pub(crate) wrap: Option<(i64, i64)>,
}

impl Behind {
    /// The timeline sample the node is at while the playhead is at `pos`.
    pub(crate) fn at(&self, pos: i64) -> i64 {
        let p = pos - self.lat;
        match self.wrap {
            Some((start, end)) if p < start && pos >= start => (end - (start - p)).max(start),
            _ => p,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_delays_and_hands_over_what_it_holds() {
        let mut a = Line::new(3);
        let out: Vec<f32> = (1..=5).map(|i| a.step(i as f32, 0.0).0).collect();
        assert_eq!(out, [0.0, 0.0, 0.0, 1.0, 2.0]);
        // longer: the newest samples stay the newest
        let mut b = Line::new(5);
        b.adopt(&mut a.clone());
        let out: Vec<f32> = (6..=10).map(|i| b.step(i as f32, 0.0).0).collect();
        assert_eq!(out, [0.0, 0.0, 3.0, 4.0, 5.0]);
        let mut c = Line::new(2);
        c.adopt(&mut a);
        assert_eq!((c.step(6.0, 0.0).0, c.step(7.0, 0.0).0, c.step(8.0, 0.0).0), (4.0, 5.0, 6.0));
        assert_eq!(Line::new(0).step(1.0, 2.0), (1.0, 2.0));
    }

    #[test]
    fn behind_the_loop_start_is_the_loop_end() {
        let b = Behind { lat: 10, wrap: None };
        assert_eq!((b.at(100), b.at(5)), (90, -5));
        let b = Behind { lat: 10, wrap: Some((100, 200)) };
        assert_eq!((b.at(100), b.at(109), b.at(110), b.at(150)), (190, 199, 100, 140));
        assert_eq!(b.at(50), 40, "before the loop");
    }
}
