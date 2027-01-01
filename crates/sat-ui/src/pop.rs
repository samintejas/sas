//! Cards that float over the window where they were asked for: a clip's
//! settings (its length, loop, how it launches and what follows it), what
//! modulates a knob, and the scales and grooves modules pick from. A press outside closes them.
//!
//! Layout is pure geometry ([`PopLayout`]) so the app can hit-test presses
//! and tests can check it without a GPU.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::shared::Place;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::launch_inspector::{self, LaunchHit, LaunchSection};
use crate::mod_inspector::{self, Focus, ModHit, ModSection};
use crate::paint::{Align, Painter, TextStyle};
use crate::setting::{self, SettingHit, SettingSection};

/// What a card is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pop {
    /// A clip's settings.
    Clip(ClipId),
    /// What moves a knob, or what a modulation source moves.
    Mods(Focus),
    /// Scales or grooves, and the one picked.
    Setting(Place),
}

/// An open card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopView {
    /// What it is about.
    pub what: Pop,
    /// The point it hangs from: it opens below, or above where there is no
    /// room, and stays inside the window.
    pub at: Point,
}

/// What a point on a card is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PopHit {
    /// Makes the clip a step longer, or shorter.
    Length(bool),
    /// Loops the clip, or plays it once.
    Loop,
    /// Writes what a generator plays into a piano roll.
    Capture(ModuleId),
    /// Writes the groove the clip plays with into its notes.
    Commit,
    /// A launch setting.
    Launch(LaunchHit),
    /// A modulation.
    Mod(ModHit),
    /// A scale or groove.
    Setting(SettingHit),
    /// Elsewhere on the card.
    Card,
}

/// Width of a card.
pub const POP_W: f64 = 268.0;
const PAD: f64 = 6.0;
const ROW_H: f64 = 28.0;

/// The card's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct PopLayout {
    /// What it is about.
    pub what: Pop,
    /// The card.
    pub rect: Rect,
    /// The clip's length: the row, shorter, longer.
    pub length: Option<(Rect, Rect, Rect)>,
    /// The loop switch.
    pub looped: Option<Rect>,
    /// The capture row, for the generator the clip panel edits.
    pub capture: Option<(ModuleId, Rect)>,
    /// The row that writes the clip's groove into its notes.
    pub commit: Option<Rect>,
    /// The launch settings.
    pub launch: Option<LaunchSection>,
    /// The modulation list.
    pub mods: Option<ModSection>,
    /// The scales or grooves.
    pub setting: Option<SettingSection>,
}

/// Lays `v`'s card out in `window`; none when what it is about is gone.
/// `pick` is the source the clip panel edits.
pub fn layout(doc: &Document, v: &PopView, pick: Option<ModuleId>, window: Rect) -> Option<PopLayout> {
    let sized = |w: f64, h: f64| {
        let x0 = v.at.x.min(window.x1 - w - 4.0).max(window.x0 + 4.0);
        let y0 = if v.at.y + h > window.y1 - 4.0 { (v.at.y - h).max(window.y0 + 4.0) } else { v.at.y };
        Rect::new(x0, y0, x0 + w, y0 + h)
    };
    let place = |h: f64| sized(POP_W, h);
    match v.what {
        Pop::Clip(id) => {
            let clip = doc.clips.get(&id)?;
            let captures = crate::panel::panel_source(doc, id, pick)
                .filter(|_| clip.audio.is_none() && !clip.is_auto())
                .filter(|m| doc.modules.get(m).is_some_and(|m| m.kind != sat_modules::PIANO_ROLL));
            let grooves = sat_modules::groove::commit(doc, id).is_some();
            let last = 2.0 + f64::from(captures.is_some());
            let rows = last + f64::from(grooves);
            let rect = place(2.0 * PAD + rows * ROW_H + launch_inspector::height(doc, id));
            let row = |i: f64| {
                let y = rect.y0 + PAD + i * ROW_H;
                Rect::new(rect.x0 + PAD, y, rect.x1 - PAD, y + ROW_H)
            };
            let len = row(0.0);
            let button = |x: f64| Rect::new(x, len.y0 + 3.0, x + 22.0, len.y1 - 3.0);
            Some(PopLayout {
                what: v.what,
                rect,
                length: Some((len, button(len.x1 - 48.0), button(len.x1 - 24.0))),
                looped: Some(row(1.0)),
                capture: captures.map(|m| (m, row(2.0))),
                commit: grooves.then(|| row(last)),
                launch: Some(launch_inspector::layout(doc, id, rect.x0, rect.x1, rect.y0 + PAD + rows * ROW_H)),
                mods: None,
                setting: None,
            })
        }
        Pop::Mods(f) => {
            let (Focus::Knob(m, _) | Focus::Source(m)) = f;
            doc.modules.get(&m)?;
            let rect = place(mod_inspector::height(doc, f));
            let mods = Some(mod_inspector::layout(doc, f, rect.x0, rect.x1, rect.y0));
            Some(PopLayout {
                what: v.what,
                rect,
                length: None,
                looped: None,
                capture: None,
                commit: None,
                launch: None,
                mods,
                setting: None,
            })
        }
        Pop::Setting(at) => {
            let (w, h) = setting::size(doc, at)?;
            let rect = sized(w, h);
            Some(PopLayout {
                what: v.what,
                rect,
                length: None,
                looped: None,
                capture: None,
                commit: None,
                launch: None,
                mods: None,
                setting: setting::layout(doc, at, rect),
            })
        }
    }
}

impl PopLayout {
    /// What `pt` is on; none off the card.
    pub fn hit(&self, pt: Point) -> Option<PopHit> {
        if !self.rect.contains(pt) {
            return None;
        }
        if let Some((_, less, more)) = self.length {
            if less.contains(pt) {
                return Some(PopHit::Length(false));
            }
            if more.contains(pt) {
                return Some(PopHit::Length(true));
            }
        }
        if self.looped.is_some_and(|r| r.contains(pt)) {
            return Some(PopHit::Loop);
        }
        if let Some((m, _)) = self.capture.filter(|(_, r)| r.contains(pt)) {
            return Some(PopHit::Capture(m));
        }
        if self.commit.is_some_and(|r| r.contains(pt)) {
            return Some(PopHit::Commit);
        }
        if let Some(h) = self.launch.as_ref().and_then(|l| l.hit(pt)) {
            return Some(PopHit::Launch(h));
        }
        if let Some(h) = self.mods.as_ref().and_then(|m| m.hit(pt)) {
            return Some(PopHit::Mod(h));
        }
        if let Some(h) = self.setting.as_ref().and_then(|s| s.hit(pt)) {
            return Some(PopHit::Setting(h));
        }
        Some(PopHit::Card)
    }
}

/// A clip's length in words: "8 bars", "3 beats".
pub fn length_label(len: Ticks) -> String {
    let beats = len.0 as f64 / PPQ as f64;
    let (n, unit) = if beats >= 4.0 { (beats / 4.0, "bar") } else { (beats, "beat") };
    let n = (n * 100.0).round() / 100.0;
    format!("{n} {unit}{}", if n == 1.0 { "" } else { "s" })
}

/// Draws the card.
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    st: &crate::arrange::ArrangeState,
    l: &PopLayout,
    pointer: Point,
) {
    let c = &th.c;
    p.rect(l.rect, c.bg_surface);
    p.rect_stroke_px(l.rect, c.border_strong);
    if let (Pop::Clip(id), Some((len, less, more)), Some(looped)) = (l.what, l.length, l.looped)
        && let Some(clip) = doc.clips.get(&id)
    {
        let st = TextStyle::sans(12.0, c.text_strong);
        let row = |p: &mut Painter<'_>, r: Rect, label: &str| {
            if r.contains(pointer) {
                p.rect(r, c.bg_hover);
            }
            p.text(r.x0 + 8.0, r.center().y, label, &st, Align::Left);
        };
        row(p, len, "length");
        for (r, sign) in [(less, "\u{2212}"), (more, "+")] {
            p.rect(r, if r.contains(pointer) { c.bg_press } else { c.bg_field });
            p.text(r.center().x, r.center().y, sign, &TextStyle::mono(12.0, c.text_strong), Align::Center);
        }
        let value = TextStyle::mono(11.5, c.text_max);
        p.text(less.x0 - 8.0, len.center().y, &length_label(clip.length), &value, Align::Right);
        row(p, looped, "loop");
        p.text(looped.x1 - 8.0, looped.center().y, if clip.looped { "on" } else { "off" }, &value, Align::Right);
        if let Some((_, r)) = l.capture {
            row(p, r, "capture to a piano roll");
        }
        if let Some(r) = l.commit {
            row(p, r, "write the groove into the notes");
        }
    }
    if let Some(s) = &l.launch {
        launch_inspector::draw(p, th, doc, s);
    }
    if let Some(m) = &l.mods {
        mod_inspector::draw(p, th, doc, m);
    }
    if let Some(s) = &l.setting {
        setting::draw(p, th, doc, st, s, pointer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clips_card_stays_in_the_window_and_has_its_settings() {
        let demo = crate::demo::demo();
        let window = Rect::new(0.0, 0.0, 1440.0, 900.0);
        let drawn = demo.doc.clips.values().find(|c| c.name == "first line").unwrap().id;
        let v = PopView { what: Pop::Clip(drawn), at: Point::new(1400.0, 580.0) };
        let l = layout(&demo.doc, &v, None, window).unwrap();
        assert!(l.rect.x1 <= 1440.0 && l.rect.y1 <= 900.0 && l.rect.y0 >= 0.0);
        let (_, less, more) = l.length.unwrap();
        assert_eq!(l.hit(less.center()), Some(PopHit::Length(false)));
        assert_eq!(l.hit(more.center()), Some(PopHit::Length(true)));
        assert_eq!(l.hit(l.looped.unwrap().center()), Some(PopHit::Loop));
        let launch = l.launch.as_ref().unwrap();
        assert_eq!(l.hit(launch.controls.quant.center()), Some(PopHit::Launch(LaunchHit::Quant)));
        assert_eq!(l.hit(Point::new(10.0, 10.0)), None);
        // a piano roll has nothing to capture; a generator does
        assert!(l.capture.is_none());
        let chords = demo.doc.clips.values().find(|c| c.name == "lift").unwrap().id;
        let l = layout(&demo.doc, &PopView { what: Pop::Clip(chords), ..v }, None, window).unwrap();
        let (m, r) = l.capture.unwrap();
        assert_eq!(l.hit(r.center()), Some(PopHit::Capture(m)));
        // a clip that was deleted has no card
        assert!(layout(&demo.doc, &PopView { what: Pop::Clip(ClipId::new()), ..v }, None, window).is_none());
    }

    #[test]
    fn lengths_read_in_bars_or_beats() {
        assert_eq!(length_label(Ticks(PPQ * 4)), "1 bar");
        assert_eq!(length_label(Ticks(PPQ * 32)), "8 bars");
        assert_eq!(length_label(Ticks(PPQ * 6)), "1.5 bars");
        assert_eq!(length_label(Ticks(PPQ * 3)), "3 beats");
    }
}
