//! Notes worked out while the song plays, from knobs that signals move.

use crate::synth::NoteEvent;

/// The note modules behind one source of a clip, running: what they play
/// depends on where their knobs are as each note starts. This is called on
/// the audio thread, and must not allocate.
pub trait LiveNotes: Send + Sync {
    /// Gives `out` the notes that start at samples `from..to` (each
    /// [`NoteEvent::at`] is among them), with the knobs where `knob` says
    /// (by [`LiveKnob`](crate::LiveKnob), 0–1). In the arrangement the
    /// samples are the timeline's; in a launched clip they count from its
    /// start, the `cycle`th time round. With `begun`, notes already sounding
    /// at `from` start there.
    fn play(
        &mut self,
        knob: &dyn Fn(usize) -> f32,
        cycle: u64,
        from: i64,
        to: i64,
        begun: bool,
        out: &mut dyn FnMut(NoteEvent),
    );

    /// Gives `out` what step `n` of a clock plays, a pulse that comes at
    /// sample `at`: each note starts [`NoteEvent::at`] samples into the
    /// step, as long as a step is on the song's grid.
    fn pulse(&mut self, knob: &dyn Fn(usize) -> f32, cycle: u64, n: u32, at: i64, out: &mut dyn FnMut(NoteEvent));

    /// The song jumped: nothing was played before.
    fn jump(&mut self);

    /// The most notes it may play at once.
    fn most(&self) -> usize;

    /// The control lane its notes play on ([`NoteEvent::lane`]).
    fn lane(&self) -> u16;

    /// One like it.
    fn copy(&self) -> Box<dyn LiveNotes>;
}

/// [`LiveNotes`] on a track or in a clip.
pub struct Running(pub Box<dyn LiveNotes>);

impl Clone for Running {
    fn clone(&self) -> Running {
        Running(self.0.copy())
    }
}

impl core::fmt::Debug for Running {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Running")
    }
}

/// Live notes that play while the position is in `from..until` (samples).
#[derive(Debug, Clone)]
pub struct LivePart {
    /// Where they start.
    pub from: i64,
    /// Where they end.
    pub until: i64,
    /// What plays them.
    pub notes: Running,
}
