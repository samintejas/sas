//! The sat real-time engine.
//!
//! The engine runs a pre-compiled, flat [`Schedule`] of nodes, on the audio
//! thread alone or with worker threads ([`Engine::with_workers`]) that take
//! whole tracks at a time, with the same result sample for sample. On the
//! audio thread it never allocates, blocks on a lock or makes system calls
//! (apart from waking a parked worker, which never blocks):
//!
//! - commands arrive through an `rtrb` single-producer ring ([`EngineHandle::send`]);
//! - a new schedule is built off-thread and swapped in at a block boundary,
//!   carrying node state over by stable [`NodeId`];
//! - the replaced schedule goes back on a second ring and is dropped by the
//!   control thread ([`EngineHandle::collect_garbage`]);
//! - telemetry (playhead, peaks) is published through atomics.
//!
//! [`render`] runs the same engine offline, faster than real time.

#![warn(missing_docs)]

mod automation;
mod bits;
mod bus;
mod control;
mod fx;
mod instrument;
mod latency;
mod metronome;
mod midi_in;
mod monitor;
mod onsets;
mod parallel;
mod player;
mod plugged;
mod preview;
mod probe;
mod rows;
mod running;
mod sampler;
mod schedule;
mod sequencer;
mod synth;
mod touch;
mod transport;
mod watch;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

pub use automation::{AutoCurve, AutoPoint, Automation};
pub use bus::{BUS_DELAY, Buses};
pub use fx::{External, FX_INS, FX_PARAMS, Fx, FxKind, FxModule, OWN_SIGNAL};
pub use instrument::{
    ANY_FEED, ASIDE, BACK_DELAY, BESIDE, BUS_SIGNAL, ClockIn, FEEDBACK_DELAY, Instrument, Keys, LiveKnob, MAX_OUTS,
    MAX_PARAMS, MAX_VOICES, MOD_TICK, ModTap, NONE, Node, PITCH_UNIT, Patch, Player, Pull, Pulse, Reg, Returns, Route,
    Taps, VKind, VModule, pad_slot, pitch_range,
};
pub use metronome::ClickGrid;
pub use midi_in::{LiveTargets, MAX_LIVE_TARGETS, MidiIn};
pub use monitor::{InputChannel, Monitor, MonitorMode};
pub use onsets::{MIN_GAP_S, onsets};
pub use parallel::{MAX_WORKERS, auto_workers, workers_for};
pub use player::{AudioClipSegs, AudioPlayer, AudioSeg, GRAIN, WarpMap};
pub use preview::Preview;
pub use probe::{PROBE_FRAMES, PROBE_SPANS, PROBE_STEP, PROBES, Probe, ProbePort, Probes};
pub use rows::{ClipRow, Row, Seat, Stretch, TrackRows, Turn};
pub use running::{LiveNotes, LivePart, Running};
pub use sampler::{PlayMode, SLICE_BASE, Sample, wavetable_of};
pub use sat_dsp::loudness::{Loudness, LoudnessReading};
pub use schedule::{
    Alarm, Buf, Meter, NodeId, NodeKind, Param, Schedule, ScheduleBuilder, ScheduleError, Strip, db_to_gain,
};
pub use schedule::{AutoClips, AutoSpan, ClipAuto, ClipEnvelope, LaneLaunch, MOD_TERMS, ModCurve, ParamAuto, ParamMod};
pub use sequencer::{Clocked, LaunchAt, SessionClip};
pub(crate) use synth::dice;
pub use synth::{NoteEvent, NoteExpr, Rolled, Synth, SynthParam, Wave};
pub use touch::{TOUCH_DIMS, TouchCurves};
pub use transport::{PlugEvent, Transport};
pub use watch::{WATCH_FRAMES, WATCH_LEVELS, WATCH_STEP, Watch};

/// A message to the audio thread.
// live targets travel inline: boxing them would free memory on the audio thread
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Command {
    /// Replace the running schedule at the next block boundary.
    Swap(Box<Schedule>),
    /// Set a parameter on a node.
    SetParam {
        /// The node.
        node: NodeId,
        /// The parameter.
        param: Param,
        /// The value.
        value: f32,
    },
    /// Start playback from the current position.
    Play,
    /// Stop playback; sounding notes release.
    Stop,
    /// Move the playhead to a timeline sample.
    Locate(i64),
    /// Set or clear the loop range in timeline samples (start, end).
    SetLoop(Option<(i64, i64)>),
    /// Launch a session clip (by key) on a node at a timeline sample, or
    /// stop the node's clip there with `None`. The node then follows the
    /// session until [`Command::BackToArrangement`].
    Launch {
        /// The instrument node, or the audio player.
        node: NodeId,
        /// The clip's key, or `None` to stop.
        clip: Option<u64>,
        /// When, in timeline samples.
        at: LaunchAt,
    },
    /// Drop the launch or stop waiting on a node (what plays plays on): an
    /// instrument's or audio player's clip, a strip's clip envelopes, or
    /// with `lane` the strip's automation lane with that key.
    CancelLaunch {
        /// The node.
        node: NodeId,
        /// The automation lane.
        lane: Option<u64>,
    },
    /// How often the transport had looped (see [`Telemetry::clock`]) when
    /// the times of the launches that follow were worked out: any loop
    /// since then moves them back with it.
    LaunchLap(u16),
    /// Every track plays the arrangement again.
    BackToArrangement,
    /// Launch a clip's envelopes (by key) on a track's strip at a timeline
    /// sample, or stop them there with `None`; from then the track's
    /// automation comes from the launcher if `takeover`, else from the
    /// arrangement.
    LaunchEnvelopes {
        /// The strip node.
        node: NodeId,
        /// The clip's key, or `None` to stop.
        clip: Option<u64>,
        /// When, in timeline samples.
        at: LaunchAt,
        /// The clip's envelopes take over the track's automation.
        takeover: bool,
    },
    /// Launch an automation clip (by key) in one of a track's automation
    /// lanes (by its parameter's key) at a timeline sample, or stop the
    /// lane's clip there with `None`.
    LaunchLane {
        /// The track's strip node.
        node: NodeId,
        /// The lane's key.
        lane: u64,
        /// The clip's key, or `None` to stop.
        clip: Option<u64>,
        /// When, in timeline samples.
        at: LaunchAt,
    },
    /// Hands one of a track's nodes (instrument, audio player or strip) to
    /// the launcher from timeline sample `at`, or back to the arrangement.
    Source {
        /// The node.
        node: NodeId,
        /// Launcher (true) or arrangement (false).
        launcher: bool,
        /// When, in timeline samples (the hand-over to the launcher).
        at: i64,
    },
    /// Recording started or stopped (tracks monitoring on auto hear their
    /// input while recording).
    SetRecording(bool),
    /// A note played live on an instrument node (from the chord builder's
    /// pads or the computer keyboard): `on` starts it, held until the same
    /// pitch is released; it sounds whether or not the transport plays.
    Live {
        /// The instrument node.
        node: NodeId,
        /// MIDI pitch.
        pitch: u8,
        /// Velocity 0–1.
        velocity: f32,
        /// Start (true) or release (false).
        on: bool,
    },
    /// The instruments notes from MIDI controllers play from now on
    /// (see [`Engine::midi`]).
    LiveTargets(LiveTargets),
    /// The metronome on or off, and its level (linear).
    Metronome {
        /// Clicks while playing.
        on: bool,
        /// Linear level.
        level: f32,
    },
    /// Starts the integrated loudness and the true peak again (as Play and
    /// CountIn do).
    ResetLoudness,
    /// Plays a sound on its own after the master, from its start (in place
    /// of one still playing), or stops it with `None`: how a sound file is
    /// heard before it is in the project.
    Preview(Option<Box<Preview>>),
    /// Counts in before playing: clicks for `len` samples (one every
    /// `step`, `per_bar` to the bar), then the transport starts. Recording
    /// can be switched on before it.
    CountIn {
        /// Samples to count.
        len: i64,
        /// Samples per beat.
        step: f64,
        /// Beats per bar.
        per_bar: u32,
    },
}

/// A message from a controller heard while recording, at the timeline
/// sample it played at (before any latency compensation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    /// Timeline sample.
    pub pos: i64,
    /// The message.
    pub msg: MidiIn,
}

/// Gate length of a live note: long enough to hold until released.
pub(crate) const LIVE_HOLD: i64 = i64::MAX / 4;

/// Read-only engine state for the UI, updated every block.
#[derive(Debug, Default)]
pub struct Telemetry {
    /// The playhead (low 48 bits) and how often the transport has looped
    /// (high 16), in one so they are always of the same moment.
    clock: AtomicU64,
    /// Locates carried out (wraps).
    locates: AtomicU32,
    playing: AtomicBool,
    peak_l: AtomicU32,
    peak_r: AtomicU32,
    blocks: AtomicU32,
    count_in: AtomicI64,
    /// Momentary, short-term and integrated loudness, and true peak.
    loudness: [AtomicU32; 4],
}

impl Telemetry {
    /// The master's loudness, once the engine measures it
    /// ([`Engine::with_loudness`]).
    pub fn loudness(&self) -> LoudnessReading {
        let [momentary, short, integrated, peak] =
            [0, 1, 2, 3].map(|i| f32::from_bits(self.loudness[i].load(Ordering::Relaxed)));
        LoudnessReading { momentary, short, integrated, peak }
    }

    fn set_loudness(&self, r: LoudnessReading) {
        for (a, v) in self.loudness.iter().zip([r.momentary, r.short, r.integrated, r.peak]) {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
    }

    /// Playhead in timeline samples.
    pub fn playhead(&self) -> i64 {
        self.clock().0
    }

    /// The playhead in timeline samples, and how often the transport has
    /// looped back since the engine started (wraps).
    pub fn clock(&self) -> (i64, u16) {
        let c = self.clock.load(Ordering::Acquire);
        // the shift back down brings the sign with it
        (((c << 16) as i64) >> 16, (c >> 48) as u16)
    }

    fn set_clock(&self, pos: i64, laps: u16) {
        self.clock.store((pos as u64 & 0xffff_ffff_ffff) | (laps as u64) << 48, Ordering::Release);
    }

    /// How many [`Command::Locate`]s the engine has carried out (wraps):
    /// until it has done them all, the clock is from before the last.
    pub fn locates(&self) -> u32 {
        self.locates.load(Ordering::Acquire)
    }

    /// Whether the transport is playing.
    pub fn playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    /// Output peaks (left, right) of the last block, linear.
    pub fn peaks(&self) -> (f32, f32) {
        (f32::from_bits(self.peak_l.load(Ordering::Relaxed)), f32::from_bits(self.peak_r.load(Ordering::Relaxed)))
    }

    /// Blocks processed so far (wraps).
    pub fn blocks(&self) -> u32 {
        self.blocks.load(Ordering::Relaxed)
    }

    /// Samples of count-in still to go (0: not counting in).
    pub fn count_in(&self) -> i64 {
        self.count_in.load(Ordering::Relaxed)
    }
}

/// The audio-thread side. Call [`Engine::process`] from the device callback.
pub struct Engine {
    sched: Box<Schedule>,
    rx: rtrb::Consumer<Command>,
    garbage: rtrb::Producer<Box<Schedule>>,
    /// A replaced schedule that did not fit on the garbage ring yet.
    pending_garbage: Option<Box<Schedule>>,
    playing: bool,
    pos: i64,
    loop_range: Option<(i64, i64)>,
    /// How often the transport has looped, how far back it went the last
    /// time, and how often it had when the launches coming in were timed.
    laps: u16,
    lap_len: i64,
    launch_lap: Option<u16>,
    locates: u32,
    recording: bool,
    /// Worker threads that run tasks alongside the audio thread.
    pool: Option<parallel::Pool>,
    /// Notes from MIDI controllers.
    live: Box<midi_in::LiveInput>,
    /// Controller messages heard while recording, for the control thread.
    heard: rtrb::Producer<Heard>,
    click: metronome::Click,
    click_on: bool,
    click_level: f32,
    preview: Option<Box<Preview>>,
    /// Previews done with, for the control thread to drop.
    heard_out: rtrb::Producer<Box<Preview>>,
    count_in: Option<metronome::CountIn>,
    /// Clicks starting in the block being run: (offset, downbeat).
    clicks: [(usize, bool); metronome::MAX_CLICKS],
    n_clicks: usize,
    /// Measures what the schedule puts out (without the metronome).
    loudness: Option<Box<Loudness>>,
    tel: Arc<Telemetry>,
}

/// The control-thread side.
pub struct EngineHandle {
    tx: rtrb::Producer<Command>,
    garbage: rtrb::Consumer<Box<Schedule>>,
    heard: rtrb::Consumer<Heard>,
    previews: rtrb::Consumer<Box<Preview>>,
    tel: Arc<Telemetry>,
}

impl EngineHandle {
    /// The next controller message heard while recording, if any.
    pub fn heard(&mut self) -> Option<Heard> {
        self.heard.pop().ok()
    }

    /// Queues a command. Gives it back if the ring is full.
    #[allow(clippy::result_large_err)]
    pub fn send(&mut self, cmd: Command) -> Result<(), Command> {
        self.tx.push(cmd).map_err(|rtrb::PushError::Full(c)| c)
    }

    /// Drops schedules and previews the engine has finished with. Call it regularly off
    /// the audio thread.
    pub fn collect_garbage(&mut self) -> usize {
        let mut n = 0;
        while self.garbage.pop().is_ok() {
            n += 1;
        }
        while self.previews.pop().is_ok() {
            n += 1;
        }
        n
    }

    /// Engine telemetry.
    pub fn telemetry(&self) -> &Arc<Telemetry> {
        &self.tel
    }
}

/// Creates an engine running `sched`, with room for `capacity` queued commands.
pub fn engine(sched: Schedule, capacity: usize) -> (Engine, EngineHandle) {
    let (tx, rx) = rtrb::RingBuffer::new(capacity.max(1));
    let (gtx, grx) = rtrb::RingBuffer::new(16);
    let (htx, hrx) = rtrb::RingBuffer::new(16_384);
    let (ptx, prx) = rtrb::RingBuffer::new(64);
    let tel = Arc::new(Telemetry::default());
    let e = Engine {
        sched: Box::new(sched),
        rx,
        garbage: gtx,
        pending_garbage: None,
        playing: false,
        pos: 0,
        loop_range: None,
        laps: 0,
        lap_len: 0,
        launch_lap: None,
        locates: 0,
        recording: false,
        pool: None,
        live: Box::default(),
        heard: htx,
        click: metronome::Click::default(),
        click_on: false,
        click_level: 0.5,
        preview: None,
        heard_out: ptx,
        count_in: None,
        clicks: [(0, false); metronome::MAX_CLICKS],
        n_clicks: 0,
        loudness: None,
        tel: tel.clone(),
    };
    tel.set_loudness(LoudnessReading::default());
    (e, EngineHandle { tx, garbage: grx, heard: hrx, previews: prx, tel })
}

impl Engine {
    /// Runs the schedule on `n` worker threads besides the audio thread
    /// (at most [`MAX_WORKERS`]; 0 runs everything on the audio thread).
    /// Each worker calls `setup` once when it starts, to raise its
    /// priority to the audio thread's: a worker that is preempted halfway
    /// through a track holds up the tracks that read it. If
    /// `setup` returns false on any of them, the engine runs without
    /// workers. Call it before handing the engine to the audio thread: it
    /// spawns threads.
    pub fn with_workers(mut self, n: usize, setup: impl Fn() -> bool + Send + Sync + 'static) -> Engine {
        self.pool = None;
        if n > 0 {
            self.pool = Some(parallel::Pool::new(n, Arc::new(setup)));
        }
        self
    }

    /// Measures the output's loudness and true peak into the telemetry.
    /// Call it before handing the engine to the audio thread: it allocates.
    pub fn with_loudness(mut self) -> Engine {
        self.loudness = Some(Box::new(Loudness::new(self.sched.sample_rate())));
        self
    }

    fn reset_loudness(&mut self) {
        if let Some(m) = &mut self.loudness {
            m.reset();
        }
    }

    /// Worker threads running beside the audio thread.
    pub fn workers(&self) -> usize {
        self.pool.as_ref().map_or(0, |p| p.workers())
    }

    fn retire(&mut self, old: Box<Schedule>) {
        if let Some(p) = self.pending_garbage.take()
            && let Err(rtrb::PushError::Full(p)) = self.garbage.push(p)
        {
            // Both the ring and the spare slot are full: the control thread
            // is not collecting. Dropping here frees memory on the audio
            // thread, which is the lesser evil compared with leaking.
            drop(p);
        }
        if let Err(rtrb::PushError::Full(old)) = self.garbage.push(old) {
            self.pending_garbage = Some(old);
        }
    }

    fn handle_commands(&mut self) {
        while let Ok(cmd) = self.rx.pop() {
            match cmd {
                Command::Swap(mut new) => {
                    new.adopt_state(&mut self.sched);
                    let old = core::mem::replace(&mut self.sched, new);
                    self.retire(old);
                }
                Command::SetParam { node, param, value } => {
                    self.sched.set_param(node, param, value);
                }
                Command::Play => {
                    self.playing = true;
                    self.sched.wrap = None;
                    self.reset_loudness();
                }
                Command::Stop => {
                    self.playing = false;
                    self.count_in = None;
                    self.sched.all_notes_off();
                }
                Command::Locate(p) => {
                    self.pos = p;
                    self.locates = self.locates.wrapping_add(1);
                    self.sched.wrap = None;
                    self.sched.all_notes_off();
                }
                Command::SetLoop(r) => self.loop_range = r.filter(|(s, e)| e > s),
                Command::Launch { node, clip, at } => {
                    let at = self.on_lap(at);
                    self.sched.launch(node, clip, at);
                }
                Command::BackToArrangement => self.sched.back_to_arrangement(),
                Command::LaunchEnvelopes { node, clip, at, takeover } => {
                    let at = self.on_lap(at);
                    self.sched.launch_envelopes(node, clip, at, takeover);
                }
                Command::LaunchLane { node, lane, clip, at } => {
                    let at = self.on_lap(at);
                    self.sched.launch_lane(node, lane, clip, at);
                }
                Command::CancelLaunch { node, lane } => {
                    self.sched.cancel_launch(node, lane);
                }
                Command::LaunchLap(n) => self.launch_lap = Some(n),
                Command::Source { node, launcher, at } => {
                    self.sched.source(node, launcher, at);
                }
                Command::SetRecording(on) => self.recording = on,
                Command::Live { node, pitch, velocity, on } => {
                    self.sched.live(node, pitch, velocity, on);
                }
                Command::LiveTargets(t) => self.live.set_targets(t),
                Command::Metronome { on, level } => {
                    self.click_on = on;
                    self.click_level = level.clamp(0.0, 2.0);
                }
                Command::Preview(p) => {
                    if let Some(old) = core::mem::replace(&mut self.preview, p) {
                        // a full ring means nobody collects: see `retire`
                        let _ = self.heard_out.push(old);
                    }
                }
                Command::ResetLoudness => self.reset_loudness(),
                Command::CountIn { len, step, per_bar } => {
                    if !self.playing && len > 0 {
                        self.reset_loudness();
                        self.count_in = Some(metronome::CountIn {
                            left: len,
                            done: 0,
                            step: step.max(1.0),
                            per_bar: per_bar.max(1),
                        });
                    }
                }
            }
        }
        if let Some(p) = self.pending_garbage.take()
            && let Err(rtrb::PushError::Full(p)) = self.garbage.push(p)
        {
            self.pending_garbage = Some(p);
        }
    }

    /// A launch time as it is now, if the transport has looped since it was
    /// worked out.
    fn on_lap(&self, at: LaunchAt) -> LaunchAt {
        let since = self.launch_lap.map_or(0, |n| self.laps.wrapping_sub(n));
        // counts far apart are not from this engine
        if since > 1000 { at } else { at.back(since as i64 * self.lap_len) }
    }

    /// Fills `left` and `right` (equal lengths) with the next frames, with
    /// no input (monitored tracks hear silence).
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.process_with_input(&[], &[], left, right);
    }

    /// Like [`Engine::process`], with the device input for the same frames
    /// (missing frames are silence).
    pub fn process_with_input(&mut self, in_l: &[f32], in_r: &[f32], left: &mut [f32], right: &mut [f32]) {
        debug_assert_eq!(left.len(), right.len());
        self.handle_commands();
        let max = self.sched.max_block();
        let mut done = 0;
        let (mut pl, mut pr) = (0f32, 0f32);
        while done < left.len() {
            let n = (left.len() - done).min(max);
            let input = self.sched.input_mut();
            for (k, (l, r)) in input.l[..n].iter_mut().zip(&mut input.r[..n]).enumerate() {
                *l = in_l.get(done + k).copied().unwrap_or(0.0);
                *r = in_r.get(done + k).copied().unwrap_or(0.0);
            }
            self.n_clicks = 0;
            self.run_block(n);
            let out = self.sched.output();
            left[done..done + n].copy_from_slice(&out.l[..n]);
            right[done..done + n].copy_from_slice(&out.r[..n]);
            if let Some(m) = &mut self.loudness {
                m.process(&out.l[..n], &out.r[..n], self.playing);
            }
            // the metronome, after the master
            let mut from = 0;
            for i in 0..self.n_clicks {
                let (at, accent) = self.clicks[i];
                let at = at.min(n);
                self.mix_click(&mut left[done + from..done + at], &mut right[done + from..done + at]);
                self.click.start(accent, self.click_level, self.sched.sample_rate());
                from = at;
            }
            self.mix_click(&mut left[done + from..done + n], &mut right[done + from..done + n]);
            if let Some(p) = &mut self.preview
                && !p.mix(&mut left[done..done + n], &mut right[done..done + n], self.sched.sample_rate())
                && let Some(old) = self.preview.take()
            {
                let _ = self.heard_out.push(old);
            }
            for k in done..done + n {
                pl = pl.max(left[k].abs());
                pr = pr.max(right[k].abs());
            }
            done += n;
        }
        if let Some(m) = &self.loudness {
            self.tel.set_loudness(m.reading());
        }
        self.tel.count_in.store(self.count_in.map_or(0, |c| c.left), Ordering::Relaxed);
        self.tel.set_clock(self.pos, self.laps);
        // after the clock, so a reader who sees the count sees where to
        self.tel.locates.store(self.locates, Ordering::Release);
        self.tel.playing.store(self.playing, Ordering::Relaxed);
        self.tel.peak_l.store(pl.to_bits(), Ordering::Relaxed);
        self.tel.peak_r.store(pr.to_bits(), Ordering::Relaxed);
        self.tel.blocks.fetch_add(1, Ordering::Relaxed);
    }

    /// Adds the metronome, as late as the schedule's output is.
    fn mix_click(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.sched.latency() == 0 {
            return self.click.mix(left, right);
        }
        const N: usize = 64;
        for (l, r) in left.chunks_mut(N).zip(right.chunks_mut(N)) {
            let (mut cl, mut cr) = ([0.0f32; N], [0.0f32; N]);
            self.click.mix(&mut cl[..l.len()], &mut cr[..r.len()]);
            for (k, (l, r)) in l.iter_mut().zip(r).enumerate() {
                let (a, b) = self.sched.click_line.step(cl[k], cr[k]);
                *l += a;
                *r += b;
            }
        }
    }

    /// What strip or bus `node` put out in the last block processed, for
    /// renders that keep more than the mix, and how many samples late it
    /// is. Call it after [`Engine::process`] with no more frames than one
    /// block holds.
    pub fn node_output(&mut self, node: NodeId) -> Option<(&Buf, usize)> {
        self.sched.node_output(node)
    }

    /// Runs one block of `n` frames, splitting it where the loop wraps.
    fn run_block(&mut self, n: usize) {
        let mut off = 0;
        if let Some(mut c) = self.count_in {
            let k = (c.left.min(n as i64)) as usize;
            let mut beats = [(0, false); metronome::MAX_CLICKS];
            let nb = c.beats(k as i64, &mut beats);
            for b in &beats[..nb] {
                self.push_click(b.0, b.1);
            }
            self.sched.run(0, k, None, self.recording, self.pool.as_mut());
            c.left -= k as i64;
            c.done += k as i64;
            off = k;
            if c.left <= 0 {
                self.count_in = None;
                self.playing = true;
            } else {
                self.count_in = Some(c);
            }
        }
        if !self.playing {
            if off < n {
                self.sched.run(off, n - off, None, self.recording, self.pool.as_mut());
            }
            return;
        }
        while off < n {
            let mut len = n - off;
            if let Some((_, e)) = self.loop_range
                && self.pos < e
            {
                len = len.min((e - self.pos) as usize);
            }
            self.sched.run(off, len, Some(self.pos), self.recording, self.pool.as_mut());
            if self.click_on {
                let mut at = self.pos;
                while let Some((s, accent)) = self.sched.click_grid().next_at(at)
                    && s < self.pos + len as i64
                {
                    self.push_click(off + (s - self.pos) as usize, accent);
                    at = s + 1;
                }
            }
            self.pos += len as i64;
            off += len;
            if let Some((s, e)) = self.loop_range
                && self.pos >= e
            {
                self.pos = s;
                self.laps = self.laps.wrapping_add(1);
                self.lap_len = e - s;
                self.sched.wrapped((s, e));
            }
        }
    }

    /// Plays a message from a MIDI controller on the live targets, from
    /// the next frame processed. Call it between [`Engine::process`] calls
    /// to place it inside a callback. Queued commands are applied first,
    /// so a target change sent before the note is honoured.
    pub fn midi(&mut self, m: MidiIn) {
        self.handle_commands();
        self.live.handle(&mut self.sched, m);
        if self.recording && (self.playing || self.count_in.is_some()) {
            // a full ring means the control thread is not reading: drop it
            let _ = self.heard.push(Heard { pos: self.pos, msg: m });
        }
    }

    fn push_click(&mut self, at: usize, accent: bool) {
        if self.n_clicks < metronome::MAX_CLICKS {
            self.clicks[self.n_clicks] = (at, accent);
            self.n_clicks += 1;
        }
    }

    /// Current playhead.
    pub fn position(&self) -> i64 {
        self.pos
    }
}

/// Renders `frames` of `sched` offline from timeline sample `start`, in
/// blocks of `block` frames. Returns (left, right), starting with what
/// plays at `start` however late the schedule's output is.
pub fn render(sched: Schedule, start: i64, frames: usize, block: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut e, mut h) = engine(sched, 4);
    h.send(Command::Locate(start)).expect("fresh ring");
    h.send(Command::Play).expect("fresh ring");
    let late = e.sched.latency();
    let frames = frames + late;
    let mut l = vec![0.0; frames];
    let mut r = vec![0.0; frames];
    let block = block.max(1);
    let mut i = 0;
    while i < frames {
        let n = block.min(frames - i);
        e.process(&mut l[i..i + n], &mut r[i..i + n]);
        i += n;
    }
    l.drain(..late);
    r.drain(..late);
    (l, r)
}

#[cfg(test)]
mod monitor_tests {
    use super::*;

    fn sched(mode: MonitorMode) -> Schedule {
        let mut b = ScheduleBuilder::new(48_000.0, 64);
        let m = NodeId(1);
        b.node(m, NodeKind::Monitor(Box::new(Monitor::new(mode, InputChannel::Left))), vec![]);
        b.build(m).unwrap()
    }

    fn run(e: &mut Engine) -> Vec<f32> {
        let input = vec![0.5f32; 64];
        let (mut l, mut r) = (vec![0.0; 64], vec![0.0; 64]);
        e.process_with_input(&input, &[0.25; 64], &mut l, &mut r);
        assert_eq!(l, r, "the first channel on both sides");
        l
    }

    #[test]
    fn monitors_follow_their_mode_and_ramp() {
        let (mut e, mut h) = engine(sched(MonitorMode::Auto), 8);
        let v = run(&mut e);
        assert!(v[0] > 0.0 && v[0] < 0.1 && v[63] == 0.5, "ramps in while stopped");
        assert_eq!(run(&mut e)[0], 0.5);
        h.send(Command::Play).unwrap();
        assert_eq!(run(&mut e)[63], 0.0, "auto: quiet while playing back");
        h.send(Command::SetRecording(true)).unwrap();
        run(&mut e);
        assert_eq!(run(&mut e)[0], 0.5, "and heard while recording");
        let (mut off, _) = engine(sched(MonitorMode::Off), 8);
        assert!(run(&mut off).iter().all(|x| *x == 0.0));
        // without input the monitor hears silence
        let (mut e, _) = engine(sched(MonitorMode::In), 8);
        let (mut l, mut r) = (vec![1.0; 64], vec![1.0; 64]);
        e.process(&mut l, &mut r);
        assert!(l.iter().all(|x| *x == 0.0));
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    fn loud(e: &mut Engine) -> f32 {
        let (mut l, mut r) = (vec![0.0; 256], vec![0.0; 256]);
        e.process(&mut l, &mut r);
        l.iter().fold(0.0f32, |a, x| a.max(x.abs()))
    }

    #[test]
    fn live_notes_hold_until_released_while_stopped() {
        let mut b = ScheduleBuilder::new(48_000.0, 256);
        let s = NodeId(1);
        b.node(s, NodeKind::Synth(Box::new(Synth::new(Vec::new(), Wave::Saw, 0.5))), vec![]);
        let (mut e, mut h) = engine(b.build(s).unwrap(), 16);
        assert_eq!(loud(&mut e), 0.0);
        h.send(Command::Live { node: s, pitch: 60, velocity: 1.0, on: true }).unwrap();
        h.send(Command::Live { node: s, pitch: 64, velocity: 1.0, on: true }).unwrap();
        loud(&mut e);
        // still sounding long after any sequenced note would have ended
        for _ in 0..200 {
            loud(&mut e);
        }
        assert!(loud(&mut e) > 0.05, "held");
        h.send(Command::Live { node: s, pitch: 60, velocity: 0.0, on: false }).unwrap();
        h.send(Command::Live { node: s, pitch: 64, velocity: 0.0, on: false }).unwrap();
        for _ in 0..40 {
            loud(&mut e);
        }
        assert!(loud(&mut e) < 1e-3, "released");
        // a node that plays no notes ignores live notes
        assert!(!e.sched.live(NodeId(99), 60, 1.0, true));
    }

    fn two_synths() -> (Engine, EngineHandle, NodeId, NodeId) {
        let mut b = ScheduleBuilder::new(48_000.0, 256);
        let (a, c, out) = (NodeId(1), NodeId(2), NodeId(3));
        b.node(a, NodeKind::Synth(Box::new(Synth::new(Vec::new(), Wave::Saw, 0.5))), vec![]);
        b.node(c, NodeKind::Synth(Box::new(Synth::new(Vec::new(), Wave::Saw, 0.5))), vec![]);
        b.node(out, NodeKind::Sum, vec![(a, 1.0), (c, 1.0)]);
        let (e, h) = engine(b.build(out).unwrap(), 16);
        (e, h, a, c)
    }

    fn settle(e: &mut Engine) -> f32 {
        for _ in 0..40 {
            loud(e);
        }
        loud(e)
    }

    fn note(pitch: u8, on: bool) -> MidiIn {
        MidiIn::Note { pitch, velocity: 1.0, on }
    }

    #[test]
    fn controller_notes_play_the_targets_and_follow_the_pedal() {
        let (mut e, mut h, a, _) = two_synths();
        // no targets: silence
        e.midi(note(60, true));
        assert_eq!(loud(&mut e), 0.0);
        e.midi(note(60, false));
        h.send(Command::LiveTargets(LiveTargets::new([a]))).unwrap();
        e.midi(note(60, true));
        assert!(settle(&mut e) > 0.05, "plays while held");
        e.midi(MidiIn::Sustain(true));
        e.midi(note(60, false));
        assert!(settle(&mut e) > 0.05, "the pedal holds it");
        e.midi(MidiIn::Sustain(false));
        assert!(settle(&mut e) < 1e-3, "released with the pedal");
        e.midi(note(62, true));
        e.midi(note(64, true));
        e.midi(MidiIn::AllOff);
        assert!(settle(&mut e) < 1e-3, "all notes off");
    }

    #[test]
    fn a_held_note_ends_where_it_started_after_the_targets_change() {
        let (mut e, mut h, a, c) = two_synths();
        h.send(Command::LiveTargets(LiveTargets::new([a]))).unwrap();
        e.midi(note(60, true));
        h.send(Command::LiveTargets(LiveTargets::new([c]))).unwrap();
        e.midi(note(67, true));
        assert!(settle(&mut e) > 0.05);
        e.midi(note(60, false));
        e.midi(note(67, false));
        assert!(settle(&mut e) < 1e-3, "both released on their own synth");
        assert_eq!(LiveTargets::new((0..100).map(NodeId)).nodes().len(), MAX_LIVE_TARGETS);
    }
}

#[cfg(test)]
mod metronome_tests {
    use super::*;

    /// A silent schedule clicking every 100 samples, 4 to the bar.
    fn quiet() -> (Engine, EngineHandle) {
        let mut b = ScheduleBuilder::new(48_000.0, 64);
        let m = NodeId(1);
        b.node(m, NodeKind::Synth(Box::new(Synth::new(Vec::new(), Wave::Saw, 0.5))), vec![]);
        b.clicks(ClickGrid::new(vec![(0, true), (1000, false)], 1000.0, 4, 1));
        engine(b.build(m).unwrap(), 16)
    }

    fn run(e: &mut Engine, n: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        e.process(&mut l, &mut r);
        l
    }

    fn onsets(v: &[f32]) -> Vec<usize> {
        // the first sample of each click (silence before it)
        (0..v.len()).filter(|&i| v[i] != 0.0 && (i == 0 || v[i - 1] == 0.0)).collect()
    }

    #[test]
    fn the_metronome_clicks_on_the_beats_only_when_on_and_playing() {
        let (mut e, mut h) = quiet();
        h.send(Command::Play).unwrap();
        assert!(run(&mut e, 4000).iter().all(|x| *x == 0.0), "off: silent");
        h.send(Command::Locate(0)).unwrap();
        h.send(Command::Metronome { on: true, level: 0.5 }).unwrap();
        let v = run(&mut e, 4300);
        // a sine starts at zero: its first audible sample is one after the beat
        let on: Vec<usize> = onsets(&v).into_iter().map(|i| i - 1).collect();
        assert_eq!(on, vec![0, 1000, 2000, 3000, 4000]);
        let peak = |a: usize| v[a..a + 200].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak(0) > peak(1000) * 1.3, "the downbeat is louder");
        assert!(peak(4000) > peak(3000) * 1.3, "and the next bar's");
        h.send(Command::Stop).unwrap();
        run(&mut e, 2000);
        assert!(run(&mut e, 4000).iter().all(|x| *x == 0.0), "stopped: silent");
    }

    #[test]
    fn count_in_clicks_then_starts_the_transport() {
        let (mut e, mut h) = quiet();
        h.send(Command::SetRecording(true)).unwrap();
        h.send(Command::CountIn { len: 2000, step: 500.0, per_bar: 4 }).unwrap();
        let v = run(&mut e, 1500);
        assert_eq!(onsets(&v).into_iter().map(|i| i - 1).collect::<Vec<_>>(), vec![0, 500, 1000]);
        assert_eq!(e.position(), 0, "the playhead waits");
        assert!(!e.tel.playing() && e.tel.count_in() == 500);
        // a note played during the count-in is heard at the start
        e.midi(MidiIn::Note { pitch: 60, velocity: 1.0, on: true });
        assert_eq!(h.heard().map(|x| x.pos), Some(0));
        run(&mut e, 1000);
        assert_eq!(e.position(), 500, "started exactly at the end of the count-in");
        assert!(e.tel.playing() && e.tel.count_in() == 0);
        e.midi(MidiIn::Note { pitch: 60, velocity: 0.0, on: false });
        assert_eq!(h.heard().map(|x| x.pos), Some(500));
        // not recording: nothing is kept
        h.send(Command::SetRecording(false)).unwrap();
        run(&mut e, 64);
        e.midi(MidiIn::Note { pitch: 62, velocity: 1.0, on: true });
        assert_eq!(h.heard(), None);
        // stop cancels a count-in
        h.send(Command::Stop).unwrap();
        h.send(Command::CountIn { len: 2000, step: 500.0, per_bar: 4 }).unwrap();
        run(&mut e, 100);
        h.send(Command::Stop).unwrap();
        run(&mut e, 3000);
        assert!(!e.tel.playing());
    }

    #[test]
    fn loudness_is_measured_without_the_metronome_and_starts_again_with_play() {
        let mut b = ScheduleBuilder::new(48_000.0, 256);
        let s = NodeId(1);
        b.node(s, NodeKind::Synth(Box::new(Synth::new(Vec::new(), Wave::Saw, 0.5))), vec![]);
        b.clicks(ClickGrid::new(vec![(0, true), (1000, false)], 1000.0, 4, 1));
        let (e, mut h) = engine(b.build(s).unwrap(), 16);
        let mut e = e.with_loudness();
        h.send(Command::Metronome { on: true, level: 1.0 }).unwrap();
        h.send(Command::Play).unwrap();
        run(&mut e, 48_000);
        let quiet = h.telemetry().loudness();
        assert_eq!(quiet, LoudnessReading::default(), "only the click sounds");
        h.send(Command::Live { node: s, pitch: 60, velocity: 1.0, on: true }).unwrap();
        run(&mut e, 48_000);
        let r = h.telemetry().loudness();
        assert!(r.momentary > -40.0 && r.integrated > -40.0 && r.peak > -40.0, "{r:?}");
        // stopped, the total stays; playing again starts it again
        h.send(Command::Stop).unwrap();
        run(&mut e, 4 * 48_000);
        let after = h.telemetry().loudness();
        assert_eq!((after.integrated, after.peak), (r.integrated, r.peak));
        assert!(after.short < -70.0);
        h.send(Command::Play).unwrap();
        run(&mut e, 256);
        assert_eq!(h.telemetry().loudness().integrated, f32::NEG_INFINITY);
    }
}
