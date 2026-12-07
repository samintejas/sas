//! Slice to a new track: an audio clip chopped at its transients into a
//! sampler, with a piano roll clip that plays the slices back in place.
//!
//! The new track's sampler holds the clip's sound and its slice starts;
//! note `SLICE_BASE + k` plays slice `k`. The clip of notes sits wherever
//! the audio clip is placed, so the chopped version plays in time with the
//! original, and any note can then be moved, repeated or re-pitched.

use im::Vector;
use sat_doc::sat_time::{TempoMap, Ticks};
use sat_doc::*;
use sat_engine::SLICE_BASE;

/// Most slices a clip is cut into (one per note up from [`SLICE_BASE`]).
pub const MAX_SLICES: usize = 128 - SLICE_BASE as usize;

/// Clip time at which take frame `frame` of `clip` is heard: through its
/// warp, or at the sound's own speed from where the clip is first placed.
pub fn tick_of_frame(doc: &Document, tempo: &TempoMap, clip: &Clip, take: &Take, rate: f64, frame: u64) -> f64 {
    let secs = (frame as f64 - take.offset as f64) / rate;
    let a = clip.audio.as_ref();
    if let Some(w) = a.and_then(|a| a.warp.as_ref()) {
        return w.tick_at_f(secs);
    }
    let origin = doc
        .placements
        .values()
        .filter(|p| p.clip == clip.id)
        .map(|p| (p.start.0 - p.offset.0) as f64)
        .fold(f64::INFINITY, f64::min);
    let origin = if origin.is_finite() { origin } else { 0.0 };
    tempo.secs_to_tick(tempo.tick_to_secs(origin) + secs) - origin
}

/// The slice starts (take frames) of `clip` from transients `onsets`: those
/// heard inside the clip, with one at the clip's start so nothing before
/// the first hit is lost.
pub fn slice_points(doc: &Document, tempo: &TempoMap, clip: &Clip, onsets: &[u64], rate: f64) -> Vec<(u64, Ticks)> {
    let Some(a) = &clip.audio else { return Vec::new() };
    let Some(take) = a.take_at(Ticks::ZERO).and_then(|k| a.takes.get(k as usize)) else { return Vec::new() };
    let at = |f: u64| tick_of_frame(doc, tempo, clip, take, rate, f);
    // the frame heard at the clip start
    let lo = (0..64)
        .try_fold((take.offset as f64, take.offset as f64 + rate * 3600.0), |(a, b), _| {
            let m = (a + b) / 2.0;
            Some(if at(m as u64) < 0.0 { (m, b) } else { (a, m) })
        })
        .map_or(take.offset, |(_, b)| b.round() as u64);
    let mut out = vec![(lo, Ticks::ZERO)];
    for &f in onsets {
        let t = at(f).round() as i64;
        if f > lo && t > 0 && t < clip.length.0 && out.len() < MAX_SLICES {
            out.push((f, Ticks(t)));
        }
    }
    out
}

/// Ops adding a track right after the audio clip's, with a sampler cut at
/// `onsets` (take frames) and a clip of notes playing the slices where the
/// audio clip plays. Returns the new track and the ops, or nothing for a
/// clip without audio.
pub fn slice_to_track(
    doc: &Document,
    tempo: &TempoMap,
    clip: ClipId,
    onsets: &[u64],
    rate: f64,
) -> Option<(TrackId, Vec<Op>)> {
    let c = doc.clips.get(&clip)?;
    let a = c.audio.as_ref()?;
    let take = a.takes.get(a.take_at(Ticks::ZERO)? as usize)?;
    let points = slice_points(doc, tempo, c, onsets, rate);
    let src = doc.tracks.get(&c.track)?;
    let index = doc.children_of(src.parent).iter().position(|t| *t == src.id).map_or(0, |i| i + 1);
    let (track, add) = Op::add_track(format!("{} slices", src.name), src.parent, index);
    let Op::AddTrack { grids, .. } = &add else { return None };
    let (src_grid, ins_grid) = (grids.source?, grids.instrument?);
    let mut ops = vec![add, Op::SetTrackColor { id: track, color: src.color }];
    let (smp, op) = sat_modules::add_module(doc, ins_grid, sat_modules::instrument::SAMPLER, (0.0, 0.0));
    ops.push(op);
    ops.push(Op::SetModuleAudio { module: smp, audio: Some(take.audio) });
    ops.push(Op::SetModuleSlices { module: smp, slices: points.iter().map(|p| p.0).collect() });
    let (roll, op) = sat_modules::add_module(doc, src_grid, sat_modules::PIANO_ROLL, (0.0, 0.0));
    ops.push(op);
    let notes: Vector<Note> = points
        .iter()
        .enumerate()
        .map(|(k, &(_, start))| {
            let end = points.get(k + 1).map_or(c.length, |p| p.1);
            Note {
                start,
                len: Ticks((end.0 - start.0).max(1)),
                pitch: SLICE_BASE + k as u8,
                velocity: 0.8,
                chance: 1.0,
                expr: Expr::default(),
            }
        })
        .collect();
    let id = ClipId::new();
    ops.push(Op::AddClip {
        id,
        track,
        name: format!("{} slices", c.name),
        color: c.color,
        length: c.length,
        looped: c.looped,
        seed: c.seed,
    });
    ops.push(Op::Connect { id: CableId::new(), from: PortRef::new(roll, "notes"), to: Endpoint::Inlet(id) });
    ops.push(Op::WritePattern { module: roll, clip: id, notes });
    for p in doc.placements.values().filter(|p| p.clip == clip) {
        ops.push(Op::AddPlacement {
            id: PlacementId::new(),
            clip: id,
            start: p.start,
            offset: p.offset,
            length: p.length,
        });
    }
    Some((track, ops))
}
