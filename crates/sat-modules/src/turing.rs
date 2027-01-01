//! The turing generator: a looping shift register of random bits. Each step
//! the register turns by one and, with probability `change`, the bit coming
//! round is flipped, so at 0 the phrase repeats every `steps` steps and at 1
//! it repeats every `2 × steps`; in between it slowly mutates. The low eight
//! bits pick a pitch from a scale over `range` semitones above `low`, and
//! (scrambled) decide whether the step plays, `dens` of the time.
//!
//! The phrase a clip starts with comes from its seed. Each time round a
//! looping clip the register goes on from what it has become, so the phrase
//! keeps drifting; which bits flip is another roll of the dice every time the
//! song is played (see [`sat_doc::Performance`]). With `reseed` on, each time
//! round plays a fresh phrase.

use sat_doc::sat_time::Ticks;
use sat_doc::{Document, Module, Note};
use sat_dsp::scale;

use crate::spec::{ParamSpec, RATE_LABELS, Unit, p, rate_ticks};

const OFF_ON: [&str; 2] = ["off", "on"];

/// The turing's parameters, in knob order.
pub const PARAMS: [ParamSpec; 12] = [
    p("steps", "steps", 2.0, 32.0, 8.0, Unit::Int),
    p("change", "change", 0.0, 1.0, 0.1, Unit::Percent),
    p("low", "low", 0.0, 120.0, 48.0, Unit::Note),
    p("range", "range", 1.0, 48.0, 12.0, Unit::Int),
    p("key", "scale of", 0.0, crate::shared::WHOSE_MAX, 0.0, Unit::Choice(crate::shared::WHOSE)),
    p("root", "root", 0.0, 11.0, 0.0, Unit::Choice(scale::ROOTS)),
    p("scale", "scale", 0.0, 13.0, 11.0, Unit::Choice(scale::NAMES)),
    p("dens", "dens", 0.0, 1.0, 0.75, Unit::Percent),
    p("rate", "rate", 0.0, 3.0, 1.0, Unit::Choice(&RATE_LABELS)),
    p("gate", "gate", 0.05, 1.0, 0.5, Unit::Percent),
    p("vel", "vel", 0.0, 1.0, 0.7, Unit::Percent),
    p("reseed", "reseed", 0.0, 1.0, 0.0, Unit::Choice(&OFF_ON)),
];

/// The spec for a parameter key.
pub fn spec(key: &str) -> Option<&'static ParamSpec> {
    PARAMS.iter().find(|p| p.key == key)
}

/// A turing's parameters, read from its module with defaults filled in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Register length in steps.
    pub steps: usize,
    /// Chance of flipping the bit that comes round, per step.
    pub change: f32,
    /// Lowest pitch.
    pub low: u8,
    /// Semitones above `low` the pitches spread over.
    pub range: u8,
    /// Pitch class of the scale's root.
    pub root: u8,
    /// Index into [`scale::NAMES`].
    pub scale: usize,
    /// Share of steps that play.
    pub density: f32,
    /// Step length.
    pub rate: Ticks,
    /// Note length as a fraction of a step.
    pub gate: f32,
    /// Velocity.
    pub vel: f32,
    /// A fresh phrase each time round a looping clip.
    pub reseed: bool,
}

/// One step of a phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// The pitch the register gives this step (whether it plays or not).
    pub pitch: u8,
    /// Does it play?
    pub on: bool,
}

/// The shift register, between two steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Register {
    rng: u64,
    bits: u32,
}

/// What a phrase drifts by the `cycle`th time round: its dice, and the
/// rounds it has drifted. After so many (the way there is walked each time)
/// it starts from the phrase again, and drifts another way.
pub(crate) fn drift(dice: u64, cycle: u64) -> (u64, u64) {
    const ROUNDS: u64 = 256;
    let far = match cycle / ROUNDS {
        0 => 0,
        far => mix(far),
    };
    (dice ^ far, cycle % ROUNDS)
}

/// splitmix64: the generator's random numbers.
pub(crate) fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

impl Params {
    /// The parameters of a turing in `doc`: in the scale it picked, macros
    /// applied.
    pub fn in_doc(doc: &Document, m: &Module) -> Params {
        Params::of(&crate::macros::resolved(doc, m))
    }

    /// Reads the parameters of `m` as they are.
    pub fn of(m: &Module) -> Params {
        let get = |k: &str| {
            let s = spec(k).expect("known parameter");
            s.clamp(m.params.get(k).copied().unwrap_or(s.default))
        };
        Params {
            steps: get("steps") as usize,
            change: get("change"),
            low: get("low") as u8,
            range: get("range") as u8,
            root: get("root") as u8,
            scale: get("scale") as usize,
            density: get("dens"),
            rate: Ticks(rate_ticks(get("rate"))),
            gate: get("gate"),
            vel: get("vel"),
            reseed: get("reseed") >= 0.5,
        }
    }

    /// Note length.
    pub fn note_len(&self) -> Ticks {
        Ticks(((self.rate.0 as f32 * self.gate).round() as i64).max(1))
    }

    /// The pitches the register can pick, low to high.
    pub fn pitches(&self) -> Vec<u8> {
        let v: Vec<u8> = self.in_scale().collect();
        if v.is_empty() { vec![self.nearest()] } else { v }
    }

    fn in_scale(&self) -> impl Iterator<Item = u8> {
        let (low, root, scale) = (self.low as i32, self.root as i32, self.scale);
        (low..=low + self.range as i32).filter(move |p| scale::contains(*p, root, scale)).map(|p| p.min(127) as u8)
    }

    /// The note of the scale nearest the lowest pitch.
    fn nearest(&self) -> u8 {
        scale::quantize(self.low as f32, self.root as i32, self.scale).clamp(0.0, 127.0) as u8
    }

    /// `n` steps of the phrase that `seed` starts.
    pub fn sequence(&self, n: usize, seed: u64) -> Vec<Step> {
        self.drifted(n, seed, seed, 0)
    }

    /// The `n` steps the phrase that `seed` starts plays after coming round
    /// `rounds` times, with the flips drawn from `dice`. The register goes
    /// back to its first place each time round, so what did not flip stays
    /// where it was.
    pub fn drifted(&self, n: usize, seed: u64, dice: u64, rounds: u64) -> Vec<Step> {
        let mut reg = self.round(n, seed, dice, rounds);
        (0..n)
            .map(|_| {
                let s = self.read(&reg);
                self.turn(&mut reg);
                s
            })
            .collect()
    }

    /// The register at the start of a round of `n` steps, `rounds` after the
    /// phrase began (see [`Params::drifted`]).
    pub(crate) fn round(&self, n: usize, seed: u64, dice: u64, rounds: u64) -> Register {
        let mut reg = Register { rng: mix(dice), bits: mix(seed) as u32 };
        if self.change > 0.0 {
            for _ in 0..rounds {
                (0..n).for_each(|_| self.turn(&mut reg));
                self.home(n, &mut reg);
            }
        }
        reg
    }

    /// Turns the register back to where a round of `n` steps began.
    pub(crate) fn home(&self, n: usize, r: &mut Register) {
        let len = self.steps.clamp(2, 32);
        let by = n % len;
        let low = r.bits & self.mask();
        let back = (low >> by) | low.checked_shl((len - by) as u32).unwrap_or(0);
        r.bits = (r.bits & !self.mask()) | (back & self.mask());
    }

    /// The bits that go round: those above stay as they are, for when there
    /// are more steps.
    fn mask(&self) -> u32 {
        let len = self.steps.clamp(2, 32);
        if len == 32 { u32::MAX } else { (1u32 << len) - 1 }
    }

    /// The step the register gives.
    pub(crate) fn read(&self, r: &Register) -> Step {
        // the low eight bits, wrapping round a short register
        let len = self.steps.clamp(2, 32);
        let v = (0..8).fold(0u32, |v, j| v | (((r.bits >> (j % len)) & 1) << j));
        let n = self.in_scale().count();
        // a narrow range can miss the scale: then the nearest note of it
        let pitch = self.in_scale().nth((v as usize * n) >> 8).unwrap_or_else(|| self.nearest());
        // a scrambled copy decides the gate, so it does not follow pitch
        let dens = (self.density.clamp(0.0, 1.0) * 256.0).round() as u32;
        Step { pitch, on: (v.wrapping_mul(167).wrapping_add(91) & 0xff) < dens }
    }

    /// Turns the register, maybe flipping the bit that comes round.
    pub(crate) fn turn(&self, r: &mut Register) {
        let top = (r.bits >> (self.steps.clamp(2, 32) - 1)) & 1;
        r.rng = mix(r.rng);
        let flip = ((r.rng >> 40) as f32 / (1u64 << 24) as f32) < self.change;
        let low = ((r.bits << 1) | (top ^ flip as u32)) & self.mask();
        r.bits = (r.bits & !self.mask()) | low;
    }

    /// The notes for a clip of length `len` from `seed`.
    pub fn generate(&self, len: Ticks, seed: u64) -> Vec<Note> {
        self.notes(len, |n| self.sequence(n, seed))
    }

    /// The notes of the steps `steps` gives (asked for as many as a clip
    /// of length `len` has).
    pub fn notes(&self, len: Ticks, steps: impl FnOnce(usize) -> Vec<Step>) -> Vec<Note> {
        if self.rate.0 <= 0 || len.0 <= 0 {
            return Vec::new();
        }
        let n = ((len.0 + self.rate.0 - 1) / self.rate.0) as usize;
        let nl = self.note_len();
        steps(n)
            .into_iter()
            .enumerate()
            .filter(|(_, s)| s.on)
            .map(|(i, s)| {
                let start = i as i64 * self.rate.0;
                Note {
                    start: Ticks(start),
                    len: Ticks(nl.0.min(len.0 - start).max(1)),
                    pitch: s.pitch,
                    velocity: self.vel,
                    chance: 1.0,
                    expr: sat_doc::Expr::NONE,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::euclid::RATES;

    fn params() -> Params {
        Params {
            steps: 8,
            change: 0.0,
            low: 48,
            range: 12,
            root: 0,
            scale: 11,
            density: 1.0,
            rate: RATES[1],
            gate: 0.5,
            vel: 0.7,
            reseed: false,
        }
    }

    #[test]
    fn a_locked_register_repeats_every_length() {
        let p = params();
        let s = p.sequence(32, 7);
        assert_eq!(s[..8], s[8..16]);
        assert_eq!(s[..8], s[24..32]);
        // the same seed gives the same phrase, another seed another one
        assert_eq!(s, p.sequence(32, 7));
        assert_ne!(s, p.sequence(32, 8));
    }

    #[test]
    fn full_change_inverts_each_time_round() {
        let p = Params { change: 1.0, ..params() };
        let s = p.sequence(32, 3);
        assert_ne!(s[..8], s[8..16]);
        assert_eq!(s[..8], s[16..24]);
    }

    #[test]
    fn some_change_mutates_slowly() {
        let p = Params { change: 0.1, steps: 16, ..params() };
        let s = p.sequence(16 * 20, 11);
        let same = (16..s.len()).filter(|&i| s[i] == s[i - 16]).count() as f32 / (s.len() - 16) as f32;
        assert!(same > 0.3 && same < 0.9, "{same}");
    }

    #[test]
    fn a_phrase_drifts_on_each_time_round() {
        // five steps against sixteen: the register must not slip
        let locked = Params { steps: 5, ..params() };
        assert_eq!(locked.drifted(16, 3, 9, 7), locked.sequence(16, 3));
        let p = Params { change: 0.05, steps: 16, ..params() };
        let rounds: Vec<_> = (0..40).map(|k| p.drifted(16, 3, 9, k)).collect();
        assert_eq!(rounds[0], p.sequence(16, 3), "starts with the phrase");
        let moved = rounds.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((10..39).contains(&moved), "{moved}");
        // never far from the round before, in the end far from the start
        let same = |a: &[Step], b: &[Step]| a.iter().zip(b).filter(|(x, y)| x == y).count();
        let near: usize = rounds.windows(2).map(|w| same(&w[0], &w[1])).sum::<usize>() / 39;
        assert!(near >= 8 && same(&rounds[0], &rounds[39]) < near, "{near}");
        // other dice, another way to go
        assert_ne!(p.drifted(16, 3, 10, 20), rounds[20]);
    }

    #[test]
    fn pitches_stay_in_the_scale_and_range() {
        let p = Params { scale: 1, low: 60, range: 24, ..params() };
        assert_eq!(p.pitches().first(), Some(&60));
        assert_eq!(p.pitches().last(), Some(&84));
        let major = [0, 2, 4, 5, 7, 9, 11];
        for s in p.sequence(200, 5) {
            assert!((60..=84).contains(&s.pitch) && major.contains(&((s.pitch - 60) % 12)));
        }
        // the register reaches across the range
        let seen: std::collections::BTreeSet<u8> = (0..20).flat_map(|k| p.sequence(16, k)).map(|s| s.pitch).collect();
        assert!(seen.len() >= 10, "{seen:?}");
    }

    #[test]
    fn density_sets_how_many_steps_play() {
        let count = |d: f32| {
            (0..10).map(|k| Params { density: d, ..params() }.generate(Ticks(960 * 16), k).len()).sum::<usize>()
        };
        assert_eq!(count(0.0), 0);
        assert_eq!(count(1.0), 640);
        let half = count(0.5);
        assert!((200..440).contains(&half), "{half}");
    }

    #[test]
    fn notes_sit_on_the_steps_and_stop_at_the_clip_end() {
        let p = params();
        let notes = p.generate(Ticks(240 * 5 + 60), 1);
        assert_eq!(notes.len(), 6);
        assert!(notes.iter().enumerate().all(|(i, n)| n.start.0 == i as i64 * 240));
        assert_eq!(notes[5].len, Ticks(60));
        assert!(notes[..5].iter().all(|n| n.len == Ticks(120) && n.velocity == 0.7));
    }
}
