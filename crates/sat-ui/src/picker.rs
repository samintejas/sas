//! The module picker, in the manner of Bitwig's Grid palette: a search
//! field and the module categories down the left, the chosen category's
//! modules as small preview tiles on the right. Typing searches every
//! category at once.

use sat_doc::ZoneKind;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::paint::{Align, Painter, TextStyle};

/// The picker's categories, in order, with the module kinds in each.
pub const CATEGORIES: [&str; 15] = [
    "notes",
    "note fx",
    "i/o",
    "instruments",
    "oscillator",
    "filter",
    "envelope",
    "lfo",
    "random",
    "shaper",
    "mix",
    "level",
    "pitch",
    "logic",
    "fx",
];

/// The category a module kind is listed under.
pub fn category(kind: &str) -> &'static str {
    use sat_modules::{fx, instrument as i, notefx};
    match kind {
        i::NOTE_IN | i::VOICE_OUT | fx::FX_IN | fx::FX_OUT => "i/o",
        i::KEY_SPLIT | i::CV_TO_NOTES => "note fx",
        _ if notefx::is_processor(kind) => "note fx",
        _ if sat_modules::SOURCES.iter().any(|(k, _)| *k == kind) => "notes",
        i::DRUM_RACK | i::BASS_808 | i::SAMPLER | fx::PLUGIN => "instruments",
        i::VCO | i::NOISE => "oscillator",
        i::FILTER | fx::FX_FILTER | fx::EQ => "filter",
        i::ADSR | i::VCA | fx::GATE => "envelope",
        i::LFO => "lfo",
        i::RANDOM | i::SAMPLE_HOLD => "random",
        i::FOLD | i::RING | fx::DRIVE | fx::CRUSH | fx::RING_MOD => "shaper",
        i::MIXER | i::CV_MIX | i::SPREAD | fx::SPLIT | fx::MERGE | fx::UTILITY => "mix",
        i::ATTEN | i::SLEW | fx::COMP | fx::LIMITER => "level",
        i::QUANTIZE => "pitch",
        i::COMPARE | i::LOGIC | i::CLOCK_DIV => "logic",
        _ => "fx",
    }
}

/// Width of the category column, and of a tile and its gap.
const CAT_W: f64 = 132.0;
const TILE_W: f64 = 150.0;
const TILE_H: f64 = 52.0;
const GAP: f64 = 6.0;
const ROW_H: f64 = 24.0;
const SEARCH_H: f64 = 30.0;
/// Tiles per row.
const COLS: usize = 3;

/// The picker's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct PickerLayout {
    /// The whole panel.
    pub panel: Rect,
    /// The search field.
    pub search: Rect,
    /// Category rows: index into [`CATEGORIES`] and row.
    pub cats: Vec<(usize, Rect)>,
    /// Module tiles: kind and tile.
    pub tiles: Vec<(&'static str, Rect)>,
}

/// The modules the picker offers: those of `zones` (sources, then
/// instrument modules, then effects), in category `cat`, or every one
/// matching `query` when there is one.
pub fn offered(zones: &[ZoneKind], cat: usize, query: &str) -> Vec<&'static str> {
    use sat_modules::{fx, instrument as i};
    let q = query.trim().to_lowercase();
    let mut out: Vec<&'static str> = Vec::new();
    for z in zones {
        for (k, label) in sat_modules::catalogue(*z) {
            // the patch's ends come with every track
            if [i::NOTE_IN, i::VOICE_OUT, fx::FX_IN, fx::FX_OUT].contains(k) && q.is_empty() && cat != 2 {
                continue;
            }
            let hit = if q.is_empty() {
                category(k) == CATEGORIES[cat.min(CATEGORIES.len() - 1)]
            } else {
                q.split_whitespace().all(|w| label.contains(w) || category(k).contains(w))
            };
            if hit && !out.contains(k) {
                out.push(k);
            }
        }
    }
    out
}

impl PickerLayout {
    /// The picker under `anchor` (its top right corner at the anchor's
    /// bottom right), kept inside `bounds`.
    pub fn new(anchor: Rect, bounds: Rect, zones: &[ZoneKind], cat: usize, query: &str) -> PickerLayout {
        let w = CAT_W + COLS as f64 * (TILE_W + GAP) + GAP * 2.0;
        let h = (SEARCH_H + GAP * 3.0 + CATEGORIES.len() as f64 * ROW_H).min(bounds.height() - 8.0);
        let x1 = anchor.x1.min(bounds.x1 - 4.0);
        let y0 = (anchor.y1 + 6.0).min(bounds.y1 - h - 4.0).max(bounds.y0);
        let panel = Rect::new((x1 - w).max(bounds.x0 + 4.0), y0, x1, y0 + h);
        let search = Rect::new(panel.x0 + GAP, panel.y0 + GAP, panel.x0 + CAT_W, panel.y0 + GAP + SEARCH_H);
        let cats = (0..CATEGORIES.len())
            .map(|i| {
                let y = search.y1 + GAP + i as f64 * ROW_H;
                (i, Rect::new(panel.x0 + GAP, y, panel.x0 + CAT_W, y + ROW_H))
            })
            .filter(|(_, r)| r.y1 <= panel.y1)
            .collect();
        let tx = panel.x0 + CAT_W + GAP * 2.0;
        let tiles = offered(zones, cat, query)
            .into_iter()
            .enumerate()
            .map(|(n, k)| {
                let (col, row) = (n % COLS, n / COLS);
                let x = tx + col as f64 * (TILE_W + GAP);
                let y = panel.y0 + GAP + row as f64 * (TILE_H + GAP);
                (k, Rect::new(x, y, x + TILE_W, y + TILE_H))
            })
            .filter(|(_, r)| r.y1 <= panel.y1)
            .collect();
        PickerLayout { panel, search, cats, tiles }
    }

    /// The module tile under `pt`.
    pub fn tile_at(&self, pt: Point) -> Option<&'static str> {
        self.tiles.iter().find(|(_, r)| r.contains(pt)).map(|(k, _)| *k)
    }

    /// The category row under `pt`.
    pub fn cat_at(&self, pt: Point) -> Option<usize> {
        self.cats.iter().find(|(_, r)| r.contains(pt)).map(|(i, _)| *i)
    }
}

/// Draws the picker: `cat` chosen, `query` typed so far.
pub fn draw(p: &mut Painter<'_>, th: &Theme, l: &PickerLayout, cat: usize, query: &str) {
    let c = &th.c;
    p.rrect(l.panel, 8.0, c.bg_surface);
    p.rrect_stroke(l.panel.inset(-0.5), 8.0, 1.0, c.border_strong);
    // search
    let s = l.search;
    p.rrect(s, 5.0, c.bg_base);
    p.rrect_stroke(s.inset(-0.5), 5.0, 1.0, c.accent_primary.alpha(0.6));
    let cy = s.center().y;
    crate::icons::draw(
        p,
        crate::icons::Icon::Search,
        Rect::new(s.x0 + 8.0, cy - 6.0, s.x0 + 20.0, cy + 6.0),
        c.text_secondary,
    );
    let st = TextStyle::sans(12.0, c.text_max);
    let w = p.text(s.x0 + 26.0, cy, query, &st, Align::Left);
    p.vline(s.x0 + 27.0 + w, cy - 7.0, cy + 7.0, c.accent_primary);
    // categories
    let searching = !query.trim().is_empty();
    for (i, r) in &l.cats {
        let on = !searching && *i == cat;
        if on {
            p.rrect(*r, 4.0, c.accent_primary_subtle);
        }
        let col = if on {
            c.text_max
        } else if searching {
            c.text_secondary
        } else {
            c.text_primary
        };
        p.text(r.x0 + 10.0, r.center().y, CATEGORIES[*i], &TextStyle::sans(12.0, col), Align::Left);
    }
    let split = l.panel.x0 + CAT_W + GAP * 1.5;
    p.vline(split, l.panel.y0 + GAP, l.panel.y1 - GAP, c.border_default);
    // tiles: a small card with the module's ports
    for (k, r) in &l.tiles {
        p.rrect(*r, 5.0, c.bg_base.mix(c.bg_surface, 0.5));
        p.rrect_stroke(r.inset(-0.5), 5.0, 1.0, c.border_default);
        let zc = crate::macros::kind_color(crate::patch::module_zone(k));
        p.rect(Rect::new(r.x0 + 1.0, r.y0 + 6.0, r.x0 + 4.0, r.y1 - 6.0), zc);
        p.text(r.x0 + 12.0, r.y0 + 15.0, sat_modules::label_of(k), &TextStyle::mono(12.0, c.text_strong), Align::Left);
        // where it goes, so two modules of one name tell apart
        let zone = match crate::patch::module_zone(k) {
            ZoneKind::Source => "notes",
            ZoneKind::Instrument => "voice",
            ZoneKind::Fx => "fx",
        };
        p.text(r.x1 - 8.0, r.y0 + 15.0, zone, &TextStyle::mono(10.0, c.text_secondary), Align::Right);
        let ports = sat_modules::ports(k);
        let dots = |p: &mut Painter<'_>, input: bool, x: f64| {
            for (n, pt) in ports.iter().filter(|q| q.input == input).take(6).enumerate() {
                let col = crate::patch::port_color(th, pt.kind);
                let dx = if input { n as f64 * 9.0 } else { -(n as f64) * 9.0 };
                p.circle(Point::new(x + dx, r.y1 - 12.0), 3.0, col);
            }
        };
        dots(p, true, r.x0 + 14.0);
        dots(p, false, r.x1 - 10.0);
    }
    if l.tiles.is_empty() {
        let t = TextStyle::sans(12.0, c.text_secondary);
        p.text(split + (l.panel.x1 - split) / 2.0, l.panel.y0 + 40.0, "nothing matches", &t, Align::Center);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_has_a_category_and_search_finds_across_them() {
        let all = [ZoneKind::Source, ZoneKind::Instrument, ZoneKind::Fx];
        let listed: usize = (0..CATEGORIES.len()).map(|c| offered(&all, c, "").len()).sum();
        let kinds: Vec<&str> = all.iter().flat_map(|z| sat_modules::catalogue(*z).iter().map(|(k, _)| *k)).collect();
        for k in &kinds {
            assert!(CATEGORIES.contains(&category(k)), "{k}");
        }
        let mut unique = kinds.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(listed, unique.len(), "each module once");
        assert!(offered(&all, 0, "rev").contains(&sat_modules::fx::REVERB));
        assert!(offered(&all, 0, "lfo").contains(&sat_modules::instrument::LFO));
        let l = PickerLayout::new(Rect::new(900.0, 0.0, 1000.0, 30.0), Rect::new(0.0, 0.0, 1000.0, 800.0), &all, 4, "");
        assert_eq!(l.tile_at(l.tiles[0].1.center()), Some(sat_modules::instrument::VCO));
        assert_eq!(l.cat_at(l.cats[5].1.center()), Some(5));
        assert!(l.panel.x1 <= 1000.0 && l.panel.x0 >= 0.0);
    }
}
