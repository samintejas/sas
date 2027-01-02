//! What the displays on module cards draw, and what dragging on them sets.
//!
//! Each shows what its module does to the sound with its knobs as they are,
//! worked out the way the engine does it: a folder's curve is the folder's,
//! an echo stands where it is heard. Dragging anywhere on a display moves
//! the nearest of its handles.

use sat_doc::{Document, Module};
use sat_dsp::sync::SongAt;
use sat_modules::spec::LEN;
use sat_theme::{Rgba, Theme};
use std::f64::consts::{PI, TAU};
use vello::kurbo::{BezPath, Point, Rect};

use crate::face::{Ctx, Graph, pos, value};
use crate::paint::{Align, Painter, TextStyle};
use crate::patch::owner_color;

/// Something a display drags: a parameter sideways, one up and down, or both.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Handle {
    /// Where it is.
    pub at: Point,
    /// The parameter dragging right turns up.
    pub x: Option<&'static str>,
    /// The parameter dragging up turns up.
    pub y: Option<&'static str>,
}

/// How long a delay's display is, and a reverb's, in seconds.
const ECHO_SECS: f64 = 2.0;
const TAIL_SECS: f64 = 5.0;

/// The part of a display its curve is drawn in.
fn inner(r: Rect) -> Rect {
    r.inset(-6.0)
}

/// Where `hz` is across a display from 20 Hz to 20 kHz.
fn hz_x(r: Rect, hz: f64) -> f64 {
    r.x0 + r.width() * ((hz / 20.0).log10() / 3.0).clamp(0.0, 1.0)
}

/// Where `db` is on a display from -60 to 0 dB.
fn db_pt(r: Rect, x: f64, y: f64) -> Point {
    Point::new(r.x0 + r.width() * (x + 60.0) / 60.0, r.y1 - r.height() * ((y + 60.0) / 60.0).clamp(0.0, 1.0))
}

/// The handles of display `g` of module `m` in `rect`.
pub fn handles(doc: &Document, m: &Module, g: Graph, rect: Rect) -> Vec<Handle> {
    let r = inner(rect);
    let p = |k: &str| pos(doc, m, k);
    let v = |k: &str| value(doc, m, k) as f64;
    let at = |x: f64, y: f64| Point::new(r.x0 + r.width() * x, r.y1 - r.height() * y);
    let h = |at, x, y| vec![Handle { at, x, y }];
    match g {
        Graph::Adsr => {
            let c = adsr_points(doc, m, r);
            vec![
                Handle { at: c[1], x: Some("a"), y: None },
                Handle { at: c[2], x: Some("d"), y: Some("s") },
                Handle { at: c[4], x: Some("r"), y: None },
            ]
        }
        Graph::Filter => {
            let db = response(v("mode").round() as usize, 1.0, v("res"));
            h(Point::new(r.x0 + r.width() * p("cutoff"), filter_y(r, db)), Some("cutoff"), Some("res"))
        }
        Graph::Eq => {
            let y = |hz: f64| eq_y(r, eq_db(doc, m, hz));
            let f = v("freq").max(1.0);
            vec![
                Handle { at: Point::new(hz_x(r, 60.0), y(60.0)), x: None, y: Some("low") },
                Handle { at: Point::new(hz_x(r, f), y(f)), x: Some("freq"), y: Some("mid") },
                Handle { at: Point::new(hz_x(r, 12_000.0), y(12_000.0)), x: None, y: Some("high") },
            ]
        }
        Graph::Comp => {
            let t = v("thresh");
            let top = comp_db(doc, m, 0.0);
            vec![
                Handle { at: db_pt(r, t, comp_db(doc, m, t)), x: Some("thresh"), y: None },
                Handle { at: db_pt(r, 0.0, top), x: None, y: Some("makeup") },
            ]
        }
        Graph::Gate => {
            let t = v("thresh").max(-60.0);
            h(db_pt(r, t, t), Some("thresh"), None)
        }
        Graph::Wave if v("wave").round() as usize == 3 => h(at(0.5 * v("pw"), 0.5), Some("pw"), None),
        Graph::Wave => Vec::new(),
        Graph::Fan => h(at(0.5 + 0.5 * p("detune"), 0.5), Some("detune"), Some("width")),
        Graph::Fm => h(at(p("feedback"), p("fm")), Some("feedback"), Some("fm")),
        Graph::Pluck => h(at(v("pick"), 0.5 + 0.38 * p("pluck")), Some("pick"), Some("pluck")),
        // the bridge is on the left, the middle of the strings on the right
        Graph::Strings => h(at(v("pos") * 2.0, 0.1 + 0.8 * p("pick")), Some("pos"), Some("pick")),
        Graph::Amp => vec![
            Handle { at: Point::new(hz_x(r, 90.0), r.center().y), x: None, y: Some("bass") },
            Handle { at: Point::new(hz_x(r, 600.0), r.center().y), x: None, y: Some("mid") },
            Handle { at: Point::new(hz_x(r, 3000.0), r.center().y), x: None, y: Some("treble") },
        ],
        Graph::Fold => h(at(0.5, 0.5), Some("bias"), Some("fold")),
        Graph::Drive => h(at(0.5, 0.5), Some("bias"), Some("drive")),
        Graph::Tape => h(at(p("wow"), 0.5 + 0.38 * p("drive")), Some("wow"), Some("drive")),
        Graph::Crush => h(at(p("rate"), p("bits")), Some("rate"), Some("bits")),
        Graph::Chorus => h(at(0.25, sway(doc, m, 0.25)), Some(timer(m)), Some("depth")),
        Graph::Comb => h(at(p("delay"), p("feedback")), Some("delay"), Some("feedback")),
        Graph::Notches => h(Point::new(hz_x(r, v("freq")), r.center().y), Some("freq"), Some("feedback")),
        Graph::Tremolo => h(at(0.5, 0.5), Some(timer(m)), Some("depth")),
        Graph::Lfo => h(at(0.5, 0.5), Some(timer(m)), Some("depth")),
        Graph::Bass => h(at((v("decay") / BASS_SECS).min(1.0), 0.1), Some("decay"), Some("punch")),
        Graph::Echoes => {
            let x = (delay_time(doc, m) / ECHO_SECS).min(1.0);
            h(at(x, v("feedback").min(1.0)), Some(timer(m)), Some("feedback"))
        }
        Graph::Tail => {
            let pre = v("pre");
            let d = v("decay");
            vec![
                Handle { at: at(pre / TAIL_SECS, 0.95), x: Some("pre"), y: None },
                // where the tail has fallen to a third
                Handle { at: at(((pre + d / 6.9) / TAIL_SECS).min(1.0), 0.37), x: Some("decay"), y: None },
            ]
        }
        Graph::Space => h(at(p("decay"), 0.5), Some("decay"), None),
        Graph::Table => h(at(p("pos"), 0.5), Some("pos"), None),
        Graph::Cloud => h(at(p("pos"), p("size")), Some("pos"), Some("size")),
        Graph::Sound => {
            let mut out = h(at(v("start"), 0.5), Some("start"), None);
            if v("mode").round() as usize == 2 {
                out.push(Handle { at: at(v("loop"), 0.9), x: Some("loop"), y: None });
            }
            out
        }
        Graph::Ladder => {
            let y = filter_y(r, ladder_db(v("mode"), 1.0, v("res")));
            h(Point::new(r.x0 + r.width() * p("cutoff"), y), Some("cutoff"), Some("res"))
        }
        Graph::Vowel => h(at(v("vowel"), 0.1 + 0.8 * v("sharp")), Some("vowel"), Some("sharp")),
        Graph::Shape => h(at(0.5, 0.5), Some("bias"), Some("amount")),
        Graph::Bands => split_keys(m)
            .iter()
            .map(|k| Handle { at: Point::new(hz_x(r, v(k)), r.center().y), x: Some(k), y: None })
            .collect(),
        Graph::Curve => POINTS
            .iter()
            .enumerate()
            .map(|(i, k)| Handle { at: at(i as f64 / 7.0, v(k)), x: None, y: Some(k) })
            .collect(),
        Graph::Keys | Graph::Steps | Graph::Notes | Graph::Dial | Graph::Map | Graph::Peq => Vec::new(),
    }
}

/// The points of a drawn curve.
pub const POINTS: [&str; 8] = ["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8"];

/// The knobs that say where a splitter splits.
fn split_keys(m: &Module) -> &'static [&'static str] {
    if m.kind == sat_modules::fx::BAND_SPLIT { &["freq"] } else { &["low", "high"] }
}

/// A ladder's response in dB at `ratio` × its cutoff.
fn ladder_db(mode: f64, ratio: f64, res: f64) -> f64 {
    20.0 * f64::from(sat_dsp::color::ladder_gain(mode.round() as usize, ratio as f32, res as f32)).max(1e-4).log10()
}

/// How far a drag over all of `rect` turns parameter `key` of display `g`:
/// what is drawn on a longer scale than its knob follows the pointer.
pub fn travel(g: Graph, key: &str, rect: Rect) -> f64 {
    let r = inner(rect);
    match (g, key) {
        (Graph::Adsr, "a" | "d" | "r") => r.width() / 4.0,
        (Graph::Pluck, "pick") => r.width() * 0.5,
        (Graph::Wave, _) => r.width() * 0.5,
        (_, "pre" | "bias" | "rate" | "len") => r.width(),
        (Graph::Eq, "freq") => r.width() * 0.53,
        // knobs over part of what is drawn, 20 Hz to 20 kHz
        (Graph::Bands, "low") => r.width() * 0.81,
        (Graph::Bands, "high") => r.width() * 0.73,
        (Graph::Bands, _) => r.width() * 0.91,
        (Graph::Curve | Graph::Shape, k) if k != "bias" => r.height(),
        (Graph::Vowel, "sharp") => r.height() * 0.8,
        (Graph::Notches, "freq") => r.width() * 0.53,
        (Graph::Comp, "thresh") => r.width() * 50.0 / 60.0,
        _ if handles_up(g, key) => r.height(),
        _ => r.width(),
    }
}

fn handles_up(g: Graph, key: &str) -> bool {
    !matches!((g, key), (Graph::Fm, "feedback") | (Graph::Fan, "detune"))
        && matches!(
            key,
            "s" | "res" | "low" | "mid" | "high" | "makeup" | "width" | "fm" | "pluck" | "fold" | "drive" | "bits"
        )
        || matches!(key, "depth" | "feedback" | "punch") && g != Graph::Fm
}

/// The envelope's corners: start, attack peak, decay end, sustain end, release end.
fn adsr_points(doc: &Document, m: &Module, r: Rect) -> [Point; 5] {
    let q = r.width() / 4.0;
    let (a, d, s, rel) = (pos(doc, m, "a"), pos(doc, m, "d"), pos(doc, m, "s"), pos(doc, m, "r"));
    let sy = r.y1 - r.height() * s;
    let x1 = r.x0 + q * a.max(0.02);
    let x2 = x1 + q * d.max(0.02);
    let x3 = x2 + q * 0.8;
    let x4 = x3 + q * rel.max(0.02);
    [Point::new(r.x0, r.y1), Point::new(x1, r.y0), Point::new(x2, sy), Point::new(x3, sy), Point::new(x4, r.y1)]
}

/// A state variable filter's gain in dB at `f` times its cutoff.
pub(crate) fn response(mode: usize, f: f64, res: f64) -> f64 {
    let q = 0.6 + res * 6.0;
    let den = ((1.0 - f * f).powi(2) + (f / q).powi(2)).sqrt();
    let g = match mode {
        0 => 1.0 / den,
        1 => (f / q) / den,
        _ => f * f / den,
    };
    20.0 * g.max(1e-6).log10()
}

fn filter_y(r: Rect, db: f64) -> f64 {
    r.y0 + r.height() * (0.4 - db / 60.0).clamp(0.0, 1.0)
}

/// An eq's gain in dB at `f`.
fn eq_db(doc: &Document, m: &Module, f: f64) -> f64 {
    let v = |k: &str| value(doc, m, k) as f64;
    v("low") / (1.0 + (f / 200.0).powi(2))
        + v("mid") * (-(f / v("freq").max(1.0)).log2().powi(2) * 0.8).exp()
        + v("high") * (f / 5000.0).powi(2) / (1.0 + (f / 5000.0).powi(2))
}

fn eq_y(r: Rect, db: f64) -> f64 {
    r.center().y - (db / 15.0).clamp(-1.0, 1.0) * r.height() / 2.0
}

/// A compressor's output for `x` dB in.
fn comp_db(doc: &Document, m: &Module, x: f64) -> f64 {
    let v = |k: &str| value(doc, m, k) as f64;
    let t = v("thresh");
    v("makeup") + if x > t { t + (x - t) / v("ratio").max(1.0) } else { x }
}

/// How far up a chorus's delay is, `t` across its display.
fn sway(doc: &Document, m: &Module, t: f64) -> f64 {
    0.5 + 0.42 * pos(doc, m, "depth") * (TAU * t * cycles(rate(doc, m))).sin()
}

/// The parameter that sets a module's rate or time: the length, once it
/// follows the song.
fn timer(m: &Module) -> &'static str {
    if sat_modules::synced(m) { LEN } else { sat_modules::timed(&m.kind).unwrap_or(LEN) }
}

/// The seconds of a module's length, at the song's first tempo.
fn length_secs(doc: &Document, m: &Module) -> f64 {
    let bpm = doc.base_value(&sat_doc::ParamTarget::Tempo).unwrap_or(120.0).max(1.0);
    SongAt::default().beats(value(doc, m, LEN)) * 60.0 / bpm as f64
}

/// A module's rate in Hz.
pub(crate) fn rate(doc: &Document, m: &Module) -> f64 {
    if sat_modules::synced(m) { 1.0 / length_secs(doc, m) } else { value(doc, m, "rate") as f64 }
}

/// A delay's time in seconds, as the engine takes it: a length too long for
/// it is halved.
fn delay_time(doc: &Document, m: &Module) -> f64 {
    if !sat_modules::synced(m) {
        return value(doc, m, "time") as f64;
    }
    let mut s = length_secs(doc, m);
    while s > ECHO_SECS {
        s *= 0.5;
    }
    s
}

/// How many turns of an lfo at `rate` Hz to draw: more when it is faster,
/// but always enough to see and few enough to tell apart.
fn cycles(rate: f64) -> f64 {
    (rate * 2.0).sqrt().clamp(1.0, 9.0)
}

/// The seconds of a bass's tail shown.
const BASS_SECS: f64 = 3.0;

/// Points along `r`, `y` giving how high (0-1) at how far across (0-1).
fn plot(r: Rect, n: usize, y: impl Fn(f64) -> f64) -> Vec<Point> {
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            Point::new(r.x0 + r.width() * t, r.y1 - r.height() * y(t).clamp(0.0, 1.0))
        })
        .collect()
}

/// The space between `pts` and `base`, filled.
fn fill(p: &mut Painter<'_>, pts: &[Point], base: f64, col: Rgba) {
    let (Some(f), Some(l)) = (pts.first(), pts.last()) else { return };
    let mut path = BezPath::new();
    path.move_to(Point::new(f.x, base));
    for q in pts {
        path.line_to(*q);
    }
    path.line_to(Point::new(l.x, base));
    path.close_path();
    p.path(&path, col);
}

/// Frequencies along the bottom of a display from 20 Hz to 20 kHz.
fn hz_grid(p: &mut Painter<'_>, th: &Theme, full: Rect, r: Rect) {
    let st = TextStyle::mono(8.5, th.c.text_secondary.alpha(0.75));
    for (hz, name) in [(100.0, "100"), (1000.0, "1k"), (10_000.0, "10k")] {
        let x = hz_x(r, hz);
        p.vline(x, full.y0, full.y1, th.tint(12));
        p.text(x + 3.0, full.y1 - 7.0, name, &st, Align::Left);
    }
}

/// Lines every `step` of `total` seconds, named.
fn sec_grid(p: &mut Painter<'_>, th: &Theme, full: Rect, r: Rect, total: f64, step: f64) {
    let st = TextStyle::mono(8.5, th.c.text_secondary.alpha(0.75));
    let mut s = step;
    while s < total - 1e-6 {
        let x = r.x0 + r.width() * s / total;
        p.vline(x, full.y0, full.y1, th.tint(12));
        p.text(x + 3.0, full.y0 + 7.0, &format!("{s}s"), &st, Align::Left);
        s += step;
    }
}

/// Draws display `g` of module `m` in `full`.
pub fn draw(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, full: Rect, g: Graph) {
    if g == Graph::Peq {
        return crate::eq::draw(p, th, cx, m, full);
    }
    p.rect(full, th.c.bg_well);
    p.clip(full, |p| paint(p, th, cx, m, full, g));
    let c = &th.c;
    for h in handles(cx.doc, m, g, full) {
        let hot = cx.view.knob.is_some_and(|(id, k)| id == m.id && (h.x == Some(k) || h.y == Some(k)));
        p.circle(h.at, 3.5, if hot { c.accent_primary } else { c.bg_well });
        p.circle_stroke(h.at, 3.0, 1.25, c.text_max);
    }
}

fn paint(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, full: Rect, g: Graph) {
    let c = &th.c;
    let doc = cx.doc;
    let r = inner(full);
    let accent = c.accent_primary;
    let soft = accent.alpha(0.14);
    let v = |k: &str| value(doc, m, k) as f64;
    let quarters = |p: &mut Painter<'_>| {
        for i in 1..4 {
            p.vline(r.x0 + r.width() * i as f64 / 4.0, full.y0, full.y1, th.tint(10));
        }
    };
    let mid_line = |p: &mut Painter<'_>| p.hline(full.x0, full.x1, r.center().y, th.tint(24));
    // a curve through the middle: input along the bottom, output up
    let transfer = |p: &mut Painter<'_>, f: &dyn Fn(f64) -> f64| {
        mid_line(p);
        p.vline(r.center().x, full.y0, full.y1, th.tint(24));
        p.line(Point::new(r.x0, r.y1), Point::new(r.x1, r.y0), 1.0, th.tint(20));
        let pts = plot(r, 160, |t| 0.5 + 0.48 * f(t * 2.0 - 1.0));
        p.polyline(&pts, 1.8, accent);
    };
    match g {
        Graph::Adsr => {
            quarters(p);
            let pts = adsr_points(doc, m, r);
            fill(p, &pts, r.y1, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Filter | Graph::Ladder => {
            hz_grid(p, th, full, r);
            let (mode, res) = (v("mode").round() as usize, v("res"));
            let response = |mode, ratio, res| match g {
                Graph::Ladder => ladder_db(mode as f64, ratio, res),
                _ => response(mode, ratio, res),
            };
            let at = |cut: f64| -> Vec<Point> {
                (0..=96)
                    .map(|i| {
                        let t = i as f64 / 96.0;
                        let db = response(mode, 10f64.powf(3.0 * (t - cut)), res);
                        Point::new(r.x0 + r.width() * t, filter_y(r, db))
                    })
                    .collect()
            };
            // where modulation has the cutoff now, faintly, then the knob's own
            let live = cx.live.get(&(m.id, "cutoff".to_string()));
            if let Some(v) = live.and_then(|v| v.first())
                && let Some(rt) = doc.routes_to(m.id, "cutoff").next()
            {
                p.polyline(&at(*v as f64), 1.0, owner_color(th, rt.from.module).alpha(0.8));
            }
            let pts = at(pos(doc, m, "cutoff"));
            fill(p, &pts, full.y1, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Eq => {
            hz_grid(p, th, full, r);
            mid_line(p);
            let pts: Vec<Point> = (0..=96)
                .map(|i| {
                    let t = i as f64 / 96.0;
                    Point::new(r.x0 + r.width() * t, eq_y(r, eq_db(doc, m, 20.0 * 1000f64.powf(t))))
                })
                .collect();
            fill(p, &pts, r.center().y, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Comp | Graph::Gate => {
            for db in [-48.0, -36.0, -24.0, -12.0] {
                let q = db_pt(r, db, db);
                p.vline(q.x, full.y0, full.y1, th.tint(10));
                p.hline(full.x0, full.x1, q.y, th.tint(10));
            }
            let t = db_pt(r, v("thresh").max(-60.0), 0.0).x;
            p.vline(t, full.y0, full.y1, c.accent_warning.alpha(0.6));
            p.line(db_pt(r, -60.0, -60.0), db_pt(r, 0.0, 0.0), 1.0, th.tint(24));
            let y = |x: f64| {
                if g == Graph::Comp {
                    comp_db(doc, m, x)
                } else if x < v("thresh") {
                    x + v("range")
                } else {
                    x
                }
            };
            let pts: Vec<Point> = (0..=120).map(|i| i as f64 / 2.0 - 60.0).map(|x| db_pt(r, x, y(x))).collect();
            fill(p, &pts, r.y1, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Wave => {
            quarters(p);
            mid_line(p);
            let shape = sat_dsp::Shape::from_index(v("wave") as f32);
            let pw = v("pw") as f32;
            let amp = 0.2 + 0.26 * v("level");
            let pts = plot(r, 240, |t| 0.5 + amp * f64::from(shape.at((t * 2.0).fract() as f32, pw)) * 0.95);
            fill(p, &pts, r.center().y, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Fan => {
            // a line per voice: how far off the note, and where it sits
            let n = v("voices").round().max(1.0) as usize;
            let spread = v("detune") / 100.0;
            let from = Point::new(r.center().x, r.y1);
            p.vline(from.x, full.y0, full.y1, th.tint(16));
            for i in 0..n {
                let k = if n == 1 { 0.0 } else { i as f64 / (n - 1) as f64 * 2.0 - 1.0 };
                let edge = if n == 1 { 1.0 } else { k.abs() };
                let level = if m.kind == sat_modules::instrument::UNISON && n > 2 && edge > 0.01 {
                    0.35 + 0.65 * v("blend")
                } else {
                    1.0
                };
                let to = Point::new(from.x + k * spread.max(0.02) * r.width() / 2.0, r.y1 - r.height() * level);
                p.line(from, to, 1.4, accent.alpha(0.35 + 0.65 * level as f32));
                // the dot's shade says which side: hollow left, filled right
                let pan = k * v("width");
                p.circle(
                    to,
                    2.5,
                    if pan < -0.05 {
                        c.accent_warning
                    } else if pan > 0.05 {
                        accent
                    } else {
                        c.text_max
                    },
                );
            }
        }
        Graph::Fm => {
            mid_line(p);
            let ratio = f64::from(sat_dsp::osc::ratio(v("ratio") as f32));
            // the fm knob only does something to what is cabled in: a sine here
            let cabled = doc.cables.values().any(|k| k.to.module == m.id && k.to.port == "fm");
            let (fm, fb) = (if cabled { v("fm") } else { 0.0 }, v("feedback"));
            let wave = |t: f64| {
                let (mut a, mut b) = (0.0, 0.0);
                for _ in 0..6 {
                    let y = (TAU * (t * ratio + fm * 0.5 * (TAU * t).sin() + fb * 0.2 * (a + b))).sin();
                    (b, a) = (a, y);
                }
                a
            };
            let pts = plot(r, 320, |t| 0.5 + 0.45 * wave(t * 2.0));
            fill(p, &pts, r.center().y, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Pluck => {
            // the string pulled at the pick, and how long it rings under it
            mid_line(p);
            let (pick, pull) = (v("pick"), 0.38 * pos(doc, m, "pluck"));
            let at = |x: f64, y: f64| Point::new(r.x0 + r.width() * x, r.y1 - r.height() * y);
            let bright = v("bright");
            for i in 1..5 {
                let k = pull * (1.0 - i as f64 * 0.2) * (0.4 + 0.6 * bright);
                let pts = plot(r, 60, |t| 0.5 - k * (PI * t).sin() * if i % 2 == 0 { -1.0 } else { 1.0 });
                p.polyline(&pts, 1.0, th.tint(34));
            }
            p.polyline(&[at(0.0, 0.5), at(pick, 0.5 + pull), at(1.0, 0.5)], 1.8, accent);
            let w = r.width() * pos(doc, m, "decay");
            p.rect(Rect::new(r.x0, full.y1 - 3.0, r.x0 + w, full.y1 - 1.0), accent.alpha(0.6));
        }
        Graph::Strings => {
            let kind = v("type").round() as usize;
            let x = |share: f64| r.x0 + r.width() * share * 2.0;
            let hear = 0.25 - 0.19 * v("pickup");
            // what hears them: a pickup, or the hole in the wood
            if kind == 1 || kind == 2 {
                p.circle_stroke(Point::new(x(0.3), r.center().y), r.height() * 0.5, 1.4, th.tint(40));
                p.circle(Point::new(x(hear), full.y0 + 5.0), 2.5, c.accent_warning);
            } else {
                let w = if kind == 3 { 9.0 } else { 7.0 };
                let bar = Rect::new(x(hear) - w, full.y0 + 4.0, x(hear) + w, full.y1 - 4.0);
                p.rect(bar, th.tint(20));
                p.vline(x(hear), bar.y0, bar.y1, c.accent_warning);
            }
            // the strings, pulled where they are picked
            let n = if kind == 3 { 4 } else { 6 };
            let pick = v("pos") * 2.0;
            for i in 0..n {
                let y = r.y1 - r.height() * (i as f64 + 0.5) / n as f64;
                let thick = (if kind == 3 { 2.6 } else { 1.9 }) - 1.1 * i as f64 / n as f64;
                let at = |x: f64, y: f64| Point::new(r.x0 + r.width() * x, y);
                p.polyline(&[at(0.0, y), at(pick, y - 2.5), at(1.0, y)], thick, accent.alpha(0.85));
                // how much the palm covers
                let palm = 0.3 * pos(doc, m, "mute");
                if palm > 0.0 {
                    p.line(at(0.0, y), at(palm, y), thick + 1.5, c.text_secondary);
                }
            }
            p.vline(r.x0, full.y0, full.y1, th.tint(50));
        }
        Graph::Amp => {
            hz_grid(p, th, full, r);
            mid_line(p);
            let hz: Vec<f32> = (0..=96).map(|i| (20.0 * 1000f64.powf(i as f64 / 96.0)) as f32).collect();
            let knobs: Vec<f32> = sat_modules::params_of(&m.kind).iter().map(|s| value(doc, m, s.key)).collect();
            let tone = sat_dsp::amp::Amp::tone(&knobs, &hz);
            let pts: Vec<Point> = tone
                .iter()
                .zip(&hz)
                .map(|(db, hz)| {
                    let y = (f64::from(*db) / 24.0).clamp(-1.0, 1.0);
                    Point::new(hz_x(r, f64::from(*hz)), r.center().y - r.height() * 0.5 * y)
                })
                .collect();
            fill(p, &pts, r.y1, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Vowel => {
            quarters(p);
            let (vow, size, sharp) = (v("vowel") as f32, v("size") as f32, v("sharp") as f32);
            let gain = |hz: f64| f64::from(sat_dsp::color::vowel_gain(hz as f32, vow, size, sharp));
            let pts = plot(r, 200, |t| 0.95 + 20.0 * gain(20.0 * 1000f64.powf(t)).max(1e-3).log10() / 42.0);
            fill(p, &pts, r.y1, soft);
            p.polyline(&pts, 1.8, accent);
            // which vowel it is nearest to
            for (i, name) in sat_dsp::color::VOWELS.iter().enumerate() {
                let near = (vow * 4.0 - i as f32).abs() < 0.5;
                let x = r.x0 + r.width() * (0.04 + 0.92 * i as f64 / 4.0);
                let style = TextStyle::mono(10.0, if near { accent } else { c.text_secondary });
                p.text(x, r.y1 - 5.0, name, &style, Align::Center);
            }
        }
        Graph::Shape => {
            let (mode, amount) = (v("mode").round() as usize, v("amount") as f32);
            let (bias, mix) = (v("bias"), v("mix"));
            let shape = |x: f64| f64::from(sat_dsp::color::shape(mode, x as f32, amount));
            transfer(p, &|x| x + (shape(x + bias) - x) * mix);
        }
        Graph::Bands => {
            hz_grid(p, th, full, r);
            let cuts: Vec<f64> = split_keys(m).iter().map(|k| v(k)).collect();
            let below = |hz: f64, cut: f64| 1.0 / (1.0 + (hz / cut).powi(4));
            let above = |hz: f64, cut: f64| 1.0 - below(hz, cut);
            for i in 0..=cuts.len() {
                let gain = |hz: f64| {
                    let lo = if i > 0 { above(hz, cuts[i - 1]) } else { 1.0 };
                    lo * cuts.get(i).map_or(1.0, |c| below(hz, *c))
                };
                let pts = plot(r, 160, |t| 0.8 + 20.0 * gain(20.0 * 1000f64.powf(t)).max(1e-3).log10() / 50.0);
                fill(p, &pts, r.y1, soft);
                p.polyline(&pts, 1.6, if i % 2 == 0 { accent } else { c.accent_warning });
            }
        }
        Graph::Curve => {
            quarters(p);
            let points: [f32; 8] = std::array::from_fn(|i| v(POINTS[i]) as f32);
            let smooth = v("shape") >= 0.5;
            let pts = plot(r, 210, |t| f64::from(sat_dsp::color::curve(&points, t as f32, smooth)));
            fill(p, &pts, r.y1, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Fold => {
            let gain = 1.0 + 7.0 * v("fold");
            let bias = v("bias");
            transfer(p, &|x| (PI / 2.0 * (x * gain + bias)).sin());
        }
        Graph::Drive => {
            let (k, bias) = (10f64.powf(v("drive") / 20.0), v("bias") * 0.5);
            let norm = 1.0 / k.tanh();
            let mix = v("mix");
            transfer(p, &|x| x * (1.0 - mix) + ((x * k + bias).tanh() - bias.tanh()) * norm * mix);
        }
        Graph::Tape => {
            mid_line(p);
            let gain = 10f32.powf(v("drive") as f32 / 20.0);
            let full = sat_dsp::tape::saturate(1.0, gain);
            // (a wave and its eighth harmonic, which wear takes)
            let hiss = pos(doc, m, "hiss");
            let bright = (1.0 - v("wear")).powi(2);
            let y = |t: f64| {
                let slow = f64::from(sat_dsp::tape::wander(t * 2.0 + 0.1)) * v("wow") * 0.045;
                let fast = (TAU * t * 17.0).sin() * v("flutter") * 0.006;
                let (s, c) = (TAU * 7.0 * (t + slow + fast)).sin_cos();
                let x = s + 0.22 * bright * (8.0 * s.atan2(c)).sin();
                let y = f64::from(sat_dsp::tape::saturate(x as f32, gain) / full);
                // the dropouts, and the hiss as a rough edge
                let dip = 1.0 - 0.8 * v("drops") * (-((t - 0.72) * 18.0).powi(2)).exp();
                let rough = (t * 7919.0).sin() * (t * 6101.0).cos() * (hiss * hiss) * 0.25;
                0.5 + 0.38 * (y * dip + rough)
            };
            let pts = plot(r, 480, y);
            fill(p, &pts, r.center().y, soft);
            p.polyline(&pts, 1.5, accent);
        }
        Graph::Crush => {
            mid_line(p);
            let steps = 2f64.powf(v("bits").round() - 1.0);
            // held for longer the lower the rate
            let held = (4.0 + 200.0 * pos(doc, m, "rate").powi(2)).round();
            let y = |t: f64| (((t * held).floor() / held * TAU).sin() * steps).round() / steps;
            p.polyline(&plot(r, 80, |t| 0.5 + 0.45 * (TAU * t).sin()), 1.0, th.tint(40));
            let pts = plot(r, 480, |t| 0.5 + 0.45 * y(t));
            fill(p, &pts, r.center().y, soft);
            p.polyline(&pts, 1.5, accent);
        }
        Graph::Chorus => {
            // the delay on the left and on the right as they sway
            quarters(p);
            mid_line(p);
            let side = 0.25 * v("spread") / cycles(rate(doc, m));
            p.polyline(&plot(r, 160, |t| sway(doc, m, t + side)), 1.4, c.accent_warning);
            p.polyline(&plot(r, 160, |t| sway(doc, m, t)), 1.8, accent);
        }
        Graph::Comb => {
            // the teeth a short delay cuts, up to 5 kHz
            let (d, fb, mix) = (v("delay"), v("feedback"), v("mix"));
            let gain = |hz: f64| {
                let a = TAU * hz * d;
                let (re, im) = (1.0 - fb * a.cos(), fb * a.sin());
                let q = re * re + im * im;
                let (wr, wi) = ((a.cos() * re - a.sin() * im) / q, (-a.sin() * re - a.cos() * im) / q);
                ((1.0 - mix + mix * wr).powi(2) + (mix * wi).powi(2)).sqrt()
            };
            let pts = plot(r, 360, |t| 0.6 + 20.0 * gain(t * 5000.0).max(1e-3).log10() / 50.0);
            fill(p, &pts, r.y1, soft);
            p.polyline(&pts, 1.4, accent);
        }
        Graph::Notches => {
            hz_grid(p, th, full, r);
            let (f0, fb, mix, n) = (v("freq"), v("feedback"), v("mix"), v("stages").round());
            let gain = |hz: f64| {
                // the all-pass chain's turn, then its feedback and the dry
                let a = -2.0 * n * (hz / f0).atan();
                let (re, im) = (1.0 - fb * a.cos(), -fb * a.sin());
                let q = re * re + im * im;
                let (wr, wi) = ((a.cos() * re + a.sin() * im) / q, (a.sin() * re - a.cos() * im) / q);
                let k = mix * 0.5;
                ((1.0 - k + k * wr).powi(2) + (k * wi).powi(2)).sqrt()
            };
            let pts = plot(r, 240, |t| 0.6 + 20.0 * gain(20.0 * 1000f64.powf(t)).max(1e-3).log10() / 50.0);
            fill(p, &pts, r.y1, soft);
            p.polyline(&pts, 1.6, accent);
        }
        Graph::Tremolo | Graph::Lfo => {
            let n = cycles(rate(doc, m));
            let depth = v("depth");
            let kind = v("wave").round() as usize;
            let names: &[usize] = if g == Graph::Lfo { &[0, 1, 2, 3] } else { &[0, 1, 3] };
            let shape = sat_dsp::Shape::from_index(names[kind.min(names.len() - 1)] as f32);
            let y = |t: f64| f64::from(shape.at((t * n).rem_euclid(1.0) as f32, 0.5));
            let pts = if g == Graph::Lfo {
                mid_line(p);
                plot(r, 240, |t| 0.5 + 0.48 * depth.max(0.04) * y(t))
            } else {
                // the level it leaves; the other side's too, when it pans
                let level = |t: f64| 0.04 + 0.92 * (1.0 - depth * 0.5 * (1.0 - y(t)));
                if v("stereo") > 0.01 {
                    let o = 0.5 * v("stereo") / n;
                    p.polyline(&plot(r, 240, |t| level(t + o)), 1.3, c.accent_warning);
                }
                plot(r, 240, level)
            };
            fill(p, &pts, if g == Graph::Lfo { r.center().y } else { r.y1 }, soft);
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Bass => {
            sec_grid(p, th, full, r, BASS_SECS, 1.0);
            // the tail's level, and the pitch falling onto the note at the hit
            let (d, k) = (v("decay").max(0.05), 1.0 + v("drive") * 8.0);
            let level = |t: f64| ((-6.9 * t * BASS_SECS / d).exp() * k).tanh() / k.tanh();
            let up = plot(r, 160, |t| 0.5 + 0.46 * level(t));
            let down = plot(r, 160, |t| 0.5 - 0.46 * level(t));
            for pts in [&up, &down] {
                fill(p, pts, r.center().y, soft);
                p.polyline(pts, 1.6, accent);
            }
            let punch = v("punch") / 24.0;
            // drawn 8 times slower than the tail, or it would be a line
            let pitch = plot(r, 160, |t| 0.5 + 0.46 * punch * (-t * BASS_SECS / 8.0 / 0.035).exp());
            p.polyline(&pitch, 1.4, c.accent_warning);
        }
        Graph::Echoes => {
            sec_grid(p, th, full, r, ECHO_SECS, 0.5);
            let (time, fb, mix) = (delay_time(doc, m).max(0.01), v("feedback"), v("mix"));
            let ping = sat_modules::spec(&m.kind, "ping").is_some() && v("ping") > 0.05;
            let bar = |p: &mut Painter<'_>, s: f64, h: f64, col: Rgba| {
                let x = r.x0 + r.width() * s / ECHO_SECS;
                p.rect(Rect::new(x, r.y1 - r.height() * h, x + 3.0, r.y1), col);
            };
            bar(p, 0.0, 1.0 - mix * 0.5, c.text_secondary);
            let mut k = 1;
            while k as f64 * time < ECHO_SECS && k < 200 {
                let h = fb.powi(k - 1).min(1.0) * (0.25 + 0.75 * mix);
                if h < 0.01 {
                    break;
                }
                // every other echo on the other side
                bar(p, k as f64 * time, h, if ping && k % 2 == 0 { c.accent_warning } else { accent });
                k += 1;
            }
        }
        Graph::Tail => {
            sec_grid(p, th, full, r, TAIL_SECS, 1.0);
            let (pre, d) = (v("pre"), v("decay").max(0.05));
            let hall = sat_modules::spec(&m.kind, "damp").is_some();
            let x0 = r.x0 + r.width() * pre / TAIL_SECS;
            p.rect(Rect::new(r.x0, r.y0, r.x0 + 2.0, r.y1), c.text_secondary);
            let late = Rect::new(x0.min(r.x1 - 1.0), r.y0, r.x1, r.y1);
            let secs = TAIL_SECS - pre;
            let tail = |k: f64| plot(late, 120, |t| 0.95 * (-6.9 * t * secs / d * k).exp());
            let pts = tail(1.0);
            fill(p, &pts, r.y1, soft);
            // the walls' first echoes, further apart in a bigger room
            for i in 0..9 {
                let s = (i * i) as f64 * 0.004 + i as f64 * 0.012;
                let x = x0 + s * (0.5 + 1.5 * v("size")) / TAIL_SECS * r.width();
                let h = 0.85 * (-6.9 * s / d).exp() * (0.6 + 0.4 * ((i * 7 % 5) as f64 / 4.0));
                p.rect(Rect::new(x, r.y1 - r.height() * h, x + 1.0, r.y1), accent.alpha(0.7));
            }
            if hall {
                // the highs die sooner the lower the damping
                let k = 1.0 + 3.5 * (1.0 - pos(doc, m, "damp"));
                p.polyline(&tail(k), 1.2, c.accent_warning);
            }
            p.polyline(&pts, 1.8, accent);
        }
        Graph::Keys
        | Graph::Steps
        | Graph::Notes
        | Graph::Dial
        | Graph::Sound
        | Graph::Cloud
        | Graph::Table
        | Graph::Map
        | Graph::Space
        | Graph::Peq => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_lie_on_their_displays_and_name_real_knobs() {
        let mut doc = Document::new(1);
        let (t, op) = sat_doc::Op::add_track("t", None, 0);
        sat_doc::apply(&mut doc, op).unwrap();
        let zone = doc.tracks[&t].source_zone.unwrap();
        let r = Rect::new(10.0, 10.0, 230.0, 100.0);
        let mut seen = 0;
        for (kind, _) in sat_modules::instrument::MODULES.iter().chain(sat_modules::fx::MODULES.iter()) {
            let Some(g) = crate::face::graph_of(kind) else { continue };
            let (id, op) = sat_modules::add_module(&doc, zone, kind, (0.0, 0.0));
            sat_doc::apply(&mut doc, op).unwrap();
            for h in handles(&doc, &doc.modules[&id], g, r) {
                assert!(r.inflate(1.0, 1.0).contains(h.at), "{kind} {h:?}");
                for k in [h.x, h.y].into_iter().flatten() {
                    assert!(sat_modules::spec(kind, k).is_some(), "{kind}.{k}");
                    assert!(travel(g, k, r) > 10.0);
                }
                seen += 1;
            }
        }
        assert!(seen > 15, "{seen}");
    }
}
