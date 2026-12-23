//! The arrange view: track headers on the left, the timeline on the right.

use std::collections::{BTreeMap, BTreeSet};

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::session::{Col, SessionHit, SessionView};

/// Width of the track header column.
pub const HEADER_W: f64 = 196.0;
/// Height of the ruler (loop strip, section lane, bar numbers).
pub const RULER_H: f64 = 64.0;
/// Height of the section lane in the ruler, below the loop strip.
pub const SECTION_H: f64 = 20.0;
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
    /// The grid clip edits snap to; `None` is off.
    pub snap: Option<Ticks>,
    /// Tracks whose automation lanes are folded away.
    pub hidden_lanes: BTreeSet<TrackId>,
    /// The breakpoint being dragged, shown with its value.
    pub active_point: Option<(LaneId, usize)>,
    /// Selected breakpoints: a lane and point indices.
    pub auto_sel: Option<(LaneId, Vec<usize>)>,
    /// The box being dragged to select breakpoints.
    pub auto_box: Option<Rect>,
    /// Vertical zoom: height of a track's clip row, in px.
    pub track_h: f64,
    /// The clip launcher shows beside the timeline (session slots per track row).
    pub launcher: bool,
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
        RowKind::Group => (30.0, TRACK_H_RANGE.1),
        RowKind::Return | RowKind::Vca | RowKind::Master | RowKind::Lane(_) => (MIN_ROW_H, TRACK_H_RANGE.1),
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

/// The arrange snap settings the toolbar cycles through.
pub const SNAPS: [Option<Ticks>; 4] = [Some(Ticks(PPQ * 4)), Some(Ticks(PPQ)), Some(Ticks(PPQ / 4)), None];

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
            snap: Some(Ticks(PPQ * 4)),
            hidden_lanes: BTreeSet::new(),
            active_point: None,
            auto_sel: None,
            auto_box: None,
            track_h: TRACK_H,
            launcher: true,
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

    /// The key its own height is kept under.
    pub fn size(&self) -> RowSize {
        match self.kind {
            RowKind::Lane(id) => RowSize::Lane(id),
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
    /// A half of a header's source switch: the track's clips or its
    /// automation, from the launcher or the arrangement.
    Source(TrackId, crate::session::Part),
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
    /// The left or right edge of a clip placement: drag to trim it.
    ClipEdge {
        /// The placement.
        placement: PlacementId,
        /// Its clip.
        clip: ClipId,
        /// The right edge (else the left).
        right: bool,
    },
    /// The toolbar's snap button.
    Snap,
    /// A track header's automation button: show, hide or start its lanes.
    AutoToggle(TrackId),
    /// A lane header's +: add the track's next lane.
    LaneAdd(TrackId),
    /// A lane header's ×: remove the lane.
    LaneRemove(LaneId),
    /// An automation breakpoint.
    AutoPoint {
        /// Its lane.
        lane: LaneId,
        /// Its index in the lane.
        index: usize,
    },
    /// Empty space in an automation lane (a return's or master's row may
    /// have no lane yet: it drives the track's gain).
    AutoLane {
        /// The track.
        track: TrackId,
        /// The lane, if it exists.
        lane: Option<LaneId>,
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
    /// The toolbar's snap button.
    pub snap: Rect,
    /// Visible automation lanes.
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
    /// The launcher's launch quantization button, in the ruler band.
    pub launch_q: Option<Rect>,
    origin: Ticks,
    px_per_tick: f64,
}

/// An automation lane on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoBox {
    /// The track.
    pub track: TrackId,
    /// The lane (a return's or master's row shows one before it exists).
    pub lane: Option<LaneId>,
    /// What it drives.
    pub target: ParamTarget,
    /// The timeline part of its row.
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

/// Height of the loop strip at the top of the ruler.
pub const LOOP_STRIP_H: f64 = 17.0;

/// How close to a breakpoint a press grabs it, in px.
pub const POINT_GRAB: f64 = 6.0;

/// How close to a clip's edge a press trims it, in px.
pub const EDGE_GRAB: f64 = 6.0;

/// How far outside a clip its edge still grabs, in px (where no other clip is).
pub const EDGE_GRAB_OUT: f64 = 4.0;

/// How close to a header's bottom edge a press resizes its row, in px.
pub const ROW_EDGE_GRAB: f64 = 4.0;

/// Where the toolbar's snap button is in an arrange tile at `bounds`.
pub fn snap_button(bounds: Rect) -> Rect {
    let ty = bounds.y0 + TOOLBAR_H / 2.0;
    let x = bounds.x1 - 12.0 - 64.0;
    Rect::new(x - 74.0, ty - 10.0, x - 8.0, ty + 10.0)
}

/// Width of a scene column in the launcher beside the timeline.
pub const SLOT_W: f64 = 92.0;

/// Default height of the clip part of a track row.
pub const TRACK_H: f64 = 72.0;

fn row_height(kind: RowKind) -> f64 {
    match kind {
        RowKind::Track => TRACK_H,
        RowKind::Group => 42.0,
        RowKind::Return | RowKind::Vca | RowKind::Master => 30.0,
        RowKind::Lane(_) => 48.0,
    }
}

impl ArrangeLayout {
    /// Lays out `doc` in `bounds`.
    pub fn new(doc: &Document, st: &ArrangeState, bounds: Rect) -> ArrangeLayout {
        let top = bounds.y0 + TOOLBAR_H;
        let hx = bounds.x0 + HEADER_W;
        // the launcher takes up to half the width beside the headers
        let lw = if st.launcher {
            ((doc.scenes.len() as f64 + 0.5) * SLOT_W + 8.0).min(((bounds.x1 - hx) * 0.5).max(0.0))
        } else {
            0.0
        };
        let ruler = Rect::new(hx + lw, top, bounds.x1, top + RULER_H);
        let headers = Rect::new(bounds.x0, top + RULER_H, hx, bounds.y1);
        let timeline = Rect::new(hx + lw, top + RULER_H, bounds.x1, bounds.y1);
        let launcher = st.launcher.then(|| Rect::new(hx, top + RULER_H, hx + lw, bounds.y1));
        let scene_heads = if st.launcher {
            doc.scenes
                .iter()
                .enumerate()
                .map(|(i, sc)| {
                    let x = hx + 4.0 + i as f64 * SLOT_W;
                    (sc.id, Rect::new(x, top + RULER_H - 26.0, x + SLOT_W - 4.0, top + RULER_H - 4.0))
                })
                .collect()
        } else {
            Vec::new()
        };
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
        let mut layout = ArrangeLayout {
            bounds,
            headers,
            ruler,
            timeline,
            rows,
            clips: Vec::new(),
            takes: Vec::new(),
            snap: snap_button(bounds),
            autos: Vec::new(),
            launcher,
            section_lane: Rect::new(ruler.x0, ruler.y0 + LOOP_STRIP_H, ruler.x1, ruler.y0 + LOOP_STRIP_H + SECTION_H),
            sections: Vec::new(),
            add_scene: launcher.map(|_| {
                let x = hx + 4.0 + doc.scenes.len() as f64 * SLOT_W;
                Rect::new(x, top + RULER_H - 26.0, x + SLOT_W * 0.5 - 4.0, top + RULER_H - 4.0)
            }),
            stop_all: launcher.map(|l| Rect::new(l.x1 - 24.0, top + 3.0, l.x1 - 6.0, top + 15.0)),
            launch_q: launcher
                .filter(|l| l.width() > 200.0)
                .map(|l| Rect::new(l.x0 + 96.0, top + 2.0, (l.x0 + 196.0).min(l.x1 - 32.0), top + 17.0)),
            scene_heads,
            origin: st.origin,
            px_per_tick,
        };
        layout.sections = doc
            .sections
            .iter()
            .map(|sc| {
                let r = layout.section_lane;
                (sc.id, Rect::new(layout.x_of(sc.start), r.y0 + 2.0, layout.x_of(sc.end()), r.y1 - 2.0))
            })
            .filter(|(_, r)| r.x1 > ruler.x0 && r.x0 < ruler.x1)
            .collect();
        let mut clips = Vec::new();
        let mut takes = Vec::new();
        for p in doc.placements.values() {
            let Some(c) = doc.clips.get(&p.clip) else { continue };
            let track = match st.drag_rows {
                0 => Some(c.track),
                _ if c.is_auto() => Some(c.track),
                n if st.selection.contains(&p.id) => crate::arrange_edit::track_offset(doc, c.track, n),
                _ => Some(c.track),
            };
            // an automation clip sits in its parameter's lane
            let lane = c.auto.as_ref().map(|x| crate::automation::lane_of(doc, x).map(|l| l.id));
            let Some(row) = layout.rows.iter().find(|r| {
                Some(r.track) == track
                    && match lane {
                        None => r.kind == RowKind::Track,
                        Some(l) => l.is_some_and(|l| r.kind == RowKind::Lane(l)),
                    }
            }) else {
                continue;
            };
            let x0 = layout.x_of(p.start);
            let x1 = layout.x_of(p.start + p.length);
            if x1 <= timeline.x0 || x0 >= timeline.x1 {
                continue;
            }
            let lanes = if c.is_auto() { 0 } else { take_lanes(doc, row.track) };
            let bottom = if lanes > 0 { row.y + row.clip_h - 3.0 } else { row.y + row.h - 4.0 };
            let top = if c.is_auto() { row.y + 2.0 } else { row.y + 4.0 };
            let bottom = if c.is_auto() { row.y + row.h - 3.0 } else { bottom };
            let rect = Rect::new(x0 + 1.0, top, x1 - 1.0, bottom);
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
        layout.autos = layout
            .rows
            .iter()
            .filter_map(|r| {
                let (lane, target) = match r.kind {
                    RowKind::Lane(id) => (Some(id), doc.lanes.get(&id)?.target.clone()),
                    RowKind::Return | RowKind::Vca | RowKind::Master => {
                        let target = ParamTarget::Gain(r.track);
                        (crate::automation::lane_of(doc, &target).map(|l| l.id), target)
                    }
                    _ => return None,
                };
                let rect = Rect::new(timeline.x0, r.y, timeline.x1, r.y + r.h - 1.0);
                let points = lane
                    .and_then(|id| doc.lanes.get(&id))
                    .map(|l| {
                        l.points
                            .iter()
                            .map(|q| {
                                let pos = crate::automation::pos_of(doc, &target, q.value);
                                Point::new(layout.x_of(q.tick), crate::automation::y_of(rect, pos))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Some(AutoBox { track: r.track, lane, target, rect, points })
            })
            .collect();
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
        let l = self.launcher?;
        let x = l.x0 + 4.0 + i as f64 * SLOT_W;
        Some(Rect::new(x, row.y + 3.0, x + SLOT_W - 4.0, row.y + row.clip_h - 3.0))
    }

    /// What is under `pt`; with `doc`, the launcher's slots resolve to their clips.
    pub fn hit_with(&self, doc: Option<&Document>, pt: Point) -> Hit {
        if let Some((s, _)) = self.scene_heads.iter().find(|(_, r)| r.contains(pt)) {
            return Hit::Session(SessionHit::Scene(*s));
        }
        if self.add_scene.is_some_and(|r| r.contains(pt)) {
            return Hit::Session(SessionHit::AddScene);
        }
        if self.stop_all.is_some_and(|r| r.contains(pt)) {
            return Hit::Session(SessionHit::StopAll);
        }
        if self.launch_q.is_some_and(|r| r.contains(pt)) {
            return Hit::Session(SessionHit::Quant);
        }
        if let (Some(l), Some(doc)) = (self.launcher, doc)
            && l.contains(pt)
        {
            let Some(row) = self.row_at(pt.y) else { return Hit::Nothing };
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
                    Some(c) => SessionHit::Select(*scene, *c),
                    None if session_records(doc, row.track) => SessionHit::Record(row.track, *scene),
                    None => SessionHit::Stop(row.track),
                },
                RowKind::Lane(id) if doc.tracks.get(&row.track).is_some_and(|t| t.kind.has_clips()) => {
                    let Some(lane) = doc.lanes.get(&id) else { return Hit::Nothing };
                    match doc.auto_slots.get(&(*scene, lane.target.clone())) {
                        Some(c) if pt.x < cell.x0 + crate::session::PLAY_W.min(cell.height().max(16.0)) => {
                            SessionHit::LaneLaunch(id, *scene, *c)
                        }
                        Some(c) => SessionHit::Select(*scene, *c),
                        None => SessionHit::LaneStop(id, *scene),
                    }
                }
                _ => SessionHit::Nothing,
            });
        }
        if self.snap.contains(pt) {
            return Hit::Snap;
        }
        if self.ruler.contains(pt) {
            if let Some(doc) = doc
                && pt.y < self.ruler.y0 + LOOP_STRIP_H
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
        if let Some(a) = self.autos.iter().find(|a| a.rect.contains(pt)) {
            if let Some(lane) = a.lane
                && let Some(index) = a.points.iter().position(|q| (*q - pt).hypot() <= POINT_GRAB)
            {
                return Hit::AutoPoint { lane, index };
            }
            let pos = crate::automation::pos_at(a.rect, pt.y);
            return Hit::AutoLane { track: a.track, lane: a.lane, tick: self.tick_at(pt.x), pos };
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
            if inside(hc.auto) {
                return Hit::AutoToggle(t);
            }
            if inside(hc.lane_add) {
                return Hit::LaneAdd(t);
            }
            if let (true, RowKind::Lane(id)) = (inside(hc.lane_remove), row.kind) {
                return Hit::LaneRemove(id);
            }
            if inside(hc.clips_src) {
                return Hit::Source(t, crate::session::Part::Clips);
            }
            if inside(hc.auto_src) {
                return Hit::Source(t, crate::session::Part::Automation);
            }
            return Hit::Header(t);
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
    /// The automation button: show, hide or start the track's lanes.
    pub auto: Option<Rect>,
    /// The source switch's clips half: launcher or arrangement.
    pub clips_src: Option<Rect>,
    /// The source switch's automation half: launcher or arrangement.
    pub auto_src: Option<Rect>,
    /// A lane header's add-lane button.
    pub lane_add: Option<Rect>,
    /// A lane header's remove-lane button.
    pub lane_remove: Option<Rect>,
}

/// The header controls of `row` in the header column `headers`. Mute,
/// solo, arm, monitoring and the fader live in the mixer; a header names
/// the track and says where its clips and automation come from.
pub fn header_controls(row: &Row, headers: Rect) -> HeaderControls {
    let (x1, y0, y1) = (headers.x1, row.y, row.y + row.h);
    match row.kind {
        RowKind::Group => {
            let cy = y0 + 17.0;
            HeaderControls { auto: Some(Rect::new(x1 - 30.0, cy - 9.0, x1 - 10.0, cy + 9.0)), ..Default::default() }
        }
        RowKind::Track => {
            let cy = if row.compact() { y0 + row.clip_h / 2.0 } else { y0 + 17.0 };
            // the source switch is a pair of icons; the lanes button lines
            // up with a group's
            let icon = |x: f64| Some(Rect::new(x, cy - 9.0, x + 20.0, cy + 9.0));
            HeaderControls {
                auto: icon(x1 - 30.0),
                clips_src: icon(x1 - 78.0),
                auto_src: icon(x1 - 57.0),
                ..Default::default()
            }
        }
        RowKind::Return | RowKind::Vca | RowKind::Master => HeaderControls::default(),
        RowKind::Lane(_) => {
            let cy = (y0 + y1) / 2.0;
            let small = |x: f64| Some(Rect::new(x, cy - 9.0, x + 18.0, cy + 9.0));
            HeaderControls { lane_add: small(x1 - 50.0), lane_remove: small(x1 - 28.0), ..Default::default() }
        }
    }
}

fn track_label(doc: &Document, t: &Track) -> String {
    match t.kind {
        TrackKind::Track => {
            let ins = t.instrument_zone.and_then(|g| sat_modules::instrument::label(doc, g));
            let ins = ins.unwrap_or_else(|| "empty".into());
            if t.frozen.is_some() { format!("frozen · {ins}") } else { ins }
        }
        _ => String::new(),
    }
}

/// Draws a small square toggle button ("m", "s") in `r`.
fn small_button(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str, on: Option<Rgba>) -> Rect {
    let cy = r.center().y;
    match on {
        Some(c) => {
            p.rrect(r, 3.0, c.alpha(0.16));
            p.rrect_stroke(r.inset(-0.5), 3.0, 1.0, c.alpha(0.6));
            p.text(r.center().x, cy, label, &TextStyle::mono(11.0, c), Align::Center);
        }
        None => {
            p.rrect(r, 3.0, th.c.bg_control);
            p.rrect_stroke(r.inset(-0.5), 3.0, 1.0, th.c.border_strong.alpha(0.55));
            p.text(r.center().x, cy, label, &TextStyle::mono(11.0, th.c.text_primary), Align::Center);
        }
    }
    r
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
    l: &ArrangeLayout,
) {
    let c = &th.c;
    let b = l.bounds;
    crate::area::region(p, th, b);

    // area header: editor type, what is in the song, snap and zoom
    let (_, hx) = crate::area::header(p, th, b, crate::area::EditorType::Arrange);
    let ty = b.y0 + TOOLBAR_H / 2.0;
    let tracks = doc.tracks.values().filter(|t| t.kind == TrackKind::Track).count();
    let bars = doc.placements.values().map(|pl| pl.start.0 + pl.length.0).max().unwrap_or(0).max(0).div_euclid(PPQ * 4);
    let note_end = if session.any_launcher() { crate::session::back_button(b).x0 } else { snap_button(b).x0 - 52.0 };
    crate::area::note(p, th, hx, ty, &format!("{tracks} tracks · {bars} bars"), note_end - 12.0 - hx);
    let mut x = b.x1 - 12.0;
    for icon in [Icon::Plus, Icon::Search] {
        let r = Rect::new(x - 26.0, ty - 11.0, x, ty + 11.0);
        crate::area::icon_button(p, th, r, icon);
        x -= 32.0;
    }
    let snap = l.snap;
    p.rrect(snap, 5.0, c.neutral_3);
    p.rrect_stroke(snap.inset(-0.5), 5.0, 1.0, c.border_default);
    p.text(snap.x0 + 8.0, ty, snap_label(st.snap), &TextStyle::mono(12.0, c.text_strong), Align::Left);
    icons::draw(p, Icon::ChevronDown, Rect::new(snap.x1 - 20.0, ty - 6.0, snap.x1 - 8.0, ty + 6.0), c.text_secondary);
    p.text(snap.x0 - 10.0, ty, "snap", &TextStyle::mono(12.0, c.text_secondary), Align::Right);

    // header column above the ruler
    let hr = Rect::new(b.x0, l.ruler.y0, b.x0 + HEADER_W, l.ruler.y1);
    p.rect(hr, c.bg_surface);
    icons::draw(p, Icon::Plus, Rect::new(hr.x1 - 26.0, hr.y1 - 26.0, hr.x1 - 12.0, hr.y1 - 12.0), c.text_secondary);

    // timeline background, grid
    p.rect(l.timeline, c.bg_base);
    let bar_ticks = PPQ * 4;
    let first_bar = (l.tick_at(l.timeline.x0).0.div_euclid(bar_ticks)).max(0);
    let last_bar = l.tick_at(l.timeline.x1).0.div_euclid(bar_ticks) + 1;
    p.clip(Rect::new(l.ruler.x0, l.ruler.y0, l.timeline.x1, l.timeline.y1), |p| {
        let lr = doc.loop_range;
        // ruler
        p.rect(l.ruler, c.bg_surface);
        p.hline(l.ruler.x0, l.ruler.x1, l.ruler.y1 - 1.0, c.border_default);
        let strip = Rect::new(l.ruler.x0, l.ruler.y0 + 3.0, l.ruler.x1, l.ruler.y0 + 15.0);
        {
            // the brace shows dimmed while the loop is off, so it can still be dragged
            let (x0, x1) = (l.x_of(lr.start), l.x_of(lr.end));
            let band = Rect::new(x0, strip.y0, x1, strip.y1);
            let (fill, edge, text) = if lr.enabled {
                (Rgba::hex(0x3a3a3a), c.text_strong, c.text_max)
            } else {
                (Rgba::hex(0x262626), c.text_secondary.alpha(0.6), c.text_secondary)
            };
            p.rect(band, fill);
            p.rect(Rect::new(x0, strip.y0, x0 + 2.0, strip.y1 + 3.0), edge);
            p.rect(Rect::new(x1 - 2.0, strip.y0, x1, strip.y1 + 3.0), edge);
            let len = lr.end.0 - lr.start.0;
            let label = if len % bar_ticks == 0 {
                format!("loop {} bars", len / bar_ticks)
            } else {
                format!("loop {:.2} bars", len as f64 / bar_ticks as f64)
            };
            p.text(x0 + 8.0, band.center().y, &label, &TextStyle::mono(10.0, text), Align::Left);
        }
        if let Some(ts) = st.time_sel.as_ref().filter(|t| t.is_range()) {
            let (x0, x1) = (l.x_of(ts.start), l.x_of(ts.end));
            p.rect(Rect::new(x0, l.section_lane.y1, x1, l.ruler.y1 - 1.0), c.accent_primary.alpha(0.18));
        }
        draw_sections(p, th, doc, st, l);
        for bar in first_bar..=last_bar {
            let x = l.x_of(Ticks(bar * bar_ticks));
            p.vline(x, l.ruler.y1 - 22.0, l.ruler.y1, c.border_default);
            p.text(
                x + 5.0,
                l.ruler.y1 - 12.0,
                &(bar + 1).to_string(),
                &TextStyle::mono(11.0, c.text_primary),
                Align::Left,
            );
            for beat in 1..4 {
                let bx = l.x_of(Ticks(bar * bar_ticks + beat * PPQ));
                p.vline(bx, l.ruler.y1 - 5.0, l.ruler.y1, c.border_subtle);
                p.vline(bx, l.timeline.y0, l.timeline.y1, Rgba::new(255, 255, 255, 6));
            }
            p.vline(x, l.timeline.y0, l.timeline.y1, c.border_subtle);
        }
        // section boundaries run down the timeline
        for sc in doc.sections.iter() {
            for t in [sc.start, sc.end()] {
                let x = l.x_of(t);
                if x > l.timeline.x0 && x < l.timeline.x1 {
                    p.vline(x, l.timeline.y0, l.timeline.y1, Rgba::new(255, 255, 255, 22));
                }
            }
        }
        if let Some(t) = st.section_drop {
            let x = l.x_of(t);
            p.rect(Rect::new(x - 1.0, l.section_lane.y0, x + 1.0, l.timeline.y1), c.accent_primary);
        }
        // dim outside the loop
        if lr.enabled {
            let (x0, x1) = (l.x_of(lr.start), l.x_of(lr.end));
            for r in [
                Rect::new(l.timeline.x0, l.timeline.y0, x0, l.timeline.y1),
                Rect::new(x1, l.timeline.y0, l.timeline.x1, l.timeline.y1),
            ] {
                p.rect(r, Rgba::new(0, 0, 0, 40));
            }
            for x in [x0, x1] {
                for k in 0..((l.timeline.height() / 6.0) as i64) {
                    let y = l.timeline.y0 + k as f64 * 6.0;
                    p.rect(Rect::new(x.floor(), y, x.floor() + 1.0, y + 3.0), c.text_secondary.alpha(0.5));
                }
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
            draw_row(p, th, doc, st, session, l, row);
        }
    });
    // what lies on the timeline stays inside it: clips scrolled past its
    // left edge never reach the headers or the launcher
    let body = Rect::new(l.timeline.x0, l.timeline.y0, l.timeline.x1, b.y1);
    p.clip(body, |p| {
        let tempo = doc.tempo_map().ok();
        for cb in &l.clips {
            match (&doc.clips.get(&cb.clip).and_then(|c| c.audio.as_ref()), &tempo) {
                (Some(a), Some(tempo)) => draw_audio_clip(p, th, doc, st, l, cb, a, tempo, sounds),
                _ if doc.clips.get(&cb.clip).is_some_and(|c| c.is_auto()) => draw_auto_clip(p, th, doc, st, l, cb),
                _ => draw_clip(p, th, doc, st, l, cb),
            }
        }
        if let Some(tempo) = &tempo {
            for k in &l.takes {
                draw_take(p, th, doc, l, k, tempo, sounds);
            }
        }
        draw_time_sel(p, th, st, l);
        // a track playing the session greys out its arrangement clips, and
        // a lane playing a launched automation clip its automation clips
        let silenced = |cl: &Clip| match &cl.auto {
            Some(x) => session.lanes.contains_key(x) || session.auto.contains(&cl.track),
            None => session.following.contains(&cl.track),
        };
        for cb in &l.clips {
            if doc.clips.get(&cb.clip).is_some_and(silenced) {
                p.rect(cb.rect, Rgba::new(10, 10, 10, 150));
            }
        }
        // playhead
        let x = l.x_of(tr.playhead);
        if x >= l.timeline.x0 && x <= l.timeline.x1 {
            p.vline(x, l.timeline.y0, l.timeline.y1, c.text_max);
        }
    });
    if l.launcher.is_some() {
        draw_launcher(p, th, doc, st, tr, session, l);
    }
    let x = l.x_of(tr.playhead);
    if x >= l.timeline.x0 && x <= l.timeline.x1 {
        p.vline(x, l.ruler.y0 + 16.0, l.ruler.y1, c.text_max);
        let mut tri = vello::kurbo::BezPath::new();
        tri.move_to((x - 5.0, l.ruler.y1 - 12.0));
        tri.line_to((x + 6.0, l.ruler.y1 - 12.0));
        tri.line_to((x + 0.5, l.ruler.y1 - 4.0));
        tri.close_path();
        p.path(&tri, c.text_max);
    }
    p.vline(l.headers.x1, l.ruler.y0, b.y1, c.border_default);
}

fn draw_row(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    st: &ArrangeState,
    session: &SessionView,
    l: &ArrangeLayout,
    row: &Row,
) {
    let c = &th.c;
    let t = &doc.tracks[&row.track];
    let tc = th.track(t.color.0);
    let hr = Rect::new(l.headers.x0, row.y, l.headers.x1, row.y + row.h);
    let lane = Rect::new(l.timeline.x0, row.y, l.timeline.x1, row.y + row.h);
    let selected = st.selected_track == Some(row.track) && row.kind == RowKind::Track;
    let indent = 14.0 + 10.0 * row.depth as f64;
    let hc = header_controls(row, l.headers);
    match row.kind {
        RowKind::Track | RowKind::Group => {
            p.rect(hr, if selected { c.bg_raised } else { c.bg_surface });
            p.rect(Rect::new(hr.x0, hr.y0, hr.x0 + 4.0, hr.y1), tc);
            if row.kind == RowKind::Group {
                p.rect(lane, Rgba::new(0, 0, 0, 0));
                let cy = hr.y0 + 17.0;
                let open = !st.collapsed.contains(&row.track);
                icons::draw(
                    p,
                    if open { Icon::ChevronDown } else { Icon::ChevronRight },
                    Rect::new(hr.x0 + indent - 2.0, cy - 5.0, hr.x0 + indent + 8.0, cy + 5.0),
                    c.text_secondary,
                );
                let w = p.text(
                    hr.x0 + indent + 16.0,
                    cy,
                    &st.typing(Rename::Track(t.id)).unwrap_or_else(|| t.name.clone()),
                    &TextStyle::sans(13.0, c.text_strong).medium(),
                    Align::Left,
                );
                let badge = Rect::new(hr.x0 + indent + 24.0 + w, cy - 8.0, hr.x0 + indent + 40.0 + w, cy + 8.0);
                p.rrect(badge, 8.0, c.bg_fill);
                p.text(
                    badge.center().x,
                    cy,
                    &t.children.len().to_string(),
                    &TextStyle::mono(10.0, c.text_secondary),
                    Align::Center,
                );
                draw_auto_button(p, th, doc, st, &hc, t);
                // children summary: one bar per child track's placements,
                // thicker as the row grows
                let kids: Vec<&Track> = t.children.iter().map(|k| &doc.tracks[k]).collect();
                let n = kids.len().max(1) as f64;
                let band = (row.h - 16.0) / n;
                let bar_h = (band - 3.0).clamp(3.0, 14.0);
                p.clip(lane.intersect(l.timeline), |p| {
                    for (i, k) in kids.iter().enumerate() {
                        let y = row.y + 8.0 + band * i as f64 + (band - bar_h) / 2.0;
                        for pl in doc.placements.values() {
                            if doc.clips.get(&pl.clip).is_some_and(|cl| cl.track == k.id) {
                                let (x0, x1) = (l.x_of(pl.start), l.x_of(pl.start + pl.length));
                                let r = Rect::new(x0 + 1.0, y, x1 - 1.0, y + bar_h);
                                p.rrect(r, 2.0, th.track(k.color.0).alpha(0.85));
                            }
                        }
                    }
                });
            } else {
                let cy = if row.compact() { hr.y0 + row.clip_h / 2.0 } else { hr.y0 + 17.0 };
                let name_w = hc.auto.map_or(hr.width(), |r| r.x0 - 6.0 - hr.x0 - indent);
                let name = st.typing(Rename::Track(t.id)).unwrap_or_else(|| t.name.clone());
                p.text_fit(hr.x0 + indent, cy, &name, &TextStyle::sans(13.0, c.text_strong).medium(), name_w);
                if !row.compact() {
                    p.text_fit(
                        hr.x0 + indent,
                        hr.y0 + 35.0,
                        &track_label(doc, t),
                        &TextStyle::sans(11.5, c.text_secondary),
                        hr.width() - indent - 12.0,
                    );
                }
                draw_auto_button(p, th, doc, st, &hc, t);
                draw_source_switch(p, th, &hc, session, row.track);
                draw_take_names(p, th, doc, st, row, hr);
            }
            if selected {
                p.rrect_stroke(hr.inset(-1.0), 0.0, 1.0, c.accent_primary_border);
            }
            p.hline(hr.x0, lane.x1, hr.y1 - 1.0, c.border_default);
        }
        RowKind::Return | RowKind::Vca | RowKind::Master | RowKind::Lane(_) => {
            let auto_bg = Rgba::hex(0x0e0e0e);
            p.rect(hr, auto_bg);
            p.rect(Rect::new(hr.x0, hr.y0, hr.x0 + 4.0, hr.y1), tc.alpha(0.45));
            p.rect(lane, Rgba::new(0, 0, 0, 64));
            let cy = hr.center().y;
            let target = match row.kind {
                RowKind::Lane(id) => doc.lanes.get(&id).map(|l| l.target.clone()),
                _ => Some(ParamTarget::Gain(row.track)),
            };
            let label = match row.kind {
                RowKind::Return => {
                    let letter = (b'a'
                        + doc
                            .tracks_in_order()
                            .iter()
                            .filter(|x| doc.tracks[x].kind == TrackKind::Return)
                            .position(|x| *x == row.track)
                            .unwrap_or(0) as u8) as char;
                    let badge = Rect::new(hr.x0 + 12.0, cy - 8.0, hr.x0 + 26.0, cy + 8.0);
                    p.rrect(badge, 3.0, c.bg_fill);
                    p.text(
                        badge.center().x,
                        cy,
                        &letter.to_string(),
                        &TextStyle::mono(10.0, c.text_secondary),
                        Align::Center,
                    );
                    p.text(hr.x0 + 34.0, cy, &t.name, &TextStyle::sans(12.5, c.text_strong).medium(), Align::Left);
                    "gain"
                }
                RowKind::Vca => {
                    let name = st.typing(Rename::Track(t.id)).unwrap_or_else(|| t.name.clone());
                    let w = hr.x1 - 112.0 - (hr.x0 + 12.0);
                    p.text_fit(hr.x0 + 12.0, cy, &name, &TextStyle::sans(12.5, c.text_strong).medium(), w);
                    "vca gain"
                }
                RowKind::Master => {
                    icons::draw(
                        p,
                        Icon::Pulse,
                        Rect::new(hr.x0 + 12.0, cy - 6.0, hr.x0 + 24.0, cy + 6.0),
                        c.text_secondary,
                    );
                    p.text(hr.x0 + 32.0, cy, "master", &TextStyle::sans(12.5, c.text_strong).medium(), Align::Left);
                    "level"
                }
                _ => {
                    let name = target.as_ref().map_or_else(String::new, |x| crate::automation::lane_name(doc, x));
                    let x0 = hr.x0 + indent + 10.0;
                    let w = hc.lane_add.map_or(hr.x1, |r| r.x0) - 6.0 - x0;
                    p.text_fit(x0, cy, &name, &TextStyle::mono(11.0, c.text_secondary), w);
                    // + only while the track has a lane left to add
                    let more = crate::automation::track_targets(doc, row.track)
                        .iter()
                        .filter_map(|(x, _)| x.as_ref())
                        .any(|x| crate::automation::lane_of(doc, x).is_none());
                    let add = hc.lane_add.filter(|_| more);
                    for (r, ic) in [(add, Icon::Plus), (hc.lane_remove, Icon::Close)] {
                        if let Some(r) = r {
                            p.rrect(r, 3.0, c.bg_control);
                            icons::draw(p, ic, r.inset(-5.0), c.text_secondary);
                        }
                    }
                    ""
                }
            };
            if !label.is_empty() {
                let field = Rect::new(hr.x1 - 120.0, cy - 10.0, hr.x1 - 40.0, cy + 10.0);
                p.rrect(field, 5.0, c.bg_control);
                p.rrect_stroke(field.inset(-0.5), 5.0, 1.0, c.border_default);
                p.text(field.x0 + 8.0, cy, label, &TextStyle::mono(11.0, c.text_primary), Align::Left);
                icons::draw(
                    p,
                    Icon::ChevronDown,
                    Rect::new(field.x1 - 16.0, cy - 4.0, field.x1 - 6.0, cy + 4.0),
                    c.text_secondary,
                );
            }
            if let Some(a) = l.autos.iter().find(|a| (a.rect.y0 - row.y).abs() < 0.5) {
                p.clip(lane.intersect(l.timeline), |p| draw_automation(p, th, doc, st, a));
            }
            p.hline(hr.x0, lane.x1, hr.y1 - 1.0, c.border_subtle);
        }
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
    let blink = (tr.playhead.0 / (PPQ / 2)) % 2 == 0;
    p.rect(band, c.bg_surface);
    p.hline(band.x0, band.x1, band.y1 - 1.0, c.border_default);
    p.text(band.x0 + 8.0, band.y0 + 9.0, "clip launcher", &TextStyle::mono(10.0, c.text_secondary), Align::Left);
    p.clip(band, |p| {
        for (id, h) in &l.scene_heads {
            let name = doc.scenes.iter().find(|s| s.id == *id).map_or("", |s| s.name.as_str());
            let clips: Vec<(TrackId, ClipId)> =
                doc.slots.iter().filter(|((s, _), _)| s == id).map(|((_, t), c)| (*t, *c)).collect();
            let on = !clips.is_empty() && clips.iter().all(|(t, c)| session.plays(Col::Track(*t), Some(*id), *c));
            p.rrect(*h, 3.0, if on { c.bg_control } else { c.bg_fill });
            let tri = Rect::new(h.x0 + 6.0, h.center().y - 4.5, h.x0 + 15.0, h.center().y + 4.5);
            icons::draw(p, Icon::Play, tri, if on { c.accent_primary } else { c.text_secondary });
            p.text_fit(h.x0 + 20.0, h.center().y, name, &TextStyle::mono(11.0, c.text_strong), h.width() - 24.0);
        }
        if let Some(a) = l.add_scene {
            p.rrect(a, 3.0, c.bg_surface.alpha(0.7));
            p.rrect_stroke(a.inset(-0.5), 3.0, 1.0, c.border_subtle);
            icons::draw(
                p,
                Icon::Plus,
                Rect::new(a.center().x - 5.0, a.center().y - 5.0, a.center().x + 5.0, a.center().y + 5.0),
                c.text_secondary,
            );
        }
        if let Some(q) = l.launch_q {
            // how long launches wait; click for the next setting
            p.rrect(q, 3.0, c.bg_control);
            p.rrect_stroke(q.inset(-0.5), 3.0, 1.0, c.border_default);
            let cy = q.center().y;
            p.text(q.x0 + 6.0, cy, "launch", &TextStyle::mono(10.0, c.text_secondary), Align::Left);
            let label = doc.launch_quant.label();
            p.text(q.x1 - 16.0, cy, label, &TextStyle::mono(10.5, c.text_strong), Align::Right);
            icons::draw(p, Icon::ChevronDown, Rect::new(q.x1 - 13.0, cy - 4.0, q.x1 - 5.0, cy + 4.0), c.text_secondary);
        }
        if let Some(s) = l.stop_all {
            let any = !session.playing.is_empty();
            let sq = Rect::new(s.center().x - 4.0, s.center().y - 4.0, s.center().x + 4.0, s.center().y + 4.0);
            p.rect(sq, if any { c.text_max } else { c.text_secondary.alpha(0.6) });
        }
    });
    let body = Rect::new(lr.x0, lr.y0, lr.x1, lr.y1);
    p.clip(body, |p| {
        p.rect(body, c.bg_base);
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
                        let col = Col::Track(row.track);
                        let scene = *scene;
                        let linked = clip.is_some_and(|c| crate::session::slots_of(doc, c.id) > 1);
                        let typing = clip.and_then(|c| st.typing(Rename::Clip(c.id)));
                        let live = clip.is_some_and(|c| sat_modules::live::clip_is_live(doc, c.id));
                        let slot = crate::session::Slot {
                            col,
                            scene,
                            clip,
                            follows,
                            blink,
                            armed,
                            recording,
                            live,
                            linked,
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
                            let ink = if session.plays(col, Some(scene), clip.id) {
                                Rgba::hex(0x0b0b0b)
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
                    let Some(lane) = doc.lanes.get(&id) else { continue };
                    p.rect(strip, Rgba::new(0, 0, 0, 24));
                    for (i, (scene, _)) in l.scene_heads.iter().enumerate() {
                        let Some(cell) = l.slot_rect(row, i) else { continue };
                        let clip = doc.auto_slots.get(&(*scene, lane.target.clone())).and_then(|id| doc.clips.get(id));
                        let col = Col::Lane(&lane.target);
                        let linked = clip.is_some_and(|c| crate::session::slots_of(doc, c.id) > 1);
                        let typing = clip.and_then(|c| st.typing(Rename::Clip(c.id)));
                        let slot = crate::session::Slot {
                            col,
                            scene: *scene,
                            clip,
                            follows: false,
                            blink,
                            armed: false,
                            recording: false,
                            live: false,
                            linked,
                            typing: typing.as_deref(),
                        };
                        crate::session::draw_slot(p, th, session, st.selected_clip, tr, &slot, cell);
                        // the clip's curve, behind its name
                        if let Some(clip) = clip {
                            let x0 = cell.x0 + crate::session::PLAY_W.min(cell.height().max(16.0)) + 3.0;
                            let env = Rect::new(x0, cell.y0 + 3.0, cell.x1 - 3.0, cell.y1 - 3.0);
                            let len = clip.length.0.max(1) as f64;
                            let ink = if session.plays(col, Some(*scene), clip.id) {
                                Rgba::hex(0x0b0b0b)
                            } else {
                                c.text_max.alpha(0.55)
                            };
                            p.clip(env, |p| {
                                draw_envelopes(p, doc, clip, env, |ct| env.x0 + ct / len * env.width(), 0.0, len, ink)
                            });
                        }
                    }
                }
                RowKind::Group => {
                    let kids = crate::session::tracks_of(doc, row.track);
                    for (i, (scene, _)) in l.scene_heads.iter().enumerate() {
                        let Some(cell) = l.slot_rect(row, i) else { continue };
                        let cell = Rect::new(cell.x0, cell.y0, cell.x1, cell.y0 + (row.clip_h - 6.0).min(26.0));
                        p.rrect(cell, 1.0, c.bg_surface.alpha(0.6));
                        let n = kids.len().max(1) as f64;
                        let w = (cell.width() - 26.0) / n;
                        for (k, t) in kids.iter().enumerate() {
                            let x = cell.x0 + 22.0 + k as f64 * w;
                            if let Some(clip) = doc.slots.get(&(*scene, *t)).and_then(|id| doc.clips.get(id)) {
                                let on = session.plays(Col::Track(*t), Some(*scene), clip.id);
                                let col = th.track(clip.color.0).alpha(if on { 1.0 } else { 0.55 });
                                p.rect(Rect::new(x, cell.center().y - 2.5, x + w - 2.0, cell.center().y + 2.5), col);
                            }
                        }
                        let tri =
                            Rect::new(cell.x0 + 6.0, cell.center().y - 4.5, cell.x0 + 15.0, cell.center().y + 4.5);
                        icons::draw(p, Icon::Play, tri, c.text_secondary);
                    }
                }
                _ => p.rect(strip, Rgba::new(0, 0, 0, 40)),
            }
            p.hline(strip.x0, strip.x1, strip.y1 - 1.0, c.border_subtle);
        }
    });
    p.vline(lr.x1, l.ruler.y0, lr.y1, c.border_default);
}

/// The two halves of a track's source switch: "clip" and "auto", lit
/// (accent) while that part comes from the launcher, dim while it plays
/// the arrangement.
fn draw_source_switch(p: &mut Painter<'_>, th: &Theme, hc: &HeaderControls, session: &SessionView, t: TrackId) {
    let c = &th.c;
    let (Some(a), Some(b)) = (hc.clips_src, hc.auto_src) else { return };
    // one pill holding both halves; a half lit in the accent plays from the launcher
    let pill = a.union(b);
    p.rrect(pill, 4.0, c.bg_control);
    p.rrect_stroke(pill.inset(-0.5), 4.0, 1.0, c.border_default);
    for (r, icon, on) in
        [(a, Icon::Clip, session.following.contains(&t)), (b, Icon::Envelope, session.auto.contains(&t))]
    {
        if on {
            p.rrect(r, 4.0, c.accent_primary.alpha(0.2));
            p.rrect_stroke(r.inset(-0.5), 4.0, 1.0, c.accent_primary.alpha(0.8));
        }
        icons::draw(p, icon, r.inset(-4.0), if on { c.accent_primary } else { c.text_secondary });
    }
}

/// The automation button: lit while the track's lanes show.
fn draw_auto_button(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    st: &ArrangeState,
    hc: &HeaderControls,
    t: &Track,
) {
    let Some(r) = hc.auto else { return };
    let has = crate::automation::has_lanes(doc, t.id);
    let on = has && !st.hidden_lanes.contains(&t.id);
    small_button(p, th, r, "", on.then_some(th.c.accent_primary));
    icons::draw(p, Icon::Pulse, r.inset(-5.0), if on { th.c.accent_primary } else { th.c.text_primary });
}

/// Draws a lane: its curve between breakpoints and, outside them, the
/// target's own value (which plays there), dimmed.
fn draw_automation(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, a: &AutoBox) {
    use crate::automation::{fmt_value, pos_of, y_of};
    let c = &th.c;
    let r = a.rect;
    let base = doc.base_value(&a.target).map(|v| y_of(r, pos_of(doc, &a.target, v)));
    let lane = a.lane.and_then(|id| doc.lanes.get(&id));
    let points: Vec<&Breakpoint> = lane.map(|l| l.points.iter().collect()).unwrap_or_default();
    let dim = c.text_secondary.alpha(0.7);
    let (Some(first), Some(last)) = (a.points.first(), a.points.last()) else {
        if let Some(y) = base {
            p.polyline(&[Point::new(r.x0, y), Point::new(r.x1, y)], 1.0, dim);
        }
        return;
    };
    if let Some(y) = base {
        p.polyline(&[Point::new(r.x0, y), Point::new(first.x, y)], 1.0, dim);
        p.polyline(&[Point::new(last.x, y), Point::new(r.x1, y)], 1.0, dim);
    }
    let mut line = vec![*first];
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
    p.polyline(&line, 1.25, c.text_strong);
    if let Some(b) = st.auto_box.filter(|b| b.overlaps(r)) {
        let b = b.intersect(r);
        p.rect(b, c.accent_primary.alpha(0.12));
        p.rrect_stroke(b, 0.0, 1.0, c.accent_primary_border);
    }
    for (i, q) in a.points.iter().enumerate() {
        let active = st.active_point.is_some_and(|(id, k)| Some(id) == a.lane && k == i);
        let picked = st.auto_sel.as_ref().is_some_and(|(id, v)| Some(*id) == a.lane && v.contains(&i));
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

fn draw_clip(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, l: &ArrangeLayout, cb: &ClipBox) {
    let c = &th.c;
    let Some(clip) = doc.clips.get(&cb.clip) else { return };
    let Some(pl) = doc.placements.get(&cb.placement) else { return };
    let col = th.track(clip.color.0);
    let muted = doc.tracks[&clip.track].mixer.mute;
    let frozen = doc.tracks[&clip.track].frozen.is_some();
    let col = if muted { col.mix(Rgba::hex(0x333333), 0.45) } else { col };
    // a frozen track's clips turn icy: they play a render, not their notes
    let col = if frozen { col.mix(Rgba::hex(0xa9c7d8), 0.45) } else { col };
    let r = cb.rect;
    let header_h = 17.0;
    p.rrect(r, 4.0, col.mix(Rgba::hex(0x111111), 0.16));
    p.clip(r, |p| {
        p.rect(Rect::new(r.x0, r.y0, r.x1, r.y0 + header_h), col);
        p.text_fit(
            r.x0 + 6.0,
            r.y0 + header_h / 2.0,
            &st.typing(Rename::Clip(clip.id)).unwrap_or_else(|| clip.name.clone()),
            &TextStyle::sans(11.5, c.on_accent_primary).medium(),
            r.width() - 12.0,
        );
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
            let bars = clip.length.0 as f64 / (PPQ * 4) as f64;
            let len = if clip.length.0 % (PPQ * 4) == 0 { format!("{bars:.0} bar") } else { format!("{bars:.2} bar") };
            let info = if clip.looped { format!("{len} · loop") } else { len };
            let ink = c.on_accent_primary.alpha(0.7);
            p.text(r.x1 - 6.0, r.y0 + header_h / 2.0, &info, &TextStyle::mono(10.0, ink), Align::Right);
        }
        // note thumbnail
        let body = Rect::new(r.x0 + 2.0, r.y0 + header_h + 3.0, r.x1 - 2.0, r.y1 - 3.0);
        let feed = sat_modules::clip_sources(doc, clip.id).first().copied();
        let mut notes = sat_modules::clip_notes(doc, clip.id);
        let reseeds = feed.is_some_and(|m| sat_modules::reseeds(doc, m));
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
                if reseeds && k > 0 {
                    notes = sat_modules::effective_notes_at(doc, feed.unwrap(), clip.id, k as u64);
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
    p.rrect_stroke(r.inset(-0.5), 4.0, 1.0, col.alpha(0.7));
    draw_selection(p, th, st, cb);
}

/// Draws an automation clip placed in its lane's row: a tinted box with
/// its curve across it (repeating as it loops) and its name in the corner.
fn draw_auto_clip(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, l: &ArrangeLayout, cb: &ClipBox) {
    let c = &th.c;
    let Some(clip) = doc.clips.get(&cb.clip) else { return };
    let Some(pl) = doc.placements.get(&cb.placement) else { return };
    let col = th.track(clip.color.0);
    let r = cb.rect;
    p.rrect(r, 3.0, c.bg_base);
    p.rrect(r, 3.0, col.alpha(0.30));
    p.clip(r, |p| {
        let len = clip.length.0.max(1);
        let mut k = (pl.offset.0 / len + 1) * len;
        while k < pl.offset.0 + pl.length.0 {
            let x = l.x_of(pl.start + Ticks(k - pl.offset.0));
            p.vline(x, r.y0, r.y1, col.alpha(0.45));
            k += len;
        }
        let body = Rect::new(r.x0 + 1.0, r.y0 + 3.0, r.x1 - 1.0, r.y1 - 3.0);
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
        let name = st.typing(Rename::Clip(clip.id)).unwrap_or_else(|| clip.name.clone());
        p.text_fit(r.x0 + 5.0, r.y0 + 8.0, &name, &TextStyle::mono(10.0, c.text_strong), r.width() - 10.0);
    });
    p.rrect_stroke(r.inset(-0.5), 3.0, 1.0, col.alpha(0.9));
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
    let len = clip.length.0.max(1) as f64;
    for (i, (target, pts)) in clip.envelopes.iter().enumerate().take(3) {
        if pts.is_empty() {
            continue;
        }
        let pos = |v: f32| crate::automation::pos_of(doc, target, v);
        let y = |v: f32| crate::automation::y_of(body, pos(v));
        let mut line = Vec::new();
        // each loop pass of the clip repeats its envelope
        let mut pass = (from / len).floor();
        while pass * len < to {
            let base = pass * len;
            let first = pts[0];
            let last = pts[pts.len() - 1];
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
        let a = if i == 0 { 0.85 } else { 0.4 };
        p.polyline(&line, 1.2, ink.alpha(a));
    }
}

/// The song sections in the ruler's section lane: coloured tabs with their
/// names (and the name being typed while renaming).
fn draw_sections(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, l: &ArrangeLayout) {
    let c = &th.c;
    for (id, r) in &l.sections {
        let Some(sc) = doc.sections.iter().find(|s| s.id == *id) else { continue };
        let col = th.track(sc.color.0);
        let selected = st.selected_section == Some(*id);
        let r = Rect::new(r.x0 + 1.0, r.y0, r.x1 - 1.0, r.y1);
        p.rrect(r, 3.0, col.mix(Rgba::hex(0x111111), if selected { 0.15 } else { 0.55 }));
        p.rect(Rect::new(r.x0, r.y0, r.x0 + 2.0, r.y1), col);
        if selected {
            p.rrect_stroke(r.inset(-0.5), 3.0, 1.0, c.text_max);
        }
        let name = st.typing(Rename::Section(*id)).unwrap_or_else(|| sc.name.clone());
        let style = TextStyle::mono(10.5, if selected { c.text_max } else { c.text_strong });
        p.clip(r, |p| {
            p.text(r.x0 + 7.0, r.center().y, &name, &style, Align::Left);
        });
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
        p.rrect_stroke(r.inset(1.0), 4.0, 2.0, c.accent_primary);
        if r.width() > 24.0 {
            let cy = r.center().y + 4.0;
            for x in [r.x0 + 3.0, r.x1 - 5.0] {
                p.rrect(Rect::new(x, cy - 7.0, x + 2.0, cy + 7.0), 1.0, c.accent_primary);
            }
        }
    } else if st.selected_clip == Some(cb.clip) {
        let w = if st.selection.is_empty() { 2.0 } else { 1.0 };
        let a = if st.selection.is_empty() { 1.0 } else { 0.45 };
        p.rrect_stroke(r.inset(1.0), 4.0, w, c.accent_primary.alpha(a));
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
        let lane = Rect::new(hr.x0 + 14.0, y, hr.x1 - 12.0, y + TAKE_H - 1.0);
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
    let col = if doc.tracks[&clip.track].mixer.mute { col.mix(Rgba::hex(0x333333), 0.45) } else { col };
    let r = cb.rect;
    let origin = (pl.start.0 - pl.offset.0) as f64;
    let gain = 10f32.powf(a.gain_db / 20.0);
    p.rrect(r, 3.0, col.mix(Rgba::hex(0x111111), 0.38));
    p.clip(r, |p| {
        // the comp's waveform, take by take
        let (cy, half) = (r.center().y + 2.0, (r.height() - 8.0) / 2.0);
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
                    p.text_fit(x.max(r.x0) + 6.0, r.y0 + 9.0, &t.name, &TextStyle::sans(10.5, c.text_max), w);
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
                p.rrect_stroke(sq, 0.0, 1.0, Rgba::hex(0x111111));
            }
        }
    });
    p.rrect_stroke(r.inset(-0.5), 3.0, 1.0, col.alpha(0.7));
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
    p.rect(r, col.mix(Rgba::hex(0x111111), 0.16));
    // the stretches of the comp this take plays
    let mut segs = a.comp.iter().enumerate().filter(|(_, s)| s.take == k.take).peekable();
    if segs.peek().is_some() {
        for (i, s) in segs {
            let end = a.comp.get(i + 1).map_or(clip.length.0, |n| n.start.0);
            let (x0, x1) = (l.x_of_f(origin + s.start.0 as f64).max(r.x0), l.x_of_f(origin + end as f64).min(r.x1));
            if x1 > x0 {
                p.rect(Rect::new(x0, r.y0, x1, r.y1), col.mix(Rgba::hex(0x111111), 0.42));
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
