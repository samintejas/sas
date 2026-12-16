//! The inspector's modulation section, as in Bitwig: click a knob in the
//! patch and the inspector lists what moves it, each with its amount, how
//! the source is read (auto, uni, bi) and what scales it ("scale by");
//! select a modulation source instead and it lists the knobs it moves.
//!
//! Layout is pure geometry ([`ModSection`]) so the app can hit-test drags
//! and tests can check it without a GPU.

use sat_doc::*;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::patch::{self, PatchView};

/// Height of one modulation's block.
pub const ROW_H: f64 = 72.0;
/// Height of the section's heading.
const HEAD_H: f64 = 44.0;
/// Height of the line shown when nothing modulates the knob.
const EMPTY_H: f64 = 30.0;

/// What the section is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// A knob: the routes that move it.
    Knob(ModuleId, &'static str),
    /// A modulation source: the routes it drives.
    Source(ModuleId),
}

/// The section's focus: the knob last clicked in the patch on screen, else
/// its selected module if that is a modulation source.
pub fn focus(doc: &Document, view: &PatchView, on_screen: Option<ZoneId>) -> Option<Focus> {
    let zone = on_screen.filter(|z| doc.zones.get(z).is_some_and(|z| z.kind == ZoneKind::Instrument))?;
    let here = |m: &ModuleId| doc.modules.get(m).filter(|m| m.zone == zone);
    if let Some((m, k)) = view.focus.filter(|(m, _)| here(m).is_some()) {
        return Some(Focus::Knob(m, k));
    }
    view.selected.and_then(|m| here(&m)).filter(|m| patch::can_map(doc, m)).map(|m| Focus::Source(m.id))
}

/// The routes listed for a focus.
pub fn routes(doc: &Document, focus: Focus) -> Vec<&ModRoute> {
    let name = |m: ModuleId| doc.modules.get(&m).map_or(String::new(), |m| m.name.clone());
    let mut v: Vec<&ModRoute> = match focus {
        Focus::Knob(m, k) => doc.routes_to(m, k).collect(),
        Focus::Source(m) => doc.mod_routes.values().filter(|r| r.from.module == m).collect(),
    };
    v.sort_by(|a, b| {
        let key = |r: &ModRoute| (name(r.from.module), r.from.port.clone(), name(r.module), r.param.clone());
        key(a).cmp(&key(b)).then(a.id.0.cmp(&b.id.0))
    });
    v
}

/// One modulation's block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModBlock {
    /// The route.
    pub route: ModRouteId,
    /// The whole block.
    pub rect: Rect,
    /// The name line (the source, or for a source's list the knob).
    pub name: Rect,
    /// The remove button.
    pub remove: Rect,
    /// The amount bar (drag sideways; double-click resets).
    pub depth: Rect,
    /// Auto, uni, bi.
    pub polarity: [Rect; 3],
    /// The "scale by" dropdown.
    pub via: Rect,
}

/// The section's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct ModSection {
    /// What it is about.
    pub focus: Focus,
    /// Its card.
    pub rect: Rect,
    /// The add button.
    pub add: Rect,
    /// A block per route.
    pub rows: Vec<ModBlock>,
}

/// What a point is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ModHit {
    /// The add button.
    Add,
    /// An amount bar.
    Depth(ModRouteId),
    /// A polarity choice.
    Polarity(ModRouteId, Polarity),
    /// A "scale by" dropdown.
    Via(ModRouteId),
    /// A remove button.
    Remove(ModRouteId),
    /// A block's name: shows the other end in the patch.
    Name(ModRouteId),
}

/// The polarity choices, left to right.
pub const POLARITIES: [Polarity; 3] = [Polarity::Auto, Polarity::Uni, Polarity::Bi];

/// The section's height for `focus`.
pub fn height(doc: &Document, focus: Focus) -> f64 {
    let n = routes(doc, focus).len();
    HEAD_H + if n == 0 { EMPTY_H } else { n as f64 * ROW_H } + 6.0
}

/// Lays the section out across `x0..x1` from `y0`.
pub fn layout(doc: &Document, focus: Focus, x0: f64, x1: f64, y0: f64) -> ModSection {
    let rect = Rect::new(x0, y0, x1, y0 + height(doc, focus));
    let add = Rect::new(x1 - 62.0, y0 + 10.0, x1 - 10.0, y0 + 34.0);
    let (ix0, ix1) = (x0 + 12.0, x1 - 12.0);
    let rows = routes(doc, focus)
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let y = y0 + HEAD_H + i as f64 * ROW_H;
            let remove = Rect::new(ix1 - 18.0, y + 2.0, ix1, y + 20.0);
            let name = Rect::new(ix0, y + 2.0, remove.x0 - 4.0, y + 20.0);
            let depth = Rect::new(ix0, y + 28.0, ix1 - 48.0, y + 36.0);
            let pol =
                |k: usize| Rect::new(ix0 + k as f64 * 38.0, y + 44.0, ix0 + (k + 1) as f64 * 38.0 - 2.0, y + 64.0);
            let via = Rect::new(ix0 + 3.0 * 38.0 + 8.0, y + 44.0, ix1, y + 64.0);
            ModBlock {
                route: r.id,
                rect: Rect::new(x0, y, x1, y + ROW_H),
                name,
                remove,
                depth,
                polarity: [pol(0), pol(1), pol(2)],
                via,
            }
        })
        .collect();
    ModSection { focus, rect, add, rows }
}

impl ModSection {
    /// What `pt` is on, if anything.
    pub fn hit(&self, pt: Point) -> Option<ModHit> {
        if self.add.contains(pt) {
            return Some(ModHit::Add);
        }
        let b = self.rows.iter().find(|b| b.rect.contains(pt))?;
        if b.remove.contains(pt) {
            return Some(ModHit::Remove(b.route));
        }
        if b.depth.inflate(0.0, 7.0).contains(pt) {
            return Some(ModHit::Depth(b.route));
        }
        if let Some(i) = b.polarity.iter().position(|r| r.contains(pt)) {
            return Some(ModHit::Polarity(b.route, POLARITIES[i]));
        }
        if b.via.contains(pt) {
            return Some(ModHit::Via(b.route));
        }
        b.name.contains(pt).then_some(ModHit::Name(b.route))
    }
}

/// What a route's knob is called: "filter · cutoff".
pub fn knob_name(doc: &Document, module: ModuleId, param: &str) -> String {
    let Some(m) = doc.modules.get(&module) else { return param.to_string() };
    let label = sat_modules::spec(&m.kind, param).map_or(param, |s| s.label);
    format!("{} \u{b7} {label}", m.name)
}

/// Draws the section.
pub fn draw(p: &mut Painter<'_>, th: &Theme, doc: &Document, s: &ModSection) {
    let c = &th.c;
    p.rect(s.rect, c.bg_base);
    p.rect_stroke_px(s.rect, c.border_subtle);
    let hy = s.rect.y0 + 22.0;
    // the knob (or the source) is the title
    let what = match s.focus {
        Focus::Knob(m, k) => knob_name(doc, m, k),
        Focus::Source(m) => doc.modules.get(&m).map_or(String::new(), |m| format!("{} modulates", m.name)),
    };
    let tx = s.rect.x0 + 12.0;
    p.text_fit(tx, hy, &what, &TextStyle::mono(12.0, c.text_max).medium(), s.add.x0 - 8.0 - tx);
    p.rrect(s.add, 5.0, c.bg_control);
    p.rrect_stroke(s.add.inset(-0.5), 5.0, 1.0, c.border_strong.alpha(0.6));
    icons::draw(p, Icon::Plus, Rect::new(s.add.x0 + 7.0, hy - 5.0, s.add.x0 + 17.0, hy + 5.0), c.text_strong);
    p.text(s.add.x0 + 22.0, hy, "add", &TextStyle::mono(12.0, c.text_strong), Align::Left);
    if s.rows.is_empty() {
        let y = s.rect.y0 + HEAD_H + EMPTY_H / 2.0 - 4.0;
        p.text(s.rect.x0 + 12.0, y, "none", &TextStyle::mono(11.0, c.text_secondary), Align::Left);
        return;
    }
    for (i, b) in s.rows.iter().enumerate() {
        let Some(r) = doc.mod_routes.get(&b.route) else { continue };
        if i > 0 {
            p.hline(b.rect.x0 + 12.0, b.rect.x1 - 12.0, b.rect.y0 - 4.0, c.border_subtle);
        }
        let col = patch::owner_color(th, r.from.module);
        let ny = b.name.center().y;
        let name = match s.focus {
            Focus::Knob(..) => patch::source_name(doc, &r.from),
            Focus::Source(_) => knob_name(doc, r.module, &r.param),
        };
        p.circle(Point::new(b.name.x0 + 4.0, ny), 3.0, col);
        p.text_fit(b.name.x0 + 14.0, ny, &name, &TextStyle::mono(12.0, c.text_strong), b.name.width() - 14.0);
        icons::draw(p, Icon::Close, b.remove.inset(-4.0), c.text_secondary);
        // amount: a centred bar, the number beside it
        let d = b.depth;
        p.rrect(d, 2.0, c.bg_field);
        let mid = d.center().x;
        let to = mid + r.depth as f64 * d.width() / 2.0;
        p.rrect(Rect::new(mid.min(to), d.y0, mid.max(to).max(mid.min(to) + 1.0), d.y1), 2.0, col.alpha(0.85));
        p.rect(Rect::new(mid - 0.5, d.y0 - 2.0, mid + 0.5, d.y1 + 2.0), c.text_secondary.alpha(0.6));
        let pct = format!("{:+.0}%", r.depth * 100.0);
        p.text(b.rect.x1 - 12.0, d.center().y, &pct, &TextStyle::mono(11.0, c.text_strong), Align::Right);
        // auto / uni / bi
        for (k, pr) in b.polarity.iter().enumerate() {
            let on = r.polarity == POLARITIES[k];
            p.rrect(*pr, 3.0, if on { col.alpha(0.3) } else { c.bg_field });
            let label = ["auto", "uni", "bi"][k];
            let st = TextStyle::mono(10.5, if on { c.text_max } else { c.text_secondary });
            p.text(pr.center().x, pr.center().y, label, &st, Align::Center);
        }
        // scale by
        let v = b.via;
        let vy = v.center().y;
        p.rrect(v, 3.0, c.bg_control);
        let (text, strong) = match &r.via {
            Some(o) => (format!("\u{d7} {}", patch::source_name(doc, o)), true),
            None => ("scale by".to_string(), false),
        };
        let mut x = v.x0 + 7.0;
        if let Some(o) = &r.via {
            p.circle(Point::new(x + 2.5, vy), 2.5, patch::owner_color(th, o.module));
            x += 9.0;
        }
        let st = TextStyle::mono(10.5, if strong { c.text_strong } else { c.text_secondary });
        p.text_fit(x, vy, &text, &st, v.x1 - 16.0 - x);
        icons::draw(p, Icon::ChevronDown, Rect::new(v.x1 - 13.0, vy - 4.0, v.x1 - 5.0, vy + 4.0), c.text_secondary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_knob_lists_what_moves_it_and_a_source_what_it_moves() {
        let demo = crate::demo::demo();
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
        let find = |kind: &str| demo.doc.modules_on(zone).find(|m| m.kind == kind).map(|m| m.id).unwrap();
        let mut h = History::new(demo.doc.clone(), 4);
        let (lfo, filter, env) = (find("lfo"), find("filter"), find("adsr"));
        let mut ops = Vec::new();
        for (from, param) in [
            (PortRef::new(lfo, "out"), "cutoff"),
            (PortRef::new(env, "env"), "cutoff"),
            (PortRef::new(lfo, "out"), "res"),
        ] {
            let id = ModRouteId::new();
            ops.push(Op::SetModRoute { id, route: Some(ModRoute::new(id, zone, from, filter, param, 0.3)) });
        }
        h.apply("mod", ops).unwrap();
        let doc = h.doc();
        // the focus follows the clicked knob, else a selected source
        let mut view = PatchView { focus: Some((filter, "cutoff")), ..Default::default() };
        assert_eq!(focus(doc, &view, Some(zone)), Some(Focus::Knob(filter, "cutoff")));
        assert_eq!(focus(doc, &view, None), None);
        view.focus = None;
        view.selected = Some(lfo);
        assert_eq!(focus(doc, &view, Some(zone)), Some(Focus::Source(lfo)));
        view.selected = Some(filter);
        assert_eq!(focus(doc, &view, Some(zone)), None);
        let s = layout(doc, Focus::Knob(filter, "cutoff"), 0.0, 300.0, 100.0);
        assert_eq!(s.rows.len(), 2);
        // by source name: adsr before lfo
        assert_eq!(doc.mod_routes[&s.rows[0].route].from.module, env);
        let b = s.rows[1];
        assert_eq!(s.hit(b.depth.center()), Some(ModHit::Depth(b.route)));
        assert_eq!(s.hit(b.via.center()), Some(ModHit::Via(b.route)));
        assert_eq!(s.hit(b.polarity[1].center()), Some(ModHit::Polarity(b.route, Polarity::Uni)));
        assert_eq!(s.hit(b.remove.center()), Some(ModHit::Remove(b.route)));
        assert_eq!(s.hit(s.add.center()), Some(ModHit::Add));
        assert!(s.rows.iter().all(|b| b.via.x1 <= 288.0 && b.rect.y1 <= s.rect.y1));
        assert_eq!(layout(doc, Focus::Source(lfo), 0.0, 300.0, 0.0).rows.len(), 2);
        assert_eq!(height(doc, Focus::Knob(filter, "keytrk")), HEAD_H + EMPTY_H + 6.0);
    }
}
