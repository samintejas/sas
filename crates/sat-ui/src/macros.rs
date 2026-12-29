//! The left sidebar's inspector: the modulation of the knob (or modulation
//! source) in focus in the patch, and how the selected clip launches.

use sat_doc::*;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::paint::{Align, Painter, TextStyle};
use crate::panel::TABS_H;

/// What is under a point on the inspector.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MacroHit {
    /// A section's heading: fold or unfold it (a [`Fold`] bit).
    Fold(u8),
    /// The modulation section.
    Mod(crate::mod_inspector::ModHit),
    /// The clip's launch section.
    Launch(crate::launch_inspector::LaunchHit),
    /// Nothing.
    Nothing,
}

/// The inspector's sections that fold, as bits of a mask.
pub struct Fold;

impl Fold {
    /// The clip's launch settings.
    pub const LAUNCH: u8 = 16;
}

/// Height of a folded section: just its heading.
pub const FOLDED_H: f64 = 44.0;

/// The inspector's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroLayout {
    /// The scrolling area.
    pub body: Rect,
    /// How far it can scroll.
    pub max_scroll: f64,
    /// The modulation section, while a patch knob or modulation source is
    /// in focus.
    pub mods: Option<crate::mod_inspector::ModSection>,
    /// The selected clip's launch settings.
    pub launch: Option<crate::launch_inspector::LaunchSection>,
}

impl MacroLayout {
    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> MacroHit {
        if !self.body.contains(pt) {
            return MacroHit::Nothing;
        }
        if let Some(h) = self.mods.as_ref().and_then(|m| m.hit(pt)) {
            return MacroHit::Mod(h);
        }
        if let Some(s) = &self.launch {
            if pt.y < s.rect.y0 + FOLDED_H && s.rect.contains(pt) {
                return MacroHit::Fold(Fold::LAUNCH);
            }
            if let Some(h) = s.hit(pt) {
                return MacroHit::Launch(h);
            }
        }
        MacroHit::Nothing
    }
}

/// Lays out the inspector in the sidebar `r`, scrolled down by `scroll`:
/// the modulation section for `focus`, then the launch settings of `clip`.
/// Sections whose bit is set in `folds` show only their heading.
pub fn layout(
    doc: &Document,
    focus: Option<crate::mod_inspector::Focus>,
    clip: Option<ClipId>,
    r: Rect,
    scroll: f64,
    folds: u8,
) -> MacroLayout {
    const GAP: f64 = 10.0;
    let top = r.y0 + TABS_H;
    let body = Rect::new(r.x0, top, r.x1, r.y1.max(top));
    let (x0, x1) = (body.x0 + GAP, body.x1 - GAP);
    let clip = clip.filter(|c| doc.clips.contains_key(c));
    let folded = folds & Fold::LAUNCH != 0;
    let mods_h = focus.map_or(0.0, |f| crate::mod_inspector::height(doc, f) + GAP);
    let launch_h = clip.map_or(0.0, |c| crate::launch_inspector::height(doc, c, folded) + GAP);
    let max_scroll = (GAP + mods_h + launch_h - body.height()).max(0.0);
    let y = body.y0 + GAP - scroll.clamp(0.0, max_scroll);
    let mods = focus.map(|f| crate::mod_inspector::layout(doc, f, x0, x1, y));
    let launch = clip.map(|c| crate::launch_inspector::layout(doc, c, folded, x0, x1, y + mods_h));
    MacroLayout { body, max_scroll, mods, launch }
}

/// The colour of a grid kind's macros.
pub fn kind_color(kind: ZoneKind) -> Rgba {
    match kind {
        ZoneKind::Source => Rgba::hex(0xf0b14a),
        ZoneKind::Instrument => Rgba::hex(0x3b8bd2),
        ZoneKind::Fx => Rgba::hex(0x4fbf86),
    }
}

/// Draws the inspector in the sidebar `r` and returns its layout.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    focus: Option<crate::mod_inspector::Focus>,
    clip: Option<ClipId>,
    scroll: f64,
    folds: u8,
    r: Rect,
) -> MacroLayout {
    let c = &th.c;
    let l = layout(doc, focus, clip, r, scroll, folds);
    crate::area::region(p, th, r);
    p.clip(l.body, |p| {
        if let Some(m) = &l.mods {
            crate::mod_inspector::draw(p, th, doc, m);
        }
        if let Some(s) = &l.launch {
            crate::launch_inspector::draw(p, th, doc, s);
        }
        if l.mods.is_none() && l.launch.is_none() {
            let st = TextStyle::sans(11.5, c.text_secondary);
            let (x, y) = (l.body.center().x, l.body.y0 + 40.0);
            p.text(x, y, "select a clip to set how it launches,", &st, Align::Center);
            p.text(x, y + 17.0, "or a knob in the patch to modulate it", &st, Align::Center);
        }
    });
    if l.max_scroll > 0.0 {
        let track = Rect::new(r.x1 - 4.0, l.body.y0 + 2.0, r.x1 - 2.0, l.body.y1 - 2.0);
        let h = (track.height() * l.body.height() / (l.body.height() + l.max_scroll)).max(24.0);
        let y = track.y0 + (track.height() - h) * (scroll / l.max_scroll).clamp(0.0, 1.0);
        p.rect(Rect::new(track.x0, y, track.x1, y + h), c.border_strong.alpha(0.6));
    }
    l
}

/// A section heading's fold marker: a filled triangle, down when open.
pub(crate) fn disclosure(p: &mut Painter<'_>, at: Point, folded: bool, col: Rgba) {
    let mut b = vello::kurbo::BezPath::new();
    if folded {
        b.move_to(Point::new(at.x - 2.5, at.y - 4.5));
        b.line_to(Point::new(at.x + 3.5, at.y));
        b.line_to(Point::new(at.x - 2.5, at.y + 4.5));
    } else {
        b.move_to(Point::new(at.x - 4.5, at.y - 2.5));
        b.line_to(Point::new(at.x + 4.5, at.y - 2.5));
        b.line_to(Point::new(at.x, at.y + 3.5));
    }
    b.close_path();
    p.path(&b, col);
}
