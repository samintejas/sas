//! The bottom panel: clip tabs, the piano roll and the note inspector.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::arrange::TransportView;
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::{self, PanelView};
pub use crate::quantize::Quantize;
pub use crate::randomize::{NoteValue, Param, RandomMode, Randomize};

pub use crate::panel::TABS_H;
/// Height of the editor toolbar.
pub const TOOLS_H: f64 = 30.0;
/// Width of the keyboard.
pub const KEYS_W: f64 = 64.0;
/// Width of the inspector on the right.
pub const INSPECTOR_W: f64 = 296.0;
/// Height of the beat ruler.
pub const BEATS_H: f64 = 20.0;
/// Height of the lane under the notes.
pub const VEL_H: f64 = 120.0;

fn is_black(p: u8) -> bool {
    matches!(p % 12, 1 | 3 | 6 | 8 | 10)
}

fn note_name(p: u8) -> String {
    const N: [&str; 12] = ["c", "c#", "d", "d#", "e", "f", "f#", "g", "g#", "a", "a#", "b"];
    format!("{}{}", N[(p % 12) as usize], p as i32 / 12 - 1)
}

/// Smallest and largest row height (vertical zoom), in px.
pub const ROW_H_RANGE: (f64, f64) = (6.0, 32.0);
/// Default row height.
pub const ROW_H: f64 = 12.0;
/// Most px per beat (horizontal zoom in).
pub const MAX_PX_PER_BEAT: f64 = 960.0;

/// Is `pitch` in `key`?
pub fn in_key(pitch: u8, key: Key) -> bool {
    sat_dsp::scale::contains(pitch as i32, key.root as i32, key.scale as usize)
}

/// How the toolbar names a key, like "c major".
pub fn key_label(key: Key) -> String {
    let root = sat_dsp::scale::ROOTS[key.root as usize % 12];
    let name = sat_dsp::scale::NAMES[(key.scale as usize).min(sat_dsp::scale::NAMES.len() - 1)];
    format!("{root} {name}")
}

/// `pitch` moved `steps` degrees along `key` (snapped into it first);
/// chromatic keys move by semitones.
pub fn key_step(pitch: u8, steps: i32, key: Key) -> u8 {
    sat_dsp::scale::step(pitch as i32, steps, key.root as i32, key.scale as usize).clamp(0, 127) as u8
}

/// `pitch` snapped to the nearest note of `key`.
pub fn key_snap(pitch: u8, key: Key) -> u8 {
    sat_dsp::scale::quantize(pitch as f32, key.root as i32, key.scale as usize).clamp(0.0, 127.0) as u8
}

/// Geometry of the roll for one clip.
#[derive(Debug, Clone, PartialEq)]
pub struct RollLayout {
    /// Keyboard column.
    pub keys: Rect,
    /// Note grid.
    pub grid: Rect,
    /// Velocity lane.
    pub vel: Rect,
    /// Lowest visible pitch.
    pub lo: u8,
    /// Highest visible pitch.
    pub hi: u8,
    /// Clip length.
    pub length: Ticks,
    /// Clip-relative tick at the grid's left edge.
    pub origin: Ticks,
    /// Horizontal zoom: px per tick.
    pub px_per_tick: f64,
    /// The project key the rows are shaded for.
    pub key: Key,
    /// Only the key's rows are shown.
    pub fold: bool,
    /// Every pitch a row can show, lowest first (all 128, or the key's when folded).
    pub all: Vec<u8>,
    /// The visible rows' pitches, lowest first.
    pub rows: Vec<u8>,
    row_h: f64,
}

impl RollLayout {
    /// Lays out the roll inside `r` for `clip`: `lo` is the lowest visible
    /// pitch (`None` centres the clip's notes), `row_h` the row height,
    /// `zoom` px per beat (`None` fits the clip) with `x0` the tick at the
    /// left edge.
    #[allow(clippy::too_many_arguments)]
    pub fn with(
        r: Rect,
        clip: &Clip,
        notes: &[Note],
        lo: Option<u8>,
        row_h: f64,
        zoom: Option<f64>,
        x0: Ticks,
        key: Key,
        fold: bool,
    ) -> RollLayout {
        let keys = Rect::new(r.x0, r.y0 + BEATS_H, r.x0 + KEYS_W, r.y1 - VEL_H);
        let grid = Rect::new(r.x0 + KEYS_W, r.y0 + BEATS_H, r.x1, r.y1 - VEL_H);
        let vel = Rect::new(r.x0 + KEYS_W, r.y1 - VEL_H, r.x1, r.y1);
        let fold = fold && key.scale != 0;
        let all: Vec<u8> = (0..=127u8).filter(|p| !fold || in_key(*p, key)).collect();
        let row_h = row_h.clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
        let fit = ((grid.height() / row_h).floor().max(4.0) as usize).min(all.len());
        let first = match lo {
            Some(lo) => all.partition_point(|&q| q < lo),
            None => {
                let (a, b) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
                let centre = if notes.is_empty() { 60 } else { ((a as u16 + b as u16) / 2) as u8 };
                all.partition_point(|&q| q < centre).saturating_sub(fit / 2)
            }
        }
        .min(all.len() - fit);
        let rows = all[first..first + fit].to_vec();
        // stretch the rows a little so they fill the grid exactly
        let row_h = grid.height() / fit as f64;
        let length = Ticks(clip.length.0.max(1));
        let fit_ppt = grid.width().max(1.0) / length.0 as f64;
        let ppt = zoom.map_or(fit_ppt, |z| (z / PPQ as f64).max(fit_ppt));
        let visible = (grid.width() / ppt) as i64;
        let origin = Ticks(x0.0.clamp(0, (length.0 - visible).max(0)));
        RollLayout {
            keys,
            grid,
            vel,
            lo: rows[0],
            hi: *rows.last().unwrap(),
            length,
            origin,
            px_per_tick: ppt,
            key,
            fold,
            all,
            rows,
            row_h,
        }
    }

    /// Lays out the roll inside `r` for `clip` with `lo` as the lowest visible
    /// pitch, whole clip in view.
    pub fn at(r: Rect, clip: &Clip, lo: u8) -> RollLayout {
        RollLayout::with(r, clip, &[], Some(lo), ROW_H, None, Ticks::ZERO, Key { root: 0, scale: 0 }, false)
    }

    /// Lays out the roll inside `r` for `clip`, centred on its notes.
    pub fn new(r: Rect, clip: &Clip, notes: &[Note]) -> RollLayout {
        RollLayout::with(r, clip, notes, None, ROW_H, None, Ticks::ZERO, Key { root: 0, scale: 0 }, false)
    }

    /// Row height.
    pub fn row_h(&self) -> f64 {
        self.row_h
    }

    /// Whether the whole clip is in view horizontally.
    pub fn fits(&self) -> bool {
        self.px_per_tick <= self.grid.width().max(1.0) / self.length.0 as f64 + 1e-9
    }

    /// Px per beat.
    pub fn px_per_beat(&self) -> f64 {
        self.px_per_tick * PPQ as f64
    }

    /// Top y of a pitch row. A pitch folded out of view sits on the row of
    /// the key note above it.
    pub fn y_of(&self, pitch: u8) -> f64 {
        let i = if pitch < self.lo {
            -((self.lo - pitch) as f64)
        } else if pitch > self.hi {
            (self.rows.len() + (pitch - self.hi) as usize - 1) as f64
        } else {
            self.rows.partition_point(|&q| q < pitch) as f64
        };
        self.grid.y1 - (i + 1.0) * self.row_h
    }

    /// x of a clip-relative tick.
    pub fn x_of(&self, t: Ticks) -> f64 {
        self.grid.x0 + (t.0 - self.origin.0) as f64 * self.px_per_tick
    }

    /// Clip-relative tick at screen x (not clamped).
    pub fn tick_at(&self, x: f64) -> Ticks {
        Ticks(self.origin.0 + ((x - self.grid.x0) / self.px_per_tick).floor() as i64)
    }

    /// The last clip-relative tick in view.
    pub fn end(&self) -> Ticks {
        Ticks((self.origin.0 + (self.grid.width() / self.px_per_tick).ceil() as i64).min(self.length.0))
    }

    /// Pitch of the row at screen y, clamped to the visible rows.
    pub fn pitch_at(&self, y: f64) -> u8 {
        let k = ((self.grid.y1 - y) / self.row_h).floor() as i64;
        self.rows[k.clamp(0, self.rows.len() as i64 - 1) as usize]
    }

    /// The row index of `pitch` among every row the roll can show.
    pub fn index_of(&self, pitch: u8) -> usize {
        self.all.partition_point(|&q| q < pitch).min(self.all.len() - 1)
    }

    /// The lowest visible pitch after scrolling `rows` rows up (down if negative).
    pub fn scrolled(&self, rows: i32) -> u8 {
        let max = self.all.len() - self.rows.len();
        let i = (self.index_of(self.lo) as i32 + rows).clamp(0, max as i32) as usize;
        self.all[i]
    }

    /// Px per beat and left edge after zooming by `k` around screen x `x`,
    /// or `None` once the whole clip fits again.
    pub fn zoomed(&self, k: f64, x: f64) -> Option<(f64, Ticks)> {
        let fit = self.grid.width().max(1.0) / self.length.0 as f64;
        let ppt = (self.px_per_tick * k).clamp(fit, MAX_PX_PER_BEAT / PPQ as f64);
        if ppt <= fit * 1.0001 {
            return None;
        }
        let at = self.origin.0 as f64 + (x - self.grid.x0) / self.px_per_tick;
        let origin = (at - (x - self.grid.x0) / ppt).round() as i64;
        Some((ppt * PPQ as f64, Ticks(origin.max(0))))
    }

    /// Screen y of a velocity's dot in the velocity lane.
    pub fn vel_y(&self, v: f32) -> f64 {
        self.vel.y1 - 6.0 - (self.vel.height() - 12.0) * v.clamp(0.0, 1.0) as f64
    }

    /// Velocity at a screen y in the velocity lane.
    pub fn vel_at(&self, y: f64) -> f32 {
        (((self.vel.y1 - 6.0 - y) / (self.vel.height() - 12.0).max(1.0)) as f32).clamp(0.0, 1.0)
    }

    /// A note's rectangle.
    pub fn note_rect(&self, n: &Note) -> Rect {
        let y = self.y_of(n.pitch);
        Rect::new(self.x_of(n.start) + 0.5, y + 1.0, self.x_of(n.start + n.len) - 0.5, y + self.row_h - 1.0)
    }
}

/// The piano roll's editing tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Click empty space to draw a note; drag notes to move or resize.
    #[default]
    Draw,
    /// Drag empty space to select a box of notes; drag notes to move or resize.
    Select,
}

/// Grid choices, finest first; `None` is off.
pub const SNAPS: [Option<Ticks>; 5] =
    [Some(Ticks(PPQ / 8)), Some(Ticks(PPQ / 4)), Some(Ticks(PPQ / 2)), Some(Ticks(PPQ)), None];

/// The label for a grid choice.
pub fn snap_label(snap: Option<Ticks>) -> String {
    match snap {
        Some(t) if t.0 > 0 => format!("snap 1/{}", PPQ * 4 / t.0),
        _ => "snap off".into(),
    }
}

/// The next grid choice after `snap`, wrapping.
pub fn next_snap(snap: Option<Ticks>) -> Option<Ticks> {
    let i = SNAPS.iter().position(|s| *s == snap).unwrap_or(0);
    SNAPS[(i + 1) % SNAPS.len()]
}

/// What the piano roll shows besides the document: selection, tool, grid
/// and vertical position.
#[derive(Debug, Clone, PartialEq)]
pub struct RollView {
    /// Selected notes, as indices into the clip's pattern.
    pub selected: Vec<usize>,
    /// Editing tool.
    pub tool: Tool,
    /// Grid.
    pub snap: Option<Ticks>,
    /// Lowest visible pitch; `None` fits the clip's notes.
    pub lo: Option<u8>,
    /// A box selection being dragged.
    pub rubber: Option<Rect>,
    /// Row height (vertical zoom), in px.
    pub row_h: f64,
    /// Horizontal zoom in px per beat; `None` fits the clip.
    pub zoom: Option<f64>,
    /// Clip-relative tick at the left edge when zoomed in.
    pub x0: Ticks,
    /// Show only the key's rows.
    pub fold: bool,
    /// Drawn and moved notes stay in the key.
    pub in_key: bool,
    /// The key chooser is open.
    pub key_menu: bool,
    /// What the lane under the notes edits.
    pub lane: RollLane,
    /// What the inspector beside the roll shows.
    pub inspector: Inspector,
    /// Randomize's amounts and next seed.
    pub random: Randomize,
    /// Which way the randomize page works.
    pub random_mode: RandomMode,
    /// Quantize's settings.
    pub quant: Quantize,
    /// What the CC lane edits.
    pub cc: Option<ParamTarget>,
    /// The CC lane picker is open.
    pub cc_menu: bool,
    /// How far the bend lane reaches, in semitones (wider if a note needs it).
    pub bend: f32,
}

/// What the inspector beside the piano roll shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Inspector {
    /// The clip's notes at a glance.
    #[default]
    Notes,
    /// Quantize: grid, strength, swing, humanize.
    Quantize,
    /// Randomize: an amount per value and the roll button.
    Random,
}

impl Inspector {
    /// Every page, in tab order.
    pub const ALL: [Inspector; 3] = [Inspector::Notes, Inspector::Quantize, Inspector::Random];

    /// Its tab label.
    pub fn label(self) -> &'static str {
        match self {
            Inspector::Notes => "notes",
            Inspector::Quantize => "quantize",
            Inspector::Random => "randomize",
        }
    }
}

/// What the lane under the piano roll's notes edits: a per-note value
/// (velocity, pan, gain, each with the range it is rolled in every play),
/// or one of the clip's envelopes (which play when the clip is launched).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RollLane {
    /// Note velocities.
    #[default]
    Velocity,
    /// Note pan.
    Pan,
    /// Note gain.
    Gain,
    /// Each note's pitch bend while it sounds.
    Bend,
    /// Each note's pressure while it sounds.
    Pressure,
    /// Each note's slide while it sounds.
    Slide,
    /// The clip's gain envelope.
    EnvGain,
    /// The clip's pan envelope.
    EnvPan,
    /// A CC lane: the clip's lane for the macro or module parameter in
    /// [`RollView::cc`].
    Cc,
}

impl RollLane {
    /// Every lane, in chooser order.
    pub const ALL: [RollLane; 9] = [
        RollLane::Velocity,
        RollLane::Pan,
        RollLane::Gain,
        RollLane::Bend,
        RollLane::Pressure,
        RollLane::Slide,
        RollLane::EnvGain,
        RollLane::EnvPan,
        RollLane::Cc,
    ];

    /// Its label in the chooser (envelope lanes also get an envelope icon).
    pub fn label(self) -> &'static str {
        match self {
            RollLane::Velocity => "vel",
            RollLane::Pan | RollLane::EnvPan => "pan",
            RollLane::Gain | RollLane::EnvGain => "gain",
            RollLane::Bend => "bend",
            RollLane::Pressure => "press",
            RollLane::Slide => "slide",
            RollLane::Cc => "cc",
        }
    }

    /// For a lane of note curves, what they move.
    pub fn dim(self) -> Option<Dim> {
        match self {
            RollLane::Bend => Some(Dim::Bend),
            RollLane::Pressure => Some(Dim::Pressure),
            RollLane::Slide => Some(Dim::Slide),
            _ => None,
        }
    }

    /// The envelope target on `track`, for an envelope lane.
    pub fn target(self, track: TrackId) -> Option<ParamTarget> {
        match self {
            RollLane::EnvGain => Some(ParamTarget::Gain(track)),
            RollLane::EnvPan => Some(ParamTarget::Pan(track)),
            _ => None,
        }
    }

    /// For a note lane, the per-note value it edits.
    pub fn note_value(self) -> Option<NoteValue> {
        match self {
            RollLane::Velocity => Some(NoteValue::Velocity),
            RollLane::Pan => Some(NoteValue::Pan),
            RollLane::Gain => Some(NoteValue::Gain),
            _ => None,
        }
    }
}

impl Default for RollView {
    fn default() -> Self {
        RollView {
            selected: Vec::new(),
            tool: Tool::Draw,
            snap: Some(Ticks(PPQ / 4)),
            lo: None,
            rubber: None,
            row_h: ROW_H,
            zoom: None,
            x0: Ticks::ZERO,
            fold: false,
            in_key: false,
            key_menu: false,
            lane: RollLane::Velocity,
            inspector: Inspector::Notes,
            random: Randomize::default(),
            random_mode: RandomMode::EveryPlay,
            quant: Quantize::default(),
            cc: None,
            cc_menu: false,
            bend: 12.0,
        }
    }
}

/// What is under a point in the clip panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RollHit {
    /// A note; `edge` is its right edge (resize).
    Note {
        /// Index into the pattern.
        index: usize,
        /// On the resize edge.
        edge: bool,
    },
    /// Empty grid at a tick and pitch.
    Grid {
        /// Clip-relative tick.
        tick: Ticks,
        /// Pitch.
        pitch: u8,
    },
    /// The velocity lane: the note whose stem is nearest (if any is close), and the value at the point.
    Velocity {
        /// Nearest note.
        index: Option<usize>,
        /// Velocity at the point.
        value: f32,
    },
    /// A key on the keyboard.
    Key(u8),
    /// A tool button.
    Tool(Tool),
    /// The grid (snap) button.
    Snap,
    /// Quantize with the quantize page's settings (the toolbar button,
    /// the page's button).
    Quantise,
    /// A lane in the chooser left of the lane under the notes.
    Lane(RollLane),
    /// The envelope lane: the point under the pointer (if any is close),
    /// the clip-relative tick and the height (0–1) at the point.
    Envelope {
        /// The point under the pointer.
        index: Option<usize>,
        /// Clip-relative tick.
        tick: Ticks,
        /// Height in the lane, 0 (bottom) to 1 (top).
        pos: f64,
    },
    /// A lane of note curves: the note sounding there (if any), the point
    /// under the pointer, the clip-relative tick and the height (0–1).
    Curve {
        /// The note.
        note: Option<usize>,
        /// The point of its curve under the pointer.
        index: Option<usize>,
        /// Clip-relative tick.
        tick: Ticks,
        /// Height in the lane.
        pos: f64,
    },
    /// The bend lane's range label: show more or less.
    BendRange,
    /// The key button: open or close the key chooser.
    KeyButton,
    /// A root in the key chooser (0–11).
    Root(u8),
    /// A scale in the key chooser.
    Scale(u8),
    /// The fold button.
    Fold,
    /// The "in key" button.
    InKey,
    /// Zoom out, or in.
    Zoom(bool),
    /// Fit the clip in view.
    ZoomFit,
    /// Make the clip a step longer (true) or shorter.
    Length(bool),
    /// Roll the dice: randomize the selection (or every note) by the
    /// panel's amounts.
    Dice,
    /// An inspector tab.
    Inspector(Inspector),
    /// A randomize amount slider, and the amount at the point.
    Amount {
        /// The value the slider scatters.
        param: Param,
        /// Amount at the point, 0–1.
        value: f32,
    },
    /// An every-play slider, and its position at the point.
    Range {
        /// The note value whose range (or chance) it sets.
        value: NoteValue,
        /// Slider position at the point, 0–1.
        amount: f32,
    },
    /// A randomize mode chip.
    RandomMode(RandomMode),
    /// The CC lane's row in the lane chooser: pick what it edits.
    CcMenu,
    /// An entry of the CC lane picker (index into its entries).
    CcPick(usize),
    /// A quantize grid chip (index into the grids).
    QuantGrid(usize),
    /// A quantize slider, and its value at the point.
    QuantSlider {
        /// Which slider.
        which: QuantSlider,
        /// Value at the point, 0–1.
        value: f32,
    },
    /// The quantize page's "starts" (true) or "ends" (false) chip.
    QuantEdge(bool),
    /// Nothing editable.
    Nothing,
}

/// A lane of note curves.
#[derive(Debug, Clone)]
pub struct CurveLane {
    /// What they move.
    pub dim: Dim,
    /// How far a bend reaches in the lane, in semitones.
    pub bend: f32,
    /// The range label (bend only).
    pub range: Option<Rect>,
    /// The selected notes.
    pub selected: Vec<usize>,
    /// Each note's points on screen, by index into its curve.
    pub points: Vec<Vec<(usize, Point)>>,
}

/// The clip panel's geometry for one clip.
#[derive(Debug, Clone)]
pub struct RollGeom {
    /// The clip.
    pub clip: ClipId,
    /// The source module whose pattern is shown.
    pub module: Option<ModuleId>,
    /// The roll.
    pub layout: RollLayout,
    /// Roll, keyboard and velocity lane together.
    pub area: Rect,
    /// Tool buttons.
    pub tools: [(Tool, Rect); 2],
    /// The grid button.
    pub snap: Rect,
    /// The quantise button.
    pub quantise: Rect,
    /// The key button.
    pub key: Rect,
    /// The fold button.
    pub fold: Rect,
    /// The "in key" button.
    pub in_key: Rect,
    /// Zoom out, zoom in, fit.
    pub zoom: [Rect; 3],
    /// The key chooser, when open: its panel, its roots and its scales.
    pub key_menu: Option<KeyMenu>,
    /// The lane chooser, left of the lane under the notes.
    pub lanes: [(RollLane, Rect); 9],
    /// The note curves the lane edits.
    pub curves: Option<CurveLane>,
    /// The CC lane picker, when open.
    pub cc_menu: Option<CcMenu>,
    /// The envelope the lane edits, with its points on screen.
    pub envelope: Option<(ParamTarget, Vec<Point>)>,
    /// The toolbar's dice button (randomize).
    pub dice: Rect,
    /// The inspector's tabs.
    pub ins_tabs: [(Inspector, Rect); 3],
    /// The quantize page, when the inspector shows it.
    pub quant: Option<QuantPanel>,
    /// The randomize page, when the inspector shows it.
    pub random: Option<RandomPanel>,
    /// The notes page's clip length buttons (shorter, longer), when the
    /// inspector shows it.
    pub length: Option<(Rect, Rect)>,
}

/// The clip length buttons (shorter, longer) on the length row of the
/// inspector's notes page at `ins`.
pub fn length_buttons(ins: Rect) -> (Rect, Rect) {
    let y = ins.y0 + 44.0 + 2.0 * 26.0;
    let x1 = ins.x1 - 10.0;
    (Rect::new(x1 - 40.0, y - 9.0, x1 - 22.0, y + 9.0), Rect::new(x1 - 18.0, y - 9.0, x1, y + 9.0))
}

/// A clip length a step shorter or longer: a bar at a time, a beat at a
/// time below a bar, never under a beat.
pub fn stepped_length(len: Ticks, longer: bool) -> Ticks {
    let (beat, bar) = (PPQ, PPQ * 4);
    let l = len.0.max(beat);
    let n = if longer {
        let step = if l >= bar { bar } else { beat };
        (l / step + 1) * step
    } else {
        let step = if l > bar { bar } else { beat };
        ((l - 1) / step * step).max(beat)
    };
    Ticks(n)
}

/// A row of the randomize page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RandomRow {
    /// Every play: a note value's range (chance's own value).
    Play(NoteValue),
    /// Now: how far a value is scattered.
    Now(Param),
}

/// The randomize page of the inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct RandomPanel {
    /// The mode chips.
    pub modes: [(RandomMode, Rect); 2],
    /// A row per value: the row, and the slider inside it.
    pub rows: Vec<(RandomRow, Rect, Rect)>,
    /// The randomize button (now mode only).
    pub apply: Option<Rect>,
}

impl RandomPanel {
    fn new(ins: Rect, mode: RandomMode) -> RandomPanel {
        let cy = ins.y0 + 44.0;
        let modes = [
            (RandomMode::EveryPlay, Rect::new(ins.x0 + 8.0, cy - 10.0, ins.x0 + 104.0, cy + 10.0)),
            (RandomMode::Now, Rect::new(ins.x0 + 108.0, cy - 10.0, ins.x0 + 160.0, cy + 10.0)),
        ];
        let kinds: Vec<RandomRow> = match mode {
            RandomMode::EveryPlay => NoteValue::ROWS.iter().map(|v| RandomRow::Play(*v)).collect(),
            RandomMode::Now => Param::ALL.iter().map(|p| RandomRow::Now(*p)).collect(),
        };
        let (pitch, h) = (22.0, 19.0);
        let y0 = ins.y0 + 76.0;
        let rows: Vec<(RandomRow, Rect, Rect)> = kinds
            .into_iter()
            .enumerate()
            .map(|(i, k)| {
                let y = y0 + i as f64 * pitch;
                let row = Rect::new(ins.x0 + 8.0, y, ins.x1 - 8.0, y + h);
                (k, row, Rect::new(row.x0 + 74.0, y, row.x1 - 62.0, y + h))
            })
            .collect();
        let y = y0 + rows.len() as f64 * pitch + 3.0;
        let apply = (mode == RandomMode::Now).then(|| Rect::new(ins.x0 + 8.0, y, ins.x1 - 8.0, y + 24.0));
        RandomPanel { modes, rows, apply }
    }

    /// The amount at screen x on a slider.
    pub fn amount_at(slider: Rect, x: f64) -> f32 {
        (((x - slider.x0) / slider.width().max(1.0)) as f32).clamp(0.0, 1.0)
    }
}

/// The inspector's tabs, at the top of the inspector at `ins`.
fn inspector_tabs(ins: Rect) -> [(Inspector, Rect); 3] {
    let y = ins.y0 + 18.0;
    [
        (Inspector::Notes, Rect::new(ins.x0 + 6.0, y - 11.0, ins.x0 + 62.0, y + 11.0)),
        (Inspector::Quantize, Rect::new(ins.x0 + 66.0, y - 11.0, ins.x0 + 146.0, y + 11.0)),
        (Inspector::Random, Rect::new(ins.x0 + 150.0, y - 11.0, ins.x0 + 238.0, y + 11.0)),
    ]
}

/// A slider on the quantize page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantSlider {
    /// How far notes move to the grid.
    Strength,
    /// How late the off-beats fall.
    Swing,
    /// How much timing and velocity loosen after.
    Humanize,
}

impl QuantSlider {
    /// The sliders, in order.
    pub const ALL: [QuantSlider; 3] = [QuantSlider::Strength, QuantSlider::Swing, QuantSlider::Humanize];

    /// Its label.
    pub fn label(self) -> &'static str {
        match self {
            QuantSlider::Strength => "strength",
            QuantSlider::Swing => "swing",
            QuantSlider::Humanize => "humanize",
        }
    }

    /// Its value in `q`.
    pub fn get(self, q: &Quantize) -> f32 {
        match self {
            QuantSlider::Strength => q.strength,
            QuantSlider::Swing => q.swing,
            QuantSlider::Humanize => q.humanize,
        }
    }

    /// Sets its value in `q`.
    pub fn set(self, q: &mut Quantize, v: f32) {
        let v = v.clamp(0.0, 1.0);
        match self {
            QuantSlider::Strength => q.strength = v,
            QuantSlider::Swing => q.swing = v,
            QuantSlider::Humanize => q.humanize = v,
        }
    }
}

/// The quantize page of the inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct QuantPanel {
    /// A chip per grid, in [`crate::quantize::GRIDS`] order.
    pub grids: Vec<Rect>,
    /// The sliders: the row and the slider inside it.
    pub sliders: [(QuantSlider, Rect, Rect); 3],
    /// The "starts" and "ends" chips.
    pub starts: Rect,
    /// See `starts`.
    pub ends: Rect,
    /// The quantize button.
    pub apply: Rect,
}

impl QuantPanel {
    fn new(ins: Rect) -> QuantPanel {
        let n = crate::quantize::GRIDS.len() as f64;
        let (x0, x1) = (ins.x0 + 8.0, ins.x1 - 8.0);
        let w = (x1 - x0 - (n - 1.0) * 4.0) / n;
        let cy = ins.y0 + 46.0;
        let grids = (0..crate::quantize::GRIDS.len())
            .map(|i| {
                let x = x0 + i as f64 * (w + 4.0);
                Rect::new(x, cy - 10.0, x + w, cy + 10.0)
            })
            .collect();
        let y0 = ins.y0 + 66.0;
        let sliders = QuantSlider::ALL.map(|k| {
            let i = QuantSlider::ALL.iter().position(|x| *x == k).unwrap() as f64;
            let y = y0 + i * 22.0;
            let row = Rect::new(x0, y, x1, y + 19.0);
            (k, row, Rect::new(row.x0 + 74.0, y, row.x1 - 46.0, y + 19.0))
        });
        let y = y0 + 3.0 * 22.0 + 2.0;
        let half = (x1 - x0 - 4.0) / 2.0;
        let starts = Rect::new(x0, y, x0 + half, y + 20.0);
        let ends = Rect::new(x0 + half + 4.0, y, x1, y + 20.0);
        let apply = Rect::new(x0, y + 26.0, x1, y + 50.0);
        QuantPanel { grids, sliders, starts, ends, apply }
    }
}

/// The key chooser under the key button.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyMenu {
    /// The whole panel.
    pub rect: Rect,
    /// A chip per root, c to b.
    pub roots: Vec<Rect>,
    /// A chip per scale, in `sat_dsp::scale::NAMES` order.
    pub scales: Vec<Rect>,
}

impl KeyMenu {
    fn new(below: Rect) -> KeyMenu {
        let (cw, ch, gap) = (30.0, 22.0, 4.0);
        let x0 = below.x0;
        let y0 = below.y1 + 6.0;
        let roots: Vec<Rect> = (0..12)
            .map(|i| {
                let x = x0 + 10.0 + i as f64 * (cw + gap);
                Rect::new(x, y0 + 10.0, x + cw, y0 + 10.0 + ch)
            })
            .collect();
        let sw = (12.0 * (cw + gap) - gap - 3.0 * gap) / 4.0;
        let scales: Vec<Rect> = (0..sat_dsp::scale::NAMES.len())
            .map(|i| {
                let (col, row) = ((i % 4) as f64, (i / 4) as f64);
                let x = x0 + 10.0 + col * (sw + gap);
                let y = y0 + 10.0 + ch + 10.0 + row * (ch + gap);
                Rect::new(x, y, x + sw, y + ch)
            })
            .collect();
        let bottom = scales.last().map_or(y0 + 60.0, |r| r.y1) + 10.0;
        let rect = Rect::new(x0, y0, x0 + 20.0 + 12.0 * (cw + gap) - gap, bottom);
        KeyMenu { rect, roots, scales }
    }
}

/// The notes the clip panel edits for `clip`: the pattern of the source tab
/// `pick` when it is one of the clip's, else of the module that feeds it (or
/// of the head of the note-processor chain that does).
pub fn clip_notes(doc: &Document, clip: ClipId, pick: Option<ModuleId>) -> (Option<ModuleId>, Vec<Note>) {
    let module = panel::panel_source(doc, clip, pick);
    let notes =
        module.and_then(|m| doc.pattern(m, clip)).map(|pt| pt.notes.iter().copied().collect()).unwrap_or_default();
    (module, notes)
}

/// The samplers and 808s that play the notes `source` sends on `track`:
/// name, the pitches each plays, and a colour index. Empty when the track
/// has none, or one playing every note (nothing to tell apart).
pub fn players(doc: &Document, track: sat_doc::TrackId, source: ModuleId) -> Vec<(String, u128, u8)> {
    let Some(ig) = doc.tracks.get(&track).and_then(|t| t.instrument_zone) else { return Vec::new() };
    let mut natives: Vec<&sat_doc::Module> =
        doc.modules_on(ig).filter(|m| sat_modules::instrument::ranged(&m.kind)).collect();
    natives.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
    let v: Vec<(String, u128, u8)> = natives
        .iter()
        .enumerate()
        .map(|(i, m)| (m.name.clone(), sat_modules::instrument::plays_from(doc, m, source), i as u8))
        .collect();
    if v.len() == 1 && v[0].1 == u128::MAX { Vec::new() } else { v }
}

/// Lays out the clip panel at `r` for the selected clip.
pub fn geometry(
    doc: &Document,
    clip: Option<ClipId>,
    pick: Option<ModuleId>,
    r: Rect,
    view: &RollView,
) -> Option<RollGeom> {
    let clip = doc.clips.get(&clip?)?;
    let (module, notes) = clip_notes(doc, clip.id, pick);
    let tools_y0 = r.y0 + TABS_H;
    let ty = tools_y0 + TOOLS_H / 2.0;
    let tg = Rect::new(r.x0 + 12.0, ty - 11.0, r.x0 + 140.0, ty + 11.0);
    let tool_rect = |i: f64| Rect::new(tg.x0 + 2.0 + i * 32.0, tg.y0 + 2.0, tg.x0 + 30.0 + i * 32.0, tg.y1 - 2.0);
    let roll_right = r.x1 - INSPECTOR_W;
    let area = Rect::new(r.x0, tools_y0 + TOOLS_H, roll_right, r.y1);
    let layout = RollLayout::with(area, clip, &notes, view.lo, view.row_h, view.zoom, view.x0, doc.key, view.fold);
    let key = Rect::new(tg.x1 + 12.0, ty - 11.0, tg.x1 + 124.0, ty + 11.0);
    let fold = Rect::new(key.x1 + 4.0, key.y0, key.x1 + 52.0, key.y1);
    let in_key = Rect::new(fold.x1 + 4.0, key.y0, fold.x1 + 64.0, key.y1);
    let dice = Rect::new(in_key.x1 + 8.0, key.y0, in_key.x1 + 34.0, key.y1);
    let ins = Rect::new(roll_right, tools_y0, r.x1, r.y1);
    let zx = roll_right - 300.0 - 12.0;
    let zoom = [
        Rect::new(zx - 104.0, ty - 11.0, zx - 80.0, ty + 11.0),
        Rect::new(zx - 78.0, ty - 11.0, zx - 54.0, ty + 11.0),
        Rect::new(zx - 52.0, ty - 11.0, zx, ty + 11.0),
    ];
    let lanes = lane_chooser(&layout, area);
    let lane_target = match view.lane {
        RollLane::Cc => view.cc.clone(),
        l => l.target(clip.track),
    };
    let envelope = lane_target.map(|t| {
        let pts = clip.envelopes.get(&t).map_or_else(Vec::new, |ps| {
            ps.iter()
                .map(|b| Point::new(layout.x_of(b.tick), env_y(&layout, crate::automation::pos_of(doc, &t, b.value))))
                .collect()
        });
        (t, pts)
    });
    let curves = view.lane.dim().map(|dim| {
        let bend = crate::note_curves::bend_range(doc, &notes, view.bend);
        let v = layout.vel;
        CurveLane {
            dim,
            bend,
            range: (dim == Dim::Bend).then(|| Rect::new(v.x1 - 62.0, v.y0 + 3.0, v.x1 - 6.0, v.y0 + 19.0)),
            selected: view.selected.clone(),
            points: notes.iter().map(|n| crate::note_curves::on_screen(doc, &layout, n, dim, bend)).collect(),
        }
    });
    Some(RollGeom {
        clip: clip.id,
        module,
        layout,
        area,
        tools: [(Tool::Draw, tool_rect(0.0)), (Tool::Select, tool_rect(1.0))],
        snap: Rect::new(roll_right - 300.0, ty - 11.0, roll_right - 196.0, ty + 11.0),
        quantise: Rect::new(roll_right - 96.0, ty - 11.0, roll_right - 12.0, ty + 11.0),
        key,
        fold,
        in_key,
        zoom,
        key_menu: view.key_menu.then(|| KeyMenu::new(key)),
        lanes,
        curves,
        envelope,
        dice,
        ins_tabs: inspector_tabs(ins),
        random: (view.inspector == Inspector::Random).then(|| RandomPanel::new(ins, view.random_mode)),
        quant: (view.inspector == Inspector::Quantize).then(|| QuantPanel::new(ins)),
        length: (view.inspector == Inspector::Notes).then(|| length_buttons(ins)),
        cc_menu: view
            .cc_menu
            .then(|| CcMenu::new(doc, clip.track, Rect::new(r.x0, tools_y0 + TOOLS_H, roll_right, r.y1))),
    })
}

/// The lane chooser's buttons, stacked in the keyboard column beside the
/// lane under the notes.
fn lane_chooser(l: &RollLayout, area: Rect) -> [(RollLane, Rect); 9] {
    let h = (l.vel.height() - 6.0) / RollLane::ALL.len() as f64;
    RollLane::ALL.map(|k| {
        let i = RollLane::ALL.iter().position(|x| *x == k).unwrap() as f64;
        let y = l.vel.y0 + 3.0 + i * h;
        (k, Rect::new(area.x0 + 6.0, y + 1.0, l.vel.x0 - 6.0, y + h - 1.0))
    })
}

/// Screen y of height `pos` (0–1) in the envelope lane.
pub fn env_y(l: &RollLayout, pos: f64) -> f64 {
    crate::automation::y_of(l.vel, pos)
}

/// Height (0–1) at screen y in the envelope lane.
pub fn env_pos(l: &RollLayout, y: f64) -> f64 {
    crate::automation::pos_at(l.vel, y)
}

/// One entry of the CC lane picker: a heading (a grid or module name) or a
/// macro or module parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct CcEntry {
    /// The parameter, or `None` for a heading.
    pub target: Option<ParamTarget>,
    /// What it shows.
    pub label: String,
    /// Where it is.
    pub rect: Rect,
}

/// The CC lane picker: the track's assigned macros and the parameters of
/// its instrument and fx modules, in columns over the roll.
#[derive(Debug, Clone, PartialEq)]
pub struct CcMenu {
    /// The whole panel.
    pub rect: Rect,
    /// Its entries.
    pub entries: Vec<CcEntry>,
}

/// The heading [`cc_targets`] lists a track's sends under.
pub const SENDS: &str = "sends";

/// The macros and module parameters a clip on `track` can carry a CC lane
/// for, as (target or heading, label), in picker order.
pub fn cc_targets(doc: &Document, track: TrackId) -> Vec<(Option<ParamTarget>, String)> {
    let Some(tr) = doc.tracks.get(&track) else { return Vec::new() };
    let grids: Vec<ZoneId> = tr.instrument_zone.into_iter().chain(tr.fx_zones.iter().copied()).collect();
    let mut out = Vec::new();
    let macros: Vec<(ParamTarget, String)> = grids
        .iter()
        .filter_map(|g| doc.zones.get(g))
        .flat_map(|g| g.slots.iter().map(move |(i, s)| (ParamTarget::Macro { zone: g.id, index: *i }, s.name.clone())))
        .collect();
    if !tr.sends.is_empty() {
        out.push((None, SENDS.to_string()));
        out.extend(tr.sends.iter().map(|s| {
            let x = ParamTarget::SendLevel { track, target: s.target };
            (Some(x), crate::automation::send_name(doc, s.target))
        }));
    }
    if !macros.is_empty() {
        out.push((None, "macros".to_string()));
        out.extend(macros.into_iter().map(|(t, n)| (Some(t), n)));
    }
    for g in &grids {
        for m in doc.modules_on(*g) {
            let specs = sat_modules::params_of(&m.kind);
            if specs.is_empty() {
                continue;
            }
            out.push((None, m.name.clone()));
            out.extend(
                specs
                    .iter()
                    .map(|s| (Some(ParamTarget::Module { module: m.id, param: s.key.into() }), s.label.to_string())),
            );
        }
    }
    out
}

/// What a CC lane is called: "macro name" or "module · param".
pub fn cc_name(doc: &Document, target: &ParamTarget) -> String {
    match target {
        ParamTarget::Macro { zone: grid, index } => doc
            .zones
            .get(grid)
            .and_then(|g| g.slots.get(index))
            .map_or_else(|| format!("macro {}", index + 1), |s| s.name.clone()),
        ParamTarget::Module { module, param } => doc.modules.get(module).map_or_else(String::new, |m| {
            let label = sat_modules::spec(&m.kind, param).map_or(param.as_str(), |s| s.label);
            format!("{} · {label}", m.name)
        }),
        ParamTarget::SendLevel { target, .. } => crate::automation::send_name(doc, *target),
        t => crate::automation::target_name(t).to_string(),
    }
}

impl CcMenu {
    /// Lays the picker out over `area` (the roll), in columns of entries.
    fn new(doc: &Document, track: TrackId, area: Rect) -> CcMenu {
        let rect = area.inset(-6.0);
        let (row, col_w) = (17.0, 132.0);
        let rows = (((rect.height() - 34.0) / row).floor() as usize).max(1);
        let entries = cc_targets(doc, track)
            .into_iter()
            .enumerate()
            .filter_map(|(i, (target, label))| {
                let (c, r) = ((i / rows) as f64, (i % rows) as f64);
                let x = rect.x0 + 10.0 + c * (col_w + 6.0);
                if x + col_w > rect.x1 {
                    return None;
                }
                let y = rect.y0 + 26.0 + r * row;
                Some(CcEntry { target, label, rect: Rect::new(x, y, x + col_w, y + row - 2.0) })
            })
            .collect();
        CcMenu { rect, entries }
    }
}

impl RollGeom {
    /// What is under `pt`, given the clip's `notes`.
    pub fn hit(&self, notes: &[Note], pt: Point) -> RollHit {
        if let Some(m) = &self.cc_menu {
            if let Some(i) = m.entries.iter().position(|e| e.target.is_some() && e.rect.contains(pt)) {
                return RollHit::CcPick(i);
            }
            if m.rect.contains(pt) {
                return RollHit::Nothing;
            }
        }
        if let Some(m) = &self.key_menu {
            if let Some(i) = m.roots.iter().position(|r| r.contains(pt)) {
                return RollHit::Root(i as u8);
            }
            if let Some(i) = m.scales.iter().position(|r| r.contains(pt)) {
                return RollHit::Scale(i as u8);
            }
            if m.rect.contains(pt) {
                return RollHit::Nothing;
            }
        }
        if self.key.contains(pt) {
            return RollHit::KeyButton;
        }
        if self.fold.contains(pt) {
            return RollHit::Fold;
        }
        if self.in_key.contains(pt) {
            return RollHit::InKey;
        }
        if self.dice.contains(pt) {
            return RollHit::Dice;
        }
        if let Some((k, _)) = self.ins_tabs.iter().find(|(_, r)| r.contains(pt)) {
            return RollHit::Inspector(*k);
        }
        if let Some((shorter, longer)) = self.length {
            if shorter.contains(pt) {
                return RollHit::Length(false);
            }
            if longer.contains(pt) {
                return RollHit::Length(true);
            }
        }
        if let Some(qp) = &self.quant {
            if qp.apply.contains(pt) {
                return RollHit::Quantise;
            }
            if let Some(i) = qp.grids.iter().position(|r| r.contains(pt)) {
                return RollHit::QuantGrid(i);
            }
            if qp.starts.contains(pt) {
                return RollHit::QuantEdge(true);
            }
            if qp.ends.contains(pt) {
                return RollHit::QuantEdge(false);
            }
            if let Some((k, _, s)) = qp.sliders.iter().find(|(_, r, _)| r.contains(pt)) {
                return RollHit::QuantSlider { which: *k, value: RandomPanel::amount_at(*s, pt.x) };
            }
        }
        if let Some(rp) = &self.random {
            if rp.apply.is_some_and(|r| r.contains(pt)) {
                return RollHit::Dice;
            }
            if let Some((m, _)) = rp.modes.iter().find(|(_, r)| r.contains(pt)) {
                return RollHit::RandomMode(*m);
            }
            if let Some((k, _, s)) = rp.rows.iter().find(|(_, r, _)| r.contains(pt)) {
                let a = RandomPanel::amount_at(*s, pt.x);
                return match k {
                    RandomRow::Now(p) => RollHit::Amount { param: *p, value: a },
                    RandomRow::Play(v) => RollHit::Range { value: *v, amount: a },
                };
            }
        }
        if let Some((k, _)) = self.lanes.iter().find(|(_, r)| r.contains(pt)) {
            return if *k == RollLane::Cc { RollHit::CcMenu } else { RollHit::Lane(*k) };
        }
        if let Some(i) = self.zoom.iter().position(|r| r.contains(pt)) {
            return match i {
                0 => RollHit::Zoom(false),
                1 => RollHit::Zoom(true),
                _ => RollHit::ZoomFit,
            };
        }
        if let Some((t, _)) = self.tools.iter().find(|(_, r)| r.contains(pt)) {
            return RollHit::Tool(*t);
        }
        if self.snap.contains(pt) {
            return RollHit::Snap;
        }
        if self.quantise.contains(pt) {
            return RollHit::Quantise;
        }
        let l = &self.layout;
        if l.grid.contains(pt) {
            // topmost (last drawn) note wins
            if let Some(i) = (0..notes.len()).rev().find(|&i| l.note_rect(&notes[i]).inflate(0.0, 0.5).contains(pt)) {
                let nr = l.note_rect(&notes[i]);
                let grip = (nr.width() * 0.3).clamp(2.0, 6.0);
                return RollHit::Note { index: i, edge: pt.x >= nr.x1 - grip };
            }
            return RollHit::Grid { tick: l.tick_at(pt.x), pitch: l.pitch_at(pt.y) };
        }
        if let (true, Some((_, pts))) = (l.vel.contains(pt), &self.envelope) {
            let index = pts
                .iter()
                .enumerate()
                .map(|(i, q)| (i, q.distance(pt)))
                .filter(|(_, d)| *d <= 6.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
            return RollHit::Envelope { index, tick: l.tick_at(pt.x), pos: env_pos(l, pt.y) };
        }
        if let (true, Some(cl)) = (l.vel.contains(pt), &self.curves) {
            if cl.range.is_some_and(|r| r.contains(pt)) {
                return RollHit::BendRange;
            }
            let (tick, pos) = (l.tick_at(pt.x), env_pos(l, pt.y));
            // the nearest point, of a selected note first
            let near = cl
                .points
                .iter()
                .enumerate()
                .flat_map(|(n, ps)| ps.iter().map(move |(i, q)| (n, *i, q.distance(pt))))
                .filter(|(.., d)| *d <= 6.0)
                .min_by(|a, b| {
                    let far = |x: &(usize, usize, f64)| !cl.selected.contains(&x.0);
                    far(a).cmp(&far(b)).then(a.2.total_cmp(&b.2))
                });
            return match near {
                Some((n, i, _)) => RollHit::Curve { note: Some(n), index: Some(i), tick, pos },
                None => {
                    let note = crate::note_curves::note_at(notes, &cl.selected, tick);
                    RollHit::Curve { note, index: None, tick, pos }
                }
            };
        }
        if l.vel.contains(pt) {
            let near = notes
                .iter()
                .enumerate()
                .map(|(i, n)| (i, (l.x_of(n.start) + 1.0 - pt.x).abs()))
                .filter(|(_, d)| *d <= 5.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
            return RollHit::Velocity { index: near, value: l.vel_at(pt.y) };
        }
        if l.keys.contains(pt) {
            return RollHit::Key(l.pitch_at(pt.y));
        }
        RollHit::Nothing
    }
}

/// Draws a clip envelope in the lane under the notes: the track's own
/// value as a dim line, then the curve through the points (held flat
/// before the first and after the last).
#[allow(clippy::too_many_arguments)]
fn draw_envelope(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    rl: &RollLayout,
    target: &ParamTarget,
    pts: &[Point],
    curves: &[Curve],
    col: Rgba,
) {
    let c = &th.c;
    let r = rl.vel;
    if let Some(base) = doc.base_value(target) {
        let y = env_y(rl, crate::automation::pos_of(doc, target, base));
        p.hline(r.x0, r.x1, y, c.text_secondary.alpha(0.35));
    }
    if pts.is_empty() {
        let hint = match target {
            ParamTarget::Pan(_) => "click to add pan points that play when the clip is launched".to_string(),
            ParamTarget::Gain(_) => "click to add gain points that play when the clip is launched".to_string(),
            t => format!("click to add {} points that play with the clip", cc_name(doc, t)),
        };
        p.text(r.x0 + 10.0, r.center().y, &hint, &TextStyle::mono(10.0, c.text_secondary), Align::Left);
        return;
    }
    p.clip(r, |p| {
        // held segments step, the rest run straight
        let mut line = vec![Point::new(r.x0, pts[0].y), pts[0]];
        for (i, w) in pts.windows(2).enumerate() {
            if curves.get(i) == Some(&Curve::Hold) {
                line.push(Point::new(w[1].x, w[0].y));
            }
            line.push(w[1]);
        }
        line.push(Point::new(r.x1, pts[pts.len() - 1].y));
        p.polyline(&line, 1.5, col);
        for q in pts {
            p.circle(*q, 3.0, col);
            p.circle(*q, 1.5, Rgba::hex(0x0e0e0e));
        }
    });
}

/// Draws the notes' curves in the lane under them, each across its note;
/// the selected notes' stand out.
fn draw_curves(p: &mut Painter<'_>, th: &Theme, doc: &Document, rl: &RollLayout, cl: &CurveLane, notes: &[Note]) {
    use crate::note_curves as nc;
    let c = &th.c;
    let r = rl.vel;
    let y = |v: f32| env_y(rl, nc::pos_of(cl.dim, v, cl.bend));
    if cl.dim == Dim::Bend {
        p.hline(r.x0, r.x1, y(0.0), c.text_secondary.alpha(0.35));
    }
    let any = cl.points.iter().any(|v| !v.is_empty());
    p.clip(r, |p| {
        let order = |sel: bool| (0..notes.len()).filter(move |i| cl.selected.contains(i) == sel);
        for i in order(false).chain(order(true)) {
            let n = &notes[i];
            let (x0, x1) = (rl.x_of(n.start), rl.x_of(n.start + n.len));
            if x1 < r.x0 || x0 > r.x1 {
                continue;
            }
            let sel = cl.selected.contains(&i);
            // the note's own stretch of the lane
            let bg = Rect::new(x0 + 0.5, r.y0 + 1.0, (x1 - 0.5).max(x0 + 1.0), r.y1);
            p.rect(bg, if sel { c.accent_primary.alpha(0.10) } else { Rgba::new(255, 255, 255, 5) });
            let col =
                if sel { c.text_max } else { c.accent_warning.alpha(if cl.selected.is_empty() { 1.0 } else { 0.5 }) };
            let line = nc::line(doc, rl, n, cl.dim, y);
            if line.len() > 1 {
                p.polyline(&line, 1.5, col);
            }
            for (_, q) in &cl.points[i] {
                p.circle(*q, 3.0, col);
                p.circle(*q, 1.5, Rgba::hex(0x0e0e0e));
            }
        }
    });
    let hint = match (any, cl.dim) {
        (true, _) => "drag points · double-click removes · alt: off the grid",
        (false, Dim::Bend) => "click under a note to bend it while it sounds",
        (false, Dim::Pressure) => "click under a note to draw its pressure (note in's pressure out)",
        (false, Dim::Slide) => "click under a note to draw its slide (note in's slide out)",
    };
    let right = cl.range.map_or(r.x1 - 8.0, |q| q.x0 - 8.0);
    p.text(right, r.y0 + 11.0, hint, &TextStyle::mono(9.5, c.text_secondary.alpha(0.7)), Align::Right);
    if let Some(q) = cl.range {
        button(p, th, q, &format!("±{:.0} st", cl.bend));
    }
}

fn button(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str) {
    crate::area::button(p, th, r, label, false);
}

/// One source tab in the clip bar: a source module of the selected clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceTab {
    /// The source it shows.
    pub module: ModuleId,
    /// Its tab.
    pub rect: Rect,
    /// It feeds the clip (else it sits on the clip's source grid unwired).
    pub wired: bool,
    /// The panel shows it.
    pub on: bool,
}

/// The icon of a source's editor.
pub fn source_icon(kind: &str) -> Icon {
    match sat_modules::editor_of(kind) {
        sat_modules::Editor::PianoRoll => Icon::Keys,
        sat_modules::Editor::Euclid => Icon::Euclid,
        sat_modules::Editor::Turing => Icon::Pulse,
        sat_modules::Editor::Chords => Icon::Chord,
    }
}

/// The clip bar's source tabs for `clip` in the bottom panel at `r`, right
/// of the editor menu: one per source the clip can edit (see
/// [`sat_modules::editing_sources`]), so a piano roll and a euclid on the same
/// grid can both be reached. `pick` is the tab chosen last.
pub fn source_tabs(doc: &Document, clip: Option<ClipId>, pick: Option<ModuleId>, r: Rect) -> Vec<SourceTab> {
    let Some(clip) = clip.and_then(|id| doc.clips.get(&id)).filter(|c| c.audio.is_none() && !c.is_auto()) else {
        return Vec::new();
    };
    let shown = panel::panel_source(doc, clip.id, pick);
    let mut x = crate::area::pill_rect(r, crate::area::EditorType::Clip).x1 + 12.0;
    let (y0, y1) = (r.y0, r.y0 + TABS_H);
    sat_modules::editing_sources(doc, clip.id)
        .into_iter()
        .filter_map(|(module, wired)| {
            let w = panel::tab_width(&doc.modules.get(&module)?.name, true);
            let rect = Rect::new(x, y0, x + w, y1);
            x += w;
            Some(SourceTab { module, rect, wired, on: shown == Some(module) })
        })
        .collect()
}

/// Draws the clip panel's tab bar: a tab per source of the clip (the one
/// edited lit), then the clip's name, track and bars. Returns the clip (or
/// `None`, saying so, when none is selected).
pub fn clip_bar<'d>(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &'d Document,
    clip: Option<ClipId>,
    pick: Option<ModuleId>,
    r: Rect,
) -> Option<&'d Clip> {
    let c = &th.c;
    let (tabs, mut x) = panel::draw_bar(p, th, r, PanelView::Clip);
    let Some(clip) = clip.and_then(|id| doc.clips.get(&id)) else {
        p.text(x, tabs.center().y, "no clip selected", &TextStyle::mono(12.0, c.text_secondary), Align::Left);
        return None;
    };
    let cy = tabs.center().y;
    let st = source_tabs(doc, Some(clip.id), pick, r);
    for t in &st {
        let m = &doc.modules[&t.module];
        let col = match (t.on, t.wired) {
            (true, _) => c.text_max,
            (false, true) => c.text_secondary,
            (false, false) => c.text_secondary.alpha(0.55),
        };
        let ic = if t.on { c.accent_primary } else { col };
        icons::draw(p, source_icon(&m.kind), Rect::new(t.rect.x0 + 11.0, cy - 6.0, t.rect.x0 + 23.0, cy + 6.0), ic);
        p.text(t.rect.x0 + 32.0, cy, &m.name, &TextStyle::mono(12.0, col), Align::Left);
        if t.on {
            p.rect(Rect::new(t.rect.x0 + 6.0, t.rect.y1 - 2.0, t.rect.x1 - 6.0, t.rect.y1), c.accent_primary);
        }
    }
    if let Some(last) = st.last() {
        x = last.rect.x1 + 6.0;
        p.vline(x, tabs.y0 + 6.0, tabs.y1 - 6.0, c.border_subtle);
        x += 12.0;
    }
    let col = th.track(clip.color.0);
    p.rrect(Rect::new(x, cy - 5.0, x + 10.0, cy + 5.0), 2.0, col);
    x += 18.0;
    x += p.text(x, cy, &clip.name, &TextStyle::mono(12.0, c.text_max).medium(), Align::Left) + 10.0;
    let track = &doc.tracks[&clip.track];
    let bars = doc
        .placements
        .values()
        .filter(|pl| pl.clip == clip.id)
        .map(|pl| (pl.start.0 / (PPQ * 4) + 1, (pl.start.0 + pl.length.0) / (PPQ * 4)))
        .min();
    let mut info = match bars {
        Some((a, b)) => format!("{} · bars {a}–{b}", track.name),
        None => track.name.clone(),
    };
    if st.iter().any(|t| t.on && !t.wired) {
        info.push_str(" · not wired: plays nothing here yet");
    }
    p.text(x, cy, &info, &TextStyle::mono(12.0, c.text_secondary), Align::Left);
    crate::area::icon_button(p, th, open_grid_button(r), Icon::Grid);

    Some(clip)
}

/// The clip bar's "open source grid" icon button, for the bottom panel at
/// `r` (left of the panel's own maximize and collapse buttons).
pub fn open_grid_button(r: Rect) -> Rect {
    let cy = r.y0 + TABS_H / 2.0;
    Rect::new(r.x1 - 100.0, cy - 11.0, r.x1 - 74.0, cy + 11.0)
}

/// Where the playhead is inside `clip`, if it is inside a placement of it.
pub fn clip_playhead(doc: &Document, clip: &Clip, tr: &TransportView) -> Option<Ticks> {
    let pl = doc
        .placements
        .values()
        .find(|pl| pl.clip == clip.id && tr.playhead >= pl.start && tr.playhead < pl.start + pl.length)?;
    Some(Ticks((tr.playhead.0 - pl.start.0 + pl.offset.0).rem_euclid(clip.length.0)))
}

/// Draws the bottom panel for the selected clip and returns its geometry.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    clip: Option<ClipId>,
    pick: Option<ModuleId>,
    view: &RollView,
    tr: &TransportView,
    r: Rect,
) -> Option<RollGeom> {
    let c = &th.c;
    let (Some(geom), Some(clip)) = (geometry(doc, clip, pick, r, view), clip_bar(p, th, doc, clip, pick, r)) else {
        return None;
    };
    // toolbar
    let tools = Rect::new(r.x0, r.y0 + TABS_H, r.x1, r.y0 + TABS_H + TOOLS_H);
    let ty = tools.center().y;
    let tg = Rect::new(r.x0 + 12.0, ty - 11.0, r.x0 + 140.0, ty + 11.0);
    p.rrect_stroke(tg.inset(-0.5), 5.0, 1.0, c.border_default);
    for (i, ic) in [Icon::Pencil, Icon::Pointer, Icon::Plus, Icon::ChevronDown].iter().enumerate() {
        let br = Rect::new(tg.x0 + 2.0 + i as f64 * 32.0, tg.y0 + 2.0, tg.x0 + 30.0 + i as f64 * 32.0, tg.y1 - 2.0);
        let on = geom.tools.get(i).is_some_and(|(t, _)| *t == view.tool);
        if on {
            p.rrect(br, 4.0, c.accent_primary_subtle);
        }
        icons::draw(p, *ic, br.inset(-7.0), if on { c.accent_primary } else { c.text_primary });
    }
    let roll_right = r.x1 - INSPECTOR_W;
    button(p, th, geom.quantise, "quantise");
    button(p, th, geom.snap, &snap_label(view.snap));
    crate::area::button(p, th, geom.key, &key_label(doc.key), view.key_menu);
    crate::area::button(p, th, geom.fold, "fold", view.fold && doc.key.scale != 0);
    crate::area::button(p, th, geom.in_key, "in key", view.in_key);
    crate::area::widget(p, th, geom.dice, view.inspector == Inspector::Random);
    let dc = if view.inspector == Inspector::Random { c.accent_primary } else { c.text_strong };
    icons::draw(p, Icon::Dice, Rect::from_center_size(geom.dice.center(), (13.0, 13.0)), dc);
    for (r, label) in geom.zoom.iter().zip(["−", "+", "fit"]) {
        button(p, th, *r, label);
    }

    // roll
    let (source, notes) = clip_notes(doc, clip.id, pick);
    let players = source.map_or_else(Vec::new, |m| players(doc, clip.track, m));
    // the highest key in view, where a range running off the top is named
    let top = geom
        .layout
        .rows
        .iter()
        .copied()
        .filter(|p| geom.layout.y_of(*p) >= geom.layout.grid.y0 - 1.0)
        .max()
        .unwrap_or(127);
    let area = geom.area;
    let rl = &geom.layout;
    let key = rl.key;
    let shade = key.scale != 0;
    p.rect(Rect::new(rl.grid.x0, area.y0, rl.grid.x1, rl.vel.y1), Rgba::hex(0x0c0c0c));
    p.clip(Rect::new(area.x0, area.y0, area.x1, area.y1), |p| {
        let rh = rl.row_h();
        let label_all = rl.fold && rh >= 11.0;
        for &pitch in &rl.rows {
            let y = rl.y_of(pitch);
            let row = Rect::new(rl.grid.x0, y, rl.grid.x1, y + rh);
            let pc = pitch % 12;
            let root = shade && pc == key.root;
            if shade {
                // key rows are lit, the others dark; the root is tinted
                if root {
                    p.rect(row, c.accent_primary.alpha(0.10));
                } else if in_key(pitch, key) {
                    p.rect(row, Rgba::new(255, 255, 255, 7));
                } else {
                    p.rect(row, Rgba::hex(0x070707));
                }
            } else if is_black(pitch) {
                p.rect(row, Rgba::hex(0x090909));
            }
            let octave_line = if shade { pc == key.root } else { pc == 0 };
            let line = if octave_line { Rgba::new(255, 255, 255, 22) } else { Rgba::new(255, 255, 255, 8) };
            p.hline(rl.grid.x0, rl.grid.x1, y + rh - 1.0, line);
            // keyboard
            let k = Rect::new(rl.keys.x0, y, rl.keys.x1, y + rh);
            if is_black(pitch) {
                p.rect(k, Rgba::hex(0x151515));
                p.rect(Rect::new(k.x0, y, k.x0 + 40.0, y + rh - 1.0), Rgba::hex(0x0a0a0a));
            } else {
                p.rect(k, Rgba::hex(0xdcdcdc));
                p.hline(k.x0, k.x1, y + rh - 1.0, Rgba::hex(0x9e9e9e));
            }
            if shade && in_key(pitch, key) {
                // a mark on the key's notes
                let col = if root { c.accent_primary } else { c.accent_primary.alpha(0.45) };
                p.rect(Rect::new(k.x1 - 4.0, y + 1.0, k.x1 - 1.0, y + rh - 1.0), col);
            }
            // which sampler plays this key: a stripe each, its name where its
            // range starts; keys no one plays are dimmed
            if !players.is_empty() {
                let bit = 1u128 << pitch.min(127);
                let on: Vec<&(String, u128, u8)> = players.iter().filter(|pl| pl.1 & bit != 0).collect();
                if on.is_empty() {
                    p.rect(row, Rgba::new(0, 0, 0, 110));
                }
                for (n, pl) in on.iter().enumerate() {
                    let x = k.x0 + n as f64 * 4.0;
                    p.rect(Rect::new(x, y, x + 3.0, y + rh), th.track(pl.2));
                    let above = pitch < 127 && pl.1 & (bit << 1) != 0 && pitch != top;
                    if !above && rh >= 7.0 {
                        let t = TextStyle::mono(9.5, th.track(pl.2));
                        p.text(row.x0 + 6.0 + n as f64 * 80.0, y + rh / 2.0, &pl.0, &t, Align::Left);
                    }
                }
            }
            if (pc == 0 || root || label_all) && rh >= 7.0 {
                let col = if is_black(pitch) { Rgba::hex(0x8a8a8a) } else { Rgba::hex(0x444444) };
                let col = if root { c.accent_primary.mix(Rgba::hex(0x222222), 0.7) } else { col };
                p.text(k.x1 - 7.0, y + rh / 2.0, &note_name(pitch), &TextStyle::mono(9.5, col), Align::Right);
            }
        }
        // beat ruler and grid lines, as fine as the zoom allows
        let beats = Rect::new(rl.grid.x0, area.y0, rl.grid.x1, area.y0 + BEATS_H);
        p.rect(beats, c.bg_surface);
        let beat_px = rl.px_per_beat();
        let six_px = beat_px / 4.0;
        let bar_px = beat_px * 4.0;
        let label_every = if beat_px >= 36.0 {
            1
        } else {
            // whole bars, spaced so labels do not collide
            let mut n = 4;
            while (n as f64 / 4.0) * bar_px < 34.0 {
                n *= 2;
            }
            n
        };
        let sixteenth = PPQ / 4;
        let (s0, s1) = (rl.origin.0 / sixteenth, rl.end().0 / sixteenth);
        for s in s0..=s1 {
            let x = rl.x_of(Ticks(s * sixteenth));
            let (bar, beat, six) = (s / 16, (s / 4) % 4, s % 4);
            let line = if six != 0 {
                if six_px < 5.0 {
                    continue;
                }
                Rgba::new(255, 255, 255, 5)
            } else if beat != 0 {
                if beat_px < 6.0 {
                    continue;
                }
                Rgba::new(255, 255, 255, 12)
            } else {
                c.border_default
            };
            p.vline(x, rl.grid.y0, rl.vel.y1, line);
            if six == 0 && (beat_px >= 6.0 || beat == 0) {
                p.vline(x, beats.y1 - if beat == 0 { 10.0 } else { 5.0 }, beats.y1, c.border_default);
            }
            let labelled =
                if label_every == 1 { six == 0 } else { six == 0 && beat == 0 && (bar * 4) % label_every == 0 };
            if labelled {
                let text = if label_every == 1 { format!("{}.{}", bar + 1, beat + 1) } else { format!("{}", bar + 1) };
                p.text(x + 4.0, beats.center().y, &text, &TextStyle::mono(11.0, c.text_secondary), Align::Left);
            }
        }
        // where the view is in the clip, when zoomed in
        if !rl.fits() {
            let w = beats.width();
            let len = rl.length.0 as f64;
            let t0 = beats.x0 + rl.origin.0 as f64 / len * w;
            let t1 = beats.x0 + rl.end().0 as f64 / len * w;
            p.rrect(Rect::new(t0, beats.y0 + 1.0, t1.max(t0 + 8.0), beats.y0 + 4.0), 1.5, c.text_secondary.alpha(0.6));
        }
        p.hline(beats.x0, beats.x1, beats.y1 - 1.0, c.border_default);
        // notes; ones outside the key get a warning edge when the key is shaded
        let nc = c.accent_warning;
        for (i, n) in notes.iter().enumerate() {
            if n.pitch < rl.lo || n.pitch > rl.hi {
                continue;
            }
            let nr = rl.note_rect(n);
            if nr.x1 < rl.grid.x0 || nr.x0 > rl.grid.x1 {
                continue;
            }
            let sel = view.selected.contains(&i);
            p.rrect(nr, 1.5, nc.mix(Rgba::hex(0x111111), 0.35 + 0.65 * n.velocity));
            if n.expr.random() && nr.width() > 8.0 {
                // a note that plays differently each time
                p.circle(Point::new(nr.x1 - 4.0, nr.center().y), 1.6, Rgba::hex(0x111111));
            }
            if sel {
                p.rrect_stroke(nr.inset(-0.5), 1.5, 1.5, c.text_max);
            } else if shade && !in_key(n.pitch, key) {
                p.rrect_stroke(nr.inset(-0.5), 1.5, 1.5, c.accent_danger);
            } else {
                p.rrect_stroke(nr.inset(-0.5), 1.5, 1.0, nc.alpha(0.8));
            }
        }
        // how notes bend, over the notes
        if !rl.fold {
            p.clip(rl.grid, |p| {
                for (i, n) in notes.iter().enumerate() {
                    let mid = rl.y_of(n.pitch) + rh / 2.0;
                    let line = crate::note_curves::line(doc, rl, n, Dim::Bend, |v| mid - v as f64 * rh);
                    if line.len() > 1 {
                        let col = if view.selected.contains(&i) { c.text_max } else { c.accent_primary };
                        p.polyline(&line, 1.5, col);
                    }
                }
            });
        }
        if let Some(b) = view.rubber {
            p.rect(b, c.accent_primary.alpha(0.12));
            p.rrect_stroke(b, 0.0, 1.0, c.accent_primary.alpha(0.7));
        }
        // the lane under the notes: velocity, or one of the clip's envelopes
        p.rect(rl.vel, Rgba::hex(0x0e0e0e));
        p.hline(rl.vel.x0, rl.vel.x1, rl.vel.y0, c.border_default);
        for (k, r) in &geom.lanes {
            let on = *k == view.lane;
            let has = match k {
                // a dot marks a clip with any cc lane
                RollLane::Cc => clip.envelopes.keys().any(|t| !matches!(t, ParamTarget::Gain(_) | ParamTarget::Pan(_))),
                k if k.dim().is_some() => {
                    let d = k.dim().unwrap();
                    notes.iter().any(|n| doc.curves_of(&n.expr).is_some_and(|c| !c.get(d).is_empty()))
                }
                k => k.target(clip.track).is_some_and(|t| clip.envelopes.contains_key(&t)),
            };
            if on {
                p.rrect(*r, 3.0, c.accent_primary_subtle);
            }
            let col = if on { c.accent_primary } else { c.text_secondary };
            let tx = if k.target(clip.track).is_some() {
                // envelope lanes carry an envelope mark
                let cy = r.center().y;
                icons::draw(p, Icon::Envelope, Rect::new(r.x0 + 4.0, cy - 4.5, r.x0 + 13.0, cy + 4.5), col);
                r.x0 + 16.0
            } else {
                r.x0 + 6.0
            };
            p.text(tx, r.center().y, k.label(), &TextStyle::mono(10.0, col), Align::Left);
            if has {
                // a dot marks an envelope the clip carries
                p.circle(Point::new(r.x1 - 6.0, r.center().y), 2.0, c.accent_primary);
            }
        }
        if let (RollLane::Cc, Some((t, _))) = (view.lane, &geom.envelope) {
            let name = cc_name(doc, t);
            p.text(rl.vel.x0 + 8.0, rl.vel.y0 + 9.0, &name, &TextStyle::mono(9.5, c.accent_primary), Align::Left);
        }
        if view.lane == RollLane::Cc && geom.envelope.is_none() {
            p.text(
                rl.vel.x0 + 10.0,
                rl.vel.center().y,
                "click cc to pick a macro or knob for this lane",
                &TextStyle::mono(10.0, c.text_secondary),
                Align::Left,
            );
        }
        if let Some((t, pts)) = &geom.envelope {
            let curves: Vec<Curve> =
                clip.envelopes.get(t).map_or_else(Vec::new, |v| v.iter().map(|b| b.curve).collect());
            draw_envelope(p, th, doc, rl, t, pts, &curves, nc);
        }
        if let Some(cl) = &geom.curves {
            draw_curves(p, th, doc, rl, cl, &notes);
        }
        p.clip(rl.vel, |p| {
            let Some(v) = view.lane.note_value() else { return };
            // the value at rest (pan centre, 0 dB), where stems start
            let rest = rl.vel_y(v.rest() as f32);
            if v.rest() > 0.0 {
                p.hline(rl.vel.x0, rl.vel.x1, rest, c.text_secondary.alpha(0.35));
            }
            for (i, n) in notes.iter().enumerate() {
                let x = rl.x_of(n.start) + 1.0;
                let pos = v.pos(n);
                let top = rl.vel_y(pos as f32);
                let col = if view.selected.contains(&i) { c.text_max } else { nc };
                let d = v.range_pos(n);
                if d > 0.0 {
                    // the range a value is picked in every play
                    let (a, b) = (rl.vel_y((pos + d) as f32), rl.vel_y((pos - d) as f32));
                    p.rrect(Rect::new(x - 2.5, a, x + 3.5, b.max(a + 2.0)), 2.0, col.alpha(0.28));
                    p.hline(x - 3.0, x + 4.0, a, col.alpha(0.7));
                    p.hline(x - 3.0, x + 4.0, b, col.alpha(0.7));
                }
                let base = if v.rest() > 0.0 { rest } else { rl.vel.y1 - 4.0 };
                p.vline(x, top.min(base), top.max(base), col);
                p.circle(Point::new(x + 0.5, top), 2.5, col);
            }
            p.text(
                rl.vel.x1 - 8.0,
                rl.vel.y0 + 9.0,
                "alt-drag a stem: range picked every play",
                &TextStyle::mono(9.5, c.text_secondary.alpha(0.7)),
                Align::Right,
            );
        });
        // playhead, if inside a placement of this clip
        if let Some(rel) = clip_playhead(doc, clip, tr) {
            let x = rl.x_of(rel);
            if x >= rl.grid.x0 {
                p.vline(x, area.y0, rl.vel.y1, c.text_max);
            }
        }
    });
    p.vline(rl.keys.x1, area.y0, area.y1, c.border_default);

    // inspector
    let ins = Rect::new(roll_right, tools.y0, r.x1, r.y1);
    p.rect(ins, c.bg_surface);
    p.vline(ins.x0, ins.y0, ins.y1, c.border_default);
    for (k, tr) in &geom.ins_tabs {
        let on = *k == view.inspector;
        if on {
            p.rrect(*tr, 4.0, c.bg_fill);
        }
        let st = TextStyle::mono(12.0, if on { c.text_max } else { c.text_secondary });
        p.text(tr.center().x, tr.center().y, k.label(), &st, Align::Center);
    }
    match (&geom.random, &geom.quant) {
        (Some(rp), _) => draw_random(p, th, rp, view, &notes, ins, shade && (view.in_key || view.fold)),
        (_, Some(qp)) => draw_quant(p, th, qp, view, &notes),
        _ => draw_note_info(p, th, clip, &notes, ins),
    }
    if let Some(m) = &geom.key_menu {
        draw_key_menu(p, th, m, doc.key);
    }
    if let Some(m) = &geom.cc_menu {
        draw_cc_menu(p, th, m, view.cc.as_ref());
    }
    Some(geom)
}

/// The inspector's notes page: the clip at a glance.
fn draw_note_info(p: &mut Painter<'_>, th: &Theme, clip: &Clip, notes: &[Note], ins: Rect) {
    let c = &th.c;
    let mut y = ins.y0 + 44.0;
    let (lo, hi) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
    let rows: [(&str, String); 6] = [
        ("notes", notes.len().to_string()),
        ("range", if notes.is_empty() { "–".into() } else { format!("{} · {}", note_name(lo), note_name(hi)) }),
        ("length", format!("{} bars", clip.length.0 as f64 / (PPQ * 4) as f64)),
        ("loop", if clip.looped { "on".into() } else { "off".into() }),
        ("seed", clip.seed.to_string()),
        ("snapshot", format!("{} values", clip.snapshot.len())),
    ];
    let (shorter, longer) = length_buttons(ins);
    for (k, v) in rows {
        let row = Rect::new(ins.x0 + 8.0, y - 11.0, ins.x1 - 8.0, y + 11.0);
        p.rrect(row, 4.0, c.bg_field);
        p.text(row.x0 + 8.0, y, k, &TextStyle::mono(11.5, c.text_secondary), Align::Left);
        let vx = if k == "length" { shorter.x0 - 6.0 } else { row.x1 - 8.0 };
        p.text(vx, y, &v, &TextStyle::mono(11.5, c.text_strong), Align::Right);
        y += 26.0;
    }
    crate::area::button(p, th, shorter, "−", false);
    crate::area::button(p, th, longer, "+", false);
}

/// The inspector's quantize page: grid chips, sliders, which edges move
/// and the quantize button.
fn draw_quant(p: &mut Painter<'_>, th: &Theme, qp: &QuantPanel, view: &RollView, notes: &[Note]) {
    let c = &th.c;
    let q = &view.quant;
    for (i, r) in qp.grids.iter().enumerate() {
        crate::area::button(p, th, *r, crate::quantize::GRIDS[i].1, q.grid == i);
    }
    for (k, row, sl) in &qp.sliders {
        let a = k.get(q);
        let dim = *k == QuantSlider::Swing && q.triplet();
        let on = a > 0.0 && !dim;
        p.rrect(*row, 4.0, c.bg_field);
        let lc = if on { c.text_strong } else { c.text_secondary };
        p.text(row.x0 + 8.0, row.center().y, k.label(), &TextStyle::mono(11.0, lc), Align::Left);
        let cy = sl.center().y;
        p.rrect(Rect::new(sl.x0, cy - 2.0, sl.x1, cy + 2.0), 2.0, c.bg_fill);
        let x = sl.x0 + sl.width() * a as f64;
        if on {
            p.rrect(Rect::new(sl.x0, cy - 2.0, x.max(sl.x0 + 4.0), cy + 2.0), 2.0, c.accent_primary);
        }
        p.circle(Point::new(x, cy), 4.5, if on { c.accent_primary } else { c.text_secondary });
        let v = if dim {
            "triplet".into()
        } else if a > 0.0 {
            format!("{:.0}%", a * 100.0)
        } else {
            "off".into()
        };
        p.text(row.x1 - 8.0, row.center().y, &v, &TextStyle::mono(11.0, lc), Align::Right);
    }
    crate::area::button(p, th, qp.starts, "starts", q.starts);
    crate::area::button(p, th, qp.ends, "ends", q.ends);
    let n = if view.selected.is_empty() { notes.len() } else { view.selected.len() };
    let live = n > 0 && (q.starts || q.ends);
    let b = qp.apply;
    p.rrect(b, 5.0, if live { c.accent_primary_subtle } else { c.bg_field });
    let col = if live { c.accent_primary } else { c.text_secondary };
    let label = if view.selected.is_empty() { format!("quantize all {n}") } else { format!("quantize {n} selected") };
    p.text(b.center().x, b.center().y, &label, &TextStyle::mono(12.0, col).medium(), Align::Center);
}

/// The inspector's randomize page: what it applies to, a slider per value
/// and the randomize button.
fn draw_random(
    p: &mut Painter<'_>,
    th: &Theme,
    rp: &RandomPanel,
    view: &RollView,
    notes: &[Note],
    ins: Rect,
    keyed: bool,
) {
    let c = &th.c;
    for (m, r) in &rp.modes {
        crate::area::button(p, th, *r, m.label(), *m == view.random_mode);
    }
    let n = if view.selected.is_empty() { notes.len() } else { view.selected.len() };
    let whom = match (view.selected.is_empty(), n) {
        (_, 0) => "no notes".to_string(),
        (true, 1) => "the clip's note".to_string(),
        (true, n) => format!("all {n} notes"),
        (false, 1) => "the selected note".to_string(),
        (false, n) => format!("{n} selected notes"),
    };
    let what = match view.random_mode {
        RandomMode::EveryPlay => format!("picked in range each play · {whom}"),
        RandomMode::Now => format!("scatter once · {whom}"),
    };
    p.text(ins.x0 + 14.0, ins.y0 + 64.0, &what, &TextStyle::mono(10.5, c.text_secondary), Align::Left);
    let shown = crate::randomize::shown(notes, &view.selected);
    for (kind, row, sl) in &rp.rows {
        let (label, a, on, v) = match kind {
            RandomRow::Now(param) => {
                let a = view.random.amount(*param);
                let label = if *param == Param::Pitch && keyed { "pitch·key" } else { param.label() };
                (label, a, a > 0.0, if a > 0.0 { format!("{:.0}%", a * 100.0) } else { "off".into() })
            }
            RandomRow::Play(value) => {
                let a = shown.map_or(0.0, |n| value.amount(n));
                let on = match value {
                    NoteValue::Chance => a < 1.0,
                    _ => a > 0.0,
                };
                (value.label(), a, on, shown.map_or_else(|| "–".into(), |n| value.fmt_amount(n)))
            }
        };
        p.rrect(*row, 4.0, c.bg_field);
        let lc = if on { c.text_strong } else { c.text_secondary };
        p.text(row.x0 + 8.0, row.center().y, label, &TextStyle::mono(11.0, lc), Align::Left);
        let cy = sl.center().y;
        let track = Rect::new(sl.x0, cy - 2.0, sl.x1, cy + 2.0);
        p.rrect(track, 2.0, c.bg_fill);
        let x = sl.x0 + sl.width() * a as f64;
        if on {
            p.rrect(Rect::new(sl.x0, cy - 2.0, x.max(sl.x0 + 4.0), cy + 2.0), 2.0, c.accent_primary);
        }
        p.circle(Point::new(x, cy), 4.5, if on { c.accent_primary } else { c.text_secondary });
        p.text(row.x1 - 8.0, row.center().y, &v, &TextStyle::mono(11.0, lc), Align::Right);
    }
    let Some(b) = rp.apply else { return };
    let live = view.random.any() && n > 0;
    p.rrect(b, 5.0, if live { c.accent_primary_subtle } else { c.bg_field });
    let col = if live { c.accent_primary } else { c.text_secondary };
    let st = TextStyle::mono(12.0, col).medium();
    let w = p.fonts.measure("randomize", &st) as f64;
    let x0 = b.center().x - (w + 20.0) / 2.0;
    icons::draw(p, Icon::Dice, Rect::new(x0, b.center().y - 6.5, x0 + 13.0, b.center().y + 6.5), col);
    p.text(x0 + 20.0, b.center().y, "randomize", &st, Align::Left);
}

fn draw_cc_menu(p: &mut Painter<'_>, th: &Theme, m: &CcMenu, on: Option<&ParamTarget>) {
    let c = &th.c;
    p.rrect(m.rect.inflate(1.0, 1.0), 7.0, Rgba::new(0, 0, 0, 120));
    p.rrect(m.rect, 6.0, c.bg_raised);
    p.rrect_stroke(m.rect.inset(-0.5), 6.0, 1.0, c.border_strong);
    let title = if m.entries.is_empty() {
        "this track's instrument and fx have no knobs to put on a cc lane"
    } else {
        "cc lane: a macro or knob that plays with the clip"
    };
    p.text(m.rect.x0 + 10.0, m.rect.y0 + 13.0, title, &TextStyle::mono(10.5, c.text_secondary), Align::Left);
    for e in &m.entries {
        let cy = e.rect.center().y;
        match &e.target {
            None => {
                p.text(e.rect.x0 + 2.0, cy, &e.label, &TextStyle::mono(10.5, c.accent_primary).medium(), Align::Left);
            }
            Some(t) => {
                let sel = on == Some(t);
                if sel {
                    p.rrect(e.rect, 3.0, c.accent_primary_subtle);
                }
                let col = if sel { c.accent_primary } else { c.text_strong };
                p.text(e.rect.x0 + 10.0, cy, &e.label, &TextStyle::mono(10.5, col), Align::Left);
            }
        }
    }
}

fn draw_key_menu(p: &mut Painter<'_>, th: &Theme, m: &KeyMenu, key: Key) {
    let c = &th.c;
    p.rrect(m.rect.inflate(1.0, 1.0), 7.0, Rgba::new(0, 0, 0, 120));
    p.rrect(m.rect, 6.0, c.bg_raised);
    p.rrect_stroke(m.rect.inset(-0.5), 6.0, 1.0, c.border_strong);
    for (i, r) in m.roots.iter().enumerate() {
        let on = key.root as usize == i;
        crate::area::button(p, th, *r, sat_dsp::scale::ROOTS[i], on);
    }
    for (i, r) in m.scales.iter().enumerate() {
        let on = key.scale as usize == i;
        crate::area::button(p, th, *r, sat_dsp::scale::NAMES[i], on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_randomize_page_hits_its_sliders_and_button() {
        let demo = crate::fixture::fixture();
        let r = Rect::new(0.0, 0.0, 1400.0, crate::dock::PANEL_H);
        let mut view = RollView::default();
        let g = geometry(&demo.doc, Some(demo.selected), None, r, &view).unwrap();
        assert!(g.random.is_none(), "the notes page is shown first");
        assert_eq!(g.hit(&[], g.dice.center()), RollHit::Dice);
        assert_eq!(g.hit(&[], g.ins_tabs[2].1.center()), RollHit::Inspector(Inspector::Random));
        assert_eq!(g.hit(&[], g.ins_tabs[1].1.center()), RollHit::Inspector(Inspector::Quantize));
        let qv = RollView { inspector: Inspector::Quantize, ..RollView::default() };
        let qg = geometry(&demo.doc, Some(demo.selected), None, r, &qv).unwrap();
        let qp = qg.quant.clone().unwrap();
        assert!(qp.apply.y1 <= r.y1, "the quantize button fits a default-height panel");
        assert_eq!(qg.hit(&[], qp.apply.center()), RollHit::Quantise);
        assert_eq!(qg.hit(&[], qp.grids[4].center()), RollHit::QuantGrid(4));
        assert_eq!(qg.hit(&[], qp.ends.center()), RollHit::QuantEdge(false));
        let (_, _, sl) = qp.sliders[1];
        assert!(matches!(
            qg.hit(&[], Point::new(sl.x0 + sl.width() / 2.0, sl.center().y)),
            RollHit::QuantSlider { which: QuantSlider::Swing, .. }
        ));
        view.inspector = Inspector::Random;
        let g = geometry(&demo.doc, Some(demo.selected), None, r, &view).unwrap();
        // every play first: ranges, no button
        let rp = g.random.clone().unwrap();
        assert!(rp.apply.is_none());
        assert_eq!(g.hit(&[], rp.modes[1].1.center()), RollHit::RandomMode(RandomMode::Now));
        let (_, _, sl) = rp.rows[1];
        match g.hit(&[], Point::new(sl.x0 + sl.width() * 0.25, sl.center().y)) {
            RollHit::Range { value, amount } => {
                assert_eq!(value, NoteValue::Pan);
                assert!((amount - 0.25).abs() < 0.01);
            }
            h => panic!("{h:?}"),
        }
        view.random_mode = RandomMode::Now;
        let g = geometry(&demo.doc, Some(demo.selected), None, r, &view).unwrap();
        let rp = g.random.clone().unwrap();
        let apply = rp.apply.unwrap();
        assert!(apply.y1 <= r.y1, "the button fits a default-height panel");
        assert_eq!(g.hit(&[], apply.center()), RollHit::Dice);
        let (_, _, sl) = rp.rows[Param::Pan.index()];
        match g.hit(&[], Point::new(sl.x0 + sl.width() * 0.75, sl.center().y)) {
            RollHit::Amount { param, value } => {
                assert_eq!(param, Param::Pan);
                assert!((value - 0.75).abs() < 0.01);
            }
            h => panic!("{h:?}"),
        }
    }

    #[test]
    fn clip_length_steps_by_bars_and_beats() {
        let (beat, bar) = (PPQ, PPQ * 4);
        assert_eq!(stepped_length(Ticks(bar * 4), true), Ticks(bar * 5));
        assert_eq!(stepped_length(Ticks(bar * 4), false), Ticks(bar * 3));
        assert_eq!(stepped_length(Ticks(bar), false), Ticks(beat * 3));
        assert_eq!(stepped_length(Ticks(beat * 3), true), Ticks(bar));
        assert_eq!(stepped_length(Ticks(beat), false), Ticks(beat));
        // off-grid lengths land on the grid
        assert_eq!(stepped_length(Ticks(bar * 2 + beat), false), Ticks(bar * 2));
        assert_eq!(stepped_length(Ticks(bar * 2 + beat), true), Ticks(bar * 3));
    }
}
