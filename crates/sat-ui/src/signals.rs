//! Live signals in the patch: small scopes under the selected module, one
//! for each of its ports with a cable, one over the cable under the pointer,
//! and the scopes pinned to the panel. An output is shown wherever it is
//! looked at, so an input shows the output cabled into it.
//!
//! Sound shows as a standing wave, control signals as their last few
//! seconds, and notes as the clip's notes with where it is playing. In an
//! instrument every note has signals of its own: the newest note's show.

use sat_doc::*;
use sat_engine::{PROBE_STEP, Probe};
use sat_modules::{PortKind, instrument as ins, signals};
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::patch::{self, Card, LiveMods, PatchView};
use crate::quick::QuickLayout;

/// Height of a scope in the patch, its title included.
pub const TILE_H: f64 = 56.0;
/// Height of its title.
const HEAD_H: f64 = 17.0;
/// The least and most a module's scopes take across.
const TILES_W: (f64, f64) = (240.0, 380.0);
/// Size of the scope over a cable.
const HOVER: (f64, f64) = (200.0, 72.0);
/// Seconds of a control signal shown.
const SECS: f64 = 3.0;
/// Most scopes under a module, a side (more than any module has).
const SIDE: usize = 6;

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
        // notes are drawn from the clip
        .filter(|p| patch::port_kind(doc, p.module, &p.port) != PortKind::Notes)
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
/// `on_screen` turns the cards' space into the screen's.
pub fn tiles(
    doc: &Document,
    view: &PatchView,
    cards: &[Card],
    canvas: Rect,
    on_screen: impl Fn(Rect) -> Rect,
) -> Vec<Tile> {
    let Some(m) = view.selected.filter(|_| view.picked.len() < 2).and_then(|m| doc.modules.get(&m)) else {
        return Vec::new();
    };
    let Some(card) = cards.iter().find(|c| c.module == m.id && c.group.is_none()) else { return Vec::new() };
    let ports = sat_modules::ports(&m.kind);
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
        return Vec::new();
    }
    let on = on_screen(card.rect);
    let w = on.width().clamp(TILES_W.0, TILES_W.1).min(canvas.width());
    let h = rows as f64 * TILE_H;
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
        let h = h / list.len().max(1) as f64;
        list.into_iter().enumerate().map(move |(i, (port, key))| {
            let y = all.y0 + i as f64 * h;
            let rect = Rect::new(x0, y, x1, y + h);
            Tile { port, key, input, rect, pin: Rect::new(x1 - 19.0, y, x1, y + HEAD_H) }
        })
    };
    side(ins, true, all.x0, mid).chain(side(outs, false, mid, all.x1)).collect()
}

/// The scope over a cable carrying `port`, beside the pointer.
pub fn hover(port: PortRef, cable: Option<CableId>, pointer: Point, canvas: Rect) -> Hover {
    let (w, h) = HOVER;
    let x = (pointer.x + 14.0).min(canvas.x1 - w).max(canvas.x0);
    let y = if pointer.y + 16.0 + h > canvas.y1 { pointer.y - 12.0 - h } else { pointer.y + 16.0 };
    Hover { port, cable, rect: Rect::new(x, y, x + w, y + h) }
}

/// Draws the scopes under a module.
pub fn draw_tiles(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    tiles: &[Tile],
    clip: Option<ClipId>,
    live: &LiveMods,
    pointer: Point,
) {
    let c = &th.c;
    for t in tiles {
        frame(p, th, doc, &t.port, t.key, clip, live, t.rect, t.pin.x0);
        let on = signals::pinned(doc, &t.port).is_some();
        let ink = match (on, t.pin.contains(pointer)) {
            (true, _) => c.accent_primary,
            (false, true) => c.text_max,
            _ => c.text_secondary,
        };
        icons::draw(p, Icon::Pin, Rect::from_center_size(t.pin.center(), (11.0, 11.0)), ink);
    }
    if let (Some(a), Some(b)) = (tiles.first(), tiles.iter().max_by(|a, b| a.rect.x1.total_cmp(&b.rect.x1))) {
        let foot = tiles.iter().map(|t| t.rect.y1).fold(a.rect.y1, f64::max);
        p.rrect_stroke(Rect::new(a.rect.x0, a.rect.y0, b.rect.x1, foot).inset(0.5), 0.0, 1.0, c.border_strong);
    }
}

/// Draws the scope over a cable.
pub fn draw_hover(p: &mut Painter<'_>, th: &Theme, doc: &Document, h: &Hover, clip: Option<ClipId>, live: &LiveMods) {
    frame(p, th, doc, &h.port, &patch::source_name(doc, &h.port), clip, live, h.rect, h.rect.x1 - 6.0);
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
    draw(p, th, doc, port, clip, live, Rect::new(r.x0, r.y0 + HEAD_H, r.x1, r.y1));
    p.vline(r.x1 - 1.0, r.y0, r.y1, c.border_subtle);
    p.hline(r.x0, r.x1, r.y1 - 1.0, c.border_subtle);
}

/// What `port` is at now, in a few letters.
pub fn reading(doc: &Document, port: &PortRef, live: &LiveMods) -> String {
    let Some(s) = live.signal(port) else { return String::new() };
    match patch::port_kind(doc, port.module, &port.port) {
        PortKind::Notes => String::new(),
        PortKind::Audio => {
            // NaN never wins a comparison
            let peak = s.last(4096).iter().fold(0.0f32, |a, v| a.max(v.abs()));
            if peak < 1e-5 { String::new() } else { format!("{} dB", (20.0 * peak.log10()).round() as i32) }
        }
        PortKind::Mod => match s.now() {
            Some(v) if port.port == "pitch" => {
                sat_modules::euclid::note_name(v.round().clamp(0.0, 127.0) as u8).to_string()
            }
            Some(v) => format!("{v:.2}"),
            None => String::new(),
        },
    }
}

/// Draws the signal of `port` in `r`: `clip` is the one selected, whose
/// notes show while no other plays.
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    port: &PortRef,
    clip: Option<ClipId>,
    live: &LiveMods,
    r: Rect,
) {
    let kind = patch::port_kind(doc, port.module, &port.port);
    let col = patch::port_color(th, kind);
    p.rect(r, th.c.bg_well);
    p.clip(r, |p| match (kind, live.signal(port)) {
        (PortKind::Notes, _) => roll(p, th, doc, port, clip, live, col, r),
        (_, None) => quiet(p, th, "", r),
        (PortKind::Audio, Some(s)) => wave(p, th, s, col, r),
        (PortKind::Mod, Some(s)) => {
            let both = doc.modules.get(&port.module).is_some_and(|m| ins::bipolar_out(&m.kind, &port.port));
            control(p, th, s, both, port.port == "pitch", live.heard_rate(), col, r);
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

fn wave(p: &mut Painter<'_>, th: &Theme, s: &Probe, col: Rgba, r: Rect) {
    // about four pixels' worth of samples each, up to what a scope shows
    let n = ((r.width() * 6.0) as usize).clamp(512, 2048);
    let mut x = s.last(n * 2);
    if x.iter().all(|v| v.is_nan()) {
        return quiet(p, th, NO_NOTE, r);
    }
    x.iter_mut().filter(|v| v.is_nan()).for_each(|v| *v = 0.0);
    p.hline(r.x0, r.x1, r.center().y.round(), th.c.border_default);
    // a quiet signal is drawn larger, in steps so that it stands still
    let peak = x.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    let full = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 4.0].into_iter().find(|f| peak <= *f).unwrap_or(peak);
    x.iter_mut().for_each(|v| *v /= full);
    crate::visual::wave(p, &x, n, col, r);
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
fn control(p: &mut Painter<'_>, th: &Theme, s: &Probe, both: bool, pitch: bool, rate: f64, col: Rgba, r: Rect) {
    let cols = r.width().max(1.0) as usize;
    // whole steps of the signal's own count, so what is drawn scrolls
    // without shimmering
    let per = ((SECS * rate / PROBE_STEP as f64) as usize).div_ceil(cols).max(1);
    let fresh = (s.written() / PROBE_STEP as u64) as usize % per;
    let mut v = s.spans(cols * per + fresh);
    v.truncate(v.len() - fresh);
    let pts: Vec<(f32, f32)> = v
        .rchunks(per)
        .rev()
        .map(|c| c.iter().fold((f32::NAN, f32::NAN), |(a, b), (lo, hi)| (a.min(*lo), b.max(*hi))))
        .collect();
    let (lo, hi) = pts.iter().fold((f32::NAN, f32::NAN), |(a, b), (lo, hi)| (a.min(*lo), b.max(*hi)));
    if lo.is_nan() {
        return quiet(p, th, NO_NOTE, r);
    }
    let (a, b) = range(lo, hi, both, pitch);
    let y = |v: f32| r.y1 - 3.0 - (r.height() - 6.0) * ((v - a) / (b - a)).clamp(0.0, 1.0) as f64;
    if a <= 0.0 {
        p.hline(r.x0, r.x1, y(0.0).round(), th.c.border_default);
    }
    // each stretch of the signal, down its tops and back along its feet
    let x = |i: usize| r.x1 - (pts.len() - i) as f64;
    let mut i = 0;
    while i < pts.len() {
        if pts[i].0.is_nan() {
            i += 1;
            continue;
        }
        let end = pts[i..].iter().position(|v| v.0.is_nan()).map_or(pts.len(), |n| i + n);
        let mut line = Vec::with_capacity(2 * (end - i));
        let mut from = pts[i].0;
        for (k, (lo, hi)) in pts[i..end].iter().enumerate() {
            // the nearer end first, so that a smooth signal is one line
            let up = (from - lo).abs() <= (from - hi).abs();
            let (first, last) = if up { (*lo, *hi) } else { (*hi, *lo) };
            line.push(Point::new(x(i + k), y(first)));
            line.push(Point::new(x(i + k) + 0.5, y(last)));
            from = last;
        }
        p.polyline(&line, 1.3, col);
        i = end;
    }
}

/// The module whose notes `port` hands on, and the pitches it lets through.
fn notes_from(doc: &Document, port: &PortRef) -> Option<(ModuleId, (u8, u8))> {
    let (mut port, mut keys) = (port.clone(), (0, 127));
    // splits can follow each other; a loop of them ends here
    for _ in 0..8 {
        let m = doc.modules.get(&port.module)?;
        if m.kind != ins::NOTE_SPLIT {
            let source = doc.zones.get(&m.zone).is_some_and(|z| z.kind == ZoneKind::Source);
            return source.then_some((m.id, keys));
        }
        let (lo, hi) = ins::split_range(m, &port.port)?;
        keys = (lo.max(keys.0), hi.min(keys.1));
        port = signals::into(doc, m.id, "notes")?;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn roll(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    port: &PortRef,
    clip: Option<ClipId>,
    live: &LiveMods,
    col: Rgba,
    r: Rect,
) {
    let Some((m, keys)) = notes_from(doc, port) else { return quiet(p, th, "played live", r) };
    let track = doc.modules.get(&m).and_then(|m| doc.zones.get(&m.zone)).map(|z| z.track);
    let playing = track.and_then(|t| live.playing.get(&t)).copied();
    let shown = match playing {
        Some((c, _)) => Some(c),
        None => patch::preview_clip(doc, m, clip),
    };
    let Some(clip) = shown.and_then(|c| doc.clips.get(&c)) else { return quiet(p, th, "no notes", r) };
    let mut notes = sat_modules::effective_notes(doc, m, clip.id);
    notes.retain(|n| (keys.0..=keys.1).contains(&n.pitch));
    if notes.is_empty() {
        return quiet(p, th, "no notes", r);
    }
    let (lo, hi) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
    let span = (hi - lo).max(4) as f64;
    let x = |t: i64| r.x0 + 3.0 + t as f64 / clip.length.0.max(1) as f64 * (r.width() - 6.0);
    let now = playing.map(|(_, t)| t.0);
    for n in &notes {
        let (a, b) = (n.start.0, n.start.0 + n.len.0);
        let on = now.is_some_and(|t| (a..b).contains(&t));
        let y = r.y1 - 5.0 - (n.pitch - lo) as f64 / span * (r.height() - 10.0);
        let ink = if on { th.c.text_max } else { col };
        p.rect(Rect::new(x(a), y - 1.0, x(b).max(x(a) + 2.0) - 0.5, y + 1.0), ink);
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
}
