//! The modulation matrix: every modulation on the selected track's patch in
//! one table, in the bottom panel. The same connections show as cables and
//! rings on the canvas and in each card's mod list; this is where they all
//! read at once, with what scales them (via) and how a source is read
//! (uni/bipolar).
//!
//! Layout is pure geometry ([`MatrixLayout`]) so the app can hit-test drags
//! and tests can check it without a GPU.

use sat_doc::*;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::grid;
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::{self, PanelView};

/// Height of a row.
pub const ROW_H: f64 = 26.0;
/// Height of the column heads.
const HEAD_H: f64 = 22.0;

/// What the table is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// Grouped by source.
    #[default]
    Source,
    /// Grouped by the module and knob moved.
    Target,
}

/// The matrix's own state.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MatrixView {
    /// Vertical scroll, in pixels.
    pub scroll: f64,
    /// The sort.
    pub sort: Sort,
}

/// One route's row and its cells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatrixRow {
    /// The route.
    pub route: ModRouteId,
    /// The whole row.
    pub rect: Rect,
    /// The source cell.
    pub source: Rect,
    /// The target cell (module · knob).
    pub target: Rect,
    /// The depth bar (drag sideways; double-click resets).
    pub depth: Rect,
    /// The via dropdown.
    pub via: Rect,
    /// The polarity toggle: auto, uni, bi.
    pub polarity: [Rect; 3],
    /// The remove button.
    pub remove: Rect,
}

/// Where everything is.
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixLayout {
    /// The panel.
    pub rect: Rect,
    /// The zone listed (the selected track's instrument).
    pub zone: Option<ZoneId>,
    /// The rows' area.
    pub list: Rect,
    /// The source and target column heads (click to sort).
    pub heads: [(Sort, Rect); 2],
    /// The rows, in order.
    pub rows: Vec<MatrixRow>,
    /// The add button, in the header.
    pub add: Option<Rect>,
    /// How far the list can scroll.
    pub max_scroll: f64,
}

/// What a point is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MatrixHit {
    /// A column head: sort by it.
    Sort(Sort),
    /// A depth bar.
    Depth(ModRouteId),
    /// A via dropdown.
    Via(ModRouteId),
    /// A polarity choice.
    Polarity(ModRouteId, Polarity),
    /// A remove button.
    Remove(ModRouteId),
    /// Elsewhere on a row: shows that route on the canvas.
    Row(ModRouteId),
    /// The add button.
    Add,
    /// Nothing.
    None,
}

const POLARITIES: [Polarity; 3] = [Polarity::Auto, Polarity::Uni, Polarity::Bi];

/// The routes listed, in order.
pub fn routes(doc: &Document, zone: ZoneId, sort: Sort) -> Vec<&ModRoute> {
    let name = |m: ModuleId| doc.modules.get(&m).map_or("", |m| m.name.as_str());
    let mut v: Vec<&ModRoute> = doc.routes_on(zone).collect();
    v.sort_by(|a, b| {
        let src = |r: &ModRoute| (name(r.from.module).to_string(), r.from.port.clone());
        let tgt = |r: &ModRoute| (name(r.module).to_string(), r.param.clone());
        match sort {
            Sort::Source => (src(a), tgt(a)).cmp(&(src(b), tgt(b))),
            Sort::Target => (tgt(a), src(a)).cmp(&(tgt(b), src(b))),
        }
        .then(a.id.0.cmp(&b.id.0))
    });
    v
}

/// Lays the matrix out in the panel `r`.
pub fn layout(doc: &Document, track: Option<TrackId>, view: &MatrixView, r: Rect) -> MatrixLayout {
    let zone = track.and_then(|t| doc.tracks.get(&t)).and_then(|t| t.instrument_zone);
    let head_y = r.y0 + crate::area::HEADER_H;
    let body = Rect::new(r.x0 + 8.0, head_y, r.x1 - 8.0, r.y1);
    let w = body.width();
    // columns: source, target, depth, via, polarity, remove
    let src_w = (w * 0.2).clamp(110.0, 200.0);
    let tgt_w = (w * 0.26).clamp(140.0, 260.0);
    let depth_w = (w * 0.22).clamp(110.0, 240.0);
    let via_w = (w * 0.14).clamp(90.0, 160.0);
    let pol_w = 3.0 * 40.0;
    let cols = |x0: f64| {
        let s = Rect::new(x0, 0.0, x0 + src_w, 0.0);
        let t = Rect::new(s.x1 + 8.0, 0.0, s.x1 + 8.0 + tgt_w, 0.0);
        let d = Rect::new(t.x1 + 8.0, 0.0, t.x1 + 8.0 + depth_w, 0.0);
        let v = Rect::new(d.x1 + 12.0, 0.0, d.x1 + 12.0 + via_w, 0.0);
        let p = Rect::new(v.x1 + 8.0, 0.0, v.x1 + 8.0 + pol_w, 0.0);
        (s, t, d, v, p)
    };
    let (s, t, ..) = cols(body.x0);
    let heads = [
        (Sort::Source, Rect::new(s.x0, head_y, s.x1, head_y + HEAD_H)),
        (Sort::Target, Rect::new(t.x0, head_y, t.x1, head_y + HEAD_H)),
    ];
    let list = Rect::new(body.x0, head_y + HEAD_H, body.x1, r.y1 - 4.0);
    let listed = zone.map(|z| routes(doc, z, view.sort)).unwrap_or_default();
    let max_scroll = (listed.len() as f64 * ROW_H - list.height()).max(0.0);
    let scroll = view.scroll.clamp(0.0, max_scroll);
    let rows = listed
        .iter()
        .enumerate()
        .map(|(i, route)| {
            let y0 = list.y0 + i as f64 * ROW_H - scroll;
            let (y1, cy) = (y0 + ROW_H, y0 + ROW_H / 2.0);
            let (s, t, d, v, p) = cols(body.x0);
            let at = |c: Rect| Rect::new(c.x0, y0 + 3.0, c.x1, y1 - 3.0);
            let pol =
                |i: usize| Rect::new(p.x0 + i as f64 * 40.0, y0 + 4.0, p.x0 + (i + 1) as f64 * 40.0 - 2.0, y1 - 4.0);
            let rm = Rect::new(p.x1 + 10.0, cy - 9.0, p.x1 + 28.0, cy + 9.0);
            MatrixRow {
                route: route.id,
                rect: Rect::new(body.x0, y0, body.x1, y1),
                source: at(s),
                target: at(t),
                depth: Rect::new(d.x0, cy - 4.0, d.x1, cy + 4.0),
                via: at(v),
                polarity: [pol(0), pol(1), pol(2)],
                remove: rm,
            }
        })
        .collect();
    let add = zone.map(|_| {
        let x1 = r.x1 - 96.0;
        Rect::new(x1 - 64.0, r.y0 + 5.0, x1, r.y0 + crate::area::HEADER_H - 5.0)
    });
    MatrixLayout { rect: r, zone, list, heads, rows, add, max_scroll }
}

impl MatrixLayout {
    /// What `pt` is on.
    pub fn hit(&self, pt: Point) -> MatrixHit {
        if self.add.is_some_and(|a| a.contains(pt)) {
            return MatrixHit::Add;
        }
        if let Some((s, _)) = self.heads.iter().find(|(_, r)| r.contains(pt)) {
            return MatrixHit::Sort(*s);
        }
        if !self.list.contains(pt) {
            return MatrixHit::None;
        }
        let Some(row) = self.rows.iter().find(|r| r.rect.contains(pt)) else { return MatrixHit::None };
        if row.remove.contains(pt) {
            return MatrixHit::Remove(row.route);
        }
        if row.depth.inflate(0.0, 8.0).contains(pt) {
            return MatrixHit::Depth(row.route);
        }
        if row.via.contains(pt) {
            return MatrixHit::Via(row.route);
        }
        if let Some(i) = row.polarity.iter().position(|r| r.contains(pt)) {
            return MatrixHit::Polarity(row.route, POLARITIES[i]);
        }
        MatrixHit::Row(row.route)
    }
}

/// Draws the matrix; returns its layout.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    track: Option<TrackId>,
    view: &MatrixView,
    gview: &grid::GridView,
    r: Rect,
) -> MatrixLayout {
    let c = &th.c;
    let l = layout(doc, track, view, r);
    let (bar, x) = panel::draw_bar(p, th, r, PanelView::Mods);
    let cy = bar.center().y;
    let n = l.rows.len();
    let count = match n {
        0 => "no modulation".to_string(),
        1 => "1 connection".to_string(),
        n => format!("{n} connections"),
    };
    p.text(x + 8.0, cy, &count, &TextStyle::mono(11.0, c.text_secondary), Align::Left);
    if let Some(a) = l.add {
        p.rrect(a, 4.0, c.bg_control);
        icons::draw(p, Icon::Plus, Rect::new(a.x0 + 7.0, cy - 5.0, a.x0 + 17.0, cy + 5.0), c.text_strong);
        p.text(a.x0 + 22.0, cy, "add", &TextStyle::mono(11.0, c.text_strong), Align::Left);
    }
    if l.zone.is_none() {
        let at = r.center();
        p.text(
            at.x,
            at.y,
            "no instrument patch on this track",
            &TextStyle::mono(12.0, c.text_secondary),
            Align::Center,
        );
        return l;
    }
    // column heads; the sorted one is brighter
    let head = |s: Sort| TextStyle::mono(10.5, if view.sort == s { c.text_strong } else { c.text_secondary });
    let hy = l.heads[0].1.center().y;
    for (s, hr) in &l.heads {
        let label = if *s == Sort::Source { "source" } else { "moves" };
        let w = p.text(hr.x0 + 2.0, hy, label, &head(*s), Align::Left);
        if view.sort == *s {
            icons::draw(
                p,
                Icon::ChevronDown,
                Rect::new(hr.x0 + w + 6.0, hy - 4.0, hr.x0 + w + 14.0, hy + 4.0),
                c.text_strong,
            );
        }
    }
    if let Some(row) = l.rows.first() {
        let st = TextStyle::mono(10.5, c.text_secondary);
        p.text(row.depth.x0, hy, "depth", &st, Align::Left);
        p.text(row.via.x0 + 2.0, hy, "via", &st, Align::Left);
        p.text(row.polarity[0].x0 + 2.0, hy, "reads as", &st, Align::Left);
    }
    p.hline(l.list.x0, l.list.x1, l.list.y0 - 0.5, c.border_subtle);
    if l.rows.is_empty() {
        let at = l.list.center();
        p.text(
            at.x,
            at.y,
            "drop a cable on a knob, use a source's map button, or add one here",
            &TextStyle::mono(11.0, c.text_secondary),
            Align::Center,
        );
        return l;
    }
    let list = l.list;
    p.clip(list, |p| {
        let mut last_group: Option<String> = None;
        for (i, row) in l.rows.iter().enumerate() {
            let Some(route) = doc.mod_routes.get(&row.route) else { continue };
            let ry = row.rect.center().y;
            let col = grid::owner_color(th, route.from.module);
            let hot = gview.selected == Some(route.from.module)
                || gview.knob.is_some_and(|(m, k)| m == route.module && k == route.param);
            if hot {
                p.rect(row.rect, col.alpha(0.08));
            } else if i % 2 == 1 {
                p.rect(row.rect, c.bg_field.alpha(0.35));
            }
            // grouped by the sort column: its name only on the first row of a run
            let target = doc.modules.get(&route.module);
            let knob =
                target.and_then(|m| sat_modules::spec(&m.kind, &route.param)).map_or(route.param.as_str(), |s| s.label);
            let src = grid::source_name(doc, &route.from);
            let tgt = format!("{} \u{b7} {knob}", target.map_or("?", |m| m.name.as_str()));
            let group = if view.sort == Sort::Source { src.clone() } else { tgt.clone() };
            let first = last_group.as_ref() != Some(&group);
            last_group = Some(group);
            let strong = TextStyle::mono(11.5, c.text_strong);
            let quiet = TextStyle::mono(11.5, c.text_secondary);
            p.circle(Point::new(row.source.x0 + 5.0, ry), 3.0, col);
            let st = if view.sort == Sort::Source && !first { &quiet } else { &strong };
            p.text_fit(row.source.x0 + 14.0, ry, &src, st, row.source.width() - 16.0);
            let st = if view.sort == Sort::Target && !first { &quiet } else { &strong };
            p.text_fit(row.target.x0, ry, &tgt, st, row.target.width());
            // depth: a centred bar, with the number beside it
            let d = row.depth;
            let bw = d.width() - 44.0;
            let bar = Rect::new(d.x0, d.y0, d.x0 + bw, d.y1);
            p.rrect(bar, 2.0, c.bg_field);
            let mid = bar.center().x;
            let to = mid + route.depth as f64 * bw / 2.0;
            p.rrect(Rect::new(mid.min(to), bar.y0, mid.max(to).max(mid.min(to) + 1.0), bar.y1), 2.0, col.alpha(0.85));
            p.rect(Rect::new(mid - 0.5, bar.y0 - 2.0, mid + 0.5, bar.y1 + 2.0), c.text_secondary.alpha(0.6));
            let pct = format!("{:+.0}%", route.depth * 100.0);
            p.text(d.x1, ry, &pct, &TextStyle::mono(11.0, c.text_strong), Align::Right);
            // via
            p.rrect(row.via, 3.0, c.bg_control);
            let (vtext, vcol) = match &route.via {
                Some(v) => (grid::source_name(doc, v), grid::owner_color(th, v.module)),
                None => ("none".to_string(), c.text_secondary),
            };
            if route.via.is_some() {
                p.circle(Point::new(row.via.x0 + 8.0, ry), 2.5, vcol);
            }
            let vx = row.via.x0 + if route.via.is_some() { 15.0 } else { 7.0 };
            let vst = TextStyle::mono(11.0, if route.via.is_some() { c.text_strong } else { c.text_secondary });
            p.text_fit(vx, ry, &vtext, &vst, row.via.x1 - vx - 16.0);
            icons::draw(
                p,
                Icon::ChevronDown,
                Rect::new(row.via.x1 - 13.0, ry - 4.0, row.via.x1 - 5.0, ry + 4.0),
                c.text_secondary,
            );
            for (i, pr) in row.polarity.iter().enumerate() {
                let on = route.polarity == POLARITIES[i];
                p.rrect(*pr, 3.0, if on { col.alpha(0.3) } else { c.bg_field });
                let label = match i {
                    0 => "auto",
                    1 => "uni",
                    _ => "bi",
                };
                let st = TextStyle::mono(10.5, if on { c.text_max } else { c.text_secondary });
                p.text(pr.center().x, ry, label, &st, Align::Center);
            }
            icons::draw(p, Icon::Close, row.remove.inset(-4.0), c.text_secondary);
        }
    });
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_matrix_lists_the_tracks_routes_with_a_cell_for_each_setting() {
        let demo = crate::demo::demo();
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
        let find = |kind: &str| demo.doc.modules_on(zone).find(|m| m.kind == kind).map(|m| m.id).unwrap();
        let mut h = History::new(demo.doc.clone(), 4);
        let (lfo, filter, env) = (find("lfo"), find("filter"), find("adsr"));
        let mut ops = Vec::new();
        for (from, param) in [(PortRef::new(lfo, "out"), "cutoff"), (PortRef::new(env, "env"), "res")] {
            let id = ModRouteId::new();
            ops.push(Op::SetModRoute { id, route: Some(ModRoute::new(id, zone, from, filter, param, 0.3)) });
        }
        h.apply("mod", ops).unwrap();
        let doc = h.doc();
        let r = Rect::new(0.0, 500.0, 1200.0, 800.0);
        let l = layout(doc, Some(track), &MatrixView::default(), r);
        assert_eq!(l.zone, Some(zone));
        assert_eq!(l.rows.len(), 2);
        // sorted by source name: adsr before lfo
        assert_eq!(doc.mod_routes[&l.rows[0].route].from.module, env);
        let row = l.rows[1];
        assert_eq!(l.hit(row.depth.center()), MatrixHit::Depth(row.route));
        assert_eq!(l.hit(row.via.center()), MatrixHit::Via(row.route));
        assert_eq!(l.hit(row.polarity[2].center()), MatrixHit::Polarity(row.route, Polarity::Bi));
        assert_eq!(l.hit(row.remove.center()), MatrixHit::Remove(row.route));
        assert_eq!(l.hit(row.source.center()), MatrixHit::Row(row.route));
        assert_eq!(l.hit(l.heads[1].1.center()), MatrixHit::Sort(Sort::Target));
        assert_eq!(l.hit(l.add.unwrap().center()), MatrixHit::Add);
        // by target: cutoff before res
        let l = layout(doc, Some(track), &MatrixView { sort: Sort::Target, ..Default::default() }, r);
        assert_eq!(doc.mod_routes[&l.rows[0].route].param, "cutoff");
        // no track, no zone
        assert!(layout(doc, None, &MatrixView::default(), r).rows.is_empty());
    }
}
