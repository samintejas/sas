//! The mixer: one strip per track, group, return and master, in the bottom
//! panel, edge to edge. Lines over the strips show what each group holds;
//! a folded group (folded here or in the song) hides what is in it.
//!
//! Layout is pure geometry ([`MixerLayout`]) so the app can hit-test drags
//! and tests can check it without a GPU.

use std::collections::{BTreeSet, HashMap};

use sat_doc::*;
use sat_engine::LoudnessReading;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::arrange::icon_button;
use crate::controls;
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};

/// Width of a strip, its hairline included.
pub const STRIP_W: f64 = 88.0;
/// Width of the master strip.
pub const MASTER_W: f64 = 104.0;
/// Knob diameter.
pub const KNOB: f64 = 24.0;
/// Height of the row a group's line takes above the strips, per level.
pub const GROUP_H: f64 = 4.0;
/// Height of a strip's name.
pub const NAME_H: f64 = 24.0;
/// Below this the knobs share one row, so the fader keeps its travel.
const ROOMY: f64 = 236.0;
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
    /// A group's fold marker.
    pub fold: Option<Rect>,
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
        Rect::new(cx - 7.0, cy - 4.0, cx + 7.0, cy + 4.0)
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
    /// A group's fold marker.
    Fold(TrackId),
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
    /// The panel.
    pub body: Rect,
    /// Strips, left to right (master last).
    pub strips: Vec<StripLayout>,
    /// The separators before the returns and before the VCAs.
    pub separators: Vec<f64>,
    /// How far the strips can scroll.
    pub max_scroll: f64,
    /// The lines over what each group holds: the group, its line.
    pub groups: Vec<(TrackId, Rect)>,
    /// The master's loudness, where other strips have their knobs.
    pub loudness: Rect,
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
    let inner = Rect::new(rect.x0 + 6.0, rect.y0 + NAME_H + 2.0, rect.x1 - 7.0, rect.y1 - 6.0);
    let tr = &doc.tracks[&t];
    let mid = inner.center().x;
    let roomy = rect.height() >= ROOMY;
    let mut knobs = Vec::new();
    // each knob has its name over it and its value under it
    let row = KNOB + 26.0;
    let at = |cx: f64, row_y: f64| Rect::new(cx - KNOB / 2.0, row_y + 12.0, cx + KNOB / 2.0, row_y + 12.0 + KNOB);
    let mut y = inner.y0;
    let sends: Vec<Knob> = match tr.kind {
        TrackKind::Track | TrackKind::Group => rets.iter().take(SENDS_SHOWN).map(|r| Knob::Send(*r)).collect(),
        _ => Vec::new(),
    };
    if !tr.kind.has_audio() {
        y += row;
    } else if roomy {
        let w = inner.width() / SENDS_SHOWN as f64;
        for (i, k) in sends.into_iter().enumerate() {
            knobs.push((at(inner.x0 + w * (i as f64 + 0.5), y), k));
        }
        y += row;
        knobs.push((at(mid, y), Knob::Pan));
        y += row;
    } else {
        let all: Vec<Knob> = sends.into_iter().chain([Knob::Pan]).collect();
        let w = inner.width() / all.len() as f64;
        for (i, k) in all.into_iter().enumerate() {
            knobs.push((at(inner.x0 + w * (i as f64 + 0.5), y), k));
        }
        y += row;
    }
    // the foot: level, mute and solo; over it record arm and monitoring,
    // with the highest peak
    let foot = inner.y1 - 18.0;
    let upper = foot - 19.0;
    let has_buttons = kind != StripKind::Master;
    let b = |x1: f64, y: f64| Rect::new(x1 - 20.0, y, x1, y + 18.0);
    let (mute, solo) =
        if has_buttons { (Some(b(inner.x1 - 20.0, foot)), Some(b(inner.x1, foot))) } else { (None, None) };
    let readout = Rect::new(inner.x0, foot, if has_buttons { inner.x1 - 41.0 } else { inner.x1 }, foot + 18.0);
    let (arm, monitor) = if tr.kind == TrackKind::Track {
        let arm = Rect::new(inner.x0 - 2.0, upper, inner.x0 + 16.0, upper + 18.0);
        (Some(arm), Some(Rect::new(arm.x1, upper, arm.x1 + 28.0, upper + 18.0)))
    } else {
        (None, None)
    };
    let peak = Rect::new(inner.x1 - 32.0, upper, inner.x1, upper + 18.0);
    // the scale's numbers, the slot and the meter, over the same travel
    let (f0, f1) = (y + 8.0, upper - 7.0);
    let fader = Rect::new(mid + 4.0, f0, mid + 6.0, f1.max(f0 + 10.0));
    let meter = Rect::new(inner.x1 - 11.0, fader.y0, inner.x1 - 2.0, fader.y1);
    let clip = Rect::new(meter.x0, meter.y0 - 5.0, meter.x1, meter.y0 - 2.0);
    let fold = (tr.kind == TrackKind::Group).then(|| Rect::new(rect.x0, rect.y0, rect.x0 + 20.0, rect.y0 + NAME_H));
    StripLayout { track: t, kind, rect, knobs, fader, meter, clip, readout, peak, mute, solo, arm, monitor, fold }
}

/// How many groups `t` is in.
fn depth(doc: &Document, t: TrackId) -> usize {
    std::iter::successors(doc.tracks.get(&t).and_then(|t| t.parent), |p| doc.tracks.get(p).and_then(|t| t.parent))
        .count()
}

impl MixerLayout {
    /// Lays out the mixer for `doc` in the panel `body`, scrolled by
    /// `scroll_x`, without what the groups in `folded` hold.
    pub fn new(doc: &Document, body: Rect, scroll_x: f64, folded: &BTreeSet<TrackId>) -> MixerLayout {
        let rets = returns(doc);
        let inside = |t: TrackId| {
            std::iter::successors(doc.tracks[&t].parent, |p| doc.tracks[p].parent).any(|p| folded.contains(&p))
        };
        let mut plan: Vec<(TrackId, StripKind)> = doc
            .tracks_in_order()
            .into_iter()
            .filter(|t| matches!(doc.tracks[t].kind, TrackKind::Track | TrackKind::Group) && !inside(*t))
            .map(|t| {
                let kind = match (doc.tracks[&t].kind, doc.tracks[&t].parent) {
                    (_, Some(_)) => StripKind::Child,
                    (TrackKind::Group, None) => StripKind::Group,
                    _ => StripKind::Track,
                };
                (t, kind)
            })
            .collect();
        let n_main = plan.len();
        // a row of lines for each level of groups
        let level = |t: TrackId| depth(doc, t) + (doc.tracks[&t].kind == TrackKind::Group) as usize;
        let levels = plan.iter().map(|(t, _)| level(*t)).max().unwrap_or(0);
        let top = body.y0 + levels as f64 * GROUP_H;
        plan.extend(rets.iter().map(|&r| (r, StripKind::Return)));
        let vcas = crate::tracks::vcas(doc);
        // each section after the first starts at a stronger line
        let starts: Vec<usize> =
            [(n_main, rets.len()), (plan.len(), vcas.len())].into_iter().filter(|x| x.1 > 0).map(|x| x.0).collect();
        plan.extend(vcas.iter().map(|&v| (v, StripKind::Vca)));
        let master_rect = Rect::new(body.x1 - MASTER_W, top, body.x1, body.y1);
        let max_scroll = (plan.len() as f64 * STRIP_W - (master_rect.x0 - body.x0)).max(0.0);
        let x0 = body.x0 - scroll_x.clamp(0.0, max_scroll);
        let x = |i: usize| x0 + i as f64 * STRIP_W;
        let groups = plan[..n_main]
            .iter()
            .enumerate()
            .filter(|(_, (t, _))| doc.tracks[t].kind == TrackKind::Group)
            .map(|(i, (g, _))| {
                let n = plan[i..n_main].iter().take_while(|(t, _)| doc.is_within(*t, *g)).count();
                let y = body.y0 + depth(doc, *g) as f64 * GROUP_H;
                (*g, Rect::new(x(i), y, x(i + n) - 1.0, y + GROUP_H - 1.0))
            })
            .collect();
        let separators = starts.iter().filter(|i| **i > 0).map(|i| x(*i) - 1.0).collect();
        let mut strips: Vec<StripLayout> = plan
            .into_iter()
            .enumerate()
            .map(|(i, (t, kind))| strip_layout(doc, t, kind, Rect::new(x(i), top, x(i + 1), body.y1), &rets))
            .collect();
        let master = strip_layout(doc, doc.master, StripKind::Master, master_rect, &rets);
        let pan = master.knobs[0].0;
        let y0 = master_rect.y0 + NAME_H + 4.0;
        // a low panel has only the pan knob there
        let loudness = if master_rect.height() >= ROOMY {
            Rect::new(master_rect.x0 + 6.0, y0, master_rect.x1 - 6.0, pan.y0 - 13.0)
        } else {
            Rect::ZERO
        };
        strips.push(master);
        MixerLayout { body, strips, separators, max_scroll, groups, loudness }
    }

    /// The x range scrolling strips may draw in (left of master).
    pub fn scroll_view(&self) -> Rect {
        let m = self.strips.last().map(|s| s.rect.x0).unwrap_or(self.body.x1);
        Rect::new(self.body.x0, self.body.y0, m, self.body.y1)
    }

    /// The strip for a track.
    pub fn strip(&self, t: TrackId) -> Option<&StripLayout> {
        self.strips.iter().find(|s| s.track == t)
    }

    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> MixHit {
        if self.loudness.contains(pt) {
            return MixHit::Loudness;
        }
        let view = self.scroll_view();
        let Some(s) =
            self.strips.iter().rev().find(|s| s.rect.contains(pt) && (s.kind == StripKind::Master || pt.x < view.x1))
        else {
            return MixHit::Nothing;
        };
        let t = s.track;
        if s.fold.is_some_and(|r| r.contains(pt)) {
            return MixHit::Fold(t);
        }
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
        // knobs are small: accept the name and the value too
        if let Some((_, k)) =
            s.knobs.iter().find(|(r, _)| Rect::new(r.x0 - 4.0, r.y0 - 12.0, r.x1 + 4.0, r.y1 + 13.0).contains(pt))
        {
            return MixHit::Knob(t, *k);
        }
        if s.kind != StripKind::Vca && (s.peak.contains(pt) || s.clip.inset(2.0).contains(pt)) {
            return MixHit::Peak(t);
        }
        // the level turns like the fader moves
        let grab = Rect::new(s.rect.x0 + 6.0, s.fader.y0 - 6.0, s.meter.x1, s.fader.y1 + 6.0);
        if grab.contains(pt) || s.readout.contains(pt) {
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

/// What a knob reads: a send's level, or the pan as in the song.
fn knob_text(tr: &Track, k: Knob) -> String {
    match k {
        Knob::Pan => crate::arrange::fmt_pan(tr.mixer.pan),
        Knob::Send(r) => match tr.sends.iter().find(|s| s.target == r) {
            Some(s) => controls::fmt_db(s.level_db),
            None => "-inf".into(),
        },
    }
}

/// Draws the mixer in the panel `r` and returns its layout.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    selected: Option<TrackId>,
    levels: &Levels,
    scroll_x: f64,
    folded: &BTreeSet<TrackId>,
    r: Rect,
) -> MixerLayout {
    let c = &th.c;
    crate::area::region(p, th, r);
    let rets = returns(doc);
    let l = MixerLayout::new(doc, r, scroll_x, folded);
    let view = l.scroll_view();
    let (main, master) = l.strips.split_at(l.strips.len() - 1);
    p.clip(view, |p| {
        for (g, line) in &l.groups {
            p.rect(*line, th.track(doc.tracks[g].color.0));
        }
        for s in main {
            if s.rect.x1 >= view.x0 && s.rect.x0 <= view.x1 {
                draw_strip(p, th, doc, s, &rets, selected == Some(s.track), folded.contains(&s.track), levels);
            }
        }
        for &x in &l.separators {
            p.rect(Rect::new(x, l.body.y0, x + 1.0, l.body.y1), c.border_strong);
        }
    });
    for s in master {
        p.vline(s.rect.x0 - 1.0, r.y0, r.y1, c.border_strong);
        draw_strip(p, th, doc, s, &rets, selected == Some(s.track), false, levels);
    }
    if l.loudness.height() > 0.0 {
        draw_loudness(p, th, l.loudness, &levels.loudness);
    }
    l
}

/// The names of the tracks on a VCA, where other strips have their knobs.
fn draw_members(p: &mut Painter<'_>, th: &Theme, doc: &Document, s: &StripLayout) {
    const LINE: f64 = 13.0;
    let c = &th.c;
    let members = crate::tracks::vca_members(doc, s.track);
    let (x0, x1) = (s.rect.x0 + 6.0, s.rect.x1 - 6.0);
    let y = s.rect.y0 + NAME_H + 8.0;
    let st = TextStyle::sans(10.5, c.text_secondary);
    if members.is_empty() {
        for (i, line) in ["right-click", "a track to", "put it here"].into_iter().enumerate() {
            p.text(s.rect.center().x, y + i as f64 * LINE, line, &st, Align::Center);
        }
        return;
    }
    let room = ((s.clip.y0 - y) / LINE).max(1.0) as usize;
    let shown = if members.len() > room { room - 1 } else { members.len() };
    for (i, t) in members.iter().take(shown).enumerate() {
        let (tr, y) = (&doc.tracks[t], y + i as f64 * LINE);
        p.rect(Rect::new(x0 + 1.0, y - 2.5, x0 + 6.0, y + 2.5), th.track(tr.color.0));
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
    let num = |x: f32| if x < -70.0 { "-".to_string() } else { format!("{x:.1}") };
    let rows = [
        ("lufs m", num(v.momentary), false),
        ("lufs s", num(v.short), false),
        ("lufs i", num(v.integrated), false),
        ("peak db", num(v.peak), v.peak > 0.0),
    ];
    let h = (r.height() / rows.len() as f64).min(13.0);
    for (i, (label, val, over)) in rows.into_iter().enumerate() {
        let y = r.y0 + (i as f64 + 0.5) * h;
        p.text(r.x0, y, label, &TextStyle::mono(9.5, c.text_secondary), Align::Left);
        let ink = if over { c.accent_danger } else { c.text_strong };
        p.text(r.x1, y, &val, &TextStyle::mono(10.5, ink), Align::Right);
    }
}

/// The dB marks left of the fader, as many as fit.
fn draw_scale(p: &mut Painter<'_>, th: &Theme, s: &StripLayout) {
    let ink = th.c.text_disabled;
    let mut last = f64::NEG_INFINITY;
    for db in [6, 0, -6, -12, -24, -40] {
        let y = s.fader_y(controls::fader_pos(db as f32));
        if y - last < 10.0 {
            continue;
        }
        last = y;
        p.rect(Rect::new(s.fader.x0 - 11.0, y - 0.5, s.fader.x0 - 7.0, y + 0.5), ink);
        p.text(s.fader.x0 - 14.0, y, &db.to_string(), &TextStyle::mono(9.0, ink), Align::Right);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_strip(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    s: &StripLayout,
    rets: &[TrackId],
    selected: bool,
    folded: bool,
    levels: &Levels,
) {
    let c = &th.c;
    let tr = &doc.tracks[&s.track];
    let col = if s.kind == StripKind::Master { c.text_max } else { th.track(tr.color.0) };
    let r = s.rect;
    if selected {
        p.rect(r, c.bg_press);
    } else if tr.kind == TrackKind::Group {
        p.rect(r, c.bg_raised);
    }
    // the track's colour along the top, a hairline to the next strip
    p.rect(Rect::new(r.x0, r.y0, r.x1 - 1.0, r.y0 + 2.0), col);
    p.vline(r.x1 - 1.0, r.y0, r.y1, c.border_default);

    // name
    let ny = r.y0 + 2.0 + (NAME_H - 2.0) / 2.0;
    let x = r.x0 + 20.0;
    if let Some(f) = s.fold {
        let icon = if folded { Icon::ChevronRight } else { Icon::ChevronDown };
        icons::draw(p, icon, Rect::from_center_size((f.center().x + 1.0, ny), (10.0, 10.0)), c.text_primary);
    } else {
        p.rect(Rect::new(r.x0 + 8.0, ny - 3.0, r.x0 + 14.0, ny + 3.0), col);
    }
    let name = match s.kind {
        StripKind::Return => {
            let i = rets.iter().position(|x| *x == s.track).unwrap_or(0);
            format!("{} {}", send_letter(i), tr.name)
        }
        StripKind::Master => "master".into(),
        _ => tr.name.clone(),
    };
    let vca = tr.vca.and_then(|v| doc.tracks.get(&v)).map(|v| th.track(v.color.0));
    let room = r.x1 - 6.0 - x - if vca.is_some() { 12.0 } else { 0.0 };
    p.text_fit(x, ny, &name, &TextStyle::sans(12.0, c.text_strong), room);
    // the VCA it is on: a lamp in the VCA's colour, and across the fader cap
    if let Some(vc) = vca {
        p.rect(Rect::new(r.x1 - 15.0, ny - 3.0, r.x1 - 7.0, ny + 3.0), vc);
    }
    if s.kind == StripKind::Vca {
        draw_members(p, th, doc, s);
    }

    // knobs, their names over them and values under them
    for (kr, k) in &s.knobs {
        let send = match k {
            Knob::Send(r) => tr.sends.iter().find(|x| x.target == *r),
            Knob::Pan => None,
        };
        let on = *k == Knob::Pan || send.is_some();
        let label = match send {
            Some(x) if x.pre_fader => format!("{} pre", knob_label(rets, *k)),
            _ => knob_label(rets, *k),
        };
        let cx = kr.center().x;
        let dim = TextStyle::mono(9.5, c.text_secondary);
        p.text(cx, kr.y0 - 6.0, &label, &dim, Align::Center);
        controls::knob(p, th, kr.center(), KNOB, knob_value(doc, s.track, *k), c.text_strong);
        let ink = if on { c.text_strong } else { c.text_disabled };
        p.text(cx, kr.y1 + 5.0, &knob_text(tr, *k), &TextStyle::mono(9.5, ink), Align::Center);
    }

    // scale, fader and meter
    draw_scale(p, th, s);
    p.rect(s.fader, th.tint(38));
    let level = levels.tracks.get(&s.track).copied().unwrap_or_default();
    // no audio passes through a VCA
    if tr.kind.has_audio() {
        controls::slim_meter(p, th, s.meter, &level);
        if level.clipped() {
            p.rect(s.clip, c.accent_danger);
        }
    }
    let cap = s.cap(controls::fader_pos(tr.mixer.gain_db));
    p.rect(cap, c.text_strong);
    let mark = vca.unwrap_or(c.bg_surface);
    p.rect(Rect::new(cap.x0, cap.center().y - 0.5, cap.x1, cap.center().y + 0.5), mark);
    if s.kind != StripKind::Vca && level.max > 0.0 {
        let ink = if level.clipped() { c.accent_danger } else { c.text_secondary };
        let text = controls::fmt_db(20.0 * level.max.log10());
        p.text(s.peak.x1, s.peak.center().y, &text, &TextStyle::mono(9.5, ink), Align::Right);
    }

    // the foot
    crate::arrange::number(p, th, Some(s.readout), &controls::fmt_db(tr.mixer.gain_db), true);
    let ring = if tr.armed { Icon::Record } else { Icon::Ring };
    icon_button(p, th, s.arm, ring, tr.armed.then_some(c.accent_danger));
    if let Some(m) = s.monitor {
        let label = match tr.monitor {
            Monitor::In => "in",
            Monitor::Auto => "auto",
            Monitor::Off => "off",
        };
        let on = tr.monitor == Monitor::In || (tr.monitor == Monitor::Auto && tr.armed);
        let ink = if on { c.accent_primary } else { c.text_secondary };
        p.text(m.x0 + 2.0, m.center().y, label, &TextStyle::mono(9.5, ink), Align::Left);
    }
    let muted = tr.mixer.mute;
    let speaker = if muted { Icon::Muted } else { Icon::Speaker };
    icon_button(p, th, s.mute, speaker, muted.then_some(c.accent_danger));
    icon_button(p, th, s.solo, Icon::Headphones, tr.mixer.solo.then_some(th.source));
    if selected {
        p.rrect_stroke(Rect::new(r.x0, r.y0, r.x1 - 1.0, r.y1), 0.0, 1.0, c.accent_primary);
    }
}
