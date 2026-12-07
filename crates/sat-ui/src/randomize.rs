//! Randomness in the piano roll, two ways:
//!
//! - every play: each note carries a range around its velocity, pan and
//!   gain, and the engine picks a value in it each time the note plays (and
//!   chance decides whether it plays at all);
//! - now: one transform that scatters velocity, chance, timing, length,
//!   pitch, pan and gain once, each by its own amount.
//!
//! Both work on the selected notes, or all of them when none is selected.
//!
//! Every note draws its own numbers from the seed, its index and the value
//! being randomized, so raising one amount never changes how another value
//! falls, and the same seed always gives the same result.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Expr, Key, Note};

use crate::roll_edit::Edited;

/// A value randomize can scatter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Param {
    /// Note velocity: up or down by up to the amount.
    Velocity,
    /// Note chance: lowered by up to the amount.
    Chance,
    /// Note start: early or late by up to one grid step at full amount.
    Timing,
    /// Note length: shorter or longer by up to half at full amount.
    Length,
    /// Note pitch: up or down by up to an octave at full amount (seven
    /// degrees of the key when the roll keeps notes in key).
    Pitch,
    /// Note gain: up or down by up to 12 dB at full amount.
    Gain,
    /// Note pan: left or right by up to the whole width at full amount.
    Pan,
}

impl Param {
    /// Every value, in the order the panel lists them.
    pub const ALL: [Param; 7] =
        [Param::Velocity, Param::Chance, Param::Timing, Param::Length, Param::Pitch, Param::Gain, Param::Pan];

    /// Its position in [`Param::ALL`].
    pub fn index(self) -> usize {
        Param::ALL.iter().position(|p| *p == self).unwrap()
    }

    /// Its label in the panel.
    pub fn label(self) -> &'static str {
        match self {
            Param::Velocity => "velocity",
            Param::Chance => "chance",
            Param::Timing => "timing",
            Param::Length => "length",
            Param::Pitch => "pitch",
            Param::Gain => "gain",
            Param::Pan => "pan",
        }
    }
}

/// Which way the randomize page works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RandomMode {
    /// Ranges on the notes, rolled by the engine every time a note plays.
    #[default]
    EveryPlay,
    /// Scatter the notes once, now.
    Now,
}

impl RandomMode {
    /// Both, in chip order.
    pub const ALL: [RandomMode; 2] = [RandomMode::EveryPlay, RandomMode::Now];

    /// Its chip label.
    pub fn label(self) -> &'static str {
        match self {
            RandomMode::EveryPlay => "every play",
            RandomMode::Now => "now",
        }
    }
}

/// A per-note value with a lane under the notes and a random range (chance
/// has no range: it is itself rolled every play).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteValue {
    /// Velocity, 0–1.
    Velocity,
    /// Pan, −1–1.
    Pan,
    /// Gain in dB.
    Gain,
    /// Chance of playing, 0–1.
    Chance,
}

impl NoteValue {
    /// The rows of the every-play page, in order.
    pub const ROWS: [NoteValue; 4] = [NoteValue::Velocity, NoteValue::Pan, NoteValue::Gain, NoteValue::Chance];

    /// Its label.
    pub fn label(self) -> &'static str {
        match self {
            NoteValue::Velocity => "velocity",
            NoteValue::Pan => "pan",
            NoteValue::Gain => "gain",
            NoteValue::Chance => "chance",
        }
    }

    /// The note's value as a height in its lane, 0–1.
    pub fn pos(self, n: &Note) -> f64 {
        let (lo, hi) = Expr::GAIN_DB;
        match self {
            NoteValue::Velocity => n.velocity as f64,
            NoteValue::Pan => (n.expr.pan as f64 + 1.0) / 2.0,
            NoteValue::Gain => ((n.expr.gain_db - lo) / (hi - lo)) as f64,
            NoteValue::Chance => n.chance as f64,
        }
    }

    /// The height of the note's value at rest (pan centre, 0 dB), where
    /// its stem starts; the bottom for velocity and chance.
    pub fn rest(self) -> f64 {
        let (lo, hi) = Expr::GAIN_DB;
        match self {
            NoteValue::Pan => 0.5,
            NoteValue::Gain => (-lo / (hi - lo)) as f64,
            _ => 0.0,
        }
    }

    /// `n` with its value set from a lane height.
    pub fn with_pos(self, n: Note, pos: f64) -> Note {
        let pos = pos.clamp(0.0, 1.0) as f32;
        let (lo, hi) = Expr::GAIN_DB;
        let mut m = n;
        match self {
            NoteValue::Velocity => m.velocity = pos.max(1.0 / 127.0),
            NoteValue::Pan => m.expr.pan = ((pos * 2.0 - 1.0) * 100.0).round() / 100.0,
            NoteValue::Gain => m.expr.gain_db = ((lo + pos * (hi - lo)) * 10.0).round() / 10.0,
            NoteValue::Chance => m.chance = pos,
        }
        m
    }

    /// The note's range as a half-height in its lane.
    pub fn range_pos(self, n: &Note) -> f64 {
        let (lo, hi) = Expr::GAIN_DB;
        match self {
            NoteValue::Velocity => n.expr.vel_range as f64,
            NoteValue::Pan => n.expr.pan_range as f64 / 2.0,
            NoteValue::Gain => (n.expr.gain_range / (hi - lo)) as f64,
            NoteValue::Chance => 0.0,
        }
    }

    /// `n` with its range set from a half-height in its lane.
    pub fn with_range_pos(self, n: Note, d: f64) -> Note {
        let (lo, hi) = Expr::GAIN_DB;
        let d = d.abs() as f32;
        let mut m = n;
        match self {
            NoteValue::Velocity => m.expr.vel_range = round2(d.min(MAX_VEL_RANGE)),
            NoteValue::Pan => m.expr.pan_range = round2((d * 2.0).min(1.0)),
            NoteValue::Gain => m.expr.gain_range = ((d * (hi - lo)).min(Expr::GAIN_RANGE) * 10.0).round() / 10.0,
            NoteValue::Chance => {}
        }
        m
    }

    /// The every-play slider's position for `n`, 0–1: its range against the
    /// widest (the chance itself, for chance).
    pub fn amount(self, n: &Note) -> f32 {
        match self {
            NoteValue::Velocity => n.expr.vel_range / MAX_VEL_RANGE,
            NoteValue::Pan => n.expr.pan_range,
            NoteValue::Gain => n.expr.gain_range / Expr::GAIN_RANGE,
            NoteValue::Chance => n.chance,
        }
    }

    /// `n` with the every-play slider at `a` (0–1).
    pub fn with_amount(self, n: Note, a: f32) -> Note {
        let a = a.clamp(0.0, 1.0);
        let mut m = n;
        match self {
            NoteValue::Velocity => m.expr.vel_range = round2(a * MAX_VEL_RANGE),
            NoteValue::Pan => m.expr.pan_range = round2(a),
            NoteValue::Gain => m.expr.gain_range = (a * Expr::GAIN_RANGE * 10.0).round() / 10.0,
            NoteValue::Chance => m.chance = round2(a),
        }
        m
    }

    /// How the every-play page reads `n`'s range.
    pub fn fmt_amount(self, n: &Note) -> String {
        match self {
            NoteValue::Velocity if n.expr.vel_range > 0.0 => format!("±{:.0}", n.expr.vel_range * 127.0),
            NoteValue::Pan if n.expr.pan_range > 0.0 => format!("±{:.0}", n.expr.pan_range * 100.0),
            NoteValue::Gain if n.expr.gain_range > 0.0 => format!("±{:.1} dB", n.expr.gain_range),
            NoteValue::Chance => format!("{:.0}%", n.chance * 100.0),
            _ => "off".into(),
        }
    }
}

/// Widest velocity range (± half the scale).
pub const MAX_VEL_RANGE: f32 = 0.5;

fn round2(x: f32) -> f32 {
    (x * 100.0).round() / 100.0
}

/// `notes` with `f` applied to the target notes (the selection, or every
/// note when none is selected); start and pitch must not change.
pub fn map_targets(notes: &[Note], selected: &[usize], f: impl Fn(Note) -> Note) -> crate::roll_edit::Edited {
    let tg = targets(notes, selected);
    let out = notes
        .iter()
        .enumerate()
        .map(|(i, n)| (if tg.contains(&i) { f(*n) } else { *n }, selected.contains(&i)))
        .collect();
    normalize(out)
}

/// The note the every-play page reads its sliders from: the first target.
pub fn shown<'a>(notes: &'a [Note], selected: &[usize]) -> Option<&'a Note> {
    targets(notes, selected).first().and_then(|&i| notes.get(i))
}

/// How much randomize scatters each value (0 leaves it alone, 1 is the
/// most), and the seed of the next roll.
#[derive(Debug, Clone, PartialEq)]
pub struct Randomize {
    /// Amounts, 0–1, in [`Param::ALL`] order.
    pub amounts: [f32; 7],
    /// Seed of the next roll; the app moves it on after every roll.
    pub seed: u64,
}

impl Default for Randomize {
    fn default() -> Self {
        let mut amounts = [0.0; 7];
        amounts[Param::Velocity.index()] = 0.25;
        Randomize { amounts, seed: 0x5a7_0001 }
    }
}

impl Randomize {
    /// The amount for `p`.
    pub fn amount(&self, p: Param) -> f32 {
        self.amounts[p.index()]
    }

    /// Sets the amount for `p`, clamped to 0–1.
    pub fn set(&mut self, p: Param, v: f32) {
        self.amounts[p.index()] = v.clamp(0.0, 1.0);
    }

    /// Whether any amount is above zero.
    pub fn any(&self) -> bool {
        self.amounts.iter().any(|a| *a > 0.0)
    }
}

/// splitmix64, seeded per note and value.
struct Rng(u64);

impl Rng {
    fn new(seed: u64, note: usize, p: Param) -> Rng {
        let mut r = Rng(seed ^ (note as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ ((p.index() as u64 + 1) << 56));
        r.next();
        r
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in 0–1.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in −1–1.
    fn bipolar(&mut self) -> f64 {
        self.unit() * 2.0 - 1.0
    }
}

/// The notes randomize works on: the selection, or every note when nothing
/// is selected.
pub fn targets(notes: &[Note], selected: &[usize]) -> Vec<usize> {
    if selected.is_empty() { (0..notes.len()).collect() } else { selected.to_vec() }
}

/// The shortest note randomize leaves: a 64th.
const MIN_LEN: i64 = PPQ / 16;

/// Scatters the target notes' velocity, chance, pan, gain, timing, length
/// and pitch.
/// `grid` is the timing step at full amount; `key`, when given, keeps
/// pitches in it (moved by degrees). Notes stay inside the clip (`len`) and
/// in 0–127, and a note is never moved onto another one's start and pitch.
pub fn notes(notes: &[Note], selected: &[usize], r: &Randomize, grid: Ticks, key: Option<Key>, len: Ticks) -> Edited {
    let tg = targets(notes, selected);
    let mut out: Vec<(Note, bool)> = notes.iter().enumerate().map(|(i, n)| (*n, selected.contains(&i))).collect();
    // every note's slot is reserved (a note may always stay where it was),
    // and the slots of notes already placed
    let mut taken: std::collections::HashSet<(i64, u8)> = notes.iter().map(|n| (n.start.0, n.pitch)).collect();
    let amt = |p: Param| r.amount(p) as f64;
    let last = (len.0 - 1).max(0);
    for &i in &tg {
        let Some(&orig) = notes.get(i) else { continue };
        let mut n = orig;
        if amt(Param::Velocity) > 0.0 {
            let mut g = Rng::new(r.seed, i, Param::Velocity);
            n.velocity = (n.velocity as f64 + g.bipolar() * amt(Param::Velocity)).clamp(1.0 / 127.0, 1.0) as f32;
        }
        if amt(Param::Chance) > 0.0 {
            let mut g = Rng::new(r.seed, i, Param::Chance);
            n.chance = (n.chance as f64 * (1.0 - g.unit() * amt(Param::Chance))).clamp(0.0, 1.0) as f32;
        }
        if amt(Param::Pan) > 0.0 {
            let mut g = Rng::new(r.seed, i, Param::Pan);
            n.expr.pan = round2((n.expr.pan as f64 + g.bipolar() * amt(Param::Pan)).clamp(-1.0, 1.0) as f32);
        }
        if amt(Param::Gain) > 0.0 {
            let mut g = Rng::new(r.seed, i, Param::Gain);
            let (lo, hi) = Expr::GAIN_DB;
            let db = n.expr.gain_db as f64 + g.bipolar() * amt(Param::Gain) * 12.0;
            n.expr.gain_db = ((db.clamp(lo as f64, hi as f64) * 10.0).round() / 10.0) as f32;
        }
        if amt(Param::Length) > 0.0 {
            let mut g = Rng::new(r.seed, i, Param::Length);
            let k = 1.0 + g.bipolar() * amt(Param::Length) * 0.5;
            n.len = Ticks(((n.len.0 as f64 * k).round() as i64).max(MIN_LEN.min(orig.len.0)));
        }
        // start and pitch move together; a few draws find a free slot
        let (mut tg_rng, mut pg_rng) = (Rng::new(r.seed, i, Param::Timing), Rng::new(r.seed, i, Param::Pitch));
        let mut placed = (orig.start.0, orig.pitch);
        taken.remove(&placed);
        for _ in 0..8 {
            let start = if amt(Param::Timing) > 0.0 {
                (orig.start.0 as f64 + tg_rng.bipolar() * amt(Param::Timing) * grid.0 as f64).round() as i64
            } else {
                orig.start.0
            }
            .clamp(0, last);
            let pitch = if amt(Param::Pitch) > 0.0 {
                match key.filter(|k| k.scale != 0) {
                    Some(k) => {
                        let steps = (pg_rng.bipolar() * amt(Param::Pitch) * 7.0).round() as i32;
                        if steps == 0 { orig.pitch } else { crate::piano_roll::key_step(orig.pitch, steps, k) }
                    }
                    None => {
                        let st = (pg_rng.bipolar() * amt(Param::Pitch) * 12.0).round() as i32;
                        (orig.pitch as i32 + st).clamp(0, 127) as u8
                    }
                }
            } else {
                orig.pitch
            };
            if !taken.contains(&(start, pitch)) {
                placed = (start, pitch);
                break;
            }
        }
        taken.insert(placed);
        n.start = Ticks(placed.0);
        n.pitch = placed.1;
        n.len = Ticks(n.len.0.clamp(1, (len.0 - n.start.0).max(1)));
        out[i].0 = n;
    }
    normalize(out)
}

fn normalize(mut tagged: Vec<(Note, bool)>) -> Edited {
    tagged.sort_by(|(a, sa), (b, sb)| a.start.cmp(&b.start).then(a.pitch.cmp(&b.pitch)).then(sb.cmp(sa)));
    tagged.dedup_by(|b, a| a.0.start == b.0.start && a.0.pitch == b.0.pitch);
    let mut out = Edited::default();
    for (i, (n, s)) in tagged.into_iter().enumerate() {
        out.notes.push(n);
        if s {
            out.selected.push(i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(start16: i64, pitch: u8) -> Note {
        Note {
            start: Ticks::sixteenths(start16),
            len: Ticks::sixteenths(2),
            pitch,
            velocity: 0.5,
            chance: 1.0,
            expr: sat_doc::Expr::NONE,
        }
    }

    const BAR: Ticks = Ticks(3840);

    fn only(p: Param, a: f32, seed: u64) -> Randomize {
        let mut r = Randomize { amounts: [0.0; 7], seed };
        r.set(p, a);
        r
    }

    fn line() -> Vec<Note> {
        (0..8).map(|i| n(i * 2, 60 + i as u8)).collect()
    }

    #[test]
    fn velocity_scatters_within_the_amount_and_leaves_the_rest() {
        let notes = line();
        let e = super::notes(&notes, &[], &only(Param::Velocity, 0.2, 7), Ticks(240), None, BAR);
        assert_eq!(e.notes.len(), 8);
        let mut moved = 0;
        for (a, b) in notes.iter().zip(&e.notes) {
            assert!((a.velocity - b.velocity).abs() <= 0.2 + 1e-6);
            assert_eq!((a.start, a.len, a.pitch, a.chance), (b.start, b.len, b.pitch, b.chance));
            moved += (a.velocity != b.velocity) as usize;
        }
        assert!(moved >= 6, "most notes change");
    }

    #[test]
    fn only_the_selection_changes_and_stays_selected() {
        let notes = line();
        let e = super::notes(&notes, &[2, 5], &only(Param::Velocity, 1.0, 3), Ticks(240), None, BAR);
        assert_eq!(e.selected, vec![2, 5]);
        for i in [0, 1, 3, 4, 6, 7] {
            assert_eq!(e.notes[i], notes[i]);
        }
        assert!(e.notes[2] != notes[2] || e.notes[5] != notes[5]);
    }

    #[test]
    fn the_same_seed_gives_the_same_roll_and_amounts_do_not_interfere() {
        let notes = line();
        let a = super::notes(&notes, &[], &only(Param::Velocity, 0.5, 11), Ticks(240), None, BAR);
        let b = super::notes(&notes, &[], &only(Param::Velocity, 0.5, 11), Ticks(240), None, BAR);
        assert_eq!(a, b);
        let c = super::notes(&notes, &[], &only(Param::Velocity, 0.5, 12), Ticks(240), None, BAR);
        assert_ne!(a, c);
        // adding chance leaves the velocities as they fell
        let mut r = only(Param::Velocity, 0.5, 11);
        r.set(Param::Chance, 0.5);
        let d = super::notes(&notes, &[], &r, Ticks(240), None, BAR);
        let vel = |e: &Edited| e.notes.iter().map(|n| n.velocity).collect::<Vec<_>>();
        assert_eq!(vel(&a), vel(&d));
        assert!(d.notes.iter().all(|n| (0.5..=1.0).contains(&n.chance)));
    }

    #[test]
    fn timing_and_length_stay_inside_the_clip() {
        let notes = vec![n(0, 60), n(15, 62)];
        let mut r = only(Param::Timing, 1.0, 5);
        r.set(Param::Length, 1.0);
        for seed in 0..50 {
            r.seed = seed;
            let e = super::notes(&notes, &[], &r, Ticks(240), None, BAR);
            for m in &e.notes {
                assert!(m.start.0 >= 0 && m.start.0 + m.len.0 <= BAR.0, "{m:?}");
                assert!(m.len.0 >= 1);
            }
            let first = e.notes.iter().find(|m| m.pitch == 60).unwrap();
            assert!(first.start.0 <= 240);
        }
    }

    #[test]
    fn pitch_stays_in_key_and_never_lands_on_another_note() {
        let key = Key { root: 0, scale: 1 }; // c major
        let notes: Vec<Note> = [60, 62, 64, 65, 67].iter().map(|&p| n(0, p)).collect();
        for seed in 0..50 {
            let e = super::notes(&notes, &[], &only(Param::Pitch, 1.0, seed), Ticks(240), Some(key), BAR);
            assert_eq!(e.notes.len(), 5, "a chord keeps all its notes");
            for m in &e.notes {
                assert!(crate::piano_roll::in_key(m.pitch, key), "{}", m.pitch);
                assert!((48..=79).contains(&m.pitch), "within seven degrees");
            }
        }
        // chromatic: within an octave
        let e = super::notes(&[n(0, 60)], &[], &only(Param::Pitch, 0.5, 9), Ticks(240), None, BAR);
        assert!((54..=66).contains(&e.notes[0].pitch));
    }

    #[test]
    fn pan_and_gain_scatter_on_the_notes() {
        let notes = line();
        let mut r = only(Param::Pan, 1.0, 4);
        r.set(Param::Gain, 0.5);
        let e = super::notes(&notes, &[], &r, Ticks(240), None, BAR);
        assert!(e.notes.iter().any(|n| n.expr.pan != 0.0));
        assert!(e.notes.iter().all(|n| n.expr.valid() && n.expr.gain_db.abs() <= 6.0 + 1e-4));
    }

    #[test]
    fn every_play_ranges_round_trip_through_lane_heights_and_sliders() {
        let n0 = n(0, 60);
        for v in [NoteValue::Velocity, NoteValue::Pan, NoteValue::Gain] {
            let m = v.with_pos(n0, 0.7);
            assert!((v.pos(&m) - 0.7).abs() < 0.01, "{v:?}");
            let m = v.with_range_pos(m, 0.1);
            assert!((v.range_pos(&m) - 0.1).abs() < 0.01, "{v:?}");
            let m = v.with_amount(n0, 0.5);
            assert!((v.amount(&m) - 0.5).abs() < 0.01, "{v:?}");
            assert!(m.expr.valid() && m.expr.random());
        }
        // widest ranges stay valid
        let m = NoteValue::Gain
            .with_range_pos(NoteValue::Pan.with_range_pos(NoteValue::Velocity.with_range_pos(n0, 9.0), 9.0), 9.0);
        assert!(m.expr.valid());
        assert_eq!(NoteValue::Chance.with_amount(n0, 0.25).chance, 0.25);
        // sliders change the targets only
        let notes = line();
        let e = map_targets(&notes, &[1], |n| NoteValue::Pan.with_amount(n, 1.0));
        assert_eq!(e.notes[1].expr.pan_range, 1.0);
        assert_eq!(e.notes[0], notes[0]);
        assert_eq!(e.selected, vec![1]);
    }
}
