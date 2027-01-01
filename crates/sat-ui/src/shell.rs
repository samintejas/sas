//! The app shell: top bar, the main view, and the docked areas around it
//! (bottom panel, left and right sidebars; see [`crate::dock`]).

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Document, ZoneId};
use sat_modules::shared::{Place, Sort};
use sat_theme::{Rgba, Theme};
use vello::Scene;
use vello::kurbo::{Point, Rect};

use crate::area::Slot;
use crate::arrange::{self, ArrangeLayout, ArrangeState, TransportView};
use crate::clip_card::{CARD_H, CARD_W, draw_card};
use crate::dock::{self, Dock, GAP, GRAB, Handle, Side, Zoom};
use crate::icons::{self, Icon};
use crate::mixer::{self, Levels, MixerLayout};
use crate::paint::{Align, Fonts, Painter, TextStyle};
use crate::panel::PanelView;
use crate::patch::{self, PatchLayout, PatchView};
use crate::piano_roll::{self, RollGeom, RollView};
use crate::steps::{self, StepGeom, StepView};

/// Height of the top bar.
pub const TOPBAR_H: f64 = 34.0;
/// Height of the bar along the bottom.
pub const STATUS_H: f64 = 24.0;

/// What the main area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainView {
    /// The arrangement.
    #[default]
    Arrange,
    /// One of a track's grids.
    Grid(ZoneId),
}

/// The top bar's buttons beside the transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopButton {
    /// Show or hide the left sidebar.
    Side,
    /// The File menu: new, open, open recent, save, save as, export.
    File,
    /// Find or add: the command palette.
    Find,
    /// The settings window.
    Settings,
}

/// Height of a control in the top bar.
const CTRL_H: f64 = 24.0;

fn ctrl(cy: f64, x0: f64, x1: f64) -> Rect {
    Rect::new(x0, cy - CTRL_H / 2.0, x1, cy + CTRL_H / 2.0)
}

/// Where the top bar's buttons beside the transport are.
pub fn top_buttons(topbar: Rect) -> [(TopButton, Rect); 4] {
    let cy = topbar.center().y;
    let (x0, x1) = (topbar.x0 + 5.0, topbar.x1 - 5.0);
    [
        (TopButton::Side, ctrl(cy, x0, x0 + 28.0)),
        (TopButton::File, ctrl(cy, x0 + 30.0, x0 + 66.0)),
        (TopButton::Find, ctrl(cy, x1 - 58.0, x1 - 30.0)),
        (TopButton::Settings, ctrl(cy, x1 - 28.0, x1)),
    ]
}

/// A transport button in the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportButton {
    /// Play or pause.
    Play,
    /// Stop (and back to the start when stopped).
    Stop,
    /// Record onto the armed tracks.
    Record,
    /// Loop on or off.
    Loop,
    /// The metronome on or off.
    Metronome,
}

/// The middle of the top bar: the transport buttons, the position, then
/// tempo, metre and metronome, centred as one group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transport {
    /// The buttons.
    pub buttons: [(TransportButton, Rect); 5],
    /// The song position.
    pub pos: Rect,
    /// The tempo: drag it up or down.
    pub tempo: Rect,
    /// The metre.
    pub metre: Rect,
}

/// Lays out the middle of the top bar.
pub fn transport(topbar: Rect) -> Transport {
    use TransportButton::*;
    let cy = topbar.center().y;
    // four buttons, the position, tempo, metre, metronome
    let w = 4.0 * 30.0 + 124.0 + 88.0 + 40.0 + 30.0;
    let x = (topbar.center().x - w / 2.0).round();
    let b = |i: f64| ctrl(cy, x + i * 30.0, x + i * 30.0 + 28.0);
    let pos = ctrl(cy, x + 126.0, x + 238.0);
    let tempo = ctrl(cy, pos.x1 + 6.0, pos.x1 + 94.0);
    let metre = ctrl(cy, tempo.x1, tempo.x1 + 40.0);
    let met = ctrl(cy, metre.x1 + 2.0, metre.x1 + 30.0);
    Transport {
        buttons: [(Play, b(0.0)), (Stop, b(1.0)), (Record, b(2.0)), (Loop, b(3.0)), (Metronome, met)],
        pos,
        tempo,
        metre,
    }
}

/// The song's scale and groove, right of the transport: an icon and a name
/// each, as wide as the name. They make way for the buttons at the end in a
/// narrow window.
pub fn song_settings(topbar: Rect, doc: &Document) -> Vec<(Sort, Rect)> {
    let cy = topbar.center().y;
    let mut x = transport(topbar).buttons[4].1.x1 + 10.0;
    let end = top_buttons(topbar)[2].1.x0 - 8.0;
    let mut out = Vec::new();
    for sort in [Sort::Scale, Sort::Groove] {
        // the font is as wide for every letter
        let w = SETTING_TEXT + setting_name(doc, sort).chars().count().min(16) as f64 * 7.2 + 8.0;
        if x + w > end {
            break;
        }
        out.push((sort, ctrl(cy, x, x + w)));
        x += w + 2.0;
    }
    out
}

/// Where the name starts in one of [`song_settings`], after its icon.
const SETTING_TEXT: f64 = 27.0;

/// What the top bar calls the song's scale or groove.
fn setting_name(doc: &Document, sort: Sort) -> String {
    match sort {
        Sort::Scale => sat_modules::shared::key_label(doc.key),
        Sort::Groove => sat_modules::groove::of_song(doc).name,
    }
}

/// A clip dragged out of a launcher slot or the arrangement: the clip, the pointer, and where it
/// would land (and whether it can).
pub type DragClip = (sat_doc::ClipId, vello::kurbo::Point, Option<(Rect, bool)>);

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
    /// The card open over the window: a clip's settings, or what
    /// modulates a knob.
    pub pop: Option<crate::pop::PopView>,
    /// The pointer, for the status bar's hints.
    pub pointer: Point,
    /// The audio device, for the status bar.
    pub status: &'a str,
    /// What is being rendered in the background, if anything, and how far
    /// it is (0–1).
    pub job: Option<(&'a str, f32)>,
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
    /// The quick-tweak panel's scroll, folds and what is typed in it.
    pub quick: &'a crate::quick::QuickView,
    /// Horizontal scroll of the mixer.
    pub mixer_scroll: f64,
    /// Meter levels per track.
    pub levels: &'a Levels,
    /// Modulated knobs' live positions, for the patch view.
    pub live_mods: &'a patch::LiveMods,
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
    pub grid: &'a PatchView,
    /// Macro learn mode is on.
    pub learn: bool,
    /// The decoded sounds samplers play.
    pub sounds: &'a sat_disk::Pool,
    /// The plugins plugin modules host.
    pub plugins: &'a crate::patch::PluginViews,
    /// What the session is playing.
    pub session: &'a crate::session::SessionView,
    /// The command palette, when open.
    pub palette: Option<&'a crate::palette::PaletteView>,
    /// The browser's search, folds and selection.
    pub browser: &'a crate::browser::BrowserView,
    /// The settings window, when open.
    pub settings: Option<&'a crate::settings::SettingsView>,
    /// The File menu is open.
    pub file_menu: bool,
    /// A clip dragged out of a launcher slot or the arrangement: the clip, the pointer, and where it
    /// would land (and whether it can).
    pub drag_clip: Option<DragClip>,
    /// Something dragged out of the browser.
    pub drag_item: Option<crate::browser::DragItem>,
    /// The automation clip editor's point being dragged.
    pub auto_point: Option<usize>,
    /// Whether stretched audio is still being rendered.
    pub stretching: bool,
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
    /// The quick-tweak cards, when the panel shows them.
    pub quick: Option<crate::quick::QuickLayout>,
    /// The clip panel, when it shows a clip.
    pub roll: Option<RollGeom>,
    /// The audio clip editor, when the selected clip is an audio clip.
    pub audio: Option<crate::audio_edit::AudioEditLayout>,
    /// The automation clip editor, when the selected clip is one.
    pub auto: Option<crate::auto_edit::AutoEditLayout>,
    /// The step editor, when the clip's source is a euclid.
    pub steps: Option<StepGeom>,
    /// The chord builder's editor, when the clip's source is one.
    pub chords: Option<crate::chords::ChordGeom>,
    /// The source grid, when shown.
    pub grid: Option<PatchLayout>,
    /// The card open over the window.
    pub pop: Option<crate::pop::PopLayout>,
    /// The command palette, when open.
    pub palette: Option<crate::palette::PaletteLayout>,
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
    /// Bottom panel; zero height when closed or while the main view is zoomed.
    pub panel: Rect,
    /// Left sidebar (the browser), when it shows.
    pub left: Option<Rect>,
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
        let (y0, y1) = (TOPBAR_H, status.y0);
        let (x0, x1) = (0.0, w);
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
                    dock.panel_h.min(y1 - y0 - dock::MAIN_MIN).max(crate::panel::TABS_H * 2.0)
                } else {
                    0.0
                };
                let panel = Rect::new(cx0, y1 - ph, cx1, y1);
                let gap = if ph > 0.0 { GAP } else { 0.0 };
                (Rect::new(cx0, y0, cx1, panel.y0 - gap), panel)
            }
        };
        ShellLayout { topbar, arrange, panel, left, status, dock: *dock }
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

/// A bare top-bar button: its icon alone, in a wash under the pointer.
fn bar_button(p: &mut Painter<'_>, th: &Theme, r: Rect, icon: Icon, ink: Rgba, hover: bool) {
    let c = &th.c;
    if hover {
        p.rrect(r, 3.0, c.bg_hover);
    }
    icons::draw(p, icon, Rect::from_center_size(r.center(), (15.0, 15.0)), ink);
}

/// The top bar: sidebar and file on the left, the transport and a large
/// song position in the middle, find and settings on the right. No frames.
fn topbar(p: &mut Painter<'_>, th: &Theme, f: &Frame<'_>, r: Rect) {
    let c = &th.c;
    p.rect(r, c.bg_surface);
    p.hline(r.x0, r.x1, r.y1 - 1.0, c.border_default);
    let cy = r.center().y;
    let hover = |b: Rect| b.contains(f.pointer);
    for (b, br) in top_buttons(r) {
        match b {
            TopButton::Side => {
                let on = f.dock.side_open(Side::Left);
                if hover(br) {
                    p.rrect(br, 3.0, c.bg_hover);
                }
                dock::draw_glyph(p, br, on, if on { c.text_strong } else { c.text_secondary });
            }
            TopButton::File => {
                if hover(br) || f.file_menu {
                    p.rrect(br, 3.0, c.bg_hover);
                }
                p.text(br.center().x, cy, "file", &TextStyle::sans(12.0, c.text_strong), Align::Center);
            }
            TopButton::Find => bar_button(p, th, br, Icon::Search, c.text_primary, hover(br)),
            TopButton::Settings => {
                let ink = if f.settings.is_some() { c.accent_primary } else { c.text_primary };
                bar_button(p, th, br, Icon::Settings, ink, hover(br));
            }
        }
    }
    let t = &f.transport;
    let l = transport(r);
    for (b, br) in l.buttons {
        let (ic, ink) = match b {
            TransportButton::Play => (Icon::Play, if t.playing { c.accent_success } else { c.text_strong }),
            TransportButton::Stop => (Icon::Stop, c.text_strong),
            TransportButton::Record => (Icon::Record, if t.recording { c.accent_danger } else { c.text_primary }),
            TransportButton::Loop => {
                (Icon::Loop, if f.doc.loop_range.enabled { c.accent_primary } else { c.text_disabled })
            }
            TransportButton::Metronome => {
                (Icon::Metronome, if t.metronome { c.accent_primary } else { c.text_disabled })
            }
        };
        bar_button(p, th, br, ic, ink, hover(br));
    }
    // overdub: a small plus by the record dot
    if t.overdub {
        let b = l.buttons[2].1;
        let r = Rect::new(b.x1 - 10.0, b.y0 + 3.0, b.x1 - 2.0, b.y0 + 11.0);
        icons::draw(p, Icon::Plus, r, c.accent_danger);
    }
    match t.count_in {
        Some(n) => {
            let st = TextStyle::mono(13.0, c.accent_danger).medium();
            p.text(l.pos.center().x, cy, &format!("count in {n}"), &st, Align::Center);
        }
        None => {
            let st = TextStyle::mono(18.0, c.text_max).medium();
            p.text(l.pos.center().x, cy, &format_pos(f.doc, t.playhead), &st, Align::Center);
        }
    }
    let bpm = f.doc.tempo_map().map(|m| m.bpm_at(t.playhead)).unwrap_or(120.0);
    let sig = f.doc.meter_map().map(|m| m.sig_at(t.playhead)).unwrap_or(sat_doc::sat_time::TimeSig::FOUR_FOUR);
    if hover(l.tempo) {
        p.rrect(l.tempo, 3.0, c.bg_hover);
    }
    let uw = p.text(l.tempo.x1 - 8.0, cy, "bpm", &TextStyle::mono(11.0, c.text_secondary), Align::Right);
    let st = TextStyle::mono(13.0, c.text_strong);
    p.text(l.tempo.x1 - 14.0 - uw, cy, &format!("{bpm:.2}"), &st, Align::Right);
    if hover(l.metre) {
        p.rrect(l.metre, 3.0, c.bg_hover);
    }
    p.text(l.metre.center().x, cy, &format!("{}/{}", sig.num, sig.den), &st, Align::Center);
    for (sort, br) in song_settings(r, f.doc) {
        let open = matches!(f.pop, Some(crate::pop::PopView { what: crate::pop::Pop::Setting(Place::Shared(s, _)), .. }) if s == sort);
        if hover(br) || open {
            p.rrect(br, 3.0, c.bg_hover);
        }
        let name = setting_name(f.doc, sort);
        // a scale of every note and a straight groove do nothing: dim, as a
        // switch that is off
        let (icon, idle) = match sort {
            Sort::Scale => (Icon::Scale, f.doc.key.scale == 0),
            Sort::Groove => (Icon::Groove, name == "straight"),
        };
        let ink = if idle { c.text_disabled } else { c.text_strong };
        icons::draw(p, icon, Rect::from_center_size(Point::new(br.x0 + 14.0, cy), (15.0, 15.0)), ink);
        let ink = if idle { c.text_secondary } else { c.text_strong };
        p.text_fit(br.x0 + SETTING_TEXT, cy, &name, &TextStyle::mono(12.0, ink), br.width() - SETTING_TEXT - 4.0);
    }
}

/// Draws a whole frame of `w`×`h` logical pixels into `scene`.
pub fn draw(scene: &mut Scene, fonts: &mut Fonts, th: &Theme, f: &Frame<'_>, w: f64, h: f64) -> Drawn {
    let mut p = Painter { scene, fonts };
    let sl = ShellLayout::new(w, h, &f.dock);
    // the window shows through the gaps between areas as hairlines
    p.rect(Rect::new(0.0, 0.0, w, h), th.c.border_default);
    topbar(&mut p, th, f, sl.topbar);
    let al = ArrangeLayout::new(f.doc, f.arrange, sl.arrange);
    let mut gl = None;
    match f.view {
        _ if !sl.main_shown() => {}
        MainView::Grid(g) => {
            // nothing in the patch is under a pointer that is over a menu
            let over = f.context.is_some() || f.pop.is_some() || f.palette.is_some() || f.settings.is_some();
            let pointer = if over { Point::new(-1.0, -1.0) } else { f.pointer };
            p.clip(sl.arrange, |p| {
                gl = patch::draw(
                    p,
                    th,
                    f.doc,
                    g,
                    f.grid,
                    f.arrange,
                    f.sounds,
                    f.plugins,
                    f.live_mods,
                    pointer,
                    sl.arrange,
                )
            });
        }
        MainView::Arrange => {
            p.clip(sl.arrange, |p| {
                arrange::draw(p, th, f.doc, f.arrange, &f.transport, f.sounds, f.session, f.levels, &al)
            });
        }
    }
    let mut ml = None;
    let mut ql = None;
    let mut rl = None;
    let mut ae = None;
    let mut au = None;
    let mut sg = None;
    let mut cg = None;
    let mut br = None;
    if sl.panel.height() > 0.0 {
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
                            let z = f.roll.stretch;
                            crate::auto_edit::draw(p, th, f.doc, c, z, f.session, &f.transport, active, sl.panel)
                        })
                    }
                    _ if audio.is_some() => {
                        ae = audio.and_then(|c| {
                            crate::audio_edit::draw(p, th, f.doc, c, f.roll.stretch, f.sounds, f.stretching, sl.panel)
                        })
                    }
                    Some(sat_modules::Editor::Euclid | sat_modules::Editor::Turing) => {
                        sg = steps::draw(p, th, f.doc, clip, pick, f.steps, &f.transport, f.live_mods, sl.panel)
                    }
                    Some(sat_modules::Editor::Chords) => {
                        cg =
                            crate::chords::draw(p, th, f.doc, clip, pick, f.chords, &f.transport, f.live_mods, sl.panel)
                    }
                    _ => rl = piano_roll::draw(p, th, f.doc, clip, pick, f.roll, &f.transport, sl.panel),
                }
            }
            PanelView::Quick => {
                let track = f.arrange.selected_track;
                let (clip, live) = (f.arrange.selected_clip, f.live_mods);
                ql = Some(crate::quick::draw(p, th, f.doc, track, f.quick, f.learn, live, clip, f.pointer, sl.panel))
            }
            PanelView::Mixer => {
                let (track, folded) = (f.arrange.selected_track, &f.arrange.collapsed);
                ml = Some(mixer::draw(p, th, f.doc, track, f.levels, f.mixer_scroll, folded, sl.panel))
            }
        });
    }
    if let Some(r) = sl.left {
        p.clip(r, |p| br = Some(crate::browser::draw(p, th, f.doc, f.sounds, f.browser, r)));
    }
    status_bar(&mut p, th, f, &sl);
    if let Some((clip, at, target)) = f.drag_clip {
        if let Some((r, ok)) = target {
            let col = if ok { th.c.accent_primary } else { th.c.accent_danger };
            p.rrect(r, 4.0, col.alpha(0.14));
            p.rrect_stroke(r.inset(-0.5), 4.0, 1.5, col);
        }
        let ghost = Rect::new(at.x - 20.0, at.y - 12.0, at.x - 20.0 + CARD_W, at.y - 12.0 + CARD_H);
        draw_card(&mut p, th, f.doc, clip, ghost);
    }
    if let Some(d) = &f.drag_item {
        crate::browser::draw_drag(&mut p, th, d);
    }
    let pl = f.palette.map(|v| crate::palette::draw(&mut p, th, f.doc, v, Rect::new(0.0, 0.0, w, h)));
    let window = Rect::new(0.0, 0.0, w, h);
    let pop = f.pop.and_then(|v| crate::pop::layout(f.doc, &v, f.arrange.panel_source, window));
    if let Some(l) = &pop {
        crate::pop::draw(&mut p, th, f.doc, f.arrange, l, f.pointer);
    }
    if let Some(m) = f.context {
        crate::context::draw(&mut p, th, m, f.pointer);
    }
    let st = f.settings.map(|v| crate::settings::draw(&mut p, th, v, Rect::new(0.0, 0.0, w, h)));
    Drawn {
        shell: sl,
        arrange: al,
        mixer: ml,
        quick: ql,
        roll: rl,
        audio: ae,
        auto: au,
        steps: sg,
        chords: cg,
        grid: gl,
        pop,
        palette: pl,
        browser: br,
        settings: st,
    }
}

/// A button at the right end of the bottom bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomButton {
    /// Show an editor in the bottom panel, or close it when it shows there.
    Show(PanelView),
    /// Open the selected track's patch, or go back to the song.
    Patch,
}

/// Where the bottom bar's buttons are: what the panel shows, then the
/// expand icon in the corner. Notes are edited in the patch, so the clip
/// button only shows with one open.
pub fn bottom_buttons(sl: &ShellLayout, in_patch: bool) -> Vec<(BottomButton, Rect)> {
    let r = sl.status;
    let x = r.x1 - 34.0;
    let at = |a: f64, b: f64| Rect::new(x - a, r.y0 + 1.0, x - b, r.y1);
    let mut v = Vec::with_capacity(4);
    if in_patch {
        v.push((BottomButton::Show(PanelView::Clip), at(218.0, 152.0)));
    }
    v.push((BottomButton::Show(PanelView::Quick), at(152.0, 76.0)));
    v.push((BottomButton::Show(PanelView::Mixer), at(76.0, 0.0)));
    v.push((BottomButton::Patch, at(0.0, -34.0)));
    v
}

/// The cross in the bottom bar that stops what is being rendered in the
/// background, while something is.
pub fn job_cancel(sl: &ShellLayout) -> Rect {
    let r = sl.status;
    Rect::new(r.x0 + 4.0, r.y0 + 1.0, r.x0 + 26.0, r.y1)
}

/// Draws the bottom bar: the project and the audio device on the left (map
/// mode says what it waits for there), what the panel shows on the right.
fn status_bar(p: &mut Painter<'_>, th: &Theme, f: &Frame<'_>, sl: &ShellLayout) {
    let c = &th.c;
    let r = sl.status;
    p.rect(r, c.bg_surface);
    p.hline(r.x0, r.x1, r.y0, c.border_default);
    let cy = r.center().y + 0.5;
    let buttons = bottom_buttons(sl, matches!(f.view, MainView::Grid(_)));
    for &(b, br) in &buttons {
        let on = match b {
            BottomButton::Show(v) => sl.panel_open() && f.panel == v,
            BottomButton::Patch => matches!(f.view, MainView::Grid(_)),
        };
        if on {
            p.rect(br, c.bg_press);
        } else if br.contains(f.pointer) {
            p.rect(br, c.bg_hover);
        }
        let ink = if on { c.accent_primary } else { c.text_strong };
        match b {
            BottomButton::Show(v) => {
                icons::draw(p, v.editor().icon(), Rect::new(br.x0 + 11.0, cy - 6.0, br.x0 + 23.0, cy + 6.0), ink);
                p.text(br.x0 + 28.0, cy, v.editor().label(), &TextStyle::sans(12.0, ink), Align::Left);
            }
            BottomButton::Patch => icons::draw(p, Icon::Expand, Rect::from_center_size(br.center(), (14.0, 14.0)), ink),
        }
    }
    let mut x = r.x0 + 10.0;
    let mut x1 = buttons[0].1.x0 - 12.0;
    if let Some((what, done)) = f.job {
        let b = job_cancel(sl);
        let hot = b.contains(f.pointer);
        if hot {
            p.rect(b, c.bg_hover);
        }
        let ink = if hot { c.text_strong } else { c.text_secondary };
        icons::draw(p, Icon::Close, Rect::from_center_size(b.center(), (10.0, 10.0)), ink);
        let text = if hot { format!("stop {what}") } else { format!("{what} {:.0}%", done * 100.0) };
        x = b.x1 + 4.0;
        // the line under it grows as it goes
        let w = p.text(x, cy, &text, &TextStyle::mono(11.0, c.text_strong), Align::Left);
        p.rect(Rect::new(r.x0, r.y1 - 2.0, r.x0 + (x + w - r.x0) * done as f64, r.y1), c.accent_primary);
        x += w + 16.0;
    }
    // the MIDI light
    if let Some(lit) = f.midi {
        let col = if lit { c.accent_primary } else { c.text_secondary };
        let w = p.text(x1, cy, "midi", &TextStyle::mono(11.0, col), Align::Right);
        let dot = Rect::new(x1 - w - 12.0, cy - 3.0, x1 - w - 6.0, cy + 3.0);
        p.rrect(dot, 3.0, if lit { c.accent_primary } else { c.border_strong });
        x1 -= w + 24.0;
    }
    let small = TextStyle::mono(11.0, c.text_secondary);
    match &f.midi_map {
        Some(picked) => {
            let label = TextStyle::sans(12.0, c.accent_primary).medium();
            x += p.text(x, cy, "midi map", &label, Align::Left) + 10.0;
            let text = match picked {
                Some(name) => format!("{name} · move a knob or fader on your controller to map it · esc done"),
                None => "click a knob, fader or macro, then move a control on your controller · esc done".into(),
            };
            p.text_fit(x, cy, &text, &TextStyle::sans(12.0, c.text_strong), x1 - x);
        }
        None => {
            let edited = if f.edited { " •" } else { "" };
            p.text_fit(x, cy, &format!("{}{edited} · {}", f.name, f.status), &small, x1 - x);
        }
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
