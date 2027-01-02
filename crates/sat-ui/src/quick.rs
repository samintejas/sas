//! The quick-tweak panel: the selected track's cards side by side, edge to
//! edge, for playing with a sound without its patch. The macros of all its
//! zones share one card; next to it stand the modules that only show
//! something (scope, spectrum, level history, notes), so no card's place
//! ever changes the sound.

use sat_doc::*;
use sat_modules::fx;
use sat_modules::signals::Look;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::compare::Names;
use crate::controls;
use crate::icons::{self, Icon};
use crate::paint::{Align, Fonts, Painter, TextStyle};
use crate::patch::LiveMods;
use crate::patch::{color_zone, kind_color};
use crate::signals;

/// A card: a module, or the macros.
pub type CardId = Option<ModuleId>;

/// Height of a card's title.
pub const TITLE_H: f64 = 28.0;
/// Width of a folded card.
pub const FOLDED_W: f64 = 30.0;
/// Width of a macro's cell.
pub const CELL_W: f64 = 54.0;
/// The least a row of macros takes.
pub const CELL_H: f64 = 80.0;
/// The narrowest and the widest a picture gets.
pub const PICTURE_W: (f64, f64) = (300.0, 460.0);
/// Width of a notes card.
pub const NOTES_W: f64 = 300.0;
/// A card dragged narrower than this folds.
pub const FOLD_BELOW: f64 = 80.0;
/// The narrowest an open card gets.
pub const MIN_W: f64 = 140.0;
/// The widest a card is dragged.
pub const MAX_W: f64 = 1600.0;
/// How near a card's right edge takes hold of it.
const EDGE: f64 = 4.0;
/// Height of the strip along the bottom that scrolls.
const BAR_H: f64 = 8.0;
/// Width of the + after the last card.
pub const ADD_W: f64 = 40.0;
/// Knob diameter.
pub const KNOB: f64 = 34.0;
/// Width of a macro's cell in the large view, with what it moves beside it.
const WIDE_W: f64 = 260.0;
/// Height of a line in it.
const BIND_H: f64 = 30.0;
/// Height of a line of notes.
const LINE_H: f64 = 19.0;

/// What the panel remembers while it is open.
#[derive(Debug, Clone, Default)]
pub struct QuickView {
    /// How far it is scrolled sideways.
    pub scroll: f64,
    /// The card shown large, alone in the panel.
    pub large: Option<(TrackId, CardId)>,
    /// A card dragged by its title, and where it would go.
    pub drag: Option<(CardId, f64)>,
    /// The notes being typed.
    pub typing: Option<Typing>,
}

/// Notes being typed on a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typing {
    /// The module.
    pub module: ModuleId,
    /// The text so far.
    pub text: String,
    /// Where the caret is, in bytes.
    pub at: usize,
}

impl Typing {
    /// Types `s` at the caret.
    pub fn insert(&mut self, s: &str) {
        self.text.insert_str(self.at, s);
        self.at += s.len();
    }

    /// Takes away the character before the caret, or after it.
    pub fn delete(&mut self, before: bool) {
        let was = self.at;
        if before {
            self.step(false);
        }
        if self.at < self.text.len() && (!before || self.at < was) {
            self.text.remove(self.at);
        }
    }

    /// Moves the caret one character.
    pub fn step(&mut self, on: bool) {
        self.at = if on {
            self.text[self.at..].chars().next().map_or(self.at, |c| self.at + c.len_utf8())
        } else {
            self.text[..self.at].chars().next_back().map_or(self.at, |c| self.at - c.len_utf8())
        };
    }
}

/// A macro of one of the track's zones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacroRef {
    /// Its zone.
    pub zone: ZoneId,
    /// Which of the zone's it is.
    pub index: u8,
}

/// The range a macro moves one knob over: a line of the large view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeBar {
    /// The macro.
    pub mac: MacroRef,
    /// Which of its knobs.
    pub bind: usize,
    /// The bar: its ends are the range's.
    pub bar: Rect,
}

/// One card laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// What it shows.
    pub id: CardId,
    /// All of it.
    pub rect: Rect,
    /// Its title.
    pub title: Rect,
    /// Folds it to a strip.
    pub fold: Option<Rect>,
    /// Opens the large view, or closes it.
    pub large: Option<Rect>,
    /// Turns the module off and on.
    pub power: Option<Rect>,
    /// Takes a pinned scope off the panel.
    pub unpin: Option<Rect>,
    /// Shows another track in its picture.
    pub more: Option<Rect>,
    /// Shows the curve of the eq that shapes a spectrum's sound.
    pub eq: Option<Rect>,
    /// That eq and the place of its curve, while it shows.
    pub curve: Option<(ModuleId, Rect)>,
    /// The signals in its picture, when there are several.
    pub names: Option<Names>,
    /// How a pinned scope shows its signal.
    pub look: Option<signals::Bar>,
    /// Under the title (empty while folded).
    pub body: Rect,
    /// The macros' knobs.
    pub knobs: Vec<(MacroRef, Rect)>,
    /// The macros' + in their title: maps the next knob touched.
    pub learn: Option<Rect>,
    /// What the macros move (large view).
    pub ranges: Vec<RangeBar>,
    /// It is text to write on.
    pub writes: bool,
}

/// What is under a point of the panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum QuickHit {
    /// A card's title: drag to move it. A folded card is all title: a
    /// click opens it.
    Title(CardId),
    /// The arrow that folds a card.
    Fold(CardId),
    /// A card's right edge: drag to size it, double-click for its own size.
    Edge(CardId),
    /// The handle that scrolls the cards.
    Bar,
    /// The large view's arrow.
    Large(CardId),
    /// A setting of a pinned scope.
    Look(ModuleId, signals::Part),
    /// Shows another track in a module's picture.
    More(ModuleId),
    /// Shows or hides the eq's curve in a module's picture, or adds an eq.
    Eq(ModuleId),
    /// The curve of an eq over a spectrum, there.
    Curve(ModuleId, Rect),
    /// The name of one of the signals there: a click brings it to the front.
    Input(ModuleId, usize),
    /// Shows them at their faders, or as they come in.
    Faders(ModuleId),
    /// The pin that takes a pinned scope off.
    Unpin(ModuleId),
    /// A module's power switch.
    Power(ModuleId),
    /// A macro's knob.
    Knob(MacroRef),
    /// The macros' +.
    Learn,
    /// An end of a macro's range over one knob (`hi`: its upper end).
    Range(MacroRef, usize, bool),
    /// Notes to type on.
    Notes(ModuleId),
    /// The + after the last card.
    Add,
    /// Elsewhere on a card.
    Card(CardId),
    /// Nothing.
    Nothing,
}

/// The panel laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct QuickLayout {
    /// The track shown.
    pub track: Option<TrackId>,
    /// The panel.
    pub body: Rect,
    /// Its cards, left to right.
    pub cards: Vec<Card>,
    /// Adds a card: after the last one, or at the right end when they
    /// don't all fit.
    pub add: Rect,
    /// The handle that scrolls, when they don't all fit.
    pub bar: Option<Rect>,
    /// How far it can scroll.
    pub max_scroll: f64,
}

/// The cards of `track` in order: as it was left, new ones after.
pub fn order(doc: &Document, track: TrackId) -> Vec<CardId> {
    let Some(tr) = doc.tracks.get(&track) else { return Vec::new() };
    let mut mods: Vec<&Module> =
        tr.fx_zones.iter().flat_map(|z| doc.modules_on(*z)).filter(|m| fx::for_panel(&m.kind)).collect();
    // as they stand in the patch
    mods.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
    let all: Vec<CardId> = std::iter::once(None).chain(mods.iter().map(|m| Some(m.id))).collect();
    let mut out: Vec<CardId> = tr.panel.iter().copied().filter(|c| all.contains(c)).collect();
    // the macros come first until they are moved
    if !out.contains(&None) {
        out.insert(0, None);
    }
    out.extend(all.into_iter().filter(|c| !tr.panel.contains(c) && c.is_some()));
    out
}

/// The macros `track` has mapped: source, instrument, then fx.
pub fn macros(doc: &Document, track: TrackId) -> Vec<MacroRef> {
    let Some(t) = doc.tracks.get(&track) else { return Vec::new() };
    t.source_zone
        .into_iter()
        .chain(t.instrument_zone)
        .chain(t.fx_zones.iter().copied())
        .filter_map(|z| doc.zones.get(&z))
        .flat_map(|z| z.slots.keys().map(|i| MacroRef { zone: z.id, index: *i }))
        .collect()
}

/// Rows of macros a card `h` high has room for.
fn rows_in(h: f64) -> usize {
    ((h / CELL_H) as usize).max(1)
}

/// The width that suits a card.
fn width(doc: &Document, id: CardId, h: f64, macros: usize) -> f64 {
    match id.and_then(|m| doc.modules.get(&m)) {
        // two rows of macros, more when there is room and use for them
        None => macros.div_ceil(macros.div_ceil(4).max(2).min(rows_in(h))).max(4) as f64 * CELL_W + 1.0,
        Some(m) if m.kind == fx::NOTES => NOTES_W,
        Some(_) => PICTURE_W.0,
    }
}

/// The narrowest a card gets: every macro stays in sight.
fn least(id: CardId, h: f64, macros: usize) -> f64 {
    match id {
        None => (macros.div_ceil(rows_in(h)) as f64 * CELL_W + 1.0).max(MIN_W),
        Some(_) => MIN_W,
    }
}

impl QuickLayout {
    /// Lays out `track`'s cards in the panel `r`.
    pub fn new(doc: &Document, track: Option<TrackId>, view: &QuickView, r: Rect) -> QuickLayout {
        let track = track.filter(|t| doc.tracks.contains_key(t));
        let Some(t) = track else {
            return QuickLayout { track, body: r, cards: Vec::new(), add: Rect::ZERO, bar: None, max_scroll: 0.0 };
        };
        let ids = order(doc, t);
        let mapped = macros(doc, t);
        let body_h = r.height() - TITLE_H;
        if let Some((_, id)) = view.large.filter(|(x, id)| *x == t && ids.contains(id)) {
            let card = card(doc, id, &mapped, r, false, true);
            return QuickLayout { track, body: r, cards: vec![card], add: Rect::ZERO, bar: None, max_scroll: 0.0 };
        }
        let size = |id: &CardId| doc.tracks[&t].panel_sizes.get(id).copied().unwrap_or_default();
        let folded = |id: &CardId| size(id).folded;
        let mut widths: Vec<f64> = ids
            .iter()
            .map(|id| match size(id) {
                s if s.folded => FOLDED_W,
                CardSize { width: Some(w), .. } => (w as f64).max(least(*id, body_h, mapped.len())),
                _ => width(doc, *id, body_h, mapped.len()),
            })
            .collect();
        // pictures nobody sized take up the room that is left
        let picture = |id: &CardId| {
            !folded(id)
                && size(id).width.is_none()
                && id
                    .and_then(|m| doc.modules.get(&m))
                    .is_some_and(|m| fx::shows_audio(&m.kind) || m.kind == fx::SIGNAL)
        };
        let n = ids.iter().filter(|id| picture(id)).count();
        let spare = r.width() - ADD_W - widths.iter().sum::<f64>();
        if n > 0 && spare > 0.0 {
            let more = (spare / n as f64).min(PICTURE_W.1 - PICTURE_W.0).floor();
            for (w, id) in widths.iter_mut().zip(&ids) {
                if picture(id) {
                    *w += more;
                }
            }
        }
        let (total, room) = (widths.iter().sum::<f64>(), (r.width() - ADD_W).max(1.0));
        let max_scroll = (total - room).max(0.0);
        let scroll = view.scroll.clamp(0.0, max_scroll);
        let bar = (max_scroll > 0.0).then(|| {
            let w = (room * room / total).max(40.0).min(room);
            let x = r.x0 + (room - w) * scroll / max_scroll;
            Rect::new(x, r.y1 - BAR_H, x + w, r.y1)
        });
        let mut x = r.x0 - scroll;
        let cards = ids
            .iter()
            .zip(&widths)
            .map(|(id, w)| {
                let rect = Rect::new(x, r.y0, x + w, r.y1);
                x += w;
                card(doc, *id, &mapped, rect, folded(id), false)
            })
            .collect();
        let x = x.min(r.x0 + room);
        QuickLayout { track, body: r, cards, add: Rect::new(x, r.y0, x + ADD_W, r.y1), bar, max_scroll }
    }

    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> QuickHit {
        if !self.body.contains(pt) {
            return QuickHit::Nothing;
        }
        if self.add.contains(pt) {
            return QuickHit::Add;
        }
        if self.bar.is_some_and(|b| b.contains(pt)) {
            return QuickHit::Bar;
        }
        // one card shown large has no edge to drag
        if self.add.width() > 0.0
            && let Some(c) = self.cards.iter().find(|c| (c.rect.x1 - pt.x).abs() <= EDGE)
        {
            return QuickHit::Edge(c.id);
        }
        let Some(c) = self.cards.iter().find(|c| c.rect.contains(pt)) else { return QuickHit::Nothing };
        if c.large.is_some_and(|r| r.contains(pt)) {
            return QuickHit::Large(c.id);
        }
        if c.fold.is_some_and(|r| r.contains(pt)) {
            return QuickHit::Fold(c.id);
        }
        if c.learn.is_some_and(|r| r.contains(pt)) {
            return QuickHit::Learn;
        }
        if let Some(m) = c.id {
            if c.more.is_some_and(|r| r.contains(pt)) {
                return QuickHit::More(m);
            }
            if c.eq.is_some_and(|r| r.contains(pt)) {
                return QuickHit::Eq(m);
            }
            if let Some((eq, r)) = c.curve.filter(|(_, r)| r.contains(pt)) {
                return QuickHit::Curve(eq, r);
            }
            if let Some(slot) = c.names.as_ref().and_then(|n| n.hit(pt)) {
                return QuickHit::Input(m, slot);
            }
            if c.names.as_ref().and_then(|n| n.faders).is_some_and(|r| r.contains(pt)) {
                return QuickHit::Faders(m);
            }
        }
        if let (Some(r), Some(m)) = (c.unpin, c.id)
            && r.contains(pt)
        {
            return QuickHit::Unpin(m);
        }
        if let (Some(r), Some(m)) = (c.power, c.id)
            && r.contains(pt)
        {
            return QuickHit::Power(m);
        }
        if let (Some(b), Some(m)) = (&c.look, c.id)
            && let Some(part) = b.hit(pt)
        {
            return QuickHit::Look(m, part);
        }
        if c.title.contains(pt) {
            return QuickHit::Title(c.id);
        }
        if let Some((m, _)) = c.knobs.iter().find(|(_, r)| r.contains(pt)) {
            return QuickHit::Knob(*m);
        }
        if let Some(b) = c.ranges.iter().find(|b| b.bar.inflate(6.0, 7.0).contains(pt)) {
            return QuickHit::Range(b.mac, b.bind, pt.x > b.bar.center().x);
        }
        match c.id {
            Some(m) if c.writes => QuickHit::Notes(m),
            _ => QuickHit::Card(c.id),
        }
    }

    /// Where a card let go at `x` goes among the others, and where its
    /// marker stands.
    pub fn drop_at(&self, x: f64) -> (usize, f64) {
        let i = self.cards.iter().filter(|c| c.rect.center().x < x).count();
        let at = self.cards.get(i).map_or(self.add.x0, |c| c.rect.x0);
        (i, at)
    }

    /// The order once `id` is let go at `x`, if that changes anything.
    pub fn moved(&self, id: CardId, x: f64) -> Option<Vec<CardId>> {
        let was: Vec<CardId> = self.cards.iter().map(|c| c.id).collect();
        let from = was.iter().position(|c| *c == id)?;
        let to = self.drop_at(x).0;
        let mut now = was.clone();
        now.remove(from);
        now.insert(if to > from { to - 1 } else { to }, id);
        (now != was).then_some(now)
    }
}

fn card(doc: &Document, id: CardId, mapped: &[MacroRef], rect: Rect, folded: bool, large: bool) -> Card {
    let module = id.and_then(|m| doc.modules.get(&m));
    let mut out = Card {
        id,
        rect,
        title: if folded { rect } else { Rect::new(rect.x0, rect.y0, rect.x1, rect.y0 + TITLE_H) },
        fold: None,
        large: None,
        power: None,
        unpin: None,
        more: None,
        eq: None,
        curve: None,
        names: None,
        look: None,
        body: Rect::ZERO,
        knobs: Vec::new(),
        learn: None,
        ranges: Vec::new(),
        writes: false,
    };
    if folded {
        return out;
    }
    let cy = out.title.center().y + 1.0;
    let mut x = rect.x1 - 8.0;
    if module.is_some_and(|m| fx::bypassable(&m.kind)) {
        out.power = Some(Rect::new(x - 18.0, cy - 9.0, x, cy + 9.0));
        x -= 20.0;
    }
    if module.is_some_and(|m| m.kind == fx::SIGNAL) {
        out.unpin = Some(Rect::new(x - 18.0, cy - 9.0, x, cy + 9.0));
        x -= 20.0;
    }
    let mut button = || {
        x -= 20.0;
        Rect::new(x + 2.0, cy - 9.0, x + 20.0, cy + 9.0)
    };
    out.large = Some(button());
    out.fold = (!large).then(&mut button);
    out.learn = module.is_none().then(&mut button);
    out.more = module.filter(|m| fx::compares(&m.kind)).map(|_| button());
    out.eq = module.filter(|m| m.kind == fx::SPECTRUM).map(|_| {
        x -= 26.0;
        Rect::new(x + 2.0, cy - 9.0, x + 26.0, cy + 9.0)
    });
    if let Some((m, port)) = module.and_then(|m| Some((m, m.watch.as_ref()?))) {
        // its settings, as far as they leave the name some room
        let at = Rect::new(rect.x0 + 90.0, cy - 9.0, x, cy + 9.0);
        out.look = signals::Bar::new(&[crate::patch::port_kind(doc, port.module, &port.port)], Look::of(m), at);
    }
    out.body = Rect::new(rect.x0, rect.y0 + TITLE_H, rect.x1 - 1.0, rect.y1);
    let b = out.body;
    if let Some(m) = module {
        out.writes = m.kind == fx::NOTES;
        out.names = Names::new(doc, m, b);
        let eq = Some(m).filter(|m| sat_modules::compare::shows_eq(m));
        let eq = eq.and_then(|m| sat_modules::compare::eq(doc, m.id));
        out.curve = eq.map(|e| (e, out.names.as_ref().map_or(b, |n| n.picture)));
        return out;
    }
    if large {
        // each macro with the knobs it moves, in columns
        let cols = ((b.width() / WIDE_W) as usize).max(1);
        let mut feet = vec![b.y0 + 8.0; cols];
        for m in mapped {
            let col = (0..cols).min_by(|a, b| feet[*a].total_cmp(&feet[*b])).unwrap_or(0);
            let (x, y) = (b.x0 + 8.0 + col as f64 * WIDE_W, feet[col]);
            out.knobs.push((*m, Rect::new(x, y, x + CELL_W, y + CELL_H)));
            let binds = doc.zones.get(&m.zone).and_then(|z| z.slots.get(&m.index)).map_or(0, |s| s.binds.len());
            for i in 0..binds {
                let y = y + 26.0 + i as f64 * BIND_H;
                let bar = Rect::new(x + CELL_W + 10.0, y, x + WIDE_W - 24.0, y + 4.0);
                out.ranges.push(RangeBar { mac: *m, bind: i, bar });
            }
            feet[col] = y + CELL_H.max(20.0 + binds as f64 * BIND_H) + 10.0;
        }
        return out;
    }
    let n = mapped.len().max(1);
    let cols = (((b.width() + 0.5) / CELL_W) as usize).max(n.div_ceil(rows_in(b.height()))).max(1);
    let rows = n.div_ceil(cols);
    // the rows spread over the height, but stay together in a tall panel
    let ch = (b.height() / rows as f64).min(130.0);
    let y0 = b.y0 + (b.height() - ch * rows as f64) / 2.0;
    let cell = |i: usize| {
        let (c, r) = ((i % cols) as f64, (i / cols) as f64);
        let y = y0 + r * ch + (ch - CELL_H) / 2.0;
        let w = b.width() / cols as f64;
        Rect::new(b.x0 + c * w, y, b.x0 + (c + 1.0) * w, y + CELL_H)
    };
    out.knobs = mapped.iter().enumerate().map(|(i, m)| (*m, cell(i))).collect();
    out
}

/// A macro's knob centre in its cell.
pub fn knob_center(cell: Rect) -> Point {
    Point::new(cell.center().x, cell.y0 + 40.0)
}

/// Draws the panel in `r` and returns its layout.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    track: Option<TrackId>,
    view: &QuickView,
    learn: bool,
    live: &LiveMods,
    clip: Option<ClipId>,
    band: Option<(ModuleId, usize)>,
    pointer: Point,
    r: Rect,
) -> QuickLayout {
    let c = &th.c;
    p.rect(r, c.bg_base);
    let l = QuickLayout::new(doc, track, view, r);
    let Some(t) = l.track.and_then(|t| doc.tracks.get(&t)) else {
        let st = TextStyle::sans(12.0, c.text_secondary);
        p.text(r.center().x, r.center().y, "select a track to see its macros", &st, Align::Center);
        return l;
    };
    let large = view.large.is_some_and(|(x, id)| x == t.id && l.cards.iter().any(|c| c.id == id));
    let shown = if l.bar.is_some() { Rect::new(r.x0, r.y0, l.add.x0, r.y1) } else { r };
    p.clip(shown, |p| {
        for card in &l.cards {
            if card.rect.x1 < r.x0 || card.rect.x0 > r.x1 {
                continue;
            }
            draw_card(p, th, doc, t, view, learn, live, clip, band, large, card);
        }
        if let Some((id, x)) = view.drag
            && l.moved(id, x).is_some()
        {
            let at = l.drop_at(x).1;
            p.rect(Rect::new(at - 1.0, r.y0, at + 1.0, r.y1), c.accent_primary);
        }
    });
    if l.add.width() > 0.0 {
        let ink = if l.add.contains(pointer) { c.text_max } else { c.text_secondary };
        icons::draw(p, Icon::Plus, Rect::from_center_size(l.add.center(), (14.0, 14.0)), ink);
    }
    if let Some(b) = l.bar {
        p.vline(l.add.x0, r.y0, r.y1, c.border_default);
        let ink = if b.contains(pointer) { c.text_secondary } else { c.border_strong };
        p.rect(Rect::new(b.x0, b.y1 - 4.0, b.x1, b.y1), ink);
    }
    l
}

#[allow(clippy::too_many_arguments)]
fn draw_card(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    t: &Track,
    view: &QuickView,
    learn: bool,
    live: &LiveMods,
    clip: Option<ClipId>,
    band: Option<(ModuleId, usize)>,
    large: bool,
    card: &Card,
) {
    let c = &th.c;
    let r = card.rect;
    let module = card.id.and_then(|m| doc.modules.get(&m));
    let pinned = module.and_then(|m| m.watch.as_ref());
    let title = pinned.map(|p| crate::patch::source_name(doc, p));
    let (name, col) = match (module, pinned) {
        // a pinned scope is named and coloured by what it shows
        (_, Some(p)) => {
            let of = |m: &sat_doc::Module| Some(color_zone(&m.kind, doc.zones.get(&m.zone)?.kind));
            let kind = doc.modules.get(&p.module).and_then(of).unwrap_or(ZoneKind::Fx);
            (title.as_deref().unwrap_or_default(), kind_color(kind))
        }
        (Some(m), _) => (m.name.as_str(), kind_color(ZoneKind::Fx)),
        (None, _) => ("macros", th.track(t.color.0)),
    };
    let off = module.is_some_and(fx::bypassed);
    // the colour along the top, a tint behind the title, a hairline after
    p.rect(card.title, col.mix(c.bg_surface, 0.1));
    p.rect(Rect::new(r.x0, r.y0, r.x1 - 1.0, r.y0 + 2.0), if off { c.border_strong } else { col });
    p.vline(r.x1 - 1.0, r.y0, r.y1, c.border_default);
    let square = |p: &mut Painter<'_>, y: f64| {
        p.rect(Rect::new(r.x0 + 10.0, y - 4.0, r.x0 + 18.0, y + 4.0), if off { c.border_strong } else { col })
    };
    if card.body.height() <= 0.0 {
        // folded: the name runs down the strip
        square(p, r.y0 + TITLE_H / 2.0 + 1.0);
        let st = TextStyle::sans(11.0, c.text_strong);
        for (i, ch) in name.chars().enumerate() {
            let y = r.y0 + TITLE_H + 8.0 + i as f64 * 12.0;
            if y < r.y1 - 6.0 {
                p.text(r.x0 + 14.0, y, ch.encode_utf8(&mut [0; 4]), &st, Align::Center);
            }
        }
        return;
    }
    let cy = card.title.center().y + 1.0;
    square(p, cy);
    p.hline(r.x0, r.x1 - 1.0, card.title.y1 - 1.0, c.border_subtle);
    let end = [card.power, card.unpin, card.large, card.fold, card.learn, card.more]
        .into_iter()
        .flatten()
        .map(|a| a.x0)
        .chain(card.look.iter().flat_map(|b| b.parts.iter().map(|(_, r)| r.x0)))
        .fold(r.x1, f64::min);
    let x = r.x0 + 26.0;
    if learn && card.id.is_none() {
        let st = TextStyle::sans(12.0, c.accent_primary);
        p.text_fit(x, cy, "click a knob to map", &st, end - 4.0 - x);
    } else {
        let title = TextStyle::sans(12.0, if off { c.text_secondary } else { c.text_strong });
        let w = (p.fonts.measure(name, &title) as f64).min(end - 4.0 - x);
        p.text_fit(x, cy, name, &title, end - 4.0 - x);
        if card.id.is_none() {
            // whose panel this is: the track's, whichever clip is picked
            let x = x + w + 8.0;
            p.text_fit(x, cy, &t.name, &TextStyle::sans(12.0, c.text_secondary), end - 4.0 - x);
        }
        if let Some(port) = pinned {
            let x = x + w + 8.0;
            let st = TextStyle::mono(11.0, c.text_secondary);
            p.text_fit(x, cy, &signals::reading(doc, port, live), &st, end - 4.0 - x);
        }
    }
    let shrink = if large { Icon::ChevronDown } else { Icon::ChevronUp };
    let map = if learn { c.accent_primary } else { c.text_strong };
    for (a, icon, ink) in [
        (card.large, shrink, c.text_secondary),
        (card.fold, Icon::ChevronLeft, c.text_secondary),
        (card.learn, Icon::Plus, map),
        (card.more, Icon::Plus, c.text_secondary),
        (card.unpin, Icon::Pin, c.accent_primary),
    ] {
        if let Some(a) = a {
            icons::draw(p, icon, Rect::from_center_size(a.center(), (10.0, 10.0)), ink);
        }
    }
    if let Some(a) = card.eq {
        let ink = if card.curve.is_some() { c.accent_primary } else { c.text_secondary };
        p.text(a.center().x, a.center().y, "EQ", &TextStyle::mono(10.5, ink), Align::Center);
    }
    let look = module.map(Look::of).unwrap_or_default();
    if let (Some(bar), Some(port)) = (&card.look, pinned) {
        bar.draw(p, th, look, live.is_frozen(port), Point::new(-1.0, -1.0));
    }
    if let Some(a) = card.power {
        if off {
            p.circle_stroke(a.center(), 3.5, 1.2, c.text_secondary);
        } else {
            p.circle(a.center(), 3.5, c.text_strong);
        }
    }
    p.clip(card.body, |p| match module {
        Some(m) if m.kind == fx::NOTES => {
            let typing = view.typing.as_ref().filter(|x| x.module == m.id);
            draw_notes(p, th, m, typing, card.body);
        }
        Some(Module { watch: Some(port), .. }) => signals::draw(p, th, doc, port, look, clip, live, card.body),
        Some(m) => {
            crate::compare::draw(p, th, doc, m, live, off, card.body);
            if let Some((eq, r)) = card.curve.and_then(|(e, r)| Some((doc.modules.get(&e)?, r))) {
                p.clip(r, |p| {
                    p.hline(r.x0, r.x1, crate::eq::db_y(r, 0.0).round(), th.tint(40));
                    crate::eq::curve(p, th, doc, eq, live, band, r);
                });
            }
        }
        None => draw_macros(p, th, doc, learn, card),
    });
}

/// The colour of a macro: its zone's.
fn macro_color(doc: &Document, m: MacroRef) -> Rgba {
    kind_color(doc.zones.get(&m.zone).map_or(ZoneKind::Instrument, |z| z.kind))
}

fn draw_macros(p: &mut Painter<'_>, th: &Theme, doc: &Document, learn: bool, card: &Card) {
    let c = &th.c;
    p.rect(card.body, c.bg_surface);
    for (m, cell) in &card.knobs {
        let (Some(z), Some((name, value))) =
            (doc.zones.get(&m.zone), sat_modules::macros::readout(doc, m.zone, m.index))
        else {
            continue;
        };
        let at = knob_center(*cell);
        p.text_mid(at.x, cell.y0 + 12.0, &name, &TextStyle::mono(10.5, c.text_secondary), cell.width() - 4.0);
        controls::knob(p, th, at, KNOB, z.macros[m.index as usize] as f64, macro_color(doc, *m));
        p.text(at.x, cell.y0 + 69.0, &value, &TextStyle::mono(10.5, c.text_strong), Align::Center);
        if learn {
            // a click on it now takes the mapping away
            icons::draw(
                p,
                Icon::Close,
                Rect::new(at.x + 11.0, at.y - 21.0, at.x + 20.0, at.y - 12.0),
                c.text_secondary,
            );
        }
    }
    for b in &card.ranges {
        let Some(bind) =
            doc.zones.get(&b.mac.zone).and_then(|z| z.slots.get(&b.mac.index)).and_then(|s| s.binds.get(b.bind))
        else {
            continue;
        };
        let Some(m) = doc.modules.get(&bind.module) else { continue };
        let Some(spec) = sat_modules::spec(&m.kind, &bind.param) else { continue };
        let st = TextStyle::mono(10.0, c.text_secondary);
        let range = format!("{} to {}", spec.show(spec.at(bind.lo as f64)), spec.show(spec.at(bind.hi as f64)));
        let w = p.text(b.bar.x1, b.bar.y0 - 9.0, &range, &TextStyle::mono(10.0, c.text_strong), Align::Right);
        let name = format!("{} {}", m.name, sat_modules::param_label(m, &bind.param));
        p.text_fit(b.bar.x0, b.bar.y0 - 9.0, &name, &st, b.bar.width() - w - 8.0);
        p.rect(b.bar, th.tint(26));
        let x = |v: f32| b.bar.x0 + b.bar.width() * v.clamp(0.0, 1.0) as f64;
        let (lo, hi) = (x(bind.lo), x(bind.hi));
        p.rect(Rect::new(lo.min(hi), b.bar.y0, lo.max(hi), b.bar.y1), macro_color(doc, b.mac));
        for x in [lo, hi] {
            p.rect(Rect::new(x - 1.5, b.bar.y0 - 3.0, x + 1.5, b.bar.y1 + 3.0), c.text_strong);
        }
    }
    if card.knobs.is_empty() {
        let (at, st) = (card.body.center(), TextStyle::sans(12.0, c.text_secondary));
        p.text(at.x, at.y, "+ maps a knob here", &st, Align::Center);
    }
}

/// How wide `text` runs, spaces at its end included.
fn run_w(fonts: &mut Fonts, text: &str, st: &TextStyle) -> f64 {
    let end = fonts.measure("|", st);
    (fonts.measure(&format!("{text}|"), st) - end) as f64
}

/// The style notes are written in.
fn note_style(th: &Theme) -> TextStyle {
    TextStyle::sans(13.0, th.c.text_strong)
}

/// Breaks `text` into lines at most `w` wide, at spaces where it can: the
/// bytes each line holds, without its line break.
fn wrap(fonts: &mut Fonts, text: &str, st: &TextStyle, w: f64) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for para in text.split_inclusive('\n') {
        let end = start + para.trim_end_matches('\n').len();
        let mut from = start;
        while from < end {
            let mut to = end;
            while to > from && fonts.measure(&text[from..to], st) as f64 > w {
                let cut = &text[from..to];
                // back to the last space, else by one character
                to = match cut.trim_end().rfind(' ') {
                    Some(i) if i > 0 => from + i + 1,
                    _ => from + cut.char_indices().next_back().map_or(0, |(i, _)| i),
                };
            }
            if to == from {
                to = from + text[from..].chars().next().map_or(1, char::len_utf8);
            }
            out.push(from..to);
            from = to;
        }
        if start == end {
            out.push(start..end);
        }
        start += para.len();
    }
    if text.is_empty() || text.ends_with('\n') {
        out.push(text.len()..text.len());
    }
    out
}

/// Where the text of a notes card starts, and how wide its lines get.
fn text_area(body: Rect) -> Rect {
    Rect::new(body.x0 + 12.0, body.y0 + 8.0, body.x1 - 12.0, body.y1 - 6.0)
}

/// The first line showing in `r` with the caret on `line`, which stays in
/// sight.
fn first_line(line: usize, r: Rect) -> usize {
    (line + 1).saturating_sub(((r.height() / LINE_H) as usize).max(1))
}

/// The byte of `text` nearest `pt` in the notes card `body`, shown with the
/// caret at `was` (not typing yet: the top).
pub fn caret_at(fonts: &mut Fonts, th: &Theme, text: &str, was: Option<usize>, body: Rect, pt: Point) -> usize {
    let (r, st) = (text_area(body), note_style(th));
    let lines = wrap(fonts, text, &st, r.width());
    let first = was.map_or(0, |at| first_line(caret(fonts, &lines, text, at, &st).0, r));
    let i = (((pt.y - r.y0) / LINE_H).max(0.0) as usize + first).min(lines.len() - 1);
    let line = lines[i].clone();
    let stops = text[line.clone()].char_indices().map(|(i, _)| line.start + i).chain([line.end]);
    let far = |at: usize, fonts: &mut Fonts| (r.x0 + run_w(fonts, &text[line.start..at], &st) - pt.x).abs();
    stops.map(|at| (far(at, fonts), at)).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(line.end, |x| x.1)
}

/// The caret one line up or down in the notes card `body`.
pub fn caret_line(fonts: &mut Fonts, th: &Theme, text: &str, at: usize, body: Rect, down: bool) -> usize {
    let (r, st) = (text_area(body), note_style(th));
    let lines = wrap(fonts, text, &st, r.width());
    let (line, x) = caret(fonts, &lines, text, at, &st);
    if line == 0 && !down {
        return 0;
    }
    let y = r.y0 + (line as f64 + if down { 1.5 } else { -0.5 }) * LINE_H;
    caret_at(fonts, th, text, None, body, Point::new(r.x0 + x, y))
}

/// The line the caret is on, and how far along.
fn caret(fonts: &mut Fonts, lines: &[std::ops::Range<usize>], text: &str, at: usize, st: &TextStyle) -> (usize, f64) {
    let i = lines.iter().rposition(|l| l.start <= at).unwrap_or(0);
    let l = lines[i].start..at.min(lines[i].end).max(lines[i].start);
    (i, run_w(fonts, &text[l], st))
}

/// Writes a notes module's text in `body`, with the caret while typing.
pub fn draw_notes(p: &mut Painter<'_>, th: &Theme, m: &Module, typing: Option<&Typing>, body: Rect) {
    let c = &th.c;
    p.rect(body, if typing.is_some() { c.bg_field } else { c.bg_surface });
    let (r, st) = (text_area(body), note_style(th));
    let text = typing.map_or(m.text.as_str(), |t| t.text.as_str());
    if text.is_empty() && typing.is_none() {
        p.text(r.x0, r.y0 + LINE_H / 2.0, "click to write", &TextStyle::sans(13.0, c.text_disabled), Align::Left);
        return;
    }
    let lines = wrap(p.fonts, text, &st, r.width());
    let caret = typing.map(|t| caret(p.fonts, &lines, text, t.at, &st));
    // keep the line being typed in sight
    let first = caret.map_or(0, |(i, _)| first_line(i, r));
    for (i, l) in lines.iter().enumerate().skip(first) {
        let y = r.y0 + ((i - first) as f64 + 0.5) * LINE_H;
        if y > body.y1 {
            break;
        }
        p.text(r.x0, y, &text[l.clone()], &st, Align::Left);
    }
    if let Some((i, x)) = caret {
        let y = r.y0 + (i - first) as f64 * LINE_H;
        p.rect(Rect::new(r.x0 + x, y + 2.0, r.x0 + x + 1.5, y + LINE_H - 2.0), c.accent_primary);
    }
}
