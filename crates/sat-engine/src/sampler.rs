//! The sampler: plays one sound from the audio pool, repitched by note.
//!
//! The sample is shared ([`Arc`]) with the app's audio pool, so swapping a
//! schedule never frees sample memory on the audio thread. Parameters, in
//! order: level (dB), root note, tune (semitones), start (0–1 of the sound),
//! mode (gate, one shot, loop), attack (s), release (s), velocity
//! sensitivity (0–1), loop start (0–1 of the sound).
//!
//! With slices, each note from [`SLICE_BASE`] up plays one slice (from its
//! start to the next) at the sound's own pitch, so a chopped loop plays
//! back from a piano roll.
//!
//! A loop runs from the loop start to the end of the sound. Its last few
//! milliseconds crossfade into the frames just after the loop start, so
//! the seam does not click whatever the sound.

use std::sync::Arc;

use sat_dsp::convolve::{self, Impulse};
use sat_dsp::spaces::Space;
use sat_dsp::{Adsr, AdsrParams, db_gain};

use crate::instrument::MAX_PARAMS;

/// The parameter that says how many voices it has.
const VOICES: usize = 9;
use crate::touch::{Touch, TouchCurves};

/// A decoded sound: stereo, at its own sample rate.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sample {
    /// Sample rate in Hz.
    pub rate: f32,
    /// Left channel (mono sounds have the same data on both channels).
    pub l: Vec<f32>,
    /// Right channel, as long as `l`.
    pub r: Vec<f32>,
}

impl Sample {
    /// A sound from interleaved frames of 1 or 2 channels (extra channels are dropped).
    pub fn from_interleaved(rate: f32, channels: usize, data: &[f32]) -> Sample {
        let ch = channels.max(1);
        let l: Vec<f32> = data.chunks_exact(ch).map(|f| f[0]).collect();
        let r: Vec<f32> = if ch == 1 { l.clone() } else { data.chunks_exact(ch).map(|f| f[1]).collect() };
        Sample { rate, l, r }
    }

    /// Length in frames.
    pub fn frames(&self) -> usize {
        self.l.len().min(self.r.len())
    }

    pub(crate) fn at(&self, pos: f64) -> (f32, f32) {
        let n = self.frames();
        if pos < 0.0 || n == 0 {
            return (0.0, 0.0);
        }
        let i = pos as usize;
        if i >= n {
            return (0.0, 0.0);
        }
        let t = (pos - i as f64) as f32;
        let j = (i + 1).min(n - 1);
        (self.l[i] + (self.l[j] - self.l[i]) * t, self.r[i] + (self.r[j] - self.r[i]) * t)
    }

    /// Like [`Sample::at`] with a smooth curve through the four nearest
    /// frames, which keeps the top end of a retuned recording clean.
    #[inline]
    pub(crate) fn at_smooth(&self, pos: f64) -> (f32, f32) {
        let n = self.frames();
        if pos < 0.0 || pos >= n as f64 {
            return (0.0, 0.0);
        }
        let i = pos as usize;
        let t = (pos - i as f64) as f32;
        let at = [i.saturating_sub(1), i, (i + 1).min(n - 1), (i + 2).min(n - 1)];
        let curve = |x: &[f32]| {
            let [a, b, c, d] = at.map(|i| x[i]);
            let (k1, k2) = ((c - a) * 0.5, a - 2.5 * b + 2.0 * c - 0.5 * d);
            let k3 = (d - a) * 0.5 + (b - c) * 1.5;
            ((k3 * t + k2) * t + k1) * t + b
        };
        (curve(&self.l), curve(&self.r))
    }
}

/// How a note plays the sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayMode {
    /// While the note is held, then release.
    Gate,
    /// To the end of the sound, whatever the note length.
    OneShot,
    /// Looping from start to the end of the sound while the note is held.
    Loop,
}

impl PlayMode {
    /// From a parameter value (0, 1, 2).
    pub fn from_index(v: f32) -> PlayMode {
        match v.round() as i32 {
            1 => PlayMode::OneShot,
            2 => PlayMode::Loop,
            _ => PlayMode::Gate,
        }
    }
}

/// Longest loop crossfade, in frames of the sound.
const XFADE: f64 = 1024.0;

/// The note that plays slice 0 (C1).
pub const SLICE_BASE: u8 = 36;
/// Fade at a slice's end, in frames of the sound.
const SLICE_FADE: f64 = 128.0;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SVoice {
    active: bool,
    /// Samples of gate left; negative once released.
    remaining: i64,
    pitch: f32,
    vel: f32,
    /// Left and right gain from the note's pan and gain.
    lr: (f32, f32),
    age: u64,
    pos: f64,
    step: f64,
    /// Where it stops: the sound's end, or its slice's.
    end: f64,
    /// Plays a slice (no loop, a short fade at the end).
    slice: bool,
    env: Adsr,
    touch: Touch,
}

/// The sampler's state inside an instrument node.
#[derive(Debug, Clone)]
pub(crate) struct Sampler {
    pub(crate) sample: Option<Arc<Sample>>,
    pub(crate) params: [f32; MAX_PARAMS],
    pub(crate) voices: Box<[SVoice]>,
    /// Slice starts in frames, rising (empty: notes repitch the sound).
    pub(crate) slices: Arc<[u64]>,
}

impl Sampler {
    pub(crate) fn new(sample: Option<Arc<Sample>>, params: [f32; MAX_PARAMS]) -> Sampler {
        let voices = vec![SVoice::default(); crate::instrument::voices_set(params[VOICES])].into();
        Sampler { sample, params, voices, slices: Arc::from([]) }
    }

    /// Whether a voice sounds.
    pub(crate) fn sounding(&self) -> bool {
        self.voices.iter().any(|v| v.active)
    }

    /// Room for `n` voices, where the knob can go up mid-song.
    pub(crate) fn make_room(&mut self, n: usize) {
        if n > self.voices.len() {
            self.voices = vec![SVoice::default(); n].into();
        }
    }

    /// Takes over the sounding voices of `old`: the newest, where there is
    /// room for fewer.
    pub(crate) fn adopt(&mut self, old: &Sampler) {
        if let Some(same) = self.voices.get_mut(..old.voices.len()) {
            return same.copy_from_slice(&old.voices);
        }
        let mut n = 0;
        for v in old.voices.iter().filter(|v| v.active) {
            if n < self.voices.len() {
                self.voices[n] = *v;
                n += 1;
            } else if let Some(oldest) = self.voices.iter_mut().min_by_key(|v| v.age).filter(|o| o.age < v.age) {
                *oldest = *v;
            }
        }
    }

    fn start_frame(&self) -> f64 {
        let n = self.sample.as_ref().map_or(0, |s| s.frames());
        (self.params[3].clamp(0.0, 1.0) as f64 * n as f64).floor().min(n.saturating_sub(1) as f64)
    }

    /// Playback speed of a voice at `pitch` played at `sr`.
    fn step(&self, pitch: f32, sr: f32) -> f64 {
        let rate = self.sample.as_ref().map_or(sr, |s| s.rate);
        let semis = pitch - self.params[1] + self.params[2];
        2f64.powf(semis as f64 / 12.0) * rate as f64 / sr as f64
    }

    pub(crate) fn same_sound(&self, other: &Sampler) -> bool {
        match (&self.sample, &other.sample) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }

    pub(crate) fn release_all(&mut self) {
        for v in self.voices.iter_mut().filter(|v| v.active && v.remaining >= 0) {
            v.remaining = -1;
        }
    }

    /// Releases the live-held voices at `pitch`.
    pub(crate) fn release_live(&mut self, pitch: u8) {
        for v in self.voices.iter_mut() {
            if v.active && v.pitch == pitch as f32 && v.remaining > crate::LIVE_HOLD / 2 {
                v.remaining = -1;
            }
        }
    }

    pub(crate) fn start(&mut self, e: &crate::NoteEvent, rolled: crate::Rolled, clock: u64, sr: f32) {
        let (pitch, len) = (e.pitch, e.len);
        if self.sample.as_ref().is_none_or(|s| s.frames() == 0) {
            return;
        }
        let room = crate::instrument::voices_set(self.params[VOICES]).min(self.voices.len());
        let slot = (0..room)
            .find(|&i| !self.voices[i].active)
            .unwrap_or_else(|| (0..room).min_by_key(|&i| self.voices[i].age).unwrap_or(0));
        let n = self.sample.as_ref().map_or(0, |s| s.frames()) as f64;
        let (pos, end, step, slice) = if self.slices.is_empty() {
            (self.start_frame(), n, self.step(pitch as f32, sr), false)
        } else {
            let Some(k) = pitch.checked_sub(SLICE_BASE).map(usize::from).filter(|&k| k < self.slices.len()) else {
                return;
            };
            let end = self.slices.get(k + 1).map_or(n, |&e| (e as f64).min(n));
            (self.slices[k] as f64, end, self.step(self.params[1], sr), true)
        };
        if pos >= end {
            return;
        }
        self.voices[slot] = SVoice {
            active: true,
            remaining: len.max(1),
            pitch: pitch as f32,
            vel: rolled.velocity,
            lr: {
                let (l, r) = sat_dsp::pan_gains(rolled.pan);
                (l * rolled.gain, r * rolled.gain)
            },
            age: clock,
            pos,
            step,
            end,
            slice,
            env: Adsr::default(),
            touch: Touch::start(e),
        };
    }

    /// Moves the live-held voices at `pitch`.
    pub(crate) fn touch_live(&mut self, pitch: u8, dim: usize, x: f32) {
        for v in self.voices.iter_mut() {
            if v.active && v.pitch == pitch as f32 && v.remaining > crate::LIVE_HOLD / 2 {
                v.touch.set(dim, x);
            }
        }
    }

    /// Points the voices at the same curves in `new`.
    pub(crate) fn remap(&mut self, old: &[TouchCurves], new: &[TouchCurves]) {
        self.voices.iter_mut().for_each(|v| v.touch.remap(old, new));
    }

    /// Recomputes every voice's speed (tune and root change live).
    pub(crate) fn refresh(&mut self, sr: f32) {
        for i in 0..self.voices.len() {
            if self.voices[i].active {
                let pitch = if self.voices[i].slice { self.params[1] } else { self.voices[i].pitch };
                self.voices[i].step = self.step(pitch, sr);
            }
        }
    }

    /// One sample of every voice; returns the stereo sum. Its notes bend
    /// along `curves`.
    pub(crate) fn next(&mut self, curves: &[TouchCurves], sr: f32) -> (f32, f32) {
        let Some(s) = &self.sample else { return (0.0, 0.0) };
        let n = s.frames() as f64;
        let p = &self.params;
        let mode = PlayMode::from_index(p[4]);
        let level = db_gain(p[0]);
        let sens = p[7].clamp(0.0, 1.0);
        let ap = AdsrParams { a: p[5].max(0.0005), d: 0.001, s: 1.0, r: p[6].max(0.002), looped: false };
        let ls = (p[8].clamp(0.0, 1.0) as f64 * n).floor().min(n - 1.0);
        let xf = XFADE.min(((n - ls) / 4.0).floor()).max(0.0);
        let (mut l, mut r) = (0.0, 0.0);
        for v in self.voices.iter_mut().filter(|v| v.active) {
            let held = v.remaining >= 0;
            if held {
                v.remaining -= 1;
            }
            let mode = if v.slice && mode == PlayMode::Loop { PlayMode::Gate } else { mode };
            let gate = match mode {
                PlayMode::OneShot => v.pos < v.end,
                _ => held,
            };
            let e = v.env.next(gate, &ap, sr);
            let (mut a, mut b) = s.at(v.pos);
            if mode == PlayMode::Loop && xf > 0.0 && v.pos >= n - xf {
                // crossfade the end into the frames just after the loop start
                let t = ((v.pos - (n - xf)) / xf) as f32;
                let (c, d) = s.at(ls + (v.pos - (n - xf)));
                a = a * (1.0 - t) + c * t;
                b = b * (1.0 - t) + d * t;
            }
            let mut g = e * level * (1.0 - sens * (1.0 - v.vel));
            if v.slice && v.end - v.pos < SLICE_FADE {
                g *= ((v.end - v.pos) / SLICE_FADE).max(0.0) as f32;
            }
            l += a * g * v.lr.0;
            r += b * g * v.lr.1;
            v.pos += if v.touch.on { v.step * (v.touch.next(curves)[0] / 12.0).exp2() as f64 } else { v.step };
            if mode == PlayMode::Loop && held && v.pos >= n {
                v.pos = ls + xf + (v.pos - n);
            }
            if v.pos >= v.end || (v.env.done() && !gate) {
                v.active = false;
            }
        }
        (l, r)
    }
}

/// The wavetable in `sound`, kept for as long as the sound is loaded (a
/// project is compiled on every edit).
pub fn wavetable_of(sound: &Arc<Sample>) -> Option<Arc<sat_dsp::osc::Wavetable>> {
    type Kept = Vec<(std::sync::Weak<Sample>, Option<Arc<sat_dsp::osc::Wavetable>>)>;
    static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new(Vec::new());
    let mut kept = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    kept.retain(|(s, _)| s.strong_count() > 0);
    if let Some((_, t)) = kept.iter().find(|(s, _)| std::ptr::eq(s.as_ptr(), Arc::as_ptr(sound))) {
        return t.clone();
    }
    let t = sat_dsp::osc::Wavetable::from_samples(&sound.l).map(Arc::new);
    kept.push((Arc::downgrade(sound), t.clone()));
    t
}

fn space_of(s: &Sample) -> Space {
    Space { rate: s.rate, l: s.l.clone(), r: s.r.clone() }
}

/// What a convolution answers with: the built-in space `space`, or `own` in
/// its place, for a schedule at `rate` (see [`Impulse::new`]). The last ones
/// made are kept, as a project is compiled on every edit.
pub fn impulse_of(space: usize, own: Option<&Arc<Sample>>, rate: f32, size: f32, backwards: bool) -> Arc<Impulse> {
    type Key = (usize, usize, u32, u32, bool);
    type Kept = Vec<(Key, std::sync::Weak<Sample>, Arc<Impulse>)>;
    const MOST: usize = 12;
    static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new(Vec::new());
    let key = (
        own.map_or(space, |_| usize::MAX),
        own.map_or(0, |s| Arc::as_ptr(s) as usize),
        rate.to_bits(),
        size.to_bits(),
        backwards,
    );
    let find = |kept: &mut Kept| {
        kept.retain(|(k, s, _)| k.1 == 0 || s.strong_count() > 0);
        let i = kept.iter().position(|(k, _, _)| *k == key)?;
        // the last one used stands last
        let it = kept.remove(i);
        kept.push(it);
        Some(kept[kept.len() - 1].2.clone())
    };
    let lock = || KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(i) = find(&mut lock()) {
        return i;
    }
    let made = Arc::new(match own {
        Some(s) => Impulse::new(&space_of(s), rate, size, backwards),
        None => Impulse::new(&Space::built_in(space), rate, size, backwards),
    });
    let mut kept = lock();
    if kept.len() >= MOST {
        kept.remove(0);
    }
    kept.push((key, own.map_or_else(std::sync::Weak::new, Arc::downgrade), made.clone()));
    made
}

/// A space's outline, for a picture of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// The peaks of its two channels over equal stretches, its loudest at 1.
    pub levels: Vec<(f32, f32)>,
    /// How long it is, in seconds.
    pub secs: f32,
    /// Seconds in which it falls by 60 dB.
    pub fall: f32,
}

/// The outline of the built-in space `space`, or of `own` in its place,
/// kept while it is looked at.
pub fn shape_of(space: usize, own: Option<&Arc<Sample>>) -> Arc<Shape> {
    const COLS: usize = 96;
    const MOST: usize = 32;
    type Kept = Vec<((usize, usize), std::sync::Weak<Sample>, Arc<Shape>)>;
    static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new(Vec::new());
    let key = (own.map_or(space, |_| usize::MAX), own.map_or(0, |s| Arc::as_ptr(s) as usize));
    let mut kept = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    kept.retain(|(k, s, _)| k.1 == 0 || s.strong_count() > 0);
    if let Some((_, _, s)) = kept.iter().find(|(k, _, _)| *k == key) {
        return s.clone();
    }
    let space = match own {
        Some(s) => Arc::new(space_of(s)),
        None => Space::built_in(space),
    };
    let (l, r) = convolve::prepared(&space, space.rate, 1.0, false);
    let n = l.len().div_ceil(COLS).max(1);
    let peaks = |x: &[f32]| x.chunks(n).map(|c| c.iter().fold(0.0f32, |m, x| m.max(x.abs()))).collect::<Vec<_>>();
    let (pl, pr) = (peaks(&l), peaks(&r));
    let top = pl.iter().chain(&pr).fold(1e-9f32, |m, x| m.max(*x));
    let made = Arc::new(Shape {
        levels: pl.iter().zip(&pr).map(|(l, r)| (l / top, r / top)).collect(),
        secs: l.len() as f32 / space.rate.max(1.0),
        fall: convolve::fall(&l, &r, space.rate.max(1.0), false),
    });
    if kept.len() >= MOST {
        kept.remove(0);
    }
    kept.push((key, own.map_or_else(std::sync::Weak::new, Arc::downgrade), made.clone()));
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Buf, Instrument, NoteEvent};

    /// One second of a 100 Hz sine at 48 kHz.
    fn sine() -> Arc<Sample> {
        let d: Vec<f32> = (0..48_000).map(|i| (i as f32 * 100.0 / 48_000.0 * std::f32::consts::TAU).sin()).collect();
        Arc::new(Sample::from_interleaved(48_000.0, 1, &d))
    }

    fn params(mode: f32) -> [f32; MAX_PARAMS] {
        {
            let mut p = [0.0; MAX_PARAMS];
            (p[1], p[4], p[5], p[6]) = (60.0, mode, 0.001, 0.01);
            p
        }
    }

    fn render(i: &mut Instrument, frames: usize) -> Vec<f32> {
        let mut b = Buf { l: vec![0.0; 256], r: vec![0.0; 256] };
        let mut v = Vec::new();
        let mut pos = 0;
        while v.len() < frames {
            b.l.fill(0.0);
            b.r.fill(0.0);
            i.process(&mut b, 0, 256, Some(pos), 48_000.0, &crate::Transport::default());
            v.extend_from_slice(&b.l);
            pos += 256;
        }
        v
    }

    fn crossings(v: &[f32]) -> usize {
        v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    #[test]
    fn notes_repitch_from_the_root_and_gate_mode_stops_on_release() {
        let ev = vec![NoteEvent {
            at: 0,
            len: 24_000,
            pitch: 72,
            velocity: 1.0,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed: 0,
            curves: 0,
            into: 0,
        }];
        let mut i = Instrument::sampler(ev, Some(sine()), params(0.0));
        let v = render(&mut i, 48_000);
        // an octave up plays the sine at 200 Hz, twice as fast
        assert!((40..=43).contains(&crossings(&v[1000..11_000])), "{}", crossings(&v[1000..11_000]));
        assert!(v[25_000..].iter().all(|x| x.abs() < 1e-4), "released");
    }

    #[test]
    fn one_shots_play_out_and_loops_hold() {
        let short = vec![NoteEvent {
            at: 0,
            len: 100,
            pitch: 60,
            velocity: 1.0,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed: 0,
            curves: 0,
            into: 0,
        }];
        let mut one = Instrument::sampler(short, Some(sine()), params(1.0));
        let v = render(&mut one, 60_000);
        assert!(v[40_000..47_000].iter().any(|x| x.abs() > 0.5), "plays to the end");
        assert!(v[48_100..].iter().all(|x| *x == 0.0), "and stops there");

        let mut p = params(2.0);
        p[3] = 0.1; // start a little in
        p[8] = 0.503; // and loop the second half, from a point that does not line up with the end
        let long = vec![NoteEvent {
            at: 0,
            len: 96_000,
            pitch: 60,
            velocity: 1.0,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed: 0,
            curves: 0,
            into: 0,
        }];
        let mut lp = Instrument::sampler(long, Some(sine()), p);
        let v = render(&mut lp, 100_000);
        assert!(v[80_000..90_000].iter().any(|x| x.abs() > 0.5), "still sounding past the sound's end");
        let jump = v[1..96_000].iter().zip(&v[..95_999]).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
        assert!(jump < 0.05, "loops without clicks: {jump}");
        assert!(v[97_000..].iter().all(|x| x.abs() < 1e-4));
    }

    #[test]
    fn velocity_and_live_params() {
        let ev = vec![NoteEvent {
            at: 0,
            len: 4_800,
            pitch: 60,
            velocity: 0.5,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed: 0,
            curves: 0,
            into: 0,
        }];
        let mut p = params(0.0);
        p[7] = 1.0;
        let mut i = Instrument::sampler(ev, Some(sine()), p);
        let v = render(&mut i, 2_400);
        let peak = v[500..].iter().fold(0.0f32, |a, x| a.max(x.abs()));
        assert!((0.45..0.55).contains(&peak), "half velocity is half as loud: {peak}");
        assert!(i.set_param(0, 0, -120.0));
        assert!(!i.set_param(1, 0, 0.0));
        let v = render(&mut i, 1_024);
        assert!(v.iter().all(|x| x.abs() < 1e-4));
        // no sound loaded: silent, no panic
        let mut none = Instrument::sampler(
            vec![NoteEvent {
                at: 0,
                len: 10,
                pitch: 60,
                velocity: 1.0,
                expr: crate::NoteExpr::NONE,
                lane: 0,
                feed: 0,
                curves: 0,
                into: 0,
            }],
            None,
            p,
        );
        assert!(render(&mut none, 512).iter().all(|x| *x == 0.0));
    }

    #[test]
    fn slices_play_from_their_note_to_the_next_slice() {
        // four steps of level: slice k is a plateau at (k + 1) / 4
        let d: Vec<f32> = (0..48_000).map(|i| (i / 12_000 + 1) as f32 / 4.0).collect();
        let snd = Arc::new(Sample::from_interleaved(48_000.0, 1, &d));
        let note = |at, pitch| NoteEvent {
            at,
            len: 30_000,
            pitch,
            velocity: 1.0,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed: 0,
            curves: 0,
            into: 0,
        };
        // slice 2 at 0, slice 0 later, and a note past the last slice that stays silent
        let ev = vec![note(0, SLICE_BASE + 2), note(20_000, SLICE_BASE), note(40_000, SLICE_BASE + 9)];
        let slices: Arc<[u64]> = Arc::from([0u64, 12_000, 24_000, 36_000]);
        let mut i = Instrument::sampler(ev, Some(snd), params(0.0)).with_slices(slices);
        let v = render(&mut i, 60_000);
        assert!((v[6_000] - 0.75).abs() < 1e-3, "slice 2 at its own pitch: {}", v[6_000]);
        assert!(v[12_000..20_000].iter().all(|x| x.abs() < 1e-3), "stops at the next slice");
        assert!((v[26_000] - 0.25).abs() < 1e-3, "slice 0: {}", v[26_000]);
        assert!(v[33_000..].iter().all(|x| x.abs() < 1e-3), "and nothing past the slices");
    }

    #[test]
    fn it_plays_as_many_notes_as_its_voices_knob_says() {
        let tone = sine();
        let playing = |count: f32| {
            let mut p = [0.0; MAX_PARAMS];
            (p[1], p[6], p[VOICES]) = (60.0, 0.1, count);
            let mut s = Sampler::new(Some(tone.clone()), p);
            for i in 0..100 {
                let e = crate::NoteEvent::new(0, 40_000, i, 1.0);
                s.start(&e, e.expr.roll(1.0, i as u64, i), i as u64, 48_000.0);
            }
            s
        };
        let on = |s: &Sampler| s.voices.iter().filter(|v| v.active).count();
        assert_eq!([0.0, 16.0, 100.0, 1.0].map(|n| on(&playing(n))), [16, 16, 100, 1]);
        // turned down, the newest notes play on
        let mut few = playing(3.0);
        few.release_all();
        few.adopt(&playing(100.0));
        let mut left: Vec<f32> = few.voices.iter().map(|v| v.pitch).collect();
        left.sort_by(f32::total_cmp);
        assert_eq!(left, [97.0, 98.0, 99.0]);
    }
}
