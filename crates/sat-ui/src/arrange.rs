//! The arrange view: track headers on the left, the timeline on the right.

use std::collections::{BTreeMap, BTreeSet};

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::automation::CurveAt;
use crate::blockrow::{BlockAt, BlockBox, RegionBox};
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::session::{SessionHit, SessionView};

/// Width of the track header column.
pub const HEADER_W: f64 = 204.0;
/// Height of the ruler (section lane, loop strip, bar numbers).
pub const RULER_H: f64 = 48.0;
/// Height of the section lane at the top of the ruler.
pub const SECTION_H: f64 = 20.0;
/// Width of the column left of the timeline that holds the arrows back to
/// the arrangement.
pub const GUTTER_W: f64 = 20.0;
/// Height of the arrange toolbar row.
pub const TOOLBAR_H: f64 = crate::area::HEADER_H;

/// Scroll, zoom and selection of the arrange view.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangeState {
    /// Tick at the left edge of the timeline.
    pub origin: Ticks,
    /// Zoom: pixels per bar (4/4).
    pub px_per_bar: f64,
    /// Vertical scroll in px.
    pub scroll_y: f64,
    /// Selected clip, shown in the bottom panel.
    pub selected_clip: Option<ClipId>,
    /// The source tab picked last in the clip panel: shown for any clip it
    /// is a source of (see [`crate::panel::panel_source`]).
    pub panel_source: Option<ModuleId>,
    /// Selected track.
    pub selected_track: Option<TrackId>,
    /// Collapsed groups.
    pub collapsed: BTreeSet<TrackId>,
    /// The selected placements (moved, split, copied, duplicated or deleted
    /// together).
    pub selection: BTreeSet<PlacementId>,
    /// The time selection: a range over some tracks, drawn by dragging on
    /// empty timeline.
    pub time_sel: Option<TimeSel>,
    /// While selected clips are dragged up or down: how many clip tracks
    /// they have moved (drawn there; moved for real on release).
    pub drag_rows: i32,
    /// The selected song section.
    pub selected_section: Option<SectionId>,
    /// What is being renamed, and the name typed so far.
    pub renaming: Option<(Rename, String)>,
    /// While a section is dragged: where it would land.
    pub section_drop: Option<Ticks>,
    /// While a scene is dragged over the timeline: where it would land.
    pub scene_drop: Option<(SceneId, Ticks)>,
    /// The grid clip edits snap to; `None` is off.
    pub snap: Option<Ticks>,
    /// Tracks whose automation lanes are folded away.
    pub hidden_lanes: BTreeSet<TrackId>,
    /// The breakpoint being dragged, shown with its value.
    pub active_point: Option<(CurveAt, usize)>,
    /// Selected breakpoints: a curve and point indices.
    pub auto_sel: Option<(CurveAt, Vec<usize>)>,
    /// Selected blocks in the module rows.
    pub blocks: Vec<BlockAt>,
    /// Where a click in an empty stretch of a module's row was: what is
    /// pasted lands there.
    pub block_point: Option<(ModuleId, Ticks)>,
    /// The box being dragged to select breakpoints.
    pub auto_box: Option<Rect>,
    /// Vertical zoom: height of a track's clip row, in px.
    pub track_h: f64,
    /// The clip launcher shows beside the timeline (session slots per track row).
    pub launcher: bool,
    /// The timeline shows; without it the launcher takes the whole width.
    pub timeline: bool,
    /// Sideways scroll of the launcher in px.
    pub launch_x: f64,
    /// Rows resized one at a time (by dragging a header's bottom edge):
    /// their own height, in px. Other rows use the defaults.
    pub sizes: BTreeMap<RowSize, f64>,
    /// Where the view was before each zoom jump (zoom to selection, fit):
    /// origin and px per bar, the latest last.
    pub zoom_back: Vec<(Ticks, f64)>,
    /// The clip edge under the pointer (or being dragged): a placement and
    /// whether it is the right edge. Drawn as a resize handle.
    pub hover_edge: Option<(PlacementId, bool)>,
}

/// A row that can be resized on its own: a track (its clip part) or an
/// automation lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowSize {
    /// A track, group, return or master.
    Track(TrackId),
    /// An automation lane.
    Lane(LaneId),
    /// A module's row.
    Module(ModuleId),
}

/// What a name being typed in the arrangement belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rename {
    /// A song section.
    Section(SectionId),
    /// A track.
    Track(TrackId),
    /// A clip.
    Clip(ClipId),
    /// A named scale or groove, by slot.
    Setting(sat_modules::shared::Sort, u8),
}

impl ArrangeState {
    /// The name being typed for `what`, with a caret, if it is being renamed.
    pub fn typing(&self, what: Rename) -> Option<String> {
        self.renaming.as_ref().filter(|(r, _)| *r == what).map(|(_, t)| format!("{t}|"))
    }

    /// The height of a row of `kind` (the clip part of a track's row).
    pub fn height(&self, track: TrackId, kind: RowKind) -> f64 {
        let (lo, hi) = size_range(kind);
        let key = match kind {
            RowKind::Lane(id) => RowSize::Lane(id),
            RowKind::Module(id) => RowSize::Module(id),
            _ => RowSize::Track(track),
        };
        let default = if kind == RowKind::Track { self.track_h } else { row_height(kind) };
        self.sizes.get(&key).copied().unwrap_or(default).clamp(lo, hi)
    }

    /// Makes every row taller (`k` > 1) or shorter: the default track
    /// height and every row sized on its own.
    pub fn scale_heights(&mut self, k: f64) {
        let (lo, hi) = TRACK_H_RANGE;
        self.track_h = (self.track_h * k).clamp(lo, hi);
        for h in self.sizes.values_mut() {
            *h = (*h * k).clamp(MIN_ROW_H, hi);
        }
    }

    /// Back to the default heights.
    pub fn reset_heights(&mut self) {
        self.track_h = TRACK_H;
        self.sizes.clear();
    }

    /// Zooms the timeline to show `start..end` across `width` px, with a
    /// little room either side; the view before is kept for [`Self::zoom_out_back`].
    pub fn zoom_to(&mut self, start: Ticks, end: Ticks, width: f64) {
        let len = (end.0 - start.0).max(PPQ) as f64;
        let room = len * 0.04;
        let ppb =
            (width.max(40.0) * (PPQ * 4) as f64 / (len + 2.0 * room)).clamp(PX_PER_BAR_RANGE.0, PX_PER_BAR_RANGE.1);
        let origin = Ticks((start.0 as f64 - room).max(0.0) as i64);
        if (origin, ppb) == (self.origin, self.px_per_bar) {
            return;
        }
        self.zoom_back.push((self.origin, self.px_per_bar));
        if self.zoom_back.len() > 32 {
            self.zoom_back.remove(0);
        }
        self.origin = origin;
        self.px_per_bar = ppb;
    }

    /// Back to the view before the last zoom jump; false when there is none.
    pub fn zoom_out_back(&mut self) -> bool {
        let Some((o, z)) = self.zoom_back.pop() else { return false };
        self.origin = o;
        self.px_per_bar = z;
        true
    }

    /// Scrolls time to `origin`, as far right as leaves the last quarter or
    /// more of a view `width` px wide past `end`: a wheel turned too far never
    /// loses the song. A view already further right stays where it is.
    pub fn scroll_to(&mut self, origin: f64, end: Ticks, width: f64) {
        let view = width * (PPQ * 4) as f64 / self.px_per_bar;
        let last = (end.0 as f64 - view / 4.0).max(self.origin.0 as f64);
        self.origin = Ticks(origin.min(last).max(0.0) as i64);
    }

    /// Zooms time by `k` (> 1 in) holding the tick at screen x `x` still,
    /// in a timeline whose left edge is at `x0`.
    pub fn zoom_at(&mut self, k: f64, x: f64, x0: f64) {
        let dx = (x - x0).max(0.0);
        let at = self.origin.0 as f64 + dx * (PPQ * 4) as f64 / self.px_per_bar;
        self.px_per_bar = (self.px_per_bar * k).clamp(PX_PER_BAR_RANGE.0, PX_PER_BAR_RANGE.1);
        self.origin = Ticks((at - dx * (PPQ * 4) as f64 / self.px_per_bar).max(0.0) as i64);
    }
}

/// Where the song's music lies: from the start to the end of its last
/// clip or section (at least four bars).
pub fn song_span(doc: &Document) -> (Ticks, Ticks) {
    let clips = doc.placements.values().map(|p| p.start.0 + p.length.0);
    let sections = doc.sections.iter().map(|s| s.end().0);
    let end = clips.chain(sections).max().unwrap_or(0).max(PPQ * 16);
    (Ticks::ZERO, Ticks(end))
}

/// Smallest height of any row, in px.
pub const MIN_ROW_H: f64 = 24.0;

/// How short and how tall a row of `kind` can be made.
pub fn size_range(kind: RowKind) -> (f64, f64) {
    match kind {
        RowKind::Track => TRACK_H_RANGE,
        RowKind::Group => (MIN_ROW_H, TRACK_H_RANGE.1),
        RowKind::Return | RowKind::Vca | RowKind::Master | RowKind::Lane(_) => (MIN_ROW_H, TRACK_H_RANGE.1),
        RowKind::Module(_) => (20.0, TRACK_H_RANGE.1),
    }
}

/// A time range over some tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeSel {
    /// Where it starts.
    pub start: Ticks,
    /// Where it ends (after `start`).
    pub end: Ticks,
    /// The clip tracks it covers.
    pub tracks: BTreeSet<TrackId>,
}

impl TimeSel {
    /// Is it more than a point?
    pub fn is_range(&self) -> bool {
        self.end > self.start
    }
}

/// Smallest and largest track height (vertical zoom), in px.
pub const TRACK_H_RANGE: (f64, f64) = (28.0, 240.0);
/// Smallest and largest px per bar (horizontal zoom).
pub const PX_PER_BAR_RANGE: (f64, f64) = (8.0, 2000.0);

/// The arrange snap settings the toolbar offers.
pub const SNAPS: [Option<Ticks>; 5] =
    [Some(Ticks(PPQ * 4)), Some(Ticks(PPQ)), Some(Ticks(PPQ / 2)), Some(Ticks(PPQ / 4)), None];

/// The snap after `s` in [`SNAPS`].
pub fn next_snap(s: Option<Ticks>) -> Option<Ticks> {
    let i = SNAPS.iter().position(|x| *x == s).unwrap_or(0);
    SNAPS[(i + 1) % SNAPS.len()]
}

/// How the toolbar names a snap setting.
pub fn snap_label(s: Option<Ticks>) -> &'static str {
    match s {
        Some(t) if t.0 == PPQ * 4 => "1 bar",
        Some(t) if t.0 == PPQ => "1 beat",
        Some(t) if t.0 == PPQ / 2 => "1/8",
        Some(t) if t.0 == PPQ / 4 => "1/16",
        Some(_) => "grid",
        None => "off",
    }
}

impl Default for ArrangeState {
    fn default() -> Self {
        ArrangeState {
            origin: Ticks::ZERO,
            px_per_bar: 76.0,
            scroll_y: 0.0,
            selected_clip: None,
            panel_source: None,
            selected_track: None,
            collapsed: BTreeSet::new(),
            selection: BTreeSet::new(),
            time_sel: None,
            drag_rows: 0,
            selected_section: None,
            renaming: None,
            section_drop: None,
            scene_drop: None,
            snap: Some(Ticks(PPQ * 4)),
            hidden_lanes: BTreeSet::new(),
            active_point: None,
            auto_sel: None,
            blocks: Vec::new(),
            block_point: None,
            auto_box: None,
            track_h: TRACK_H,
            launcher: true,
            timeline: true,
            launch_x: 0.0,
            sizes: BTreeMap::new(),
            zoom_back: Vec::new(),
            hover_edge: None,
        }
    }
}

/// Whether an armed track's empty launcher slots record notes.
fn session_records(doc: &Document, t: TrackId) -> bool {
    doc.tracks.get(&t).is_some_and(|x| x.armed) && crate::midi_record::records_notes(doc, t)
}

/// Transport state the views show.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TransportView {
    /// Playhead.
    pub playhead: Ticks,
    /// Playing.
    pub playing: bool,
    /// Recording.
    pub recording: bool,
    /// The metronome clicks.
    pub metronome: bool,
    /// MIDI recording adds to the clips there instead of replacing them.
    pub overdub: bool,
    /// Beats of count-in still to go, while counting in.
    pub count_in: Option<u32>,
    /// The clip heard on the selected clip's track, how far in it is, and
    /// which pass through it that is.
    pub heard: Option<(ClipId, Ticks, u64)>,
}

/// What a row in the arrange view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// A track with clips.
    Track,
    /// A group with a summary of its children.
    Group,
    /// A return with its automation.
    Return,
    /// A VCA with its automation.
    Vca,
    /// Master.
    Master,
    /// An automation lane under a track.
    Lane(LaneId),
    /// The blocks a module of the track works in.
    Module(ModuleId),
}

/// One laid-out row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    /// The track it belongs to.
    pub track: TrackId,
    /// What it shows.
    pub kind: RowKind,
    /// Top edge (screen px).
    pub y: f64,
    /// Height.
    pub h: f64,
    /// Nesting depth in the group tree.
    pub depth: usize,
    /// Height of the clip part (a track's row above its take lanes).
    pub clip_h: f64,
}

impl Row {
    /// A track row too short for its instrument line: just the name line.
    pub fn compact(&self) -> bool {
        self.kind == RowKind::Track && self.clip_h < 40.0
    }

    /// The centres of its header's lines: the name's, and the numbers' when
    /// the row is tall enough for two.
    pub fn lines(&self) -> (f64, Option<f64>) {
        if self.clip_h < 40.0 {
            return (self.y + self.clip_h / 2.0, None);
        }
        let one = self.y + (self.clip_h / 2.0 - 10.0).min(20.0);
        (one, Some(one + 20.0))
    }

    /// The key its own height is kept under.
    pub fn size(&self) -> RowSize {
        match self.kind {
            RowKind::Lane(id) => RowSize::Lane(id),
            RowKind::Module(id) => RowSize::Module(id),
            _ => RowSize::Track(self.track),
        }
    }
}

/// One clip placement on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipBox {
    /// The placement.
    pub placement: PlacementId,
    /// Its clip.
    pub clip: ClipId,
    /// Where it is drawn.
    pub rect: Rect,
    /// An audio clip's fade handles (fade in, fade out), at the top of the clip.
    pub fades: Option<(Point, Point)>,
}

/// One take lane of an audio clip placement on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TakeBox {
    /// The placement.
    pub placement: PlacementId,
    /// Its clip.
    pub clip: ClipId,
    /// Index of the take.
    pub take: u16,
    /// Where it is drawn.
    pub rect: Rect,
    /// The timeline tick of the clip's start.
    pub origin: Ticks,
}

/// Height of a take lane under an audio clip.
pub const TAKE_H: f64 = 12.0;
/// Most take lanes shown under a track.
pub const MAX_TAKE_LANES: usize = 4;

/// How many take lanes a track shows: the most takes of its audio clips,
/// when any clip has more than one.
pub fn take_lanes(doc: &Document, t: TrackId) -> usize {
    let n = doc.clips_on(t).filter_map(|c| c.audio.as_ref()).map(|a| a.takes.len()).max().unwrap_or(0);
    if n > 1 { n.min(MAX_TAKE_LANES) } else { 0 }
}

/// Seconds of clip time `ct` of placement `p` after the clip's start, on the
/// timeline (audio plays at its own speed, whatever the tempo).
pub fn clip_secs(tempo: &sat_doc::sat_time::TempoMap, p: &Placement, ct: f64) -> f64 {
    let origin = (p.start.0 - p.offset.0) as f64;
    tempo.tick_to_secs(origin + ct) - tempo.tick_to_secs(origin)
}

/// Clip time (fractional ticks) heard `secs` after an audio clip's start.
pub fn clip_tick_at(tempo: &sat_doc::sat_time::TempoMap, p: &Placement, secs: f64) -> f64 {
    let origin = (p.start.0 - p.offset.0) as f64;
    tempo.secs_to_tick(tempo.tick_to_secs(origin) + secs) - origin
}

/// What is under a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hit {
    /// A clip placement.
    Clip {
        /// The placement.
        placement: PlacementId,
        /// Its clip.
        clip: ClipId,
    },
    /// A track header (outside its controls).
    Header(TrackId),
    /// A group header's chevron: fold it, or open it.
    Fold(TrackId),
    /// A header's mute button.
    Mute(TrackId),
    /// A header's solo button.
    Solo(TrackId),
    /// A header's record arm button.
    Arm(TrackId),
    /// A header's volume: a number to drag up and down.
    Volume(TrackId),
    /// A header's pan: a number to drag up and down.
    Pan(TrackId),
    /// The arrow that takes a track (a group: all of it) back to the
    /// arrangement; `None` is the one for the whole song.
    Back(Option<TrackId>),
    /// The button above the headers that adds a track.
    AddTrack,
    /// A take lane of an audio clip, at a clip time.
    Take {
        /// The placement.
        placement: PlacementId,
        /// Its clip.
        clip: ClipId,
        /// Index of the take.
        take: u16,
        /// Clip time under the point.
        at: Ticks,
    },
    /// An audio clip's fade handle.
    Fade {
        /// The placement.
        placement: PlacementId,
        /// Its clip.
        clip: ClipId,
        /// The fade out (else the fade in).
        out: bool,
    },
    /// The dice in a region's header: hold them, or let them roll.
    Dice(ClipId),
    /// The left or right edge of a clip placement: drag to trim it.
    ClipEdge {
        /// The placement.
        placement: PlacementId,
        /// Its clip.
        clip: ClipId,
        /// The right edge (else the left).
        right: bool,
    },
    /// A toolbar button.
    Tool(Tool),
    /// A track header's automation button: show, hide or start its lanes.
    AutoToggle(TrackId),
    /// A lane header's +: add the track's next lane.
    LaneAdd(TrackId),
    /// A lane header's ×: remove the lane.
    LaneRemove(LaneId),
    /// An automation breakpoint.
    AutoPoint {
        /// Its curve.
        at: CurveAt,
        /// Its index in the curve.
        index: usize,
    },
    /// A block in a module's row.
    Block(BlockAt),
    /// The left or right edge of a block: drag to make it longer or shorter.
    BlockEdge {
        /// The block.
        at: BlockAt,
        /// The right edge (else the left).
        right: bool,
    },
    /// A module's row without a block there, at a tick.
    BlockRow(ModuleId, Ticks),
    /// A module row header's ×: no row, so that it is always on.
    RowRemove(ModuleId),
    /// Empty space in an automation lane (a return's or master's row may
    /// have no lane yet: it drives the track's gain).
    AutoLane {
        /// The track.
        track: TrackId,
        /// The curve, if its lane exists.
        at: Option<CurveAt>,
        /// Tick under the point.
        tick: Ticks,
        /// Height under the point, 0–1.
        pos: f64,
    },
    /// Empty timeline on a row, at a tick.
    Lane(TrackId, Ticks),
    /// The ruler, at a tick.
    Ruler(Ticks),
    /// A song section in the ruler's section lane; `edge` is its right
    /// edge (drag to resize).
    Section {
        /// The section.
        id: SectionId,
        /// The right edge.
        edge: bool,
    },
    /// Empty section lane, at a tick.
    SectionLane(Ticks),
    /// The loop strip at the top of the ruler: a part of the loop brace (or
    /// empty strip, to draw a new loop), at a tick.
    LoopStrip(LoopPart, Ticks),
    /// A slot or scene in the clip launcher beside the timeline.
    Session(SessionHit),
    /// The bottom edge of a row's header: drag to make the row taller or
    /// shorter (double-click: back to the default).
    RowEdge(RowSize),
    /// Nothing.
    Nothing,
}

/// The arrange view laid out in a rectangle. Pure geometry: no drawing, so
/// hit testing and tests work without a GPU.
#[derive(Debug, Clone)]
pub struct ArrangeLayout {
    /// The whole tile.
    pub bounds: Rect,
    /// The track header column (below the ruler).
    pub headers: Rect,
    /// The ruler.
    pub ruler: Rect,
    /// The timeline (below the ruler).
    pub timeline: Rect,
    /// Rows, top to bottom.
    pub rows: Vec<Row>,
    /// Visible clip placements.
    pub clips: Vec<ClipBox>,
    /// Take lanes of visible audio clip placements.
    pub takes: Vec<TakeBox>,
    /// The toolbar's buttons.
    pub tools: Vec<(Tool, Rect)>,
    /// The column of arrows back to the arrangement (below the ruler).
    pub gutter: Rect,
    /// The arrow for the whole song, above the column.
    pub back_all: Rect,
    /// The button that adds a track, above the headers.
    pub add_track: Rect,
    /// Width of a scene's column.
    pub slot_w: f64,
    /// The regions behind the module rows.
    pub regions: Vec<RegionBox>,
    /// Visible blocks in the module rows.
    pub blocks: Vec<BlockBox>,
    /// Visible automation: a lane's curve, or a knob's in each region.
    pub autos: Vec<AutoBox>,
    /// The clip launcher beside the timeline, when shown (below the ruler).
    pub launcher: Option<Rect>,
    /// The section lane in the ruler.
    pub section_lane: Rect,
    /// Visible song sections in the section lane.
    pub sections: Vec<(SectionId, Rect)>,
    /// The launcher's scene heads, in the ruler band.
    pub scene_heads: Vec<(SceneId, Rect)>,
    /// The launcher's "+ scene" head after the last scene.
    pub add_scene: Option<Rect>,
    /// The launcher's "stop all" button, in the ruler band.
    pub stop_all: Option<Rect>,
    /// The vertical scroll it was laid out at: the state's, as far as there
    /// are rows.
    pub scroll_y: f64,
    /// Without the timeline: what stands in the space beside the launcher,
    /// a button that brings the timeline back.
    pub show_timeline: Option<Rect>,
    origin: Ticks,
    px_per_tick: f64,
}

/// A curve of automation on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoBox {
    /// The track.
    pub track: TrackId,
    /// The curve (a return's or master's row shows one before it exists).
    pub at: Option<CurveAt>,
    /// What it drives.
    pub target: ParamTarget,
    /// The timeline part of its row, or of one time round a region.
    pub rect: Rect,
    /// Its breakpoints on screen.
    pub points: Vec<Point>,
}

/// What part of the loop brace a press in the loop strip grabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopPart {
    /// Its start edge.
    Start,
    /// Its end edge.
    End,
    /// The brace between them: drag to move the loop.
    Body,
    /// Outside it: drag to draw a new loop.
    New,
}

/// Height of the loop strip in the ruler, below the section lane.
pub const LOOP_STRIP_H: f64 = 10.0;

/// How close to a breakpoint a press grabs it, in px.
pub const POINT_GRAB: f64 = 6.0;

/// How close to a clip's edge a press trims it, in px.
pub const EDGE_GRAB: f64 = 6.0;

/// How far outside a clip its edge still grabs, in px (where no other clip is).
pub const EDGE_GRAB_OUT: f64 = 4.0;

/// How close to a header's bottom edge a press resizes its row, in px.
pub const ROW_EDGE_GRAB: f64 = 4.0;

/// The buttons in the song view's toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// What launches wait for (with the launcher shown).
    Launch,
    /// Shows or hides the launcher.
    Launcher,
    /// Shows or hides the timeline.
    Timeline,
    /// The grid clip edits snap to (with the timeline shown).
    Snap,
    /// Zooms time out.
    ZoomOut,
    /// Fits the song in the timeline, tracks at their default heights.
    Fit,
    /// Zooms time in.
    ZoomIn,
}

/// The toolbar of a song view at `bounds`, right to left: the timeline's
/// zoom and snap, what shows, and the launcher's quantization.
pub fn tools(bounds: Rect, launcher: bool, timeline: bool) -> Vec<(Tool, Rect)> {
    let cy = bounds.y0 + TOOLBAR_H / 2.0;
    // words before the two menus, where there is room for them
    let word = if bounds.width() >= 560.0 { 1.0 } else { 0.0 };
    let mut out = Vec::new();
    let mut x = bounds.x1 - 6.0;
    let mut put = |t: Tool, w: f64, gap: f64| {
        out.push((t, Rect::new(x - w, cy - 10.0, x, cy + 10.0)));
        x -= w + gap;
    };
    if timeline {
        put(Tool::ZoomIn, 24.0, 0.0);
        put(Tool::Fit, 32.0, 0.0);
        put(Tool::ZoomOut, 24.0, 12.0);
        put(Tool::Snap, 64.0, 12.0 + 38.0 * word);
    }
    put(Tool::Timeline, 26.0, 0.0);
    put(Tool::Launcher, 26.0, 12.0);
    if launcher {
        put(Tool::Launch, 70.0, 0.0);
    }
    out
}

/// Width of a scene column in the launcher beside the timeline.
pub const SLOT_W: f64 = 84.0;
/// Widest a scene column gets when the launcher has the view to itself.
pub const SLOT_W_MAX: f64 = 220.0;
/// Width of the button that brings a hidden timeline back.
const SHOW_W: f64 = 124.0;
/// Width of the column after the scenes: stop all, and a new scene.
pub const ADD_W: f64 = 26.0;

/// Default height of the clip part of a track row.
pub const TRACK_H: f64 = 56.0;

fn row_height(kind: RowKind) -> f64 {
    match kind {
        RowKind::Track => TRACK_H,
        RowKind::Group => 30.0,
        RowKind::Return | RowKind::Vca | RowKind::Master => 30.0,
        RowKind::Lane(_) => 42.0,
        RowKind::Module(_) => 26.0,
    }
}

impl ArrangeLayout {
    /// Lays out `doc` in `bounds`.
    pub fn new(doc: &Document, st: &ArrangeState, bounds: Rect) -> ArrangeLayout {
        let top = bounds.y0 + TOOLBAR_H;
        let hx = bounds.x0 + HEADER_W;
        // the launcher takes up to half the width beside the headers, or
        // all of it when the timeline is hidden
        let room = (bounds.x1 - hx - GUTTER_W).max(0.0);
        let n = doc.scenes.len() as f64;
        let slot_w = if st.timeline { SLOT_W } else { ((room - ADD_W) / n.max(1.0)).floor().clamp(SLOT_W, SLOT_W_MAX) };
        let lw = if st.launcher { (n * slot_w + ADD_W).min(if st.timeline { room * 0.5 } else { room }) } else { 0.0 };
        let gutter = Rect::new(hx + lw, top + RULER_H, hx + lw + GUTTER_W, bounds.y1);
        let tx = if st.timeline { gutter.x1 } else { bounds.x1 };
        let ruler = Rect::new(tx, top, bounds.x1, top + RULER_H);
        let headers = Rect::new(bounds.x0, top + RULER_H, hx, bounds.y1);
        let timeline = Rect::new(tx, top + RULER_H, bounds.x1, bounds.y1);
        let launcher = st.launcher.then(|| Rect::new(hx, top + RULER_H, hx + lw, bounds.y1));
        // scenes scroll sideways when they do not fit
        let launch_x = st.launch_x.clamp(0.0, (n * slot_w + ADD_W - lw).max(0.0));
        let scene_heads: Vec<_> = if st.launcher {
            let head = |i: usize| {
                let x = hx + i as f64 * slot_w - launch_x;
                Rect::new(x, top + SECTION_H, x + slot_w - 1.0, top + RULER_H - 1.0)
            };
            doc.scenes.iter().enumerate().map(|(i, sc)| (sc.id, head(i))).collect()
        } else {
            Vec::new()
        };
        // what is left beside the launcher says that the timeline is hidden
        let space = Rect::new(gutter.x1, gutter.y0, bounds.x1, bounds.y1);
        let show_timeline = (!st.timeline && space.width() >= SHOW_W + 16.0)
            .then(|| Rect::from_center_size(space.center(), (SHOW_W, 24.0)));
        let corner = |y0: f64, y1: f64| launcher.map(|l| Rect::new(l.x1 - ADD_W, top + y0, l.x1 - 1.0, top + y1));
        let px_per_tick = st.px_per_bar / (PPQ * 4) as f64;
        let mut rows = Vec::new();
        let mut y = timeline.y0 - st.scroll_y;
        let depth = |t: TrackId| {
            let mut d = 0;
            let mut p = doc.tracks[&t].parent;
            while let Some(q) = p {
                d += 1;
                p = doc.tracks[&q].parent;
            }
            d
        };
        let hidden = |t: TrackId| {
            let mut p = doc.tracks[&t].parent;
            while let Some(q) = p {
                if st.collapsed.contains(&q) {
                    return true;
                }
                p = doc.tracks[&q].parent;
            }
            false
        };
        let order = doc.tracks_in_order();
        let main = order.iter().filter(|t| !doc.tracks[t].kind.top_level());
        let of = |k: TrackKind| order.iter().filter(move |t| doc.tracks[t].kind == k);
        let tail = of(TrackKind::Return).chain(of(TrackKind::Vca)).chain([&doc.master]);
        for &t in main.chain(tail) {
            if hidden(t) {
                continue;
            }
            let kind = match doc.tracks[&t].kind {
                TrackKind::Track => RowKind::Track,
                TrackKind::Group => RowKind::Group,
                TrackKind::Return => RowKind::Return,
                TrackKind::Vca => RowKind::Vca,
                TrackKind::Master => RowKind::Master,
            };
            let lanes = if kind == RowKind::Track { take_lanes(doc, t) } else { 0 };
            let clip_h = st.height(t, kind);
            let h = clip_h + if lanes > 0 { lanes as f64 * TAKE_H + 4.0 } else { 0.0 };
            rows.push(Row { track: t, kind, y, h, depth: depth(t), clip_h });
            y += h;
            if matches!(kind, RowKind::Track | RowKind::Group) && !st.hidden_lanes.contains(&t) {
                for m in crate::blockrow::rows(doc, t) {
                    let k = RowKind::Module(m);
                    let h = st.height(t, k);
                    rows.push(Row { track: t, kind: k, y, h, depth: depth(t), clip_h: h });
                    y += h;
                }
                for l in crate::automation::track_lanes(doc, t) {
                    {
                        let k = RowKind::Lane(l.id);
                        let h = st.height(t, k);
                        rows.push(Row { track: t, kind: k, y, h, depth: depth(t), clip_h: h });
                        y += h;
                    }
                }
            }
        }
        // never scrolled past the last row (and a track's height of room)
        let all = y + st.scroll_y - timeline.y0;
        let scroll_y = st.scroll_y.min(all + TRACK_H - timeline.height()).max(0.0);
        for r in &mut rows {
            r.y += st.scroll_y - scroll_y;
        }
        let mut layout = ArrangeLayout {
            bounds,
            headers,
            ruler,
            timeline,
            rows,
            clips: Vec::new(),
            takes: Vec::new(),
            tools: tools(bounds, st.launcher, st.timeline),
            gutter,
            back_all: Rect::new(gutter.x0, top, gutter.x1, top + RULER_H),
            add_track: Rect::new(bounds.x0, top, hx, top + RULER_H),
            slot_w,
            regions: Vec::new(),
            blocks: Vec::new(),
            autos: Vec::new(),
            launcher,
            section_lane: Rect::new(ruler.x0, ruler.y0, ruler.x1, ruler.y0 + SECTION_H),
            sections: Vec::new(),
            add_scene: corner(SECTION_H, RULER_H - 1.0),
            stop_all: corner(0.0, SECTION_H),
            scene_heads,
            scroll_y,
            show_timeline,
            origin: st.origin,
            px_per_tick,
        };
        layout.sections = doc
            .sections
            .iter()
            .map(|sc| {
                let r = layout.section_lane;
                (sc.id, Rect::new(layout.x_of(sc.start), r.y0, layout.x_of(sc.end()), r.y1))
            })
            .filter(|(_, r)| r.x1 > ruler.x0 && r.x0 < ruler.x1)
            .collect();
        let mut clips = Vec::new();
        let mut takes = Vec::new();
        for p in doc.placements.values().filter(|_| st.timeline) {
            let Some(c) = doc.clips.get(&p.clip) else { continue };
            let track = match st.drag_rows {
                0 => Some(c.track),
                n if st.selection.contains(&p.id) => crate::arrange_edit::track_offset(doc, c.track, n),
                _ => Some(c.track),
            };
            let Some(row) = layout.rows.iter().find(|r| Some(r.track) == track && r.kind == RowKind::Track) else {
                continue;
            };
            let x0 = layout.x_of(p.start);
            let x1 = layout.x_of(p.start + p.length);
            if x1 <= timeline.x0 || x0 >= timeline.x1 {
                continue;
            }
            let lanes = take_lanes(doc, row.track);
            // edge to edge: a hairline to the row below and the clip after
            let bottom = if lanes > 0 { row.y + row.clip_h - 1.0 } else { row.y + row.h - 1.0 };
            let rect = Rect::new(x0, row.y, (x1 - 1.0).max(x0 + 1.0), bottom);
            let fades = c.audio.as_ref().map(|a| {
                // a fade ends where its length in clip time falls on the timeline
                let fin = layout.x_of(p.start + a.fade_in - p.offset).clamp(rect.x0, rect.x1);
                let fout = layout.x_of(p.start + (c.length - a.fade_out) - p.offset).clamp(rect.x0, rect.x1);
                (Point::new(fin, rect.y0 + 3.0), Point::new(fout, rect.y0 + 3.0))
            });
            clips.push(ClipBox { placement: p.id, clip: c.id, rect, fades });
            if let Some(a) = &c.audio {
                for (i, _) in a.takes.iter().enumerate().take(lanes) {
                    let y = row.y + row.clip_h + i as f64 * TAKE_H;
                    takes.push(TakeBox {
                        placement: p.id,
                        clip: c.id,
                        take: i as u16,
                        rect: Rect::new(rect.x0, y, rect.x1, y + TAKE_H - 1.0),
                        origin: p.start - p.offset,
                    });
                }
            }
        }
        for r in layout.rows.iter().filter(|_| st.timeline) {
            let RowKind::Module(m) = r.kind else { continue };
            let rect = Rect::new(timeline.x0, r.y, timeline.x1, r.y + r.h - 1.0);
            let (regions, blocks) = crate::blockrow::boxes(doc, &layout, r.track, m, rect);
            layout.regions.extend(regions);
            layout.blocks.extend(blocks);
        }
        let mut autos = Vec::new();
        for r in &layout.rows {
            let (lane, target) = match r.kind {
                RowKind::Lane(id) => match doc.lanes.get(&id) {
                    Some(l) => (Some(id), l.target.clone()),
                    None => continue,
                },
                RowKind::Return | RowKind::Vca | RowKind::Master => {
                    let target = ParamTarget::Gain(r.track);
                    (crate::automation::lane_of(doc, &target).map(|l| l.id), target)
                }
                _ => continue,
            };
            let y = r.y..r.y + r.h - 1.0;
            let curve = |at: Option<CurveAt>, x0: f64, x1: f64| {
                let rect = Rect::new(x0, y.start, x1, y.end);
                let spot = |q: &Breakpoint| {
                    let pos = crate::automation::pos_of(doc, &target, q.value);
                    Point::new(layout.x_of(q.tick), crate::automation::y_of(rect, pos))
                };
                let points = at.map(|at| at.points(doc).iter().map(spot).collect()).unwrap_or_default();
                AutoBox { track: r.track, at, target: target.clone(), rect, points }
            };
            if let Some(lane) = lane.filter(|_| crate::automation::in_regions(doc, &target)) {
                if st.timeline {
                    for round in crate::automation::rounds(doc, r.track) {
                        let (x0, x1) = (layout.x_of(round.start), layout.x_of(round.end));
                        if x1 > timeline.x0 && x0 < timeline.x1 {
                            autos.push(curve(Some(CurveAt { lane, round: Some(round) }), x0, x1 - 1.0));
                        }
                    }
                }
            } else {
                autos.push(curve(lane.map(|lane| CurveAt { lane, round: None }), timeline.x0, timeline.x1));
            }
        }
        layout.autos = autos;
        // clips being dragged to another track draw over what is there
        let lifted = |c: &ClipBox| st.drag_rows != 0 && st.selection.contains(&c.placement);
        clips.sort_by(|a, b| lifted(a).cmp(&lifted(b)).then(a.rect.x0.total_cmp(&b.rect.x0)));
        layout.clips = clips;
        layout.takes = takes;
        layout
    }

    /// What part of the loop brace is at screen x (the edges grab a few px
    /// either side; a loop that is off still shows its brace dimmed).
    pub fn loop_part(&self, doc: &Document, x: f64) -> LoopPart {
        let lr = doc.loop_range;
        let (x0, x1) = (self.x_of(lr.start), self.x_of(lr.end));
        let grab = EDGE_GRAB.min((x1 - x0) / 3.0);
        if (x - x0).abs() <= grab {
            LoopPart::Start
        } else if (x - x1).abs() <= grab {
            LoopPart::End
        } else if x > x0 && x < x1 {
            LoopPart::Body
        } else {
            LoopPart::New
        }
    }

    /// The clip tracks covered by rows from screen y `a` to `b` (a group's
    /// row covers its tracks).
    pub fn tracks_between(&self, doc: &Document, a: f64, b: f64) -> BTreeSet<TrackId> {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let mut out = BTreeSet::new();
        for r in self.rows.iter().filter(|r| r.y + r.h > lo && r.y <= hi) {
            match r.kind {
                RowKind::Track => {
                    out.insert(r.track);
                }
                RowKind::Group => {
                    // a folded group's row stands for its tracks
                    out.extend(doc.tracks_in_order().into_iter().filter(|t| {
                        doc.tracks[t].kind == TrackKind::Track
                            && doc.is_within(*t, r.track)
                            && !self.rows.iter().any(|x| x.track == *t)
                    }));
                }
                _ => {}
            }
        }
        out
    }

    /// Screen x of a tick.
    pub fn x_of(&self, t: Ticks) -> f64 {
        self.timeline.x0 + (t.0 - self.origin.0) as f64 * self.px_per_tick
    }

    /// Fractional tick at a screen x.
    pub fn tick_at_f(&self, x: f64) -> f64 {
        self.origin.0 as f64 + (x - self.timeline.x0) / self.px_per_tick
    }

    /// Screen x of a fractional tick.
    pub fn x_of_f(&self, t: f64) -> f64 {
        self.timeline.x0 + (t - self.origin.0 as f64) * self.px_per_tick
    }

    /// Tick at a screen x.
    pub fn tick_at(&self, x: f64) -> Ticks {
        Ticks(self.origin.0 + ((x - self.timeline.x0) / self.px_per_tick).round() as i64)
    }

    /// The row at screen height `y`.
    pub fn row_at(&self, y: f64) -> Option<&Row> {
        self.rows.iter().find(|r| y >= r.y && y < r.y + r.h)
    }

    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> Hit {
        self.hit_with(None, pt)
    }

    /// The session slot rectangle of scene column `i` on `row`.
    pub fn slot_rect(&self, row: &Row, i: usize) -> Option<Rect> {
        self.launcher?;
        let (_, head) = self.scene_heads.get(i)?;
        Some(Rect::new(head.x0, row.y, head.x1, row.y + row.clip_h - 1.0))
    }

    /// The part of the launcher its scenes scroll in (from the ruler band down).
    pub fn scenes_view(&self) -> Option<Rect> {
        self.launcher.map(|l| Rect::new(l.x0, self.back_all.y0, l.x1 - ADD_W, l.y1))
    }

    /// What is under `pt`; with `doc`, the launcher's slots resolve to their clips.
    pub fn hit_with(&self, doc: Option<&Document>, pt: Point) -> Hit {
        if let Some((t, _)) = self.tools.iter().find(|(_, r)| r.contains(pt)) {
            return Hit::Tool(*t);
        }
        if self.show_timeline.is_some_and(|r| r.contains(pt)) {
            return Hit::Tool(Tool::Timeline);
        }
        if self.add_track.contains(pt) {
            return Hit::AddTrack;
        }
        if self.back_all.contains(pt) {
            return Hit::Back(None);
        }
        if self.gutter.contains(pt) {
            return match self.row_at(pt.y) {
                Some(Row { track, kind: RowKind::Track | RowKind::Group, .. }) => Hit::Back(Some(*track)),
                _ => Hit::Nothing,
            };
        }
        let scenes = self.scenes_view().is_some_and(|r| r.contains(pt));
        if let Some((s, r)) = self.scene_heads.iter().find(|(_, r)| scenes && r.contains(pt)) {
            let play = pt.x < r.x0 + crate::session::PLAY_W;
            return Hit::Session(if play { SessionHit::Scene(*s) } else { SessionHit::SceneName(*s) });
        }
        if self.add_scene.is_some_and(|r| r.contains(pt)) {
            return Hit::Session(SessionHit::AddScene);
        }
        if self.stop_all.is_some_and(|r| r.contains(pt)) {
            return Hit::Session(SessionHit::StopAll);
        }
        if let (Some(l), Some(doc)) = (self.launcher, doc)
            && l.contains(pt)
        {
            let Some(row) = self.row_at(pt.y).filter(|_| scenes) else { return Hit::Nothing };
            let Some((i, (scene, _))) =
                self.scene_heads.iter().enumerate().find(|(_, (_, h))| (h.x0..h.x1).contains(&pt.x))
            else {
                return Hit::Nothing;
            };
            let Some(cell) = self.slot_rect(row, i).filter(|c| c.contains(pt)) else { return Hit::Nothing };
            return Hit::Session(match row.kind {
                RowKind::Group => SessionHit::Group(row.track, *scene),
                RowKind::Track => match doc.slots.get(&(*scene, row.track)) {
                    Some(c) if pt.x < cell.x0 + crate::session::PLAY_W => SessionHit::Launch(row.track, *scene, *c),
                    Some(c) if on_dice(doc, *c, cell, pt) => SessionHit::Dice(*c),
                    Some(c) => SessionHit::Select(*scene, *c),
                    None if session_records(doc, row.track) => SessionHit::Record(row.track, *scene),
                    None => SessionHit::Stop(row.track, *scene),
                },
                _ => SessionHit::Nothing,
            });
        }
        if self.ruler.contains(pt) {
            if let Some(doc) = doc
                && (self.section_lane.y1..self.section_lane.y1 + LOOP_STRIP_H).contains(&pt.y)
            {
                return Hit::LoopStrip(self.loop_part(doc, pt.x), self.tick_at(pt.x));
            }
            if self.section_lane.contains(pt) {
                if let Some((id, r)) = self.sections.iter().rev().find(|(_, r)| pt.x >= r.x0 && pt.x <= r.x1 + 3.0) {
                    let edge = pt.x >= r.x1 - EDGE_GRAB.min(r.width() / 4.0);
                    return Hit::Section { id: *id, edge };
                }
                return Hit::SectionLane(self.tick_at(pt.x));
            }
            return Hit::Ruler(self.tick_at(pt.x));
        }
        for c in self.clips.iter().rev() {
            if let Some((fin, fout)) = c.fades {
                let near = |h: Point| (pt.x - h.x).abs() <= 6.0 && (pt.y - h.y).abs() <= 6.0;
                // the fade out wins when both handles sit together at a short clip's end
                if near(fout) {
                    return Hit::Fade { placement: c.placement, clip: c.clip, out: true };
                }
                if near(fin) {
                    return Hit::Fade { placement: c.placement, clip: c.clip, out: false };
                }
            }
        }
        if let Some(c) = self.clips.iter().rev().find(|c| c.rect.contains(pt)) {
            if doc.is_some_and(|doc| on_dice(doc, c.clip, c.rect, pt)) {
                return Hit::Dice(c.clip);
            }
            // the outer few pixels of a clip trim it; a narrow clip keeps its middle to move it
            let grab = (c.rect.width() / 4.0).min(EDGE_GRAB);
            if pt.x <= c.rect.x0 + grab {
                return Hit::ClipEdge { placement: c.placement, clip: c.clip, right: false };
            }
            if pt.x >= c.rect.x1 - grab {
                return Hit::ClipEdge { placement: c.placement, clip: c.clip, right: true };
            }
            return Hit::Clip { placement: c.placement, clip: c.clip };
        }
        // just outside a clip, its edge still grabs (as the loop brace's do)
        let outside = |c: &&ClipBox| pt.y >= c.rect.y0 && pt.y <= c.rect.y1;
        if let Some(c) =
            self.clips.iter().rev().filter(outside).find(|c| pt.x > c.rect.x1 && pt.x <= c.rect.x1 + EDGE_GRAB_OUT)
        {
            return Hit::ClipEdge { placement: c.placement, clip: c.clip, right: true };
        }
        if let Some(c) =
            self.clips.iter().rev().filter(outside).find(|c| pt.x < c.rect.x0 && pt.x >= c.rect.x0 - EDGE_GRAB_OUT)
        {
            return Hit::ClipEdge { placement: c.placement, clip: c.clip, right: false };
        }
        if let Some(k) = self.takes.iter().rev().find(|k| k.rect.contains(pt)) {
            return Hit::Take { placement: k.placement, clip: k.clip, take: k.take, at: self.tick_at(pt.x) - k.origin };
        }
        if let Some(b) = self.blocks.iter().rev().find(|b| b.rect.contains(pt)) {
            return match crate::blockrow::edge_at(b, pt.x) {
                Some(right) => Hit::BlockEdge { at: b.at, right },
                None => Hit::Block(b.at),
            };
        }
        if let Some(a) = self.autos.iter().find(|a| a.rect.contains(pt)) {
            if let Some(at) = a.at
                && let Some(index) = a.points.iter().position(|q| (*q - pt).hypot() <= POINT_GRAB)
            {
                return Hit::AutoPoint { at, index };
            }
            let pos = crate::automation::pos_at(a.rect, pt.y);
            return Hit::AutoLane { track: a.track, at: a.at, tick: self.tick_at(pt.x), pos };
        }
        if self.headers.contains(pt)
            && let Some(r) = self.rows.iter().find(|r| (pt.y - (r.y + r.h)).abs() <= ROW_EDGE_GRAB)
        {
            return Hit::RowEdge(r.size());
        }
        let Some(row) = self.rows.iter().find(|r| pt.y >= r.y && pt.y < r.y + r.h) else { return Hit::Nothing };
        if self.headers.contains(pt) {
            let hc = header_controls(row, self.headers);
            let t = row.track;
            let inside = |r: Option<Rect>| r.is_some_and(|r| r.contains(pt));
            for (r, hit) in [
                (hc.fold, Hit::Fold(t)),
                (hc.mute, Hit::Mute(t)),
                (hc.solo, Hit::Solo(t)),
                (hc.arm, Hit::Arm(t)),
                (hc.auto, Hit::AutoToggle(t)),
                (hc.volume, Hit::Volume(t)),
                (hc.pan, Hit::Pan(t)),
                (hc.lane_add, Hit::LaneAdd(t)),
            ] {
                if inside(r) {
                    return hit;
                }
            }
            match row.kind {
                RowKind::Lane(id) if inside(hc.lane_remove) => return Hit::LaneRemove(id),
                RowKind::Module(id) if inside(hc.lane_remove) => return Hit::RowRemove(id),
                _ => {}
            }
            return Hit::Header(t);
        }
        if let (true, RowKind::Module(m)) = (self.timeline.contains(pt), row.kind) {
            return Hit::BlockRow(m, self.tick_at(pt.x));
        }
        if self.timeline.contains(pt) {
            return Hit::Lane(row.track, self.tick_at(pt.x));
        }
        Hit::Nothing
    }
}

/// The controls in a header.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HeaderControls {
    /// A group's chevron.
    pub fold: Option<Rect>,
    /// Mute.
    pub mute: Option<Rect>,
    /// Solo.
    pub solo: Option<Rect>,
    /// Record arm.
    pub arm: Option<Rect>,
    /// The automation button: show, hide or start the track's lanes.
    pub auto: Option<Rect>,
    /// The volume, in dB.
    pub volume: Option<Rect>,
    /// The pan.
    pub pan: Option<Rect>,
    /// The level meter, upright at the header's right edge.
    pub meter: Option<Rect>,
    /// A lane header's add-lane button.
    pub lane_add: Option<Rect>,
    /// A lane header's remove-lane button.
    pub lane_remove: Option<Rect>,
}

/// Width of the level meter at a header's right edge.
pub const METER_W: f64 = 9.0;
/// How far each group inside a group is set in: the width its rail takes.
pub const RAIL_W: f64 = 7.0;

/// The header controls of `row` in the header column `headers`: mute, solo,
/// arm and automation as icons, volume and pan as numbers to drag under
/// them, and the level beside them. A low row keeps the icons only.
pub fn header_controls(row: &Row, headers: Rect) -> HeaderControls {
    let y0 = row.y;
    let x1 = headers.x1 - METER_W - 5.0;
    let icon = |k: f64, cy: f64| {
        let x = x1 - (4.0 - k) * 20.0;
        Some(Rect::new(x, cy - 9.0, x + 20.0, cy + 9.0))
    };
    let num = |x0: f64, x1: f64, cy: f64| Some(Rect::new(x0, cy - 8.0, x1, cy + 8.0));
    let meter = Some(Rect::new(headers.x1 - METER_W, y0, headers.x1, y0 + row.clip_h - 1.0));
    let (one, two) = row.lines();
    let mut hc = HeaderControls::default();
    match row.kind {
        RowKind::Track => {
            hc = HeaderControls {
                mute: icon(0.0, one),
                solo: icon(1.0, one),
                arm: icon(2.0, one),
                auto: icon(3.0, one),
                meter,
                ..hc
            };
            if let Some(cy) = two {
                hc.volume = num(x1 - 78.0, x1 - 36.0, cy);
                hc.pan = num(x1 - 34.0, x1, cy);
            }
        }
        RowKind::Group | RowKind::Return | RowKind::Vca | RowKind::Master => {
            if row.kind == RowKind::Group {
                let x = headers.x0 + RAIL_W * row.depth as f64;
                hc.fold = Some(Rect::new(x, y0, x + 25.0, y0 + row.clip_h - 1.0));
            }
            if row.kind != RowKind::Master {
                hc.mute = icon(0.0, one);
                hc.solo = icon(1.0, one);
            }
            match two {
                // room for a second line: as a track's header
                Some(cy) => {
                    hc.volume = num(x1 - 78.0, x1 - 36.0, cy);
                    hc.pan = (row.kind != RowKind::Vca).then(|| num(x1 - 34.0, x1, cy)).flatten();
                    hc.auto = (row.kind == RowKind::Group).then(|| icon(3.0, one)).flatten();
                }
                None => hc.volume = num(x1 - 39.0, x1, one),
            }
            hc.meter = meter.filter(|_| row.kind != RowKind::Vca);
        }
        RowKind::Lane(_) => {
            hc.lane_add = icon(2.0, y0 + row.h / 2.0);
            hc.lane_remove = icon(3.0, y0 + row.h / 2.0);
        }
        RowKind::Module(_) => hc.lane_remove = icon(3.0, y0 + row.h / 2.0),
    }
    hc
}

fn track_label(doc: &Document, t: &Track) -> String {
    match t.kind {
        TrackKind::Track => {
            let ins = t.instrument_zone.and_then(|g| sat_modules::instrument::label(doc, g));
            let audio = || doc.clips_on(t.id).any(|c| c.audio.is_some());
            let ins = ins.unwrap_or_else(|| if audio() { "audio" } else { "empty" }.into());
            if t.frozen.is_some() { format!("frozen · {ins}") } else { ins }
        }
        _ => String::new(),
    }
}

/// A header's icon button: no box, tinted in its colour while on.
pub(crate) fn icon_button(p: &mut Painter<'_>, th: &Theme, r: Option<Rect>, icon: Icon, on: Option<Rgba>) {
    let Some(r) = r else { return };
    if let Some(col) = on {
        p.rect(r.inset(-1.0), col.alpha(0.16));
    }
    icons::draw(p, icon, Rect::from_center_size(r.center(), (14.0, 14.0)), on.unwrap_or(th.c.text_secondary));
}

/// A header's number: volume or pan, dragged up and down.
pub(crate) fn number(p: &mut Painter<'_>, th: &Theme, r: Option<Rect>, text: &str, strong: bool) {
    let Some(r) = r else { return };
    p.rrect(r, 2.0, th.c.bg_control);
    let col = if strong { th.c.text_strong } else { th.c.text_secondary };
    p.text(r.center().x, r.center().y, text, &TextStyle::mono(10.5, col), Align::Center);
}

/// Pan as a header shows it: `c`, or how far to a side.
pub fn fmt_pan(pan: f32) -> String {
    let n = (pan * 100.0).round() as i32;
    match n {
        0 => "c".into(),
        n if n < 0 => format!("{}l", -n),
        n => format!("{n}r"),
    }
}

/// Every how many bars the ruler numbers one, for bars `w` px wide.
pub fn label_every(w: f64) -> i64 {
    let mut n = 1;
    while w * (n as f64) < 34.0 && n < 1024 {
        n *= 2;
    }
    n
}

/// The rails at the left of a track's rows: one for each group it is in
/// (outermost first), and for a group its own. A track in no group shows
/// its own colour.
fn rails(th: &Theme, doc: &Document, t: TrackId) -> Vec<Rgba> {
    let col = |t: &Track| th.track(t.color.0);
    let Some(track) = doc.tracks.get(&t) else { return Vec::new() };
    let mut out = Vec::new();
    if track.kind == TrackKind::Group || track.parent.is_none() {
        out.push(col(track));
    }
    let mut up = track.parent;
    while let Some(g) = up.and_then(|g| doc.tracks.get(&g)) {
        out.push(col(g));
        up = g.parent;
    }
    out.reverse();
    out
}

/// Draws the toolbar above the ruler.
fn draw_tools(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, l: &ArrangeLayout) -> f64 {
    let c = &th.c;
    let mut left = l.bounds.x1;
    for (t, r) in &l.tools {
        let cy = r.center().y;
        left = left.min(r.x0);
        let word = l.bounds.width() >= 560.0;
        let mut menu = |label: &str, before: &str| {
            p.rrect(*r, 2.0, c.bg_control);
            p.text(r.x0 + 7.0, cy, label, &TextStyle::mono(11.0, c.text_strong), Align::Left);
            let v = Rect::new(r.x1 - 16.0, cy - 5.0, r.x1 - 6.0, cy + 5.0);
            icons::draw(p, Icon::ChevronDown, v, c.text_secondary);
            if word {
                let st = TextStyle::mono(11.0, c.text_secondary);
                let w = p.text(r.x0 - 8.0, cy, before, &st, Align::Right);
                left = left.min(r.x0 - 8.0 - w);
            }
        };
        match t {
            Tool::Launch => menu(doc.launch_quant.label(), "launch"),
            Tool::Snap => menu(snap_label(st.snap), "snap"),
            Tool::Launcher | Tool::Timeline => {
                let (icon, on) =
                    if *t == Tool::Launcher { (Icon::Slots, st.launcher) } else { (Icon::Timeline, st.timeline) };
                if on {
                    p.rect(*r, c.bg_control);
                }
                let ink = if on { c.text_max } else { c.text_secondary };
                icons::draw(p, icon, Rect::from_center_size(r.center(), (14.0, 14.0)), ink);
            }
            Tool::ZoomOut | Tool::ZoomIn => {
                let icon = if *t == Tool::ZoomIn { Icon::Plus } else { Icon::Minus };
                icons::draw(p, icon, Rect::from_center_size(r.center(), (12.0, 12.0)), c.text_primary);
            }
            Tool::Fit => {
                p.text(r.center().x, cy, "fit", &TextStyle::mono(11.0, c.text_primary), Align::Center);
            }
        }
    }
    left
}

/// The column of arrows back to the arrangement: one for each track or
/// group that has left it, and one for the song at the top.
fn draw_gutter(p: &mut Painter<'_>, th: &Theme, doc: &Document, session: &SessionView, l: &ArrangeLayout) {
    let c = &th.c;
    let col = th.back();
    let arrow = |p: &mut Painter<'_>, r: Rect| {
        p.rect(r, col.alpha(0.14));
        icons::draw(p, Icon::BackToArrangement, Rect::from_center_size(r.center(), (13.0, 13.0)), col);
    };
    p.rect(l.back_all, c.bg_surface);
    if session.any_launcher() {
        arrow(p, l.back_all);
    }
    p.hline(l.back_all.x0, l.back_all.x1, l.back_all.y1 - 1.0, c.border_default);
    p.clip(l.gutter, |p| {
        p.rect(l.gutter, c.bg_base);
        for row in &l.rows {
            let r = Rect::new(l.gutter.x0, row.y, l.gutter.x1, row.y + row.h - 1.0);
            let on = match row.kind {
                RowKind::Track | RowKind::Group => session.away(doc, row.track),
                _ => false,
            };
            if on {
                arrow(p, r);
            }
            p.hline(r.x0, r.x1, r.y1, c.border_subtle);
        }
    });
    p.vline(l.gutter.x0 - 1.0, l.back_all.y0, l.gutter.y1, c.border_default);
    p.vline(l.gutter.x1 - 1.0, l.back_all.y0, l.gutter.y1, c.border_default);
}

/// Draws the arrange view.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    st: &ArrangeState,
    tr: &TransportView,
    sounds: &sat_disk::Pool,
    session: &SessionView,
    levels: &crate::mixer::Levels,
    l: &ArrangeLayout,
) {
    let c = &th.c;
    let b = l.bounds;
    crate::area::region(p, th, b);

    // toolbar: what is in the song, what shows, launch, snap and zoom
    let (_, hx) = crate::area::header(p, th, b);
    let tracks = doc.tracks.values().filter(|t| t.kind == TrackKind::Track).count();
    let end = doc.placements.values().map(|pl| pl.start + pl.length).max().unwrap_or(Ticks::ZERO);
    let meter = doc.meter_map().unwrap_or_default();
    let at = meter.bar_beat(end);
    let bars = at.bar + i64::from(at.beat > 0 || at.tick.0 > 0);
    let left = draw_tools(p, th, doc, st, l);
    crate::area::note(
        p,
        th,
        hx,
        b.y0 + TOOLBAR_H / 2.0,
        &format!("{} · {}", many(tracks as i64, "track"), many(bars, "bar")),
        left - 12.0 - hx,
    );

    // the button that adds a track, over the headers
    let at = l.add_track;
    p.rect(at, c.bg_surface);
    icons::draw(p, Icon::Plus, Rect::from_center_size((at.x0 + 17.0, at.center().y), (15.0, 15.0)), c.text_primary);
    p.text(at.x0 + 31.0, at.center().y, "track", &TextStyle::mono(12.0, c.text_primary), Align::Left);
    p.hline(at.x0, at.x1, at.y1 - 1.0, c.border_default);

    // timeline background, grid
    p.rect(Rect::new(l.gutter.x0, l.ruler.y0, b.x1, b.y1), c.bg_base);
    let first_bar = meter.bar_beat(l.tick_at(l.timeline.x0)).bar.max(0);
    let last_bar = meter.bar_beat(l.tick_at(l.timeline.x1)).bar + 1;
    p.clip(Rect::new(l.ruler.x0, l.ruler.y0, l.timeline.x1, l.timeline.y1), |p| {
        let lr = doc.loop_range;
        // ruler
        p.rect(l.ruler, c.bg_surface);
        p.hline(l.ruler.x0, l.ruler.x1, l.ruler.y1 - 1.0, c.border_default);
        {
            // the brace shows dimmed while the loop is off, so it can still be dragged
            let (x0, x1) = (l.x_of(lr.start), l.x_of(lr.end));
            let y = l.section_lane.y1;
            let col = if lr.enabled { c.text_max } else { c.text_disabled };
            p.rect(Rect::new(x0, y, x1, y + 3.0), col);
            for x in [x0, x1 - 2.0] {
                p.rect(Rect::new(x, y, x + 2.0, y + 8.0), col);
            }
        }
        if let Some(ts) = st.time_sel.as_ref().filter(|t| t.is_range()) {
            let (x0, x1) = (l.x_of(ts.start), l.x_of(ts.end));
            p.rect(Rect::new(x0, l.section_lane.y1, x1, l.ruler.y1 - 1.0), c.accent_primary.alpha(0.18));
        }
        draw_sections(p, th, doc, st, l);
        for bar in first_bar..=last_bar {
            let start = meter.bar_start(bar);
            let sig = meter.sig_at(start);
            let x = l.x_of(start);
            let w = l.x_of(start + sig.bar_len()) - x;
            let changes = bar > 0 && doc.meter.iter().any(|m| m.tick == start);
            let every = label_every(w);
            if bar % every == 0 || changes {
                p.vline(x, l.ruler.y1 - 15.0, l.ruler.y1, c.border_default);
                let st = TextStyle::mono(10.5, c.text_primary);
                let nw = p.text(x + 4.0, l.ruler.y1 - 9.0, &(bar + 1).to_string(), &st, Align::Left);
                if changes {
                    // where the metre changes, the new one beside the number
                    let text = format!("{}/{}", sig.num, sig.den);
                    let st = TextStyle::mono(9.5, c.accent_primary);
                    p.text(x + 9.0 + nw, l.ruler.y1 - 9.0, &text, &st, Align::Left);
                }
                p.vline(x, l.timeline.y0, l.timeline.y1, c.border_subtle);
            } else if w >= 6.0 {
                p.vline(x, l.timeline.y0, l.timeline.y1, th.tint(8));
            }
            // beats, once they are far enough apart to read
            if w >= 10.0 * sig.num as f64 {
                for beat in 1..sig.num as i64 {
                    let bx = l.x_of(start + Ticks(beat * sig.beat_len().0));
                    p.vline(bx, l.ruler.y1 - 4.0, l.ruler.y1, c.border_subtle);
                    p.vline(bx, l.timeline.y0, l.timeline.y1, th.tint(6));
                }
            }
        }
        // section boundaries run down the timeline
        for sc in doc.sections.iter() {
            for t in [sc.start, sc.end()] {
                let x = l.x_of(t);
                if x > l.timeline.x0 && x < l.timeline.x1 {
                    p.vline(x, l.timeline.y0, l.timeline.y1, th.tint(22));
                }
            }
        }
        if let Some(t) = st.section_drop {
            let x = l.x_of(t);
            p.rect(Rect::new(x - 1.0, l.section_lane.y0, x + 1.0, l.timeline.y1), c.accent_primary);
        }
        if let Some((scene, t)) = st.scene_drop {
            // the section it would make, over the ones that move on
            let len = crate::song::scene_len(doc, scene, t);
            let (x0, x1) = (l.x_of(t), l.x_of(t + len));
            p.rect(Rect::new(x0, l.timeline.y0, x1, l.timeline.y1), c.accent_primary.alpha(0.08));
            p.rect(Rect::new(x0 - 1.0, l.section_lane.y0, x0 + 1.0, l.timeline.y1), c.accent_primary);
        }
        // dim outside the loop
        if lr.enabled {
            let (x0, x1) = (l.x_of(lr.start), l.x_of(lr.end));
            for r in [
                Rect::new(l.timeline.x0, l.timeline.y0, x0, l.timeline.y1),
                Rect::new(x1, l.timeline.y0, l.timeline.x1, l.timeline.y1),
            ] {
                p.rect(r, th.shade(14));
            }
        }
    });

    // rows
    let rows_clip = Rect::new(b.x0, l.timeline.y0, b.x1, b.y1);
    p.clip(rows_clip, |p| {
        for row in &l.rows {
            if row.y + row.h < l.timeline.y0 || row.y > b.y1 {
                continue;
            }
            draw_row(p, th, doc, st, levels, l, row);
        }
    });
    // what lies on the timeline stays inside it: clips scrolled past its
    // left edge never reach the headers or the launcher
    let body = Rect::new(l.timeline.x0, l.timeline.y0, l.timeline.x1, b.y1);
    p.clip(body, |p| {
        let tempo = doc.tempo_map().ok();
        let shown = |r: Rect| r.y1 >= body.y0 && r.y0 <= body.y1;
        for cb in l.clips.iter().filter(|c| shown(c.rect)) {
            match (&doc.clips.get(&cb.clip).and_then(|c| c.audio.as_ref()), &tempo) {
                (Some(a), Some(tempo)) => draw_audio_clip(p, th, doc, st, l, cb, a, tempo, sounds),
                _ => draw_clip(p, th, doc, st, l, cb),
            }
        }
        if let Some(tempo) = &tempo {
            for k in l.takes.iter().filter(|k| shown(k.rect)) {
                draw_take(p, th, doc, l, k, tempo, sounds);
            }
        }
        draw_time_sel(p, th, st, l);
        // a track playing the session greys out its arrangement clips, and
        // their automation where the launched one's plays instead
        for cb in &l.clips {
            if doc.clips.get(&cb.clip).is_some_and(|c| session.following.contains(&c.track)) {
                p.rect(cb.rect, th.c.bg_base.alpha(0.6));
            }
        }
        for a in l.autos.iter().filter(|a| session.auto.contains(&a.track)) {
            p.rect(a.rect, th.c.bg_base.alpha(0.6));
        }
        // playhead
        let x = l.x_of(tr.playhead);
        if x >= l.timeline.x0 && x < l.timeline.x1 {
            p.vline(x, l.timeline.y0, l.timeline.y1, c.text_max);
        }
    });
    if l.launcher.is_some() {
        draw_launcher(p, th, doc, st, tr, session, l);
    }
    draw_gutter(p, th, doc, session, l);
    if let Some(r) = l.show_timeline {
        p.rrect(r, 2.0, c.bg_control);
        let icon = Rect::from_center_size((r.x0 + 15.0, r.center().y), (14.0, 14.0));
        icons::draw(p, Icon::Timeline, icon, c.text_primary);
        p.text(r.x0 + 29.0, r.center().y, "show timeline", &TextStyle::mono(11.0, c.text_primary), Align::Left);
    }
    let x = l.x_of(tr.playhead);
    if x >= l.timeline.x0 && x < l.timeline.x1 {
        p.vline(x, l.section_lane.y1, l.ruler.y1, c.text_max);
        let mut tri = vello::kurbo::BezPath::new();
        tri.move_to((x - 4.5, l.section_lane.y1));
        tri.line_to((x + 5.5, l.section_lane.y1));
        tri.line_to((x + 0.5, l.section_lane.y1 + 7.0));
        tri.close_path();
        p.path(&tri, c.text_max);
    }
    p.vline(l.headers.x1 - 1.0, l.ruler.y0, b.y1, c.border_default);
}

/// "1 track", "2 tracks".
fn many(n: i64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn draw_row(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    st: &ArrangeState,
    levels: &crate::mixer::Levels,
    l: &ArrangeLayout,
    row: &Row,
) {
    let c = &th.c;
    let t = &doc.tracks[&row.track];
    let tc = th.track(t.color.0);
    let hr = Rect::new(l.headers.x0, row.y, l.headers.x1, row.y + row.h);
    let lane = Rect::new(l.gutter.x1, row.y, l.timeline.x1, row.y + row.h);
    let selected = st.selected_track == Some(row.track) && !matches!(row.kind, RowKind::Lane(_) | RowKind::Module(_));
    let hc = header_controls(row, l.headers);
    let (one, two) = row.lines();
    let rails = rails(th, doc, row.track);
    // past the rails: a number or a chevron, then the name
    let mark = hr.x0 + 4.0 + RAIL_W * rails.len().saturating_sub(1) as f64;
    let name_x = mark + 22.0;
    let is_lane = matches!(row.kind, RowKind::Lane(_) | RowKind::Module(_));
    p.rect(hr, if selected { c.text_max.mix(c.bg_surface, 0.07) } else { c.bg_surface });

    let name = st.typing(Rename::Track(t.id)).unwrap_or_else(|| t.name.clone());
    let name_w = |to: Option<Rect>| to.map_or(hr.x1 - METER_W, |r| r.x0) - 4.0 - name_x;
    let style = TextStyle::sans(12.5, c.text_strong).medium();
    match row.kind {
        RowKind::Track => {
            let n = doc.tracks_in_order().into_iter().filter(|x| doc.tracks[x].kind == TrackKind::Track);
            let n = n.take_while(|x| *x != row.track).count() + 1;
            let ink = tc.mix(c.text_max, 0.75);
            let cy = row.y + row.clip_h.min(56.0) / 2.0;
            p.text(mark + 11.0, cy, &n.to_string(), &TextStyle::mono(10.0, ink), Align::Center);
            p.text_fit(name_x, one, &name, &style, name_w(hc.mute));
            if let Some(cy) = two {
                let st = TextStyle::sans(11.0, c.text_secondary);
                p.text_fit(name_x, cy, &track_label(doc, t), &st, name_w(hc.volume));
            }
            draw_take_names(p, th, doc, st, row, hr);
        }
        RowKind::Group => {
            let icon = if st.collapsed.contains(&row.track) { Icon::ChevronRight } else { Icon::ChevronDown };
            icons::draw(p, icon, Rect::from_center_size((mark + 11.0, one), (11.0, 11.0)), c.text_primary);
            // its name, then how many tracks and groups it holds
            let count = t.children.len().to_string();
            let small = TextStyle::mono(10.0, c.text_secondary);
            let room = name_w(hc.mute) - p.fonts.measure(&count, &small) as f64 - 5.0;
            let w = (p.fonts.measure(&name, &style) as f64).min(room.max(0.0));
            p.text_fit(name_x, one, &name, &style, room);
            p.text(name_x + w + 6.0, one, &count, &small, Align::Left);
        }
        RowKind::Return | RowKind::Vca | RowKind::Master => {
            let small = TextStyle::mono(10.0, c.text_secondary);
            match row.kind {
                RowKind::Return => {
                    let i = crate::mixer::returns(doc).iter().position(|x| *x == row.track).unwrap_or(0);
                    p.text(mark + 11.0, one, &crate::mixer::send_letter(i).to_string(), &small, Align::Center);
                }
                RowKind::Vca => icons::draw(
                    p,
                    Icon::Sliders,
                    Rect::from_center_size((mark + 11.0, one), (11.0, 11.0)),
                    c.text_secondary,
                ),
                _ => icons::draw(
                    p,
                    Icon::Pulse,
                    Rect::from_center_size((mark + 11.0, one), (11.0, 11.0)),
                    c.text_secondary,
                ),
            }
            let name = if row.kind == RowKind::Master { "master" } else { &name };
            p.text_fit(name_x, one, name, &style, name_w(hc.mute.or(hc.volume)));
        }
        RowKind::Module(_) => {}
        RowKind::Lane(id) => {
            let name = doc.lanes.get(&id).map_or_else(String::new, |x| crate::automation::lane_name(doc, &x.target));
            let st = TextStyle::mono(10.5, c.text_secondary);
            p.text_fit(name_x, hr.center().y, &name, &st, name_w(hc.lane_add));
            // + only while the track has a lane left to add
            let more = crate::automation::track_targets(doc, row.track)
                .iter()
                .filter_map(|(x, _)| x.as_ref())
                .any(|x| crate::automation::lane_of(doc, x).is_none());
            for (r, ic) in [(hc.lane_add.filter(|_| more), Icon::Plus), (hc.lane_remove, Icon::Close)] {
                if let Some(r) = r {
                    icons::draw(p, ic, Rect::from_center_size(r.center(), (10.0, 10.0)), c.text_secondary);
                }
            }
        }
    }

    if let RowKind::Module(id) = row.kind {
        let name = doc.modules.get(&id).map_or("", |m| m.name.as_str());
        p.text_fit(name_x, hr.center().y, name, &TextStyle::sans(11.5, c.text_primary), name_w(hc.lane_remove));
        if let Some(r) = hc.lane_remove.filter(|_| crate::blockrow::can_close(doc, id)) {
            icons::draw(p, Icon::Close, Rect::from_center_size(r.center(), (10.0, 10.0)), c.text_secondary);
        }
    }

    // what every kind of track shares: its icons, numbers and level
    if !is_lane {
        let muted = t.mixer.mute;
        let speaker = if muted { Icon::Muted } else { Icon::Speaker };
        icon_button(p, th, hc.mute, speaker, muted.then_some(c.accent_danger));
        icon_button(p, th, hc.solo, Icon::Headphones, t.mixer.solo.then_some(th.source));
        icon_button(p, th, hc.arm, if t.armed { Icon::Record } else { Icon::Ring }, t.armed.then_some(c.accent_danger));
        let lanes = (crate::automation::has_lanes(doc, t.id) || !crate::blockrow::rows(doc, t.id).is_empty())
            && !st.hidden_lanes.contains(&t.id);
        icon_button(p, th, hc.auto, Icon::Pulse, lanes.then_some(c.accent_primary));
        number(p, th, hc.volume, &crate::controls::fmt_db(t.mixer.gain_db), true);
        number(p, th, hc.pan, &fmt_pan(t.mixer.pan), t.mixer.pan != 0.0);
        if let Some(m) = hc.meter {
            p.vline(m.x0 - 1.0, hr.y0, hr.y1, c.border_subtle);
            crate::controls::slim_meter(p, th, m, &levels.tracks.get(&t.id).copied().unwrap_or_default());
        }
    }

    // the timeline part
    match row.kind {
        RowKind::Group => {
            // one bar per child track's placements, stacked
            let kids = crate::session::tracks_of(doc, row.track);
            let n = kids.len().max(1) as f64;
            let band = (row.clip_h - 3.0) / n;
            let h = (band - 1.0).clamp(1.0, 12.0);
            p.clip(lane.intersect(l.timeline), |p| {
                for (i, k) in kids.iter().enumerate() {
                    let y = row.y + 1.0 + band * i as f64;
                    let col = th.track(doc.tracks[k].color.0).mix(c.bg_base, 0.85);
                    for pl in doc.placements.values() {
                        if doc.clips.get(&pl.clip).is_some_and(|cl| cl.track == *k) {
                            let (x0, x1) = (l.x_of(pl.start), l.x_of(pl.start + pl.length));
                            p.rect(Rect::new(x0, y, x1 - 1.0, y + h), col);
                        }
                    }
                }
            });
        }
        RowKind::Track => {}
        RowKind::Module(m) => {
            p.clip(lane.intersect(l.timeline), |p| {
                crate::blockrow::draw(p, th, doc, st, l, m);
                if let Some((_, t)) = st.block_point.filter(|x| x.0 == m) {
                    p.vline(l.x_of(t), row.y, row.y + row.h, c.accent_primary);
                }
            });
        }
        _ => {
            p.clip(lane.intersect(l.timeline), |p| {
                // between the regions a knob is where it was set
                if let RowKind::Lane(id) = row.kind
                    && let Some(x) = doc.lanes.get(&id).filter(|x| crate::automation::in_regions(doc, &x.target))
                    && let Some(v) = doc.base_value(&x.target)
                {
                    let r = Rect::new(l.timeline.x0, row.y, l.timeline.x1, row.y + row.h - 1.0);
                    let y = crate::automation::y_of(r, crate::automation::pos_of(doc, &x.target, v));
                    p.polyline(&[Point::new(r.x0, y), Point::new(r.x1, y)], 1.0, c.text_secondary.alpha(0.35));
                }
                for a in l.autos.iter().filter(|a| (a.rect.y0 - row.y).abs() < 0.5) {
                    draw_automation(p, th, doc, st, a);
                }
            });
        }
    }
    p.hline(hr.x0, lane.x1, hr.y1 - 1.0, c.border_subtle);
    // the rails last, over the hairlines: a group's runs unbroken down
    // everything in it
    for (i, col) in rails.iter().enumerate() {
        let x = hr.x0 + RAIL_W * i as f64;
        p.rect(Rect::new(x, hr.y0, x + 4.0, hr.y1), *col);
    }
}

/// The clip launcher beside the timeline: a column per scene, a slot per
/// track row, the same slots the session view shows.
fn draw_launcher(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    st: &ArrangeState,
    tr: &TransportView,
    session: &SessionView,
    l: &ArrangeLayout,
) {
    let Some(lr) = l.launcher else { return };
    let c = &th.c;
    let band = Rect::new(lr.x0, l.ruler.y0, lr.x1, l.ruler.y1);
    let scenes = Rect::new(lr.x0, band.y0, lr.x1 - ADD_W, lr.y1);
    let blink = (tr.playhead.0 / (PPQ / 2)) % 2 == 0;
    p.rect(band, c.bg_surface);
    p.clip(band.intersect(scenes), |p| {
        for (id, h) in &l.scene_heads {
            let name = doc.scenes.iter().find(|s| s.id == *id).map_or("", |s| s.name.as_str());
            let clips: Vec<(TrackId, ClipId)> =
                doc.slots.iter().filter(|((s, _), _)| s == id).map(|((_, t), c)| (*t, *c)).collect();
            let on = !clips.is_empty() && clips.iter().all(|(t, c)| session.plays(*t, Some(*id), *c));
            let tri = Rect::from_center_size((h.x0 + 11.0, h.center().y), (9.0, 9.0));
            icons::draw(p, Icon::Play, tri, if on { c.accent_primary } else { c.text_secondary });
            p.text_fit(h.x0 + 22.0, h.center().y, name, &TextStyle::mono(11.0, c.text_strong), h.width() - 26.0);
            p.vline(h.x1, h.y0, h.y1, c.border_subtle);
        }
    });
    p.hline(band.x0, band.x1, band.y1 - 1.0, c.border_default);
    if let Some(a) = l.add_scene {
        icons::draw(p, Icon::Plus, Rect::from_center_size(a.center(), (11.0, 11.0)), c.text_secondary);
    }
    if let Some(s) = l.stop_all {
        let any = !session.playing.is_empty();
        let sq = Rect::from_center_size(s.center(), (7.0, 7.0));
        p.rect(sq, if any { c.text_max } else { c.text_disabled });
    }
    let body = Rect::new(lr.x0, lr.y0, lr.x1, lr.y1);
    p.rect(body, c.bg_base);
    p.clip(body.intersect(scenes), |p| {
        for row in &l.rows {
            if row.y + row.h < lr.y0 || row.y > lr.y1 {
                continue;
            }
            let strip = Rect::new(lr.x0, row.y, lr.x1, row.y + row.h);
            match row.kind {
                RowKind::Track => {
                    let follows = session.following.contains(&row.track);
                    let armed = session_records(doc, row.track);
                    for (i, (scene, _)) in l.scene_heads.iter().enumerate() {
                        let Some(cell) = l.slot_rect(row, i) else { continue };
                        let clip = doc.slots.get(&(*scene, row.track)).and_then(|id| doc.clips.get(id));
                        let recording = session.recording.is_some_and(|(t, s, _)| t == row.track && s == *scene);
                        let scene = *scene;
                        let linked = clip.is_some_and(|c| crate::session::slots_of(doc, c.id) > 1);
                        let rolls = clip.filter(|c| sat_modules::dice::rolls_in(doc, c.id));
                        let typing = clip.and_then(|c| st.typing(Rename::Clip(c.id)));
                        let live = clip.is_some_and(|c| sat_modules::live::clip_is_live(doc, c.id));
                        let slot = crate::session::Slot {
                            track: row.track,
                            scene,
                            clip,
                            follows,
                            blink,
                            armed,
                            recording,
                            live,
                            linked,
                            dice: rolls.map(|c| c.hold.is_some()),
                            typing: typing.as_deref(),
                        };
                        crate::session::draw_slot(p, th, session, st.selected_clip, tr, &slot, cell);
                        // a clip carrying automation shows its envelope: under
                        // its name when the row is tall, faintly behind it when not
                        if let Some(clip) = clip.filter(|c| !c.envelopes.is_empty()) {
                            let x0 = cell.x0 + crate::session::PLAY_W.min(cell.height().max(16.0)) + 4.0;
                            let tall = cell.height() >= 40.0;
                            let y0 = if tall { cell.center().y + 8.0 } else { cell.y0 + 2.0 };
                            let env = Rect::new(x0, y0, cell.x1 - 4.0, cell.y1 - 3.0);
                            let len = clip.length.0.max(1) as f64;
                            let ink = if session.plays(row.track, Some(scene), clip.id) {
                                th.on_color
                            } else {
                                c.text_max.alpha(if tall { 1.0 } else { 0.45 })
                            };
                            p.clip(env, |p| {
                                draw_envelopes(p, doc, clip, env, |ct| env.x0 + ct / len * env.width(), 0.0, len, ink)
                            });
                        }
                    }
                }
                RowKind::Lane(id) if doc.tracks.get(&row.track).is_some_and(|t| t.kind.has_clips()) => {
                    // the knob's curve in each slot's region
                    let Some(lane) = doc.lanes.get(&id) else { continue };
                    for (i, (scene, _)) in l.scene_heads.iter().enumerate() {
                        let Some(cell) = l.slot_rect(row, i) else { continue };
                        let clip = doc.slots.get(&(*scene, row.track)).and_then(|id| doc.clips.get(id));
                        let Some((clip, pts)) = clip.and_then(|c| Some((c, c.envelopes.get(&lane.target)?))) else {
                            continue;
                        };
                        let on = session.plays(row.track, Some(*scene), clip.id);
                        p.rect(cell, th.track(clip.color.0).mix(c.bg_base, if on { 0.5 } else { 0.25 }));
                        let len = clip.length.0.max(1) as f64;
                        let x_of = |ct: f64| cell.x0 + ct / len * cell.width();
                        p.clip(cell, |p| {
                            draw_envelope(p, doc, clip, (&lane.target, pts), cell, x_of, 0.0, len, c.text_max)
                        });
                    }
                }
                RowKind::Module(m) => {
                    // where the module works in each slot's region
                    for (i, (scene, _)) in l.scene_heads.iter().enumerate() {
                        let Some(cell) = l.slot_rect(row, i) else { continue };
                        let Some(clip) = doc.slots.get(&(*scene, row.track)).and_then(|id| doc.clips.get(id)) else {
                            continue;
                        };
                        let on = session.plays(row.track, Some(*scene), clip.id);
                        let col = th.track(clip.color.0).mix(c.bg_base, if on { 1.0 } else { 0.5 });
                        let k = cell.width() / clip.length.0.max(1) as f64;
                        for b in clip.blocks.get(&m).into_iter().flatten() {
                            let (x0, x1) = (b.start.0 as f64 * k, b.end().0 as f64 * k - 1.0);
                            let y = cell.center().y;
                            p.rect(Rect::new(cell.x0 + x0, y - 4.0, cell.x0 + x1.max(x0 + 1.0), y + 4.0), col);
                        }
                    }
                }
                RowKind::Group => {
                    let kids = crate::session::tracks_of(doc, row.track);
                    for (i, (scene, _)) in l.scene_heads.iter().enumerate() {
                        let Some(cell) = l.slot_rect(row, i) else { continue };
                        let n = kids.len().max(1) as f64;
                        let w = (cell.width() - 26.0) / n;
                        for (k, t) in kids.iter().enumerate() {
                            let x = cell.x0 + 22.0 + k as f64 * w;
                            if let Some(clip) = doc.slots.get(&(*scene, *t)).and_then(|id| doc.clips.get(id)) {
                                let on = session.plays(*t, Some(*scene), clip.id);
                                let col = th.track(clip.color.0).alpha(if on { 1.0 } else { 0.55 });
                                p.rect(Rect::new(x, cell.center().y - 2.5, x + w - 2.0, cell.center().y + 2.5), col);
                            }
                        }
                        let tri = Rect::from_center_size((cell.x0 + 11.0, cell.center().y), (9.0, 9.0));
                        icons::draw(p, Icon::Play, tri, c.text_secondary);
                    }
                }
                _ => {}
            }
            p.hline(strip.x0, strip.x1, strip.y1 - 1.0, c.border_subtle);
        }
    });
    // scene columns, down through every row
    p.clip(body.intersect(scenes), |p| {
        for (_, h) in &l.scene_heads {
            p.vline(h.x1, body.y0, body.y1, c.border_subtle);
        }
    });
}

/// Draws a curve of automation. In a lane the target's own value plays
/// outside its breakpoints, dimmed; in a region, which is tinted, the first
/// and last are held to its edges.
fn draw_automation(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, a: &AutoBox) {
    use crate::automation::{fmt_value, pos_of, y_of};
    let c = &th.c;
    let r = a.rect;
    let base = doc.base_value(&a.target).map(|v| y_of(r, pos_of(doc, &a.target, v)));
    let points = a.at.map(|at| at.points(doc)).unwrap_or_default();
    let dim = c.text_secondary.alpha(0.7);
    let round = a.at.and_then(|at| at.round);
    if let Some(clip) = round.and_then(|r| doc.clips.get(&r.clip)) {
        p.rect(r, th.track(clip.color.0).mix(c.bg_base, if points.is_empty() { 0.12 } else { 0.28 }));
    }
    let (Some(first), Some(last)) = (a.points.first(), a.points.last()) else {
        if let Some(y) = base {
            p.polyline(&[Point::new(r.x0, y), Point::new(r.x1, y)], 1.0, dim);
        }
        return;
    };
    let mut line = vec![*first];
    if round.is_some() {
        line.insert(0, Point::new(r.x0.min(first.x), first.y));
    } else if let Some(y) = base {
        p.polyline(&[Point::new(r.x0, y), Point::new(first.x, y)], 1.0, dim);
        p.polyline(&[Point::new(last.x, y), Point::new(r.x1, y)], 1.0, dim);
    }
    for (i, w) in a.points.windows(2).enumerate() {
        let (q0, q1) = (w[0], w[1]);
        match points.get(i).map(|b| b.curve) {
            Some(Curve::Hold) => line.extend([Point::new(q1.x, q0.y), q1]),
            Some(Curve::Bend(t)) if t != 0.0 => {
                let k = 2f64.powf(3.0 * t as f64);
                line.extend((1..=16).map(|j| {
                    let x = j as f64 / 16.0;
                    Point::new(q0.x + (q1.x - q0.x) * x, q0.y + (q1.y - q0.y) * x.powf(k))
                }));
            }
            _ => line.push(q1),
        }
    }
    if round.is_some() {
        line.push(Point::new(r.x1.max(last.x), last.y));
        // (what is trimmed off the region does not show)
        p.clip(r, |p| p.polyline(&line, 1.25, c.text_strong));
    } else {
        p.polyline(&line, 1.25, c.text_strong);
    }
    if let Some(b) = st.auto_box.filter(|b| b.overlaps(r)) {
        let b = b.intersect(r);
        p.rect(b, c.accent_primary.alpha(0.12));
        p.rrect_stroke(b, 0.0, 1.0, c.accent_primary_border);
    }
    for (i, q) in a.points.iter().enumerate().filter(|(_, q)| q.x >= r.x0 - 1.0 && q.x <= r.x1 + 2.0) {
        let active = st.active_point.is_some_and(|(at, k)| Some(at) == a.at && k == i);
        let picked = st.auto_sel.as_ref().is_some_and(|(at, v)| Some(*at) == a.at && v.contains(&i));
        let (rad, fill) = if active || picked { (4.0, c.accent_primary) } else { (3.0, c.bg_base) };
        p.circle(*q, rad, fill);
        p.circle_stroke(*q, rad, 1.2, if active || picked { c.accent_primary } else { c.text_strong });
        if active && let Some(b) = points.get(i) {
            let label = fmt_value(&a.target, b.value);
            let y = if q.y - r.y0 > 14.0 { q.y - 10.0 } else { q.y + 10.0 };
            p.text(q.x + 8.0, y, &label, &TextStyle::mono(10.5, c.text_max), Align::Left);
        }
    }
}

/// Is `pt` on the dice of `clip`, drawn at `r`?
fn on_dice(doc: &Document, clip: ClipId, r: Rect, pt: Point) -> bool {
    crate::session::dice_button(r).is_some_and(|b| b.contains(pt)) && sat_modules::dice::rolls_in(doc, clip)
}

fn draw_clip(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, l: &ArrangeLayout, cb: &ClipBox) {
    let c = &th.c;
    let Some(clip) = doc.clips.get(&cb.clip) else { return };
    let Some(pl) = doc.placements.get(&cb.placement) else { return };
    let col = th.track(clip.color.0);
    let muted = doc.tracks[&clip.track].mixer.mute;
    let frozen = doc.tracks[&clip.track].frozen.is_some();
    let col = if muted { col.mix(th.grey(0x33), 0.45) } else { col };
    // a frozen track's clips turn icy: they play a render, not their notes
    let col = if frozen { col.mix(Rgba::hex(0xa9c7d8), 0.45) } else { col };
    let r = cb.rect;
    let header_h = 17.0;
    let dice = crate::session::dice_button(r).filter(|_| sat_modules::dice::rolls_in(doc, clip.id));
    let dice_w = if dice.is_some() { 18.0 } else { 0.0 };
    p.rect(r, col.mix(th.c.bg_surface, 0.2));
    p.clip(r, |p| {
        p.rect(Rect::new(r.x0, r.y0, r.x1, r.y0 + header_h), col);
        p.text_fit(
            r.x0 + 6.0,
            r.y0 + header_h / 2.0,
            &st.typing(Rename::Clip(clip.id)).unwrap_or_else(|| clip.name.clone()),
            &TextStyle::sans(11.5, th.on_color).medium(),
            r.width() - 12.0 - dice_w,
        );
        if let Some(b) = dice {
            crate::session::draw_dice(p, th, b, clip.hold.is_some(), th.on_color);
        }
        // loop seams
        let len = clip.length.0;
        let mut k = (pl.offset.0 / len + 1) * len;
        while k < pl.offset.0 + pl.length.0 {
            let x = l.x_of(pl.start + Ticks(k - pl.offset.0));
            p.vline(x, r.y0 + header_h, r.y1, col.alpha(0.35));
            k += len;
        }
        // a tall clip says how long it is and how it loops
        let tall = r.height() >= TALL_CLIP_H;
        if tall && r.width() > 140.0 {
            let bar = crate::song::bar_at(doc, pl.start).1.0;
            let bars = clip.length.0 as f64 / bar as f64;
            let len = if clip.length.0 % bar == 0 { format!("{bars:.0} bar") } else { format!("{bars:.2} bar") };
            let info = if clip.looped { format!("{len} · loop") } else { len };
            let ink = th.on_color.alpha(0.7);
            p.text(r.x1 - 6.0 - dice_w, r.y0 + header_h / 2.0, &info, &TextStyle::mono(10.0, ink), Align::Right);
        }
        // note thumbnail
        let body = Rect::new(r.x0 + 2.0, r.y0 + header_h + 3.0, r.x1 - 2.0, r.y1 - 3.0);
        let feed = sat_modules::clip_sources(doc, clip.id).first().copied();
        let mut notes = sat_modules::clip_notes(doc, clip.id);
        let reseeds = feed.is_some_and(|m| sat_modules::reseeds(doc, m));
        let first = sat_modules::dice::first_pass(doc, pl);
        if !notes.is_empty() {
            let (mut lo, mut hi) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
            // later passes of a reseeding generator reach anywhere in its range
            if reseeds && let Some(m) = feed.and_then(|m| doc.modules.get(&m)) {
                let ps = sat_modules::turing::Params::of(&sat_modules::macros::resolved(doc, m)).pitches();
                lo = lo.min(ps.first().copied().unwrap_or(lo));
                hi = hi.max(ps.last().copied().unwrap_or(hi));
            }
            // a narrow range sits in the middle of the clip, not at its foot
            let pad = 6u8.saturating_sub(hi - lo);
            lo = lo.saturating_sub(pad / 2);
            hi = (hi + pad - pad / 2).min(127);
            let span = (hi - lo).max(6) as f64;
            // taller rows show the notes bigger, with their velocity
            let nh = (body.height() / (span + 1.0)).clamp(1.5, if tall { 7.0 } else { 3.0 });
            if tall {
                // a faint line per octave (C) the clip spans
                for pitch in (lo..=hi).filter(|p| p % 12 == 0) {
                    let y = body.y1 - nh - (pitch - lo) as f64 / span * (body.height() - nh) + nh;
                    p.hline(body.x0, body.x1, y, col.alpha(0.12));
                }
            }
            let mut k = 0;
            while k * len < pl.offset.0 + pl.length.0 {
                // a reseeding generator plays a new phrase each time round
                if reseeds && first + k as u64 > 0 {
                    notes = sat_modules::effective_notes_at(doc, feed.unwrap(), clip.id, first + k as u64);
                }
                for n in notes.iter() {
                    let ct = k * len + n.start.0;
                    if ct < pl.offset.0 || ct >= pl.offset.0 + pl.length.0 || n.start.0 >= len {
                        continue;
                    }
                    let t0 = pl.start + Ticks(ct - pl.offset.0);
                    let x0 = l.x_of(t0);
                    let x1 = l.x_of(t0 + n.len).max(x0 + 2.0);
                    let y = body.y1 - nh - (n.pitch.clamp(lo, hi) - lo) as f64 / span * (body.height() - nh);
                    let a = if tall { 0.35 + 0.65 * n.velocity.clamp(0.0, 1.0) } else { 0.9 };
                    p.rect(Rect::new(x0, y, x1 - 0.5, y + nh), col.alpha(a));
                }
                k += 1;
                if !clip.looped {
                    break;
                }
            }
        }
        // the clip's own automation, once there is room for it
        if (tall || notes.is_empty()) && !clip.envelopes.is_empty() {
            draw_envelopes(
                p,
                doc,
                clip,
                body,
                |ct| {
                    let k = if clip.looped { ct } else { ct.min(clip.length.0 as f64) };
                    l.x_of_f((pl.start.0 - pl.offset.0) as f64 + k)
                },
                pl.offset.0 as f64,
                (pl.offset.0 + pl.length.0) as f64,
                c.text_max,
            );
        }
    });
    draw_selection(p, th, st, cb);
}

/// A clip row this tall (px) shows more: the clip's length, notes with
/// their velocity, octave lines and its automation.
pub const TALL_CLIP_H: f64 = 84.0;

/// Draws a clip's envelopes in `body`: each as a thin line, the first
/// strongest. `x_of` places clip time (looped round as the clip loops),
/// shown from clip time `from` to `to`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_envelopes(
    p: &mut Painter<'_>,
    doc: &Document,
    clip: &Clip,
    body: Rect,
    x_of: impl Fn(f64) -> f64,
    from: f64,
    to: f64,
    ink: Rgba,
) {
    for (i, (target, pts)) in clip.envelopes.iter().enumerate().take(3) {
        let ink = ink.alpha(if i == 0 { 0.85 } else { 0.4 });
        draw_envelope(p, doc, clip, (target, pts), body, &x_of, from, to, ink);
    }
}

/// Draws one of a clip's envelopes, as [`draw_envelopes`] does.
#[allow(clippy::too_many_arguments)]
fn draw_envelope(
    p: &mut Painter<'_>,
    doc: &Document,
    clip: &Clip,
    (target, pts): (&ParamTarget, &im::Vector<Breakpoint>),
    body: Rect,
    x_of: impl Fn(f64) -> f64,
    from: f64,
    to: f64,
    ink: Rgba,
) {
    let (Some(first), Some(last)) = (pts.front(), pts.back()) else { return };
    let len = clip.length.0.max(1) as f64;
    let y = |v: f32| crate::automation::y_of(body, crate::automation::pos_of(doc, target, v));
    let mut line = Vec::new();
    // each loop pass of the clip repeats its envelope
    let mut pass = (from / len).floor();
    while pass * len < to {
        let base = pass * len;
        line.push(Point::new(x_of(base.max(from)), y(first.value)));
        for q in pts.iter() {
            let ct = base + q.tick.0 as f64;
            if ct >= from && ct <= to {
                line.push(Point::new(x_of(ct), y(q.value)));
            }
        }
        line.push(Point::new(x_of((base + len).min(to)), y(last.value)));
        if !clip.looped {
            break;
        }
        pass += 1.0;
    }
    p.polyline(&line, 1.2, ink);
}

/// The song sections in the ruler's section lane: coloured tabs with their
/// names (and the name being typed while renaming).
fn draw_sections(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, l: &ArrangeLayout) {
    let c = &th.c;
    for (id, r) in &l.sections {
        let Some(sc) = doc.sections.iter().find(|s| s.id == *id) else { continue };
        let col = th.track(sc.color.0);
        let selected = st.selected_section == Some(*id);
        let r = Rect::new(r.x0, r.y0, r.x1 - 1.0, r.y1);
        p.rect(r, col.mix(th.c.bg_surface, if selected { 0.85 } else { 0.55 }));
        if selected {
            p.rrect_stroke(r, 0.0, 1.0, c.text_max);
        }
        let name = st.typing(Rename::Section(*id)).unwrap_or_else(|| sc.name.clone());
        let style = TextStyle::mono(10.5, if selected { c.text_max } else { c.text_strong });
        p.clip(r, |p| {
            p.text(r.x0 + 7.0, r.center().y, &name, &style, Align::Left);
        });
    }
    // the one a dragged scene would make
    if let Some((scene, t)) = st.scene_drop
        && let Some(s) = doc.scenes.iter().find(|s| s.id == scene)
    {
        let lane = l.section_lane;
        let r = Rect::new(l.x_of(t), lane.y0, l.x_of(t + crate::song::scene_len(doc, scene, t)), lane.y1);
        p.rect(r, c.accent_primary);
        p.text_fit(r.x0 + 7.0, r.center().y, &s.name, &TextStyle::mono(10.5, c.bg_surface), r.width() - 10.0);
    }
}

/// The time selection over the rows of its tracks: a tinted range, or a
/// thin insert line when it is a point.
fn draw_time_sel(p: &mut Painter<'_>, th: &Theme, st: &ArrangeState, l: &ArrangeLayout) {
    let Some(ts) = &st.time_sel else { return };
    let (x0, x1) = (l.x_of(ts.start).max(l.timeline.x0), l.x_of(ts.end).min(l.timeline.x1));
    if x1 < x0 {
        return;
    }
    let col = th.c.accent_primary;
    for r in l.rows.iter().filter(|r| r.kind == RowKind::Track && ts.tracks.contains(&r.track)) {
        let band = Rect::new(x0, r.y, x1.max(x0 + 1.0), r.y + r.h);
        if ts.is_range() {
            p.rect(band, col.alpha(0.22));
            p.vline(x0, band.y0, band.y1, col.alpha(0.7));
            p.vline(x1, band.y0, band.y1, col.alpha(0.7));
        } else {
            p.vline(x0, band.y0, band.y1, col);
        }
    }
}

/// Outlines the selected placement, with grips at its trim edges; other
/// placements of the selected clip (which play the same clip) get a faint outline.
fn draw_selection(p: &mut Painter<'_>, th: &Theme, st: &ArrangeState, cb: &ClipBox) {
    let c = &th.c;
    let r = cb.rect;
    if let Some((pl, right)) = st.hover_edge
        && pl == cb.placement
    {
        draw_edge_handle(p, th, r, right);
    }
    if st.selection.contains(&cb.placement) {
        p.rrect_stroke(r, 0.0, 2.0, c.accent_primary);
        if r.width() > 24.0 {
            let cy = r.center().y + 4.0;
            for x in [r.x0 + 3.0, r.x1 - 5.0] {
                p.rrect(Rect::new(x, cy - 7.0, x + 2.0, cy + 7.0), 1.0, c.accent_primary);
            }
        }
    } else if st.selected_clip == Some(cb.clip) {
        let a = if st.selection.is_empty() { 1.0 } else { 0.45 };
        p.rrect_stroke(r, 0.0, 1.0, c.accent_primary.alpha(a));
    }
}

/// The resize handle shown on a clip edge under the pointer: a bright bar
/// down the edge with a small double arrow, so the edge reads as draggable.
fn draw_edge_handle(p: &mut Painter<'_>, th: &Theme, r: Rect, right: bool) {
    let c = &th.c;
    let x = if right { r.x1 - 3.0 } else { r.x0 };
    p.rrect(Rect::new(x, r.y0 + 1.0, x + 3.0, r.y1 - 1.0), 1.5, c.accent_primary);
    // a small tab beside the bar, holding the arrow, on the clip's side
    let (tx0, tx1) = if right { (x - 13.0, x) } else { (x + 3.0, x + 16.0) };
    if r.width() > 26.0 && r.height() > 16.0 {
        let cy = r.center().y;
        let tab = Rect::new(tx0, cy - 7.0, tx1, cy + 7.0);
        p.rrect(tab, 3.0, c.accent_primary);
        let (ax, ay) = (tab.center().x, cy);
        let ink = c.bg_base;
        p.line(Point::new(ax - 4.0, ay), Point::new(ax + 4.0, ay), 1.4, ink);
        for s in [-1.0, 1.0] {
            let tip = Point::new(ax + 4.0 * s, ay);
            p.line(tip, Point::new(ax + 1.5 * s, ay - 2.5), 1.4, ink);
            p.line(tip, Point::new(ax + 1.5 * s, ay + 2.5), 1.4, ink);
        }
    }
}

/// The audio clip whose takes a track's header lists: the selected clip if
/// it is on the track, else the track's first audio clip with takes.
fn takes_clip<'a>(doc: &'a Document, st: &ArrangeState, t: TrackId) -> Option<&'a Clip> {
    let sel = st.selected_clip.and_then(|c| doc.clips.get(&c)).filter(|c| c.track == t && c.audio.is_some());
    sel.or_else(|| doc.clips_on(t).find(|c| c.audio.as_ref().is_some_and(|a| a.takes.len() > 1)))
}

fn draw_take_names(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, row: &Row, hr: Rect) {
    let lanes = take_lanes(doc, row.track);
    let Some(a) = takes_clip(doc, st, row.track).and_then(|c| c.audio.as_ref()).filter(|_| lanes > 0) else {
        return;
    };
    let c = &th.c;
    for (i, take) in a.takes.iter().enumerate().take(lanes) {
        let y = row.y + row.clip_h + i as f64 * TAKE_H;
        let lane = Rect::new(hr.x0 + 26.0, y, hr.x1 - METER_W - 5.0, y + TAKE_H - 1.0);
        let used = a.comp.iter().any(|s| s.take as usize == i);
        if used {
            p.rect(lane, th.track(doc.tracks[&row.track].color.0).alpha(0.16));
        }
        let col = if used { c.text_strong } else { c.text_secondary };
        p.text(lane.x0 + 6.0, lane.center().y, &take.name, &TextStyle::sans(10.5, col), Align::Left);
        if let Some(f) = doc.audio.get(&take.audio) {
            let secs = (f.frames as f64 / f.rate.max(1) as f64).round() as u64;
            let len = format!("{}:{:02}", secs / 60, secs % 60);
            p.text(lane.x1 - 6.0, lane.center().y, &len, &TextStyle::mono(10.0, c.text_secondary), Align::Right);
        }
    }
}

/// Min and max of take `take` over clip time `ct0..ct1` of placement `pl`,
/// or nothing when its sound is not loaded.
fn take_peak(
    tempo: &sat_doc::sat_time::TempoMap,
    pl: &Placement,
    a: &AudioClip,
    take: &Take,
    sounds: &sat_disk::Pool,
    ct0: f64,
    ct1: f64,
) -> Option<(f32, f32)> {
    let ov = sounds.overview(take.audio)?;
    let rate = sounds.get(take.audio)?.rate as f64;
    let f = |ct: f64| take.offset as f64 + crate::audio_edit::take_secs(tempo, pl, a, ct) * rate;
    Some(sat_disk::overview_range(ov, f(ct0), f(ct1)))
}

/// Visible pixel columns of a clip box, with the clip time at each edge.
fn columns<'a>(l: &'a ArrangeLayout, pl: &Placement, r: Rect, step: f64) -> impl Iterator<Item = (f64, f64, f64)> + 'a {
    let origin = (pl.start.0 - pl.offset.0) as f64;
    let (x0, x1) = (r.x0.max(l.timeline.x0).floor(), r.x1.min(l.timeline.x1));
    (0..((x1 - x0) / step).ceil().max(0.0) as usize).map(move |k| {
        let x = x0 + k as f64 * step;
        (x, l.tick_at_f(x) - origin, l.tick_at_f(x + step) - origin)
    })
}

/// Equal-power fade curve from `a` (silent) to `b` (full).
fn fade_curve(a: Point, b: Point) -> Vec<Point> {
    (0..=16)
        .map(|k| {
            let u = k as f64 / 16.0;
            let g = (u * core::f64::consts::FRAC_PI_2).sin();
            Point::new(a.x + (b.x - a.x) * u, a.y + (b.y - a.y) * g)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_audio_clip(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    st: &ArrangeState,
    l: &ArrangeLayout,
    cb: &ClipBox,
    a: &AudioClip,
    tempo: &sat_doc::sat_time::TempoMap,
    sounds: &sat_disk::Pool,
) {
    let c = &th.c;
    let Some(clip) = doc.clips.get(&cb.clip) else { return };
    let Some(pl) = doc.placements.get(&cb.placement) else { return };
    let col = th.track(clip.color.0);
    let col = if doc.tracks[&clip.track].mixer.mute { col.mix(th.grey(0x33), 0.45) } else { col };
    let r = cb.rect;
    let origin = (pl.start.0 - pl.offset.0) as f64;
    let gain = 10f32.powf(a.gain_db / 20.0);
    // as a notes clip: its name on its colour, the waveform under it
    let header_h = 17.0f64.min(r.height());
    p.rect(r, col.mix(th.c.bg_surface, 0.2));
    p.rect(Rect::new(r.x0, r.y0, r.x1, r.y0 + header_h), col);
    p.clip(r, |p| {
        // the comp's waveform, take by take
        let (cy, half) = ((r.y0 + header_h + r.y1) / 2.0, (r.height() - header_h - 4.0).max(2.0) / 2.0);
        for (x, ct0, ct1) in columns(l, pl, r, 1.0) {
            let Some(take) = a.take_at(Ticks(ct0.floor() as i64)).and_then(|i| a.takes.get(i as usize)) else {
                continue;
            };
            let Some((lo, hi)) = take_peak(tempo, pl, a, take, sounds, ct0, ct1) else { continue };
            let (lo, hi) = ((lo * gain).max(-1.0) as f64, (hi * gain).min(1.0) as f64);
            let (y0, y1) = (cy - hi * half, cy - lo * half);
            p.rect(Rect::new(x, y0.min(cy - 0.5), x + 1.0, y1.max(cy + 0.5)), col.alpha(0.9));
        }
        // comp boundaries: a crossfade, and the take that starts there
        let xf = a.xfade_ms as f64 / 1000.0 / 2.0;
        let st = TextStyle::sans(11.5, th.on_color).medium();
        for (k, seg) in a.comp.iter().enumerate() {
            let b = seg.start.0 as f64;
            let x = l.x_of_f(origin + b);
            if k > 0 {
                let bs = clip_secs(tempo, pl, b);
                let w = 5.0f64;
                let xl = l.x_of_f(origin + clip_tick_at(tempo, pl, bs - xf)).min(x - w);
                let xr = l.x_of_f(origin + clip_tick_at(tempo, pl, bs + xf)).max(x + w);
                let (top, bot) = (r.y0 + 3.0, r.y1 - 1.0);
                let white = c.text_max.alpha(0.85);
                p.polyline(&fade_curve(Point::new(xr, bot), Point::new(xl, top)), 1.2, white);
                p.polyline(&fade_curve(Point::new(xl, bot), Point::new(xr, top)), 1.2, white);
            }
            if let Some(t) = a.takes.get(seg.take as usize) {
                let next = a.comp.get(k + 1).map_or(clip.length.0 as f64, |n| n.start.0 as f64);
                let w = l.x_of_f(origin + next) - x - 14.0;
                if w > 14.0 {
                    p.text_fit(x.max(r.x0) + 6.0, r.y0 + header_h / 2.0, &t.name, &st, w);
                }
            }
        }
        // fades, with their handles
        if let Some((fin, fout)) = cb.fades {
            let white = c.text_max.alpha(0.9);
            let start = l.x_of(pl.start - pl.offset).max(r.x0);
            let end = l.x_of(pl.start + clip.length - pl.offset).min(r.x1);
            if a.fade_in.0 > 0 {
                p.polyline(&fade_curve(Point::new(start, r.y1), fin), 1.2, white);
            }
            if a.fade_out.0 > 0 {
                p.polyline(&fade_curve(Point::new(end, r.y1), fout), 1.2, white);
            }
            for h in [fin, fout] {
                let sq = Rect::new(h.x - 3.0, h.y - 3.0, h.x + 3.0, h.y + 3.0);
                p.rect(sq, c.text_max);
                p.rrect_stroke(sq, 0.0, 1.0, c.bg_surface);
            }
        }
    });
    draw_selection(p, th, st, cb);
}

fn draw_take(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    l: &ArrangeLayout,
    k: &TakeBox,
    tempo: &sat_doc::sat_time::TempoMap,
    sounds: &sat_disk::Pool,
) {
    let Some(clip) = doc.clips.get(&k.clip) else { return };
    let Some(a) = &clip.audio else { return };
    let Some(pl) = doc.placements.get(&k.placement) else { return };
    let Some(take) = a.takes.get(k.take as usize) else { return };
    let col = th.track(clip.color.0);
    let r = k.rect;
    let origin = (pl.start.0 - pl.offset.0) as f64;
    p.rect(r, col.mix(th.c.bg_surface, 0.16));
    // the stretches of the comp this take plays
    let mut segs = a.comp.iter().enumerate().filter(|(_, s)| s.take == k.take).peekable();
    if segs.peek().is_some() {
        for (i, s) in segs {
            let end = a.comp.get(i + 1).map_or(clip.length.0, |n| n.start.0);
            let (x0, x1) = (l.x_of_f(origin + s.start.0 as f64).max(r.x0), l.x_of_f(origin + end as f64).min(r.x1));
            if x1 > x0 {
                p.rect(Rect::new(x0, r.y0, x1, r.y1), col.mix(th.c.bg_surface, 0.42));
            }
        }
    }
    let (cy, half) = (r.center().y, r.height() / 2.0 - 1.0);
    for (x, ct0, ct1) in columns(l, pl, r, 2.0) {
        let Some((lo, hi)) = take_peak(tempo, pl, a, take, sounds, ct0, ct1) else { continue };
        let on = a.take_at(Ticks(ct0.floor() as i64)) == Some(k.take);
        let (y0, y1) = (cy - hi.min(1.0) as f64 * half, cy - lo.max(-1.0) as f64 * half);
        p.rect(Rect::new(x, y0.min(cy - 0.5), x + 1.0, y1.max(cy + 0.5)), col.alpha(if on { 0.95 } else { 0.35 }));
    }
}
