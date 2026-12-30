//! Notes from MIDI controllers, played through on the tracks that take
//! live input (armed tracks, or the selected one).
//!
//! The engine keeps which keys are down and which the sustain pedal holds,
//! so a note always ends on the instrument it started on, even if the
//! targets change while it is held.

use crate::NodeId;
use crate::schedule::Schedule;

/// Most tracks live input plays at once.
pub const MAX_LIVE_TARGETS: usize = 64;

/// A message from a MIDI controller (any channel).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MidiIn {
    /// A key went down (`on`) or up.
    Note {
        /// MIDI pitch.
        pitch: u8,
        /// Velocity 0–1.
        velocity: f32,
        /// Down (true) or up.
        on: bool,
    },
    /// A note that is down (or held by the pedal) moves on its own: a
    /// finger bends, presses or slides (MPE, or polyphonic aftertouch).
    Touch {
        /// The note's MIDI pitch.
        pitch: u8,
        /// 0 bend (semitones), 1 pressure (0–1), 2 slide (0–1).
        dim: u8,
        /// Its value.
        value: f32,
    },
    /// The sustain pedal (CC 64) went down or up.
    Sustain(bool),
    /// All notes off (CC 120 / 123): everything held releases.
    AllOff,
}

/// The instruments live input plays: a fixed list, so setting it never
/// allocates on the audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveTargets {
    nodes: [NodeId; MAX_LIVE_TARGETS],
    len: u8,
}

impl Default for LiveTargets {
    fn default() -> Self {
        LiveTargets { nodes: [NodeId(0); MAX_LIVE_TARGETS], len: 0 }
    }
}

impl LiveTargets {
    /// The first [`MAX_LIVE_TARGETS`] of `nodes`.
    pub fn new(nodes: impl IntoIterator<Item = NodeId>) -> LiveTargets {
        let mut t = LiveTargets::default();
        for n in nodes.into_iter().take(MAX_LIVE_TARGETS) {
            t.nodes[t.len as usize] = n;
            t.len += 1;
        }
        t
    }

    /// The nodes.
    pub fn nodes(&self) -> &[NodeId] {
        &self.nodes[..self.len as usize]
    }

    /// No node takes live input.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Where each key's note is sounding.
#[derive(Debug)]
pub(crate) struct LiveInput {
    targets: LiveTargets,
    /// For each pitch: the targets its note started on (`None`: silent).
    sounding: Box<[Option<LiveTargets>]>,
    /// Keys that are physically down.
    down: [bool; 128],
    pedal: bool,
}

impl Default for LiveInput {
    fn default() -> Self {
        LiveInput {
            targets: LiveTargets::default(),
            sounding: vec![None; 128].into(),
            down: [false; 128],
            pedal: false,
        }
    }
}

impl LiveInput {
    pub(crate) fn set_targets(&mut self, t: LiveTargets) {
        self.targets = t;
    }

    fn release(&mut self, sched: &mut Schedule, pitch: u8) {
        if let Some(on) = self.sounding[pitch as usize].take() {
            for n in on.nodes() {
                sched.live(*n, pitch, 0.0, false);
            }
        }
    }

    pub(crate) fn handle(&mut self, sched: &mut Schedule, m: MidiIn) {
        match m {
            MidiIn::Note { pitch, velocity, on: true } => {
                let pitch = pitch.min(127);
                // a key struck again while the pedal holds it restarts
                self.release(sched, pitch);
                self.down[pitch as usize] = true;
                if self.targets.is_empty() {
                    return;
                }
                for n in self.targets.nodes() {
                    sched.live(*n, pitch, velocity, true);
                }
                self.sounding[pitch as usize] = Some(self.targets);
            }
            MidiIn::Note { pitch, on: false, .. } => {
                let pitch = pitch.min(127);
                self.down[pitch as usize] = false;
                if !self.pedal {
                    self.release(sched, pitch);
                }
            }
            MidiIn::Touch { pitch, dim, value } => {
                let pitch = pitch.min(127);
                if let Some(on) = &self.sounding[pitch as usize] {
                    for n in on.nodes() {
                        sched.touch(*n, pitch, dim as usize, value);
                    }
                }
            }
            MidiIn::Sustain(on) => {
                self.pedal = on;
                if !on {
                    for p in 0..128u8 {
                        if !self.down[p as usize] {
                            self.release(sched, p);
                        }
                    }
                }
            }
            MidiIn::AllOff => {
                self.pedal = false;
                for p in 0..128u8 {
                    self.release(sched, p);
                }
            }
        }
    }
}
