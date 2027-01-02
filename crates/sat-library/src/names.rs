//! Works out what the recordings in a folder play from their names, such as
//! `Piano_C#3_mf_rr2.wav`.

use sat_doc::{AudioId, KeyZone};

/// Words for how hard a note was played, softest first.
const STRENGTHS: [&str; 10] = ["ppp", "pp", "p", "mp", "mf", "f", "ff", "fff", "ffff", "sfz"];

/// What a name says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Said {
    /// The note.
    pub key: Option<u8>,
    /// How hard it was played, by any order.
    pub strength: u32,
    /// Which of several takes it is.
    pub take: u32,
    /// It is the sound of letting go.
    pub tail: bool,
}

/// The words in `name`: runs of letters, digits and signs that belong
/// together.
fn words(name: &str) -> Vec<String> {
    let split = |c: char| !(c.is_ascii_alphanumeric() || c == '#');
    name.split(split).filter(|w| !w.is_empty()).map(str::to_ascii_lowercase).collect()
}

/// A number behind one of `heads`: `v12`, `vel3`.
fn numbered(w: &str, heads: &[&str]) -> Option<u32> {
    heads.iter().find_map(|h| w.strip_prefix(h)?.parse().ok())
}

/// Reads one name.
pub fn said(name: &str) -> Said {
    let mut out = Said::default();
    let words = words(name);
    for (i, w) in words.iter().enumerate() {
        if let Some(n) = numbered(w, &["rr", "take", "seq", "alt"]) {
            out.take = n;
        } else if let Some(n) = numbered(w, &["v", "vel", "velocity", "layer", "dyn"]) {
            out.strength = n;
        } else if let Some(n) = STRENGTHS.iter().position(|s| s == w) {
            out.strength = n as u32 + 1;
        } else if ["rel", "release", "noteoff"].contains(&w.as_str()) {
            out.tail = true;
        } else if w.starts_with(|c: char| c.is_ascii_lowercase())
            && let Some(n) = crate::sfz::note(w).or_else(|| stuck(w))
        {
            // the last note in the name: what comes before is the instrument
            out.key = u8::try_from(n).ok().filter(|n| *n < 128).or(out.key);
        } else if let ("rr" | "take", Some(n)) = (w.as_str(), words.get(i + 1).and_then(|n| n.parse().ok())) {
            out.take = n;
        }
    }
    // no note by name: a number that can be one, if there is just one
    if out.key.is_none() {
        let mut numbers = words.iter().filter_map(|w| w.parse::<u8>().ok()).filter(|n| (12..=120).contains(n));
        out.key = numbers.next().filter(|_| numbers.next().is_none());
    }
    out
}

/// A note with its strength stuck to it, as in `a4v7`.
fn stuck(w: &str) -> Option<i32> {
    crate::sfz::note(&w[..w.find('v').filter(|i| *i > 1)?])
}

/// What recordings with these names play, in the same order: each key goes
/// halfway to the next recorded one, and the strengths share the velocities.
/// `None` for those whose note is not known.
pub fn lay_out(said: &[Said]) -> Vec<Option<KeyZone>> {
    let mut out = Vec::new();
    for s in said {
        let Some(key) = s.key else {
            out.push(None);
            continue;
        };
        let like = || said.iter().filter(|o| o.tail == s.tail && o.key.is_some());
        let mut strengths: Vec<u32> = like().filter(|o| o.key == s.key).map(|o| o.strength).collect();
        strengths.sort_unstable();
        strengths.dedup();
        let (n, at) = (strengths.len() as u32, strengths.iter().position(|x| *x == s.strength).unwrap_or(0) as u32);
        let edge = |i: u32| (128 * i / n) as u8;
        // keys recorded as strongly as this one, counted from the top where
        // some miss the soft ones
        let below = like().filter_map(|o| o.key).filter(|k| *k < key).max();
        let above = like().filter_map(|o| o.key).filter(|k| *k > key).min();
        out.push(Some(KeyZone {
            keys: (
                below.map_or(key.saturating_sub(12), |b| (b + key) / 2 + 1),
                above.map_or((key + 12).min(127), |a| (key + a) / 2),
            ),
            vels: (edge(at), edge(at + 1) - 1),
            tail: s.tail,
            ..KeyZone::new(AudioId(uuid::Uuid::nil()), key)
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_the_note_the_strength_and_the_take() {
        let s = |n: &str| {
            let s = said(n);
            (s.key, s.strength, s.take)
        };
        assert_eq!(s("Piano_C#3_mf_rr2"), (Some(49), 5, 2));
        assert_eq!(s("susvib_A2_v1_1"), (Some(45), 1, 0));
        assert_eq!(s("A4v7"), (Some(69), 0, 0));
        assert_eq!(s("Bass 2 - Eb1 - vel3"), (Some(27), 3, 0));
        assert_eq!(s("strings 60 take 3"), (Some(60), 0, 3));
        assert_eq!(s("harp-072"), (Some(72), 0, 0));
        assert_eq!(s("snare"), (None, 0, 0));
        assert!(said("C4 release").tail);
    }

    #[test]
    fn recordings_share_the_keys_and_velocities() {
        let names = ["C3_v1", "C3_v2", "G3_v1", "G3_v2_rr1", "G3_v2_rr2", "noise"];
        let z = lay_out(&names.map(said));
        let of = |i: usize| z[i].as_ref().map(|z| (z.root, z.keys, z.vels));
        assert_eq!(of(0), Some((48, (36, 51), (0, 63))));
        assert_eq!(of(1), Some((48, (36, 51), (64, 127))));
        assert_eq!(of(2), Some((55, (52, 67), (0, 63))));
        assert_eq!(of(3), of(4), "takes of each other");
        assert_eq!(of(5), None);
    }
}
