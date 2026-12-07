//! Randomize for the piano roll: one transform that scatters any per-note
//! value (velocity, chance, timing, length, pitch) and the clip's gain and
//! pan envelopes, each by its own amount, over the selected notes (or all of
//! them when none is selected). Pure functions over notes and breakpoints.
//!
//! Every note draws its own numbers from the seed, its index and the value
//! being randomized, so raising one amount never changes how another value
//! falls, and the same seed always gives the same result.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Breakpoint, Clip, Curve, Document, Key, Note, ParamTarget};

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
    /// The clip's gain envelope: a held level per note start.
    Gain,
    /// The clip's pan envelope: a held position per note start.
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

    /// The clip envelope it writes on `track`, for gain and pan.
    pub fn target(self, track: sat_doc::TrackId) -> Option<ParamTarget> {
        match self {
            Param::Gain => Some(ParamTarget::Gain(track)),
            Param::Pan => Some(ParamTarget::Pan(track)),
            _ => None,
        }
    }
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

/// Scatters the target notes' velocity, chance, timing, length and pitch.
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

/// An envelope with a held, random height at each of `starts` (sorted,
/// distinct): heights scatter around `centre` (0–1) by up to half the lane
/// at full `amount`, and `to_value` turns a height into the envelope's
/// value. Points between the first start and `end` are replaced; the rest
/// stay. `salt` keeps gain and pan from falling the same way.
#[allow(clippy::too_many_arguments)]
pub fn envelope(
    points: &[Breakpoint],
    starts: &[Ticks],
    end: Ticks,
    centre: f64,
    amount: f32,
    seed: u64,
    salt: Param,
    to_value: impl Fn(f64) -> f32,
) -> Vec<Breakpoint> {
    let Some(&first) = starts.first() else { return points.to_vec() };
    let mut v: Vec<Breakpoint> = points.iter().copied().filter(|p| p.tick < first || p.tick >= end).collect();
    for (k, &t) in starts.iter().enumerate() {
        let mut g = Rng::new(seed, k, salt);
        let pos = (centre + g.bipolar() * amount as f64 * 0.5).clamp(0.0, 1.0);
        let at = v.partition_point(|p| p.tick < t);
        let b = Breakpoint { tick: t, value: to_value(pos), curve: Curve::Hold };
        if v.get(at).is_some_and(|p| p.tick == t) {
            v[at] = b;
        } else {
            v.insert(at, b);
        }
    }
    v
}

/// The clip envelopes randomize writes for `clip` from the randomized
/// `notes` and their `selected` targets: one per envelope value whose
/// amount is above zero, centred on the track's own level or pan.
pub fn envelopes(
    doc: &Document,
    clip: &Clip,
    notes: &[Note],
    selected: &[usize],
    r: &Randomize,
) -> Vec<(ParamTarget, Vec<Breakpoint>)> {
    let tg = targets(notes, selected);
    let mut starts: Vec<Ticks> = tg.iter().filter_map(|&i| notes.get(i)).map(|n| n.start).collect();
    starts.sort();
    starts.dedup();
    let end = tg.iter().filter_map(|&i| notes.get(i)).map(|n| n.start + n.len).max().unwrap_or(Ticks::ZERO);
    let end = Ticks(end.0.min(clip.length.0));
    [Param::Gain, Param::Pan]
        .into_iter()
        .filter(|p| r.amount(*p) > 0.0 && !starts.is_empty())
        .filter_map(|p| {
            let target = p.target(clip.track)?;
            let centre = crate::automation::pos_of(doc, &target, doc.base_value(&target).unwrap_or(0.0));
            let now: Vec<Breakpoint> =
                clip.envelopes.get(&target).map_or_else(Vec::new, |v| v.iter().copied().collect());
            let pts = envelope(&now, &starts, end, centre, r.amount(p), r.seed, p, |pos| {
                crate::automation::value_at(doc, &target, pos)
            });
            (pts != now).then_some((target, pts))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(start16: i64, pitch: u8) -> Note {
        Note { start: Ticks::sixteenths(start16), len: Ticks::sixteenths(2), pitch, velocity: 0.5, chance: 1.0 }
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
    fn an_envelope_gets_a_held_point_per_start_and_keeps_points_outside() {
        let bp = |t: i64, v: f32| Breakpoint { tick: Ticks(t), value: v, curve: Curve::Linear };
        let now = vec![bp(0, 0.0), bp(500, 0.3), bp(3000, 0.9)];
        let starts = [Ticks(240), Ticks(480), Ticks(960)];
        let v = envelope(&now, &starts, Ticks(1200), 0.5, 1.0, 1, Param::Pan, |p| p as f32);
        let ticks: Vec<i64> = v.iter().map(|p| p.tick.0).collect();
        assert_eq!(ticks, vec![0, 240, 480, 960, 3000]);
        assert!(v[1..4].iter().all(|p| p.curve == Curve::Hold && (0.0..=1.0).contains(&p.value)));
        assert!(v[1..4].iter().any(|p| (p.value - 0.5).abs() > 0.05), "heights scatter");
        // a small amount keeps heights near the centre
        let v = envelope(&[], &starts, Ticks(1200), 0.5, 0.1, 1, Param::Pan, |p| p as f32);
        assert!(v.iter().all(|p| (p.value - 0.5).abs() <= 0.05 + 1e-6));
    }

    #[test]
    fn clip_envelopes_are_written_for_gain_and_pan_only_when_asked() {
        let demo = crate::demo::demo();
        let doc = &demo.doc;
        let clip = &doc.clips[&demo.selected];
        let (_, notes) = crate::piano_roll::clip_notes(doc, clip.id);
        assert!(!notes.is_empty());
        let r = only(Param::Velocity, 1.0, 1);
        assert!(envelopes(doc, clip, &notes, &[], &r).is_empty());
        let mut r = only(Param::Pan, 0.8, 1);
        r.set(Param::Gain, 0.3);
        let envs = envelopes(doc, clip, &notes, &[0], &r);
        assert_eq!(envs.len(), 2);
        for (t, pts) in &envs {
            assert!(matches!(t, ParamTarget::Gain(_) | ParamTarget::Pan(_)));
            assert!(pts.iter().any(|p| p.tick == notes[0].start && p.curve == Curve::Hold));
            // the document takes the envelope
            let mut h = sat_doc::History::new(doc.clone(), 10);
            h.apply(
                "rand",
                vec![sat_doc::Op::SetClipEnvelope { clip: clip.id, target: t.clone(), points: pts.clone().into() }],
            )
            .unwrap();
        }
    }
}
