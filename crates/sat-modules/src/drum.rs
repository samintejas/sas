//! The drum sequencer: one row of steps per note. It only makes notes; the
//! sound each note makes is mapped on the track's instrument grid (a drum
//! rack's pads, see [`crate::rack`]), and its rows are named after them.

use sat_doc::{Document, Note, TrackId};

/// A row: its name and pitch.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Shown on the pad: the sound the note is mapped to, else its name.
    pub name: String,
    /// The pitch its steps play.
    pub pitch: u8,
}

/// The rows a track with no drum rack shows: the General MIDI drum notes
/// most kits map.
pub const NOTES: [u8; 8] = [36, 37, 38, 39, 42, 45, 46, 49];

/// Velocities a step cycles through: normal, accent, ghost.
pub const VELOCITIES: [f32; 3] = [0.8, 1.0, 0.45];

/// The velocity after `v` in [`VELOCITIES`].
pub fn next_velocity(v: f32) -> f32 {
    let i = VELOCITIES.iter().position(|x| (x - v).abs() < 0.01).map_or(0, |i| i + 1);
    VELOCITIES[i % VELOCITIES.len()]
}

/// The rows to show on `track` for `notes`: one per pad of the track's
/// drum rack (or [`NOTES`] without one), named after its sound, then any
/// other pitch the notes use, highest first, named by pitch.
pub fn rows(doc: &Document, track: TrackId, notes: &[Note]) -> Vec<Row> {
    let pads: Vec<(u8, String)> = match crate::rack::of_track(doc, track) {
        Some(m) => crate::rack::pads(doc, m).iter().map(|p| (p.note, p.name().to_string())).collect(),
        None => NOTES.iter().map(|n| (*n, crate::euclid::note_name(*n))).collect(),
    };
    rows_for(&pads, notes)
}

/// The rows for named `pads` (note and name) and `notes`.
pub fn rows_for(pads: &[(u8, String)], notes: &[Note]) -> Vec<Row> {
    let mut v: Vec<Row> = pads.iter().map(|(p, n)| Row { name: n.clone(), pitch: *p }).collect();
    let mut extra: Vec<u8> = notes.iter().map(|n| n.pitch).filter(|p| !pads.iter().any(|(k, _)| k == p)).collect();
    extra.sort_unstable_by(|a, b| b.cmp(a));
    extra.dedup();
    v.extend(extra.into_iter().map(|p| Row { name: crate::euclid::note_name(p), pitch: p }));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::sat_time::Ticks;

    #[test]
    fn rows_add_unknown_pitches_and_velocities_cycle() {
        let n = |p| Note {
            start: Ticks(0),
            len: Ticks(240),
            pitch: p,
            velocity: 0.8,
            chance: 1.0,
            expr: sat_doc::Expr::NONE,
        };
        let pads = [(36, "kick".to_string()), (38, "snare".to_string())];
        let r = rows_for(&pads, &[n(36), n(60), n(51), n(60)]);
        assert_eq!(r.len(), 4);
        assert_eq!(r[0].name, "kick");
        assert_eq!((r[2].pitch, r[3].pitch), (60, 51));
        assert_eq!(r[2].name, "c4");
        assert_eq!(next_velocity(0.8), 1.0);
        assert_eq!(next_velocity(0.45), 0.8);
        assert_eq!(next_velocity(0.3), 0.8);
    }
}
