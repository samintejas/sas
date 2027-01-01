//! What comes out differently each time: the takes of a song, and how
//! often a launched clip comes round before its dice repeat.
//!
//! Notes are worked out ahead of playing them, so that the editors, the
//! arrangement and the engine agree on them. What a clip plays therefore
//! depends on three things only: the document's [`sat_doc::Performance`], which pass
//! through the clip it is, and the clip itself.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Clip, ClipId, Document, Module, Note, Performance, Placement};

use crate::{TURING, notefx, turing};

/// Most times round a launched clip's notes are worked out ahead.
const MAX_PASSES: usize = 64;
/// Fewest, however long the clip is.
const MIN_PASSES: usize = 8;
/// As much music as is worked out ahead, where that is more passes.
const AHEAD: i64 = PPQ * 4 * 128;

/// What this take adds to every seed: nothing in take 0.
pub fn salt(doc: &Document) -> u64 {
    salt_of(doc.take)
}

fn salt_of(take: Performance) -> u64 {
    if take.play == 0 { 0 } else { turing::mix(take.play) }
}

/// The performance `clip` plays: the one its dice are held on, else the
/// song's.
pub fn take_of(doc: &Document, clip: ClipId) -> Performance {
    doc.clips.get(&clip).and_then(|c| c.hold).unwrap_or(doc.take)
}

/// [`salt`] for the notes of `clip`.
pub fn salt_in(doc: &Document, clip: ClipId) -> u64 {
    salt_of(take_of(doc, clip))
}

/// What the notes of `clip` with a chance draw from.
pub fn clip_salt(doc: &Document, clip: &Clip) -> u64 {
    turing::mix(doc.dice_of(clip.id).0.as_u128() as u64 ^ clip.seed ^ doc.seed) ^ salt_in(doc, clip.id)
}

/// Does note `i` of `row` (by start, then pitch) play the `cycle`th time, by
/// its chance, with `dice` for the clip? The same draw for what is made of
/// one note, whichever signal of it: it goes by where the note is among
/// those that start with it, not by its pitch.
pub fn plays(dice: u64, cycle: u64, row: &[Note], i: usize) -> bool {
    let n = &row[i];
    let rank = row[..i].iter().rev().take_while(|m| m.start == n.start).count();
    notefx::unit(dice ^ turing::mix(cycle), (n.start.0 as u64) << 7 | rank as u64) < n.chance
}

/// Which pass through its clip `p` starts with: later ones each time the
/// song has looped, so that the passes of one lap go on from the last's.
pub fn first_pass(doc: &Document, p: &Placement) -> u64 {
    let lap = take_of(doc, p.clip).lap;
    if lap == 0 {
        return 0;
    }
    let len = doc.clips.get(&p.clip).map_or(1, |c| c.length.0.max(1));
    let r = doc.loop_range;
    lap * ((r.end - r.start).0.max(1) as u64).div_ceil(len as u64)
}

/// How many passes through `clip` the launcher has worked out; they come
/// round after that. 1 when every pass is the same.
pub fn passes(doc: &Document, clip: ClipId) -> u32 {
    let Some(c) = doc.clips.get(&clip).filter(|c| varies(doc, c)) else { return 1 };
    ((AHEAD / c.length.0.max(1)) as usize).clamp(MIN_PASSES, MAX_PASSES) as u32
}

/// Does a note source of `clip` play something else each time round?
fn varies(doc: &Document, clip: &Clip) -> bool {
    let Some(zone) = doc.tracks.get(&clip.track).and_then(|t| t.source_zone) else { return false };
    doc.modules_on(zone)
        .filter(|m| crate::blocks::enabled(doc, m.id, clip.id))
        .any(|m| crate::reseeds(doc, m.id) || crate::effective_notes(doc, m.id, clip.id).iter().any(|n| n.chance < 1.0))
}

/// Does what `clip` plays roll dice, so that another take of it sounds
/// different?
pub fn rolls_in(doc: &Document, clip: ClipId) -> bool {
    let Some(c) = doc.clips.get(&clip).filter(|c| c.audio.is_none()) else { return false };
    let Some(zone) = doc.tracks.get(&c.track).and_then(|t| t.source_zone) else { return false };
    let chance = |m: &Module| {
        doc.pattern(m.id, clip).is_some_and(|p| {
            p.notes.iter().chain(&p.overrides.added).any(|n| n.chance < 1.0) || p.steps.iter().any(|s| s.chance < 1.0)
        })
    };
    doc.modules_on(zone)
        .filter(|m| crate::blocks::enabled(doc, m.id, clip))
        .any(|m| m.kind == notefx::CHANCE || crate::rolls(doc, m) || chance(m))
}

/// Does anything in the song roll dice, so that another take sounds
/// different?
pub fn rolls(doc: &Document) -> bool {
    let random = |m: &Module| match m.kind.as_str() {
        TURING | notefx::ARP | notefx::VELOCITY | notefx::GROOVE => crate::reseeds(doc, m.id),
        notefx::CHANCE | crate::instrument::RANDOM | crate::fx::FX_RANDOM => true,
        _ => false,
    };
    doc.modules.values().any(random)
        || doc.patterns.values().any(|p| {
            let added = &p.overrides.added;
            p.notes.iter().chain(added).any(|n| n.chance < 1.0) || p.steps.iter().any(|s| s.chance < 1.0)
        })
}

/// How far into `clip` a place `rel` from its start is, and which pass
/// that is, counted from `first` and round after `passes`.
pub fn place(clip: &Clip, passes: u32, first: u32, rel: Ticks) -> (Ticks, u64) {
    let len = clip.length.0.max(1);
    let pass = (first as i64 + rel.0.div_euclid(len)).rem_euclid(passes.max(1) as i64);
    (Ticks(rel.0.rem_euclid(len)), pass as u64)
}
