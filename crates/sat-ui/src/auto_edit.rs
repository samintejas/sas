//! The bottom panel for an automation clip: its one curve drawn large over
//! the clip's length, with its length and loop switch above it.
//!
//! Click empty space to add a point (and drag it straight away), drag a
//! point to move it, double-click a point to delete it, alt-drag a segment
//! to bend it. Points snap to the arrangement's grid unless shift is held.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::arrange::TransportView;
use crate::automation::{fmt_value, pos_of, y_of};
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::TABS_H;
use crate::piano_roll::{TOOLS_H, clip_bar};
use crate::session::SessionView;

/// Height of the bar ruler over the curve.
pub const RULER_H: f64 = 18.0;

/// Clip lengths the length buttons offer, in bars.
pub const LENGTHS: [i64; 5] = [1, 2, 4, 8, 16];

/// What is under a point in the automation clip editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AutoEditHit {
    /// A breakpoint, by index.
    Point(usize),
    /// Empty space in the curve area: a clip time and a height (0–1).
    Area {
        /// Clip time.
        tick: Ticks,
        /// Height, 0 (bottom) to 1 (top).
        pos: f64,
    },
    /// A length button: the clip becomes this long.
    Length(Ticks),
    /// The loop switch.
    Loop,
}

/// The editor laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoEditLayout {
    /// The clip.
    pub clip: ClipId,
    /// The parameter it drives.
    pub target: ParamTarget,
    /// The curve area.
    pub area: Rect,
    /// The bar ruler over it.
    pub ruler: Rect,
    /// The clip's length.
    pub len: Ticks,
    /// Its points on screen.
    pub points: Vec<Point>,
    /// The length buttons.
    pub lengths: Vec<(Ticks, Rect)>,
    /// The loop switch.
    pub looped: Rect,
}

impl AutoEditLayout {
    /// Lays out `clip` (an automation clip) in the bottom panel `r`.
    pub fn new(doc: &Document, clip: &Clip, r: Rect) -> Option<AutoEditLayout> {
        let target = clip.auto.clone()?;
        let cy = r.y0 + TABS_H + TOOLS_H / 2.0;
        let mut x = r.x0 + 12.0 + 230.0;
        let lengths = LENGTHS
            .iter()
            .map(|b| {
                let w = 34.0;
                let rect = Rect::new(x, cy - 11.0, x + w, cy + 11.0);
                x += w + 4.0;
                (Ticks(b * PPQ * 4), rect)
            })
            .collect();
        let looped = Rect::new(x + 12.0, cy - 11.0, x + 68.0, cy + 11.0);
        let top = r.y0 + TABS_H + TOOLS_H + 6.0;
        let ruler = Rect::new(r.x0 + 12.0, top, r.x1 - 12.0, top + RULER_H);
        let area = Rect::new(ruler.x0, ruler.y1, ruler.x1, (r.y1 - 12.0).max(ruler.y1 + 20.0));
        let mut l = AutoEditLayout {
            clip: clip.id,
            target: target.clone(),
            area,
            ruler,
            len: clip.length,
            points: Vec::new(),
            lengths,
            looped,
        };
        l.points = clip
            .auto_points()
            .map(|ps| {
                ps.iter().map(|q| Point::new(l.x_of(q.tick), y_of(area, pos_of(doc, &target, q.value)))).collect()
            })
            .unwrap_or_default();
        Some(l)
    }

    /// Screen x of clip time `t`.
    pub fn x_of(&self, t: Ticks) -> f64 {
        self.area.x0 + t.0 as f64 / self.len.0.max(1) as f64 * self.area.width()
    }

    /// Clip time at screen x, inside the clip.
    pub fn tick_at(&self, x: f64) -> Ticks {
        let f = ((x - self.area.x0) / self.area.width().max(1.0)).clamp(0.0, 1.0);
        Ticks((f * self.len.0 as f64).round() as i64)
    }

    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> Option<AutoEditHit> {
        if let Some((t, _)) = self.lengths.iter().find(|(_, r)| r.contains(pt)) {
            return Some(AutoEditHit::Length(*t));
        }
        if self.looped.contains(pt) {
            return Some(AutoEditHit::Loop);
        }
        let grab = self.area.inset(crate::arrange::POINT_GRAB);
        if !grab.contains(pt) {
            return None;
        }
        if let Some(i) = self.points.iter().position(|q| (*q - pt).hypot() <= crate::arrange::POINT_GRAB + 1.0) {
            return Some(AutoEditHit::Point(i));
        }
        self.area
            .contains(pt)
            .then(|| AutoEditHit::Area { tick: self.tick_at(pt.x), pos: crate::automation::pos_at(self.area, pt.y) })
    }
}

/// Draws the editor for automation clip `clip` in the bottom panel `r`.
/// `active` is the point being dragged, if any.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    clip: ClipId,
    session: &SessionView,
    transport: &TransportView,
    active: Option<usize>,
    r: Rect,
) -> Option<AutoEditLayout> {
    let c = &th.c;
    let cl = clip_bar(p, th, doc, Some(clip), None, r)?;
    let l = AutoEditLayout::new(doc, cl, r)?;
    let target = &l.target;
    let col = th.track(cl.color.0);
    // tools: what it drives, its length, loop
    let cy = r.y0 + TABS_H + TOOLS_H / 2.0;
    let what = format!("automation · {}", crate::automation::lane_name(doc, target));
    p.text_fit(r.x0 + 12.0, cy, &what, &TextStyle::mono(12.0, c.text_secondary), 220.0);
    for (t, br) in &l.lengths {
        let bars = t.0 / (PPQ * 4);
        crate::area::button(p, th, *br, &bars.to_string(), *t == cl.length);
    }
    crate::area::button(p, th, l.looped, "loop", cl.looped);
    p.text(l.looped.x1 + 12.0, cy, "bars", &TextStyle::mono(11.0, c.text_secondary), Align::Left);
    let a = l.area;
    p.rect(Rect::new(a.x0, l.ruler.y0, a.x1, a.y1), c.bg_base);
    p.rrect_stroke(Rect::new(a.x0, l.ruler.y0, a.x1, a.y1).inset(-0.5), 2.0, 1.0, c.border_subtle);
    p.hline(a.x0, a.x1, l.ruler.y1, c.border_subtle);
    // bars and beats
    let beats = (cl.length.0 / PPQ).max(1);
    let px_beat = a.width() / (cl.length.0 as f64 / PPQ as f64);
    for b in 0..=beats {
        let x = l.x_of(Ticks(b * PPQ));
        let bar = b % 4 == 0;
        if bar || px_beat > 10.0 {
            p.vline(x, a.y0, a.y1, if bar { c.border_default } else { c.border_subtle.alpha(0.5) });
        }
        if bar && b < beats {
            let label = (b / 4 + 1).to_string();
            p.text(x + 4.0, l.ruler.center().y, &label, &TextStyle::mono(10.5, c.text_secondary), Align::Left);
        }
    }
    // the parameter's own value, where the curve gives way to it
    if let Some(v) = doc.base_value(target) {
        let y = y_of(a, pos_of(doc, target, v));
        p.hline(a.x0, a.x1, y, c.text_secondary.alpha(0.25));
    }
    let pts: Vec<Breakpoint> = cl.auto_points().map(|v| v.iter().copied().collect()).unwrap_or_default();
    if let (Some(first), Some(last)) = (l.points.first(), l.points.last()) {
        let mut line = vec![Point::new(a.x0, first.y), *first];
        for (i, w) in l.points.windows(2).enumerate() {
            let (q0, q1) = (w[0], w[1]);
            match pts.get(i).map(|b| b.curve) {
                Some(Curve::Hold) => line.extend([Point::new(q1.x, q0.y), q1]),
                Some(Curve::Bend(t)) if t != 0.0 => {
                    let k = 2f64.powf(3.0 * t as f64);
                    line.extend((1..=24).map(|j| {
                        let x = j as f64 / 24.0;
                        Point::new(q0.x + (q1.x - q0.x) * x, q0.y + (q1.y - q0.y) * x.powf(k))
                    }));
                }
                _ => line.push(q1),
            }
        }
        line.push(Point::new(a.x1, last.y));
        // a soft fill under the curve, in the clip's colour
        let mut fill = line.clone();
        fill.extend([Point::new(a.x1, a.y1), Point::new(a.x0, a.y1)]);
        let mut path = vello::kurbo::BezPath::new();
        path.move_to(fill[0]);
        for q in &fill[1..] {
            path.line_to(*q);
        }
        path.close_path();
        p.path(&path, col.alpha(0.16));
        p.polyline(&line, 1.6, col.mix(c.text_max, 0.35));
    }
    for (i, q) in l.points.iter().enumerate() {
        let on = active == Some(i);
        let (rad, fill) = if on { (4.5, c.accent_primary) } else { (3.5, c.bg_base) };
        p.circle(*q, rad, fill);
        p.circle_stroke(*q, rad, 1.3, if on { c.accent_primary } else { c.text_strong });
        if on && let Some(b) = pts.get(i) {
            let y = if q.y - a.y0 > 14.0 { q.y - 11.0 } else { q.y + 11.0 };
            p.text(q.x + 8.0, y, &fmt_value(target, b.value), &TextStyle::mono(10.5, c.text_max), Align::Left);
        }
    }
    if pts.len() <= 1 {
        let hint = "click to add points · drag to move · double-click deletes · alt drag bends";
        p.text(a.center().x, a.y1 - 14.0, hint, &TextStyle::mono(11.0, c.text_secondary), Align::Center);
    }
    // where the clip is, while it plays in the launcher
    if transport.playing
        && session.lanes.get(target) == Some(&cl.id)
        && let Some(start) = session.lane_started.get(target)
    {
        let rel = (transport.playhead.0 - start.0).max(0);
        if cl.looped || rel < cl.length.0 {
            let x = l.x_of(Ticks(rel.rem_euclid(cl.length.0.max(1))));
            p.vline(x, l.ruler.y0, a.y1, c.accent_primary);
        }
    }
    Some(l)
}
