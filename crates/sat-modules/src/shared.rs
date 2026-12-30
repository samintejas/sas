//! Settings a module shares with the whole song. A scale or groove module
//! plays the project's, so a change in one shows in all of them, or its
//! own. The chord builder, the turing, the chord and the quantizer follow the project's scale unless
//! they have their own, and so does the piano roll.
//!
//! What the project shares lives in the document. [`overlay`] puts it over
//! a module's own values wherever they are read, and [`route`] sends edits
//! of a shared value to the document instead of the module.

use sat_doc::{Document, Key, Module, ModuleId, Note, Op, ParamTarget, TrackId};
use sat_dsp::scale;

use crate::instrument::QUANTIZE;
use crate::notefx::{CHORD, GROOVE, SCALE};
use crate::{TURING, chords::CHORD_BUILDER, groove};

/// The parameter that says whose settings a module uses.
pub const SHARE: &str = "share";
/// What it can say.
pub const WHOSE: &[&str] = &["project", "own"];
/// A scale module's parameter: written notes move when its scale changes.
pub const MOVE: &str = "move";

/// The parameter of `kind` that says whose settings it uses, if it can use
/// the project's.
fn share_key(kind: &str) -> Option<&'static str> {
    match kind {
        SCALE | GROOVE | QUANTIZE | CHORD => Some(SHARE),
        TURING | CHORD_BUILDER => Some("key"),
        _ => None,
    }
}

/// Does `m` use the project's settings?
pub fn follows(m: &Module) -> bool {
    share_key(&m.kind).is_some_and(|k| m.params.get(k).copied().unwrap_or(0.0) < 0.5)
}

/// Puts the project's settings over `m`'s own, when it follows them. (The
/// chord builder reads the project's key by itself.)
pub fn overlay(doc: &Document, m: &mut Module) {
    if !follows(m) {
        return;
    }
    match m.kind.as_str() {
        SCALE | TURING | QUANTIZE | CHORD => {
            m.params.insert("root".into(), doc.key.root as f32);
            m.params.insert("scale".into(), doc.key.scale as f32);
        }
        GROOVE => {
            let g = groove::of_project(doc);
            for s in groove::all_specs() {
                m.params.insert(s.key.into(), g.values.get(s.key).copied().unwrap_or(s.default));
            }
        }
        _ => {}
    }
}

/// The project's value for `key` on `m`, when `m` follows the project in it.
pub fn value(doc: &Document, m: &Module, key: &str) -> Option<f32> {
    if !follows(m) {
        return None;
    }
    match (m.kind.as_str(), key) {
        (SCALE | TURING | QUANTIZE | CHORD, "root") => Some(doc.key.root as f32),
        (SCALE | TURING | QUANTIZE | CHORD, "scale") => Some(doc.key.scale as f32),
        (GROOVE, k) => {
            let s = groove::value_spec(k)?;
            Some(if doc.groove.is_default() {
                groove::of_project(doc).values.get(k).copied().unwrap_or(s.default)
            } else {
                doc.groove.values.get(k).copied().unwrap_or(s.default)
            })
        }
        _ => None,
    }
}

/// What `target` is set to, before anything moves it: the project's value
/// where a module follows it.
pub fn base_value(doc: &Document, target: &ParamTarget) -> Option<f32> {
    if let ParamTarget::Module { module, param } = target
        && let Some(v) = doc.modules.get(module).and_then(|m| value(doc, m, param))
    {
        return Some(v);
    }
    doc.base_value(target)
}

/// The scale `track` is in: its own scale module's, or the project's.
pub fn key_of(doc: &Document, track: TrackId) -> Key {
    let own = |m: &&Module| m.kind == SCALE && !follows(m);
    let Some(zone) = doc.tracks.get(&track).and_then(|t| t.source_zone) else { return doc.key };
    match doc.modules_on(zone).filter(own).min_by_key(|m| m.id) {
        Some(m) => Key { root: own_value(m, "root") as u8, scale: own_value(m, "scale") as u8 },
        None => doc.key,
    }
}

fn own_value(m: &Module, key: &str) -> f32 {
    let Some(s) = crate::spec(&m.kind, key) else { return 0.0 };
    s.clamp(m.params.get(key).copied().unwrap_or(s.default))
}

/// `pitch` moved from one key to another, keeping its step of the scale. A
/// note between two steps stays between them. The root goes the short way.
pub fn move_pitch(pitch: u8, from: Key, to: Key) -> u8 {
    let (a, b) = (scale::degrees(from.scale as usize), scale::degrees(to.scale as usize));
    let mut up = (to.root as i32 - from.root as i32).rem_euclid(12);
    if up > 6 {
        up -= 12;
    }
    let rel = pitch as i32 - from.root as i32;
    let (octave, pc) = (rel.div_euclid(12), rel.rem_euclid(12));
    let base = from.root as i32 + up + octave * 12;
    let out = if a.len() == b.len() {
        // the step at or under the note, and how far over it the note is
        let i = a.iter().rposition(|d| *d as i32 <= pc).unwrap_or(0);
        base + b[i] as i32 + (pc - a[i] as i32)
    } else if a.contains(&(pc as u8)) {
        scale::quantize((base + pc) as f32, to.root as i32, to.scale as usize) as i32
    } else {
        base + pc
    };
    out.clamp(0, 127) as u8
}

/// Ops that move the written notes of `tracks` from one key to another. The
/// tracks whose notes pick sounds, not pitches, stay as they are.
fn move_notes(doc: &Document, tracks: &[TrackId], from: Key, to: Key) -> Vec<Op> {
    let mut ops = Vec::new();
    for ((m, c), p) in doc.patterns.iter() {
        let Some(module) = doc.modules.get(m).filter(|m| m.kind == crate::PIANO_ROLL) else { continue };
        let Some(track) = doc.zones.get(&module.zone).map(|z| z.track) else { continue };
        if p.notes.is_empty() || !tracks.contains(&track) || crate::rack::of_track(doc, track).is_some() {
            continue;
        }
        let notes = p.notes.iter().map(|n| Note { pitch: move_pitch(n.pitch, from, to), ..*n }).collect();
        ops.push(Op::WritePattern { module: *m, clip: *c, notes });
    }
    ops
}

fn set(module: ModuleId, key: &str, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module, param: key.into() }, value }
}

/// `ops` with the edits of shared settings sent where they belong:
/// - a value of a module that follows the project becomes the project's,
///   so it shows in the whole song;
/// - a module set to its own starts from what it played until then;
/// - a scale picked on a chord builder, turing, chord or quantizer gives it
///   its own;
/// - with "move notes" on, the notes written in the old scale move along.
pub fn route(doc: &Document, ops: Vec<Op>) -> Vec<Op> {
    let ours = |op: &Op| match op {
        Op::SetValue { target: ParamTarget::Module { module, .. }, .. } | Op::SetModuleText { module, .. } => {
            doc.modules.get(module).is_some_and(|m| share_key(&m.kind).is_some())
        }
        _ => false,
    };
    if !ops.iter().any(ours) {
        return ops;
    }
    let mut out = Vec::new();
    // (whose module, the key before and after)
    let mut key: Option<(ModuleId, Key)> = None;
    let mut groove = None;
    // modules this batch gives their own settings
    let mut own: Vec<ModuleId> = Vec::new();
    for op in ops {
        let shares = |m: &Module| follows(m) && !own.contains(&m.id);
        let (module, param, v) = match &op {
            Op::SetValue { target: ParamTarget::Module { module, param }, value } => (*module, param.as_str(), *value),
            Op::SetModuleText { module, text } => {
                match doc.modules.get(module) {
                    Some(m) if m.kind == GROOVE && shares(m) => {
                        groove.get_or_insert_with(|| groove::of_project(doc)).name = text.clone();
                    }
                    _ => out.push(op),
                }
                continue;
            }
            _ => {
                out.push(op);
                continue;
            }
        };
        let Some(m) = doc.modules.get(&module).filter(|m| share_key(&m.kind).is_some()) else {
            out.push(op);
            continue;
        };
        let share = share_key(&m.kind).unwrap();
        if param == share && v >= 0.5 && shares(m) {
            // its own from here on, starting from the project's
            match m.kind.as_str() {
                GROOVE => out.extend(groove::set_ops(module, &groove::of_project(doc))),
                CHORD_BUILDER => {
                    let k = crate::chords::Key::of_project(doc.key);
                    out.extend([set(module, "root", k.root as f32), set(module, "scale", k.scale as f32)]);
                }
                _ => out.extend([set(module, "root", doc.key.root as f32), set(module, "scale", doc.key.scale as f32)]),
            }
            out.push(op);
            own.push(module);
            continue;
        }
        let in_key = matches!(param, "root" | "scale");
        match m.kind.as_str() {
            SCALE if in_key => {
                let k = &mut key.get_or_insert_with(|| {
                    (
                        module,
                        if shares(m) {
                            doc.key
                        } else {
                            Key { root: own_value(m, "root") as u8, scale: own_value(m, "scale") as u8 }
                        },
                    )
                });
                let v = crate::spec(SCALE, param).map_or(v, |s| s.clamp(v)) as u8;
                if param == "root" {
                    k.1.root = v
                } else {
                    k.1.scale = v
                }
                if !shares(m) {
                    out.push(op);
                }
            }
            GROOVE if shares(m) && groove::value_spec(param).is_some() => {
                groove.get_or_insert_with(|| groove::of_project(doc)).values.insert(param.to_string(), v);
            }
            TURING | CHORD_BUILDER | QUANTIZE | CHORD if in_key && shares(m) => {
                let k = crate::chords::Key::of_project(doc.key);
                let (root, scale) = if m.kind != CHORD_BUILDER {
                    (doc.key.root as f32, doc.key.scale as f32)
                } else {
                    (k.root as f32, k.scale as f32)
                };
                let (root, scale) = if param == "root" { (v, scale) } else { (root, v) };
                out.extend([set(module, "root", root), set(module, "scale", scale), set(module, share, 1.0)]);
            }
            _ => out.push(op),
        }
    }
    if let Some(groove) = groove {
        out.push(Op::SetGroove { groove });
    }
    if let Some((id, to)) = key {
        let m = &doc.modules[&id];
        let zone_track = doc.zones.get(&m.zone).map(|z| z.track);
        let (from, tracks): (Key, Vec<TrackId>) = if follows(m) {
            out.push(Op::SetKey { key: to });
            // a track with a scale of its own is not in the project's
            let own = |t: TrackId| {
                doc.tracks[&t].source_zone.is_some_and(|z| doc.modules_on(z).any(|m| m.kind == SCALE && !follows(m)))
            };
            (doc.key, doc.tracks.keys().copied().filter(|t| !own(*t)).collect())
        } else {
            (zone_track.map_or(doc.key, |t| key_of(doc, t)), zone_track.into_iter().collect())
        };
        if own_value(m, MOVE) >= 0.5 && from != to {
            out.extend(move_notes(doc, &tracks, from, to));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::{Color, History, ZoneKind, sat_time::Ticks};

    const A_MINOR: Key = Key { root: 9, scale: 2 };
    const C_MAJOR: Key = Key { root: 0, scale: 1 };

    struct Track {
        id: TrackId,
        roll: ModuleId,
        fx: ModuleId,
        clip: sat_doc::ClipId,
    }

    /// A track whose piano roll plays c e g through a module of `kind`.
    fn track(h: &mut History, kind: &str) -> Track {
        let (id, op) = Op::add_track("t", None, 0);
        h.apply("track", [op]).unwrap();
        let zone = h.doc().zones.values().find(|z| z.track == id && z.kind == ZoneKind::Source).unwrap().id;
        let (roll, op) = crate::add_module(h.doc(), zone, crate::PIANO_ROLL, (0.0, 0.0));
        h.apply("roll", [op]).unwrap();
        let (fx, op) = crate::add_module(h.doc(), zone, kind, (200.0, 0.0));
        h.apply("fx", [op]).unwrap();
        let clip = sat_doc::ClipId::new();
        let notes = [(0, 60), (240, 64), (480, 67)]
            .map(|(t, p)| crate::step_note(Ticks(t), Ticks(120), p, 0.8))
            .into_iter()
            .collect();
        let cable = Op::Connect {
            id: sat_doc::CableId::new(),
            from: sat_doc::PortRef::new(roll, "notes"),
            to: sat_doc::Endpoint::Port(sat_doc::PortRef::new(fx, "in")),
        };
        let add = Op::AddClip {
            id: clip,
            track: id,
            name: "c".into(),
            color: Color(0),
            length: Ticks(3840),
            looped: true,
            seed: 1,
        };
        h.apply(
            "clip",
            [
                cable,
                add,
                Op::WritePattern { module: roll, clip, notes },
                Op::SetClipSource { clip, module: fx, on: true },
            ],
        )
        .unwrap();
        Track { id, roll, fx, clip }
    }

    fn edit(h: &mut History, ops: Vec<Op>) {
        let ops = route(h.doc(), ops);
        h.apply("edit", ops).unwrap();
    }

    fn pitches(h: &History, m: ModuleId, t: &Track) -> Vec<u8> {
        crate::effective_notes(h.doc(), m, t.clip).iter().map(|n| n.pitch).collect()
    }

    #[test]
    fn a_change_in_one_scale_module_shows_in_every_one_on_the_project() {
        let mut h = History::new(Document::new(1), 100);
        let (a, b) = (track(&mut h, SCALE), track(&mut h, SCALE));
        assert_eq!(pitches(&h, a.fx, &a), [60, 64, 67]);
        // c minor, picked on the first
        edit(&mut h, vec![set(a.fx, "scale", 2.0)]);
        assert_eq!(h.doc().key, Key { root: 0, scale: 2 });
        assert_eq!(pitches(&h, b.fx, &b), [60, 63, 67]);
        assert_eq!(crate::macros::value(h.doc(), b.fx, "scale"), Some(2.0));
        assert_eq!(pitches(&h, b.roll, &b), [60, 64, 67], "the written notes stay");
        // the second gets its own: it starts as the project's and then goes its own way
        edit(&mut h, vec![set(b.fx, SHARE, 1.0)]);
        assert_eq!(pitches(&h, b.fx, &b), [60, 63, 67]);
        edit(&mut h, vec![set(b.fx, "scale", 1.0)]);
        assert_eq!(h.doc().key.scale, 2);
        assert_eq!((key_of(h.doc(), a.id).scale, key_of(h.doc(), b.id).scale), (2, 1));
        assert_eq!(pitches(&h, a.fx, &a), [60, 63, 67]);
        assert_eq!(pitches(&h, b.fx, &b), [60, 64, 67]);
    }

    #[test]
    fn written_notes_move_with_the_scale_when_asked() {
        let mut h = History::new(Document::new(1), 100);
        let (a, b) = (track(&mut h, SCALE), track(&mut h, SCALE));
        edit(&mut h, vec![set(b.fx, SHARE, 1.0)]);
        edit(&mut h, vec![set(a.fx, MOVE, 1.0)]);
        edit(&mut h, vec![set(a.fx, "scale", 2.0), set(a.fx, "root", 2.0)]);
        assert_eq!(pitches(&h, a.roll, &a), [62, 65, 69], "d minor");
        assert_eq!(pitches(&h, b.roll, &b), [60, 64, 67], "in a scale of its own");
        h.undo();
        assert_eq!(pitches(&h, a.roll, &a), [60, 64, 67], "one step back");
    }

    #[test]
    fn pitches_keep_their_step() {
        assert_eq!([60, 64, 67].map(|p| move_pitch(p, C_MAJOR, A_MINOR)), [57, 60, 64]);
        assert_eq!(move_pitch(61, C_MAJOR, Key { root: 2, scale: 1 }), 63, "between two steps");
        for p in 0..=127 {
            assert_eq!(move_pitch(p, C_MAJOR, C_MAJOR), p);
            // into five notes: in the scale
            let to = Key { root: 9, scale: 11 };
            if scale::contains(p as i32, 0, 1) && (7..120).contains(&p) {
                assert!(scale::contains(move_pitch(p, C_MAJOR, to) as i32, 9, 11), "{p}");
            }
        }
    }

    #[test]
    fn grooves_are_shared_taken_apart_and_committed() {
        let mut h = History::new(Document::new(1), 100);
        let (a, b) = (track(&mut h, GROOVE), track(&mut h, GROOVE));
        let starts = |h: &History, m: ModuleId, t: &Track| -> Vec<i64> {
            crate::effective_notes(h.doc(), m, t.clip).iter().map(|n| n.start.0).collect()
        };
        assert_eq!(starts(&h, a.fx, &a), [0, 240 + 38, 480]);
        edit(&mut h, groove::set_ops(a.fx, &groove::named("mpc 16-66").unwrap()));
        assert_eq!(h.doc().groove.name, "mpc 16-66");
        assert_eq!(starts(&h, b.fx, &b), [0, 240 + 82, 480]);
        edit(&mut h, vec![set(b.fx, SHARE, 1.0), set(b.fx, "amount", 0.0)]);
        assert_eq!(starts(&h, b.fx, &b), [0, 240, 480]);
        assert_eq!(groove::of(h.doc(), &h.doc().modules[&b.fx]).name, "mpc 16-66");
        assert_eq!(starts(&h, a.fx, &a), [0, 240 + 82, 480]);
        // committed: the notes have it, the module lets them through
        let heard = crate::effective_notes(h.doc(), a.fx, a.clip);
        let ops = groove::commit(h.doc(), a.clip).unwrap();
        edit(&mut h, ops);
        assert_eq!(crate::effective_notes(h.doc(), a.fx, a.clip), heard);
        assert_eq!(crate::effective_notes(h.doc(), a.roll, a.clip), heard);
        assert!(groove::commit(h.doc(), a.clip).is_none(), "once");
    }

    #[test]
    fn a_scale_picked_on_a_turing_is_its_own() {
        let mut h = History::new(Document::new(1), 100);
        let (id, op) = Op::add_track("t", None, 0);
        h.apply("track", [op]).unwrap();
        let zone = h.doc().tracks[&id].source_zone.unwrap();
        let (m, op) = crate::add_module(h.doc(), zone, TURING, (0.0, 0.0));
        h.apply("turing", [op, Op::SetKey { key: A_MINOR }]).unwrap();
        assert_eq!(crate::macros::value(h.doc(), m, "root"), Some(9.0));
        edit(&mut h, vec![set(m, "scale", 11.0)]);
        assert_eq!(h.doc().key, A_MINOR);
        let v = |k| crate::macros::value(h.doc(), m, k).unwrap();
        assert_eq!((v("key"), v("root"), v("scale")), (1.0, 9.0, 11.0));
    }
}
