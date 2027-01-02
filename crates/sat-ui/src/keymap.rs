//! A multisampler's map: its recordings as boxes over a keyboard, as wide as
//! their keys and as high as their velocities, with the ones played when a
//! key is let go in a strip under them. Press one to hear and pick it, drag
//! its edges or the whole box, and set its note, tuning, gain and side below.

use im::Vector;
use sat_doc::{KeyZone, Module};
use sat_modules::keymap::{self, Edge};
use sat_modules::spec::note_name;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::face::Ctx;
use crate::paint::{Align, Painter, TextStyle};

/// Height of the keys, and of the strip of recordings played on release.
const KEYS_H: f64 = 11.0;
const TAILS_H: f64 = 8.0;
/// Where the values after the first start in their row: a gain is longer than
/// a note.
const SPLITS: [f64; 3] = [0.21, 0.49, 0.78];
/// How near an edge the pointer takes hold of it.
const GRAB: f64 = 4.0;

/// What a press on a picked recording moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// One side.
    Edge(Edge),
    /// All of it, along the keys.
    All,
    /// One of its values.
    Value(Value),
}

/// A value of a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    /// The note that was played.
    Root,
    /// Retuning in semitones.
    Tune,
    /// Gain in dB.
    Gain,
    /// Its side.
    Pan,
}

impl Value {
    /// All, in the order they stand.
    pub const ALL: [Value; 4] = [Value::Root, Value::Tune, Value::Gain, Value::Pan];

    fn label(self) -> &'static str {
        ["note", "tune", "gain", "pan"][self as usize]
    }

    fn shown(self, z: &KeyZone) -> String {
        match self {
            Value::Root => note_name(z.root),
            Value::Tune => format!("{:+.2}", z.tune),
            Value::Gain => format!("{:+.1}", z.gain_db),
            Value::Pan if z.pan.abs() < 0.005 => "C".into(),
            Value::Pan => format!("{}{:.0}", if z.pan < 0.0 { "L" } else { "R" }, z.pan.abs() * 100.0),
        }
    }

    /// `z` with this value moved `up` pixels.
    fn moved(self, z: &mut KeyZone, up: f64) {
        let at = |v: f32, step: f64, most: f32, round: f32| {
            (((v as f64 + up * step) as f32 * round).round() / round).clamp(-most, most)
        };
        match self {
            Value::Root => z.root = (z.root as f64 + (up / 8.0).round()).clamp(0.0, 127.0) as u8,
            Value::Tune => z.tune = at(z.tune, 0.01, 24.0, 100.0),
            Value::Gain => z.gain_db = at(z.gain_db, 0.1, 36.0, 10.0),
            Value::Pan => z.pan = at(z.pan, 0.01, 1.0, 100.0),
        }
    }

    /// `z` with this value as it comes.
    fn reset(self, z: &mut KeyZone) {
        match self {
            Value::Root => {}
            Value::Tune => z.tune = 0.0,
            Value::Gain => z.gain_db = 0.0,
            Value::Pan => z.pan = 0.0,
        }
    }
}

/// Where the parts of a map are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Geom {
    boxes: Rect,
    tails: Rect,
    keys: Rect,
    /// The first key shown, and how many.
    first: u8,
    count: u8,
}

impl Geom {
    fn new(map: &Vector<KeyZone>, r: Rect) -> Geom {
        let keys = Rect::new(r.x0, r.y1 - KEYS_H, r.x1, r.y1);
        let h = if map.iter().any(|z| z.tail) { TAILS_H } else { 0.0 };
        let tails = Rect::new(r.x0, keys.y0 - h, r.x1, keys.y0);
        // whole octaves around what is there, four at least
        let lo = map.iter().map(|z| z.keys.0.min(z.root)).min().unwrap_or(36);
        let hi = map.iter().map(|z| z.keys.1.max(z.root)).max().unwrap_or(95);
        let (mut a, mut b) = (lo / 12, hi / 12 + 1);
        while b - a < 4 {
            a = a.saturating_sub(1);
            b = (b + 1).min(11);
        }
        let first = a * 12;
        let count = (b * 12).min(128) - first;
        Geom { boxes: Rect::new(r.x0, r.y0, r.x1, tails.y0), tails, keys, first, count }
    }

    fn key_w(&self) -> f64 {
        self.boxes.width() / self.count as f64
    }

    fn x(&self, key: u8) -> f64 {
        self.boxes.x0 + (key as f64 - self.first as f64) * self.key_w()
    }

    fn key_at(&self, x: f64) -> f64 {
        self.first as f64 + (x - self.boxes.x0) / self.key_w()
    }

    fn vel_at(&self, y: f64) -> f64 {
        (self.boxes.y1 - y) / self.boxes.height() * 128.0
    }

    fn of(&self, z: &KeyZone) -> Rect {
        let (x0, x1) = (self.x(z.keys.0), self.x(z.keys.1.saturating_add(1)));
        if z.tail {
            return Rect::new(x0, self.tails.y0, x1, self.tails.y1);
        }
        let y = |v: f64| self.boxes.y1 - v / 128.0 * self.boxes.height();
        Rect::new(x0, y(z.vels.1 as f64 + 1.0), x1, y(z.vels.0 as f64))
    }

    fn edge(&self, z: &KeyZone, pt: Point) -> Option<Edge> {
        let r = self.of(z);
        if !r.inflate(GRAB, GRAB).contains(pt) {
            return None;
        }
        // a small box keeps some middle to take hold of
        let (gx, gy) = (GRAB.min(r.width() / 4.0), GRAB.min(r.height() / 4.0));
        let mut near = vec![
            (pt.x - r.x0, gx, Edge::Low),
            (r.x1 - pt.x, gx, Edge::High),
            (pt.y - r.y0, gy, Edge::Loud),
            (r.y1 - pt.y, gy, Edge::Soft),
        ];
        if z.tail {
            near.truncate(2);
        }
        near.into_iter().filter(|(d, g, _)| d <= g).min_by(|a, b| a.0.total_cmp(&b.0)).map(|n| n.2)
    }
}

/// What a press at `pt` on a map in `r` takes hold of, where number `picked`
/// is picked: a side of that one, or the recording there. The takes of a note
/// lie on each other: pressing them again picks the next.
pub fn press(map: &Vector<KeyZone>, r: Rect, pt: Point, picked: Option<usize>) -> Option<(usize, Part)> {
    let g = Geom::new(map, r);
    if let Some((i, e)) = picked.and_then(|i| Some((i, g.edge(map.get(i)?, pt)?))) {
        return Some((i, Part::Edge(e)));
    }
    let here: Vec<usize> = (0..map.len()).filter(|i| g.of(&map[*i]).contains(pt)).collect();
    let next = picked.and_then(|p| here.iter().position(|i| *i == p)).map_or(0, |n| (n + 1) % here.len());
    here.get(next).map(|i| (*i, Part::All))
}

/// The side of picked recording `i` under `pt`.
pub fn edge_at(map: &Vector<KeyZone>, r: Rect, pt: Point, i: usize) -> Option<Edge> {
    Geom::new(map, r).edge(map.get(i)?, pt)
}

/// The value under `pt` in the row of them at `r`.
pub fn value_at(r: Rect, pt: Point) -> Value {
    let at = (pt.x - r.x0) / r.width();
    Value::ALL[SPLITS.iter().filter(|x| **x <= at).count()]
}

/// The map after dragging `part` of recording `i` from `a` to `b`, from how
/// it was when the drag began. `fine` is how much slower values go.
pub fn dragged(
    from: &Vector<KeyZone>,
    r: Rect,
    i: usize,
    part: Part,
    a: Point,
    b: Point,
    fine: f64,
) -> Vector<KeyZone> {
    let g = Geom::new(from, r);
    let whole = |v: f64| v.round().clamp(0.0, 127.0) as u8;
    match part {
        Part::Edge(Edge::Low) => keymap::drag(from, i, Edge::Low, whole(g.key_at(b.x))),
        Part::Edge(Edge::High) => keymap::drag(from, i, Edge::High, whole(g.key_at(b.x) - 1.0)),
        Part::Edge(Edge::Soft) => keymap::drag(from, i, Edge::Soft, whole(g.vel_at(b.y))),
        Part::Edge(Edge::Loud) => keymap::drag(from, i, Edge::Loud, whole(g.vel_at(b.y) - 1.0)),
        Part::All => keymap::shift(from, i, ((b.x - a.x) / g.key_w()).round() as i32),
        Part::Value(v) => {
            let mut out = from.clone();
            if let Some(z) = out.get_mut(i) {
                v.moved(z, (a.y - b.y) * fine);
            }
            out
        }
    }
}

/// The map with value `v` of recording `i` as it comes.
pub fn reset(map: &Vector<KeyZone>, i: usize, v: Value) -> Vector<KeyZone> {
    let mut out = map.clone();
    if let Some(z) = out.get_mut(i) {
        v.reset(z);
    }
    out
}

fn picked<'a>(cx: &Ctx<'_>, m: &'a Module) -> Option<(usize, &'a KeyZone)> {
    let (_, i) = cx.view.recording.filter(|(id, _)| *id == m.id)?;
    Some((i, m.map.get(i)?))
}

/// Draws the map of `m` in `r`.
pub fn draw(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, r: Rect) {
    let c = &th.c;
    p.rect(r, c.bg_well);
    let g = Geom::new(&m.map, r);
    let w = g.key_w();
    for k in (0..g.count).step_by(12).skip(1) {
        p.vline(g.x(g.first + k), r.y0, g.keys.y0, th.tint(18));
    }
    if m.map.is_empty() {
        let st = TextStyle::mono(10.5, c.text_secondary);
        p.text(g.boxes.center().x, g.boxes.center().y, "no recordings yet", &st, Align::Center);
    }
    let pick = picked(cx, m);
    // takes lie on each other: one box for all of them
    let mut seen = std::collections::HashSet::new();
    for z in m.map.iter().filter(|z| seen.insert((z.keys, z.vels, z.tail))) {
        let b = g.of(z);
        let b = Rect::new(b.x0, b.y0, (b.x1 - 1.0).max(b.x0 + 1.0), (b.y1 - 1.0).max(b.y0 + 1.0));
        // a harder hit is brighter
        let ink = if z.tail { 0.3 } else { 0.28 + 0.5 * z.vels.1 as f32 / 127.0 };
        p.rect(b, c.accent_warning.alpha(ink));
    }
    if let Some((_, z)) = pick {
        let b = g.of(z);
        p.rect(b, c.text_max.alpha(0.25));
        for (x0, y0, x1, y1) in [
            (b.x0, b.y0, b.x1, b.y0 + 1.5),
            (b.x0, b.y1 - 1.5, b.x1, b.y1),
            (b.x0, b.y0, b.x0 + 1.5, b.y1),
            (b.x1 - 1.5, b.y0, b.x1, b.y1),
        ] {
            p.rect(Rect::new(x0, y0, x1, y1), c.text_max);
        }
    }
    // the keys, the one recorded marked
    p.rect(g.keys, th.tint(150));
    for k in g.first..g.first + g.count {
        let x = g.x(k);
        if [1, 3, 6, 8, 10].contains(&(k % 12)) {
            p.rect(Rect::new(x, g.keys.y0, x + w, g.keys.y0 + KEYS_H * 0.6), c.bg_well);
        } else if k % 12 == 0 && k > g.first {
            p.vline(x, g.keys.y0, g.keys.y1, c.bg_well);
        }
    }
    if let Some((_, z)) = pick {
        let x = g.x(z.root);
        p.rect(Rect::new(x, g.keys.y0, x + w.max(2.0), g.keys.y1), c.accent_primary);
    }
}

/// Draws the values of the picked recording of `m` in `r`.
pub fn draw_values(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, r: Rect) {
    let c = &th.c;
    p.rect(r, c.bg_field);
    let cy = r.center().y;
    let small = TextStyle::mono(9.5, c.text_secondary);
    let Some((_, z)) = picked(cx, m) else {
        let say = if m.map.is_empty() { "" } else { "press a recording to hear and change it" };
        p.text_fit(r.x0 + 7.0, cy, say, &small, r.width() - 14.0);
        return;
    };
    let at = |i: usize| r.x0 + r.width() * [0.0, SPLITS[0], SPLITS[1], SPLITS[2], 1.0][i];
    for (i, v) in Value::ALL.into_iter().enumerate() {
        let (x, w) = (at(i), at(i + 1) - at(i));
        if i > 0 {
            p.vline(x, r.y0, r.y1, c.border_subtle);
        }
        let lw = p.text(x + 6.0, cy, v.label(), &small, Align::Left);
        p.text_fit(x + 10.0 + lw, cy, &v.shown(z), &TextStyle::mono(10.5, c.text_max), w - lw - 11.0);
    }
}

/// Draws the name of the instrument `m` plays in `r`, and how many
/// recordings it has: a click loads another.
pub fn draw_name(p: &mut Painter<'_>, th: &Theme, m: &Module, r: Rect) {
    let c = &th.c;
    p.rect(r, c.bg_field);
    let cy = r.center().y;
    let mut room = r.width() - 14.0;
    if m.map.is_empty() {
        let st = TextStyle::mono(10.5, c.text_secondary);
        return p.text_fit(r.x0 + 7.0, cy, "load an sfz file or recordings", &st, room);
    }
    let n: std::collections::HashSet<_> = m.map.iter().map(|z| z.audio).collect();
    let many = format!("{} recording{}", n.len(), if n.len() == 1 { "" } else { "s" });
    room -= p.text(r.x1 - 7.0, cy, &many, &TextStyle::mono(9.5, c.text_secondary), Align::Right) + 6.0;
    p.text_fit(r.x0 + 7.0, cy, &m.name, &TextStyle::mono(10.5, c.text_max), room);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::AudioId;

    fn map() -> Vector<KeyZone> {
        let z = |keys, vels| KeyZone { keys, vels, ..KeyZone::new(AudioId::new(), 60) };
        let tail = KeyZone { tail: true, ..z((48, 71), (0, 127)) };
        [z((48, 59), (0, 63)), z((48, 59), (64, 127)), z((48, 59), (64, 127)), z((60, 71), (0, 127)), tail]
            .into_iter()
            .collect()
    }

    #[test]
    fn a_press_picks_what_is_under_it_and_takes_by_turns() {
        let m = map();
        let r = Rect::new(10.0, 10.0, 262.0, 100.0);
        let g = Geom::new(&m, r);
        let mid = |i: usize| g.of(&m[i]).center();
        assert_eq!(press(&m, r, mid(0), None), Some((0, Part::All)));
        assert_eq!(press(&m, r, mid(1), None), Some((1, Part::All)));
        assert_eq!(press(&m, r, mid(1), Some(1)), Some((2, Part::All)));
        assert_eq!(press(&m, r, mid(1), Some(2)), Some((1, Part::All)));
        assert_eq!(press(&m, r, mid(4), Some(3)), Some((4, Part::All)));
        assert_eq!(press(&m, r, Point::new(r.x1 - 2.0, r.y0 + 2.0), None), None);
    }

    #[test]
    fn an_edge_follows_the_pointer() {
        let m = map();
        let r = Rect::new(10.0, 10.0, 262.0, 100.0);
        let g = Geom::new(&m, r);
        let b = g.of(&m[1]);
        let at = Point::new(b.x1 - 1.0, b.center().y);
        assert_eq!(press(&m, r, at, Some(1)), Some((1, Part::Edge(Edge::High))));
        let to = Point::new(g.x(64) + 0.2, at.y);
        let d = dragged(&m, r, 1, Part::Edge(Edge::High), at, to, 1.0);
        assert_eq!((d[1].keys, d[3].keys), ((48, 63), (64, 71)));
        let up = Point::new(b.center().x, b.y1 - 10.0);
        let d = dragged(&m, r, 1, Part::Edge(Edge::Soft), at, up, 1.0);
        assert!(d[1].vels.0 > 64 && d[0].vels.1 + 1 == d[1].vels.0);
        let d = dragged(&m, r, 3, Part::All, at, at + vello::kurbo::Vec2::new(g.key_w() * 2.0, 0.0), 1.0);
        assert_eq!((d[3].keys, d[3].root), ((62, 73), 62));
        let d = dragged(&m, r, 3, Part::Value(Value::Gain), at, at - vello::kurbo::Vec2::new(0.0, 30.0), 1.0);
        assert_eq!(d[3].gain_db, 3.0);
        assert_eq!(reset(&d, 3, Value::Gain)[3].gain_db, 0.0);
    }

    #[test]
    fn the_keys_shown_hold_every_recording() {
        for (lo, hi) in [(0, 127), (60, 60), (21, 108), (120, 127)] {
            let one = Vector::unit(KeyZone { keys: (lo, hi), ..KeyZone::new(AudioId::new(), lo) });
            let g = Geom::new(&one, Rect::new(0.0, 0.0, 250.0, 90.0));
            assert!(g.first <= lo && g.first as u32 + g.count as u32 > hi as u32, "{g:?}");
        }
    }
}
