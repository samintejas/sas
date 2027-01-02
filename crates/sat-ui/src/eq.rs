//! The parametric eq: its curve over the sound that comes out of it, a point
//! to drag for each band, and its card. The curve and its points take any
//! rect, over the frequencies of [`visual::hz_x`], so they can lie over
//! another picture of sound.

use sat_doc::{Document, Module, ModuleId};
use sat_dsp::peq::{self as dsp, PARTS};
use sat_modules::{fx, peq};
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::face::{Control, Ctl, Ctx, Graph, KNOB_ROW_H, SEG_H, value};
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::patch::{LiveMods, owner_color};
use crate::visual::{self, Seen};

/// The card's width inside, and the heights of its curve and of the row of
/// bands under it.
pub const WIDTH: f64 = 424.0;
const CURVE_H: f64 = 156.0;
const STRIP_H: f64 = 20.0;
const GAP: f64 = 6.0;
/// The height of the card inside.
pub const HEIGHT: f64 = CURVE_H + STRIP_H + KNOB_ROW_H + 2.0 * GAP + 4.0;
/// The widest a band's button is.
const CHIP_W: f64 = 26.0;
/// The gain at the top and, below zero, at the bottom of a curve, in dB.
const TOP: f64 = 20.0;
/// A point's radius, and how near takes hold of it.
const POINT_R: f64 = 7.0;
const GRAB: f64 = 11.0;

/// Where a gain of `db` is in `r`.
pub fn db_y(r: Rect, db: f64) -> f64 {
    r.center().y - r.height() / 2.0 * (db / TOP).clamp(-1.1, 1.1)
}

/// The gain at `y` in `r`, in dB.
pub fn y_db(r: Rect, y: f64) -> f64 {
    (r.center().y - y) / (r.height() / 2.0) * TOP
}

/// Band `i`'s parameters as the engine has them, where its knobs stand.
fn band(doc: &Document, m: &Module, i: usize) -> [f32; PARTS] {
    std::array::from_fn(|j| value(doc, m, peq::key(i, peq::BAND[j].key)))
}

/// The same where modulation has them now; `None` while nothing moves them.
fn moved(live: &LiveMods, m: &Module, i: usize, mut at: [f32; PARTS]) -> Option<[f32; PARTS]> {
    let mut any = false;
    for (v, s) in at.iter_mut().zip(&peq::BAND) {
        let now = live.get(&(m.id, peq::key(i, s.key).to_string())).and_then(|v| v.first());
        if let Some(pos) = now {
            *v = s.at(*pos as f64);
            any = true;
        }
    }
    any.then_some(at)
}

/// The band picked on `m`: `of` if that is there, else its first.
pub fn picked(m: &Module, of: Option<(ModuleId, usize)>) -> Option<usize> {
    of.filter(|(id, i)| *id == m.id && peq::has(m, *i)).map(|(_, i)| i).or_else(|| peq::bands(m).next())
}

/// A band's point on the curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dot {
    /// The band.
    pub band: usize,
    /// Where it is.
    pub at: Point,
    /// The parameter dragging it up turns up.
    pub up: &'static str,
    /// The band is on.
    pub on: bool,
}

/// The points of eq `m` over `r`.
pub fn dots(doc: &Document, m: &Module, r: Rect) -> Vec<Dot> {
    peq::bands(m)
        .map(|i| {
            let p = band(doc, m, i);
            let shape = p[1].round() as usize;
            let gains = dsp::has_gain(shape);
            // a cut's stands at its corner, a notch's on the line
            let db = match shape {
                _ if gains => p[3] as f64,
                dsp::NOTCH => 0.0,
                _ => 20.0 * f64::from(p[4] / dsp::FLAT).max(0.01).log10(),
            };
            Dot {
                band: i,
                at: Point::new(visual::hz_x(r, p[2] as f64), db_y(r, db.clamp(-18.0, 18.0))),
                up: peq::key(i, if gains { peq::GAIN } else { peq::Q }),
                on: p[0] >= peq::OFF_ON.1,
            }
        })
        .collect()
}

/// The point `pt` takes hold of, the picked band's first.
pub fn dot_at(dots: &[Dot], pt: Point, picked: Option<usize>) -> Option<Dot> {
    let far = |d: &Dot| (d.at - pt).hypot();
    let near = dots.iter().filter(|d| far(d) <= GRAB);
    near.min_by(|a, b| (Some(a.band) != picked, far(a)).partial_cmp(&(Some(b.band) != picked, far(b))).unwrap())
        .copied()
}

/// How far a drag over `r` turns parameter `key` from end to end.
pub fn travel(key: &str, r: Rect) -> f64 {
    match peq::parse(key) {
        Some((_, peq::FREQ)) => r.width(),
        Some((_, peq::GAIN)) => r.height() * peq::GAIN_MAX as f64 / TOP,
        _ => r.height(),
    }
}

/// Draws the curve of eq `m` over `r` with its points, `of` picked.
pub fn curve(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    m: &Module,
    live: &LiveMods,
    of: Option<(ModuleId, usize)>,
    r: Rect,
) {
    let c = &th.c;
    let off = fx::bypassed(m);
    let ink = if off { c.text_disabled } else { c.accent_primary };
    let sr = live.heard_rate() as f32;
    let bands: Vec<(usize, [f32; PARTS])> = peq::bands(m).map(|i| (i, band(doc, m, i))).collect();
    let line = |bands: &[[f32; PARTS]], more: f32| -> Vec<Point> {
        // a narrow band can have its tip between two columns
        let mut xs: Vec<f64> = (0..=r.width() as usize).map(|i| r.x0 + i as f64).collect();
        xs.extend(bands.iter().map(|b| visual::hz_x(r, b[2] as f64)));
        xs.sort_by(f64::total_cmp);
        let gain = |x: f64| {
            let hz = visual::x_hz(r, x) as f32;
            more + bands.iter().map(|b| dsp::gain(b, hz, sr)).sum::<f32>()
        };
        xs.into_iter().map(|x| Point::new(x, db_y(r, gain(x) as f64))).collect()
    };
    let level = value(doc, m, "level");
    let of = picked(m, of);
    // what the picked band does by itself
    if let Some((_, b)) = bands.iter().find(|(i, _)| Some(*i) == of) {
        let pts = line(&[*b], 0.0);
        let zero = Rect::new(r.x0, r.y0, r.x1, db_y(r, 0.0));
        visual::area(p, &pts, zero, ink.alpha(0.16));
    }
    // all of them where modulation has them now, then where the knobs stand
    let now: Vec<_> = bands.iter().map(|(i, b)| (*i, moved(live, m, *i, *b))).collect();
    let mover = now
        .iter()
        .filter(|(_, b)| b.is_some())
        .find_map(|(i, _)| peq::BAND.iter().find_map(|s| doc.routes_to(m.id, peq::key(*i, s.key)).next()));
    if let Some(rt) = mover {
        let at: Vec<_> = now.iter().zip(&bands).map(|((_, b), (_, was))| b.unwrap_or(*was)).collect();
        p.polyline(&line(&at, level), 1.0, owner_color(th, rt.from.module));
    }
    let still: Vec<_> = bands.iter().map(|(_, b)| *b).collect();
    p.polyline(&line(&still, level), 1.8, ink);
    let mut dots = dots(doc, m, r);
    dots.sort_by_key(|d| Some(d.band) == of);
    for d in dots {
        let me = Some(d.band) == of;
        let edge = if d.on && !off { ink } else { c.text_disabled };
        p.circle(d.at, POINT_R, if me { edge } else { c.bg_well });
        p.circle_stroke(d.at, POINT_R, 1.4, edge);
        let col = if me {
            c.bg_well
        } else if d.on {
            c.text_strong
        } else {
            c.text_secondary
        };
        p.text(d.at.x, d.at.y, &(d.band + 1).to_string(), &TextStyle::mono(8.5, col), Align::Center);
    }
}

/// Draws the eq's picture on its card: the sound behind, then the curve.
pub fn draw(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, r: Rect) {
    let c = &th.c;
    p.rect(r, c.bg_well);
    p.clip(r, |p| {
        let (heard, rate) = cx.live.heard(m.id);
        let seen = Seen { mem: &cx.live.memory, key: visual::key(m.id), at: heard.map_or(0, |w| w.written()), rate };
        let x: Option<Vec<f32>> =
            heard.map(|w| w.last(visual::FRAMES).into_iter().map(|(l, r)| (l + r) * 0.5).collect());
        visual::spectrum(p, th, seen, x.as_deref(), c.text_disabled, false, r);
        let st = TextStyle::mono(8.5, c.text_secondary.alpha(0.75));
        for db in [-12.0, 0.0, 12.0] {
            let y = db_y(r, db).round();
            p.hline(r.x0, r.x1, y, if db == 0.0 { th.tint(40) } else { th.tint(14) });
            p.text(r.x1 - 4.0, y - 6.0, &format!("{db:+.0}").replace("+0", "0"), &st, Align::Right);
        }
        for (hz, name) in [(100.0, "100"), (1000.0, "1k"), (10_000.0, "10k")] {
            p.text(visual::hz_x(r, hz) + 4.0, r.y0 + 8.0, name, &st, Align::Left);
        }
        curve(p, th, cx.doc, m, cx.live, cx.view.band, r);
        if peq::bands(m).next().is_none() {
            let st = TextStyle::sans(12.0, c.text_secondary);
            p.text(r.center().x, r.center().y - 14.0, "double-click to add a band", &st, Align::Center);
        }
    });
}

/// What is under the curve of every eq: the row of bands and the level.
pub fn face(x0: f64, x1: f64, y: f64) -> Vec<Control> {
    let (y1, y2) = (y + CURVE_H + GAP, y + CURVE_H + STRIP_H + 2.0 * GAP);
    vec![
        Control { ctl: Ctl::Graph(Graph::Peq), key: "", rect: Rect::new(x0, y, x1, y + CURVE_H) },
        Control { ctl: Ctl::Bands, key: "", rect: Rect::new(x0, y1, x1, y1 + STRIP_H) },
        Control { ctl: Ctl::Knob, key: "level", rect: Rect::new(x1 - 56.0, y2, x1, y2 + KNOB_ROW_H) },
    ]
}

/// Puts the controls of band `of` of `m` on its face, in place of another's.
pub fn show_band(face: &mut Vec<Control>, m: &Module, of: Option<usize>) {
    face.retain(|k| peq::parse(k.key).is_none());
    let (Some(i), Some(last)) = (of, face.iter().find(|k| k.key == "level").map(|k| k.rect)) else { return };
    let Some(x0) = face.iter().map(|k| k.rect.x0).reduce(f64::min) else { return };
    let (shape, y) = (peq::shape(m, i), last.y0);
    let key = |part| peq::key(i, part);
    let c = |ctl, part, rect| Control { ctl, key: key(part), rect };
    let (a, b) = (y + 5.0, y + 5.0 + SEG_H + 4.0);
    face.push(c(Ctl::BandOn, peq::ON, Rect::new(x0, a, x0 + SEG_H, a + SEG_H)));
    face.push(c(Ctl::BandRemove, peq::ON, Rect::new(x0, b, x0 + SEG_H, b + SEG_H)));
    let drop = |y: f64| Rect::new(x0 + SEG_H + 4.0, y, x0 + SEG_H + 104.0, y + SEG_H);
    face.push(c(Ctl::Drop, peq::SHAPE, drop(a)));
    if dsp::has_slope(shape) {
        face.push(c(Ctl::Drop, peq::SLOPE, drop(b)));
    }
    let knobs: &[&str] = if dsp::has_gain(shape) { &[peq::FREQ, peq::GAIN, peq::Q] } else { &[peq::FREQ, peq::Q] };
    let from = x0 + SEG_H + 120.0;
    for (j, k) in knobs.iter().enumerate() {
        let x = from + 62.0 * j as f64;
        face.push(c(Ctl::Knob, k, Rect::new(x, y, x + 62.0, y + KNOB_ROW_H)));
    }
}

/// The button of each band in the row `r`, then the one that adds a band.
pub fn chips(m: &Module, r: Rect) -> (Vec<(usize, Rect)>, Rect) {
    let bands: Vec<usize> = peq::bands(m).collect();
    let w = ((r.width() - 1.0) / (bands.len() + 1) as f64).min(CHIP_W);
    let at = |k: usize| Rect::new(r.x0 + w * k as f64, r.y0, r.x0 + w * (k + 1) as f64, r.y1);
    (bands.iter().enumerate().map(|(k, i)| (*i, at(k))).collect(), at(bands.len()))
}

/// Draws the row of bands.
pub fn draw_chips(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, r: Rect) {
    let c = &th.c;
    let (chips, add) = chips(m, r);
    let of = picked(m, cx.view.band);
    for (i, r) in chips {
        let on = value(cx.doc, m, peq::key(i, peq::ON)) >= peq::OFF_ON.1;
        p.rect(r, if Some(i) == of { c.bg_control } else { c.bg_field });
        let col = match (Some(i) == of, on) {
            (true, _) => c.text_max,
            (_, true) => c.text_strong,
            _ => c.text_disabled,
        };
        if r.width() >= 12.0 {
            p.text(r.center().x, r.center().y, &(i + 1).to_string(), &TextStyle::mono(9.5, col), Align::Center);
        }
        if on {
            p.rect(Rect::new(r.x0 + 1.0, r.y1 - 2.0, r.x1 - 1.0, r.y1), c.accent_primary);
        }
    }
    icons::draw(p, Icon::Plus, Rect::from_center_size(add.center(), (10.0, 10.0)), c.text_secondary);
}

/// Draws the button that turns a band on and off, or removes it.
pub fn draw_button(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, k: &Control) {
    let c = &th.c;
    let at = Rect::from_center_size(k.rect.center(), (12.0, 12.0));
    if k.ctl == Ctl::BandOn {
        let on = value(cx.doc, m, k.key) >= peq::OFF_ON.1;
        icons::draw(p, Icon::Power, at, if on { c.accent_primary } else { c.text_secondary });
    } else {
        icons::draw(p, Icon::Close, at.inset(-1.0), c.text_secondary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::{Op, ParamTarget, apply};

    fn eq() -> (Document, ModuleId) {
        let mut doc = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut doc, op).unwrap();
        let (id, op) = sat_modules::add_module(&doc, doc.tracks[&t].fx_zones[0], fx::PEQ, (0.0, 0.0));
        apply(&mut doc, op).unwrap();
        (doc, id)
    }

    #[test]
    fn a_point_is_where_its_band_is_and_drags_follow_the_pointer() {
        let (mut doc, id) = eq();
        let r = Rect::new(10.0, 20.0, 410.0, 180.0);
        let set = |doc: &mut Document, k: &str, value: f32| {
            let target = ParamTarget::Module { module: id, param: k.into() };
            apply(doc, Op::SetValue { target, value }).unwrap();
        };
        set(&mut doc, "b3.freq", 632.46);
        set(&mut doc, "b3.gain", 10.0);
        let d = dots(&doc, &doc.modules[&id], r);
        assert_eq!(d.len(), 5);
        assert!((d[2].at - Point::new(210.0, 60.0)).hypot() < 0.1, "{:?}", d[2].at);
        assert!((visual::x_hz(r, 210.0) - 632.46).abs() < 0.1 && (y_db(r, 60.0) - 10.0).abs() < 1e-9);
        assert_eq!(dot_at(&d, Point::new(214.0, 63.0), None).map(|d| d.band), Some(2));
        assert_eq!(dot_at(&d, Point::new(214.0, 90.0), None), None);
        // a knob turned by what a drag covers puts the point under it
        for (key, by) in [("b3.freq", 40.0), ("b3.gain", 24.0)] {
            let s = peq::spec(key).unwrap();
            let v = s.at(s.pos(value(&doc, &doc.modules[&id], key)) + by / travel(key, r));
            set(&mut doc, key, v);
        }
        let to = dots(&doc, &doc.modules[&id], r)[2].at;
        assert!((to - Point::new(250.0, 36.0)).hypot() < 0.5, "{to:?}");
        // a cut's goes up with its resonance, and is off in a new eq
        assert_eq!((d[0].up, d[0].on, d[1].up, d[1].on), ("b1.q", false, "b2.gain", true));
    }

    #[test]
    fn the_card_shows_the_picked_band_and_fits_any_number() {
        let (mut doc, id) = eq();
        let m = &doc.modules[&id];
        let keys = |m: &Module, of| {
            let mut f = crate::face::layout(m, 0.0, WIDTH, 0.0);
            show_band(&mut f, m, of);
            for (i, a) in f.iter().enumerate() {
                assert!(a.rect.x1 <= WIDTH && a.rect.y1 <= HEIGHT, "{a:?}");
                assert!(f[i + 1..].iter().all(|b| a.rect.intersect(b.rect).area() < 0.5), "{a:?}");
            }
            f.iter().map(|k| k.key).collect::<Vec<_>>()
        };
        assert!(keys(m, picked(m, None)).contains(&"b1.slope"));
        let k = keys(m, picked(m, Some((id, 2))));
        assert!(k.contains(&"b3.gain") && !k.contains(&"b3.slope") && !k.contains(&"b1.freq"));
        while let Some((_, ops)) = peq::add(&doc.modules[&id], 500.0, 0.0) {
            for op in ops {
                apply(&mut doc, op).unwrap();
            }
        }
        let (all, add) = chips(&doc.modules[&id], Rect::new(0.0, 0.0, WIDTH, 20.0));
        assert_eq!(all.len(), peq::BANDS);
        assert!(add.x1 <= WIDTH && add.width() > 8.0);
    }
}
