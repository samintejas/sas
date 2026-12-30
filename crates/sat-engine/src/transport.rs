//! What hosted plugins are told about the song and the notes they play.

use sat_dsp::sync::SongAt;

use crate::metronome::ClickGrid;

/// Where the song is, as a plugin is told each block.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct Transport {
    /// Quarter notes from the start of the song.
    pub beat: f64,
    /// Where the bar it is in starts, in quarter notes.
    pub bar_beat: f64,
    /// Tempo, in quarter notes per minute.
    pub bpm: f64,
    /// The bar it is in, from 0.
    pub bar: i32,
    /// Beats to the bar, and the beat's note value.
    pub sig: (u16, u16),
    /// 1 while playing.
    pub playing: u32,
    /// 1 while recording.
    pub recording: u32,
}

impl Default for Transport {
    fn default() -> Transport {
        Transport { beat: 0.0, bar_beat: 0.0, bpm: 120.0, bar: 0, sig: (4, 4), playing: 0, recording: 0 }
    }
}

impl Transport {
    /// The same, `n` samples later (or earlier).
    pub fn moved(mut self, n: f64, sample_rate: f64) -> Transport {
        if self.playing != 0 {
            self.beat += n / sample_rate * self.bpm / 60.0;
        }
        self
    }

    /// Follows `song` over a block of `n` samples, and says where the block
    /// is; while the song is stopped its clock runs on from where it was.
    pub(crate) fn follow(&mut self, song: &Transport, n: usize, sample_rate: f64) -> SongAt {
        if song.playing != 0 {
            *self = *song;
        }
        (self.bpm, self.sig, self.playing) = (song.bpm, song.sig, song.playing);
        let bar_beats = (self.sig.0.max(1) as f64 * 4.0 / self.sig.1.max(1) as f64).max(0.25);
        let at = SongAt {
            beat: self.beat,
            bar: self.bar as f64 + (self.beat - self.bar_beat) / bar_beats,
            bar_beats,
            inc: self.bpm / 60.0 / sample_rate,
            playing: self.playing != 0,
            from: 0,
        };
        self.beat += n as f64 * at.inc;
        at
    }
}

/// One thing a note does, for a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[repr(C)]
pub struct PlugEvent {
    /// Samples from the start of the block.
    pub at: u32,
    /// The note it is about (each note started has its own).
    pub id: i32,
    /// What happens: one of the constants of [`PlugEvent`].
    pub kind: u16,
    /// The note's MIDI pitch.
    pub key: u16,
    /// Its velocity, or the new value.
    pub value: f32,
}

impl PlugEvent {
    /// The note starts; `value` is its velocity, 0–1.
    pub const ON: u16 = 0;
    /// The note is released.
    pub const OFF: u16 = 1;
    /// Every note is released.
    pub const ALL_OFF: u16 = 2;
    /// Bend, in semitones.
    pub const BEND: u16 = 3;
    /// Pressure, 0–1.
    pub const PRESSURE: u16 = 4;
    /// Slide (brightness), 0–1.
    pub const SLIDE: u16 = 5;
    /// The note's gain (linear).
    pub const GAIN: u16 = 6;
    /// The note's pan, -1 to 1.
    pub const PAN: u16 = 7;
}

impl ClickGrid {
    /// Where the song is at timeline sample `pos`.
    pub(crate) fn transport(&self, pos: i64, sample_rate: f64) -> Transport {
        let Some(b) = self.at_or_before(pos) else { return Transport::default() };
        let bpm = b.quarters / (b.len.max(1.0) / sample_rate) * 60.0;
        Transport {
            beat: b.quarter + (pos as f64 - b.start) / b.len.max(1.0) * b.quarters,
            bar_beat: b.quarter - b.in_bar as f64 * b.quarters,
            bpm,
            bar: b.bar,
            sig: (b.per_bar as u16, (4.0 / b.quarters).round() as u16),
            playing: 1,
            recording: 0,
        }
    }
}
