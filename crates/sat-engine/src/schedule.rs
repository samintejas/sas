//! The flat, pre-compiled processing schedule.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError};

use crate::automation::Automation;
use crate::latency::{Behind, Line};
use crate::parallel::{Graph, Job, MIN_PARALLEL_LEN, Pool};
use crate::rows::{Seat, TrackRows, Turn};
use crate::sequencer::LaunchAt;
use crate::synth::{Synth, SynthParam};
use crate::transport::Transport;

/// A stereo meter a strip writes on the audio thread and the UI reads: peaks
/// and the RMS level.
///
/// The strip keeps the highest peak since the last [`Meter::take`], so the UI
/// sees every transient however many blocks run between two frames.
#[derive(Debug, Default)]
pub struct Meter {
    l: AtomicU32,
    r: AtomicU32,
    rms: (AtomicU32, AtomicU32),
}

/// How long the RMS level looks back (s).
const RMS_SECS: f32 = 0.3;

impl Meter {
    /// Folds in the peaks (linear, non-negative) of one block.
    pub fn record(&self, l: f32, r: f32) {
        // for non-negative floats the bit patterns order like the values
        if l >= 0.0 && l.is_finite() {
            self.l.fetch_max(l.to_bits(), Ordering::Relaxed);
        }
        if r >= 0.0 && r.is_finite() {
            self.r.fetch_max(r.to_bits(), Ordering::Relaxed);
        }
    }

    /// Sets the RMS level (linear) now.
    pub fn set_rms(&self, l: f32, r: f32) {
        self.rms.0.store(l.to_bits(), Ordering::Relaxed);
        self.rms.1.store(r.to_bits(), Ordering::Relaxed);
    }

    /// The RMS level (left, right), linear, over about the last 300 ms.
    pub fn rms(&self) -> (f32, f32) {
        (f32::from_bits(self.rms.0.load(Ordering::Relaxed)), f32::from_bits(self.rms.1.load(Ordering::Relaxed)))
    }

    /// The highest peaks (left, right) since the last call, then resets them.
    pub fn take(&self) -> (f32, f32) {
        (f32::from_bits(self.l.swap(0, Ordering::Relaxed)), f32::from_bits(self.r.swap(0, Ordering::Relaxed)))
    }
}

/// A stable node id. The compiler derives it from document ids, so a node
/// keeps its id (and its state: voices, smoothing) across recompiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u128);

/// A parameter a [`Command::SetParam`](crate::Command::SetParam) can reach.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Param {
    /// A strip's fader in dB.
    GainDb,
    /// The fader of a strip's VCA in dB, on top of its own.
    VcaDb,
    /// A strip's pan, -1 to 1.
    Pan,
    /// A strip's mute (value > 0.5 = muted).
    Mute,
    /// The gain of one input, linear (sends).
    InputGain(u16),
    /// The gain of one input in dB: what a send's automation sets.
    InputDb(u16),
    /// A synth parameter.
    Synth(SynthParam),
    /// A monitor's input channels (0 stereo, 1 first, 2 second).
    InputChannel,
    /// Parameter `index` of module `slot` of an instrument.
    Module {
        /// Module slot in the patch (0 for the drum rack; a rack pad is its note + 1).
        slot: u16,
        /// Parameter index.
        index: u8,
    },
    /// A modulation source's value (a macro), read by every [`ParamMod`]
    /// with a term on it. Reaches the schedule whatever the node.
    ModSource(u16),
}

/// A stereo buffer.
#[derive(Debug, Clone)]
pub struct Buf {
    /// Left channel.
    pub l: Vec<f32>,
    /// Right channel.
    pub r: Vec<f32>,
}

impl Buf {
    pub(crate) fn new(n: usize) -> Buf {
        Buf { l: vec![0.0; n], r: vec![0.0; n] }
    }
}

/// A value that ramps linearly to its target across one block, so knob
/// moves do not click.
#[derive(Debug, Clone, Copy)]
pub struct Smooth {
    cur: f32,
    target: f32,
}

impl Smooth {
    /// Starts settled at `v`.
    pub fn new(v: f32) -> Smooth {
        Smooth { cur: v, target: v }
    }

    /// Sets the value to reach by the end of the next block.
    pub fn set(&mut self, v: f32) {
        self.target = v;
    }

    /// Returns (start, per-sample step) for a block of `n` samples and settles.
    fn ramp(&mut self, n: usize) -> (f32, f32) {
        let start = self.cur;
        let step = if n == 0 { 0.0 } else { (self.target - start) / n as f32 };
        self.cur = self.target;
        (start, step)
    }
}

/// One input of a node: another node's output times a gain.
#[derive(Debug, Clone)]
pub struct Input {
    /// Index of the source node; always lower than the reading node's.
    pub(crate) src: usize,
    /// The source node's id, to carry state over a recompile.
    id: NodeId,
    /// Linear gain.
    pub(crate) gain: Smooth,
    /// The gain is automated: it glides a little every sample, so a render
    /// comes out the same whatever the block sizes.
    glide: bool,
    /// Holds the source back until the node's latest input catches up.
    line: Line,
}

impl Input {
    /// Adds `src` times the (ramping) gain into `out`.
    pub(crate) fn mix(&mut self, out: &mut Buf, src: &Buf, off: usize, len: usize) {
        if self.line.len() == 0 {
            return self.mix_from(out, off, len, |_, k| (src.l[k], src.r[k]));
        }
        self.mix_from(out, off, len, |line, k| line.step(src.l[k], src.r[k]));
    }

    fn mix_from(&mut self, out: &mut Buf, off: usize, len: usize, read: impl Fn(&mut Line, usize) -> (f32, f32)) {
        if self.glide {
            let (mut g, to) = (self.gain.cur, self.gain.target);
            for k in off..off + len {
                g += (to - g) * GAIN_GLIDE;
                let (l, r) = read(&mut self.line, k);
                out.l[k] += l * g;
                out.r[k] += r * g;
            }
            self.gain.cur = g;
            return;
        }
        let (mut g, d) = self.gain.ramp(len);
        for k in off..off + len {
            g += d;
            let (l, r) = read(&mut self.line, k);
            out.l[k] += l * g;
            out.r[k] += r * g;
        }
    }
}

/// How far automated gain moves toward its target each sample (about a
/// 2 ms glide at 48 kHz).
const GAIN_GLIDE: f32 = 0.01;

/// A mixer strip: fader, pan and mute, with an optional gain automation lane.
#[derive(Debug, Clone)]
pub struct Strip {
    /// Fader base value in dB.
    pub gain_db: f32,
    /// Pan.
    pub pan: f32,
    /// Muted (after solo resolution).
    pub mute: bool,
    /// Gain automation in dB; overrides the base value while it has data at the playhead.
    pub gain_lane: Option<Automation>,
    /// The fader of its VCA in dB, on top of its own (0: none).
    pub vca_db: f32,
    /// The VCA's gain automation in dB, in place of `vca_db` while it has
    /// data at the playhead. It plays whatever the launcher does.
    pub vca_lane: Option<Automation>,
    /// Pan automation (-1 to 1); overrides the base pan while it has data at the playhead.
    pub pan_lane: Option<Automation>,
    /// Post-fader peak meter, if anyone is watching.
    pub meter: Option<Arc<Meter>>,
    /// The track's automation comes from the launcher: the arrangement's
    /// lanes are ignored and the launched clip's envelopes play (or, with
    /// none, the base values).
    pub launcher: bool,
    /// The envelopes of the track's clips, for when they are launched.
    pub envelopes: Vec<ClipEnvelope>,
    /// The launched clip whose envelopes play, and the sample it started at.
    playing: Option<(u64, i64)>,
    /// A launch waiting for its sample: the clip (or a stop) and whether
    /// the automation then comes from the launcher.
    pending: Option<(Option<u64>, LaunchAt, bool)>,
    /// What each of the track's automation lanes has launched: one entry
    /// per parameter with automation clips, made when compiled.
    pub lanes: Vec<LaneLaunch>,
    /// The lane keys of the strip's own gain and pan.
    pub gain_key: u64,
    /// See `gain_key`.
    pub pan_key: u64,
    /// The track's automation clips for its gain, in dB.
    pub gain_clips: AutoClips,
    /// The track's automation clips for its pan.
    pub pan_clips: AutoClips,
    gains: (Smooth, Smooth),
    /// Mean square of what went out lately, for the meter.
    ms: (f32, f32),
}

/// What one automation lane of a track has launched in the clip launcher:
/// the automation clip playing (by key, with the sample it started at) and
/// a launch waiting for its sample. A launched automation clip drives its
/// parameter, over the arrangement and over any launched clip's
/// envelopes, until it is stopped or the set goes back to the arrangement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaneLaunch {
    /// The lane's key (its parameter's).
    pub key: u64,
    playing: Option<(u64, i64)>,
    pending: Option<(Option<u64>, LaunchAt)>,
}

impl LaneLaunch {
    /// A lane with nothing launched.
    pub fn new(key: u64) -> LaneLaunch {
        LaneLaunch { key, playing: None, pending: None }
    }

    /// The clip playing at timeline sample `pos` and its start, counting a
    /// launch whose sample has come.
    fn at(&self, pos: i64) -> Option<(u64, i64)> {
        match self.pending {
            Some((clip, at)) if pos >= at.at => clip.map(|c| (c, at.start)),
            _ => self.playing,
        }
    }
}

/// Automation clips for one parameter: their lanes, and where they are
/// placed in the arrangement.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AutoClips {
    /// The clips.
    pub clips: Vec<ClipAuto>,
    /// Their placements, sorted by start.
    pub spans: Vec<AutoSpan>,
}

impl AutoClips {
    /// The value of the clip placed at timeline sample `pos`, if one is.
    pub fn placed(&self, pos: i64) -> Option<f32> {
        span_value(&self.clips, &self.spans, pos)
    }

    /// The value of launched clip `key`, started at `start`, at `pos`.
    pub fn launched(&self, key: u64, start: i64, pos: i64) -> Option<f32> {
        launched_value(&self.clips, key, start, pos)
    }
}

/// The value at timeline sample `pos` of whichever of `clips` is placed
/// there (`spans` index into `clips`).
fn span_value(clips: &[ClipAuto], spans: &[AutoSpan], pos: i64) -> Option<f32> {
    let s = spans.iter().find(|s| s.start <= pos && pos < s.end)?;
    let c = clips.get(s.clip)?;
    let rel = pos - s.start + s.offset;
    let rel = if c.looped {
        rel.rem_euclid(c.len)
    } else if rel >= c.len {
        return None;
    } else {
        rel
    };
    c.auto.value_held(rel)
}

/// The value at `pos` of clip `key` launched at `start`: `None` before it
/// starts and after a one-shot clip ends.
fn launched_value(clips: &[ClipAuto], key: u64, start: i64, pos: i64) -> Option<f32> {
    let c = clips.iter().find(|c| c.key == key)?;
    let rel = pos - start;
    if rel < 0 || (!c.looped && rel >= c.len) {
        return None;
    }
    c.auto.value_held(rel.rem_euclid(c.len))
}

/// A clip's envelopes as a strip plays them once launched: points in
/// samples from the clip's start.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipEnvelope {
    /// The clip's key.
    pub key: u64,
    /// Gain in dB.
    pub gain: Option<Automation>,
    /// Pan, -1 to 1.
    pub pan: Option<Automation>,
    /// The clip's length in samples (at least 1).
    pub len: i64,
    /// Loops with the clip; otherwise plays once.
    pub looped: bool,
}

impl Strip {
    /// A strip with these settings.
    pub fn new(gain_db: f32, pan: f32, mute: bool, gain_lane: Option<Automation>) -> Strip {
        let mut s = Strip {
            gain_db,
            pan,
            mute,
            gain_lane,
            vca_db: 0.0,
            vca_lane: None,
            pan_lane: None,
            meter: None,
            launcher: false,
            envelopes: Vec::new(),
            playing: None,
            pending: None,
            lanes: Vec::new(),
            gain_key: 0,
            pan_key: 0,
            gain_clips: AutoClips::default(),
            pan_clips: AutoClips::default(),
            gains: (Smooth::new(0.0), Smooth::new(0.0)),
            ms: (0.0, 0.0),
        };
        let (l, r) = s.target_gains(None);
        s.gains = (Smooth::new(l), Smooth::new(r));
        s
    }

    /// Puts the strip on a VCA at `db`, with the VCA's gain lane.
    pub fn with_vca(mut self, db: f32, lane: Option<Automation>) -> Strip {
        self.vca_db = db;
        self.vca_lane = lane;
        let (l, r) = self.target_gains(None);
        self.gains = (Smooth::new(l), Smooth::new(r));
        self
    }

    /// Adds a pan automation lane.
    pub fn with_pan_lane(mut self, lane: Option<Automation>) -> Strip {
        self.pan_lane = lane;
        let (l, r) = self.target_gains(None);
        self.gains = (Smooth::new(l), Smooth::new(r));
        self
    }

    /// Adds the envelopes of the track's clips.
    pub fn with_envelopes(mut self, envelopes: Vec<ClipEnvelope>) -> Strip {
        self.envelopes = envelopes;
        self
    }

    /// Adds the track's automation lanes (the keys of every parameter with
    /// automation clips) and the automation clips for its gain and pan.
    pub fn with_auto_lanes(mut self, keys: Vec<u64>, gain: (u64, AutoClips), pan: (u64, AutoClips)) -> Strip {
        self.lanes = keys.into_iter().map(LaneLaunch::new).collect();
        (self.gain_key, self.gain_clips) = gain;
        (self.pan_key, self.pan_clips) = pan;
        let (l, r) = self.target_gains(None);
        self.gains = (Smooth::new(l), Smooth::new(r));
        self
    }

    /// Queues automation clip `clip` (or a stop, with `None`) in the lane
    /// with key `lane` for timeline sample `at`. Returns false if the
    /// track has no such lane.
    pub fn launch_lane(&mut self, lane: u64, clip: Option<u64>, at: impl Into<LaunchAt>) -> bool {
        match self.lanes.iter_mut().find(|l| l.key == lane) {
            Some(l) => {
                l.pending = Some((clip, at.into()));
                true
            }
            None => false,
        }
    }

    /// The automation clip lane `lane` plays at timeline sample `pos`
    /// (its key and start), if one is launched there.
    pub(crate) fn lane_clip(&self, lane: u64, pos: i64) -> Option<(u64, i64)> {
        if lane == 0 {
            return None;
        }
        self.lanes.iter().find(|l| l.key == lane)?.at(pos)
    }

    /// Queues the envelopes of launched clip `clip` (or a stop, with
    /// `None`) for timeline sample `at`; from then the automation comes
    /// from the launcher if `takeover`, else from the arrangement.
    pub fn launch(&mut self, clip: Option<u64>, at: impl Into<LaunchAt>, takeover: bool) {
        self.pending = Some((clip, at.into(), takeover));
    }

    /// Drops the launch waiting: the clip's envelopes', or with `lane` that
    /// lane's.
    pub(crate) fn cancel(&mut self, lane: Option<u64>) {
        match lane {
            None => self.pending = None,
            Some(k) => self.lanes.iter_mut().filter(|l| l.key == k).for_each(|l| l.pending = None),
        }
    }

    /// The transport looped back `by` samples: what the launcher plays
    /// carries on as if it had not.
    pub(crate) fn wrapped(&mut self, by: i64) {
        let back = |p: &mut Option<(u64, i64)>| {
            if let Some((_, start)) = p {
                *start -= by;
            }
        };
        back(&mut self.playing);
        if let Some((_, at, _)) = &mut self.pending {
            *at = at.back(by);
        }
        for l in &mut self.lanes {
            back(&mut l.playing);
            if let Some((_, at)) = &mut l.pending {
                *at = at.back(by);
            }
        }
    }

    /// Plays the arrangement's automation again, dropping any launch.
    pub fn back_to_arrangement(&mut self) {
        self.launcher = false;
        self.playing = None;
        self.pending = None;
        for l in &mut self.lanes {
            l.playing = None;
            l.pending = None;
        }
    }

    /// The launched clip's key and the position inside it at timeline
    /// sample `pos`, while one plays and the automation follows the launcher.
    pub(crate) fn launched_clip(&self, pos: i64) -> Option<(u64, i64)> {
        let (launcher, playing) = self.launcher_at(pos);
        if !launcher {
            return None;
        }
        self.launched_from(playing?, pos).map(|(e, rel)| (e.key, rel))
    }

    /// Whether the automation follows the launcher at timeline sample
    /// `pos`, and the clip launched there with its start, counting a launch
    /// whose sample has come (the strip itself may be behind it, waiting
    /// for its audio).
    pub(crate) fn launcher_at(&self, pos: i64) -> (bool, Option<(u64, i64)>) {
        match self.pending {
            Some((clip, at, takeover)) if pos >= at.at => (takeover, clip.map(|c| (c, at.start))),
            _ => (self.launcher, self.playing),
        }
    }

    /// The launched clip's envelopes and the position inside the clip at
    /// timeline sample `pos`, while one plays.
    fn launched(&self, pos: i64) -> Option<(&ClipEnvelope, i64)> {
        self.launched_from(self.playing?, pos)
    }

    fn launched_from(&self, (key, start): (u64, i64), pos: i64) -> Option<(&ClipEnvelope, i64)> {
        let env = self.envelopes.iter().find(|e| e.key == key)?;
        let rel = pos - start;
        if rel < 0 || (!env.looped && rel >= env.len) {
            return None;
        }
        Some((env, rel.rem_euclid(env.len)))
    }

    /// Gain automation is read this block: the arrangement's lane, or the
    /// launched clip's gain envelope.
    fn gain_automated(&self, pos: i64) -> bool {
        if !self.gain_clips.clips.is_empty() || self.vca_lane.is_some() {
            return true;
        }
        if self.launcher { self.launched(pos).is_some_and(|(e, _)| e.gain.is_some()) } else { self.gain_lane.is_some() }
    }

    /// Attaches a post-fader meter.
    pub fn with_meter(mut self, meter: Arc<Meter>) -> Strip {
        self.meter = Some(meter);
        self
    }

    /// The gains (left, right) wanted at timeline sample `pos`.
    fn target_gains(&self, pos: Option<i64>) -> (f32, f32) {
        self.target_gains_at(pos.map(|p| (p, p)))
    }

    /// [`Strip::target_gains`] with where the arrangement is and where the
    /// launcher is: they differ just after the transport loops, while a
    /// strip behind the playhead still plays the end of the loop. What is
    /// launched has moved with the loop by then, so it is read straight on.
    fn target_gains_at(&self, at: Option<(i64, i64)>) -> (f32, f32) {
        let pos = at.map(|a| a.0);
        if self.mute {
            return (0.0, 0.0);
        }
        let (gain_lane, pan_lane, lane_pos) = match pos {
            Some(_) if self.launcher => match at.and_then(|(_, q)| self.launched(q)) {
                Some((e, rel)) => (e.gain.as_ref(), e.pan.as_ref(), Some(rel)),
                None => (None, None, None),
            },
            p => (self.gain_lane.as_ref(), self.pan_lane.as_ref(), p),
        };
        // a launched automation clip wins, then (playing the arrangement)
        // one placed there, then the lanes above
        let clip = |key: u64, clips: &AutoClips| {
            let (p, q) = at?;
            let launched = self.lane_clip(key, q).and_then(|(k, start)| clips.launched(k, start, q));
            launched.or_else(|| if self.launcher { None } else { clips.placed(p) })
        };
        let db = clip(self.gain_key, &self.gain_clips).unwrap_or_else(|| match (lane_pos, gain_lane) {
            (Some(p), Some(lane)) => lane.value_at(p).unwrap_or(self.gain_db),
            _ => self.gain_db,
        });
        let vca = pos.zip(self.vca_lane.as_ref()).and_then(|(p, l)| l.value_at(p)).unwrap_or(self.vca_db);
        // apart from its own gain: a VCA all the way down is silence
        // however far up the fader is
        let g = if vca == 0.0 { db_to_gain(db) } else { db_to_gain(db) * db_to_gain(vca) };
        let pan = clip(self.pan_key, &self.pan_clips).unwrap_or_else(|| match (lane_pos, pan_lane) {
            (Some(p), Some(lane)) => lane.value_at(p).unwrap_or(self.pan),
            _ => self.pan,
        });
        // equal-power pan
        let a = (pan.clamp(-1.0, 1.0) + 1.0) * core::f32::consts::FRAC_PI_4;
        (g * a.cos() * core::f32::consts::SQRT_2, g * a.sin() * core::f32::consts::SQRT_2)
    }

    /// Processes `b[off..off + len]` with the playhead at `playhead` while
    /// playing; `behind` says where in the song the audio then is.
    fn process(&mut self, b: &mut Buf, off: usize, len: usize, playhead: Option<i64>, behind: Behind) {
        let pos = playhead.map(|p| behind.at(p));
        // where the launcher is (see `target_gains_at`)
        let head = playhead.map(|p| p - behind.lat);
        // automated gain is read every sample and followed by a per-sample
        // glide (so jumps, at a hold point or a lane's ends, do not click),
        // which makes a render come out the same whatever the block sizes
        if let (Some(p), Some((clip, at, takeover))) = (head, self.pending)
            && p + len as i64 > at.at
        {
            // a launch lands this block
            self.pending = None;
            self.launcher = takeover;
            self.playing = clip.filter(|k| self.envelopes.iter().any(|e| e.key == *k)).map(|k| (k, at.start));
        }
        if let Some(p) = head {
            for l in &mut self.lanes {
                if let Some((clip, at)) = l.pending
                    && at.at <= p
                {
                    l.pending = None;
                    l.playing = clip.map(|c| (c, at.start));
                }
            }
        }
        if let (Some(from), Some(p), false) = (playhead, head, self.mute)
            && self.gain_automated(p)
        {
            let (mut gl, mut gr) = (self.gains.0.cur, self.gains.1.cur);
            for (k, i) in (off..off + len).enumerate() {
                let p = from + k as i64;
                let (tl, tr) = self.target_gains_at(Some((behind.at(p), p - behind.lat)));
                gl += (tl - gl) * GAIN_GLIDE;
                gr += (tr - gr) * GAIN_GLIDE;
                b.l[i] *= gl;
                b.r[i] *= gr;
            }
            self.gains.0 = Smooth::new(gl);
            self.gains.1 = Smooth::new(gr);
            return;
        }
        let (tl, tr) = self.target_gains_at(pos.zip(head));
        self.gains.0.set(tl);
        self.gains.1.set(tr);
        let (mut gl, dl) = self.gains.0.ramp(len);
        let (mut gr, dr) = self.gains.1.ramp(len);
        for i in off..off + len {
            gl += dl;
            gr += dr;
            b.l[i] *= gl;
            b.r[i] *= gr;
        }
    }

    /// Reads what it put out into its meter.
    fn measure(&mut self, b: &Buf, off: usize, len: usize, sr: f32) {
        let Some(m) = &self.meter else { return };
        let level = |x: &[f32]| x.iter().fold((0f32, 0f32), |(p, s), v| (p.max(v.abs()), s + v * v));
        let ((pl, sl), (pr, sr_)) = (level(&b.l[off..off + len]), level(&b.r[off..off + len]));
        m.record(pl, pr);
        let n = len.max(1) as f32;
        let k = 1.0 - (-n / (RMS_SECS * sr)).exp();
        for (ms, s) in [(&mut self.ms.0, sl), (&mut self.ms.1, sr_)] {
            let s = s / n;
            *ms += (if s.is_finite() { s } else { 0.0 } - *ms) * k;
        }
        m.set_rms(self.ms.0.sqrt(), self.ms.1.sqrt());
    }
}

/// Converts decibels to linear gain; -inf below -120 dB.
pub fn db_to_gain(db: f32) -> f32 {
    if db <= -120.0 { 0.0 } else { 10f32.powf(db / 20.0) }
}

/// What a node does after summing its inputs.
#[derive(Debug, Clone)]
pub enum NodeKind {
    /// Sums inputs only (groups, returns, master bus).
    Sum,
    /// A mixer strip.
    Strip(Box<Strip>),
    /// A built-in test synth playing note events.
    Synth(Box<Synth>),
    /// A patch, drum rack or sampler playing note events.
    Instrument(Box<crate::Instrument>),
    /// A track's fx grid, processing its input in place.
    Fx(Box<crate::Fx>),
    /// A track's audio clips.
    Audio(Box<crate::AudioPlayer>),
    /// A track's live input.
    Monitor(Box<crate::Monitor>),
}

/// Louder than this (+120 dB) out of a node means something ran away. Every
/// gain on a track turned up at once stays under it.
const RUNAWAY: f32 = 1e6;

/// Nodes shut off because what they put out was no sound any more, for the
/// control thread to see. A schedule and its copies share one.
#[derive(Debug, Default)]
pub struct Alarm {
    shut: AtomicU32,
    node: [AtomicU64; 2],
}

impl Alarm {
    fn raise(&self, id: NodeId) {
        self.node[0].store(id.0 as u64, Ordering::Relaxed);
        self.node[1].store((id.0 >> 64) as u64, Ordering::Relaxed);
        self.shut.fetch_add(1, Ordering::Release);
    }

    /// The node shut off last, if any was since the last call.
    pub fn take(&self) -> Option<NodeId> {
        (self.shut.swap(0, Ordering::Acquire) > 0).then(|| {
            let [lo, hi] = [0, 1].map(|i| self.node[i].load(Ordering::Relaxed) as u128);
            NodeId(lo | (hi << 64))
        })
    }
}

/// A node in the schedule.
#[derive(Debug, Clone)]
pub struct Node {
    /// It ran away or failed: silent until a new schedule replaces it, which
    /// then starts it afresh.
    shut: bool,
    alarm: Arc<Alarm>,
    pub(crate) id: NodeId,
    pub(crate) kind: NodeKind,
    pub(crate) inputs: Vec<Input>,
    /// How late its summed inputs are, in samples.
    lat: usize,
}

impl Node {
    /// Processes the summed inputs in `out` for one job. A node that puts
    /// out something that is not a number, or far too much, or panics, is
    /// shut off: on its own it would spoil every node after it for good.
    pub(crate) fn process(&mut self, out: &mut Buf, input: &Buf, job: Job, sr: f64) {
        let span = job.off..job.off + job.len;
        if !self.shut {
            let ran = catch_unwind(AssertUnwindSafe(|| self.run(out, input, job, sr))).is_ok();
            // a fader or a bus only passes on what others made
            let made = !matches!(self.kind, NodeKind::Sum | NodeKind::Strip(_));
            // (a comparison with NaN is false)
            let sane = |x: &[f32]| !made || x.iter().all(|v| v.abs() < RUNAWAY);
            if ran && sane(&out.l[span.clone()]) && sane(&out.r[span.clone()]) {
                return;
            }
            self.shut = true;
            self.alarm.raise(self.id);
        }
        out.l[span.clone()].fill(0.0);
        out.r[span].fill(0.0);
    }

    fn run(&mut self, out: &mut Buf, input: &Buf, job: Job, sr: f64) {
        let Job { off, len, pos, recording, wrap, song } = job;
        // a node that hears its input late is told where that was
        let song = song.moved(-(self.lat as f64), sr);
        match &mut self.kind {
            NodeKind::Sum => {}
            NodeKind::Strip(s) => {
                s.process(out, off, len, pos, Behind { lat: self.lat as i64, wrap });
                s.measure(out, off, len, sr as f32);
            }
            NodeKind::Synth(s) => s.process(out, off, len, pos, sr),
            NodeKind::Instrument(s) => s.process(out, off, len, pos, sr, &song),
            NodeKind::Fx(s) => s.process(out, off, len, &song),
            NodeKind::Audio(s) => s.process(out, off, len, pos, sr),
            NodeKind::Monitor(s) => s.process(out, input, off, len, pos.is_some(), recording),
        }
    }
}

/// Why a schedule could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    /// Two nodes share an id.
    DuplicateId(NodeId),
    /// An input or the output names a node that does not exist.
    UnknownNode(NodeId),
    /// The nodes form a cycle.
    Cycle,
}

impl core::fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ScheduleError::DuplicateId(id) => write!(f, "duplicate node {:x}", id.0),
            ScheduleError::UnknownNode(id) => write!(f, "unknown node {:x}", id.0),
            ScheduleError::Cycle => write!(f, "schedule has a cycle"),
        }
    }
}

impl std::error::Error for ScheduleError {}

struct Pending {
    id: NodeId,
    kind: NodeKind,
    inputs: Vec<(NodeId, f32)>,
}

/// Collects nodes in any order; [`ScheduleBuilder::build`] sorts them.
pub struct ScheduleBuilder {
    autos: Vec<ParamAuto>,
    rows: Vec<TrackRows>,
    mods: Vec<ParamMod>,
    sources: Vec<f32>,
    nodes: Vec<Pending>,
    clicks: crate::ClickGrid,
    sample_rate: f64,
    max_block: usize,
}

impl ScheduleBuilder {
    /// A builder for a schedule at `sample_rate` processing at most `max_block` frames at once.
    pub fn new(sample_rate: f64, max_block: usize) -> ScheduleBuilder {
        ScheduleBuilder {
            autos: Vec::new(),
            rows: Vec::new(),
            mods: Vec::new(),
            sources: Vec::new(),
            nodes: Vec::new(),
            clicks: crate::ClickGrid::default(),
            sample_rate,
            max_block: max_block.max(1),
        }
    }

    /// The sample rate this schedule is built for.
    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    /// Adds a node fed by `inputs` (source id, linear gain).
    pub fn node(&mut self, id: NodeId, kind: NodeKind, inputs: Vec<(NodeId, f32)>) -> &mut Self {
        self.nodes.push(Pending { id, kind, inputs });
        self
    }

    /// Adds a parameter driven by clip lanes.
    pub fn param_auto(&mut self, a: ParamAuto) -> &mut Self {
        self.autos.push(a);
        self
    }

    /// Adds a track's rows: where its modules work.
    pub fn rows(&mut self, r: TrackRows) -> &mut Self {
        self.rows.push(r);
        self
    }

    /// Adds a modulation source (a macro) with its current value, and
    /// returns its index for [`Param::ModSource`] and [`ParamMod::with_term`].
    pub fn mod_source(&mut self, value: f32) -> u16 {
        self.sources.push(value);
        (self.sources.len() - 1) as u16
    }

    /// Adds a modulated parameter.
    pub fn param_mod(&mut self, m: ParamMod) -> &mut Self {
        self.mods.push(m);
        self
    }

    /// Where the metronome clicks.
    pub fn clicks(&mut self, grid: crate::ClickGrid) -> &mut Self {
        self.clicks = grid;
        self
    }

    /// Leaves out every node that none of `ids` depends on, and what drives
    /// only those.
    pub fn keep(&mut self, ids: &[NodeId]) -> &mut Self {
        let at: std::collections::HashMap<NodeId, usize> =
            self.nodes.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
        let mut kept = std::collections::HashSet::new();
        let mut todo = ids.to_vec();
        while let Some(id) = todo.pop() {
            if let Some(&i) = at.get(&id)
                && kept.insert(id)
            {
                todo.extend(self.nodes[i].inputs.iter().map(|(src, _)| *src));
            }
        }
        self.nodes.retain(|p| kept.contains(&p.id));
        self.mods.retain(|m| kept.contains(&m.node));
        self.autos.retain(|a| matches!(a.param, Param::ModSource(_)) || kept.contains(&a.node));
        for r in &mut self.rows {
            r.rows.retain(|r| r.seats.iter().all(|s| kept.contains(&s.node)));
        }
        self
    }

    /// Sorts nodes into dependency order and allocates every buffer.
    /// `output` is the node whose buffer goes to the device.
    pub fn build(self, output: NodeId) -> Result<Schedule, ScheduleError> {
        let n = self.nodes.len();
        let mut ids: Vec<(NodeId, usize)> = self.nodes.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
        ids.sort();
        if let Some(w) = ids.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(ScheduleError::DuplicateId(w[0].0));
        }
        let find = |id: NodeId| ids.binary_search_by(|(k, _)| k.cmp(&id)).map(|i| ids[i].1);
        // Kahn's algorithm; ties broken by insertion order for determinism
        let mut indeg = vec![0usize; n];
        let mut users: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, p) in self.nodes.iter().enumerate() {
            for (src, _) in &p.inputs {
                let s = find(*src).map_err(|_| ScheduleError::UnknownNode(*src))?;
                users[s].push(i);
                indeg[i] += 1;
            }
        }
        let out_old = find(output).map_err(|_| ScheduleError::UnknownNode(output))?;
        let mut ready: std::collections::BTreeSet<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
        let mut order = Vec::with_capacity(n);
        while let Some(i) = ready.pop_first() {
            order.push(i);
            for &u in &users[i] {
                indeg[u] -= 1;
                if indeg[u] == 0 {
                    ready.insert(u);
                }
            }
        }
        if order.len() != n {
            return Err(ScheduleError::Cycle);
        }
        // group the dependency order into tasks for the worker threads
        let mut kahn_index = vec![0usize; n];
        for (k, &old) in order.iter().enumerate() {
            kahn_index[old] = k;
        }
        let kahn_inputs: Vec<Vec<usize>> = order
            .iter()
            .map(|&old| {
                self.nodes[old].inputs.iter().map(|(src, _)| kahn_index[find(*src).expect("checked")]).collect()
            })
            .collect();
        let (planned, tasks) = crate::parallel::plan(&kahn_inputs);
        let order: Vec<usize> = planned.iter().map(|&k| order[k]).collect();
        let mut new_index = vec![0usize; n];
        for (new, &old) in order.iter().enumerate() {
            new_index[old] = new;
        }
        let mut slots: Vec<Option<Pending>> = self.nodes.into_iter().map(Some).collect();
        let alarm = Arc::new(Alarm::default());
        let mut nodes: Vec<Node> = order
            .iter()
            .map(|&old| {
                let p = slots[old].take().expect("each node once");
                let inputs = p
                    .inputs
                    .iter()
                    .map(|(src, g)| Input {
                        src: new_index[find(*src).expect("checked")],
                        id: *src,
                        gain: Smooth::new(*g),
                        glide: false,
                        line: Line::default(),
                    })
                    .collect();
                Node { shut: false, alarm: alarm.clone(), id: p.id, kind: p.kind, inputs, lat: 0 }
            })
            .collect();
        let mut by_id: Vec<(NodeId, u32)> = nodes.iter().enumerate().map(|(i, n)| (n.id, i as u32)).collect();
        by_id.sort();
        for a in &self.autos {
            if let Param::InputDb(k) = a.param
                && let Ok(i) = by_id.binary_search_by(|(id, _)| id.cmp(&a.node))
                && let Some(inp) = nodes[by_id[i].1 as usize].inputs.get_mut(k as usize)
            {
                inp.glide = true;
            }
        }
        // each node waits for its latest input
        let mut late = vec![0usize; n];
        for i in 0..n {
            let node = &mut nodes[i];
            node.lat = node.inputs.iter().map(|inp| late[inp.src]).max().unwrap_or(0);
            for inp in &mut node.inputs {
                inp.line = Line::new(node.lat - late[inp.src]);
            }
            late[i] = node.lat
                + match &node.kind {
                    NodeKind::Fx(f) => f.latency(),
                    NodeKind::Instrument(i) => i.latency(),
                    _ => 0,
                };
        }
        let lat_of = |id: NodeId| by_id.binary_search_by(|(k, _)| k.cmp(&id)).map(|i| nodes[by_id[i].1 as usize].lat);
        let mut autos = self.autos;
        for a in &mut autos {
            // a macro moves with the earliest knob it drives
            a.lat = match a.param {
                Param::ModSource(s) => {
                    let driven = self.mods.iter().filter(|m| m.terms[..m.n].iter().any(|t| t.0 == s));
                    driven.filter_map(|m| lat_of(m.node).ok()).min()
                }
                _ => lat_of(a.node).ok(),
            }
            .unwrap_or(0) as i64;
        }
        let mut rows = self.rows;
        for r in rows.iter_mut().flat_map(|t| &mut t.rows) {
            for (seat, told) in r.seats.iter().zip(&mut r.told) {
                let Ok(i) = by_id.binary_search_by(|(k, _)| k.cmp(&seat.node)) else { continue };
                let node = &nodes[by_id[i].1 as usize];
                let own = if let NodeKind::Fx(f) = &node.kind { f.late(seat.slot as usize) } else { 0 };
                told.0 = (node.lat + own) as i64;
            }
        }
        let latency = late[new_index[out_old]];
        Ok(Schedule {
            alarm,
            autos,
            rows,
            latency,
            click_line: Line::new(latency),
            wrap: None,
            mods: self.mods,
            sources: self.sources,
            mods_dirty: true,
            graph: Arc::new(Graph::new(nodes, tasks, self.max_block, self.sample_rate)),
            by_id,
            output: new_index[out_old],
            song: self.clicks.transport(0, self.sample_rate),
            clicks: self.clicks,
            sample_rate: self.sample_rate,
            max_block: self.max_block,
        })
    }
}

/// How often lane-driven parameters are set, in timeline samples.
pub const AUTO_STEP: i64 = 64;
// the lane grid also keeps jobs within the fx-to-patch and bus delays
const _: () = assert!(AUTO_STEP as usize <= crate::BACK_DELAY);
const _: () = assert!(AUTO_STEP as usize <= crate::BUS_DELAY);

/// A clip's lane for one parameter, as a [`ParamAuto`] plays it: points
/// in samples from the clip's start.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipAuto {
    /// The clip's key.
    pub key: u64,
    /// The lane, in the engine parameter's own units.
    pub auto: Automation,
    /// The clip's length in samples (at least 1).
    pub len: i64,
    /// Loops with the clip.
    pub looped: bool,
}

/// Where a clip with a lane is placed in the arrangement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoSpan {
    /// First timeline sample.
    pub start: i64,
    /// Timeline sample after the last.
    pub end: i64,
    /// Samples into the clip at `start`.
    pub offset: i64,
    /// Index into [`ParamAuto::clips`].
    pub clip: usize,
}

/// A node parameter driven by its track's clip lanes: while a clip with a
/// lane plays (placed in the arrangement, or launched when the track's
/// automation follows the launcher) the parameter follows the lane, held
/// flat before its first point and after its last; when none plays it
/// returns to the arrangement's lane for it, if there is one (held flat
/// before its first point and after its last), else to `base`. Set once
/// per block.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamAuto {
    /// The track's strip, which knows what the launcher plays.
    pub strip: NodeId,
    /// The node and parameter driven.
    pub node: NodeId,
    /// See `node`.
    pub param: Param,
    /// The value with no lane playing.
    pub base: f32,
    /// The track's clips with a lane for this parameter.
    pub clips: Vec<ClipAuto>,
    /// Their placements, sorted by start.
    pub spans: Vec<AutoSpan>,
    /// The arrangement's automation lane for the parameter, in its units:
    /// it plays wherever no clip lane does, unless the track's automation
    /// follows the launcher.
    pub lane: Option<Automation>,
    /// The key of the parameter's automation lane in the launcher (0: none).
    pub lane_key: u64,
    /// How far behind the playhead the node's audio is, in samples.
    lat: i64,
    /// The value last set, while a lane plays.
    last: Option<f32>,
}

impl ParamAuto {
    /// A driven parameter with no last value yet.
    pub fn new(
        strip: NodeId,
        node: NodeId,
        param: Param,
        base: f32,
        clips: Vec<ClipAuto>,
        spans: Vec<AutoSpan>,
    ) -> ParamAuto {
        ParamAuto { strip, node, param, base, clips, spans, lane: None, lane_key: 0, lat: 0, last: None }
    }

    /// The same, with the arrangement's lane for the parameter.
    pub fn with_lane(mut self, lane: Option<Automation>) -> ParamAuto {
        self.lane = lane;
        self
    }

    /// The same, with the key of the parameter's launcher lane.
    pub fn with_lane_key(mut self, key: u64) -> ParamAuto {
        self.lane_key = key;
        self
    }

    /// The lane's value at timeline sample `pos`, given what the strip's
    /// launcher plays: the automation clip launched in the parameter's own
    /// lane (`lane_clip`: its key and start) wins over everything. `head`
    /// is where the launcher is (see [`Strip::target_gains_at`]).
    fn value(
        &self,
        pos: i64,
        head: i64,
        launched: Option<(u64, i64)>,
        launcher: bool,
        lane_clip: Option<(u64, i64)>,
    ) -> Option<f32> {
        if let Some((key, start)) = lane_clip
            && let Some(v) = launched_value(&self.clips, key, start, head)
        {
            return Some(v);
        }
        if launcher {
            let (key, rel) = launched?;
            return self.clips.iter().find(|c| c.key == key)?.auto.value_held(rel);
        }
        span_value(&self.clips, &self.spans, pos).or_else(|| self.lane.as_ref()?.value_held(pos))
    }
}

/// Most modulation terms on one parameter.
pub const MOD_TERMS: usize = 16;

/// How a knob position (0 to 1) maps to a parameter's value, the way the
/// document's parameter specs map it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModCurve {
    /// Value at position 0.
    pub min: f32,
    /// Value at position 1.
    pub max: f32,
    /// Exponential (frequencies and times) rather than linear.
    pub log: bool,
    /// Whole numbers only (choices, notes, semitones).
    pub whole: bool,
}

impl ModCurve {
    /// The value at knob position `pos`, unrounded (whole numbers still
    /// round): for signal-rate modulation.
    pub fn raw(&self, pos: f32) -> f32 {
        let k = pos.clamp(0.0, 1.0);
        let v = if self.log { self.min * (self.max / self.min).powf(k) } else { self.min + k * (self.max - self.min) };
        if self.whole { v.round() } else { v }
    }

    /// The knob position of value `v`, 0 to 1.
    pub fn pos(&self, v: f32) -> f32 {
        let k = if self.log {
            if self.min <= 0.0 || v <= 0.0 { 0.0 } else { (v / self.min).ln() / (self.max / self.min).ln() }
        } else if self.max == self.min {
            0.0
        } else {
            (v - self.min) / (self.max - self.min)
        };
        if k.is_finite() { k.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// The value at knob position `pos`, rounded as the document rounds it.
    pub fn at(&self, pos: f64) -> f32 {
        let k = pos.clamp(0.0, 1.0) as f32;
        let v = if self.log { self.min * (self.max / self.min).powf(k) } else { self.min + k * (self.max - self.min) };
        if self.whole {
            v.round()
        } else if self.log {
            let mag = 10f32.powf(v.abs().log10().floor() - 2.0);
            (v / mag).round() * mag
        } else {
            (v * 100.0).round() / 100.0
        }
    }
}

/// A node parameter whose value is its base knob position plus the sum of
/// its modulation terms (each a source times a depth), mapped through its
/// curve. Set on the automation grid, whenever a source has changed.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamMod {
    /// The node and parameter driven.
    pub node: NodeId,
    /// See `node`.
    pub param: Param,
    /// Base knob position, 0 to 1.
    pub base: f32,
    /// Position to value.
    pub curve: ModCurve,
    terms: [(u16, f32); MOD_TERMS],
    n: usize,
    last: Option<f32>,
}

impl ParamMod {
    /// A parameter at knob position `base` with no modulation yet.
    pub fn new(node: NodeId, param: Param, base: f32, curve: ModCurve) -> ParamMod {
        ParamMod { node, param, base, curve, terms: [(0, 0.0); MOD_TERMS], n: 0, last: None }
    }

    /// The same, with source `source` moving it by `depth` (knob travel per
    /// unit of source); terms past [`MOD_TERMS`] are dropped.
    pub fn with_term(mut self, source: u16, depth: f32) -> ParamMod {
        if self.n < MOD_TERMS {
            self.terms[self.n] = (source, depth);
            self.n += 1;
        }
        self
    }

    /// Its value with `sources` as they stand.
    pub fn value(&self, sources: &[f32]) -> f32 {
        let mut pos = self.base;
        for &(s, d) in &self.terms[..self.n] {
            pos += d * sources.get(s as usize).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        }
        self.curve.at(pos as f64)
    }
}

/// A compiled, ready-to-run schedule. Built off the audio thread; running it
/// never allocates.
#[derive(Debug)]
pub struct Schedule {
    alarm: Arc<Alarm>,
    autos: Vec<ParamAuto>,
    /// Where the modules with rows work, track by track.
    rows: Vec<TrackRows>,
    mods: Vec<ParamMod>,
    /// Modulation source values, by index.
    sources: Vec<f32>,
    /// A source changed since the modulated parameters were last set.
    mods_dirty: bool,
    /// Nodes and buffers, shared with worker threads during a job.
    graph: Arc<Graph>,
    by_id: Vec<(NodeId, u32)>,
    output: usize,
    clicks: crate::ClickGrid,
    /// Where the song last was.
    song: Transport,
    /// How late the output is, in samples, and the metronome's wait for it.
    latency: usize,
    pub(crate) click_line: Line,
    /// The loop the playhead last came back round.
    pub(crate) wrap: Option<(i64, i64)>,
    sample_rate: f64,
    max_block: usize,
}

impl Clone for Schedule {
    /// A copy with its own nodes and state (the graph is not shared).
    fn clone(&self) -> Schedule {
        Schedule {
            alarm: self.alarm.clone(),
            autos: self.autos.clone(),
            rows: self.rows.clone(),
            mods: self.mods.clone(),
            sources: self.sources.clone(),
            mods_dirty: self.mods_dirty,
            graph: Arc::new((*self.graph).clone()),
            by_id: self.by_id.clone(),
            output: self.output,
            clicks: self.clicks.clone(),
            song: self.song,
            latency: self.latency,
            click_line: self.click_line.clone(),
            wrap: self.wrap,
            sample_rate: self.sample_rate,
            max_block: self.max_block,
        }
    }
}

impl Schedule {
    /// The graph, exclusively: between jobs only this schedule holds it.
    fn graph_mut(&mut self) -> &mut Graph {
        Arc::get_mut(&mut self.graph).expect("no job holds the graph between blocks")
    }

    /// Node `i`, exclusively.
    fn node_mut(&mut self, i: usize) -> &mut Node {
        self.graph_mut().nodes[i].get_mut().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every node, exclusively.
    fn nodes_mut(&mut self) -> impl Iterator<Item = &mut Node> {
        self.graph_mut().nodes.iter_mut().map(|m| m.get_mut().unwrap_or_else(PoisonError::into_inner))
    }

    /// Number of tasks (chains of nodes run in one go) worker threads
    /// share out.
    pub fn tasks(&self) -> usize {
        self.graph.tasks.len()
    }

    /// Where the device input of the next run goes.
    pub(crate) fn input_mut(&mut self) -> &mut Buf {
        self.graph_mut().input.get_mut().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the metronome clicks.
    pub fn click_grid(&self) -> &crate::ClickGrid {
        &self.clicks
    }

    /// The sample rate it was built for.
    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    /// Tells which node was shut off, on this schedule or a copy of it.
    pub fn alarm(&self) -> &Alarm {
        &self.alarm
    }

    /// Shows the ports its tracks can show in `probes`; its copies do too.
    /// Until then it shows none, so a render never writes into pictures of
    /// what plays.
    pub fn set_probes(&mut self, probes: &Arc<crate::Probes>) {
        for n in self.nodes_mut() {
            match &mut n.kind {
                NodeKind::Instrument(i) => i.set_probes(probes),
                NodeKind::Fx(f) => f.set_probes(probes),
                _ => {}
            }
        }
    }

    /// How late its output is, in samples: every track is held back to
    /// line up with the one whose modules look furthest ahead.
    pub fn latency(&self) -> usize {
        self.latency
    }

    /// The largest block it processes in one go.
    pub fn max_block(&self) -> usize {
        self.max_block
    }

    /// Number of nodes.
    pub fn len(&self) -> usize {
        self.graph.nodes.len()
    }

    /// Whether it has no nodes.
    pub fn is_empty(&self) -> bool {
        self.graph.nodes.is_empty()
    }

    /// Node ids in processing order.
    pub fn order(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.graph.nodes.iter().map(|n| n.lock().unwrap_or_else(PoisonError::into_inner).id)
    }

    fn index_of(&self, id: NodeId) -> Option<usize> {
        self.by_id.binary_search_by(|(k, _)| k.cmp(&id)).ok().map(|i| self.by_id[i].1 as usize)
    }

    /// Sets a parameter. Returns false if the node or parameter does not exist.
    pub fn set_param(&mut self, id: NodeId, p: Param, v: f32) -> bool {
        if let Param::ModSource(s) = p {
            return match self.sources.get_mut(s as usize) {
                Some(x) => {
                    if *x != v {
                        *x = v;
                        self.mods_dirty = true;
                    }
                    true
                }
                None => false,
            };
        }
        let Some(i) = self.index_of(id) else { return false };
        let node = self.node_mut(i);
        match (&mut node.kind, p) {
            (_, Param::InputGain(k)) => match node.inputs.get_mut(k as usize) {
                Some(inp) => inp.gain.set(v),
                None => return false,
            },
            (_, Param::InputDb(k)) => match node.inputs.get_mut(k as usize) {
                Some(inp) => inp.gain.set(db_to_gain(v)),
                None => return false,
            },
            (NodeKind::Strip(s), Param::GainDb) => s.gain_db = v,
            (NodeKind::Strip(s), Param::VcaDb) => s.vca_db = v,
            (NodeKind::Strip(s), Param::Pan) => s.pan = v,
            (NodeKind::Strip(s), Param::Mute) => s.mute = v > 0.5,
            (NodeKind::Synth(s), Param::Synth(sp)) => s.set_param(sp, v),
            (NodeKind::Instrument(s), Param::Module { slot, index }) => return s.set_param(slot, index, v),
            (NodeKind::Fx(s), Param::Module { slot, index }) => return s.set_param(slot, index, v),
            (NodeKind::Monitor(s), Param::InputChannel) => s.channel = crate::InputChannel::from_index(v),
            _ => return false,
        }
        true
    }

    /// Takes over per-node state (voices, smoothed gains) from the schedule
    /// it replaces, matching nodes by id. Allocation-free.
    pub fn adopt_state(&mut self, old: &mut Schedule) {
        self.click_line.adopt(&mut old.click_line);
        self.song = old.song;
        self.wrap = old.wrap;
        for t in &mut self.rows {
            if let Some(o) = old.rows.iter().find(|o| o.players == t.players) {
                t.adopt(o);
            }
        }
        let (mut a, mut b) = (0, 0);
        while a < self.by_id.len() && b < old.by_id.len() {
            let (ia, ib) = (self.by_id[a], old.by_id[b]);
            match ia.0.cmp(&ib.0) {
                core::cmp::Ordering::Less => a += 1,
                core::cmp::Ordering::Greater => b += 1,
                core::cmp::Ordering::Equal => {
                    let (n, o) = (self.node_mut(ia.1 as usize), old.node_mut(ib.1 as usize));
                    for inp in &mut n.inputs {
                        // a send carries on from the level it was at
                        if let Some(was) = o.inputs.iter_mut().find(|x| x.id == inp.id) {
                            inp.gain.cur = was.gain.cur;
                            inp.line.adopt(&mut was.line);
                        }
                    }
                    if o.shut {
                        // whatever broke is left behind; what plays is not
                        match (&mut n.kind, &mut o.kind) {
                            (NodeKind::Synth(n), NodeKind::Synth(o)) => n.seq_mut().adopt(o.seq_mut()),
                            (NodeKind::Instrument(n), NodeKind::Instrument(o)) => n.seq_mut().adopt(o.seq_mut()),
                            _ => {}
                        }
                        a += 1;
                        b += 1;
                        continue;
                    }
                    match (&mut n.kind, &mut o.kind) {
                        (NodeKind::Synth(n), NodeKind::Synth(o)) => n.adopt(o),
                        (NodeKind::Instrument(n), NodeKind::Instrument(o)) => n.adopt(o),
                        (NodeKind::Fx(n), NodeKind::Fx(o)) => n.adopt(o),
                        (NodeKind::Monitor(n), NodeKind::Monitor(o)) => n.adopt(o),
                        (NodeKind::Strip(n), NodeKind::Strip(o)) => {
                            n.gains = o.gains;
                            n.ms = o.ms;
                            n.launcher = o.launcher;
                            n.playing = o.playing;
                            n.pending = o.pending;
                            for l in &mut n.lanes {
                                if let Some(ol) = o.lanes.iter().find(|x| x.key == l.key) {
                                    *l = *ol;
                                }
                            }
                        }
                        (NodeKind::Audio(n), NodeKind::Audio(o)) => n.adopt(o),
                        _ => {}
                    }
                    a += 1;
                    b += 1;
                }
            }
        }
    }

    /// The rows of the track whose clips node `id` plays.
    fn rows_of(&mut self, id: NodeId) -> impl Iterator<Item = &mut TrackRows> {
        self.rows.iter_mut().filter(move |t| t.players.contains(&id))
    }

    /// Queues session clip `clip` (or a stop, with `None`) on node `id` (an
    /// instrument or an audio player) for timeline sample `at`. Returns
    /// false if the node plays no such clip.
    pub fn launch(&mut self, id: NodeId, clip: Option<u64>, at: impl Into<LaunchAt>) -> bool {
        let at = at.into();
        self.rows_of(id).for_each(|t| t.launch(clip, at));
        let Some(i) = self.index_of(id) else { return false };
        match &mut self.node_mut(i).kind {
            NodeKind::Synth(s) => s.seq_mut().launch(clip, at),
            NodeKind::Instrument(s) => s.seq_mut().launch(clip, at),
            NodeKind::Audio(a) => a.launch(clip, at),
            _ => false,
        }
    }

    /// Drops the launch or stop waiting on node `id`: an instrument's or
    /// audio player's clip, a strip's clip envelopes, or with `lane` that
    /// automation lane's clip. Returns false if the node launches nothing.
    pub fn cancel_launch(&mut self, id: NodeId, lane: Option<u64>) -> bool {
        self.rows_of(id).for_each(TrackRows::cancel);
        let Some(i) = self.index_of(id) else { return false };
        match &mut self.node_mut(i).kind {
            NodeKind::Synth(s) => s.seq_mut().cancel(),
            NodeKind::Instrument(s) => s.seq_mut().cancel(),
            NodeKind::Audio(a) => a.cancel(),
            NodeKind::Strip(s) => s.cancel(lane),
            _ => return false,
        }
        true
    }

    /// The transport looped back from the end of `range` to its start:
    /// what is launched, or waiting to be, moves back with it.
    pub(crate) fn wrapped(&mut self, range: (i64, i64)) {
        self.wrap = Some(range);
        let by = range.1 - range.0;
        self.rows.iter_mut().for_each(|t| t.wrapped(by));
        for n in self.nodes_mut() {
            match &mut n.kind {
                NodeKind::Synth(s) => s.seq_mut().wrapped(by),
                NodeKind::Instrument(s) => s.seq_mut().wrapped(by),
                NodeKind::Audio(a) => a.wrapped(by),
                NodeKind::Strip(s) => s.wrapped(by),
                _ => {}
            }
        }
    }

    /// Queues automation clip `clip` (or a stop) in lane `lane` of strip
    /// node `id` for timeline sample `at`; see [`Strip::launch_lane`].
    pub fn launch_lane(&mut self, id: NodeId, lane: u64, clip: Option<u64>, at: impl Into<LaunchAt>) -> bool {
        let Some(i) = self.index_of(id) else { return false };
        match &mut self.node_mut(i).kind {
            NodeKind::Strip(s) => s.launch_lane(lane, clip, at),
            _ => false,
        }
    }

    /// Queues a launched clip's envelopes (or a stop) on strip node `id`
    /// for timeline sample `at`; see [`Strip::launch`]. Returns false if the
    /// node is not a strip.
    pub fn launch_envelopes(&mut self, id: NodeId, clip: Option<u64>, at: impl Into<LaunchAt>, takeover: bool) -> bool {
        let Some(i) = self.index_of(id) else { return false };
        match &mut self.node_mut(i).kind {
            NodeKind::Strip(s) => s.launch(clip, at, takeover),
            _ => return false,
        }
        true
    }

    /// Hands one of a track's nodes to the launcher (`launcher`) from
    /// timeline sample `at`, or back to the arrangement: an instrument
    /// stops its arrangement notes (and plays only launched clips), an
    /// audio player fades its arrangement audio out, a strip ignores its
    /// arrangement automation. Returns false if the node is not one of those.
    pub fn source(&mut self, id: NodeId, launcher: bool, at: i64) -> bool {
        self.rows_of(id).for_each(|t| if launcher { t.follow(at.into()) } else { t.back_to_arrangement() });
        let Some(i) = self.index_of(id) else { return false };
        match &mut self.node_mut(i).kind {
            NodeKind::Synth(s) if launcher => {
                if !s.seq_mut().following() {
                    s.seq_mut().launch(None, at);
                }
            }
            NodeKind::Instrument(s) if launcher => {
                if !s.seq_mut().following() {
                    s.seq_mut().launch(None, at);
                }
            }
            NodeKind::Synth(s) => {
                if s.seq_mut().back_to_arrangement() {
                    s.release_all();
                }
            }
            NodeKind::Instrument(s) => {
                if s.seq_mut().back_to_arrangement() {
                    s.release_all();
                }
            }
            NodeKind::Audio(a) if launcher => {
                if !a.follows_launcher() {
                    a.launch(None, at);
                }
            }
            NodeKind::Audio(a) => a.back_to_arrangement(),
            NodeKind::Strip(s) => s.launcher = launcher,
            _ => return false,
        }
        true
    }

    /// Starts or releases a live note on an instrument node. Returns false
    /// if the node does not play notes.
    pub fn live(&mut self, id: NodeId, pitch: u8, velocity: f32, on: bool) -> bool {
        let sr = self.sample_rate;
        let Some(i) = self.index_of(id) else { return false };
        match &mut self.node_mut(i).kind {
            NodeKind::Synth(s) => s.live(pitch, velocity, on, sr),
            NodeKind::Instrument(s) => s.live(pitch, velocity, on, sr),
            _ => return false,
        }
        true
    }

    /// Moves dimension `dim` (bend in semitones, pressure or slide 0–1) of
    /// the live note at `pitch` on an instrument node.
    pub fn touch(&mut self, id: NodeId, pitch: u8, dim: usize, v: f32) {
        if let Some(i) = self.index_of(id)
            && let NodeKind::Instrument(s) = &mut self.node_mut(i).kind
        {
            s.touch(pitch, dim, v);
        }
    }

    /// Hands every track back to the arrangement.
    pub(crate) fn back_to_arrangement(&mut self) {
        self.rows.iter_mut().for_each(TrackRows::back_to_arrangement);
        for n in self.nodes_mut() {
            match &mut n.kind {
                NodeKind::Audio(a) => a.back_to_arrangement(),
                NodeKind::Strip(s) => s.back_to_arrangement(),
                _ => {}
            }
            let cut = match &mut n.kind {
                NodeKind::Synth(s) => s.seq_mut().back_to_arrangement(),
                NodeKind::Instrument(s) => s.seq_mut().back_to_arrangement(),
                _ => false,
            };
            if cut {
                match &mut n.kind {
                    NodeKind::Synth(s) => s.release_all(),
                    NodeKind::Instrument(s) => s.release_all(),
                    _ => {}
                }
            }
        }
    }

    /// Releases every sounding note.
    pub(crate) fn all_notes_off(&mut self) {
        for n in self.nodes_mut() {
            match &mut n.kind {
                NodeKind::Synth(s) => s.release_all(),
                NodeKind::Instrument(s) => s.release_all(),
                _ => {}
            }
        }
    }

    /// Runs every node for `len` frames written at `off` in the buffers,
    /// with the worker threads of `pool` if there are any. `pos` is the
    /// timeline sample at `off` when playing; [`Schedule::input_mut`] holds
    /// the device input at the same offsets.
    pub(crate) fn run(&mut self, off: usize, len: usize, pos: Option<i64>, recording: bool, pool: Option<&mut Pool>) {
        debug_assert!(off + len <= self.max_block);
        let wrap = self.wrap;
        let mut song = Transport { playing: 0, ..self.song };
        // workers help only where there are tasks to share
        let mut pool = pool.filter(|p| p.workers() > 0 && self.graph.shares());
        let rows = self.rows.iter().any(|t| !t.rows.is_empty());
        let grid = !self.autos.is_empty() || !self.mods.is_empty();
        let Some(p0) = pos.filter(|_| grid || rows) else {
            self.free_rows();
            self.run_mods();
            if !self.graph.back {
                self.locate(&mut song, pos, recording);
                return self.run_nodes(Job { off, len, pos, recording, wrap, song }, pool);
            }
            // an fx sending back to its patch, or buses between tracks: no
            // job longer than the delay
            let mut k = 0;
            while k < len {
                let n = (len - k).min(crate::BACK_DELAY);
                let p = pos.map(|p| p + k as i64);
                self.locate(&mut song, p, recording);
                self.run_nodes(Job { off: off + k, len: n, pos: p, recording, wrap, song }, pool.as_deref_mut());
                k += n;
            }
            return;
        };
        // lane-driven parameters change on a fixed grid of the timeline, so a
        // render comes out the same whatever the block sizes; a module with
        // a row turns on and off at the very sample its blocks start and end
        let grid = grid || self.graph.back;
        let mut k = 0;
        while k < len {
            let p = p0 + k as i64;
            let n = if grid { ((AUTO_STEP - p.rem_euclid(AUTO_STEP)) as usize).min(len - k) } else { len - k };
            let n = (self.run_rows(p).min(n as i64)) as usize;
            self.run_autos(p);
            self.run_mods();
            self.locate(&mut song, Some(p), recording);
            self.run_nodes(Job { off: off + k, len: n, pos: Some(p), recording, wrap, song }, pool.as_deref_mut());
            self.rows.iter_mut().for_each(|t| t.advance(n as i64));
            k += n;
        }
    }

    /// Tells the modules whose blocks start or end at timeline sample `pos`,
    /// and gives how many samples later the next one may.
    fn run_rows(&mut self, pos: i64) -> i64 {
        let wrap = self.wrap;
        // taken out so modules can be told while reading them (no allocation)
        let mut rows = std::mem::take(&mut self.rows);
        let mut next = i64::MAX;
        for t in &mut rows {
            next = next.min(t.run(pos, wrap, &mut |seat, turn| self.turn(seat, turn)));
            t.settle(pos);
        }
        self.rows = rows;
        next
    }

    /// The song is stopped: every module works.
    fn free_rows(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.iter_mut().for_each(|t| t.free(&mut |seat, turn| self.turn(seat, turn)));
        self.rows = rows;
    }

    /// Turns the module at `seat` on or off.
    fn turn(&mut self, seat: Seat, turn: Turn) {
        let song = self.song;
        let sr = self.sample_rate;
        let Some(i) = self.index_of(seat.node) else { return };
        match &mut self.node_mut(i).kind {
            NodeKind::Fx(f) => f.turn(seat.slot as usize, turn, &song),
            NodeKind::Instrument(i) => i.turn(seat.control, seat.slot as usize, turn, &song, sr as f32),
            _ => {}
        }
    }

    /// Works out where the song is for a job at `pos` (stopped: where it
    /// last was).
    fn locate(&mut self, song: &mut Transport, pos: Option<i64>, recording: bool) {
        if let Some(p) = pos {
            *song = self.clicks.transport(p, self.sample_rate);
            song.recording = recording as u32;
        }
        self.song = *song;
    }

    fn run_nodes(&mut self, job: Job, pool: Option<&mut Pool>) {
        if let Some(b) = &self.graph.buses {
            b.clear(job.len);
        }
        match pool {
            Some(pool) if job.len >= MIN_PARALLEL_LEN => pool.run(&self.graph, job),
            _ => self.graph_mut().run_serial(job),
        }
        if let Some(b) = &self.graph.buses {
            b.advance(job.len);
        }
    }

    /// Sets every lane-driven parameter for timeline sample `pos`, read at
    /// the grid line at or before it (so a block split between grid lines
    /// changes nothing).
    fn run_autos(&mut self, pos: i64) {
        if self.autos.is_empty() {
            return;
        }
        let grid = pos - pos.rem_euclid(AUTO_STEP);
        let wrap = self.wrap;
        // taken out so parameters can be set while reading them (no allocation)
        let mut autos = std::mem::take(&mut self.autos);
        for a in &mut autos {
            let pos = Behind { lat: a.lat, wrap }.at(grid);
            let head = grid - a.lat;
            let (launched, launcher, lane) = match self.index_of(a.strip).map(|i| &self.node_mut(i).kind) {
                Some(NodeKind::Strip(s)) => {
                    (s.launched_clip(head), s.launcher_at(head).0, s.lane_clip(a.lane_key, head))
                }
                _ => (None, false, None),
            };
            match a.value(pos, head, launched, launcher, lane) {
                Some(v) if a.last != Some(v) => {
                    self.set_param(a.node, a.param, v);
                    a.last = Some(v);
                }
                None if a.last.is_some() => {
                    self.set_param(a.node, a.param, a.base);
                    a.last = None;
                }
                _ => {}
            }
        }
        self.autos = autos;
    }

    /// Sets every modulated parameter whose value changed, if a source has
    /// changed since the last call.
    fn run_mods(&mut self) {
        if !self.mods_dirty || self.mods.is_empty() {
            return;
        }
        self.mods_dirty = false;
        let mut mods = std::mem::take(&mut self.mods);
        for m in &mut mods {
            let v = m.value(&self.sources);
            if m.last != Some(v) {
                self.set_param(m.node, m.param, v);
                m.last = Some(v);
            }
        }
        self.mods = mods;
    }

    /// What node `id` put out in the last run, and how late it is in
    /// samples: behind its inputs, not its own look-ahead.
    pub(crate) fn node_output(&mut self, id: NodeId) -> Option<(&Buf, usize)> {
        let i = self.by_id.binary_search_by(|(k, _)| k.cmp(&id)).ok()?;
        let i = self.by_id[i].1 as usize;
        let g = self.graph_mut();
        let lat = g.nodes[i].get_mut().unwrap_or_else(PoisonError::into_inner).lat;
        Some((g.bufs[i].get_mut().unwrap_or_else(PoisonError::into_inner), lat))
    }

    /// The output buffer.
    pub(crate) fn output(&mut self) -> &Buf {
        let o = self.output;
        self.graph_mut().bufs[o].get_mut().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modulated_parameters_sum_their_terms_in_knob_space() {
        let hz = ModCurve { min: 20.0, max: 20_000.0, log: true, whole: false };
        let m = ParamMod::new(NodeId(1), Param::GainDb, 0.25, hz).with_term(0, 0.5).with_term(1, -0.25);
        // 0.25 + 0.5 x 0.5 - 0.25 x 0 = 0.5: the middle of a log knob
        assert_eq!(m.value(&[0.5, 0.0]), 632.0);
        // sources clamp to 0..1 (0.25 + 0.5 x 1 = 0.75), and so does the knob
        assert_eq!(m.value(&[9.0, 0.0]), m.value(&[1.0, 0.0]));
        assert_eq!(m.value(&[0.0, 1.0]), 20.0);
        assert_eq!(ParamMod::new(NodeId(1), Param::GainDb, 0.75, hz).with_term(0, 1.0).value(&[1.0]), 20_000.0);
        let semis = ModCurve { min: -24.0, max: 24.0, log: false, whole: true };
        assert_eq!(ParamMod::new(NodeId(1), Param::GainDb, 0.5, semis).with_term(0, 0.1).value(&[1.0]), 5.0);
    }

    #[test]
    fn meter_keeps_the_highest_peak_until_taken() {
        let m = Meter::default();
        m.record(0.25, 0.5);
        m.record(0.75, 0.125);
        m.record(f32::NAN, -1.0);
        assert_eq!(m.take(), (0.75, 0.5));
        assert_eq!(m.take(), (0.0, 0.0));
    }

    #[test]
    fn strip_meters_post_fader() {
        let m = Arc::new(Meter::default());
        // -6.02 dB, centre pan: equal-power law gives unity per side at centre
        let mut s = Strip::new(-6.0206, 0.0, false, None).with_meter(m.clone());
        let mut b = Buf { l: vec![1.0; 64], r: vec![-1.0; 64] };
        s.process(&mut b, 0, 64, None, Behind::default());
        s.measure(&b, 0, 64, 48_000.0);
        let (l, r) = m.take();
        assert!((l - 0.5).abs() < 1e-3 && (r - 0.5).abs() < 1e-3, "{l} {r}");
    }

    #[test]
    fn a_pan_lane_overrides_the_pan_where_it_has_points() {
        use crate::automation::{AutoCurve, AutoPoint};
        let hard_left = |at| AutoPoint { at, value: -1.0, curve: AutoCurve::Linear };
        let lane = Automation::new(vec![hard_left(0), hard_left(1000)]);
        let s = Strip::new(0.0, 0.0, false, None).with_pan_lane(Some(lane));
        let (l, r) = s.target_gains(Some(500));
        assert!(l > 1.4 && r.abs() < 1e-6, "{l} {r}");
        // past the last point the strip's own (centre) pan plays
        let (l, r) = s.target_gains(Some(2000));
        assert!((l - r).abs() < 1e-6, "{l} {r}");
        // automation from the launcher: the arrangement's lane is ignored
        let mut s = s;
        s.launcher = true;
        let (l, r) = s.target_gains(Some(500));
        assert!((l - r).abs() < 1e-6, "{l} {r}");
    }

    #[test]
    fn a_launched_clips_envelopes_take_over_and_loop() {
        use crate::automation::{AutoCurve, AutoPoint};
        let pt = |at, value| AutoPoint { at, value, curve: AutoCurve::Hold };
        // the arrangement pans hard right; the clip pans hard left for its
        // first half, then centre
        let right = Automation::new(vec![pt(0, 1.0), pt(100_000, 1.0)]);
        let env = ClipEnvelope {
            key: 7,
            gain: None,
            pan: Some(Automation::new(vec![pt(0, -1.0), pt(500, 0.0), pt(999, 0.0)])),
            len: 1000,
            looped: true,
        };
        let mut s = Strip::new(0.0, 0.0, false, None).with_pan_lane(Some(right)).with_envelopes(vec![env]);
        let mut b = Buf { l: vec![1.0; 64], r: vec![1.0; 64] };
        let side = |s: &Strip, pos| {
            let (l, r) = s.target_gains(Some(pos));
            if l < 1e-6 {
                1
            } else if r < 1e-6 {
                -1
            } else {
                0
            }
        };
        s.launch(Some(7), 2000, true);
        s.process(&mut b, 0, 64, Some(1000), Behind::default());
        assert_eq!(side(&s, 1000), 1, "before the launch lands, the arrangement plays");
        s.process(&mut b, 0, 64, Some(1990), Behind::default());
        assert_eq!(side(&s, 2100), -1, "the clip's envelope plays from its start");
        assert_eq!(side(&s, 2600), 0);
        assert_eq!(side(&s, 3100), -1, "and loops with the clip");
        // a launch without takeover hands the automation back
        s.launch(None, 4000, false);
        s.process(&mut b, 0, 64, Some(3990), Behind::default());
        assert_eq!(side(&s, 4100), 1);
        // and back to the arrangement drops everything
        s.launch(Some(7), 5000, true);
        s.back_to_arrangement();
        s.process(&mut b, 0, 64, Some(4990), Behind::default());
        assert_eq!(side(&s, 5100), 1);
    }

    #[test]
    fn a_param_auto_follows_placements_or_the_launched_clip() {
        let ramp = Automation::new(vec![
            crate::AutoPoint { at: 10, value: 1.0, curve: crate::AutoCurve::Linear },
            crate::AutoPoint { at: 20, value: 3.0, curve: crate::AutoCurve::Linear },
        ]);
        let clips = vec![ClipAuto { key: 7, auto: ramp, len: 40, looped: true }];
        let spans = vec![AutoSpan { start: 100, end: 180, offset: 0, clip: 0 }];
        let a = ParamAuto::new(NodeId(1), NodeId(2), Param::Pan, 0.5, clips, spans);
        assert_eq!(a.value(50, 50, None, false, None), None, "no clip plays");
        assert_eq!(a.value(100, 100, None, false, None), Some(1.0), "held before the first point");
        assert_eq!(a.value(115, 115, None, false, None), Some(2.0));
        assert_eq!(a.value(135, 135, None, false, None), Some(3.0), "held after the last point");
        assert_eq!(a.value(155, 155, None, false, None), Some(2.0), "loops with the clip");
        assert_eq!(a.value(180, 180, None, false, None), None, "the placement ended");
        // the launcher: the launched clip, wherever the arrangement is
        assert_eq!(a.value(50, 50, Some((7, 15)), true, None), Some(2.0));
        assert_eq!(a.value(115, 115, Some((8, 15)), true, None), None, "another clip has no lane");
        assert_eq!(a.value(115, 115, None, true, None), None);
        // an arrangement lane fills in where no clip plays, but not for the launcher
        let lane = Automation::new(vec![crate::AutoPoint { at: 0, value: 9.0, curve: crate::AutoCurve::Linear }]);
        let a = a.with_lane(Some(lane));
        assert_eq!(a.value(50, 50, None, false, None), Some(9.0));
        assert_eq!(a.value(115, 115, None, false, None), Some(2.0), "the clip's lane wins");
        assert_eq!(a.value(115, 115, None, true, None), None);
        // an automation clip launched in the parameter's own lane wins over
        // everything, and gives way once a one-shot clip has played
        assert_eq!(a.value(115, 115, None, false, Some((7, 100))), Some(2.0));
        assert_eq!(a.value(50, 50, Some((8, 15)), true, Some((7, 35))), Some(2.0));
        let mut a = a;
        a.clips[0].looped = false;
        assert_eq!(a.value(200, 200, None, false, Some((7, 100))), Some(9.0), "played out: the lane again");
    }

    #[test]
    fn automation_lanes_launch_on_their_sample_and_survive_a_swap() {
        let ramp =
            |v: f32| Automation::new(vec![crate::AutoPoint { at: 0, value: v, curve: crate::AutoCurve::Linear }]);
        let gain =
            AutoClips { clips: vec![ClipAuto { key: 3, auto: ramp(-60.0), len: 100, looped: true }], spans: vec![] };
        let mut s =
            Strip::new(0.0, 0.0, false, None).with_auto_lanes(vec![11, 22], (11, gain), (22, AutoClips::default()));
        assert!(s.launch_lane(11, Some(3), 1000));
        assert!(!s.launch_lane(99, Some(3), 1000), "no such lane");
        assert_eq!(s.lane_clip(11, 999), None);
        assert_eq!(s.lane_clip(11, 1000), Some((3, 1000)), "lands on its sample");
        // the clip's gain plays over the fader
        let (l, _) = s.target_gains(Some(1010));
        assert!(l < 0.01, "{l}");
        let mut b = Buf::new(64);
        s.process(&mut b, 0, 64, Some(1000), Behind::default());
        assert_eq!(s.lanes[0].playing, Some((3, 1000)));
        // a recompiled strip takes the launch over
        let mut n = Strip::new(0.0, 0.0, false, None).with_auto_lanes(
            vec![11],
            (11, AutoClips::default()),
            (22, AutoClips::default()),
        );
        for l in &mut n.lanes {
            if let Some(o) = s.lanes.iter().find(|x| x.key == l.key) {
                *l = *o;
            }
        }
        assert_eq!(n.lane_clip(11, 2000), Some((3, 1000)));
        // a stop, and back to the arrangement
        s.launch_lane(11, None, 3000);
        assert_eq!(s.lane_clip(11, 3000), None);
        s.launch_lane(11, Some(3), 4000);
        s.back_to_arrangement();
        assert_eq!(s.lane_clip(11, 5000), None);
    }
}
