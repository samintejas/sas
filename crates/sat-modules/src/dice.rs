//! What comes out differently each time: the takes of a song, and how
//! often a launched clip comes round before its dice repeat.
//!
//! Notes are worked out ahead of playing them, so that the editors, the
//! arrangement and the engine agree on them. What a clip plays therefore
//! depends on three things only: the document's [`sat_doc::Performance`], which pass
//! through the clip it is, and the clip itself.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Clip, ClipId, Document, Module, Placement};

use crate::{TURING, live, notefx, turing};

/// Most times round a launched clip's notes are worked out ahead.
const MAX_PASSES: usize = 64;
/// Fewest, however long the clip is or however many knobs are live.
const MIN_PASSES: usize = 8;
/// As much music as is worked out ahead, where that is more passes.
const AHEAD: i64 = PPQ * 4 * 128;
/// Most times a live clip's notes are worked out, all settings together.
const LIVE_WORK: usize = 1024;

/// What this take adds to every seed: nothing in take 0.
pub fn salt(doc: &Document) -> u64 {
    if doc.take.play == 0 { 0 } else { turing::mix(doc.take.play) }
}

/// Which pass through its clip `p` starts with: later ones each time the
/// song has looped, so that the passes of one lap go on from the last's.
pub fn first_pass(doc: &Document, p: &Placement) -> u64 {
    if doc.take.lap == 0 {
        return 0;
    }
    let len = doc.clips.get(&p.clip).map_or(1, |c| c.length.0.max(1));
    let r = doc.loop_range;
    doc.take.lap * ((r.end - r.start).0.max(1) as u64).div_ceil(len as u64)
}

/// How many passes through `clip` the launcher has worked out; they come
/// round after that. 1 when every pass is the same.
pub fn passes(doc: &Document, clip: ClipId) -> u32 {
    let Some(c) = doc.clips.get(&clip).filter(|c| varies(doc, c)) else { return 1 };
    let n = ((AHEAD / c.length.0.max(1)) as usize).clamp(MIN_PASSES, MAX_PASSES);
    let settings = |m| live::space(doc, clip, m).total;
    let total = crate::clip_sources(doc, clip).into_iter().map(settings).max().unwrap_or(1);
    n.min((LIVE_WORK / total.max(1)).max(4)) as u32
}

/// Does a note source of `clip` play something else each time round?
fn varies(doc: &Document, clip: &Clip) -> bool {
    let Some(zone) = doc.tracks.get(&clip.track).and_then(|t| t.source_zone) else { return false };
    doc.modules_on(zone)
        .filter(|m| doc.in_clip(m.id, clip.id))
        .any(|m| crate::reseeds(doc, m.id) || crate::effective_notes(doc, m.id, clip.id).iter().any(|n| n.chance < 1.0))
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
