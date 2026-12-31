//! Converting old projects as they load.
//!
//! The drum sequencer is gone: each one becomes a euclid with a lane per row
//! it showed (its track's drum rack pads, then any other pitch its clips
//! play), no pulses, so every lane is a plain step row, and each clip's
//! notes become forced steps with their velocity and chance. A note that
//! does not sit on a step (off the grid, another length, with expressions)
//! stays as a hand-added note, so the clip plays exactly as before.
//!
//! A single-lane euclid's old note edits that sit on its steps become step
//! edits too.
//!
//! A vco's card grew when it got a sync input and a pulse width: what was
//! patched under one moves down to make room.
//!
//! A scale module could only have its own scale, and a turing one of five
//! of its own, from its lowest note: they keep them.
//!
//! Groove modules set to the project shared its groove's knobs too, and a
//! chord builder set to the project followed a scale module on its track:
//! they get the knobs, and the scale, as their own.
//!
//! A sampler given another sound kept the slices of the one before, and was
//! silent on most keys: slices past the end of its sound go.
//!
//! Clips no longer have inlets: a cable into a clip becomes its source
//! cabled into the track's instrument and on in that clip.
//!
//! Clips no longer share note modules: each gets its own of the ones it
//! used (see [`crate::own`]).

use im::Vector;
use sat_doc::sat_time::Ticks;
use sat_doc::{Document, ModuleId, Note, Overrides, Step};

use crate::euclid::{self, Params};
use crate::{DRUM_SEQ, EUCLID};

/// The drum sequencer's step length.
pub const DRUM_RATE: Ticks = Ticks(sat_doc::sat_time::PPQ / 4);
/// The velocity a drum sequencer step was entered at.
pub const DRUM_VEL: f32 = 0.8;

/// Converts what this build no longer edits; returns how many modules
/// changed.
pub fn upgrade(doc: &mut Document) -> usize {
    let ids: Vec<ModuleId> = doc.modules.values().filter(|m| m.kind == DRUM_SEQ).map(|m| m.id).collect();
    let mut n = 0;
    for id in ids {
        drum_seq(doc, id);
        n += 1;
    }
    let ids: Vec<ModuleId> = doc
        .modules
        .values()
        .filter(|m| m.kind == EUCLID && euclid::lane_count(m) == 1)
        .filter(|m| doc.patterns.iter().any(|((pm, _), p)| *pm == m.id && !p.overrides.is_empty()))
        .map(|m| m.id)
        .collect();
    for id in ids {
        n += usize::from(euclid_edits(doc, id));
    }
    own_scales(doc);
    n += old_sharing(doc);
    n += old_outs(doc);
    let mut old: Vec<sat_doc::Module> = doc.modules.values().cloned().collect();
    old.sort_by_key(|m| m.zone);
    for zone in old.chunk_by_mut(|a, b| a.zone == b.zone) {
        make_room(&mut zone.iter_mut().map(|m| (m.kind.as_str(), &mut m.params, &mut m.pos)).collect::<Vec<_>>());
        for m in zone {
            if doc.modules[&m.id] != *m {
                doc.modules.insert(m.id, m.clone());
            }
        }
    }
    n += stale_slices(doc);
    n += clip_inlets(doc);
    n + usize::from(crate::own::settle_in(doc))
}

/// Takes the slices off samplers whose sound ends before the last of them:
/// they were made for another sound.
fn stale_slices(doc: &mut Document) -> usize {
    let ends = |m: &sat_doc::Module| m.audio.and_then(|a| doc.audio.get(&a)).map(|f| f.frames);
    let stale = |m: &&sat_doc::Module| m.slices.last().zip(ends(m)).is_some_and(|(s, end)| *s >= end);
    let ids: Vec<ModuleId> = doc.modules.values().filter(stale).map(|m| m.id).collect();
    for id in &ids {
        if let Some(m) = doc.modules.get_mut(id) {
            m.slices = Vector::new();
        }
    }
    ids.len()
}

/// How much taller a vco's card got when it was given a sync input and a
/// pulse width.
const VCO_GREW: f32 = 80.0;
/// How much taller a note in's card got with its pressure and slide outs
/// (added at the same time).
const NOTE_IN_GREW: f32 = 44.0;
/// Cards closer together than this sideways are in one column.
const COLUMN: f32 = 172.0;

/// A module's kind, parameters and place on the canvas.
pub(crate) type Placed<'a> = (&'a str, &'a mut im::OrdMap<String, f32>, &'a mut (f32, f32));

/// Moves the modules under each vco from before it had a pulse width (and
/// under the note in beside it) down by as much as their cards grew, and
/// gives the vco the width it had. The modules share a zone.
pub(crate) fn make_room(mods: &mut [Placed]) {
    use crate::instrument::{NOTE_IN, VCO};
    let old = |m: &Placed| m.0 == VCO && !m.1.contains_key("pw");
    if !mods.iter().any(old) {
        return;
    }
    let grew = |m: &Placed| match m.0 {
        NOTE_IN => NOTE_IN_GREW,
        _ if old(m) => VCO_GREW,
        _ => 0.0,
    };
    let tall: Vec<((f32, f32), f32)> = mods.iter().map(|m| (*m.2, grew(m))).filter(|t| t.1 > 0.0).collect();
    for m in mods.iter_mut() {
        if old(m) {
            m.1.insert("pw".into(), 0.5);
        }
        let (x, y) = *m.2;
        let over = tall.iter().filter(|((tx, ty), _)| (tx - x).abs() < COLUMN && *ty < y);
        m.2.1 += over.map(|t| t.1).sum::<f32>();
    }
}

/// Keeps the scales of modules from before they could follow the project's.
fn own_scales(doc: &mut Document) {
    use crate::{TURING, shared::SHARE};
    let old = |m: &&sat_doc::Module| {
        (keyed(&m.kind) && !m.params.contains_key(SHARE)) || (m.kind == TURING && !m.params.contains_key("key"))
    };
    let mods: Vec<sat_doc::Module> = doc.modules.values().filter(old).cloned().collect();
    for mut m in mods {
        own_scale(&m.kind, &mut m.params);
        doc.modules.insert(m.id, m);
    }
}

/// Keeps modules from before the song's and named settings sounding as they
/// did; returns how many changed.
fn old_sharing(doc: &mut Document) -> usize {
    use crate::{chords, groove, notefx, shared};
    if !std::mem::take(&mut doc.old_sharing) {
        return 0;
    }
    let knobs: Vec<(String, f32)> = groove::KNOBS
        .iter()
        .map(|k| (k.key.to_string(), doc.groove.values.get(k.key).copied().unwrap_or(k.default)))
        .collect();
    for (k, _) in &knobs {
        doc.groove.values.remove(k);
    }
    let mods: Vec<sat_doc::Module> =
        doc.modules.values().filter(|m| shared::uses(doc, m) == Some(shared::Uses::Song)).cloned().collect();
    let mut n = 0;
    for mut m in mods {
        if m.kind == notefx::GROOVE {
            m.params.extend(knobs.iter().cloned());
        } else if m.kind == chords::CHORD_BUILDER {
            // the first scale module of its own on the track, in id order
            let own = doc.modules_on(m.zone).filter(|s| s.kind == notefx::SCALE);
            let own = own.filter(|s| shared::uses(doc, s) == Some(shared::Uses::Custom)).min_by_key(|s| s.id);
            let Some(k) = own.map(|s| chords::Key::of_scale(shared::played_key(doc, s))) else { continue };
            let its = [("root", k.root as f32), ("scale", k.scale as f32), ("key", shared::Uses::Custom.value())];
            m.params.extend(its.map(|(k, v)| (k.to_string(), v)));
        } else {
            continue;
        }
        doc.modules.insert(m.id, m);
        n += 1;
    }
    n
}

/// Plugs in the instruments of a project from before their sound needed a
/// cable to be heard, and takes out the cables that carried nothing then, so
/// it sounds as it did; returns how many tracks changed.
fn old_outs(doc: &mut Document) -> usize {
    use crate::{fx, instrument as ins};
    use sat_doc::{Cable, CableId, Endpoint, Module, PortRef};
    if !std::mem::take(&mut doc.old_outs) {
        return 0;
    }
    let mut n = 0;
    let zones: Vec<_> = doc.tracks.values().filter_map(|t| Some((t.instrument_zone?, *t.fx_zones.front()?))).collect();
    for (zone, fx_zone) in zones {
        let voice = doc.modules_on(zone).any(|m| m.kind == ins::VOICE_OUT);
        // a voice patch played alone, then a drum rack did
        let rack = doc.modules_on(zone).find(|m| m.kind == ins::DRUM_RACK).map(|m| m.id);
        let heard = |m: &Module| !voice && ins::plays(&m.kind) && rack.is_none_or(|r| r == m.id);
        let dead: Vec<CableId> = doc
            .cables_on(fx_zone)
            .filter(|k| {
                let from = doc.modules.get(&k.from.module).filter(|m| m.zone == zone);
                from.is_some_and(|m| !heard(m) && (ins::native(&m.kind) || !voice))
            })
            .map(|k| k.id)
            .collect();
        let entry = doc.modules_on(fx_zone).find(|m| m.kind == fx::FX_IN).map(|m| m.id);
        let loose = |m: &&Module| heard(m) && !doc.cables.values().any(|k| k.from.module == m.id);
        let from: Vec<_> = doc.modules_on(zone).filter(loose).map(|m| m.id).collect();
        n += usize::from(!dead.is_empty() || !from.is_empty());
        for id in dead {
            doc.cables.remove(&id);
        }
        for m in from {
            let Some(entry) = entry else { continue };
            let to = Endpoint::Port(PortRef::new(entry, "in"));
            let k = Cable { id: CableId::new(), zone: fx_zone, from: PortRef::new(m, "out"), to };
            doc.cables.insert(k.id, k);
        }
    }
    n
}

/// Kinds with a scale that could once only be their own.
fn keyed(kind: &str) -> bool {
    [crate::notefx::SCALE, crate::notefx::CHORD, crate::instrument::QUANTIZE].contains(&kind)
}

/// Gives a scale or turing from before the project's scale its own.
pub(crate) fn own_scale(kind: &str, params: &mut im::OrdMap<String, f32>) {
    use crate::{TURING, shared::SHARE};
    if keyed(kind) && !params.contains_key(SHARE) {
        params.insert(SHARE.into(), 1.0);
    }
    if kind == TURING && !params.contains_key("key") {
        // chromatic, major, minor, penta, dorian
        let was = params.get("scale").map_or(3, |v| v.round().max(0.0) as usize);
        params.insert("scale".into(), [0.0, 1.0, 2.0, 11.0, 3.0][was.min(4)]);
        let low = params.get("low").copied().unwrap_or(48.0);
        params.insert("root".into(), low.round().rem_euclid(12.0));
        params.insert("key".into(), 1.0);
    }
}

/// Turns each cable into a clip into the clip playing that source.
fn clip_inlets(doc: &mut Document) -> usize {
    let cables: Vec<sat_doc::Cable> =
        doc.cables.values().filter(|k| matches!(k.to, sat_doc::Endpoint::Inlet(_))).cloned().collect();
    for k in &cables {
        let sat_doc::Endpoint::Inlet(clip) = k.to else { continue };
        doc.cables.remove(&k.id);
        let Some(track) = doc.clips.get(&clip).map(|c| c.track) else { continue };
        let module = k.from.module;
        if doc.modules.get(&module).is_some_and(|m| crate::gives_notes(&m.kind)) {
            for op in crate::feed_ops(doc, track, module) {
                let _ = sat_doc::apply(doc, op);
            }
        }
        let _ = sat_doc::apply(doc, sat_doc::Op::SetClipSource { clip, module, on: true });
    }
    cables.len()
}

fn drum_seq(doc: &mut Document, id: ModuleId) {
    let m = doc.modules[&id].clone();
    let track = doc.tracks.values().find(|t| t.source_zone == Some(m.zone)).map(|t| t.id);
    let pads: Vec<(u8, String)> = match track.and_then(|t| crate::rack::of_track(doc, t)) {
        Some(r) => crate::rack::pads(doc, r).iter().map(|p| (p.note, p.name().to_string())).collect(),
        None => crate::drum::NOTES.iter().map(|n| (*n, euclid::note_name(*n))).collect(),
    };
    let all: Vec<Note> =
        doc.patterns.iter().filter(|((pm, _), _)| *pm == id).flat_map(|(_, p)| p.notes.iter().copied()).collect();
    let rows = crate::drum::rows_for(&pads, &all);
    let mut params = im::OrdMap::new();
    for (i, row) in rows.iter().enumerate() {
        for p in euclid::PARAMS.iter() {
            let v = match p.key {
                "note" => row.pitch as f32,
                "hits" => 0.0,
                "rate" => 1.0,
                "gate" => 1.0,
                "vel" => DRUM_VEL,
                _ => p.default,
            };
            params.insert(euclid::key(i, p.key), v);
        }
    }
    params.insert(euclid::LANES.to_string(), rows.len().max(1) as f32);
    let mut nm = m;
    nm.kind = EUCLID.into();
    // named after what it is now ("drum seq 2" becomes "euclid 2")
    if let Some(rest) = nm.name.strip_prefix("drum seq") {
        nm.name = format!("{}{rest}", crate::label_of(EUCLID));
    }
    nm.params = params;
    doc.modules.insert(id, nm);
    let lanes = euclid::lanes(&doc.modules[&id]);
    let clips: Vec<_> = doc.patterns.keys().filter(|(pm, _)| *pm == id).map(|(_, c)| *c).collect();
    for clip in clips {
        let len = doc.clips.get(&clip).map_or(Ticks(0), |c| c.length);
        let p = doc.patterns.get_mut(&(id, clip)).unwrap();
        let notes: Vec<Note> = p.notes.iter().copied().collect();
        let (steps, added) = euclid::fit_notes(&lanes, &notes, len);
        p.notes = Vector::new();
        p.steps = Vector::from(steps);
        p.overrides = Overrides { added: Vector::from(added), removed: Default::default() };
    }
}

/// Moves a single-lane euclid's note edits that sit on its steps into step
/// edits. True when anything moved.
fn euclid_edits(doc: &mut Document, id: ModuleId) -> bool {
    let l = Params::of(&doc.modules[&id]);
    let cycle = l.cycle();
    let clips: Vec<_> = doc.patterns.keys().filter(|(pm, _)| *pm == id).map(|(_, c)| *c).collect();
    let mut moved = false;
    for clip in clips {
        let len = doc.clips.get(&clip).map_or(Ticks(0), |c| c.length);
        let p = doc.patterns.get_mut(&(id, clip)).unwrap();
        let mut steps: Vec<Step> = p.steps.iter().copied().collect();
        let mut o = p.overrides.clone();
        let step_of = |t: Ticks| (t.0 % l.rate.0 == 0 && t < len).then_some((t.0 / l.rate.0) as usize);
        let generated = |k: usize| !cycle.is_empty() && cycle[k % cycle.len()].0;
        o.added.retain(|n| {
            let Some(k) = step_of(n.start) else { return true };
            let fits = n.pitch == l.note && n.len.0 == l.note_len().0.min(len.0 - n.start.0) && l.swing == 0.0;
            if fits {
                steps.push(Step {
                    force: if generated(k) { 0 } else { 1 },
                    velocity: (n.velocity != l.vel).then_some(n.velocity),
                    chance: n.chance,
                    expr: n.expr,
                    ..Step::at(0, k as u32)
                });
            }
            !fits
        });
        let removed: Vec<(Ticks, u8)> = o.removed.iter().copied().collect();
        for (t, pitch) in removed {
            if let Some(k) = step_of(t)
                && pitch == l.note
                && generated(k)
            {
                o.removed.remove(&(t, pitch));
                steps.push(Step { force: -1, ..Step::at(0, k as u32) });
            }
        }
        if o != p.overrides {
            moved = true;
            steps.sort_by_key(|s| (s.lane, s.step));
            steps.dedup_by_key(|s| (s.lane, s.step));
            p.steps = Vector::from(steps);
            p.overrides = o;
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{default_params, effective_notes};
    use sat_doc::*;

    #[test]
    fn old_scales_and_turings_keep_their_notes() {
        // a pentatonic turing from d, as it was saved
        let mut p = im::OrdMap::new();
        for (k, v) in [("low", 50.0), ("range", 12.0), ("scale", 3.0)] {
            p.insert(k.to_string(), v);
        }
        own_scale(crate::TURING, &mut p);
        let m = sat_doc::Module {
            id: ModuleId::new(),
            zone: sat_doc::ZoneId::new(),
            kind: crate::TURING.into(),
            name: "turing".into(),
            params: p.clone(),
            pos: (0.0, 0.0),
            audio: None,
            plugin: None,
            plugin_state: None,
            plugin_knobs: Default::default(),
            slices: Default::default(),
            text: String::new(),
            watch: None,
            clip: None,
        };
        assert_eq!(crate::shared::uses(&Document::new(1), &m), Some(crate::shared::Uses::Custom));
        assert_eq!(crate::turing::Params::of(&m).pitches(), [50, 53, 55, 57, 60, 62]);
        let once = p.clone();
        own_scale(crate::TURING, &mut p);
        assert_eq!(p, once, "only once");
        let mut p = im::OrdMap::new();
        own_scale(crate::notefx::SCALE, &mut p);
        assert_eq!(p.get("share"), Some(&1.0));
    }

    #[test]
    fn what_sits_under_an_old_vco_moves_down_once() {
        let at = |kind: &str, pos: (f32, f32)| (kind.to_string(), im::OrdMap::new(), pos);
        let mut mods = [
            at("vco", (196.0, 0.0)),
            at("vco", (196.0, 185.0)),
            at("adsr", (200.0, 370.0)),
            at("filter", (392.0, 230.0)),
        ];
        for _ in 0..2 {
            make_room(&mut mods.iter_mut().map(|m| (m.0.as_str(), &mut m.1, &mut m.2)).collect::<Vec<_>>());
            let y: Vec<f32> = mods.iter().map(|m| m.2.1).collect();
            assert_eq!(y, [0.0, 265.0, 530.0, 230.0]);
        }
        assert_eq!(mods[0].1["pw"], 0.5);
    }

    #[test]
    fn instruments_heard_without_a_cable_get_one() {
        use crate::{fx, instrument as ins};
        let mut d = Document::new(1);
        let (_, op) = Op::add_track("keys", None, 0);
        let Op::AddTrack { grids, .. } = &op else { unreachable!() };
        let (zone, fxz) = (grids.instrument.unwrap(), grids.fx);
        apply(&mut d, op).unwrap();
        for op in fx::chain(fxz, &[]) {
            apply(&mut d, op).unwrap();
        }
        let entry = d.modules_on(fxz).find(|m| m.kind == fx::FX_IN).unwrap().id;
        let add = |d: &mut Document, kind: &str| {
            let (id, op) = crate::add_module(d, zone, kind, (0.0, 0.0));
            apply(d, op).unwrap();
            id
        };
        let cable = |d: &mut Document, from: ModuleId| {
            let to = Endpoint::Port(PortRef::new(entry, "in"));
            let k = sat_doc::Cable { id: CableId::new(), zone: fxz, from: PortRef::new(from, "out"), to };
            d.cables.insert(k.id, k);
        };
        // what goes into the effects of this project once it is loaded
        let after = |d: &Document, old: bool| {
            let mut d = d.clone();
            d.old_outs = old;
            upgrade(&mut d);
            assert!(!d.old_outs);
            let into = |k: &&sat_doc::Cable| matches!(&k.to, Endpoint::Port(p) if p.module == entry);
            let mut v: Vec<ModuleId> = d.cables.values().filter(into).map(|k| k.from.module).collect();
            v.sort();
            v
        };
        let (a, b) = (add(&mut d, ins::SAMPLER), add(&mut d, ins::BASS_808));
        let mut both = vec![a, b];
        both.sort();
        assert_eq!(after(&d, true), both);
        assert_eq!(after(&d, false), [], "unplugged on purpose stays so");
        // a rack played alone
        let mut racked = d.clone();
        let rack = add(&mut racked, ins::DRUM_RACK);
        cable(&mut racked, a);
        assert_eq!(after(&racked, true), [rack]);
        // and so did a synth patch: what sat silent beside it stays silent
        add(&mut d, ins::VOICE_OUT);
        cable(&mut d, a);
        assert_eq!(after(&d, true), []);
        assert_eq!(after(&d, false), [a]);
    }

    #[test]
    fn drum_seq_clips_become_lanes_and_play_the_same() {
        let mut d = Document::new(1);
        let (track, op) = Op::add_track("drums", None, 0);
        let Op::AddTrack { grids, .. } = &op else { unreachable!() };
        let src = grids.source.unwrap();
        apply(&mut d, op).unwrap();
        let m = ModuleId::new();
        let c = ClipId::new();
        for op in [
            Op::AddModule {
                id: m,
                grid: src,
                kind: DRUM_SEQ.into(),
                name: "drum seq".into(),
                params: default_params(DRUM_SEQ),
                pos: (0.0, 0.0),
            },
            Op::AddClip {
                id: c,
                track,
                name: "c".into(),
                color: Color(0),
                length: Ticks::quarters(4),
                looped: true,
                seed: 0,
            },
            Op::Connect { id: CableId::new(), from: PortRef::new(m, "notes"), to: Endpoint::Inlet(c) },
        ] {
            apply(&mut d, op).unwrap();
        }
        let n = |s: i64, len: i64, pitch: u8, velocity: f32, chance: f32| Note {
            start: Ticks(s),
            len: Ticks(len),
            pitch,
            velocity,
            chance,
            expr: Expr::NONE,
        };
        let notes = vec![
            n(0, 240, 36, 0.8, 1.0),
            n(240, 240, 42, 0.45, 0.5),
            n(960, 240, 38, 1.0, 1.0),
            n(1000, 100, 38, 0.8, 1.0), // off the grid
            n(1920, 240, 70, 0.8, 1.0), // a pitch no row has
            n(3600, 240, 36, 0.8, 1.0),
        ];
        apply(&mut d, Op::WritePattern { module: m, clip: c, notes: Vector::from(notes) }).unwrap();
        let before = effective_notes(&d, m, c);
        assert_eq!(upgrade(&mut d), 3, "the drum seq, its clip cable, and whose it is");
        assert_eq!(d.modules[&m].clip, Some(c));
        assert_eq!(crate::clip_sources(&d, c), vec![m]);
        let em = &d.modules[&m];
        assert_eq!(em.kind, EUCLID);
        assert_eq!(euclid::lane_count(em), 9, "8 general midi rows and the extra pitch");
        assert_eq!(effective_notes(&d, m, c), before);
        let p = d.pattern(m, c).unwrap();
        assert_eq!(p.steps.len(), 5);
        assert_eq!(p.overrides.added.len(), 1);
        assert_eq!(p.steps.iter().find(|s| s.step == 1).unwrap().velocity, Some(0.45));
        assert_eq!(upgrade(&mut d), 0, "nothing left to convert");
    }
    #[test]
    fn slices_past_the_end_of_a_sound_go() {
        use crate::instrument::SAMPLER;
        let mut d = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut d, op).unwrap();
        let zone = d.tracks[&t].instrument_zone.unwrap();
        let id = AudioId::new();
        let file =
            AudioFile { id, name: "hat".into(), file: "hat.wav".into(), rate: 48_000, channels: 1, frames: 6_000 };
        apply(&mut d, Op::AddAudio { file }).unwrap();
        let mut sampler = |slices: &[u64]| {
            let (module, op) = crate::add_module(&d, zone, SAMPLER, (0.0, 0.0));
            let slices = slices.iter().copied().collect();
            for op in [op, Op::SetModuleAudio { module, audio: Some(id) }, Op::SetModuleSlices { module, slices }] {
                apply(&mut d, op).unwrap();
            }
            module
        };
        let (own, last) = (sampler(&[0, 3_000]), sampler(&[0, 9_000]));
        assert_eq!(upgrade(&mut d), 1);
        assert_eq!((d.modules[&own].slices.len(), d.modules[&last].slices.len()), (2, 0));
    }
}
