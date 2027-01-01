//! Pieces of clips made into clips of their own: consolidating a stretch of
//! the arrangement into one clip, and keeping a piece of it in the
//! launcher.
//!
//! Notes are written down as they play. Where every piece comes from the
//! same piano roll through processors that shape each note by itself, the
//! roll's own notes are kept and go on playing through them; anything else
//! (generators, arps, several sources) is written into a piano roll that
//! feeds the instrument directly. Audio is rendered, by the engine and
//! before the track's fx, from a document that holds nothing else
//! ([`AudioJoin`]), as in Ableton.

use std::collections::{BTreeMap, BTreeSet};

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_modules::PIANO_ROLL;
use sat_modules::blocks;
use sat_modules::notefx::{CHORD, GROOVE, MERGE_NOTES, SCALE, TRANSPOSE, VELOCITY};
use sat_modules::wires::{self, Heard, Sig};

use crate::arrange_edit::{Batch, crop, cut_points, level_at, with_room};
use crate::session::ColKey;

/// A stretch of one row of the arrangement: a track's clips, or the
/// automation clips of one of its lanes.
#[derive(Debug, Clone, PartialEq)]
pub struct Stretch {
    /// The row.
    pub row: ColKey,
    /// Where it starts.
    pub start: Ticks,
    /// Where it ends.
    pub end: Ticks,
}

/// The stretches the clips `ids` span, one for each row they are on.
pub fn spanned<'a>(doc: &Document, ids: impl IntoIterator<Item = &'a PlacementId>) -> Vec<Stretch> {
    let mut out: BTreeMap<ColKey, (Ticks, Ticks)> = BTreeMap::new();
    for p in ids.into_iter().filter_map(|p| doc.placements.get(p)) {
        let Some(c) = doc.clips.get(&p.clip) else { continue };
        let e = out.entry(ColKey::of(c)).or_insert((p.start, p.start + p.length));
        *e = (e.0.min(p.start), e.1.max(p.start + p.length));
    }
    out.into_iter().map(|(row, (start, end))| Stretch { row, start, end }).collect()
}

/// `start`..`end` of every row of `tracks` with a clip in there.
pub fn ranged(doc: &Document, tracks: &BTreeSet<TrackId>, start: Ticks, end: Ticks) -> Vec<Stretch> {
    let rows: BTreeSet<ColKey> = crate::arrange_edit::placements_in(doc, tracks, start, end)
        .iter()
        .filter_map(|p| doc.clips.get(&p.clip))
        .map(ColKey::of)
        .collect();
    rows.into_iter().map(|row| Stretch { row, start, end }).collect()
}

/// What plays in a stretch, cropped to it, in order.
fn pieces(doc: &Document, s: &Stretch) -> Vec<Placement> {
    let mut v: Vec<Placement> = doc
        .placements
        .values()
        .filter_map(|p| {
            let c = doc.clips.get(&p.clip).filter(|c| ColKey::of(c) == s.row)?;
            let x = crop(p, c, s.start, s.end)?;
            Some(Placement { start: x.start, offset: x.offset, length: x.length, ..*p })
        })
        .collect();
    v.sort_by_key(|p| p.start);
    v
}

/// How a stretch is consolidated.
#[derive(Debug, Clone)]
pub enum Join {
    /// At once: the clip, its place and the ops.
    Now(ClipId, PlacementId, Vec<Op>),
    /// By rendering its audio first.
    Render(Box<AudioJoin>),
    /// Not at all: it has audio and notes.
    Mixed,
}

/// Consolidates a stretch into one clip that fills it (gaps stay silent);
/// `None` when nothing plays there.
pub fn consolidate(doc: &Document, s: &Stretch) -> Option<Join> {
    let ps = pieces(doc, s);
    let audio = ps.iter().filter(|p| doc.clips[&p.clip].audio.is_some()).count();
    if ps.is_empty() {
        return None;
    }
    if audio == ps.len() {
        return Some(Join::Render(Box::new(AudioJoin::new(doc, s, ps)?)));
    }
    if audio > 0 {
        return Some(Join::Mixed);
    }
    let (clip, ops) = written(doc, &ps, s.start, s.end)?;
    let (id, ops) = put(doc, s, clip, ops);
    Some(Join::Now(clip, id, ops))
}

/// `ops`, which make `clip`, and then those that play it over the whole
/// stretch in place of what is there.
fn put(doc: &Document, s: &Stretch, clip: ClipId, mut ops: Vec<Op>) -> (PlacementId, Vec<Op>) {
    let id = PlacementId::new();
    ops.push(Op::AddPlacement { id, clip, start: s.start, offset: Ticks::ZERO, length: s.end - s.start });
    (id, with_room(doc, ops, &[id].into()))
}

/// A new clip `len` long, named and coloured as `like` is.
fn new_clip(like: &Clip, len: Ticks) -> (ClipId, Vec<Op>) {
    let id = ClipId::new();
    let mut ops = vec![Op::AddClip {
        id,
        track: like.track,
        name: like.name.clone(),
        color: like.color,
        length: len,
        looped: true,
        seed: like.seed,
    }];
    if !like.launch.is_default() {
        ops.push(Op::SetClipLaunch { clip: id, launch: like.launch });
    }
    (id, ops)
}

/// A new clip that plays what these pieces of notes or automation clips on
/// one row play from `start` to `end`.
fn written(doc: &Document, ps: &[Placement], start: Ticks, end: Ticks) -> Option<(ClipId, Vec<Op>)> {
    let first = doc.clips.get(&ps.first()?.clip)?;
    let (id, mut ops) = new_clip(first, end - start);
    if first.auto.is_some() {
        ops.push(Op::SetClipAuto { clip: id, target: first.auto.clone() });
    } else {
        ops.extend(write_notes(doc, ps, start, id)?);
    }
    ops.extend(join_envelopes(doc, ps, start, end, id));
    ops.extend(join_blocks(doc, ps, start, id));
    Some((id, ops))
}

/// How the notes of a piano roll reach the instrument in a region.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Way {
    roll: ModuleId,
    /// The modules they pass, and whether those are enabled.
    by: Vec<(ModuleId, bool)>,
}

/// The way of `h` in `p`'s region from a piano roll, if that shapes every
/// note by itself, so that joining regions in front of it changes nothing:
/// a groove also has to find its bars where they were.
fn plain_way(doc: &Document, (p, h): &Part, on_bars: bool) -> Option<Way> {
    if (h.ring, h.pitch, h.vel) != (None, None, None) {
        return None;
    }
    let kind = |m: &ModuleId| doc.modules.get(m).map_or("", |m| m.kind.as_str());
    let (makers, by): (Vec<_>, Vec<_>) =
        sat_modules::chain(doc, h.module).into_iter().partition(|m| blocks::is_maker(kind(m)));
    let mut makers = makers.into_iter().filter(|m| blocks::enabled(doc, *m, p.clip));
    let roll = makers.next().filter(|m| kind(m) == PIANO_ROLL)?;
    if makers.next().is_some() {
        return None;
    }
    let len = doc.clips[&p.clip].length;
    let state = |m: &ModuleId| match doc.blocks_of(*m, p.clip).as_deref() {
        None => Some(true),
        Some([]) => Some(false),
        Some([b]) => (b.start == Ticks::ZERO && b.end() == len).then_some(true),
        Some(_) => None,
    };
    let by = by.iter().map(|m| Some((*m, state(m)?))).collect::<Option<Vec<_>>>()?;
    let keeps = by.iter().filter(|(_, on)| *on).all(|(m, _)| match kind(m) {
        TRANSPOSE | SCALE | CHORD | VELOCITY | MERGE_NOTES => true,
        GROOVE => on_bars,
        _ => false,
    });
    keeps.then_some(Way { roll, by })
}

/// A piece, and a row of notes that play in it.
type Part = (Placement, Heard);

/// The notes these modules play in their pieces, from `start`. A note cut
/// between two pieces of the same notes that still follow on is whole again.
fn heard(doc: &Document, ps: &[Part], start: Ticks) -> Vec<Note> {
    let mut out: Vec<Note> = Vec::new();
    // the notes cut where the last piece ended
    let mut open: Vec<usize> = Vec::new();
    let mut at = start;
    for (p, m) in ps {
        let c = &doc.clips[&p.clip];
        let reseeds = m.reseeds(doc);
        let shift = p.start - start;
        let ends = std::mem::take(&mut open);
        let cycles = if c.looped { (p.offset.0 + p.length.0 - 1).max(0) / c.length.0.max(1) + 1 } else { 1 };
        let first = sat_modules::dice::first_pass(doc, p);
        let mut notes = m.notes_at(doc, c.id, first);
        for k in 0..cycles {
            if reseeds && k > 0 {
                notes = m.notes_at(doc, c.id, first + k as u64);
            }
            for h in notes.iter().filter_map(|n| sat_modules::in_window(n, c.length, k, p.offset, p.length)) {
                let whole = ends.iter().copied().find(|i| {
                    let a = &out[*i];
                    let goes_on = h.note.expr.skip.0 == 0 || h.note.expr.skip == a.expr.skip + a.len;
                    let same = Expr { skip: Ticks::ZERO, ..a.expr } == Expr { skip: Ticks::ZERO, ..h.note.expr };
                    h.begun
                        && at == p.start
                        && a.pitch == h.note.pitch
                        && a.velocity == h.note.velocity
                        && same
                        && goes_on
                });
                let i = match whole {
                    Some(i) => {
                        out[i].len += h.note.len;
                        i
                    }
                    None => {
                        out.push(Note { start: h.note.start + shift, ..h.note });
                        out.len() - 1
                    }
                };
                if h.cut {
                    open.push(i);
                }
            }
        }
        at = p.start + p.length;
    }
    out.sort_by_key(|n| (n.start, n.pitch));
    out
}

/// The inputs notes go to, and what of them.
type To = Vec<(Sig, PortRef)>;

/// A new region being written: what plays in it so far.
struct Writing<'a> {
    clip: ClipId,
    /// The song with the region and the modules added for it.
    batch: Batch,
    /// The note makers enabled in it.
    on: BTreeSet<ModuleId>,
    /// What has to be heard in it, by where that goes.
    heard: Vec<(&'a To, Vec<Note>)>,
}

impl Writing<'_> {
    /// The ops that enable the makers that are on, and only those.
    fn switches(&self) -> Vec<Op> {
        let mut b = Batch::new(self.batch.doc());
        for m in blocks::makers(b.doc(), b.doc().clips[&self.clip].track) {
            let ops = blocks::switch(b.doc(), m, self.clip, self.on.contains(&m));
            b.push(ops);
        }
        b.ops
    }

    /// Does the region play just what it has to?
    fn plays(&self) -> bool {
        let d = Batch::after(self.batch.doc(), &self.switches());
        let rows = wires::heard(&d, self.clip);
        let sorted = |mut v: Vec<Note>| {
            v.sort_by_key(|n| (n.start, n.pitch));
            v
        };
        let as_wanted = |h: &Heard| {
            let want = self.heard.iter().find(|(to, _)| **to == h.to);
            want.is_some_and(|(_, notes)| sorted(h.notes_at(&d, self.clip, 0)) == sorted(notes.clone()))
        };
        rows.len() == self.heard.len() && rows.iter().all(as_wanted)
    }

    /// Writes `notes` into `roll`, added by `add` if it is new, with what
    /// else its notes would pass on the way off; whether all is as it has
    /// to be then.
    fn write(&mut self, roll: ModuleId, add: Vec<Op>, notes: &[Note]) -> bool {
        let clip = self.clip;
        let mut ops = add;
        ops.push(Op::WritePattern { module: roll, clip, notes: notes.iter().copied().collect() });
        if !self.batch.push(ops) {
            return false;
        }
        self.on.insert(roll);
        let feeds = self.batch.doc().note_feeds(self.batch.doc().clips[&clip].track);
        let way =
            feeds.into_iter().flat_map(|f| sat_modules::chain(self.batch.doc(), f).into_iter().map(move |m| (f, m)));
        let on_way: Vec<ModuleId> = {
            let way: Vec<(ModuleId, ModuleId)> = way.collect();
            let ends: BTreeSet<ModuleId> = way.iter().filter(|(_, m)| *m == roll).map(|(f, _)| *f).collect();
            way.into_iter().filter(|(f, _)| ends.contains(f)).map(|(_, m)| m).collect()
        };
        for m in on_way {
            let d = self.batch.doc();
            let kind = d.modules[&m].kind.as_str();
            if !blocks::is_maker(kind) && kind != MERGE_NOTES {
                let ops = blocks::switch(d, m, clip, false);
                self.batch.push(ops);
            }
        }
        self.plays()
    }
}

/// Ops that write what these pieces play into the new region `clip`.
fn write_notes(doc: &Document, ps: &[Placement], start: Ticks, clip: ClipId) -> Option<Vec<Op>> {
    let first = &doc.clips[&ps.first()?.clip];
    let zone = doc.tracks.get(&first.track)?.source_zone?;
    // what plays, by where its pitch, gate and velocity go; where several
    // rows of a region go to the same, the first of each piece go together,
    // and so on
    let mut groups: BTreeMap<To, Vec<Vec<Part>>> = BTreeMap::new();
    for p in ps {
        let mut n: BTreeMap<To, usize> = BTreeMap::new();
        for h in wires::heard(doc, p.clip) {
            let i = n.entry(h.to.clone()).or_default();
            let g = groups.entry(h.to.clone()).or_default();
            if g.len() == *i {
                g.push(Vec::new());
            }
            g[*i].push((*p, h));
            *i += 1;
        }
    }
    let (_, mut make) = new_clip(first, first.length);
    make.truncate(1);
    if let Some(Op::AddClip { id, length, .. }) = make.first_mut() {
        *id = clip;
        *length = ps.iter().map(|p| p.start + p.length - start).max()?.max(first.length);
    }
    let mut w = Writing { clip, batch: Batch::new(doc), on: BTreeSet::new(), heard: Vec::new() };
    w.batch.push(make);
    let made = w.batch.ops.len();
    // the makers that play nothing but move other things go on doing that
    let rows: Vec<Heard> = ps.iter().flat_map(|p| wires::heard(doc, p.clip)).collect();
    let played = |m: ModuleId| {
        let of = rows.iter().flat_map(|h| [Some(h.module), h.pitch, h.vel]).flatten();
        of.collect::<BTreeSet<_>>().into_iter().any(|x| sat_modules::chain(doc, x).contains(&m))
    };
    for m in blocks::makers(doc, first.track) {
        if blocks::enabled(doc, m, first.id) && !played(m) {
            w.batch.push(pattern_ops(doc, (m, first.id), (m, clip)));
            w.on.insert(m);
        }
    }
    // the rolls whose notes can stay before what shapes them
    let bar = 4 * PPQ;
    let on_bars = ps.iter().all(|p| (p.start.0 - start.0 - p.offset.0) % bar == 0);
    let mut write: Vec<(&To, Vec<Note>)> = Vec::new();
    for (to, parts) in &groups {
        let all = || parts.iter().flat_map(|v| heard(doc, v, start)).collect::<Vec<Note>>();
        let way = match &parts[..] {
            [v] => {
                let ways: Vec<_> = v.iter().map(|x| plain_way(doc, x, on_bars)).collect();
                ways.first().cloned().flatten().filter(|w| ways.iter().all(|x| x.as_ref() == Some(w)))
            }
            _ => None,
        };
        let Some(way) = way.filter(|x| !w.on.contains(&x.roll)) else {
            write.push((to, all()));
            continue;
        };
        let of_roll = |(p, _): &Part| (*p, Heard { module: way.roll, ring: None, pitch: None, vel: None, to: vec![] });
        let raw: Vec<Part> = parts[0].iter().map(of_roll).collect();
        let notes = heard(doc, &raw, start).into();
        let mut ops = vec![Op::WritePattern { module: way.roll, clip, notes }];
        for (m, on) in way.by {
            ops.extend(blocks::switch(w.batch.doc(), m, clip, on));
        }
        w.batch.push(ops);
        w.on.insert(way.roll);
        w.heard.push((to, all()));
    }
    // the rest is written into a roll that plays to the same inputs: one
    // there is, else a new one
    for (to, notes) in write {
        w.heard.push((to, notes.clone()));
        let d = w.batch.doc();
        let rolls = blocks::makers(d, first.track).into_iter().filter(|m| d.modules[m].kind == PIANO_ROLL);
        let rolls: Vec<ModuleId> = rolls.filter(|m| !w.on.contains(m)).collect();
        let (new, add) = sat_modules::add_module(d, zone, PIANO_ROLL, crate::patch::free_pos(d, zone));
        let added = Batch::after(d, std::slice::from_ref(&add));
        let fed = [vec![add.clone()], sat_modules::feed_ops(&added, first.track, new)].concat();
        let tries = rolls.into_iter().map(|m| (m, Vec::new())).chain([(new, fed)]);
        let (on, batch) = (w.on.clone(), w.batch.clone());
        let mut done = false;
        for (roll, add) in tries {
            done = w.write(roll, add, &notes);
            if done {
                break;
            }
            (w.on, w.batch) = (on.clone(), batch.clone());
        }
        if !done {
            let straight = to.iter().map(|(sig, to)| Op::Connect {
                id: CableId::new(),
                from: PortRef::new(new, sig.port()),
                to: to.clone(),
            });
            w.write(new, std::iter::once(add).chain(straight).collect(), &notes);
        }
    }
    let switches = w.switches();
    w.batch.push(switches);
    Some(w.batch.ops.split_off(made))
}

/// Ops that give `to` (a module and a region) the pattern of `from`.
pub(crate) fn pattern_ops(doc: &Document, from: (ModuleId, ClipId), to: (ModuleId, ClipId)) -> Vec<Op> {
    let Some(p) = doc.pattern(from.0, from.1) else { return Vec::new() };
    let (module, clip) = to;
    let mut ops = vec![Op::WritePattern { module, clip, notes: p.notes.clone() }];
    if !p.overrides.is_empty() {
        ops.push(Op::SetOverrides { module, clip, overrides: p.overrides.clone() });
    }
    if !p.chords.is_empty() {
        ops.push(Op::WriteChords { module, clip, chords: p.chords.clone() });
    }
    if !p.steps.is_empty() {
        ops.push(Op::SetSteps { module, clip, steps: p.steps.clone() });
    }
    ops
}

/// Ops that give the new region `clip` the blocks these pieces have for the
/// effects and modulators (those of note modules go with the notes). A
/// block cut between two pieces is one again.
fn join_blocks(doc: &Document, ps: &[Placement], start: Ticks, clip: ClipId) -> Vec<Op> {
    let ids: BTreeSet<ModuleId> = ps.iter().flat_map(|p| doc.clips[&p.clip].blocks.keys().copied()).collect();
    let of_notes = |m: &ModuleId| doc.modules.get(m).is_none_or(|m| blocks::is_note_module(doc, m));
    let mut out = Vec::new();
    for module in ids.into_iter().filter(|m| !of_notes(m)) {
        let mut v: Vec<Block> = Vec::new();
        for b in ps.iter().flat_map(|p| blocks::placed(&doc.clips[&p.clip], module, p)) {
            let b = Block { start: b.start - start, ..b };
            match v.last_mut() {
                Some(a) if a.end() == b.start && a.from + a.len == b.from => a.len += b.len,
                _ => v.push(b),
            }
        }
        out.push(Op::SetBlocks { clip, module, blocks: v.into_iter().collect() });
    }
    out
}

/// Ops that give the new clip `clip` the envelopes of these pieces, one
/// after the other. Where a piece has none for a parameter, or nothing
/// plays, the parameter stays where the arrangement has it.
fn join_envelopes(doc: &Document, ps: &[Placement], start: Ticks, end: Ticks, clip: ClipId) -> Vec<Op> {
    let targets: BTreeSet<&ParamTarget> = ps.iter().flat_map(|p| doc.clips[&p.clip].envelopes.keys()).collect();
    let mut out = Vec::new();
    for target in targets {
        let lane = crate::automation::lane_of(doc, target).filter(|l| !l.points.is_empty());
        let lane: Option<Vec<Breakpoint>> = lane.map(|l| l.points.iter().copied().collect());
        let mut points: Vec<Breakpoint> = Vec::new();
        // points for `a..b` of the timeline; the last one gives way to
        // what comes next
        let mut add = |a: Ticks, b: Ticks, cut: Vec<Breakpoint>| {
            let last = cut.len().saturating_sub(1);
            points.extend(cut.into_iter().enumerate().filter_map(|(i, p)| {
                let tick = a + p.tick - start;
                match i == last && i > 0 {
                    true if b - a > Ticks(1) => Some(Breakpoint { tick: tick - Ticks(1), curve: Curve::Hold, ..p }),
                    true => None,
                    false => Some(Breakpoint { tick, ..p }),
                }
            }));
        };
        let rest = |a: Ticks, b: Ticks, add: &mut dyn FnMut(Ticks, Ticks, Vec<Breakpoint>)| {
            if b <= a {
                return;
            }
            match &lane {
                Some(l) => add(a, b, cut_points(l, a, b)),
                None => {
                    let value = doc.base_value(target);
                    let hold = |value| vec![Breakpoint { tick: Ticks::ZERO, value, curve: Curve::Hold }];
                    add(a, b, value.map(hold).unwrap_or_default());
                }
            }
        };
        let mut at = start;
        for p in ps {
            let c = &doc.clips[&p.clip];
            let Some(e) = c.envelopes.get(target) else { continue };
            let e: Vec<Breakpoint> = e.iter().copied().collect();
            rest(at, p.start, &mut add);
            // time round after time round
            let (mut from, mut left) = (p.start, p.length);
            let mut offset = if c.looped { Ticks(p.offset.0 % c.length.0.max(1)) } else { p.offset };
            while left > Ticks::ZERO {
                let n = if c.looped { left.min(c.length - offset) } else { left };
                add(from, from + n, cut_points(&e, offset, offset + n));
                (from, left, offset) = (from + n, left - n, Ticks::ZERO);
            }
            at = p.start + p.length;
        }
        rest(at, end, &mut add);
        points.dedup_by(|b, a| a.tick == b.tick);
        if level_at(&points, 0.0).is_some() {
            out.push(Op::SetClipEnvelope { clip, target: target.clone(), points: points.into() });
        }
    }
    out
}

/// A stretch of audio clips to be rendered into one: what to render, and
/// what it was made from, to see whether that is still there afterwards.
#[derive(Debug, Clone)]
pub struct AudioJoin {
    /// The stretch.
    pub at: Stretch,
    /// A song with only these clips in it, at their times.
    pub doc: Document,
    pieces: Vec<Placement>,
    clips: Vec<Clip>,
}

impl AudioJoin {
    fn new(doc: &Document, s: &Stretch, pieces: Vec<Placement>) -> Option<AudioJoin> {
        let mut d = Document::new(doc.seed);
        let tempo = doc.lanes.get(&doc.tempo_lane)?.points.clone();
        d.lanes.get_mut(&d.tempo_lane)?.points = tempo;
        d.meter = doc.meter.clone();
        d.audio = doc.audio.clone();
        let (track, add) = Op::add_track("audio", None, 0);
        apply(&mut d, add).ok()?;
        for p in &pieces {
            let c = doc.clips.get(&p.clip)?.clone();
            let c = Clip { track, envelopes: Default::default(), blocks: Default::default(), ..c };
            let c = Clip { snapshot: Default::default(), ..c };
            d.clips.insert(c.id, c);
            d.placements.insert(p.id, *p);
        }
        let clips = pieces.iter().map(|p| doc.clips[&p.clip].clone()).collect();
        Some(AudioJoin { at: s.clone(), doc: d, pieces, clips })
    }

    /// What the consolidated clip is called.
    pub fn name(&self) -> &str {
        self.clips.first().map_or("", |c| &c.name)
    }

    /// Whether `doc` still plays what was rendered.
    fn stands(&self, doc: &Document) -> bool {
        let tempo = |d: &Document| d.lanes.get(&d.tempo_lane).map(|l| l.points.clone());
        let heard = |c: &Clip| (c.audio.clone(), c.length, c.looped);
        tempo(doc) == tempo(&self.doc)
            && doc.meter == self.doc.meter
            && pieces(doc, &self.at) == self.pieces
            && self.pieces.iter().zip(&self.clips).all(|(p, c)| heard(&doc.clips[&p.clip]) == heard(c))
    }

    /// Ops that put the rendered sound `file` in place of the pieces, as a
    /// clip of its own: it, its place and the ops. `None` when they changed
    /// while they were rendered.
    pub fn done(&self, doc: &Document, file: AudioFile) -> Option<(ClipId, PlacementId, Vec<Op>)> {
        if !self.stands(doc) {
            return None;
        }
        let first = doc.clips.get(&self.pieces.first()?.clip)?;
        let (start, end) = (self.at.start, self.at.end);
        let (clip, make) = new_clip(first, end - start);
        let mut ops = vec![Op::AddAudio { file: file.clone() }];
        ops.extend(make);
        let mut audio = AudioClip::single(Take { audio: file.id, name: file.name, offset: 0 });
        // clips that follow the tempo still do
        let warped = self.clips.iter().any(|c| c.audio.as_ref().is_some_and(|a| a.warp.is_some()));
        audio.warp = steady_bpm(doc, start, end).filter(|_| warped).map(Warp::at);
        ops.push(Op::SetClipAudio { clip, audio: Some(audio) });
        ops.extend(join_envelopes(doc, &self.pieces, start, end, clip));
        ops.extend(join_blocks(doc, &self.pieces, start, clip));
        let (id, ops) = put(doc, &self.at, clip, ops);
        Some((clip, id, ops))
    }
}

/// The tempo from `a` to `b`, if it does not change there.
fn steady_bpm(doc: &Document, a: Ticks, b: Ticks) -> Option<f32> {
    let points: Vec<Breakpoint> = doc.lanes.get(&doc.tempo_lane)?.points.iter().copied().collect();
    let bpm = level_at(&points, a.0 as f64)?;
    let inside = points.iter().filter(|p| p.tick >= a && p.tick < b).map(|p| p.value);
    (inside.chain(level_at(&points, b.0 as f64 - 1.0)).all(|v| (v - bpm).abs() < 1e-3)).then_some(bpm)
}

/// `a`, an audio clip that starts at `origin` on the timeline, from
/// `from` to `to` into it: the same takes, comp, pins and pitch.
fn crop_audio(doc: &Document, a: &AudioClip, len: Ticks, origin: Ticks, from: Ticks, to: Ticks) -> Option<AudioClip> {
    let tempo = doc.tempo_map().ok()?;
    let mut out = a.clone();
    let secs = match &a.warp {
        Some(w) => w.secs_at(from),
        None => tempo.tick_to_secs((origin + from).0 as f64) - tempo.tick_to_secs(origin.0 as f64),
    };
    // (a pinned clip can start before its sound does)
    let rate = |t: &Take| doc.audio.get(&t.audio).map(|f| f.rate as f64);
    let mut least = secs;
    for t in &a.takes {
        least = least.max(-(t.offset as f64) / rate(t)?);
    }
    for t in out.takes.iter_mut() {
        t.offset = (t.offset as f64 + least * rate(t)?).round().max(0.0) as u64;
    }
    if let Some(w) = &mut out.warp {
        if least != secs && w.markers.is_empty() {
            return None;
        }
        for m in w.markers.iter_mut() {
            (m.tick, m.secs) = (m.tick - from, m.secs - least);
        }
    }
    let first = a.comp.iter().rev().find(|s| s.start <= from)?;
    out.comp = std::iter::once(CompSegment { start: Ticks::ZERO, ..*first })
        .chain(
            a.comp
                .iter()
                .filter(|s| s.start > from && s.start < to)
                .map(|s| CompSegment { start: s.start - from, ..*s }),
        )
        .collect();
    out.fade_in = (a.fade_in - from).max(Ticks::ZERO);
    out.fade_out = (a.fade_out - (len - to)).max(Ticks::ZERO);
    Some(out)
}

/// The clip a launcher slot gets for placement `p`: its own clip when it
/// plays all of it, else a new clip of just what it plays, and the ops
/// that make that.
pub fn piece(doc: &Document, p: &Placement) -> Option<(ClipId, Vec<Op>)> {
    let c = doc.clips.get(&p.clip)?;
    if p.offset == Ticks::ZERO && p.length >= c.length {
        return Some((c.id, Vec::new()));
    }
    let Some(a) = &c.audio else {
        return written(doc, &[*p], p.start, p.start + p.length);
    };
    let to = (p.offset + p.length).min(c.length);
    let p = Placement { length: to - p.offset, ..*p };
    if p.length <= Ticks::ZERO {
        return None;
    }
    let audio = crop_audio(doc, a, c.length, p.start - p.offset, p.offset, to)?;
    let (id, mut ops) = new_clip(c, p.length);
    ops.push(Op::UpdateClip { id, props: ClipProps { looped: Some(c.looped), ..Default::default() } });
    ops.push(Op::SetClipAudio { clip: id, audio: Some(audio) });
    ops.extend(join_envelopes(doc, &[p], p.start, p.start + p.length, id));
    ops.extend(join_blocks(doc, &[p], p.start, id));
    Some((id, ops))
}

/// Ops that put what the clips `ids` play in the arrangement into the
/// launcher too, from `scene` on: clips that start together go in one
/// scene, later ones in the scenes after it (new ones past the last).
/// The clips there and the ops.
pub fn to_slots(doc: &Document, ids: &[PlacementId], scene: SceneId) -> Option<(Vec<ClipId>, Vec<Op>)> {
    let mut ps: Vec<Placement> = ids.iter().filter_map(|id| doc.placements.get(id)).copied().collect();
    ps.sort_by_key(|p| p.start);
    let starts: Vec<Ticks> = ps.iter().map(|p| p.start).collect::<BTreeSet<_>>().into_iter().collect();
    let first = doc.scenes.iter().position(|s| s.id == scene)?;
    let mut batch = Batch::new(doc);
    let mut made = Vec::new();
    for p in &ps {
        let i = first + starts.iter().position(|s| *s == p.start)?;
        while batch.doc().scenes.len() <= i {
            let n = batch.doc().scenes.len();
            batch.push(vec![Op::AddScene { id: SceneId::new(), name: format!("scene {}", n + 1), index: n }]);
        }
        let Some((clip, mut ops)) = piece(batch.doc(), p) else { continue };
        let k = ColKey::of(doc.clips.get(&p.clip)?);
        ops.push(k.set_slot(batch.doc().scenes[i].id, Some(clip)));
        if batch.push(ops) {
            made.push(clip);
        }
    }
    (!made.is_empty()).then_some((made, batch.ops))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrange_edit::{Span, split_ops};

    const BAR: i64 = PPQ * 4;

    fn run(doc: &Document, ops: Vec<Op>) -> Document {
        let mut d = doc.clone();
        for op in ops {
            apply(&mut d, op).unwrap();
        }
        d
    }

    /// What a track's clips play, sorted: start, end, pitch, velocity.
    fn sounds(doc: &Document, track: TrackId) -> Vec<(i64, i64, u8, u32)> {
        let ps = doc.placements.values().filter(|p| doc.clips[&p.clip].track == track);
        let mut v: Vec<_> = ps
            .flat_map(|p| sat_compile::placement_notes(doc, p))
            .map(|n| (n.start.0, n.end.0, n.pitch, n.velocity.to_bits()))
            .collect();
        v.sort_unstable();
        v
    }

    fn all_of(doc: &Document, track: TrackId) -> Vec<PlacementId> {
        let of = |p: &&Placement| doc.clips[&p.clip].track == track && !doc.clips[&p.clip].is_auto();
        doc.placements.values().filter(of).map(|p| p.id).collect()
    }

    fn joined(doc: &Document, ids: &[PlacementId]) -> (Document, ClipId, PlacementId) {
        let s = spanned(doc, ids);
        assert_eq!(s.len(), 1);
        match consolidate(doc, &s[0]) {
            Some(Join::Now(c, p, ops)) => (run(doc, ops), c, p),
            x => panic!("{x:?}"),
        }
    }

    /// A track with a piano roll and one clip of four bars at bar 1: a long
    /// note over the whole clip and a short one in every bar.
    fn pad() -> (Document, TrackId, ModuleId, PlacementId) {
        let mut doc = Document::new(1);
        let (track, add) = Op::add_track("pad", None, 0);
        apply(&mut doc, add).unwrap();
        let (roll, op) = sat_modules::add_module(&doc, doc.tracks[&track].source_zone.unwrap(), PIANO_ROLL, (0.0, 0.0));
        apply(&mut doc, op).unwrap();
        let note = |start, len, pitch| Note {
            start: Ticks(start),
            len: Ticks(len),
            pitch,
            velocity: 0.8,
            chance: 1.0,
            expr: Expr::NONE,
        };
        let notes =
            std::iter::once(note(0, 4 * BAR, 48)).chain((0..4).map(|b| note(b * BAR + PPQ, PPQ / 2, 60 + b as u8)));
        let (clip, id) = (ClipId::new(), PlacementId::new());
        let length = Ticks(4 * BAR);
        let mut ops =
            vec![Op::AddClip { id: clip, track, name: "pad".into(), color: Color(1), length, looped: true, seed: 1 }];
        ops.extend(sat_modules::play_ops(&doc, track, roll, clip));
        ops.push(Op::WritePattern { module: roll, clip, notes: notes.collect() });
        ops.push(Op::AddPlacement { id, clip, start: Ticks(BAR), offset: Ticks::ZERO, length });
        (run(&doc, ops), track, roll, id)
    }

    #[test]
    fn a_note_rings_on_over_a_cut_and_is_whole_again_when_joined() {
        let (doc, track, roll, id) = pad();
        let before = sounds(&doc, track);
        let (right, ops) = split_ops(&doc, &doc.placements[&id], Ticks(BAR * 2 + PPQ / 2)).unwrap();
        let cut = run(&doc, ops);
        let long: Vec<(i64, i64)> = sounds(&cut, track).iter().filter(|n| n.2 == 48).map(|n| (n.0, n.1)).collect();
        let at = BAR * 2 + PPQ / 2;
        assert_eq!(long, [(BAR, at), (at, BAR * 5)]);
        let (d, clip, place) = joined(&cut, &[id, right]);
        assert_eq!(sounds(&d, track), before);
        assert_eq!(all_of(&d, track), [place]);
        assert_eq!(sat_modules::editing_source(&d, clip), Some(roll), "in the roll they came from");
        assert_eq!(d.modules.len(), doc.modules.len());
    }

    #[test]
    fn the_blocks_of_effects_stay_where_they_are_when_joined() {
        let (doc, track, _, id) = pad();
        let (echo, ops) = sat_modules::fx::insert(&doc, doc.tracks[&track].fx_zones[0], sat_modules::fx::DELAY);
        let mut doc = run(&doc, ops);
        let clip = doc.placements[&id].clip;
        let on = Block { start: Ticks(BAR), len: Ticks(2 * BAR), from: Ticks::ZERO };
        let set = |clip, v: &[Block]| Op::SetBlocks { clip, module: echo, blocks: v.iter().copied().collect() };
        doc = run(&doc, vec![Op::SetRow { module: echo, on: true }, set(clip, &[on])]);
        let (right, ops) = split_ops(&doc, &doc.placements[&id], Ticks(BAR * 3)).unwrap();
        let cut = run(&doc, ops);
        let (d, clip, _) = joined(&cut, &[id, right]);
        assert_eq!(d.blocks_of(echo, clip).unwrap(), [on], "whole again");
        // the right half alone goes on from its middle
        let (new, ops) = piece(&cut, &cut.placements[&right]).unwrap();
        let half = Block { start: Ticks::ZERO, len: Ticks(BAR), from: Ticks(BAR) };
        assert_eq!(run(&cut, ops).blocks_of(echo, new).unwrap(), [half]);
    }

    #[test]
    fn pieces_swapped_around_join_as_they_play() {
        let (doc, track, _, id) = pad();
        // the last two bars first, a bar of silence, then the first two
        let (right, ops) = split_ops(&doc, &doc.placements[&id], Ticks(BAR * 3)).unwrap();
        let cut = run(&doc, ops);
        let to = |id: PlacementId, bar| Span { start: Ticks(BAR * bar), ..Span::of(&cut.placements[&id]) }.op(id);
        let cut = run(&cut, vec![to(right, 0), to(id, 3)]);
        let (d, _, place) = joined(&cut, &[id, right]);
        assert_eq!(sounds(&d, track), sounds(&cut, track));
        assert_eq!(
            Span::of(&d.placements[&place]),
            Span { start: Ticks::ZERO, offset: Ticks::ZERO, length: Ticks(BAR * 5) }
        );
    }

    #[test]
    fn each_ring_of_a_euclid_joins_into_what_it_played() {
        use sat_modules::{EUCLID, euclid, instrument::BASS_808};
        let mut doc = Document::new(1);
        let (track, add) = Op::add_track("drums", None, 0);
        apply(&mut doc, add).unwrap();
        let t = doc.tracks[&track].clone();
        let (eu, op) = sat_modules::add_module(&doc, t.source_zone.unwrap(), EUCLID, (0.0, 0.0));
        apply(&mut doc, op).unwrap();
        doc = run(&doc, euclid::add_lane(&doc, eu, 55, 5).unwrap());
        let (clip, name) = (ClipId::new(), "drums".to_string());
        let length = Ticks(BAR);
        let mut ops = vec![Op::AddClip { id: clip, track, name, color: Color(1), length, looped: true, seed: 1 }];
        for (ring, y) in [("1", 0.0), ("2", 300.0)] {
            let (m, op) = sat_modules::add_module(&doc, t.instrument_zone.unwrap(), BASS_808, (0.0, y));
            let cable = |from: &str, to| Op::Connect {
                id: CableId::new(),
                from: PortRef::new(eu, from),
                to: PortRef::new(m, to),
            };
            ops.extend([op, cable(ring, "gate"), cable("pitch", "pitch")]);
        }
        let ids = [PlacementId::new(), PlacementId::new()];
        for (i, id) in ids.into_iter().enumerate() {
            ops.push(Op::AddPlacement { id, clip, start: Ticks(BAR * i as i64), offset: Ticks::ZERO, length });
        }
        let doc = run(&doc, ops);
        // the notes at each input
        let rows = |d: &Document| {
            let mut v: BTreeMap<(Sig, PortRef), BTreeSet<(i64, u8)>> = BTreeMap::new();
            for p in d.placements.values() {
                for h in wires::heard(d, p.clip) {
                    let notes = heard(d, &[(*p, h.clone())], Ticks::ZERO);
                    for to in &h.to {
                        v.entry(to.clone()).or_default().extend(notes.iter().map(|n| (n.start.0, n.pitch)));
                    }
                }
            }
            v
        };
        let before = rows(&doc);
        let gates = before.iter().filter(|(k, _)| k.0 == Sig::Gate).map(|(_, v)| v);
        assert_eq!(gates.collect::<BTreeSet<_>>().len(), 2, "{before:?}");
        let (d, clip, _) = joined(&doc, &ids);
        assert_eq!(rows(&d), before);
        let playing = sat_modules::blocks::makers(&d, track);
        let playing: Vec<_> = playing.into_iter().filter(|m| sat_modules::blocks::enabled(&d, *m, clip)).collect();
        assert!(!playing.is_empty() && playing.iter().all(|m| d.modules[m].kind == PIANO_ROLL));
    }

    #[test]
    fn every_track_of_the_demo_sounds_the_same_joined() {
        let mut doc = crate::demo::demo().doc;
        // (which notes with a chance play is drawn anew for a new clip)
        let sure = |(k, mut p): (_, Pattern)| {
            p.notes.iter_mut().for_each(|n| n.chance = 1.0);
            p.steps.iter_mut().for_each(|s| s.chance = 1.0);
            (k, p)
        };
        doc.patterns = std::mem::take(&mut doc.patterns).into_iter().map(sure).collect();
        let mut n = 0;
        for t in crate::arrange_edit::clip_tracks(&doc) {
            let ids = all_of(&doc, t);
            if ids.len() < 2 || ids.iter().any(|p| doc.clips[&doc.placements[p].clip].audio.is_some()) {
                continue;
            }
            let (d, clip, _) = joined(&doc, &ids);
            let (a, b) = (sounds(&d, t), sounds(&doc, t));
            let first = a.iter().zip(&b).find(|(x, y)| x != y);
            assert!(a == b, "{}: {} and {}, {first:?}", doc.tracks[&t].name, a.len(), b.len());
            assert!(d.clips.contains_key(&clip));
            n += 1;
        }
        assert!(n > 3, "{n}");
    }

    #[test]
    fn a_range_is_cut_out_of_the_clips_across_it() {
        let (doc, track, _, id) = pad();
        let (a, b) = (Ticks(BAR * 2), Ticks(BAR * 6));
        let s = ranged(&doc, &[track].into(), a, b);
        let Some(Join::Now(clip, place, ops)) = consolidate(&doc, &s[0]) else { panic!() };
        let d = run(&doc, ops);
        assert_eq!(d.clips[&clip].length, b - a, "with the silence after it");
        assert_eq!(Span::of(&d.placements[&place]).start, a);
        assert_eq!(d.placements[&id].length, Ticks(BAR), "what was before stays");
        let short = |d: &Document| sounds(d, track).into_iter().filter(|n| n.2 != 48).collect::<Vec<_>>();
        assert_eq!(short(&d), short(&doc));
        assert!(ranged(&doc, &[track].into(), Ticks(BAR * 7), Ticks(BAR * 8)).is_empty());
    }

    #[test]
    fn envelopes_and_automation_clips_join_too() {
        let (doc, track, _, id) = pad();
        let clip = doc.placements[&id].clip;
        let bp = |t: i64, value| Breakpoint { tick: Ticks(t), value, curve: Curve::Linear };
        let target = ParamTarget::Pan(track);
        let ramp: im::Vector<Breakpoint> = vec![bp(0, -1.0), bp(4 * BAR, 1.0)].into();
        let doc = run(&doc, vec![Op::SetClipEnvelope { clip, target: target.clone(), points: ramp }]);
        let (right, ops) = split_ops(&doc, &doc.placements[&id], Ticks(BAR * 3)).unwrap();
        // the second half a bar later
        let cut = run(&doc, ops);
        let late = Span { start: Ticks(BAR * 4), ..Span::of(&cut.placements[&right]) }.op(right);
        let cut = run(&cut, vec![late]);
        let (d, clip, _) = joined(&cut, &[id, right]);
        let e: Vec<Breakpoint> = d.clips[&clip].envelopes[&target].iter().copied().collect();
        let at = |bars: f64| level_at(&e, bars * BAR as f64).unwrap();
        for (bars, v) in [(0.0, -1.0), (1.0, -0.5), (2.5, 0.0), (3.0, 0.0), (4.0, 0.5)] {
            assert!((at(bars) - v).abs() < 1e-3, "{bars}: {}", at(bars));
        }
        assert!(level_at(&e, 2.0 * BAR as f64 - 2.0).unwrap().abs() < 1e-2);
        // automation clips
        let (a, ops) =
            crate::arrange_edit::auto_clip_ops(&doc, &target, Ticks(BAR), vec![bp(0, 0.0), bp(BAR, 1.0)], None)
                .unwrap();
        let place = |start: i64| Op::AddPlacement {
            id: PlacementId::new(),
            clip: a,
            start: Ticks(start * BAR),
            offset: Ticks::ZERO,
            length: Ticks(BAR),
        };
        let doc = run(&doc, [ops, vec![place(0), place(1)]].concat());
        let ids: Vec<PlacementId> = doc.placements.values().filter(|p| p.clip == a).map(|p| p.id).collect();
        let (d, clip, _) = joined(&doc, &ids);
        let e: Vec<Breakpoint> = d.clips[&clip].auto_points().unwrap().iter().copied().collect();
        for bars in [0.5, 1.5] {
            assert!((level_at(&e, bars * BAR as f64).unwrap() - 0.5).abs() < 1e-3);
        }
        assert!(d.placements.contains_key(&id), "the track's own clips stay");
    }

    #[test]
    fn a_piece_kept_in_the_launcher_is_just_what_it_plays() {
        let (doc, track, _, id) = pad();
        let scene = SceneId::new();
        let doc = run(&doc, vec![Op::AddScene { id: scene, name: "a".into(), index: 0 }]);
        // whole, it is the same clip
        let (made, ops) = to_slots(&doc, &[id], scene).unwrap();
        assert_eq!(made, [doc.placements[&id].clip]);
        assert_eq!(run(&doc, ops).slots[&(scene, track)], made[0]);
        // cut in two, each piece is a clip of its own, one scene after the other
        let (right, ops) = split_ops(&doc, &doc.placements[&id], Ticks(BAR * 4)).unwrap();
        let cut = run(&doc, ops);
        let (made, ops) = to_slots(&cut, &[id, right], scene).unwrap();
        let d = run(&cut, ops);
        assert_eq!(made.iter().map(|c| d.clips[c].length.0 / BAR).collect::<Vec<_>>(), [3, 1]);
        assert_eq!(d.scenes.len(), 2);
        let pitches: Vec<u8> = sat_modules::clip_notes(&d, made[1]).iter().map(|n| n.pitch).collect();
        assert_eq!(pitches, [48, 63]);
        assert_eq!(d.placements, cut.placements, "the arrangement stays as it was");
    }
}
