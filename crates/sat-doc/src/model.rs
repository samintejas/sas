//! The entities a project is made of.
//!
//! These mirror the "Entities" table of the architecture doc. They are plain
//! data; every change goes through an [`Op`](crate::Op).

use std::sync::Arc;

use im::{OrdMap, OrdSet, Vector};
use sat_time::Ticks;
use serde::{Deserialize, Serialize};

use crate::id::*;

/// What a track node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    /// A track with a source grid, an instrument grid and fx grids.
    Track,
    /// A group; holds child tracks and groups, and has fx grids.
    Group,
    /// A return; fed by sends, has fx grids.
    Return,
    /// A VCA: a fader (with mute, solo and automation) that moves the
    /// faders of the tracks assigned to it. No audio passes through it.
    Vca,
    /// The master bus. There is exactly one.
    Master,
}

impl TrackKind {
    /// Whether this kind owns a source grid, an instrument grid and clips.
    pub fn has_clips(self) -> bool {
        self == TrackKind::Track
    }

    /// Whether audio passes through this kind (so it has fx grids and pan).
    pub fn has_audio(self) -> bool {
        self != TrackKind::Vca
    }

    /// Whether this kind lives only at the top level.
    pub fn top_level(self) -> bool {
        matches!(self, TrackKind::Return | TrackKind::Vca | TrackKind::Master)
    }

    /// Whether its fader can be assigned to a VCA.
    pub fn takes_vca(self) -> bool {
        !matches!(self, TrackKind::Vca | TrackKind::Master)
    }
}

/// A palette index into the theme's track colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Color(pub u8);

/// Input monitoring, as on the track header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Monitor {
    /// Always monitor input.
    In,
    /// Monitor while armed and not playing back.
    #[default]
    Auto,
    /// Never monitor.
    Off,
}

/// A track's mixer strip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mixer {
    /// Fader gain in dB.
    pub gain_db: f32,
    /// Pan, -1 (left) to 1 (right).
    pub pan: f32,
    /// Muted.
    pub mute: bool,
    /// Soloed.
    pub solo: bool,
}

impl Default for Mixer {
    fn default() -> Self {
        Mixer { gain_db: 0.0, pan: 0.0, mute: false, solo: false }
    }
}

/// A send from a track to a return.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Send {
    /// The return track it feeds.
    pub target: TrackId,
    /// Send level in dB.
    pub level_db: f32,
    /// Taken before the fader.
    pub pre_fader: bool,
}

/// A node in the track tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Its id.
    pub id: TrackId,
    /// Display name.
    pub name: String,
    /// Track, group, return, VCA or master.
    pub kind: TrackKind,
    /// The group it sits in; `None` for top level (and for master).
    pub parent: Option<TrackId>,
    /// Child tracks in order (groups only).
    pub children: Vector<TrackId>,
    /// Colour.
    pub color: Color,
    /// Mixer strip.
    pub mixer: Mixer,
    /// Sends to returns.
    pub sends: Vector<Send>,
    /// The source zone of its patch (tracks only).
    pub source_zone: Option<ZoneId>,
    /// The instrument zone of its patch (tracks only).
    pub instrument_zone: Option<ZoneId>,
    /// Fx zones in signal order.
    pub fx_zones: Vector<ZoneId>,
    /// Armed for recording.
    pub armed: bool,
    /// Input monitoring.
    pub monitor: Monitor,
    /// The VCA that moves its fader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vca: Option<TrackId>,
    /// A frozen render that plays in place of the track's sources and fx.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen: Option<Frozen>,
    /// The order of its cards in the quick-tweak panel, `None` being the
    /// macros; cards it does not name follow.
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub panel: Vector<Option<ModuleId>>,
    /// How wide those cards are, for the ones sized or folded by hand.
    #[serde(default, with = "entries", skip_serializing_if = "OrdMap::is_empty")]
    pub panel_sizes: OrdMap<Option<ModuleId>, CardSize>,
}

/// How much of the quick-tweak panel a card takes.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CardSize {
    /// Its width, `None` being as wide as suits it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Folded to a strip.
    pub folded: bool,
}

/// A track's frozen render: its sources through its fx, before the strip,
/// rendered from the song start. The patch is kept, so unfreezing brings
/// the live sound back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frozen {
    /// The render, in the audio pool.
    pub audio: AudioId,
}

/// The three kinds of grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneKind {
    /// Note and audio sources, ending in the clip dock.
    Source,
    /// Turns notes into audio.
    Instrument,
    /// Processes audio.
    Fx,
}

/// Number of macros on every grid.
pub const MACROS: usize = 16;

/// A patching surface: modules, cables and 16 macros.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    /// Its id.
    pub id: ZoneId,
    /// The track that owns it.
    pub track: TrackId,
    /// Source, instrument or fx.
    pub kind: ZoneKind,
    /// Macro values, normalised 0–1.
    pub macros: [f32; MACROS],
    /// What each assigned macro is called and drives, by index.
    pub slots: OrdMap<u8, MacroSlot>,
}

impl Zone {
    /// A grid with every macro at 0 and none assigned.
    pub fn new(id: ZoneId, track: TrackId, kind: ZoneKind) -> Zone {
        Zone { id, track, kind, macros: [0.0; MACROS], slots: OrdMap::new() }
    }
}

/// An assigned macro: its name and the parameters it drives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroSlot {
    /// Shown under the knob.
    pub name: String,
    /// The parameters it drives.
    pub binds: Vector<MacroBind>,
}

/// One parameter a macro drives: as the macro goes 0 to 1 the parameter's
/// knob position goes `lo` to `hi`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroBind {
    /// The module, on the macro's own grid.
    pub module: ModuleId,
    /// Parameter key.
    pub param: String,
    /// Knob position (0–1) at macro 0.
    pub lo: f32,
    /// Knob position (0–1) at macro 1.
    pub hi: f32,
}

fn no_choke(x: &u8) -> bool {
    *x == 0
}

fn no_recordings(map: &Arc<Vector<KeyZone>>) -> bool {
    map.is_empty()
}

/// A module on a grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Module {
    /// Its id.
    pub id: ModuleId,
    /// The zone it sits in.
    pub zone: ZoneId,
    /// Module type key, such as `"euclid"` or `"piano_roll"`.
    pub kind: String,
    /// Display name.
    pub name: String,
    /// Parameter base values by parameter key.
    pub params: OrdMap<String, f32>,
    /// Position on the grid canvas.
    pub pos: (f32, f32),
    /// The sound a module plays (a sampler's sample), from the audio pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioId>,
    /// The plugin a plugin module hosts: its file's path, and after a `|`
    /// its id if the file holds several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// The state the plugin is in, by the name it is kept under (the app
    /// keeps the data itself, and saves it next to the document).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_state: Option<String>,
    /// Which of the plugin's parameters each of the module's knobs turns.
    /// Empty: its first ones.
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub plugin_knobs: Vector<PluginKnob>,
    /// Slice starts in the module's sound, in frames, rising: a sampler in
    /// slice mode plays slice `n` for note `36 + n`.
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub slices: Vector<u64>,
    /// The recordings a multisampler plays, and the notes each is for.
    /// Behind a pointer, since few modules have any and maps copy modules
    /// whole as they change.
    #[serde(default, skip_serializing_if = "no_recordings")]
    pub map: Arc<Vector<KeyZone>>,
    /// What is written on a notes module.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The output a pinned scope shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<PortRef>,
    /// It is enabled only inside its blocks in the track's regions (see
    /// [`Clip::blocks`]) and has a row on the timeline for them. Without
    /// one it is always enabled.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub row: bool,
}

/// A recording of an instrument and the notes it plays: some keys, at some
/// strengths. Recordings of the same keys and strengths are takes of the
/// same note, and play by turns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyZone {
    /// The recording, from the audio pool.
    pub audio: AudioId,
    /// The note that was played.
    pub root: u8,
    /// Retuning in semitones.
    pub tune: f32,
    /// Lowest and highest key.
    pub keys: (u8, u8),
    /// Softest and strongest velocity, 0 to 127.
    pub vels: (u8, u8),
    /// Gain in dB.
    pub gain_db: f32,
    /// Pan, -1 to 1.
    pub pan: f32,
    /// First frame played.
    #[serde(default, skip_serializing_if = "no_frames")]
    pub start: u64,
    /// One past the last frame played (0: the recording's end).
    #[serde(default, skip_serializing_if = "no_frames")]
    pub end: u64,
    /// What repeats while the note is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looped: Option<KeyLoop>,
    /// It plays when the key is let go rather than hit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tail: bool,
    /// It plays to its end however short the note is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// Recordings with the same number cut each other off, as a closed
    /// hi-hat does an open one. 0: none.
    #[serde(default, skip_serializing_if = "no_choke")]
    pub choke: u8,
}

/// A loop in a recording, in its frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyLoop {
    /// First frame.
    pub start: u64,
    /// One past the last.
    pub end: u64,
    /// How long its end fades into what comes before its start.
    pub fade: u64,
}

impl KeyZone {
    /// `audio` played as recorded by key `root` alone, at any strength.
    pub fn new(audio: AudioId, root: u8) -> KeyZone {
        KeyZone {
            audio,
            root,
            tune: 0.0,
            keys: (root, root),
            vels: (0, 127),
            gain_db: 0.0,
            pan: 0.0,
            start: 0,
            end: 0,
            looped: None,
            tail: false,
            once: false,
            choke: 0,
        }
    }

    /// Does it play key `key` at velocity `vel` (0 to 127)?
    pub fn plays(&self, key: u8, vel: u8) -> bool {
        (self.keys.0..=self.keys.1).contains(&key) && (self.vels.0..=self.vels.1).contains(&vel)
    }

    /// Is it one that can be?
    pub(crate) fn sound(&self) -> bool {
        let ranges = [self.keys, self.vels].iter().all(|r| r.0 <= r.1 && r.1 <= 127);
        let cut = self.end == 0 || self.start < self.end;
        let looped = self.looped.is_none_or(|l| l.start < l.end);
        ranges && self.root <= 127 && cut && looped && [self.tune, self.gain_db, self.pan].iter().all(|x| x.is_finite())
    }
}

fn no_frames(x: &u64) -> bool {
    *x == 0
}

/// The plugin parameter a knob turns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginKnob {
    /// The parameter's id in the plugin.
    pub param: u32,
    /// Its name.
    pub name: String,
}

/// A sound file in the project's audio pool. The samples live in the
/// bundle's `audio/` folder; the document only records what they are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioFile {
    /// Its id.
    pub id: AudioId,
    /// Display name, usually the imported file's name without extension.
    pub name: String,
    /// File name inside the bundle's `audio/` folder.
    pub file: String,
    /// Sample rate in Hz.
    pub rate: u32,
    /// Channel count (1 or 2).
    pub channels: u16,
    /// Length in sample frames.
    pub frames: u64,
}

/// Where the files of recordings that come with the app are said to be.
pub const LIBRARY: &str = "library/";

impl AudioFile {
    /// Does it come with the app, rather than with the project?
    pub fn in_library(&self) -> bool {
        self.file.starts_with(LIBRARY)
    }
}

/// One end of a cable on a module.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PortRef {
    /// The module.
    pub module: ModuleId,
    /// The port key on that module.
    pub port: String,
}

impl PortRef {
    /// Shorthand constructor.
    pub fn new(module: ModuleId, port: impl Into<String>) -> PortRef {
        PortRef { module, port: port.into() }
    }
}

/// A cable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cable {
    /// Its id.
    pub id: CableId,
    /// The zone it is in.
    pub zone: ZoneId,
    /// The output port it leaves.
    pub from: PortRef,
    /// The input port it arrives at.
    pub to: PortRef,
}

/// Modules drawn together as one card on the patch canvas (a placed preset,
/// or any selection grouped). Only the canvas sees it: the modules play as
/// they would on their own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    /// Its id.
    pub id: GroupId,
    /// Its name, shown on its card.
    pub name: String,
    /// Its modules (each in one group at most).
    pub members: Vector<ModuleId>,
    /// Shown opened (every module, in a frame) rather than as one card.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Its members' knobs shown on its closed card, in order: (module,
    /// parameter).
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub knobs: Vector<(ModuleId, String)>,
    /// Its members' ports shown on its closed card even with no cable to
    /// the rest of the patch (those with one always show): (module, port).
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub ports: Vector<(ModuleId, String)>,
}

impl Group {
    /// A closed group of `members` called `name`, showing nothing extra.
    pub fn new(id: GroupId, name: impl Into<String>, members: impl IntoIterator<Item = ModuleId>) -> Group {
        Group {
            id,
            name: name.into(),
            members: members.into_iter().collect(),
            open: false,
            knobs: Vector::new(),
            ports: Vector::new(),
        }
    }
}

/// A modulation route: a module's output moves one of a knob's values (a
/// cable into a knob). The knob's own value is the base; the route adds
/// `depth` times the source, in knob positions (0–1), clamped to the knob's
/// range. Several routes on one knob add up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModRoute {
    /// Its id.
    pub id: ModRouteId,
    /// The zone both modules are on.
    pub zone: ZoneId,
    /// The output that moves the knob.
    pub from: PortRef,
    /// The module whose knob moves.
    pub module: ModuleId,
    /// That knob's parameter key.
    pub param: String,
    /// Knob positions per unit of source, -1–1.
    pub depth: f32,
    /// Another output that scales this one (a mod wheel, velocity, a
    /// second lfo): the knob moves by depth × source × via.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<PortRef>,
    /// How the source is read: as it comes, or made one-way or both-ways.
    #[serde(default, skip_serializing_if = "Polarity::is_auto")]
    pub polarity: Polarity,
}

impl ModRoute {
    /// A route read as its source comes, with no via.
    pub fn new(
        id: ModRouteId,
        zone: ZoneId,
        from: PortRef,
        module: ModuleId,
        param: impl Into<String>,
        depth: f32,
    ) -> ModRoute {
        ModRoute { id, zone, from, module, param: param.into(), depth, via: None, polarity: Polarity::Auto }
    }
}

/// How a modulation route reads its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    /// As the source puts it out (an lfo swings both ways, an envelope one way).
    #[default]
    Auto,
    /// One way, 0 to 1: the knob moves from its base towards depth.
    Uni,
    /// Both ways, -1 to 1: the knob swings around its base.
    Bi,
}

impl Polarity {
    /// The default, left out of saved files.
    pub fn is_auto(&self) -> bool {
        *self == Polarity::Auto
    }
}

/// A knob, fader or button on a MIDI controller: a control change number
/// on a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MidiCc {
    /// Channel, 0–15.
    pub channel: u8,
    /// Controller number, 0–127.
    pub cc: u8,
}

/// Anything with a value that can be snapshotted, automated or modulated.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamTarget {
    /// A module parameter.
    Module {
        /// The module.
        module: ModuleId,
        /// Parameter key.
        param: String,
    },
    /// One of a zone's 16 macros.
    Macro {
        /// The zone.
        zone: ZoneId,
        /// 0–15.
        index: u8,
    },
    /// A track's fader, in dB.
    Gain(TrackId),
    /// A track's pan.
    Pan(TrackId),
    /// The level of a send, in dB.
    SendLevel {
        /// The sending track.
        track: TrackId,
        /// The return it feeds.
        target: TrackId,
    },
    /// Master tempo in bpm (automation only).
    Tempo,
}

/// A note in a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Start, relative to the clip.
    pub start: Ticks,
    /// Length.
    pub len: Ticks,
    /// MIDI pitch, 0–127.
    pub pitch: u8,
    /// Velocity, 0–1.
    pub velocity: f32,
    /// Probability of playing, 0–1.
    pub chance: f32,
    /// Per-note expressions (pan, gain) and the random ranges rolled each
    /// time the note plays.
    #[serde(default, skip_serializing_if = "Expr::is_none")]
    pub expr: Expr,
}

/// A note's expressions and random ranges. Every time the note plays,
/// velocity, pan and gain are each picked anywhere in their value ± range.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Expr {
    /// Pan offset, −1 (left) to 1 (right).
    pub pan: f32,
    /// Gain offset in dB, −24 to 12.
    pub gain_db: f32,
    /// Velocity range: ± this much, 0–1.
    pub vel_range: f32,
    /// Pan range: ± this much, 0–1.
    pub pan_range: f32,
    /// Gain range: ± this many dB, 0–12.
    pub gain_range: f32,
    /// How pitch, pressure and slide move while the note sounds (see
    /// [`crate::Document::curves`]). Copies of a note share them, so they
    /// are never changed in place: an edit gives the note new ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curves: Option<CurveId>,
    /// How far into its curves the note starts (it was cut from a longer one).
    #[serde(skip_serializing_if = "is_start")]
    pub skip: Ticks,
}

fn is_start(t: &Ticks) -> bool {
    *t == Ticks::ZERO
}

impl Expr {
    /// No expression and no randomness.
    pub const NONE: Expr = Expr {
        pan: 0.0,
        gain_db: 0.0,
        vel_range: 0.0,
        pan_range: 0.0,
        gain_range: 0.0,
        curves: None,
        skip: Ticks::ZERO,
    };
    /// Most gain cut and boost, in dB.
    pub const GAIN_DB: (f32, f32) = (-24.0, 12.0);
    /// Widest gain range, in dB.
    pub const GAIN_RANGE: f32 = 12.0;

    /// Whether it is [`Expr::NONE`].
    pub fn is_none(&self) -> bool {
        *self == Expr::NONE
    }

    /// Whether any range is set: the note plays differently each time.
    pub fn random(&self) -> bool {
        self.vel_range > 0.0 || self.pan_range > 0.0 || self.gain_range > 0.0
    }

    /// Whether every value is in its range.
    pub fn valid(&self) -> bool {
        (-1.0..=1.0).contains(&self.pan)
            && (Expr::GAIN_DB.0..=Expr::GAIN_DB.1).contains(&self.gain_db)
            && (0.0..=1.0).contains(&self.vel_range)
            && (0.0..=1.0).contains(&self.pan_range)
            && (0.0..=Expr::GAIN_RANGE).contains(&self.gain_range)
            && self.skip.0 >= 0
    }

    /// The same expressions for the part of the note from `at` after its start.
    pub fn from(mut self, at: Ticks) -> Expr {
        if self.curves.is_some() {
            self.skip = Ticks(self.skip.0 + at.0.max(0));
        }
        self
    }
}

/// Something that moves while a note sounds, one curve each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dim {
    /// Pitch bend, in semitones.
    Bend,
    /// Pressure (aftertouch), 0–1.
    Pressure,
    /// Slide (a finger moving up the key), 0–1.
    Slide,
}

impl Dim {
    /// Every dimension, in the order the engine keeps them.
    pub const ALL: [Dim; 3] = [Dim::Bend, Dim::Pressure, Dim::Slide];
    /// Furthest a note bends either way, in semitones.
    pub const MAX_BEND: f32 = 48.0;

    /// Lowest and highest value.
    pub fn range(self) -> (f32, f32) {
        match self {
            Dim::Bend => (-Dim::MAX_BEND, Dim::MAX_BEND),
            Dim::Pressure | Dim::Slide => (0.0, 1.0),
        }
    }
}

/// How a note moves while it sounds: one curve per [`Dim`], its points in
/// ticks from the note's start, holding its first value before the first
/// point and its last after the last. A curve with no points is flat at 0.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteCurves {
    /// Pitch bend in semitones.
    #[serde(skip_serializing_if = "Vector::is_empty")]
    pub bend: Vector<Breakpoint>,
    /// Pressure, 0–1.
    #[serde(skip_serializing_if = "Vector::is_empty")]
    pub pressure: Vector<Breakpoint>,
    /// Slide, 0–1.
    #[serde(skip_serializing_if = "Vector::is_empty")]
    pub slide: Vector<Breakpoint>,
}

impl NoteCurves {
    /// The curve of `dim`.
    pub fn get(&self, dim: Dim) -> &Vector<Breakpoint> {
        match dim {
            Dim::Bend => &self.bend,
            Dim::Pressure => &self.pressure,
            Dim::Slide => &self.slide,
        }
    }

    /// The curve of `dim`, to change.
    pub fn get_mut(&mut self, dim: Dim) -> &mut Vector<Breakpoint> {
        match dim {
            Dim::Bend => &mut self.bend,
            Dim::Pressure => &mut self.pressure,
            Dim::Slide => &mut self.slide,
        }
    }

    /// Whether every curve is flat at 0.
    pub fn is_empty(&self) -> bool {
        Dim::ALL.iter().all(|d| self.get(*d).is_empty())
    }

    /// The value of `dim` at `at` after the note's start.
    pub fn value(&self, dim: Dim, at: Ticks) -> f32 {
        let c = self.get(dim);
        let (Some(first), Some(last)) = (c.front(), c.last()) else { return 0.0 };
        if at <= first.tick {
            return first.value;
        }
        if at >= last.tick {
            return last.value;
        }
        let i = c.iter().take_while(|p| p.tick <= at).count() - 1;
        let (a, b) = (c[i], c[i + 1]);
        let x = (at.0 - a.tick.0) as f32 / (b.tick.0 - a.tick.0).max(1) as f32;
        a.value + (b.value - a.value) * a.curve.shape(x)
    }
}

/// Hand edits on top of a generator's output.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Overrides {
    /// Notes added by hand.
    pub added: Vector<Note>,
    /// Generated notes removed by hand, by (start, pitch).
    pub removed: OrdSet<(Ticks, u8)>,
}

impl Overrides {
    /// No hand edits.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

/// The notes a source module plays for one clip.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Pattern {
    /// Notes, sorted by start then pitch.
    pub notes: Vector<Note>,
    /// Hand-edit layer over a generator.
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub overrides: Overrides,
    /// A chord progression (the chord builder's), sorted by start.
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub chords: Vector<ChordSlot>,
    /// Per-step edits of a step sequencer's lanes (the euclid's), sorted by
    /// lane then step.
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub steps: Vector<Step>,
}

/// One step of a sequencer lane, edited by hand for one clip: forced on or
/// off, and how it plays. A step with nothing edited is not stored.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    /// The lane.
    pub lane: u16,
    /// Step index from the start of the clip.
    pub step: u32,
    /// 1 forces the step on, −1 off, 0 leaves it to the generator.
    pub force: i8,
    /// Velocity, 0–1, in place of the generated one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub velocity: Option<f32>,
    /// Probability of playing, 0–1.
    pub chance: f32,
    /// Hits in the step, 1–8 (a ratchet when more than 1).
    pub ratchet: u8,
    /// Play a quieter grace note just before the hit.
    pub flam: bool,
    /// Timing offset as a fraction of a step, −0.5 to 0.5.
    pub nudge: f32,
    /// Pan and gain, and the ranges rolled each time it plays.
    #[serde(skip_serializing_if = "Expr::is_none")]
    pub expr: Expr,
}

impl Default for Step {
    fn default() -> Step {
        Step {
            lane: 0,
            step: 0,
            force: 0,
            velocity: None,
            chance: 1.0,
            ratchet: 1,
            flam: false,
            nudge: 0.0,
            expr: Expr::NONE,
        }
    }
}

impl Step {
    /// Most hits in one step.
    pub const MAX_RATCHET: u8 = 8;

    /// An unedited step at (`lane`, `step`).
    pub fn at(lane: u16, step: u32) -> Step {
        Step { lane, step, ..Step::default() }
    }

    /// Nothing edited: the step plays as generated.
    pub fn is_plain(&self) -> bool {
        Step { lane: self.lane, step: self.step, ..Step::default() } == *self
    }

    /// Whether every value is in its range.
    pub fn valid(&self) -> bool {
        (-1..=1).contains(&self.force)
            && self.velocity.is_none_or(|v| (0.0..=1.0).contains(&v))
            && (0.0..=1.0).contains(&self.chance)
            && (1..=Step::MAX_RATCHET).contains(&self.ratchet)
            && (-0.5..=0.5).contains(&self.nudge)
            && self.expr.valid()
    }
}

/// One chord of a progression: where it sits in the clip and which chord it
/// is, relative to the key, so changing the key transposes it. A diatonic
/// chord (`stack` > 0) is named by scale degree and follows the key's scale
/// too; a fixed one (a borrowed or altered chord) keeps its quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChordSlot {
    /// Start, relative to the clip.
    pub start: Ticks,
    /// Length.
    pub len: Ticks,
    /// Root, in semitones above the key's root (0–11); the scale degree
    /// (0–6) for a diatonic chord.
    pub root: u8,
    /// Chord quality, an index into the chord builder's table (unused for a
    /// diatonic chord).
    pub quality: u8,
    /// Thirds stacked on the degree for a diatonic chord (3 a triad, 4 a
    /// seventh, 5 a ninth), or 0 for a fixed chord.
    pub stack: u8,
    /// Inversion: how many of the lowest notes move up an octave (0–5).
    pub inversion: u8,
    /// Octave shift from the builder's octave (-3–3).
    pub octave: i8,
}

/// A stretch of a region in which a module is enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    /// Where it starts in the region's clip.
    pub start: Ticks,
    /// How long it is.
    pub len: Ticks,
    /// How far into what the module plays the block starts: a block that
    /// was moved or cut takes its notes along.
    pub from: Ticks,
}

impl Block {
    /// A block over `start..end` with what the module plays there.
    pub fn over(start: Ticks, end: Ticks) -> Block {
        Block { start, len: Ticks(end.0 - start.0), from: start }
    }

    /// Where it ends.
    pub fn end(&self) -> Ticks {
        Ticks(self.start.0 + self.len.0)
    }

    /// Is `t` in it?
    pub fn has(&self, t: Ticks) -> bool {
        self.start <= t && t < self.end()
    }
}

/// A clip: one slot in a track's clip dock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    /// Its id.
    pub id: ClipId,
    /// The track it belongs to.
    pub track: TrackId,
    /// Display name.
    pub name: String,
    /// Colour.
    pub color: Color,
    /// Length.
    pub length: Ticks,
    /// Loops when played past its length.
    pub looped: bool,
    /// Start values applied when the clip starts.
    #[serde(with = "entries")]
    pub snapshot: OrdMap<ParamTarget, f32>,
    /// Seed for generators in this clip.
    pub seed: u64,
    /// The clip whose dice it rolls: a copy plays the phrase it was copied
    /// from. `None` for its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dice: Option<ClipId>,
    /// The performance its dice are held on: what rolls them plays the same
    /// every time. `None` rolls new ones in every take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<crate::Performance>,
    /// Recorded or imported audio: an audio clip plays this instead of notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioClip>,
    /// Automation the clip carries for its track's gain and pan, at
    /// clip-relative ticks. Launched, it loops with the clip and takes over
    /// the track's automation from the arrangement's lanes.
    #[serde(default, with = "entries", skip_serializing_if = "OrdMap::is_empty")]
    pub envelopes: OrdMap<ParamTarget, Vector<Breakpoint>>,
    /// Where the modules with a row (see [`Module::row`]) are enabled in
    /// it, by start and not overlapping.
    #[serde(default, with = "entries", skip_serializing_if = "OrdMap::is_empty")]
    pub blocks: OrdMap<ModuleId, Vector<Block>>,
    /// How it answers to the clip launcher.
    #[serde(default, skip_serializing_if = "ClipLaunch::is_default")]
    pub launch: ClipLaunch,
}

/// How a clip answers to the clip launcher: what pressing it does, how long
/// a launch waits, where the clip comes in, and what plays after it.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipLaunch {
    /// What pressing and letting go do.
    pub mode: LaunchMode,
    /// How long its launches wait, in place of the project's setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quant: Option<LaunchQuant>,
    /// Comes in where the clip it replaces had got to, instead of at its
    /// start.
    pub legato: bool,
    /// What plays after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow: Option<Follow>,
}

impl ClipLaunch {
    /// Nothing set.
    pub fn is_default(&self) -> bool {
        *self == ClipLaunch::default()
    }

    /// Whether every value is in its range.
    pub fn valid(&self) -> bool {
        self.follow.is_none_or(|f| f.valid())
    }
}

/// What pressing a clip in the launcher, and letting go, do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchMode {
    /// Pressing launches it; pressed again it starts over.
    #[default]
    Trigger,
    /// It plays while held.
    Gate,
    /// Pressing launches it, pressing again stops it.
    Toggle,
    /// Held, it starts over at every launch line.
    Repeat,
}

impl LaunchMode {
    /// Every mode.
    pub const ALL: [LaunchMode; 4] = [LaunchMode::Trigger, LaunchMode::Gate, LaunchMode::Toggle, LaunchMode::Repeat];

    /// How it is shown.
    pub fn label(self) -> &'static str {
        match self {
            LaunchMode::Trigger => "trigger",
            LaunchMode::Gate => "gate",
            LaunchMode::Toggle => "toggle",
            LaunchMode::Repeat => "repeat",
        }
    }
}

/// What a launched clip does after it has played for a while: one of two
/// actions, picked by chance each time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Follow {
    /// How long the clip plays first.
    pub after: FollowAfter,
    /// The first action.
    pub a: FollowAction,
    /// The other one.
    pub b: FollowAction,
    /// How likely the first is, 0–1.
    pub chance: f32,
}

impl Default for Follow {
    fn default() -> Follow {
        Follow { after: FollowAfter::Loops(1), a: FollowAction::Next, b: FollowAction::None, chance: 1.0 }
    }
}

impl Follow {
    /// Whether every value is in its range.
    pub fn valid(&self) -> bool {
        (0.0..=1.0).contains(&self.chance) && (1..=FollowAfter::MAX).contains(&self.after.count())
    }
}

/// How long a clip plays before its follow action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowAfter {
    /// This many times its own length.
    Loops(u16),
    /// This many bars.
    Bars(u16),
}

impl FollowAfter {
    /// Most loops or bars.
    pub const MAX: u16 = 64;

    /// How many.
    pub fn count(self) -> u16 {
        match self {
            FollowAfter::Loops(n) | FollowAfter::Bars(n) => n,
        }
    }

    /// The same unit, `n` times (kept in range).
    pub fn with_count(self, n: i32) -> FollowAfter {
        let n = n.clamp(1, FollowAfter::MAX as i32) as u16;
        match self {
            FollowAfter::Loops(_) => FollowAfter::Loops(n),
            FollowAfter::Bars(_) => FollowAfter::Bars(n),
        }
    }
}

/// What to do after a clip. The clips meant are those of its own group: the
/// slots next to each other on its track with no empty slot between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowAction {
    /// Nothing: it plays on, and the choice comes up again after as long.
    None,
    /// The track stops.
    Stop,
    /// It starts over.
    Again,
    /// The clip before it, or the group's last from its first.
    Previous,
    /// The clip after it, or the group's first from its last.
    Next,
    /// The group's first clip.
    First,
    /// The group's last clip.
    Last,
    /// Any clip of the group, this one included.
    Any,
    /// Any other clip of the group.
    Other,
    /// The track's clip in this scene.
    Scene(SceneId),
}

impl FollowAction {
    /// Every action but the jumps to a scene.
    pub const ALL: [FollowAction; 9] = [
        FollowAction::None,
        FollowAction::Stop,
        FollowAction::Again,
        FollowAction::Previous,
        FollowAction::Next,
        FollowAction::First,
        FollowAction::Last,
        FollowAction::Any,
        FollowAction::Other,
    ];

    /// How it is shown (a jump by its scene's name instead).
    pub fn label(self) -> &'static str {
        match self {
            FollowAction::None => "play on",
            FollowAction::Stop => "stop",
            FollowAction::Again => "again",
            FollowAction::Previous => "previous",
            FollowAction::Next => "next",
            FollowAction::First => "first",
            FollowAction::Last => "last",
            FollowAction::Any => "any",
            FollowAction::Other => "other",
            FollowAction::Scene(_) => "scene",
        }
    }
}

/// The audio of a clip: takes of the same passage, and a comp that picks
/// which take plays where.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    /// Takes, oldest first.
    pub takes: Vector<Take>,
    /// Comp segments sorted by start, the first at the clip start: each
    /// plays its take until the next one starts.
    pub comp: Vector<CompSegment>,
    /// Gain in dB.
    pub gain_db: f32,
    /// Fade in at the clip start.
    pub fade_in: Ticks,
    /// Fade out at the clip end.
    pub fade_out: Ticks,
    /// Crossfade at each comp boundary, in milliseconds.
    pub xfade_ms: f32,
    /// Warping: the clip follows the project tempo instead of playing at
    /// its recorded speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp: Option<Warp>,
}

/// How a warped clip changes speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WarpMode {
    /// Time stretch in grains cut at the sound's transients, which stay
    /// sharp: for drums and loops.
    #[default]
    Stretch,
    /// Time stretch in grains that follow the wave: for one voice at a
    /// time, such as singing or a bass.
    Tones,
    /// Time stretch partial by partial: for chords and whole mixes.
    Complex,
    /// Varispeed: pitch follows the speed, like a tape.
    Repitch,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl WarpMode {
    /// Every mode, as listed in menus.
    pub const ALL: [WarpMode; 4] = [WarpMode::Stretch, WarpMode::Tones, WarpMode::Complex, WarpMode::Repitch];

    /// How it is shown.
    pub fn label(self) -> &'static str {
        match self {
            WarpMode::Stretch => "beats",
            WarpMode::Tones => "tones",
            WarpMode::Complex => "complex",
            WarpMode::Repitch => "repitch",
        }
    }
}

/// A pin: the source time `secs` (seconds into the take, after its offset)
/// lands on clip time `tick`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WarpMarker {
    /// Clip time.
    pub tick: Ticks,
    /// Seconds into the source.
    pub secs: f64,
}

/// Warping of an audio clip. Between markers the source is spread evenly;
/// before the first and after the last it runs at `bpm`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Warp {
    /// Tempo the source was played at.
    pub bpm: f32,
    /// How it changes speed.
    pub mode: WarpMode,
    /// Pitch shift in semitones (up to [`Warp::MAX_PITCH`] either way); a
    /// repitched clip has the pitch its speed gives it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pitch: f32,
    /// Pins, increasing in both tick and secs.
    pub markers: Vector<WarpMarker>,
}

impl Warp {
    /// Most semitones a clip can be shifted, up or down.
    pub const MAX_PITCH: f32 = 24.0;

    /// A warp at `bpm` with no pins.
    pub fn at(bpm: f32) -> Warp {
        Warp { bpm, mode: WarpMode::Stretch, pitch: 0.0, markers: Vector::new() }
    }

    /// The frequency factor heard besides that of the speed: 1 unless it
    /// is shifted (a repitched clip never is).
    pub fn pitch_factor(&self) -> f64 {
        if self.mode == WarpMode::Repitch || self.pitch == 0.0 { 1.0 } else { 2f64.powf(self.pitch as f64 / 12.0) }
    }

    /// Seconds of source per tick at the source tempo.
    pub fn secs_per_tick(&self) -> f64 {
        60.0 / (self.bpm as f64 * sat_time::PPQ as f64)
    }

    /// Source seconds heard at clip time `t`.
    pub fn secs_at(&self, t: Ticks) -> f64 {
        self.secs_at_f(t.0 as f64)
    }

    /// [`Warp::secs_at`] at fractional ticks.
    pub fn secs_at_f(&self, t: f64) -> f64 {
        let k = self.secs_per_tick();
        let m = &self.markers;
        let (Some(first), Some(last)) = (m.front(), m.back()) else {
            return t * k;
        };
        if t <= first.tick.0 as f64 {
            return first.secs + (t - first.tick.0 as f64) * k;
        }
        if t >= last.tick.0 as f64 {
            return last.secs + (t - last.tick.0 as f64) * k;
        }
        let i = m.iter().take_while(|p| p.tick.0 as f64 <= t).count();
        let (a, b) = (m[i - 1], m[i]);
        let f = (t - a.tick.0 as f64) / (b.tick.0 - a.tick.0) as f64;
        a.secs + f * (b.secs - a.secs)
    }

    /// Clip time (fractional ticks) at which source second `secs` is heard:
    /// the inverse of [`Warp::secs_at_f`].
    pub fn tick_at_f(&self, secs: f64) -> f64 {
        let k = self.secs_per_tick();
        let m = &self.markers;
        let (Some(first), Some(last)) = (m.front(), m.back()) else {
            return secs / k;
        };
        if secs <= first.secs {
            return first.tick.0 as f64 + (secs - first.secs) / k;
        }
        if secs >= last.secs {
            return last.tick.0 as f64 + (secs - last.secs) / k;
        }
        let i = m.iter().take_while(|p| p.secs <= secs).count();
        let (a, b) = (m[i - 1], m[i]);
        let f = (secs - a.secs) / (b.secs - a.secs);
        a.tick.0 as f64 + f * (b.tick.0 - a.tick.0) as f64
    }

    /// This warp with a pin at `tick` for whatever is heard there now, so
    /// nothing moves until the pin is dragged. Replaces a pin at `tick`. The
    /// first pin brings one at the clip start too, so dragging it stretches
    /// the audio before it rather than sliding it.
    pub fn pinned(&self, tick: Ticks) -> Warp {
        let secs = self.secs_at(tick);
        let mut out = self.clone();
        if out.markers.is_empty() && tick != Ticks::ZERO {
            out.markers.push_back(WarpMarker { tick: Ticks::ZERO, secs: self.secs_at(Ticks::ZERO) });
        }
        out.markers.retain(|p| p.tick != tick);
        let i = out.markers.iter().take_while(|p| p.tick < tick).count();
        out.markers.insert(i, WarpMarker { tick, secs });
        out
    }

    /// This warp with pin `i` moved to clip time `tick`, kept between its
    /// neighbours.
    pub fn moved(&self, i: usize, tick: Ticks) -> Warp {
        let mut out = self.clone();
        let lo = if i > 0 { out.markers[i - 1].tick.0 + 1 } else { i64::MIN / 4 };
        let hi = out.markers.get(i + 1).map_or(i64::MAX / 4, |p| p.tick.0 - 1);
        if let Some(p) = out.markers.get_mut(i) {
            p.tick = Ticks(tick.0.clamp(lo, hi.max(lo)));
        }
        out
    }

    /// Whether the pins rise in both tick and secs and the tempo is sane.
    pub fn valid(&self) -> bool {
        self.bpm.is_finite()
            && (20.0..=999.0).contains(&self.bpm)
            && (-Warp::MAX_PITCH..=Warp::MAX_PITCH).contains(&self.pitch)
            && self.markers.iter().all(|p| p.secs.is_finite())
            && self.markers.iter().zip(self.markers.iter().skip(1)).all(|(a, b)| a.tick < b.tick && a.secs < b.secs)
    }
}

impl AudioClip {
    /// A clip of one take, played whole.
    pub fn single(take: Take) -> AudioClip {
        AudioClip {
            takes: Vector::unit(take),
            comp: Vector::unit(CompSegment { start: Ticks::ZERO, take: 0 }),
            gain_db: 0.0,
            fade_in: Ticks(0),
            fade_out: Ticks(0),
            xfade_ms: 20.0,
            warp: None,
        }
    }

    /// The take playing at clip time `t`.
    pub fn take_at(&self, t: Ticks) -> Option<u16> {
        let i = self.comp.iter().take_while(|s| s.start <= t).count();
        self.comp.get(i.checked_sub(1)?).map(|s| s.take)
    }

    /// The comp with take `take` playing over clip time `from..to` of a
    /// clip `len` long, and the takes around it unchanged. Neighbouring
    /// segments of one take merge.
    pub fn comped(&self, from: Ticks, to: Ticks, take: u16, len: Ticks) -> AudioClip {
        let (from, to) = (from.min(to).max(Ticks::ZERO), from.max(to).min(len));
        let mut out = self.clone();
        if to <= from || take as usize >= self.takes.len() {
            return out;
        }
        let after = self.take_at(to).filter(|_| to < len);
        let mut segs: Vec<CompSegment> = self.comp.iter().filter(|s| s.start < from || s.start > to).copied().collect();
        segs.push(CompSegment { start: from, take });
        if let Some(a) = after {
            segs.push(CompSegment { start: to, take: a });
        }
        segs.sort_by_key(|s| s.start);
        segs.dedup_by(|b, a| a.take == b.take || a.start == b.start);
        out.comp = segs.into_iter().collect();
        out
    }
}

/// One recording of a clip's passage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Take {
    /// The sound, from the audio pool.
    pub audio: AudioId,
    /// Display name, such as `take 2`.
    pub name: String,
    /// The frame of the sound heard at the clip start.
    pub offset: u64,
}

/// Where a take starts playing in a comp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompSegment {
    /// Clip time it starts at.
    pub start: Ticks,
    /// Index into the takes.
    pub take: u16,
}

/// A clip placed on the arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// Its id.
    pub id: PlacementId,
    /// The clip it plays (never a copy).
    pub clip: ClipId,
    /// Start on the timeline.
    pub start: Ticks,
    /// Where in the clip playback starts.
    pub offset: Ticks,
    /// How long it plays.
    pub length: Ticks,
}

/// A session scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    /// Its id.
    pub id: SceneId,
    /// Display name.
    pub name: String,
}

/// The shape of an automation segment, from one breakpoint to the next.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    /// Hold the value, then jump.
    Hold,
    /// Straight line.
    #[default]
    Linear,
    /// Bent line; tension -1 to 1 (0 = linear).
    Bend(f32),
}

impl Curve {
    /// How far towards the next point's value the segment is at `x`, 0–1
    /// of the way along it (as the engine plays it).
    pub fn shape(self, x: f32) -> f32 {
        match self {
            Curve::Hold => 0.0,
            Curve::Linear => x,
            Curve::Bend(t) => x.powf(2f32.powf(3.0 * t.clamp(-1.0, 1.0))),
        }
    }
}

/// One automation breakpoint.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Breakpoint {
    /// Position on the timeline.
    pub tick: Ticks,
    /// Value (bpm for tempo, dB for gain, else normalised).
    pub value: f32,
    /// Shape towards the next point.
    pub curve: Curve,
}

/// An automation lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    /// Its id.
    pub id: LaneId,
    /// What it drives.
    pub target: ParamTarget,
    /// Breakpoints sorted by tick.
    pub points: Vector<Breakpoint>,
}

/// A scale: a root pitch class and a scale, indexing
/// `sat_dsp::scale::ROOTS` and `sat_dsp::scale::NAMES`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    /// Root pitch class, 0 (c) to 11 (b).
    pub root: u8,
    /// Scale index (0 chromatic, 1 major, 2 minor, ...).
    pub scale: u8,
}

/// A groove: how the steps of a bar play. Its values are a groove module's
/// step parameters by key; one that is missing is at its default.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Groove {
    /// The groove it started from.
    pub name: String,
    /// Parameter values by key.
    pub values: OrdMap<String, f32>,
}

impl Groove {
    /// Whether nothing has been set.
    pub fn is_default(&self) -> bool {
        *self == Groove::default()
    }
}

/// A scale saved under a name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedScale {
    /// Its name.
    pub name: String,
    /// The scale.
    pub key: Key,
}

/// A groove saved under a name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedGroove {
    /// Its name.
    pub name: String,
    /// The groove.
    pub groove: Groove,
}

impl Default for Key {
    /// C major.
    fn default() -> Self {
        Key { root: 0, scale: 1 }
    }
}

/// A named section of the song (intro, verse, chorus...) on the
/// arrangement's timeline: the arranger marker that whole parts of the song
/// are moved, duplicated or deleted by.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// Its id.
    pub id: SectionId,
    /// Display name.
    pub name: String,
    /// Where it starts.
    pub start: Ticks,
    /// How long it is.
    pub length: Ticks,
    /// Colour.
    pub color: Color,
}

impl Section {
    /// Where it ends.
    pub fn end(&self) -> Ticks {
        self.start + self.length
    }
}

/// How long a launch in the clip launcher waits: for the next beat, half
/// bar, bar or group of bars (counted from the song's start), or not at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchQuant {
    /// Launches start at once.
    None,
    /// The next sixteenth.
    Sixteenth,
    /// The next eighth.
    Eighth,
    /// The next beat.
    Beat,
    /// The next half bar.
    HalfBar,
    /// The next bar.
    #[default]
    Bar,
    /// The next 2-bar line.
    Bars2,
    /// The next 4-bar line.
    Bars4,
    /// The next 8-bar line.
    Bars8,
}

impl LaunchQuant {
    /// Every setting, shortest first.
    pub const ALL: [LaunchQuant; 9] = [
        LaunchQuant::None,
        LaunchQuant::Sixteenth,
        LaunchQuant::Eighth,
        LaunchQuant::Beat,
        LaunchQuant::HalfBar,
        LaunchQuant::Bar,
        LaunchQuant::Bars2,
        LaunchQuant::Bars4,
        LaunchQuant::Bars8,
    ];

    /// How it is shown.
    pub fn label(self) -> &'static str {
        match self {
            LaunchQuant::None => "none",
            LaunchQuant::Sixteenth => "1/16",
            LaunchQuant::Eighth => "1/8",
            LaunchQuant::Beat => "1/4",
            LaunchQuant::HalfBar => "1/2",
            LaunchQuant::Bar => "1 bar",
            LaunchQuant::Bars2 => "2 bars",
            LaunchQuant::Bars4 => "4 bars",
            LaunchQuant::Bars8 => "8 bars",
        }
    }

    /// The next longer setting, wrapping round (shorter with `back`).
    pub fn next(self, back: bool) -> LaunchQuant {
        let i = Self::ALL.iter().position(|q| *q == self).unwrap_or(0);
        let n = Self::ALL.len();
        Self::ALL[if back { (i + n - 1) % n } else { (i + 1) % n }]
    }
}

/// Loop and punch state saved with the project.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoopRange {
    /// Loop start.
    pub start: Ticks,
    /// Loop end.
    pub end: Ticks,
    /// Loop on.
    pub enabled: bool,
}

/// Serialises a map as a list of `[key, value]` pairs, so non-string keys
/// work in JSON.
pub(crate) mod entries {
    use im::OrdMap;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<K, V, S>(m: &OrdMap<K, V>, s: S) -> Result<S::Ok, S::Error>
    where
        K: Serialize + Ord + Clone,
        V: Serialize + Clone,
        S: Serializer,
    {
        s.collect_seq(m.iter())
    }

    pub fn deserialize<'de, K, V, D>(d: D) -> Result<OrdMap<K, V>, D::Error>
    where
        K: Deserialize<'de> + Ord + Clone,
        V: Deserialize<'de> + Clone,
        D: Deserializer<'de>,
    {
        let v: Vec<(K, V)> = Vec::deserialize(d)?;
        Ok(v.into_iter().collect())
    }
}
