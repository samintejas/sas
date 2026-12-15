//! The app shell: top bar, the main view, and the docked areas around it
//! (bottom panel, left and right sidebars; see [`crate::dock`]).

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Document, ZoneId, ZoneKind};
use sat_theme::{Rgba, Theme};
use vello::Scene;
use vello::kurbo::{Point, Rect};

use crate::area::{EditorType, Slot};
use crate::arrange::{self, ArrangeLayout, ArrangeState, TransportView};
use crate::dock::{self, Dock, DockButton, GAP, GRAB, Handle, Side, Zoom};
use crate::grid::{self, GridLayout, GridView};
use crate::icons::{self, Icon};
use crate::mixer::{self, Levels, MixerLayout};
use crate::paint::{Align, Fonts, Painter, TextStyle};
use crate::panel::PanelView;
use crate::piano_roll::{self, RollGeom, RollView};
use crate::steps::{self, StepGeom, StepView};

/// Height of the top bar.
pub const TOPBAR_H: f64 = 30.0;
/// Width of the icon strips at the window's left and right edges.
pub const STRIP_W: f64 = 0.0;
/// Height of the status bar along the bottom.
pub const STATUS_H: f64 = 22.0;

/// What an icon in an edge strip opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripTarget {
    /// A sidebar.
    Side(Side),
    /// The bottom panel.
    Panel,
}

/// The icons in the edge strips: each opens an editor in its space (or
/// closes it when it is already open there), like Blender's editor tabs.
/// The left strip opens editors in the left sidebar and, at its foot, the
/// bottom panel.
pub fn strip_buttons(sl: &ShellLayout) -> Vec<(StripTarget, EditorType, Rect)> {
    if sl.strip_left.width() < 8.0 {
        // the control bar and status bar carry these now
        return Vec::new();
    }
    let b = |r: Rect, k: f64, from_bottom: bool| {
        let y = if from_bottom { r.y1 - 6.0 - (k + 1.0) * 30.0 } else { r.y0 + 6.0 + k * 30.0 };
        Rect::new(r.x0 + 4.0, y, r.x1 - 4.0, y + 26.0)
    };
    let sides = [EditorType::Browser, EditorType::Bank, EditorType::Outliner, EditorType::Inspector];
    let mut out = Vec::new();
    for (k, ty) in sides.iter().enumerate() {
        out.push((StripTarget::Side(Side::Left), *ty, b(sl.strip_left, k as f64, false)));
    }
    for (k, ty) in [EditorType::Mixer, EditorType::Clip].iter().enumerate() {
        out.push((StripTarget::Panel, *ty, b(sl.strip_left, k as f64, true)));
    }
    out
}

/// What the main area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainView {
    /// The arrangement.
    #[default]
    Arrange,
    /// One of a track's grids.
    Grid(ZoneId),
}

/// The view buttons in the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewButton {
    /// Arrange view.
    Arrange,
    /// The selected track's source grid.
    SourceGrid,
    /// The selected track's instrument grid.
    Instrument,
    /// Fx grid (later).
    Fx,
}

/// The top bar's other buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopButton {
    /// The File menu: new, open, open recent, save, save as, export.
    File,
    /// Show or hide the browser in the left sidebar.
    Browser,
    /// The audio engine: opens the audio settings.
    Engine,
    /// MIDI map mode: click a control, then move a knob on a controller.
    MidiMap,
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// The settings window.
    Settings,
}

/// Width of the top bar's file button.
const FILE_W: f64 = 40.0;

/// Height of a control in the control bar.
const CTRL_H: f64 = 22.0;

fn ctrl(cy: f64, x0: f64, x1: f64) -> Rect {
    Rect::new(x0, cy - CTRL_H / 2.0, x1, cy + CTRL_H / 2.0)
}

/// The control bar's tempo and metre fields.
pub fn fields(topbar: Rect) -> (Rect, Rect) {
    let cy = topbar.center().y;
    let x = topbar.x0 + 40.0 + FILE_W + 4.0;
    (ctrl(cy, x, x + 74.0), ctrl(cy, x + 78.0, x + 124.0))
}

/// The control bar's position and loop-length fields.
pub fn transport_fields(topbar: Rect) -> (Rect, Rect) {
    let cy = topbar.center().y;
    let m = topbar.center().x;
    (ctrl(cy, m - 170.0, m - 72.0), ctrl(cy, m + 82.0, m + 144.0))
}

/// Where the top bar's other buttons are.
pub fn top_buttons(topbar: Rect) -> [(TopButton, Rect); 7] {
    let cy = topbar.center().y;
    let rx = topbar.x1 - 6.0;
    let metre = fields(topbar).1;
    [
        (TopButton::File, ctrl(cy, topbar.x0 + 6.0, topbar.x0 + 6.0 + FILE_W)),
        (TopButton::Browser, ctrl(cy, topbar.x0 + 10.0 + FILE_W, topbar.x0 + 36.0 + FILE_W)),
        (TopButton::Engine, ctrl(cy, metre.x1 + 32.0, metre.x1 + 58.0)),
        (TopButton::MidiMap, ctrl(cy, rx - 116.0, rx - 82.0)),
        (TopButton::Undo, ctrl(cy, rx - 78.0, rx - 52.0)),
        (TopButton::Redo, ctrl(cy, rx - 52.0, rx - 26.0)),
        (TopButton::Settings, ctrl(cy, rx - 26.0, rx)),
    ]
}

/// The metronome button, right after the metre field.
pub fn metronome_button(topbar: Rect) -> Rect {
    let metre = fields(topbar).1;
    ctrl(topbar.center().y, metre.x1 + 4.0, metre.x1 + 30.0)
}

/// A transport button in the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportButton {
    /// Stop (and back to the start when stopped).
    Stop,
    /// Play or pause.
    Play,
    /// Record onto the armed tracks.
    Record,
    /// MIDI recording adds to the clips there (on) or replaces them.
    Overdub,
    /// Loop on or off.
    Loop,
}

/// Where the top bar's transport buttons are.
pub fn transport_buttons(topbar: Rect) -> [(TransportButton, Rect); 5] {
    use TransportButton::*;
    let cy = topbar.center().y;
    let m = topbar.center().x;
    [
        (Stop, ctrl(cy, m - 38.0, m - 12.0)),
        (Play, ctrl(cy, m - 66.0, m - 40.0)),
        (Record, ctrl(cy, m - 10.0, m + 16.0)),
        (Overdub, ctrl(cy, m + 18.0, m + 44.0)),
        (Loop, ctrl(cy, m + 52.0, m + 78.0)),
    ]
}

/// Where the top bar's view buttons are: arrange, then the selected
/// track's three grids.
pub fn view_buttons(topbar: Rect) -> [(ViewButton, Rect); 4] {
    use ViewButton::*;
    let cy = topbar.center().y;
    let mut x = dock_buttons(topbar)[0].1.x0 - 12.0 - 4.0 * 26.0 - 6.0;
    [Arrange, SourceGrid, Instrument, Fx].map(|b| {
        let r = ctrl(cy, x, x + 26.0);
        x += if b == Arrange { 32.0 } else { 26.0 };
        (b, r)
    })
}

/// A clip dragged out of the bank: the clip, the pointer, and where it
/// would land (and whether it can).
pub type DragClip = (sat_doc::ClipId, vello::kurbo::Point, Option<(Rect, bool)>);

/// The top bar's layout toggles: left sidebar, bottom panel.
pub fn dock_buttons(topbar: Rect) -> [(DockButton, Rect); 2] {
    let cy = topbar.center().y;
    let x1 = top_buttons(topbar)[3].1.x0 - 12.0;
    let mut k = 2.0;
    [DockButton::Left, DockButton::Panel].map(|b| {
        let x = x1 - k * 26.0;
        k -= 1.0;
        (b, ctrl(cy, x, x + 26.0))
    })
}

/// The top bar's search box, which opens the command palette.
pub fn search_box(topbar: Rect) -> Rect {
    let x1 = view_buttons(topbar)[0].1.x0 - 12.0;
    ctrl(topbar.center().y, x1 - 92.0, x1)
}

/// Everything the shell needs to draw a frame.
pub struct Frame<'a> {
    /// The project.
    pub doc: &'a Document,
    /// Project name.
    pub name: &'a str,
    /// Arrange view state.
    pub arrange: &'a ArrangeState,
    /// Transport.
    pub transport: TransportView,
    /// Which docked areas show, and their sizes.
    pub dock: Dock,
    /// Vertical scroll of the inspector.
    pub macro_scroll: f64,
    /// The area with focus (where the last press was).
    pub focus: Slot,
    /// The area whose editor-type menu is open.
    pub menu: Option<Slot>,
    /// Vertical scroll of the outliner.
    pub outline_scroll: f64,
    /// The inspector's folded sections (see [`crate::macros::Fold`]).
    pub macro_folds: u8,
    /// The pointer, for the status bar's hints.
    pub pointer: Point,
    /// The audio device, for the status bar.
    pub status: &'a str,
    /// MIDI input for the status bar's light: `None` when no input is
    /// open, else whether a message just arrived.
    pub midi: Option<bool>,
    /// MIDI map mode: `None` when off, else the control picked to map
    /// (by name), if one is.
    pub midi_map: Option<Option<String>>,
    /// The interface scale, for the status bar.
    pub ui_scale: f64,
    /// What the bottom panel shows.
    pub panel: PanelView,
    /// Horizontal scroll of the mixer.
    pub mixer_scroll: f64,
    /// The modulation matrix's scroll and sort.
    pub matrix: crate::mod_matrix::MatrixView,
    /// Meter levels per track.
    pub levels: &'a Levels,
    /// Modulated knobs' live positions, for the patch view.
    pub live_mods: &'a grid::LiveMods,
    /// Unsaved changes.
    pub edited: bool,
    /// Piano roll selection, tool and grid.
    pub roll: &'a RollView,
    /// Step editor page.
    pub steps: &'a StepView,
    /// What the chord builder's editor shows.
    pub chords: &'a crate::chords::ChordView,
    /// What the main area shows.
    pub view: MainView,
    /// Source grid pan, selection and menu.
    pub grid: &'a GridView,
    /// Macro learn mode is on.
    pub learn: bool,
    /// The decoded sounds samplers play.
    pub sounds: &'a sat_disk::Pool,
    /// The plugins plugin modules host.
    pub plugins: &'a crate::grid::PluginViews,
    /// What the session is playing.
    pub session: &'a crate::session::SessionView,
    /// The command palette, when open.
    pub palette: Option<&'a crate::palette::PaletteView>,
    /// The clip bank's scroll and selection.
    pub bank: &'a crate::bank::BankView,
    /// The browser's search, folds and selection.
    pub browser: &'a crate::browser::BrowserView,
    /// The settings window, when open.
    pub settings: Option<&'a crate::settings::SettingsView>,
    /// The File menu is open.
    pub file_menu: bool,
    /// A clip dragged out of the bank: the clip, the pointer, and where it
    /// would land (and whether it can).
    pub drag_clip: Option<DragClip>,
    /// The automation clip editor's point being dragged.
    pub auto_point: Option<usize>,
    /// An open right-click menu.
    pub context: Option<&'a crate::context::ContextMenu>,
}

/// Layouts of everything drawn, for hit testing.
#[derive(Debug, Clone)]
pub struct Drawn {
    /// The shell's regions.
    pub shell: ShellLayout,
    /// The arrange view.
    pub arrange: ArrangeLayout,
    /// The mixer, when the panel shows it.
    pub mixer: Option<MixerLayout>,
    /// The modulation matrix, when the panel shows it.
    pub matrix: Option<crate::mod_matrix::MatrixLayout>,
    /// The clip panel, when it shows a clip.
    pub roll: Option<RollGeom>,
    /// The audio clip editor, when the selected clip is an audio clip.
    pub audio: Option<crate::audio_edit::AudioEditLayout>,
    /// The automation clip editor, when the selected clip is one.
    pub auto: Option<crate::auto_edit::AutoEditLayout>,
    /// The step editor, when the clip's source is a drum seq or euclid.
    pub steps: Option<StepGeom>,
    /// The chord builder's editor, when the clip's source is one.
    pub chords: Option<crate::chords::ChordGeom>,
    /// The source grid, when shown.
    pub grid: Option<GridLayout>,
    /// The inspector's macros, when the right sidebar shows.
    pub macros: Option<crate::macros::MacroLayout>,
    /// The command palette, when open.
    pub palette: Option<crate::palette::PaletteLayout>,
    /// The editor-type menu, when open.
    pub menu: Option<crate::area::MenuLayout>,
    /// The outliner, when a sidebar shows it.
    pub outline: Option<crate::outliner::OutlineLayout>,
    /// The clip bank, when a sidebar shows it.
    pub bank: Option<crate::bank::BankLayout>,
    /// The browser, when a sidebar shows it.
    pub browser: Option<crate::browser::BrowserLayout>,
    /// The settings window, when open.
    pub settings: Option<crate::settings::SettingsLayout>,
}

/// Rectangles of the shell's regions.
#[derive(Debug, Clone, Copy)]
pub struct ShellLayout {
    /// Top bar.
    pub topbar: Rect,
    /// The main view (arrange, session or a grid); zero height while the
    /// bottom panel is maximized.
    pub arrange: Rect,
    /// Bottom panel; just its tab bar when collapsed, zero height while the
    /// main view is zoomed.
    pub panel: Rect,
    /// Left sidebar (clip bank), when it shows.
    pub left: Option<Rect>,
    /// The icon strip at the left edge.
    pub strip_left: Rect,
    /// The status bar along the bottom.
    pub status: Rect,
    /// The dock the layout was made from.
    pub dock: Dock,
}

impl ShellLayout {
    /// Splits a window of `w`×`h` by `dock`.
    pub fn new(w: f64, h: f64, dock: &Dock) -> ShellLayout {
        let topbar = Rect::new(0.0, 0.0, w, TOPBAR_H);
        let status = Rect::new(0.0, h - STATUS_H, w, h);
        let strip_left = Rect::new(0.0, TOPBAR_H, STRIP_W, status.y0);
        let (y0, y1) = (TOPBAR_H + GAP, status.y0 - GAP);
        let (x0, x1) = (strip_left.x1, w);
        // the main view keeps some width when the sidebar is wide
        let room = (x1 - x0 - GAP - 360.0).max(0.0);
        let lw = if dock.side_open(Side::Left) { dock.left_w.min(room) } else { 0.0 };
        let left = (lw > 0.0).then(|| Rect::new(x0, y0, x0 + lw, y1));
        let cx0 = left.map_or(x0, |r| r.x1 + GAP);
        let cx1 = x1;
        let (arrange, panel) = match dock.zoom {
            Some(Zoom::Main) => (Rect::new(cx0, y0, cx1, y1), Rect::new(cx0, y1, cx1, y1)),
            Some(Zoom::Panel) => (Rect::new(cx0, y0, cx1, y0), Rect::new(cx0, y0, cx1, y1)),
            None => {
                let ph = if dock.panel_open {
                    dock.panel_h.min(y1 - y0 - dock::MAIN_MIN).max(crate::panel::TABS_H)
                } else {
                    crate::panel::TABS_H
                };
                let panel = Rect::new(cx0, y1 - ph, cx1, y1);
                (Rect::new(cx0, y0, cx1, panel.y0 - GAP), panel)
            }
        };
        ShellLayout { topbar, arrange, panel, left, strip_left, status, dock: *dock }
    }

    /// The rectangle of an area, when it shows.
    pub fn slot_rect(&self, slot: Slot) -> Option<Rect> {
        match slot {
            Slot::Main => self.main_shown().then_some(self.arrange),
            Slot::Panel => (self.panel.height() > 0.0).then_some(self.panel),
            Slot::Left => self.left,
        }
    }

    /// The area under `pt`.
    pub fn slot_at(&self, pt: Point) -> Option<Slot> {
        [Slot::Left, Slot::Panel, Slot::Main].into_iter().find(|s| self.slot_rect(*s).is_some_and(|r| r.contains(pt)))
    }

    /// The bottom panel shows its editor (not collapsed or hidden).
    pub fn panel_open(&self) -> bool {
        self.panel.height() > crate::panel::TABS_H
    }

    /// The main view shows.
    pub fn main_shown(&self) -> bool {
        self.arrange.height() > 0.0
    }

    /// The resize handle under `pt`, if any.
    pub fn handle_at(&self, pt: Point) -> Option<Handle> {
        if let Some(l) = self.left
            && (l.x1 - GRAB..l.x1 + GAP + GRAB).contains(&pt.x)
            && (l.y0..l.y1).contains(&pt.y)
        {
            return Some(Handle::Left);
        }
        let p = self.panel;
        if self.dock.zoom != Some(Zoom::Main)
            && (p.x0..p.x1).contains(&pt.x)
            && (p.y0 - GAP - GRAB..p.y0 + GRAB).contains(&pt.y)
        {
            return Some(Handle::Panel);
        }
        None
    }
}

/// Formats a position as bar.beat.sixteenth, 1-based, like the prototype's
/// `007.02.01`.
pub fn format_pos(doc: &Document, t: Ticks) -> String {
    let bb = doc.meter_map().map(|m| m.bar_beat(t)).unwrap_or(sat_doc::sat_time::BarBeat {
        bar: 0,
        beat: 0,
        tick: Ticks::ZERO,
    });
    format!("{:03}.{:02}.{:02}", bb.bar + 1, bb.beat + 1, bb.tick.0 / (PPQ / 4) + 1)
}

/// A value field in the control bar: an inset box with the value, a dim
/// unit after it.
fn field(p: &mut Painter<'_>, th: &Theme, r: Rect, value: &str, unit: &str, lit: bool) {
    let c = &th.c;
    p.rect(r, c.bg_base);
    p.rect_stroke_px(r, c.border_subtle);
    let col = if lit { c.accent_primary } else { c.text_max };
    let st = TextStyle::mono(11.5, col);
    if unit.is_empty() {
        p.text(r.center().x, r.center().y, value, &st, Align::Center);
    } else {
        let us = TextStyle::sans(10.0, c.text_secondary);
        let uw = p.text(r.x1 - 6.0, r.center().y, unit, &us, Align::Right);
        p.text(r.x1 - 10.0 - uw, r.center().y, value, &st, Align::Right);
    }
}

/// A flat control-bar button: lit with the accent when on, a step lighter
/// under the pointer.
fn bar_button(p: &mut Painter<'_>, th: &Theme, r: Rect, icon: Icon, on: Option<Rgba>, hover: bool) {
    let c = &th.c;
    let ink = match on {
        Some(col) => {
            p.rect(r, col.alpha(0.2));
            col
        }
        None if hover => {
            p.rect(r, c.bg_control);
            c.text_max
        }
        None => c.text_strong,
    };
    icons::draw(p, icon, Rect::from_center_size(r.center(), (13.0, 13.0)), ink);
}

/// The control bar, in the manner of Live's: the browser and tempo on the
/// left, the transport in the middle, the views, layout and edits on the
/// right. Flat, one row, no frames around groups.
fn topbar(p: &mut Painter<'_>, th: &Theme, f: &Frame<'_>, r: Rect) {
    let c = &th.c;
    p.rect(r, c.bg_surface);
    p.hline(r.x0, r.x1, r.y1 - 1.0, c.bg_base);
    let cy = r.center().y;
    let hover = |b: Rect| b.contains(f.pointer);
    let sep = |p: &mut Painter<'_>, x: f64| p.vline(x, cy - 8.0, cy + 8.0, c.border_default);
    let tops = top_buttons(r);
    let browsing = f.dock.side_open(Side::Left) && f.dock.side_shows(Side::Left) == EditorType::Browser;
    // the File menu
    let fb = tops[0].1;
    if hover(fb) || f.file_menu {
        p.rect(fb, c.bg_control);
    }
    let fc = if f.file_menu { c.text_strong } else { c.text_secondary };
    p.text(fb.center().x, cy, "file", &TextStyle::sans(11.0, fc), Align::Center);
    p.vline(fb.x1 + 2.0, cy - 8.0, cy + 8.0, c.border_default);
    bar_button(p, th, tops[1].1, Icon::Folder, browsing.then_some(c.accent_primary), hover(tops[1].1));
    // tempo and metre
    let t = &f.transport;
    let bpm = f.doc.tempo_map().map(|m| m.bpm_at(t.playhead)).unwrap_or(120.0);
    let sig = f.doc.meter_map().map(|m| m.sig_at(t.playhead)).unwrap_or(sat_doc::sat_time::TimeSig::FOUR_FOUR);
    let (tempo, metre) = fields(r);
    field(p, th, tempo, &format!("{bpm:.2}"), "bpm", false);
    field(p, th, metre, &format!("{} / {}", sig.num, sig.den), "", false);
    let mb = metronome_button(r);
    bar_button(p, th, mb, Icon::Metronome, f.transport.metronome.then_some(c.accent_primary), hover(mb));
    bar_button(p, th, tops[2].1, Icon::Pulse, None, hover(tops[2].1));
    sep(p, tops[2].1.x1 + 8.0);
    // transport: position, play, stop, record, loop, loop length
    let (pos, looplen) = transport_fields(r);
    match t.count_in {
        Some(n) => field(p, th, pos, &format!("count in {n}"), "", true),
        None => field(p, th, pos, &format_pos(f.doc, t.playhead), "", t.playing),
    }
    let lp = f.doc.loop_range;
    for (b, br) in transport_buttons(r) {
        let (ic, on) = match b {
            TransportButton::Play => (Icon::Play, t.playing.then_some(c.accent_success)),
            TransportButton::Stop => (Icon::Stop, None),
            TransportButton::Record => (Icon::Record, t.recording.then_some(c.accent_danger)),
            TransportButton::Overdub => (Icon::Plus, t.overdub.then_some(c.accent_danger)),
            TransportButton::Loop => (Icon::Loop, lp.enabled.then_some(c.accent_primary)),
        };
        if b == TransportButton::Record && on.is_none() {
            if hover(br) {
                p.rect(br, c.bg_control);
            }
            icons::draw(p, ic, Rect::from_center_size(br.center(), (13.0, 13.0)), c.accent_danger.alpha(0.8));
        } else {
            bar_button(p, th, br, ic, on, hover(br));
        }
    }
    let bars = f.doc.meter_map().map_or(0.0, |m| {
        let a = m.bar_beat(lp.start);
        let b = m.bar_beat(lp.end);
        (b.bar - a.bar) as f64
    });
    let len = if bars >= 1.0 { format!("{bars:.0}") } else { "-".into() };
    field(p, th, looplen, &len, "bars", lp.enabled);
    // right: search, views, layout, edits, settings
    let search = search_box(r);
    p.rect(search, c.bg_base);
    p.rect_stroke_px(search, c.border_subtle);
    icons::draw(p, Icon::Search, Rect::new(search.x0 + 7.0, cy - 5.5, search.x0 + 18.0, cy + 5.5), c.text_secondary);
    let k = if cfg!(target_os = "macos") { "cmd k" } else { "ctrl k" };
    p.text(search.x1 - 7.0, cy, k, &TextStyle::mono(10.0, c.text_secondary), Align::Right);
    let active = match f.view {
        MainView::Arrange => ViewButton::Arrange,
        MainView::Grid(g) => match f.doc.zones.get(&g).map(|g| g.kind) {
            Some(ZoneKind::Instrument) => ViewButton::Instrument,
            Some(ZoneKind::Fx) => ViewButton::Fx,
            _ => ViewButton::SourceGrid,
        },
    };
    let views = view_buttons(r);
    sep(p, views[0].1.x0 - 6.0);
    for (b, br) in views {
        let ty = match b {
            ViewButton::Arrange => EditorType::Arrange,
            ViewButton::SourceGrid => EditorType::SourceGrid,
            ViewButton::Instrument => EditorType::InstrumentGrid,
            ViewButton::Fx => EditorType::FxGrid,
        };
        bar_button(p, th, br, ty.icon(), (b == active).then_some(c.accent_primary), hover(br));
        if b == ViewButton::Arrange {
            sep(p, br.x1 + 3.0);
        }
    }
    let docks = dock_buttons(r);
    sep(p, docks[0].1.x0 - 6.0);
    for (b, br) in docks {
        let on = match b {
            DockButton::Left => f.dock.side_open(Side::Left),
            DockButton::Panel => f.dock.zoom != Some(Zoom::Main) && f.dock.panel_open,
        };
        if hover(br) {
            p.rect(br, c.bg_control);
        }
        dock::draw_glyph(p, b, br.inset(-2.0), on, if on { c.text_strong } else { c.text_secondary });
    }
    sep(p, tops[3].1.x0 - 6.0);
    // MIDI map mode, a text button as Live's "MIDI" switch
    let mr = tops[3].1;
    let on = f.midi_map.is_some();
    if on {
        p.rect(mr, c.accent_primary.alpha(0.2));
    } else if hover(mr) {
        p.rect(mr, c.bg_control);
    }
    let ink = if on {
        c.accent_primary
    } else if hover(mr) {
        c.text_max
    } else {
        c.text_strong
    };
    p.text(mr.center().x, mr.center().y, "midi", &TextStyle::mono(11.0, ink), Align::Center);
    for (b, br) in &tops[4..] {
        let ic = match b {
            TopButton::Undo => Icon::Undo,
            TopButton::Redo => Icon::Redo,
            _ => Icon::Gear,
        };
        let open = *b == TopButton::Settings && f.settings.is_some();
        bar_button(p, th, *br, ic, open.then_some(c.accent_primary), hover(*br));
    }
}

/// Draws a whole frame of `w`×`h` logical pixels into `scene`.
pub fn draw(scene: &mut Scene, fonts: &mut Fonts, th: &Theme, f: &Frame<'_>, w: f64, h: f64) -> Drawn {
    let mut p = Painter { scene, fonts };
    let sl = ShellLayout::new(w, h, &f.dock);
    // the window shows through the gaps between areas as thin dividers
    p.rect(Rect::new(0.0, 0.0, w, h), th.c.bg_overlay);
    topbar(&mut p, th, f, sl.topbar);
    let al = ArrangeLayout::new(f.doc, f.arrange, sl.arrange);
    let mut gl = None;
    match f.view {
        _ if !sl.main_shown() => {}
        MainView::Grid(g) => {
            p.clip(sl.arrange, |p| {
                gl = grid::draw(
                    p,
                    th,
                    f.doc,
                    g,
                    f.grid,
                    f.arrange.selected_clip,
                    f.sounds,
                    f.plugins,
                    f.levels,
                    f.live_mods,
                    sl.arrange,
                )
            });
        }
        MainView::Arrange => {
            p.clip(sl.arrange, |p| arrange::draw(p, th, f.doc, f.arrange, &f.transport, f.sounds, f.session, &al));
            if f.session.any_launcher() {
                crate::session::draw_back(&mut p, th, sl.arrange);
            }
        }
    }
    if sl.main_shown() {
        crate::area::finish(&mut p, th, sl.arrange);
    }
    let mut ml = None;
    let mut mx = None;
    let mut rl = None;
    let mut ae = None;
    let mut au = None;
    let mut sg = None;
    let mut cg = None;
    let mut mc = None;
    let mut bk = None;
    let mut ol = None;
    let mut br = None;
    let on_screen = match f.view {
        MainView::Grid(g) => Some(g),
        MainView::Arrange => None,
    };
    if sl.panel.height() > 0.0 && !sl.panel_open() {
        // collapsed: the header, to click and bring it back
        p.clip(sl.panel, |p| {
            let (bar, x) = crate::panel::draw_bar(p, th, sl.panel, f.panel);
            let hint = if cfg!(target_os = "macos") { "cmd j: open" } else { "ctrl j: open" };
            p.text(x, bar.center().y, hint, &TextStyle::mono(11.0, th.c.text_secondary), Align::Left);
            dock::draw_panel_buttons(p, th, sl.panel, &f.dock);
        });
        crate::area::finish(&mut p, th, sl.panel);
    } else if sl.panel.height() > 0.0 {
        p.clip(sl.panel, |p| match f.panel {
            PanelView::Clip => {
                let clip = f.arrange.selected_clip;
                let audio = clip.filter(|c| f.doc.clips.get(c).is_some_and(|c| c.audio.is_some()));
                let auto = clip.filter(|c| f.doc.clips.get(c).is_some_and(|c| c.is_auto()));
                let pick = f.arrange.panel_source;
                match clip.and_then(|c| steps::source(f.doc, c, pick)).map(|(_, e)| e) {
                    _ if auto.is_some() => {
                        au = auto.and_then(|c| {
                            let active = f.auto_point;
                            crate::auto_edit::draw(p, th, f.doc, c, f.session, &f.transport, active, sl.panel)
                        })
                    }
                    _ if audio.is_some() => {
                        ae = audio.and_then(|c| crate::audio_edit::draw(p, th, f.doc, c, f.sounds, sl.panel))
                    }
                    Some(sat_modules::Editor::Euclid | sat_modules::Editor::Turing) => {
                        sg = steps::draw(p, th, f.doc, clip, pick, f.steps, &f.transport, sl.panel)
                    }
                    Some(sat_modules::Editor::Chords) => {
                        cg = crate::chords::draw(p, th, f.doc, clip, pick, f.chords, &f.transport, sl.panel)
                    }
                    _ => rl = piano_roll::draw(p, th, f.doc, clip, pick, f.roll, &f.transport, sl.panel),
                }
            }
            PanelView::Mixer => {
                ml = Some(mixer::draw(p, th, f.doc, f.arrange.selected_track, f.levels, f.mixer_scroll, sl.panel))
            }
            PanelView::Mods => {
                let t = f.arrange.selected_track;
                mx = Some(crate::mod_matrix::draw(p, th, f.doc, t, &f.matrix, f.grid, sl.panel))
            }
        });
        p.clip(sl.panel, |p| dock::draw_panel_buttons(p, th, sl.panel, &f.dock));
        crate::area::finish(&mut p, th, sl.panel);
    }
    for (side, r) in [(Side::Left, sl.left)] {
        let Some(r) = r else { continue };
        match f.dock.side_shows(side) {
            EditorType::Inspector => {
                let track = f.arrange.selected_track;
                let (scroll, folds) = (f.macro_scroll, f.macro_folds);
                p.clip(r, |p| {
                    mc = Some(crate::macros::draw(p, th, f.doc, track, on_screen, f.learn, scroll, folds, r))
                });
            }
            EditorType::Browser => {
                let track = f.arrange.selected_track.and_then(|t| f.doc.tracks.get(&t)).map(|t| t.name.as_str());
                p.clip(r, |p| br = Some(crate::browser::draw(p, th, f.browser, track, r)));
            }
            EditorType::Outliner => {
                let (folded, sel, scroll) = (&f.arrange.collapsed, f.arrange.selected_track, f.outline_scroll);
                p.clip(r, |p| ol = Some(crate::outliner::draw(p, th, f.doc, folded, sel, scroll, r)));
            }
            _ => p.clip(r, |p| bk = Some(crate::bank::draw(p, th, f.doc, f.bank, r))),
        }
        crate::area::finish(&mut p, th, r);
    }
    strips(&mut p, th, f, &sl);
    status_bar(&mut p, th, f, &sl);
    // the area with focus: where keys go
    if let Some(r) = sl.slot_rect(f.focus).filter(|r| r.height() > 0.0) {
        crate::area::focus(&mut p, th, r);
    }
    if let Some((clip, at, target)) = f.drag_clip {
        if let Some((r, ok)) = target {
            let col = if ok { th.c.accent_primary } else { th.c.accent_danger };
            p.rrect(r, 4.0, col.alpha(0.14));
            p.rrect_stroke(r.inset(-0.5), 4.0, 1.5, col);
        }
        let ghost =
            Rect::new(at.x - 20.0, at.y - 12.0, at.x - 20.0 + crate::bank::CARD_W, at.y - 12.0 + crate::bank::CARD_H);
        crate::bank::draw_card(&mut p, th, f.doc, clip, ghost, true);
    }
    let menu = f.menu.and_then(|slot| {
        let r = sl.slot_rect(slot).filter(|r| r.height() > 0.0)?;
        let ty = editor_in(f.doc, f.view, f.panel, &f.dock, slot);
        let m = crate::area::MenuLayout::new(slot, crate::area::pill_rect(r, ty), Rect::new(0.0, 0.0, w, h));
        crate::area::draw_menu(&mut p, th, &m, ty);
        Some(m)
    });
    let pl = f.palette.map(|v| crate::palette::draw(&mut p, th, f.doc, v, Rect::new(0.0, 0.0, w, h)));
    if let Some(m) = f.context {
        crate::context::draw(&mut p, th, m, f.pointer);
    }
    let st = f.settings.map(|v| crate::settings::draw(&mut p, th, v, Rect::new(0.0, 0.0, w, h)));
    Drawn {
        shell: sl,
        arrange: al,
        mixer: ml,
        matrix: mx,
        roll: rl,
        audio: ae,
        auto: au,
        steps: sg,
        chords: cg,
        grid: gl,
        macros: mc,
        palette: pl,
        bank: bk,
        outline: ol,
        browser: br,
        settings: st,
        menu,
    }
}

/// Draws the edge strips' icons, the open ones lit.
fn strips(p: &mut Painter<'_>, th: &Theme, f: &Frame<'_>, sl: &ShellLayout) {
    let c = &th.c;
    if sl.strip_left.width() < 8.0 {
        return;
    }
    p.rect(sl.strip_left, c.bg_base);
    let d = &f.dock;
    for (target, ty, r) in strip_buttons(sl) {
        let on = match target {
            StripTarget::Side(s) => d.side_open(s) && d.side_shows(s) == ty,
            StripTarget::Panel => sl.panel_open() && f.panel.editor() == ty,
        };
        if on {
            p.rrect(r, 6.0, c.bg_raised);
            let bar = Rect::new(r.x0 - 4.0, r.y0 + 6.0, r.x0 - 2.0, r.y1 - 6.0);
            p.rect(bar, c.accent_primary);
        }
        let col = if on { c.text_max } else { c.text_secondary };
        icons::draw(p, ty.icon(), Rect::from_center_size(r.center(), (15.0, 15.0)), col);
    }
    // a rule between the sidebar editors and the bottom panel's
    let y = strip_buttons(sl)
        .iter()
        .filter(|(t, _, _)| *t == StripTarget::Panel)
        .map(|(_, _, r)| r.y0)
        .fold(f64::MAX, f64::min);
    p.hline(sl.strip_left.x0 + 9.0, sl.strip_left.x1 - 9.0, y - 6.0, c.border_default);
}

/// What the status bar says about the area under the pointer.
fn hint(ty: EditorType) -> &'static str {
    match ty {
        EditorType::Arrange => {
            "drag clips (up or down to other tracks) · shift-click adds · drag empty space to select a range · ctrl e split · ctrl c / v · ctrl d duplicate · drag the loop brace · right-click for more"
        }
        EditorType::SourceGrid | EditorType::InstrumentGrid | EditorType::FxGrid => {
            "drag from an out port to an in port of the same colour · drag a wire off to unplug · delete removes a module"
        }
        EditorType::Clip => {
            "click to draw · drag to move, edges to resize · double-click deletes · ctrl wheel: zoom · alt wheel: row height · shift wheel: scroll"
        }
        EditorType::Mixer => {
            "drag faders and knobs · shift: fine · double-click resets · src / ins / fx open patch zones"
        }
        EditorType::Mods => {
            "drag depth · shift: fine · double-click resets · via scales by another output · click a head to sort"
        }
        EditorType::Bank => "drag a clip onto its lane or a slot · double-click places it at the playhead · + new clip",
        EditorType::Inspector => "drag a macro · learn maps the next touched parameter · click a heading to fold it",
        EditorType::Outliner => "click selects · double-click opens the track · chevrons fold groups · m / s",
        EditorType::Browser => "click the search field to type · double-click or + adds to the selected track",
    }
}

/// The status bar's detail-view selector at its right end, as in Live:
/// what the bottom panel shows.
pub fn status_tabs(sl: &ShellLayout) -> [(PanelView, Rect); 3] {
    let r = sl.status;
    let (y0, y1) = (r.y0 + 3.0, r.y1 - 3.0);
    let x1 = r.x1 - 6.0;
    [
        (PanelView::Clip, Rect::new(x1 - 168.0, y0, x1 - 112.0, y1)),
        (PanelView::Mixer, Rect::new(x1 - 112.0, y0, x1 - 56.0, y1)),
        (PanelView::Mods, Rect::new(x1 - 56.0, y0, x1, y1)),
    ]
}

/// Draws the status bar: hints for the area under the pointer, then the
/// project and the audio device.
fn status_bar(p: &mut Painter<'_>, th: &Theme, f: &Frame<'_>, sl: &ShellLayout) {
    let c = &th.c;
    let r = sl.status;
    p.rect(r, c.bg_base);
    p.hline(r.x0, r.x1, r.y0, c.border_subtle);
    let cy = r.center().y;
    let st = TextStyle::sans(11.0, c.text_secondary);
    let keys = "ctrl space maximize · ctrl j panel · ctrl k commands";
    // the detail view: what the bottom panel shows
    let tabs = status_tabs(sl);
    for (v, tr) in tabs {
        let on = sl.panel_open() && f.panel == v;
        if on {
            p.rect(tr, c.accent_primary.alpha(0.2));
        } else if tr.contains(f.pointer) {
            p.rect(tr, c.bg_control);
        }
        let col = if on { c.accent_primary } else { c.text_strong };
        icons::draw(p, v.editor().icon(), Rect::new(tr.x0 + 7.0, cy - 5.0, tr.x0 + 17.0, cy + 5.0), col);
        p.text(tr.x0 + 22.0, cy, v.editor().label(), &TextStyle::sans(11.0, col), Align::Left);
    }
    // the selected track, then the project and the device
    let mut rx = tabs[0].1.x0 - 12.0;
    if let Some(t) = f.arrange.selected_track.and_then(|t| f.doc.tracks.get(&t)) {
        let w = p.text(rx, cy, &t.name, &TextStyle::sans(11.0, c.text_strong), Align::Right);
        p.rect(Rect::new(rx - w - 14.0, cy - 4.0, rx - w - 6.0, cy + 4.0), th.track(t.color.0));
        rx -= w + 26.0;
        p.vline(rx + 6.0, cy - 6.0, cy + 6.0, c.border_default);
    }
    // the MIDI light, as in Live's top right
    if let Some(lit) = f.midi {
        let col = if lit { c.accent_primary } else { c.text_secondary };
        let w = p.text(rx, cy, "midi", &TextStyle::mono(10.0, col), Align::Right);
        let dot = Rect::new(rx - w - 12.0, cy - 3.0, rx - w - 6.0, cy + 3.0);
        p.rrect(dot, 3.0, if lit { c.accent_primary } else { c.border_default });
        rx -= w + 22.0;
        p.vline(rx + 6.0, cy - 6.0, cy + 6.0, c.border_default);
    }
    let edited = if f.edited { " •" } else { "" };
    let right = format!("{}{edited} · {} · {:.0}%", f.name, f.status, f.ui_scale * 100.0);
    let rw = p.text(rx, cy, &right, &st, Align::Right) + (r.x1 - rx) - 12.0;
    let slot = sl.slot_at(f.pointer).unwrap_or(f.focus);
    let ty = editor_in(f.doc, f.view, f.panel, &f.dock, slot);
    let x = r.x0 + 12.0;
    let label = if f.midi_map.is_some() { "midi map" } else { ty.label() };
    let lw = p.text(x, cy, label, &TextStyle::sans(11.0, c.accent_primary).medium(), Align::Left);
    let room = r.x1 - 24.0 - rw - (x + lw + 10.0);
    let text = match &f.midi_map {
        // map mode says what it waits for instead of the area's hints
        Some(Some(name)) => format!("{name} · move a knob or fader on your controller to map it · esc done"),
        Some(None) => "click a knob, fader or macro, then move a control on your controller · esc done".to_string(),
        None => format!("{} · {keys}", hint(ty)),
    };
    let st = if f.midi_map.is_some() { TextStyle::sans(11.0, c.text_strong) } else { st };
    p.text_fit(x + lw + 10.0, cy, &text, &st, room);
}

/// What the main view shows, as an editor type.
pub fn main_editor(doc: &Document, view: MainView) -> EditorType {
    match view {
        MainView::Arrange => EditorType::Arrange,
        MainView::Grid(g) => doc.zones.get(&g).map_or(EditorType::SourceGrid, |g| grid::editor_type(g.kind)),
    }
}

/// What the area `slot` shows.
pub fn editor_in(doc: &Document, view: MainView, panel: PanelView, d: &Dock, slot: Slot) -> EditorType {
    match slot {
        Slot::Main => main_editor(doc, view),
        Slot::Panel => panel.editor(),
        Slot::Left => d.side_shows(Side::Left),
    }
}

/// Which editor the bottom panel shows, for its height. Every editor
/// shares one height (the user's): each stretches to fill it, so resizing
/// the panel resizes them all together.
pub fn panel_kind(
    _doc: &Document,
    _panel: PanelView,
    _clip: Option<sat_doc::ClipId>,
    _pick: Option<sat_doc::ModuleId>,
) -> dock::PanelKind {
    dock::PanelKind::Tall
}
