//! Several signals in one scope, spectrum or level history: their names and
//! colours over the picture, and the picture at their tracks' faders.

use sat_doc::*;
use sat_modules::compare::{self, Input};
use sat_modules::fx;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::paint::{Align, Painter, TextStyle};
use crate::patch::LiveMods;
use crate::visual::{self, Line};

/// Height of the names over the picture.
const NAMES_H: f64 = 20.0;
/// Width of a character of them.
const CHAR_W: f64 = 6.1;
/// The least a picture's width leaves room for the switch beside them.
const SWITCH_ROOM: f64 = 280.0;

/// The names over a picture.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Names {
    /// Each input with a cable, and its name's place.
    pub inputs: Vec<(Input, Rect)>,
    /// Switches between the signals at their faders and as they come in.
    pub faders: Option<Rect>,
    /// What is left for the picture.
    pub picture: Rect,
}

impl Names {
    /// The names over module `m`'s picture in `r`, if it shows several
    /// signals.
    pub fn new(doc: &Document, m: &Module, r: Rect) -> Option<Names> {
        let inputs = if fx::compares(&m.kind) { compare::inputs(doc, m.id) } else { Vec::new() };
        if inputs.len() < 2 {
            return None;
        }
        let y1 = r.y0 + NAMES_H;
        let says = switch(m).len() as f64 * CHAR_W + 12.0;
        let faders = (r.width() > SWITCH_ROOM).then(|| Rect::new(r.x1 - says, r.y0, r.x1, y1));
        let room = faders.map_or(r.x1, |f| f.x0) - r.x0;
        let want: Vec<f64> = inputs.iter().map(|i| i.name.chars().count() as f64 * CHAR_W + 26.0).collect();
        // too long for the room, they all give way alike
        let k = (room / want.iter().sum::<f64>()).min(1.0);
        let mut x = r.x0;
        let place = |(i, w): (Input, f64)| {
            x += w * k;
            (i, Rect::new(x - w * k, r.y0, x, y1))
        };
        let inputs = inputs.into_iter().zip(want).map(place).collect();
        Some(Names { inputs, faders, picture: Rect::new(r.x0, y1, r.x1, r.y1) })
    }

    /// The input whose name is at `pt`.
    pub fn hit(&self, pt: Point) -> Option<usize> {
        self.inputs.iter().find(|(_, r)| r.contains(pt)).map(|(i, _)| i.slot)
    }
}

/// What the switch says.
fn switch(m: &Module) -> &'static str {
    if compare::at_faders(m) { "after faders" } else { "before faders" }
}

/// A colour for each of `inputs`: its track's, or one no other has.
fn colors(doc: &Document, th: &Theme, inputs: &[&Input]) -> Vec<Rgba> {
    let mut used: Vec<u8> = Vec::new();
    for i in inputs {
        let own = i.track.and_then(|t| doc.tracks.get(&t)).map_or(0, |t| t.color.0 % 8);
        // (there are as many colours as inputs)
        let free = (0..8).map(|k| (own + 3 * k) % 8).find(|c| !used.contains(c));
        used.push(free.unwrap_or(own));
    }
    used.into_iter().map(|c| th.track(c)).collect()
}

/// Draws what `m` shows in `r`: what goes through it, or all its signals
/// with their names. `off`: it is switched off.
pub fn draw(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, live: &LiveMods, off: bool, r: Rect) {
    let key = visual::key(m.id);
    let Some(names) = Names::new(doc, m, r) else {
        let (heard, rate) = live.heard(m.id);
        return visual::draw(p, th, &m.kind, heard.filter(|_| !off), rate, &live.memory, key, r);
    };
    let c = &th.c;
    let inputs: Vec<&Input> = names.inputs.iter().map(|(i, _)| i).collect();
    let cols = colors(doc, th, &inputs);
    let focus = compare::focus(m).filter(|f| inputs.iter().any(|i| i.slot == *f));
    p.rect(Rect::new(r.x0, r.y0, r.x1, names.picture.y0), c.bg_surface);
    for ((i, at), col) in names.inputs.iter().zip(&cols) {
        let front = focus == Some(i.slot);
        if front {
            p.rect(*at, col.alpha(0.16));
        }
        let cy = at.center().y;
        p.rect(Rect::new(at.x0 + 7.0, cy - 3.5, at.x0 + 14.0, cy + 3.5), *col);
        let ink = if front { c.text_max } else { c.text_secondary };
        p.text_fit(at.x0 + 19.0, cy, &i.name, &TextStyle::mono(10.0, ink), at.width() - 21.0);
    }
    if let Some(f) = names.faders {
        let st = TextStyle::mono(10.0, c.text_secondary);
        p.text(f.x1 - 6.0, f.center().y, switch(m), &st, Align::Right);
    }
    p.hline(r.x0, r.x1, names.picture.y0 - 1.0, c.border_subtle);
    // the lines there is a sound of yet
    let gain = |t: TrackId| live.faders.get(&t).copied().unwrap_or(1.0);
    let lines: Vec<(&Input, Line<'_>)> = (inputs.iter().zip(&cols))
        .filter_map(|(i, col)| {
            let heard = live.watches.get(&(m.id, i.slot)).filter(|_| !off)?;
            let gain = match i.track.filter(|_| compare::at_faders(m)) {
                Some(t) => compare::faders(doc, t).into_iter().map(gain).product(),
                None => 1.0,
            };
            Some((*i, Line { heard, gain, col: *col, front: focus == Some(i.slot) }))
        })
        .collect();
    if lines.is_empty() {
        return visual::draw(p, th, &m.kind, None, live.heard_rate(), &live.memory, key, names.picture);
    }
    // other signals, or the same at other levels, are another picture
    let from = lines.iter().fold(key, |k, (i, _)| k.rotate_left(7) ^ sat_modules::signals::port_key(&i.from));
    let from = from ^ compare::at_faders(m) as u64;
    let of: Vec<Line<'_>> = lines.iter().map(|(_, l)| *l).collect();
    let bar = if live.bar > 0.0 { live.bar } else { 2.0 };
    let (rate, pic) = (live.heard_rate(), names.picture);
    if let Some((a, b, hz)) = visual::compare(p, th, &m.kind, &of, rate, 4.0 * bar, &live.memory, from, pic) {
        // where it is worst, and with whom
        let hz_says = if hz < 1000.0 { format!("{hz:.0} Hz") } else { format!("{:.1} kHz", hz / 1000.0) };
        let other = |i: usize| (focus != Some(lines[i].0.slot)).then_some(lines[i].0.name.as_str());
        let who: Vec<&str> = [a, b].into_iter().filter_map(other).collect();
        let says = if lines.len() > 2 { format!("{} {hz_says}", who.join(" + ")) } else { hz_says };
        let st = TextStyle::mono(10.5, c.accent_danger);
        let half = p.fonts.measure(&says, &st) as f64 / 2.0 + 4.0;
        let x = visual::hz_x(pic, hz).clamp(pic.x0 + half, (pic.x1 - half).max(pic.x0 + half));
        let y = pic.y0 + 24.0;
        p.rect(Rect::new(x - half, y - 7.0, x + half, y + 7.0), c.bg_well.alpha(0.8));
        p.text(x, y, &says, &st, Align::Center);
    }
}
