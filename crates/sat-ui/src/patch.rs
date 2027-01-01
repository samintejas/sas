//! The patch view: a track's whole patch on one canvas, its source,
//! instrument and fx modules from left to right, with the cables between
//! them. Nothing sits above the canvas: the track and clip float in its
//! bottom left corner (click them for another), tidy and the zoom in its
//! bottom right. It takes the place of the arrange view; the bottom panel
//! stays, and edits the note module that is selected.

use std::collections::HashMap;

use sat_doc::*;
use sat_modules::{PortKind, PortSpec};
use sat_theme::{Rgba, Theme};
use vello::kurbo::{BezPath, ParamCurveNearest, Point, Rect, Vec2};

use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};
use crate::signals::{self, Hover, Tile};

/// Width of a module card.
pub const CARD_W: f64 = 172.0;
/// Width of a drum rack's card (its pad rows hold four knobs).
pub const RACK_W: f64 = 336.0;
/// Height of a drum rack pad row.
pub const PAD_ROW_H: f64 = 22.0;
/// Height of a card's header.
pub const HEADER_H: f64 = 26.0;
/// Height of a port row.
pub const PORT_H: f64 = 22.0;
/// Height of a parameter row.
pub const PARAM_H: f64 = 20.0;
/// How close (px) a click must be to a port.
pub const PORT_GRAB: f64 = 9.0;
/// How close (px) the pointer must be to a cable to see its signal.
pub const CABLE_GRAB: f64 = 6.0;
/// Canvas margin before module position (0, 0).
pub const MARGIN: f64 = 24.0;
/// What the grid view shows besides the document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchView {
    /// Canvas pan, in px.
    pub scroll: Vec2,
    /// The selected module.
    pub selected: Option<ModuleId>,
    /// A cable being dragged: from (an output) to (the pointer), and what it carries.
    pub wire: Option<(Point, Point, PortKind)>,
    /// The knob under the pointer (or being dragged): its modulation shows.
    pub knob: Option<(ModuleId, &'static str)>,
    /// Modules whose mod list is open.
    pub open_mods: Vec<ModuleId>,
    /// Mapping mode: wiggling a knob sets how far this output moves it.
    pub mapping: Option<PortRef>,
    /// Canvas zoom (0 means 1, unzoomed).
    pub zoom: f64,
    /// Modules picked together (shift-click), to save as a preset.
    pub picked: Vec<ModuleId>,
    /// The name being typed for a new preset.
    pub naming: Option<String>,
    /// How many clips besides the one shown its note modules' knobs turn in.
    pub together: usize,
    /// How the scopes in the patch show their signals.
    pub look: sat_modules::signals::Look,
}

/// The canvas zoom range.
pub const ZOOM_MIN: f64 = 0.25;
/// The canvas zoom range.
pub const ZOOM_MAX: f64 = 1.5;
/// Below this zoom, cards shrink to their name and ports.
pub const COMPACT_BELOW: f64 = 0.6;

impl PatchView {
    /// The canvas zoom, in range.
    pub fn zoom(&self) -> f64 {
        if self.zoom <= 0.0 { 1.0 } else { self.zoom.clamp(ZOOM_MIN, ZOOM_MAX) }
    }
}

/// The modules of `zone` the patch shows (not the scopes pinned to the panel).
fn modules_on(doc: &Document, zone: ZoneId) -> impl Iterator<Item = &Module> {
    doc.modules_on(zone).filter(|m| m.kind != sat_modules::fx::SIGNAL)
}

/// The clip whose notes `track`'s patch shows: the selected one, or the
/// track's first when that is on another track or plays no notes.
pub fn shown_clip(doc: &Document, track: TrackId, selected: Option<ClipId>) -> Option<ClipId> {
    let here = |c: &ClipId| doc.clips.get(c).is_some_and(|c| c.track == track && sat_modules::own::plays_notes(c));
    selected.filter(here).or_else(|| doc.clips_on(track).map(|c| c.id).find(here))
}

/// Is `m` in the patch while it shows `clip`: the track's own modules
/// always are, a clip's only with that clip.
pub fn seen(m: &Module, clip: Option<ClipId>) -> bool {
    m.clip.is_none() || m.clip == clip
}

/// The clips that own modules of `zone`, or none when no clip does.
fn owners(doc: &Document, zone: ZoneId) -> Vec<Option<ClipId>> {
    let mut out: Vec<Option<ClipId>> = Vec::new();
    for m in modules_on(doc, zone).filter(|m| m.clip.is_some()) {
        if !out.contains(&m.clip) {
            out.push(m.clip);
        }
    }
    if out.is_empty() {
        out.push(None);
    }
    out
}

/// The zoom and scroll that fit what `track`'s patch shows with `clip`
/// into a canvas of `size`, at most 1.
pub fn fit(doc: &Document, track: TrackId, clip: Option<ClipId>, size: vello::kurbo::Size) -> (f64, Vec2) {
    let sp = spans_seen(doc, track, shown_clip(doc, track, clip));
    let (w, h) = extent(&sp);
    // the corner controls stay clear of the lowest card
    let height = size.height - CORNER_H;
    if w <= 0.0 || size.width <= 0.0 || height <= 0.0 {
        return (1.0, Vec2::ZERO);
    }
    let z = (size.width / w).min(height / h.max(1.0)).clamp(ZOOM_MIN, 1.0);
    (z, Vec2::ZERO)
}

/// Moves that set `track`'s modules out left to right as the signal runs:
/// a column per step of it, what only modulates under it and next to what
/// it moves, the uncabled ones at the end.
pub fn tidy(doc: &Document, track: TrackId) -> Vec<Op> {
    const GAP_X: f64 = 44.0;
    const GAP_Y: f64 = 28.0;
    let mut ops = Vec::new();
    for (_, zone) in grid_kinds(doc, track) {
        // back to zones laid out clear of each other
        if doc.zones[&zone].at.is_some() {
            ops.push(Op::PlaceZone { id: zone, at: None });
        }
        let back = sat_modules::feedback_cables(doc, zone);
        // from, to, and whether it only modulates
        let links: Vec<(ModuleId, ModuleId, bool)> = doc
            .cables_on(zone)
            .filter(|k| !back.contains(&k.id) && k.to.module != k.from.module)
            .filter_map(|k| {
                let from = doc.modules.get(&k.from.module)?;
                doc.modules.get(&k.to.module).filter(|m| m.zone == zone)?;
                let kind = sat_modules::ports(&from.kind).iter().find(|p| !p.input && p.key == k.from.port)?.kind;
                Some((from.id, k.to.module, kind == PortKind::Mod))
            })
            .collect();
        // every clip's own from the same corner, under what is the track's
        let mut top = 0.0f64;
        let clips = owners(doc, zone).into_iter().filter(|c| c.is_some());
        for clip in std::iter::once(None).chain(clips) {
            let mut low = top;
            let mut mods: Vec<&Module> = modules_on(doc, zone).filter(|m| m.clip == clip).collect();
            let modulates = |m: ModuleId| links.iter().filter(|l| l.0 == m).all(|l| l.2);
            // the longest way to each; loops are out, so this settles
            let mut col: HashMap<ModuleId, usize> = links.iter().flat_map(|l| [(l.0, 0), (l.1, 0)]).collect();
            for _ in 0..mods.len() {
                for (a, b, _) in &links {
                    let at = col[a] + 1;
                    col.entry(*b).and_modify(|c| *c = (*c).max(at));
                }
            }
            // a modulator moves up to just before the first thing it moves
            for _ in 0..mods.len() {
                for m in mods.iter().filter(|m| modulates(m.id)) {
                    if let Some(to) = links.iter().filter(|l| l.0 == m.id).map(|l| col[&l.1]).min() {
                        col.insert(m.id, to.saturating_sub(1));
                    }
                }
            }
            let last = col.values().max().map_or(0, |c| c + 1);
            // in a column: the signal first, then as they stood
            mods.sort_by(|a, b| {
                let key = |m: &Module| (col.get(&m.id).copied().unwrap_or(last), modulates(m.id));
                key(a).cmp(&key(b)).then(a.pos.1.total_cmp(&b.pos.1)).then(a.pos.0.total_cmp(&b.pos.0))
            });
            let (mut x, mut y, mut w, mut at) = (0.0, top, 0.0f64, None);
            for m in mods {
                let c = col.get(&m.id).copied().unwrap_or(last);
                if at.is_some_and(|a| a != c) {
                    x += w + GAP_X;
                    (y, w) = (top, 0.0);
                }
                at = Some(c);
                let pos = (x as f32, y as f32);
                if pos != m.pos {
                    ops.push(Op::MoveModule { id: m.id, pos });
                }
                y += card_h(doc, m) + GAP_Y;
                low = low.max(y);
                w = w.max(card_w(m));
            }
            if clip.is_none() {
                top = low;
            }
        }
    }
    ops
}

/// Moves that part `track`'s cards where they lie on each other, as they
/// were placed for another size: what is right of one moves further right,
/// what is under it further down. None when nothing overlaps, or when the
/// cards lie where they were put by hand.
pub fn part(doc: &Document, track: TrackId) -> Vec<Op> {
    const GAP: f64 = 24.0;
    // cards this close side by side stand in one column
    const COLUMN: f32 = 60.0;
    let mut ops = Vec::new();
    if by_hand(doc, track) {
        return ops;
    }
    let zones = grid_kinds(doc, track);
    let mut moved = doc.clone();
    for (zone, clip) in zones.iter().flat_map(|(_, z)| owners(doc, *z).into_iter().map(|c| (*z, c))) {
        let before = ops.len();
        let doc = moved.clone();
        let doc = &doc;
        let mut mods: Vec<&Module> = modules_on(doc, zone).filter(|m| seen(m, clip)).collect();
        let rect = |m: &Module, pos: (f32, f32)| {
            Rect::from_origin_size((pos.0 as f64, pos.1 as f64), (card_w(m), card_h(doc, m)))
        };
        let over = |a: Rect, b: Rect| {
            let o = a.intersect(b);
            o.width() > 0.0 && o.height() > 0.0
        };
        let clash =
            mods.iter().enumerate().any(|(i, a)| mods[i + 1..].iter().any(|b| over(rect(a, a.pos), rect(b, b.pos))));
        if !clash {
            continue;
        }
        mods.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)));
        let mut columns: Vec<Vec<&Module>> = Vec::new();
        for m in mods {
            match columns.last_mut().filter(|c| m.pos.0 - c[0].pos.0 < COLUMN) {
                Some(c) => c.push(m),
                None => columns.push(vec![m]),
            }
        }
        let mut placed: Vec<Rect> = Vec::new();
        let mut shift = 0.0f64;
        for mut column in columns {
            column.sort_by(|a, b| a.pos.1.total_cmp(&b.pos.1));
            // down until each is clear of the one over it
            let mut at: Vec<(&Module, Rect)> = Vec::new();
            for m in column {
                let mut r = rect(m, m.pos);
                if let Some((_, up)) = at.last().filter(|(_, up)| r.y0 < up.y1) {
                    r = r + Vec2::new(0.0, up.y1 + GAP - r.y0);
                }
                at.push((m, r));
            }
            // and the column right until all of it is clear of the others
            loop {
                let hits = at.iter().flat_map(|(_, r)| {
                    let r = *r + Vec2::new(shift, 0.0);
                    placed.iter().filter(move |q| over(r, **q)).map(move |q| q.x1 + GAP - r.x0)
                });
                match hits.fold(0.0, f64::max) {
                    more if more > 0.0 => shift += more,
                    _ => break,
                }
            }
            for (m, r) in at {
                let r = r + Vec2::new(shift, 0.0);
                placed.push(r);
                let pos = (r.x0 as f32, r.y0 as f32);
                if pos != m.pos {
                    ops.push(Op::MoveModule { id: m.id, pos });
                }
            }
        }
        for op in &ops[before..] {
            let _ = sat_doc::apply(&mut moved, op.clone());
        }
    }
    ops
}

/// Room for the modules `ops` add (see [`part`]).
pub fn part_new(doc: &Document, ops: &[Op]) -> Vec<Op> {
    if !ops.iter().any(|op| matches!(op, Op::AddModule { .. })) {
        return Vec::new();
    }
    let mut next = doc.clone();
    if ops.iter().any(|op| sat_doc::apply(&mut next, op.clone()).is_err()) {
        return Vec::new();
    }
    let mut tracks: Vec<TrackId> = Vec::new();
    for op in ops {
        // the track may be a new one too
        if let Op::AddModule { grid, .. } = op
            && let Some(t) = next.zones.get(grid).map(|z| z.track)
            && !tracks.contains(&t)
        {
            tracks.push(t);
        }
    }
    let touched: Vec<ModuleId> = ops
        .iter()
        .filter_map(|op| match op {
            Op::AddModule { id, .. } | Op::MoveModule { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for t in tracks {
        out.extend(if by_hand(&next, t) { clear(&next, t, &touched) } else { part(&next, t) });
    }
    out
}

/// Has a card of `track`'s patch been moved by hand, so that every zone
/// stays where it is?
pub fn by_hand(doc: &Document, track: TrackId) -> bool {
    grid_kinds(doc, track).iter().any(|(_, z)| doc.zones[z].at.is_some())
}

/// Moves that take the cards `new` down until each is clear of every other
/// card of `track`, whatever its zone. The other cards stay put.
fn clear(doc: &Document, track: TrackId, new: &[ModuleId]) -> Vec<Op> {
    const GAP: f64 = 24.0;
    // with the clip each shows in
    let mut placed: Vec<(Option<ClipId>, Rect)> = Vec::new();
    let mut late = Vec::new();
    for s in spans(doc, track) {
        for m in modules_on(doc, s.zone) {
            let at = (s.x + m.pos.0 as f64, s.y + m.pos.1 as f64);
            let r = Rect::from_origin_size(at, (card_w(m), card_h(doc, m)));
            if new.contains(&m.id) { late.push((m, r)) } else { placed.push((m.clip, r)) }
        }
    }
    late.sort_by(|a, b| a.1.x0.total_cmp(&b.1.x0).then(a.1.y0.total_cmp(&b.1.y0)));
    let mut ops = Vec::new();
    for (m, was) in late {
        let mut r = was;
        while let Some((_, q)) = placed.iter().find(|(clip, q)| {
            let o = r.intersect(*q);
            (seen(m, *clip) || clip.is_none()) && o.width() > 0.0 && o.height() > 0.0
        }) {
            r = r + Vec2::new(0.0, q.y1 + GAP - r.y0);
        }
        placed.push((m.clip, r));
        if r != was {
            ops.push(Op::MoveModule { id: m.id, pos: (m.pos.0, m.pos.1 + (r.y0 - was.y0) as f32) });
        }
    }
    ops
}

/// Ops that move cards of `track` by `by` from where they were (`start`),
/// anywhere on the canvas: over other zones' cards too. They keep their
/// shape, stopping where the first would leave the canvas. The first such
/// move fixes the zones in place, so no other card moves along.
pub fn drag_ops(doc: &Document, track: TrackId, start: &[(ModuleId, (f32, f32))], by: Vec2) -> Vec<Op> {
    let spans = spans(doc, track);
    let origin = |id: ModuleId| {
        let zone = doc.modules.get(&id)?.zone;
        spans.iter().find(|s| s.zone == zone).map(|s| (s.x as f32, s.y as f32))
    };
    let (mut dx, mut dy) = (by.x as f32, by.y as f32);
    for (id, p) in start {
        let Some(o) = origin(*id) else { continue };
        dx = dx.max(-(o.0 + p.0));
        dy = dy.max(-(o.1 + p.1));
    }
    let moves: Vec<Op> = start
        .iter()
        .map(|(id, p)| (*id, (p.0 + dx, p.1 + dy)))
        .filter(|(id, pos)| doc.modules.get(id).is_some_and(|m| m.pos != *pos))
        .map(|(id, pos)| Op::MoveModule { id, pos })
        .collect();
    if moves.is_empty() {
        return moves;
    }
    let fix = spans.iter().filter(|s| doc.zones[&s.zone].at.is_none());
    fix.map(|s| Op::PlaceZone { id: s.zone, at: Some((s.x as f32, s.y as f32)) }).chain(moves).collect()
}

/// Parts the cards of every track (see [`part`]).
pub fn part_all(doc: &mut Document) {
    let ops: Vec<Op> = doc.tracks.keys().flat_map(|t| part(doc, *t)).collect();
    for op in ops {
        let _ = sat_doc::apply(doc, op);
    }
}

/// Height the controls in the canvas's bottom corners take.
pub const CORNER_H: f64 = 34.0;
/// Narrowest an open region gets.
pub const REGION_MIN_W: f64 = 380.0;

/// A zone's region on the canvas, in canvas space ((0, 0) is the top left
/// of the first region).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// The zone's kind.
    pub kind: ZoneKind,
    /// The zone.
    pub zone: ZoneId,
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height, down to the end of its lowest module.
    pub h: f64,
    /// Where its cards are: they may lie left of or above its origin once
    /// moved by hand.
    pub area: Rect,
}

/// The regions of `track`'s patch, each as large as its modules need: the
/// sources and the instrument side by side, the effects in a row under them,
/// or each where it is fixed (see [`sat_doc::Zone::at`]).
pub fn spans(doc: &Document, track: TrackId) -> Vec<Span> {
    let (mut x, mut below) = (0.0, 0.0f64);
    grid_kinds(doc, track)
        .into_iter()
        .map(|(kind, zone)| {
            let right = modules_on(doc, zone).map(|m| m.pos.0 as f64 + card_w(m)).fold(0.0, f64::max);
            let low = modules_on(doc, zone).map(|m| m.pos.1 as f64 + card_h(doc, m)).fold(0.0, f64::max);
            let (w, h) = ((right + 2.0 * MARGIN).max(REGION_MIN_W), low + 2.0 * MARGIN);
            let (at_x, at_y) = if kind == ZoneKind::Fx { (0.0, below) } else { (x, 0.0) };
            if kind != ZoneKind::Fx {
                x += w;
                below = below.max(h);
            }
            let fixed = doc.zones[&zone].at;
            let (at_x, at_y) = fixed.map_or((at_x, at_y), |(x, y)| (x as f64, y as f64));
            let left = modules_on(doc, zone).map(|m| m.pos.0 as f64).fold(0.0, f64::min);
            let top = modules_on(doc, zone).map(|m| m.pos.1 as f64).fold(0.0, f64::min);
            let area = Rect::new(at_x + left, at_y + top, at_x + w, at_y + h);
            Span { kind, zone, x: at_x, y: at_y, w, h, area }
        })
        .collect()
}

/// The regions of `track`'s patch where [`spans`] puts them, as large as
/// what shows with `clip` needs. (Where they are doesn't depend on the
/// clip: the instrument stays put from clip to clip.)
fn spans_seen(doc: &Document, track: TrackId, clip: Option<ClipId>) -> Vec<Span> {
    let mut all = spans(doc, track);
    for s in &mut all {
        if modules_on(doc, s.zone).all(|m| seen(m, clip)) {
            continue;
        }
        let at = |m: &Module| Rect::from_origin_size((m.pos.0 as f64, m.pos.1 as f64), (card_w(m), card_h(doc, m)));
        let zero = Rect::ZERO;
        let r = modules_on(doc, s.zone).filter(|m| seen(m, clip)).fold(zero, |r, m| r.union(at(m)));
        s.w = (r.x1 + 2.0 * MARGIN).max(REGION_MIN_W);
        s.h = r.y1 + 2.0 * MARGIN;
        s.area = Rect::new(s.x + r.x0, s.y + r.y0, s.x + s.w, s.y + s.h);
    }
    all
}

/// The size of the whole patch, in canvas space.
fn extent(spans: &[Span]) -> (f64, f64) {
    spans.iter().fold((0.0, 0.0), |(w, h), s| (f64::max(w, s.x + s.w), f64::max(h, s.y + s.h)))
}

/// Where to pan to bring `zone`'s region to the canvas's top left.
pub fn jump(spans: &[Span], zone: ZoneId) -> Vec2 {
    spans.iter().find(|s| s.zone == zone).map_or(Vec2::ZERO, |s| Vec2::new(s.x, s.y))
}

/// A region on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    /// The zone's kind.
    pub kind: ZoneKind,
    /// The zone.
    pub zone: ZoneId,
    /// The whole region (may reach past the canvas).
    pub rect: Rect,
}

/// An overview of the whole patch in the canvas's corner.
#[derive(Debug, Clone, PartialEq)]
pub struct Minimap {
    /// Where it is on screen.
    pub rect: Rect,
    /// Screen px per canvas-space px.
    pub scale: f64,
    /// The regions, as (kind, rect on screen).
    pub regions: Vec<(ZoneKind, Rect)>,
    /// The cards, as (zone kind, rect on screen).
    pub cards: Vec<(ZoneKind, Rect)>,
    /// The part of the patch the canvas shows, on screen.
    pub view: Rect,
    /// The canvas's size in canvas space.
    view_size: vello::kurbo::Size,
    /// The patch's size in canvas space.
    content: vello::kurbo::Size,
}

impl Minimap {
    /// The scroll that centres the view on minimap point `pt`.
    pub fn scroll_at(&self, pt: Point) -> Vec2 {
        let c = (pt - self.rect.origin()) / self.scale;
        let x = (c.x - self.view_size.width / 2.0).clamp(0.0, (self.content.width - self.view_size.width).max(0.0));
        let y = (c.y - self.view_size.height / 2.0).clamp(0.0, (self.content.height - self.view_size.height).max(0.0));
        Vec2::new(x, y)
    }
}

/// What moves in the patch and the panel while the song plays.
#[derive(Debug, Clone, Default)]
pub struct LiveMods {
    /// Modulated knobs' positions, one per sounding voice.
    pub knobs: std::collections::HashMap<(ModuleId, String), Vec<f32>>,
    /// What the scopes and their like hear.
    pub watches: std::collections::HashMap<ModuleId, std::sync::Arc<sat_engine::Watch>>,
    /// The rate that sound is at, in Hz (0: unknown).
    pub rate: f64,
    /// The signals looked at (see [`crate::signals`]).
    pub probes: Option<std::sync::Arc<sat_engine::Probes>>,
    /// The signals whose pictures stand still.
    pub frozen: Vec<u64>,
    /// What the pictures were a moment ago.
    pub memory: crate::visual::Kept,
    /// The clip each track plays, how far in it is, and which pass through
    /// it that is.
    pub playing: HashMap<TrackId, (ClipId, sat_doc::sat_time::Ticks, u64)>,
}

impl LiveMods {
    /// Nothing moving.
    pub fn new() -> LiveMods {
        LiveMods::default()
    }

    /// A knob's positions, when it moves.
    pub fn get(&self, knob: &(ModuleId, String)) -> Option<&Vec<f32>> {
        self.knobs.get(knob)
    }

    /// What `module` hears, and at what rate.
    pub fn heard(&self, module: ModuleId) -> (Option<&sat_engine::Watch>, f64) {
        (self.watches.get(&module).map(|w| &**w), self.heard_rate())
    }

    /// The rate the sound is at, in Hz.
    pub fn heard_rate(&self) -> f64 {
        if self.rate > 0.0 { self.rate } else { 48_000.0 }
    }

    /// The signal of an output, while it is looked at.
    pub fn signal(&self, port: &PortRef) -> Option<&sat_engine::Probe> {
        self.probes.as_ref()?.get(sat_modules::signals::port_key(port))
    }

    /// The picture of an output stands still.
    pub fn is_frozen(&self, port: &PortRef) -> bool {
        self.frozen.contains(&sat_modules::signals::port_key(port))
    }

    /// Something on screen shows sound going past.
    pub fn moving(&self) -> bool {
        !self.watches.is_empty()
    }
}

/// A module card's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The module.
    pub module: ModuleId,
    /// It hosts a plugin.
    pub plugin: bool,
    /// Its zone's kind.
    pub kind: ZoneKind,
    /// The kind whose colour it has (see [`color_zone`]).
    pub color: ZoneKind,
    /// The whole card.
    pub rect: Rect,
    /// The header (drag to move).
    pub header: Rect,
    /// The bypass switch, on effects.
    pub power: Option<Rect>,
    /// On sources that feed the instrument: the switch that turns it on or
    /// off in the selected clip.
    pub plays: Option<Rect>,
    /// Output ports: key and where the dot is.
    pub outs: Vec<(&'static str, Point)>,
    /// Input ports: key and where the dot is.
    pub ins: Vec<(&'static str, Point)>,
    /// The pattern preview (source modules), or a sampler's waveform.
    pub preview: Option<Rect>,
    /// Parameter rows: key and rect.
    pub params: Vec<(&'static str, Rect)>,
    /// A drum rack's pad rows.
    pub pads: Vec<PadRow>,
    /// A drum rack's add-pad button.
    pub add_pad: Option<Rect>,
    /// Modulation bands showing on parameter rows: the route, the row's
    /// key, and the band (drag for depth, right-click to remove).
    pub mods: Vec<(ModRouteId, &'static str, Rect)>,
    /// The module's face: knobs, toggles, dropdowns and displays (empty
    /// for modules that keep parameter rows).
    pub face: Vec<crate::face::Control>,
    /// Modulation rings showing around knobs: the route, the knob's centre
    /// and the ring's radius (drag for depth, right-click to remove).
    pub rings: Vec<(ModRouteId, &'static str, Point, f64)>,
    /// The mod list's chip ("2 mods", or "+ mod" on a selected module).
    pub mod_chip: Option<Rect>,
    /// The open mod list's rows, then its add button.
    pub mod_rows: Vec<ModRow>,
    /// The open mod list's add button.
    pub mod_add: Option<Rect>,
    /// The map button, on modules whose outputs can modulate.
    pub map: Option<Rect>,
    /// On a closed group's card (`module` is its first module): the group.
    pub group: Option<GroupId>,
    /// A closed group's ports: those of its modules that cables to the
    /// rest of the patch use, and those it is set to show.
    pub gports: Vec<GroupPort>,
    /// A closed group's knobs: its modules' knobs it is set to show.
    pub gknobs: Vec<(ModuleId, crate::face::Control)>,
}

/// A port on a closed group's card: one of its modules' ports.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupPort {
    /// The module.
    pub module: ModuleId,
    /// Its port.
    pub key: &'static str,
    /// An input (on the card's left) or an output (on its right).
    pub input: bool,
    /// Where the dot is.
    pub at: Point,
    /// "module · port".
    pub label: String,
}

/// An opened group: an outline round each of its modules (they may sit
/// among others), and a name tab over the top-left one.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupFrame {
    /// The group.
    pub group: GroupId,
    /// Its modules' cards.
    pub cards: Vec<Rect>,
    /// Its name tab above the frame (drag to move the group).
    pub label: Rect,
    /// The close button in the tab.
    pub close: Rect,
}

/// One row of a card's mod list: a route into one of the module's knobs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModRow {
    /// The route.
    pub route: ModRouteId,
    /// The whole row.
    pub rect: Rect,
    /// Its depth bar (drag sideways).
    pub depth: Rect,
    /// Its remove button.
    pub remove: Rect,
}

/// Height of a mod list's chip and of its rows.
pub const MOD_ROW_H: f64 = 20.0;

/// One pad of a drum rack's card: the note it maps and what it plays.
#[derive(Debug, Clone, PartialEq)]
pub struct PadRow {
    /// The note.
    pub note: u8,
    /// The whole row.
    pub rect: Rect,
    /// The note's name (drag up or down to move the pad to another note).
    pub note_rect: Rect,
    /// The sound (click for the next, right-click for the previous).
    pub sound: Rect,
    /// Level, tune, decay and pan.
    pub knobs: [(sat_modules::rack::Part, Rect); 4],
    /// The remove button.
    pub remove: Rect,
}

/// A cable's ends on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wire {
    /// The cable.
    pub cable: CableId,
    /// Output end.
    pub from: Point,
    /// Input end.
    pub to: Point,
    /// What it carries.
    pub kind: PortKind,
}

/// What is under a point in the grid view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PatchHit {
    /// A setting of the scopes (none: between them).
    Look(Option<signals::Part>),
    /// The minimap: click or drag to move the view there.
    Minimap,
    /// The track and clip in the corner: a list of the others.
    Place,
    /// Sets the modules out as the signal runs.
    Tidy,
    /// The zoom: fits the patch, or goes back to 100%.
    Zoom,
    /// A module's header.
    Header(ModuleId),
    /// An effect's bypass switch.
    Bypass(ModuleId),
    /// A sampler's waveform (click to load a sound).
    Sound(ModuleId),
    /// A plugin module's status strip (click to load a plugin, or to
    /// reload a crashed one).
    Plugin(ModuleId),
    /// A module's output port.
    Out(ModuleId, &'static str),
    /// A module's input port.
    In(ModuleId, &'static str),
    /// A module parameter row.
    Param(ModuleId, &'static str),
    /// A drum rack pad's note (drag to move the pad).
    PadNote(ModuleId, u8),
    /// A drum rack pad's sound.
    PadSound(ModuleId, u8),
    /// One of a drum rack pad's knobs.
    PadKnob(ModuleId, u8, sat_modules::rack::Part),
    /// A drum rack pad's remove button.
    PadRemove(ModuleId, u8),
    /// A drum rack's add-pad button.
    AddPad(ModuleId),
    /// A modulation band on a parameter row (drag for depth, right-click
    /// to remove).
    ModDepth(ModRouteId),
    /// A row of toggles (which one is under the pointer is up to the
    /// document: see [`crate::face::Control::choice_at`]).
    Choice(ModuleId, &'static str),
    /// A dropdown.
    Dropdown(ModuleId, &'static str),
    /// A display (see [`crate::face::handles`] for what it drags).
    Graph(ModuleId),
    /// A card's mod chip: opens or closes its mod list.
    ModChip(ModuleId),
    /// A mod list row's remove button.
    ModRemove(ModRouteId),
    /// A mod list's add button.
    ModAdd(ModuleId),
    /// A module's map button (mapping mode).
    Map(ModuleId),
    /// Elsewhere on a module.
    Module(ModuleId),
    /// A source's switch: on or off in the selected clip.
    Plays(ModuleId),
    /// A closed group's card, or an opened group's name tab: drag to
    /// move the group, double-click to open or close it.
    Group(GroupId),
    /// An opened group's close button.
    GroupClose(GroupId),
    /// A scope's button that pins it to the panel (which of
    /// [`PatchLayout::tiles`]).
    Pin(usize),
    /// Elsewhere on a scope.
    Scope(usize),
    /// Empty canvas.
    Canvas,
    /// Nothing.
    Nothing,
}

/// The grid view's geometry.
#[derive(Debug, Clone)]
pub struct PatchLayout {
    /// The track that owns the grid.
    pub track: TrackId,
    /// The grid.
    pub grid: ZoneId,
    /// Source, instrument or fx.
    pub kind: ZoneKind,
    /// The track and clip, bottom left: a button for the others.
    pub place: Rect,
    /// The tidy button, bottom right.
    pub tidy: Rect,
    /// The zoom in percent beside it.
    pub percent: Rect,
    /// The zones' regions.
    pub regions: Vec<Region>,
    /// The preset name box, while one is typed.
    pub naming: Option<Rect>,
    /// Module canvas, on screen.
    pub canvas: Rect,
    /// The canvas zoom.
    pub zoom: f64,
    /// The canvas in canvas space: cards, cables and the dock are laid out
    /// here, then drawn scaled by `zoom` about the canvas's top left.
    pub world: Rect,
    /// The overview in the canvas's corner, when the patch doesn't fit.
    pub minimap: Option<Minimap>,
    /// Module cards, in drawing order.
    pub cards: Vec<Card>,
    /// Cables.
    pub wires: Vec<Wire>,
    /// Voice outs without a cable running on into the effects: from each to
    /// the effects' input.
    pub thru: Vec<(Point, Point)>,
    /// Opened groups' frames.
    pub frames: Vec<GroupFrame>,
    /// The scopes of the selected module.
    pub tiles: Vec<Tile>,
    /// Their settings.
    pub look: Option<signals::Bar>,
    /// The scope over the cable under the pointer (once drawn).
    pub hover: Option<Hover>,
}

fn is_sampler(kind: &str) -> bool {
    kind == sat_modules::instrument::SAMPLER
}

fn is_wavetable(kind: &str) -> bool {
    kind == sat_modules::instrument::WAVETABLE
}

/// Stands before the clip's name in the corner of a patch.
const NOTES_OF: &str = "notes:";

/// The shown clip's name, and how many more its knobs turn in.
fn clip_label(name: &str, together: usize) -> String {
    if together == 0 { name.into() } else { format!("{name} + {together} more") }
}
/// Size of a scope's picture and its like, and of notes.
pub const PICTURE_H: f64 = 152.0;
const PICTURE_W: f64 = 236.0;

fn is_plugin(kind: &str) -> bool {
    sat_modules::instrument::hosts_plugin(kind)
}

/// Height of a plugin module's status strip.
pub const PLUGIN_H: f64 = 26.0;

/// How a hosted plugin is doing, as its module shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum PluginState {
    /// Its host is starting.
    Loading,
    /// Running.
    Running,
    /// Its host crashed: silent until reloaded.
    Crashed,
    /// Its host is stuck in the plugin: silent until reloaded.
    Hung,
    /// It could not be loaded, and why.
    Failed(String),
}

/// What the app knows about a plugin module's plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginView {
    /// The plugin's name, once it is there.
    pub name: String,
    /// What the module's knobs read, as the plugin writes it.
    pub texts: Vec<String>,
    /// How it is doing.
    pub state: PluginState,
    /// It has a window of its own.
    pub window: bool,
    /// The window is open.
    pub open: bool,
}

/// Plugin modules' plugins, by module.
pub type PluginViews = std::collections::HashMap<ModuleId, PluginView>;

fn rows_of(m: &Module) -> Vec<&'static str> {
    sat_modules::params_shown(m).map(|s| s.key).collect()
}

/// Port rows of a card: inputs down the left, outputs down the right.
fn port_rows(ports: &[PortSpec]) -> usize {
    let ins = ports.iter().filter(|p| p.input).count();
    ins.max(ports.len() - ins).max(1)
}

/// The grids `track` has, in tab order: source, instrument, fx.
pub fn grid_kinds(doc: &Document, track: TrackId) -> Vec<(ZoneKind, ZoneId)> {
    let Some(t) = doc.tracks.get(&track) else { return Vec::new() };
    [
        (ZoneKind::Source, t.source_zone),
        (ZoneKind::Instrument, t.instrument_zone),
        (ZoneKind::Fx, t.fx_zones.front().copied()),
    ]
    .into_iter()
    .filter_map(|(k, g)| Some((k, g?)))
    .collect()
}

/// Where module position `pos` is on screen.
pub fn to_screen(canvas: Rect, scroll: Vec2, pos: (f32, f32)) -> Point {
    Point::new(canvas.x0 + MARGIN + pos.0 as f64 - scroll.x, canvas.y0 + MARGIN + pos.1 as f64 - scroll.y)
}

/// The module position at screen point `pt`.
pub fn to_pos(canvas: Rect, scroll: Vec2, pt: Point) -> (f32, f32) {
    ((pt.x - canvas.x0 - MARGIN + scroll.x) as f32, (pt.y - canvas.y0 - MARGIN + scroll.y) as f32)
}

/// A card's height for module `m`.
pub fn card_h(doc: &Document, m: &Module) -> f64 {
    let ports = port_rows(sat_modules::ports_shown(m)) as f64;
    let preview = if sat_modules::fx::for_panel(&m.kind) {
        PICTURE_H
    } else if is_plugin(&m.kind) {
        PLUGIN_H
    } else {
        0.0
    };
    let rows: f64 = if crate::face::has_face(&m.kind) {
        crate::face::height(m)
    } else {
        rows_of(m).iter().map(|k| row_h(doc, m.id, k)).sum()
    };
    let body = preview + rows + pads_h(m);
    // ports stand beside what the card shows, or over a list of rows
    let body = if beside(m) { body.max(PORT_H * ports) } else { body + PORT_H * ports + 4.0 };
    HEADER_H + body + 8.0
}

/// Do the ports stand left and right of what the card shows? (Over it on
/// drum racks, which are lists.)
fn beside(m: &Module) -> bool {
    !sat_modules::rack::is_rack(m)
}

/// Is a side's only port named? (Not when its colour says it all.)
fn named_port(key: &str) -> bool {
    !matches!(key, "in" | "out" | "env")
}

/// The room left and right of a card's face for its ports' names.
fn gutters(m: &Module) -> (f64, f64) {
    let side = |input: bool| {
        let names: Vec<&str> = sat_modules::ports_shown(m).iter().filter(|p| p.input == input).map(|p| p.key).collect();
        if beside(m) && (names.len() > 1 || names.iter().any(|n| named_port(n))) {
            names.iter().map(|n| n.chars().count()).max().unwrap_or(0) as f64 * 6.0 + 20.0
        } else {
            10.0
        }
    };
    (side(true), side(false))
}

/// A card's width.
pub fn card_w(m: &Module) -> f64 {
    if sat_modules::rack::is_rack(m) {
        return RACK_W;
    }
    let (l, r) = gutters(m);
    let face = if crate::face::has_face(&m.kind) {
        crate::face::width(m)
    } else if sat_modules::fx::for_panel(&m.kind) {
        PICTURE_W
    } else {
        0.0
    };
    // the header's name and switches fit too
    let kind = sat_modules::label_of(&m.kind);
    let switches = if module_zone(&m.kind) == ZoneKind::Source { 22.0 } else { 0.0 }
        + if sat_modules::fx::bypassable(&m.kind) { 28.0 } else { 0.0 }
        + if maps(m) { 40.0 } else { 0.0 };
    (l + face + r).max(36.0 + kind.chars().count() as f64 * 7.3 + switches + 8.0).round()
}

/// May the module have a map button?
fn maps(m: &Module) -> bool {
    let z = module_zone(&m.kind);
    (z != ZoneKind::Fx || sat_modules::fx::modulates(&m.kind))
        && sat_modules::ports(&m.kind).iter().any(|p| !p.input && p.kind == PortKind::Mod)
}

/// Height of a drum rack's pad rows and add button (0 for other modules).
fn pads_h(m: &Module) -> f64 {
    if !sat_modules::rack::is_rack(m) {
        return 0.0;
    }
    6.0 + PAD_HEAD_H + PAD_ROW_H * (sat_modules::rack::pads(m).len() + 1) as f64
}

/// Height of the column labels above a drum rack's pads.
const PAD_HEAD_H: f64 = 14.0;

/// A free spot for a new module. On a source grid: at the left edge, below
/// the lowest card (cables run to the dock on the right, so new cards stay out
/// of their way). Elsewhere: along the top, right of the rightmost card.
pub fn free_pos(doc: &Document, grid: ZoneId, clip: Option<ClipId>) -> (f32, f32) {
    if doc.zones.get(&grid).is_some_and(|g| g.kind != ZoneKind::Source) {
        let x = modules_on(doc, grid).map(|m| m.pos.0 + card_w(m) as f32 + 24.0).fold(0.0f32, f32::max);
        return (x, 0.0);
    }
    let shown = modules_on(doc, grid).filter(|m| seen(m, clip));
    let y = shown.map(|m| m.pos.1 + card_h(doc, m) as f32 + 24.0).fold(0.0f32, f32::max);
    (0.0, y)
}

/// The depth a new modulation route starts at.
pub const DEFAULT_DEPTH: f32 = 0.25;

/// Height of a modulation band, and the step between stacked bands.
const BAND_H: f64 = 4.0;
const BAND_STEP: f64 = 6.0;

/// Most modulation bands a row has room for.
const MAX_BANDS: usize = 3;

/// A parameter row's height: a modulated knob keeps room under its value
/// for a band per route (up to [`MAX_BANDS`]), so showing them never moves
/// the card.
fn row_h(doc: &Document, module: ModuleId, key: &str) -> f64 {
    let n = doc.routes_to(module, key).count().min(MAX_BANDS);
    PARAM_H + if n > 0 { BAND_STEP * n as f64 + 2.0 } else { 0.0 }
}

/// The top part of parameter row `row`: its fill, name and value.
pub fn value_rect(row: Rect) -> Rect {
    Rect::new(row.x0, row.y0, row.x1, row.y0 + PARAM_H - 2.0)
}

/// The `i`th modulation band of parameter row `row`, stacked down under
/// its value.
fn band_rect(row: Rect, i: usize) -> Rect {
    let y0 = row.y0 + PARAM_H + 1.0 + BAND_STEP * i as f64;
    Rect::new(row.x0, y0, row.x1, y0 + BAND_H)
}

/// The routes on knob `(module, key)` whose detail shows: all of them while
/// the pointer is on the knob, else those from the selected module. At rest
/// a modulated knob shows only a dot.
pub fn shown_routes<'a>(
    doc: &'a Document,
    view: &PatchView,
    module: ModuleId,
    key: &'a str,
) -> Vec<(usize, &'a ModRoute)> {
    let on_knob = view.knob.is_some_and(|(m, k)| m == module && k == key);
    doc.routes_to(module, key)
        .take(MAX_BANDS)
        .enumerate()
        .filter(|(_, r)| on_knob || view.selected == Some(r.from.module))
        .collect()
}

/// A modulation source's colour: one of the track colours, picked by the
/// source module so it stays the same wherever it shows.
pub fn owner_color(th: &Theme, source: ModuleId) -> Rgba {
    th.track((source.0.as_u128() % 7) as u8 + 1)
}

/// Swings both ways around the knob (an lfo's main output, random values),
/// rather than one way from it.
pub fn bipolar(doc: &Document, r: &ModRoute) -> bool {
    match r.polarity {
        Polarity::Uni => false,
        Polarity::Bi => true,
        Polarity::Auto => {
            let kind = doc.modules.get(&r.from.module).map_or("", |m| m.kind.as_str());
            sat_modules::instrument::bipolar_out(kind, &r.from.port)
        }
    }
}

/// Draws a parameter row's modulation: Serum style, each shown route is a
/// coloured band from the knob's base to where its depth takes it (both
/// ways for a bipolar source) with the live value riding it as a dot per
/// voice; at rest a modulated row gets one small dot in its first source's
/// colour. Returns the live position to show as the row's value, if any.
#[allow(clippy::too_many_arguments)]
fn draw_mods(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    view: &PatchView,
    live: &LiveMods,
    module: ModuleId,
    key: &str,
    row: Rect,
    base: f64,
) -> Option<f32> {
    let first = doc.routes_to(module, key).next()?;
    let shown = shown_routes(doc, view, module, key);
    if shown.is_empty() {
        p.circle(Point::new(row.x0 + 4.0, band_rect(row, 0).center().y), 2.0, owner_color(th, first.from.module));
        return None;
    }
    let voices = live.get(&(module, key.to_string()));
    let x = |pos: f64| row.x0 + 3.0 + (row.width() - 6.0) * pos.clamp(0.0, 1.0);
    for (i, r) in shown {
        let b = band_rect(row, i);
        let col = owner_color(th, r.from.module);
        p.rect(b, col.alpha(0.14));
        let d = r.depth as f64;
        let (a, z) = if bipolar(doc, r) { (base - d.abs(), base + d.abs()) } else { (base, base + d) };
        let (a, z) = (x(a.min(z)), x(a.max(z)));
        p.rect(Rect::new(a, b.y0, z.max(a + 1.5), b.y1), col.alpha(0.85));
        // the knob's base on the band
        p.rect(Rect::new(x(base) - 0.5, b.y0 - 1.0, x(base) + 0.5, b.y1 + 1.0), th.c.text_strong.alpha(0.7));
        for v in voices.into_iter().flatten() {
            p.circle(Point::new(x(*v as f64), b.center().y), 2.2, th.c.text_max);
        }
    }
    voices.and_then(|v| v.first().copied())
}

/// Whether a module has outputs that can modulate knobs (a patch module
/// with a control output).
pub fn can_map(doc: &Document, m: &Module) -> bool {
    m.kind != sat_modules::instrument::VOICE_OUT
        && sat_modules::ports(&m.kind).iter().any(|p| !p.input && p.kind == PortKind::Mod)
        && doc.zones.get(&m.zone).is_some_and(|z| z.kind != ZoneKind::Fx || sat_modules::fx::modulates(&m.kind))
}

/// A card's mod list: a chip when the module has routes in (or is
/// selected), and when open, a row per route and an add button. The card
/// grows to hold them. Also the map button on modulation sources.
fn mod_list(doc: &Document, view: &PatchView, c: &mut Card) {
    let Some(m) = doc.modules.get(&c.module) else { return };
    if can_map(doc, m) {
        let right = c.power.map_or(c.rect.x1 - 8.0, |pw| pw.x0 - 4.0);
        let hy = c.header.center().y;
        let map = Rect::new(right - 34.0, hy - 8.0, right, hy + 8.0);
        c.map = Some(map);
        for k in c.face.iter_mut().filter(|k| k.in_header()) {
            k.rect = k.rect + Vec2::new((map.x0 - 6.0 - k.rect.x1).min(0.0), 0.0);
        }
    }
    let n = doc.routes_to_module(c.module).count();
    let selected = view.selected == Some(c.module);
    if !crate::face::has_face(&m.kind) || (n == 0 && !selected) {
        return;
    }
    let mut y = c.rect.y1 - 6.0;
    let chip = Rect::new(c.rect.x0 + 8.0, y, c.rect.x1 - 8.0, y + MOD_ROW_H);
    c.mod_chip = Some(chip);
    y += MOD_ROW_H + 2.0;
    if view.open_mods.contains(&c.module) {
        for r in doc.routes_to_module(c.module) {
            let row = Rect::new(c.rect.x0 + 8.0, y, c.rect.x1 - 8.0, y + MOD_ROW_H);
            let remove = Rect::new(row.x1 - 16.0, row.y0, row.x1, row.y1);
            let depth = Rect::new(remove.x0 - 30.0, row.y0 + 7.0, remove.x0 - 4.0, row.y1 - 7.0);
            c.mod_rows.push(ModRow { route: r.id, rect: row, depth, remove });
            y += MOD_ROW_H;
        }
        c.mod_add = Some(Rect::new(c.rect.x0 + 8.0, y, c.rect.x1 - 8.0, y + MOD_ROW_H));
        y += MOD_ROW_H;
    }
    c.rect.y1 = y + 6.0;
}

/// Draws a card's map button, mod chip and open mod list.
fn draw_mod_list(p: &mut Painter<'_>, th: &Theme, doc: &Document, view: &PatchView, card: &Card) {
    let c = &th.c;
    if let Some(b) = card.map {
        let on = view.mapping.as_ref().is_some_and(|s| s.module == card.module);
        let col = owner_color(th, card.module);
        p.rect(b, if on { col.alpha(0.85) } else { c.bg_control });
        let tc = if on { c.bg_surface } else { col };
        p.text(b.center().x, b.center().y, "map", &TextStyle::mono(10.0, tc).medium(), Align::Center);
    }
    // mapping mode: every knob it could move gets a ring in the source's colour
    if let Some(src) = view.mapping.as_ref().filter(|s| s.module != card.module) {
        let col = owner_color(th, src.module);
        for k in card.face.iter().filter(|k| k.ctl == crate::face::Ctl::Knob) {
            p.circle_stroke(k.center(), crate::face::KNOB_R + 5.0, 1.5, col.alpha(0.85));
        }
        // a note module's choices move too
        let choices = doc.modules.get(&card.module).filter(|m| sat_modules::makes_notes(&m.kind)).map(mod_knobs);
        for k in card.face.iter().filter(|k| matches!(k.ctl, crate::face::Ctl::Seg(_) | crate::face::Ctl::Drop)) {
            if choices.as_ref().is_some_and(|c| c.contains(&k.key)) {
                p.rrect_stroke(k.toggles().inflate(2.0, 2.0), 0.0, 1.5, col.alpha(0.85));
            }
        }
    }
    let Some(chip) = card.mod_chip else { return };
    let n = doc.routes_to_module(card.module).count();
    let open = view.open_mods.contains(&card.module);
    p.rect(chip, if open { c.bg_control } else { c.bg_field });
    let label = match n {
        0 => "+ mod".to_string(),
        1 => "1 mod".to_string(),
        n => format!("{n} mods"),
    };
    let cy = chip.center().y;
    let mut x = chip.x0 + 6.0;
    // a dot per source, in its colour
    let mut seen = Vec::new();
    for r in doc.routes_to_module(card.module) {
        if !seen.contains(&r.from.module) && seen.len() < 4 {
            seen.push(r.from.module);
            p.circle(Point::new(x + 2.5, cy), 2.5, owner_color(th, r.from.module));
            x += 7.0;
        }
    }
    if !seen.is_empty() {
        x += 3.0;
    }
    p.text(x, cy, &label, &TextStyle::mono(10.5, c.text_secondary), Align::Left);
    let chev = if open { Icon::ChevronUp } else { Icon::ChevronDown };
    icons::draw(p, chev, Rect::new(chip.x1 - 16.0, cy - 6.0, chip.x1 - 4.0, cy + 6.0), c.text_secondary);
    let Some(m) = doc.modules.get(&card.module) else { return };
    for row in &card.mod_rows {
        let Some(r) = doc.mod_routes.get(&row.route) else { continue };
        let col = owner_color(th, r.from.module);
        let ry = row.rect.center().y;
        p.circle(Point::new(row.rect.x0 + 6.0, ry), 2.5, col);
        let knob = sat_modules::param_label(m, &r.param);
        let text = format!("{} \u{2192} {}", source_name(doc, &r.from), knob);
        let tw = row.depth.x0 - row.rect.x0 - 18.0;
        p.text_fit(row.rect.x0 + 13.0, ry, &text, &TextStyle::mono(10.5, c.text_strong), tw);
        // depth bar: from the middle, right for positive
        let d = row.depth;
        p.rect(d, c.bg_field);
        let mid = d.center().x;
        let to = mid + r.depth as f64 * d.width() / 2.0;
        p.rect(Rect::new(mid.min(to), d.y0, mid.max(to).max(mid.min(to) + 1.0), d.y1), col.alpha(0.85));
        p.rect(Rect::new(mid - 0.5, d.y0 - 1.5, mid + 0.5, d.y1 + 1.5), c.text_secondary.alpha(0.6));
        icons::draw(p, Icon::Close, row.remove.inset(-3.0), c.text_secondary);
    }
    if let Some(add) = card.mod_add {
        let ay = add.center().y;
        icons::draw(p, Icon::Plus, Rect::new(add.x0 + 1.0, ay - 5.0, add.x0 + 11.0, ay + 5.0), c.text_secondary);
        p.text(add.x0 + 15.0, ay, "add", &TextStyle::mono(10.5, c.text_secondary), Align::Left);
    }
}

/// The outputs on a zone that can modulate a knob of `target` (every
/// control output of the zone's other modulation sources).
pub fn mod_sources(doc: &Document, zone: ZoneId, target: Option<ModuleId>, clip: Option<ClipId>) -> Vec<PortRef> {
    // a clip's module takes from its own clip only
    let own = target.and_then(|t| doc.modules.get(&t)?.clip);
    let track = doc.zones.get(&zone).map(|z| z.track);
    let clip = own.or(track.and_then(|t| shown_clip(doc, t, clip)));
    source_zones(doc, zone)
        .into_iter()
        .flat_map(|z| modules_on(doc, z))
        .filter(|m| seen(m, clip))
        .filter(|m| Some(m.id) != target && can_map(doc, m) && reaches(doc, m, zone))
        .flat_map(|m| {
            sat_modules::ports(&m.kind)
                .iter()
                .filter(|p| !p.input && p.kind == PortKind::Mod)
                .map(move |p| PortRef::new(m.id, p.key))
        })
        .collect()
}

/// The zones whose modulation outputs can reach knobs on `zone`: itself,
/// for a track's first fx zone the track's instrument zone too, and for its
/// note modules the instrument zone.
pub fn source_zones(doc: &Document, zone: ZoneId) -> Vec<ZoneId> {
    let Some(t) = doc.zones.get(&zone).and_then(|z| doc.tracks.get(&z.track)) else { return vec![zone] };
    let mut out: Vec<ZoneId> = [t.source_zone, t.instrument_zone]
        .into_iter()
        .flatten()
        .filter(|z| *z != zone && doc.route_reaches(*z, zone))
        .collect();
    out.push(zone);
    out
}

/// A source's outputs reach knobs of its own zone and the instrument zone.
fn reaches(doc: &Document, from: &Module, zone: ZoneId) -> bool {
    from.zone == zone
        || doc.zones.get(&from.zone).is_none_or(|z| z.kind != ZoneKind::Source)
        || doc.forward(from.zone, zone)
}

/// The knobs of a module a route can move: continuous parameters, and of a
/// note module its choices too (an arp's rate).
pub fn mod_knobs(m: &Module) -> Vec<&'static str> {
    if sat_modules::makes_notes(&m.kind) {
        let all = sat_modules::params_of(&m.kind).iter().map(|s| s.key);
        return all.filter(|k| sat_modules::live::takes_live(&m.kind, k)).collect();
    }
    // of a length and the rate or time it stands in for, the one in use
    let idle = match sat_modules::timed(&m.kind) {
        Some(k) if sat_modules::synced(m) => k,
        Some(_) => sat_modules::spec::LEN,
        None => "",
    };
    sat_modules::params_shown(m)
        .filter(|s| !matches!(s.unit, sat_modules::Unit::Choice(_)) && s.key != idle)
        .map(|s| s.key)
        .collect()
}

/// A short name for a route's source: "lfo" or "lfo uni".
pub fn source_name(doc: &Document, p: &PortRef) -> String {
    let Some(m) = doc.modules.get(&p.module) else { return "?".into() };
    let first_out = sat_modules::ports(&m.kind).iter().find(|q| !q.input).map(|q| q.key);
    if first_out == Some(p.port.as_str()) { m.name.clone() } else { format!("{} {}", m.name, p.port) }
}

/// The header height of a compact card at `zoom`: its name stays readable.
fn compact_header(zoom: f64) -> f64 {
    (26.0 / zoom).max(HEADER_H)
}

/// The name size on a compact card at `zoom` (about 12 px on screen).
fn compact_text(zoom: f64) -> f32 {
    (11.0 / zoom) as f32
}

/// `compact` is the zoom when the card shrinks to its name and ports.
fn card(doc: &Document, m: &Module, canvas: Rect, scroll: Vec2, compact: Option<f64>) -> Card {
    let o = to_screen(canvas, scroll, m.pos);
    let head = compact.map_or(HEADER_H, compact_header);
    let h = match compact {
        Some(_) => head + PORT_H * port_rows(sat_modules::ports_shown(m)) as f64 + 6.0,
        None => card_h(doc, m),
    };
    let rect = Rect::new(o.x, o.y, o.x + card_w(m), o.y + h);
    let header = Rect::new(rect.x0, rect.y0, rect.x1, rect.y0 + head);
    let hy = header.center().y;
    let power =
        sat_modules::fx::bypassable(&m.kind).then(|| Rect::new(rect.x1 - 26.0, hy - 9.0, rect.x1 - 8.0, hy + 9.0));
    let ports = sat_modules::ports_shown(m);
    let row_y = |i: usize| header.y1 + PORT_H * (i as f64 + 0.5);
    let ins: Vec<_> =
        ports.iter().filter(|p| p.input).enumerate().map(|(i, p)| (p.key, Point::new(rect.x0, row_y(i)))).collect();
    let outs: Vec<_> =
        ports.iter().filter(|p| !p.input).enumerate().map(|(i, p)| (p.key, Point::new(rect.x1, row_y(i)))).collect();
    let mut y = header.y1 + if beside(m) { 0.0 } else { PORT_H * port_rows(ports) as f64 };
    let (gl, gr) = gutters(m);
    let inside = (rect.x0 + gl, rect.x1 - gr);
    if compact.is_some() {
        return Card {
            module: m.id,
            plugin: is_plugin(&m.kind),
            kind: ZoneKind::Source,
            color: ZoneKind::Source,
            rect,
            header,
            power,
            plays: None,
            outs,
            ins,
            preview: None,
            params: Vec::new(),
            pads: Vec::new(),
            add_pad: None,
            mods: Vec::new(),
            face: Vec::new(),
            rings: Vec::new(),
            mod_chip: None,
            mod_rows: Vec::new(),
            mod_add: None,
            map: None,
            group: None,
            gports: Vec::new(),
            gknobs: Vec::new(),
        };
    }
    let picture = sat_modules::fx::for_panel(&m.kind);
    let mut preview = if picture || is_plugin(&m.kind) {
        let h = if picture { PICTURE_H } else { PLUGIN_H };
        let r = Rect::new(inside.0, y + 4.0, inside.1, y + h - 2.0);
        y += h;
        Some(r)
    } else {
        y += if beside(m) { 0.0 } else { 4.0 };
        None
    };
    let face = if crate::face::has_face(&m.kind) {
        let mut f = crate::face::layout(m, inside.0, inside.1, y);
        // what shows a clip's notes or a sound is drawn here, not by the face
        let own = |k: &&crate::face::Control| {
            use crate::face::{Ctl, Graph};
            matches!(k.ctl, Ctl::Graph(Graph::Notes | Graph::Sound | Graph::Table))
        };
        preview = preview.or(f.iter().find(own).map(|k| k.rect));
        f.extend(crate::face::share(&m.kind, header));
        y += crate::face::height(m);
        f
    } else {
        Vec::new()
    };
    let params = if !face.is_empty() { Vec::new() } else { rows_of(m) }
        .into_iter()
        .map(|k| {
            let h = row_h(doc, m.id, k);
            let r = Rect::new(rect.x0 + 8.0, y + 1.0, rect.x1 - 8.0, y + h - 1.0);
            y += h;
            (k, r)
        })
        .collect();
    let (mut pads, mut add_pad) = (Vec::new(), None);
    if sat_modules::rack::is_rack(m) {
        use sat_modules::rack::Part;
        y += 6.0 + PAD_HEAD_H;
        for pad in sat_modules::rack::pads(m) {
            let row = Rect::new(rect.x0 + 8.0, y + 1.0, rect.x1 - 8.0, y + PAD_ROW_H - 1.0);
            let note_rect = Rect::new(row.x0, row.y0, row.x0 + 36.0, row.y1);
            let sound = Rect::new(note_rect.x1 + 3.0, row.y0, note_rect.x1 + 75.0, row.y1);
            let remove = Rect::new(row.x1 - 18.0, row.y0, row.x1, row.y1);
            let kw = (remove.x0 - 3.0 - (sound.x1 + 3.0)) / 4.0;
            let knobs = std::array::from_fn(|i| {
                let x = sound.x1 + 3.0 + kw * i as f64;
                (Part::KNOBS[i], Rect::new(x, row.y0, x + kw - 2.0, row.y1))
            });
            pads.push(PadRow { note: pad.note, rect: row, note_rect, sound, knobs, remove });
            y += PAD_ROW_H;
        }
        let cx = rect.center().x;
        add_pad = Some(Rect::new(cx - 11.0, y + 2.0, cx + 11.0, y + PAD_ROW_H - 2.0));
    }
    Card {
        module: m.id,
        plugin: is_plugin(&m.kind),
        kind: ZoneKind::Source,
        color: ZoneKind::Source,
        rect,
        header,
        power,
        plays: None,
        outs,
        ins,
        preview,
        params,
        pads,
        add_pad,
        mods: Vec::new(),
        face,
        rings: Vec::new(),
        mod_chip: None,
        mod_rows: Vec::new(),
        mod_add: None,
        map: None,
        group: None,
        gports: Vec::new(),
        gknobs: Vec::new(),
    }
}

/// The minimap for a patch whose content doesn't fit the canvas.
fn minimap(spans: &[Span], cards: &[Card], canvas: Rect, world: Rect, scroll: Vec2) -> Option<Minimap> {
    // canvas space with the scroll taken out: the patch from its top left
    let origin = world.origin() - scroll;
    let (w, h) = extent(spans);
    let view_size = world.size();
    if (w <= view_size.width + 1.0 && h <= view_size.height + 1.0) || w <= 0.0 {
        return None;
    }
    let (mw, mh) = (MINIMAP_W, MINIMAP_H);
    let scale = (mw / w).min(mh / h);
    let size = Vec2::new(w * scale, h * scale);
    let (x1, y1) = (canvas.x1 - 12.0, canvas.y1 - CORNER_H - 4.0);
    let rect = Rect::new(x1 - size.x, y1 - size.y, x1, y1);
    let at = |x: f64, y: f64| Point::new(rect.x0 + (x - origin.x) * scale, rect.y0 + (y - origin.y) * scale);
    let regions = spans.iter().map(|s| (s.kind, s.area.scale_from_origin(scale) + rect.origin().to_vec2())).collect();
    let cards = cards
        .iter()
        .map(|c| (c.color, Rect::from_points(at(c.rect.x0, c.rect.y0), at(c.rect.x1, c.rect.y1))))
        .collect();
    let view = Rect::from_points(at(world.x0, world.y0), at(world.x1, world.y1)).intersect(rect);
    Some(Minimap { rect, scale, regions, cards, view, view_size, content: vello::kurbo::Size::new(w, h) })
}

/// The minimap's largest size.
const MINIMAP_W: f64 = 240.0;
/// The minimap's largest size.
const MINIMAP_H: f64 = 120.0;

/// Lays out `grid` inside `r`.
pub fn layout(
    doc: &Document,
    grid: ZoneId,
    r: Rect,
    view: &PatchView,
    selected_clip: Option<ClipId>,
) -> Option<PatchLayout> {
    let g = doc.zones.get(&grid)?;
    let (track, kind) = (g.track, g.kind);
    let canvas = r;
    let corner = |x0: f64, x1: f64| Rect::new(x0, r.y1 - CORNER_H + 4.0, x1, r.y1 - 6.0);
    let shown = shown_clip(doc, track, selected_clip);
    let clip = shown.and_then(|c| doc.clips.get(&c));
    // sans at 13 px runs a little under 7 px a letter
    let letters = doc.tracks[&track].name.chars().count()
        + clip.map_or(0, |c| clip_label(&c.name, view.together).chars().count() + 1 + NOTES_OF.len());
    let place = corner(r.x0 + 6.0, r.x0 + 54.0 + letters as f64 * 7.2);
    let percent = corner(r.x1 - 52.0, r.x1 - 6.0);
    let tidy = corner(percent.x0 - 30.0, percent.x0 - 2.0);
    let zoom = view.zoom();
    let world = Rect::new(canvas.x0, canvas.y0, canvas.x0 + canvas.width() / zoom, canvas.y0 + canvas.height() / zoom);
    let compact = (zoom < COMPACT_BELOW).then_some(zoom);
    let spans = spans_seen(doc, track, shown);
    // where each zone's modules sit (not drawn: the modules' colours tell
    // the zones apart)
    let regions: Vec<Region> = spans
        .iter()
        .map(|s| {
            let o = canvas.origin() + (s.area.origin().to_vec2() - view.scroll) * zoom;
            let rect = Rect::from_origin_size(o, s.area.size() * zoom);
            Region { kind: s.kind, zone: s.zone, rect }
        })
        .collect();
    let mut cards: Vec<Card> = Vec::new();
    for s in &spans {
        let at = world + Vec2::new(s.x, s.y);
        for m in modules_on(doc, s.zone).filter(|m| seen(m, shown)) {
            let mut c = card(doc, m, at, view.scroll, compact);
            c.kind = s.kind;
            c.color = color_zone(&m.kind, s.kind);
            if s.kind != ZoneKind::Source && compact.is_none() {
                mod_list(doc, view, &mut c);
            }
            cards.push(c);
        }
    }
    for c in &mut cards {
        for k in c.face.iter().filter(|k| k.ctl == crate::face::Ctl::Knob) {
            // one ring per knob: the selected source's route, else the first
            let shown = shown_routes(doc, view, c.module, k.key);
            let pick = shown.iter().find(|(_, r)| view.selected == Some(r.from.module)).or(shown.first());
            if let Some((_, r)) = pick {
                c.rings.push((r.id, k.key, k.center(), crate::face::ring_r(0)));
            }
        }
        for (key, pr) in &c.params {
            for (i, r) in shown_routes(doc, view, c.module, key) {
                c.mods.push((r.id, key, band_rect(*pr, i)));
            }
        }
    }
    let (frames, redirect) = groups(doc, &mut cards, compact);
    let minimap = minimap(&spans, &cards, canvas, world, view.scroll);
    let thru = thru_links(doc, &cards);
    // a note processor switches on and off per clip
    let processor = |c: &Card| {
        c.kind == ZoneKind::Source
            && sat_modules::notefx::is_processor(&doc.modules[&c.module].kind)
            && c.group.is_none()
    };
    for c in cards.iter_mut().filter(|c| processor(c) && compact.is_none()) {
        let hy = c.header.center().y;
        c.plays = Some(Rect::new(c.rect.x1 - 26.0, hy - 9.0, c.rect.x1 - 8.0, hy + 9.0));
    }
    let out_at = |pr: &PortRef| -> Option<(Point, PortKind)> {
        let p = match redirect.get(&(pr.module, pr.port.as_str())) {
            Some(p) => *p,
            None => {
                let c = cards.iter().find(|c| c.module == pr.module && c.group.is_none())?;
                c.outs.iter().find(|(k, _)| *k == pr.port).map(|(_, p)| *p).or(c.outs.first().map(|(_, p)| *p))?
            }
        };
        let kind = sat_modules::ports(&doc.modules[&pr.module].kind)
            .iter()
            .find(|s| s.key == pr.port)
            .map_or(PortKind::Mod, |s| s.kind);
        Some((p, kind))
    };
    let wires = spans
        .iter()
        .flat_map(|s| doc.cables_on(s.zone))
        .filter_map(|k| {
            let (from, kind) = out_at(&k.from)?;
            let to = match redirect.get(&(k.to.module, k.to.port.as_str())) {
                Some(at) => *at,
                None => {
                    let c = cards.iter().find(|c| c.module == k.to.module && c.group.is_none())?;
                    c.ins.iter().find(|(key, _)| *key == k.to.port)?.1
                }
            };
            Some(Wire { cable: k.id, from, to, kind })
        })
        .collect();
    // what is held lies over the rest
    let held = |c: &Card| view.selected == Some(c.module) || view.picked.contains(&c.module);
    cards.sort_by_key(held);
    let on_screen = |r: Rect| {
        let at = |p: Point| canvas.origin() + (p - canvas.origin()) * zoom;
        Rect::from_points(at(r.origin()), at(Point::new(r.x1, r.y1)))
    };
    let (tiles, look) = signals::tiles(doc, view, &cards, canvas, on_screen);
    Some(PatchLayout {
        track,
        grid,
        kind,
        place,
        tidy,
        percent,
        regions,
        naming: view.naming.as_ref().map(|_| {
            let cx = (r.x0 + r.x1) / 2.0;
            Rect::new(cx - 160.0, r.y1 - 56.0, cx + 160.0, r.y1 - 20.0)
        }),
        canvas,
        zoom,
        world,
        minimap,
        cards,
        wires,
        thru,
        frames,
        tiles,
        look,
        hover: None,
    })
}

/// Where the sound of each voice out without a cable leaves for the
/// effects, and where it arrives (see [`PatchLayout::thru`]).
fn thru_links(doc: &Document, cards: &[Card]) -> Vec<(Point, Point)> {
    use sat_modules::instrument as ins;
    let kind = |c: &Card| doc.modules[&c.module].kind.as_str();
    let end = |c: &Card, right: bool| {
        let y = c.ins.first().or(c.outs.first()).map_or(c.header.y1 + 10.0, |p| p.1.y);
        Point::new(if right { c.rect.x1 } else { c.rect.x0 }, y)
    };
    let Some(to) =
        cards.iter().find(|c| c.kind == ZoneKind::Fx && c.group.is_none() && kind(c) == sat_modules::fx::FX_IN)
    else {
        return Vec::new();
    };
    cards
        .iter()
        .filter(|c| c.kind == ZoneKind::Instrument && c.group.is_none())
        .filter(|c| ins::falls_in(doc, &doc.modules[&c.module]))
        .map(|c| (end(c, true), end(to, false)))
        .collect()
}

/// Height of an opened group's name tab.
pub const GROUP_TAB_H: f64 = 22.0;
/// Knobs to a row on a group's card.
pub const GROUP_KNOBS: usize = 4;

/// How many knobs share the row of knob `i` (of `n`).
fn knobs_len_at(i: usize, n: usize) -> usize {
    let row = i / GROUP_KNOBS;
    (n - row * GROUP_KNOBS).min(GROUP_KNOBS)
}

/// Folds each closed group's cards into one card (with the ports cables
/// to the rest of the patch use), and frames each opened group's cards.
/// Returns the frames, and where each grouped port's cables now end.
fn groups(
    doc: &Document,
    cards: &mut Vec<Card>,
    compact: Option<f64>,
) -> (Vec<GroupFrame>, HashMap<(ModuleId, &'static str), Point>) {
    let mut frames = Vec::new();
    let mut redirect = HashMap::new();
    for g in doc.groups.values() {
        let inside: Vec<usize> =
            (0..cards.len()).filter(|&i| cards[i].group.is_none() && g.members.contains(&cards[i].module)).collect();
        let Some(&first) = inside.first() else { continue };
        let bounds = inside.iter().map(|&i| cards[i].rect).fold(cards[first].rect, |a, r| a.union(r));
        // its top-left module's corner
        let o = inside
            .iter()
            .map(|&i| cards[i].rect.origin())
            .min_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)))
            .unwrap_or(bounds.origin());
        if g.open {
            let w = (g.name.chars().count() as f64 * 7.5 + 44.0).max(90.0);
            let label = Rect::new(o.x, o.y - GROUP_TAB_H - 3.0, o.x + w, o.y - 3.0);
            let close = Rect::new(label.x1 - 20.0, label.y0 + 3.0, label.x1 - 4.0, label.y1 - 3.0);
            frames.push(GroupFrame {
                group: g.id,
                cards: inside.iter().map(|&i| cards[i].rect).collect(),
                label,
                close,
            });
            continue;
        }
        // the ports cables from outside the group use, top to bottom
        let in_group = |m: ModuleId| g.members.contains(&m);
        let mut ports: Vec<(ModuleId, &'static str, bool, f64)> = Vec::new();
        for k in doc.cables.values() {
            let to = &k.to;
            let ends = [(k.from.module, k.from.port.as_str(), false), (to.module, to.port.as_str(), true)];
            if in_group(k.from.module) == in_group(to.module) {
                continue;
            }
            let (m, key, input) = if in_group(k.from.module) { ends[0] } else { ends[1] };
            let Some(spec) =
                doc.modules.get(&m).and_then(|md| sat_modules::ports(&md.kind).iter().find(|q| q.key == key))
            else {
                continue;
            };
            let c = &cards[inside.iter().copied().find(|&i| cards[i].module == m).unwrap_or(first)];
            let y =
                if input { &c.ins } else { &c.outs }.iter().find(|(q, _)| *q == key).map_or(c.rect.y0, |(_, p)| p.y);
            if !ports.iter().any(|(pm, pk, pi, _)| *pm == m && *pk == spec.key && *pi == input) {
                ports.push((m, spec.key, input, y));
            }
        }
        // and the ports it is set to show
        for (m, key) in &g.ports {
            let Some(spec) =
                doc.modules.get(m).and_then(|md| sat_modules::ports(&md.kind).iter().find(|q| q.key == key))
            else {
                continue;
            };
            let Some(c) = inside.iter().map(|&i| &cards[i]).find(|c| c.module == *m) else { continue };
            let side = if spec.input { &c.ins } else { &c.outs };
            let y = side.iter().find(|(q, _)| *q == spec.key).map_or(c.rect.y0, |(_, p)| p.y);
            if !ports.iter().any(|(pm, pk, pi, _)| pm == m && *pk == spec.key && *pi == spec.input) {
                ports.push((*m, spec.key, spec.input, y));
            }
        }
        ports.sort_by(|a, b| a.3.total_cmp(&b.3));
        // the knobs it shows, four to a row (only zoomed in)
        let knobs: Vec<(ModuleId, &'static str)> = if compact.is_some() {
            Vec::new()
        } else {
            g.knobs
                .iter()
                .filter_map(|(m, k)| {
                    let md = doc.modules.get(m)?;
                    let spec = sat_modules::params_of(&md.kind).iter().find(|s| s.key == k)?;
                    Some((*m, spec.key))
                })
                .collect()
        };
        let knob_rows = knobs.len().div_ceil(GROUP_KNOBS);
        let head = compact.map_or(HEADER_H, compact_header);
        let rows = ports.iter().filter(|p| p.2).count().max(ports.iter().filter(|p| !p.2).count());
        let foot = if compact.is_some() { 6.0 } else { 24.0 };
        let knobs_h = crate::face::KNOB_ROW_H * knob_rows as f64 + if knob_rows > 0 { 6.0 } else { 0.0 };
        // where its top-left module is, so it doesn't land on modules beside it
        let rect = Rect::new(o.x, o.y, o.x + CARD_W + 40.0, o.y + head + PORT_H * rows as f64 + knobs_h + foot);
        let header = Rect::new(rect.x0, rect.y0, rect.x1, rect.y0 + head);
        let (mut ni, mut no) = (0, 0);
        let gports: Vec<GroupPort> = ports
            .into_iter()
            .map(|(m, key, input, _)| {
                let row = if input { &mut ni } else { &mut no };
                let y = header.y1 + PORT_H * (*row as f64 + 0.5);
                *row += 1;
                let at = Point::new(if input { rect.x0 } else { rect.x1 }, y);
                redirect.insert((m, key), at);
                let name = doc.modules.get(&m).map_or("?", |md| md.name.as_str());
                GroupPort { module: m, key, input, at, label: format!("{name} · {key}") }
            })
            .collect();
        let top = header.y1 + PORT_H * rows as f64 + 4.0;
        let w = (rect.width() - 16.0) / GROUP_KNOBS as f64;
        let gknobs = knobs
            .into_iter()
            .enumerate()
            .map(|(i, (m, key))| {
                let (row, col) = (i / GROUP_KNOBS, i % GROUP_KNOBS);
                // a short last row is centred
                let in_row = (knobs_len_at(i, g.knobs.len())).min(GROUP_KNOBS);
                let left = rect.x0 + 8.0 + (GROUP_KNOBS - in_row) as f64 * w / 2.0;
                let y = top + crate::face::KNOB_ROW_H * row as f64;
                let r = Rect::new(left + w * col as f64, y, left + w * (col + 1) as f64, y + crate::face::KNOB_ROW_H);
                (m, crate::face::Control { ctl: crate::face::Ctl::Knob, key, rect: r })
            })
            .collect();
        let mut c = cards[first].clone();
        c.rect = rect;
        c.header = header;
        c.group = Some(g.id);
        c.color = c.kind;
        c.gports = gports;
        c.gknobs = gknobs;
        c.ins.clear();
        c.outs.clear();
        c.power = None;
        c.plays = None;
        c.preview = None;
        c.params.clear();
        c.pads.clear();
        c.add_pad = None;
        c.mods.clear();
        c.face.clear();
        c.rings.clear();
        c.mod_chip = None;
        c.mod_rows.clear();
        c.mod_add = None;
        c.map = None;
        let mut i = 0;
        cards.retain(|_| {
            let keep = !inside.contains(&i);
            i += 1;
            keep
        });
        cards.push(c);
    }
    (frames, redirect)
}

impl PatchLayout {
    /// What is under `pt`.
    pub fn hit(&self, pt: Point) -> PatchHit {
        if self.minimap.as_ref().is_some_and(|m| m.rect.inflate(4.0, 4.0).contains(pt)) {
            return PatchHit::Minimap;
        }
        for (r, hit) in [(self.place, PatchHit::Place), (self.tidy, PatchHit::Tidy), (self.percent, PatchHit::Zoom)] {
            if r.contains(pt) {
                return hit;
            }
        }
        if !self.canvas.contains(pt) {
            return PatchHit::Nothing;
        }
        if let Some(b) = self.look.as_ref().filter(|b| b.rect.contains(pt)) {
            return PatchHit::Look(b.hit(pt));
        }
        if let Some(i) = self.tiles.iter().position(|t| t.rect.contains(pt)) {
            return if self.tiles[i].pin.contains(pt) { PatchHit::Pin(i) } else { PatchHit::Scope(i) };
        }
        // the rest is in canvas space; ports keep their grab size on screen
        let pt = self.to_world(pt);
        let grab = PORT_GRAB / self.zoom.min(1.0);
        if let Some(hit) = self.port_at(pt, grab) {
            return hit;
        }
        for c in self.cards.iter().rev() {
            if let Some(g) = c.group {
                if !c.rect.contains(pt) {
                    continue;
                }
                if let Some((m, k)) = c.gknobs.iter().find(|(_, k)| k.rect.contains(pt)) {
                    return PatchHit::Param(*m, k.key);
                }
                return PatchHit::Group(g);
            }
            if !c.rect.contains(pt) {
                continue;
            }
            if c.map.is_some_and(|r| r.contains(pt)) {
                return PatchHit::Map(c.module);
            }
            if c.mod_chip.is_some_and(|r| r.contains(pt)) {
                return PatchHit::ModChip(c.module);
            }
            if c.mod_add.is_some_and(|r| r.contains(pt)) {
                return PatchHit::ModAdd(c.module);
            }
            if let Some(row) = c.mod_rows.iter().find(|r| r.rect.contains(pt)) {
                if row.remove.contains(pt) {
                    return PatchHit::ModRemove(row.route);
                }
                return PatchHit::ModDepth(row.route);
            }
            if c.power.is_some_and(|r| r.contains(pt)) {
                return PatchHit::Bypass(c.module);
            }
            if c.plays.is_some_and(|r| r.contains(pt)) {
                return PatchHit::Plays(c.module);
            }
            let whose = c.face.iter().find(|k| k.in_header() && k.rect.contains(pt));
            if let Some(k) = whose {
                return PatchHit::Choice(c.module, k.key);
            }
            if c.header.contains(pt) {
                return PatchHit::Header(c.module);
            }
            if let Some((id, ..)) = c.rings.iter().find(|(_, _, ctr, r)| ((pt - *ctr).hypot() - r).abs() <= 3.0) {
                return PatchHit::ModDepth(*id);
            }
            if let Some(k) = c.face.iter().find(|k| k.rect.contains(pt)) {
                use crate::face::{Ctl, Graph};
                return match k.ctl {
                    Ctl::Knob => PatchHit::Param(c.module, k.key),
                    Ctl::Seg(_) => PatchHit::Choice(c.module, k.key),
                    Ctl::Drop => PatchHit::Dropdown(c.module, k.key),
                    Ctl::Graph(Graph::Notes | Graph::Dial) => PatchHit::Module(c.module),
                    Ctl::Graph(_) => PatchHit::Graph(c.module),
                    Ctl::Load => PatchHit::Sound(c.module),
                    Ctl::Uses => PatchHit::Choice(c.module, k.key),
                };
            }
            if let Some((id, _, _)) = c.mods.iter().find(|(_, _, r)| r.inset((0.0, 1.5)).contains(pt)) {
                return PatchHit::ModDepth(*id);
            }
            if let Some((k, _)) = c.params.iter().find(|(_, r)| r.contains(pt)) {
                return PatchHit::Param(c.module, k);
            }
            if c.add_pad.is_some_and(|r| r.contains(pt)) {
                return PatchHit::AddPad(c.module);
            }
            if let Some(row) = c.pads.iter().find(|r| r.rect.contains(pt)) {
                if row.remove.contains(pt) {
                    return PatchHit::PadRemove(c.module, row.note);
                }
                if row.sound.contains(pt) {
                    return PatchHit::PadSound(c.module, row.note);
                }
                if let Some((part, _)) = row.knobs.iter().find(|(_, r)| r.contains(pt)) {
                    return PatchHit::PadKnob(c.module, row.note, *part);
                }
                if row.note_rect.contains(pt) {
                    return PatchHit::PadNote(c.module, row.note);
                }
                return PatchHit::Module(c.module);
            }
            if c.plugin && c.preview.is_some_and(|r| r.contains(pt)) {
                return PatchHit::Plugin(c.module);
            }
            return PatchHit::Module(c.module);
        }
        for f in &self.frames {
            if f.close.contains(pt) {
                return PatchHit::GroupClose(f.group);
            }
            if f.label.contains(pt) {
                return PatchHit::Group(f.group);
            }
        }
        PatchHit::Canvas
    }

    /// The port nearest canvas-space point `pt`, within `grab` and not under
    /// another card: zoomed out they are close together.
    fn port_at(&self, pt: Point, grab: f64) -> Option<PatchHit> {
        let mut near: Option<(f64, PatchHit)> = None;
        for c in self.cards.iter().rev() {
            let own = c.group.is_none();
            let outs = c.outs.iter().filter(|_| own).map(|(k, p)| (*p, PatchHit::Out(c.module, k)));
            let ins = c.ins.iter().filter(|_| own).map(|(k, p)| (*p, PatchHit::In(c.module, k)));
            let group = c
                .gports
                .iter()
                .map(|q| (q.at, if q.input { PatchHit::In(q.module, q.key) } else { PatchHit::Out(q.module, q.key) }));
            for (at, hit) in group.chain(outs).chain(ins) {
                let d = (at - pt).hypot();
                if d <= grab && near.as_ref().is_none_or(|n| d < n.0) {
                    near = Some((d, hit));
                }
            }
            if c.rect.contains(pt) {
                break;
            }
        }
        near.map(|n| n.1)
    }

    /// The canvas-space point under screen point `pt`.
    pub fn to_world(&self, pt: Point) -> Point {
        let o = self.canvas.origin();
        o + (pt - o) / self.zoom
    }

    /// The screen point of canvas-space point `pt`.
    pub fn to_view(&self, pt: Point) -> Point {
        let o = self.canvas.origin();
        o + (pt - o) * self.zoom
    }

    /// The cable under screen point `pt`, or the sound running on into the
    /// effects: what it carries, and the cable.
    pub fn cable_at(&self, doc: &Document, pt: Point) -> Option<(PortRef, Option<CableId>)> {
        if self.hit(pt) != PatchHit::Canvas {
            return None;
        }
        let reach = CABLE_GRAB / self.zoom;
        let back = back_cables(doc, &self.wires);
        let far = |path: &BezPath| self.far_from(path, pt);
        let wires = self.wires.iter().map(|w| (far(&self.path_of(doc, w, &back)), Some(w.cable)));
        let thru = self.thru.iter().map(|(a, b)| (far(&self.around(*a, *b, (0, 1, a.y))), None));
        let (d, cable) = wires.chain(thru).min_by(|a, b| a.0.total_cmp(&b.0))?;
        if d > reach {
            return None;
        }
        let port = match cable {
            Some(k) => doc.cables.get(&k)?.from.clone(),
            None => {
                let fx = doc.tracks.get(&self.track)?.fx_zones.front()?;
                let into = modules_on(doc, *fx).find(|m| m.kind == sat_modules::fx::FX_IN)?;
                PortRef::new(into.id, "out")
            }
        };
        Some((port, cable))
    }

    /// Every cable under screen point `pt`: several can run on top of each other.
    pub fn cables_at(&self, doc: &Document, pt: Point) -> Vec<CableId> {
        if self.hit(pt) != PatchHit::Canvas {
            return Vec::new();
        }
        let back = back_cables(doc, &self.wires);
        let near = |w: &&Wire| self.far_from(&self.path_of(doc, w, &back), pt) <= CABLE_GRAB / self.zoom;
        self.wires.iter().filter(near).map(|w| w.cable).collect()
    }

    /// How far screen point `pt` is from `path`, in canvas space.
    fn far_from(&self, path: &BezPath, pt: Point) -> f64 {
        let at = self.to_world(pt);
        path.segments().map(|s| s.nearest(at, 0.5).distance_sq).fold(f64::MAX, f64::min).sqrt()
    }

    /// The way a cable runs, in canvas space (`back`: see [`back_cables`]).
    fn path_of(&self, doc: &Document, w: &Wire, back: &[CableId]) -> BezPath {
        if back.contains(&w.cable) {
            let (c1, c2) = self.loop_round(w);
            let mut p = BezPath::new();
            p.move_to(w.from);
            p.curve_to(c1, c2, w.to);
            return p;
        }
        match crosses(doc, w) {
            true => self.around(w.from, w.to, self.lane(doc, w)),
            false => crate::paint::cable_path(w.from, w.to),
        }
    }

    /// Which of the cables that go round to the same card `w` is, by where
    /// it goes in, how many there are, and how far down the lowest of them
    /// starts: each keeps to a lane of its own.
    fn lane(&self, doc: &Document, w: &Wire) -> (usize, usize, f64) {
        let card = |w: &Wire| self.cards.iter().position(|c| is_end(c, w.to));
        let to = card(w);
        let mates = self.wires.iter().filter(|o| card(o) == to && crosses(doc, o));
        let (mut at, mut n, mut low) = (0, 0, w.from.y);
        for o in mates {
            low = low.max(o.from.y);
            n += 1;
            at += usize::from((o.to.y, o.from.y, o.cable) < (w.to.y, w.from.y, w.cable));
        }
        (at, n.max(1), low)
    }

    /// The control points of a cable that feeds back, under every card
    /// between its ends.
    fn loop_round(&self, w: &Wire) -> (Point, Point) {
        let (x0, x1) = (w.to.x.min(w.from.x) - 20.0, w.to.x.max(w.from.x) + 20.0);
        let floor = self
            .cards
            .iter()
            .filter(|c| c.rect.x1 > x0 && c.rect.x0 < x1)
            .map(|c| c.rect.y1)
            .fold(w.from.y.max(w.to.y), f64::max);
        feedback_controls(w.from, w.to, floor + 24.0)
    }

    /// The way sound runs on to the effects: back down to them it swings
    /// round the cards and through the gap between the rows, in lane `i` of
    /// `n` (nested, so that none crosses another; the lowest starts at `low`).
    fn around(&self, a: Point, b: Point, (i, n, low): (usize, usize, f64)) -> BezPath {
        // just over the card it goes to
        let to = self.cards.iter().find(|c| is_end(c, b));
        let Some(y) = to.map(|c| c.rect.y0 - MARGIN).filter(|y| b.x < a.x && *y > a.y) else {
            return crate::paint::cable_path(a, b);
        };
        let step = (12.0 / (n.max(2) - 1) as f64).min(5.0);
        let (up, side) = (i as f64 * step, n.saturating_sub(i + 1) as f64 * step);
        // it sinks a little on its way through the gap
        let (y0, y1) = (y - up - 5.0, y - up + 5.0);
        // past the widest card under the one it leaves, short of the next column
        let beside = || self.cards.iter().map(|c| c.rect).filter(|r| r.y1 > a.y && r.y0 < y0);
        let edge = beside().filter(|r| r.x0 < a.x).map(|r| r.x1).fold(a.x, f64::max);
        let room = beside().map(|r| r.x0 - edge).filter(|d| *d > 0.0).fold(f64::MAX, f64::min);
        // all of them turn from the same height on, side by side
        let turn = ((y0 - low.min(y0)) * 0.6).min(260.0);
        // (the patch ends two margins past its last card)
        let x = edge + (room - 18.0).clamp(10.0, 2.0 * MARGIN - 14.0) + side;
        let top = Point::new(x, y0 - turn);
        let back = 24.0 - side;
        // the widest sweeps at either end that stay clear of the cards
        let bend = |from: Point, c1: Point, c2: Point, to: Point| vello::kurbo::CubicBez::new(from, c1, c2, to);
        let leave = |l: f64| {
            let (c1, c2) = (Point::new(x, y0 - turn * 0.4), Point::new(x - (x - edge + l) * 0.4, y0));
            bend(top, c1, c2, Point::new(edge - l, y0))
        };
        let arrive = |l: f64| bend(Point::new(b.x + l, y1), Point::new(b.x - back, y1), Point::new(b.x - back, b.y), b);
        let most = (edge - b.x) / 2.0;
        let widest = |f: &dyn Fn(f64) -> vello::kurbo::CubicBez| {
            let tries = [240.0, 160.0, 100.0, 60.0, 30.0, 15.0].into_iter().filter(|l| *l <= most);
            tries.map(f).find(|c| self.clear(c)).unwrap_or_else(|| f(0.0))
        };
        // out of the card it leaves, faster where a wider one is under it
        let fall = |f: f64| bend(a, Point::new(x, a.y), Point::new(x, top.y - (top.y - a.y) * f), top);
        let fall = [0.3, 0.6].map(fall).into_iter().find(|c| self.clear(c)).unwrap_or_else(|| fall(1.0));
        let (first, last) = (widest(&leave), widest(&arrive));
        let mid = first.p3.x.midpoint(last.p0.x);
        let mut p = BezPath::new();
        p.move_to(a);
        p.curve_to(fall.p1, fall.p2, fall.p3);
        p.curve_to(first.p1, first.p2, first.p3);
        p.curve_to(Point::new(mid, y0), Point::new(mid, y1), last.p0);
        p.curve_to(last.p1, last.p2, b);
        p
    }

    /// Whether `c` runs over no card between its ends, nor close over or
    /// under one.
    fn clear(&self, c: &vello::kurbo::CubicBez) -> bool {
        use vello::kurbo::ParamCurve;
        (1..32)
            .map(|t| c.eval(t as f64 / 32.0))
            .all(|q| !self.cards.iter().any(|k| k.rect.inflate(0.0, 4.0).contains(q)))
    }

    /// The zone of the card at `pt`, else the one whose region holds it.
    pub fn zone_at(&self, doc: &Document, pt: Point) -> Option<(ZoneKind, ZoneId)> {
        let at = self.to_world(pt);
        if let Some(c) = self.cards.iter().rev().find(|c| c.rect.contains(at)) {
            return doc.modules.get(&c.module).map(|m| (c.kind, m.zone));
        }
        self.regions.iter().find(|g| g.rect.contains(pt)).map(|g| (g.kind, g.zone))
    }

    /// Whether `key` of `module` shows as a knob: on its card, or on its
    /// closed group's.
    pub fn is_knob(&self, module: ModuleId, key: &str) -> bool {
        self.cards.iter().any(|c| {
            (c.module == module && c.group.is_none() && crate::face::is_knob(&c.face, key))
                || c.gknobs.iter().any(|(m, k)| *m == module && k.key == key)
        })
    }

    /// The control at `pt` a signal can move: a knob, or a choice of a
    /// module whose choices signals move (see [`mod_knobs`]).
    pub fn moves_at(&self, doc: &Document, pt: Point) -> Option<(ModuleId, &'static str)> {
        match self.hit(pt) {
            PatchHit::Param(m, k) => Some((m, k)),
            PatchHit::Choice(m, k) | PatchHit::Dropdown(m, k) => {
                doc.modules.get(&m).is_some_and(|x| mod_knobs(x).contains(&k)).then_some((m, k))
            }
            _ => None,
        }
    }

    /// The card of `module`.
    pub fn card(&self, module: ModuleId) -> Option<&Card> {
        self.cards.iter().find(|c| c.module == module)
    }

    /// The input port nearest `pt` within grabbing distance (for dropping a
    /// cable).
    pub fn input_near(&self, pt: Point) -> Option<(ModuleId, &'static str)> {
        let pt = self.to_world(pt);
        let grab = PORT_GRAB * 2.0 / self.zoom.min(1.0);
        self.cards
            .iter()
            .flat_map(|c| {
                c.ins
                    .iter()
                    .map(move |(k, p)| (c.module, *k, *p))
                    .chain(c.gports.iter().filter(|q| q.input).map(|q| (q.module, q.key, q.at)))
            })
            .map(|(m, k, p)| (m, k, (p - pt).hypot()))
            .filter(|(_, _, d)| *d <= grab)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(m, k, _)| (m, k))
    }
}

/// Does a cable that ends at `p` go into the left side of card `c`?
fn is_end(c: &Card, p: Point) -> bool {
    (c.rect.x0 - p.x).abs() < 1.0 && c.rect.y0 <= p.y && p.y <= c.rect.y1
}

/// What a module's port carries.
pub fn port_kind(doc: &Document, module: ModuleId, port: &str) -> PortKind {
    doc.modules
        .get(&module)
        .and_then(|m| sat_modules::ports(&m.kind).iter().find(|s| s.key == port))
        .map_or(PortKind::Mod, |s| s.kind)
}

/// The colour of a cable or port.
pub fn port_color(th: &Theme, k: PortKind) -> Rgba {
    match k {
        PortKind::Audio => th.instrument,
        PortKind::Mod => th.modulation,
    }
}

fn port_dot(p: &mut Painter<'_>, th: &Theme, at: Point, col: Rgba, filled: bool) {
    p.circle(at, 5.0, if filled { col } else { th.c.bg_base });
    p.circle_stroke(at, 5.0, 1.5, col);
}

/// The clip a card previews: the selected clip if the module plays in it,
/// otherwise the first clip of its track it plays in.
pub(crate) fn preview_clip(doc: &Document, m: ModuleId, selected: Option<ClipId>) -> Option<ClipId> {
    let track = doc.modules.get(&m).and_then(|md| doc.zones.get(&md.zone)).map(|z| z.track)?;
    if let Some(s) = selected.filter(|s| clip_chain(doc, *s).contains(&m)) {
        return Some(s);
    }
    doc.clips_on(track).find(|c| clip_chain(doc, c.id).contains(&m)).map(|c| c.id)
}

/// The modules that make `clip`'s notes: the sources on in it and whatever
/// is wired into them (note processors, modulators).
pub fn clip_chain(doc: &Document, clip: ClipId) -> Vec<ModuleId> {
    let mut chain: Vec<ModuleId> = sat_modules::clip_sources(doc, clip);
    let mut i = 0;
    while i < chain.len() {
        let to = chain[i];
        for k in doc.cables.values() {
            if k.to.module == to && !chain.contains(&k.from.module) {
                chain.push(k.from.module);
            }
        }
        i += 1;
    }
    chain
}

/// A sampler's waveform, with where notes start and where the loop starts.
fn draw_sound(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, sounds: &sat_disk::Pool, pv: Rect) {
    let c = &th.c;
    p.rect(pv, th.c.bg_well);
    let name = sat_modules::instrument::sound_name(doc, m);
    let peaks = m.audio.and_then(|a| sounds.peaks(a, (pv.width() - 4.0).max(1.0) as usize));
    let small = TextStyle::mono(10.5, c.text_secondary);
    let (Some(_), Some(peaks)) = (name, peaks) else {
        let msg = if name.is_some() { "sound missing" } else { "no sound yet" };
        p.text(pv.center().x, pv.center().y, msg, &small, Align::Center);
        return;
    };
    let wave = Rect::new(pv.x0 + 2.0, pv.y0 + 4.0, pv.x1 - 2.0, pv.y1 - 4.0);
    let (mid, half) = (wave.center().y, wave.height() / 2.0);
    let r = sat_modules::macros::resolved(doc, m);
    let at = |key: &str| r.params.get(key).copied().unwrap_or(0.0) as f64;
    let (start, looped) = (at("start"), at("mode").round() as i32 == 2);
    let col = th.track(doc.tracks.get(&doc.zones[&m.zone].track).map_or(0, |t| t.color.0));
    for (i, (lo, hi)) in peaks.iter().enumerate() {
        let x = wave.x0 + i as f64;
        let a = if (i as f64) < start * peaks.len() as f64 { 0.35 } else { 0.9 };
        let (y0, y1) = (mid - *hi as f64 * half, mid - *lo as f64 * half);
        p.rect(Rect::new(x, y0.min(mid - 0.5), x + 1.0, y1.max(mid + 0.5)), col.alpha(a));
    }
    let mark = |p: &mut Painter<'_>, f: f64, col: Rgba| {
        let x = wave.x0 + f * wave.width();
        p.rect(Rect::new(x - 0.5, wave.y0, x + 0.5, wave.y1), col);
    };
    mark(p, start, c.text_max);
    if looped {
        let lf = at("loop");
        mark(p, lf, c.accent_warning);
        let x = wave.x0 + lf * wave.width();
        p.rect(Rect::new(x, wave.y0, wave.x1, wave.y0 + 2.0), c.accent_warning.alpha(0.8));
    }
}

/// The name of the sound a module plays, and how long it is: a click loads
/// another.
fn draw_load(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, r: Rect) {
    use sat_modules::instrument as ins;
    let c = &th.c;
    p.rect(r, c.bg_field);
    let cy = r.center().y;
    let small = TextStyle::mono(9.5, c.text_secondary);
    let own = m.kind != ins::WAVETABLE || value_of(doc, m, ins::TABLE).round() as usize >= ins::OWN_TABLE;
    let mut room = r.width() - 14.0;
    if let Some(f) = m.audio.filter(|_| own).and_then(|a| doc.audio.get(&a)) {
        let secs = f.frames as f64 / f.rate.max(1) as f64;
        room -= p.text(r.x1 - 7.0, cy, &format!("{secs:.2}s"), &small, Align::Right) + 6.0;
    }
    match ins::sound_name(doc, m).filter(|_| own) {
        Some(n) => p.text_fit(r.x0 + 7.0, cy, n, &TextStyle::mono(10.5, c.text_max), room),
        None => p.text_fit(r.x0 + 7.0, cy, "load a wav", &TextStyle::mono(10.5, c.text_secondary), room),
    };
}

fn value_of(doc: &Document, m: &Module, key: &str) -> f32 {
    crate::face::value(doc, m, key)
}

/// The dots a display's handles show, over what the patch draws there.
fn draw_handles(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, g: crate::face::Graph, r: Rect) {
    for h in crate::display::handles(doc, m, g, r) {
        p.circle(h.at, 3.5, th.c.bg_well);
        p.circle_stroke(h.at, 3.0, 1.25, th.c.text_max);
    }
}

/// A wavetable oscillator's table: its cycles one behind the other, the
/// one at the position (live while it moves) drawn bright.
fn draw_table(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    m: &Module,
    sounds: &sat_disk::Pool,
    live: &LiveMods,
    pv: Rect,
) {
    use sat_modules::instrument as ins;
    let c = &th.c;
    p.rect(pv, th.c.bg_well);
    let r = sat_modules::macros::resolved(doc, m);
    let at = |key: &str| r.params.get(key).copied().unwrap_or(0.0);
    let i = at(ins::TABLE).round().max(0.0) as usize;
    let own = i >= ins::OWN_TABLE;
    let small = TextStyle::mono(10.5, c.text_secondary);
    let table = if own {
        m.audio.and_then(|a| sounds.get(a)).and_then(sat_engine::wavetable_of)
    } else {
        Some(sat_dsp::osc::Wavetable::built_in(i))
    };
    let Some(table) = table else {
        p.text(pv.center().x, pv.center().y, "no sound yet", &small, Align::Center);
        return;
    };
    let moved = live.get(&(m.id, "pos".to_string())).and_then(|v| v.first()).copied();
    let pos = moved.unwrap_or(at("pos"));
    // the back cycles sit up and to the right
    const ROWS: usize = 20;
    let (dx, dy) = (pv.width() * 0.2, pv.height() * 0.45);
    let front = Rect::new(pv.x0 + 8.0, pv.y0 + 6.0 + dy, pv.x1 - 8.0 - dx, pv.y1 - 6.0);
    let line = |p: &mut Painter<'_>, z: f32, w: f64, col: Rgba| {
        let reader = table.at(z, 1.0 / 128.0);
        let (ox, oy) = (dx * z as f64, -dy * z as f64);
        let pts: Vec<Point> = (0..=64)
            .map(|k| {
                let t = k as f32 / 64.0;
                let y = reader.get(t.min(0.9999)).clamp(-1.2, 1.2) as f64;
                let half = front.height() / 2.0;
                Point::new(front.x0 + front.width() * t as f64 + ox, front.center().y - y * half * 0.8 + oy)
            })
            .collect();
        p.polyline(&pts, w, col);
    };
    if table.frames() > 1 {
        for k in (0..ROWS).rev() {
            let z = k as f32 / (ROWS - 1) as f32;
            line(p, z, 1.0, th.tint(16 + ((1.0 - z) * 26.0) as u8));
        }
    }
    line(p, pos, 1.8, c.accent_primary);
}

/// Draws `grid` in `r` and returns its layout.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    grid: ZoneId,
    view: &PatchView,
    selected_clip: Option<ClipId>,
    sounds: &sat_disk::Pool,
    plugins: &PluginViews,
    live: &LiveMods,
    pointer: Point,
    r: Rect,
) -> Option<PatchLayout> {
    let mut l = layout(doc, grid, r, view, selected_clip)?;
    if view.wire.is_none()
        && let Some((port, cable)) = l.cable_at(doc, pointer)
    {
        l.hover = Some(signals::hover(port, cable, pointer, l.canvas));
    }
    let c = &th.c;
    // the selected clip, if this grid is its track's, and what makes its notes
    let focus = shown_clip(doc, l.track, selected_clip).and_then(|id| doc.clips.get(&id));
    let fcol = focus.map(|cl| th.track(cl.color.0));
    let chain = focus.map(|cl| clip_chain(doc, cl.id)).unwrap_or_default();
    let tr = &doc.tracks[&l.track];
    let tcol = th.track(tr.color.0);
    // canvas
    p.rect(l.canvas, th.c.bg_base);
    let mut step = 24.0 * l.zoom;
    while step < 16.0 {
        step *= 2.0;
    }
    let (ox, oy) = (
        l.canvas.x0 - (view.scroll.x * l.zoom).rem_euclid(step),
        l.canvas.y0 - (view.scroll.y * l.zoom).rem_euclid(step),
    );
    let mut y = oy;
    while y < l.canvas.y1 {
        let mut x = ox;
        while x < l.canvas.x1 {
            if x >= l.canvas.x0 && y >= l.canvas.y0 {
                p.rect(Rect::new(x, y, x + 1.0, y + 1.0), th.tint(18));
            }
            x += step;
        }
        y += step;
    }
    // those that feed back are marked at their lowest point
    let back = back_cables(doc, &l.wires);
    // cables under the cards
    zoomed(p, &l, |p| {
        // opened groups: a frame round their modules, the name on a tab
        for f in &l.frames {
            let Some(g) = doc.groups.get(&f.group) else { continue };
            for r in &f.cards {
                p.rect(r.inflate(5.0, 5.0), c.text_max.alpha(0.03));
                p.rrect_stroke(r.inflate(5.0, 5.0), 0.0, 1.0, c.text_secondary.alpha(0.5));
            }
            p.rect(f.label, c.bg_control);
            p.rrect_stroke(f.label.inset(-0.5), 0.0, 1.0, c.border_default);
            let style = TextStyle::mono(11.0, c.text_strong).medium();
            p.text_fit(f.label.x0 + 8.0, f.label.center().y, &g.name, &style, f.close.x0 - f.label.x0 - 12.0);
            icons::draw(p, Icon::ChevronUp, f.close.inset(2.0), c.text_secondary);
        }
        for w in l.wires.iter().filter(|w| back.contains(&w.cable)) {
            let col = port_color(th, w.kind);
            let (c1, c2) = l.loop_round(w);
            p.cable_via(w.from, c1, c2, w.to, 2.0, col, w.kind == PortKind::Mod);
            let mid = Point::new(
                (w.from.x + 3.0 * c1.x + 3.0 * c2.x + w.to.x) / 8.0,
                (w.from.y + 3.0 * c1.y + 3.0 * c2.y + w.to.y) / 8.0,
            );
            p.circle(mid, 8.0, c.bg_surface);
            p.circle_stroke(mid, 8.0, 1.5, col);
            p.text(mid.x, mid.y, "fb", &TextStyle::mono(8.5, col).medium(), Align::Center);
        }
        for (a, b) in &l.thru {
            p.stroke_path(&l.around(*a, *b, (0, 1, a.y)), 2.0, port_color(th, PortKind::Audio));
        }
        for w in l.wires.iter().filter(|w| !back.contains(&w.cable)) {
            let col = port_color(th, w.kind);
            let k = &doc.cables[&w.cable];
            // only the source region's cables follow the selected clip
            let in_source = doc.zones.get(&k.zone).is_some_and(|z| z.kind == ZoneKind::Source);
            match (fcol, chain.is_empty() || !in_source) {
                (Some(fc), false) => {
                    // a source's notes into the instrument count when it plays
                    let into =
                        chain.contains(&k.to.module) || doc.modules.get(&k.to.module).is_some_and(|m| m.zone == k.zone);
                    if into && chain.contains(&k.from.module) {
                        p.cable(w.from, w.to, 3.5, fc.alpha(0.35), false);
                        p.cable(w.from, w.to, 2.0, col, w.kind == PortKind::Mod);
                    } else {
                        p.cable(w.from, w.to, 2.0, col.alpha(0.35), w.kind == PortKind::Mod);
                    }
                }
                _ if crosses(doc, w) => p.stroke_path(&l.around(w.from, w.to, l.lane(doc, w)), 2.0, col),
                _ => p.cable(w.from, w.to, 2.0, col, w.kind == PortKind::Mod),
            }
        }
        // the one whose signal shows, lit up
        if let Some(h) = &l.hover {
            let col = port_color(th, port_kind(doc, h.port.module, &h.port.port));
            let paths: Vec<BezPath> = match h.cable {
                Some(k) => l.wires.iter().filter(|w| w.cable == k).map(|w| l.path_of(doc, w, &back)).collect(),
                None => l.thru.iter().map(|(a, b)| l.around(*a, *b, (0, 1, a.y))).collect(),
            };
            paths.iter().for_each(|path| p.stroke_path(path, 4.0, col));
        }
        if let Some((a, b, k)) = view.wire {
            p.cable(a, b, 2.0, port_color(th, k).alpha(0.8), true);
        }
    });
    zoomed(p, &l, |p| {
        for card in &l.cards {
            let m = &doc.modules[&card.module];
            let sel = view.selected == Some(m.id) || view.picked.contains(&m.id);
            let mine = chain.contains(&m.id);
            let r = card.rect;
            p.rect(r, c.bg_surface);
            let (sw, scol) = match (sel, mine.then_some(fcol).flatten()) {
                (true, _) => (1.5, c.accent_primary),
                (false, Some(fc)) => (1.5, fc),
                _ => (1.0, c.border_default),
            };
            p.rrect_stroke(r.inset(-0.5), 0.0, sw, scol);
            if let Some(fc) = mine.then_some(fcol).flatten() {
                // the clip's colour down the header's left edge
                p.rect(Rect::new(r.x0 + 1.0, r.y0 + 6.0, r.x0 + 4.0, card.header.y1 - 4.0), fc);
            }
            // its colour: a tinted header with a bar along its top
            let zc = kind_color(card.color);
            p.rect(Rect::new(r.x0 + 1.0, r.y0 + 1.0, r.x1 - 1.0, card.header.y1), zc.alpha(0.07));
            p.rect(Rect::new(r.x0, r.y0, r.x1, r.y0 + 2.0), zc.alpha(0.9));
            p.hline(r.x0 + 1.0, r.x1 - 1.0, card.header.y1, c.border_subtle);
            let hy = card.header.center().y;
            if let Some(g) = card.group.and_then(|g| doc.groups.get(&g)) {
                // a closed group: its name, how many modules, its ports
                let size = if l.zoom < COMPACT_BELOW { compact_text(l.zoom) } else { 12.0 };
                let style = TextStyle::mono(size, c.text_max).medium();
                let n = format!("{}", g.members.len());
                let count = TextStyle::mono(size * 0.85, c.text_secondary);
                p.text(r.x1 - 10.0, hy, &n, &count, Align::Right);
                p.text_fit(r.x0 + 12.0, hy, &g.name, &style, r.width() - 48.0);
                if l.zoom >= COMPACT_BELOW {
                    let small = TextStyle::mono(10.0, c.text_secondary);
                    for gp in &card.gports {
                        if gp.input {
                            let w = if card.gports.iter().any(|q| !q.input) {
                                r.width() / 2.0 - 14.0
                            } else {
                                r.width() - 24.0
                            };
                            p.text_fit(r.x0 + 12.0, gp.at.y, &gp.label, &small, w);
                        } else {
                            p.text(r.x1 - 12.0, gp.at.y, &gp.label, &small, Align::Right);
                        }
                    }
                    let cx = crate::face::Ctx { doc, view, live, plugins, macro_color: kind_color(card.kind) };
                    for (m, k) in &card.gknobs {
                        if let Some(md) = doc.modules.get(m) {
                            crate::face::draw(p, th, &cx, md, std::slice::from_ref(k));
                        }
                    }
                    let hint = TextStyle::mono(9.5, c.text_secondary.alpha(0.7));
                    p.text(r.center().x, r.y1 - 12.0, "double-click to open", &hint, Align::Center);
                }
                continue;
            }
            if l.zoom < COMPACT_BELOW {
                // zoomed out: the name, big enough to read, and the ports
                let size = compact_text(l.zoom);
                let sq = size as f64 * 0.4;
                p.rect(Rect::new(r.x0 + 10.0, hy - sq, r.x0 + 10.0 + 2.0 * sq, hy + sq), zc);
                let x = r.x0 + 10.0 + 3.0 * sq;
                p.text_fit(x, hy, &m.name, &TextStyle::mono(size, c.text_max).medium(), r.x1 - 6.0 - x);
                if sat_modules::fx::bypassed(m) {
                    p.rect(Rect::new(r.x0 + 1.0, card.header.y1, r.x1 - 1.0, r.y1 - 1.0), c.bg_surface.alpha(0.6));
                }
                continue;
            }
            p.rect(Rect::new(r.x0 + 10.0, hy - 5.0, r.x0 + 20.0, hy + 5.0), zc);
            let name = TextStyle::mono(12.0, c.text_max).medium();
            if card.plugin {
                // the maker's name for it can be long
                p.text_fit(r.x0 + 28.0, hy, &m.name, &name, card.power.map_or(r.x1 - 10.0, |w| w.x0) - r.x0 - 30.0);
            } else {
                p.text(r.x0 + 28.0, hy, &m.name, &name, Align::Left);
            }
            let kind = sat_modules::label_of(&m.kind);
            let right = card.map.or(card.power).or(card.plays).map_or(r.x1 - 10.0, |pw| pw.x0 - 6.0);
            let shares = card.face.iter().any(|k| k.in_header());
            if kind != m.name && !shares && !card.plugin {
                p.text(right, hy, kind, &TextStyle::mono(10.5, c.text_secondary), Align::Right);
            }
            let off = sat_modules::fx::bypassed(m);
            if let Some(pw) = card.power {
                icons::draw(p, Icon::Power, pw.inset(-3.0), if off { c.text_secondary } else { c.accent_primary });
            }
            // on or off in the selected clip: a dot in its colour, or a ring
            if let (Some(pl), Some(cl)) = (card.plays, focus) {
                let col = th.track(cl.color.0);
                let ctr = pl.center();
                if sat_modules::processes(doc, m.id, cl.id) {
                    p.circle(ctr, 5.0, col);
                } else {
                    p.circle_stroke(ctr, 4.5, 1.5, c.text_secondary);
                }
            }
            let named =
                |side: &[(&str, Point)]| !beside(m) || side.len() > 1 || side.iter().any(|(k, _)| named_port(k));
            for (k, at) in card.outs.iter().filter(|_| named(&card.outs)) {
                p.text(at.x - 12.0, at.y, k, &TextStyle::mono(11.0, c.text_secondary), Align::Right);
            }
            for (k, at) in card.ins.iter().filter(|_| named(&card.ins)) {
                p.text(at.x + 12.0, at.y, k, &TextStyle::mono(11.0, c.text_secondary), Align::Left);
            }
            // a sampler's sound
            if let Some(pv) = card.preview.filter(|_| is_sampler(&m.kind)) {
                draw_sound(p, th, doc, m, sounds, pv);
                draw_handles(p, th, doc, m, crate::face::Graph::Sound, pv);
            }
            // a wavetable's cycles
            if let Some(pv) = card.preview.filter(|_| is_wavetable(&m.kind)) {
                draw_table(p, th, doc, m, sounds, live, pv);
            }
            if let Some(k) = card.face.iter().find(|k| k.ctl == crate::face::Ctl::Load) {
                draw_load(p, th, doc, m, k.rect);
            }
            // a euclid's rings, as they play in the clip
            let dial = |k: &&crate::face::Control| k.ctl == crate::face::Ctl::Graph(crate::face::Graph::Dial);
            if let Some(k) = card.face.iter().find(dial) {
                p.rect(k.rect, c.bg_well);
                let clip = preview_clip(doc, m.id, selected_clip);
                let rings = crate::steps::rings(doc, m, clip, 0, None);
                let d = crate::steps::Dial::new(k.rect, rings.len());
                let col = clip.and_then(|c| doc.clips.get(&c)).map_or(c.accent_warning, |c| th.track(c.color.0));
                crate::steps::draw_dial(p, th, &d, &rings, col, None);
            }
            // what a scope and its like hear, or the notes written on it
            if let Some(pv) = card.preview.filter(|_| m.kind == sat_modules::fx::NOTES) {
                p.clip(pv, |p| crate::quick::draw_notes(p, th, m, None, pv));
            } else if let Some(pv) = card.preview.filter(|_| sat_modules::fx::shows_audio(&m.kind)) {
                let (heard, rate) = live.heard(m.id);
                crate::visual::draw(
                    p,
                    th,
                    &m.kind,
                    heard.filter(|_| !off),
                    rate,
                    &live.memory,
                    crate::visual::key(m.id),
                    pv,
                );
            }
            // a plugin's name and state
            if let Some(pv) = card.preview.filter(|_| is_plugin(&m.kind)) {
                draw_plugin(p, th, m, plugins.get(&m.id), pv, pv.contains(l.to_world(pointer)));
            }
            // the notes a source plays
            let notes = card.face.iter().any(|k| k.ctl == crate::face::Ctl::Graph(crate::face::Graph::Notes));
            if let Some(pv) = card.preview.filter(|_| notes) {
                p.rect(pv, th.c.bg_well);
                let pc = preview_clip(doc, m.id, selected_clip);
                match pc.and_then(|id| doc.clips.get(&id)) {
                    Some(clip) => {
                        // what rolls dice shows the phrase that is heard
                        let heard = live.playing.get(&clip.track).filter(|h| h.0 == clip.id);
                        let notes = sat_modules::effective_notes_at(doc, m.id, clip.id, heard.map_or(0, |h| h.2));
                        let (lo, hi) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
                        let span = (hi.saturating_sub(lo)).max(4) as f64;
                        let len = clip.length.0.max(1) as f64;
                        for n in &notes {
                            let x0 = pv.x0 + 3.0 + n.start.0 as f64 / len * (pv.width() - 6.0);
                            let x1 =
                                (pv.x0 + 3.0 + (n.start.0 + n.len.0) as f64 / len * (pv.width() - 6.0)).max(x0 + 2.0);
                            let y = pv.y1 - 5.0 - (n.pitch.saturating_sub(lo)) as f64 / span * (pv.height() - 10.0);
                            p.rect(Rect::new(x0, y - 1.0, x1 - 0.5, y + 1.0), c.accent_warning.alpha(0.9));
                        }
                    }
                    None => {
                        p.text(
                            pv.center().x,
                            pv.center().y,
                            "not wired",
                            &TextStyle::mono(10.5, c.text_secondary),
                            Align::Center,
                        );
                    }
                }
            }
            // a drum rack's pads: note, sound, level, tune, decay, pan, remove
            if let Some(first) = card.pads.first() {
                let head = TextStyle::mono(9.5, c.text_secondary);
                let hy = first.rect.y0 - PAD_HEAD_H / 2.0 - 1.0;
                p.text(first.note_rect.center().x, hy, "note", &head, Align::Center);
                p.text(first.sound.x0 + 4.0, hy, "sound", &head, Align::Left);
                for (part, kr) in &first.knobs {
                    p.text(kr.center().x, hy, part.spec().label, &head, Align::Center);
                }
            }
            let pads = if card.pads.is_empty() { Vec::new() } else { sat_modules::rack::pads(m) };
            for (i, (row, pad)) in card.pads.iter().zip(&pads).enumerate() {
                p.rect(row.note_rect, c.bg_field);
                let name = sat_modules::euclid::note_name(row.note);
                let txt = TextStyle::mono(11.0, c.text_strong);
                p.text(row.note_rect.center().x, row.note_rect.center().y, &name, &txt, Align::Center);
                p.rect(row.sound, c.bg_control);
                let sy = row.sound.center().y;
                let dot = Rect::new(row.sound.x0 + 6.0, sy - 3.0, row.sound.x0 + 12.0, sy + 3.0);
                // the same colour as the note's row in the step editor
                p.rect(dot, th.track(i as u8));
                p.text(row.sound.x0 + 17.0, sy, pad.name(), &txt, Align::Left);
                for (part, kr) in &row.knobs {
                    let spec = part.spec();
                    let v = pad.get(*part);
                    p.rect(*kr, c.bg_field);
                    if *part == sat_modules::rack::Part::Pan || *part == sat_modules::rack::Part::Tune {
                        // centred: fill from the middle
                        let (a, b) = (kr.x0 + kr.width() * 0.5, kr.x0 + kr.width() * spec.pos(v));
                        p.rect(Rect::new(a.min(b), kr.y0, a.max(b).max(a.min(b) + 1.0), kr.y1), th.tint(18));
                    } else {
                        let fill = Rect::new(kr.x0, kr.y0, kr.x0 + kr.width() * spec.pos(v), kr.y1);
                        p.rect(fill, th.tint(14));
                    }
                    let style = TextStyle::mono(10.0, c.text_strong);
                    p.text(kr.center().x, kr.center().y, &spec.show(v), &style, Align::Center);
                }
                icons::draw(p, Icon::Close, row.remove.inset(-4.0), c.text_secondary);
            }
            if let Some(add) = card.add_pad {
                p.rect(add, c.bg_control);
                icons::draw(p, Icon::Plus, add.inset(-5.0), c.text_strong);
            }
            if !card.face.is_empty() {
                let cx = crate::face::Ctx { doc, view, live, plugins, macro_color: kind_color(l.kind) };
                crate::face::draw(p, th, &cx, m, &card.face);
            }
            draw_mod_list(p, th, doc, view, card);
            // parameters
            for (key, full) in &card.params {
                let full = *full;
                let pr = &value_rect(full);
                p.rect(*pr, c.bg_field);
                let Some(spec) = sat_modules::spec(&m.kind, key) else { continue };
                let v = sat_modules::macros::value(doc, m.id, key).unwrap_or(spec.default);
                let bound = sat_modules::macros::bound(doc, m.id, key).map(|(i, _)| i);
                let mcol = kind_color(l.kind);
                let fill = Rect::new(pr.x0, pr.y0, pr.x0 + pr.width() * spec.pos(v), pr.y1);
                let tint = if bound.is_some() { mcol.alpha(0.16) } else { th.tint(14) };
                p.rect(fill, tint);
                let lw = p.text(
                    pr.x0 + 6.0,
                    pr.center().y,
                    spec.label,
                    &TextStyle::mono(11.0, c.text_secondary),
                    Align::Left,
                );
                if let Some(i) = bound {
                    // which macro drives it
                    let bx = pr.x0 + 10.0 + lw;
                    let badge = Rect::new(bx, pr.y0 + 3.0, bx + 24.0, pr.y1 - 3.0);
                    p.rect(badge, mcol.alpha(0.25));
                    let tag = format!("m{}", i + 1);
                    p.text(badge.center().x, badge.center().y, &tag, &TextStyle::mono(9.5, mcol), Align::Center);
                }
                // modulation over the base, and the live value while it plays
                let now = draw_mods(p, th, doc, view, live, m.id, key, full, spec.pos(v) as f64);
                let (shown, vcol) = match now {
                    Some(pos) => (
                        spec.at(pos as f64),
                        doc.routes_to(m.id, key).next().map_or(c.text_strong, |r| owner_color(th, r.from.module)),
                    ),
                    None => (v, c.text_strong),
                };
                p.text(pr.x1 - 6.0, pr.center().y, &spec.show(shown), &TextStyle::mono(11.0, vcol), Align::Right);
            }
            if sat_modules::fx::bypassed(m) {
                let body = Rect::new(r.x0 + 1.0, card.header.y1 + 1.0, r.x1 - 1.0, r.y1 - 1.0);
                p.rect(body, c.bg_surface.alpha(0.6));
            }
            // source modules that don't play the selected clip step back
            if !chain.is_empty() && !mine && !sel && card.kind == ZoneKind::Source {
                p.rect(r, th.c.bg_base.alpha(0.55));
            }
        }
    });
    // port dots over the cards
    zoomed(p, &l, |p| {
        for card in &l.cards {
            for gp in &card.gports {
                let col = port_color(th, port_kind(doc, gp.module, gp.key));
                let patched = l.wires.iter().any(|w| if gp.input { w.to == gp.at } else { w.from == gp.at });
                port_dot(p, th, gp.at, col, patched);
            }
            let kind = |k: &str| port_kind(doc, card.module, k);
            for (k, at) in &card.outs {
                // an output that modulates knobs counts as patched, with a ring in its colour
                let routed = doc.mod_routes.values().any(|r| r.from.module == card.module && r.from.port == *k);
                port_dot(p, th, *at, port_color(th, kind(k)), routed || l.wires.iter().any(|w| w.from == *at));
                if routed && view.selected == Some(card.module) {
                    p.circle_stroke(*at, 7.5, 1.5, owner_color(th, card.module));
                }
            }
            for (k, at) in &card.ins {
                port_dot(p, th, *at, port_color(th, kind(k)), l.wires.iter().any(|w| w.to == *at));
            }
        }
    });
    p.clip(l.canvas, |p| {
        signals::draw_tiles(p, th, doc, (&l.tiles, l.look.as_ref()), view.look, selected_clip, live, pointer);
        // what the selected module's scopes show already needs no second one
        if let Some(h) = l.hover.as_ref().filter(|h| l.tiles.iter().all(|t| t.port != h.port)) {
            signals::draw_hover(p, th, doc, h, view.look, selected_clip, live);
        }
    });
    if let Some(m) = &l.minimap {
        draw_minimap(p, th, m, l.kind);
    }
    // the corners: which track and clip this is, then tidy and the zoom
    let cy = l.place.center().y;
    let boxed = |p: &mut Painter<'_>, r: Rect| {
        p.rect(r, if r.contains(pointer) { c.bg_hover } else { c.bg_base });
    };
    boxed(p, l.place);
    let mut x = l.place.x0 + 9.0;
    p.rect(Rect::new(x, cy - 4.5, x + 9.0, cy + 4.5), tcol);
    x += 16.0;
    x += p.text(x, cy, &tr.name, &TextStyle::sans(13.0, c.text_max).medium(), Align::Left);
    if let Some(clip) = focus {
        // the patch is the track's; only its notes are the clip's
        x += 10.0 + p.text(x + 10.0, cy, NOTES_OF, &TextStyle::sans(13.0, c.text_secondary), Align::Left);
        let name = clip_label(&clip.name, view.together);
        x += 5.0 + p.text(x + 5.0, cy, &name, &TextStyle::sans(13.0, c.text_primary), Align::Left);
    }
    icons::draw(p, Icon::ChevronDown, Rect::new(x + 7.0, cy - 5.0, x + 17.0, cy + 5.0), c.text_secondary);
    boxed(p, l.tidy);
    icons::draw(p, Icon::Tidy, Rect::from_center_size(l.tidy.center(), (14.0, 14.0)), c.text_strong);
    boxed(p, l.percent);
    let pct = format!("{:.0}%", l.zoom * 100.0);
    p.text(l.percent.center().x, cy, &pct, &TextStyle::mono(11.0, c.text_primary), Align::Center);
    if let (Some(r), Some(name)) = (l.naming, view.naming.as_ref()) {
        p.rect(r, c.bg_surface);
        p.rrect_stroke(r.inset(-0.5), 0.0, 1.0, c.accent_primary);
        let cy = r.center().y;
        p.text(r.x0 + 12.0, cy, "preset", &TextStyle::mono(11.0, c.text_secondary), Align::Left);
        p.text(r.x0 + 70.0, cy, &format!("{name}|"), &TextStyle::mono(13.0, c.text_strong), Align::Left);
    }
    Some(l)
}

/// Draws the card of `module`, alone in `doc`, with its corner at `at`,
/// scaled by `zoom`: how the browser shows a module.
pub fn draw_alone(p: &mut Painter<'_>, th: &Theme, doc: &Document, module: ModuleId, zoom: f64, at: Point) {
    let Some(m) = doc.modules.get(&module) else { return };
    let room = Rect::new(0.0, 0.0, 2000.0, 2000.0);
    let mut scene = vello::Scene::new();
    let (sounds, plugins, live) = (sat_disk::Pool::new(), PluginViews::default(), LiveMods::new());
    let l = {
        let mut p = Painter { scene: &mut scene, fonts: p.fonts };
        draw(
            &mut p,
            th,
            doc,
            m.zone,
            &PatchView::default(),
            None,
            &sounds,
            &plugins,
            &live,
            Point::new(-1.0, -1.0),
            room,
        )
    };
    let Some(r) = l.as_ref().and_then(|l| l.card(module)).map(|c| c.rect) else { return };
    let t = vello::kurbo::Affine::translate(at.to_vec2())
        * vello::kurbo::Affine::scale(zoom)
        * vello::kurbo::Affine::translate(-r.origin().to_vec2());
    let shown = Rect::from_origin_size(at, r.size() * zoom);
    p.clip(shown, |p| p.scene.append(&scene, Some(t)));
}

/// A zone kind's colour.
pub fn kind_color(kind: ZoneKind) -> Rgba {
    match kind {
        ZoneKind::Source => Rgba::hex(0xf0b14a),
        ZoneKind::Instrument => Rgba::hex(0x3b8bd2),
        ZoneKind::Fx => Rgba::hex(0x4fbf86),
    }
}

/// The zone whose colour a module of `kind` on a zone of kind `zone` has: its
/// own, but what only works on notes looks like the other note modules
/// wherever it sits.
pub fn color_zone(kind: &str, zone: ZoneKind) -> ZoneKind {
    if kind == sat_modules::instrument::NOTE_SPLIT { ZoneKind::Source } else { zone }
}

/// The zone a module kind goes in.
pub fn module_zone(kind: &str) -> ZoneKind {
    if sat_modules::SOURCES.iter().any(|(k, _)| *k == kind) {
        ZoneKind::Source
    } else if sat_modules::fx::is_fx(kind) {
        ZoneKind::Fx
    } else {
        ZoneKind::Instrument
    }
}

/// Cables back to an earlier module (or into their own module) feed back a
/// sample late, and so do cables back from the track's fx, a block late:
/// they loop round below the cards.
fn back_cables(doc: &Document, wires: &[Wire]) -> Vec<CableId> {
    let mut zones: Vec<ZoneId> = Vec::new();
    for w in wires {
        // one pulled since the wires were laid out has no zone
        let Some(z) = doc.cables.get(&w.cable).map(|k| k.zone) else { continue };
        if !zones.contains(&z) {
            zones.push(z);
        }
    }
    zones
        .into_iter()
        .flat_map(|z| sat_modules::feedback_cables(doc, z).into_iter().chain(sat_modules::backward_cables(doc, z)))
        .collect()
}

/// Whether a cable takes sound on into another zone.
fn crosses(doc: &Document, w: &Wire) -> bool {
    let Some(k) = doc.cables.get(&w.cable) else { return false };
    w.kind == PortKind::Audio && doc.modules.get(&k.from.module).is_some_and(|m| m.zone != k.zone)
}

/// The control points of a feedback cable from `a` (an output) back to
/// `b` (an input to its left): out to the right, down and round with its
/// lowest point at `floor`, into the input from the left.
fn feedback_controls(a: Point, b: Point, floor: f64) -> (Point, Point) {
    // a cubic's middle sits at (a + 3 c1 + 3 c2 + b) / 8
    let below = (floor - (a.y + b.y) / 8.0) / 0.75;
    (Point::new(a.x + 90.0, below), Point::new(b.x - 90.0, below))
}

/// Draws `f` in canvas space: scaled by the zoom about the canvas's top
/// left, clipped to the canvas.
fn zoomed(p: &mut Painter<'_>, l: &PatchLayout, f: impl FnOnce(&mut Painter<'_>)) {
    if l.zoom == 1.0 {
        return p.clip(l.canvas, f);
    }
    let mut scene = vello::Scene::new();
    f(&mut Painter { scene: &mut scene, fonts: p.fonts });
    let o = l.canvas.origin().to_vec2();
    let t =
        vello::kurbo::Affine::translate(o) * vello::kurbo::Affine::scale(l.zoom) * vello::kurbo::Affine::translate(-o);
    p.clip(l.canvas, |p| p.scene.append(&scene, Some(t)));
}

fn draw_minimap(p: &mut Painter<'_>, th: &Theme, m: &Minimap, focus: ZoneKind) {
    let c = &th.c;
    let frame = m.rect.inflate(4.0, 4.0);
    p.rect(frame, c.bg_surface.alpha(0.92));
    p.rect_stroke_px(frame, c.border_default);
    p.clip(m.rect, |p| {
        for (k, r) in &m.regions {
            let col = kind_color(*k);
            p.rect(*r, col.alpha(if *k == focus { 0.06 } else { 0.025 }));
            p.vline(r.x1, r.y0, r.y1, c.border_subtle);
        }
        for (k, r) in &m.cards {
            p.rect(*r, kind_color(*k).alpha(0.55));
        }
    });
    p.rect(m.view, th.tint(10));
    p.rect_stroke_px(m.view, c.text_secondary);
}

/// A plugin module's strip: opens the plugin's window, or says how it is.
fn draw_plugin(p: &mut Painter<'_>, th: &Theme, m: &Module, view: Option<&PluginView>, r: Rect, hot: bool) {
    let c = &th.c;
    let state = view.map(|v| &v.state);
    let (text, col) = match (m.plugin.is_some(), state) {
        (false, _) => ("no plugin: pick one".to_string(), c.text_secondary),
        (true, None | Some(PluginState::Loading)) => ("loading".to_string(), c.text_secondary),
        (_, Some(PluginState::Running)) => {
            // the header says its name, unless it was given another
            let v = view.expect("it has a state");
            let name = if v.name.eq_ignore_ascii_case(&m.name) { "window" } else { v.name.as_str() };
            (name.to_string(), if v.open { c.text_max } else { c.text_strong })
        }
        (_, Some(PluginState::Crashed)) => ("crashed: start it again".to_string(), c.accent_danger),
        (_, Some(PluginState::Hung)) => ("not responding: start it again".to_string(), c.accent_danger),
        (_, Some(PluginState::Failed(e))) => (e.clone(), c.accent_danger),
    };
    let window = view.is_some_and(|v| v.window && v.state == PluginState::Running);
    let open = view.is_some_and(|v| v.open);
    p.rect(
        r,
        if open {
            c.bg_control
        } else if hot {
            c.bg_hover
        } else {
            c.bg_field
        },
    );
    let room = r.width() - if window { 32.0 } else { 14.0 };
    p.text_fit(r.x0 + 7.0, r.center().y, &text, &TextStyle::mono(10.5, col), room);
    if window {
        let at = Point::new(r.x1 - 12.0, r.center().y);
        let ink = if open { c.accent_primary } else { c.text_secondary };
        icons::draw(p, Icon::Expand, Rect::from_center_size(at, (12.0, 12.0)), ink);
    }
}

#[cfg(test)]
mod cable_tests {
    use super::*;
    use vello::kurbo::{ParamCurve, PathSeg};

    /// Every cable into the effects of a tidied patch curves all the way,
    /// with no corner, and runs over no card.
    #[test]
    fn sound_curves_into_the_effects_clear_of_the_cards() {
        let mut doc = crate::demo::demo().doc;
        let tracks: Vec<TrackId> = doc.tracks.keys().copied().collect();
        let mut back_left = 0;
        for track in tracks {
            for op in tidy(&doc, track) {
                sat_doc::apply(&mut doc, op).unwrap();
            }
            let Some((_, zone)) = grid_kinds(&doc, track).into_iter().next() else { continue };
            let room = Rect::new(0.0, 0.0, 1200.0, 600.0);
            let l = layout(&doc, zone, room, &PatchView::default(), None).unwrap();
            let cabled = l.wires.iter().filter(|w| crosses(&doc, w)).map(|w| (w.from, w.to, l.lane(&doc, w)));
            for (a, b, lane) in cabled.chain(l.thru.iter().map(|(a, b)| (*a, *b, (0, 1, a.y)))) {
                back_left += usize::from(b.x < a.x);
                let segs: Vec<PathSeg> = l.around(a, b, lane).segments().collect();
                let mut way: Option<Vec2> = None;
                for s in &segs {
                    let PathSeg::Cubic(c) = s else { panic!("a straight piece") };
                    let (from, to) = ((c.p1 - c.p0).normalize(), (c.p3 - c.p2).normalize());
                    assert!(way.is_none_or(|w| w.dot(from) > 0.999), "a corner at {:?}", c.p0);
                    way = Some(to);
                    for q in (1..50).map(|t| c.eval(t as f64 / 50.0)) {
                        assert!(!l.cards.iter().any(|k| k.rect.contains(q)), "over a card at {q:?}");
                    }
                }
            }
        }
        assert!(back_left > 0, "the demo has effects under its instruments");
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;

    #[test]
    fn a_clips_chain_is_what_plays_in_it() {
        let demo = crate::fixture::fixture();
        let doc = &demo.doc;
        let clip = |name: &str| doc.clips.values().find(|c| c.name == name).unwrap().id;
        let module = |name: &str| doc.modules.values().find(|m| m.name == name).unwrap().id;
        assert_eq!(clip_chain(doc, clip("chords")), vec![module("chord builder")]);
        let pads = clip_chain(doc, clip("pads"));
        assert_eq!(pads.len(), 1);
        assert!(!pads.contains(&module("chord builder")));
    }
}
