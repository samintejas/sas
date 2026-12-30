//! The card where scales and grooves are picked and edited: the song's, the
//! ones saved under a name, and a module's own. Opened from the top bar it
//! edits them; opened from a module, a row is also what the module uses.
//!
//! The list is on the left, what is picked in it on the right.

use sat_doc::{Document, Groove, ModuleId};
use sat_modules::groove;
use sat_modules::shared::{self, Place, Sort, Uses};
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::arrange::{ArrangeState, Rename};
use crate::face;
use crate::paint::{Align, Painter, TextStyle};

const PAD: f64 = 8.0;
const LIST_W: f64 = 132.0;
const ROW_H: f64 = 22.0;
const TITLE_H: f64 = 24.0;
const KEYS_H: f64 = 72.0;
const STEPS_H: f64 = 96.0;
const DROP_H: f64 = 22.0;

/// The card's parts.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingSection {
    /// What it edits.
    pub place: Place,
    /// Scales or grooves.
    pub sort: Sort,
    /// Whose setting is picked.
    pub uses: Uses,
    /// The settings to pick from; a named one can be removed.
    pub rows: Vec<(Uses, Rect, Option<Rect>)>,
    /// The row that saves a new named setting, while there is room for one.
    pub add: Option<Rect>,
    /// The octave of keys or the groove's steps.
    pub graph: Rect,
    /// The scale's root, for scales.
    pub root: Option<Rect>,
    /// The scale's or the groove's name.
    pub name: Rect,
    /// The part right of the list.
    side: Rect,
}

/// What a point on the card is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingHit {
    /// A setting in the list.
    Pick(Uses),
    /// The cross of a named setting.
    Remove(u8),
    /// The row that saves a new one.
    Add,
    /// A key: the scale's root.
    Key(u8),
    /// A groove's step.
    Step(usize),
    /// The dropdown of roots.
    Root,
    /// The dropdown of scales or grooves.
    Name,
}

/// The settings the list of `place` offers.
fn choices(doc: &Document, place: Place, sort: Sort) -> Vec<Uses> {
    let module = if let Place::Module(id) = place { doc.modules.get(&id) } else { None };
    let off = module.is_some_and(|m| m.kind == sat_modules::PIANO_ROLL).then_some(Uses::Off);
    let named = shared::named(doc, sort).into_iter().map(|(n, _)| Uses::Named(n));
    off.into_iter().chain([Uses::Song]).chain(named).chain(module.map(|_| Uses::Custom)).collect()
}

/// The size the card needs; `None` when what it edits is gone.
pub fn size(doc: &Document, place: Place) -> Option<(f64, f64)> {
    let (sort, _) = place.at(doc)?;
    let rows = choices(doc, place, sort).len() + 1;
    let (w, h) = match sort {
        Sort::Scale => (196.0, KEYS_H),
        Sort::Groove => (320.0, STEPS_H),
    };
    Some((LIST_W + w + 2.0 * PAD, (rows as f64 * ROW_H + 8.0).max(TITLE_H + h + DROP_H + 2.0 * PAD)))
}

/// Lays the card out in `r`.
pub fn layout(doc: &Document, place: Place, r: Rect) -> Option<SettingSection> {
    let (sort, uses) = place.at(doc)?;
    let row = |i: usize| {
        let y = r.y0 + 4.0 + i as f64 * ROW_H;
        Rect::new(r.x0, y, r.x0 + LIST_W, y + ROW_H)
    };
    let list = choices(doc, place, sort);
    let n = list.len();
    let rows = list
        .into_iter()
        .enumerate()
        .map(|(i, u)| {
            let r = row(i);
            let x = matches!(u, Uses::Named(_)).then(|| Rect::new(r.x1 - 22.0, r.y0, r.x1, r.y1));
            (u, r, x)
        })
        .collect();
    let side = Rect::new(r.x0 + LIST_W, r.y0, r.x1, r.y1);
    let (x0, x1, y0) = (side.x0 + PAD, side.x1 - PAD, side.y0 + TITLE_H);
    let h = if sort == Sort::Scale { KEYS_H } else { STEPS_H };
    let y = y0 + h + PAD;
    let root = (sort == Sort::Scale).then(|| Rect::new(x0, y, x0 + 44.0, y + DROP_H));
    Some(SettingSection {
        place,
        sort,
        uses,
        rows,
        add: (uses != Uses::Off && shared::named(doc, sort).len() < shared::SLOTS).then(|| row(n)),
        graph: Rect::new(x0, y0, x1, y0 + h),
        root,
        name: Rect::new(root.map_or(x0, |r| r.x1 + 4.0), y, if root.is_some() { x1 } else { x0 + 130.0 }, y + DROP_H),
        side,
    })
}

impl SettingSection {
    /// What `pt` is on.
    pub fn hit(&self, pt: Point) -> Option<SettingHit> {
        for (u, r, x) in &self.rows {
            if let (Some(x), Uses::Named(n)) = (x, u)
                && x.contains(pt)
            {
                return Some(SettingHit::Remove(*n));
            }
            if r.contains(pt) {
                return Some(SettingHit::Pick(*u));
            }
        }
        if self.add.is_some_and(|r| r.contains(pt)) {
            return Some(SettingHit::Add);
        }
        if self.uses == Uses::Off {
            return None;
        }
        if self.graph.contains(pt) {
            return match self.sort {
                Sort::Scale => face::key_at(self.graph, pt).map(SettingHit::Key),
                Sort::Groove => Some(SettingHit::Step(face::step_at(self.graph, pt))),
            };
        }
        if self.root.is_some_and(|r| r.contains(pt)) {
            return Some(SettingHit::Root);
        }
        self.name.contains(pt).then_some(SettingHit::Name)
    }
}

/// `g` with step `i` under `pt` on a display of steps in `r`, marked as
/// edited; `reset` puts the step back on its place.
pub fn step_moved(g: &Groove, r: Rect, i: usize, pt: Point, reset: bool) -> Groove {
    let (late, loud) = if reset { (0.0, 0.0) } else { face::step_under(r, i, pt, 1.0, groove::VELOCITY) };
    let (s, v) = groove::step_keys(i);
    let mut g = g.clone();
    g.values.insert(s.into(), late);
    g.values.insert(v.into(), loud);
    if !g.name.ends_with(", edited") {
        g.name.push_str(", edited");
    }
    g
}

/// Draws the card's parts.
pub fn draw(p: &mut Painter<'_>, th: &Theme, doc: &Document, st: &ArrangeState, l: &SettingSection, pointer: Point) {
    let c = &th.c;
    for (u, r, x) in &l.rows {
        let on = *u == l.uses;
        if on {
            p.rect(*r, c.accent_primary_subtle);
        } else if r.contains(pointer) {
            p.rect(*r, c.bg_hover);
        }
        let cy = r.center().y;
        let typing = if let Uses::Named(n) = u { st.typing(Rename::Setting(l.sort, *n)) } else { None };
        let name = typing.unwrap_or_else(|| shared::name_of(doc, l.sort, *u));
        let ink = if on { c.text_max } else { c.text_strong };
        p.text_fit(r.x0 + 10.0, cy, &name, &TextStyle::sans(12.0, ink), LIST_W - 36.0);
        // how many modules use it, or a cross to remove it
        if let Some(x) = x.filter(|_| r.contains(pointer)) {
            let ink = if x.contains(pointer) { c.text_max } else { c.text_secondary };
            let (o, d) = (x.center(), 3.5);
            p.line(Point::new(o.x - d, o.y - d), Point::new(o.x + d, o.y + d), 1.3, ink);
            p.line(Point::new(o.x - d, o.y + d), Point::new(o.x + d, o.y - d), 1.3, ink);
        } else if !matches!(u, Uses::Off | Uses::Custom) {
            let n = shared::users(doc, l.sort, *u).len();
            let t = TextStyle::mono(10.0, c.text_secondary);
            p.text(r.x1 - 10.0, cy, &n.to_string(), &t, Align::Right);
        }
    }
    if let Some(r) = l.add {
        if r.contains(pointer) {
            p.rect(r, c.bg_hover);
        }
        let ink = c.text_secondary;
        p.text(r.x0 + 10.0, r.center().y, "+ save as new", &TextStyle::sans(12.0, ink), Align::Left);
    }
    p.vline(l.side.x0, l.side.y0, l.side.y1, c.border_default);
    let cy = l.side.y0 + TITLE_H / 2.0;
    let small = TextStyle::mono(10.0, c.text_secondary);
    if l.uses == Uses::Off {
        p.text(l.graph.x0, cy, "no scale: every pitch", &small, Align::Left);
        return;
    }
    // whose it is says who an edit reaches
    let n = shared::users(doc, l.sort, l.uses).len();
    let who = match l.uses {
        Uses::Custom => "only this module".to_string(),
        _ => format!("{n} module{} use{} it", if n == 1 { "" } else { "s" }, if n == 1 { "s" } else { "" }),
    };
    p.text(l.graph.x0, cy, &who, &small, Align::Left);
    match l.sort {
        Sort::Scale => {
            let Some(key) = l.place.key(doc) else { return };
            face::draw_octave(p, th, key, l.graph);
            if let Some(r) = l.root {
                face::drop_box(p, th, r, "", sat_dsp::scale::ROOTS[key.root as usize % 12]);
            }
            let name = sat_dsp::scale::NAMES[(key.scale as usize).min(sat_dsp::scale::NAMES.len() - 1)];
            face::drop_box(p, th, l.name, "", name);
        }
        Sort::Groove => {
            let Some(g) = l.place.groove(doc) else { return };
            face::draw_groove(p, th, &groove::module_of(&g), l.graph);
            face::drop_box(p, th, l.name, "", &g.name);
        }
    }
}

/// What the header or toolbar of module `m` says it uses.
pub fn label(doc: &Document, m: ModuleId, values: bool) -> String {
    doc.modules.get(&m).map_or(String::new(), |m| shared::uses_label(doc, m, values))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::{Op, apply};

    #[test]
    fn a_module_picks_from_a_list_and_the_top_bar_edits_it() {
        let mut doc = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut doc, op).unwrap();
        let zone = doc.tracks[&t].source_zone.unwrap();
        let (roll, op) = sat_modules::add_module(&doc, zone, sat_modules::PIANO_ROLL, (0.0, 0.0));
        apply(&mut doc, op).unwrap();
        let (slot, op) = shared::add(&doc, Sort::Scale, Uses::Song).unwrap();
        apply(&mut doc, op).unwrap();
        let lay = |doc: &Document, place| {
            let (w, h) = size(doc, place).unwrap();
            layout(doc, place, Rect::new(100.0, 50.0, 100.0 + w, 50.0 + h)).unwrap()
        };
        let l = lay(&doc, Place::Module(roll));
        let list: Vec<Uses> = l.rows.iter().map(|r| r.0).collect();
        assert_eq!(list, [Uses::Off, Uses::Song, Uses::Named(slot), Uses::Custom]);
        assert_eq!(l.uses, Uses::Off);
        assert_eq!(l.hit(l.rows[1].1.center()), Some(SettingHit::Pick(Uses::Song)));
        assert_eq!(l.hit(l.graph.center()), None, "no scale to edit");
        let l = lay(&doc, Place::Shared(Sort::Scale, Uses::Song));
        assert_eq!(l.rows.len(), 2);
        assert_eq!(l.hit(l.rows[1].2.unwrap().center()), Some(SettingHit::Remove(slot)));
        assert_eq!(l.hit(Point::new(l.graph.x0 + 4.0, l.graph.y1 - 4.0)), Some(SettingHit::Key(0)));
        assert_eq!(l.hit(l.name.center()), Some(SettingHit::Name));
        assert_eq!(l.hit(l.add.unwrap().center()), Some(SettingHit::Add));
        // a groove's step goes where it is dragged
        let l = lay(&doc, Place::Shared(Sort::Groove, Uses::Song));
        let pt = Point::new(l.graph.x0 + l.graph.width() * 5.3 / 16.0, l.graph.y0 + 40.0);
        let g = step_moved(&groove::of_song(&doc), l.graph, 5, pt, false);
        let (late, loud) = groove::step(&groove::module_of(&g), 5);
        assert!((late - 0.3).abs() < 0.01 && loud > 0.5, "{late} {loud}");
        assert!(g.name.ends_with(", edited"));
        // a setting that is gone has no card
        assert!(size(&doc, Place::Shared(Sort::Groove, Uses::Named(3))).is_none());
    }
}
