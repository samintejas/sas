//! Small vector icons drawn with paths, sized to a square box.

use sat_theme::Rgba;
use vello::kurbo::{BezPath, Point, Rect};

use crate::paint::Painter;

/// Icon shapes used by the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Play triangle.
    Play,
    /// Stop square.
    Stop,
    /// Record dot.
    Record,
    /// Loop arrows.
    Loop,
    /// Down chevron.
    ChevronDown,
    /// Right chevron.
    ChevronRight,
    /// Left chevron.
    ChevronLeft,
    /// Plus.
    Plus,
    /// Cross (close, remove).
    Close,
    /// Sidebar panel.
    Panel,
    /// Grid of four squares.
    Grid,
    /// Arrange lines.
    Lines,
    /// Mixer sliders.
    Sliders,
    /// Undo arrow.
    Undo,
    /// Redo arrow.
    Redo,
    /// Search glass.
    Search,
    /// Gear.
    Gear,
    /// Two sliders lying down (settings).
    Settings,
    /// Arrows to two corners (open the patch).
    Expand,
    /// Cards lined up from a left edge.
    Tidy,
    /// Pencil.
    Pencil,
    /// Pointer arrow.
    Pointer,
    /// Waveform pulse.
    Pulse,
    /// Power switch (bypass).
    Power,
    /// A knob (inspector).
    Knob,
    /// Piano keys (clip editor).
    Keys,
    /// Up chevron.
    ChevronUp,
    /// A folder (browser).
    Folder,
    /// A clip: a box with a header and notes.
    Clip,
    /// An automation envelope: a line through breakpoints.
    Envelope,
    /// Back to the arrangement: an arrow returning onto timeline rows.
    BackToArrangement,
    /// A metronome: a pyramid with its arm.
    Metronome,
    /// A die showing five: randomize.
    Dice,
    /// A ring of hits (euclid).
    Euclid,
    /// Three stacked notes (chord builder).
    Chord,
    /// A row of steps (drum sequencer).
    Steps,
    /// Two chain links: a linked copy.
    Link,
    /// An arrow on from a dot: a follow action.
    Follow,
    /// A speaker (mute).
    Speaker,
    /// A crossed out speaker (muted).
    Muted,
    /// Headphones (solo).
    Headphones,
    /// A ring (arm to record).
    Ring,
    /// Four boxes (the clip launcher).
    Slots,
    /// Clips on timeline rows (the arrangement).
    Timeline,
    /// A minus.
    Minus,
    /// A tick (what suits).
    Check,
    /// A star (save).
    Star,
    /// A filled star (saved).
    StarFull,
    /// A module: a box with ports.
    Module,
    /// A sine wave (sounds).
    Wave,
    /// Notes on lines (patterns).
    Notes,
    /// Upright bars (samples).
    Bars,
    /// Two waves alike (more like this).
    Alike,
    /// Two arrows meeting (close all folders).
    FoldAll,
    /// A pin (keep a scope in the panel).
    Pin,
    /// Stands still.
    Pause,
    /// Notes climbing step by step (the song's scale).
    Scale,
    /// Two swaying lines (the song's groove).
    Groove,
}

/// Draws `icon` centred in `r`.
pub fn draw(p: &mut Painter<'_>, icon: Icon, r: Rect, c: Rgba) {
    let cx = r.center().x;
    let cy = r.center().y;
    let s = r.width().min(r.height()) / 2.0;
    let pt = |x: f64, y: f64| Point::new(cx + x * s, cy + y * s);
    let w = 1.3;
    match icon {
        Icon::Play => {
            let mut b = BezPath::new();
            b.move_to(pt(-0.45, -0.6));
            b.line_to(pt(0.6, 0.0));
            b.line_to(pt(-0.45, 0.6));
            b.close_path();
            p.path(&b, c);
        }
        Icon::Stop => p.rrect(Rect::new(cx - 0.45 * s, cy - 0.45 * s, cx + 0.45 * s, cy + 0.45 * s), 1.5, c),
        Icon::Record => p.circle(r.center(), 0.42 * s, c),
        Icon::Metronome => {
            p.polyline(&[pt(-0.25, -0.7), pt(0.25, -0.7), pt(0.55, 0.7), pt(-0.55, 0.7), pt(-0.25, -0.7)], w, c);
            p.polyline(&[pt(0.0, 0.35), pt(0.45, -0.55)], w, c);
            p.polyline(&[pt(-0.4, 0.35), pt(0.4, 0.35)], w, c);
        }
        Icon::Loop => {
            p.polyline(&[pt(-0.7, 0.1), pt(-0.7, -0.35), pt(0.55, -0.35)], w, c);
            p.polyline(&[pt(0.3, -0.6), pt(0.6, -0.35), pt(0.3, -0.1)], w, c);
            p.polyline(&[pt(0.7, -0.1), pt(0.7, 0.35), pt(-0.55, 0.35)], w, c);
            p.polyline(&[pt(-0.3, 0.1), pt(-0.6, 0.35), pt(-0.3, 0.6)], w, c);
        }
        Icon::ChevronDown => p.polyline(&[pt(-0.4, -0.2), pt(0.0, 0.2), pt(0.4, -0.2)], w, c),
        Icon::ChevronRight => p.polyline(&[pt(-0.2, -0.4), pt(0.2, 0.0), pt(-0.2, 0.4)], w, c),
        Icon::ChevronLeft => p.polyline(&[pt(0.2, -0.4), pt(-0.2, 0.0), pt(0.2, 0.4)], w, c),
        Icon::Link => {
            // two rings side by side, overlapping
            for x in [-0.32, 0.32] {
                let q = Rect::from_center_size(pt(x, 0.0), (1.0 * s, 0.72 * s));
                p.rrect_stroke(q, 0.36 * s, w, c);
            }
        }
        Icon::Follow => {
            p.circle(pt(-0.65, 0.0), 0.2 * s, c);
            p.line(pt(-0.3, 0.0), pt(0.7, 0.0), w, c);
            p.polyline(&[pt(0.3, -0.42), pt(0.72, 0.0), pt(0.3, 0.42)], w, c);
        }
        Icon::Pin => {
            p.polyline(&[pt(-0.45, -0.7), pt(0.45, -0.7)], w, c);
            p.polyline(
                &[pt(-0.25, -0.7), pt(-0.25, -0.1), pt(-0.55, 0.2), pt(0.55, 0.2), pt(0.25, -0.1), pt(0.25, -0.7)],
                w,
                c,
            );
            p.line(pt(0.0, 0.2), pt(0.0, 0.85), w, c);
        }
        Icon::Pause => {
            for x in [-0.32, 0.32] {
                p.line(pt(x, -0.55), pt(x, 0.55), 1.6 * w, c);
            }
        }
        Icon::Plus => {
            p.line(pt(-0.5, 0.0), pt(0.5, 0.0), w, c);
            p.line(pt(0.0, -0.5), pt(0.0, 0.5), w, c);
        }
        Icon::Close => {
            p.line(pt(-0.4, -0.4), pt(0.4, 0.4), w, c);
            p.line(pt(-0.4, 0.4), pt(0.4, -0.4), w, c);
        }
        Icon::Panel => {
            p.rrect_stroke(Rect::new(cx - 0.7 * s, cy - 0.6 * s, cx + 0.7 * s, cy + 0.6 * s), 2.0, 1.0, c);
            p.vline(cx - 0.25 * s, cy - 0.6 * s, cy + 0.6 * s, c);
        }
        Icon::Grid => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let q = Rect::from_center_size(pt(x * 0.35, y * 0.35), (0.5 * s, 0.5 * s));
                p.rrect_stroke(q, 1.5, 1.0, c);
            }
        }
        Icon::Lines => {
            for (i, l) in [0.9, 0.6, 0.75].iter().enumerate() {
                let y = -0.4 + i as f64 * 0.4;
                p.line(pt(-0.6, y), pt(-0.6 + 1.2 * l, y), w, c);
            }
        }
        Icon::Sliders => {
            for (i, k) in [-0.2, 0.3, -0.05].iter().enumerate() {
                let x = -0.5 + i as f64 * 0.5;
                p.line(pt(x, -0.6), pt(x, 0.6), 1.0, c);
                p.line(pt(x - 0.18, *k), pt(x + 0.18, *k), 2.0, c);
            }
        }
        Icon::Undo | Icon::Redo => {
            let f = if icon == Icon::Undo { 1.0 } else { -1.0 };
            p.polyline(&[pt(-0.3 * f, -0.55), pt(-0.6 * f, -0.25), pt(-0.3 * f, 0.05)], w, c);
            let mut b = BezPath::new();
            b.move_to(pt(-0.6 * f, -0.25));
            b.line_to(pt(0.15 * f, -0.25));
            b.quad_to(pt(0.6 * f, -0.25), pt(0.6 * f, 0.15));
            b.quad_to(pt(0.6 * f, 0.55), pt(0.15 * f, 0.55));
            p.scene.stroke(
                &vello::kurbo::Stroke::new(w),
                vello::kurbo::Affine::IDENTITY,
                crate::paint::color(c),
                None,
                &b,
            );
        }
        Icon::Search => {
            p.circle_stroke(pt(-0.1, -0.1), 0.4 * s, w, c);
            p.line(pt(0.2, 0.2), pt(0.6, 0.6), w, c);
        }
        Icon::Gear => {
            p.circle_stroke(r.center(), 0.3 * s, w, c);
            for k in 0..8 {
                let a = k as f64 * std::f64::consts::FRAC_PI_4;
                p.line(pt(0.45 * a.cos(), 0.45 * a.sin()), pt(0.7 * a.cos(), 0.7 * a.sin()), 1.6, c);
            }
        }
        Icon::Settings => {
            for (y, x) in [(-0.38, -0.25), (0.38, 0.25)] {
                p.line(pt(-0.65, y), pt(0.65, y), w, c);
                p.line(pt(x, y - 0.26), pt(x, y + 0.26), w, c);
            }
        }
        Icon::Expand => {
            p.polyline(&[pt(0.1, -0.65), pt(0.65, -0.65), pt(0.65, -0.1)], w, c);
            p.polyline(&[pt(-0.1, 0.65), pt(-0.65, 0.65), pt(-0.65, 0.1)], w, c);
            p.line(pt(0.65, -0.65), pt(0.12, -0.12), w, c);
            p.line(pt(-0.65, 0.65), pt(-0.12, 0.12), w, c);
        }
        Icon::Pencil => {
            p.line(pt(-0.5, 0.5), pt(0.45, -0.45), 2.0, c);
            p.line(pt(-0.6, 0.6), pt(-0.45, 0.45), 1.0, c);
        }
        Icon::Pointer => {
            let mut b = BezPath::new();
            b.move_to(pt(-0.4, -0.6));
            b.line_to(pt(0.45, 0.15));
            b.line_to(pt(0.0, 0.15));
            b.line_to(pt(-0.2, 0.6));
            b.close_path();
            p.scene.stroke(
                &vello::kurbo::Stroke::new(1.1),
                vello::kurbo::Affine::IDENTITY,
                crate::paint::color(c),
                None,
                &b,
            );
        }
        Icon::Power => {
            // an open ring with a bar through the gap
            let pts: Vec<Point> = (0..=20)
                .map(|k| {
                    let a = -std::f64::consts::FRAC_PI_2 + 0.65 + k as f64 / 20.0 * (std::f64::consts::TAU - 1.3);
                    pt(0.55 * a.cos(), 0.55 * a.sin())
                })
                .collect();
            p.polyline(&pts, w, c);
            p.line(pt(0.0, -0.7), pt(0.0, -0.1), w, c);
        }
        Icon::Tidy => {
            p.vline(cx - 0.7 * s, cy - 0.75 * s, cy + 0.75 * s, c);
            for (y, x) in [(-0.55, 0.75), (0.15, 0.3)] {
                let b = Rect::new(cx - 0.38 * s, cy + y * s, cx + x * s, cy + (y + 0.42) * s);
                p.rrect_stroke(b, 0.0, w, c);
            }
        }
        Icon::Knob => {
            p.circle_stroke(r.center(), 0.55 * s, w, c);
            p.line(r.center(), pt(-0.32, -0.32), 1.6, c);
        }
        Icon::Keys => {
            p.rrect_stroke(Rect::new(cx - 0.7 * s, cy - 0.6 * s, cx + 0.7 * s, cy + 0.6 * s), 1.5, 1.0, c);
            for x in [-0.23, 0.23] {
                p.vline(cx + x * s, cy - 0.6 * s, cy + 0.6 * s, c);
            }
            for x in [-0.23, 0.23] {
                p.rect(Rect::new(cx + (x - 0.1) * s, cy - 0.6 * s, cx + (x + 0.1) * s, cy + 0.05 * s), c);
            }
        }
        Icon::Folder => {
            let mut b = BezPath::new();
            b.move_to(pt(-0.7, -0.5));
            b.line_to(pt(-0.2, -0.5));
            b.line_to(pt(0.0, -0.3));
            b.line_to(pt(0.7, -0.3));
            b.line_to(pt(0.7, 0.55));
            b.line_to(pt(-0.7, 0.55));
            b.close_path();
            p.scene.stroke(
                &vello::kurbo::Stroke::new(1.1),
                vello::kurbo::Affine::IDENTITY,
                crate::paint::color(c),
                None,
                &b,
            );
            p.line(pt(-0.7, -0.1), pt(0.7, -0.1), 1.0, c);
        }
        Icon::ChevronUp => p.polyline(&[pt(-0.4, 0.2), pt(0.0, -0.2), pt(0.4, 0.2)], w, c),
        Icon::Clip => {
            let q = Rect::new(cx - 0.75 * s, cy - 0.55 * s, cx + 0.75 * s, cy + 0.55 * s);
            p.rrect_stroke(q, 1.5, 1.0, c);
            p.rect(Rect::new(q.x0, q.y0, q.x1, q.y0 + 0.28 * s), c);
            p.line(pt(-0.45, 0.25), pt(-0.1, 0.25), w, c);
            p.line(pt(0.1, 0.0), pt(0.45, 0.0), w, c);
        }
        Icon::Envelope => {
            let ps = [pt(-0.75, 0.45), pt(-0.25, -0.45), pt(0.25, 0.15), pt(0.75, -0.25)];
            p.polyline(&ps, w, c);
            for q in ps {
                p.circle(q, 0.13 * s, c);
            }
        }
        Icon::BackToArrangement => {
            // a return arrow
            p.polyline(&[pt(0.65, -0.6), pt(0.65, 0.2), pt(-0.6, 0.2)], w, c);
            p.polyline(&[pt(-0.2, -0.2), pt(-0.6, 0.2), pt(-0.2, 0.6)], w, c);
        }
        Icon::Speaker | Icon::Muted => {
            let body = [(-0.7, -0.22), (-0.7, 0.22), (-0.38, 0.22), (0.06, 0.6), (0.06, -0.6), (-0.38, -0.22)];
            let mut line: Vec<Point> = body.iter().map(|(x, y)| pt(*x, *y)).collect();
            line.push(line[0]);
            p.polyline(&line, w, c);
            if icon == Icon::Muted {
                p.line(pt(0.36, -0.24), pt(0.8, 0.24), w, c);
                p.line(pt(0.8, -0.24), pt(0.36, 0.24), w, c);
            } else {
                p.polyline(&[pt(0.38, -0.26), pt(0.52, 0.0), pt(0.38, 0.26)], w, c);
            }
        }
        Icon::Headphones => {
            let arc: Vec<Point> = (0..=12)
                .map(|k| {
                    let a = std::f64::consts::PI * (1.0 + k as f64 / 12.0);
                    pt(0.62 * a.cos(), 0.05 + 0.62 * a.sin())
                })
                .collect();
            p.polyline(&arc, w, c);
            for x in [-0.5, 0.5] {
                p.rrect_stroke(Rect::from_center_size(pt(x, 0.35), (0.26 * s, 0.55 * s)), 0.08 * s, w, c);
            }
        }
        Icon::Ring => p.circle_stroke(r.center(), 0.5 * s, w, c),
        Icon::Slots => {
            for (x, y) in [(-0.4, -0.4), (0.4, -0.4), (-0.4, 0.4), (0.4, 0.4)] {
                p.rrect_stroke(Rect::from_center_size(pt(x, y), (0.5 * s, 0.5 * s)), 0.0, w, c);
            }
        }
        Icon::Timeline => {
            for (x0, x1, y) in [(-0.75, 0.05, -0.5), (-0.25, 0.75, 0.0), (-0.55, 0.25, 0.5)] {
                p.rrect_stroke(
                    Rect::new(cx + x0 * s, cy + (y - 0.16) * s, cx + x1 * s, cy + (y + 0.16) * s),
                    0.0,
                    w,
                    c,
                );
            }
        }
        Icon::Minus => p.line(pt(-0.5, 0.0), pt(0.5, 0.0), w, c),
        Icon::Check => p.polyline(&[pt(-0.65, 0.05), pt(-0.2, 0.5), pt(0.65, -0.45)], w, c),
        Icon::Star | Icon::StarFull => {
            let star: Vec<Point> = (0..=10)
                .map(|k| {
                    let a = std::f64::consts::PI * k as f64 / 5.0 - std::f64::consts::FRAC_PI_2;
                    let r = if k % 2 == 0 { 0.8 } else { 0.36 };
                    pt(r * a.cos(), r * a.sin() + 0.06)
                })
                .collect();
            if icon == Icon::StarFull {
                let mut b = BezPath::new();
                b.move_to(star[0]);
                star[1..].iter().for_each(|q| b.line_to(*q));
                b.close_path();
                p.path(&b, c);
            } else {
                p.polyline(&star, 1.1, c);
            }
        }
        Icon::Module => {
            p.rrect_stroke(Rect::new(cx - 0.8 * s, cy - 0.6 * s, cx + 0.8 * s, cy + 0.6 * s), 0.0, w, c);
            for x in [-0.36, 0.0, 0.36] {
                p.circle(pt(x, 0.0), 0.11 * s, c);
            }
        }
        Icon::Wave | Icon::Alike => {
            let wave = |mid: f64, high: f64| -> Vec<Point> {
                (0..=20)
                    .map(|k| {
                        let t = k as f64 / 20.0;
                        pt(-0.8 + 1.6 * t, mid - high * (std::f64::consts::TAU * t).sin())
                    })
                    .collect()
            };
            if icon == Icon::Wave {
                p.polyline(&wave(0.0, 0.55), w, c);
            } else {
                p.polyline(&wave(-0.35, 0.28), w, c);
                p.polyline(&wave(0.35, 0.28), w, c);
            }
        }
        Icon::Scale => {
            for i in 0..4 {
                let (x, y) = (-0.85 + 0.45 * i as f64, 0.62 - 0.41 * i as f64);
                p.line(pt(x, y), pt(x + 0.4, y), 1.6, c);
            }
        }
        Icon::Groove => {
            for mid in [-0.3, 0.3] {
                let at = |k: usize| {
                    let t = k as f64 / 28.0;
                    pt(-0.85 + 1.7 * t, mid - 0.24 * (1.5 * std::f64::consts::TAU * t).sin())
                };
                p.polyline(&(0..=28).map(at).collect::<Vec<_>>(), w, c);
            }
        }
        Icon::Notes => {
            for (x0, x1, y) in [(-0.75, -0.1, -0.5), (-0.25, 0.5, 0.0), (0.1, 0.8, 0.5)] {
                p.line(pt(x0, y), pt(x1, y), 1.6, c);
            }
        }
        Icon::Bars => {
            for (x, h) in [(-0.7, 0.2), (-0.35, 0.55), (0.0, 0.3), (0.35, 0.75), (0.7, 0.25)] {
                p.line(pt(x, -h), pt(x, h), w, c);
            }
        }
        Icon::FoldAll => {
            p.polyline(&[pt(-0.45, -0.75), pt(0.0, -0.3), pt(0.45, -0.75)], w, c);
            p.polyline(&[pt(-0.45, 0.75), pt(0.0, 0.3), pt(0.45, 0.75)], w, c);
        }
        Icon::Dice => {
            let q = Rect::new(cx - 0.75 * s, cy - 0.75 * s, cx + 0.75 * s, cy + 0.75 * s);
            p.rrect_stroke(q, 0.25 * s, 1.2, c);
            for (x, y) in [(-0.38, -0.38), (0.38, -0.38), (0.0, 0.0), (-0.38, 0.38), (0.38, 0.38)] {
                p.circle(pt(x, y), 0.13 * s, c);
            }
        }
        Icon::Euclid => {
            p.circle_stroke(pt(0.0, 0.0), 0.62 * s, 1.0, c);
            for k in 0..5 {
                let a = std::f64::consts::TAU * k as f64 / 5.0 - std::f64::consts::FRAC_PI_2;
                p.circle(pt(0.62 * a.cos(), 0.62 * a.sin()), if k == 0 { 0.2 * s } else { 0.13 * s }, c);
            }
        }
        Icon::Chord => {
            for (i, x) in [-0.35, 0.0, 0.35].iter().enumerate() {
                let y = 0.45 - i as f64 * 0.45;
                p.rrect(Rect::from_center_size(pt(*x * 0.3, y), (0.9 * s, 0.28 * s)), 0.1 * s, c);
            }
        }
        Icon::Steps => {
            for (i, on) in [true, false, true, true].iter().enumerate() {
                let q = Rect::from_center_size(pt(-0.54 + i as f64 * 0.36, 0.0), (0.26 * s, 0.7 * s));
                if *on {
                    p.rrect(q, 0.06 * s, c);
                } else {
                    p.rrect_stroke(q, 0.06 * s, 1.0, c);
                }
            }
        }
        Icon::Pulse => {
            p.polyline(
                &[pt(-0.7, 0.0), pt(-0.35, 0.0), pt(-0.15, -0.55), pt(0.15, 0.55), pt(0.35, 0.0), pt(0.7, 0.0)],
                w,
                c,
            );
        }
    }
}
