//! Areas: the frame every editor lives in.
//!
//! The window is split into areas (the main view, the bottom panel, the
//! sidebar), edge to edge with a hairline between them. What the panel shows
//! is picked in the bottom bar, what the sidebar shows by the tabs at its
//! top. The widgets in headers and editors come from here too, so every
//! editor looks and behaves alike.

use sat_theme::{Rgba, Theme};
use vello::kurbo::Rect;

use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};

/// Left margin of a header's content.
pub const HEADER_PAD: f64 = 10.0;
/// Height of every area's header.
pub const HEADER_H: f64 = 26.0;
/// The areas of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Slot {
    /// The main view.
    #[default]
    Main,
    /// The bottom panel.
    Panel,
    /// The left sidebar.
    Left,
}

/// What an area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorType {
    /// The arrangement.
    Arrange,
    /// The selected track's source grid.
    SourceGrid,
    /// The selected track's instrument grid.
    InstrumentGrid,
    /// The selected track's fx grid.
    FxGrid,
    /// The selected clip's editor (piano roll, step editor or audio).
    Clip,
    /// The quick-tweak panel: macros, scopes and notes.
    Quick,
    /// The mixer.
    Mixer,
    /// The clip bank.
    Bank,
    /// The selected track's macros, fader and pan.
    Inspector,
    /// Everything that can be added: tracks, modules, effects.
    Browser,
}

impl EditorType {
    /// Its name in headers and menus.
    pub fn label(self) -> &'static str {
        match self {
            EditorType::Arrange => "arrange",
            EditorType::SourceGrid => "source zone",
            EditorType::InstrumentGrid => "patch",
            EditorType::FxGrid => "fx zone",
            EditorType::Clip => "clip",
            EditorType::Quick => "panel",
            EditorType::Mixer => "mixer",
            EditorType::Bank => "clip bank",
            EditorType::Inspector => "inspector",
            EditorType::Browser => "browser",
        }
    }

    /// Its icon.
    pub fn icon(self) -> Icon {
        match self {
            EditorType::Arrange => Icon::Lines,
            EditorType::SourceGrid => Icon::Panel,
            EditorType::InstrumentGrid => Icon::Gear,
            EditorType::FxGrid => Icon::Sliders,
            EditorType::Clip => Icon::Keys,
            EditorType::Quick => Icon::Knob,
            EditorType::Mixer => Icon::Sliders,
            EditorType::Bank => Icon::Cards,
            EditorType::Inspector => Icon::Knob,
            EditorType::Browser => Icon::Folder,
        }
    }

    /// What an area can show.
    pub fn choices(slot: Slot) -> &'static [EditorType] {
        use EditorType::*;
        match slot {
            Slot::Main => &[Arrange, InstrumentGrid],
            Slot::Panel => &[Clip, Quick, Mixer],
            Slot::Left => &[Bank, Browser, Inspector],
        }
    }
}

/// Corner radius of buttons.
pub const WIDGET_R: f64 = 2.0;

/// Draws an area's region background.
pub fn region(p: &mut Painter<'_>, th: &Theme, r: Rect) {
    p.rect(r, th.c.bg_surface);
}

/// A button's fill.
pub fn widget_bg(th: &Theme) -> Rgba {
    th.c.text_max.mix(th.c.bg_surface, 0.095)
}

/// A button's outline.
pub fn widget_line(th: &Theme) -> Rgba {
    th.c.text_max.mix(th.c.bg_surface, 0.15)
}

/// Fills and outlines a button's box, lit when on.
pub fn widget(p: &mut Painter<'_>, th: &Theme, r: Rect, on: bool) {
    let c = &th.c;
    if on {
        p.rrect(r, WIDGET_R, c.accent_primary.mix(widget_bg(th), 0.22));
        p.rrect_stroke(r.inset(-0.5), WIDGET_R, 1.0, c.accent_primary.alpha(0.55));
    } else {
        p.rrect(r, WIDGET_R, widget_bg(th));
        p.rrect_stroke(r.inset(-0.5), WIDGET_R, 1.0, widget_line(th));
        // a faint top light, as on a raised key
        p.hline(r.x0 + WIDGET_R, r.x1 - WIDGET_R, r.y0 + 1.0, th.tint(10));
    }
}

/// The label style of buttons and headers.
pub fn label_style(th: &Theme, on: bool) -> TextStyle {
    TextStyle::sans(11.5, if on { th.c.accent_primary } else { th.c.text_strong })
}

/// Draws the header of an area at `r`; returns the bar and the x where its
/// content starts.
pub fn header(p: &mut Painter<'_>, th: &Theme, r: Rect) -> (Rect, f64) {
    let bar = Rect::new(r.x0, r.y0, r.x1, r.y0 + HEADER_H);
    p.rect(bar, th.c.bg_surface);
    p.hline(bar.x0, bar.x1, bar.y1 - 1.0, th.c.border_default);
    (bar, r.x0 + HEADER_PAD)
}

/// A text button, lit when on.
pub fn button(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str, on: bool) {
    widget(p, th, r, on);
    p.text(r.center().x, r.center().y, label, &label_style(th, on), Align::Center);
}

/// A button with an optional icon before its label.
pub fn chip(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str, icon: Option<Icon>) {
    let c = &th.c;
    widget(p, th, r, false);
    let mut x = r.x0 + 9.0;
    if let Some(ic) = icon {
        icons::draw(p, ic, Rect::new(x, r.center().y - 5.5, x + 11.0, r.center().y + 5.5), c.text_primary);
        x += 17.0;
    }
    p.text(x, r.center().y, label, &label_style(th, false), Align::Left);
}

/// An icon button.
pub fn icon_button(p: &mut Painter<'_>, th: &Theme, r: Rect, icon: Icon) {
    widget(p, th, r, false);
    icons::draw(p, icon, Rect::from_center_size(r.center(), (11.0, 11.0)), th.c.text_strong);
}

/// A dimmer note in a header.
pub fn note(p: &mut Painter<'_>, th: &Theme, x: f64, cy: f64, text: &str, max_w: f64) {
    p.text_fit(x, cy, text, &TextStyle::sans(11.5, th.c.text_secondary), max_w);
}
