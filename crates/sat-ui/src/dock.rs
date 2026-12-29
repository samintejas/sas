//! Docked panels around the main view, in the manner of VS Code and Blender.
//!
//! - The **bottom panel** holds the editors that gain from room: the clip
//!   editor and the mixer. The bottom bar's buttons show them; drag its top
//!   edge to resize it, close it with ctrl j, or maximize it over the main
//!   view with ctrl space over it.
//! - The **left sidebar** holds the clips, next to the lanes they are dragged
//!   onto (ctrl b), or the browser or the inspector, by the tabs at its top.
//!
//! The sidebar resizes from its inner edge and closes when dragged narrow.
//! Ctrl space over the main view zooms it to fill the window; again restores.

use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::area::EditorType;
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::TABS_H;

/// Gap between docked areas; the resize handles sit in it.
pub const GAP: f64 = 1.0;
/// How far either side of a gap a press grabs its handle.
pub const GRAB: f64 = 3.0;
/// Narrowest a sidebar can be; dragged below `SIDE_CLOSE` it closes.
pub const SIDE_MIN: f64 = 220.0;
/// Below this a dragged sidebar closes.
pub const SIDE_CLOSE: f64 = 140.0;
/// Widest a sidebar can be.
pub const SIDE_MAX: f64 = 640.0;
/// Lowest the open bottom panel can be; dragged below `PANEL_CLOSE` it collapses.
pub const PANEL_MIN: f64 = 160.0;
/// Below this a dragged panel collapses to its tab bar.
pub const PANEL_CLOSE: f64 = 90.0;
/// The main view keeps at least this much height under a dragged panel.
pub const MAIN_MIN: f64 = 140.0;
/// Default bottom panel height.
pub const PANEL_H: f64 = 306.0;
/// Default left sidebar width.
pub const LEFT_W: f64 = 264.0;
/// Default height of the audio clip editor.
pub const AUDIO_H: f64 = 250.0;

/// Which editor the bottom panel shows, for its height: the piano roll and
/// the mixer gain from room and share one height the user drags; the rest
/// keep a fixed height that fits their content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PanelKind {
    /// The piano roll or the mixer: resizable, at the shared height.
    Tall,
    /// A step editor or the audio clip editor, always `f64` px tall.
    Fixed(f64),
}

/// A sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The left sidebar.
    Left,
}

/// An area zoomed to fill the space below the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    /// The bottom panel covers the main view (the sidebars stay).
    Panel,
    /// The main view fills the window; panel and sidebars hide.
    Main,
}

/// A resize handle between areas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// The left sidebar's right edge.
    Left,
    /// The bottom panel's top edge.
    Panel,
}

/// Which areas are open and how big they are. Window furniture, not part of
/// the project.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dock {
    /// The left sidebar (clip bank) shows.
    pub left_open: bool,
    /// Its width.
    pub left_w: f64,
    /// The bottom panel is open; closed, the main view has its room.
    pub panel_open: bool,
    /// Its height as drawn: the height of the editor shown.
    pub panel_h: f64,
    /// The height the piano roll and the mixer share.
    pub roll_h: f64,
    /// What the left sidebar shows.
    pub left_shows: EditorType,
    /// An area zoomed to fill the window.
    pub zoom: Option<Zoom>,
}

impl Default for Dock {
    fn default() -> Dock {
        Dock {
            left_open: true,
            left_w: LEFT_W,
            panel_open: true,
            panel_h: PANEL_H,
            roll_h: PANEL_H,
            left_shows: EditorType::Bank,
            zoom: None,
        }
    }
}

impl Dock {
    /// The height the bottom panel heads for with `kind` showing.
    pub fn target(&self, kind: PanelKind) -> f64 {
        match kind {
            PanelKind::Tall => self.roll_h,
            PanelKind::Fixed(h) => h,
        }
    }

    /// After a drag: the piano roll and mixer keep the dragged height; a
    /// fixed editor stays at its height (it can only be collapsed).
    pub fn remember(&mut self, kind: PanelKind) {
        match kind {
            PanelKind::Tall => self.roll_h = self.panel_h,
            PanelKind::Fixed(h) => self.panel_h = h,
        }
    }

    /// Snaps the drawn height to `kind`'s at once: switching editors never
    /// animates, so the panel is ready the frame it is asked for.
    pub fn fit(&mut self, kind: PanelKind) {
        self.panel_h = self.target(kind);
    }

    /// What a sidebar shows.
    pub fn side_shows(&self, s: Side) -> EditorType {
        match s {
            Side::Left => self.left_shows,
        }
    }

    /// Shows `ty` in sidebar `s`.
    pub fn set_side_shows(&mut self, s: Side, ty: EditorType) {
        match s {
            Side::Left => self.left_shows = ty,
        }
    }

    /// Whether the editor shows in an open sidebar, and which.
    pub fn side_of(&self, ty: EditorType) -> Option<Side> {
        [Side::Left].into_iter().find(|s| self.side_open(*s) && self.side_shows(*s) == ty)
    }

    /// Shows or hides a sidebar. Leaves a zoom of the main view, so the
    /// sidebar asked for appears.
    pub fn toggle_side(&mut self, s: Side) {
        if self.zoom == Some(Zoom::Main) {
            self.zoom = None;
            self.set_side(s, true);
            return;
        }
        let open = !self.side_open(s);
        self.set_side(s, open);
    }

    /// Opens or closes a sidebar.
    pub fn set_side(&mut self, s: Side, open: bool) {
        match s {
            Side::Left => self.left_open = open,
        }
    }

    /// Whether a sidebar shows (a zoomed main view hides both).
    pub fn side_open(&self, s: Side) -> bool {
        self.zoom != Some(Zoom::Main)
            && match s {
                Side::Left => self.left_open,
            }
    }

    /// Collapses the bottom panel to its tab bar, or opens it again.
    pub fn toggle_panel(&mut self) {
        if self.zoom.is_some() {
            // out of either zoom, back to an open panel
            self.zoom = None;
            self.panel_open = true;
            return;
        }
        self.panel_open = !self.panel_open;
    }

    /// Opens the bottom panel (picking a tab does).
    pub fn open_panel(&mut self) {
        if self.zoom == Some(Zoom::Main) {
            self.zoom = None;
        }
        self.panel_open = true;
    }

    /// Zooms an area, or restores the layout when it is already zoomed.
    pub fn toggle_zoom(&mut self, z: Zoom) {
        if self.zoom.is_some() {
            self.zoom = None;
        } else {
            self.zoom = Some(z);
            if z == Zoom::Panel {
                self.panel_open = true;
            }
        }
    }

    /// Sets the size a handle controls from the pointer, for a window of
    /// `w`×`h`; dragged far enough, the area closes.
    pub fn drag(&mut self, handle: Handle, pt: Point, w: f64, h: f64) {
        match handle {
            Handle::Left => {
                let x = pt.x - GAP;
                self.left_open = x >= SIDE_CLOSE;
                if self.left_open {
                    self.left_w = x.clamp(SIDE_MIN, SIDE_MAX.min(w * 0.45));
                }
            }
            Handle::Panel => {
                if self.zoom == Some(Zoom::Panel) {
                    // dragging a maximized panel's edge brings the main view back
                    self.zoom = None;
                }
                let ph = h - crate::shell::STATUS_H - pt.y;
                self.panel_open = ph >= PANEL_CLOSE;
                if self.panel_open {
                    self.panel_h = ph.clamp(
                        PANEL_MIN,
                        (h - crate::shell::TOPBAR_H - crate::shell::STATUS_H - MAIN_MIN).max(PANEL_MIN),
                    );
                }
            }
        }
    }
}

/// The left sidebar's tabs, for a sidebar at `r`, sharing its width.
pub fn side_tabs(r: Rect) -> Vec<(EditorType, Rect)> {
    let all = EditorType::choices(crate::area::Slot::Left);
    let w = r.width() / all.len() as f64;
    let x = |i: usize| (r.x0 + i as f64 * w).round();
    all.iter().enumerate().map(|(i, t)| (*t, Rect::new(x(i), r.y0, x(i + 1), r.y0 + TABS_H))).collect()
}

/// Draws the left sidebar's tabs, `shown` underlined.
pub fn draw_side_tabs(p: &mut Painter<'_>, th: &Theme, r: Rect, shown: EditorType, pointer: Point) {
    let c = &th.c;
    p.rect(Rect::new(r.x0, r.y0, r.x1, r.y0 + TABS_H), c.bg_surface);
    p.hline(r.x0, r.x1, r.y0 + TABS_H - 1.0, c.border_default);
    for (t, tr) in side_tabs(r) {
        let on = t == shown;
        let col = if on || tr.contains(pointer) { c.text_max } else { c.text_secondary };
        let label = if t == EditorType::Bank { "clips" } else { t.label() };
        p.text(tr.center().x, tr.center().y, label, &TextStyle::sans(12.0, col), Align::Center);
        if on {
            p.rect(Rect::new(tr.x0, tr.y1 - 2.0, tr.x1, tr.y1), c.accent_primary);
        }
    }
}

/// The docked areas a shortcut or command shows and hides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockButton {
    /// The left sidebar.
    Left,
    /// The bottom panel.
    Panel,
}

/// Draws the sidebar glyph: a window outline, its left part filled when the
/// sidebar shows.
pub fn draw_glyph(p: &mut Painter<'_>, r: Rect, on: bool, c: Rgba) {
    let w = Rect::from_center_size(r.center(), (14.0, 11.0));
    p.rrect_stroke(w, 1.0, 1.2, c);
    if on {
        p.rect(Rect::new(w.x0, w.y0, w.x0 + 5.0, w.y1), c);
    } else {
        p.vline(w.x0 + 5.0, w.y0, w.y1, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_resizes_and_closes() {
        let mut d = Dock::default();
        d.drag(Handle::Left, Point::new(400.0, 300.0), 1440.0, 900.0);
        assert!(d.left_open);
        assert_eq!(d.left_w, 400.0 - GAP);
        d.drag(Handle::Left, Point::new(60.0, 300.0), 1440.0, 900.0);
        assert!(!d.left_open, "dragged narrow, it closes");
        assert_eq!(d.left_w, 400.0 - GAP, "and remembers its width");
        d.drag(Handle::Panel, Point::new(500.0, 900.0 - crate::shell::STATUS_H - 400.0), 1440.0, 900.0);
        assert_eq!(d.panel_h, 400.0);
        d.drag(Handle::Panel, Point::new(500.0, 100.0), 1440.0, 900.0);
        assert_eq!(
            d.panel_h,
            900.0 - crate::shell::TOPBAR_H - crate::shell::STATUS_H - MAIN_MIN,
            "the main view keeps some room"
        );
        d.drag(Handle::Panel, Point::new(500.0, 880.0), 1440.0, 900.0);
        assert!(!d.panel_open, "dragged low, it collapses");
    }

    #[test]
    fn zoom_toggles_and_panel_keys_restore() {
        let mut d = Dock::default();
        d.toggle_zoom(Zoom::Main);
        assert!(!d.side_open(Side::Left));
        d.left_open = false;
        d.toggle_side(Side::Left);
        assert_eq!(d.zoom, None, "asking for a sidebar leaves the zoom");
        assert!(d.side_open(Side::Left));
        d.panel_open = false;
        d.toggle_zoom(Zoom::Panel);
        assert!(d.panel_open, "maximizing a collapsed panel opens it");
        d.toggle_panel();
        assert_eq!(d.zoom, None);
        assert!(d.panel_open);
    }

    #[test]
    fn roll_and_mixer_share_a_height_and_the_rest_are_fixed() {
        let mut d = Dock { panel_h: 480.0, ..Dock::default() };
        // the piano roll dragged taller: the mixer opens at the same height
        d.remember(PanelKind::Tall);
        assert_eq!(d.target(PanelKind::Tall), 480.0);
        // a step editor shows at its fixed height, then the group comes back
        d.fit(PanelKind::Fixed(250.0));
        assert_eq!(d.panel_h, 250.0, "in one frame, no easing");
        d.fit(PanelKind::Tall);
        assert_eq!(d.panel_h, 480.0);
        // dragging a fixed editor does not resize it, or the group
        for h in [180.0, 600.0] {
            d.panel_h = h;
            d.remember(PanelKind::Fixed(250.0));
            assert_eq!(d.panel_h, 250.0);
        }
        assert_eq!(d.roll_h, 480.0, "the group's height is untouched");
    }

    #[test]
    fn the_sidebar_shows_one_editor() {
        let mut d = Dock::default();
        d.set_side_shows(Side::Left, EditorType::Inspector);
        assert_eq!(d.side_of(EditorType::Inspector), Some(Side::Left));
        assert_eq!(d.side_of(EditorType::Bank), None);
    }
}
