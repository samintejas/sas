//! Step editors for the bottom panel: the euclid's lanes (a row of steps per
//! lane, each with its own note, steps, pulses, rotation, rate and swing,
//! beside a dial of every lane's ring and the selected step's settings) and
//! the turing (knobs over one row of trigs, each showing its pitch).
//!
//! Both stretch to whatever height the panel has: euclid lanes share the
//! room (scrolling when there are too many), the dial grows with it.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::Editor;
use sat_modules::euclid::{self, Params as Lane};
use sat_modules::spec::note_name;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::arrange::TransportView;
use crate::controls;
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::TABS_H;
use crate::piano_roll::{TOOLS_H, clip_bar, clip_playhead};

/// Steps shown per page (the turing's).
pub const PAGE: usize = 16;
/// Ticks a page of euclid lanes spans: one bar.
pub const PAGE_TICKS: Ticks = Ticks(PPQ * 4);
/// Width of a generator's card (the turing's).
pub const GEN_W: f64 = 300.0;
/// Width of the euclid's dial card.
pub const DIAL_W: f64 = 264.0;
/// Shortest and tallest a lane row gets.
pub const ROW_H: (f64, f64) = (22.0, 46.0);
/// Height of the column labels above the lanes.
pub const HEAD_H: f64 = 20.0;
/// Height of the add-lane row.
pub const ADD_H: f64 = 28.0;
/// Width of a lane's name.
pub const NAME_W: f64 = 84.0;
/// Width of one lane setting.
pub const FIELD_W: f64 = 40.0;
/// The lane settings a row shows, in order.
pub const FIELDS: [&str; 9] = ["note", "steps", "hits", "rot", "acc", "rate", "vel", "swing", "gate"];

/// What the step editors show besides the document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepView {
    /// The page shown.
    pub page: usize,
    /// The euclid lane selected (the dial and inspector show it).
    pub lane: usize,
    /// The step selected on that lane.
    pub step: Option<usize>,
    /// How far the lanes are scrolled, in px.
    pub scroll: f64,
}

/// A setting of the selected step, in the dial card's inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepField {
    /// Velocity.
    Velocity,
    /// Chance of playing.
    Chance,
    /// Hits in the step.
    Ratchet,
    /// Timing offset.
    Nudge,
    /// Grace note before it.
    Flam,
}

impl StepField {
    /// Every field, in inspector order.
    pub const ALL: [StepField; 5] =
        [StepField::Velocity, StepField::Chance, StepField::Ratchet, StepField::Nudge, StepField::Flam];

    /// Its label.
    pub fn label(self) -> &'static str {
        match self {
            StepField::Velocity => "vel",
            StepField::Chance => "chance",
            StepField::Ratchet => "ratchet",
            StepField::Nudge => "nudge",
            StepField::Flam => "flam",
        }
    }

    /// The field's value in `st`, 0–1 for dragging.
    pub fn pos(self, st: &euclid::StepState) -> f64 {
        let e = &st.edit;
        match self {
            StepField::Velocity => st.velocity as f64,
            StepField::Chance => e.chance as f64,
            StepField::Ratchet => (e.ratchet as f64 - 1.0) / (Step::MAX_RATCHET as f64 - 1.0),
            StepField::Nudge => e.nudge as f64 + 0.5,
            StepField::Flam => f64::from(u8::from(e.flam)),
        }
    }

    /// `edit` with the field set from a 0–1 position.
    pub fn set(self, edit: Step, pos: f64) -> Step {
        let k = pos.clamp(0.0, 1.0) as f32;
        match self {
            StepField::Velocity => Step { velocity: Some((k * 100.0).round() / 100.0), ..edit },
            StepField::Chance => Step { chance: (k * 100.0).round() / 100.0, ..edit },
            StepField::Ratchet => Step { ratchet: (1.0 + k * (Step::MAX_RATCHET as f32 - 1.0)).round() as u8, ..edit },
            StepField::Nudge => Step { nudge: ((k - 0.5) * 100.0).round() / 100.0, ..edit },
            StepField::Flam => Step { flam: k >= 0.5, ..edit },
        }
    }

    /// The field's value as the inspector shows it.
    pub fn show(self, st: &euclid::StepState) -> String {
        let e = &st.edit;
        match self {
            StepField::Velocity => format!("{}%", (st.velocity * 100.0).round()),
            StepField::Chance => format!("{}%", (e.chance * 100.0).round()),
            StepField::Ratchet => format!("{}x", e.ratchet),
            StepField::Nudge => format!("{:+}%", (e.nudge * 100.0).round()),
            StepField::Flam => if e.flam { "on" } else { "off" }.into(),
        }
    }
}

/// One step cell (the turing's).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// Step index from the start of the clip.
    pub step: usize,
    /// The pitch it plays.
    pub pitch: u8,
    /// Where it is drawn.
    pub rect: Rect,
}

/// One euclid lane's row.
#[derive(Debug, Clone, PartialEq)]
pub struct LaneRow {
    /// The lane.
    pub lane: usize,
    /// The whole row.
    pub row: Rect,
    /// The mute dot.
    pub mute: Rect,
    /// The name (click to select the lane).
    pub name: Rect,
    /// Its settings, by lane parameter key.
    pub fields: Vec<(&'static str, Rect)>,
    /// Visible steps: index from the start of the clip, and where.
    pub cells: Vec<(usize, Rect)>,
    /// The remove button.
    pub remove: Rect,
}

/// What is under a point in a step editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StepHit {
    /// A turing step.
    Cell {
        /// Step index from the start of the clip.
        step: usize,
        /// Pitch.
        pitch: u8,
    },
    /// A euclid lane's step.
    LaneCell {
        /// The lane.
        lane: usize,
        /// Step index from the start of the clip.
        step: usize,
    },
    /// A lane setting.
    LaneField {
        /// The lane.
        lane: usize,
        /// The lane parameter key.
        key: &'static str,
    },
    /// A lane's mute dot.
    LaneMute(usize),
    /// A lane's name.
    LaneName(usize),
    /// A lane's remove button.
    LaneRemove(usize),
    /// The add-lane button.
    AddLane,
    /// The dial (the lane whose ring is nearest, if any).
    Dial(Option<usize>),
    /// A setting of the selected step.
    Inspect(StepField),
    /// A page button.
    Page(usize),
    /// A generator knob, by parameter key.
    Knob(&'static str),
    /// The generative / fixed switch.
    Mode,
    /// Clear hand edits.
    Clear,
    /// Bake the generator and edits into fixed steps.
    Bake,
    /// Make the clip a step longer (true) or shorter.
    Length(bool),
    /// Nothing editable.
    Nothing,
}

/// A step editor's geometry for one clip.
#[derive(Debug, Clone)]
pub struct StepGeom {
    /// The clip.
    pub clip: ClipId,
    /// The source module edited.
    pub module: ModuleId,
    /// Euclid or turing.
    pub editor: Editor,
    /// Step length (the turing's; the first lane's for the euclid).
    pub rate: Ticks,
    /// Steps across the clip (likewise).
    pub steps: usize,
    /// The page shown (clamped).
    pub page: usize,
    /// Page buttons.
    pub pages: Vec<Rect>,
    /// Visible turing cells.
    pub cells: Vec<Cell>,
    /// Euclid lane rows (visible ones).
    pub lanes: Vec<LaneRow>,
    /// Where lane rows are drawn (they are clipped to it).
    pub lanes_area: Rect,
    /// How far the lanes can scroll.
    pub max_scroll: f64,
    /// The add-lane button.
    pub add_lane: Option<Rect>,
    /// The dial: centre, and the radius of each lane's ring.
    pub dial: Option<(Point, Vec<f64>)>,
    /// The selected step's settings.
    pub inspect: Vec<(StepField, Rect)>,
    /// The selected lane (clamped).
    pub lane: usize,
    /// Generator knobs.
    pub knobs: Vec<(&'static str, Rect)>,
    /// Generative / fixed switch.
    pub mode: Option<Rect>,
    /// Clear button.
    pub clear: Option<Rect>,
    /// Bake button.
    pub bake: Option<Rect>,
    /// The euclid's clip length buttons (shorter, longer).
    pub length: Option<(Rect, Rect)>,
}

impl StepGeom {
    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> StepHit {
        if let Some(c) = self.cells.iter().find(|c| c.rect.contains(pt)) {
            return StepHit::Cell { step: c.step, pitch: c.pitch };
        }
        if self.lanes_area.contains(pt)
            && let Some(l) = self.lanes.iter().find(|l| l.row.contains(pt))
        {
            if let Some((step, _)) = l.cells.iter().find(|(_, r)| r.contains(pt)) {
                return StepHit::LaneCell { lane: l.lane, step: *step };
            }
            if let Some((key, _)) = l.fields.iter().find(|(_, r)| r.contains(pt)) {
                return StepHit::LaneField { lane: l.lane, key };
            }
            if l.mute.contains(pt) {
                return StepHit::LaneMute(l.lane);
            }
            if l.remove.contains(pt) {
                return StepHit::LaneRemove(l.lane);
            }
            return StepHit::LaneName(l.lane);
        }
        if let Some((f, _)) = self.inspect.iter().find(|(_, r)| r.contains(pt)) {
            return StepHit::Inspect(*f);
        }
        if let Some((c, rings)) = &self.dial {
            let d = (pt - *c).hypot();
            let outer = rings.first().copied().unwrap_or(0.0);
            if d <= outer + 10.0 {
                let near = rings
                    .iter()
                    .enumerate()
                    .min_by(|a, b| (a.1 - d).abs().total_cmp(&(b.1 - d).abs()))
                    .filter(|(_, r)| (*r - d).abs() < 10.0)
                    .map(|(i, _)| i);
                return StepHit::Dial(near);
            }
        }
        if let Some(i) = self.pages.iter().position(|r| r.contains(pt)) {
            return StepHit::Page(i);
        }
        if let Some((shorter, longer)) = self.length {
            if shorter.contains(pt) {
                return StepHit::Length(false);
            }
            if longer.contains(pt) {
                return StepHit::Length(true);
            }
        }
        if let Some((k, _)) = self.knobs.iter().find(|(_, r)| r.contains(pt)) {
            return StepHit::Knob(k);
        }
        let on = |r: Option<Rect>| r.is_some_and(|r| r.contains(pt));
        if on(self.add_lane) {
            StepHit::AddLane
        } else if on(self.mode) {
            StepHit::Mode
        } else if on(self.clear) {
            StepHit::Clear
        } else if on(self.bake) {
            StepHit::Bake
        } else {
            StepHit::Nothing
        }
    }

    /// The clip-relative tick a turing step starts at.
    pub fn tick_of(&self, step: usize) -> Ticks {
        Ticks(step as i64 * self.rate.0)
    }

    /// The lane row of `lane`, when it is visible.
    pub fn lane_row(&self, lane: usize) -> Option<&LaneRow> {
        self.lanes.iter().find(|l| l.lane == lane)
    }
}

/// The source module whose notes `clip`'s editor edits (the source tab
/// `pick`, see [`crate::panel::panel_source`]) and the editor it opens.
pub fn source(doc: &Document, clip: ClipId, pick: Option<ModuleId>) -> Option<(&Module, Editor)> {
    let m = doc.modules.get(&crate::panel::panel_source(doc, clip, pick)?)?;
    Some((m, sat_modules::editor_of(&m.kind)))
}

/// Lays out `n` cells of a page across `x0..x1`, with a wider gap every beat.
fn cell_xs(x0: f64, x1: f64, n: usize) -> Vec<(f64, f64)> {
    let (gap, beat_gap) = (3.0, 8.0);
    let beats = (n.saturating_sub(1) / 4) as f64;
    let w = ((x1 - x0) - gap * (n.saturating_sub(1)) as f64 - (beat_gap - gap) * beats) / n.max(1) as f64;
    let mut x = x0;
    (0..n)
        .map(|i| {
            if i > 0 {
                x += if i % 4 == 0 { beat_gap } else { gap };
            }
            let r = (x, x + w);
            x += w;
            r
        })
        .collect()
}

/// The name a lane shows: the drum rack pad its note plays, else the note.
pub fn lane_name(doc: &Document, track: TrackId, note: u8) -> String {
    sat_modules::rack::of_track(doc, track)
        .and_then(|r| sat_modules::rack::pads(doc, r).into_iter().find(|p| p.note == note))
        .map_or_else(|| note_name(note), |p| p.name().to_string())
}

/// Lays out the step editor at `r` (the whole bottom panel) for `clip`.
pub fn geometry(
    doc: &Document,
    clip: Option<ClipId>,
    pick: Option<ModuleId>,
    r: Rect,
    view: &StepView,
) -> Option<StepGeom> {
    let clip = doc.clips.get(&clip?)?;
    let (m, editor) = source(doc, clip.id, pick)?;
    let resolved = sat_modules::macros::resolved(doc, m);
    let lanes = if editor == Editor::Euclid { euclid::lanes(&resolved) } else { Vec::new() };
    let (rate, npages) = match editor {
        Editor::Turing => {
            let rate = sat_modules::gen_steps(doc, m.id, clip.id)?.rate;
            let steps = ((clip.length.0 + rate.0 - 1) / rate.0).max(1) as usize;
            (rate, steps.div_ceil(PAGE))
        }
        Editor::Euclid => (lanes[0].rate, ((clip.length.0 + PAGE_TICKS.0 - 1) / PAGE_TICKS.0).max(1) as usize),
        Editor::PianoRoll | Editor::Chords => return None,
    };
    let steps = ((clip.length.0 + rate.0 - 1) / rate.0).max(1) as usize;
    let page = view.page.min(npages - 1);
    let tools = Rect::new(r.x0, r.y0 + TABS_H, r.x1, r.y0 + TABS_H + TOOLS_H);
    let ty = tools.center().y;
    let pages: Vec<Rect> = if npages > 1 {
        (0..npages)
            .map(|i| {
                let x1 = r.x1 - 12.0 - (npages - 1 - i) as f64 * 30.0;
                Rect::new(x1 - 28.0, ty - 10.0, x1, ty + 10.0)
            })
            .collect()
    } else {
        Vec::new()
    };
    let body = Rect::new(r.x0, tools.y1, r.x1, r.y1);
    let mut g = StepGeom {
        clip: clip.id,
        module: m.id,
        editor,
        rate,
        steps,
        page,
        pages,
        cells: Vec::new(),
        lanes: Vec::new(),
        lanes_area: Rect::ZERO,
        max_scroll: 0.0,
        add_lane: None,
        dial: None,
        inspect: Vec::new(),
        lane: view.lane.min(lanes.len().saturating_sub(1)),
        knobs: Vec::new(),
        mode: None,
        clear: None,
        bake: None,
        length: None,
    };
    g.mode = Some(Rect::new(r.x0 + 12.0, ty - 10.0, r.x0 + 180.0, ty + 10.0));
    let right = g.pages.first().map_or(r.x1 - 12.0, |p| p.x0 - 46.0);
    g.bake = Some(Rect::new(right - 46.0, ty - 10.0, right, ty + 10.0));
    g.clear = Some(Rect::new(right - 96.0, ty - 10.0, right - 52.0, ty + 10.0));
    match editor {
        Editor::Euclid => {
            let x = r.x0 + 180.0 + LENGTH_X + 96.0;
            g.length =
                Some((Rect::new(x, ty - 9.0, x + 18.0, ty + 9.0), Rect::new(x + 22.0, ty - 9.0, x + 40.0, ty + 9.0)));
            lay_out_lanes(&mut g, &lanes, clip.length, body, view)
        }
        Editor::Turing => {
            let first = page * PAGE;
            let n = (steps - first).min(PAGE);
            let card = Rect::new(body.x0 + 8.0, body.y0 + 8.0, body.x0 + GEN_W, body.y1 - 8.0);
            let params = sat_modules::params_of(&m.kind);
            let cols = params.len().div_ceil(2).max(1);
            let kw = (card.width() - 16.0) / cols as f64;
            let kh = ((card.height() - 40.0) / 2.0).clamp(40.0, 96.0);
            for (i, p) in params.iter().enumerate() {
                let (col, row) = ((i % cols) as f64, (i / cols) as f64);
                let x = card.x0 + 8.0 + col * kw;
                let y = card.y0 + 30.0 + row * kh;
                g.knobs.push((p.key, Rect::new(x, y, x + kw, y + kh)));
            }
            let pitches = sat_modules::gen_steps(doc, m.id, clip.id).map(|s| s.pitches).unwrap_or_default();
            let xs = cell_xs(card.x1 + 64.0, body.x1 - 16.0, PAGE);
            let y0 = body.y0 + 12.0;
            // the trigs take what the note names and legend leave
            let h = (body.height() - 80.0).clamp(28.0, 220.0);
            for (i, (a, b)) in xs.iter().take(n).enumerate() {
                let pitch = pitches.get(first + i).copied().unwrap_or(60);
                g.cells.push(Cell { step: first + i, pitch, rect: Rect::new(*a, y0, *b, y0 + h) });
            }
        }
        Editor::PianoRoll | Editor::Chords => {}
    }
    Some(g)
}

/// Lays out the euclid's dial card and lane rows in `body`.
fn lay_out_lanes(g: &mut StepGeom, lanes: &[Lane], len: Ticks, body: Rect, view: &StepView) {
    // the dial card: rings over the selected step's settings
    let card = Rect::new(body.x0 + 8.0, body.y0 + 8.0, body.x0 + DIAL_W, body.y1 - 8.0);
    let insp_h = 56.0;
    let room = (card.height() - 36.0 - insp_h).min(card.width() - 24.0);
    if room > 40.0 {
        let outer = room / 2.0;
        let c = Point::new(card.center().x, card.y0 + 26.0 + outer);
        let n = lanes.len();
        let inner = outer * if n > 1 { 0.3 } else { 1.0 };
        let gap = if n > 1 { (outer - inner) / (n - 1) as f64 } else { 0.0 };
        g.dial = Some((c, (0..n).map(|i| outer - i as f64 * gap).collect()));
    }
    let iy = card.y1 - insp_h + 20.0;
    let fw = (card.width() - 16.0) / StepField::ALL.len() as f64;
    for (i, f) in StepField::ALL.iter().enumerate() {
        let x = card.x0 + 8.0 + i as f64 * fw;
        g.inspect.push((*f, Rect::new(x + 2.0, iy, x + fw - 2.0, iy + 30.0)));
    }
    // the lanes: share the height, scroll when they cannot
    let x0 = card.x1 + 12.0;
    let area = Rect::new(x0, body.y0 + 6.0 + HEAD_H, body.x1 - 8.0, body.y1 - 6.0 - ADD_H);
    g.lanes_area = area;
    let n = lanes.len().max(1) as f64;
    let rh = (area.height() / n).clamp(ROW_H.0, ROW_H.1);
    g.max_scroll = (rh * n - area.height()).max(0.0);
    let scroll = view.scroll.clamp(0.0, g.max_scroll);
    let cells_x0 = x0 + 18.0 + NAME_W + 6.0 + FIELD_W * FIELDS.len() as f64 + 12.0;
    let cells_x1 = area.x1 - 30.0;
    let t0 = g.page as i64 * PAGE_TICKS.0;
    let t1 = (t0 + PAGE_TICKS.0).min(len.0);
    let px = (cells_x1 - cells_x0) / PAGE_TICKS.0 as f64;
    for (i, l) in lanes.iter().enumerate() {
        let y = area.y0 + i as f64 * rh - scroll;
        if y + rh < area.y0 || y > area.y1 {
            continue;
        }
        let row = Rect::new(x0, y, area.x1, y + rh);
        let (cy, h) = (row.center().y, (rh - 6.0).min(26.0));
        let fields = FIELDS
            .iter()
            .enumerate()
            .map(|(j, k)| {
                let fx = x0 + 18.0 + NAME_W + 6.0 + j as f64 * FIELD_W;
                (*k, Rect::new(fx + 1.0, cy - h / 2.0, fx + FIELD_W - 1.0, cy + h / 2.0))
            })
            .collect();
        let mut cells = Vec::new();
        let rate = l.rate.0.max(1);
        let first = (t0 + rate - 1) / rate;
        let mut k = first;
        while k * rate < t1 {
            let a = cells_x0 + (k * rate - t0) as f64 * px;
            let b = cells_x0 + (((k + 1) * rate).min(t0 + PAGE_TICKS.0) - t0) as f64 * px;
            let pad = if b - a > 12.0 { 1.5 } else { 0.5 };
            cells.push((k as usize, Rect::new(a + pad, row.y0 + 3.0, b - pad, row.y1 - 3.0)));
            k += 1;
        }
        g.lanes.push(LaneRow {
            lane: i,
            row,
            mute: Rect::new(x0, cy - 8.0, x0 + 16.0, cy + 8.0),
            name: Rect::new(x0 + 18.0, row.y0, x0 + 18.0 + NAME_W, row.y1),
            fields,
            cells,
            remove: Rect::new(area.x1 - 22.0, cy - 9.0, area.x1 - 4.0, cy + 9.0),
        });
    }
    let ay = (area.y0 + rh * n - scroll).min(area.y1) + 4.0;
    g.add_lane = (lanes.len() < euclid::MAX_LANES).then(|| Rect::new(x0 + 18.0, ay, x0 + 18.0 + 92.0, ay + 20.0));
}

fn button(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str, on: bool) {
    crate::area::button(p, th, r, label, on);
}

/// Where the euclid's length label starts, right of the mode switch.
const LENGTH_X: f64 = 96.0;

fn label(p: &mut Painter<'_>, th: &Theme, x: f64, y: f64, k: &str, v: &str) -> f64 {
    let w = p.text(x, y, k, &TextStyle::mono(11.0, th.c.text_secondary), Align::Left);
    w + 6.0 + p.text(x + w + 6.0, y, v, &TextStyle::mono(12.0, th.c.text_strong), Align::Left) + 18.0
}

/// How a step looks.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Look {
    on: bool,
    velocity: f32,
    added: bool,
    removed: bool,
    chance: f32,
    ratchet: u8,
    flam: bool,
    nudge: f32,
    /// A hand-added note no step plays (off the grid) starts in it.
    extra: bool,
}

/// Draws the step editor for the selected clip and returns its geometry.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    clip: Option<ClipId>,
    pick: Option<ModuleId>,
    view: &StepView,
    tr: &TransportView,
    r: Rect,
) -> Option<StepGeom> {
    let c = &th.c;
    let clip_ref = clip_bar(p, th, doc, clip, pick, r)?;
    let g = geometry(doc, clip, pick, r, view)?;
    let m = &doc.modules[&g.module];
    let tools = Rect::new(r.x0, r.y0 + TABS_H, r.x1, r.y0 + TABS_H + TOOLS_H);
    let ty = tools.center().y;
    p.hline(tools.x0, tools.x1, tools.y1 - 1.0, c.border_subtle);
    let playhead = clip_playhead(doc, clip_ref, tr);
    for (i, pr) in g.pages.iter().enumerate() {
        button(p, th, *pr, &(i + 1).to_string(), i == g.page);
    }
    if !g.pages.is_empty() {
        let x = g.pages[0].x0 - 8.0;
        p.text(
            x,
            ty,
            if g.editor == Editor::Euclid { "bar" } else { "page" },
            &TextStyle::mono(11.0, c.text_secondary),
            Align::Right,
        );
    }
    // mode switch, edits, clear and bake
    let generating = sat_modules::generating(m);
    let mode = g.mode.unwrap();
    let half = Rect::new(mode.x0, mode.y0, mode.center().x, mode.y1);
    button(p, th, half, "generative", generating);
    button(p, th, Rect::new(mode.center().x, mode.y0, mode.x1, mode.y1), "fixed", !generating);
    let edits = if g.editor == Editor::Euclid {
        euclid::edit_count(doc, g.module, g.clip)
    } else {
        let (a, b) = sat_modules::edit_counts(doc, g.module, g.clip);
        a + b
    };
    let clear = g.clear.unwrap();
    let text = match (g.editor, edits) {
        (_, 0) => "no hand edits".to_string(),
        (Editor::Euclid, 1) => "1 step set".to_string(),
        (Editor::Euclid, n) => format!("{n} steps set"),
        (_, 1) => "1 hand edit".to_string(),
        (_, n) => format!("{n} hand edits"),
    };
    let ex = clear.x0 - 10.0;
    let w = p.text(ex, ty, &text, &TextStyle::mono(11.0, c.text_secondary), Align::Right);
    if edits > 0 {
        p.circle(Point::new(ex - w - 8.0, ty), 3.0, c.accent_warning);
    }
    button(p, th, clear, "clear", false);
    button(p, th, g.bake.unwrap(), "bake", false);
    let mut x = mode.x1 + 18.0;
    match g.editor {
        Editor::Euclid => {
            let lanes = euclid::lanes(&sat_modules::macros::resolved(doc, m));
            x += label(p, th, x, ty, "lanes", &lanes.len().to_string());
            let bars = clip_ref.length.0 as f64 / PAGE_TICKS.0 as f64;
            let lx = (mode.x1 + LENGTH_X).max(x);
            label(p, th, lx, ty, "length", &format!("{} bars", (bars * 100.0).round() / 100.0));
            if let Some((shorter, longer)) = g.length {
                button(p, th, shorter, "−", false);
                button(p, th, longer, "+", false);
            }
            draw_lanes(p, th, doc, &g, clip_ref, &lanes, view, playhead, r);
        }
        Editor::Turing => {
            let rate = format!("1/{}", PPQ * 4 / g.rate.0);
            x += label(p, th, x, ty, "length", &g.steps.to_string());
            label(p, th, x, ty, "rate", &rate);
            draw_turing(p, th, doc, &g, clip_ref, playhead.map(|t| (t.0 / g.rate.0) as usize), r);
        }
        Editor::PianoRoll | Editor::Chords => {}
    }
    Some(g)
}

/// How step `k` of `lane` looks for the clip.
#[allow(clippy::too_many_arguments)]
fn lane_look(
    l: &Lane,
    cycle: &[(bool, bool)],
    lane: usize,
    k: usize,
    edits: &[Step],
    fixed: Option<&[Note]>,
) -> (Look, Option<euclid::StepState>) {
    if let Some(notes) = fixed {
        let (a, b) = (k as i64 * l.rate.0, (k as i64 + 1) * l.rate.0);
        let n: Vec<&Note> = notes.iter().filter(|n| n.pitch == l.note && n.start.0 >= a && n.start.0 < b).collect();
        let look = Look {
            on: !n.is_empty(),
            velocity: n.iter().map(|n| n.velocity).fold(0.0, f32::max),
            chance: n.first().map_or(1.0, |n| n.chance),
            ratchet: n.len().max(1) as u8,
            ..Look::default()
        };
        return (look, None);
    }
    let e = edits.iter().find(|e| e.lane as usize == lane && e.step as usize == k);
    let st = l.state(cycle, lane as u16, k, e);
    let look = Look {
        on: st.on,
        velocity: st.velocity,
        // a lane with no pulses is a plain step row: nothing to mark as added
        added: st.on && !st.generated && l.hits > 0,
        removed: !st.on && st.generated,
        chance: st.edit.chance,
        ratchet: st.edit.ratchet,
        flam: st.edit.flam,
        nudge: st.edit.nudge,
        extra: false,
    };
    (look, Some(st))
}

#[allow(clippy::too_many_arguments)]
fn draw_lanes(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    g: &StepGeom,
    clip: &Clip,
    lanes: &[Lane],
    view: &StepView,
    playhead: Option<Ticks>,
    r: Rect,
) {
    let c = &th.c;
    let m = &doc.modules[&g.module];
    let generating = sat_modules::generating(m);
    let edits = euclid::edits(doc, g.module, g.clip);
    let fixed: Option<Vec<Note>> = (!generating).then(|| sat_modules::effective_notes(doc, g.module, g.clip));
    let cycles: Vec<Vec<(bool, bool)>> = lanes.iter().map(|l| l.cycle()).collect();
    let extra: Vec<Note> =
        doc.pattern(g.module, g.clip).map(|p| p.overrides.added.iter().copied().collect()).unwrap_or_default();
    let col = |i: usize| th.track(i as u8);
    let sel = g.lane;
    let resolved = sat_modules::macros::resolved(doc, m);
    // dial card
    let body_y0 = r.y0 + TABS_H + TOOLS_H;
    let card = Rect::new(r.x0 + 8.0, body_y0 + 8.0, r.x0 + DIAL_W, r.y1 - 8.0);
    p.rrect(card, 6.0, c.bg_field);
    p.rrect_stroke(card.inset(-0.5), 6.0, 1.0, c.border_default);
    p.text(card.x0 + 12.0, card.y0 + 14.0, &m.name, &TextStyle::mono(12.0, c.text_max).medium(), Align::Left);
    let sub = if generating { "generator + edits" } else { "fixed steps" };
    p.text(card.x1 - 12.0, card.y0 + 14.0, sub, &TextStyle::mono(10.5, c.text_secondary), Align::Right);
    if let Some((center, rings)) = &g.dial {
        use std::f64::consts::{PI, TAU};
        for (i, (l, rad)) in lanes.iter().zip(rings).enumerate().rev() {
            let on = i == sel;
            let lc = if l.mute { c.text_secondary } else { col(i) };
            p.circle_stroke(*center, *rad, 1.0, Rgba::new(255, 255, 255, if on { 30 } else { 12 }));
            let n = l.steps.max(1);
            let at = |j: usize| {
                let a = -PI / 2.0 + TAU * j as f64 / n as f64;
                Point::new(center.x + a.cos() * rad, center.y + a.sin() * rad)
            };
            let spacing =
                if rings.len() > 1 { (rings[0] - rings[rings.len() - 1]) / (rings.len() - 1) as f64 } else { 12.0 };
            let dot = (TAU * rad / n as f64 * 0.32).min(spacing * 0.42).clamp(1.5, 6.0);
            // the cycle as it plays where the page starts, hand edits and all
            let base = ((g.page as i64 * PAGE_TICKS.0) / l.rate.0.max(1)) as usize / n * n;
            let cyc: Vec<(bool, bool)> = (0..n)
                .map(|j| {
                    let (look, st) = lane_look(l, &cycles[i], i, base + j, &edits, fixed.as_deref());
                    (look.on, st.is_some_and(|s| s.velocity >= 0.99) || (st.is_none() && look.velocity >= 0.99))
                })
                .collect();
            if on {
                let hits: Vec<Point> = (0..n).filter(|j| cyc[*j].0).map(at).collect();
                if hits.len() > 1 {
                    let mut pts = hits.clone();
                    pts.push(hits[0]);
                    p.polyline(&pts, 1.2, lc.alpha(0.5));
                }
            }
            let cur = playhead.map(|t| (t.0 / l.rate.0.max(1)) as usize % n);
            for (j, &(hit, acc)) in cyc.iter().enumerate() {
                let pt = at(j);
                if hit {
                    p.circle(pt, dot, if on { lc } else { lc.alpha(0.6) });
                    if acc {
                        p.circle_stroke(pt, dot + 1.5, 1.0, c.text_max.alpha(0.8));
                    }
                } else {
                    p.circle(pt, (dot * 0.45).max(1.0), Rgba::new(255, 255, 255, if on { 50 } else { 22 }));
                }
                if cur == Some(j) && on {
                    p.circle_stroke(pt, dot + 3.0, 1.2, c.text_max);
                }
            }
        }
        if let Some(l) = lanes.get(sel) {
            let name = lane_name(doc, clip.track, l.note);
            let inner = rings.last().copied().unwrap_or(30.0);
            if inner > 22.0 || rings.len() == 1 {
                p.text(center.x, center.y - 7.0, &name, &TextStyle::mono(11.5, c.text_strong).medium(), Align::Center);
                let ratio = format!("{}/{}", l.hits.min(l.steps), l.steps);
                let ratio = if l.hits == 0 { format!("{} steps", l.steps) } else { ratio };
                p.text(center.x, center.y + 8.0, &ratio, &TextStyle::mono(11.0, c.text_secondary), Align::Center);
            }
        }
    }
    // inspector: the selected step
    let sel_state = view.step.filter(|_| generating).and_then(|k| {
        lanes.get(sel).map(|l| {
            l.state(&cycles[sel], sel as u16, k, edits.iter().find(|e| e.lane as usize == sel && e.step as usize == k))
        })
    });
    if let Some((_, first)) = g.inspect.first() {
        let hy = first.y0 - 9.0;
        let title = match (view.step, lanes.get(sel)) {
            (Some(k), Some(l)) if generating => format!("step {} · {}", k + 1, lane_name(doc, clip.track, l.note)),
            _ if !generating => "fixed: switch to generative to edit steps".into(),
            _ => "click a step to edit it".into(),
        };
        p.text(card.x0 + 12.0, hy, &title, &TextStyle::mono(10.5, c.text_secondary), Align::Left);
    }
    for (f, fr) in &g.inspect {
        let lc = col(sel);
        let (val, pos) = match &sel_state {
            Some(st) => (f.show(st), f.pos(st)),
            None => ("-".into(), 0.0),
        };
        field(p, th, *fr, f.label(), &val, pos, sel_state.is_some().then_some(lc), *f == StepField::Flam);
    }
    // column labels
    let head_y = g.lanes_area.y0 - HEAD_H / 2.0;
    if let Some(l) = g.lanes.first() {
        p.text(l.name.x0, head_y, "lane", &TextStyle::mono(10.5, c.text_secondary), Align::Left);
        for (k, fr) in &l.fields {
            let spec = euclid::spec(k).unwrap();
            p.text(fr.center().x, head_y, spec.label, &TextStyle::mono(10.5, c.text_secondary), Align::Center);
        }
        if let Some((_, first)) = l.cells.first() {
            let x1 = g.lanes_area.x1 - 30.0;
            let w = (x1 - first.x0 + 1.5) / 4.0;
            for b in 0..4 {
                let x = first.x0 - 1.5 + b as f64 * w;
                let t = format!("{}.{}", g.page + 1, b + 1);
                p.text(x + 2.0, head_y, &t, &TextStyle::mono(10.5, c.text_secondary.alpha(0.7)), Align::Left);
            }
        }
    }
    let area = g.lanes_area;
    p.clip(Rect::new(area.x0, area.y0, area.x1, area.y1 + 1.0), |p| {
        for row in &g.lanes {
            let i = row.lane;
            let l = &lanes[i];
            let lc = if l.mute { c.text_secondary } else { col(i) };
            let resolved_key = |k: &str| sat_modules::macros::value(doc, g.module, &euclid::key(i, k));
            if i == sel {
                p.rrect(row.row, 4.0, Rgba::new(255, 255, 255, 8));
            }
            // mute dot
            let mc = row.mute.center();
            if l.mute {
                p.circle_stroke(mc, 4.5, 1.2, c.text_secondary);
            } else {
                p.circle(mc, 4.5, lc);
            }
            let size = if row.row.height() < 26.0 { 11.0 } else { 12.0 };
            let name = lane_name(doc, clip.track, l.note);
            let st = TextStyle::mono(size, if l.mute { c.text_secondary } else { c.text_strong });
            p.text_fit(row.name.x0 + 4.0, row.name.center().y, &name, &st, NAME_W - 8.0);
            for (k, fr) in &row.fields {
                let spec = euclid::spec(k).unwrap();
                let v = resolved_key(k)
                    .unwrap_or_else(|| resolved.params.get(&euclid::key(i, k)).copied().unwrap_or(spec.default));
                p.rrect(*fr, 3.0, c.bg_control);
                let st = TextStyle::mono(11.0, if generating { c.text_strong } else { c.text_secondary });
                p.text(fr.center().x, fr.center().y, &spec.show(v), &st, Align::Center);
            }
            // cycle starts: a tick where the lane's pattern comes round again
            let n = l.steps.max(1);
            for (k, cr) in &row.cells {
                let (mut look, _) = lane_look(l, &cycles[i], i, *k, &edits, fixed.as_deref());
                let (a, b) = (*k as i64 * l.rate.0, (*k as i64 + 1) * l.rate.0);
                look.extra = generating && extra.iter().any(|n| n.pitch == l.note && n.start.0 >= a && n.start.0 < b);
                let cur = playhead.is_some_and(|t| t.0 / l.rate.0.max(1) == *k as i64);
                let beat = (*k as i64 * l.rate.0) % PPQ == 0;
                lane_cell(p, th, *cr, look, lc, cur, beat, view.step == Some(*k) && i == sel);
                if *k % n == 0 && n != 16 && *k > 0 {
                    p.vline(cr.x0 - 1.5, cr.y0 - 2.0, cr.y1 + 2.0, lc.alpha(0.7));
                }
            }
            // remove
            let rc = row.remove.center();
            let xc = c.text_secondary.alpha(if lanes.len() > 1 { 0.8 } else { 0.25 });
            p.line(Point::new(rc.x - 4.0, rc.y - 4.0), Point::new(rc.x + 4.0, rc.y + 4.0), 1.2, xc);
            p.line(Point::new(rc.x - 4.0, rc.y + 4.0), Point::new(rc.x + 4.0, rc.y - 4.0), 1.2, xc);
        }
    });
    if let Some(a) = g.add_lane {
        button(p, th, a, "+ lane", false);
        let hint = "click: on/off · drag ↕: velocity · shift-click: flam · alt-click: ratchet";
        let st = TextStyle::mono(10.5, c.text_secondary.alpha(0.8));
        p.text_fit(a.x1 + 16.0, a.center().y, hint, &st, area.x1 - a.x1 - 24.0);
    }
    if g.max_scroll > 0.0 {
        let k = area.height() / (area.height() + g.max_scroll);
        let h = (area.height() * k).max(16.0);
        let y = area.y0 + (area.height() - h) * (view.scroll.clamp(0.0, g.max_scroll) / g.max_scroll);
        p.rrect(Rect::new(area.x1 + 2.0, y, area.x1 + 5.0, y + h), 1.5, Rgba::new(255, 255, 255, 40));
    }
}

/// A small value field with a fill showing `pos` (0–1).
#[allow(clippy::too_many_arguments)]
fn field(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str, val: &str, pos: f64, col: Option<Rgba>, toggle: bool) {
    let c = &th.c;
    p.rrect(r, 3.0, c.bg_control);
    if let Some(col) = col {
        if toggle {
            if pos >= 0.5 {
                p.rrect(r, 3.0, col.alpha(0.35));
            }
        } else {
            let w = (r.width() - 4.0) * pos.clamp(0.0, 1.0);
            p.rrect(Rect::new(r.x0 + 2.0, r.y1 - 4.0, r.x0 + 2.0 + w, r.y1 - 2.0), 1.0, col);
        }
    }
    let st = TextStyle::mono(9.5, c.text_secondary);
    p.text(r.center().x, r.y0 + 8.0, label, &st, Align::Center);
    let st = TextStyle::mono(11.0, if col.is_some() { c.text_strong } else { c.text_secondary.alpha(0.6) });
    p.text(r.center().x, r.y1 - 10.0, val, &st, Align::Center);
}

/// One euclid step.
#[allow(clippy::too_many_arguments)]
fn lane_cell(p: &mut Painter<'_>, th: &Theme, r: Rect, l: Look, col: Rgba, current: bool, beat: bool, selected: bool) {
    let c = &th.c;
    let base = if current {
        Rgba::hex(0x303030)
    } else if beat {
        Rgba::hex(0x1d1d1d)
    } else {
        Rgba::hex(0x161616)
    };
    p.rrect(r, 3.0, base);
    if l.on {
        // velocity fills from the bottom; chance fades it
        let k = (0.3 + 0.7 * l.velocity.clamp(0.0, 1.0)) as f64;
        let fill = col.alpha(0.35 + 0.65 * l.chance.clamp(0.0, 1.0));
        p.rrect(Rect::new(r.x0, r.y1 - r.height() * k, r.x1, r.y1), 3.0, fill);
        p.rrect(r, 3.0, col.alpha(0.18));
        if l.velocity >= 0.99 {
            p.rrect_stroke(r.inset(-1.0), 2.5, 1.0, c.text_max.alpha(0.8));
        }
        if l.ratchet > 1 && r.width() > 8.0 {
            let n = l.ratchet as usize;
            let w = (r.width() - 6.0) / n as f64;
            for j in 1..n {
                let x = r.x0 + 3.0 + j as f64 * w;
                p.vline(x, r.y0 + 3.0, r.y1 - 3.0, Rgba::hex(0x0d0d0d));
            }
        }
        if l.flam {
            p.rect(Rect::new(r.x0 + 2.0, r.y0 + 3.0, r.x0 + 4.0, r.y1 - 3.0), c.text_max.alpha(0.85));
        }
        if l.chance < 1.0 && r.height() > 18.0 && r.width() > 22.0 {
            let st = TextStyle::mono(9.0, c.text_max.alpha(0.85));
            p.text(r.center().x, r.y0 + 7.0, &format!("{}%", (l.chance * 100.0).round()), &st, Align::Center);
        }
    } else {
        p.rrect_stroke(r.inset(-0.5), 3.0, 1.0, Rgba::new(255, 255, 255, 14));
    }
    if l.nudge != 0.0 {
        let x = r.center().x + l.nudge as f64 * r.width();
        p.rect(Rect::new(x - 1.0, r.y1 - 3.0, x + 1.0, r.y1 - 1.0), c.text_max);
    }
    if l.added {
        p.circle(Point::new(r.x1 - 5.0, r.y0 + 5.0), 2.0, c.accent_warning);
    }
    if l.extra {
        p.circle_stroke(Point::new(r.x0 + 6.0, r.y0 + 6.0), 2.5, 1.0, c.accent_warning);
    }
    if l.removed {
        p.line(Point::new(r.x0 + 4.0, r.y1 - 4.0), Point::new(r.x1 - 4.0, r.y0 + 4.0), 1.2, c.text_secondary);
    }
    if selected {
        p.rrect_stroke(r.inset(1.0), 3.5, 1.5, c.accent_primary);
    } else if current && l.on {
        p.rrect_stroke(r.inset(0.5), 3.0, 1.5, c.text_max);
    }
}

fn draw_turing(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    g: &StepGeom,
    clip_ref: &Clip,
    cur: Option<usize>,
    r: Rect,
) {
    let c = &th.c;
    let m = &doc.modules[&g.module];
    let generating = sat_modules::generating(m);
    let tools_y1 = r.y0 + TABS_H + TOOLS_H;
    let notes = sat_modules::effective_notes(doc, g.module, g.clip);
    let pat = doc.pattern(g.module, g.clip);
    let look = |step: usize, pitch: u8| -> Look {
        let t = g.tick_of(step);
        let n = notes.iter().find(|n| n.start == t && n.pitch == pitch);
        let o = pat.map(|p| &p.overrides);
        Look {
            on: n.is_some(),
            velocity: n.map_or(0.0, |n| n.velocity),
            added: o.is_some_and(|o| o.added.iter().any(|a| a.start == t && a.pitch == pitch)),
            removed: o.is_some_and(|o| o.removed.contains(&(t, pitch))),
            ..Look::default()
        }
    };
    // generator card
    let card = Rect::new(r.x0 + 8.0, tools_y1 + 8.0, r.x0 + GEN_W, r.y1 - 8.0);
    p.rrect(card, 6.0, c.bg_field);
    p.rrect_stroke(card.inset(-0.5), 6.0, 1.0, c.border_default);
    p.text(card.x0 + 12.0, card.y0 + 16.0, &m.name, &TextStyle::mono(12.0, c.text_max).medium(), Align::Left);
    let sub = if generating { "generator + edits" } else { "fixed steps" };
    p.text(card.x1 - 12.0, card.y0 + 16.0, sub, &TextStyle::mono(11.0, c.text_secondary), Align::Right);
    let col = th.track(clip_ref.color.0);
    for (key, kr) in &g.knobs {
        let spec = sat_modules::spec(&m.kind, key).unwrap();
        let v = sat_modules::macros::value(doc, m.id, key).unwrap_or(spec.default);
        let kc = if generating { col } else { c.text_secondary };
        p.text(kr.center().x, kr.y0 + 6.0, spec.label, &TextStyle::mono(10.5, c.text_secondary), Align::Center);
        let size = (kr.height() - 30.0).clamp(18.0, 44.0);
        controls::knob(p, Point::new(kr.center().x, kr.y0 + 14.0 + size / 2.0), size, spec.pos(v), kc);
        let vy = (kr.y0 + 20.0 + size).min(kr.y1 - 4.0);
        p.text(kr.center().x, vy, &spec.show(v), &TextStyle::mono(11.0, c.text_strong), Align::Center);
    }
    let Some(first) = g.cells.first() else { return };
    let y = first.rect.center().y;
    p.text(card.x1 + 16.0, y, "trigs", &TextStyle::mono(11.0, c.text_secondary), Align::Left);
    let ny = first.rect.y1 + 16.0;
    p.text(card.x1 + 16.0, ny, "note", &TextStyle::mono(11.0, c.text_secondary), Align::Left);
    // each step has a pitch: a tick shows how high
    let (lo, hi) = g.cells.iter().fold((127u8, 0u8), |(a, b), c| (a.min(c.pitch), b.max(c.pitch)));
    for cell in &g.cells {
        let l = look(cell.step, cell.pitch);
        step_cell(p, th, cell, l, col, cur == Some(cell.step));
        if hi > lo {
            let k = (cell.pitch - lo) as f64 / (hi - lo) as f64;
            let y = cell.rect.y1 - 6.0 - k * (cell.rect.height() - 12.0);
            let tick = if l.on { c.text_max.alpha(0.85) } else { c.text_secondary.alpha(0.45) };
            p.rect(Rect::new(cell.rect.x0 + 5.0, y - 1.0, cell.rect.x1 - 5.0, y + 1.0), tick);
        }
        let st = TextStyle::mono(10.5, if l.on { c.text_strong } else { c.text_secondary.alpha(0.5) });
        p.text(cell.rect.center().x, ny, &note_name(cell.pitch), &st, Align::Center);
    }
    // legend
    let ly = r.y1 - 18.0;
    let mut lx = card.x1 + 64.0;
    for (k, colr) in [("hit", col), ("accent", c.text_max), ("added", c.accent_warning), ("removed", c.text_secondary)]
    {
        p.rrect(Rect::new(lx, ly - 4.0, lx + 8.0, ly + 4.0), 2.0, colr);
        lx += 14.0 + p.text(lx + 14.0, ly, k, &TextStyle::mono(10.5, c.text_secondary), Align::Left) + 16.0;
    }
}

fn step_cell(p: &mut Painter<'_>, th: &Theme, cell: &Cell, l: Look, col: Rgba, current: bool) {
    let c = &th.c;
    let r = cell.rect;
    let beat = cell.step % 4 == 0;
    let base = if current {
        Rgba::hex(0x303030)
    } else if beat {
        Rgba::hex(0x1d1d1d)
    } else {
        Rgba::hex(0x161616)
    };
    p.rrect(r, 3.0, base);
    if l.on {
        let k = 0.35 + 0.65 * l.velocity.clamp(0.0, 1.0);
        p.rrect(r, 3.0, col.mix(Rgba::hex(0x111111), k));
        if l.velocity >= 0.99 {
            p.rrect_stroke(r.inset(-1.0), 2.5, 1.0, c.text_max.alpha(0.8));
        }
    } else {
        p.rrect_stroke(r.inset(-0.5), 3.0, 1.0, Rgba::new(255, 255, 255, 14));
    }
    if l.added {
        p.circle(Point::new(r.x1 - 5.0, r.y0 + 5.0), 2.5, c.accent_warning);
    }
    if l.removed {
        p.line(Point::new(r.x0 + 4.0, r.y1 - 4.0), Point::new(r.x1 - 4.0, r.y0 + 4.0), 1.2, c.text_secondary);
    }
    if current && l.on {
        p.rrect_stroke(r.inset(0.5), 3.0, 1.5, c.text_max);
    }
}
