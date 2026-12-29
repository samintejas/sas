//! Right-click menus: a list of actions opened at the pointer.

use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::paint::{Align, Painter, TextStyle};

/// What a menu row does. The app decides what each means for what was
/// right-clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Act {
    /// Take a folder of samples out of the browser.
    RemoveFolder,
    // project
    NewProject,
    OpenProject,
    SaveProject,
    SaveAs,
    ExportSong,
    ExportLoop,
    /// A WAV for each part of the mix, groups as one.
    ExportStems,
    /// A WAV for every track.
    ExportTracks,
    /// The arrangement's notes as a MIDI file.
    ExportMidi,
    /// A sound or a MIDI file onto new tracks.
    Import,
    /// The clip's notes as a MIDI file.
    ClipMidi,
    /// The audio clip written down as notes.
    ClipToMidi,
    // clips
    Split,
    Duplicate,
    Copy,
    Cut,
    Paste,
    Delete,
    Consolidate,
    LoopSelection,
    ToggleClipLoop,
    RenameClip,
    ColorClip,
    OpenClip,
    /// A copy that is the same clip: an edit to one shows in all.
    DuplicateLinked,
    /// A clip of its own in place of a linked copy.
    MakeUnique,
    /// How the clip launches, in the inspector.
    LaunchSettings,
    /// The slot emptied (the clip stays in the bank).
    ClearSlot,
    /// The clip deleted, wherever it plays.
    DeleteClip,
    SelectAll,
    // time
    InsertTime,
    DeleteTime,
    DuplicateTime,
    AddSection,
    NewClip,
    // tracks
    RenameTrack,
    DuplicateTrack,
    DeleteTrack,
    AddTrack,
    AddGroup,
    AddReturn,
    AddVca,
    /// Choose the VCA that moves the track's fader.
    AssignVca,
    MoveUp,
    MoveDown,
    ColorTrack,
    Freeze,
    Automation,
    OpenTrack,
    /// The track's arrangement automation over a range, as clips in the launcher.
    AutomationClip,
    /// A new automation clip in an empty automation slot.
    NewAutoClip,
    /// A lane's automation over a range, as an automation clip.
    LaneClip,
    // sections
    RenameSection,
    DuplicateSection,
    DeleteSection,
    RemoveMarker,
    LoopSection,
    ColorSection,
    // automation
    /// Pick entry `n` of a list the app keeps beside the menu.
    Pick(u16),
    AddLane,
    /// The send taken before the fader, or after it.
    SendPre,
    /// The send removed, with its automation.
    RemoveSend,
    CurveLinear,
    CurveHold,
    CurveUp,
    CurveDown,
    DeletePoints,
    SelectLanePoints,
    ClearLane,
    RemoveLane,
    // patch
    /// The module (or the picked modules) as a preset.
    SavePreset,
    /// The track's whole patch as a preset.
    SavePatchPreset,
    /// The picked modules as one group.
    Group,
    /// Opens or closes the module's group.
    ToggleGroup,
    /// Takes the module's group apart (its modules stay).
    Ungroup,
    /// Shows a member's knob or port on its group's card, or stops.
    ToggleOnGroup,
}

/// One row: a label, a shortcut hint, and what it does (`None` greys it out).
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// What the row says.
    pub label: String,
    /// The shortcut, shown on the right.
    pub hint: &'static str,
    /// What it does, if it can now.
    pub act: Option<Act>,
}

/// A row, or a line between groups of rows.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// An action.
    Item(Item),
    /// A divider.
    Line,
    /// A small caption over the rows that follow.
    Heading(String),
}

/// Shorthand for a row.
pub fn item(label: impl Into<String>, hint: &'static str, act: Act) -> Row {
    Row::Item(Item { label: label.into(), hint, act: Some(act) })
}

/// Shorthand for a greyed-out row.
pub fn off(label: impl Into<String>, hint: &'static str) -> Row {
    Row::Item(Item { label: label.into(), hint, act: None })
}

/// Height of a row and of a divider.
const ROW_H: f64 = 24.0;
const LINE_H: f64 = 9.0;
const HEADING_H: f64 = 20.0;
/// Width of a menu.
const MENU_W: f64 = 232.0;

/// An open right-click menu.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenu {
    /// Its box.
    pub rect: Rect,
    /// Its rows with their boxes.
    pub rows: Vec<(Row, Rect)>,
}

impl ContextMenu {
    /// `rows` opened at `at`, kept inside `window`.
    pub fn new(rows: Vec<Row>, at: Point, window: Rect) -> ContextMenu {
        let height = |r: &Row| match r {
            Row::Line => LINE_H,
            Row::Heading(_) => HEADING_H,
            Row::Item(_) => ROW_H,
        };
        let h: f64 = rows.iter().map(height).sum::<f64>() + 8.0;
        let x0 = at.x.min(window.x1 - MENU_W - 4.0).max(window.x0 + 4.0);
        let y0 = if at.y + h > window.y1 - 4.0 { (at.y - h).max(window.y0 + 4.0) } else { at.y };
        let rect = Rect::new(x0, y0, x0 + MENU_W, y0 + h);
        let mut y = y0 + 4.0;
        let rows = rows
            .into_iter()
            .map(|r| {
                let rh = height(&r);
                let b = Rect::new(x0 + 4.0, y, x0 + MENU_W - 4.0, y + rh);
                y += rh;
                (r, b)
            })
            .collect();
        ContextMenu { rect, rows }
    }

    /// The action of the row under `pt`, if it is enabled.
    pub fn hit(&self, pt: Point) -> Option<Act> {
        self.rows.iter().find(|(_, b)| b.contains(pt)).and_then(|(r, _)| match r {
            Row::Item(i) => i.act,
            Row::Line | Row::Heading(_) => None,
        })
    }
}

/// Draws the menu, the row under `pointer` lit.
pub fn draw(p: &mut Painter<'_>, th: &Theme, m: &ContextMenu, pointer: Point) {
    let c = &th.c;
    p.rrect(m.rect, 7.0, c.bg_overlay);
    p.rrect_stroke(m.rect.inset(-0.5), 7.0, 1.0, c.border_strong);
    for (r, b) in &m.rows {
        match r {
            Row::Line => p.hline(b.x0 + 6.0, b.x1 - 6.0, b.center().y, c.border_default),
            Row::Heading(h) => {
                p.text(b.x0 + 10.0, b.center().y + 2.0, h, &TextStyle::mono(10.0, c.text_secondary), Align::Left);
            }
            Row::Item(i) => {
                let on = i.act.is_some();
                if on && b.contains(pointer) {
                    p.rrect(*b, 4.0, c.accent_primary_subtle);
                }
                let col = if on { c.text_strong } else { c.text_secondary.alpha(0.5) };
                p.text_fit(b.x0 + 10.0, b.center().y, &i.label, &TextStyle::sans(12.0, col), b.width() - 70.0);
                p.text(b.x1 - 8.0, b.center().y, i.hint, &TextStyle::mono(10.5, c.text_secondary), Align::Right);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_stay_on_screen_and_skip_greyed_rows() {
        let window = Rect::new(0.0, 0.0, 800.0, 600.0);
        let m = ContextMenu::new(
            vec![item("split", "ctrl e", Act::Split), Row::Line, off("paste", "ctrl v")],
            Point::new(790.0, 590.0),
            window,
        );
        assert!(m.rect.x1 <= 800.0 && m.rect.y1 <= 600.0 && m.rect.y0 >= 0.0);
        assert_eq!(m.hit(m.rows[0].1.center()), Some(Act::Split));
        assert_eq!(m.hit(m.rows[1].1.center()), None);
        assert_eq!(m.hit(m.rows[2].1.center()), None);
    }
}
