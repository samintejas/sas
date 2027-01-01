//! Live signals in the patch: small scopes under the selected module, one
//! for each of its ports with a cable, one over the cable under the pointer,
//! and the scopes pinned to the panel. An output is shown wherever it is
//! looked at, so an input shows the output cabled into it.
//!
//! A control signal is drawn over a length of the song, always in the same
//! place: what comes round with the song stands still while a line passes
//! over it. Or each new note starts the picture over. Sound shows as its
//! spectrum, its level or a standing wave, and the pitch, gate and velocity
//! of notes as the clip has them, with where it is playing. In an instrument every note has signals of its own:
//! the newest note's show. [`Look`] says which of these, and a frozen scope
//! stays as it is.

use sat_doc::*;
use sat_dsp::sync::SongAt;
use sat_engine::Probe;
use sat_modules::signals::{Look, SPANS, STARTS, VIEWS};
use sat_modules::wires::{self, Sig};
use sat_modules::{PortKind, instrument as ins, signals};
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::patch::{self, Card, LiveMods, PatchView};
use crate::quick::QuickLayout;
use crate::visual::{self, Seen};

/// Height of a scope in the patch, its title included.
pub const TILE_H: f64 = 64.0;
/// Height of its title.
const HEAD_H: f64 = 17.0;
/// The least and most a module's scopes take across.
const TILES_W: (f64, f64) = (280.0, 380.0);
/// Size of the scope over a cable.
const HOVER: (f64, f64) = (240.0, 92.0);
/// Columns left empty ahead of where a picture is being drawn.
const GAP: usize = 6;
/// Seconds of sound a level is taken over.
const LEVEL: f64 = 0.02;
/// Most scopes under a module, a side (more than any module has).
const SIDE: usize = 6;

/// What a click changes about a scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// What it shows of a sound.
    View,
    /// How much of the song it shows.
    Span,
    /// Where its picture starts.
    Start,
    /// Stops the picture, or lets it go on.
    Freeze,
}

/// The settings of a scope or of a few.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bar {
    /// All of it, on screen.
    pub rect: Rect,
    /// Each setting's place.
    pub parts: Vec<(Part, Rect)>,
}

impl Bar {
    /// The settings scopes of `kinds` have when they look like `look`, from
    /// the right end of `rect` as far as there is room.
    pub fn new(kinds: &[PortKind], look: Look, rect: Rect) -> Option<Bar> {
        let (sound, control) = (kinds.contains(&PortKind::Audio), kinds.contains(&PortKind::Mod));
        let timed = control || (sound && look.view == 1);
        let list = [(Part::Freeze, sound || control), (Part::Start, timed), (Part::Span, timed), (Part::View, sound)];
        let mut x = rect.x1;
        let mut parts = Vec::new();
        for (part, _) in list.into_iter().filter(|(_, has)| *has) {
            let w = if part == Part::Freeze { 20.0 } else { part.says(look).len() as f64 * 5.8 + 12.0 };
            if x - w < rect.x0 {
                break;
            }
            parts.push((part, Rect::new(x - w, rect.y0, x, rect.y1)));
            x -= w;
        }
        (!parts.is_empty()).then_some(Bar { rect, parts })
    }

    /// The setting at `pt`.
    pub fn hit(&self, pt: Point) -> Option<Part> {
        self.parts.iter().find(|(_, r)| r.contains(pt)).map(|(part, _)| *part)
    }

    /// Draws it.
    pub fn draw(&self, p: &mut Painter<'_>, th: &Theme, look: Look, frozen: bool, pointer: Point) {
        let c = &th.c;
        for (part, r) in &self.parts {
            let over = r.contains(pointer);
            let ink = if over { c.text_max } else { c.text_secondary };
            if *part == Part::Freeze {
                let ink = if frozen { c.accent_primary } else { ink };
                icons::draw(p, Icon::Pause, Rect::from_center_size(r.center(), (10.0, 10.0)), ink);
            } else {
                p.text(r.center().x, r.center().y, part.says(look), &TextStyle::mono(9.5, ink), Align::Center);
            }
        }
    }
}

impl Part {
    /// What it is set to.
    fn says(self, look: Look) -> &'static str {
        match self {
            Part::View => VIEWS[look.view as usize],
            Part::Span => SPANS[look.span as usize],
            Part::Start => STARTS[look.per_note as usize],
            Part::Freeze => "",
        }
    }

    /// Its choices, and which one is set (none: a click turns it over).
    pub fn choices(self, look: Look) -> Option<(&'static [&'static str], usize)> {
        match self {
            Part::View => Some((&VIEWS, look.view as usize)),
            Part::Span => Some((&SPANS, look.span as usize)),
            Part::Start | Part::Freeze => None,
        }
    }

    /// `look` with choice `i` of this (or turned over).
    pub fn set(self, mut look: Look, i: u8) -> Look {
        match self {
            Part::View => look.view = i.min(VIEWS.len() as u8 - 1),
            Part::Span => look.span = i.min(SPANS.len() as u8 - 1),
            Part::Start => look.per_note = !look.per_note,
            Part::Freeze => {}
        }
        look
    }
}

/// A scope under the selected module.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    /// The output it shows.
    pub port: PortRef,
    /// The module's own port, which that output feeds or is.
    pub key: &'static str,
    /// It is an input.
    pub input: bool,
    /// All of it, on screen.
    pub rect: Rect,
    /// The button that pins it to the panel.
    pub pin: Rect,
}

/// The scope over the cable under the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct Hover {
    /// The output it shows.
    pub port: PortRef,
    /// The cable, lit up (none for the sound running on into the effects).
    pub cable: Option<CableId>,
    /// All of it, on screen.
    pub rect: Rect,
}

/// The engine's keys for the signals on screen, which it is to keep
/// pictures of: the patch's scopes and the panel's.
pub fn looked_at(doc: &Document, patch: Option<&patch::PatchLayout>, panel: Option<&QuickLayout>) -> Vec<u64> {
    let tiles = patch.into_iter().flat_map(|l| l.tiles.iter().map(|t| &t.port));
    let hover = patch.and_then(|l| l.hover.as_ref()).map(|h| &h.port);
    let pinned = panel.into_iter().flat_map(|l| {
        let open = l.cards.iter().filter(|c| c.body.height() > 0.0 && c.rect.x1 > l.body.x0 && c.rect.x0 < l.body.x1);
        open.filter_map(|c| doc.modules.get(&c.id?)?.watch.as_ref())
    });
    let mut keys: Vec<u64> = hover
        .into_iter()
        .chain(tiles)
        .chain(pinned)
        // what notes make is drawn from the clip
        .filter(|p| notes_from(doc, p).is_none())
        .map(signals::port_key)
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

fn overlap(a: Rect, b: Rect) -> f64 {
    let r = a.intersect(b);
    r.width().max(0.0) * r.height().max(0.0)
}

/// The scopes of the module selected in `view`: inputs on the left, outputs
/// on the right, under its card (over it where more is free there).
/// `on_screen` turns the cards' space into the screen's. Their settings
/// stand along the foot.
pub fn tiles(
    doc: &Document,
    view: &PatchView,
    cards: &[Card],
    canvas: Rect,
    on_screen: impl Fn(Rect) -> Rect,
) -> (Vec<Tile>, Option<Bar>) {
    let Some(m) = view.selected.filter(|_| view.picked.len() < 2).and_then(|m| doc.modules.get(&m)) else {
        return Default::default();
    };
    let Some(card) = cards.iter().find(|c| c.module == m.id && c.group.is_none()) else { return Default::default() };
    let ports = sat_modules::ports_shown(m);
    let ins: Vec<_> = ports
        .iter()
        .filter(|p| p.input)
        .filter_map(|p| Some((signals::into(doc, m.id, p.key)?, p.key)))
        .take(SIDE)
        .collect();
    let outs: Vec<_> = ports
        .iter()
        .filter(|p| !p.input)
        .map(|p| (PortRef::new(m.id, p.key), p.key))
        .filter(|(p, _)| signals::used(doc, p))
        .take(SIDE)
        .collect();
    let rows = ins.len().max(outs.len());
    if rows == 0 {
        return Default::default();
    }
    let on = on_screen(card.rect);
    let w = on.width().clamp(TILES_W.0, TILES_W.1).min(canvas.width());
    let kinds: Vec<PortKind> = ins
        .iter()
        .chain(&outs)
        .filter(|(p, _)| notes_from(doc, p).is_none())
        .map(|(p, _)| patch::port_kind(doc, p.module, &p.port))
        .collect();
    let foot = if kinds.is_empty() { 0.0 } else { HEAD_H };
    let tiles_h = rows as f64 * TILE_H;
    let h = tiles_h + foot;
    let x = (on.center().x - w / 2.0).clamp(canvas.x0, (canvas.x1 - w).max(canvas.x0));
    let at = |y: f64| {
        let y = y.clamp(canvas.y0, (canvas.y1 - h).max(canvas.y0));
        Rect::new(x, y, x + w, y + h)
    };
    // where it hides the least of the cards, its own above all
    let hides = |r: Rect| {
        let cards = cards.iter().map(|c| overlap(on_screen(c.rect), r)).sum::<f64>();
        cards + 4.0 * overlap(on, r)
    };
    let (under, over) = (at(on.y1 + 6.0), at(on.y0 - 6.0 - h));
    let all = if hides(over) + 1.0 < hides(under) { over } else { under };
    // a side alone takes the whole width
    let mid = if ins.is_empty() {
        all.x0
    } else if outs.is_empty() {
        all.x1
    } else {
        (all.x0 + w / 2.0).round()
    };
    let side = |list: Vec<(PortRef, &'static str)>, input: bool, x0: f64, x1: f64| {
        // the side with fewer is as high as the other
        let h = tiles_h / list.len().max(1) as f64;
        list.into_iter().enumerate().map(move |(i, (port, key))| {
            let y = all.y0 + i as f64 * h;
            let rect = Rect::new(x0, y, x1, y + h);
            Tile { port, key, input, rect, pin: Rect::new(x1 - 19.0, y, x1, y + HEAD_H) }
        })
    };
    let bar = Bar::new(&kinds, view.look, Rect::new(all.x0, all.y1 - foot, all.x1, all.y1));
    (side(ins, true, all.x0, mid).chain(side(outs, false, mid, all.x1)).collect(), bar)
}

/// The scope over a cable carrying `port`, beside the pointer.
pub fn hover(port: PortRef, cable: Option<CableId>, pointer: Point, canvas: Rect) -> Hover {
    let (w, h) = HOVER;
    let x = (pointer.x + 14.0).min(canvas.x1 - w).max(canvas.x0);
    let y = if pointer.y + 16.0 + h > canvas.y1 { pointer.y - 12.0 - h } else { pointer.y + 16.0 };
    Hover { port, cable, rect: Rect::new(x, y, x + w, y + h) }
}

/// Draws the scopes under a module, and their settings.
#[allow(clippy::too_many_arguments)]
pub fn draw_tiles(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    (tiles, bar): (&[Tile], Option<&Bar>),
    look: Look,
    clip: Option<ClipId>,
    live: &LiveMods,
    pointer: Point,
) {
    let c = &th.c;
    for t in tiles {
        frame(p, th, doc, &t.port, t.key, look, clip, live, t.rect, t.pin.x0);
        let on = signals::pinned(doc, &t.port).is_some();
        let ink = match (on, t.pin.contains(pointer)) {
            (true, _) => c.accent_primary,
            (false, true) => c.text_max,
            _ => c.text_secondary,
        };
        icons::draw(p, Icon::Pin, Rect::from_center_size(t.pin.center(), (11.0, 11.0)), ink);
    }
    if let (Some(a), Some(b)) = (tiles.first(), tiles.iter().max_by(|a, b| a.rect.x1.total_cmp(&b.rect.x1))) {
        let mut foot = tiles.iter().map(|t| t.rect.y1).fold(a.rect.y1, f64::max);
        if let Some(bar) = bar {
            p.rect(bar.rect, c.bg_surface);
            bar.draw(p, th, look, tiles.iter().any(|t| live.is_frozen(&t.port)), pointer);
            foot = bar.rect.y1;
        }
        p.rrect_stroke(Rect::new(a.rect.x0, a.rect.y0, b.rect.x1, foot).inset(0.5), 0.0, 1.0, c.border_strong);
    }
}

/// Draws the scope over a cable.
pub fn draw_hover(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    h: &Hover,
    look: Look,
    clip: Option<ClipId>,
    live: &LiveMods,
) {
    frame(p, th, doc, &h.port, &patch::source_name(doc, &h.port), look, clip, live, h.rect, h.rect.x1 - 6.0);
    p.rrect_stroke(h.rect.inset(0.5), 0.0, 1.0, th.c.border_strong);
}

/// A scope with its title: `name`, and the value now up to `right`.
#[allow(clippy::too_many_arguments)]
fn frame(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    port: &PortRef,
    name: &str,
    look: Look,
    clip: Option<ClipId>,
    live: &LiveMods,
    r: Rect,
    right: f64,
) {
    let c = &th.c;
    p.rect(r, c.bg_surface);
    let cy = r.y0 + HEAD_H / 2.0 + 1.0;
    p.circle(Point::new(r.x0 + 9.0, cy), 3.0, patch::port_color(th, patch::port_kind(doc, port.module, &port.port)));
    let value = reading(doc, port, live);
    let vw = p.text(right, cy, &value, &TextStyle::mono(9.5, c.text_strong), Align::Right);
    p.text_fit(r.x0 + 16.0, cy, name, &TextStyle::mono(9.5, c.text_secondary), right - vw - r.x0 - 20.0);
    draw(p, th, doc, port, look, clip, live, Rect::new(r.x0, r.y0 + HEAD_H, r.x1, r.y1));
    p.vline(r.x1 - 1.0, r.y0, r.y1, c.border_subtle);
    p.hline(r.x0, r.x1, r.y1 - 1.0, c.border_subtle);
}

/// What `port` is at now, in a few letters that change slowly enough to
/// read.
pub fn reading(doc: &Document, port: &PortRef, live: &LiveMods) -> String {
    let Some(s) = live.signal(port) else { return String::new() };
    let seen = seen(port, s, live);
    match patch::port_kind(doc, port.module, &port.port) {
        PortKind::Audio => seen.say(|| {
            // NaN never wins a comparison
            let peak = s.last(8192).iter().fold(0.0f32, |a, v| a.max(v.abs()));
            if peak < 1e-5 { String::new() } else { format!("{} dB", (20.0 * peak.log10()).round() as i32) }
        }),
        PortKind::Mod => seen.say(|| match s.now() {
            Some(v) if port.port == "pitch" => {
                sat_modules::euclid::note_name(v.round().clamp(0.0, 127.0) as u8).to_string()
            }
            Some(v) => format!("{v:.2}"),
            None => String::new(),
        }),
    }
}

fn seen<'a>(port: &PortRef, s: &Probe, live: &'a LiveMods) -> Seen<'a> {
    Seen { mem: &live.memory, key: signals::port_key(port), at: s.written(), rate: live.heard_rate() }
}

/// Draws the signal of `port` in `r` as `look` says: `clip` is the one
/// selected, whose notes show while no other plays.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    port: &PortRef,
    look: Look,
    clip: Option<ClipId>,
    live: &LiveMods,
    r: Rect,
) {
    let kind = patch::port_kind(doc, port.module, &port.port);
    let col = patch::port_color(th, kind);
    p.rect(r, th.c.bg_well);
    if let Some(row) = notes_from(doc, port) {
        return p.clip(r, |p| roll(p, th, doc, &row, clip, live, col, r));
    }
    p.clip(r, |p| match (kind, live.signal(port)) {
        (_, None) => quiet(p, th, "", r),
        (PortKind::Audio, Some(s)) => sound(p, th, s, seen(port, s, live), look, col, r),
        (PortKind::Mod, Some(s)) => {
            let both = doc.modules.get(&port.module).is_some_and(|m| ins::bipolar_out(&m.kind, &port.port));
            control(p, th, s, both, port.port == "pitch", look, col, r);
        }
    });
}

/// A flat line, and why.
fn quiet(p: &mut Painter<'_>, th: &Theme, why: &str, r: Rect) {
    p.hline(r.x0, r.x1, r.center().y.round(), th.c.border_default);
    if !why.is_empty() {
        let st = TextStyle::mono(9.5, th.c.text_disabled);
        p.text(r.center().x, r.center().y - 8.0, why, &st, Align::Center);
    }
}

const NO_NOTE: &str = "no note sounding";

/// Draws a sound: its spectrum, its level over time or its wave.
fn sound(p: &mut Painter<'_>, th: &Theme, s: &Probe, seen: Seen<'_>, look: Look, col: Rgba, r: Rect) {
    if look.view == 1 {
        return level(p, th, s, seen.rate, look, col, r);
    }
    let mut x = s.last(8192);
    if x.iter().all(|v| v.is_nan()) {
        return quiet(p, th, NO_NOTE, r);
    }
    x.iter_mut().filter(|v| v.is_nan()).for_each(|v| *v = 0.0);
    if look.view == 0 {
        return visual::spectrum(p, th, seen, Some(&x), col, r.height() > 90.0, r);
    }
    p.hline(r.x0, r.x1, r.center().y.round(), th.c.border_default);
    visual::wave(p, seen, &x, col, r);
}

/// Each column's samples, and the one being drawn.
type Columns = (Vec<Option<(i64, i64)>>, Option<usize>);

/// The stretch of samples each of `cols` columns shows, and the column being
/// drawn now.
///
/// In the song, a column shows the newest pass of the song over its part of
/// the span, so each stays as it is until the song comes round to it. Per
/// note, it shows the newest note that has got that far.
fn columns(at: u64, song: SongAt, notes: &[u64], look: Look, cols: usize) -> Columns {
    if at == 0 {
        return (vec![None; cols], None);
    }
    let at = at as i64;
    let len = look.length();
    let per = song.beats(len) / song.inc / cols as f64;
    let stretch = |from: f64, i: usize| {
        let a = (from + i as f64 * per).round() as i64;
        (a, ((from + (i + 1) as f64 * per).round() as i64).max(a + 1))
    };
    if look.per_note && !notes.is_empty() {
        let out = (0..cols).map(|i| {
            let mut end = at;
            notes.iter().find_map(|n| {
                let (a, b) = stretch(*n as f64, i);
                let there = (a < end).then_some((a, b.min(end)));
                end = *n as i64;
                there
            })
        });
        let head = ((at - notes[0] as i64) as f64 / per) as usize;
        return (out.collect(), (head < cols).then_some(head));
    }
    let phase = song.cycle(len, 0).1 as f64;
    let start = at as f64 - phase * per * cols as f64;
    let head = ((phase * cols as f64) as usize).min(cols - 1);
    let out = (0..cols).map(|i| match i {
        _ if i <= head => Some(stretch(start, i)),
        _ if i <= head + GAP => None,
        _ => Some(stretch(start - per * cols as f64, i)),
    });
    (out.collect(), Some(head))
}

/// The lines behind a picture of a stretch of the song: its quarters, and
/// where it is being drawn.
fn rule(p: &mut Painter<'_>, th: &Theme, head: Option<usize>, r: Rect) {
    for i in 1..4 {
        p.vline((r.x0 + r.width() * i as f64 / 4.0).round(), r.y0, r.y1, th.c.border_subtle);
    }
    if let Some(x) = head {
        p.vline((r.x0 + x as f64).round() + 1.0, r.y0, r.y1, th.c.text_disabled);
    }
}

fn level(p: &mut Painter<'_>, th: &Theme, s: &Probe, rate: f64, look: Look, col: Rgba, r: Rect) {
    const LOW: f32 = -60.0;
    let (at, song) = s.song();
    let (cols, head) = columns(at, song, &s.notes(), look, r.width().max(1.0) as usize);
    // long enough to hold a low note's whole cycle
    let least = (LEVEL * rate) as i64;
    let v: Vec<f32> = cols
        .into_iter()
        .map(|c| {
            let Some((a, b)) = c else { return f32::NAN };
            let (lo, hi) = s.range(a.min(b - least), b);
            20.0 * lo.abs().max(hi.abs()).max(1e-6).log10() * if lo.is_nan() { f32::NAN } else { 1.0 }
        })
        .collect();
    if v.iter().all(|v| v.is_nan()) {
        return quiet(p, th, NO_NOTE, r);
    }
    rule(p, th, head, r);
    let y = |db: f32| r.y0 + 3.0 + (r.height() - 3.0) * ((db - 6.0) / (LOW - 6.0)).clamp(0.0, 1.0) as f64;
    let numbers = r.height() > 90.0;
    let marks: &[f32] = if numbers { &[0.0, -12.0, -24.0, -36.0, -48.0] } else { &[0.0, -24.0] };
    for db in marks {
        p.hline(r.x0, r.x1, y(*db).round(), th.c.border_subtle);
        if numbers {
            p.text(r.x0 + 4.0, y(*db) - 6.0, &format!("{db}"), &TextStyle::mono(9.5, th.c.text_secondary), Align::Left);
        }
    }
    for part in runs(&v, |v| v.is_nan()) {
        let pts: Vec<Point> = part.map(|i| Point::new(r.x0 + i as f64, y(v[i]))).collect();
        visual::area(p, &pts, r, col.alpha(0.16));
        p.polyline(&pts, 1.3, col);
    }
}

/// The stretches of `v` without `gap`s in them.
fn runs<T>(v: &[T], gap: impl Fn(&T) -> bool) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for i in (0..v.len()).filter(|i| !gap(&v[*i])) {
        match out.last_mut() {
            Some(r) if r.end == i => r.end += 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// The range a control signal is drawn over: its own (0 to 1, or -1 to 1)
/// unless it leaves it.
fn range(lo: f32, hi: f32, both: bool, pitch: bool) -> (f32, f32) {
    let (a, b) = if both { (-1.0, 1.0) } else { (0.0, 1.0) };
    if !pitch && lo >= a - 0.01 && hi <= b + 0.01 {
        return (a, b);
    }
    let least = if pitch { 12.0 } else { 0.1 };
    let (mid, half) = ((lo + hi) / 2.0, ((hi - lo) / 2.0 * 1.1).max(least / 2.0));
    (mid - half, mid + half)
}

#[allow(clippy::too_many_arguments)]
fn control(p: &mut Painter<'_>, th: &Theme, s: &Probe, both: bool, pitch: bool, look: Look, col: Rgba, r: Rect) {
    let (at, song) = s.song();
    let (cols, head) = columns(at, song, &s.notes(), look, r.width().max(1.0) as usize);
    let pts: Vec<(f32, f32)> =
        cols.into_iter().map(|c| c.map_or((f32::NAN, f32::NAN), |(a, b)| s.range(a, b))).collect();
    let (lo, hi) = pts.iter().fold((f32::NAN, f32::NAN), |(a, b), (lo, hi)| (a.min(*lo), b.max(*hi)));
    if lo.is_nan() {
        return quiet(p, th, NO_NOTE, r);
    }
    rule(p, th, head, r);
    let (a, b) = range(lo, hi, both, pitch);
    let y = |v: f32| r.y1 - 3.0 - (r.height() - 6.0) * ((v - a) / (b - a)).clamp(0.0, 1.0) as f64;
    if a <= 0.0 {
        p.hline(r.x0, r.x1, y(0.0).round(), th.c.border_default);
    }
    // each stretch of the signal, down its tops and back along its feet
    for part in runs(&pts, |v| v.0.is_nan()) {
        let mut line = Vec::with_capacity(2 * part.len());
        let mut from = pts[part.start].0;
        for i in part {
            let (lo, hi) = pts[i];
            // the nearer end first, so that a smooth signal is one line
            let up = (from - lo).abs() <= (from - hi).abs();
            let (first, last) = if up { (lo, hi) } else { (hi, lo) };
            let x = r.x0 + i as f64;
            line.push(Point::new(x, y(first)));
            line.push(Point::new(x + 0.5, y(last)));
            from = last;
        }
        p.polyline(&line, 1.3, col);
    }
}

/// What of which notes an output carries.
struct Row {
    module: ModuleId,
    ring: Option<usize>,
    sig: Sig,
    /// The pitches it lets through.
    keys: (u8, u8),
}

/// The notes `port` carries a signal of, if they are known ahead: a note
/// module's, straight or through note splits, that no clock steps and no
/// signal moves.
fn notes_from(doc: &Document, port: &PortRef) -> Option<Row> {
    let (mut port, mut keys) = (port.clone(), (0, 127));
    // splits can follow each other; a loop of them ends here
    for _ in 0..8 {
        let m = doc.modules.get(&port.module)?;
        if m.kind != ins::NOTE_SPLIT {
            let sig = Sig::of(&port.port).filter(|_| sat_modules::gives_notes(&m.kind))?;
            let set = m.clip.is_none_or(|c| sat_modules::live::knobs(doc, c, m.id).is_empty());
            let row = Row { module: m.id, ring: wires::ring_of(&port.port), sig, keys };
            return (set && sat_modules::clocked::clocked_by(doc, m.id).is_none()).then_some(row);
        }
        let (lo, hi) = ins::split_range(m, &port.port)?;
        keys = (lo.max(keys.0), hi.min(keys.1));
        port = signals::into(doc, m.id, "gate")?;
    }
    None
}

/// Draws the pitch of the clip's notes as lines over its length, a gate as
/// blocks as high as the notes are strong, and velocities as steps.
#[allow(clippy::too_many_arguments)]
fn roll(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    row: &Row,
    clip: Option<ClipId>,
    live: &LiveMods,
    col: Rgba,
    r: Rect,
) {
    let (m, keys) = (row.module, row.keys);
    let track = doc.modules.get(&m).and_then(|m| doc.zones.get(&m.zone)).map(|z| z.track);
    // (a module of another clip than the one that plays shows its own)
    let own = doc.modules.get(&m).and_then(|m| m.clip);
    let playing = track.and_then(|t| live.playing.get(&t)).copied().filter(|p| own.is_none_or(|c| c == p.0));
    let shown = match playing {
        Some((c, ..)) => Some(c),
        None => patch::preview_clip(doc, m, clip),
    };
    let Some(clip) = shown.and_then(|c| doc.clips.get(&c)) else { return quiet(p, th, "no notes", r) };
    let mut notes = sat_modules::ring_notes_at(doc, m, row.ring, clip.id, playing.map_or(0, |p| p.2));
    notes.retain(|n| (keys.0..=keys.1).contains(&n.pitch));
    if notes.is_empty() {
        return quiet(p, th, "no notes", r);
    }
    let (lo, hi) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
    let span = (hi - lo).max(4) as f64;
    let x = |t: i64| r.x0 + 3.0 + t as f64 / clip.length.0.max(1) as f64 * (r.width() - 6.0);
    let now = playing.map(|(_, t, _)| t.0);
    let foot = r.y1 - 4.0;
    for (i, n) in notes.iter().enumerate() {
        let (a, b) = (n.start.0, n.start.0 + n.len.0);
        let on = now.is_some_and(|t| (a..b).contains(&t));
        let ink = if on { th.c.text_max } else { col };
        let high = foot - n.velocity.clamp(0.0, 1.0) as f64 * (r.height() - 9.0);
        let wide = |y0: f64, y1: f64, b: i64| Rect::new(x(a), y0, x(b).max(x(a) + 2.0) - 0.5, y1);
        match row.sig {
            Sig::Pitch => {
                let y = r.y1 - 5.0 - (n.pitch - lo) as f64 / span * (r.height() - 10.0);
                p.rect(wide(y - 1.0, y + 1.0, b), ink);
            }
            Sig::Gate => {
                p.rect(wide(high, foot, b), ink.alpha(0.25));
                p.rect(wide(high - 1.0, high + 1.0, b), ink);
            }
            // (it stays until the next)
            Sig::Vel => {
                let next = notes[i..].iter().map(|m| m.start.0).find(|s| *s > a).unwrap_or(clip.length.0);
                p.rect(wide(high - 1.0, high + 1.0, next.max(a)), ink);
            }
        }
    }
    if row.sig == Sig::Gate {
        p.hline(r.x0 + 3.0, r.x1 - 3.0, foot, th.c.border_default);
    }
    if let Some(t) = now {
        p.vline(x(t).round(), r.y0, r.y1, th.c.accent_primary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_signal_keeps_its_own_range_until_it_leaves_it() {
        assert_eq!(range(0.2, 0.4, false, false), (0.0, 1.0));
        assert_eq!(range(-0.2, 0.4, true, false), (-1.0, 1.0));
        let (a, b) = range(-0.5, 3.0, false, false);
        assert!(a < -0.5 && b > 3.0);
        // a held pitch sits in the middle of an octave
        assert_eq!(range(60.0, 60.0, true, true), (54.0, 66.0));
    }

    /// 120 bpm at 48 kHz: a bar is 96,000 samples.
    fn song(at: u64) -> SongAt {
        SongAt { beat: at as f64 / 24_000.0, bar: at as f64 / 96_000.0, ..SongAt::default() }
    }

    #[test]
    fn a_column_stays_as_it_is_until_the_song_comes_round_to_it() {
        let look = Look::default();
        let at = 5 * 96_000 + 48_010;
        let (a, head) = columns(at, song(at), &[], look, 100);
        assert_eq!(head, Some(50));
        assert_eq!((a[0], a[10]), (Some((480_000, 480_960)), Some((489_600, 490_560))));
        // past the gap stands the bar before
        assert!(a[51..=50 + GAP].iter().all(|c| c.is_none()));
        assert_eq!(a[60], Some((4 * 96_000 + 57_600, 4 * 96_000 + 58_560)));
        // a while later only what the song passed is new
        let later = at + 9_600;
        let (b, head) = columns(later, song(later), &[], look, 100);
        assert_eq!(head, Some(60));
        assert_eq!((&a[..50], &a[70..]), (&b[..50], &b[70..]));
        // what comes round with the bar looks the same every bar
        let bar = at + 96_000;
        let (c, _) = columns(bar, song(bar), &[], look, 100);
        assert!(a.iter().zip(&c).all(|(a, c)| a.map(|(a, _)| a + 96_000) == c.map(|(c, _)| c)));
    }

    #[test]
    fn per_note_each_note_starts_the_picture_over() {
        let look = Look { per_note: true, ..Look::default() };
        // one note 20 columns long, then one that is at its tenth
        let (at, notes) = (109_600, [100_000, 80_800]);
        let (v, head) = columns(at, song(at), &notes, look, 100);
        assert_eq!(head, Some(10));
        assert_eq!((v[0], v[9]), (Some((100_000, 100_960)), Some((108_640, 109_600))));
        // the older one shows from there to where it was cut off
        assert_eq!((v[10], v[19]), (Some((90_400, 91_360)), Some((99_040, 100_000))));
        assert!(v[20..].iter().all(|c| c.is_none()));
        // with no notes about, the song's own time does
        assert_eq!(columns(at, song(at), &[], look, 100), columns(at, song(at), &[], Look::default(), 100));
    }

    #[test]
    fn settings_show_what_a_scope_can_use_and_give_way_when_there_is_no_room() {
        let look = Look::default();
        let parts = |kinds: &[PortKind], look, w| {
            let b = Bar::new(kinds, look, Rect::new(0.0, 0.0, w, 17.0));
            b.map(|b| b.parts.iter().rev().map(|p| p.0).collect::<Vec<_>>()).unwrap_or_default()
        };
        use Part::*;
        assert_eq!(parts(&[PortKind::Mod], look, 300.0), [Span, Start, Freeze]);
        assert_eq!(parts(&[PortKind::Audio], look, 300.0), [View, Freeze]);
        assert_eq!(parts(&[PortKind::Audio], View.set(look, 1), 300.0), [View, Span, Start, Freeze]);
        assert!(parts(&[], look, 300.0).is_empty());
        assert_eq!(parts(&[PortKind::Mod], look, 30.0), [Freeze]);
    }
}
