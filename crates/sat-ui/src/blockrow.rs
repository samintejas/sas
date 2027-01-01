//! The rows of modules under a track: blocks that say where a module works
//! ([`sat_doc::Module::row`]), drawn over the track's regions, and the edits
//! made to them by hand. A block belongs to a region; on the timeline it is
//! there each time the region comes round.

use std::collections::BTreeMap;

use im::Vector;
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Block, Clip, ClipId, Document, Module, ModuleId, Op, Placement, PlacementId, TrackId, ZoneKind};
use sat_dsp::Shape;
use sat_modules::blocks;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::arrange::{ArrangeLayout, ArrangeState, EDGE_GRAB};
use crate::paint::{Painter, TextStyle};

/// A block on the timeline: which one it is, and the time round its region
/// it was picked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockAt {
    /// The module it enables.
    pub module: ModuleId,
    /// The region it is in, on the timeline.
    pub placement: PlacementId,
    /// That region's clip.
    pub clip: ClipId,
    /// Where on the timeline this time round the clip starts.
    pub origin: Ticks,
    /// Where the block starts in the clip.
    pub start: Ticks,
}

impl BlockAt {
    /// Is it the same block as `o`, whichever time round?
    pub fn same(&self, o: &BlockAt) -> bool {
        (self.module, self.clip, self.start) == (o.module, o.clip, o.start)
    }

    /// The block itself.
    pub fn block(&self, doc: &Document) -> Option<Block> {
        doc.clips.get(&self.clip)?.blocks.get(&self.module)?.iter().find(|b| b.start == self.start).copied()
    }

    /// Where it is on the timeline.
    pub fn span(&self, doc: &Document) -> Option<(Ticks, Ticks)> {
        let b = self.block(doc)?;
        Some((self.origin + b.start, self.origin + b.end()))
    }
}

/// A block on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockBox {
    /// Which one.
    pub at: BlockAt,
    /// Where it shows: the part its region plays.
    pub rect: Rect,
    /// Its left and right edge show (the region does not cut them off).
    pub edges: (bool, bool),
}

/// A region's stretch of a module row on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionBox {
    /// The row's module.
    pub module: ModuleId,
    /// The region.
    pub placement: PlacementId,
    /// Where it is.
    pub rect: Rect,
}

/// The modules of `track` with a row, in the order of the patch: note
/// modules, then the instrument's, then effects, each from the left.
pub fn rows(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    let Some(t) = doc.tracks.get(&track).filter(|t| t.kind.has_clips()) else { return Vec::new() };
    let mut out = Vec::new();
    for z in t.source_zone.into_iter().chain(t.instrument_zone).chain(t.fx_zones.iter().copied()) {
        let mut v: Vec<&Module> = doc.modules_on(z).filter(|m| m.row).collect();
        v.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
        out.extend(v.iter().map(|m| m.id));
    }
    out
}

/// Can the row of `module` go, so that it is always on? Not while it is one
/// of several note makers, which are told apart by their blocks.
pub fn can_close(doc: &Document, module: ModuleId) -> bool {
    let track = doc.modules.get(&module).and_then(|m| doc.zones.get(&m.zone)).map(|z| z.track);
    track.is_some_and(|t| {
        let makers = blocks::makers(doc, t);
        makers.len() < 2 || !makers.contains(&module)
    })
}

/// Ops of the rows button of `module`: a row with a block over every region,
/// or none any more.
pub fn toggle(doc: &Document, module: ModuleId) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    if m.row {
        return if can_close(doc, module) { vec![Op::SetRow { module, on: false }] } else { Vec::new() };
    }
    match doc.zones.get(&m.zone) {
        Some(z) if blocks::can_row(doc, module) => blocks::row_ops(doc, z.track, module),
        _ => Vec::new(),
    }
}

/// Do blocks of `module` bring what it plays along (its notes)? Those of a
/// modulator or an effect count from their own left edge.
fn has_notes(doc: &Document, module: ModuleId) -> bool {
    doc.modules.get(&module).is_some_and(|m| blocks::is_note_module(doc, m))
}

/// The times round `p`'s clip that it plays: where on the timeline each
/// starts.
fn rounds(c: &Clip, p: &Placement) -> impl Iterator<Item = Ticks> + use<> {
    let (len, first) = (c.length.0.max(1), p.start.0 - p.offset.0);
    let ks =
        if c.looped { p.offset.0.div_euclid(len)..(p.offset.0 + p.length.0 + len - 1).div_euclid(len) } else { 0..1 };
    ks.map(move |k| Ticks(first + k * len))
}

/// Puts `b` among `v`, cutting away what it covers.
fn insert(v: &mut Vec<Block>, b: Block) {
    let cut = |x: &Block, a: Ticks, z: Ticks| {
        (a < z).then(|| Block { start: a, len: Ticks(z.0 - a.0), from: Ticks(x.from.0 + a.0 - x.start.0) })
    };
    let old = std::mem::take(v);
    for x in old {
        if x.end() <= b.start || x.start >= b.end() {
            v.push(x);
        } else {
            v.extend(cut(&x, x.start, b.start));
            v.extend(cut(&x, b.end(), x.end()));
        }
    }
    v.push(b);
    v.sort_by_key(|b| b.start);
}

/// Joins the blocks of a note module that touch and go on with the same
/// notes.
fn join(v: &mut Vec<Block>) {
    v.dedup_by(|b, a| {
        let on = a.end() == b.start && a.from.0 - a.start.0 == b.from.0 - b.start.0;
        if on {
            a.len.0 += b.len.0;
        }
        on
    });
}

/// What a new block plays.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Plays {
    /// What the module has at that place in each region.
    There,
    /// From here in what it plays.
    From(Ticks),
}

/// The blocks of a track while they are edited, always from the song as it
/// was when the edit began.
struct Edit<'a> {
    doc: &'a Document,
    track: TrackId,
    sets: BTreeMap<(ClipId, ModuleId), Vec<Block>>,
}

impl<'a> Edit<'a> {
    fn new(doc: &'a Document, track: TrackId) -> Edit<'a> {
        let sets = doc
            .clips_on(track)
            .flat_map(|c| c.blocks.iter().map(|(m, v)| ((c.id, *m), v.iter().copied().collect())))
            .collect();
        Edit { doc, track, sets }
    }

    fn remove(&mut self, at: &BlockAt) {
        if let Some(v) = self.sets.get_mut(&(at.clip, at.module)) {
            v.retain(|b| b.start != at.start);
        }
    }

    /// Puts a block of `module` over `a..z` of the timeline, in the regions
    /// that are there; the blocks it became. In the region `home` it may
    /// reach past what the region shows of its clip.
    fn place(
        &mut self,
        module: ModuleId,
        (a, z): (Ticks, Ticks),
        plays: Plays,
        home: Option<PlacementId>,
    ) -> Vec<BlockAt> {
        let notes = has_notes(self.doc, module);
        let from = |t: Ticks, clip: Ticks| match plays {
            Plays::There if notes => clip,
            Plays::There => Ticks(t.0 - a.0),
            Plays::From(f) => Ticks(f.0 + t.0 - a.0),
        };
        let mut out = Vec::new();
        let here = |p: &&Placement| self.doc.clips.get(&p.clip).is_some_and(|c| c.track == self.track && !c.is_auto());
        let mut all: Vec<&Placement> = self.doc.placements.values().filter(here).collect();
        all.sort_by_key(|p| (Some(p.id) != home, p.start, p.id));
        for p in all {
            let c = &self.doc.clips[&p.clip];
            if notes && !blocks::plays_notes(c) {
                continue;
            }
            let own = home == Some(p.id);
            let (lo, hi) = (a.max(p.start), z.min(p.start + p.length));
            if lo >= hi {
                continue;
            }
            // (no more than once round)
            let mut left = c.length.0;
            for origin in rounds(c, p) {
                let end = origin + c.length;
                let (x, y) = (lo.max(origin), hi.min(end));
                if x >= y || left <= 0 {
                    continue;
                }
                let x0 = if own && x == p.start { a.max(origin) } else { x };
                let y0 = if own && y == p.start + p.length { z.min(end) } else { y };
                left -= y0.0 - x0.0;
                let b = Block { start: x0 - origin, len: y0 - x0, from: from(x0, x0 - origin) };
                insert(self.sets.entry((c.id, module)).or_default(), b);
                out.push(BlockAt { module, placement: p.id, clip: c.id, origin, start: b.start });
                if own {
                    break;
                }
            }
        }
        out
    }

    /// Ops that take `now` to these blocks, and `made` as they then are.
    fn finish(mut self, now: &Document, made: Vec<BlockAt>) -> (Vec<Op>, Vec<BlockAt>) {
        for ((_, m), v) in &mut self.sets {
            if has_notes(self.doc, *m) {
                join(v);
            }
        }
        let mut out: Vec<BlockAt> = made
            .into_iter()
            .filter_map(|at| {
                let v = self.sets.get(&(at.clip, at.module))?;
                let b = v.iter().find(|b| b.has(at.start))?;
                Some(BlockAt { start: b.start, ..at })
            })
            .collect();
        out.sort();
        out.dedup_by(|a, b| a.same(b));
        let ops = self.sets.iter().filter_map(|((clip, module), v)| {
            let had = now.clips.get(clip)?.blocks.get(module);
            let same = had.map_or(v.is_empty(), |h| h.iter().eq(v.iter()));
            (!same).then(|| Op::SetBlocks {
                clip: *clip,
                module: *module,
                blocks: v.iter().copied().collect::<Vector<_>>(),
            })
        });
        (ops.collect(), out)
    }
}

/// What a block edit gives: the ops, and the blocks to select.
pub type Edited = (Vec<Op>, Vec<BlockAt>);

fn track_of(doc: &Document, module: ModuleId) -> Option<TrackId> {
    doc.modules.get(&module).and_then(|m| doc.zones.get(&m.zone)).map(|z| z.track)
}

/// The region `p` is in at `t`, if it plays there.
fn plays_at(doc: &Document, p: PlacementId, t: Ticks) -> Option<PlacementId> {
    doc.placements.get(&p).filter(|p| p.start <= t && t < p.start + p.length).map(|p| p.id)
}

/// A new block of `module` over `a..z` of the timeline, in the regions that
/// are there. `from` is the song before the edit, `now` as it is.
pub fn draw_ops(from: &Document, now: &Document, module: ModuleId, a: Ticks, z: Ticks) -> Edited {
    let Some(track) = track_of(from, module).filter(|_| a < z) else { return Default::default() };
    let mut e = Edit::new(from, track);
    let made = e.place(module, (a, z), Plays::There, None);
    e.finish(now, made)
}

/// `sel` moved by `delta` (as copies, with `copy`): each block takes what it
/// plays along, and is cut where the track has no region. `None` when one
/// would be left with nothing.
pub fn move_ops(from: &Document, now: &Document, sel: &[BlockAt], delta: i64, copy: bool) -> Option<Edited> {
    let track = track_of(from, sel.first()?.module)?;
    let first = sel.iter().filter_map(|s| s.span(from)).map(|(a, _)| a.0).min()?;
    let delta = delta.max(-first);
    let mut e = Edit::new(from, track);
    let items: Vec<(BlockAt, Block)> = sel.iter().filter_map(|s| Some((*s, s.block(from)?))).collect();
    if !copy {
        items.iter().for_each(|(s, _)| e.remove(s));
    }
    let mut made = Vec::new();
    for (s, b) in items {
        let a = Ticks(s.origin.0 + b.start.0 + delta);
        let home = plays_at(from, s.placement, a);
        let new = e.place(s.module, (a, a + b.len), Plays::From(b.from), home);
        if new.is_empty() {
            return None;
        }
        made.extend(new);
    }
    Some(e.finish(now, made))
}

/// `at` with an edge moved by `delta`, on the grid of `snap`. The notes of a
/// block stay where they are; an LFO starts at its new left edge.
pub fn trim_ops(
    from: &Document,
    now: &Document,
    at: &BlockAt,
    right: bool,
    delta: i64,
    snap: Option<Ticks>,
) -> Option<Edited> {
    let b = at.block(from)?;
    let (a, z) = at.span(from)?;
    let round = |t: Ticks| crate::song::snap_round(from, Ticks(t.0 + delta), snap).max(Ticks::ZERO);
    let min = crate::song::snap_len(from, a, snap).0.min(b.len.0);
    let (a1, z1) = if right { (a, Ticks(round(z).0.max(a.0 + min))) } else { (Ticks(round(a).0.min(z.0 - min)), z) };
    let starts = if has_notes(from, at.module) { Ticks(b.from.0 + a1.0 - a.0) } else { b.from };
    let mut e = Edit::new(from, track_of(from, at.module)?);
    e.remove(at);
    let made = e.place(at.module, (a1, z1), Plays::From(starts), Some(at.placement));
    (!made.is_empty()).then(|| e.finish(now, made))
}

/// Ops that take `sel` away.
pub fn remove_ops(doc: &Document, sel: &[BlockAt]) -> Vec<Op> {
    let Some(track) = sel.first().and_then(|s| track_of(doc, s.module)) else { return Vec::new() };
    let mut e = Edit::new(doc, track);
    sel.iter().for_each(|s| e.remove(s));
    e.finish(doc, Vec::new()).0
}

/// `sel` cut at `t` of the timeline; both sides play what they did.
pub fn split_ops(doc: &Document, sel: &[BlockAt], t: Ticks) -> Edited {
    let Some(track) = sel.first().and_then(|s| track_of(doc, s.module)) else { return Default::default() };
    let mut e = Edit::new(doc, track);
    let mut made = Vec::new();
    for s in sel {
        let Some(b) = s.block(doc) else { continue };
        let at = t - s.origin;
        if b.start < at && at < b.end() {
            let d = at - b.start;
            let rest = Block { start: at, len: b.len - d, from: b.from + d };
            insert(e.sets.entry((s.clip, s.module)).or_default(), rest);
            made.push(BlockAt { start: at, ..*s });
        }
    }
    // (finishing would join notes that go on)
    let ops = e.sets.iter().filter(|((c, m), _)| made.iter().any(|x| (x.clip, x.module) == (*c, *m)));
    let set = |((clip, module), v): (&(ClipId, ModuleId), &Vec<Block>)| Op::SetBlocks {
        clip: *clip,
        module: *module,
        blocks: v.iter().copied().collect(),
    };
    (ops.map(set).collect(), made)
}

/// The stretch without a block around `t` in the region there, on the
/// timeline: what a double-click fills.
pub fn gap_at(doc: &Document, module: ModuleId, t: Ticks) -> Option<(Ticks, Ticks)> {
    let track = track_of(doc, module)?;
    let notes = has_notes(doc, module);
    let p = doc.placements.values().find(|p| {
        let c = doc.clips.get(&p.clip).filter(|c| c.track == track && !c.is_auto());
        c.is_some_and(|c| !notes || blocks::plays_notes(c)) && p.start <= t && t < p.start + p.length
    })?;
    let c = &doc.clips[&p.clip];
    let o = rounds(c, p).filter(|o| *o <= t).last()?;
    let (mut a, mut z) = (o.max(p.start), (o + c.length).min(p.start + p.length));
    for b in c.blocks.get(&module).into_iter().flatten() {
        let (x, y) = (o + b.start, o + b.end());
        if x <= t && t < y {
            return None;
        }
        if y <= t {
            a = a.max(y);
        } else {
            z = z.min(x);
        }
    }
    (a < z).then_some((a, z))
}

/// Copied blocks: the module of each, how far after the first it starts and
/// what it was.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlockClipboard(Vec<(ModuleId, Ticks, Block)>);

impl BlockClipboard {
    /// Copies `sel`.
    pub fn of(doc: &Document, sel: &[BlockAt]) -> BlockClipboard {
        let all: Vec<_> = sel.iter().filter_map(|s| Some((s.module, s.span(doc)?.0, s.block(doc)?))).collect();
        let first = all.iter().map(|x| x.1).min().unwrap_or(Ticks::ZERO);
        BlockClipboard(all.into_iter().map(|(m, a, b)| (m, a - first, b)).collect())
    }

    /// Nothing copied?
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Ops that paste it at `at`, in the rows it came from.
    pub fn paste(&self, doc: &Document, at: Ticks) -> Edited {
        let Some(track) = self.0.first().and_then(|x| track_of(doc, x.0)) else { return Default::default() };
        let mut e = Edit::new(doc, track);
        let mut made = Vec::new();
        for (m, off, b) in &self.0 {
            if doc.modules.get(m).is_some_and(|x| x.row) && track_of(doc, *m) == Some(track) {
                let a = at + *off;
                made.extend(e.place(*m, (a, a + b.len), Plays::From(b.from), None));
            }
        }
        e.finish(doc, made)
    }
}

/// The regions and blocks in the row of `module` (its timeline part `row`).
pub(crate) fn boxes(
    doc: &Document,
    l: &ArrangeLayout,
    track: TrackId,
    module: ModuleId,
    row: Rect,
) -> (Vec<RegionBox>, Vec<BlockBox>) {
    let (mut regions, mut out) = (Vec::new(), Vec::new());
    let notes = has_notes(doc, module);
    for p in doc.placements.values() {
        let Some(c) = doc.clips.get(&p.clip).filter(|c| c.track == track && !c.is_auto()) else { continue };
        if notes && !blocks::plays_notes(c) {
            continue;
        }
        let (a, z) = (p.start, p.start + p.length);
        let rect = Rect::new(l.x_of(a), row.y0, (l.x_of(z) - 1.0).max(l.x_of(a) + 1.0), row.y1);
        if rect.x1 <= row.x0 || rect.x0 >= row.x1 {
            continue;
        }
        regions.push(RegionBox { module, placement: p.id, rect });
        let Some(v) = c.blocks.get(&module) else { continue };
        for origin in rounds(c, p) {
            for b in v {
                let (x, y) = (origin + b.start, origin + b.end());
                let (x0, x1) = (l.x_of(x.max(a)), l.x_of(y.min(z)));
                if x.max(a) >= y.min(z) || x1 <= row.x0 || x0 >= row.x1 {
                    continue;
                }
                let at = BlockAt { module, placement: p.id, clip: c.id, origin, start: b.start };
                let rect = Rect::new(x0, row.y0 + 2.0, (x1 - 1.0).max(x0 + 1.0), row.y1 - 2.0);
                out.push(BlockBox { at, rect, edges: (x >= a, y <= z) });
            }
        }
    }
    (regions, out)
}

/// What part of a block a press at `x` grabs: its left (`Some(false)`) or
/// right edge, or all of it.
pub(crate) fn edge_at(b: &BlockBox, x: f64) -> Option<bool> {
    let grab = (b.rect.width() / 4.0).min(EDGE_GRAB);
    match b.edges {
        (true, _) if x <= b.rect.x0 + grab => Some(false),
        (_, true) if x >= b.rect.x1 - grab => Some(true),
        _ => None,
    }
}

/// Draws the row of `module` in `r`: where the track has regions, and the
/// blocks, each with a picture of what the module does there.
pub(crate) fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    st: &ArrangeState,
    l: &ArrangeLayout,
    module: ModuleId,
) {
    let Some(m) = doc.modules.get(&module) else { return };
    let Some(t) = doc.zones.get(&m.zone).and_then(|z| doc.tracks.get(&z.track)) else { return };
    let c = &th.c;
    let muted = t.mixer.mute;
    for g in l.regions.iter().filter(|g| g.module == module) {
        let Some(clip) = doc.placements.get(&g.placement).and_then(|p| doc.clips.get(&p.clip)) else { continue };
        p.rect(g.rect, th.track(clip.color.0).mix(c.bg_surface, 0.13));
    }
    for b in l.blocks.iter().filter(|b| b.at.module == module) {
        let Some(clip) = doc.clips.get(&b.at.clip) else { continue };
        let col = th.track(clip.color.0);
        let col = if muted { col.mix(th.grey(0x33), 0.45) } else { col };
        let on = st.blocks.iter().any(|s| s.same(&b.at));
        let (fill, ink) = if on { (c.text_max, c.bg_base) } else { (col.mix(c.bg_surface, 0.45), c.text_max) };
        p.rect(b.rect, fill);
        if b.edges.0 {
            p.rect(Rect::new(b.rect.x0, b.rect.y0, b.rect.x0 + 2.0, b.rect.y1), if on { ink.alpha(0.5) } else { col });
        }
        let seen = b.rect.intersect(Rect::new(l.timeline.x0, b.rect.y0, l.timeline.x1, b.rect.y1));
        if seen.width() > 3.0 {
            p.clip(seen, |p| picture(p, doc, l, m, b, seen, ink));
        }
    }
}

/// What `m` does in block `b`: its notes, an LFO's wave, or its name.
fn picture(p: &mut Painter<'_>, doc: &Document, l: &ArrangeLayout, m: &Module, b: &BlockBox, seen: Rect, ink: Rgba) {
    let zone = doc.zones.get(&m.zone).map(|z| z.kind);
    let Some(pl) = doc.placements.get(&b.at.placement) else { return };
    let Some(block) = b.at.block(doc) else { return };
    let Some(c) = doc.clips.get(&b.at.clip) else { return };
    if zone == Some(ZoneKind::Source) {
        let first = sat_modules::dice::first_pass(doc, pl);
        let cycle = first + ((b.at.origin.0 - (pl.start.0 - pl.offset.0)) / c.length.0.max(1)).max(0) as u64;
        let notes = sat_modules::effective_notes_at(doc, m.id, c.id, cycle);
        let notes: Vec<_> = notes.iter().filter(|n| block.has(n.start)).collect();
        let (lo, hi) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
        let span = hi.saturating_sub(lo).max(6) as f64;
        let (top, h) = (b.rect.y0 + 3.0, b.rect.height() - 8.0);
        for n in notes {
            let (x0, x1) = (l.x_of(b.at.origin + n.start), l.x_of(b.at.origin + n.start + n.len));
            if x1 < seen.x0 || x0 > seen.x1 {
                continue;
            }
            let y = top + h * (1.0 - (n.pitch - lo) as f64 / span);
            p.rect(Rect::new(x0, y, (x1 - 0.5).max(x0 + 1.5), y + 2.0), ink.alpha(0.9));
        }
        return;
    }
    let bpm = doc.base_value(&sat_doc::ParamTarget::Tempo).unwrap_or(120.0).max(1.0) as f64;
    let turn = bpm / 60.0 * PPQ as f64 / crate::display::rate(doc, m).max(1e-3);
    if m.kind == sat_modules::instrument::LFO && turn * (l.x_of(Ticks(PPQ)) - l.x_of(Ticks::ZERO)) / PPQ as f64 >= 5.0 {
        let wave = Shape::from_index(m.params.get("wave").copied().unwrap_or(0.0));
        let origin = b.at.origin.0 + block.start.0 - block.from.0;
        let (mid, amp) = (b.rect.center().y, b.rect.height() / 2.0 - 4.0);
        let pts: Vec<Point> = (0..=(seen.width() / 1.5) as usize)
            .map(|i| {
                let x = seen.x0 + i as f64 * 1.5;
                let t = ((l.tick_at_f(x) - origin as f64) / turn).rem_euclid(1.0);
                Point::new(x, mid - wave.smooth(t as f32, 0.0, 0.5) as f64 * amp)
            })
            .collect();
        return p.polyline(&pts, 1.25, ink);
    }
    p.text_fit(seen.x0 + 6.0, seen.center().y, &m.name, &TextStyle::sans(11.0, ink), seen.width() - 9.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::History;
    use sat_modules::{PIANO_ROLL, TURING};

    const BAR: i64 = PPQ * 4;

    /// A track with a piano roll and a turing, a one-shot region on bars
    /// 1-4, a looping 2-bar one on bars 5-8, and nothing after.
    struct Song {
        h: History,
        roll: ModuleId,
        turing: ModuleId,
        a: ClipId,
        b: ClipId,
    }

    fn song() -> Song {
        let mut h = History::new(Document::new(3), 50);
        let (track, zone) = (TrackId::new(), sat_doc::ZoneId::new());
        let add = Op::AddTrack {
            id: track,
            kind: sat_doc::TrackKind::Track,
            name: "t".into(),
            color: sat_doc::Color(0),
            parent: None,
            index: 0,
            grids: sat_doc::NewZones {
                source: Some(zone),
                instrument: Some(sat_doc::ZoneId::new()),
                fx: sat_doc::ZoneId::new(),
            },
        };
        h.apply("track", [add]).unwrap();
        let (roll, op) = sat_modules::add_module(h.doc(), zone, PIANO_ROLL, (0.0, 0.0));
        h.apply("roll", [op]).unwrap();
        let (turing, op) = sat_modules::add_module(h.doc(), zone, TURING, (0.0, 200.0));
        h.apply("turing", [op]).unwrap();
        let (a, b) = (ClipId::new(), ClipId::new());
        for (id, bars, looped, start) in [(a, 4, false, 0), (b, 2, true, 4)] {
            let add = Op::AddClip {
                id,
                track,
                name: "r".into(),
                color: sat_doc::Color(0),
                length: Ticks(BAR * bars),
                looped,
                seed: 1,
            };
            let at = Op::AddPlacement {
                id: PlacementId::new(),
                clip: id,
                start: Ticks(BAR * start),
                offset: Ticks::ZERO,
                length: Ticks(BAR * 4),
            };
            h.apply("region", [add, at]).unwrap();
        }
        for module in [roll, turing] {
            h.apply("row", [Op::SetRow { module, on: true }]).unwrap();
        }
        Song { h, roll, turing, a, b }
    }

    impl Song {
        /// The blocks of `m` in `c`, in bars: start, end, from.
        fn bars(&self, m: ModuleId, c: ClipId) -> Vec<(f64, f64, f64)> {
            let f = |t: Ticks| t.0 as f64 / BAR as f64;
            let v = self.h.doc().clips[&c].blocks.get(&m);
            v.into_iter().flatten().map(|b| (f(b.start), f(b.end()), f(b.from))).collect()
        }

        fn run(&mut self, e: Edited) -> Vec<BlockAt> {
            self.h.apply("blocks", e.0).unwrap();
            e.1
        }

        fn draw(&mut self, m: ModuleId, a: i64, z: i64) -> Vec<BlockAt> {
            let d = self.h.doc().clone();
            self.run(draw_ops(&d, &d, m, Ticks(a * BAR), Ticks(z * BAR)))
        }
    }

    #[test]
    fn a_drawn_block_goes_into_every_region_it_covers() {
        let mut s = song();
        let made = s.draw(s.turing, 2, 5);
        assert_eq!(s.bars(s.turing, s.a), [(2.0, 4.0, 2.0)]);
        assert_eq!(s.bars(s.turing, s.b), [(0.0, 1.0, 0.0)]);
        assert_eq!(made.len(), 2);
        // drawing on makes the block longer, and nothing is drawn where
        // there is no region
        s.draw(s.turing, 1, 2);
        assert_eq!(s.bars(s.turing, s.a), [(1.0, 4.0, 1.0)]);
        assert!(s.draw(s.turing, 9, 12).is_empty());
    }

    #[test]
    fn a_moved_block_takes_its_notes_and_covers_what_is_there() {
        let mut s = song();
        let x = s.draw(s.roll, 0, 1);
        s.draw(s.roll, 2, 4);
        let d = s.h.doc().clone();
        let (ops, made) = move_ops(&d, &d, &x, 2 * BAR + BAR / 2, false).unwrap();
        s.run((ops, made.clone()));
        assert_eq!(s.bars(s.roll, s.a), [(2.0, 2.5, 2.0), (2.5, 3.5, 0.0), (3.5, 4.0, 3.5)]);
        assert_eq!(made[0].span(s.h.doc()).unwrap(), (Ticks(BAR * 5 / 2), Ticks(BAR * 7 / 2)));
        // as a copy, into the next region; where no region is it stops
        let d = s.h.doc().clone();
        let (ops, made) = move_ops(&d, &d, &made, 2 * BAR, true).unwrap();
        s.run((ops, made.clone()));
        assert_eq!(s.bars(s.roll, s.b), [(0.5, 1.5, 0.0)]);
        assert_eq!(s.bars(s.roll, s.a).len(), 3);
        assert_eq!(move_ops(s.h.doc(), s.h.doc(), &made, 20 * BAR, false), None);
    }

    #[test]
    fn a_drag_starts_from_the_song_before_it() {
        let mut s = song();
        let x = s.draw(s.turing, 0, 1);
        s.draw(s.turing, 2, 3);
        let d = s.h.doc().clone();
        let over = move_ops(&d, &d, &x, 2 * BAR, false).unwrap();
        s.run(over);
        assert_eq!(s.bars(s.turing, s.a), [(2.0, 3.0, 0.0)]);
        let on = move_ops(&d, s.h.doc(), &x, BAR, false).unwrap();
        s.run(on);
        assert_eq!(s.bars(s.turing, s.a), [(1.0, 2.0, 0.0), (2.0, 3.0, 2.0)]);
    }

    #[test]
    fn an_edge_leaves_the_notes_where_they_are() {
        let mut s = song();
        let x = s.draw(s.roll, 1, 3)[0];
        let d = s.h.doc().clone();
        let e = trim_ops(&d, &d, &x, false, BAR, Some(Ticks(BAR))).unwrap();
        s.run(e);
        assert_eq!(s.bars(s.roll, s.a), [(2.0, 3.0, 2.0)]);
        // the right edge, over into the next region
        let d = s.h.doc().clone();
        let x = BlockAt { start: Ticks(2 * BAR), ..x };
        let e = trim_ops(&d, &d, &x, true, 2 * BAR, Some(Ticks(BAR))).unwrap();
        s.run(e);
        assert_eq!(s.bars(s.roll, s.a), [(2.0, 4.0, 2.0)]);
        assert_eq!(s.bars(s.roll, s.b), [(0.0, 1.0, 4.0)]);
    }

    #[test]
    fn a_block_of_a_looping_region_is_one_block() {
        let mut s = song();
        let x = s.draw(s.turing, 4, 5)[0];
        // picked on the second round
        let x = BlockAt { origin: Ticks(6 * BAR), ..x };
        let d = s.h.doc().clone();
        let (ops, made) = move_ops(&d, &d, &[x], BAR, false).unwrap();
        s.run((ops, made.clone()));
        assert_eq!(s.bars(s.turing, s.b), [(1.0, 2.0, 0.0)]);
        assert_eq!((made.len(), made[0].origin), (1, Ticks(6 * BAR)));
        let ops = remove_ops(s.h.doc(), &made);
        s.run((ops, Vec::new()));
        assert!(s.bars(s.turing, s.b).is_empty());
    }

    #[test]
    fn cut_paste_and_gaps() {
        let mut s = song();
        let x = s.draw(s.roll, 0, 2);
        let e = split_ops(s.h.doc(), &x, Ticks(BAR));
        let right = s.run(e);
        assert_eq!(s.bars(s.roll, s.a), [(0.0, 1.0, 0.0), (1.0, 2.0, 1.0)]);
        let c = BlockClipboard::of(s.h.doc(), &right);
        let e = c.paste(s.h.doc(), Ticks(5 * BAR));
        s.run(e);
        assert_eq!(s.bars(s.roll, s.b), [(1.0, 2.0, 1.0)]);
        assert_eq!(gap_at(s.h.doc(), s.roll, Ticks(3 * BAR)), Some((Ticks(2 * BAR), Ticks(4 * BAR))));
        assert_eq!(gap_at(s.h.doc(), s.roll, Ticks(6 * BAR)), Some((Ticks(6 * BAR), Ticks(7 * BAR))));
        assert_eq!(gap_at(s.h.doc(), s.roll, Ticks(BAR)), None);
        assert_eq!(gap_at(s.h.doc(), s.roll, Ticks(9 * BAR)), None);
    }
}
