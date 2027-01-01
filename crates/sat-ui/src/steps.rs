//! Step editors for the bottom panel: the euclid's (one circle with a ring
//! for each sound; beside it the picked ring's steps, its settings and the
//! picked step's) and the turing's (knobs over one row of trigs, each
//! showing its pitch). Both stretch to whatever height the panel has.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::Editor;
use sat_modules::euclid::{self, Params as Lane};
use sat_modules::spec::note_name;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::arrange::TransportView;
use crate::controls;
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::TABS_H;
use crate::piano_roll::{clip_bar, clip_playhead, tools_rect};

/// Steps shown per page (the turing's).
pub const PAGE: usize = 16;
/// Ticks a page of euclid lanes spans: one bar.
pub const PAGE_TICKS: Ticks = Ticks(PPQ * 4);
/// Width of the turing's knobs and choices.
pub const GEN_W: f64 = 236.0;
/// The turing's knobs, four in a row.
const TURING_KNOBS: [&str; 7] = ["steps", "change", "low", "range", "dens", "gate", "vel"];
/// The turing's choices, row by row under the knobs.
const TURING_DROPS: [&[&str]; 2] = [&["key", "root", "scale"], &["rate", "reseed"]];
/// Height of the row of numbers under the dial.
pub const NUMS_H: f64 = 30.0;
/// Height of the rings' names over the steps, and of the picked step's
/// settings under them.
pub const NAMES_H: f64 = 28.0;
/// Width of the knobs beside the steps.
pub const KNOBS_W: f64 = 112.0;
/// The ring settings under the dial, and those on knobs.
pub const NUMS: [&str; 3] = ["hits", "steps", "rot"];
/// The ring settings on knobs, two to a row.
pub const KNOBS: [&str; 6] = ["note", "rate", "vel", "gate", "acc", "swing"];

/// What the step editors show besides the document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepView {
    /// The page shown.
    pub page: usize,
    /// The euclid lane selected (the dial and inspector show it).
    pub lane: usize,
    /// The step selected on that lane.
    pub step: Option<usize>,
    /// The pass through the clip whose steps a turing shows: the one that
    /// plays, or the first.
    pub pass: u64,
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

/// A ring's name over the steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tab {
    /// The ring.
    pub lane: usize,
    /// The whole tab (click to pick the ring).
    pub rect: Rect,
    /// The mute dot.
    pub mute: Rect,
    /// The remove button, on the picked ring when there are others.
    pub remove: Option<Rect>,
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
    /// The dial: the ring under the pointer and the step of it (from the
    /// start of the clip), if it is on one.
    Dial(Option<(usize, usize)>),
    /// A setting of the selected step.
    Inspect(StepField),
    /// A page button.
    Page(usize),
    /// A generator knob, by parameter key.
    Knob(&'static str),
    /// A choice, by parameter key.
    Drop(&'static str),
    /// The generative / fixed switch.
    Mode,
    /// Clear hand edits.
    Clear,
    /// Bake the generator and edits into fixed steps.
    Bake,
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
    /// The rings' names.
    pub tabs: Vec<Tab>,
    /// The picked ring's settings, by lane parameter key.
    pub fields: Vec<(&'static str, Rect)>,
    /// The picked ring's steps on the page: index from the start of the
    /// clip, and where.
    pub steps_at: Vec<(usize, Rect)>,
    /// The add-ring button.
    pub add_lane: Option<Rect>,
    /// The dial, and how many steps each ring has and where the turn it
    /// shows starts.
    pub dial: Option<(Dial, Vec<(usize, usize)>)>,
    /// The selected step's settings.
    pub inspect: Vec<(StepField, Rect)>,
    /// The selected lane (clamped).
    pub lane: usize,
    /// Generator knobs.
    pub knobs: Vec<(&'static str, Rect)>,
    /// Generator choices.
    pub drops: Vec<(&'static str, Rect)>,
    /// Generative / fixed switch.
    pub mode: Option<Rect>,
    /// Clear button.
    pub clear: Option<Rect>,
    /// Bake button.
    pub bake: Option<Rect>,
}

impl StepGeom {
    /// The parameter of the knob, number or choice under `pt`.
    pub fn param_at(&self, pt: Point) -> Option<&'static str> {
        match self.hit(pt) {
            StepHit::LaneField { lane, key } => euclid::key_of(lane, key),
            StepHit::Knob(k) | StepHit::Drop(k) => Some(k),
            _ => None,
        }
    }

    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> StepHit {
        if let Some(c) = self.cells.iter().find(|c| c.rect.contains(pt)) {
            return StepHit::Cell { step: c.step, pitch: c.pitch };
        }
        if let Some(t) = self.tabs.iter().find(|t| t.rect.contains(pt)) {
            return if t.mute.contains(pt) {
                StepHit::LaneMute(t.lane)
            } else if t.remove.is_some_and(|r| r.contains(pt)) {
                StepHit::LaneRemove(t.lane)
            } else {
                StepHit::LaneName(t.lane)
            };
        }
        if let Some((step, _)) = self.steps_at.iter().find(|(_, r)| r.contains(pt)) {
            return StepHit::LaneCell { lane: self.lane, step: *step };
        }
        if let Some((key, _)) = self.fields.iter().find(|(_, r)| r.contains(pt)) {
            return StepHit::LaneField { lane: self.lane, key };
        }
        if let Some((f, _)) = self.inspect.iter().find(|(_, r)| r.contains(pt)) {
            return StepHit::Inspect(*f);
        }
        if let Some((d, turns)) = &self.dial
            && (pt - d.center).hypot() <= d.rings.first().copied().unwrap_or(0.0) + 12.0
        {
            let ring = d.ring_at(pt);
            return StepHit::Dial(ring.map(|i| (i, turns[i].1 + d.step_at(pt, turns[i].0))));
        }
        if let Some(i) = self.pages.iter().position(|r| r.contains(pt)) {
            return StepHit::Page(i);
        }
        if let Some((k, _)) = self.knobs.iter().find(|(_, r)| r.contains(pt)) {
            return StepHit::Knob(k);
        }
        if let Some((k, _)) = self.drops.iter().find(|(_, r)| r.contains(pt)) {
            return StepHit::Drop(k);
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
}

/// The source module whose notes `clip`'s editor edits (the source tab
/// `pick`, see [`crate::panel::panel_source`]) and the editor it opens.
pub fn source(doc: &Document, clip: ClipId, pick: Option<ModuleId>) -> Option<(&Module, Editor)> {
    let m = doc.modules.get(&crate::panel::panel_source(doc, clip, pick)?)?;
    Some((m, sat_modules::editor_of(&m.kind)))
}

/// The name a lane shows: the drum rack pad its note plays, else the note.
pub fn lane_name(doc: &Document, track: TrackId, note: u8) -> String {
    sat_modules::rack::of_track(doc, track)
        .and_then(|r| sat_modules::rack::pads(r).into_iter().find(|p| p.note == note))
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
    let tools = tools_rect(r);
    let ty = tools.center().y;
    let pages: Vec<Rect> = if npages > 1 {
        (0..npages)
            .map(|i| {
                let x1 = tools.x1 - (npages - 1 - i) as f64 * 30.0;
                Rect::new(x1 - 28.0, ty - 10.0, x1, ty + 10.0)
            })
            .collect()
    } else {
        Vec::new()
    };
    let body = Rect::new(r.x0, r.y0 + TABS_H, r.x1, r.y1);
    let mut g = StepGeom {
        clip: clip.id,
        module: m.id,
        editor,
        rate,
        steps,
        page,
        pages,
        cells: Vec::new(),
        tabs: Vec::new(),
        fields: Vec::new(),
        steps_at: Vec::new(),
        add_lane: None,
        dial: None,
        inspect: Vec::new(),
        lane: view.lane.min(lanes.len().saturating_sub(1)),
        knobs: Vec::new(),
        drops: Vec::new(),
        mode: None,
        clear: None,
        bake: None,
    };
    g.mode = Some(Rect::new(tools.x0, ty - 10.0, tools.x0 + 160.0, ty + 10.0));
    let right = g.pages.first().map_or(tools.x1, |p| p.x0 - 46.0);
    g.bake = Some(Rect::new(right - 46.0, ty - 10.0, right, ty + 10.0));
    g.clear = Some(Rect::new(right - 96.0, ty - 10.0, right - 52.0, ty + 10.0));
    match editor {
        Editor::Euclid => lay_out_rings(&mut g, doc, clip, &lanes, body),
        Editor::Turing => {
            let first = page * PAGE;
            let n = (steps - first).min(PAGE);
            let (kw, kh) = (GEN_W / 4.0, ((body.height() - 88.0) / 2.0).min(96.0));
            for (i, k) in TURING_KNOBS.iter().enumerate() {
                let (x, y) = (body.x0 + kw * (i % 4) as f64, body.y0 + 2.0 + kh * (i / 4) as f64);
                g.knobs.push((k, Rect::new(x, y, x + kw, y + kh)));
            }
            let own = sat_modules::shared::uses(doc, m) == Some(sat_modules::shared::Uses::Custom);
            for (row, keys) in TURING_DROPS.iter().enumerate() {
                let y = body.y1 - 27.0 - 42.0 * (TURING_DROPS.len() - 1 - row) as f64;
                let w = (GEN_W - 16.0 + 4.0) / keys.len() as f64;
                for (i, k) in keys.iter().enumerate().filter(|(_, k)| own || !matches!(**k, "root" | "scale")) {
                    let x = body.x0 + 8.0 + w * i as f64;
                    // whose scale it is takes the row when there is no more to pick
                    let w = if *k == "key" && !own { GEN_W - 12.0 } else { w };
                    g.drops.push((k, Rect::new(x, y, x + w - 4.0, y + 22.0)));
                }
            }
            let pitches =
                sat_modules::gen_steps_at(doc, m.id, clip.id, view.pass).map(|s| s.pitches).unwrap_or_default();
            let x0 = body.x0 + GEN_W + 1.0;
            let w = (body.x1 - x0) / PAGE as f64;
            for i in 0..n {
                let pitch = pitches.get(first + i).copied().unwrap_or(60);
                let x = x0 + w * i as f64;
                let rect = Rect::new(x, body.y0, x + w - 1.0, body.y1);
                g.cells.push(Cell { step: first + i, pitch, rect });
            }
        }
        Editor::PianoRoll | Editor::Chords => {}
    }
    Some(g)
}

/// Lays out the euclid's dial with its numbers, the picked ring's steps and
/// knobs in `body`.
fn lay_out_rings(g: &mut StepGeom, doc: &Document, clip: &Clip, lanes: &[Lane], body: Rect) {
    let Some(l) = lanes.get(g.lane) else { return };
    let size = (body.height() - NUMS_H).min(body.width() * 0.32).max(80.0);
    let dial = Rect::new(body.x0, body.y0, body.x0 + size, body.y0 + size);
    let t0 = g.page as i64 * PAGE_TICKS.0;
    let turns = lanes
        .iter()
        .map(|l| {
            let n = l.steps.max(1);
            (n, (t0 / l.rate.0.max(1)) as usize / n * n)
        })
        .collect();
    g.dial = Some((Dial::new(dial, lanes.len()), turns));
    let w = size / NUMS.len() as f64;
    for (i, k) in NUMS.iter().enumerate() {
        let x = dial.x0 + w * i as f64;
        g.fields.push((k, Rect::new(x, body.y1 - NUMS_H, x + w, body.y1)));
    }
    let knobs = Rect::new(body.x1 - KNOBS_W, body.y0, body.x1, body.y1);
    let (kw, kh) = (KNOBS_W / 2.0, (knobs.height() / 3.0).min(84.0));
    for (i, k) in KNOBS.iter().enumerate() {
        let (x, y) = (knobs.x0 + kw * (i % 2) as f64, knobs.y0 + kh * (i / 2) as f64);
        g.fields.push((k, Rect::new(x, y, x + kw, y + kh)));
    }
    // the names, narrower when there are too many to fit
    let mid = Rect::new(dial.x1, body.y0, knobs.x0, body.y1);
    let can_add = lanes.len() < euclid::MAX_LANES;
    let wide = |i: usize| {
        let name = lane_name(doc, clip.track, lanes[i].note).chars().count() as f64;
        name * 6.8 + 30.0 + if i == g.lane && lanes.len() > 1 { 18.0 } else { 0.0 }
    };
    let total: f64 = (0..lanes.len()).map(wide).sum();
    let room = mid.width() - if can_add { NAMES_H } else { 0.0 };
    let own = wide(g.lane);
    let squeeze = if total > room { (room - own) / (total - own).max(1.0) } else { 1.0 };
    let mut x = mid.x0;
    for i in 0..lanes.len() {
        let w = if i == g.lane { own } else { wide(i) * squeeze };
        let rect = Rect::new(x, mid.y0, x + w, mid.y0 + NAMES_H);
        let remove = (i == g.lane && lanes.len() > 1).then(|| Rect::new(rect.x1 - 22.0, rect.y0, rect.x1, rect.y1));
        g.tabs.push(Tab { lane: i, rect, mute: Rect::new(x, rect.y0, x + 20.0, rect.y1), remove });
        x += w;
    }
    g.add_lane = can_add.then(|| Rect::new(x, mid.y0, x + NAMES_H, mid.y0 + NAMES_H));
    // the page's steps, then the picked one's settings
    let area = Rect::new(mid.x0 + 1.0, mid.y0 + NAMES_H, mid.x1, mid.y1 - NAMES_H);
    let t1 = (t0 + PAGE_TICKS.0).min(clip.length.0);
    let px = area.width() / PAGE_TICKS.0 as f64;
    let rate = l.rate.0.max(1);
    let mut k = (t0 + rate - 1) / rate;
    while k * rate < t1 {
        let a = area.x0 + (k * rate - t0) as f64 * px;
        let b = area.x0 + (((k + 1) * rate).min(t0 + PAGE_TICKS.0) - t0) as f64 * px;
        g.steps_at.push((k as usize, Rect::new(a, area.y0, b - 1.0, area.y1)));
        k += 1;
    }
    let left = mid.x0 + 88.0;
    let w = ((mid.x1 - left) / StepField::ALL.len() as f64).min(124.0);
    for (i, f) in StepField::ALL.iter().enumerate() {
        let x = left + w * i as f64;
        g.inspect.push((*f, Rect::new(x, mid.y1 - NAMES_H, x + w, mid.y1)));
    }
}

fn button(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str, on: bool) {
    crate::area::button(p, th, r, label, on);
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
    live: &crate::patch::LiveMods,
    r: Rect,
) -> Option<StepGeom> {
    let c = &th.c;
    let clip_ref = clip_bar(p, th, doc, clip, pick, r)?;
    let g = geometry(doc, clip, pick, r, view)?;
    let m = &doc.modules[&g.module];
    let tools = tools_rect(r);
    let ty = tools.center().y;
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
    match g.editor {
        Editor::Euclid => {
            let lanes = euclid::lanes(&sat_modules::macros::resolved(doc, m));
            draw_rings(p, th, doc, &g, clip_ref, &lanes, view, playhead, r);
        }
        Editor::Turing => {
            draw_turing(p, th, doc, &g, clip_ref, view.pass, playhead.map(|t| (t.0 / g.rate.0) as usize), r);
        }
        Editor::PianoRoll | Editor::Chords => {}
    }
    // what signals move
    for (k, r) in &g.fields {
        let Some(key) = euclid::key_of(g.lane, k) else { continue };
        // (the numbers under the dial have no knob)
        if NUMS.contains(k) {
            if let Some(f) = doc.routes_to(m.id, key).next() {
                p.circle(Point::new(r.x1 - 3.0, r.y0 + 5.0), 2.0, crate::patch::owner_color(th, f.from.module));
            }
        } else {
            crate::face::mod_mark(p, th, doc, live, m, key, *r);
        }
    }
    for (k, r) in g.knobs.iter().chain(&g.drops) {
        crate::face::mod_mark(p, th, doc, live, m, k, *r);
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
fn draw_rings(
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
    let Some(l) = lanes.get(g.lane) else { return };
    let generating = sat_modules::generating(m);
    let edits = euclid::edits(doc, g.module, g.clip);
    let fixed: Option<Vec<Note>> = (!generating).then(|| sat_modules::effective_notes(doc, g.module, g.clip));
    let col = th.track(clip.color.0);
    let body = Rect::new(r.x0, r.y0 + TABS_H, r.x1, r.y1);
    let line = c.border_subtle;
    // the circle, with the picked ring's name and count in the middle
    let Some((dial, _)) = &g.dial else { return };
    let from = g.page as i64 * PAGE_TICKS.0;
    let now = lanes.iter().map(|l| playhead.map(|t| (t.0 / l.rate.0.max(1)) as usize % l.steps.max(1))).collect();
    let rings = rings(doc, m, Some(g.clip), from, fixed.as_deref());
    let base = |l: &Lane| (from / l.rate.0.max(1)) as usize / l.steps.max(1) * l.steps.max(1);
    let step = view.step.and_then(|k| k.checked_sub(base(l))).filter(|k| *k < l.steps);
    draw_dial(p, th, dial, &rings, col, Some(&DialView { ring: g.lane, step, now }));
    let name = lane_name(doc, clip.track, l.note);
    let hits = rings.get(g.lane).map_or(0, |(s, _)| s.iter().filter(|s| s.0).count());
    let ctr = dial.center;
    if dial.rings.last().is_some_and(|r| *r > 26.0) {
        p.text(ctr.x, ctr.y - 8.0, &name, &TextStyle::mono(12.0, c.text_max).medium(), Align::Center);
        let of = format!("{hits} of {}", l.steps);
        p.text(ctr.x, ctr.y + 8.0, &of, &TextStyle::mono(10.5, c.text_secondary), Align::Center);
    }
    // the picked ring's settings: numbers under the circle, knobs right
    let value = |k: &str| {
        let key = euclid::key(g.lane, k);
        sat_modules::macros::value(doc, g.module, &key).unwrap_or_else(|| euclid::spec(k).map_or(0.0, |s| s.default))
    };
    let lit = if generating { c.text_max } else { c.text_secondary };
    for (k, f) in &g.fields {
        let Some(spec) = euclid::spec(k) else { continue };
        let v = value(k);
        if NUMS.contains(k) {
            let (x, cy) = (f.center().x, f.center().y);
            p.text(x - 4.0, cy, spec.label, &TextStyle::mono(10.5, c.text_secondary), Align::Right);
            p.text(x + 4.0, cy, &spec.show(v), &TextStyle::mono(13.0, lit).medium(), Align::Left);
        } else {
            crate::controls::knob_at(p, th, *f, spec.label, spec.pos(v), &spec.show(v), lit);
        }
    }
    // the rings by name
    let names_y = body.y0 + NAMES_H;
    for t in &g.tabs {
        let on = t.lane == g.lane;
        let cy = t.rect.center().y;
        let l = &lanes[t.lane];
        let dot = Point::new(t.rect.x0 + 12.0, cy);
        if l.mute {
            p.circle_stroke(dot, 3.5, 1.2, c.text_secondary);
        } else {
            p.circle(dot, 3.5, if on { col } else { c.text_secondary });
        }
        let ink = if on { c.text_max } else { c.text_secondary };
        let end = t.remove.map_or(t.rect.x1 - 4.0, |r| r.x0);
        let x = t.rect.x0 + 21.0;
        p.text_fit(x, cy, &lane_name(doc, clip.track, l.note), &TextStyle::mono(11.0, ink), end - x);
        if let Some(x) = t.remove {
            icons::draw(p, Icon::Close, x.inset((-6.0, -9.0)), c.text_secondary);
        }
        if on {
            p.rect(Rect::new(t.rect.x0, names_y - 2.0, t.rect.x1, names_y), c.text_max);
        }
    }
    if let Some(a) = g.add_lane {
        icons::draw(p, Icon::Plus, a.inset(-8.0), c.text_strong);
    }
    // its steps: as high as they are loud
    let cycle = l.cycle();
    let extra: Vec<Note> =
        doc.pattern(g.module, g.clip).map(|p| p.overrides.added.iter().copied().collect()).unwrap_or_default();
    for (k, sr) in &g.steps_at {
        let (mut look, _) = lane_look(l, &cycle, g.lane, *k, &edits, fixed.as_deref());
        let (a, b) = (*k as i64 * l.rate.0, (*k as i64 + 1) * l.rate.0);
        look.extra = generating && extra.iter().any(|n| n.pitch == l.note && n.start.0 >= a && n.start.0 < b);
        let cur = playhead.is_some_and(|t| t.0 / l.rate.0.max(1) == *k as i64);
        let beat = a % PPQ == 0;
        let hue = if l.mute { c.text_secondary } else { col };
        step_bar(p, th, *sr, look, hue, cur, beat, view.step == Some(*k), *k + 1);
        // where the ring comes round again
        if *k > 0 && *k % l.steps.max(1) == 0 && l.steps != 16 {
            p.vline(sr.x0 - 1.0, sr.y0, sr.y1, col);
        }
    }
    // the picked step's settings, in the same row as the numbers
    let state = view.step.filter(|_| generating).map(|k| {
        let e = edits.iter().find(|e| e.lane as usize == g.lane && e.step as usize == k);
        (k, l.state(&cycle, g.lane as u16, k, e))
    });
    let left = dial.center.x + (dial.center.x - body.x0);
    let cy = body.y1 - NAMES_H / 2.0;
    match &state {
        Some((k, st)) => {
            p.text(left + 12.0, cy, &format!("step {}", k + 1), &TextStyle::mono(11.0, c.text_strong), Align::Left);
            for (f, fr) in &g.inspect {
                let w = p.text(fr.x0, cy, f.label(), &TextStyle::mono(10.5, c.text_secondary), Align::Left);
                p.text(fr.x0 + w + 6.0, cy, &f.show(st), &TextStyle::mono(11.0, c.text_max), Align::Left);
            }
        }
        None => {
            let hint = if generating {
                "click a step to switch it, drag it up for velocity, drag a ring to turn it"
            } else {
                "fixed steps: switch to generative to turn rings and edit steps"
            };
            let right = g.fields.iter().map(|f| f.1.x0).fold(left, f64::max) - KNOBS_W / 2.0;
            p.text_fit(left + 12.0, cy, hint, &TextStyle::mono(10.5, c.text_secondary), right - left - 20.0);
        }
    }
    // hairlines between the parts
    let right = body.x1 - KNOBS_W;
    p.vline(left, body.y0, body.y1, line);
    p.vline(right, body.y0, body.y1, line);
    p.hline(body.x0, left, body.y1 - NUMS_H, line);
    p.hline(left, right, names_y, line);
    p.hline(left, right, body.y1 - NAMES_H, line);
}

/// One step of a ring: does it play, and how loud.
pub type RingStep = (bool, f32);

/// The steps of each ring of euclid `m`, one turn of it, as they play in
/// `clip` with its hand edits: the turn that `from` (in ticks) falls in.
/// The second of each pair is false on muted rings.
pub fn rings(
    doc: &Document,
    m: &Module,
    clip: Option<ClipId>,
    from: i64,
    fixed: Option<&[Note]>,
) -> Vec<(Vec<RingStep>, bool)> {
    let edits = clip.map(|c| euclid::edits(doc, m.id, c)).unwrap_or_default();
    let lanes = euclid::lanes(&sat_modules::macros::resolved(doc, m));
    let ring = |(i, l): (usize, &Lane)| {
        let n = l.steps.max(1);
        let base = (from / l.rate.0.max(1)) as usize / n * n;
        let cycle = l.cycle();
        let step = |j| {
            let (look, _) = lane_look(l, &cycle, i, base + j, &edits, fixed);
            (look.on, look.velocity)
        };
        ((0..n).map(step).collect(), !l.mute)
    };
    lanes.iter().enumerate().map(ring).collect()
}

/// Where a euclid's rings are: the first lane's outside.
#[derive(Debug, Clone, PartialEq)]
pub struct Dial {
    /// The middle.
    pub center: Point,
    /// Each ring's radius.
    pub rings: Vec<f64>,
}

impl Dial {
    /// `n` rings that fill `r`.
    pub fn new(r: Rect, n: usize) -> Dial {
        let m = r.width().min(r.height());
        let outer = m / 2.0 - if m > 180.0 { 14.0 } else { 9.0 };
        let inner = outer * 0.36;
        let gap = ((outer - inner) / n.saturating_sub(1).max(1) as f64).min(if m > 180.0 { 26.0 } else { 14.0 });
        Dial { center: r.center(), rings: (0..n).map(|i| outer - i as f64 * gap).collect() }
    }

    /// The space between two rings.
    pub fn gap(&self) -> f64 {
        match self.rings[..] {
            [a, b, ..] => a - b,
            _ => 26.0,
        }
    }

    /// The ring nearest to `pt`, if it is on one.
    pub fn ring_at(&self, pt: Point) -> Option<usize> {
        let d = (pt - self.center).hypot();
        let reach = (self.gap() / 2.0).clamp(4.0, 14.0);
        let near = self.rings.iter().enumerate().min_by(|a, b| (a.1 - d).abs().total_cmp(&(b.1 - d).abs()))?;
        ((near.1 - d).abs() <= reach + if near.0 == 0 { 6.0 } else { 0.0 }).then_some(near.0)
    }

    /// The step of a ring of `n` at `pt`: the first is at the top.
    pub fn step_at(&self, pt: Point, n: usize) -> usize {
        let n = n.max(1);
        (self.turns(pt) * n as f64).round() as usize % n
    }

    /// How far round `pt` is, clockwise from the top (0-1).
    pub fn turns(&self, pt: Point) -> f64 {
        let d = pt - self.center;
        (d.y.atan2(d.x) / std::f64::consts::TAU + 0.25).rem_euclid(1.0)
    }
}

/// What the big dial shows that a card's doesn't: the picked ring, the
/// step picked on it, and where each ring's playhead is.
#[derive(Debug, Clone, Default)]
pub struct DialView {
    /// The picked ring.
    pub ring: usize,
    /// The picked step of it.
    pub step: Option<usize>,
    /// The step playing on each ring.
    pub now: Vec<Option<usize>>,
}

/// Draws a euclid's rings: an arc for each step, thick where it plays and
/// as bright as it is loud.
pub fn draw_dial(
    p: &mut Painter<'_>,
    th: &Theme,
    d: &Dial,
    rings: &[(Vec<RingStep>, bool)],
    col: Rgba,
    view: Option<&DialView>,
) {
    use std::f64::consts::{PI, TAU};
    let c = &th.c;
    let gap = d.gap();
    for (i, ((steps, on), rad)) in rings.iter().zip(&d.rings).enumerate() {
        let picked = view.is_none_or(|v| v.ring == i);
        // the picked ring stands out; on a card they are all alike
        let wide = match view {
            Some(_) if picked => (gap * 0.78).min(17.0),
            Some(_) => (gap * 0.45).min(9.0),
            None => (gap * 0.62).min(9.0),
        };
        let n = steps.len().max(1);
        let turn = TAU / n as f64;
        // steps stay apart, however many there are
        let half = (turn / 2.0 - 1.2 / rad).max(turn * 0.28);
        let hue = if *on && picked { col } else { c.text_secondary };
        let now = view.and_then(|v| v.now.get(i).copied().flatten());
        for (j, (hit, vel)) in steps.iter().enumerate() {
            let a = turn * j as f64 - PI / 2.0;
            let (w, col) = match (*hit, now == Some(j)) {
                (true, true) => (wide, c.text_max),
                (true, false) => (wide, hue.alpha(0.35 + 0.65 * vel.clamp(0.0, 1.0))),
                (false, true) => (wide * 0.6, th.tint(80)),
                (false, false) if view.is_some() && picked => (wide, th.tint(16)),
                (false, false) => (1.0, th.tint(if gap < 7.0 { 26 } else { 44 })),
            };
            p.arc_flat(d.center, *rad, a - half, half * 2.0, w, col);
            if picked && view.is_some_and(|v| v.step == Some(j)) {
                p.arc_flat(d.center, rad + wide / 2.0 + 2.5, a - half, half * 2.0, 2.0, c.text_max);
            }
        }
    }
}

/// One step of the picked ring: a bar as high as it is loud, on its number.
#[allow(clippy::too_many_arguments)]
fn step_bar(
    p: &mut Painter<'_>,
    th: &Theme,
    r: Rect,
    l: Look,
    col: Rgba,
    current: bool,
    beat: bool,
    picked: bool,
    number: usize,
) {
    let c = &th.c;
    p.rect(r, if current { th.tint(26) } else { th.tint(if beat { 14 } else { 7 }) });
    let foot = r.y1 - 16.0;
    let ink = if picked { c.text_max } else { c.text_secondary };
    if r.width() > 14.0 || number % 4 == 1 {
        p.text(r.x0 + 4.0, r.y1 - 8.0, &number.to_string(), &TextStyle::mono(9.5, ink), Align::Left);
    }
    if l.on {
        let h = (foot - r.y0 - 4.0) * l.velocity.clamp(0.03, 1.0) as f64;
        // a nudged step stands that much off its place
        let x = l.nudge as f64 * r.width();
        let bar = Rect::new((r.x0 + x).max(r.x0 - r.width() / 2.0), foot - h, r.x1 + x, foot);
        // fainter the less likely it plays
        let fill = col.alpha(0.2 + 0.35 * l.chance.clamp(0.0, 1.0));
        let n = l.ratchet.max(1) as usize;
        let w = (bar.width() + 1.0) / n as f64;
        for j in 0..n {
            let b = Rect::new(bar.x0 + w * j as f64, bar.y0, bar.x0 + w * (j + 1) as f64 - 1.0, bar.y1);
            p.rect(b, fill);
            p.rect(Rect::new(b.x0, b.y0, b.x1, b.y0 + 3.0), if current { c.text_max } else { col });
        }
        if l.flam {
            p.rect(Rect::new(bar.x0 + 2.0, bar.y0 + 5.0, bar.x0 + 4.0, foot), col);
        }
        if l.chance < 1.0 && r.width() > 24.0 {
            let st = TextStyle::mono(9.0, c.text_strong);
            p.text(r.center().x, foot - 8.0, &format!("{}%", (l.chance * 100.0).round()), &st, Align::Center);
        }
    }
    edit_mark(p, th, r, l);
}

#[allow(clippy::too_many_arguments)]
fn draw_turing(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    g: &StepGeom,
    clip_ref: &Clip,
    pass: u64,
    cur: Option<usize>,
    r: Rect,
) {
    let c = &th.c;
    let m = &doc.modules[&g.module];
    let body = Rect::new(r.x0, r.y0 + TABS_H, r.x1, r.y1);
    let notes = sat_modules::effective_notes_at(doc, g.module, g.clip, pass);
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
    let col = th.track(clip_ref.color.0);
    let value = |k: &str| {
        let spec = sat_modules::spec(&m.kind, k).unwrap();
        (spec, sat_modules::macros::value(doc, m.id, k).unwrap_or(spec.default))
    };
    // the knobs only shape a pattern that still generates
    let ink = if sat_modules::generating(m) { c.text_strong } else { c.text_secondary };
    for (k, kr) in &g.knobs {
        let (spec, v) = value(k);
        controls::knob_at(p, th, *kr, spec.label, spec.pos(v), &spec.show(v), ink);
    }
    for (k, dr) in &g.drops {
        let (spec, v) = value(k);
        p.text_fit(dr.x0, dr.y0 - 8.0, spec.label, &TextStyle::mono(9.5, c.text_secondary), dr.width());
        let v = if *k == "key" { crate::setting::label(doc, m.id, dr.width() > 100.0) } else { spec.show(v) };
        crate::face::drop_box(p, th, *dr, "", &v);
    }
    p.vline(body.x0 + GEN_W, body.y0, body.y1, c.border_default);
    // each step stands as high as its pitch
    let (lo, hi) = g.cells.iter().fold((127u8, 0u8), |(a, b), c| (a.min(c.pitch), b.max(c.pitch)));
    let span = (hi.max(lo) - lo).max(12) as f64;
    for cell in &g.cells {
        let l = look(cell.step, cell.pitch);
        let r = cell.rect;
        let now = cur == Some(cell.step);
        p.rect(r, if now { th.tint(26) } else { th.tint(if cell.step % 4 == 0 { 14 } else { 7 }) });
        let foot = r.y1 - 18.0;
        let y = foot - 6.0 - (cell.pitch.saturating_sub(lo)) as f64 / span * (foot - r.y0 - 16.0);
        if l.on {
            p.rect(Rect::new(r.x0, y, r.x1, foot), col.alpha(0.12 + 0.35 * l.velocity.clamp(0.0, 1.0)));
            p.rect(Rect::new(r.x0, y, r.x1, y + 3.0), if now { c.text_max } else { col });
        } else {
            p.rect(Rect::new(r.x0, y, r.x1, y + 1.0), th.tint(50));
        }
        let ink = if l.on { c.text_strong } else { c.text_secondary.alpha(0.6) };
        p.text_fit(r.x0 + 4.0, r.y1 - 9.0, &note_name(cell.pitch), &TextStyle::mono(9.5, ink), r.width() - 12.0);
        edit_mark(p, th, r, l);
    }
}

/// The dot on a step set by hand: filled where one was put, open where one
/// was taken away.
fn edit_mark(p: &mut Painter<'_>, th: &Theme, r: Rect, l: Look) {
    let at = Point::new(r.x1 - 6.0, r.y1 - 8.0);
    if l.added {
        p.circle(at, 2.0, th.c.accent_warning);
    }
    if l.removed {
        p.circle_stroke(at, 2.0, 1.0, th.c.accent_warning);
    }
}
