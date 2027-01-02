//! What a multisampler plays: loading an instrument into one, and changing
//! the keys and velocities of its recordings.

use im::Vector;
use sat_doc::{AudioFile, AudioId, Document, KeyZone, ModuleId, Op, ParamTarget};
use sat_library::{names, sfz::Knobs};

/// An instrument to load: its name, recordings, what they play, and the knobs
/// it sets.
#[derive(Debug, Clone)]
pub struct Instrument {
    /// Its name.
    pub name: String,
    /// Its recordings, as sounds of the song.
    pub files: Vec<AudioFile>,
    /// What each plays.
    pub map: Vector<KeyZone>,
    /// Knobs that differ from their defaults.
    pub knobs: Knobs,
}

/// The instrument called `name` that comes with the app.
pub fn recorded(name: &str) -> Option<Instrument> {
    let (files, map, knobs) = sat_library::recorded(name)?.instrument();
    Some(Instrument { name: name.into(), files, map, knobs })
}

/// Ops that make multisampler `module` (there, or added just before) play
/// `x`.
pub fn load(doc: &Document, module: ModuleId, x: Instrument) -> Vec<Op> {
    let new = x.files.into_iter().filter(|f| !doc.audio.contains_key(&f.id));
    let mut ops: Vec<Op> = new.map(|file| Op::AddAudio { file }).collect();
    ops.push(Op::SetModuleMap { module, map: x.map });
    ops.push(Op::RenameModule { id: module, name: x.name });
    let spec = |k: &str| crate::spec(crate::instrument::MULTI, k);
    ops.extend(x.knobs.into_iter().filter_map(|(k, v)| {
        Some(Op::SetValue { target: ParamTarget::Module { module, param: k.into() }, value: spec(k)?.clamp(v) })
    }));
    ops
}

/// The recordings that share the keys and velocities of number `i`: takes of
/// one note, which move together.
pub fn takes(map: &Vector<KeyZone>, i: usize) -> Vec<usize> {
    let Some(z) = map.get(i) else { return Vec::new() };
    let same = |o: &KeyZone| (o.keys, o.vels, o.tail) == (z.keys, z.vels, z.tail);
    (0..map.len()).filter(|k| same(&map[*k])).collect()
}

/// A side of a recording's keys and velocities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// Its lowest key.
    Low,
    /// Its highest key.
    High,
    /// Its softest velocity.
    Soft,
    /// Its strongest velocity.
    Loud,
}

fn overlap(a: (u8, u8), b: (u8, u8)) -> bool {
    a.0 <= b.1 && b.0 <= a.1
}

/// `map` with an edge of number `i` at key or velocity `to`. Its takes come
/// along, and what lies right against that edge gives way or follows, so that
/// no gap opens.
pub fn drag(map: &Vector<KeyZone>, i: usize, edge: Edge, to: u8) -> Vector<KeyZone> {
    let Some(z) = map.get(i).cloned() else { return map.clone() };
    let keys = matches!(edge, Edge::Low | Edge::High);
    let up = matches!(edge, Edge::High | Edge::Loud);
    let side = |z: &KeyZone| if keys { z.keys } else { z.vels };
    let across = |z: &KeyZone| if keys { z.vels } else { z.keys };
    let own = side(&z);
    let mine = takes(map, i);
    // those against the edge
    let beside: Vec<usize> = (0..map.len())
        .filter(|k| !mine.contains(k))
        .filter(|k| {
            let o = &map[*k];
            let meets = if up { side(o).0 as i32 == own.1 as i32 + 1 } else { side(o).1 as i32 + 1 == own.0 as i32 };
            o.tail == z.tail && overlap(across(o), across(&z)) && meets
        })
        .collect();
    // none gets smaller than one key
    let to = if up {
        let most = beside.iter().map(|k| side(&map[*k]).1 as i32 - 1).min().unwrap_or(127);
        (to as i32).clamp(own.0 as i32, most.max(own.1 as i32))
    } else {
        let least = beside.iter().map(|k| side(&map[*k]).0 as i32 + 1).max().unwrap_or(0);
        (to as i32).clamp(least.min(own.0 as i32), own.1 as i32)
    } as u8;
    let mut out = map.clone();
    let mut set = |k: usize, high: bool, v: u8| {
        let z = &mut out[k];
        let s = if keys { &mut z.keys } else { &mut z.vels };
        *(if high { &mut s.1 } else { &mut s.0 }) = v;
    };
    for k in mine {
        set(k, up, to);
    }
    for k in beside {
        set(k, !up, if up { to + 1 } else { to - 1 });
    }
    out
}

/// `map` with number `i` and its takes, as they were in `from`, played `by`
/// keys higher.
pub fn shift(from: &Vector<KeyZone>, i: usize, by: i32) -> Vector<KeyZone> {
    let Some(z) = from.get(i) else { return from.clone() };
    let by = by.clamp(-(z.keys.0 as i32), 127 - z.keys.1 as i32);
    let to = |k: u8| (k as i32 + by).clamp(0, 127) as u8;
    let mut out = from.clone();
    for k in takes(from, i) {
        let z = &mut out[k];
        z.keys = (to(z.keys.0), to(z.keys.1));
        z.root = to(z.root);
    }
    out
}

/// `map` with `audio`, a recording of key `root`, in it: between its
/// neighbours, or as another take where that key is recorded already. Returns
/// its number too.
pub fn add(map: &Vector<KeyZone>, audio: AudioId, root: u8) -> (Vector<KeyZone>, usize) {
    let mut out = map.clone();
    let hits = || map.iter().filter(|z| !z.tail);
    let mut z = KeyZone { vels: (0, 127), ..KeyZone::new(audio, root) };
    if let Some(same) = hits().filter(|o| o.root == root).max_by_key(|o| o.vels.1) {
        (z.keys, z.vels) = (same.keys, same.vels);
    } else {
        let below = hits().map(|o| o.root).filter(|r| *r < root).max();
        let above = hits().map(|o| o.root).filter(|r| *r > root).min();
        z.keys = (
            below.map_or(root.saturating_sub(12), |b| (b + root) / 2 + 1),
            above.map_or((root + 12).min(127), |a| (root + a) / 2),
        );
        // they make room, as far as their own note
        for o in out.iter_mut().filter(|o| !o.tail) {
            if o.root < root {
                o.keys.1 = o.keys.1.min(z.keys.0 - 1).max(o.keys.0);
            } else {
                o.keys.0 = o.keys.0.max(z.keys.1 + 1).min(o.keys.1);
            }
        }
    }
    out.push_back(z);
    let i = out.len() - 1;
    (out, i)
}

/// The note in the name of a recording.
pub fn named(name: &str) -> Option<u8> {
    names::said(name).key
}

#[cfg(test)]
mod tests {
    use super::*;

    type Side = (u8, u8);

    fn map(all: &[(Side, Side)]) -> Vector<KeyZone> {
        let id = || AudioId::new();
        all.iter().map(|(keys, vels)| KeyZone { keys: *keys, vels: *vels, ..KeyZone::new(id(), keys.0) }).collect()
    }

    fn of(m: &Vector<KeyZone>) -> Vec<((u8, u8), (u8, u8))> {
        m.iter().map(|z| (z.keys, z.vels)).collect()
    }

    #[test]
    fn an_edge_moves_takes_and_neighbours_along() {
        let low = (40, 49);
        let m = map(&[(low, (0, 63)), (low, (64, 127)), (low, (64, 127)), ((50, 60), (0, 127))]);
        // the top of both loud takes; the next key range gives way
        let d = drag(&m, 1, Edge::High, 54);
        assert_eq!(of(&d), [(low, (0, 63)), ((40, 54), (64, 127)), ((40, 54), (64, 127)), ((55, 60), (0, 127))]);
        // never over what is beside it
        assert_eq!(drag(&m, 1, Edge::High, 90)[3].keys, (60, 60));
        assert_eq!(drag(&m, 0, Edge::Loud, 80)[2].vels, (81, 127));
        assert_eq!(drag(&m, 1, Edge::Soft, 10)[0].vels, (0, 9));
        assert_eq!(drag(&m, 0, Edge::Low, 99)[0].keys, (49, 49));
        let all = [Edge::Low, Edge::High, Edge::Soft, Edge::Loud];
        for (i, e, to) in (0..4).flat_map(|i| all.iter().flat_map(move |e| [0, 50, 127].map(|t| (i, *e, t)))) {
            assert!(drag(&m, i, e, to).iter().all(|z| z.keys.0 <= z.keys.1 && z.vels.0 <= z.vels.1), "{i} {e:?} {to}");
        }
        let s = shift(&m, 3, 100);
        assert_eq!((s[3].keys, s[3].root), ((117, 127), 117));
    }

    #[test]
    fn a_recording_goes_between_the_others() {
        let (m, _) = add(&Vector::new(), AudioId::new(), 60);
        assert_eq!(of(&m), [((48, 72), (0, 127))]);
        let (m, i) = add(&m, AudioId::new(), 66);
        assert_eq!((i, of(&m)), (1, vec![((48, 63), (0, 127)), ((64, 78), (0, 127))]));
        let (m, i) = add(&m, AudioId::new(), 66);
        assert_eq!(takes(&m, i), [1, 2]);
    }
}
