//! Compiles a sat [`Document`] into an engine [`Schedule`].
//!
//! The compiler walks the track tree bottom-up: each track becomes a source
//! of note events feeding its instrument, then a mixer strip that feeds its
//! group's bus (or master); groups and returns are a bus plus a strip;
//! master's strip is the output. Node ids are derived from document ids, so
//! state carries over when a recompiled schedule replaces the running one.
//!
//! A track's instrument is the voice patch on its instrument grid (see
//! [`build_patch`]) and, beside it, the samplers (playing sounds from the
//! [`Sounds`] the app has loaded), drum racks, 808s and plugins cabled into
//! its fx; one of those cabled into the patch plays in each of its voices
//! instead. With neither, it is the old built-in test synth (a module of
//! kind [`TEST_SYNTH`]). A clip plays the pattern
//! of its source modules cabled into the instrument (a generator's
//! output plus the clip's hand edits; see `sat_modules`). Every track's fx
//! grid (see [`build_fx`]) runs between its sound and its strip; pre-fader
//! sends tap after it. Every clip of a track is also compiled as a session
//! clip its instrument can launch (see [`Compiled::launch`]).
//! A track's audio clips (see [`audio_segments`]) play beside its
//! instrument, into the same fx grid and strip.

#![warn(missing_docs)]

mod live;
mod progress;
mod share;
mod stretches;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

pub use progress::Progress;
use share::{Line, Shares, Wiring};
use stretches::Passage;
pub use stretches::Stretches;

use sat_doc::sat_time::{PPQ, TempoMap, Ticks};
use sat_doc::*;
use sat_dsp::osc::Wavetable;
use sat_dsp::stretch::Kind;
use sat_engine::{
    ASIDE, AudioClipSegs, AudioPlayer, AudioSeg, AutoCurve, AutoPoint, AutoSpan, Automation, BESIDE, Buses, ClipAuto,
    ClipEnvelope, ClipRow, ClockIn, Clocked, Command, FX_INS, FX_PARAMS, Fx, FxKind, FxModule, GRAIN, InputChannel,
    Instrument, Keys, LaunchAt, LivePart, MAX_OUTS, MAX_PARAMS, Meter, ModCurve, ModTap, Monitor, MonitorMode, NONE,
    Node, NodeId, NodeKind, NoteEvent, OWN_SIGNAL, PITCH_UNIT, Param, ParamAuto, ParamMod, Patch, Player, Pulse, Reg,
    Returns, Route, Row, Running, Sample, Schedule, ScheduleBuilder, Seat, SessionClip, Stretch, Strip, Synth,
    SynthParam, Taps, TrackRows, VKind, VModule, WarpMap, Watch, Wave, db_to_gain, pad_slot,
};
use sat_modules::clocked::{CLOCK, RESET};
use sat_modules::instrument as ins;
use sat_modules::{bus, rack};

/// Decoded sounds of the audio pool, by id. The compiler shares them into
/// the schedule; it never loads files itself.
pub type Sounds = HashMap<AudioId, Arc<Sample>>;

/// Module kind of the built-in test synth.
pub const TEST_SYNTH: &str = "test_synth";

/// Why a document could not be compiled.
#[derive(Debug)]
pub enum CompileError {
    /// The tempo lane does not make a valid tempo map.
    Tempo(sat_time::TimeError),
    /// The schedule graph is invalid (a compiler bug).
    Schedule(sat_engine::ScheduleError),
    /// A track to render on its own makes no sound (no sources).
    Silent,
    /// The render was cancelled (see [`Progress::cancel`]).
    Cancelled,
}

impl core::fmt::Display for CompileError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            CompileError::Tempo(e) => write!(f, "tempo: {e}"),
            CompileError::Schedule(e) => write!(f, "schedule: {e}"),
            CompileError::Silent => write!(f, "the track has nothing to play"),
            CompileError::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for CompileError {}

/// How a parameter's value reaches the engine.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Conv {
    Same,
    DbToLinear,
}

/// A compiled document.
pub struct Compiled {
    /// The schedule to run (or swap in).
    pub schedule: Schedule,
    /// The output node (master's strip).
    pub output: NodeId,
    /// The tempo map the schedule was built with.
    pub tempo: TempoMap,
    params: HashMap<ParamTarget, (NodeId, Param, Conv)>,
    /// What each assigned macro drives: (node, param, spec, bind).
    #[allow(clippy::type_complexity)]
    macros: HashMap<ParamTarget, Vec<(NodeId, Param, &'static sat_modules::ParamSpec, MacroBind)>>,
    /// The engine's modulation source for each assigned macro.
    mod_slots: HashMap<ParamTarget, u16>,
    meters: HashMap<TrackId, Arc<Meter>>,
    /// The instrument node of each track that can launch clips.
    players: HashMap<TrackId, NodeId>,
    /// The audio-clip player of each track that has one.
    audio: HashMap<TrackId, NodeId>,
    /// The audio clips those players can launch.
    audio_clips: HashSet<ClipId>,
    /// Each track's strip.
    strips: HashMap<TrackId, NodeId>,
    /// The strips on each VCA.
    vcas: HashMap<TrackId, Vec<NodeId>>,
    /// Where each modulated knob's live positions show up: the tap and its row.
    taps: HashMap<(ModuleId, String), (Arc<ModTap>, usize)>,
    /// What the scopes and their like show.
    watches: HashMap<(ModuleId, usize), Arc<Watch>>,
}

/// What a track takes from the launcher or the arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourcePart {
    /// Its notes and audio.
    Clips,
    /// Its automation.
    Automation,
}

/// The ports of `module` that `reg` finds a register for, for
/// [`Patch::ports`].
fn shown_ports<'a>(
    doc: &'a Document,
    module: ModuleId,
    reg: impl Fn(&str) -> Reg + 'a,
) -> impl Iterator<Item = (u64, Reg)> + 'a {
    let ports = sat_modules::ports(&doc.modules[&module].kind).iter().filter(|p| !p.input);
    ports
        .map(move |p| (p.key, reg(p.key)))
        .filter(|(_, r)| *r != NONE)
        .map(move |(key, r)| (sat_modules::signals::port_key(&PortRef::new(module, key)), r))
}

/// The register of each output of `module`, from its registers in order.
fn out_regs<'a>(doc: &Document, module: ModuleId, outs: &'a [Reg]) -> impl Fn(&str) -> Reg + 'a {
    let ports = sat_modules::ports(&doc.modules[&module].kind);
    let place = move |key: &str| ports.iter().filter(|p| !p.input).position(|p| p.key == key);
    move |key| place(key).and_then(|k| outs.get(k).copied()).unwrap_or(NONE)
}

/// The ports pinned to the panel: they are kept even with no cable.
fn pinned(doc: &Document) -> impl Iterator<Item = PortRef> + '_ {
    doc.modules.values().filter_map(|m| m.watch.clone())
}

/// The engine's key for a clip.
pub fn clip_key(clip: ClipId) -> u64 {
    clip.0.as_u128() as u64
}

impl Compiled {
    /// The command that launches `clip` on `track` at timeline sample `at`,
    /// or stops the track's session clip there with `None`: its notes only,
    /// see [`Compiled::launches`].
    pub fn launch(&self, track: TrackId, clip: Option<ClipId>, at: impl Into<LaunchAt>) -> Option<Command> {
        let node = *self.players.get(&track)?;
        Some(Command::Launch { node, clip: clip.map(clip_key), at: at.into() })
    }

    /// The commands that launch `clip` on `track`, its notes and its audio,
    /// or stop the track's session clip with `None`; none if the track has
    /// nothing to launch clips on.
    pub fn launches(&self, track: TrackId, clip: Option<ClipId>, at: impl Into<LaunchAt>) -> Vec<Command> {
        let at = at.into();
        let audio = self.audio.get(&track).map(|node| {
            // a clip without audio leaves the audio player silent
            let clip = clip.filter(|c| self.audio_clips.contains(c)).map(clip_key);
            Command::Launch { node: *node, clip, at }
        });
        self.launch(track, clip, at).into_iter().chain(audio).collect()
    }

    /// The commands that drop the launch waiting on `track`.
    pub fn cancel(&self, track: TrackId) -> Vec<Command> {
        let nodes = self.players.get(&track).into_iter().chain(self.audio.get(&track)).chain(self.strips.get(&track));
        nodes.map(|n| Command::CancelLaunch { node: *n }).collect()
    }

    /// When a launch at `at` lands and where its clip then is: `phase` into
    /// it (zero for its start).
    pub fn launch_at(&self, at: Ticks, phase: Ticks) -> LaunchAt {
        let at = self.sample(at);
        // clips are laid out in samples from the song's start
        LaunchAt { at, start: at - (self.sample(phase) - self.sample(Ticks::ZERO)), pass: 0 }
    }

    /// The command that launches `clip`'s envelopes (or stops them, with
    /// `None`) on `track`'s strip at timeline sample `at`; with `takeover`
    /// the track's automation then comes from the launcher.
    pub fn launch_envelopes(
        &self,
        track: TrackId,
        clip: Option<ClipId>,
        at: impl Into<LaunchAt>,
        takeover: bool,
    ) -> Option<Command> {
        let node = *self.strips.get(&track)?;
        Some(Command::LaunchEnvelopes { node, clip: clip.map(clip_key), at: at.into(), takeover })
    }

    /// The instrument node of `track`, if it plays notes.
    pub fn player(&self, track: TrackId) -> Option<NodeId> {
        self.players.get(&track).copied()
    }

    /// The commands that hand `track`'s clips or automation to the launcher
    /// (`launcher`) from timeline sample `at`, or back to the arrangement.
    pub fn source(&self, track: TrackId, part: SourcePart, launcher: bool, at: i64) -> Vec<Command> {
        let nodes: Vec<NodeId> = match part {
            SourcePart::Clips => self.players.get(&track).into_iter().chain(self.audio.get(&track)).copied().collect(),
            SourcePart::Automation => self.strips.get(&track).copied().into_iter().collect(),
        };
        nodes.into_iter().map(|node| Command::Source { node, launcher, at }).collect()
    }

    /// The command that starts (`on`) or releases a note played live on
    /// `track`'s instrument.
    pub fn live(&self, track: TrackId, pitch: u8, velocity: f32, on: bool) -> Option<Command> {
        let node = *self.players.get(&track)?;
        Some(Command::Live { node, pitch, velocity, on })
    }

    /// The post-fader peak meter of a track's strip.
    pub fn meter(&self, track: TrackId) -> Option<&Arc<Meter>> {
        self.meters.get(&track)
    }

    /// What a scope, spectrum or level history shows of its input `j`.
    pub fn watch(&self, module: ModuleId, j: usize) -> Option<&Arc<Watch>> {
        self.watches.get(&(module, j))
    }

    /// A modulated knob's live positions (0–1), one per sounding voice.
    pub fn live_mod(&self, module: ModuleId, param: &str) -> Vec<f32> {
        self.taps.get(&(module, param.to_string())).map_or_else(Vec::new, |(t, row)| t.voices(*row).collect())
    }

    /// The engine commands for a value change: one for a plain parameter,
    /// one per driven parameter for a macro, one per track on a VCA, none for a parameter a macro
    /// drives (its macro decides its value).
    pub fn param_commands(&self, target: &ParamTarget, value: f32) -> Vec<Command> {
        if let Some(&slot) = self.mod_slots.get(target) {
            return vec![Command::SetParam { node: self.output, param: Param::ModSource(slot), value }];
        }
        if let ParamTarget::Gain(t) = target
            && let Some(members) = self.vcas.get(t)
        {
            return members.iter().map(|&node| Command::SetParam { node, param: Param::VcaDb, value }).collect();
        }
        if matches!(target, ParamTarget::Module { .. }) && self.macros.values().flatten().any(|d| {
            matches!(target, ParamTarget::Module { module, param } if *module == d.3.module && *param == d.3.param)
        }) {
            return Vec::new();
        }
        self.param_command(target, value).into_iter().collect()
    }

    /// Turns a value change from the document into an engine command, or
    /// `None` if the target has no live node (a recompile covers it).
    pub fn param_command(&self, target: &ParamTarget, value: f32) -> Option<Command> {
        let (node, param, conv) = *self.params.get(target)?;
        let value = match conv {
            Conv::Same => value,
            Conv::DbToLinear => db_to_gain(value),
        };
        Some(Command::SetParam { node, param, value })
    }

    /// Converts the document's loop range to engine samples.
    pub fn loop_samples(&self, doc: &Document) -> Option<(i64, i64)> {
        let r = doc.loop_range;
        r.enabled.then(|| (self.sample(r.start), self.sample(r.end)))
    }

    /// A tick position in timeline samples.
    pub fn sample(&self, t: Ticks) -> i64 {
        self.tempo.tick_to_sample(t, self.schedule.sample_rate()).round() as i64
    }
}

const SALT_SYNTH: u128 = 0x5a7_0001;
const SALT_STRIP: u128 = 0x5a7_0002;
const SALT_BUS: u128 = 0x5a7_0003;
const SALT_FX: u128 = 0x5a7_0004;
const SALT_AUDIO: u128 = 0x5a7_0005;
const SALT_SOURCES: u128 = 0x5a7_0006;
const SALT_MONITOR: u128 = 0x5a7_0007;
const SALT_FROZEN: u128 = 0x5a7_0008;

fn nid(t: TrackId, salt: u128) -> NodeId {
    // salts sit in the middle bits, clear of ids that differ only in their low bits
    NodeId(t.0.as_u128() ^ (salt << 64))
}

/// The track whose sound node `id` makes or shapes.
pub fn track_of(doc: &Document, id: NodeId) -> Option<TrackId> {
    // only the salt in the middle differs
    doc.tracks.keys().copied().find(|t| {
        let x = t.0.as_u128() ^ id.0;
        x as u64 == 0 && (x >> 64) < 1 << 32
    })
}

/// Deterministic hash for note chance (splitmix64).
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// A note placed on the timeline, in ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineNote {
    /// Start on the timeline.
    pub start: Ticks,
    /// End on the timeline.
    pub end: Ticks,
    /// Pitch.
    pub pitch: u8,
    /// Velocity.
    pub velocity: f32,
    /// Pan, gain and the random ranges rolled each time it plays.
    pub expr: sat_doc::Expr,
    /// The source module that made it.
    pub source: ModuleId,
}

/// The engine's form of a note's expressions.
fn note_expr(e: &sat_doc::Expr) -> sat_engine::NoteExpr {
    sat_engine::NoteExpr {
        pan: e.pan,
        gain_db: e.gain_db,
        vel_range: e.vel_range,
        pan_range: e.pan_range,
        gain_range: e.gain_range,
    }
}

/// The curves a track's notes follow, each worked out once.
struct CurveBook<'a> {
    doc: &'a Document,
    tempo: Arc<TempoMap>,
    sr: f64,
    /// By the curves and where in the song they start (0 while the tempo
    /// never changes: they are then the same everywhere).
    seen: HashMap<(sat_doc::CurveId, Ticks), u32>,
    out: Vec<sat_engine::TouchCurves>,
}

impl<'a> CurveBook<'a> {
    fn new(doc: &'a Document, tempo: Arc<TempoMap>, sr: f64) -> CurveBook<'a> {
        CurveBook { doc, tempo, sr, seen: HashMap::new(), out: Vec::new() }
    }

    /// The curves of a note starting at `start`, as a note event names
    /// them, and how far into them it starts.
    fn of(&mut self, e: &sat_doc::Expr, start: Ticks) -> (u32, i64) {
        let Some((id, c)) = e.curves.and_then(|id| Some((id, self.doc.curves.get(&id)?))) else { return (0, 0) };
        if c.is_empty() {
            return (0, 0);
        }
        let steady = self.doc.lanes.get(&self.doc.tempo_lane).is_none_or(|l| l.points.len() < 2);
        let from = if steady { Ticks::ZERO } else { Ticks((start.0 - e.skip.0).max(0)) };
        let at = |t: Ticks| self.tempo.tick_to_sample(t, self.sr).round() as i64;
        let zero = at(from);
        let into = at(from + e.skip) - zero;
        if let Some(&n) = self.seen.get(&(id, from)) {
            return (n, into);
        }
        let dims = sat_doc::Dim::ALL.map(|d| {
            let points = c.get(d).iter().map(|p| AutoPoint {
                at: at(from + p.tick) - zero,
                value: p.value,
                curve: auto_curve(p.curve),
            });
            Automation::new(points.collect())
        });
        let key = mix(id.0.as_u128() as u64 ^ (id.0.as_u128() >> 64) as u64 ^ mix(from.0 as u64));
        self.out.push(sat_engine::TouchCurves { key, dims });
        let n = self.out.len() as u32;
        self.seen.insert((id, from), n);
        (n, into)
    }
}

fn auto_curve(c: Curve) -> AutoCurve {
    match c {
        Curve::Hold => AutoCurve::Hold,
        Curve::Linear => AutoCurve::Linear,
        Curve::Bend(b) => AutoCurve::Bend(b),
    }
}

/// Expands one placement of a clip into timeline notes, looping the clip if
/// it loops, honouring offset, length and note chance.
pub fn placement_notes(doc: &Document, p: &Placement) -> Vec<TimelineNote> {
    let mut out: Vec<TimelineNote> =
        sat_modules::wires::heard(doc, p.clip).iter().flat_map(|h| heard_notes(doc, p, h)).collect();
    // several sources merge in time order (a stable sort keeps one source's order)
    out.sort_by_key(|n| n.start);
    out
}

/// [`placement_notes`] for one row of them.
pub fn heard_notes(doc: &Document, p: &Placement, h: &sat_modules::wires::Heard) -> Vec<TimelineNote> {
    let notes_at = |cycle| h.notes_at(doc, p.clip, cycle);
    rolled(doc, p, h.module, h.reseeds(doc), &notes_at, &Passes::placed(doc, p))
}

/// The passes through a clip a placement plays.
struct Passes {
    /// The first of them.
    first: u64,
    /// There are more.
    looped: bool,
    /// They are a launched clip's: each lies where the first does.
    session: bool,
}

impl Passes {
    fn placed(doc: &Document, p: &Placement) -> Passes {
        let looped = doc.clips.get(&p.clip).is_some_and(|c| c.looped);
        Passes { first: sat_modules::dice::first_pass(doc, p), looped, session: false }
    }
}

/// The notes `module` (or only its ring) makes in the window `p` into a row
/// of passes through its clip.
fn passes_of(
    doc: &Document,
    p: &Placement,
    (module, ring): (ModuleId, Option<usize>),
    passes: &Passes,
) -> Vec<TimelineNote> {
    let notes_at = |cycle| sat_modules::ring_notes_at(doc, module, ring, p.clip, cycle);
    rolled(doc, p, module, sat_modules::reseeds(doc, module), &notes_at, passes)
}

/// [`passes_of`] with the notes of `module` a pass has in `notes_at`: others
/// each time if it `reseeds`.
fn rolled(
    doc: &Document,
    p: &Placement,
    module: ModuleId,
    reseeds: bool,
    notes_at: &dyn Fn(u64) -> Vec<Note>,
    passes: &Passes,
) -> Vec<TimelineNote> {
    let Some(clip) = doc.clips.get(&p.clip) else { return Vec::new() };
    let mut notes = notes_at(passes.first);
    let len = clip.length.0;
    let win_end = p.offset.0 + p.length.0;
    let cycles = if passes.looped { ((win_end + len - 1) / len).max(1) } else { 1 };
    let salt = sat_modules::dice::clip_salt(doc, clip);
    let mut out = Vec::new();
    for k in 0..cycles {
        let pass = passes.first + k as u64;
        if reseeds && k > 0 {
            notes = notes_at(pass);
        }
        for (i, n) in notes.iter().enumerate() {
            let Some(h) = sat_modules::in_window(n, clip.length, k, p.offset, p.length) else { continue };
            if n.chance < 1.0 && !sat_modules::dice::plays(salt, pass, &notes, i) {
                continue;
            }
            out.push(TimelineNote {
                start: p.start + h.note.start,
                end: p.start + h.note.start + h.note.len,
                pitch: n.pitch,
                velocity: n.velocity,
                expr: h.note.expr,
                source: module,
            });
        }
    }
    out
}

fn lane_automation(doc: &Document, target: &ParamTarget, tempo: &TempoMap, sr: f64) -> Option<Automation> {
    let lane = doc.lanes.values().find(|l| &l.target == target)?;
    points_automation(&lane.points, tempo, sr)
}

/// A track's clip envelopes, for its strip to play when a clip launches:
/// like session clips, one cycle from the clip's start.
fn clip_envelopes(doc: &Document, track: TrackId, tempo: &TempoMap, sr: f64) -> Vec<ClipEnvelope> {
    let at = |t: Ticks| tempo.tick_to_sample(t, sr).round() as i64;
    doc.clips_on(track)
        .filter(|c| !c.envelopes.is_empty())
        .map(|c| {
            let env = |t: ParamTarget| c.envelopes.get(&t).and_then(|p| points_automation(p, tempo, sr));
            ClipEnvelope {
                key: clip_key(c.id),
                gain: env(ParamTarget::Gain(track)),
                pan: env(ParamTarget::Pan(track)),
                len: at(c.length).max(1),
                looped: c.looped,
            }
        })
        .collect()
}

/// Turns a lane value into an engine parameter's value.
type ValueFn = Box<dyn Fn(f32) -> f32>;

/// What each macro drives: (node, param, spec, bind).
type MacroMap = HashMap<ParamTarget, Vec<(NodeId, Param, &'static sat_modules::ParamSpec, MacroBind)>>;

/// The clip lanes (CC lanes) and arrangement lanes for sends, macros and
/// module parameters: one [`ParamAuto`] per engine parameter they drive, with each
/// clip's lane converted to the parameter's own units and the clips'
/// placements, and the arrangement's lane for where no clip lane plays.
fn clip_lanes(
    doc: &Document,
    params: &HashMap<ParamTarget, (NodeId, Param, Conv)>,
    macros: &MacroMap,
    mod_slots: &HashMap<ParamTarget, u16>,
    strips: &HashMap<TrackId, NodeId>,
    tempo: &TempoMap,
    sr: f64,
) -> Vec<ParamAuto> {
    let at = |t: Ticks| tempo.tick_to_sample(t, sr).round() as i64;
    let bound =
        |module: ModuleId, param: &str| macros.values().flatten().any(|d| d.3.module == module && d.3.param == param);
    let mut out = Vec::new();
    for track in doc.tracks_in_order() {
        let Some(&strip) = strips.get(&track) else { continue };
        let clips: Vec<&Clip> = doc.clips_on(track).collect();
        let owner = |t: &ParamTarget| {
            match t {
                ParamTarget::Module { module, .. } => doc.modules.get(module).and_then(|m| doc.zones.get(&m.zone)),
                ParamTarget::Macro { zone: grid, .. } => doc.zones.get(grid),
                ParamTarget::SendLevel { track, .. } => return Some(*track),
                _ => None,
            }
            .map(|g| g.track)
        };
        let arranged = doc.lanes.values().map(|l| &l.target).filter(|t| owner(t) == Some(track));
        let mut targets: Vec<&ParamTarget> = clips
            .iter()
            .flat_map(|c| c.envelopes.keys())
            .chain(arranged)
            .filter(|t| {
                matches!(t, ParamTarget::Module { .. } | ParamTarget::Macro { .. } | ParamTarget::SendLevel { .. })
            })
            .collect();
        targets.sort();
        targets.dedup();
        for target in targets {
            // every engine parameter the lane reaches, and how a value converts
            let driven: Vec<(NodeId, Param, ValueFn)> = match target {
                // a macro's lane sets the macro, and the macro its parameters
                ParamTarget::Macro { .. } => mod_slots
                    .get(target)
                    .map(|&slot| {
                        let f: ValueFn = Box::new(|v| v);
                        (strip, Param::ModSource(slot), f)
                    })
                    .into_iter()
                    .collect(),
                // a send's lane is read in dB, as it is drawn
                ParamTarget::SendLevel { .. } => params
                    .get(target)
                    .and_then(|&(node, p, _)| match p {
                        Param::InputGain(k) => {
                            let f: ValueFn = Box::new(|v| v);
                            Some((node, Param::InputDb(k), f))
                        }
                        _ => None,
                    })
                    .into_iter()
                    .collect(),
                ParamTarget::Module { module, param } if !bound(*module, param) => params
                    .get(target)
                    .map(|&(node, p, conv)| {
                        let f: ValueFn = Box::new(move |v| match conv {
                            Conv::Same => v,
                            Conv::DbToLinear => db_to_gain(v),
                        });
                        (node, p, f)
                    })
                    .into_iter()
                    .collect(),
                _ => Vec::new(),
            };
            let base = doc.base_value(target).unwrap_or(0.0);
            for (node, param, conv) in driven {
                let mut lanes = Vec::new();
                let mut spans = Vec::new();
                for c in clips.iter().filter(|c| c.envelopes.contains_key(target)) {
                    let pts = &c.envelopes[target];
                    let Some(auto) = points_automation_with(pts, tempo, sr, &conv) else { continue };
                    let k = lanes.len();
                    lanes.push(ClipAuto { key: clip_key(c.id), auto, len: at(c.length).max(1), looped: c.looped });
                    for p in doc.placements.values().filter(|p| p.clip == c.id) {
                        spans.push(AutoSpan {
                            start: at(p.start),
                            end: at(p.start + p.length),
                            offset: at(p.offset),
                            clip: k,
                        });
                    }
                }
                spans.sort_by_key(|s| s.start);
                let lane = doc
                    .lanes
                    .values()
                    .find(|l| &l.target == target)
                    .and_then(|l| points_automation_with(&l.points, tempo, sr, &conv));
                if lanes.is_empty() && lane.is_none() {
                    continue;
                }
                out.push(ParamAuto::new(strip, node, param, conv(base), lanes, spans).with_lane(lane));
            }
        }
    }
    out
}

/// Where the modules of `track` with a row work: in the blocks its regions
/// have for them, as they are placed and as they are launched. (Note modules
/// follow theirs where their notes are made.)
fn track_rows(
    doc: &Document,
    track: TrackId,
    players: Vec<NodeId>,
    seats: &HashMap<ModuleId, Vec<Seat>>,
    tempo: &TempoMap,
    sr: f64,
) -> TrackRows {
    // (a cut block may have started before the song)
    let at = |t: i64| match t {
        0.. => tempo.tick_to_sample(Ticks(t), sr).round() as i64,
        t => -(tempo.tick_to_sample(Ticks(-t), sr).round() as i64),
    };
    let mut rows = Vec::new();
    for (module, seats) in seats {
        let Some(m) = doc.modules.get(module).filter(|m| m.row) else { continue };
        if doc.zones.get(&m.zone).is_none_or(|z| z.track != track) {
            continue;
        }
        let stretch = |b: &Block| Stretch { start: at(b.start.0), end: at(b.end().0), edge: at(b.start.0 - b.from.0) };
        let clip = |c: &Clip| ClipRow {
            key: clip_key(c.id),
            len: at(c.length.0).max(1),
            looped: c.looped,
            on: c.blocks.get(module).into_iter().flatten().map(stretch).collect(),
        };
        let clips = doc.clips_on(track).map(clip).collect();
        let mut arranged: Vec<Stretch> = Vec::new();
        for p in doc.placements.values() {
            let Some(c) = doc.clips.get(&p.clip).filter(|c| c.track == track) else { continue };
            arranged.extend(sat_modules::blocks::placed(c, *module, p).iter().map(stretch));
        }
        arranged.sort_by_key(|s| s.start);
        // where regions lie over each other, the later one counts
        for i in 1..arranged.len() {
            arranged[i - 1].end = arranged[i - 1].end.min(arranged[i].start);
        }
        arranged.retain(|s| s.start < s.end);
        rows.push(Row::new(seats.clone(), arranged, clips));
    }
    TrackRows::new(players, rows)
}

fn points_automation(points: &im::Vector<Breakpoint>, tempo: &TempoMap, sr: f64) -> Option<Automation> {
    points_automation_with(points, tempo, sr, &|v| v)
}

fn points_automation_with(
    points: &im::Vector<Breakpoint>,
    tempo: &TempoMap,
    sr: f64,
    conv: &dyn Fn(f32) -> f32,
) -> Option<Automation> {
    if points.is_empty() {
        return None;
    }
    Some(Automation::new(
        points
            .iter()
            .map(|p| AutoPoint {
                at: tempo.tick_to_sample(p.tick, sr).round() as i64,
                value: conv(p.value),
                curve: auto_curve(p.curve),
            })
            .collect(),
    ))
}

/// Which tracks solo leaves audible; `None` when nothing is soloed.
fn solo_audible(doc: &Document) -> Option<BTreeSet<TrackId>> {
    let soloed: Vec<TrackId> = doc.tracks.values().filter(|t| t.mixer.solo).map(|t| t.id).collect();
    // a VCA solos the tracks on it
    let soloed: Vec<TrackId> = soloed
        .into_iter()
        .flat_map(|t| match doc.tracks[&t].kind {
            TrackKind::Vca => doc.tracks.values().filter(|x| x.vca == Some(t)).map(|x| x.id).collect(),
            _ => vec![t],
        })
        .collect();
    if soloed.is_empty() {
        return None;
    }
    let audible = doc
        .tracks
        .values()
        .filter(|t| {
            t.kind == TrackKind::Master
                || t.kind == TrackKind::Return
                || soloed.iter().any(|s| doc.is_within(t.id, *s) || doc.is_within(*s, t.id))
        })
        .map(|t| t.id)
        .collect();
    Some(audible)
}

fn vkind(kind: &str) -> Option<VKind> {
    Some(match kind {
        ins::VCO => VKind::Vco,
        ins::WAVETABLE => VKind::Wavetable,
        ins::GRANULAR => VKind::Grains,
        ins::UNISON => VKind::Unison,
        ins::FM_OP => VKind::FmOp,
        ins::STRING => VKind::Pluck,
        ins::NOISE => VKind::Noise,
        ins::MIXER => VKind::Mixer,
        ins::FILTER => VKind::Filter,
        ins::ADSR => VKind::Adsr,
        ins::VCA => VKind::Vca,
        ins::LFO => VKind::Lfo,
        ins::VOICE_OUT => VKind::VoiceOut,
        ins::CV_MIX => VKind::CvMix,
        ins::ATTEN => VKind::Atten,
        ins::QUANTIZE => VKind::Quantize,
        ins::SAMPLE_HOLD => VKind::SampleHold,
        ins::SLEW => VKind::Slew,
        ins::RANDOM => VKind::Random,
        ins::COMPARE => VKind::Compare,
        ins::LOGIC => VKind::Logic,
        ins::CLOCK => VKind::Clock,
        ins::CLOCK_DIV => VKind::ClockDiv,
        ins::STEPS => VKind::Steps,
        ins::PHASE => VKind::Phase,
        ins::LADDER => VKind::Ladder,
        ins::VOWEL => VKind::Vowel,
        ins::SHAPER => VKind::Shaper,
        ins::BANDS => VKind::Bands,
        ins::CURVE => VKind::Curve,
        ins::MATH => VKind::Math,
        ins::SWITCH => VKind::Switch,
        ins::PULSE => VKind::Pulse,
        ins::COUNT => VKind::Count,
        ins::LATCH => VKind::Latch,
        ins::CHANCE_GATE => VKind::Chance,
        ins::FOLLOWER => VKind::Follower,
        ins::RING => VKind::Ring,
        ins::FOLD => VKind::Fold,
        ins::SPREAD => VKind::Spread,
        ins::SAMPLER | ins::MULTI | ins::BASS_808 | ins::GUITAR | ins::DRUM_RACK => VKind::Player,
        _ => return None,
    })
}

/// A module's parameter values in engine order, clamped to their ranges.
fn param_values(doc: &Document, m: &Module) -> [f32; MAX_PARAMS] {
    let m = &sat_modules::macros::resolved(doc, m);
    let mut v = [0.0; MAX_PARAMS];
    for (i, s) in sat_modules::params_of(&m.kind).iter().take(MAX_PARAMS).enumerate() {
        v[i] = s.clamp(m.params.get(s.key).copied().unwrap_or(s.default));
    }
    if m.kind == ins::RANDOM || m.kind == sat_modules::fx::FX_RANDOM {
        // what its values on the song's grid are drawn from
        let take = mix(sat_modules::dice::salt(doc) ^ doc.take.lap);
        let id = m.id.0.as_u128() as u32;
        // (a whole number an f32 holds)
        v[4] = ((if doc.take.play == 0 { id } else { id ^ take as u32 }) >> 8) as f32;
    }
    v
}

/// A patch, and where things landed in it.
struct Built {
    patch: Patch,
    /// The module each of its modules is for ([`NO_MODULE`]: for a note
    /// source, or the way out).
    slots: Vec<ModuleId>,
    /// The register of each output something reads.
    regs: BTreeMap<(ModuleId, &'static str), Reg>,
    /// Those with a source's pitch as knobs hear it.
    units: HashMap<ModuleId, Reg>,
    /// Which output (0-based) of a note split each of these modules is.
    rows: HashMap<usize, usize>,
}

impl Built {
    fn reg(&self, p: &PortRef) -> Reg {
        self.regs.get(&(p.module, p.port.as_str())).copied().unwrap_or(NONE)
    }

    /// The register a knob hears `p` in.
    fn knob(&self, p: &PortRef) -> Reg {
        let unit = self.units.get(&p.module).filter(|_| p.port == "pitch");
        unit.copied().unwrap_or_else(|| self.reg(p))
    }

    /// The knob parameter `param` of module `i` of the patch is.
    fn key(&self, doc: &Document, i: usize, param: usize) -> &'static str {
        let param = self.rows.get(&i).map_or(param, |row| 2 * row + param);
        sat_modules::params_of(&doc.modules[&self.slots[i]].kind)[param].key
    }
}

/// The modules of a grid that `keep` accepts, in dependency order (modules
/// caught in a cycle are left out, unless `back` takes feedback cables),
/// with a register for each connected output: (module, input registers,
/// output registers) in port order. With `back`, a cycle is broken at
/// cables back to earlier modules (or a module's own input): each becomes a
/// feedback pair (register written, register read) pushed onto `back`. An
/// input that several of `foreign` are cabled into, each in a clip of its
/// own, reads a register of its own too, pushed onto `many` with the places
/// in `foreign` and the ports it picks from.
#[allow(clippy::type_complexity)]
#[allow(clippy::too_many_arguments)]
fn graph<'d>(
    doc: &'d Document,
    grid: ZoneId,
    keep: impl Fn(&Module) -> bool,
    extra: &[PortRef],
    foreign: &[ModuleId],
    back: Option<&mut Vec<(Reg, Reg)>>,
    many: &mut Vec<(Reg, Vec<(ModuleId, &'d str)>)>,
) -> Vec<(&'d Module, Vec<Reg>, Vec<Reg>)> {
    // modules of other zones that feed this one come first
    let mods: Vec<&Module> =
        foreign.iter().filter_map(|m| doc.modules.get(m)).chain(doc.modules_on(grid).filter(|m| keep(m))).collect();
    let idx = |id: ModuleId| mods.iter().position(|m| m.id == id);
    let edges = edges_of(doc, grid, &idx);
    let x: Vec<f32> = mods.iter().map(|m| m.pos.0).collect();
    let pairs: Vec<(usize, usize)> = edges.iter().map(|(a, _, b, _)| (*a, *b)).collect();
    let (order, fed) = sat_modules::order_of(&x, &pairs, back.is_some());
    let mut regs: HashMap<(usize, &str), Reg> = HashMap::new();
    for (a, pa, b, _) in &edges {
        if order.contains(a) && order.contains(b) && !regs.contains_key(&(*a, *pa)) {
            let r = regs.len() as Reg;
            regs.insert((*a, *pa), r);
        }
    }
    // modulation routes read their source (and via) outputs too, and other
    // zones read the outputs in `extra`
    for port in doc.routes_on(grid).flat_map(|r| std::iter::once(&r.from).chain(r.via.as_ref())).chain(extra) {
        if let Some(a) = idx(port.module)
            && order.contains(&a)
            && !regs.contains_key(&(a, port.port.as_str()))
        {
            let n = regs.len() as Reg;
            regs.insert((a, port.port.as_str()), n);
        }
    }
    // a feedback cable's input reads a register of its own
    let mut late: HashMap<usize, Reg> = HashMap::new();
    let mut next = regs.len() as Reg;
    if let Some(back) = back {
        for &e in &fed {
            let (a, pa, b, _) = edges[e];
            let Some(&from) = regs.get(&(a, pa)) else { continue };
            if !order.contains(&b) {
                continue;
            }
            back.push((from, next));
            late.insert(e, next);
            next += 1;
        }
    }
    order
        .iter()
        .map(|&i| {
            let m = mods[i];
            let ports = sat_modules::ports(&m.kind);
            let ins = ports
                .iter()
                .filter(|p| p.input)
                .map(|p| {
                    let into =
                        |(a, _, b, pb): &(usize, &str, usize, &str)| *b == i && *pb == p.key && order.contains(a);
                    let from: Vec<_> = edges.iter().filter(|e| into(e)).map(|e| (mods[e.0].id, e.1)).collect();
                    if from.len() > 1 && from.iter().all(|(m, _)| foreign.contains(m)) {
                        many.push((next, from));
                        next += 1;
                        return next - 1;
                    }
                    match edges.iter().position(into) {
                        Some(e) if fed.contains(&e) => late.get(&e).copied().unwrap_or(NONE),
                        Some(e) => regs.get(&(edges[e].0, edges[e].1)).copied().unwrap_or(NONE),
                        None => NONE,
                    }
                })
                .collect();
            let outs =
                ports.iter().filter(|p| !p.input).map(|p| regs.get(&(i, p.key)).copied().unwrap_or(NONE)).collect();
            (m, ins, outs)
        })
        .collect()
}

/// A zone's cables between the modules `idx` finds: (from module, from
/// port, to module, to port).
fn edges_of<'d>(
    doc: &'d Document,
    grid: ZoneId,
    idx: &impl Fn(ModuleId) -> Option<usize>,
) -> Vec<(usize, &'d str, usize, &'d str)> {
    // (an instrument that plays notes as they are reads no signals)
    let heard = |m: ModuleId| {
        doc.modules.get(&m).is_some_and(|m| ins::plays(&m.kind) && sat_modules::wires::route(doc, m).is_some())
    };
    doc.cables_on(grid)
        .filter(|k| !heard(k.to.module))
        .filter_map(|k| Some((idx(k.from.module)?, k.from.port.as_str(), idx(k.to.module)?, k.to.port.as_str())))
        .collect()
}

/// Builds a voice patch from the patch modules on `grid`, in dependency
/// order (modules caught in a cycle are left out), with each module's slot.
pub fn build_patch(doc: &Document, grid: ZoneId) -> Option<(Patch, Vec<ModuleId>)> {
    let track = doc.zones.get(&grid).and_then(|z| doc.tracks.get(&z.track))?;
    let link = Link { wiring: Wiring::of(doc, track), ..Link::default() };
    build_patch_linked(doc, grid, &link).map(|b| (b.patch, b.slots))
}

/// The wavetables of the modules in `slots`: built in, or made from the
/// module's own sound (silent until it has one).
fn tables(doc: &Document, slots: &[ModuleId], sounds: &Sounds) -> Vec<(u16, Arc<Wavetable>)> {
    let table = |m: &Module| {
        let i = param_values(doc, m)[0].round().max(0.0) as usize;
        if i < ins::OWN_TABLE { Some(Wavetable::built_in(i)) } else { sat_engine::wavetable_of(sounds.get(&m.audio?)?) }
    };
    slots
        .iter()
        .enumerate()
        .filter_map(|(i, id)| Some((i as u16, doc.modules.get(id).filter(|m| m.kind == ins::WAVETABLE)?)))
        .filter_map(|(i, m)| Some((i, table(m)?)))
        .collect()
}

/// The sounds of the granular modules in `slots` (silent until they have
/// one).
fn grain_sounds(doc: &Document, slots: &[ModuleId], sounds: &Sounds) -> Vec<(u16, Arc<Sample>)> {
    let sound = |id| {
        let m: &Module = doc.modules.get(id).filter(|m| m.kind == ins::GRANULAR)?;
        sounds.get(&m.audio?).cloned()
    };
    slots.iter().enumerate().filter_map(|(i, id)| Some((i as u16, sound(id)?))).collect()
}

/// What a track's patch sends across to its fx zone: the instrument
/// outputs that fx cables and fx routes read (in a
/// stable order), and where they go.
#[derive(Debug, Default)]
struct Link {
    exports: Vec<PortRef>,
    taps: Option<Arc<Taps>>,
    /// How the track's note modules are cabled in.
    wiring: Wiring,
    /// The fx outputs that cables into the patch read, a block late
    /// (in a stable order), and where they go.
    backs: Vec<PortRef>,
    returns: Option<Arc<Returns>>,
    /// The project's buses, if it has sends.
    bus: Option<Arc<BusPlan>>,
    /// Instruments playing beside the patch whose `out` is cabled into the
    /// fx zone (in a stable order), and where they go: out `i` is channels
    /// `2i` and `2i + 1`.
    outs: Vec<PortRef>,
    out_taps: Option<Arc<Taps>>,
    /// Patch outputs that leave as a voice out's sound does, but into a
    /// mix before the fx `in` (and what a voice out sends to any effect):
    /// `i` is signals `exports.len() + 2i` (left) and the next of `taps`.
    sides: Vec<PortRef>,
}

/// The project's buses and the lane each send writes: a cable into a
/// voice-patch send, or an fx send.
#[derive(Debug)]
struct BusPlan {
    buses: Arc<Buses>,
    cables: HashMap<CableId, u16>,
    fx: HashMap<ModuleId, u16>,
}

impl BusPlan {
    fn of(doc: &Document) -> Option<BusPlan> {
        let mut lanes = Vec::new();
        let (mut cables, mut fx) = (HashMap::new(), HashMap::new());
        for m in doc.modules.values().filter(|m| bus::is_send(&m.kind)) {
            let b = bus::bus_of(m) as u16;
            if m.kind == sat_modules::fx::FX_SEND {
                fx.insert(m.id, lanes.len() as u16);
                lanes.push(b);
                continue;
            }
            let to = PortRef::new(m.id, "in");
            for k in doc.cables.values().filter(|k| k.to == to) {
                cables.insert(k.id, lanes.len() as u16);
                lanes.push(b);
            }
        }
        (!lanes.is_empty()).then(|| BusPlan { buses: Arc::new(Buses::new(lanes)), cables, fx })
    }
}

impl Link {
    fn of(doc: &Document, tr: &Track, max_block: usize) -> Link {
        let wiring = Wiring::of(doc, tr);
        let (Some(ig), Some(fg)) = (tr.instrument_zone, tr.fx_zones.front().copied()) else {
            return Link { wiring, ..Link::default() };
        };
        let mut backs: Vec<PortRef> = doc
            .cables_on(ig)
            .filter(|k| doc.modules.get(&k.from.module).is_some_and(|m| m.zone == fg))
            .map(|k| k.from.clone())
            .collect();
        backs.sort();
        backs.dedup();
        let returns = (!backs.is_empty()).then(|| Arc::new(Returns::new(backs.len())));
        let ins = |p: &PortRef| doc.modules.get(&p.module).is_some_and(|m| m.zone == ig);
        let own = |p: &PortRef| doc.modules.get(&p.module).is_some_and(|m| ins::plays(&m.kind) && !ins::inside(doc, m));
        // a layer's own out only goes somewhere when the fx zone runs
        let runs = |k: &str| doc.modules_on(fg).any(|m| m.kind == k);
        let mut outs: Vec<PortRef> = if runs(sat_modules::fx::FX_IN) && runs(sat_modules::fx::FX_OUT) {
            doc.cables_on(fg).map(|k| k.from.clone()).filter(|p| ins(p) && own(p)).collect()
        } else {
            Vec::new()
        };
        outs.sort();
        outs.dedup();
        let out_taps = (!outs.is_empty()).then(|| Arc::new(Taps::new(2 * outs.len(), max_block)));
        let mut sides: Vec<PortRef> = doc
            .cables_on(fg)
            .filter(|k| aside(doc, k) && ins(&k.from) && !own(&k.from))
            .map(|k| k.from.clone())
            .collect();
        sides.sort();
        sides.dedup();
        let mut exports: Vec<PortRef> = doc
            .cables_on(fg)
            .filter(|k| !ins::joins(doc, k) && !aside(doc, k))
            .map(|k| k.from.clone())
            .chain(doc.routes_on(fg).flat_map(|r| std::iter::once(r.from.clone()).chain(r.via.clone())))
            .filter(|p| ins(p) && !own(p))
            .collect();
        exports.sort();
        exports.dedup();
        let signals = exports.len() + 2 * sides.len();
        let taps = (signals > 0).then(|| Arc::new(Taps::new(signals, max_block)));
        Link { exports, taps, wiring, backs, returns, bus: None, outs, out_taps, sides }
    }

    fn index(&self, p: &PortRef) -> Option<u16> {
        self.exports.iter().position(|e| e == p).map(|i| i as u16)
    }
}

/// Does cable `k`, into an fx zone that runs, carry a patch output as its
/// voices would play it into the track (in stereo, with the notes' gain and
/// pan): into a mix on the way in, or from a voice out into any effect?
fn aside(doc: &Document, k: &sat_doc::Cable) -> bool {
    use sat_modules::fx::{FX_IN, FX_OUT, MERGE};
    let (Some(a), Some(b)) = (doc.modules.get(&k.from.module), doc.modules.get(&k.to.module)) else { return false };
    let runs = |kind: &str| doc.modules_on(b.zone).any(|m| m.kind == kind);
    let here = a.zone != b.zone && b.kind != FX_IN && runs(FX_IN) && runs(FX_OUT);
    here && (a.kind == ins::VOICE_OUT || (b.kind == MERGE && ins::enters(doc, b)))
}

/// How a route reads its source: `source × scale + offset`, by the
/// route's polarity and whether the source swings both ways.
fn polarity(doc: &Document, r: &sat_doc::ModRoute) -> (f32, f32) {
    let natural = sat_modules::instrument::bipolar_out(&doc.modules[&r.from.module].kind, &r.from.port);
    let want = match r.polarity {
        Polarity::Auto => natural,
        Polarity::Uni => false,
        Polarity::Bi => true,
    };
    match (natural, want) {
        (true, false) => (0.5, 0.5),
        (false, true) => (2.0, -1.0),
        _ => (1.0, 0.0),
    }
}

/// Voices to make room for in the patch of `grid`: what its voices knob is
/// at, or as many as it goes to where something can turn it up mid-song.
/// With no voice out, the most its samplers and drum racks ask for.
fn voice_room(doc: &Document, grid: ZoneId) -> usize {
    let most =
        |keep: &dyn Fn(&Module) -> bool| doc.modules_on(grid).filter(|m| keep(m)).map(|m| module_voices(doc, m)).max();
    most(&|m| m.kind == ins::VOICE_OUT).or_else(|| most(&|m| ins::inside(doc, m))).unwrap_or(0)
}

/// The same for the instrument `m`.
fn module_voices(doc: &Document, m: &Module) -> usize {
    let Some(spec) = sat_modules::params_of(&m.kind).iter().find(|s| s.key == ins::VOICES) else { return 0 };
    let target = ParamTarget::Module { module: m.id, param: spec.key.into() };
    let bound = doc
        .zones
        .get(&m.zone)
        .is_some_and(|z| z.slots.values().any(|s| s.binds.iter().any(|b| b.module == m.id && b.param == spec.key)));
    let drawn = doc.lanes.values().any(|l| l.target == target)
        || doc.clips.values().any(|c| c.envelopes.contains_key(&target) || c.snapshot.contains_key(&target));
    let moved = doc.mod_routes.values().any(|r| r.module == m.id && r.param == spec.key);
    if bound || drawn || moved {
        return spec.max as usize;
    }
    m.params.get(spec.key).copied().unwrap_or(spec.default).round().max(1.0) as usize
}

fn build_patch_linked(doc: &Document, grid: ZoneId, link: &Link) -> Option<Built> {
    voiced(doc, grid).then(|| build_patch_of(doc, grid, link, true)).flatten()
}

/// Whether the modules of `grid` play as a voice patch: they have a way out
/// (a voice out, or a cable into the effects), or an instrument plays inside.
fn voiced(doc: &Document, grid: ZoneId) -> bool {
    let fx = doc.zones.get(&grid).and_then(|z| doc.tracks.get(&z.track)).and_then(|t| t.fx_zones.front().copied());
    let here = |id: ModuleId| doc.modules.get(&id).is_some_and(|m| m.zone == grid && !ins::plays(&m.kind));
    doc.modules_on(grid).any(|m| m.kind == ins::VOICE_OUT || ins::inside(doc, m))
        || fx.is_some_and(|fx| doc.cables_on(fx).any(|k| here(k.from.module)))
}

/// The slot of what is in a patch beside its modules.
const NO_MODULE: ModuleId = ModuleId::from_u128(0);

/// The patch modules of `grid` as one patch: a voice's, or (not `voice`)
/// one that runs all the time to move the knobs and drive the clocks of the
/// note modules. The instruments cabled into a voice's play in it (they have
/// to be given to [`Patch::players`]).
fn build_patch_of(doc: &Document, grid: ZoneId, link: &Link, voice: bool) -> Option<Built> {
    let wiring = &link.wiring;
    let mut out = Vec::new();
    let mut slots = Vec::new();
    let mut feedback = Vec::new();
    // modules of other zones read here: sources as CV, the fx sending back
    let mut foreign: Vec<ModuleId> = wiring.sources.iter().map(|g| g.module).collect();
    for p in &link.backs {
        if !foreign.contains(&p.module) {
            foreign.push(p.module);
        }
    }
    // what the sends here send: each cable into one is a lane of the buses
    let sent: Vec<(PortRef, u16)> = match &link.bus {
        Some(plan) => doc
            .cables_on(grid)
            .filter_map(|k| Some((k.from.clone(), *plan.cables.get(&k.id)?)))
            .filter(|(p, _)| doc.modules.get(&p.module).is_some_and(|m| m.zone == grid))
            .collect(),
        None => Vec::new(),
    };
    // what is cabled into the way into the effects leaves as a voice out's does
    let fx = doc.zones.get(&grid).and_then(|z| doc.tracks.get(&z.track)).and_then(|t| t.fx_zones.front().copied());
    let leaving: Vec<PortRef> = match fx.filter(|_| voice) {
        Some(fx) => {
            // (where the effects don't run, a mix there is passed by)
            let straight = |k: &&sat_doc::Cable| {
                let Some(to) = doc.modules.get(&k.to.module) else { return false };
                ins::joins(doc, k) || (!link.sides.contains(&k.from) && !aside(doc, k) && ins::enters(doc, to))
            };
            let from = |k: &sat_doc::Cable| doc.modules.get(&k.from.module).is_some_and(|m| m.zone == grid);
            let mut v: Vec<_> =
                doc.cables_on(fx).filter(|k| from(k)).filter(straight).map(|k| k.from.clone()).collect();
            v.sort();
            v
        }
        None => Vec::new(),
    };
    // (with no way into the effects to cable, an instrument is just heard)
    let mut leaving = leaving;
    if voice && !fx.is_some_and(|fx| doc.modules_on(fx).any(|m| m.kind == sat_modules::fx::FX_IN)) {
        let here = || doc.modules_on(grid).filter(|m| ins::inside(doc, m));
        let loose = |m: &&Module| !doc.cables.values().any(|k| k.from.module == m.id);
        leaving.extend(here().filter(loose).map(|m| PortRef::new(m.id, "out")));
    }
    let mut extra = link.exports.clone();
    let sides: &[PortRef] = if voice { &link.sides } else { &[] };
    extra.extend(leaving.iter().chain(sides).cloned());
    extra.extend(sent.iter().map(|(p, _)| p.clone()));
    // (a lane is read at the module that stands for it)
    extra.extend(pinned(doc));
    let keep = |m: &Module| match ins::plays(&m.kind) {
        true => voice && ins::inside(doc, m),
        false => vkind(&m.kind).is_some() || [ins::BUS_RECEIVE, ins::NOTE_SPLIT].contains(&m.kind.as_str()),
    };
    let inside = voice;
    // the pictures of cables into instruments that read no signals
    extra.extend(doc.cables_on(grid).filter(|k| wiring.source(k.from.module).is_some()).map(|k| k.from.clone()));
    let mut many = Vec::new();
    let nodes = graph(doc, grid, keep, &extra, &foreign, Some(&mut feedback), &mut many);
    let used = nodes.iter().flat_map(|(_, i, o)| i.iter().chain(o)).filter(|r| **r != NONE).max();
    let mut next = used.map_or(0, |r| r + 1);
    let mut regs: BTreeMap<(ModuleId, &'static str), Reg> = BTreeMap::new();
    for (m, _, o) in &nodes {
        let outs = sat_modules::ports(&m.kind).iter().filter(|q| !q.input).zip(o);
        regs.extend(outs.filter(|(_, r)| **r != NONE).map(|(q, r)| ((m.id, q.key), *r)));
    }
    let mut units: HashMap<ModuleId, Reg> = HashMap::new();
    for p in doc.routes_on(grid).flat_map(|r| std::iter::once(&r.from).chain(&r.via)).chain(&link.exports) {
        if p.port == "pitch" && wiring.source(p.module).is_some() && !units.contains_key(&p.module) {
            units.insert(p.module, next);
            next += 1;
        }
    }
    let mut ports = Vec::new();
    let mut sources: Vec<Vec<Node>> = Vec::new();
    // the note sources: one module for what all the notes of one say, one
    // for each ring's gate, and one for an input that reads another in each
    // clip
    let mut source = |outs: &[(usize, Reg)], nodes: Vec<Node>| {
        let mut vm = VModule::new(VKind::Source);
        outs.iter().for_each(|(k, r)| vm.outs[*k] = *r);
        vm.params[0] = sources.len() as f32;
        sources.push(nodes);
        out.push(vm);
        slots.push(NO_MODULE);
    };
    for (i, g) in wiring.sources.iter().enumerate() {
        let lead = g.module;
        let mut all = Vec::new();
        for ((_, port), reg) in regs.iter().filter(|((m, _), _)| *m == lead) {
            match sat_modules::wires::ring_of(port) {
                Some(r) => source(&[(1, *reg)], vec![wiring.node((i, Some(r)), !inside)]),
                None => all.extend(signal_of(port).map(|k| (k, *reg))),
            }
        }
        if !all.is_empty() {
            source(&all, vec![wiring.node((i, None), !inside)]);
        }
        if let Some(reg) = units.get(&lead) {
            source(&[(0, *reg)], vec![Node { out: Some(PITCH_UNIT), ..wiring.node((i, None), !inside) }]);
        }
        let reg = |key: &str| regs.get(&(lead, key)).copied().unwrap_or(NONE);
        ports.extend(shown_ports(doc, lead, reg));
    }
    for (reg, from) in many {
        let of = |(m, port): &(ModuleId, &str)| {
            let (g, ring) = (wiring.source(*m)?, sat_modules::wires::ring_of(port));
            let k = ring.map_or_else(|| signal_of(port), |_| Some(1))?;
            Some(Node { out: Some(k as u8), ..wiring.node((g, ring), !inside) })
        };
        source(&[(0, reg)], from.iter().filter_map(of).collect());
    }
    let mut backs = false;
    let mut rows = HashMap::new();
    let mut bus_reads: Vec<u16> = Vec::new();
    for (m, i, o) in nodes.into_iter().filter(|(m, _, _)| wiring.source(m.id).is_none()) {
        let back = link.backs.iter().any(|p| p.module == m.id);
        let reg = |key: &str| regs.get(&(m.id, key)).copied().unwrap_or(NONE);
        if m.kind == ins::NOTE_SPLIT {
            // one for each gate out that goes anywhere
            for (row, r) in o.iter().enumerate().filter(|(_, r)| **r != NONE) {
                let Some((lo, hi)) = ins::split_range(m, &(row + 1).to_string()) else { continue };
                let mut vm = VModule::new(VKind::Range);
                (vm.ins[0], vm.ins[1], vm.outs[0]) = (i[0], i[1], *r);
                (vm.params[0], vm.params[1]) = (lo as f32, hi as f32);
                rows.insert(out.len(), row);
                out.push(vm);
                slots.push(m.id);
            }
            ports.extend(shown_ports(doc, m.id, reg));
            continue;
        }
        let kind = match back {
            true => VKind::BackIn,
            _ if m.kind == ins::BUS_RECEIVE => VKind::BackIn,
            _ => vkind(&m.kind)?,
        };
        backs |= back;
        let mut vm = VModule::new(kind);
        for (j, r) in i.iter().take(4).enumerate() {
            vm.ins[j] = *r;
        }
        for (j, r) in o.iter().take(MAX_OUTS).enumerate() {
            vm.outs[j] = *r;
        }
        vm.params = if back {
            // each output: which signal sent back it carries
            let mut p = [-1.0; MAX_PARAMS];
            let outs = sat_modules::ports(&m.kind).iter().filter(|q| !q.input);
            for (j, q) in outs.enumerate().take(MAX_OUTS.min(MAX_PARAMS)) {
                if let Some(s) = link.backs.iter().position(|b| b.module == m.id && b.port == q.key) {
                    p[j] = s as f32;
                }
            }
            p
        } else if m.kind == ins::BUS_RECEIVE {
            // a receive hears its bus, past the signals sent back
            let mut p = [-1.0; MAX_PARAMS];
            if link.bus.is_some() {
                let b = bus::bus_of(m) as u16;
                let j = bus_reads.iter().position(|x| *x == b).unwrap_or_else(|| {
                    bus_reads.push(b);
                    bus_reads.len() - 1
                });
                p[0] = (sat_engine::BUS_SIGNAL + j) as f32;
            }
            p
        } else {
            param_values(doc, m)
        };
        if kind == VKind::VoiceOut {
            // cabled, its sound goes there alone
            let straight = ins::falls_in(doc, m) || leaving.iter().any(|p| p.module == m.id);
            vm.params[ASIDE] = if straight { 0.0 } else { 1.0 };
        }
        // the fx shows its own ports
        if !back {
            ports.extend(shown_ports(doc, m.id, reg));
        }
        out.push(vm);
        slots.push(m.id);
    }
    let mut built = Built { patch: Patch::default(), slots, regs, units, rows };
    let mut routes = Vec::new();
    for r in doc.routes_on(grid) {
        let specs = sat_modules::params_of(&doc.modules[&r.module].kind);
        let Some(param) = specs.iter().position(|s| s.key == r.param) else { continue };
        let spec = &specs[param];
        let here = |i: &usize| match built.rows.get(i) {
            Some(row) => *row == param / 2,
            None => param < MAX_PARAMS,
        };
        let mut at = (0..built.slots.len()).filter(|i| built.slots[*i] == r.module);
        let Some(to) = at.find(here) else { continue };
        let param = if built.rows.contains_key(&to) { param % 2 } else { param };
        let src = built.knob(&r.from);
        if src == NONE {
            continue;
        }
        let curve = ModCurve { min: spec.min, max: spec.max, log: spec.log(), whole: spec.whole() };
        let (scale, offset) = polarity(doc, r);
        let via = r.via.as_ref().map_or(NONE, |v| built.knob(v));
        routes.push(Route { module: to as u16, param: param as u8, src, depth: r.depth, curve, scale, offset, via });
    }
    // the engine runs them grouped by knob; the tap has a row per group
    routes.sort_by_key(|r| (r.module, r.param));
    let room = voice_room(doc, grid);
    let tap = (!routes.is_empty()).then(|| Arc::new(ModTap::new(routes.len(), room)));
    // the outputs the fx zone reads, voices summed
    let reg = |p: &PortRef| built.reg(p);
    let mut exports: Vec<Reg> = link.exports.iter().map(reg).collect();
    let sent: Vec<(Reg, u16)> = sent.iter().map(|(p, lane)| (reg(p), *lane)).filter(|(r, _)| *r != NONE).collect();
    // (a voice out's own sound is there already)
    let voice = |p: &PortRef| doc.modules.get(&p.module).is_some_and(|m| m.kind == ins::VOICE_OUT);
    let leaving: Vec<Reg> = leaving.iter().filter(|p| !voice(p)).map(reg).filter(|r| *r != NONE).collect();
    let place = |p: &PortRef| built.slots.iter().position(|m| *m == p.module).filter(|_| voice(p));
    let sides: Vec<(Reg, Option<usize>)> = sides.iter().map(|p| (reg(p), place(p))).collect();
    for r in leaving {
        let mut vm = VModule::new(VKind::VoiceOut);
        vm.ins[0] = r;
        out.push(vm);
    }
    // what goes into a mix before the effects: left and right registers of
    // its own, written as a voice out plays
    for (r, slot) in sides {
        let pair = match (r, slot) {
            (NONE, _) => [NONE; 2],
            (left, Some(i)) => {
                out[i].outs[1] = next;
                [left, next]
            }
            (r, None) => {
                let mut vm = VModule::new(VKind::VoiceOut);
                vm.ins[0] = r;
                vm.params[ASIDE] = 1.0;
                (vm.outs[0], vm.outs[1]) = (next, next + 1);
                out.push(vm);
                [next, next + 1]
            }
        };
        next += 2;
        exports.extend(pair);
    }
    let taps = if exports.iter().any(|r| *r != NONE) {
        // an export that found no register reads as silence
        link.taps.clone()
    } else {
        exports.clear();
        None
    };
    // then what the sends send
    let mut sends = Vec::new();
    for (r, lane) in sent {
        let e = exports.iter().position(|x| *x == r).unwrap_or_else(|| {
            exports.push(r);
            exports.len() - 1
        });
        sends.push((e as u16, lane));
    }
    let returns = if backs { link.returns.clone() } else { None };
    let buses =
        (!sends.is_empty() || !bus_reads.is_empty()).then(|| link.bus.as_ref().map(|b| b.buses.clone())).flatten();
    built.patch = Patch {
        mods: out,
        routes,
        room,
        tap,
        exports,
        taps,
        feedback,
        returns,
        bus_reads,
        sends,
        buses,
        tables: Vec::new(),
        sounds: Vec::new(),
        curves: Arc::from([]),
        ports,
        probes: None,
        players: Vec::new(),
        sources,
        free: inside && wiring.free,
    };
    Some(built)
}

/// The place among what a [`VKind::Source`] puts out of output `port` of a
/// note module.
fn signal_of(port: &str) -> Option<usize> {
    ["pitch", "gate", "vel", "pan", "gain", "pressure", "slide"].iter().position(|p| *p == port)
}

const _: () = assert!(sat_modules::fx::BYPASS_INDEX as usize == FX_PARAMS - 1);

fn fx_kind(kind: &str) -> Option<FxKind> {
    use sat_modules::fx as f;
    Some(match kind {
        f::FX_IN => FxKind::In,
        f::FX_OUT => FxKind::Out,
        f::EQ => FxKind::Eq,
        f::PEQ => FxKind::Peq,
        f::COMP => FxKind::Comp,
        f::DELAY => FxKind::Delay,
        f::REVERB => FxKind::Reverb,
        f::HALL => FxKind::Hall,
        f::CONVOLUTION => FxKind::Convolution,
        f::FILTER_DELAY => FxKind::FilterDelay,
        f::DRIVE => FxKind::Drive,
        f::AMP => FxKind::Amp,
        f::TAPE => FxKind::Tape,
        f::LIMITER => FxKind::Limiter,
        f::FX_FILTER => FxKind::Filter,
        f::SPLIT => FxKind::Split,
        f::BAND_SPLIT => FxKind::Bands,
        f::PITCH => FxKind::Pitch,
        f::MERGE => FxKind::Merge,
        f::CHORUS => FxKind::Chorus,
        f::FLANGER => FxKind::Flanger,
        f::PHASER => FxKind::Phaser,
        f::TREMOLO => FxKind::Tremolo,
        f::CRUSH => FxKind::Crush,
        f::GATE => FxKind::Gate,
        f::UTILITY => FxKind::Utility,
        f::RING_MOD => FxKind::RingMod,
        f::PLUGIN => FxKind::External,
        f::FX_SEND => FxKind::BusSend,
        f::FX_LFO => FxKind::Mod(VKind::Lfo),
        f::FX_RANDOM => FxKind::Mod(VKind::Random),
        f::FX_FOLLOWER => FxKind::Mod(VKind::Follower),
        f::FX_RECEIVE => FxKind::BusRecv,
        k if f::shows_audio(k) => FxKind::Watch,
        _ => return None,
    })
}

/// What convolution `m` answers with at `rate`; `None` for other modules,
/// and when its own sound is not there.
fn impulse(m: &Module, doc: &Document, sounds: &Sounds, rate: f32) -> Option<Arc<sat_dsp::convolve::Impulse>> {
    if m.kind != sat_modules::fx::CONVOLUTION {
        return None;
    }
    let v = param_values(doc, m);
    let space = v[0].round().max(0.0) as usize;
    let own = if space >= sat_modules::fx::OWN_SPACE { Some(sounds.get(&m.audio?)?) } else { None };
    Some(sat_engine::impulse_of(space, own, rate, v[1], v[7] > 0.5))
}

/// Which input of its fx module `p` is, if it is heard.
fn input_at(doc: &Document, p: &PortRef) -> Option<usize> {
    let m = doc.modules.get(&p.module)?;
    let mut ins = sat_modules::ports(&m.kind).iter().filter(|q| q.input);
    ins.position(|q| q.key == p.port).filter(|j| *j < inputs(m))
}

/// Builds the fx chain of `grid`, in dependency order, with each module's
/// slot. `None` (audio passes through) unless the grid has both an `in` and
/// an `out`.
pub fn build_fx(doc: &Document, grid: ZoneId) -> Option<(Vec<FxModule>, Vec<ModuleId>)> {
    build_fx_linked(doc, grid, &Link::default()).map(|f| (f.mods, f.slots))
}

/// The inputs of fx module `m` that are heard: a mix's only as far as it
/// shows them.
fn inputs(m: &Module) -> usize {
    sat_modules::counted(m).unwrap_or(FX_INS).min(FX_INS)
}

/// An fx zone compiled, with what it reads from the track's patch.
struct FxBuild {
    mods: Vec<FxModule>,
    slots: Vec<ModuleId>,
    /// (patch signal, register).
    imports: Vec<(u16, Reg)>,
    /// The same for those in stereo: (left signal, register).
    pairs: Vec<(u16, Reg)>,
    /// Knobs the patch signals move.
    routes: Vec<Route>,
    /// The register of each signal sent back to the patch.
    sends: Vec<Reg>,
    /// The lane each send module writes: (slot, lane).
    lanes: Vec<(u16, u16)>,
    /// Some module sends to or hears the buses.
    bused: bool,
    /// (layer out, register).
    out_imports: Vec<(u16, Reg)>,
    /// The ports it can show.
    ports: Vec<(u64, Reg)>,
}

fn build_fx_linked(doc: &Document, grid: ZoneId, link: &Link) -> Option<FxBuild> {
    use sat_modules::fx as f;
    let has = |k: &str| doc.modules_on(grid).any(|m| m.kind == k);
    if !has(f::FX_IN) || !has(f::FX_OUT) {
        return None;
    }
    let mut out = Vec::new();
    let mut slots = Vec::new();
    let mut extra = link.backs.clone();
    extra.extend(pinned(doc));
    for (m, i, o) in graph(doc, grid, |m| fx_kind(&m.kind).is_some(), &extra, &[], None, &mut Vec::new()) {
        let mut fm = FxModule::new(fx_kind(&m.kind)?, m.id.0.as_u128() as u64);
        for (j, r) in i.iter().take(inputs(m)).enumerate() {
            fm.ins[j] = *r;
        }
        for (j, r) in o.iter().take(2).enumerate() {
            fm.outs[j] = *r;
        }
        let v = param_values(doc, m);
        fm.params[..FX_PARAMS - 1].copy_from_slice(&v[..FX_PARAMS - 1]);
        fm.params[FX_PARAMS - 1] = if f::bypassed(m) { 1.0 } else { 0.0 };
        out.push(fm);
        slots.push(m.id);
    }
    // cables in from the patch: one register per patch signal
    let mut next =
        out.iter().flat_map(|m| m.ins.iter().chain(&m.outs)).filter(|r| **r != NONE).map(|r| r + 1).max().unwrap_or(0);
    let mut imports: Vec<(u16, Reg)> = Vec::new();
    let mut pairs: Vec<(u16, Reg)> = Vec::new();
    for k in doc.cables_on(grid) {
        let side = link.sides.iter().position(|s| *s == k.from).filter(|_| aside(doc, k));
        let (from, e) = match side {
            Some(i) => (&mut pairs, Some((link.exports.len() + 2 * i) as u16)),
            None => (&mut imports, link.index(&k.from)),
        };
        let Some(e) = e else { continue };
        let p = &k.to;
        let Some(slot) = slots.iter().position(|m| *m == p.module).filter(|_| !ins::joins(doc, k)) else { continue };
        let Some(j) = input_at(doc, p) else { continue };
        let reg = match from.iter().find(|(i, _)| *i == e) {
            Some((_, r)) => *r,
            None => {
                from.push((e, next));
                next += 1;
                next - 1
            }
        };
        out[slot].ins[j] = reg;
    }
    // cables in from samplers and 808s playing here on their own
    let mut out_imports: Vec<(u16, Reg)> = Vec::new();
    for k in doc.cables_on(grid) {
        let Some(e) = link.outs.iter().position(|o| *o == k.from) else { continue };
        let p = &k.to;
        let e = e as u16;
        let Some(slot) = slots.iter().position(|m| *m == p.module) else { continue };
        let Some(j) = input_at(doc, p) else { continue };
        let reg = match out_imports.iter().find(|(i, _)| *i == e) {
            Some((_, r)) => *r,
            None => {
                out_imports.push((e, next));
                next += 1;
                next - 1
            }
        };
        // (what joins the track's own sound is there already)
        if !ins::joins(doc, k) {
            out[slot].ins[j] = reg;
        }
    }
    // knobs the patch's signals move
    let mut routes = Vec::new();
    // a signal of the patch, or an output here
    let signal = |p: &PortRef| {
        link.index(p).or_else(|| {
            let i = slots.iter().position(|m| *m == p.module)?;
            let outs = sat_modules::ports(&doc.modules[&p.module].kind).iter().filter(|q| !q.input);
            let reg = out[i].outs[outs.map(|q| q.key).position(|k| k == p.port).filter(|k| *k < 2)?];
            (reg != NONE).then(|| reg + OWN_SIGNAL)
        })
    };
    for r in doc.routes_on(grid) {
        let (Some(src), Some(to)) = (signal(&r.from), slots.iter().position(|m| *m == r.module)) else { continue };
        let kind = &doc.modules[&r.module].kind;
        let Some(param) = fx_param(kind, &r.param) else { continue };
        let Some(spec) = sat_modules::spec(kind, &r.param) else { continue };
        let curve = ModCurve { min: spec.min, max: spec.max, log: spec.log(), whole: spec.whole() };
        let (scale, offset) = polarity(doc, r);
        let via = r.via.as_ref().and_then(signal).unwrap_or(NONE);
        routes.push(Route { module: to as u16, param, src, depth: r.depth, curve, scale, offset, via });
    }
    // outputs sent back to the patch
    let sends = link
        .backs
        .iter()
        .map(|p| {
            let Some(i) = slots.iter().position(|m| *m == p.module) else { return NONE };
            sat_modules::ports(&doc.modules[&p.module].kind)
                .iter()
                .filter(|q| !q.input)
                .position(|q| q.key == p.port)
                .and_then(|k| out[i].outs.get(k).copied())
                .unwrap_or(NONE)
        })
        .collect();
    let lanes = link
        .bus
        .as_ref()
        .map(|b| slots.iter().enumerate().filter_map(|(i, m)| Some((i as u16, *b.fx.get(m)?))).collect())
        .unwrap_or_default();
    let bused = out.iter().any(|m| matches!(m.kind, FxKind::BusSend | FxKind::BusRecv));
    let mut ports: Vec<(u64, Reg)> =
        slots.iter().zip(&out).flat_map(|(m, f)| shown_ports(doc, *m, out_regs(doc, *m, &f.outs))).collect();
    ports.extend(out_imports.iter().map(|(i, r)| (sat_modules::signals::port_key(&link.outs[*i as usize]), *r)));
    Some(FxBuild { mods: out, slots, imports, pairs, routes, sends, lanes, bused, out_imports, ports })
}

/// The engine's number of parameter `key` of an fx module of `kind`.
fn fx_param(kind: &str, key: &str) -> Option<u8> {
    let own = sat_modules::params_of(kind).iter().take(FX_PARAMS - 1).position(|s| s.key == key);
    own.map(|i| i as u8).or_else(|| sat_modules::peq::index(key).filter(|_| kind == sat_modules::fx::PEQ))
}

/// The parameters of an eq's bands, as its module's macros leave them.
fn eq_bands(doc: &Document, m: &Module) -> Vec<f32> {
    let m = sat_modules::macros::resolved(doc, m);
    sat_modules::peq::values(|k| m.params.get(k).copied())
}

/// Live parameter targets of the modules in `slots`: every spec parameter,
/// plus the bypass switch of fx modules.
fn module_targets(doc: &Document, slots: &[ModuleId]) -> Vec<(ParamTarget, Param)> {
    let mut targets = Vec::new();
    for (slot, id) in slots.iter().enumerate() {
        // (what is beside the modules, and a note split, which is worked out
        // again when a knob of it turns)
        let Some(m) = doc.modules.get(id).filter(|m| m.kind != ins::NOTE_SPLIT) else { continue };
        let slot = slot as u16;
        for (index, s) in sat_modules::params_of(&m.kind).iter().take(MAX_PARAMS).enumerate() {
            // a bus is fixed when compiled (see `sat_modules::shapes_notes`)
            if s.key == bus::BUS && (bus::is_send(&m.kind) || bus::is_receive(&m.kind)) {
                continue;
            }
            let target = ParamTarget::Module { module: *id, param: s.key.into() };
            targets.push((target, Param::Module { slot, index: index as u8 }));
        }
        if m.kind == sat_modules::fx::PEQ {
            for s in sat_modules::peq::params(m) {
                let target = ParamTarget::Module { module: *id, param: s.key.into() };
                targets.extend(sat_modules::peq::index(s.key).map(|index| (target, Param::Module { slot, index })));
            }
        }
        if sat_modules::fx::bypassable(&m.kind) {
            let target = ParamTarget::Module { module: *id, param: sat_modules::fx::BYPASS.into() };
            targets.push((target, Param::Module { slot, index: sat_modules::fx::BYPASS_INDEX }));
        }
    }
    targets
}

/// Where modules run in an instrument: each one, whether in its control
/// patch, and its slot.
type Places = Vec<(ModuleId, bool, u16)>;

/// A track's instrument: its node, where each module parameter lands in it,
/// and where each module runs.
type Played = (NodeKind, Vec<(ParamTarget, Param)>, Places);

/// The modules in `slots` and their slots.
fn places(slots: &[ModuleId], control: bool) -> impl Iterator<Item = (ModuleId, bool, u16)> + '_ {
    slots.iter().enumerate().map(move |(i, m)| (*m, control, i as u16))
}

/// The instrument a track plays its notes through, where each module
/// parameter lands in it, and where each module runs.
#[allow(clippy::too_many_arguments)]
fn build_instrument(
    doc: &Document,
    track: &Track,
    events: Vec<NoteEvent>,
    sounds: &Sounds,
    taps: &mut HashMap<(ModuleId, String), (Arc<ModTap>, usize)>,
    link: &Link,
    plugins: &dyn Plugins,
    max_block: usize,
    shares: &Shares,
) -> Option<Played> {
    let g = track.instrument_zone?;
    // the instruments heard beside the patch: samplers, drum racks, 808s and
    // plugins side by side, each on its key range and the sources cabled
    // into it
    let fx = track.fx_zones.front().copied();
    let entry = fx.is_some_and(|fx| doc.modules_on(fx).any(|m| m.kind == sat_modules::fx::FX_IN));
    let heard = |m: &Module| {
        // with no way into the effects to cable, an instrument is just heard
        let loose = !entry && !doc.modules_on(g).any(|m| m.kind == ins::VOICE_OUT);
        loose || fx.is_some_and(|fx| doc.cables_on(fx).any(|k| k.from.module == m.id))
    };
    let mut beside: Vec<&Module> =
        doc.modules_on(g).filter(|m| ins::plays(&m.kind) && !ins::inside(doc, m) && heard(m)).collect();
    beside.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
    let layers =
        || beside.iter().map(|m| (player(doc, m, sounds, plugins), keys(doc, m, &link.wiring))).collect::<Vec<_>>();
    let wired = |i: Instrument| {
        let i = match &link.out_taps {
            Some(t) => {
                let outs = beside.iter().enumerate().filter_map(|(l, m)| {
                    let out = link.outs.iter().position(|p| p.module == m.id)? as u16;
                    let main = doc.cables.values().any(|k| k.from.module == m.id && ins::joins(doc, k));
                    Some((l, out, main))
                });
                i.with_outs(t.clone(), &outs.collect::<Vec<_>>())
            }
            None => i,
        };
        i.with_plugins(max_block)
    };
    let beside_ids: Vec<ModuleId> = beside.iter().map(|m| m.id).collect();
    if let Some(mut built) = build_patch_linked(doc, g, link) {
        built.patch.tables = tables(doc, &built.slots, sounds);
        built.patch.sounds = grain_sounds(doc, &built.slots, sounds);
        let Built { patch, slots, .. } = &mut built;
        let mut at: Places = places(slots, false).collect();
        let mut targets = module_targets(doc, slots);
        targets.extend(pad_targets(doc, slots, 0));
        for (i, id) in slots.iter().enumerate() {
            if let Some(m) = doc.modules.get(id).filter(|m| m.zone == g && ins::plays(&m.kind)) {
                let i = i as u16;
                let sound = player(doc, m, sounds, plugins);
                patch.players.push(match sat_modules::wires::route(doc, m) {
                    Some(_) => Player::new(i, sound, keys(doc, m, &link.wiring)),
                    None => Player::driven(i, sound, fixed_note(m) as f32),
                });
            }
        }
        if let Some(tap) = &built.patch.tap {
            let patch = &built.patch;
            let mut keys: Vec<(u16, u8)> = patch.routes.iter().map(|r| (r.module, r.param)).collect();
            keys.dedup();
            for (row, (m, p)) in keys.into_iter().enumerate() {
                let key = built.key(doc, m as usize, p as usize);
                taps.insert((built.slots[m as usize], key.to_string()), (tap.clone(), row));
            }
        }
        let mut i = Instrument::patch(events, built.patch);
        if !beside.is_empty() {
            i = wired(i.with_beside(layers()));
            let beside = |(t, p)| match p {
                Param::Module { slot, index } => (t, Param::Module { slot: slot | BESIDE, index }),
                p => (t, p),
            };
            targets.extend(module_targets(doc, &beside_ids).into_iter().map(beside));
            targets.extend(pad_targets(doc, &beside_ids, BESIDE));
        }
        let (i, own) = control(doc, g, link, sounds, i, shares, max_block);
        at.extend(own);
        return Some((NodeKind::Instrument(Box::new(i)), targets, at));
    }
    if !beside.is_empty() {
        let i = wired(Instrument::layered(events, layers()));
        let (i, at) = control(doc, g, link, sounds, i, shares, max_block);
        let mut targets = module_targets(doc, &beside_ids);
        targets.extend(pad_targets(doc, &beside_ids, 0));
        return Some((NodeKind::Instrument(Box::new(i)), targets, at));
    }
    let m = doc.modules_on(g).find(|m| m.kind == TEST_SYNTH)?;
    let wave = if m.params.get("wave").copied().unwrap_or(0.0) >= 0.5 { Wave::Saw } else { Wave::Sine };
    let mut s = Synth::new(events, wave, m.params.get("level").copied().unwrap_or(0.25));
    for (key, sp) in [("attack", SynthParam::Attack), ("release", SynthParam::Release)] {
        if let Some(v) = m.params.get(key) {
            s.set_param(sp, *v);
        }
    }
    let targets = [
        ("level", SynthParam::Level),
        ("attack", SynthParam::Attack),
        ("release", SynthParam::Release),
        ("wave", SynthParam::Wave),
    ]
    .into_iter()
    .map(|(key, sp)| (ParamTarget::Module { module: m.id, param: key.into() }, Param::Synth(sp)))
    .collect();
    Some((NodeKind::Synth(Box::new(s)), targets, Places::new()))
}

/// The sampler, drum rack, 808 or plugin instrument `m`.
fn player(doc: &Document, m: &Module, sounds: &Sounds, plugins: &dyn Plugins) -> Instrument {
    let v = param_values(doc, m);
    match m.kind.as_str() {
        ins::SAMPLER => {
            let sound = m.audio.and_then(|a| sounds.get(&a)).cloned();
            let slices: Arc<[u64]> = m.slices.iter().copied().collect();
            Instrument::sampler(Vec::new(), sound, v)
                .with_voices(v[9] as usize, module_voices(doc, m))
                .with_slices(slices)
        }
        ins::MULTI => {
            Instrument::multi(Vec::new(), key_map(m, sounds), v).with_voices(v[9] as usize, module_voices(doc, m))
        }
        ins::DRUM_RACK => Instrument::drums(Vec::new(), v[0], v[1], v[2])
            .with_voices(v[3] as usize, module_voices(doc, m))
            .with_pads(&rack::engine_map(m)),
        ins::PLUGIN_SYNTH => Instrument::plugged(m.id.0.as_u128() as u64, plugins.processor(m.id), v),
        ins::GUITAR => Instrument::guitar(Vec::new(), v),
        _ => Instrument::bass_808(Vec::new(), v),
    }
}

/// What each key of the multisampler `m` plays, of the recordings loaded.
fn key_map(m: &Module, sounds: &Sounds) -> sat_engine::KeyMap {
    let zone = |z: &sat_doc::KeyZone| {
        Some(sat_engine::KeyZone {
            sample: sounds.get(&z.audio)?.clone(),
            keys: z.keys,
            vels: z.vels,
            root: z.root as f32 - z.tune,
            gain_db: z.gain_db,
            pan: z.pan,
            start: z.start as f64,
            end: z.end as f64,
            looped: z.looped.map(|l| sat_engine::ZoneLoop {
                start: l.start as f64,
                end: l.end as f64,
                fade: l.fade as f64,
            }),
            tail: z.tail,
            once: z.once,
            choke: z.choke,
        })
    };
    sat_engine::KeyMap::new(m.map.iter().filter_map(zone).collect())
}

/// Live parameter targets of the pads of the drum racks in `slots`, mapped
/// or not; `from` is added to each slot.
fn pad_targets(doc: &Document, slots: &[ModuleId], from: u16) -> Vec<(ParamTarget, Param)> {
    let mut targets = Vec::new();
    for (slot, id) in
        slots.iter().enumerate().filter(|(_, id)| doc.modules.get(id).is_some_and(|m| m.kind == ins::DRUM_RACK))
    {
        for note in 0..128u8 {
            let Some(slot) = pad_slot(slot as u16 | from, note) else { continue };
            for part in [rack::Part::Sound, rack::Part::Level, rack::Part::Tune, rack::Part::Decay, rack::Part::Pan] {
                let target = ParamTarget::Module { module: *id, param: rack::key(note, part) };
                targets.push((target, Param::Module { slot, index: part.index() }));
            }
        }
    }
    targets
}

/// The notes an instrument plays, by feed (see
/// [`sat_modules::wires::route`]).
fn keys(doc: &Document, m: &Module, wiring: &Wiring) -> Keys {
    let route = sat_modules::wires::route(doc, m).unwrap_or_default();
    let mut keys = Keys::NONE;
    for (gate, pitches) in &route.from {
        wiring.feeds(gate).into_iter().flatten().for_each(|f| keys.add(f, *pitches));
    }
    keys.note = (!route.pitched).then(|| fixed_note(m));
    keys
}

/// The note instrument `m` plays with no pitch cabled in.
fn fixed_note(m: &Module) -> u8 {
    let pad = || rack::pads(m).iter().map(|p| p.note).min_by_key(|n| (*n != 36, *n));
    match m.kind.as_str() {
        ins::SAMPLER => m.params.get("root").map_or(60, |r| r.round().clamp(0.0, 127.0) as u8),
        ins::BASS_808 => 36,
        ins::GUITAR => 52,
        ins::DRUM_RACK => pad().unwrap_or(36),
        _ => 60,
    }
}

/// `i` with its clips' live knobs moved by the patch modules of `grid` (see
/// [`sat_modules::live`]).
///
/// What clocks the track's sources comes from them too (see [`Shares`]).
/// Also says where those modules run.
fn control(
    doc: &Document,
    grid: ZoneId,
    link: &Link,
    sounds: &Sounds,
    i: Instrument,
    shares: &Shares,
    max_block: usize,
) -> (Instrument, Places) {
    let i = i.with_live(shares.running.clone());
    let wires: Vec<[Option<PortRef>; 2]> =
        shares.clocks.iter().map(|m| [CLOCK, RESET].map(|port| sat_modules::clocked::pulses(doc, *m, port))).collect();
    // a source's notes are heard as they start, the rest in a register
    let lane = |p: &PortRef| link.wiring.lane(p).map(|l| Pulse::Lane(l as u16));
    let is_source = |p: &PortRef| doc.modules.get(&p.module).is_none_or(|m| m.zone != grid);
    let knobs = || shares.knobs.iter().flatten();
    let on_reg: Vec<PortRef> = wires.iter().flatten().flatten().filter(|p| !is_source(p)).cloned().collect();
    let heard = |built: Option<&Built>| -> Vec<ClockIn> {
        let of = |p: &Option<PortRef>| match (p, built) {
            (Some(p), _) if is_source(p) => lane(p).unwrap_or_default(),
            (Some(p), Some(b)) => match b.reg(p) {
                NONE => Pulse::None,
                r => Pulse::Reg(r),
            },
            _ => Pulse::None,
        };
        wires.iter().map(|[clock, reset]| ClockIn { clock: of(clock), reset: of(reset) }).collect()
    };
    if knobs().next().is_none() && on_reg.is_empty() {
        return (i.with_clocks(heard(None), shares.parts.clone()), Places::new());
    }
    // the outputs moving live knobs need registers, as exports do
    let mut exports = link.exports.clone();
    exports.extend(on_reg);
    let pulls = || knobs().flat_map(|k| &k.pulls);
    exports.extend(pulls().flat_map(|p| std::iter::once(&p.from).chain(&p.via)).cloned());
    let own = Link { exports, taps: None, wiring: link.wiring.clone(), bus: link.bus.clone(), ..Link::default() };
    let Some(mut built) = build_patch_of(doc, grid, &own, false) else {
        return (i.with_clocks(heard(None), shares.parts.clone()), Places::new());
    };
    let knobs = knobs()
        .map(|k| sat_engine::LiveKnob {
            pulls: k
                .pulls
                .iter()
                .map(|p| sat_engine::Pull {
                    reg: built.knob(&p.from),
                    depth: p.depth,
                    scale: p.scale,
                    offset: p.offset,
                    via: p.via.as_ref().map_or(NONE, |v| built.knob(v)),
                })
                .filter(|p: &sat_engine::Pull| p.reg != NONE)
                .collect(),
            base: k.base,
            auto: !k.auto.is_empty(),
        })
        .collect();
    let hears = heard(Some(&built));
    let Built { patch, slots, .. } = &mut built;
    patch.tables = tables(doc, slots, sounds);
    patch.sounds = grain_sounds(doc, slots, sounds);
    // nothing reads a control patch's live knob values
    patch.tap = None;
    patch.exports.clear();
    patch.taps = None;
    // it hears the buses; what is sent there, the voices send
    patch.sends.clear();
    if patch.bus_reads.is_empty() {
        patch.buses = None;
    }
    // beside a voice patch, the voices show the same ports
    if voiced(doc, grid) {
        patch.ports.clear();
    }
    let dice = doc.take.play as u32;
    let at = places(slots, true).collect();
    let i = i.with_dice(dice).with_knobs(knobs, shares.tap.clone());
    (i.with_clocks(hears, shares.parts.clone()).with_control(built.patch, max_block), at)
}

/// What works out the notes of `line` in placement `p` as they play, if
/// signals move the knobs behind them. `step` is its clock's step on the
/// song's grid, if it has one.
fn live_notes(
    doc: &Document,
    p: &Placement,
    passes: &Passes,
    line: &Line,
    shares: &Shares,
    step: Option<live::Steps>,
    book: &mut CurveBook,
) -> Option<Running> {
    let (knobs, first) = shares.live(p.clip, line.source)?;
    let wired = live::Wired { knobs, first, passed: passes.first, looped: passes.looped };
    live::Live::of(doc, p, line, &wired, step, book)
}

/// Everything whose notes are worked out as placement `p` plays, what a
/// clock steps through aside.
fn live_parts(
    doc: &Document,
    p: &Placement,
    passes: &Passes,
    shares: &Shares,
    lines: &[Line],
    at: &impl Fn(Ticks) -> i64,
    book: &mut CurveBook,
) -> Vec<LivePart> {
    lines
        .iter()
        .filter(|l| !shares.steps(doc, p.clip, l.source))
        .filter_map(|l| {
            let notes = live_notes(doc, p, passes, l, shares, None, book)?;
            Some(LivePart { from: at(p.start), until: at(p.start + p.length), notes })
        })
        .collect()
}

/// The notes of `lines` in placement `p` that are worked out ahead, on the
/// song's grid, as the engine plays them; `home` is where in the song the
/// curves of a note are taken from.
#[allow(clippy::too_many_arguments)]
fn placed_notes(
    doc: &Document,
    p: &Placement,
    passes: &Passes,
    shares: &Shares,
    lines: &[Line],
    at: &impl Fn(Ticks) -> i64,
    home: &impl Fn(Ticks) -> Ticks,
    book: &mut CurveBook,
) -> Vec<NoteEvent> {
    let mut out = Vec::new();
    for l in lines.iter().filter(|l| shares.ahead(doc, p.clip, l.source)) {
        for n in passes_of(doc, p, (l.source, l.ring), passes) {
            let (start, end) = (at(n.start), at(n.end));
            out.push(line_event(&n, l, start, end - start, book.of(&n.expr, home(n.start))));
        }
    }
    out
}

/// `n` of `line` as the engine plays it, with its curves as
/// [`CurveBook::of`] says.
fn line_event(n: &TimelineNote, line: &Line, at: i64, len: i64, (curves, into): (u32, i64)) -> NoteEvent {
    NoteEvent {
        at,
        len: len.max(1),
        pitch: n.pitch,
        velocity: n.velocity,
        expr: note_expr(&n.expr),
        lane: line.lane,
        feed: line.feed,
        curves,
        into,
    }
}

/// What the clocks play in placement `p`: a part for each clocked source,
/// or for each time an arp's held notes change.
#[allow(clippy::too_many_arguments)]
fn clocked_parts(
    doc: &Document,
    p: &Placement,
    passes: &Passes,
    shares: &Shares,
    lines: &[Line],
    at: &impl Fn(Ticks) -> i64,
    home: &impl Fn(Ticks) -> Ticks,
    book: &mut CurveBook,
) -> Vec<Clocked> {
    let mut out = Vec::new();
    let Some(clip) = doc.clips.get(&p.clip).filter(|_| !shares.clocks.is_empty()) else { return out };
    let len = clip.length.0.max(1);
    let (first, looped) = (passes.first, passes.looped);
    for line in lines {
        let source = line.source;
        let Some(m) = sat_modules::clocked::clocked_in(doc, source, p.clip) else { continue };
        let Some(clock) = shares.clock(m) else { continue };
        let step = sat_modules::clocked::step_len(doc, m).0;
        let steps = live::Steps { len: step, round: passes.session.then_some(len) };
        if let Some(live) = live_notes(doc, p, passes, line, shares, Some(steps), book) {
            let (from, until) = (at(p.start), at(p.start + p.length));
            let long = at(p.start + Ticks(step)) - from;
            let live = Some(live);
            out.push(Clocked { from, until, clock, restart: true, count: 1, step: long as f32, notes: vec![], live });
            continue;
        }
        // a part from `from` to `until` on the timeline, its notes from 0
        let mut part = |from: i64, until: i64, restart: bool, count: i64, notes: Vec<TimelineNote>| {
            let base = at(Ticks(from));
            let samples = |t: i64| at(Ticks(from + t)) - base;
            let notes = notes.into_iter().map(|n| {
                let k = n.start.0.div_euclid(step);
                let start = samples(n.start.0);
                let curves = book.of(&n.expr, home(Ticks(from + n.start.0)));
                let e = line_event(&n, line, start - samples(k * step), samples(n.end.0) - start, curves);
                (k as u32, e)
            });
            out.push(Clocked {
                from: base,
                until: at(Ticks(until)),
                clock,
                restart,
                count: count.max(1) as u32,
                step: samples(step) as f32,
                notes: notes.collect(),
                live: None,
            });
        };
        let (start, end) = (p.start.0, p.start.0 + p.length.0);
        let arp = doc.modules[&m].kind == sat_modules::notefx::ARP;
        if !arp || !sat_modules::processes(doc, m, p.clip) {
            let blocks = doc.blocks_of(m, p.clip).filter(|_| !arp);
            if let Some(blocks) = blocks {
                // each block counts from its own place in what the module
                // makes, which goes on past it for a clock that runs fast
                let mut all = doc.clone();
                if let Some(c) = all.clips.get_mut(&p.clip) {
                    c.blocks.insert(m, im::Vector::unit(Block::over(Ticks::ZERO, c.length)));
                }
                let cycles = if looped { ((p.offset.0 + p.length.0 + len - 1) / len).max(1) } else { 1 };
                for (k, b) in (p.offset.0 / len..cycles).flat_map(|k| blocks.iter().map(move |b| (k, b))) {
                    let zero = start - p.offset.0 + k * len + b.start.0;
                    let (from, until) = (zero.max(start), (zero + b.len.0).min(end));
                    if from >= until {
                        continue;
                    }
                    let into = b.from.0 + from - zero;
                    let late = into.rem_euclid(step);
                    let window = Ticks((until - from).max(len));
                    let part_of = Placement { start: Ticks::ZERO, offset: Ticks(into), length: window, ..*p };
                    let of = Passes { first: passes.first + k as u64, looped: true, ..*passes };
                    let mut notes = passes_of(&all, &part_of, (source, line.ring), &of);
                    for n in &mut notes {
                        (n.start.0, n.end.0) = (n.start.0 + late, n.end.0 + late);
                    }
                    part(from, until, true, (window.0 + late + step - 1) / step, notes);
                }
                continue;
            }
            // the notes as they lie on the grid, step by step
            let late = p.offset.0.rem_euclid(step);
            let mut notes = passes_of(doc, p, (source, line.ring), passes);
            for n in &mut notes {
                (n.start.0, n.end.0) = (n.start.0 - start + late, n.end.0 - start + late);
            }
            let long = if looped { p.length.0 } else { p.length.0.min(len - p.offset.0) };
            part(start, end, true, (long + late + step - 1) / step, notes);
            continue;
        }
        let reseeds = sat_modules::reseeds(doc, source);
        let cycles = if looped { ((p.offset.0 + p.length.0 + len - 1) / len).max(1) } else { 1 };
        let at_cycle = |k: u64| sat_modules::clocked::held(doc, source, m, p.clip, k);
        let mut runs = at_cycle(first);
        for k in p.offset.0 / len..cycles {
            if reseeds && k > 0 {
                runs = at_cycle(first + k as u64);
            }
            let zero = start - p.offset.0 + k * len;
            for h in &runs {
                let (from, until) = ((zero + h.from.0).max(start), (zero + h.until.0).min(end));
                if from >= until {
                    continue;
                }
                let salt = sat_modules::dice::clip_salt(doc, clip);
                let pass = mix(first + k as u64) ^ h.from.0 as u64;
                let plays = |(j, n): (usize, &Note)| {
                    let on = n.chance >= 1.0 || sat_modules::dice::plays(salt, pass, &h.notes, j);
                    on.then_some(TimelineNote {
                        start: n.start,
                        end: n.start + n.len,
                        pitch: n.pitch,
                        velocity: n.velocity,
                        expr: n.expr,
                        source,
                    })
                };
                let notes = h.notes.iter().enumerate().filter_map(plays).collect();
                part(from, until, h.restart, h.count as i64, notes);
            }
        }
    }
    out
}

/// A track's clips as session clips, from their start: one pass through
/// each, or as many different ones as [`sat_modules::dice::passes`] says.
fn session_clips(
    doc: &Document,
    track: TrackId,
    tempo: &TempoMap,
    sample_rate: f64,
    link: &Link,
    shares: &Shares,
    book: &mut CurveBook,
) -> Vec<SessionClip> {
    let sample = |t: Ticks| tempo.tick_to_sample(t, sample_rate).round() as i64;
    // a launched clip keeps its place in the take however the song loops
    let doc = &Document { take: Performance { lap: 0, ..doc.take }, ..doc.clone() };
    doc.clips_on(track)
        .map(|c| {
            let passes = sat_modules::dice::passes(doc, c.id);
            // every pass lies as the first does, whatever the tempo does
            let (len, long) = (c.length.0.max(1), sample(c.length).max(1));
            let home = |t: Ticks| Ticks(t.0.rem_euclid(len));
            let at = |t: Ticks| t.0.div_euclid(len) * long + sample(home(t));
            let p = Placement {
                id: PlacementId::from_u128(0),
                clip: c.id,
                start: Ticks::ZERO,
                offset: Ticks::ZERO,
                length: Ticks(c.length.0 * passes as i64),
            };
            let all = Passes { first: 0, looped: true, session: true };
            let lines = link.wiring.lines(doc, c.id);
            let events = placed_notes(doc, &p, &all, shares, &lines, &at, &home, book);
            let clocked = clocked_parts(doc, &p, &all, shares, &lines, &at, &home, book);
            // (what is worked out as it plays is told which pass it is)
            let once = Placement { length: c.length, ..p };
            let live = live_parts(doc, &once, &all, shares, &lines, &at, book);
            SessionClip { key: clip_key(c.id), events, len: long, looped: c.looped, passes, clocked, live }
        })
        .collect()
}

/// Declick at a placement edge that cuts into a sound, in seconds.
const DECLICK_S: f64 = 0.002;

/// The audio segments of every audio clip placed on `track`: each comp
/// segment of each placement, with its fades, crossfading into the next
/// over the clip's crossfade time (centred on the boundary). Sounds missing
/// from `sounds` are left out.
pub fn audio_segments(doc: &Document, track: TrackId, tempo: &TempoMap, sr: f64, sounds: &Sounds) -> Vec<AudioSeg> {
    placed_audio(doc, track, tempo, sr, &mut Audio { sounds, stretches: &Stretches::new(), missing: Vec::new() })
}

/// Where audio clips get their sounds.
struct Audio<'a> {
    sounds: &'a Sounds,
    stretches: &'a Stretches,
    /// Stretched passages not rendered yet, played through the engine's
    /// grains until they are.
    missing: Vec<Passage>,
}

fn placed_audio(doc: &Document, track: TrackId, tempo: &TempoMap, sr: f64, audio: &mut Audio<'_>) -> Vec<AudioSeg> {
    let placed = doc.placements.values().filter(|p| doc.clips.get(&p.clip).is_some_and(|c| c.track == track));
    let mut out = segments_of(doc, placed.copied(), tempo, sr, audio);
    out.sort_by_key(|s| s.at);
    out
}

/// A track's audio clips for the launcher: one time round each, from its
/// start, with a short declick where it ends or comes round.
fn session_audio(
    doc: &Document,
    track: TrackId,
    tempo: &TempoMap,
    sr: f64,
    audio: &mut Audio<'_>,
) -> Vec<(ClipId, AudioClipSegs)> {
    let declick = (DECLICK_S * sr).round() as i64;
    doc.clips_on(track)
        .filter(|c| c.audio.is_some())
        .map(|c| {
            let id = PlacementId::from_u128(0);
            let p = Placement { id, clip: c.id, start: Ticks::ZERO, offset: Ticks::ZERO, length: c.length };
            let len = (tempo.tick_to_sample(c.length, sr).round() as i64).max(1);
            let mut segs = segments_of(doc, [p], tempo, sr, audio);
            for s in segs.iter_mut().filter(|s| s.at + s.len >= len) {
                s.fade_out = s.fade_out.max(declick).min(s.len);
            }
            (c.id, AudioClipSegs { key: clip_key(c.id), segs, len, looped: c.looped })
        })
        .collect()
}

/// The audio segments of these placements of audio clips.
fn segments_of(
    doc: &Document,
    placements: impl IntoIterator<Item = Placement>,
    tempo: &TempoMap,
    sr: f64,
    audio: &mut Audio<'_>,
) -> Vec<AudioSeg> {
    let s = |t: i64| tempo.tick_to_sample(Ticks(t), sr).round() as i64;
    let declick = (DECLICK_S * sr).round() as i64;
    let mut out = Vec::new();
    for p in placements {
        let Some(c) = doc.clips.get(&p.clip) else { continue };
        let Some(a) = &c.audio else { continue };
        // the clip time heard: the placement window inside the clip
        let (w0, w1) = (p.offset.0.max(0), (p.offset.0 + p.length.0).min(c.length.0));
        if w1 <= w0 {
            continue;
        }
        let tl = |ct: i64| s(p.start.0 + ct - p.offset.0);
        let clip0 = tl(0);
        let (win0, win1) = (tl(w0), tl(w1));
        let xf = ((a.xfade_ms.clamp(0.0, 500.0) as f64 / 1000.0) * sr).round() as i64;
        let gain = db_to_gain(a.gain_db);
        let clip_in = tl(a.fade_in.0) - clip0;
        let clip_out = tl(c.length.0) - tl(c.length.0 - a.fade_out.0);
        let segs: Vec<_> = a.comp.iter().collect();
        for (k, cs) in segs.iter().enumerate() {
            let (st, en) = (cs.start.0, segs.get(k + 1).map_or(c.length.0, |n| n.start.0.min(c.length.0)));
            if en <= st {
                continue;
            }
            let Some(take) = a.takes.get(cs.take as usize) else { continue };
            let Some(sound) = audio.sounds.get(&take.audio) else { continue };
            let interior_start = k > 0;
            let interior_end = k + 1 < segs.len() && en < c.length.0;
            let (mut at, mut fade_in) = if interior_start { (tl(st) - xf / 2, xf) } else { (tl(st), clip_in) };
            let (mut end, mut fade_out) = if interior_end { (tl(en) + xf - xf / 2, xf) } else { (tl(en), clip_out) };
            // a placement edge cutting into the segment gets a short declick
            if at < win0 {
                fade_in = declick.max(fade_in - (win0 - at));
                at = win0;
            }
            if end > win1 {
                fade_out = declick.max(fade_out - (end - win1));
                end = win1;
            }
            let len = end - at;
            if len <= 0 {
                continue;
            }
            let seg = |sound: Arc<Sample>, src: f64, warp: Option<Arc<WarpMap>>| AudioSeg {
                at,
                len,
                sound,
                src,
                fade_in: fade_in.clamp(0, len),
                fade_out: fade_out.clamp(0, len),
                gain,
                warp,
            };
            let warp = a.warp.as_ref().map(|w| {
                let rate = sound.rate as f64;
                let frame = |ct: i64| take.offset as f64 + w.secs_at(Ticks(ct)) * rate;
                let tl_f = |ct: i64| tempo.tick_to_sample(Ticks(p.start.0 + ct - p.offset.0), sr);
                // the map over clip time `c0..=c1`, counted from timeline
                // sample `from`: a point every beat (so tempo changes bend
                // it) and at every pin
                let map = |c0: i64, c1: i64, from: f64| {
                    let mut cts: Vec<i64> = (c0.div_euclid(PPQ)..=c1.div_euclid(PPQ) + 1).map(|b| b * PPQ).collect();
                    cts.extend(w.markers.iter().map(|m| m.tick.0).filter(|t| (c0..=c1).contains(t)));
                    cts.sort_unstable();
                    cts.dedup();
                    let mut points: Vec<(i64, f64)> = Vec::with_capacity(cts.len());
                    for ct in cts {
                        let x = (tl_f(ct) - from).round() as i64;
                        if points.last().is_none_or(|q| q.0 < x) {
                            points.push((x, frame(ct)));
                        }
                    }
                    WarpMap {
                        points,
                        stretch: w.mode != WarpMode::Repitch,
                        pitch: w.pitch_factor(),
                        onsets: Vec::new(),
                    }
                };
                // the sound's transients in there, as (clip time, frame)
                let hits = |c0: i64, c1: i64| -> Vec<(f64, u64)> {
                    audio
                        .stretches
                        .onsets(sound)
                        .iter()
                        .map(|&f| (w.tick_at_f((f as f64 - take.offset as f64) / rate), f))
                        .filter(|(ct, _)| (c0 as f64..=c1 as f64).contains(ct))
                        .collect()
                };
                let kind = match w.mode {
                    WarpMode::Tones => Some(Kind::Voice),
                    WarpMode::Complex => Some(Kind::Full),
                    WarpMode::Stretch | WarpMode::Repitch => None,
                };
                if let Some(kind) = kind {
                    // whole bars, so moving an edge seldom means rendering again
                    let bar = 4 * PPQ;
                    let (mut b0, mut b1) = (st.div_euclid(bar) * bar, (en - 1).div_euclid(bar) * bar + bar);
                    while tl(b0) > at {
                        b0 -= bar;
                    }
                    while tl(b1) < end {
                        b1 += bar;
                    }
                    let from = tl_f(b0);
                    // clip ticks to samples of the passage, between ticks too
                    let x_of = |ct: f64| {
                        let (a, b) = (tl_f(ct.floor() as i64), tl_f(ct.floor() as i64 + 1));
                        a + (b - a) * ct.fract() - from
                    };
                    let passage = Passage {
                        audio: take.audio,
                        sound: sound.clone(),
                        kind,
                        map: map(b0, b1, from),
                        onsets: hits(b0, b1).into_iter().map(|(ct, f)| (x_of(ct), f as f64)).collect(),
                        len: (tl_f(b1) - from).round() as usize,
                        rate: sr,
                    };
                    if let Some(s) = audio.stretches.get(&passage) {
                        return Err((s, (at - tl(b0)) as f64));
                    }
                    audio.missing.push(passage);
                }
                // a grain beyond each end for the stretcher
                let pad = (2 * GRAIN) as f64 * w.bpm.max(20.0) as f64 * PPQ as f64 / (60.0 * sr);
                let (c0, c1) = (st - pad.ceil() as i64 - PPQ, en + pad.ceil() as i64 + PPQ);
                let mut m = map(c0, c1, 0.0);
                if m.stretch {
                    m.onsets = hits(c0, c1).iter().map(|(ct, _)| tl_f(ct.round() as i64).round() as i64).collect();
                    m.onsets.dedup();
                }
                Ok(Arc::new(m))
            });
            out.push(match warp {
                // rendered ahead: plays like any sound
                Some(Err((s, src))) => seg(s, src, None),
                Some(Ok(m)) => seg(sound.clone(), m.frame_at(at as f64), Some(m)),
                None => {
                    let src = take.offset as f64 + (at - clip0) as f64 * sound.rate as f64 / sr;
                    seg(sound.clone(), src, None)
                }
            });
        }
    }
    out
}

/// The end of the arrangement: where its last placement ends.
pub fn song_end(doc: &Document) -> Ticks {
    doc.placements.values().map(|p| p.start + p.length).max().unwrap_or(Ticks::ZERO)
}

/// Bars of metronome laid out past the song's end (the grid then carries
/// on at the last tempo and metre).
const CLICK_BARS_PAST_END: i64 = 32;

/// Where the metronome clicks: every beat of the metre, at the tempo map's
/// samples, from the start to a while past the song's end.
pub fn click_grid(doc: &Document, tempo: &sat_doc::sat_time::TempoMap, sample_rate: f64) -> sat_engine::ClickGrid {
    let Ok(meter) = doc.meter_map() else { return sat_engine::ClickGrid::default() };
    let end_bar = meter.bar_beat(song_end(doc).max(doc.loop_range.end)).bar + CLICK_BARS_PAST_END;
    let mut beats = Vec::new();
    let mut places = Vec::new();
    let quarters = |t: i64| t as f64 / sat_doc::sat_time::PPQ as f64;
    let mut cur = tempo.cursor();
    let (mut step, mut per_bar, mut last_in_bar) = (sample_rate / 2.0, 4, 0);
    for bar in 0..=end_bar {
        let start = meter.bar_start(bar);
        let sig = meter.sig_at(start);
        per_bar = sig.num.max(1) as u32;
        for k in 0..per_bar {
            let t = Ticks(start.0 + k as i64 * sig.beat_len().0);
            beats.push((cur.tick_to_sample(t, sample_rate).round() as i64, k == 0));
            places.push((quarters(t.0), quarters(sig.beat_len().0), bar as i32, k, per_bar));
            last_in_bar = k;
        }
        let beat = sig.beat_len().0 as f64;
        let at = Ticks(start.0 + per_bar as i64 * sig.beat_len().0);
        step = beat / sat_doc::sat_time::PPQ as f64 * 60.0 / tempo.bpm_at(at) * sample_rate;
    }
    sat_engine::ClickGrid::new(beats, step, per_bar, last_in_bar).with_places(places)
}

/// How long a render may run past its end while effects ring out.
pub const MAX_TAIL_SECS: f64 = 10.0;
/// A tail ends once the output stays below this level for [`TAIL_QUIET_SECS`].
pub const TAIL_FLOOR: f32 = 1e-5;
/// See [`TAIL_FLOOR`].
pub const TAIL_QUIET_SECS: f64 = 0.5;

/// Renders `from..to` of `doc` offline at `sample_rate`, then up to
/// [`MAX_TAIL_SECS`] more until the output falls silent if `tail`. It runs
/// the engine exactly as playback does (with the loop off), so the result is
/// what was heard, sample for sample (on worker threads besides the
/// calling one, which change nothing in the result).
pub fn render_range(
    doc: &Document,
    sounds: &Sounds,
    sample_rate: f64,
    from: Ticks,
    to: Ticks,
    tail: bool,
) -> Result<(Vec<f32>, Vec<f32>), CompileError> {
    render_range_with(doc, sounds, &NoPlugins, &Stretches::new(), sample_rate, from, to, tail, &Progress::new())
}

/// [`render_range`] with plugin modules running through `plugins` (hosts
/// started for blocks of [`RENDER_BLOCK`] frames, with offline processors),
/// and stretched audio kept in `stretches`, watched through `progress`.
#[allow(clippy::too_many_arguments)]
pub fn render_range_with(
    doc: &Document,
    sounds: &Sounds,
    plugins: &dyn Plugins,
    stretches: &Stretches,
    sample_rate: f64,
    from: Ticks,
    to: Ticks,
    tail: bool,
    progress: &Progress,
) -> Result<(Vec<f32>, Vec<f32>), CompileError> {
    let c = compile_waiting(doc, sample_rate, RENDER_BLOCK, sounds, plugins, stretches, None, progress)?;
    render_compiled(c, sample_rate, from, to, tail, progress)
}

/// Block size of offline renders (the result does not depend on it).
pub const RENDER_BLOCK: usize = 1024;

/// Renders one track's sound as its strip receives it (its sources through
/// its fx, before fader, pan and mute) from the song start to its end plus
/// the tail: what freezing the track records. A frozen track is rendered
/// live, as if unfrozen.
pub fn render_track(
    doc: &Document,
    sounds: &Sounds,
    sample_rate: f64,
    track: TrackId,
) -> Result<(Vec<f32>, Vec<f32>), CompileError> {
    render_track_with(doc, sounds, &NoPlugins, &Stretches::new(), sample_rate, track, &Progress::new())
}

/// [`render_track`] with plugin modules running through `plugins` and
/// stretched audio kept in `stretches`, watched through `progress`.
#[allow(clippy::too_many_arguments)]
pub fn render_track_with(
    doc: &Document,
    sounds: &Sounds,
    plugins: &dyn Plugins,
    stretches: &Stretches,
    sample_rate: f64,
    track: TrackId,
    progress: &Progress,
) -> Result<(Vec<f32>, Vec<f32>), CompileError> {
    if !doc.tracks.get(&track).is_some_and(|t| t.kind.has_clips()) {
        return Err(CompileError::Silent);
    }
    let mut live = doc.clone();
    if let Some(t) = live.tracks.get_mut(&track) {
        t.frozen = None;
    }
    let c = compile_waiting(&live, sample_rate, RENDER_BLOCK, sounds, plugins, stretches, Some(track), progress)?;
    render_compiled(c, sample_rate, Ticks::ZERO, song_end(&live), true, progress)
}

/// Which parts of a mix [`render_stems`] renders on their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stems {
    /// What the master mixes: tracks and groups outside any group, and
    /// returns. Together they are the mix, before the master's own fx and
    /// fader.
    Groups,
    /// Every track on its own, in a group or not (without the group's fx
    /// and fader), and returns.
    Tracks,
}

impl Stems {
    /// The tracks that get a stem, in the order they are shown.
    pub fn of(self, doc: &Document) -> Vec<TrackId> {
        let own = |t: &TrackId| {
            let tr = &doc.tracks[t];
            match (tr.kind, self) {
                (TrackKind::Return, _) => true,
                (TrackKind::Track, Stems::Tracks) => true,
                (TrackKind::Track | TrackKind::Group, Stems::Groups) => tr.parent.is_none(),
                _ => false,
            }
        };
        doc.tracks_in_order().into_iter().filter(own).collect()
    }
}

/// Renders `from..to` of `doc` as [`render_range_with`] does, and hands out
/// what the strips of `stems` put out (after fader, pan and mute) in blocks
/// as they are rendered: `out(k, left, right)` gets the next samples of
/// `stems[k]`. All stems are lined up and equally long. Returns that length
/// in samples; `out` may stop the render with an error.
#[allow(clippy::too_many_arguments)]
pub fn render_stems<E: From<CompileError>>(
    doc: &Document,
    sounds: &Sounds,
    plugins: &dyn Plugins,
    stretches: &Stretches,
    sample_rate: f64,
    (from, to, tail): (Ticks, Ticks, bool),
    stems: &[TrackId],
    progress: &Progress,
    mut out: impl FnMut(usize, &[f32], &[f32]) -> Result<(), E>,
) -> Result<usize, E> {
    let c = compile_waiting(doc, sample_rate, RENDER_BLOCK, sounds, plugins, stretches, None, progress)?;
    let nodes: Vec<Option<NodeId>> = stems.iter().map(|t| c.strips.get(t).copied()).collect();
    // what a stem has ready that the mix, later by the master's look-ahead, has not
    let mut held: Vec<(Vec<f32>, Vec<f32>)> = vec![Default::default(); stems.len()];
    let mut skip: Vec<Option<usize>> = vec![None; stems.len()];
    let mut len = 0;
    run_compiled(c, sample_rate, from, to, tail, progress, |e, n, l, _| {
        for (k, node) in nodes.iter().enumerate() {
            let (hl, hr) = &mut held[k];
            match node.and_then(|id| e.node_output(id)) {
                Some((buf, late)) => {
                    let left = skip[k].get_or_insert(late);
                    let from = (*left).min(n);
                    *left -= from;
                    hl.extend_from_slice(&buf.l[from..n]);
                    hr.extend_from_slice(&buf.r[from..n]);
                }
                None => {
                    hl.resize(l.len(), 0.0);
                    hr.resize(l.len(), 0.0);
                }
            }
            let m = l.len();
            out(k, &hl[..m], &hr[..m])?;
            hl.drain(..m);
            hr.drain(..m);
        }
        len += l.len();
        Ok::<(), E>(())
    })?;
    Ok(len)
}

fn render_compiled(
    c: Compiled,
    sample_rate: f64,
    from: Ticks,
    to: Ticks,
    tail: bool,
    progress: &Progress,
) -> Result<(Vec<f32>, Vec<f32>), CompileError> {
    let (mut l, mut r) = (Vec::new(), Vec::new());
    let quiet = run_compiled(c, sample_rate, from, to, tail, progress, |_, _, bl, br| {
        l.extend_from_slice(bl);
        r.extend_from_slice(br);
        Ok::<(), CompileError>(())
    })?;
    // most of the silence that ended the tail is not worth keeping
    let keep = l.len() - quiet;
    l.truncate(keep);
    r.truncate(keep);
    Ok((l, r))
}

/// Runs `c` from `from` to `to` and through the tail, giving `each` the
/// engine after every block, the block's length, and the mix's next
/// samples (fewer while look-ahead fills). Returns how many samples of
/// silence the end can lose.
#[allow(clippy::too_many_arguments)]
fn run_compiled<E: From<CompileError>>(
    c: Compiled,
    sample_rate: f64,
    from: Ticks,
    to: Ticks,
    tail: bool,
    progress: &Progress,
    mut each: impl FnMut(&mut sat_engine::Engine, usize, &[f32], &[f32]) -> Result<(), E>,
) -> Result<usize, E> {
    const BLOCK: usize = RENDER_BLOCK;
    let (start, end) = (c.sample(from), c.sample(to).max(c.sample(from)));
    // what looks ahead makes the output late: the first samples are not the song yet
    let mut late = c.schedule.latency();
    let (e, mut h) = sat_engine::engine(c.schedule, 4);
    // the result is the same on any number of cores
    let setup = progress.setup;
    let mut e = e.with_workers(progress.workers, move || {
        setup();
        true
    });
    let _ = h.send(Command::Locate(start));
    let _ = h.send(Command::Play);
    let body = (end - start) as usize;
    let max = body + if tail { (MAX_TAIL_SECS * sample_rate) as usize } else { 0 };
    let quiet_for = (TAIL_QUIET_SECS * sample_rate) as usize;
    let (mut bl, mut br) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let (mut done, mut quiet, mut spare) = (0, 0, 0);
    while done < max {
        if progress.cancelled() {
            return Err(CompileError::Cancelled.into());
        }
        progress.set(done as f64 / body.max(1) as f64);
        let n = BLOCK.min(max - done);
        e.process(&mut bl[..n], &mut br[..n]);
        let skip = late.min(n);
        late -= skip;
        for k in skip..n {
            done += 1;
            if done > body {
                quiet = if bl[k].abs().max(br[k].abs()) < TAIL_FLOOR { quiet + 1 } else { 0 };
            }
        }
        each(&mut e, n, &bl[skip..n], &br[skip..n])?;
        if done > body && quiet >= quiet_for {
            spare = quiet - quiet_for.min(quiet) / 10;
            break;
        }
    }
    h.collect_garbage();
    Ok(spare)
}

/// Compiles `doc` for `sample_rate`, processing at most `max_block` frames
/// per run, with no sounds loaded (samplers are silent).
pub fn compile(doc: &Document, sample_rate: f64, max_block: usize) -> Result<Compiled, CompileError> {
    compile_with(doc, sample_rate, max_block, &Sounds::new())
}

/// Like [`compile`], with samplers playing from `sounds`.
pub fn compile_with(
    doc: &Document,
    sample_rate: f64,
    max_block: usize,
    sounds: &Sounds,
) -> Result<Compiled, CompileError> {
    compile_waiting(doc, sample_rate, max_block, sounds, &NoPlugins, &Stretches::new(), None, &Progress::new())
}

/// Where plugin modules get their processors: the app's plugin hosts.
pub trait Plugins {
    /// A processor for the plugin module `module`, if its host is running.
    fn processor(&self, module: ModuleId) -> Option<Box<dyn sat_engine::External>>;
}

/// No plugins: plugin modules pass audio through untouched.
pub struct NoPlugins;

impl Plugins for NoPlugins {
    fn processor(&self, _module: ModuleId) -> Option<Box<dyn sat_engine::External>> {
        None
    }
}

/// Like [`compile_with`], with plugin modules running through `plugins`.
/// Stretched audio comes from `stretches`; what it lacks it is asked to
/// render, and plays through the engine's grains until a later compile
/// finds it (see [`Stretches::arrived`]).
pub fn compile_with_plugins(
    doc: &Document,
    sample_rate: f64,
    max_block: usize,
    sounds: &Sounds,
    plugins: &dyn Plugins,
    stretches: &Stretches,
) -> Result<Compiled, CompileError> {
    let (c, missing) = compile_inner(doc, sample_rate, max_block, sounds, plugins, stretches, None)?;
    stretches.want(missing);
    Ok(c)
}

/// [`compile_inner`], with every stretched passage rendered first.
#[allow(clippy::too_many_arguments)]
fn compile_waiting(
    doc: &Document,
    sample_rate: f64,
    max_block: usize,
    sounds: &Sounds,
    plugins: &dyn Plugins,
    stretches: &Stretches,
    tap: Option<TrackId>,
    progress: &Progress,
) -> Result<Compiled, CompileError> {
    // what is missing shows from the audio clips alone; a plugin's
    // processor can only be taken once
    let tempo = doc.tempo_map().map_err(CompileError::Tempo)?;
    let mut audio = Audio { sounds, stretches, missing: Vec::new() };
    for t in doc.tracks.keys() {
        placed_audio(doc, *t, &tempo, sample_rate, &mut audio);
        session_audio(doc, *t, &tempo, sample_rate, &mut audio);
    }
    stretches.render(audio.missing, progress);
    if progress.cancelled() {
        return Err(CompileError::Cancelled);
    }
    Ok(compile_inner(doc, sample_rate, max_block, sounds, plugins, stretches, tap)?.0)
}

/// [`compile_with`], with the output taken from `tap`'s pre-strip node
/// instead of master when it is given. Also gives the stretched passages
/// `stretches` lacks.
/// `doc` with an empty piano roll cabled into each instrument whose track
/// has no note modules at all yet, as its first clip will have: what is
/// played live before there is one goes where that one's notes will.
fn with_entries(doc: &Document) -> Document {
    let mut out = doc.clone();
    for t in doc.tracks.values() {
        let Some(zone) = t.source_zone.filter(|_| t.instrument_zone.is_some()) else { continue };
        if doc.modules_on(zone).any(|m| sat_modules::gives_notes(&m.kind)) {
            continue;
        }
        let id = ModuleId(t.id.0);
        let (name, params) = (String::new(), Default::default());
        let add = Op::AddModule { id, grid: zone, kind: sat_modules::PIANO_ROLL.into(), name, params, pos: (0.0, 0.0) };
        for op in std::iter::once(add).chain(sat_modules::wires::feed_ops(doc, t.id, id)) {
            let done = apply(&mut out, op);
            debug_assert!(done.is_ok(), "{done:?}");
        }
    }
    out
}

fn compile_inner(
    doc: &Document,
    sample_rate: f64,
    max_block: usize,
    sounds: &Sounds,
    plugins: &dyn Plugins,
    stretches: &Stretches,
    tap: Option<TrackId>,
) -> Result<(Compiled, Vec<Passage>), CompileError> {
    stretches.begin();
    let played = with_entries(doc);
    let doc = &played;
    let mut heard = Audio { sounds, stretches, missing: Vec::new() };
    let tempo = Arc::new(doc.tempo_map().map_err(CompileError::Tempo)?);
    let audible = solo_audible(doc);
    let mut b = ScheduleBuilder::new(sample_rate, max_block);
    if tap.is_none() {
        b.clicks(click_grid(doc, &tempo, sample_rate));
    }
    let mut params: HashMap<ParamTarget, (NodeId, Param, Conv)> = HashMap::new();
    let mut meters: HashMap<TrackId, Arc<Meter>> = HashMap::new();
    let mut taps = HashMap::new();
    let mut watches = HashMap::new();
    let mut players: HashMap<TrackId, NodeId> = HashMap::new();
    let mut audio_nodes: HashMap<TrackId, NodeId> = HashMap::new();
    let mut audio_clips: HashSet<ClipId> = HashSet::new();
    let mut strips: HashMap<TrackId, NodeId> = HashMap::new();
    let mut vcas: HashMap<TrackId, Vec<NodeId>> = HashMap::new();
    let mut tapped: Option<NodeId> = None;
    let mut seats: HashMap<ModuleId, Vec<Seat>> = HashMap::new();
    // inputs of every bus: track strips, group strips and sends
    #[allow(clippy::type_complexity)]
    let mut bus_inputs: HashMap<TrackId, Vec<(NodeId, f32, Option<TrackId>)>> = HashMap::new();
    let tick_to_sample = |t: Ticks| tempo.tick_to_sample(t, sample_rate).round() as i64;
    let bus_plan = BusPlan::of(doc).map(Arc::new);

    // no audio passes through a VCA: its members' strips read it
    for t in doc.tracks_in_order().into_iter().filter(|t| doc.tracks[t].kind.has_audio()) {
        let tr = &doc.tracks[&t];
        let strip_id = nid(t, SALT_STRIP);
        // what the patch sends across to the fx zone
        let mut link = Link::of(doc, tr, max_block);
        link.bus = bus_plan.clone();
        // the node feeding the strip (and pre-fader sends)
        let frozen = tr.frozen.and_then(|f| sounds.get(&f.audio).cloned());
        let pre: Option<NodeId> = match tr.kind {
            // a frozen track plays its render instead of sources and fx
            TrackKind::Track if frozen.is_some() => {
                let sound = frozen.clone().unwrap();
                let len = (sound.frames() as f64 * sample_rate / sound.rate as f64).round() as i64;
                let seg = AudioSeg { at: 0, len, sound, src: 0.0, fade_in: 0, fade_out: 0, gain: 1.0, warp: None };
                let id = nid(t, SALT_FROZEN);
                b.node(id, NodeKind::Audio(Box::new(AudioPlayer::new(vec![seg]))), vec![]);
                Some(id)
            }
            TrackKind::Track => {
                let mut book = CurveBook::new(doc, tempo.clone(), sample_rate);
                let mut events = Vec::new();
                let mut shares = Shares::of(doc, tr, &link);
                for p in doc.placements.values().filter(|p| doc.clips.get(&p.clip).is_some_and(|c| c.track == t)) {
                    let (lines, passes) = (link.wiring.lines(doc, p.clip), Passes::placed(doc, p));
                    let (at, home) = (&tick_to_sample, |t| t);
                    let parts = clocked_parts(doc, p, &passes, &shares, &lines, at, &home, &mut book);
                    shares.parts.extend(parts);
                    let live = live_parts(doc, p, &passes, &shares, &lines, at, &mut book);
                    shares.running.extend(live);
                    events.extend(placed_notes(doc, p, &passes, &shares, &lines, at, &home, &mut book));
                }
                for (clip, source) in shares.sets() {
                    let Some((_, first)) = shares.live(clip, source) else { continue };
                    for (i, k) in sat_modules::live::knobs(doc, clip, source).into_iter().enumerate() {
                        taps.insert((k.module, k.param), (shares.tap.clone(), first + i));
                    }
                }
                let inst = build_instrument(doc, tr, events, sounds, &mut taps, &link, plugins, max_block, &shares)
                    .map(|(kind, targets, at)| {
                        let id = nid(t, SALT_SYNTH);
                        for (module, control, slot) in at {
                            seats.entry(module).or_default().push(Seat { node: id, control, slot });
                        }
                        for (target, param) in targets {
                            params.insert(target, (id, param, Conv::Same));
                        }
                        let clips = session_clips(doc, t, &tempo, sample_rate, &link, &shares, &mut book);
                        let kind = match kind {
                            NodeKind::Instrument(i) => {
                                let i = i.with_dice(doc.take.play as u32).with_clips(clips);
                                NodeKind::Instrument(Box::new(i.with_curves(book.out.into())))
                            }
                            NodeKind::Synth(s) => NodeKind::Synth(Box::new(s.with_clips(clips))),
                            k => k,
                        };
                        players.insert(t, id);
                        b.node(id, kind, vec![]);
                        id
                    });
                let segs = placed_audio(doc, t, &tempo, sample_rate, &mut heard);
                let clips = session_audio(doc, t, &tempo, sample_rate, &mut heard);
                let audio = (!segs.is_empty() || !clips.is_empty()).then(|| {
                    let id = nid(t, SALT_AUDIO);
                    audio_nodes.insert(t, id);
                    audio_clips.extend(clips.iter().map(|c| c.0));
                    let clips = clips.into_iter().map(|c| c.1).collect();
                    b.node(id, NodeKind::Audio(Box::new(AudioPlayer::new(segs).with_clips(clips))), vec![]);
                    id
                });
                // live input, when the track monitors it
                let mode = match tr.monitor {
                    sat_doc::Monitor::In => Some(MonitorMode::In),
                    sat_doc::Monitor::Auto if tr.armed => Some(MonitorMode::Auto),
                    _ => None,
                };
                let monitor = mode.map(|mode| {
                    let id = nid(t, SALT_MONITOR);
                    let rec = sat_modules::recorder(doc, t);
                    let input = rec.and_then(|m| m.params.get("input").copied()).unwrap_or(0.0);
                    if let Some(m) = rec {
                        let target = ParamTarget::Module { module: m.id, param: "input".into() };
                        params.insert(target, (id, Param::InputChannel, Conv::Same));
                    }
                    let node = Monitor::new(mode, InputChannel::from_index(input));
                    b.node(id, NodeKind::Monitor(Box::new(node)), vec![]);
                    id
                });
                let sources: Vec<NodeId> = [inst, audio, monitor].into_iter().flatten().collect();
                match sources.as_slice() {
                    [] => None,
                    [one] => Some(*one),
                    many => {
                        // notes, audio clips and input on one track: summed before the fx
                        let id = nid(t, SALT_SOURCES);
                        b.node(id, NodeKind::Sum, many.iter().map(|n| (*n, 1.0)).collect());
                        Some(id)
                    }
                }
            }
            TrackKind::Group | TrackKind::Return | TrackKind::Master | TrackKind::Vca => Some(nid(t, SALT_BUS)),
        };
        // the fx grid, between the track's sound and its strip
        let fx =
            if frozen.is_some() { None } else { tr.fx_zones.front().and_then(|g| build_fx_linked(doc, *g, &link)) };
        let pre = match (pre, fx) {
            (
                Some(src),
                Some(FxBuild { mods: chain, slots, imports, pairs, routes, sends, lanes, bused, out_imports, ports }),
            ) => {
                let id = nid(t, SALT_FX);
                for (module, control, slot) in places(&slots, false) {
                    seats.entry(module).or_default().push(Seat { node: id, control, slot });
                }
                for (target, param) in module_targets(doc, &slots) {
                    params.insert(target, (id, param, Conv::Same));
                }
                let mut fx = Fx::new(chain, sample_rate, max_block).with_dice(doc.take.play as u32);
                for (slot, m) in slots.iter().enumerate() {
                    if doc.modules[m].kind == sat_modules::fx::PEQ {
                        fx.set_bands(slot, eq_bands(doc, &doc.modules[m]));
                    }
                }
                if !imports.is_empty() || !pairs.is_empty() || !routes.is_empty() {
                    fx = match &link.taps {
                        Some(t) => fx.with_taps(t.clone(), imports, routes).with_pairs(pairs),
                        None => fx.with_routes(routes),
                    };
                    if let Some(tap) = fx.knobs() {
                        let mut keys: Vec<(u16, u8)> = fx.route_keys().collect();
                        keys.dedup();
                        for (row, (m, p)) in keys.into_iter().enumerate() {
                            let id = slots[m as usize];
                            let own = sat_modules::params_of(&doc.modules[&id].kind).get(p as usize);
                            let Some(key) = own.map(|s| s.key).or_else(|| sat_modules::peq::key_at(p)) else {
                                continue;
                            };
                            taps.insert((id, key.to_string()), (tap.clone(), row));
                        }
                    }
                }
                if let Some(r) = &link.returns {
                    fx = fx.with_returns(r.clone(), sends);
                }
                if let Some(t) = link.out_taps.as_ref().filter(|_| !out_imports.is_empty()) {
                    fx = fx.with_outs(t.clone(), out_imports);
                }
                if let Some(plan) = link.bus.as_ref().filter(|_| bused) {
                    fx = fx.with_buses(plan.buses.clone(), lanes);
                }
                fx = fx.with_ports(ports);
                for (slot, m) in slots.iter().enumerate() {
                    for j in 0..FX_INS {
                        if let Some(w) = fx.watch(slot, j) {
                            watches.insert((*m, j), w.clone());
                        }
                    }
                    if let Some(i) = impulse(&doc.modules[m], doc, sounds, sample_rate as f32) {
                        fx.set_impulse(slot, i);
                    }
                    if doc.modules[m].kind == sat_modules::fx::PLUGIN
                        && let Some(p) = plugins.processor(*m)
                    {
                        fx.set_external(slot, p);
                    }
                }
                b.node(id, NodeKind::Fx(Box::new(fx)), vec![(src, 1.0)]);
                Some(id)
            }
            (pre, _) => pre,
        };
        if tap == Some(t) {
            tapped = pre;
        }
        let solo_muted = audible.as_ref().is_some_and(|a| !a.contains(&t));
        let meter = meters.entry(t).or_default().clone();
        let vca = tr.vca.and_then(|v| doc.tracks.get(&v));
        let strip = Strip::new(
            tr.mixer.gain_db,
            tr.mixer.pan,
            tr.mixer.mute || solo_muted || vca.is_some_and(|v| v.mixer.mute),
            lane_automation(doc, &ParamTarget::Gain(t), &tempo, sample_rate),
        )
        .with_pan_lane(lane_automation(doc, &ParamTarget::Pan(t), &tempo, sample_rate))
        .with_envelopes(clip_envelopes(doc, t, &tempo, sample_rate));
        let strip = match vca {
            Some(v) => {
                vcas.entry(v.id).or_default().push(strip_id);
                let lane = lane_automation(doc, &ParamTarget::Gain(v.id), &tempo, sample_rate);
                strip.with_vca(v.mixer.gain_db, lane)
            }
            None => strip,
        }
        .with_meter(meter);
        strips.insert(t, strip_id);
        b.node(strip_id, NodeKind::Strip(Box::new(strip)), pre.map(|p| vec![(p, 1.0)]).unwrap_or_default());
        params.insert(ParamTarget::Gain(t), (strip_id, Param::GainDb, Conv::Same));
        params.insert(ParamTarget::Pan(t), (strip_id, Param::Pan, Conv::Same));

        if tr.kind != TrackKind::Master {
            let dest = match (tr.kind, tr.parent) {
                (TrackKind::Return, _) | (_, None) => doc.master,
                (_, Some(g)) => g,
            };
            bus_inputs.entry(dest).or_default().push((strip_id, 1.0, None));
        }
        for s in tr.sends.iter() {
            let src = if s.pre_fader { pre } else { Some(strip_id) };
            if let Some(src) = src {
                bus_inputs.entry(s.target).or_default().push((src, db_to_gain(s.level_db), Some(t)));
            }
        }
    }
    // buses, now that every input is known; a send's input slot becomes its level parameter
    for t in doc.tracks_in_order() {
        let tr = &doc.tracks[&t];
        if tr.kind == TrackKind::Track || !tr.kind.has_audio() {
            continue;
        }
        let inputs = bus_inputs.remove(&t).unwrap_or_default();
        for (k, (_, _, sender)) in inputs.iter().enumerate() {
            if let Some(sender) = sender {
                params.insert(
                    ParamTarget::SendLevel { track: *sender, target: t },
                    (nid(t, SALT_BUS), Param::InputGain(k as u16), Conv::DbToLinear),
                );
            }
        }
        b.node(nid(t, SALT_BUS), NodeKind::Sum, inputs.into_iter().map(|(n, g, _)| (n, g)).collect());
    }
    // macros fan out to the parameters they drive
    let mut macros: HashMap<ParamTarget, Vec<_>> = HashMap::new();
    for g in doc.zones.values() {
        for (i, slot) in g.slots.iter() {
            for b in slot.binds.iter() {
                let target = ParamTarget::Module { module: b.module, param: b.param.clone() };
                let spec = doc.modules.get(&b.module).and_then(|m| sat_modules::spec(&m.kind, &b.param));
                if let (Some((node, param, _)), Some(spec)) = (params.get(&target), spec) {
                    macros.entry(ParamTarget::Macro { zone: g.id, index: *i }).or_default().push((
                        *node,
                        *param,
                        spec,
                        b.clone(),
                    ));
                }
            }
        }
    }
    // each assigned macro is a modulation source in the engine, and each
    // parameter it drives sits at the bind's low end, moved by the macro
    // across the bind's range
    let mut mod_slots: HashMap<ParamTarget, u16> = HashMap::new();
    let mut assigned: Vec<(&ParamTarget, &Vec<_>)> = macros.iter().collect();
    assigned.sort_by(|a, b| a.0.cmp(b.0));
    for (target, driven) in assigned {
        let slot = b.mod_source(doc.base_value(target).unwrap_or(0.0));
        mod_slots.insert(target.clone(), slot);
        for (node, param, spec, bind) in driven {
            let curve = ModCurve { min: spec.min, max: spec.max, log: spec.log(), whole: spec.whole() };
            b.param_mod(ParamMod::new(*node, *param, bind.lo, curve).with_term(slot, bind.hi - bind.lo));
        }
    }
    let output = match tap {
        Some(_) => tapped.ok_or(CompileError::Silent)?,
        None => nid(doc.master, SALT_STRIP),
    };
    for a in clip_lanes(doc, &params, &macros, &mod_slots, &strips, &tempo, sample_rate) {
        b.param_auto(a);
    }
    for t in doc.tracks.values().filter(|t| t.kind.has_clips()) {
        let played: Vec<NodeId> = [&players, &audio_nodes].into_iter().filter_map(|n| n.get(&t.id)).copied().collect();
        if !played.is_empty() {
            b.rows(track_rows(doc, t.id, played, &seats, &tempo, sample_rate));
        }
    }
    // the other tracks are not heard, unless this one listens to a bus
    if let Some(t) = tap
        && bus_plan.is_none()
    {
        b.keep(&[output, nid(t, SALT_STRIP)]);
    }
    let schedule = b.build(output).map_err(CompileError::Schedule)?;
    let compiled = Compiled {
        schedule,
        output,
        tempo: TempoMap::clone(&tempo),
        params,
        macros,
        mod_slots,
        meters,
        players,
        audio: audio_nodes,
        audio_clips,
        strips,
        vcas,
        taps,
        watches,
    };
    Ok((compiled, heard.missing))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_fits_its_engine() {
        for (k, _) in ins::MODULES {
            // sends become exports and receives signals in, not modules
            if bus::is_send(k) || bus::is_receive(k) || [ins::NOTE_SPLIT, ins::PLUGIN_SYNTH].contains(&k) {
                continue;
            }
            assert!(vkind(k).is_some(), "{k} has no voice module");
            let ports = sat_modules::ports(k);
            assert!(ports.iter().filter(|p| p.input).count() <= 4, "{k} inputs");
            assert!(ports.iter().filter(|p| !p.input).count() <= MAX_OUTS, "{k} outputs");
            assert!(sat_modules::params_of(k).len() <= MAX_PARAMS, "{k} params");
        }
        // notes are only read
        for (k, _) in sat_modules::fx::MODULES.into_iter().filter(|(k, _)| *k != sat_modules::fx::NOTES) {
            assert!(fx_kind(k).is_some(), "{k} has no fx module");
            let ports = sat_modules::ports(k);
            assert!(ports.iter().filter(|p| p.input).count() <= FX_INS, "{k} inputs");
            assert!(ports.iter().filter(|p| !p.input).count() <= 2, "{k} outputs");
            assert!(sat_modules::params_of(k).len() < FX_PARAMS, "{k} params");
        }
    }
}
