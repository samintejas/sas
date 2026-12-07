//! Quantize for the piano roll: pull note starts (and optionally ends) to a
//! grid, straight or triplet, by a strength, with swing on the off-beats and
//! an optional humanize that loosens timing and velocity afterwards. A pure
//! function over notes, like the other roll edits.

use sat_doc::Note;
use sat_doc::sat_time::{PPQ, Ticks};

use crate::roll_edit::Edited;

/// The grids quantize offers, with their labels.
pub const GRIDS: [(Ticks, &str); 6] = [
    (Ticks(PPQ / 8), "1/32"),
    (Ticks(PPQ / 4), "1/16"),
    (Ticks(PPQ / 2), "1/8"),
    (Ticks(PPQ), "1/4"),
    (Ticks(PPQ / 6), "1/16t"),
    (Ticks(PPQ / 3), "1/8t"),
];

/// Quantize's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Quantize {
    /// Index into [`GRIDS`].
    pub grid: usize,
    /// How far notes move towards the grid, 0–1.
    pub strength: f32,
    /// How late every other grid line falls, 0–1 (1 is a triplet feel);
    /// straight grids only.
    pub swing: f32,
    /// Loosen timing (up to a quarter of the grid) and velocity (up to
    /// ±0.12) after snapping, 0–1.
    pub humanize: f32,
    /// Move note starts.
    pub starts: bool,
    /// Move note ends.
    pub ends: bool,
}

impl Default for Quantize {
    fn default() -> Self {
        Quantize { grid: 1, strength: 1.0, swing: 0.0, humanize: 0.0, starts: true, ends: false }
    }
}

impl Quantize {
    /// The grid step.
    pub fn step(&self) -> Ticks {
        GRIDS[self.grid.min(GRIDS.len() - 1)].0
    }

    /// Whether the grid is a triplet one (swing does not apply).
    pub fn triplet(&self) -> bool {
        (PPQ / self.step().0.max(1)) % 3 == 0
    }

    /// The grid line nearest `t`, swung.
    pub fn target(&self, t: Ticks) -> Ticks {
        let s = self.step().0.max(1);
        let k = (t.0 as f64 / s as f64).round() as i64;
        let swing = if !self.triplet() && k.rem_euclid(2) == 1 {
            (self.swing.clamp(0.0, 1.0) as f64 * s as f64 / 3.0).round() as i64
        } else {
            0
        };
        Ticks(k * s + swing)
    }
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// −1–1 from a seed, a note and a salt.
fn bipolar(seed: u64, i: usize, salt: u64) -> f64 {
    let h = mix(seed ^ mix(i as u64 ^ (salt << 32)));
    (h >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}

/// Quantizes the selected notes (every note when none is selected) inside a
/// clip of `len`. Notes stay inside the clip and at least a 64th long; ones
/// that land on the same start and pitch merge.
pub fn apply(notes: &[Note], selected: &[usize], q: &Quantize, seed: u64, len: Ticks) -> Edited {
    let tg = crate::randomize::targets(notes, selected);
    let k = q.strength.clamp(0.0, 1.0) as f64;
    let step = q.step().0;
    let last = (len.0 - 1).max(0);
    let min = (PPQ / 16).min(step);
    let edited: Vec<(Note, bool)> = notes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let s = selected.contains(&i);
            if !tg.contains(&i) {
                return (*n, s);
            }
            let mut m = *n;
            let end0 = n.start.0 + n.len.0;
            if q.starts {
                let t = q.target(n.start).0;
                m.start = Ticks(n.start.0 + ((t - n.start.0) as f64 * k).round() as i64);
            }
            let mut end = if q.starts && !q.ends { m.start.0 + n.len.0 } else { end0 };
            if q.ends {
                let t = q.target(Ticks(end0)).0;
                end = end0 + ((t - end0) as f64 * k).round() as i64;
            }
            if q.humanize > 0.0 {
                let h = q.humanize.clamp(0.0, 1.0) as f64;
                let dt = (bipolar(seed, i, 1) * h * step as f64 / 4.0).round() as i64;
                m.start = Ticks(m.start.0 + dt);
                end += dt;
                m.velocity = (m.velocity as f64 + bipolar(seed, i, 2) * h * 0.12).clamp(1.0 / 127.0, 1.0) as f32;
            }
            m.start = Ticks(m.start.0.clamp(0, last));
            m.len = Ticks((end - m.start.0).max(min).min(len.0 - m.start.0).max(1));
            (m, s)
        })
        .collect();
    normalize(edited)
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

    const BAR: Ticks = Ticks(3840);

    fn n(start: i64, len: i64, pitch: u8) -> Note {
        Note { start: Ticks(start), len: Ticks(len), pitch, velocity: 0.8, chance: 1.0, expr: sat_doc::Expr::NONE }
    }

    #[test]
    fn full_strength_snaps_and_half_strength_goes_halfway() {
        let notes = [n(250, 200, 60), n(700, 200, 62)];
        let q = Quantize::default();
        let e = apply(&notes, &[], &q, 1, BAR);
        assert_eq!(e.notes.iter().map(|n| n.start.0).collect::<Vec<_>>(), vec![240, 720]);
        assert_eq!(e.notes[0].len.0, 200, "lengths kept when only starts move");
        let e = apply(&notes, &[], &Quantize { strength: 0.5, ..q }, 1, BAR);
        assert_eq!(e.notes.iter().map(|n| n.start.0).collect::<Vec<_>>(), vec![245, 710]);
    }

    #[test]
    fn swing_delays_the_off_beats_and_triplets_ignore_it() {
        let notes = [n(0, 100, 60), n(240, 100, 60), n(480, 100, 60), n(720, 100, 60)];
        let q = Quantize { swing: 1.0, ..Quantize::default() };
        let e = apply(&notes, &[], &q, 1, BAR);
        assert_eq!(e.notes.iter().map(|n| n.start.0).collect::<Vec<_>>(), vec![0, 320, 480, 800]);
        let t = Quantize { grid: 4, swing: 1.0, ..Quantize::default() };
        assert!(t.triplet());
        let e = apply(&[n(170, 50, 60)], &[], &t, 1, BAR);
        assert_eq!(e.notes[0].start.0, 160);
    }

    #[test]
    fn ends_snap_and_notes_stay_inside_the_clip() {
        let q = Quantize { starts: true, ends: true, ..Quantize::default() };
        let e = apply(&[n(250, 330, 60), n(3800, 30, 61)], &[], &q, 1, BAR);
        assert_eq!((e.notes[0].start.0, e.notes[0].len.0), (240, 240));
        let last = e.notes[1];
        assert!(last.start.0 + last.len.0 <= BAR.0 && last.len.0 >= 1);
    }

    #[test]
    fn humanize_loosens_within_bounds_and_only_the_selection_moves() {
        let notes: Vec<Note> = (0..8).map(|i| n(i * 480, 200, 60)).collect();
        let q = Quantize { humanize: 1.0, ..Quantize::default() };
        let e = apply(&notes, &[], &q, 9, BAR);
        let moved = e.notes.iter().zip(&notes).filter(|(a, b)| a.start != b.start || a.velocity != b.velocity).count();
        assert!(moved >= 6);
        for (a, b) in e.notes.iter().zip(&notes) {
            assert!((a.start.0 - b.start.0).abs() <= 60);
            assert!((a.velocity - b.velocity).abs() <= 0.12 + 1e-6);
        }
        let e = apply(&[n(250, 100, 60), n(700, 100, 62)], &[1], &Quantize::default(), 1, BAR);
        assert_eq!(e.notes[0].start.0, 250);
        assert_eq!(e.notes[1].start.0, 720);
        assert_eq!(e.selected, vec![1]);
    }
}
