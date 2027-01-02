//! A modelled guitar: strings that are picked, slid, hammered and bent by a
//! player with two hands, heard through a pickup or a wooden body.
//!
//! Each string is a pair of tuned delay lines (it swings in two directions,
//! which die away at different speeds), with losses and stiffness in the
//! loop, so a bend or a slide is the same string changing length, not
//! another note. How long the partials ring was set from recordings of real
//! guitars.

use core::f32::consts::{PI, TAU};

use crate::fx::Biquad;
use crate::{Noise, flush, midi_hz};

/// Strings of a guitar.
pub const STRINGS: usize = 6;
/// Samples in one delay line (it sets the lowest note).
const LINE: usize = 8192;
const MASK: usize = LINE - 1;
/// Samples between two looks at where the fingers are.
const TICK: u32 = 16;
/// Seconds a finger takes to settle on a string.
const SOFT: f32 = 0.002;
/// Body resonances.
const MODES: usize = 48;
/// The instruments it can be.
pub const TYPES: &[&str] = &["electric", "steel", "nylon", "bass"];
/// How notes find a string: each its own, or one melody on one string.
pub const PLAYS: &[&str] = &["chords", "lead"];
/// How overlapping notes of a melody are joined.
pub const LEGATOS: &[&str] = &["hammer", "slide", "bend"];

/// Controls of the guitar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// A place in [`TYPES`].
    pub kind: usize,
    /// One melody: overlapping notes are joined on one string.
    pub lead: bool,
    /// A place in [`LEGATOS`].
    pub legato: usize,
    /// Seconds a slide or a bend takes.
    pub glide: f32,
    /// Where it is heard, 0 (neck, or the sound hole) – 1 (bridge).
    pub pickup: f32,
    /// Where it is picked, as a share of the string from the bridge.
    pub pos: f32,
    /// What picks it, 0 (the flesh of a thumb) – 1 (a hard pick).
    pub pick: f32,
    /// How long it rings, 1 as the real thing.
    pub ring: f32,
    /// The palm on the strings, 0–1.
    pub mute: f32,
    /// Depth of the vibrato on held notes, in cents.
    pub vibrato: f32,
    /// Its speed in Hz.
    pub rate: f32,
    /// Seconds a strum takes from one string to the next.
    pub strum: f32,
    /// How uneven the playing is, 0–1.
    pub human: f32,
    /// Level of the noises of fingers and pick, 0–1.
    pub noise: f32,
    /// Tuning in semitones.
    pub tune: f32,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            kind: 0,
            lead: false,
            legato: 0,
            glide: 0.09,
            pickup: 0.7,
            pos: 0.13,
            pick: 0.6,
            ring: 1.0,
            mute: 0.0,
            vibrato: 25.0,
            rate: 5.4,
            strum: 0.012,
            human: 0.5,
            noise: 0.4,
            tune: 0.0,
        }
    }
}

/// What sets one instrument apart.
struct Make {
    /// Its open strings.
    open: [f32; STRINGS],
    /// How many of them it has.
    strings: usize,
    /// Seconds to fall by 60 dB at the fundamental.
    fall: f32,
    /// The same at 1 kHz and at 4 kHz, for the lowest and the highest
    /// string.
    mids: (f32, f32),
    highs: (f32, f32),
    /// How hard the string letting go of the pick knocks on what it is
    /// stretched over.
    thump: f32,
    /// Stiffness of the lowest and the highest string.
    stiff: (f32, f32),
    /// Strings wound with wire (they squeak).
    wound: usize,
    /// Brightest pick in Hz.
    top: f32,
    /// Resonance of pickup and cable: Hz and Q (none: it has a body).
    coil: Option<(f32, f32)>,
    /// Level that makes them all as loud.
    level: f32,
}

const STANDARD: [f32; STRINGS] = [40.0, 45.0, 50.0, 55.0, 59.0, 64.0];

const MAKES: [Make; 4] = [
    Make {
        open: STANDARD,
        strings: 6,
        fall: 8.5,
        mids: (1.0, 1.6),
        highs: (0.35, 0.65),
        thump: 0.18,
        stiff: (7e-5, 2.5e-5),
        wound: 3,
        top: 9000.0,
        coil: Some((3900.0, 1.7)),
        level: 0.5,
    },
    Make {
        open: STANDARD,
        strings: 6,
        fall: 4.8,
        mids: (2.6, 2.2),
        highs: (0.6, 0.45),
        thump: 0.75,
        stiff: (9e-5, 2.5e-5),
        wound: 4,
        top: 11_000.0,
        coil: None,
        level: 0.75,
    },
    Make {
        open: STANDARD,
        strings: 6,
        fall: 3.6,
        mids: (2.3, 1.7),
        highs: (0.5, 0.38),
        thump: 1.0,
        stiff: (4e-5, 3e-5),
        wound: 3,
        top: 8000.0,
        coil: None,
        level: 0.85,
    },
    Make {
        open: [28.0, 33.0, 38.0, 43.0, 48.0, 53.0],
        strings: 4,
        fall: 11.0,
        mids: (2.6, 2.0),
        highs: (0.65, 0.5),
        thump: 0.2,
        stiff: (1.6e-4, 8e-5),
        wound: 4,
        top: 4500.0,
        coil: Some((2900.0, 1.1)),
        level: 0.4,
    },
];

/// A string's two delay lines: the same wave, swinging up and down and to
/// and fro.
const WAYS: usize = 2;

/// Where a finger goes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Move {
    from: f32,
    to: f32,
    /// 0–1 of the way, and how far it gets in a sample.
    at: f32,
    step: f32,
    /// It pushes the string aside rather than running over the frets.
    bend: bool,
}

/// A pick on its way: what it puts into the string.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Pluck {
    /// Samples until it lets go of the string (counting down), and since.
    wait: i32,
    /// A note of a strum whose place in it is not known yet.
    fresh: bool,
    /// Samples of it left to play, out of `n`.
    left: u32,
    n: u32,
    /// Share of the period that goes up.
    share: f32,
    level: f32,
    /// Its smoothing: coefficient and two states.
    soft: f32,
    z: [f32; 2],
    grit: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Str {
    on: bool,
    /// The note it was asked for, and its strength.
    note: f32,
    vel: f32,
    /// Samples the note is held for; 0 once released.
    held: i64,
    /// Samples since it was last picked or joined.
    age: u32,
    /// When it was last picked, to find the oldest.
    clock: u64,
    /// Pitch the finger is at, and what is left of a jump to it.
    pitch: f32,
    slide: Move,
    pluck: Pluck,
    /// Cents the finger is off by.
    off: f32,
    /// Pitch rise of a hard pick, falling away.
    tense: f32,
    /// Delay in samples and how it changes, for each way it swings.
    delay: [f32; WAYS],
    step: [f32; WAYS],
    taps: [[f32; 6]; WAYS],
    whole: [usize; WAYS],
    loss: [Loss; WAYS],
    /// What the losses are on their way to: a palm or a finger comes down
    /// softly, as a sudden change would click.
    fade: [Loss; WAYS],
    lz: [f32; WAYS],
    /// All-passes that make it stiff.
    stiff: f32,
    az: [[f32; 2]; WAYS],
    /// How loud it is.
    env: f32,
    /// Vibrato phase, and how far this turn strays.
    wob: f32,
    stray: f32,
    /// What bend, pressure and slide add.
    touch: [f32; 3],
    /// Gain to the left and right.
    lr: (f32, f32),
    /// A finger running along the wire: samples left of `sq_n`.
    squeak: u32,
    sq_n: u32,
}

const STILL: Str = Str {
    on: false,
    note: 0.0,
    vel: 0.0,
    held: 0,
    age: 0,
    clock: 0,
    pitch: 0.0,
    slide: Move { from: 0.0, to: 0.0, at: 1.0, step: 0.0, bend: false },
    pluck: Pluck { wait: 0, fresh: false, left: 0, n: 1, share: 0.0, level: 0.0, soft: 1.0, z: [0.0; 2], grit: 0.0 },
    off: 0.0,
    tense: 0.0,
    delay: [0.0; WAYS],
    step: [0.0; WAYS],
    taps: [[0.0; 6]; WAYS],
    whole: [0; WAYS],
    loss: [Loss { gain: 0.0, high: 0.0, c: 0.0 }; WAYS],
    fade: [Loss { gain: 0.0, high: 0.0, c: 0.0 }; WAYS],
    lz: [0.0; WAYS],
    stiff: 0.0,
    az: [[0.0; 2]; WAYS],
    env: 0.0,
    wob: 0.0,
    stray: 0.0,
    touch: [0.0; 3],
    lr: (1.0, 1.0),
    squeak: 0,
    sq_n: 1,
};

/// The wood: its resonances, each heard differently on either side.
#[derive(Debug, Clone, Copy)]
struct Body {
    /// Which instrument and rate it was made for.
    made: (usize, f32),
    a1: [f32; MODES],
    a2: [f32; MODES],
    gl: [f32; MODES],
    gr: [f32; MODES],
    y1: [f32; MODES],
    y2: [f32; MODES],
    /// The string heard straight from the bridge.
    air: [Biquad; 2],
}

impl Default for Body {
    fn default() -> Body {
        let none = [0.0; MODES];
        Body {
            made: (usize::MAX, 0.0),
            a1: none,
            a2: none,
            gl: none,
            gr: none,
            y1: none,
            y2: none,
            air: Default::default(),
        }
    }
}

/// The guitar.
#[derive(Debug, Clone)]
pub struct Guitar {
    lines: Box<[f32]>,
    strings: [Str; STRINGS],
    /// How many strings there are lines for.
    room: usize,
    at: usize,
    tick: u32,
    clock: u64,
    /// Samples since the last pick, and which way it went.
    since: u32,
    up: bool,
    /// The fret the hand is at.
    hand: f32,
    noise: Noise,
    body: Body,
    coil: Biquad,
    coil_at: (f32, f32),
    /// A knock on the wood or the pickup, falling away, and its filter.
    knock: (f32, f32),
    /// The push of a string let go, and its two smoothings.
    push: [f32; 3],
    squeak: Biquad,
    /// What a magnet hears as a string comes closer, without its middle.
    dc: [f32; 2],
}

impl Guitar {
    /// A guitar with `strings` strings (one for each note it is to play at
    /// once).
    pub fn new(strings: usize) -> Guitar {
        let room = strings.clamp(1, STRINGS);
        Guitar {
            lines: vec![0.0; room * WAYS * LINE].into(),
            strings: [STILL; STRINGS],
            room,
            at: 0,
            tick: 0,
            clock: 0,
            since: u32::MAX,
            up: true,
            hand: 5.0,
            noise: Noise::new(0x51ab),
            body: Body::default(),
            coil: Biquad::default(),
            coil_at: (0.0, 0.0),
            knock: (0.0, 0.0),
            push: [0.0; 3],
            squeak: Biquad::default(),
            dc: [0.0; 2],
        }
    }

    /// The same guitar with one string.
    pub fn single(&self) -> Guitar {
        Guitar::new(1)
    }

    /// Whether it is sounding.
    pub fn sounding(&self) -> bool {
        self.strings.iter().any(|s| s.on)
    }

    /// Whether a note is held.
    pub fn holding(&self) -> bool {
        self.strings.iter().any(|s| s.on && s.held > 0)
    }

    /// Stops it at once.
    pub fn silence(&mut self) {
        self.strings = [STILL; STRINGS];
        self.body.y1 = [0.0; MODES];
        self.body.y2 = [0.0; MODES];
        self.knock.0 = 0.0;
    }

    /// The string playing `pitch`, if one holds it.
    pub fn playing(&self, pitch: f32) -> Option<usize> {
        (0..self.room).rev().find(|&i| self.strings[i].on && self.strings[i].held > 0 && self.strings[i].note == pitch)
    }

    /// Releases every note, or the one at `pitch`.
    pub fn release(&mut self, pitch: Option<f32>) {
        for s in self.strings.iter_mut().filter(|s| pitch.is_none_or(|p| s.note == p)) {
            s.held = 0;
        }
    }

    /// Moves what bend (semitones), pressure and slide (0–1) add to string
    /// `i`.
    pub fn touch(&mut self, i: usize, to: [f32; 3]) {
        self.strings[i].touch = to;
    }

    /// Plays `pitch` for `len` samples with strength `vel` (0–1), and says on
    /// which string. In a melody a note that overlaps the one before is
    /// joined to it without a new pick.
    pub fn note(&mut self, pitch: f32, vel: f32, len: i64, lr: (f32, f32), p: &Params, sr: f32) -> usize {
        let make = &MAKES[p.kind.min(MAKES.len() - 1)];
        let vel = vel.clamp(0.0, 1.0);
        // (one that started with it is another string of the same chord)
        let apart = (0.03 * sr) as u32;
        let held = (0..self.room)
            .filter(|&i| {
                let s = &self.strings[i];
                s.on && s.held > 0 && !s.pluck.fresh && s.pluck.wait <= 0 && s.age >= apart
            })
            .max_by_key(|&i| self.strings[i].clock);
        self.clock += 1;
        if let Some(i) = held.filter(|_| p.lead) {
            // (the others of a double stop let go)
            self.strings.iter_mut().enumerate().filter(|(k, _)| *k != i).for_each(|(_, s)| s.held = 0);
            self.join(i, pitch, vel, len, lr, p, sr);
            return i;
        }
        let i = self.pick_string(pitch, make);
        self.pick(i, pitch, vel, len, lr, p, sr);
        i
    }

    /// The string for a new note: near the hand, and free if one is.
    fn pick_string(&self, pitch: f32, make: &Make) -> usize {
        if let Some(i) = self.playing(pitch) {
            return i;
        }
        let n = self.room.min(make.strings);
        let cost = |i: usize| {
            let s = &self.strings[i];
            let fret = pitch - make.open[i];
            let reach = if fret < 0.0 { 40.0 - fret } else { (fret - self.hand).abs() + (fret - 15.0).max(0.0) * 2.0 };
            let busy = if s.pluck.fresh {
                1000.0
            } else if s.on && s.held > 0 {
                // the oldest gives way first
                100.0 + 50.0 / (1.0 + (self.clock - s.clock) as f32)
            } else {
                0.0
            };
            reach + busy
        };
        (0..n).min_by(|&a, &b| cost(a).total_cmp(&cost(b))).unwrap_or(0)
    }

    /// Picks string `i`.
    #[allow(clippy::too_many_arguments)]
    fn pick(&mut self, i: usize, pitch: f32, vel: f32, len: i64, lr: (f32, f32), p: &Params, sr: f32) {
        let make = &MAKES[p.kind.min(MAKES.len() - 1)];
        let fret = (pitch - make.open[i]).max(0.0);
        // a hand moving up or down a wound string can be heard
        let far = (fret - self.hand).abs();
        if i < make.wound && far > 2.5 && self.since < (1.5 * sr) as u32 && self.noise.sample() > 0.1 {
            self.squeak_on(i, far, sr);
        }
        self.hand += 0.6 * (fret.min(17.0) - self.hand);
        // quick notes go down and up in turn, a pause starts over with down
        if !self.strings.iter().any(|s| s.pluck.fresh) {
            self.up = !self.up && self.since < (0.3 * sr) as u32;
            self.since = 0;
        }
        let mut z = |k: f32| self.noise.sample() * k * p.human;
        let weaker = if self.up { 1.0 - 0.22 * p.human } else { 1.0 };
        let vel = (vel * weaker * (1.0 + z(0.12))).clamp(0.0, 1.0);
        let level = vel * vel * 0.45 + vel * 0.55;
        // a hard hit bends the string more sharply over the pick
        let hard = (p.pick * 0.75 + vel * 0.35 + z(0.06) - 0.1).clamp(0.0, 1.0);
        let hz = (500.0 * (make.top / 500.0).powf(hard)).min(sr * 0.4);
        let palm = p.mute * (1.0 - p.mute * 0.3);
        let share = (p.pos * (1.0 + z(0.22)) * (1.0 - 0.5 * palm)).clamp(0.02, 0.5);
        let late = (z(0.006).abs() * sr) as i32;
        let (off, grit, stray) = (z(4.0), 0.1 + 0.25 * p.noise * p.pick, z(1.0));
        let period = sr / midi_hz(pitch + p.tune);
        let s = &mut self.strings[i];
        let was = s.on;
        if !was {
            *s = Str { ..STILL };
            self.lines[i * WAYS * LINE..][..WAYS * LINE].fill(0.0);
        }
        s.on = true;
        (s.note, s.vel, s.held, s.lr) = (pitch, vel, len.max(1), lr);
        (s.age, s.clock) = (0, self.clock);
        (s.pitch, s.slide) = (pitch, Move { from: pitch, to: pitch, at: 1.0, ..Move::default() });
        (s.off, s.stray, s.wob) = (off, stray, 0.0);
        s.tense = vel * vel;
        s.touch = [0.0; 3];
        s.env = s.env.max(level * 0.1);
        s.pluck = Pluck {
            // a string that still rings is touched by the pick first
            wait: late + if was { (0.007 * sr) as i32 } else { 0 },
            fresh: true,
            left: period as u32,
            n: (period as u32).max(4),
            share,
            level,
            soft: 1.0 - (-TAU * hz / sr).exp(),
            z: [0.0; 2],
            grit,
        };
        self.tick = 0;
    }

    /// Joins a note to the one string `i` is playing.
    #[allow(clippy::too_many_arguments)]
    fn join(&mut self, i: usize, pitch: f32, vel: f32, len: i64, lr: (f32, f32), p: &Params, sr: f32) {
        let make = &MAKES[p.kind.min(MAKES.len() - 1)];
        let z = self.noise.sample() * p.human;
        let s = &mut self.strings[i];
        let far = pitch - s.pitch;
        (s.note, s.held, s.lr) = (pitch, len.max(1), lr);
        (s.age, s.clock, s.wob) = (0, self.clock, 0.0);
        s.touch[0] = 0.0;
        let way = match p.legato {
            // further than a finger reaches, the hand slides there
            0 if far.abs() > 5.5 => 1,
            // nobody bends a string by more than three semitones
            2 if far.abs() > 3.5 => 1,
            w => w,
        };
        let secs = match way {
            0 => 0.0015,
            1 => p.glide.max(0.01) * (0.6 + 0.08 * far.abs()).min(1.6),
            _ => p.glide.max(0.01) * 1.3,
        };
        s.slide =
            Move { from: s.pitch, to: pitch, at: 0.0, step: 1.0 / (secs * (1.0 + 0.15 * z) * sr), bend: way == 2 };
        if way == 0 {
            // the finger knocks the string onto the fret, or plucks it a
            // little as it leaves
            let period = sr / midi_hz(pitch + p.tune);
            let (level, share, hz) =
                if far > 0.0 { (0.2 + 0.25 * vel, 0.35, 2600.0) } else { (0.22 + 0.3 * vel, 0.3, 3400.0) };
            s.pluck = Pluck {
                wait: 0,
                fresh: false,
                left: period as u32,
                n: (period as u32).max(4),
                share,
                level: level * vel.max(0.3),
                soft: 1.0 - (-TAU * hz / sr).exp(),
                z: [0.0; 2],
                grit: 0.1 * p.noise,
            };
            s.tense = s.tense.max(0.15 * vel);
        } else if i < make.wound && way == 1 {
            self.squeak_on(i, far.abs(), sr);
        }
        self.hand = (pitch - make.open[i]).clamp(0.0, 17.0);
        self.tick = 0;
    }

    fn squeak_on(&mut self, i: usize, far: f32, sr: f32) {
        let secs = 0.05 + 0.012 * far.min(8.0) + 0.02 * self.noise.sample();
        let s = &mut self.strings[i];
        s.sq_n = (secs.max(0.03) * sr) as u32;
        s.squeak = s.sq_n;
        let hz = 1900.0 + 110.0 * far.min(10.0) + 300.0 * self.noise.sample();
        self.squeak.band_pass(hz, 2.2, sr);
    }

    /// Spreads the notes that came together over a strum.
    fn strum(&mut self, p: &Params, sr: f32) {
        let fresh = |s: &Str| s.pluck.fresh;
        let count = self.strings.iter().filter(|s| fresh(s)).count();
        if count == 0 {
            return;
        }
        let (up, human) = (self.up, p.human);
        let mut k = 0.0;
        for j in 0..STRINGS {
            let i = if up { STRINGS - 1 - j } else { j };
            if !fresh(&self.strings[i]) {
                continue;
            }
            let uneven = 1.0 + 0.5 * human * self.noise.sample();
            // the strokes speed up as they cross the strings
            let s = &mut self.strings[i];
            s.pluck.wait += (k * p.strum * sr) as i32;
            s.pluck.fresh = false;
            k += if count > 1 { uneven * (1.0 - 0.06 * k) } else { 0.0 };
        }
    }

    /// Where the fingers are now: each string's length and losses.
    fn aim(&mut self, p: &Params, sr: f32) {
        let make = &MAKES[p.kind.min(MAKES.len() - 1)];
        for (i, s) in self.strings.iter_mut().enumerate().filter(|(_, s)| s.on) {
            let fresh = s.delay[0] == 0.0;
            // the finger on its way
            let m = &mut s.slide;
            if m.at < 1.0 {
                m.at = (m.at + m.step * TICK as f32).min(1.0);
                let ease = m.at * m.at * (3.0 - 2.0 * m.at);
                let to = m.from + (m.to - m.from) * ease;
                let to = if m.bend || m.at >= 1.0 {
                    to
                } else {
                    // fret by fret
                    let f = to - to.floor();
                    to.floor() + ((f - 0.5) * 5.0 + 0.5).clamp(0.0, 1.0)
                };
                s.pitch = to;
            }
            let secs = s.age as f32 / sr;
            s.tense *= (-(TICK as f32) / (0.22 * sr)).exp();
            // vibrato comes once the note has settled, and is never even
            let depth = p.vibrato * ((secs - 0.22) / 0.45).clamp(0.0, 1.0) + 60.0 * s.touch[1];
            s.wob += p.rate * (1.0 + 0.12 * p.human * s.stray) * TICK as f32 / sr;
            if s.wob >= 1.0 {
                s.wob -= 1.0;
                s.stray = 0.6 * s.stray + 0.4 * self.noise.sample();
            }
            let wave = (TAU * s.wob).cos();
            // a steel string can only be pushed up
            let wave = if p.kind < 2 { 0.5 - 0.5 * wave } else { 0.5 * (TAU * s.wob).sin() };
            let wob = depth * wave * (1.0 + 0.25 * p.human * s.stray);
            let thick = 1.0 - i as f32 / STRINGS as f32;
            let cents = s.off + wob + s.tense * (6.0 + 12.0 * thick) * if p.kind == 2 { 0.5 } else { 1.0 };
            let hz = midi_hz(s.pitch + p.tune + s.touch[0] + cents / 100.0).clamp(sr / (LINE as f32 - 16.0), sr * 0.2);

            // how long it rings: highs die first, a palm or a lifted finger
            // stops it
            let mute = (p.mute + s.touch[2]).clamp(0.0, 1.0);
            let high = 1.0 / (1.0 + (hz / 900.0).powi(2));
            let mut t0 = make.fall * p.ring * (0.35 + 0.65 * high);
            let mut t1 = across(make.mids, i) * p.ring.sqrt();
            let mut t4 = across(make.highs, i) * p.ring.sqrt();
            if mute > 0.0 {
                let m = mute.powf(0.6);
                t0 *= (0.32f32 / t0).min(1.0).powf(m);
                t1 *= (0.12f32 / t1).min(1.0).powf(m);
                t4 *= (0.03f32 / t4).min(1.0).powf(m);
            }
            let lifted = s.held <= 0;
            if lifted || s.pluck.wait > 0 {
                let quick = if lifted { 0.16 } else { 0.03 };
                (t0, t1, t4) = (t0.min(quick * 1.5), t1.min(quick * 0.7), t4.min(quick * 0.25));
            }
            let stiff = across(make.stiff, i);
            if fresh || s.age < TICK {
                s.stiff = stiffness(stiff, hz, sr);
            }
            for w in 0..WAYS {
                // to and fro it rings longer, and a hair lower
                let (long, apart) = [(1.0, 1.0), (1.7, 0.9996)][w];
                let hz = hz * apart;
                s.fade[w] = Loss::new(hz, [t0, t1, t4].map(|t| t * long), sr);
                let to = (sr / hz - (s.fade[w].lag(hz, sr) + 2.0 * pass_lag(s.stiff, TAU * hz / sr)))
                    .clamp(4.0, LINE as f32 - 8.0);
                if fresh {
                    s.loss[w] = s.fade[w];
                    s.delay[w] = to;
                }
                s.step[w] = (to - s.delay[w]) / TICK as f32;
                if s.step[w].abs() < 1e-6 {
                    s.step[w] = 0.0;
                }
                (s.whole[w], s.taps[w]) = lagrange(s.delay[w]);
            }
        }
        // what hears it
        if let Some((hz, q)) = make.coil {
            if self.coil_at != (hz, sr) {
                self.coil_at = (hz, sr);
                self.coil.low_pass_q(hz, q, sr);
            }
        } else if self.body.made != (p.kind, sr) {
            self.body.make(p.kind, sr);
        }
    }

    /// The next sample, left and right.
    pub fn next(&mut self, p: &Params, sr: f32) -> (f32, f32) {
        if !self.strings.iter().any(|s| s.on) && self.knock.0 == 0.0 && self.push[0] == 0.0 {
            return (0.0, 0.0);
        }
        self.since = self.since.saturating_add(1);
        if self.tick == 0 {
            self.strum(p, sr);
            self.aim(p, sr);
            self.tick = TICK;
        }
        self.tick -= 1;
        let make = &MAKES[p.kind.min(MAKES.len() - 1)];
        // the pickup hears two places cancel, a microphone the bridge
        let hear = 0.25 - 0.19 * p.pickup.clamp(0.0, 1.0);
        let (mut l, mut r) = (0.0, 0.0);
        let mut rub = 0.0;
        let soft = 1.0 / (SOFT * sr);
        self.at = (self.at + 1) & MASK;
        let at = self.at;
        for i in 0..self.room {
            let s = &mut self.strings[i];
            if !s.on {
                continue;
            }
            s.age = s.age.saturating_add(1);
            if s.held > 0 {
                s.held -= 1;
            }
            // what the pick puts in
            let mut x = 0.0;
            let k = &mut s.pluck;
            if k.wait > 0 {
                k.wait -= 1;
            } else if k.left > 0 {
                if k.left == k.n {
                    self.push[0] += k.level * make.thump;
                    self.knock = (self.knock.0 + k.level * p.noise * (0.3 + 0.7 * p.pick), 0.0);
                }
                let t = 1.0 - k.left as f32 / k.n as f32;
                let shape = if t < k.share { 1.0 - k.share } else { -k.share };
                let rough = 1.0 + k.grit * self.noise.sample();
                let x0 = shape * rough * k.level;
                k.z[0] += k.soft * (x0 - k.z[0]);
                k.z[1] += k.soft * (k.z[0] - k.z[1]);
                x = k.z[1];
                k.left -= 1;
            } else if k.z[1].abs() > 1e-6 {
                k.z[0] -= k.soft * k.z[0];
                k.z[1] += k.soft * (k.z[0] - k.z[1]);
                x = k.z[1];
            }
            let lines = &mut self.lines[i * WAYS * LINE..][..WAYS * LINE];
            let mut y = 0.0;
            for w in 0..WAYS {
                let line = &mut lines[w * LINE..][..LINE];
                if s.step[w] != 0.0 {
                    s.delay[w] += s.step[w];
                    (s.whole[w], s.taps[w]) = lagrange(s.delay[w]);
                }
                let from = at + LINE - s.whole[w];
                let mut v = 0.0;
                for (j, c) in s.taps[w].iter().enumerate() {
                    v += line[(from + 2 + LINE - j) & MASK] * c;
                }
                // losses, then stiffness
                let loss = &mut s.loss[w];
                loss.near(&s.fade[w], soft);
                s.lz[w] += loss.c * (v - s.lz[w]);
                v = loss.gain * (v - loss.high * (v - s.lz[w]));
                for z in &mut s.az[w] {
                    let out = s.stiff * v + *z;
                    *z = v - s.stiff * out;
                    v = out;
                }
                v = flush(v + x * [0.94, 0.5][w]);
                line[at] = v;
                let far = (s.delay[w] * hear) as usize;
                let heard = if make.coil.is_some() { v - line[(at + LINE - far) & MASK] } else { v };
                y += heard * [1.0, 0.45][w];
            }
            // (a hundredth of a second)
            s.env += (y.abs() - s.env) * (100.0 / sr);
            if s.env < 2e-5 && s.pluck.left == 0 && s.pluck.wait <= 0 || s.held <= 0 && s.env < 2e-4 && s.age > 4800 {
                s.on = false;
            }
            if s.squeak > 0 {
                let t = s.squeak as f32 / s.sq_n as f32;
                rub += (PI * t).sin() * (s.squeak as f32 * 0.35).sin().max(0.0);
                s.squeak -= 1;
            }
            l += y * s.lr.0;
            r += y * s.lr.1;
        }
        // the knock of the pick, and fingers on the wire
        let mut extra = 0.0;
        if self.knock.0 > 1e-5 {
            self.knock.0 *= 1.0 - 1.0 / (0.003 * sr);
            let c = 1.0 - (-TAU * (900.0 + 2200.0 * p.pick) / sr).exp();
            self.knock.1 += c * (self.noise.sample() - self.knock.1);
            extra += self.knock.1 * self.knock.0 * 0.5;
        } else {
            self.knock.0 = 0.0;
        }
        let mut push = 0.0;
        if self.push[0] > 1e-5 {
            self.push[0] *= 1.0 - 1.0 / (0.006 * sr);
            let c = TAU * 260.0 / sr;
            self.push[1] += c * (self.push[0] - self.push[1]);
            self.push[2] += c * (self.push[1] - self.push[2]);
            push = self.push[2];
        } else {
            self.push = [0.0; 3];
        }
        if rub > 0.0 {
            extra += self.squeak.process(rub * self.noise.sample()) * p.noise * p.noise * 0.22;
        }
        let g = make.level;
        if make.coil.is_some() {
            // (one wire out of it: the notes' places are kept as they are)
            let side = (l - r) * 0.5;
            let m = (l + r) * 0.5 + extra * 0.25 + push;
            let bent = m + 0.1 * m * m;
            self.dc[0] += (bent - self.dc[0]) * (TAU * 20.0 / sr);
            let y = self.coil.process(bent - self.dc[0]);
            (flush((y + side) * g), flush((y - side) * g))
        } else {
            let mono = (l + r) * 0.5;
            let extra = extra + push;
            let side = (l - r) * 0.25;
            let (a, b) = self.body.next(mono, extra, 1.0 - p.pickup.clamp(0.0, 1.0));
            (flush((a + side) * g), flush((b - side) * g))
        }
    }

    /// Goes on from where `old` is.
    pub fn adopt(&mut self, old: &mut Guitar) {
        if self.room == old.room {
            core::mem::swap(self, old);
        }
    }
}

impl Body {
    /// Makes the wood of instrument `kind`.
    fn make(&mut self, kind: usize, sr: f32) {
        *self = Body::default();
        self.made = (kind, sr);
        // the air in it, the top and the back: Hz, Q, level
        let low: [(f32, f32, f32); 9] = if kind == 2 {
            [
                (97.0, 14.0, 1.0),
                (184.0, 22.0, 1.3),
                (231.0, 25.0, 1.0),
                (304.0, 26.0, 0.35),
                (391.0, 30.0, 0.45),
                (468.0, 30.0, 0.35),
                (553.0, 32.0, 0.4),
                (672.0, 34.0, 0.3),
                (803.0, 34.0, 0.3),
            ]
        } else {
            [
                (102.0, 13.0, 1.0),
                (178.0, 20.0, 1.3),
                (214.0, 24.0, 1.0),
                (286.0, 26.0, 0.5),
                (372.0, 28.0, 0.4),
                (449.0, 30.0, 0.35),
                (541.0, 30.0, 0.2),
                (655.0, 32.0, 0.18),
                (790.0, 34.0, 0.15),
            ]
        };
        let mut z = Noise::new(77 + kind as u32);
        let n = MODES - low.len();
        for i in 0..MODES {
            let (hz, q, level) = match low.get(i) {
                Some(m) => *m,
                None => {
                    let t = (i - low.len()) as f32 / (n - 1) as f32;
                    // closer and closer together, and weaker
                    let hz = 900.0 * (6.5f32).powf(t) * (1.0 + 0.035 * z.sample());
                    (hz, 30.0 + 12.0 * z.sample(), 0.17 + 0.1 * t)
                }
            };
            if hz > sr * 0.45 {
                continue;
            }
            let w = TAU * hz / sr;
            let rad = (-w / (2.0 * q)).exp();
            self.a1[i] = 2.0 * rad * w.cos();
            self.a2[i] = -rad * rad;
            // as loud at its peak whatever its width
            let g = level * (1.0 - rad * rad) * 0.5;
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            let (a, b) = if i < 3 { (1.0, 1.0) } else { (1.0 + 0.5 * z.sample(), 1.0 + 0.5 * z.sample()) };
            let flip = if i > 8 && z.sample() > 0.4 { -1.0 } else { 1.0 };
            self.gl[i] = g * sign * a;
            self.gr[i] = g * sign * b * flip;
        }
        let top = if kind == 2 { 5200.0 } else { 9500.0 };
        self.air[0].low_pass_q(top, 0.6, sr);
        self.air[1].high_pass(150.0, sr);
    }

    /// The string `x` and a knock on the wood, as the room hears them:
    /// `deep` near the sound hole.
    fn next(&mut self, x: f32, knock: f32, deep: f32) -> (f32, f32) {
        let (mut l, mut r) = (0.0, 0.0);
        let input = x + knock;
        for i in 0..MODES {
            let y = input + self.a1[i] * self.y1[i] + self.a2[i] * self.y2[i];
            self.y2[i] = self.y1[i];
            self.y1[i] = y;
        }
        for i in 0..MODES {
            // (what it does to a click starts at 0: y now less y two ago)
            let y = self.y1[i] - self.y2[i];
            l += y * self.gl[i];
            r += y * self.gr[i];
        }
        let air = self.air[0].process(x + 0.4 * knock);
        let air = self.air[1].process(air);
        let (wood, air) = (0.8 + 0.6 * deep, air * (0.42 - 0.2 * deep));
        (l * wood + air, r * wood + air)
    }
}

/// What string `i` has, between what the lowest and the highest have.
fn across((low, high): (f32, f32), i: usize) -> f32 {
    low * (high / low).powf(i as f32 / (STRINGS - 1) as f32)
}

/// What a string loses each time a wave runs along it: a little of
/// everything, and more of the highs.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Loss {
    gain: f32,
    /// How much of the highs goes, and where they start.
    high: f32,
    c: f32,
}

impl Loss {
    /// Goes a share `k` of the way to `to`.
    fn near(&mut self, to: &Loss, k: f32) {
        self.gain += k * (to.gain - self.gain);
        self.high += k * (to.high - self.high);
        self.c += k * (to.c - self.c);
    }

    /// For a string at `hz` whose fundamental falls by 60 dB in the first of
    /// `secs`, its partials at 1 kHz in the second and at 4 kHz in the third.
    fn new(hz: f32, secs: [f32; 3], sr: f32) -> Loss {
        let rate = |t: f32| 1.0 / t.max(0.01);
        let all = rate(secs[0]);
        let (r1, r4) = ((rate(secs[1]) - all).max(0.02), (rate(secs[2]) - all).max(0.05));
        // a low shelf's loss grows as f² / (f² + k): k from how they compare
        let times = (r4 / r1).clamp(1.3, 14.0);
        let mut k = 16.0 * (times - 1.0) / (16.0 - times);
        let left = 10f32.powf(-3.0 * r1 / hz);
        let mut high = (1.0 - left) * (1.0 + k);
        if high > 0.9 {
            // it takes all of them, from as low as it has to
            high = 1.0;
            k = (left * left / (1.0 - left * left)).clamp(0.002, 60.0);
        }
        Loss {
            gain: 10f32.powf(-3.0 * all / hz).min(0.999_99),
            high,
            c: 1.0 - (-TAU * (1000.0 * k.sqrt()).min(sr * 0.3) / sr).exp(),
        }
    }

    /// Samples it holds back a sine of `hz`.
    fn lag(&self, hz: f32, sr: f32) -> f32 {
        // 1 - m + m c / (1 - a z)
        let w = TAU * hz / sr;
        let a = 1.0 - self.c;
        let (re, im) = (1.0 - a * w.cos(), a * w.sin());
        let d = re * re + im * im;
        let (re, im) = (1.0 - self.high + self.high * self.c * re / d, -self.high * self.c * im / d);
        -im.atan2(re) / w
    }
}

/// The all-pass coefficient that makes a string at `hz` as stiff as `b`
/// says: partial h sits at h √(1 + b h²).
fn stiffness(b: f32, hz: f32, sr: f32) -> f32 {
    let h = 14.0f32;
    let period = sr / hz;
    let want = period * (1.0 - 1.0 / (1.0 + b * h * h).sqrt());
    let w = TAU * hz / sr;
    if w * h > 2.6 {
        return 0.0;
    }
    // (the more of it, the more the lows lag behind the highs)
    let (mut lo, mut hi) = (-0.93f32, 0.0f32);
    for _ in 0..9 {
        let a = 0.5 * (lo + hi);
        if 2.0 * (pass_lag(a, w) - pass_lag(a, w * h)) > want {
            lo = a;
        } else {
            hi = a;
        }
    }
    0.5 * (lo + hi)
}

/// Samples an all-pass holds back a sine of `w`.
fn pass_lag(a: f32, w: f32) -> f32 {
    2.0 * ((1.0 - a) / (1.0 + a) * (w * 0.5).tan()).atan() / w
}

/// Six points that read a delay line between two samples: where the first
/// whole one is, and how much of each.
fn lagrange(delay: f32) -> (usize, [f32; 6]) {
    let whole = delay.floor();
    // points at -2, -1, 0, 1, 2, 3 samples further back
    let t = delay - whole;
    let (a, b, c, d, e, f) = (t + 2.0, t + 1.0, t, t - 1.0, t - 2.0, t - 3.0);
    let taps = [
        -b * c * d * e * f / 120.0,
        a * c * d * e * f / 24.0,
        -a * b * d * e * f / 12.0,
        a * b * c * e * f / 12.0,
        -a * b * c * d * f / 24.0,
        a * b * c * d * e / 120.0,
    ];
    (whole as usize, taps)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn even(kind: usize) -> Params {
        Params { kind, human: 0.0, noise: 0.0, vibrato: 0.0, ..Params::default() }
    }

    fn run(g: &mut Guitar, p: &Params, n: usize) -> Vec<f32> {
        (0..n).map(|_| g.next(p, SR)).map(|(l, r)| (l + r) * 0.5).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// How strong `hz` is in `x`.
    fn at(x: &[f32], hz: f32) -> f32 {
        let (mut c, mut s) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = 0.5 - 0.5 * (TAU * i as f32 / x.len() as f32).cos();
            let (sin, cos) = (f64::from(hz) * i as f64 / f64::from(SR) * core::f64::consts::TAU).sin_cos();
            c += v * w * cos as f32;
            s += v * w * sin as f32;
        }
        c.hypot(s) / x.len() as f32
    }

    /// The pitch `x` is at, near MIDI note `near`, to two cents.
    fn pitch(x: &[f32], near: f32) -> f32 {
        let all = (-35..=35).map(|c| near + c as f32 * 0.02);
        all.max_by(|a, b| at(x, midi_hz(*a)).total_cmp(&at(x, midi_hz(*b)))).unwrap()
    }

    #[test]
    fn every_instrument_is_in_tune() {
        for (kind, name) in TYPES.iter().enumerate() {
            for note in if kind == 3 { [28.0, 38.0, 55.0] } else { [40.0, 57.0, 76.0] } {
                let (mut g, p) = (Guitar::new(STRINGS), even(kind));
                g.note(note, 0.7, 96_000, (1.0, 1.0), &p, SR);
                // (the first half second is a little sharp, as it should be)
                let x = run(&mut g, &p, 72_000);
                let got = pitch(&x[40_000..], note);
                assert!((got - note).abs() < 0.05, "{} {note}: {got}", name);
                let level = x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!((0.02..1.2).contains(&level), "{} {note}: {level}", name);
            }
        }
    }

    #[test]
    fn a_melody_stays_on_its_string_and_a_chord_does_not() {
        for (legato, _) in LEGATOS.iter().enumerate() {
            let p = Params { lead: true, legato, glide: 0.05, ..even(0) };
            let mut g = Guitar::new(STRINGS);
            let a = g.note(64.0, 0.8, 48_000, (1.0, 1.0), &p, SR);
            run(&mut g, &p, 9600);
            let b = g.note(67.0, 0.8, 48_000, (1.0, 1.0), &p, SR);
            assert_eq!(a, b);
            let x = run(&mut g, &p, 40_000);
            assert!((pitch(&x[20_000..], 67.0) - 67.0).abs() < 0.06);
            assert_eq!(g.strings.iter().filter(|s| s.on).count(), 1);
        }
        // notes that start together are a chord, in a melody too
        for lead in [false, true] {
            let p = Params { lead, ..even(0) };
            let mut g = Guitar::new(STRINGS);
            let on: Vec<usize> =
                [40.0, 47.0, 52.0, 55.0, 59.0, 64.0].map(|n| g.note(n, 0.8, 9600, (1.0, 1.0), &p, SR)).into();
            assert_eq!(on, [0, 1, 2, 3, 4, 5]);
        }
    }

    #[test]
    fn a_strum_runs_across_the_strings() {
        let mut g = Guitar::new(STRINGS);
        let p = Params { strum: 0.02, ..even(1) };
        for n in [40.0, 47.0, 52.0] {
            g.note(n, 0.8, 48_000, (1.0, 1.0), &p, SR);
        }
        g.next(&p, SR);
        let waits: Vec<i32> = g.strings[..3].iter().map(|s| s.pluck.wait).collect();
        assert!(waits[0] <= 0 && waits[1] > 900 && waits[2] > waits[1] + 800, "{waits:?}");
    }

    #[test]
    fn a_palm_and_a_lifted_finger_stop_the_string() {
        let ring = |mute: f32, held: i64| {
            let (mut g, p) = (Guitar::new(STRINGS), Params { mute, ..even(0) });
            g.note(40.0, 0.8, held, (1.0, 1.0), &p, SR);
            let x = run(&mut g, &p, 48_000);
            rms(&x[24_000..28_800]) / rms(&x[..4800])
        };
        let (open, palm, lifted) = (ring(0.0, 96_000), ring(0.9, 96_000), ring(0.0, 9600));
        assert!(open > 0.1 && palm < open * 0.1 && lifted < open * 0.1, "{open} {palm} {lifted}");
        let (mut g, p) = (Guitar::new(STRINGS), even(0));
        g.note(40.0, 0.8, 4800, (1.0, 1.0), &p, SR);
        run(&mut g, &p, 48_000);
        assert!(!g.sounding());
    }

    #[test]
    fn harder_is_louder_and_brighter() {
        let hit = |vel: f32| {
            let (mut g, p) = (Guitar::new(STRINGS), even(1));
            g.note(45.0, vel, 48_000, (1.0, 1.0), &p, SR);
            let x = run(&mut g, &p, 9600);
            let high: f32 = x.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>();
            (rms(&x), high.sqrt() / rms(&x))
        };
        let (soft, hard) = (hit(0.3), hit(1.0));
        assert!(hard.0 > soft.0 * 1.8 && hard.1 > soft.1 * 1.15, "{soft:?} {hard:?}");
    }

    #[test]
    fn nothing_makes_it_blow_up() {
        let mut z = Noise::new(5);
        for sr in [22_050.0, 44_100.0, 192_000.0] {
            let mut g = Guitar::new(STRINGS);
            let mut p = Params::default();
            for k in 0..60 {
                let mut u = || z.sample() * 0.5 + 0.5;
                p = Params {
                    kind: (u() * 4.0) as usize,
                    lead: u() > 0.5,
                    legato: (u() * 3.0) as usize,
                    glide: 0.01 + 0.3 * u(),
                    pickup: u(),
                    pos: 0.03 + 0.47 * u(),
                    pick: u(),
                    ring: 0.1 + 2.9 * u(),
                    mute: u() * u(),
                    vibrato: 100.0 * u(),
                    human: 1.0,
                    noise: 1.0,
                    tune: 48.0 * u() - 24.0,
                    ..p
                };
                let i = g.note((127.0 * u()).round(), u(), (sr * u()) as i64, (1.0, 1.0), &p, sr);
                g.touch(i, [24.0 * u() - 12.0, u(), u()]);
                for _ in 0..1500 {
                    let (l, r) = g.next(&p, sr);
                    assert!(l.abs() < 8.0 && r.abs() < 8.0, "{k} at {sr}: {l} {r} {p:?}");
                }
            }
            g.release(None);
            for _ in 0..(4.0 * sr) as usize {
                g.next(&p, sr);
            }
            assert!(!g.sounding());
        }
    }

    /// A strum over strings that still ring stops them without a click.
    #[test]
    fn a_pick_lands_softly_on_a_ringing_string() {
        let p = even(1);
        let highs = |again: bool| {
            let mut g = Guitar::new(STRINGS);
            let chord = [43.0, 47.0, 50.0, 55.0, 59.0, 67.0];
            for n in chord {
                g.note(n, 0.85, 200_000, (1.0, 1.0), &p, SR);
            }
            for _ in 0..48_000 {
                g.next(&p, SR);
            }
            if again {
                // as good as silent: only what it does to the strings is left
                for n in chord {
                    g.note(n, 0.0005, 200_000, (1.0, 1.0), &p, SR);
                }
            }
            let mut f = [Biquad::default(); 2];
            f.iter_mut().for_each(|f| f.high_pass(6000.0, SR));
            let y = (0..4800).map(|_| f.iter_mut().fold(g.next(&p, SR).0, |x, f| f.process(x)));
            (y.skip(200).map(|y| y * y).sum::<f32>() / 4600.0).sqrt()
        };
        assert!(highs(true) < 5e-5, "{} {}", highs(true), highs(false));
    }
}
