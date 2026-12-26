//! How a note moves while it sounds: pitch bend, pressure and slide, from
//! the note's own curves or from the controller playing it (MPE).
//!
//! A voice works its values out every [`MOD_TICK`] samples from its start
//! and glides in between, so they come out the same however a block is cut.

use crate::instrument::MOD_TICK;
use crate::{Automation, NoteEvent};

/// What a voice's touch moves: bend (semitones), pressure (0–1), slide (0–1).
pub const TOUCH_DIMS: usize = 3;
/// Share of the way a value played live goes to its target per tick: about
/// 4 ms to settle, so controller steps do not click.
const FOLLOW: f32 = 0.35;

/// The curves of a note, in samples from the note's start.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TouchCurves {
    /// Names the curves across schedules, so a sounding note keeps
    /// following them after an edit.
    pub key: u64,
    /// One curve per dimension; an empty one is flat at 0.
    pub dims: [Automation; TOUCH_DIMS],
}

/// A voice's bend, pressure and slide.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Touch {
    /// Something moves it (else every value is 0 throughout).
    pub(crate) on: bool,
    /// The curves it follows, counted from 1 (0: none).
    curves: u32,
    /// Where in the curves it is.
    at: i64,
    /// Samples since the voice started, modulo the tick.
    tick: u32,
    /// The voice has not played a sample yet.
    fresh: bool,
    now: [f32; TOUCH_DIMS],
    step: [f32; TOUCH_DIMS],
    /// Live values it is heading for.
    to: [f32; TOUCH_DIMS],
}

impl Touch {
    /// The touch of a voice starting `e`.
    pub(crate) fn start(e: &NoteEvent) -> Touch {
        Touch { on: e.curves != 0, curves: e.curves, at: e.into, fresh: true, ..Touch::default() }
    }

    /// Moves dimension `dim` to `v` (a controller did). A note played from
    /// curves is not moved.
    pub(crate) fn set(&mut self, dim: usize, v: f32) {
        if self.curves == 0 && dim < TOUCH_DIMS && v.is_finite() {
            self.on = true;
            self.to[dim] = v;
        }
    }

    /// The next sample's values.
    #[inline]
    pub(crate) fn next(&mut self, table: &[TouchCurves]) -> [f32; TOUCH_DIMS] {
        if !self.on {
            return [0.0; TOUCH_DIMS];
        }
        if self.tick == 0 {
            self.aim(table);
        }
        let y = self.now;
        for (n, s) in self.now.iter_mut().zip(&self.step) {
            *n += s;
        }
        self.at += 1;
        self.tick = (self.tick + 1) % MOD_TICK;
        y
    }

    /// Where each value is headed over the next tick.
    fn aim(&mut self, table: &[TouchCurves]) {
        let fresh = std::mem::take(&mut self.fresh);
        if let Some(c) = table.get((self.curves as usize).wrapping_sub(1)) {
            for (d, a) in c.dims.iter().enumerate() {
                if fresh {
                    self.now[d] = a.value_held(self.at).unwrap_or(0.0);
                }
                let to = a.value_held(self.at + MOD_TICK as i64).unwrap_or(0.0);
                self.step[d] = (to - self.now[d]) / MOD_TICK as f32;
            }
            return;
        }
        for d in 0..TOUCH_DIMS {
            if fresh {
                self.now[d] = self.to[d];
            }
            let left = self.to[d] - self.now[d];
            // close enough lands exactly, so a held value stops moving
            let share = if left.abs() < 1e-3 { 1.0 } else { FOLLOW };
            self.step[d] = left * share / MOD_TICK as f32;
        }
    }

    /// Follows the same curves in `new` after a schedule swap; if they are
    /// gone, it stays where it is.
    pub(crate) fn remap(&mut self, old: &[TouchCurves], new: &[TouchCurves]) {
        if self.curves == 0 {
            return;
        }
        let key = old.get(self.curves as usize - 1).map(|c| c.key);
        match key.and_then(|k| new.iter().position(|c| c.key == k)) {
            Some(i) => self.curves = i as u32 + 1,
            None => {
                self.curves = 0;
                self.to = self.now;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AutoCurve, AutoPoint};

    fn ramp(key: u64, to: f32) -> TouchCurves {
        let line = Automation::new(vec![
            AutoPoint { at: 0, value: 0.0, curve: AutoCurve::Linear },
            AutoPoint { at: 160, value: to, curve: AutoCurve::Linear },
        ]);
        TouchCurves { key, dims: [line, Automation::default(), Automation::default()] }
    }

    fn note(curves: u32, into: i64) -> NoteEvent {
        NoteEvent { curves, into, ..NoteEvent::new(0, 1000, 60, 1.0) }
    }

    #[test]
    fn a_note_follows_its_curves_from_where_it_starts() {
        let table = [ramp(1, 16.0)];
        let mut t = Touch::start(&note(1, 0));
        let v: Vec<f32> = (0..200).map(|_| t.next(&table)[0]).collect();
        assert_eq!(v[0], 0.0);
        assert!((v[80] - 8.0).abs() < 1e-3, "{}", v[80]);
        assert!((v[199] - 16.0).abs() < 1e-3, "holds its last value");
        let mut t = Touch::start(&note(1, 80));
        assert!((t.next(&table)[0] - 8.0).abs() < 1e-3);
    }

    #[test]
    fn live_values_start_at_once_then_glide() {
        let mut t = Touch::start(&note(0, 0));
        assert_eq!(t.next(&[]), [0.0; 3]);
        let mut t = Touch::start(&note(0, 0));
        t.set(0, 2.0);
        assert_eq!(t.next(&[])[0], 2.0, "sent with the note: no glide");
        t.set(0, 3.0);
        let v: Vec<f32> = (0..2000).map(|_| t.next(&[])[0]).collect();
        assert!(v.windows(2).all(|w| (w[1] - w[0]).abs() < 0.03), "no steps");
        assert!((v[1999] - 3.0).abs() < 1e-3);
    }

    #[test]
    fn a_sounding_note_keeps_its_curves_over_a_swap() {
        let (old, new) = ([ramp(5, 16.0)], [ramp(2, 1.0), ramp(5, 32.0)]);
        let mut t = Touch::start(&note(1, 0));
        (0..160).for_each(|_| {
            t.next(&old);
        });
        let mut gone = t;
        t.remap(&old, &new);
        let v: Vec<f32> = (0..64).map(|_| t.next(&new)[0]).collect();
        assert!((v[0] - 16.0).abs() < 1e-3 && (v[63] - 32.0).abs() < 1e-3, "glides over to the edited curve");
        gone.remap(&old, &[]);
        assert!((gone.next(&[])[0] - 16.0).abs() < 1e-3, "or stays put");
    }
}
