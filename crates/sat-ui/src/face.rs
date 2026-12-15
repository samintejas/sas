//! Module faces: the controls on a module's card. Numbers are rotary knobs,
//! a handful of choices is a row of toggles (waves and filter types drawn as
//! pictures), longer lists are dropdowns, and some modules get a display to
//! tweak directly (an envelope's shape, a filter's response, an eq curve, a
//! compressor's curve).
//!
//! Generator sources (euclid, turing, chord builder, piano roll) keep their
//! parameter rows: their real editors are in the bottom panel.

use sat_doc::{Document, Module};
use sat_modules::Unit;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{BezPath, Point, Rect};

use crate::grid::{GridView, LiveMods, owner_color, shown_routes};
use crate::paint::{Align, Painter, TextStyle};

/// Height of a row of knobs (label, knob, value).
pub const KNOB_ROW_H: f64 = 58.0;
/// Height of a row of toggles or dropdowns.
pub const SEG_H: f64 = 26.0;
/// Height of a display.
pub const GRAPH_H: f64 = 58.0;
/// Room for a parameter's name left of named toggles.
const SEG_LABEL_W: f64 = 46.0;
/// A knob's radius.
pub const KNOB_R: f64 = 12.5;
/// Space between a knob and its first modulation ring, and between rings.
const RING_GAP: f64 = 3.5;
/// A modulation ring's width.
const RING_W: f64 = 2.5;
/// A knob's arc: where it starts (7:30) and how far it sweeps.
const ARC_START: f64 = std::f64::consts::PI * 0.75;
const ARC_SWEEP: f64 = std::f64::consts::PI * 1.5;

/// How choices are drawn on toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyphs {
    /// Their names.
    Text,
    /// Little waveforms (sine, triangle, saw, square).
    Wave,
    /// Little filter responses (low, band, high pass).
    Filter,
}

/// A display on a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Graph {
    /// An envelope's shape; its corners drag attack, decay, sustain and release.
    Adsr,
    /// A filter's response (mode, cutoff, res).
    Filter,
    /// A three band eq's curve.
    Eq,
    /// A compressor's transfer curve.
    Comp,
}

/// What a control is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ctl {
    /// A rotary knob (drag up and down).
    Knob,
    /// A row of toggles, one per choice.
    Seg(Glyphs),
    /// A dropdown of choices.
    Drop,
    /// A display.
    Graph(Graph),
}

/// One control on a card: what it is, the parameter it sets (empty for a
/// display) and where it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Control {
    /// What it is.
    pub ctl: Ctl,
    /// The parameter key.
    pub key: &'static str,
    /// Where it is.
    pub rect: Rect,
}

impl Control {
    /// A knob's centre.
    pub fn center(&self) -> Point {
        Point::new(self.rect.center().x, self.rect.y0 + 12.0 + KNOB_R + 1.5)
    }

    /// Where a row of toggles' toggles are (named choices leave room for
    /// the parameter's name on the left).
    pub fn toggles(&self) -> Rect {
        match self.ctl {
            Ctl::Seg(Glyphs::Text) => Rect::new(self.rect.x0 + SEG_LABEL_W, self.rect.y0, self.rect.x1, self.rect.y1),
            _ => self.rect,
        }
    }

    /// The toggle under `pt`, for a row of toggles of `n` choices.
    pub fn choice_at(&self, pt: Point, n: usize) -> usize {
        let r = self.toggles();
        (((pt.x - r.x0) / r.width() * n as f64).floor().max(0.0) as usize).min(n.saturating_sub(1))
    }
}

/// A row of a face.
#[derive(Debug, Clone, PartialEq)]
enum Row {
    Knobs(Vec<&'static str>),
    Seg(&'static str, Glyphs),
    Drops(Vec<&'static str>),
    Graph(Graph),
}

/// Modules with a face (generators and plugins keep parameter rows).
pub fn has_face(kind: &str) -> bool {
    let notefx = sat_modules::notefx::MODULES.iter().any(|(k, _)| *k == kind);
    (notefx || !sat_modules::SOURCES.iter().any(|(k, _)| *k == kind))
        && kind != sat_modules::fx::PLUGIN
        && !sat_modules::params_of(kind).is_empty()
}

fn graph_of(kind: &str) -> Option<Graph> {
    use sat_modules::{fx, instrument as ins};
    match kind {
        ins::ADSR => Some(Graph::Adsr),
        ins::FILTER | fx::FX_FILTER => Some(Graph::Filter),
        fx::EQ => Some(Graph::Eq),
        fx::COMP => Some(Graph::Comp),
        _ => None,
    }
}

/// Toggles, then dropdowns, then the display, then knobs (rows of up to
/// four, evened out).
fn rows(kind: &str) -> Vec<Row> {
    let specs = sat_modules::params_of(kind);
    let mut out = Vec::new();
    let mut drops = Vec::new();
    let mut knobs = Vec::new();
    for s in specs {
        match s.unit {
            Unit::Choice(names) if names.len() <= 4 => {
                let glyphs = if s.key == "wave" && names.iter().all(|n| ["sine", "tri", "saw", "square"].contains(n)) {
                    Glyphs::Wave
                } else if names == ["lp", "bp", "hp"] {
                    Glyphs::Filter
                } else {
                    Glyphs::Text
                };
                out.push(Row::Seg(s.key, glyphs));
            }
            Unit::Choice(_) => drops.push(s.key),
            _ => knobs.push(s.key),
        }
    }
    for pair in drops.chunks(2) {
        out.push(Row::Drops(pair.to_vec()));
    }
    if let Some(g) = graph_of(kind) {
        out.push(Row::Graph(g));
    }
    if !knobs.is_empty() {
        let rows = knobs.len().div_ceil(4);
        let per = knobs.len().div_ceil(rows);
        for chunk in knobs.chunks(per) {
            out.push(Row::Knobs(chunk.to_vec()));
        }
    }
    out
}

fn row_h(r: &Row) -> f64 {
    match r {
        Row::Knobs(_) => KNOB_ROW_H,
        Row::Seg(..) | Row::Drops(_) => SEG_H,
        Row::Graph(_) => GRAPH_H + 4.0,
    }
}

/// The height of a module's face.
pub fn height(kind: &str) -> f64 {
    rows(kind).iter().map(row_h).sum::<f64>() + 4.0
}

/// Lays a module's face out between `x0` and `x1`, from `y`.
pub fn layout(kind: &str, x0: f64, x1: f64, mut y: f64) -> Vec<Control> {
    let mut out = Vec::new();
    y += 2.0;
    for row in rows(kind) {
        let h = row_h(&row);
        match &row {
            Row::Knobs(keys) => {
                // a row of fewer knobs keeps a four-knob row's spacing, centred
                let w = ((x1 - x0) / keys.len().max(3) as f64).min(52.0);
                let left = (x0 + x1) / 2.0 - w * keys.len() as f64 / 2.0;
                for (i, k) in keys.iter().enumerate() {
                    let r = Rect::new(left + w * i as f64, y, left + w * (i + 1) as f64, y + h);
                    out.push(Control { ctl: Ctl::Knob, key: k, rect: r });
                }
            }
            Row::Seg(k, g) => {
                out.push(Control { ctl: Ctl::Seg(*g), key: k, rect: Rect::new(x0, y + 2.0, x1, y + h - 3.0) });
            }
            Row::Drops(keys) => {
                let w = (x1 - x0 + 4.0) / keys.len() as f64;
                for (i, k) in keys.iter().enumerate() {
                    let a = x0 + w * i as f64;
                    out.push(Control { ctl: Ctl::Drop, key: k, rect: Rect::new(a, y + 2.0, a + w - 4.0, y + h - 3.0) });
                }
            }
            Row::Graph(g) => {
                out.push(Control { ctl: Ctl::Graph(*g), key: "", rect: Rect::new(x0, y + 2.0, x1, y + h - 2.0) });
            }
        }
        y += h;
    }
    out
}

/// A parameter's value (macros applied).
fn value(doc: &Document, m: &Module, key: &str) -> f32 {
    let def = sat_modules::spec(&m.kind, key).map_or(0.0, |s| s.default);
    sat_modules::macros::value(doc, m.id, key).unwrap_or(def)
}

fn pos(doc: &Document, m: &Module, key: &str) -> f64 {
    sat_modules::spec(&m.kind, key).map_or(0.0, |s| s.pos(value(doc, m, key))) as f64
}

/// Where a knob's ring `i` is.
pub fn ring_r(i: usize) -> f64 {
    KNOB_R + RING_GAP + (RING_GAP + RING_W) * i as f64
}

/// The modulation ring of a knob under `pt`, if any: its index.
pub fn ring_at(c: &Control, rings: usize, pt: Point) -> Option<usize> {
    let d = (pt - c.center()).hypot();
    (0..rings).find(|i| (d - ring_r(*i)).abs() <= RING_W / 2.0 + 1.5)
}

/// An angle on a knob's arc, for position `p` (0–1).
fn angle(p: f64) -> f64 {
    ARC_START + ARC_SWEEP * p.clamp(0.0, 1.0)
}

fn on_arc(c: Point, r: f64, p: f64) -> Point {
    let a = angle(p);
    Point::new(c.x + r * a.cos(), c.y + r * a.sin())
}

/// What a face needs to draw.
pub struct Ctx<'a> {
    /// The project.
    pub doc: &'a Document,
    /// The grid view (selection and hover decide which rings show).
    pub view: &'a GridView,
    /// Live knob positions.
    pub live: &'a LiveMods,
    /// The zone's macro colour, for macro-bound knobs.
    pub macro_color: Rgba,
}

/// Draws a module's face.
pub fn draw(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, controls: &[Control]) {
    for c in controls {
        match c.ctl {
            Ctl::Knob => draw_knob(p, th, cx, m, c),
            Ctl::Seg(g) => draw_seg(p, th, cx.doc, m, c, g),
            Ctl::Drop => draw_drop(p, th, cx.doc, m, c),
            Ctl::Graph(g) => draw_graph(p, th, cx, m, c, g),
        }
    }
}

fn draw_knob(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, k: &Control) {
    let c = &th.c;
    let Some(spec) = sat_modules::spec(&m.kind, k.key) else { return };
    let v = value(cx.doc, m, k.key);
    let at = spec.pos(v);
    let ctr = k.center();
    let bound = sat_modules::macros::bound(cx.doc, m.id, k.key).is_some();
    let hot = cx.view.knob.is_some_and(|(mm, kk)| mm == m.id && kk == k.key);
    // label over the knob
    let label = TextStyle::mono(9.0, if hot { c.text_strong } else { c.text_secondary });
    let name = if spec.label.len() > 6 { spec.label.replace(' ', "") } else { spec.label.to_string() };
    p.text(ctr.x, k.rect.y0 + 6.0, &name, &label, Align::Center);
    // body, track, then the value arc (from the middle for centred values)
    p.circle(ctr, KNOB_R - 3.5, Rgba::hex(0x202020));
    p.circle_stroke(ctr, KNOB_R - 3.5, 1.0, Rgba::new(255, 255, 255, 22));
    p.arc(ctr, KNOB_R, ARC_START, ARC_SWEEP, 2.5, Rgba::new(255, 255, 255, 26));
    let centred = spec.min < 0.0 && spec.max > 0.0;
    let from = if centred { 0.5 } else { 0.0 };
    let col = if bound { cx.macro_color } else { c.text_strong };
    p.arc(ctr, KNOB_R, angle(from), ARC_SWEEP * (at - from), 2.5, col);
    // the pointer
    p.line(on_arc(ctr, 2.5, at), on_arc(ctr, KNOB_R - 5.0, at), 2.0, c.text_max);
    // modulation: one ring when it shows (the selected source's span, or
    // all sources' together), one live dot; a small dot at rest
    let mut live_pos = None;
    let all: Vec<_> = cx.doc.routes_to(m.id, k.key).collect();
    if let Some(first) = all.first() {
        let shown = shown_routes(cx.doc, cx.view, m.id, k.key);
        let own = shown.iter().find(|(_, r)| cx.view.selected == Some(r.from.module));
        let routes: Vec<_> = match own {
            Some((_, r)) => vec![*r],
            None => shown.iter().map(|(_, r)| *r).collect(),
        };
        if routes.is_empty() {
            p.circle(Point::new(ctr.x + KNOB_R + 3.0, ctr.y - KNOB_R + 1.0), 2.0, owner_color(th, first.from.module));
        } else {
            // how far the sources together can push the knob down and up
            let (mut lo, mut hi) = (0.0f64, 0.0f64);
            for r in &routes {
                let d = r.depth as f64;
                if crate::grid::bipolar(cx.doc, &r.from) {
                    lo -= d.abs();
                    hi += d.abs();
                } else if d < 0.0 {
                    lo += d;
                } else {
                    hi += d;
                }
            }
            let col = owner_color(th, routes[0].from.module);
            let rr = ring_r(0);
            let (a, z) = ((at + lo).clamp(0.0, 1.0), (at + hi).clamp(0.0, 1.0));
            p.arc(ctr, rr, angle(a), ARC_SWEEP * (z - a).max(0.01), RING_W, col.alpha(0.85));
            if let Some(v) = cx.live.get(&(m.id, k.key.to_string())).and_then(|v| v.first()) {
                p.circle(on_arc(ctr, rr, *v as f64), 2.2, c.text_max);
                live_pos = Some((*v, col));
            }
        }
    }
    // value under the knob (live while modulated and shown)
    let (shown_v, vcol) = match live_pos {
        Some((pos, col)) => (spec.at(pos as f64), col),
        None => (v, if hot { c.text_max } else { c.text_strong }),
    };
    p.text(ctr.x, k.rect.y1 - 11.0, &compact(&spec.show(shown_v)), &TextStyle::mono(10.0, vcol), Align::Center);
}

/// A value short enough to sit under a knob: no space before the unit,
/// and no ".0" once it runs long ("-4.0 db" is "-4db").
fn compact(s: &str) -> String {
    let t = s.replace(' ', "");
    if t.chars().count() > 5 && t.contains(".0") && !t.contains(".0k") { t.replacen(".0", "", 1) } else { t }
}

fn choices(m: &Module, key: &str) -> &'static [&'static str] {
    match sat_modules::spec(&m.kind, key).map(|s| s.unit) {
        Some(Unit::Choice(n)) => n,
        _ => &[],
    }
}

fn draw_seg(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, s: &Control, g: Glyphs) {
    let c = &th.c;
    let names = choices(m, s.key);
    let n = names.len().max(1);
    let sel = value(doc, m, s.key).round() as usize;
    let t = s.toggles();
    if t != s.rect
        && let Some(spec) = sat_modules::spec(&m.kind, s.key)
    {
        p.text(s.rect.x0 + 2.0, t.center().y, spec.label, &TextStyle::mono(9.5, c.text_secondary), Align::Left);
    }
    p.rrect(t, 4.0, c.bg_field);
    let w = t.width() / n as f64;
    for (i, name) in names.iter().enumerate() {
        let r = Rect::new(t.x0 + w * i as f64, t.y0, t.x0 + w * (i + 1) as f64, t.y1);
        let on = i == sel;
        if on {
            p.rrect(r.inset(-1.5), 3.0, c.bg_control);
        }
        let col = if on { c.text_max } else { c.text_secondary };
        match g {
            Glyphs::Text => {
                p.text(r.center().x, r.center().y, name, &TextStyle::mono(9.5, col), Align::Center);
            }
            Glyphs::Wave => wave_glyph(p, r.inset(-6.0), name, col),
            Glyphs::Filter => filter_glyph(p, r.inset(-6.0), i, col),
        }
    }
}

/// A small picture of a waveform in `r`.
fn wave_glyph(p: &mut Painter<'_>, r: Rect, name: &str, col: Rgba) {
    let (x0, x1, top, bot) = (r.x0 + 4.0, r.x1 - 4.0, r.y0 + 1.0, r.y1 - 1.0);
    let mid = (top + bot) / 2.0;
    let x = |t: f64| x0 + (x1 - x0) * t;
    let pts: Vec<Point> = match name {
        "sine" => (0..=24)
            .map(|i| {
                let t = i as f64 / 24.0;
                Point::new(x(t), mid - (t * std::f64::consts::TAU).sin() * (bot - top) / 2.0)
            })
            .collect(),
        "tri" => {
            vec![Point::new(x(0.0), mid), Point::new(x(0.25), top), Point::new(x(0.75), bot), Point::new(x(1.0), mid)]
        }
        "saw" => {
            vec![Point::new(x(0.0), bot), Point::new(x(0.5), top), Point::new(x(0.5), bot), Point::new(x(1.0), top)]
        }
        _ => vec![
            Point::new(x(0.0), bot),
            Point::new(x(0.0), top),
            Point::new(x(0.5), top),
            Point::new(x(0.5), bot),
            Point::new(x(1.0), bot),
            Point::new(x(1.0), top),
        ],
    };
    p.polyline(&pts, 1.5, col);
}

/// A small picture of a low (0), band (1) or high (2) pass response.
fn filter_glyph(p: &mut Painter<'_>, r: Rect, mode: usize, col: Rgba) {
    let pts: Vec<Point> = (0..=24)
        .map(|i| {
            let t = i as f64 / 24.0;
            let f = 10f64.powf(-1.2 + 2.4 * t);
            let db = response(mode, f, 0.35);
            Point::new(
                r.x0 + 3.0 + (r.width() - 6.0) * t,
                r.y0 + 2.0 + (-db / 30.0).clamp(0.0, 1.0) * (r.height() - 3.0),
            )
        })
        .collect();
    p.polyline(&pts, 1.5, col);
}

/// A state variable filter's gain in dB at `f` times its cutoff.
fn response(mode: usize, f: f64, res: f64) -> f64 {
    let q = 0.6 + res * 6.0;
    let den = ((1.0 - f * f).powi(2) + (f / q).powi(2)).sqrt();
    let g = match mode {
        0 => 1.0 / den,
        1 => (f / q) / den,
        _ => f * f / den,
    };
    20.0 * g.max(1e-6).log10()
}

fn draw_drop(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, d: &Control) {
    let c = &th.c;
    let Some(spec) = sat_modules::spec(&m.kind, d.key) else { return };
    p.rrect(d.rect, 4.0, c.bg_field);
    let cy = d.rect.center().y;
    let v = spec.show(value(doc, m, d.key));
    // the label when there is room, else just the choice
    if d.rect.width() > 110.0 {
        p.text(d.rect.x0 + 7.0, cy, spec.label, &TextStyle::mono(9.5, c.text_secondary), Align::Left);
        p.text(d.rect.x1 - 16.0, cy, &v, &TextStyle::mono(10.5, c.text_max), Align::Right);
    } else {
        p.text_fit(d.rect.x0 + 7.0, cy, &v, &TextStyle::mono(10.5, c.text_max), d.rect.width() - 22.0);
    }
    let (x, y) = (d.rect.x1 - 9.0, cy);
    p.polyline(
        &[Point::new(x - 3.0, y - 1.5), Point::new(x, y + 1.5), Point::new(x + 3.0, y - 1.5)],
        1.2,
        c.text_secondary,
    );
}

/// A display's draggable handles: the parameter and whether it drags up and
/// down (else sideways), and where the handle is.
pub fn handles(doc: &Document, m: &Module, g: &Control) -> Vec<(&'static str, bool, Point)> {
    let r = g.rect.inset(-6.0);
    match g.ctl {
        Ctl::Graph(Graph::Adsr) => {
            let pts = adsr_points(doc, m, r);
            vec![("a", false, pts[1]), ("d", false, pts[2]), ("s", true, pts[3]), ("r", false, pts[4])]
        }
        Ctl::Graph(Graph::Filter) => {
            let x = r.x0 + r.width() * pos(doc, m, "cutoff");
            vec![("cutoff", false, Point::new(x, r.y0 + r.height() * 0.4))]
        }
        Ctl::Graph(Graph::Comp) => {
            let t = (value(doc, m, "thresh") as f64 + 60.0) / 60.0;
            vec![("thresh", false, Point::new(r.x0 + r.width() * t, r.y1 - r.height() * t))]
        }
        _ => Vec::new(),
    }
}

/// The envelope's corners: start, attack peak, decay end, sustain end, release end.
fn adsr_points(doc: &Document, m: &Module, r: Rect) -> [Point; 5] {
    let q = r.width() / 4.0;
    let (a, d, s, rel) = (pos(doc, m, "a"), pos(doc, m, "d"), pos(doc, m, "s"), pos(doc, m, "r"));
    let sy = r.y1 - r.height() * s;
    let x1 = r.x0 + q * a.max(0.02);
    let x2 = x1 + q * d.max(0.02);
    let x3 = x2 + q * 0.8;
    let x4 = x3 + q * rel.max(0.02);
    [Point::new(r.x0, r.y1), Point::new(x1, r.y0), Point::new(x2, sy), Point::new(x3, sy), Point::new(x4, r.y1)]
}

fn draw_graph(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, gc: &Control, g: Graph) {
    let c = &th.c;
    let doc = cx.doc;
    p.rrect(gc.rect, 4.0, Rgba::hex(0x101010));
    let r = gc.rect.inset(-6.0);
    // a faint grid
    for i in 1..4 {
        let x = r.x0 + r.width() * i as f64 / 4.0;
        p.vline(x, gc.rect.y0 + 2.0, gc.rect.y1 - 2.0, Rgba::new(255, 255, 255, 10));
    }
    let accent = c.accent_primary;
    let curve = |p: &mut Painter<'_>, pts: &[Point], col: Rgba| {
        // filled under, then the line
        if let (Some(f), Some(l)) = (pts.first(), pts.last()) {
            let mut path = BezPath::new();
            path.move_to(Point::new(f.x, r.y1));
            for q in pts {
                path.line_to(*q);
            }
            path.line_to(Point::new(l.x, r.y1));
            path.close_path();
            p.path(&path, col.alpha(0.12));
        }
        p.polyline(pts, 1.5, col);
    };
    match g {
        Graph::Adsr => {
            let pts = adsr_points(doc, m, r);
            curve(p, &pts, accent);
        }
        Graph::Filter => {
            let mode = value(doc, m, "mode").round() as usize;
            let res = value(doc, m, "res") as f64;
            let draw_at = |p: &mut Painter<'_>, cut: f64, col: Rgba, fill: bool| {
                let pts: Vec<Point> = (0..=48)
                    .map(|i| {
                        let t = i as f64 / 48.0;
                        let db = response(mode, 10f64.powf(3.0 * (t - cut)), res);
                        Point::new(r.x0 + r.width() * t, r.y0 + r.height() * (0.4 - db / 60.0).clamp(0.0, 1.0))
                    })
                    .collect();
                if fill {
                    curve(p, &pts, col);
                } else {
                    p.polyline(&pts, 1.0, col);
                }
            };
            // where modulation has the cutoff now, faintly, then the knob's own
            let live = cx.live.get(&(m.id, "cutoff".to_string()));
            if let Some(v) = live.and_then(|v| v.first())
                && let Some(rt) = doc.routes_to(m.id, "cutoff").next()
            {
                draw_at(p, *v as f64, owner_color(th, rt.from.module).alpha(0.8), false);
            }
            draw_at(p, pos(doc, m, "cutoff"), accent, true);
        }
        Graph::Eq => {
            let (lo, mid, hi) =
                (value(doc, m, "low") as f64, value(doc, m, "mid") as f64, value(doc, m, "high") as f64);
            let fc = value(doc, m, "freq").max(1.0) as f64;
            let pts: Vec<Point> = (0..=48)
                .map(|i| {
                    let t = i as f64 / 48.0;
                    let f = 20.0 * 1000f64.powf(t);
                    let db = lo / (1.0 + (f / 200.0).powi(2))
                        + mid * (-(f / fc).log2().powi(2) * 0.8).exp()
                        + hi * (f / 5000.0).powi(2) / (1.0 + (f / 5000.0).powi(2));
                    Point::new(r.x0 + r.width() * t, r.center().y - db / 15.0 * r.height() / 2.0)
                })
                .collect();
            p.hline(r.x0, r.x1, r.center().y, Rgba::new(255, 255, 255, 24));
            p.polyline(&pts, 1.5, accent);
        }
        Graph::Comp => {
            let th_db = value(doc, m, "thresh") as f64;
            let ratio = value(doc, m, "ratio").max(1.0) as f64;
            let makeup = value(doc, m, "makeup") as f64;
            let pt = |x_db: f64, y_db: f64| {
                Point::new(
                    r.x0 + r.width() * (x_db + 60.0) / 60.0,
                    r.y1 - r.height() * ((y_db + 60.0) / 60.0).clamp(0.0, 1.0),
                )
            };
            p.line(pt(-60.0, -60.0), pt(0.0, 0.0), 1.0, Rgba::new(255, 255, 255, 24));
            let pts = vec![
                pt(-60.0, -60.0 + makeup),
                pt(th_db, th_db + makeup),
                pt(0.0, th_db + (0.0 - th_db) / ratio + makeup),
            ];
            p.polyline(&pts, 1.5, accent);
        }
    }
    for (_, _, at) in handles(doc, m, gc) {
        p.circle(at, 3.5, c.text_max);
        p.circle_stroke(at, 3.5, 1.0, Rgba::hex(0x101010));
    }
}

/// Whether module `module`'s face has a control for `key` that is a knob.
pub fn is_knob(controls: &[Control], key: &str) -> bool {
    controls.iter().any(|c| c.ctl == Ctl::Knob && c.key == key)
}

/// For tests and screenshots: which kinds get which rows (as words).
pub fn describe(kind: &str) -> Vec<String> {
    rows(kind)
        .iter()
        .map(|r| match r {
            Row::Knobs(k) => format!("knobs {}", k.join(" ")),
            Row::Seg(k, g) => format!("toggle {k} {g:?}"),
            Row::Drops(k) => format!("dropdowns {}", k.join(" ")),
            Row::Graph(g) => format!("display {g:?}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_patch_fx_and_note_module_gets_a_face() {
        use sat_modules::{fx, instrument, notefx};
        let kinds = instrument::MODULES.iter().chain(fx::MODULES.iter()).chain(notefx::MODULES.iter());
        for (k, _) in kinds.filter(|(k, _)| *k != fx::PLUGIN) {
            if sat_modules::params_of(k).is_empty() {
                continue;
            }
            assert!(has_face(k), "{k}");
            // every parameter has a control
            let c = layout(k, 0.0, 156.0, 0.0);
            for s in sat_modules::params_of(k) {
                assert!(c.iter().any(|c| c.key == s.key), "{k}.{}", s.key);
            }
            assert!(c.iter().all(|c| c.rect.y1 <= height(k) + 0.5), "{k} fits its height");
        }
        assert_eq!(describe("adsr"), ["display Adsr", "knobs a d s r"]);
        assert_eq!(describe("filter")[..2], ["toggle mode Filter".to_string(), "display Filter".to_string()]);
        assert!(describe("vco")[0].contains("Wave"));
        assert!(!has_face(sat_modules::EUCLID));
    }
}
