//! Convolution: a sound heard through an impulse response, with no delay.
//!
//! The response is cut up. Its first [`HEAD`] samples are applied directly,
//! the next ones a short block at a time and the long rest in blocks of
//! [`LONG`], whose work is spread evenly over the block so that no callback
//! has much more to do than another.

use std::sync::Arc;

use crate::fft::{C, Fft, join, split};
use crate::fx::Biquad;
use crate::spaces::Space;
use crate::stretch::resample;

/// Samples applied directly, and the length of a short block.
const HEAD: usize = 128;
/// The length of a long block.
const LONG: usize = 1024;
/// Short blocks in a long one: the steps its work is spread over.
const STEPS: usize = LONG / HEAD;
/// Where the long blocks start: early enough input is there to work them
/// out over a whole block.
const FAR: usize = 2 * LONG;
/// Longest response, in seconds.
pub const MAX_SECS: f32 = 30.0;
/// Longest pre-delay, in seconds.
pub const MAX_PRE: f32 = 0.5;

/// One block of a spectrum, both channels: `n + 1` bins of left real, left
/// imaginary, right real, right imaginary.
#[derive(Debug, Clone, PartialEq)]
struct Spectra {
    bins: usize,
    data: Vec<f32>,
}

impl Spectra {
    fn new(n: usize, parts: usize) -> Spectra {
        Spectra { bins: n + 1, data: vec![0.0; 4 * (n + 1) * parts] }
    }

    fn parts(&self) -> usize {
        self.data.len() / (4 * self.bins)
    }

    fn part(&self, i: usize) -> &[f32] {
        &self.data[4 * self.bins * i..4 * self.bins * (i + 1)]
    }

    /// Writes part `i`: the transform of `x`, left + i right, left in `x`.
    fn put(&mut self, i: usize, fft: &Fft, x: &mut [C]) {
        fft.forward(x);
        let b = self.bins;
        let part = &mut self.data[4 * b * i..4 * b * (i + 1)];
        for k in 0..b {
            let (l, r) = split(x, k);
            (part[k], part[b + k], part[2 * b + k], part[3 * b + k]) = (l.0, l.1, r.0, r.1);
        }
    }
}

/// Adds `x * h * g` to `sum`, all laid out as [`Spectra`] does.
fn add(sum: &mut [f32], x: &[f32], h: &[f32], g: f32) {
    let b = sum.len() / 4;
    for ((s, x), h) in sum.chunks_exact_mut(2 * b).zip(x.chunks_exact(2 * b)).zip(h.chunks_exact(2 * b)) {
        let ((sr, si), (xr, xi), (hr, hi)) = (s.split_at_mut(b), x.split_at(b), h.split_at(b));
        // (written so that the compiler does several at once)
        for ((((s, xr), hr), xi), hi) in sr.iter_mut().zip(xr).zip(hr).zip(xi).zip(hi) {
            *s += (xr * hr - xi * hi) * g;
        }
        for ((((s, xr), hi), xi), hr) in si.iter_mut().zip(xr).zip(hi).zip(xi).zip(hr) {
            *s += (xr * hi + xi * hr) * g;
        }
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0.0f32; 8];
    for (a, b) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for k in 0..8 {
            s[k] += a[k] * b[k];
        }
    }
    s.iter().sum()
}

/// A response made ready for one sample rate. Not for the audio thread:
/// making one allocates and transforms.
#[derive(Debug, Clone, PartialEq)]
pub struct Impulse {
    rate: f32,
    len: usize,
    backwards: bool,
    /// Seconds in which it falls by 60 dB.
    fall: f32,
    /// Its first samples, last first.
    head: [Vec<f32>; 2],
    short: Spectra,
    long: Spectra,
}

impl Impulse {
    /// `s` for playing at `rate`, `size` times as long (and as deep), played
    /// backwards if asked for. It is as loud as what goes in, on average.
    pub fn new(s: &Space, rate: f32, size: f32, backwards: bool) -> Impulse {
        let (l, r) = prepared(s, rate, size, backwards);
        let len = l.len();
        let at = |x: &[f32], i: usize| x.get(i).copied().unwrap_or(0.0);
        let head = [&l, &r].map(|x| (0..HEAD).rev().map(|i| at(x, i)).collect());
        let blocks = |n: usize, from: usize, to: usize| {
            let parts = to.min(len).saturating_sub(from).div_ceil(n);
            let (mut out, fft) = (Spectra::new(n, parts), Fft::new(2 * n));
            let mut x = vec![(0.0, 0.0); 2 * n];
            for p in 0..parts {
                x.fill((0.0, 0.0));
                for (k, x) in x[..n].iter_mut().enumerate().take_while(|(k, _)| from + p * n + k < to) {
                    *x = (at(&l, from + p * n + k), at(&r, from + p * n + k));
                }
                out.put(p, &fft, &mut x);
            }
            out
        };
        let (short, long) = (blocks(HEAD, HEAD, FAR), blocks(LONG, FAR, usize::MAX));
        Impulse { rate, len, backwards, fall: fall(&l, &r, rate, backwards), head, short, long }
    }

    /// How long it is, in samples.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether there is nothing in it.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Its level `at` samples in when its tail is to fall in `decay` times
    /// its own time.
    fn level(&self, at: usize, decay: f32) -> f32 {
        let t = if self.backwards { self.len.saturating_sub(at) } else { at } as f32 / self.rate;
        faded(t, self.fall, decay)
    }
}

/// The level `t` seconds into a tail that falls 60 dB in `fall` seconds, for
/// it to fall in `decay` times that.
pub fn faded(t: f32, fall: f32, decay: f32) -> f32 {
    if decay >= 1.0 { 1.0 } else { (-6.908 * t / fall * (1.0 / decay.max(0.01) - 1.0)).exp() }
}

/// The samples of `s` as [`Impulse::new`] plays them.
pub fn prepared(s: &Space, rate: f32, size: f32, backwards: bool) -> (Vec<f32>, Vec<f32>) {
    let n = s.l.len().min(s.r.len());
    let peak = s.l[..n].iter().chain(&s.r[..n]).fold(0.0f32, |m, x| m.max(x.abs()));
    if peak <= 0.0 || !peak.is_finite() || rate <= 0.0 || s.rate <= 0.0 {
        return (Vec::new(), Vec::new());
    }
    // from where it starts to sound (the pre-delay is a knob)
    let first = (0..n).find(|i| s.l[*i].abs().max(s.r[*i].abs()) > peak * 0.03).unwrap_or(0);
    let first = first.saturating_sub((s.rate * 0.0005) as usize);
    // to where it has died away: what is left would only cost time
    let last = (first..n).rfind(|i| s.l[*i].abs().max(s.r[*i].abs()) > peak * 1e-5).map_or(n, |i| i + 1);
    let (l, r) = (&s.l[first..last], &s.r[first..last]);
    let step = s.rate as f64 / rate as f64 / size.clamp(0.05, 20.0) as f64;
    let len = ((l.len() as f64 / step) as usize).clamp(1, (MAX_SECS * rate) as usize);
    let (mut l, mut r) = if step == 1.0 { (l[..len].to_vec(), r[..len].to_vec()) } else { resample(l, r, step, len) };
    let power = |x: &[f32]| x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>();
    let g = (1.0 / ((power(&l) + power(&r)) * 0.5).sqrt().max(1e-9)) as f32;
    l.iter_mut().chain(&mut r).for_each(|x| *x *= g);
    if backwards {
        l.reverse();
        r.reverse();
    }
    (l, r)
}

/// How long it takes to fall by 60 dB, from what is left of it at each point.
pub fn fall(l: &[f32], r: &[f32], rate: f32, backwards: bool) -> f32 {
    let n = l.len();
    let power = |i: usize| (l[i] as f64).powi(2) + (r[i] as f64).powi(2);
    let all: f64 = (0..n).map(power).sum();
    let (mut left, mut from, mut to) = (all, 0, n);
    for i in 0..n {
        left -= power(if backwards { n - 1 - i } else { i });
        if left > all * 0.316 {
            from = i;
        }
        if left < all * 0.00316 {
            to = i;
            break;
        }
    }
    // from -5 to -25 dB, three times over
    (3.0 * (to - from.min(to)) as f32 / rate).max(0.05)
}

/// The blocks of one length.
#[derive(Debug, Clone)]
struct Blocks {
    fft: Fft,
    /// The spectra of the last blocks that came in, a ring.
    past: Spectra,
    at: usize,
    sum: Vec<f32>,
    work: Vec<C>,
}

impl Blocks {
    fn new(n: usize, parts: usize) -> Blocks {
        Blocks {
            fft: Fft::new(2 * n),
            past: Spectra::new(n, parts),
            at: 0,
            sum: vec![0.0; 4 * (n + 1)],
            work: vec![(0.0, 0.0); 2 * n],
        }
    }

    /// Takes in a block, `x` being the one before and it.
    fn take(&mut self, x: [&[f32]; 2]) {
        let parts = self.past.parts();
        if parts == 0 {
            return;
        }
        self.at = (self.at + parts - 1) % parts;
        for ((w, l), r) in self.work.iter_mut().zip(x[0]).zip(x[1]) {
            *w = (*l, *r);
        }
        self.past.put(self.at, &self.fft, &mut self.work);
        self.sum.fill(0.0);
    }

    /// Adds parts `range` of `h` up, each at its level.
    fn add(&mut self, h: &Spectra, range: std::ops::Range<usize>, level: impl Fn(usize) -> f32) {
        let parts = self.past.parts();
        for p in range.start..range.end.min(parts) {
            add(&mut self.sum, self.past.part((self.at + p) % parts), h.part(p), level(p));
        }
    }

    /// Writes what they add up to.
    fn give(&mut self, out: [&mut [f32]; 2]) {
        let b = self.past.bins;
        let s = &self.sum;
        for k in 0..b {
            join(&mut self.work, k, (s[k], s[b + k]), (s[2 * b + k], s[3 * b + k]));
        }
        self.fft.inverse(&mut self.work);
        let [l, r] = out;
        for ((l, r), w) in l.iter_mut().zip(r).zip(&self.work[b - 1..]) {
            (*l, *r) = *w;
        }
    }
}

/// A sound going through an [`Impulse`].
#[derive(Debug, Clone)]
struct Through {
    impulse: Arc<Impulse>,
    /// The last short block and this one, and the same for the long one.
    near: [Vec<f32>; 2],
    far: [Vec<f32>; 2],
    /// Samples into the short block, and short blocks into the long one.
    at: usize,
    step: usize,
    short: Blocks,
    long: Blocks,
    short_out: [Vec<f32>; 2],
    long_out: [Vec<f32>; 2],
    long_next: [Vec<f32>; 2],
    /// Samples since something came in.
    quiet: usize,
}

impl Through {
    fn new(impulse: Arc<Impulse>) -> Through {
        let two = |n: usize| [vec![0.0; n], vec![0.0; n]];
        Through {
            near: two(2 * HEAD),
            far: two(2 * LONG),
            at: 0,
            step: 0,
            short: Blocks::new(HEAD, impulse.short.parts()),
            long: Blocks::new(LONG, impulse.long.parts()),
            short_out: two(HEAD),
            long_out: two(LONG),
            long_next: two(LONG),
            quiet: usize::MAX,
            impulse,
        }
    }

    /// Whether what came in has rung out.
    fn rung_out(&self) -> bool {
        self.quiet > self.impulse.len + 4 * LONG
    }

    /// Adds its answer to `x` to `out`.
    fn process(&mut self, x: [&[f32]; 2], out: [&mut [f32]; 2], decay: f32) {
        let len = x[0].len();
        if x.iter().all(|x| x.iter().all(|x| *x == 0.0)) {
            self.quiet = self.quiet.saturating_add(len);
            if self.rung_out() {
                // (everything it holds is 0 by now)
                return;
            }
        } else {
            self.quiet = 0;
        }
        let [l, r] = out;
        let mut i = 0;
        while i < len {
            let n = (HEAD - self.at).min(len - i);
            let a = self.at;
            for (near, x) in self.near.iter_mut().zip(x) {
                near[HEAD + a..HEAD + a + n].copy_from_slice(&x[i..i + n]);
            }
            let far = self.step * HEAD + a;
            for (c, out) in [&mut l[i..i + n], &mut r[i..i + n]].into_iter().enumerate() {
                let (near, head) = (&self.near[c], &self.impulse.head[c]);
                let (short, long) = (&self.short_out[c][a..a + n], &self.long_out[c][far..far + n]);
                for (k, ((y, s), g)) in out.iter_mut().zip(short).zip(long).enumerate() {
                    *y += dot(&near[a + k + 1..a + k + 1 + HEAD], head) + s + g;
                }
            }
            self.at += n;
            i += n;
            if self.at == HEAD {
                self.at = 0;
                self.turn(decay);
            }
        }
    }

    /// A short block is full.
    fn turn(&mut self, decay: f32) {
        let h = &*self.impulse;
        self.short.take([&self.near[0], &self.near[1]]);
        self.short.add(&h.short, 0..usize::MAX, |p| h.level(HEAD + p * HEAD, decay));
        if h.short.parts() > 0 {
            let [l, r] = &mut self.short_out;
            self.short.give([l, r]);
        }
        let to = LONG + self.step * HEAD;
        for (far, near) in self.far.iter_mut().zip(&mut self.near) {
            far[to..to + HEAD].copy_from_slice(&near[HEAD..]);
            near.copy_within(HEAD.., 0);
        }
        self.step = (self.step + 1) % STEPS;
        let parts = h.long.parts();
        if parts == 0 {
            return;
        }
        if self.step == 0 {
            // what was worked out over the last block plays now, and the
            // next starts
            std::mem::swap(&mut self.long_out, &mut self.long_next);
            self.long.take([&self.far[0], &self.far[1]]);
            self.far.iter_mut().for_each(|f| f.copy_within(LONG.., 0));
        }
        let share = parts.div_ceil(STEPS);
        let range = self.step * share..(self.step + 1) * share;
        self.long.add(&h.long, range, |p| h.level(FAR + p * LONG, decay));
        if self.step == STEPS - 1 {
            let [l, r] = &mut self.long_next;
            self.long.give([l, r]);
        }
    }
}

/// Samples the reverb takes at a time.
const CHUNK: usize = 64;

/// A reverb that answers as a recorded space does. Params: space and size
/// (both fixed in its [`Impulse`]), decay, pre (s), lowcut (Hz), damp (Hz),
/// width, direction (in the impulse too), mix.
#[derive(Debug, Clone)]
pub struct Convolver {
    now: Option<Through>,
    /// What it went through before, ringing out.
    before: Option<Through>,
    pre: [Vec<f32>; 2],
    pre_at: usize,
    delay: f32,
    low: [Biquad; 2],
    high: [Biquad; 2],
}

impl Convolver {
    /// A reverb for sample rate `sr`; silent until it has an impulse.
    pub fn new(sr: f32) -> Convolver {
        let n = (MAX_PRE * sr) as usize + 4;
        Convolver {
            now: None,
            before: None,
            pre: [vec![0.0; n], vec![0.0; n]],
            pre_at: 0,
            delay: -1.0,
            low: Default::default(),
            high: Default::default(),
        }
    }

    /// Sends the sound through `impulse` from now on.
    pub fn set(&mut self, impulse: Arc<Impulse>) {
        self.now = (!impulse.is_empty()).then(|| Through::new(impulse));
    }

    /// Takes over from `old`. What rings there goes on, and if it is another
    /// space it rings out while this one starts. Never allocates.
    pub fn adopt(&mut self, old: &mut Convolver) {
        std::mem::swap(&mut self.pre, &mut old.pre);
        (self.pre_at, self.delay, self.low, self.high) = (old.pre_at, old.delay, old.low, old.high);
        let same = match (&self.now, &old.now) {
            (Some(a), Some(b)) => Arc::ptr_eq(&a.impulse, &b.impulse),
            (None, None) => true,
            _ => false,
        };
        if same {
            std::mem::swap(&mut self.now, &mut old.now);
            std::mem::swap(&mut self.before, &mut old.before);
        } else {
            // a knob on the move changes it many times over: the one that
            // has the most in it rings on
            let long = |t: &Option<Through>| t.as_ref().is_some_and(|t| !t.rung_out());
            let keep = if long(&old.before) { &mut old.before } else { &mut old.now };
            std::mem::swap(&mut self.before, keep);
        }
    }

    /// Processes a block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], p: &[f32], sr: f32) {
        let (decay, width, mix) = (p[2], p[6], p[8].clamp(0.0, 1.0));
        let n = self.pre[0].len();
        let want = (p[3].clamp(0.0, MAX_PRE) * sr).min((n - 3) as f32);
        if self.delay < 0.0 {
            self.delay = want;
        }
        for (low, high) in self.low.iter_mut().zip(&mut self.high) {
            low.high_pass(p[4], sr);
            high.low_pass(p[5], sr);
        }
        let glide = (-1.0 / (0.05 * sr)).exp();
        for (l, r) in l.chunks_mut(CHUNK).zip(r.chunks_mut(CHUNK)) {
            let k = l.len();
            let (mut x, mut y) = ([[0.0f32; CHUNK]; 2], [[0.0f32; CHUNK]; 2]);
            for i in 0..k {
                self.pre[0][self.pre_at] = l[i];
                self.pre[1][self.pre_at] = r[i];
                self.delay = want + (self.delay - want) * glide;
                if (self.delay - want).abs() < 0.01 {
                    self.delay = want;
                }
                let (whole, t) = (self.delay as usize, self.delay.fract());
                let (a, b) = ((self.pre_at + n - whole) % n, (self.pre_at + n - whole - 1) % n);
                for (x, pre) in x.iter_mut().zip(&self.pre) {
                    x[i] = pre[a] + (pre[b] - pre[a]) * t;
                }
                self.pre_at = (self.pre_at + 1) % n;
            }
            let [yl, yr] = &mut y;
            if let Some(t) = &mut self.now {
                t.process([&x[0][..k], &x[1][..k]], [&mut yl[..k], &mut yr[..k]], decay);
            }
            if let Some(t) = self.before.as_mut().filter(|t| !t.rung_out()) {
                const NIL: [f32; CHUNK] = [0.0; CHUNK];
                t.process([&NIL[..k], &NIL[..k]], [&mut yl[..k], &mut yr[..k]], decay);
            }
            for i in 0..k {
                let a = self.high[0].process(self.low[0].process(yl[i]));
                let b = self.high[1].process(self.low[1].process(yr[i]));
                let (mid, side) = ((a + b) * 0.5, (a - b) * 0.5 * width);
                l[i] += (mid + side - l[i]) * mix;
                r[i] += (mid - side - r[i]) * mix;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Noise;

    const SR: f32 = 48_000.0;

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut z = Noise::new(seed);
        (0..n).map(|_| z.sample()).collect()
    }

    fn space(n: usize) -> Space {
        let fade = |v: Vec<f32>| v.iter().enumerate().map(|(i, x)| x * (-5.0 * i as f32 / n as f32).exp()).collect();
        Space { rate: SR, l: fade(noise(n, 1)), r: fade(noise(n, 2)) }
    }

    /// All knobs out of the way, only the reverb heard.
    const WET: [f32; 9] = [0.0, 1.0, 1.0, 0.0, 10.0, 23_000.0, 1.0, 0.0, 1.0];

    fn through(h: Impulse, x: &[f32], sizes: &[usize]) -> [Vec<f32>; 2] {
        let mut t = Through::new(Arc::new(h));
        let mut out = [vec![0.0; x.len()], vec![0.0; x.len()]];
        let (mut i, mut k) = (0, 0);
        while i < x.len() {
            let n = sizes[k % sizes.len()].min(x.len() - i);
            let [l, r] = &mut out;
            t.process([&x[i..i + n], &x[i..i + n]], [&mut l[i..i + n], &mut r[i..i + n]], 1.0);
            (i, k) = (i + n, k + 1);
        }
        out
    }

    #[test]
    fn it_is_the_convolution_to_the_sample() {
        // responses that end in the head, the short and the long blocks
        for n in [60, 1500, 7001] {
            let s = space(n);
            let (hl, hr) = prepared(&s, SR, 1.0, false);
            let x = noise(9000, 3);
            let y = through(Impulse::new(&s, SR, 1.0, false), &x, &[64, 1, 37, 200, 512]);
            for k in (0..x.len()).step_by(97).chain([0, 1, 127, 128, 2047, 2048, 8999]) {
                for (y, h) in y.iter().zip([&hl, &hr]) {
                    let want: f64 = (0..=k.min(h.len() - 1)).map(|j| h[j] as f64 * x[k - j] as f64).sum();
                    assert!((y[k] as f64 - want).abs() < 2e-4, "{n} at {k}: {} not {want}", y[k]);
                }
            }
        }
    }

    #[test]
    fn a_space_keeps_its_length_at_any_rate_and_stretches() {
        let s = space(24_000);
        let (l, _) = prepared(&s, 96_000.0, 1.0, false);
        assert!(l.len().abs_diff(48_000) < 200, "{}", l.len());
        assert!(Impulse::new(&s, SR, 2.0, false).len().abs_diff(48_000) < 200);
        let (a, b) = (prepared(&s, SR, 1.0, false).0, prepared(&s, SR, 1.0, true).0);
        assert!(a.iter().eq(b.iter().rev()));
        // as loud as what goes in
        let power: f32 = a.iter().map(|x| x * x).sum();
        assert!((power - 1.0).abs() < 0.15, "{power}");
        // silence, and nothing at all, answer nothing
        for n in [0, 100] {
            assert!(Impulse::new(&Space { rate: SR, l: vec![0.0; n], r: vec![0.0; n] }, SR, 1.0, false).is_empty());
        }
    }

    #[test]
    fn decay_shortens_the_tail_and_another_space_lets_the_old_one_ring() {
        let h = Arc::new(Impulse::new(&space(48_000), SR, 1.0, false));
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
        let run = |c: &mut Convolver, n: usize, on: bool, decay: f32| {
            let mut l = if on { noise(n, 5) } else { vec![0.0; n] };
            let mut r = l.clone();
            let mut p = WET;
            p[2] = decay;
            c.process(&mut l, &mut r, &p, SR);
            l
        };
        let tail = |decay: f32| {
            let mut c = Convolver::new(SR);
            c.set(h.clone());
            run(&mut c, 9600, true, decay);
            rms(&run(&mut c, 24_000, false, decay)[12_000..])
        };
        assert!(tail(0.3) < 0.1 * tail(1.0), "{} {}", tail(0.3), tail(1.0));
        let mut c = Convolver::new(SR);
        c.set(h.clone());
        run(&mut c, 24_000, true, 1.0);
        let mut d = Convolver::new(SR);
        d.set(Arc::new(Impulse::new(&space(3000), SR, 1.0, false)));
        d.adopt(&mut c);
        let y = run(&mut d, 12_000, false, 1.0);
        assert!(rms(&y[6000..]) > 0.05, "{}", rms(&y[6000..]));
        // it ends, and stays at rest
        run(&mut d, 60_000, false, 1.0);
        assert!(run(&mut d, 480, false, 1.0).iter().all(|x| x.abs() < 1e-6));
    }
}
