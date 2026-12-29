//! An 808-style bass: a sine with a pitch punch on each hit, a long ringing
//! tail, glide between overlapping notes and a saturator for grit, so it
//! reads on small speakers. One voice: a new note while one sounds slides
//! to it without a new punch.

use crate::{Osc, Shape, midi_hz};

/// Controls of the 808.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Tuning in semitones.
    pub tune: f32,
    /// Seconds the tail rings for (to about -60 dB).
    pub decay: f32,
    /// Glide time constant in seconds between overlapping notes.
    pub glide: f32,
    /// Pitch punch at the hit, in semitones.
    pub punch: f32,
    /// Saturation, 0–1.
    pub drive: f32,
    /// Low-pass after the saturator, in Hz.
    pub tone: f32,
}

impl Default for Params {
    fn default() -> Self {
        Params { tune: 0.0, decay: 1.6, glide: 0.06, punch: 7.0, drive: 0.3, tone: 2400.0 }
    }
}

/// The 808 voice.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Bass808 {
    osc: Osc,
    /// Samples since the last hit.
    t: u32,
    /// Sounding pitch (MIDI, gliding) and where it is heading.
    pitch: f32,
    target: f32,
    vel: f32,
    /// Samples the note is held for; below 0 once released.
    held: i64,
    /// Release gain, 1 while held.
    rel: f32,
    lp: f32,
    on: bool,
    /// Bend on top of the pitch, in semitones.
    pub bend: f32,
}

impl Bass808 {
    /// Whether it is sounding.
    pub fn sounding(&self) -> bool {
        self.on
    }

    /// Whether `pitch` is the note it is on (or sliding to).
    pub fn plays(&self, pitch: f32) -> bool {
        self.on && self.held > 0 && self.target == pitch
    }

    /// Plays `pitch` for `len` samples: a fresh hit, or a slide if a note
    /// is still held.
    pub fn note(&mut self, pitch: f32, vel: f32, len: i64) {
        if self.on && self.held > 0 {
            self.target = pitch;
        } else {
            let retrig = self.on;
            self.t = 0;
            self.pitch = pitch;
            self.target = pitch;
            self.vel = vel;
            self.lp = if retrig { self.lp } else { 0.0 };
            if !retrig {
                self.osc = Osc::default();
            }
        }
        self.held = len.max(1);
        self.rel = 1.0;
        self.on = true;
    }

    /// Releases the note.
    pub fn release(&mut self) {
        self.held = self.held.min(0);
    }

    /// The next sample.
    pub fn next(&mut self, p: &Params, sr: f32) -> f32 {
        if !self.on {
            return 0.0;
        }
        let t = self.t as f32 / sr;
        self.t = self.t.saturating_add(1);
        self.held -= 1;
        if self.held < 0 {
            self.rel -= 1.0 / (0.06 * sr);
            if self.rel <= 0.0 {
                self.on = false;
                return 0.0;
            }
        }
        let g = if p.glide <= 0.0 { 0.0 } else { (-1.0 / (p.glide * sr)).exp() };
        self.pitch = self.target + g * (self.pitch - self.target);
        let punch = p.punch * (-t / 0.035).exp();
        let hz = midi_hz(self.pitch + self.bend + p.tune + punch);
        let body = self.osc.next(Shape::Sine, hz / sr, 0.0);
        let amp = (t / 0.002).min(1.0) * (-6.9 * t / p.decay.max(0.05)).exp();
        if amp < 1e-4 && self.held < 0 {
            self.on = false;
        }
        let x = body * amp * self.vel;
        // saturation adds harmonics so the bass reads on small speakers
        let k = 1.0 + p.drive.clamp(0.0, 1.0) * 8.0;
        let y = (x * k).tanh() / k.tanh();
        let c = 1.0 - (-2.0 * core::f32::consts::PI * p.tone.clamp(80.0, 16_000.0) / sr).exp();
        self.lp += c * (y - self.lp);
        self.lp * self.rel.max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_ring_and_slides_keep_going() {
        let sr = 48_000.0;
        let p = Params::default();
        let mut b = Bass808::default();
        b.note(33.0, 1.0, 24_000);
        let a: Vec<f32> = (0..24_000).map(|_| b.next(&p, sr)).collect();
        let peak = a.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.5 && peak <= 1.0, "{peak}");
        // a slide: no new attack, the pitch moves up
        b.note(33.0, 1.0, 9_600);
        b.note(45.0, 1.0, 9_600);
        let tail: Vec<f32> = (0..9_600).map(|_| b.next(&p, sr)).collect();
        let ups = tail[4_800..].windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!(ups >= 9, "an octave up: about 110 hz over 0.1 s, got {ups}");
        // released, it stops
        for _ in 0..4_800 {
            b.next(&p, sr);
        }
        assert!(!b.sounding());
    }
}
