//! A sound heard on its own, mixed after the master like the metronome:
//! how the browser plays a file that is not in the project.

use std::sync::Arc;

use crate::sampler::Sample;

/// Fade at the end of a preview that is cut short, in seconds.
const FADE: f64 = 0.02;

/// A sound to play once.
#[derive(Debug, Clone)]
pub struct Preview {
    sound: Arc<Sample>,
    /// Where it is, in the sound's frames.
    at: f64,
    /// Where it ends.
    end: f64,
    gain: f32,
}

impl Preview {
    /// Frames `from..to` of `sound` at `gain` (linear).
    pub fn new(sound: Arc<Sample>, from: usize, to: usize, gain: f32) -> Preview {
        let end = to.min(sound.l.len()).min(sound.r.len());
        Preview { at: from.min(end) as f64, end: end as f64, sound, gain }
    }

    /// Adds the next frames to `l` and `r`; false once it has ended.
    pub(crate) fn mix(&mut self, l: &mut [f32], r: &mut [f32], sr: f64) -> bool {
        let step = self.sound.rate as f64 / sr;
        let fade = (FADE * self.sound.rate as f64).max(1.0);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            if self.at >= self.end {
                return false;
            }
            let i = self.at as usize;
            let t = (self.at - i as f64) as f32;
            let g = self.gain * ((self.end - self.at) / fade).min(1.0) as f32;
            let read = |x: &[f32]| {
                let (p, q) = (x[i], x.get(i + 1).copied().unwrap_or(0.0));
                (p + (q - p) * t) * g
            };
            *a += read(&self.sound.l);
            *b += read(&self.sound.r);
            self.at += step;
        }
        self.at < self.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, InputChannel, Monitor, MonitorMode, NodeId, NodeKind, ScheduleBuilder};

    #[test]
    fn a_preview_plays_once_beside_a_silent_song() {
        let mut b = ScheduleBuilder::new(48_000.0, 64);
        let m = NodeId(1);
        b.node(m, NodeKind::Monitor(Box::new(Monitor::new(MonitorMode::Off, InputChannel::Left))), vec![]);
        let (mut e, mut h) = crate::engine(b.build(m).unwrap(), 8);
        let sound = Arc::new(Sample { rate: 24_000.0, l: vec![0.5; 2400], r: vec![0.25; 2400] });
        assert!(h.send(Command::Preview(Some(Box::new(Preview::new(sound.clone(), 0, 2400, 1.0))))).is_ok());
        let (mut l, mut r) = (vec![0.0; 6000], vec![0.0; 6000]);
        e.process(&mut l, &mut r);
        assert_eq!((l[0], r[0]), (0.5, 0.25));
        assert_eq!((l[2000], r[2000]), (0.5, 0.25));
        // half the rate: twice as many frames, then silence
        assert!(l[4790] > 0.0 && l[4790] < 0.5, "it fades out");
        assert!(l[4801..].iter().all(|v| *v == 0.0));
        assert_eq!(h.collect_garbage(), 1, "dropped off the audio thread");
        // stopped halfway
        assert!(h.send(Command::Preview(Some(Box::new(Preview::new(sound, 0, 2400, 1.0))))).is_ok());
        e.process(&mut l[..64], &mut r[..64]);
        assert!(h.send(Command::Preview(None)).is_ok());
        l.fill(0.0);
        e.process(&mut l, &mut r);
        assert!(l.iter().all(|v| *v == 0.0));
    }
}
