//! The chord builder's editor in the bottom panel, flat and edge to edge: a
//! circle of fifths, the key's chords as a grid of pads (triads, sevenths,
//! ninths, borrowed), the clip's progression with the notes each chord plays,
//! and how it plays them under it.
//!
//! A chord on the wheel or a pad plays while it is held; with "write" on it
//! also goes into the progression, replacing the selected chord or added after
//! the last. The bar under a pad is how well its chord follows the current
//! one. Keys 1–7 play the triads (with shift the sevenths, with alt the
//! borrowed chords, with both the ninths) without writing.

use std::f64::consts::{FRAC_PI_2, TAU};

use sat_doc::sat_time::PPQ;
use sat_doc::*;
use sat_modules::chords::{self, Step};
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::arrange::TransportView;
use crate::controls;
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::TABS_H;
use crate::piano_roll::{MAKER_W, clip_bar, clip_playhead, draw_maker_tools, tools_rect};

/// The knobs down the right edge.
pub const KNOBS: [&str; 4] = ["octave", "gate", "vel", "swing"];
/// Width of the knobs.
const KNOBS_W: f64 = 58.0;
/// Height of the row of numerals over the pads and of the chords' names.
const NAMES_H: f64 = 20.0;
/// Height of the choices under the progression.
const DROPS_H: f64 = 44.0;
/// The wheel goes when the editor is narrower than this.
const WHEEL_FROM: f64 = 860.0;

/// What the chord editor shows besides the document.
#[derive(Debug, Clone, PartialEq)]
pub struct ChordView {
    /// The selected chord of the progression.
    pub selected: Option<usize>,
    /// Pads write into the progression (otherwise they only play).
    pub write: bool,
    /// The pad held down, lit while it plays.
    pub held: Option<Step>,
}

impl Default for ChordView {
    fn default() -> Self {
        ChordView { selected: None, write: true, held: None }
    }
}

/// What is under a point in the chord editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChordHit {
    /// A knob, by parameter key.
    Knob(&'static str),
    /// A choice, by parameter key.
    Drop(&'static str),
    /// A chord on a pad or on the wheel.
    Pad(Step),
    /// A chord of the progression.
    Slot(usize),
    /// The progression where there is no chord.
    Lane,
    /// The list of ready-made progressions.
    Presets,
    /// The write switch.
    Write,
    /// Empty the progression.
    Clear,
    /// Selected chord: inversion up.
    Invert,
    /// Selected chord: an octave up (+1) or down (-1).
    Octave(i8),
    /// Selected chord: a beat longer (+1) or shorter (-1).
    Length(i64),
    /// Remove the selected chord.
    Delete,
    /// Nothing.
    Nothing,
}

/// A chord on the grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pad {
    /// Its chord.
    pub step: Step,
    /// 0 triads, 1 sevenths, 2 ninths, 3 borrowed.
    pub row: usize,
    /// The degree it stands on (0 the tonic).
    pub col: usize,
    /// Its place.
    pub rect: Rect,
}

/// The circle of fifths: major chords outside, minor ones inside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wheel {
    /// Its middle.
    pub center: Point,
    /// Radii: the hole, between the rings, the rim.
    pub radii: [f64; 3],
}

impl Wheel {
    fn new(r: Rect) -> Wheel {
        let rim = r.width().min(r.height()) / 2.0 - 8.0;
        Wheel { center: r.center(), radii: [rim * 0.4, rim * 0.68, rim] }
    }

    /// The chord under `pt`, as (fifths clockwise from c, on the minor ring).
    fn at(&self, pt: Point) -> Option<(usize, bool)> {
        let v = pt - self.center;
        let d = v.hypot();
        if d < self.radii[0] || d > self.radii[2] {
            return None;
        }
        let turn = (v.y.atan2(v.x) + FRAC_PI_2).rem_euclid(TAU) / TAU * 12.0;
        Some((turn.round() as usize % 12, d < self.radii[1]))
    }

    /// The middle of a chord's field.
    pub fn spot(&self, fifths: usize, minor: bool) -> Point {
        let r = if minor { self.radii[0] + self.radii[1] } else { self.radii[1] + self.radii[2] } / 2.0;
        let a = fifths as f64 / 12.0 * TAU - FRAC_PI_2;
        self.center + r * vello::kurbo::Vec2::from_angle(a)
    }
}

/// The chord on a field of the wheel. Relative minors share a field's place,
/// so a minor is a sixth over its major. A chord of the key is its degree
/// (and follows the scale), any other is fixed.
fn wheel_step(key: chords::Key, fifths: usize, minor: bool) -> Step {
    let pc = (fifths * 7 + if minor { 9 } else { 0 }) % 12;
    let root = ((pc + 12 - key.root as usize % 12) % 12) as u8;
    let quality = if minor { chords::quality::MIN } else { chords::quality::MAJ };
    let fixed = Step::Fixed(root, quality);
    (0..key.degrees().len() as u8)
        .map(|d| Step::Degree(d, 3))
        .find(|s| s.resolve(key) == fixed.resolve(key))
        .unwrap_or(fixed)
}

/// The chord editor's geometry for one clip.
#[derive(Debug, Clone)]
pub struct ChordGeom {
    /// The clip.
    pub clip: ClipId,
    /// The chord builder.
    pub module: ModuleId,
    /// The key chords are in.
    pub key: chords::Key,
    /// The wheel, when there is room.
    pub wheel: Option<Wheel>,
    /// Knobs, by parameter key.
    pub knobs: Vec<(&'static str, Rect)>,
    /// Choices, by parameter key.
    pub drops: Vec<(&'static str, Rect)>,
    /// Pads, row by row.
    pub pads: Vec<Pad>,
    /// The progression.
    pub lane: Rect,
    /// The chords on it.
    pub slots: Vec<Rect>,
    /// Buttons.
    pub buttons: Vec<(ChordHit, Rect)>,
}

impl ChordGeom {
    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> ChordHit {
        let over = |v: &[(&'static str, Rect)]| v.iter().find(|(_, r)| r.contains(pt)).map(|(k, _)| *k);
        if let Some(k) = over(&self.knobs) {
            return ChordHit::Knob(k);
        }
        if let Some(k) = over(&self.drops) {
            return ChordHit::Drop(k);
        }
        if let Some((f, minor)) = self.wheel.and_then(|w| w.at(pt)) {
            return ChordHit::Pad(wheel_step(self.key, f, minor));
        }
        if let Some(p) = self.pads.iter().find(|p| p.rect.contains(pt)) {
            return ChordHit::Pad(p.step);
        }
        if let Some((h, _)) = self.buttons.iter().find(|(_, r)| r.contains(pt)) {
            return *h;
        }
        if let Some(i) = self.slots.iter().position(|r| r.contains(pt)) {
            return ChordHit::Slot(i);
        }
        if self.lane.contains(pt) {
            return ChordHit::Lane;
        }
        ChordHit::Nothing
    }

    /// The pad for key `digit` (1–7) in `row` (0 triads, 1 sevenths, 2
    /// ninths, 3 borrowed).
    pub fn pad_for_key(&self, row: usize, digit: usize) -> Option<Step> {
        let col = digit.checked_sub(1)?;
        self.pads.iter().find(|p| p.row == row && p.col == col).map(|p| p.step)
    }
}

/// The chord builder feeding `clip`'s editor, if that is what it edits.
pub fn builder(doc: &Document, clip: ClipId, pick: Option<ModuleId>) -> Option<&Module> {
    let m = doc.modules.get(&crate::panel::panel_source(doc, clip, pick)?)?;
    (m.kind == chords::CHORD_BUILDER).then_some(m)
}

/// Lays out the editor at `r` (the whole bottom panel) for `clip`.
pub fn geometry(
    doc: &Document,
    clip: Option<ClipId>,
    pick: Option<ModuleId>,
    r: Rect,
    view: &ChordView,
) -> Option<ChordGeom> {
    let clip = doc.clips.get(&clip?)?;
    let m = builder(doc, clip.id, pick)?;
    let key = chords::Params::in_doc(doc, m).key;
    let body = Rect::new(r.x0, r.y0 + TABS_H, r.x1, r.y1);
    let progression = chords::progression(doc, m.id, clip.id);
    let mut g = ChordGeom {
        clip: clip.id,
        module: m.id,
        key,
        wheel: None,
        knobs: Vec::new(),
        drops: Vec::new(),
        pads: Vec::new(),
        lane: Rect::ZERO,
        slots: Vec::new(),
        buttons: Vec::new(),
    };
    // the header: writing and ready-made progressions left, the selected
    // chord's buttons right
    let tools = tools_rect(r);
    let ty = tools.center().y;
    let b = |x0: f64, w: f64| Rect::new(x0, ty - 10.0, x0 + w, ty + 10.0);
    let left = tools.x0 + MAKER_W;
    g.buttons.push((ChordHit::Write, b(left, 48.0)));
    g.buttons.push((ChordHit::Presets, b(left + 52.0, 104.0)));
    let mut x = tools.x1 - 46.0;
    g.buttons.push((ChordHit::Clear, b(x, 46.0)));
    if view.selected.is_some_and(|i| i < progression.len()) {
        for (h, w) in [
            (ChordHit::Delete, 58.0),
            (ChordHit::Length(1), 22.0),
            (ChordHit::Length(-1), 22.0),
            (ChordHit::Octave(1), 22.0),
            (ChordHit::Octave(-1), 22.0),
            (ChordHit::Invert, 50.0),
        ] {
            x -= w + if matches!(h, ChordHit::Length(-1) | ChordHit::Octave(-1)) { 1.0 } else { 5.0 };
            // the pairs carry their name before them
            g.buttons.push((h, b(x, w)));
            if matches!(h, ChordHit::Length(-1) | ChordHit::Octave(-1)) {
                x -= PAIR_NAME_W;
            }
        }
    }
    // knobs down the right edge
    let kx = body.x1 - KNOBS_W;
    let kh = body.height() / KNOBS.len() as f64;
    for (i, k) in KNOBS.iter().enumerate() {
        let y = body.y0 + kh * i as f64;
        g.knobs.push((k, Rect::new(kx, y, body.x1, y + kh)));
    }
    // the wheel, then the pads
    let mut x = body.x0;
    if body.width() >= WHEEL_FROM {
        let size = body.height().min(body.width() * 0.26);
        g.wheel = Some(Wheel::new(Rect::new(x, body.y0, x + size, body.y1)));
        x += size;
    }
    let cols = key.degrees().len();
    let pw = ((body.width() * 0.34).min(64.0 * cols as f64) / cols as f64).floor();
    let rows = chords::pad_rows(key);
    let rh = (body.height() - NAMES_H) / rows.len() as f64;
    let from = key.parallel();
    for (row, steps) in rows.iter().enumerate() {
        let y = body.y0 + NAMES_H + rh * row as f64;
        for step in steps {
            let col = match step {
                Step::Degree(d, _) => *d as usize,
                Step::Fixed(root, _) => from.degrees().iter().position(|d| d == root).unwrap_or(0),
            };
            let px = x + pw * col as f64;
            g.pads.push(Pad { step: *step, row, col, rect: Rect::new(px, y, px + pw - 1.0, y + rh - 1.0) });
        }
    }
    x += pw * cols as f64;
    // the progression over its choices
    g.lane = Rect::new(x, body.y0, kx, body.y1 - DROPS_H);
    let len = clip.length.0.max(1) as f64;
    let xt = |t: i64| g.lane.x0 + t as f64 / len * g.lane.width();
    for s in &progression {
        let (a, b) = (xt(s.start.0), xt((s.start.0 + s.len.0).min(clip.length.0)));
        g.slots.push(Rect::new(a, g.lane.y0, (b - 1.0).max(a + 3.0), g.lane.y1));
    }
    let mut drops = vec![("voicing", 64.0), ("rhythm", 90.0), ("strum", 52.0), ("bass", 72.0), ("lead", 44.0)];
    if sat_modules::shared::uses(doc, m) == Some(sat_modules::shared::Uses::Custom) {
        drops.extend([("key", 76.0), ("root", 40.0), ("scale", 82.0)]);
    } else {
        drops.push(("key", 128.0));
    }
    let total: f64 = drops.iter().map(|(_, w)| w + 4.0).sum::<f64>() + 12.0;
    let squeeze = (g.lane.width() / total).min(1.0);
    let mut x = g.lane.x0 + 8.0 * squeeze;
    for (k, w) in drops {
        g.drops.push((k, Rect::new(x, body.y1 - 27.0, x + w * squeeze, body.y1 - 5.0)));
        x += (w + 4.0) * squeeze;
    }
    Some(g)
}

/// Room for the name before a pair of buttons.
const PAIR_NAME_W: f64 = 30.0;

/// Draws the chord editor for the selected clip and returns its geometry.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    clip: Option<ClipId>,
    pick: Option<ModuleId>,
    view: &ChordView,
    tr: &TransportView,
    live: &crate::patch::LiveMods,
    r: Rect,
) -> Option<ChordGeom> {
    let c = &th.c;
    let clip_ref = clip_bar(p, th, doc, clip, pick, r)?;
    let g = geometry(doc, clip, pick, r, view)?;
    let m = &doc.modules[&g.module];
    draw_maker_tools(p, th, tools_rect(r), false);
    let params = chords::Params::in_doc(doc, m);
    let key = params.key;
    let col = th.track(clip_ref.color.0);
    let body = Rect::new(r.x0, r.y0 + TABS_H, r.x1, r.y1);
    let small = |ink: Rgba| TextStyle::mono(9.5, ink);
    let progression = chords::progression(doc, g.module, g.clip);
    let playhead = clip_playhead(doc, clip_ref, tr);
    draw_buttons(p, th, &g, view);
    // the chord the pads are read against: held, selected, else the last
    let picked = view.selected.and_then(|i| progression.get(i)).map(Step::of);
    let now = view.held.or(picked).or_else(|| progression.last().map(Step::of));
    let lit = view.held.or(picked);
    if let Some(w) = &g.wheel {
        draw_wheel(p, th, w, key, now, lit, col);
    }
    // pads
    let Some(first) = g.pads.first().map(|p| p.rect) else { return Some(g) };
    p.vline(first.x0 - 1.0, body.y0, body.y1, c.border_default);
    for pad in g.pads.iter().filter(|p| p.row == 0) {
        let roman = chords::roman(key, pad.step.resolve(key));
        let ty = body.y0 + NAMES_H / 2.0;
        p.text(pad.rect.center().x, ty, &roman, &small(c.text_secondary), Align::Center);
    }
    for pad in &g.pads {
        let chord = pad.step.resolve(key);
        let on = lit.is_some_and(|s| s.resolve(key) == chord);
        p.rect(pad.rect, if on { col } else { th.tint(if pad.row == 3 { 5 } else { 10 }) });
        let ink = match (on, pad.row) {
            (true, _) => th.on_color,
            (_, 3) => c.text_secondary,
            _ => c.text_strong,
        };
        let st = TextStyle::mono(10.5, ink);
        let name = chords::name(key, chord);
        let w = (p.fonts.measure(&name, &st) as f64).min(pad.rect.width() - 4.0);
        p.text_fit(pad.rect.center().x - w / 2.0, pad.rect.center().y, &name, &st, pad.rect.width() - 2.0);
        // how well it follows
        let k = now.map_or(0.0, |n| chords::follows(key, n, pad.step)) as f64;
        if k > 0.0 && !on {
            let y = pad.rect.y1;
            p.rect(Rect::new(pad.rect.x0, y - 2.0, pad.rect.x0 + pad.rect.width() * k, y), col);
        }
    }
    draw_progression(p, th, clip_ref, &g, &params, &progression, view, playhead, col);
    // the choices
    let foot = Rect::new(g.lane.x0, g.lane.y1, g.lane.x1, body.y1);
    p.hline(foot.x0, foot.x1, foot.y0, c.border_default);
    for (k, dr) in &g.drops {
        let spec = sat_modules::spec(&m.kind, k).unwrap();
        let v = sat_modules::macros::value(doc, m.id, k).unwrap_or(spec.default);
        p.text_fit(dr.x0, dr.y0 - 8.0, spec.label, &small(c.text_secondary), dr.width());
        let values = sat_modules::shared::uses(doc, m) != Some(sat_modules::shared::Uses::Custom);
        let v = if *k == "key" { crate::setting::label(doc, m.id, values) } else { spec.show(v) };
        crate::face::drop_box(p, th, *dr, "", &v);
    }
    // knobs
    p.vline(body.x1 - KNOBS_W - 1.0, body.y0, body.y1, c.border_default);
    for (k, kr) in &g.knobs {
        let spec = sat_modules::spec(&m.kind, k).unwrap();
        let v = sat_modules::macros::value(doc, m.id, k).unwrap_or(spec.default);
        controls::knob_at(p, th, *kr, spec.label, spec.pos(v), &spec.show(v), c.text_strong);
    }
    for (k, r) in g.knobs.iter().chain(&g.drops) {
        crate::face::mod_mark(p, th, doc, live, m, k, *r);
    }
    Some(g)
}

fn draw_buttons(p: &mut Painter<'_>, th: &Theme, g: &ChordGeom, view: &ChordView) {
    let name = |p: &mut Painter<'_>, r: Rect, s: &str| {
        p.text(r.x0 - 5.0, r.center().y, s, &TextStyle::mono(9.5, th.c.text_secondary), Align::Right);
    };
    for (h, r) in &g.buttons {
        let label = match h {
            ChordHit::Write => "write",
            ChordHit::Clear => "clear",
            ChordHit::Invert => "invert",
            ChordHit::Delete => "remove",
            ChordHit::Octave(-1) | ChordHit::Length(-1) => "−",
            ChordHit::Octave(_) | ChordHit::Length(_) => "+",
            _ => "",
        };
        match h {
            ChordHit::Presets => crate::face::drop_box(p, th, *r, "", "progressions"),
            _ => crate::area::button(p, th, *r, label, *h == ChordHit::Write && view.write),
        }
        match h {
            ChordHit::Octave(-1) => name(p, *r, "oct"),
            ChordHit::Length(-1) => name(p, *r, "beat"),
            _ => {}
        }
    }
}

/// Draws the circle of fifths: the key's chords lit, the current one filled,
/// its best followers with a rim, the current chord's name in the middle.
fn draw_wheel(
    p: &mut Painter<'_>,
    th: &Theme,
    w: &Wheel,
    key: chords::Key,
    now: Option<Step>,
    lit: Option<Step>,
    col: Rgba,
) {
    let c = &th.c;
    let minor_third = |s: Step| {
        let ch = s.resolve(key);
        (ch.root, chords::QUALITIES[ch.quality as usize].intervals.get(1) == Some(&3))
    };
    let current = now.map(minor_third);
    let sweep = TAU / 12.0;
    for minor in [false, true] {
        let (r0, r1) = if minor { (w.radii[0], w.radii[1]) } else { (w.radii[1], w.radii[2]) };
        for f in 0..12 {
            let step = wheel_step(key, f, minor);
            let mine = matches!(step, Step::Degree(..));
            let on = current == Some(minor_third(step));
            let fill = match (on, mine) {
                (true, _) => col.alpha(if lit.is_some() { 1.0 } else { 0.55 }),
                (_, true) => th.tint(30),
                _ => th.tint(8),
            };
            let a = f as f64 * sweep - FRAC_PI_2 - sweep / 2.0;
            let gap = 1.0 / r1;
            p.arc_flat(w.center, (r0 + r1) / 2.0, a + gap, sweep - 2.0 * gap, r1 - r0 - 1.5, fill);
            let k = now.map_or(0.0, |n| chords::follows(key, n, step)) as f64;
            if k > 0.0 && !on {
                p.arc_flat(w.center, r1 - 2.0, a + gap, (sweep - 2.0 * gap) * k, 2.5, col);
            }
            let ink = match (on, mine) {
                (true, _) => th.on_color,
                (_, true) => c.text_max,
                _ => c.text_secondary,
            };
            let size = if w.radii[2] > 90.0 { 10.5 } else { 9.0 };
            let name = chords::name(key, step.resolve(key));
            p.text(w.spot(f, minor).x, w.spot(f, minor).y, &name, &TextStyle::mono(size, ink), Align::Center);
        }
    }
    let name = now.map_or(String::new(), |s| chords::name(key, s.resolve(key)));
    p.text(w.center.x, w.center.y - 6.0, &name, &TextStyle::sans(14.0, c.text_max).medium(), Align::Center);
    let st = TextStyle::mono(9.5, c.text_secondary);
    p.text(w.center.x, w.center.y + 10.0, &key.label(), &st, Align::Center);
}

/// Draws the clip's chords: their names over the notes each one plays.
#[allow(clippy::too_many_arguments)]
fn draw_progression(
    p: &mut Painter<'_>,
    th: &Theme,
    clip: &Clip,
    g: &ChordGeom,
    params: &chords::Params,
    progression: &[ChordSlot],
    view: &ChordView,
    playhead: Option<sat_doc::sat_time::Ticks>,
    col: Rgba,
) {
    let c = &th.c;
    let lane = g.lane;
    let names = lane.y0 + NAMES_H;
    p.vline(lane.x0 - 1.0, lane.y0, lane.y1 + DROPS_H, c.border_default);
    let len = clip.length.0.max(1);
    let xt = |t: i64| lane.x0 + t as f64 / len as f64 * lane.width();
    let voiced = chords::voiced(params, progression);
    let notes = |i: usize| voiced.get(i).into_iter().flat_map(|(v, bass)| v.iter().chain(bass).copied());
    let all = || (0..voiced.len()).flat_map(notes);
    let (lo, hi) = (all().min().unwrap_or(48), all().max().unwrap_or(72));
    let area = Rect::new(lane.x0, names + 8.0, lane.x1, lane.y1 - 8.0);
    let px = area.height() / (hi - lo + 1).max(12) as f64;
    for (i, (s, sr)) in progression.iter().zip(&g.slots).enumerate() {
        let on = view.selected == Some(i);
        let plays = playhead.is_some_and(|t| t.0 >= s.start.0 && t.0 < s.start.0 + s.len.0);
        let chord = Step::of(s).resolve(params.key);
        p.rect(Rect::new(sr.x0, lane.y0, sr.x1, names - 1.0), if on { col } else { th.tint(16) });
        p.rect(Rect::new(sr.x0, names, sr.x1, sr.y1), th.tint(if i % 2 == 0 { 5 } else { 9 }));
        let ink = if on { th.on_color } else { c.text_max };
        let mut name = chords::name(params.key, chord);
        if s.inversion > 0 && !params.lead {
            name.push_str(&format!(" /{}", s.inversion));
        }
        let y = lane.y0 + NAMES_H / 2.0;
        p.text_fit(sr.x0 + 6.0, y, &name, &TextStyle::mono(11.0, ink).medium(), sr.width() - 8.0);
        for n in notes(i) {
            let y = area.y1 - (n - lo) as f64 * px - px / 2.0;
            let h = (px * 0.7).clamp(2.0, 5.0) / 2.0;
            let fill = if plays { c.text_max } else { col.alpha(if on { 1.0 } else { 0.6 }) };
            p.rect(Rect::new(sr.x0 + 1.0, y - h, (sr.x1 - 1.0).max(sr.x0 + 2.0), y + h), fill);
        }
    }
    for b in 1..(len + PPQ * 4 - 1) / (PPQ * 4) {
        p.vline(xt(b * PPQ * 4), names, lane.y1, th.tint(20));
    }
    if progression.is_empty() {
        let text = "no chords yet: click one on the wheel or the pads, or pick a progression";
        let st = TextStyle::sans(12.0, c.text_secondary);
        p.text_fit(lane.x0 + 12.0, lane.center().y, text, &st, lane.width() - 20.0);
    }
    if let Some(t) = playhead {
        p.vline(xt(t.0), lane.y0, lane.y1, c.text_max);
    }
}
