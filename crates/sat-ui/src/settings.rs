//! The settings window: a floating panel over the app, in the manner of
//! Blender's preferences. Sections down the left, their settings on the
//! right. Changes take effect at once and are kept between runs.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_theme::{Look, Theme};
use vello::kurbo::{Point, Rect};

use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};

/// Width of the window.
pub const W: f64 = 680.0;
/// Height of the window.
pub const H: f64 = 440.0;
const NAV_W: f64 = 168.0;
const ROW_H: f64 = 40.0;
const TITLE_H: f64 = 44.0;

/// The window's sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    /// Scale and layout.
    #[default]
    Interface,
    /// The output device.
    Audio,
    /// MIDI controllers.
    Midi,
    /// Controller knobs mapped to values (MIDI map mode).
    Mappings,
    /// Metronome, count-in and how recording lands.
    Record,
    /// Snapping and note lengths.
    Editing,
    /// The keyboard shortcuts.
    Keys,
}

impl Section {
    /// Every section, in order.
    pub const ALL: [Section; 7] = [
        Section::Interface,
        Section::Audio,
        Section::Midi,
        Section::Mappings,
        Section::Record,
        Section::Editing,
        Section::Keys,
    ];

    /// Its name.
    pub fn label(self) -> &'static str {
        match self {
            Section::Interface => "interface",
            Section::Audio => "audio",
            Section::Midi => "midi",
            Section::Mappings => "mappings",
            Section::Record => "record",
            Section::Editing => "editing",
            Section::Keys => "keys",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Section::Interface => Icon::Panel,
            Section::Audio => Icon::Pulse,
            Section::Midi => Icon::Keys,
            Section::Mappings => Icon::Knob,
            Section::Record => Icon::Record,
            Section::Editing => Icon::Pencil,
            Section::Keys => Icon::Lines,
        }
    }
}

/// Interface scales offered as presets.
pub const SCALES: [f64; 5] = [0.8, 0.9, 1.0, 1.1, 1.25];

/// Arrangement snaps offered (`None` is off).
pub fn snaps() -> [(Option<Ticks>, &'static str); 5] {
    [
        (None, "off"),
        (Some(Ticks(PPQ / 4)), "1/16"),
        (Some(Ticks(PPQ)), "beat"),
        (Some(Ticks(PPQ * 4)), "bar"),
        (Some(Ticks(PPQ * 8)), "2 bars"),
    ]
}

/// Note lengths offered for drawing.
pub fn note_lengths() -> [(Ticks, &'static str); 4] {
    [(Ticks(PPQ / 8), "1/32"), (Ticks(PPQ / 4), "1/16"), (Ticks(PPQ / 2), "1/8"), (Ticks(PPQ), "1/4")]
}

/// What the window shows: its section and the values of every setting.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsView {
    /// The open section.
    pub section: Section,
    /// The theme.
    pub look: Look,
    /// The interface scale.
    pub ui_scale: f64,
    /// The arrangement's snap.
    pub snap: Option<Ticks>,
    /// The length a drawn note starts at.
    pub note_len: Ticks,
    /// Stopping returns the playhead to where play started.
    pub stop_returns: bool,
    /// The output device's name ("" when there is none).
    pub device: String,
    /// The output's sample rate in Hz.
    pub sample_rate: f64,
    /// The output's latency in ms.
    pub latency_ms: f64,
    /// How far delay compensation holds every track back: samples and ms.
    pub compensation: (usize, f64),
    /// The buffer asked for, in frames (`None`: the device's default).
    pub buffer: Option<u32>,
    /// The frames per callback the device settled on (0: unknown).
    pub frames: u32,
    /// Dropouts since the output opened.
    pub xruns: u32,
    /// The audio callback's load, 1.0 = its whole time budget.
    pub load: f32,
    /// The audio callback runs at real-time priority.
    pub realtime: bool,
    /// Threads the engine runs on, the audio thread included (`None`: auto).
    pub threads: Option<u8>,
    /// Threads it runs on now (0: no output).
    pub running_threads: usize,
    /// The MIDI inputs.
    pub midi: Vec<MidiPortView>,
    /// Why there is no MIDI at all ("" when there is).
    pub midi_error: String,
    /// The tracks MIDI input plays right now, by name.
    pub midi_targets: Vec<String>,
    /// Mapped controller knobs: the knob ("cc 21 · ch 1") and what it moves.
    pub mappings: Vec<(String, String)>,
    /// The metronome clicks while playing.
    pub metronome: bool,
    /// Its level in dB.
    pub click_db: i8,
    /// Bars of count-in before recording from a stop.
    pub count_in: u8,
    /// Record quantize grid.
    pub rec_quantize: Option<Ticks>,
    /// MIDI recording adds to the clips there.
    pub overdub: bool,
}

/// Metronome levels offered, in dB.
pub const CLICK_LEVELS: [i8; 4] = [-18, -12, -6, 0];

/// Count-in lengths offered, in bars (0: none).
pub const COUNT_INS: [u8; 4] = [0, 1, 2, 4];

/// Record quantize grids offered (`None`: as played).
pub fn rec_grids() -> [(Option<Ticks>, &'static str); 4] {
    [(None, "off"), (Some(Ticks(PPQ / 4)), "1/16"), (Some(Ticks(PPQ / 2)), "1/8"), (Some(Ticks(PPQ)), "1/4")]
}

/// A MIDI input as the settings window shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MidiPortView {
    /// Its name.
    pub label: String,
    /// Switched on.
    pub on: bool,
    /// Open and listening.
    pub open: bool,
    /// A message arrived just now.
    pub lit: bool,
    /// Why it could not be opened ("" if it could).
    pub error: String,
}

/// MIDI inputs the window lists; more are not shown.
pub const MAX_MIDI_ROWS: usize = 7;
/// Mappings the window lists; more are counted below them.
pub const MAX_MAP_ROWS: usize = 7;

/// Audio buffer sizes offered, in frames (`None`: the device's default).
pub const BUFFERS: [Option<u32>; 6] = [Some(128), Some(256), Some(512), Some(1024), Some(2048), None];

/// Engine thread counts offered, the audio thread included (`None`: auto).
pub const THREADS: [Option<u8>; 5] = [Some(1), Some(2), Some(4), Some(8), None];

/// What is under a point in the settings window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingsHit {
    /// A section in the list.
    Section(Section),
    /// A theme.
    Look(Look),
    /// An interface scale preset.
    Scale(f64),
    /// One scale step down.
    ScaleDown,
    /// One scale step up.
    ScaleUp,
    /// Put the sidebars and the panel back as they were.
    ResetLayout,
    /// An arrangement snap.
    Snap(Option<Ticks>),
    /// A note length for drawing.
    NoteLen(Ticks),
    /// What stopping does: return to where play started, or stay.
    StopReturns(bool),
    /// The audio buffer, in frames (`None`: the device's default).
    Buffer(Option<u32>),
    /// Threads the engine runs on (`None`: auto).
    Threads(Option<u8>),
    /// Switch MIDI input `0` on or off.
    MidiInput(usize, bool),
    /// Remove mapping `0`.
    Unmap(usize),
    /// The metronome on or off.
    Metronome(bool),
    /// The metronome level in dB.
    ClickDb(i8),
    /// Bars of count-in.
    CountIn(u8),
    /// The record quantize grid.
    RecQuantize(Option<Ticks>),
    /// MIDI recording overdubs (true) or replaces.
    Overdub(bool),
    /// The close button.
    Close,
    /// Somewhere in the window, on nothing.
    Inside,
    /// Outside the window: it closes.
    Outside,
}

/// The settings window's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsLayout {
    /// The window.
    pub rect: Rect,
    /// Its close button.
    pub close: Rect,
    /// Its sections.
    pub nav: Vec<(Section, Rect)>,
    /// Every control and what it does.
    pub controls: Vec<(SettingsHit, Rect)>,
    /// Rows: label, value note, y centre.
    rows: Vec<(&'static str, &'static str, f64)>,
}

/// One row of segmented buttons, right-aligned, each `w` wide.
fn segments<T: Copy>(x1: f64, cy: f64, w: f64, items: &[T]) -> Vec<(T, Rect)> {
    let n = items.len() as f64;
    let x0 = x1 - n * w;
    items
        .iter()
        .enumerate()
        .map(|(i, t)| (*t, Rect::new(x0 + i as f64 * w, cy - 12.0, x0 + (i as f64 + 1.0) * w, cy + 12.0)))
        .collect()
}

impl SettingsLayout {
    /// Lays the window out in the middle of `window`.
    pub fn new(view: &SettingsView, window: Rect) -> SettingsLayout {
        let c = window.center();
        let rect = Rect::new(c.x - W / 2.0, c.y - H / 2.0, c.x + W / 2.0, c.y + H / 2.0);
        let close = Rect::new(rect.x1 - 34.0, rect.y0 + 10.0, rect.x1 - 10.0, rect.y0 + 34.0);
        let nav = Section::ALL
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let y = rect.y0 + TITLE_H + 8.0 + i as f64 * 30.0;
                (*s, Rect::new(rect.x0 + 8.0, y, rect.x0 + NAV_W - 8.0, y + 26.0))
            })
            .collect();
        let x1 = rect.x1 - 24.0;
        let row = |i: usize| rect.y0 + TITLE_H + 8.0 + ROW_H / 2.0 + i as f64 * ROW_H;
        let mut controls = Vec::new();
        let mut rows = Vec::new();
        match view.section {
            Section::Interface => {
                rows.push(("theme", "", row(0)));
                for (l, r) in segments(x1, row(0), 84.0, &Look::ALL) {
                    controls.push((SettingsHit::Look(l), r));
                }
                rows.push(("interface scale", "ctrl = / ctrl - / ctrl 0", row(1)));
                let presets = segments(x1, row(1), 52.0, &SCALES);
                let x0 = presets[0].1.x0;
                for (s, r) in presets {
                    controls.push((SettingsHit::Scale(s), r));
                }
                let cy = row(1);
                controls.push((SettingsHit::ScaleUp, Rect::new(x0 - 32.0, cy - 12.0, x0 - 8.0, cy + 12.0)));
                controls.push((SettingsHit::ScaleDown, Rect::new(x0 - 60.0, cy - 12.0, x0 - 36.0, cy + 12.0)));
                rows.push(("layout", "sidebars, panel and sizes", row(2)));
                controls.push((SettingsHit::ResetLayout, Rect::new(x1 - 112.0, row(2) - 12.0, x1, row(2) + 12.0)));
            }
            Section::Audio => {
                rows.push(("output device", "", row(0)));
                rows.push(("sample rate", "", row(1)));
                rows.push(("audio buffer", "bigger is safer", row(2)));
                for (b, r) in segments(x1, row(2), 52.0, &BUFFERS) {
                    controls.push((SettingsHit::Buffer(b), r));
                }
                rows.push(("output latency", "", row(3)));
                rows.push(("dropouts", "since the output opened", row(4)));
                rows.push(("audio load", "", row(5)));
                rows.push(("engine threads", "tracks share out across cores", row(6)));
                for (t, r) in segments(x1, row(6), 52.0, &THREADS) {
                    controls.push((SettingsHit::Threads(t), r));
                }
                rows.push(("delay compensation", "tracks wait for the one that looks ahead", row(7)));
                rows.push(("", "", row(8)));
            }
            Section::Midi => {
                for (i, _) in view.midi.iter().enumerate().take(MAX_MIDI_ROWS) {
                    rows.push(("", "", row(i)));
                    for (on, r) in segments(x1, row(i), 46.0, &[true, false]) {
                        controls.push((SettingsHit::MidiInput(i, on), r));
                    }
                }
            }
            Section::Mappings => {
                for i in 0..view.mappings.len().min(MAX_MAP_ROWS) {
                    rows.push(("", "", row(i)));
                    controls.push((SettingsHit::Unmap(i), Rect::new(x1 - 64.0, row(i) - 12.0, x1, row(i) + 12.0)));
                }
            }
            Section::Record => {
                rows.push(("metronome", "c · right-click its button for these", row(0)));
                for (b, r) in segments(x1, row(0), 52.0, &[true, false]) {
                    controls.push((SettingsHit::Metronome(b), r));
                }
                rows.push(("metronome level", "", row(1)));
                for (d, r) in segments(x1, row(1), 52.0, &CLICK_LEVELS) {
                    controls.push((SettingsHit::ClickDb(d), r));
                }
                rows.push(("count-in", "when recording from a stop", row(2)));
                for (n, r) in segments(x1, row(2), 52.0, &COUNT_INS) {
                    controls.push((SettingsHit::CountIn(n), r));
                }
                rows.push(("record quantize", "snaps the notes you play", row(3)));
                for (q, r) in segments(x1, row(3), 52.0, &rec_grids().map(|(q, _)| q)) {
                    controls.push((SettingsHit::RecQuantize(q), r));
                }
                rows.push(("midi recording", "right-click record for these", row(4)));
                for (b, r) in segments(x1, row(4), 80.0, &[false, true]) {
                    controls.push((SettingsHit::Overdub(b), r));
                }
            }
            Section::Editing => {
                rows.push(("arrangement snap", "", row(0)));
                for (s, r) in segments(x1, row(0), 58.0, &snaps().map(|(s, _)| s)) {
                    controls.push((SettingsHit::Snap(s), r));
                }
                rows.push(("drawn note length", "until you touch a note", row(1)));
                for (l, r) in segments(x1, row(1), 58.0, &note_lengths().map(|(l, _)| l)) {
                    controls.push((SettingsHit::NoteLen(l), r));
                }
                rows.push(("when playback stops", "shift space does the other", row(2)));
                for (b, r) in segments(x1, row(2), 96.0, &[true, false]) {
                    controls.push((SettingsHit::StopReturns(b), r));
                }
            }
            Section::Keys => {}
        }
        SettingsLayout { rect, close, nav, controls, rows }
    }

    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> SettingsHit {
        if !self.rect.contains(pt) {
            return SettingsHit::Outside;
        }
        if self.close.contains(pt) {
            return SettingsHit::Close;
        }
        if let Some((s, _)) = self.nav.iter().find(|(_, r)| r.contains(pt)) {
            return SettingsHit::Section(*s);
        }
        self.controls.iter().find(|(_, r)| r.contains(pt)).map_or(SettingsHit::Inside, |(h, _)| *h)
    }
}

/// The shortcuts the keys section lists.
pub const KEYS: [(&str, &str); 27] = [
    ("space", "play / stop (shift: pause)"),
    ("r", "record"),
    ("c", "metronome"),
    ("ctrl m", "midi map mode"),
    ("l", "loop on / off"),
    ("ctrl k", "command palette"),
    ("1  3", "clip editor, mixer"),
    ("4", "patch / back to the song"),
    ("[  ]", "previous / next track"),
    ("tab", "clip editor / mixer"),
    ("ctrl j", "show / hide the panel"),
    ("ctrl b", "left sidebar"),
    ("ctrl space", "maximize the area"),
    ("ctrl =  -  0", "interface scale"),
    ("ctrl ,", "settings"),
    ("ctrl z", "undo (shift: redo)"),
    ("ctrl s", "save (shift: save as)"),
    ("ctrl o", "open"),
    ("ctrl n", "new project"),
    ("ctrl t", "add a track"),
    ("ctrl r", "export (shift: the loop)"),
    ("ctrl e", "split clips"),
    ("ctrl c  x  v", "copy, cut, paste clips"),
    ("ctrl d", "duplicate (shift: linked)"),
    ("m  s", "mute / solo the track"),
    ("delete", "remove the selection"),
    ("esc", "close menus and windows"),
];

fn label(view: &SettingsView, h: SettingsHit) -> (String, bool) {
    match h {
        SettingsHit::Look(l) => (l.label().into(), view.look == l),
        SettingsHit::Scale(s) => (format!("{:.0}%", s * 100.0), (view.ui_scale - s).abs() < 0.005),
        SettingsHit::ScaleDown => ("−".into(), false),
        SettingsHit::ScaleUp => ("+".into(), false),
        SettingsHit::ResetLayout => ("reset layout".into(), false),
        SettingsHit::Snap(s) => {
            let l = snaps().iter().find(|(x, _)| *x == s).map_or("", |(_, l)| *l);
            (l.into(), view.snap == s)
        }
        SettingsHit::NoteLen(n) => {
            let l = note_lengths().iter().find(|(x, _)| *x == n).map_or("", |(_, l)| *l);
            (l.into(), view.note_len == n)
        }
        SettingsHit::StopReturns(b) => ((if b { "back to start" } else { "stay" }).into(), view.stop_returns == b),
        SettingsHit::Buffer(b) => (b.map_or("auto".into(), |n| n.to_string()), view.buffer == b),
        SettingsHit::Threads(t) => (t.map_or("auto".into(), |n| n.to_string()), view.threads == t),
        SettingsHit::Metronome(b) => ((if b { "on" } else { "off" }).into(), view.metronome == b),
        SettingsHit::ClickDb(d) => (format!("{d} dB"), view.click_db == d),
        SettingsHit::CountIn(n) => {
            let l = match n {
                0 => "off".to_string(),
                1 => "1 bar".to_string(),
                n => format!("{n} bars"),
            };
            (l, view.count_in == n)
        }
        SettingsHit::RecQuantize(q) => {
            let l = rec_grids().iter().find(|(x, _)| *x == q).map_or("", |(_, l)| *l);
            (l.into(), view.rec_quantize == q)
        }
        SettingsHit::Overdub(b) => ((if b { "overdub" } else { "replace" }).into(), view.overdub == b),
        SettingsHit::MidiInput(i, on) => {
            ((if on { "on" } else { "off" }).into(), view.midi.get(i).is_some_and(|m| m.on == on))
        }
        SettingsHit::Unmap(_) => ("remove".into(), false),
        _ => (String::new(), false),
    }
}

/// Draws the window over everything (the app dims behind it) and returns
/// its layout.
pub fn draw(p: &mut Painter<'_>, th: &Theme, view: &SettingsView, window: Rect) -> SettingsLayout {
    let c = &th.c;
    let l = SettingsLayout::new(view, window);
    p.rect(window, sat_theme::Rgba::new(0, 0, 0, 110));
    let r = l.rect;
    p.rrect(r.inflate(1.0, 2.0), 10.0, sat_theme::Rgba::new(0, 0, 0, 60));
    p.rrect(r, 9.0, c.bg_surface);
    // the section list, a step darker
    let nav = Rect::new(r.x0, r.y0, r.x0 + NAV_W, r.y1);
    p.clip(r, |p| p.rect(nav, c.bg_base.mix(c.bg_surface, 0.5)));
    p.vline(nav.x1, r.y0, r.y1, c.border_subtle);
    p.rrect_stroke(r.inset(-0.5), 9.0, 1.0, c.border_strong);
    let cy = r.y0 + TITLE_H / 2.0;
    icons::draw(p, Icon::Gear, Rect::new(r.x0 + 14.0, cy - 7.0, r.x0 + 28.0, cy + 7.0), c.accent_primary);
    p.text(r.x0 + 36.0, cy, "settings", &TextStyle::sans(13.0, c.text_max).medium(), Align::Left);
    p.text(nav.x1 + 24.0, cy, view.section.label(), &TextStyle::sans(13.0, c.text_max).medium(), Align::Left);
    crate::area::icon_button(p, th, l.close, Icon::Close);
    p.hline(nav.x1, r.x1, r.y0 + TITLE_H, c.border_subtle);
    for (s, nr) in &l.nav {
        let on = *s == view.section;
        if on {
            p.rrect(*nr, crate::area::WIDGET_R, c.accent_primary_subtle);
        }
        let col = if on { c.accent_primary } else { c.text_strong };
        let ny = nr.center().y;
        icons::draw(p, s.icon(), Rect::new(nr.x0 + 8.0, ny - 6.0, nr.x0 + 20.0, ny + 6.0), col);
        p.text(nr.x0 + 30.0, ny, s.label(), &TextStyle::sans(12.0, col), Align::Left);
    }
    let x0 = nav.x1 + 24.0;
    let name = TextStyle::sans(12.0, c.text_strong);
    let small = TextStyle::sans(11.0, c.text_secondary);
    for (i, (lab, note, y)) in l.rows.iter().enumerate() {
        if i > 0 {
            p.hline(x0, r.x1 - 24.0, y - ROW_H / 2.0, c.border_subtle);
        }
        if note.is_empty() {
            p.text(x0, *y, lab, &name, Align::Left);
        } else {
            p.text(x0, y - 7.0, lab, &name, Align::Left);
            p.text(x0, y + 8.0, note, &small, Align::Left);
        }
    }
    let value = TextStyle::mono(11.5, c.text_max);
    let rx = r.x1 - 24.0;
    match view.section {
        Section::Audio => {
            let ys: Vec<f64> = l.rows.iter().map(|(_, _, y)| *y).collect();
            let dev = if view.device.is_empty() { "no output" } else { view.device.as_str() };
            let dw = (p.fonts.measure(dev, &value) as f64).min(280.0);
            p.text_fit(rx - dw, ys[0], dev, &value, 280.0);
            let sr = if view.sample_rate > 0.0 { format!("{:.0} Hz", view.sample_rate) } else { "-".into() };
            p.text(rx, ys[1], &sr, &value, Align::Right);
            let lat = if view.latency_ms > 0.0 { format!("{:.1} ms", view.latency_ms) } else { "-".into() };
            let lat = match (view.frames, view.sample_rate > 0.0) {
                (f, true) if f > 0 => {
                    format!("{lat} · buffer {f} frames, {:.1} ms", f as f64 / view.sample_rate * 1000.0)
                }
                _ => lat,
            };
            p.text(rx, ys[3], &lat, &value, Align::Right);
            let warn = TextStyle::mono(11.5, if view.xruns > 0 { c.accent_warning } else { c.text_max });
            p.text(rx, ys[4], &view.xruns.to_string(), &warn, Align::Right);
            let prio = if view.realtime { "real-time priority" } else { "normal priority" };
            let load = match view.running_threads {
                0 | 1 => format!("{:.0}% · {prio}", view.load * 100.0),
                n => format!("{:.0}% · {prio} · {n} threads", view.load * 100.0),
            };
            p.text(rx, ys[5], &load, &value, Align::Right);
            let comp = match view.compensation {
                (0, _) => "none needed".to_string(),
                (n, ms) => format!("{n} samples, {ms:.1} ms"),
            };
            p.text(rx, ys[7], &comp, &value, Align::Right);
            p.text(x0, ys[8], "the system's default output is used", &small, Align::Left);
        }
        Section::Midi => {
            let ys: Vec<f64> = l.rows.iter().map(|(_, _, y)| *y).collect();
            for (m, y) in view.midi.iter().zip(&ys) {
                // the activity light, then the name and what it is doing
                let dot = Rect::new(x0, y - 4.0, x0 + 8.0, y + 4.0);
                let lamp = if m.lit {
                    c.accent_primary
                } else if m.open {
                    c.accent_primary.alpha(0.25)
                } else {
                    c.border_default
                };
                p.rrect(dot, 4.0, lamp);
                let col = if m.on { c.text_strong } else { c.text_secondary };
                p.text_fit(x0 + 18.0, y - 7.0, &m.label, &TextStyle::sans(12.0, col), 300.0);
                let state = match (m.on, m.open, m.error.is_empty()) {
                    (false, _, _) => "off".to_string(),
                    (true, true, _) => "listening".to_string(),
                    (true, false, true) => "opening…".to_string(),
                    (true, false, false) => m.error.clone(),
                };
                let warn = m.on && !m.open && !m.error.is_empty();
                let st = TextStyle::sans(11.0, if warn { c.accent_warning } else { c.text_secondary });
                p.text_fit(x0 + 18.0, y + 8.0, &state, &st, 300.0);
            }
            let foot = r.y1 - 40.0;
            let note = if !view.midi_error.is_empty() {
                view.midi_error.clone()
            } else if view.midi.is_empty() {
                "no MIDI inputs: plug a controller in and it shows up here".to_string()
            } else {
                String::new()
            };
            if !note.is_empty() {
                let at = ys.last().map_or(r.y0 + TITLE_H + 8.0 + ROW_H / 2.0, |y| y + ROW_H);
                p.text_fit(x0, at, &note, &name, r.x1 - 24.0 - x0);
            }
            p.hline(x0, r.x1 - 24.0, foot - 14.0, c.border_subtle);
            let now = if view.midi_targets.is_empty() {
                "no track plays it now".to_string()
            } else {
                format!("now playing {}", view.midi_targets.join(", "))
            };
            p.text_fit(x0, foot - 2.0, &now, &name, r.x1 - 24.0 - x0);
            p.text_fit(
                x0,
                foot + 15.0,
                "the armed tracks play it, or the selected one when none is armed",
                &small,
                r.x1 - 24.0 - x0,
            );
        }
        Section::Mappings => {
            for ((knob, what), (_, _, y)) in view.mappings.iter().zip(&l.rows) {
                p.text(x0, *y, knob, &value, Align::Left);
                p.text_fit(x0 + 130.0, *y, what, &name, rx - 80.0 - (x0 + 130.0));
            }
            let more = view.mappings.len().saturating_sub(MAX_MAP_ROWS);
            let foot = r.y1 - 40.0;
            if view.mappings.is_empty() {
                let y = r.y0 + TITLE_H + 8.0 + ROW_H / 2.0;
                p.text_fit(x0, y, "no knobs mapped yet", &name, rx - x0);
            } else if more > 0 {
                p.text(x0, foot - 30.0, &format!("and {more} more"), &small, Align::Left);
            }
            p.hline(x0, rx, foot - 14.0, c.border_subtle);
            p.text_fit(x0, foot - 2.0, "ctrl m or the midi button turns on map mode", &name, rx - x0);
            p.text_fit(
                x0,
                foot + 15.0,
                "click a knob, fader or macro, then move a control on your controller",
                &small,
                rx - x0,
            );
        }
        Section::Keys => {
            let top = r.y0 + TITLE_H + 16.0;
            let col_w = (r.x1 - 24.0 - x0) / 2.0;
            let per = KEYS.len().div_ceil(2);
            for (i, (k, what)) in KEYS.iter().enumerate() {
                let x = x0 + (i / per) as f64 * col_w;
                let y = top + (i % per) as f64 * 31.0 + 10.0;
                let kw = (k.chars().count() as f64 * 6.9 + 14.0).max(30.0);
                let kr = Rect::new(x, y - 10.0, x + kw, y + 10.0);
                crate::area::widget(p, th, kr, false);
                p.text(kr.center().x, y, k, &TextStyle::mono(10.5, c.text_max), Align::Center);
                p.text_fit(x + kw + 10.0, y, what, &name, col_w - kw - 18.0);
            }
        }
        _ => {}
    }
    for (h, cr) in &l.controls {
        let (text, on) = label(view, *h);
        crate::area::button(p, th, *cr, &text, on);
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(section: Section) -> SettingsView {
        SettingsView {
            section,
            look: Look::default(),
            ui_scale: 0.9,
            snap: Some(Ticks(PPQ)),
            stop_returns: true,
            note_len: Ticks(PPQ / 4),
            device: "out".into(),
            sample_rate: 48000.0,
            latency_ms: 5.0,
            compensation: (72, 1.5),
            buffer: Some(1024),
            frames: 1024,
            xruns: 0,
            load: 0.1,
            realtime: false,
            threads: None,
            running_threads: 3,
            midi: vec![
                MidiPortView { label: "keys".into(), on: true, open: true, lit: true, error: String::new() },
                MidiPortView { label: "through".into(), on: false, ..Default::default() },
            ],
            midi_error: String::new(),
            midi_targets: vec!["lead".into()],
            mappings: vec![("cc 21 · ch 1".into(), "lead · cutoff".into())],
            metronome: false,
            click_db: -6,
            count_in: 1,
            rec_quantize: None,
            overdub: false,
        }
    }

    #[test]
    fn every_control_hits_and_the_outside_closes() {
        let window = Rect::new(0.0, 0.0, 1440.0, 900.0);
        for s in Section::ALL {
            let l = SettingsLayout::new(&view(s), window);
            assert_eq!(l.hit(l.nav[1].1.center()), SettingsHit::Section(Section::Audio));
            for (h, r) in &l.controls {
                assert_eq!(l.hit(r.center()), *h, "{s:?}");
                assert!(l.rect.contains(r.origin()), "{h:?} inside the window");
            }
            assert_eq!(l.hit(Point::new(5.0, 5.0)), SettingsHit::Outside);
            assert_eq!(l.hit(l.close.center()), SettingsHit::Close);
        }
        let ui = SettingsLayout::new(&view(Section::Interface), window);
        assert!(ui.controls.iter().any(|(h, _)| *h == SettingsHit::Scale(1.25)));
        let midi = SettingsLayout::new(&view(Section::Midi), window);
        assert!(midi.controls.iter().any(|(h, _)| *h == SettingsHit::MidiInput(1, true)));
        assert_eq!(midi.controls.len(), 4, "on and off per input");
    }
}
