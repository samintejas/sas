//! The multisampler: plays an instrument recorded note by note.
//!
//! Each recording ([`KeyZone`]) covers some keys and some strengths. What a
//! key can play is worked out beforehand ([`KeyMap`]): its layers from soft
//! to strong, and in each the takes that are played by turns, so a repeated
//! note is not the same recording again and again. A voice plays at most two
//! neighbouring layers at once, faded into each other.
//!
//! Parameters, in order: level (dB), tune (semitones), attack (s), release
//! (s), velocity sensitivity (0–1), what picks the layer (the note's
//! velocity, or the dynamics knob while it sounds), dynamics (0–1), how wide
//! layers blend (0–1), how takes alternate ([`Takes`]), voices.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use sat_dsp::{Adsr, AdsrParams, db_gain};

use crate::instrument::{MAX_PARAMS, voices_set};
use crate::sampler::Sample;
use crate::touch::{Touch, TouchCurves};

/// The parameter that says how many voices it has.
pub(crate) const VOICES: usize = 9;
/// No recording.
const NONE: u16 = u16::MAX;
/// How long a layer takes to come or go when the knob moves, in seconds.
const MOVE: f32 = 0.03;
/// How often a voice looks at the dynamics knob, in samples.
const LOOK: u32 = 32;
/// How fast a voice that another cut off is gone, in seconds.
const CUT: f32 = 0.03;

/// A loop inside a recording, in its frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoneLoop {
    /// First frame.
    pub start: f64,
    /// One past the last.
    pub end: f64,
    /// How long the end fades into what comes before the start.
    pub fade: f64,
}

/// A recording and the notes it plays.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyZone {
    /// The sound.
    pub sample: Arc<Sample>,
    /// Lowest and highest key.
    pub keys: (u8, u8),
    /// Softest and strongest velocity, 0 to 127.
    pub vels: (u8, u8),
    /// The note it is a recording of, with cents as a fraction.
    pub root: f32,
    /// Gain in dB.
    pub gain_db: f32,
    /// Pan, -1 to 1.
    pub pan: f32,
    /// First frame played.
    pub start: f64,
    /// One past the last frame played (0: the sound's end).
    pub end: f64,
    /// Repeats while the note is held, and as it fades.
    pub looped: Option<ZoneLoop>,
    /// Plays when the key is let go, rather than when it is hit.
    pub tail: bool,
    /// Plays to its end however short the note is.
    pub once: bool,
    /// Recordings with the same number cut each other off (0: none).
    pub choke: u8,
}

/// How the takes of a note alternate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// One after the other.
    Turns,
    /// In any order, never one twice in a row.
    Shuffled,
    /// As shuffled, with the neighbouring notes' recordings among them,
    /// retuned.
    Neighbours,
    /// Always the first.
    First,
}

impl Takes {
    /// From a parameter value.
    pub fn from_index(v: f32) -> Takes {
        match v.round() as i32 {
            1 => Takes::Shuffled,
            2 => Takes::Neighbours,
            3 => Takes::First,
            _ => Takes::Turns,
        }
    }
}

/// What a key plays at some strengths.
#[derive(Debug)]
struct Layer {
    vels: (u8, u8),
    /// Its own takes, then the neighbours'.
    list: Box<[u16]>,
    own: usize,
}

impl Layer {
    fn center(&self) -> f32 {
        (self.vels.0 as f32 + self.vels.1 as f32) / 2.0
    }

    fn choices(&self, takes: Takes) -> usize {
        match takes {
            Takes::Turns | Takes::Shuffled => self.own,
            Takes::Neighbours => self.list.len(),
            Takes::First => 1,
        }
    }

    fn pick(&self, takes: Takes, turn: u32) -> u16 {
        self.list[turn as usize % self.choices(takes)]
    }
}

/// A recording as it is played, worked out from its [`KeyZone`].
#[derive(Debug)]
struct Take {
    zone: KeyZone,
    /// Left and right gain.
    gain: (f32, f32),
    end: f64,
    /// Its loop, if there is room for one.
    looped: Option<ZoneLoop>,
}

impl Take {
    fn new(zone: KeyZone) -> Take {
        let n = zone.sample.frames() as f64;
        let g = db_gain(zone.gain_db);
        // turned to one side, the other gets quieter
        let gain = (g * (1.0 - zone.pan).clamp(0.0, 1.0), g * (1.0 + zone.pan).clamp(0.0, 1.0));
        let looped = zone.looped.and_then(|l| {
            let (start, end) = (l.start.max(zone.start), l.end.min(n));
            (end - start >= 16.0).then(|| ZoneLoop { start, end, fade: l.fade.clamp(0.0, (end - start).min(start)) })
        });
        Take { gain, end: if zone.end > 0.0 { zone.end.min(n) } else { n }, looped, zone }
    }

    /// How far it moves per sample for `key`.
    fn step(&self, key: u8, tune: f32, sr: f32) -> f64 {
        2f64.powf((key as f32 - self.zone.root + tune) as f64 / 12.0) * self.zone.sample.rate as f64 / sr as f64
    }
}

/// Velocities from and to, and the recordings that answer them.
type Answer = ((u8, u8), Vec<u16>);

/// What every key plays.
#[derive(Debug)]
pub struct KeyMap {
    takes: Vec<Take>,
    /// The layers a hit key plays, softest first.
    hit: Vec<Vec<Layer>>,
    /// The same for a key let go.
    let_go: Vec<Vec<Layer>>,
    /// Whose turn it is on each key. Shared by all voices.
    turns: Box<[AtomicU32]>,
}

impl KeyMap {
    /// Works out what every key plays from `zones`. Recordings of the same
    /// key and strengths are takes of each other.
    pub fn new(mut zones: Vec<KeyZone>) -> KeyMap {
        zones.truncate(NONE as usize);
        zones.retain(|z| z.sample.frames() > 0);
        let side = |tail: bool| {
            let mut keys: Vec<Vec<Answer>> = vec![Vec::new(); 128];
            for (i, z) in zones.iter().enumerate().filter(|(_, z)| z.tail == tail) {
                for key in z.keys.0..=z.keys.1.min(127) {
                    let layers = &mut keys[key as usize];
                    match layers.iter_mut().find(|l| l.0 == z.vels) {
                        Some(l) => l.1.push(i as u16),
                        None => layers.push((z.vels, vec![i as u16])),
                    }
                }
            }
            keys.iter_mut().for_each(|l| l.sort_by_key(|l| l.0));
            let near = |key: usize, layer: usize| {
                let own = &keys[key][layer].1;
                let other = |k: &usize| keys[*k].get(layer).is_some_and(|l| l.1.iter().all(|z| !own.contains(z)));
                // not further than a fifth: retuned more, it gives itself away
                let up = (key + 1..(key + 8).min(128)).find(other);
                let down = (key.saturating_sub(7)..key).rev().find(other);
                [down, up].into_iter().flatten().flat_map(|k| keys[k][layer].1.clone()).collect::<Vec<u16>>()
            };
            let layers = |(key, layers): (usize, &Vec<Answer>)| {
                let layer = |(n, (vels, own)): (usize, &((u8, u8), Vec<u16>))| {
                    let mut list = own.clone();
                    list.extend(near(key, n));
                    Layer { vels: *vels, list: list.into(), own: own.len() }
                };
                layers.iter().enumerate().map(layer).collect::<Vec<Layer>>()
            };
            keys.iter().enumerate().map(layers).collect::<Vec<_>>()
        };
        let (hit, let_go) = (side(false), side(true));
        KeyMap {
            takes: zones.into_iter().map(Take::new).collect(),
            hit,
            let_go,
            turns: (0..128).map(|_| AtomicU32::new(0)).collect(),
        }
    }

    /// Takes the next turn on `key`.
    fn turn(&self, key: u8, layer: &Layer, takes: Takes, clock: u64) -> u32 {
        let n = layer.choices(takes) as u32;
        let step = match takes {
            Takes::Shuffled | Takes::Neighbours if n > 2 => 1 + dice(clock, key) % (n - 1),
            _ => 1,
        };
        self.turns[key as usize].fetch_add(step, Relaxed)
    }
}

fn dice(clock: u64, key: u8) -> u32 {
    let x = (clock ^ ((key as u64) << 40)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    ((x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 33) as u32
}

/// The layers heard at strength `x` (0 to 127) and how loud each is, when
/// they blend as wide as `blend` (0–1).
fn heard(layers: &[Layer], x: f32, blend: f32) -> [(u8, f32); 2] {
    let none = (u8::MAX, 0.0);
    for (i, w) in layers.windows(2).enumerate() {
        let edge = (w[0].vels.1 as f32 + w[1].vels.0 as f32) / 2.0;
        let room = (edge - w[0].center()).min(w[1].center() - edge).max(0.0);
        let wide = room * blend.clamp(0.0, 1.0);
        if x > edge + wide {
            continue;
        }
        if x < edge - wide || wide <= 0.0 {
            return [(i as u8, 1.0), none];
        }
        // equally loud throughout: the recordings have nothing in common
        let t = (x - (edge - wide)) / (2.0 * wide) * std::f32::consts::FRAC_PI_2;
        return [(i as u8, t.cos()), (i as u8 + 1, t.sin())];
    }
    [(layers.len().saturating_sub(1) as u8, 1.0), none]
}

/// A recording being played.
#[derive(Debug, Clone, Copy)]
struct Head {
    zone: u16,
    layer: u8,
    pos: f64,
    step: f64,
    gain: f32,
    to: f32,
}

impl Default for Head {
    fn default() -> Head {
        Head { zone: NONE, layer: u8::MAX, pos: 0.0, step: 1.0, gain: 0.0, to: 0.0 }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MVoice {
    active: bool,
    /// Samples of gate left; negative once released.
    remaining: i64,
    key: u8,
    vel: f32,
    turn: u32,
    /// Left and right gain from the note's pan and gain.
    lr: (f32, f32),
    age: u64,
    /// Samples since it started.
    time: u64,
    heads: [Head; 2],
    /// What is heard of the key being let go.
    tail: Head,
    env: Adsr,
    touch: Touch,
    /// Another note cut it off.
    cut: bool,
}

/// The multisampler's state inside an instrument node.
#[derive(Debug, Clone)]
pub(crate) struct Multi {
    pub(crate) map: Arc<KeyMap>,
    pub(crate) params: [f32; MAX_PARAMS],
    pub(crate) voices: Box<[MVoice]>,
}

impl Head {
    /// Starts `zone` as it would be `time` samples into the note.
    fn at(map: &KeyMap, zone: u16, layer: u8, key: u8, tune: f32, sr: f32, time: u64) -> Head {
        let t = &map.takes[zone as usize];
        let step = t.step(key, tune, sr);
        let mut pos = t.zone.start + time as f64 * step;
        if let Some(l) = t.looped.filter(|l| pos >= l.end) {
            pos = l.start + (pos - l.end) % (l.end - l.start);
        }
        Head { zone, layer, pos, step, gain: 0.0, to: 0.0 }
    }

    fn off(&self) -> bool {
        self.zone == NONE
    }

    /// The next sample, and on by one (`bend`: times as fast).
    #[inline]
    fn next(&mut self, takes: &[Take], bend: f64) -> (f32, f32) {
        let Some(take) = takes.get(self.zone as usize) else { return (0.0, 0.0) };
        let sample = &*take.zone.sample;
        let (mut a, mut b) = sample.at_smooth(self.pos);
        if let Some(l) = take.looped
            && l.fade > 0.0
            && self.pos >= l.end - l.fade
        {
            let t = ((self.pos - (l.end - l.fade)) / l.fade) as f32;
            let (c, d) = sample.at_smooth(self.pos - (l.end - l.start));
            // a long fade joins parts with nothing in common, a short one
            // the same wave
            let (out, into) = if l.fade > 0.05 * sample.rate as f64 {
                let t = t * std::f32::consts::FRAC_PI_2;
                (t.cos(), t.sin())
            } else {
                (1.0 - t, t)
            };
            (a, b) = (a * out + c * into, b * out + d * into);
        }
        self.pos += self.step * bend;
        match take.looped {
            Some(l) if self.pos >= l.end => self.pos = l.start + (self.pos - l.end) % (l.end - l.start),
            None if self.pos >= take.end => self.zone = NONE,
            _ => {}
        }
        (a * self.gain * take.gain.0, b * self.gain * take.gain.1)
    }
}

impl KeyZone {
    /// Is it the same recording, played the same way?
    fn same(&self, o: &KeyZone) -> bool {
        Arc::ptr_eq(&self.sample, &o.sample) && self.start == o.start && self.tail == o.tail
    }
}

impl Multi {
    pub(crate) fn new(map: Arc<KeyMap>, params: [f32; MAX_PARAMS]) -> Multi {
        Multi { map, params, voices: vec![MVoice::default(); voices_set(params[VOICES])].into() }
    }

    /// Whether a voice sounds.
    pub(crate) fn sounding(&self) -> bool {
        self.voices.iter().any(|v| v.active)
    }

    /// Room for `n` voices, where the knob can go up mid-song.
    pub(crate) fn make_room(&mut self, n: usize) {
        if n > self.voices.len() {
            self.voices = vec![MVoice::default(); n].into();
        }
    }

    /// Takes over the sounding voices of `old`, the newest where there is
    /// room for fewer, with the recordings that are still there.
    pub(crate) fn adopt(&mut self, old: &Multi) {
        for (a, b) in self.map.turns.iter().zip(&old.map.turns) {
            a.store(b.load(Relaxed), Relaxed);
        }
        let (new, was) = (&self.map.takes, &old.map.takes);
        let moved = |mut h: Head| {
            if let Some(z) = was.get(h.zone as usize) {
                let same = new.get(h.zone as usize).is_some_and(|n| n.zone.same(&z.zone));
                if !same {
                    h.zone = new.iter().position(|n| n.zone.same(&z.zone)).map_or(NONE, |i| i as u16);
                }
            }
            h
        };
        let mut n = 0;
        for v in old.voices.iter().filter(|v| v.active) {
            let v = MVoice { heads: v.heads.map(moved), tail: moved(v.tail), ..*v };
            if n < self.voices.len() {
                self.voices[n] = v;
                n += 1;
            } else if let Some(oldest) = self.voices.iter_mut().min_by_key(|v| v.age).filter(|o| o.age < v.age) {
                *oldest = v;
            }
        }
    }

    pub(crate) fn release_all(&mut self) {
        for v in self.voices.iter_mut().filter(|v| v.active && v.remaining >= 0) {
            v.remaining = 0;
        }
    }

    /// Releases the live-held voices at `pitch`.
    pub(crate) fn release_live(&mut self, pitch: u8) {
        for v in self.voices.iter_mut() {
            if v.active && v.key == pitch && v.remaining > crate::LIVE_HOLD / 2 {
                v.remaining = 0;
            }
        }
    }

    /// Moves the live-held voices at `pitch`.
    pub(crate) fn touch_live(&mut self, pitch: u8, dim: usize, x: f32) {
        for v in self.voices.iter_mut() {
            if v.active && v.key == pitch && v.remaining > crate::LIVE_HOLD / 2 {
                v.touch.set(dim, x);
            }
        }
    }

    /// Points the voices at the same curves in `new`.
    pub(crate) fn remap(&mut self, old: &[TouchCurves], new: &[TouchCurves]) {
        self.voices.iter_mut().for_each(|v| v.touch.remap(old, new));
    }

    /// Recomputes every voice's speed (tune changes live).
    pub(crate) fn refresh(&mut self, sr: f32) {
        let (map, tune) = (&self.map, self.params[1]);
        for v in self.voices.iter_mut().filter(|v| v.active) {
            let key = v.key;
            for h in v.heads.iter_mut().chain([&mut v.tail]) {
                if let Some(t) = map.takes.get(h.zone as usize) {
                    h.step = t.step(key, tune, sr);
                }
            }
        }
    }

    /// The strength that picks the layers of a note of velocity `vel`.
    fn strength(&self, vel: f32) -> f32 {
        127.0 * if self.params[5] >= 0.5 { self.params[6] } else { vel }.clamp(0.0, 1.0)
    }

    pub(crate) fn start(&mut self, e: &crate::NoteEvent, rolled: crate::Rolled, clock: u64, sr: f32) {
        let map = &self.map;
        let key = e.pitch.min(127);
        let layers = &map.hit[key as usize];
        if layers.is_empty() {
            return;
        }
        let takes = Takes::from_index(self.params[8]);
        let on = heard(layers, self.strength(rolled.velocity), self.params[7]);
        let turn = map.turn(key, &layers[on[0].0 as usize], takes, clock);
        let heads = on.map(|(n, gain)| match layers.get(n as usize) {
            Some(l) => Head { gain, to: gain, ..Head::at(map, l.pick(takes, turn), n, key, self.params[1], sr, 0) },
            None => Head::default(),
        });
        let choke = |h: &Head| map.takes.get(h.zone as usize).map_or(0, |t| t.zone.choke);
        let mine = choke(&heads[0]);
        if mine != 0 {
            for v in self.voices.iter_mut().filter(|v| v.active && v.heads.iter().any(|h| choke(h) == mine)) {
                v.cut = true;
            }
        }
        let room = voices_set(self.params[VOICES]).min(self.voices.len());
        let slot = (0..room)
            .find(|&i| !self.voices[i].active)
            .unwrap_or_else(|| (0..room).min_by_key(|&i| self.voices[i].age).unwrap_or(0));
        let (l, r) = sat_dsp::pan_gains(rolled.pan);
        self.voices[slot] = MVoice {
            active: true,
            remaining: e.len.max(1),
            key,
            vel: rolled.velocity,
            turn,
            lr: (l * rolled.gain, r * rolled.gain),
            age: clock,
            time: 0,
            heads,
            tail: Head::default(),
            env: Adsr::default(),
            touch: Touch::start(e),
            cut: false,
        };
    }

    /// One sample of every voice; returns the stereo sum. Its notes bend
    /// along `curves`.
    pub(crate) fn next(&mut self, curves: &[TouchCurves], sr: f32) -> (f32, f32) {
        let p = self.params;
        let level = db_gain(p[0]);
        let sens = p[4].clamp(0.0, 1.0);
        let ap = AdsrParams { a: p[2].max(0.0005), d: 0.001, s: 1.0, r: p[3].max(0.002), looped: false };
        let by_knob = p[5] >= 0.5;
        let takes = Takes::from_index(p[8]);
        let map = &*self.map;
        let (mut l, mut r) = (0.0, 0.0);
        for v in self.voices.iter_mut().filter(|v| v.active) {
            if by_knob && v.time % LOOK as u64 == 0 {
                v.follow(map, 127.0 * p[6].clamp(0.0, 1.0), p[7], takes, p[1], sr);
            }
            if v.cut {
                v.remaining = -1;
            }
            let held = v.remaining > 0;
            if held {
                v.remaining -= 1;
            } else if v.remaining == 0 {
                v.remaining = -1;
                v.let_go(map, p[7], takes, p[1], sr);
            }
            let bend = if v.touch.on { (v.touch.next(curves)[0] / 12.0).exp2() as f64 } else { 1.0 };
            let once = |h: &Head| map.takes.get(h.zone as usize).is_some_and(|t| t.zone.once);
            let gate = held || (!v.cut && v.heads.iter().any(once));
            let ap = if v.cut { AdsrParams { r: CUT, ..ap } } else { ap };
            let env = v.env.next(gate, &ap, sr);
            let (mut a, mut b) = (0.0, 0.0);
            for h in v.heads.iter_mut().filter(|h| !h.off()) {
                let (x, y) = h.next(&map.takes, bend);
                a += x * env;
                b += y * env;
                if h.gain != h.to {
                    let by = 1.0 / (MOVE * sr);
                    h.gain += (h.to - h.gain).clamp(-by, by);
                }
            }
            if !v.tail.off() {
                let (x, y) = v.tail.next(&map.takes, bend);
                a += x;
                b += y;
            }
            let g = level * (1.0 - sens * (1.0 - v.vel));
            l += a * g * v.lr.0;
            r += b * g * v.lr.1;
            v.time += 1;
            let over = v.heads.iter().all(Head::off) || (v.env.done() && !gate);
            // a held note can still get its let go sound
            let waits = held && !map.let_go[v.key as usize].is_empty();
            if over && v.tail.off() && !waits && !(by_knob && held) {
                v.active = false;
            }
        }
        (l, r)
    }
}

impl MVoice {
    /// Brings in the layers heard at strength `x`, and sees the others out.
    fn follow(&mut self, map: &KeyMap, x: f32, blend: f32, takes: Takes, tune: f32, sr: f32) {
        let layers = &map.hit[self.key as usize];
        if layers.is_empty() {
            return;
        }
        let on = heard(layers, x, blend);
        for h in &mut self.heads {
            h.to = on.iter().find(|(n, _)| *n == h.layer).map_or(0.0, |(_, g)| *g);
        }
        for (n, g) in on {
            let Some(l) = layers.get(n as usize) else { continue };
            if self.heads.iter().any(|h| h.layer == n) {
                continue;
            }
            // a place is free once what it played has faded out
            if let Some(h) = self.heads.iter_mut().find(|h| h.off() || h.gain == 0.0 && h.to == 0.0) {
                let zone = l.pick(takes, self.turn);
                *h = Head { to: g, ..Head::at(map, zone, n, self.key, tune, sr, self.time) };
                if h.pos >= map.takes[zone as usize].end {
                    h.zone = NONE;
                }
            }
        }
    }

    /// Plays what there is for the key being let go.
    fn let_go(&mut self, map: &KeyMap, blend: f32, takes: Takes, tune: f32, sr: f32) {
        let layers = &map.let_go[self.key as usize];
        let (n, _) = heard(layers, self.vel.clamp(0.0, 1.0) * 127.0, blend)[0];
        if let Some(l) = layers.get(n as usize) {
            let h = Head::at(map, l.pick(takes, self.turn), n, self.key, tune, sr, 0);
            self.tail = Head { gain: 1.0, to: 1.0, ..h };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Buf, Instrument, NoteEvent};

    const SR: f32 = 48_000.0;

    /// Two seconds of a level that never changes, to tell recordings apart.
    fn flat(x: f32) -> Arc<Sample> {
        Arc::new(Sample::from_interleaved(SR, 1, &vec![x; 96_000]))
    }

    fn zone(sample: Arc<Sample>, keys: (u8, u8), vels: (u8, u8)) -> KeyZone {
        KeyZone {
            sample,
            keys,
            vels,
            root: keys.0 as f32,
            gain_db: 0.0,
            pan: 0.0,
            start: 0.0,
            end: 0.0,
            looped: None,
            tail: false,
            once: false,
            choke: 0,
        }
    }

    /// 0 dB, no velocity sensitivity, hard layers, takes by turns.
    fn params() -> [f32; MAX_PARAMS] {
        let mut p = [0.0; MAX_PARAMS];
        p[..10].copy_from_slice(&[0.0, 0.0, 0.0005, 0.002, 0.0, 0.0, 0.0, 0.0, 0.0, 8.0]);
        p
    }

    /// What a note of each (start, length, key, velocity) plays.
    fn render(zones: Vec<KeyZone>, p: [f32; MAX_PARAMS], notes: &[(i64, i64, u8, f32)], frames: usize) -> Vec<f32> {
        let ev = notes.iter().map(|&(at, len, pitch, vel)| NoteEvent::new(at, len, pitch, vel)).collect();
        let mut i = Instrument::multi(ev, KeyMap::new(zones), p);
        play(&mut i, 0, frames)
    }

    fn play(i: &mut Instrument, from: i64, frames: usize) -> Vec<f32> {
        let mut out = Vec::new();
        while out.len() < frames {
            let mut b = Buf { l: vec![0.0; 256], r: vec![0.0; 256] };
            let pos = from + out.len() as i64;
            i.process(&mut b, 0, 256, Some(pos), SR as f64, &crate::Transport::default());
            out.extend_from_slice(&b.l);
        }
        out
    }

    fn near(a: f32, b: f32) -> bool {
        // a note in the middle is as loud on each side as the pan law says
        (a / sat_dsp::pan_gains(0.0).0 - b).abs() < 0.01
    }

    #[test]
    fn keys_and_strengths_pick_the_recording() {
        let zones = vec![
            zone(flat(0.1), (40, 50), (0, 63)),
            zone(flat(0.2), (40, 50), (64, 127)),
            zone(flat(0.3), (51, 60), (0, 127)),
        ];
        let notes = [(0, 2000, 45, 0.3), (4000, 2000, 45, 0.9), (8000, 2000, 51, 0.3), (12_000, 2000, 70, 0.9)];
        let v = render(zones, params(), &notes, 14_000);
        assert!(near(v[1000], 0.1) && near(v[5000], 0.2) && near(v[9000], 0.3), "{} {} {}", v[1000], v[5000], v[9000]);
        assert!(v[12_100..].iter().all(|x| *x == 0.0), "no recording covers that key");
        assert!(v[3000].abs() < 1e-4, "let go");
    }

    #[test]
    fn repeated_notes_take_turns() {
        let zones: Vec<KeyZone> = [0.1, 0.2, 0.3].map(|x| zone(flat(x), (60, 60), (0, 127))).into();
        let notes: Vec<_> = (0..12).map(|i| (i * 1000, 500, 60, 1.0)).collect();
        let heard = |takes: f32, zones: Vec<KeyZone>| -> Vec<i32> {
            let p = {
                let mut p = params();
                p[8] = takes;
                p
            };
            let v = render(zones, p, &notes, 12_000);
            (0..12).map(|i| (v[i * 1000 + 400] / sat_dsp::pan_gains(0.0).0 * 10.0).round() as i32).collect()
        };
        assert_eq!(heard(0.0, zones.clone()), [1, 2, 3, 1, 2, 3, 1, 2, 3, 1, 2, 3]);
        assert!(heard(3.0, zones.clone()).iter().all(|x| *x == 1));
        let any = heard(1.0, zones);
        assert!(any.windows(2).all(|w| w[0] != w[1]), "never twice in a row: {any:?}");
        assert!([1, 2, 3].iter().all(|x| any.contains(x)) && any[..6] != any[6..], "{any:?}");
        // with one take, the neighbours' recordings step in
        let one = [(58, 0.1), (60, 0.2), (62, 0.3)].map(|(k, x)| zone(flat(x), (k, k + 1), (0, 127)));
        assert!(heard(0.0, one.to_vec()).iter().all(|x| *x == 2));
        let near = heard(2.0, one.to_vec());
        assert!([1, 2, 3].iter().all(|x| near.contains(x)) && near.windows(2).all(|w| w[0] != w[1]), "{near:?}");
    }

    #[test]
    fn layers_blend_by_velocity_and_follow_the_dynamics_knob() {
        let zones = vec![zone(flat(0.1), (60, 60), (0, 63)), zone(flat(0.4), (60, 60), (64, 127))];
        let mut p = params();
        p[7] = 1.0;
        let v = render(zones.clone(), p, &[(0, 4000, 60, 0.5)], 4096);
        let both = (0.1 + 0.4) * std::f32::consts::FRAC_1_SQRT_2;
        assert!(near(v[2000], both), "both at the edge: {}", v[2000]);
        // from the soft one to the strong one while the note sounds
        p[5] = 1.0;
        let ev = vec![NoteEvent::new(0, 40_000, 60, 1.0)];
        let mut i = Instrument::multi(ev, KeyMap::new(zones), p);
        let v = play(&mut i, 0, 4096);
        assert!(near(v[4000], 0.1), "{}", v[4000]);
        assert!(i.set_param(0, 6, 1.0));
        let v = play(&mut i, 4096, 8192);
        assert!(near(v[8000], 0.4), "{}", v[8000]);
        let jump = v.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(jump < 0.002, "without a click: {jump}");
    }

    #[test]
    fn recordings_of_one_group_cut_each_other_off() {
        let hit = |x, key, choke| KeyZone { once: true, choke, ..zone(flat(x), (key, key), (0, 127)) };
        let zones = vec![hit(0.1, 42, 1), hit(0.3, 46, 1), hit(0.5, 36, 0)];
        // an open hat, a kick that leaves it alone, and a closed one
        let notes = [(0, 500, 46, 1.0), (4000, 500, 36, 1.0), (8000, 500, 42, 1.0)];
        let v = render(zones, params(), &notes, 14_000);
        assert!(near(v[3000], 0.3) && near(v[7000], 0.8), "{} {}", v[3000], v[7000]);
        assert!(near(v[13_000], 0.6), "the open one is gone: {}", v[13_000]);
        let jump = v[8100..].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(jump < 0.005, "without a click: {jump}");
    }

    #[test]
    fn recordings_are_retuned_from_their_root_and_loop_while_held() {
        let d: Vec<f32> = (0..24_000).map(|i| (i as f32 * 100.0 / SR * std::f32::consts::TAU).sin()).collect();
        let mut z = zone(Arc::new(Sample::from_interleaved(SR, 1, &d)), (60, 72), (0, 127));
        let cross = |v: &[f32]| v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        let v = render(vec![z.clone()], params(), &[(0, 96_000, 72, 1.0)], 24_000);
        assert!((19..=21).contains(&cross(&v[..4800])), "an octave up: {}", cross(&v[..4800]));
        assert!(v[13_000..].iter().all(|x| *x == 0.0), "over at the end of the recording");
        // 20 whole cycles
        z.looped = Some(ZoneLoop { start: 9_600.0, end: 19_200.0, fade: 480.0 });
        let v = render(vec![z], params(), &[(0, 90_000, 60, 1.0)], 96_000);
        assert!((187..=189).contains(&cross(&v[..90_000])), "{}", cross(&v[..90_000]));
        let jump = v[100..90_000].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(jump < 0.02, "no click where it loops: {jump}");
        assert!(v[91_000..].iter().all(|x| x.abs() < 1e-3), "let go");
    }

    #[test]
    fn letting_go_plays_its_own_recording_and_once_plays_out() {
        let mut off = zone(flat(0.3), (60, 60), (0, 127));
        off.tail = true;
        off.end = 1000.0;
        let v = render(vec![zone(flat(0.1), (60, 60), (0, 127)), off], params(), &[(0, 5000, 60, 1.0)], 8000);
        assert!(near(v[4900], 0.1) && near(v[5500], 0.3), "{} {}", v[4900], v[5500]);
        assert!(v[6200..].iter().all(|x| x.abs() < 1e-4));
        let mut hit = zone(flat(0.2), (60, 60), (0, 127));
        hit.once = true;
        hit.end = 3000.0;
        let v = render(vec![hit], params(), &[(0, 10, 60, 1.0)], 4000);
        assert!(near(v[2900], 0.2) && v[3200].abs() < 1e-4);
    }

    #[test]
    fn sounding_notes_survive_an_edit_of_the_map() {
        let (a, b) = (zone(flat(0.1), (60, 60), (0, 127)), zone(flat(0.2), (62, 62), (0, 127)));
        let mut p = params();
        p[VOICES] = 2.0;
        let mut old = Multi::new(Arc::new(KeyMap::new(vec![a.clone(), b.clone()])), p);
        for (i, k) in [60u8, 62].into_iter().enumerate() {
            let e = NoteEvent::new(0, 40_000, k, 1.0);
            old.start(&e, e.expr.roll(1.0, 0, k), i as u64, SR);
        }
        let mut new = Multi::new(Arc::new(KeyMap::new(vec![b.clone()])), p);
        new.adopt(&old);
        let mut y = 0.0;
        (0..500).for_each(|_| y = new.next(&[], SR).0);
        assert!(near(y, 0.2), "the one still there plays on, the other is gone: {y}");
        assert_eq!(new.voices.iter().filter(|v| v.active).count(), 1);
    }
}
