//! The mixer: one strip per track, group, return and master, in the bottom panel.
//!
//! Layout is pure geometry ([`MixerLayout`]) so the app can hit-test drags
//! and tests can check it without a GPU.

use std::collections::HashMap;

use sat_doc::*;
use sat_engine::LoudnessReading;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::controls::{self, On};
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::{self, PanelView};

/// Width of a strip.
pub const STRIP_W: f64 = 98.0;
/// Width of the master strip.
pub const MASTER_W: f64 = 104.0;
/// Space between strips.
pub const GAP: f64 = 4.0;
/// Knob diameter.
pub const KNOB: f64 = 24.0;
/// Width of the loudness readings.
pub const LOUDNESS_W: f64 = 372.0;
/// How many sends a strip shows (returns a, b, …).
pub const SENDS_SHOWN: usize = 2;

/// How fast meters fall, in dB per second.
pub const METER_FALL_DB: f32 = 24.0;
/// How long a meter's peak line stays before it falls (s).
pub const HOLD_SECS: f32 = 1.5;

/// What a strip's meter shows, all linear (left, right).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Level {
    /// The peak, falling.
    pub peak: (f32, f32),
    /// The RMS level.
    pub rms: (f32, f32),
    /// The peak line, which holds before it falls.
    pub hold: (f32, f32),
    /// The highest peak of either side since the last reset.
    pub max: f32,
    /// How long ago each side's peak line was set (s).
    age: (f32, f32),
}

impl Level {
    /// Peaks of `l` and `r` held just now, with their RMS a little under
    /// (for screenshots).
    pub fn at(l: f32, r: f32) -> Level {
        Level {
            peak: (l, r),
            rms: (l * 0.45, r * 0.45),
            hold: (l * 1.12, r * 1.12),
            max: l.max(r) * 1.12,
            age: (0.0, 0.0),
        }
    }

    /// Takes in the peaks and RMS level read `dt` seconds after the last.
    pub fn update(&mut self, peak: (f32, f32), rms: (f32, f32), dt: f32) {
        let fall = 10f32.powf(-METER_FALL_DB * dt / 20.0);
        let floor = |x: f32| if x < 1e-4 { 0.0 } else { x };
        self.rms = (floor(rms.0), floor(rms.1));
        self.max = self.max.max(peak.0).max(peak.1);
        let sides = [
            (&mut self.peak.0, &mut self.hold.0, &mut self.age.0, peak.0),
            (&mut self.peak.1, &mut self.hold.1, &mut self.age.1, peak.1),
        ];
        for (bar, hold, age, new) in sides {
            *bar = floor(new.max(*bar * fall));
            *age += dt;
            if new >= *hold {
                (*hold, *age) = (floor(new), 0.0);
            } else if *age > HOLD_SECS {
                *hold = floor((*hold * fall).max(*bar));
            }
        }
    }

    /// Something on it still moves (or is about to).
    pub fn live(&self) -> bool {
        [self.peak, self.rms, self.hold].iter().any(|(l, r)| *l > 0.0 || *r > 0.0)
    }

    /// It went over 0 dB since the last reset.
    pub fn clipped(&self) -> bool {
        self.max > 1.0
    }

    /// Forgets the highest peak and the clip light.
    pub fn reset(&mut self) {
        self.max = 0.0;
    }
}

/// Every meter in the mixer.
#[derive(Debug, Clone, Default)]
pub struct Levels {
    /// The strips'.
    pub tracks: HashMap<TrackId, Level>,
    /// The master's loudness and true peak.
    pub loudness: LoudnessReading,
}

impl Levels {
    /// Every meter at rest.
    pub fn new() -> Levels {
        Levels::default()
    }

    /// Some meter still moves.
    pub fn live(&self) -> bool {
        self.tracks.values().any(Level::live)
    }
}

/// How a strip is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripKind {
    /// A group.
    Group,
    /// A track or group inside a group.
    Child,
    /// A top-level track.
    Track,
    /// A return.
    Return,
    /// A VCA.
    Vca,
    /// Master.
    Master,
}

/// What a knob on a strip controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Knob {
    /// The send to this return.
    Send(TrackId),
    /// Pan.
    Pan,
}

/// One strip's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct StripLayout {
    /// The track.
    pub track: TrackId,
    /// How it is drawn.
    pub kind: StripKind,
    /// The whole strip.
    pub rect: Rect,
    /// Knobs, left to right: their circle's bounding box and what they set.
    pub knobs: Vec<(Rect, Knob)>,
    /// The fader slot; the cap's centre travels from its bottom to its top.
    pub fader: Rect,
    /// The stereo meter.
    pub meter: Rect,
    /// The clip light above it.
    pub clip: Rect,
    /// The fader's level.
    pub readout: Rect,
    /// The highest peak, beside it.
    pub peak: Rect,
    /// Mute button (not on master).
    pub mute: Option<Rect>,
    /// Solo button (not on master).
    pub solo: Option<Rect>,
    /// Record-arm button (tracks only).
    pub arm: Option<Rect>,
    /// Input monitoring button: in, auto, off (tracks only).
    pub monitor: Option<Rect>,
    /// Buttons that open the track's grids (source, instrument, fx: those it has).
    pub grids: Vec<(ZoneKind, Rect)>,
}

impl StripLayout {
    /// Screen y of the fader cap's centre for a position (0–1).
    pub fn fader_y(&self, pos: f64) -> f64 {
        self.fader.y1 - pos.clamp(0.0, 1.0) * self.fader.height()
    }

    /// Fader position (0–1) at screen y.
    pub fn fader_pos_at(&self, y: f64) -> f64 {
        ((self.fader.y1 - y) / self.fader.height().max(1.0)).clamp(0.0, 1.0)
    }

    /// The fader cap's rectangle for a position.
    pub fn cap(&self, pos: f64) -> Rect {
        let (cx, cy) = (self.fader.center().x, self.fader_y(pos));
        Rect::new(cx - 11.0, cy - 5.0, cx + 11.0, cy + 5.0)
    }
}

/// What is under a point in the mixer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MixHit {
    /// A fader (slot or cap).
    Fader(TrackId),
    /// A knob.
    Knob(TrackId, Knob),
    /// A mute button.
    Mute(TrackId),
    /// A solo button.
    Solo(TrackId),
    /// A record-arm button.
    Arm(TrackId),
    /// An input monitoring button: steps through in, auto and off.
    Monitor(TrackId),
    /// A button that opens one of the track's grids.
    Grid(TrackId, ZoneKind),
    /// The highest peak or the clip light: a click resets them.
    Peak(TrackId),
    /// The master's loudness: a click starts it again.
    Loudness,
    /// Elsewhere on a strip.
    Strip(TrackId),
    /// Nothing.
    Nothing,
}

/// The mixer laid out in a panel.
#[derive(Debug, Clone)]
pub struct MixerLayout {
    /// The area below the tab bar.
    pub body: Rect,
    /// Strips, left to right (master last).
    pub strips: Vec<StripLayout>,
    /// The separators before the returns and before the VCAs.
    pub separators: Vec<f64>,
    /// How far the strips can scroll.
    pub max_scroll: f64,
    /// The master's loudness, in the bar above (when there is room).
    pub loudness: Option<Rect>,
}

/// Returns in order; the first two are sends a and b.
pub fn returns(doc: &Document) -> Vec<TrackId> {
    doc.tracks_in_order().into_iter().filter(|t| doc.tracks[t].kind == TrackKind::Return).collect()
}

/// The letter of the `i`th return: a, b, …
pub fn send_letter(i: usize) -> char {
    (b'a' + (i % 26) as u8) as char
}

fn strip_layout(doc: &Document, t: TrackId, kind: StripKind, rect: Rect, rets: &[TrackId]) -> StripLayout {
    let inner = rect.inset(-4.0);
    let tr = &doc.tracks[&t];
    let mut knobs = Vec::new();
    let ky = inner.y0 + 18.0;
    let sends = matches!(tr.kind, TrackKind::Track | TrackKind::Group);
    if sends {
        let w = inner.width() / 3.0;
        for (i, k) in rets.iter().take(SENDS_SHOWN).map(|r| Knob::Send(*r)).chain([Knob::Pan]).enumerate() {
            let cx = inner.x0 + w * (i as f64 + 0.5);
            knobs.push((Rect::new(cx - KNOB / 2.0, ky, cx + KNOB / 2.0, ky + KNOB), k));
        }
    } else if tr.kind.has_audio() {
        let cx = inner.center().x;
        knobs.push((Rect::new(cx - KNOB / 2.0, ky, cx + KNOB / 2.0, ky + KNOB), Knob::Pan));
    }
    let buttons_y0 = inner.y1 - 24.0;
    // tracks get a row for record arm and input monitoring above mute and solo
    let records = tr.kind == TrackKind::Track;
    let rec_y0 = buttons_y0 - 24.0;
    let (arm, monitor) = if records {
        let w = 26.0;
        (
            Some(Rect::new(inner.x0, rec_y0, inner.x0 + w, rec_y0 + 20.0)),
            Some(Rect::new(inner.x0 + w + 3.0, rec_y0, inner.x1, rec_y0 + 20.0)),
        )
    } else {
        (None, None)
    };
    let top = if records { rec_y0 } else { buttons_y0 };
    let mid = inner.center().x;
    let readout = Rect::new(inner.x0, top - 18.0, mid, top - 4.0);
    let peak = Rect::new(mid, top - 18.0, inner.x1, top - 4.0);
    // a row of buttons that open the track's grids
    let gy = ky + KNOB + 20.0;
    let kinds = crate::patch::grid_kinds(doc, t);
    let gw = inner.width() / 3.0;
    let grids: Vec<(ZoneKind, Rect)> = kinds
        .iter()
        .map(|(k, _)| {
            let i = match k {
                ZoneKind::Source => 0.0,
                ZoneKind::Instrument => 1.0,
                ZoneKind::Fx => 2.0,
            };
            (*k, Rect::new(inner.x0 + gw * i + 1.0, gy, inner.x0 + gw * (i + 1.0) - 1.0, gy + 16.0))
        })
        .collect();
    let (f0, f1) = (gy + 22.0, readout.y0 - 4.0);
    let cx = inner.center().x;
    // the slot, the meter and its scale sit side by side, centred as a
    // group, the slot and the meter over the same travel
    let fader = Rect::new(cx - 22.0, f0 + 6.0, cx - 16.0, f1 - 5.0);
    let meter = Rect::new(cx - 6.0, fader.y0, cx + 8.0, fader.y1);
    let clip = Rect::new(meter.x0, f0 - 1.0, meter.x1, f0 + 3.0);
    let (mute, solo) = if kind == StripKind::Master {
        (None, None)
    } else {
        (
            Some(Rect::new(inner.x0, buttons_y0, mid - 1.5, inner.y1)),
            Some(Rect::new(mid + 1.5, buttons_y0, inner.x1, inner.y1)),
        )
    };
    StripLayout { track: t, kind, rect, knobs, fader, meter, clip, readout, peak, mute, solo, arm, monitor, grids }
}

impl MixerLayout {
    /// Lays out the mixer for `doc` in the panel body `body`, scrolled by `scroll_x`.
    pub fn new(doc: &Document, body: Rect, scroll_x: f64) -> MixerLayout {
        let rets = returns(doc);
        let area = Rect::new(body.x0 + 12.0, body.y0 + 8.0, body.x1 - 12.0, body.y1 - 10.0);
        let master_rect = Rect::new(area.x1 - MASTER_W, area.y0, area.x1, area.y1);
        let order = doc.tracks_in_order();
        let mut plan: Vec<(TrackId, StripKind)> = order
            .iter()
            .filter(|t| matches!(doc.tracks[t].kind, TrackKind::Track | TrackKind::Group))
            .map(|&t| {
                let tr = &doc.tracks[&t];
                let kind = match (tr.kind, tr.parent) {
                    (_, Some(_)) => StripKind::Child,
                    (TrackKind::Group, None) => StripKind::Group,
                    _ => StripKind::Track,
                };
                (t, kind)
            })
            .collect();
        let n_main = plan.len();
        plan.extend(rets.iter().map(|&r| (r, StripKind::Return)));
        let vcas = crate::tracks::vcas(doc);
        // each section after the first starts at a separator
        let starts: Vec<usize> =
            [(n_main, rets.len()), (plan.len(), vcas.len())].into_iter().filter(|x| x.1 > 0).map(|x| x.0).collect();
        plan.extend(vcas.iter().map(|&v| (v, StripKind::Vca)));
        let content_w = plan.len() as f64 * (STRIP_W + GAP) + starts.len() as f64 * 9.0;
        let view_w = (master_rect.x0 - GAP - area.x0).max(0.0);
        let max_scroll = (content_w - view_w).max(0.0);
        let scroll = scroll_x.clamp(0.0, max_scroll);
        let mut x = area.x0 - scroll;
        let mut strips = Vec::with_capacity(plan.len() + 1);
        let mut separators = Vec::new();
        for (i, (t, kind)) in plan.into_iter().enumerate() {
            if starts.contains(&i) && i > 0 {
                separators.push(x + 4.0);
                x += 9.0;
            }
            let rect = Rect::new(x, area.y0, x + STRIP_W, area.y1);
            strips.push(strip_layout(doc, t, kind, rect, &rets));
            x += STRIP_W + GAP;
        }
        strips.push(strip_layout(doc, doc.master, StripKind::Master, master_rect, &rets));
        // left of the bar's own buttons
        let x1 = body.x1 - 76.0;
        let loudness = (x1 - LOUDNESS_W > body.x0 + 280.0)
            .then(|| Rect::new(x1 - LOUDNESS_W, body.y0 - crate::area::HEADER_H, x1, body.y0));
        MixerLayout { body, strips, separators, max_scroll, loudness }
    }

    /// The x range scrolling strips may draw in (left of master).
    pub fn scroll_view(&self) -> Rect {
        let m = self.strips.last().map(|s| s.rect.x0).unwrap_or(self.body.x1);
        Rect::new(self.body.x0, self.body.y0, m - GAP, self.body.y1)
    }

    /// The strip for a track.
    pub fn strip(&self, t: TrackId) -> Option<&StripLayout> {
        self.strips.iter().find(|s| s.track == t)
    }

    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> MixHit {
        if self.loudness.is_some_and(|r| r.contains(pt)) {
            return MixHit::Loudness;
        }
        let view = self.scroll_view();
        let Some(s) =
            self.strips.iter().rev().find(|s| s.rect.contains(pt) && (s.kind == StripKind::Master || pt.x < view.x1))
        else {
            return MixHit::Nothing;
        };
        let t = s.track;
        if s.mute.is_some_and(|r| r.contains(pt)) {
            return MixHit::Mute(t);
        }
        if s.solo.is_some_and(|r| r.contains(pt)) {
            return MixHit::Solo(t);
        }
        if s.arm.is_some_and(|r| r.contains(pt)) {
            return MixHit::Arm(t);
        }
        if s.monitor.is_some_and(|r| r.contains(pt)) {
            return MixHit::Monitor(t);
        }
        // knobs are small: accept the label below them too
        if let Some((_, k)) =
            s.knobs.iter().find(|(r, _)| Rect::new(r.x0 - 4.0, r.y0, r.x1 + 4.0, r.y1 + 16.0).contains(pt))
        {
            return MixHit::Knob(t, *k);
        }
        if let Some((k, _)) = s.grids.iter().find(|(_, r)| r.contains(pt)) {
            return MixHit::Grid(t, *k);
        }
        if s.kind != StripKind::Vca && (s.peak.contains(pt) || s.clip.inset(2.0).contains(pt)) {
            return MixHit::Peak(t);
        }
        let grab = Rect::new(s.fader.x0 - 10.0, s.fader.y0 - 8.0, s.meter.x1, s.fader.y1 + 8.0);
        if grab.contains(pt) {
            return MixHit::Fader(t);
        }
        MixHit::Strip(t)
    }
}

/// The value a knob shows (0–1).
pub fn knob_value(doc: &Document, t: TrackId, k: Knob) -> f64 {
    let tr = &doc.tracks[&t];
    match k {
        Knob::Pan => controls::pan_pos(tr.mixer.pan),
        Knob::Send(r) => {
            tr.sends.iter().find(|s| s.target == r).map(|s| controls::fader_pos(s.level_db)).unwrap_or(0.0)
        }
    }
}

fn knob_label(rets: &[TrackId], k: Knob) -> String {
    match k {
        Knob::Pan => "pan".into(),
        Knob::Send(r) => {
            let i = rets.iter().position(|x| *x == r).unwrap_or(0);
            send_letter(i).to_string()
        }
    }
}

/// Draws the mixer panel at `r` (tab bar included) and returns its layout.
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    selected: Option<TrackId>,
    levels: &Levels,
    scroll_x: f64,
    r: Rect,
) -> MixerLayout {
    let c = &th.c;
    let (bar, x) = panel::draw_bar(p, th, r, PanelView::Mixer);
    let rets = returns(doc);
    let cy = bar.center().y;
    let letters: Vec<String> = (0..rets.len().min(SENDS_SHOWN)).map(|i| send_letter(i).to_string()).collect();
    let channels = doc.tracks.len();
    let info = if letters.is_empty() {
        format!("{channels} channels")
    } else {
        format!("{channels} channels · sends {}", letters.join("·"))
    };
    p.text(x, cy, &info, &TextStyle::mono(12.0, c.text_secondary), Align::Left);

    let body = Rect::new(r.x0, bar.y1, r.x1, r.y1);
    let l = MixerLayout::new(doc, body, scroll_x);
    if let Some(r) = l.loudness {
        draw_loudness(p, th, r, &levels.loudness);
    }
    let view = l.scroll_view();
    let (main, master) = l.strips.split_at(l.strips.len() - 1);
    p.clip(view, |p| {
        for &sx in &l.separators {
            p.rect(Rect::new(sx, body.y0 + 8.0, sx + 1.0, body.y1 - 10.0), c.border_default);
        }
        for s in main {
            if s.rect.x1 >= view.x0 && s.rect.x0 <= view.x1 {
                draw_strip(p, th, doc, s, &rets, selected == Some(s.track), levels);
            }
        }
    });
    for s in master {
        draw_strip(p, th, doc, s, &rets, selected == Some(s.track), levels);
    }
    l
}

/// The names of the tracks on a VCA, where other strips have their knobs.
fn draw_members(p: &mut Painter<'_>, th: &Theme, doc: &Document, s: &StripLayout) {
    const LINE: f64 = 14.0;
    let c = &th.c;
    let members = crate::tracks::vca_members(doc, s.track);
    let (x0, x1) = (s.rect.x0 + 6.0, s.rect.x1 - 6.0);
    let y = s.rect.y0 + 28.0;
    let st = TextStyle::sans(10.5, c.text_secondary);
    if members.is_empty() {
        for (i, line) in ["right-click", "a track to", "put it here"].into_iter().enumerate() {
            p.text(s.rect.center().x, y + i as f64 * LINE, line, &st, Align::Center);
        }
        return;
    }
    let room = ((s.clip.y0 - 6.0 - y) / LINE).max(1.0) as usize;
    let shown = if members.len() > room { room - 1 } else { members.len() };
    for (i, t) in members.iter().take(shown).enumerate() {
        let (tr, y) = (&doc.tracks[t], y + i as f64 * LINE);
        p.circle(Point::new(x0 + 3.0, y), 2.0, th.track(tr.color.0));
        p.text_fit(x0 + 10.0, y, &tr.name, &st, x1 - x0 - 10.0);
    }
    if shown < members.len() {
        let y = y + shown as f64 * LINE;
        p.text(x0 + 10.0, y, &format!("+ {} more", members.len() - shown), &st, Align::Left);
    }
}

/// The master's loudness: momentary, short-term, integrated and true peak.
fn draw_loudness(p: &mut Painter<'_>, th: &Theme, r: Rect, v: &LoudnessReading) {
    let c = &th.c;
    let cy = r.center().y;
    let num = |x: f32| if x < -70.0 { "-".to_string() } else { format!("{x:.1}") };
    let dim = TextStyle::mono(10.5, c.text_secondary);
    let fields = [("m", v.momentary, 62.0), ("s", v.short, 62.0), ("i", v.integrated, 62.0)];
    let mut x = r.x0;
    for (label, val, w) in fields {
        p.text(x, cy, label, &dim, Align::Left);
        p.text(x + w - 8.0, cy, &num(val), &TextStyle::mono(11.0, c.text_strong), Align::Right);
        x += w + 6.0;
    }
    p.text(x, cy, "LUFS", &dim, Align::Left);
    x += 50.0;
    p.text(x, cy, "true peak", &dim, Align::Left);
    let over = v.peak > 0.0;
    let st = TextStyle::mono(11.0, if over { c.accent_danger } else { c.text_strong });
    p.text(r.x1, cy, &format!("{} dB", num(v.peak)), &st, Align::Right);
}

fn draw_strip(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    s: &StripLayout,
    rets: &[TrackId],
    selected: bool,
    levels: &Levels,
) {
    let c = &th.c;
    let tr = &doc.tracks[&s.track];
    let col = if s.kind == StripKind::Master { Rgba::hex(0xdcdcdc) } else { th.track(tr.color.0) };
    let (bg, border) = match s.kind {
        StripKind::Group => (col.mix(Rgba::hex(0x121212), 0.06), col.alpha(0.45)),
        StripKind::Master => (Rgba::hex(0x161616), c.border_default),
        _ => (Rgba::hex(0x121212), c.border_default),
    };
    let r = s.rect;
    p.rrect(r, 4.0, bg);
    // coloured top edge; children also get a darker foot
    p.clip(r, |p| {
        p.rect(Rect::new(r.x0, r.y0, r.x1, r.y0 + 2.0), col);
        if s.kind == StripKind::Child {
            p.rect(Rect::new(r.x0, r.y1 - 3.0, r.x1, r.y1), Rgba::hex(0x3a3a3a));
        }
    });
    let border = if selected { Rgba::new(240, 160, 220, 153) } else { border };
    p.rrect_stroke(r.inset(-0.5), 4.0, 1.0, border);

    // name
    let inner = r.inset(-4.0);
    let ny = inner.y0 + 8.0;
    p.circle(Point::new(inner.x0 + 5.0, ny), 3.0, col);
    let name = match s.kind {
        StripKind::Return => {
            let i = rets.iter().position(|x| *x == s.track).unwrap_or(0);
            format!("{} · {}", send_letter(i), tr.name)
        }
        StripKind::Master => "master".into(),
        _ => tr.name.clone(),
    };
    p.text_fit(
        inner.x0 + 13.0,
        ny,
        &name,
        &TextStyle::sans(11.0, c.text_strong),
        inner.width() - if tr.vca.is_some() { 26.0 } else { 14.0 },
    );

    // the VCA it is on: a lamp in the VCA's colour, and across the fader cap
    let vca = tr.vca.and_then(|v| doc.tracks.get(&v)).map(|v| th.track(v.color.0));
    if let Some(vc) = vca {
        p.rrect(Rect::new(inner.x1 - 10.0, ny - 3.0, inner.x1 - 2.0, ny + 3.0), 2.0, vc);
    }
    if s.kind == StripKind::Vca {
        draw_members(p, th, doc, s);
    }

    // knobs
    for (kr, k) in &s.knobs {
        let v = knob_value(doc, s.track, *k);
        let has = match k {
            Knob::Send(r) => tr.sends.iter().any(|x| x.target == *r),
            Knob::Pan => true,
        };
        controls::knob(p, kr.center(), KNOB, v, if has { col } else { col.alpha(0.35) });
        p.text(
            kr.center().x,
            kr.y1 + 8.0,
            &match k {
                Knob::Send(r) if tr.sends.iter().any(|x| x.target == *r && x.pre_fader) => {
                    format!("{} pre", knob_label(rets, *k))
                }
                _ => knob_label(rets, *k),
            },
            &TextStyle::sans(11.0, Rgba::hex(0x9a9a9a)),
            Align::Center,
        );
    }

    // grid buttons
    for (k, gr) in &s.grids {
        p.rrect(*gr, 3.0, c.bg_control);
        p.rrect_stroke(gr.inset(-0.5), 3.0, 1.0, c.border_default);
        let label = match k {
            ZoneKind::Source => "src",
            ZoneKind::Instrument => "ins",
            ZoneKind::Fx => "fx",
        };
        p.text(gr.center().x, gr.center().y, label, &TextStyle::mono(10.0, c.text_primary), Align::Center);
    }

    // fader and meter
    p.rrect(s.fader, 3.0, Rgba::hex(0x0a0a0a));
    p.rrect_stroke(s.fader.inset(-0.5), 3.0, 1.0, Rgba::hex(0x262626));
    let level = levels.tracks.get(&s.track).copied().unwrap_or_default();
    // no audio passes through a VCA: only the scale, for the fader
    controls::meter_scale(p, s.meter, c.text_disabled);
    if tr.kind.has_audio() {
        controls::meter(p, s.meter, &level);
        p.rrect(s.clip, 1.0, if level.clipped() { c.accent_danger } else { Rgba::hex(0x1c1c1c) });
    }
    let pos = controls::fader_pos(tr.mixer.gain_db);
    let cap = s.cap(pos);
    p.rrect(cap, 2.0, Rgba::hex(0xc8c8c8));
    p.rect(Rect::new(cap.x0 + 3.0, cap.center().y - 0.5, cap.x1 - 3.0, cap.center().y + 0.5), Rgba::hex(0x5a5a5a));
    if let Some(vc) = vca {
        p.rect(Rect::new(cap.x0 + 3.0, cap.center().y - 1.0, cap.x1 - 3.0, cap.center().y + 1.0), vc);
    }
    p.text(
        s.readout.center().x,
        s.readout.center().y,
        &controls::fmt_db(tr.mixer.gain_db),
        &TextStyle::mono(11.0, c.text_strong),
        Align::Center,
    );
    if s.kind != StripKind::Vca && level.max > 0.0 {
        let col = if level.clipped() { c.accent_danger } else { c.text_secondary };
        let text = controls::fmt_db(20.0 * level.max.log10());
        p.text(s.peak.center().x, s.peak.center().y, &text, &TextStyle::mono(11.0, col), Align::Center);
    }

    // buttons
    if let Some(a) = s.arm {
        controls::toggle(p, th, a, "", tr.armed.then_some(On::Solid(c.accent_danger)));
        if tr.armed {
            p.circle(a.center(), 3.5, c.on_accent_danger);
        } else {
            p.circle_stroke(a.center(), 4.0, 1.0, c.text_primary);
        }
    }
    if let Some(m) = s.monitor {
        let label = match tr.monitor {
            Monitor::In => "in",
            Monitor::Auto => "auto",
            Monitor::Off => "off",
        };
        let on = tr.monitor == Monitor::In || (tr.monitor == Monitor::Auto && tr.armed);
        controls::toggle(p, th, m, label, on.then_some(On::Solid(c.accent_info)));
    }
    if let (Some(m), Some(so)) = (s.mute, s.solo) {
        controls::toggle(p, th, m, "m", tr.mixer.mute.then_some(On::Solid(Rgba::hex(0xf0b14a))));
        controls::toggle(p, th, so, "s", tr.mixer.solo.then_some(On::Solid(Rgba::hex(0x6aa8ff))));
    } else {
        let inner = s.rect.inset(-4.0);
        controls::toggle(p, th, Rect::new(inner.x0, inner.y1 - 24.0, inner.x1, inner.y1), "cue", None);
    }
}
