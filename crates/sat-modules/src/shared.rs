//! Settings modules pick from. The song has a scale and a groove, and more
//! can be saved under a name. They change no note by themselves: a scale,
//! groove, chord, quantizer, turing or chord builder module picks the song's,
//! a named one, or has its own (custom). Nothing is inherited, so a module always says what
//! it uses. A piano roll picks a scale too, or none: it lights that scale's
//! rows and helps drawing in it, and changes no note.
//!
//! The song's and named settings live in the document. [`overlay`] puts the
//! one a module picked over its own values wherever they are read, and
//! [`route`] keeps edits of a module from reaching a setting others use.

use sat_doc::{Document, Groove, Key, Module, ModuleId, NamedGroove, NamedScale, Note, Op, ParamTarget};
use sat_dsp::scale;
pub use sat_dsp::scale::{NAMES, ROOTS};

use crate::instrument::QUANTIZE;
use crate::notefx::{ARP, CHANCE, CHORD, GROOVE, MERGE_NOTES, SCALE, VELOCITY};
use crate::{PIANO_ROLL, TURING, chords::CHORD_BUILDER, groove};

/// The parameter that says whose settings a scale or groove uses.
pub const SHARE: &str = "share";
/// A scale module's parameter: written notes move when its scale changes.
pub const MOVE: &str = "move";
/// How many scales (and how many grooves) can be saved under a name.
pub const SLOTS: usize = 30;
/// What [`SHARE`] can say: the song's, the module's own, or a named one
/// (and none, for a piano roll).
pub const WHOSE: &[&str; SLOTS + 3] = &[
    "song", "custom", "named 1", "named 2", "named 3", "named 4", "named 5", "named 6", "named 7", "named 8",
    "named 9", "named 10", "named 11", "named 12", "named 13", "named 14", "named 15", "named 16", "named 17",
    "named 18", "named 19", "named 20", "named 21", "named 22", "named 23", "named 24", "named 25", "named 26",
    "named 27", "named 28", "named 29", "named 30", "off",
];
/// The highest value of [`SHARE`].
pub const WHOSE_MAX: f32 = (SLOTS + 1) as f32;
/// A piano roll's value for no scale.
pub const OFF: f32 = (SLOTS + 2) as f32;

/// Whose settings a module uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uses {
    /// The song's.
    Song,
    /// Its own.
    Custom,
    /// The one saved in a slot.
    Named(u8),
    /// None: every pitch (piano rolls only).
    Off,
}

impl Uses {
    /// Read from the module's parameter.
    pub fn of_value(v: f32) -> Uses {
        match v.round().max(0.0) as usize {
            0 => Uses::Song,
            1 => Uses::Custom,
            n if n < SLOTS + 2 => Uses::Named((n - 2) as u8),
            _ => Uses::Off,
        }
    }

    /// As the module's parameter.
    pub fn value(self) -> f32 {
        match self {
            Uses::Song => 0.0,
            Uses::Custom => 1.0,
            Uses::Named(n) => 2.0 + n as f32,
            Uses::Off => OFF,
        }
    }
}

/// The two sorts of setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// A root and a scale.
    Scale,
    /// How the steps of a bar play.
    Groove,
}

/// The sort of setting modules of `kind` pick, if they do.
pub fn sort_of(kind: &str) -> Option<Sort> {
    match kind {
        SCALE | TURING | QUANTIZE | CHORD | CHORD_BUILDER | PIANO_ROLL => Some(Sort::Scale),
        GROOVE => Some(Sort::Groove),
        _ => None,
    }
}

/// The parameter of `kind` that says whose settings it uses.
pub fn uses_key(kind: &str) -> Option<&'static str> {
    match kind {
        SCALE | GROOVE | QUANTIZE | CHORD => Some(SHARE),
        TURING | CHORD_BUILDER | PIANO_ROLL => Some("key"),
        _ => None,
    }
}

/// Whose settings `m` uses; a named one that is gone reads as its own.
/// `None` for a module that picks none.
pub fn uses(doc: &Document, m: &Module) -> Option<Uses> {
    let key = uses_key(&m.kind)?;
    let first = crate::spec(&m.kind, key).map_or(0.0, |s| s.default);
    let u = Uses::of_value(m.params.get(key).copied().unwrap_or(first));
    Some(match u {
        Uses::Named(_) if !exists(doc, sort_of(&m.kind)?, u) => Uses::Custom,
        u => u,
    })
}

/// Is `u` a setting of the document (the song's, or one saved)?
pub fn exists(doc: &Document, sort: Sort, u: Uses) -> bool {
    match (u, sort) {
        (Uses::Song, _) => true,
        (Uses::Custom | Uses::Off, _) => false,
        (Uses::Named(n), Sort::Scale) => doc.scales.contains_key(&n),
        (Uses::Named(n), Sort::Groove) => doc.grooves.contains_key(&n),
    }
}

/// The named settings of a sort, in slot order.
pub fn named(doc: &Document, sort: Sort) -> Vec<(u8, String)> {
    match sort {
        Sort::Scale => doc.scales.iter().map(|(n, s)| (*n, s.name.clone())).collect(),
        Sort::Groove => doc.grooves.iter().map(|(n, g)| (*n, g.name.clone())).collect(),
    }
}

/// What `u` is called: "song", its name, or "custom".
pub fn name_of(doc: &Document, sort: Sort, u: Uses) -> String {
    let name = match (u, sort) {
        (Uses::Song, _) => return "song".into(),
        (Uses::Off, _) => return "off".into(),
        (Uses::Custom, _) => None,
        (Uses::Named(n), Sort::Scale) => doc.scales.get(&n).map(|s| s.name.clone()),
        (Uses::Named(n), Sort::Groove) => doc.grooves.get(&n).map(|g| g.name.clone()),
    };
    name.unwrap_or_else(|| "custom".into())
}

/// A scale by name, such as "a minor".
pub fn key_label(key: Key) -> String {
    let name = scale::NAMES[(key.scale as usize).min(scale::NAMES.len() - 1)];
    // every root sounds the same
    if key.scale == 0 { name.into() } else { format!("{} {name}", scale::ROOTS[key.root as usize % 12]) }
}

/// The scale of setting `u`; `None` for a module's own, or none.
pub fn scale_of(doc: &Document, u: Uses) -> Option<Key> {
    match u {
        Uses::Song => Some(doc.key),
        Uses::Custom | Uses::Off => None,
        Uses::Named(n) => doc.scales.get(&n).map(|s| s.key),
    }
}

/// The groove of setting `u`; `None` for a module's own.
pub fn groove_of(doc: &Document, u: Uses) -> Option<Groove> {
    match u {
        Uses::Song => Some(groove::of_song(doc)),
        Uses::Custom | Uses::Off => None,
        Uses::Named(n) => doc.grooves.get(&n).map(|g| g.groove.clone()),
    }
}

/// The op that makes setting `u` be scale `key` (none for a module's own).
pub fn set_scale(doc: &Document, u: Uses, key: Key) -> Option<Op> {
    match u {
        Uses::Song => Some(Op::SetKey { key }),
        Uses::Custom | Uses::Off => None,
        Uses::Named(slot) => {
            let s = doc.scales.get(&slot)?.clone();
            Some(Op::SetNamedScale { slot, scale: Some(NamedScale { key, ..s }) })
        }
    }
}

/// The op that makes setting `u` be `groove` (none for a module's own).
pub fn set_groove(doc: &Document, u: Uses, groove: Groove) -> Option<Op> {
    match u {
        Uses::Song => Some(Op::SetGroove { groove }),
        Uses::Custom | Uses::Off => None,
        Uses::Named(slot) => {
            let g = doc.grooves.get(&slot)?.clone();
            Some(Op::SetNamedGroove { slot, groove: Some(NamedGroove { groove, ..g }) })
        }
    }
}

/// The op that names the setting in `slot`.
pub fn rename(doc: &Document, sort: Sort, slot: u8, name: String) -> Option<Op> {
    Some(match sort {
        Sort::Scale => {
            let s = doc.scales.get(&slot)?.clone();
            Op::SetNamedScale { slot, scale: Some(NamedScale { name, ..s }) }
        }
        Sort::Groove => {
            let g = doc.grooves.get(&slot)?.clone();
            Op::SetNamedGroove { slot, groove: Some(NamedGroove { name, ..g }) }
        }
    })
}

/// A new named setting that starts as `from` (a module's own needs
/// [`save`]): its slot and the op. `None` when every slot is taken.
pub fn add(doc: &Document, sort: Sort, from: Uses) -> Option<(u8, Op)> {
    let (key, groove) = (scale_of(doc, from).unwrap_or(doc.key), groove_of(doc, from));
    new_slot(doc, sort, key, groove.unwrap_or_else(|| groove::of_song(doc)))
}

fn new_slot(doc: &Document, sort: Sort, key: Key, groove: Groove) -> Option<(u8, Op)> {
    let slot = (0..SLOTS as u8).find(|n| !exists(doc, sort, Uses::Named(*n)))?;
    let taken = named(doc, sort);
    let label = if sort == Sort::Scale { "scale" } else { "groove" };
    let name = (1..).map(|i| format!("{label} {i}")).find(|n| taken.iter().all(|(_, t)| t != n))?;
    let op = match sort {
        Sort::Scale => Op::SetNamedScale { slot, scale: Some(NamedScale { name, key }) },
        Sort::Groove => Op::SetNamedGroove { slot, groove: Some(NamedGroove { name, groove }) },
    };
    Some((slot, op))
}

/// Ops that save what `m` uses as a new named setting, and make `m` pick it.
pub fn save(doc: &Document, m: &Module) -> Option<(u8, Vec<Op>)> {
    let sort = sort_of(&m.kind)?;
    let (slot, op) = new_slot(doc, sort, played_key(doc, m), groove::of(doc, m))?;
    Some((slot, vec![op, set(m.id, uses_key(&m.kind)?, Uses::Named(slot).value())]))
}

/// The modules that use setting `u`.
pub fn users(doc: &Document, sort: Sort, u: Uses) -> Vec<ModuleId> {
    doc.modules.values().filter(|m| sort_of(&m.kind) == Some(sort) && uses(doc, m) == Some(u)).map(|m| m.id).collect()
}

/// Ops that remove the setting in `slot`. The modules that use it keep how
/// they sound, as their own.
pub fn remove(doc: &Document, sort: Sort, slot: u8) -> Vec<Op> {
    let mut ops: Vec<Op> =
        users(doc, sort, Uses::Named(slot)).iter().flat_map(|m| own_ops(doc, &doc.modules[m])).collect();
    ops.push(match sort {
        Sort::Scale => Op::SetNamedScale { slot, scale: None },
        Sort::Groove => Op::SetNamedGroove { slot, groove: None },
    });
    ops
}

/// The values of the setting `m` picked, over its own. None when it has its
/// own.
fn picked(doc: &Document, m: &Module) -> Option<Vec<(&'static str, f32)>> {
    let u = uses(doc, m)?;
    if sort_of(&m.kind) == Some(Sort::Groove) {
        let g = groove_of(doc, u)?;
        return Some(
            groove::step_specs().map(|s| (s.key, g.values.get(s.key).copied().unwrap_or(s.default))).collect(),
        );
    }
    let key = scale_of(doc, u)?;
    if m.kind == CHORD_BUILDER {
        let k = crate::chords::Key::of_scale(key);
        return Some(vec![("root", k.root as f32), ("scale", k.scale as f32)]);
    }
    Some(vec![("root", key.root as f32), ("scale", key.scale as f32)])
}

/// Ops that give `m` its own copy of the setting it picked.
fn own_ops(doc: &Document, m: &Module) -> Vec<Op> {
    let (Some(v), Some(key)) = (picked(doc, m), uses_key(&m.kind)) else { return Vec::new() };
    let mut ops: Vec<Op> = v.into_iter().map(|(k, v)| set(m.id, k, v)).collect();
    if m.kind == GROOVE {
        ops.push(Op::SetModuleText { module: m.id, text: groove::of(doc, m).name });
    }
    ops.push(set(m.id, key, Uses::Custom.value()));
    ops
}

/// `m` as it sounds anywhere: a named setting, which only this project has,
/// becomes its own.
pub fn portable(doc: &Document, m: &Module) -> Module {
    let mut out = m.clone();
    if let (Some(Uses::Named(_)), Some(v), Some(key)) = (uses(doc, m), picked(doc, m), uses_key(&m.kind)) {
        out.params.extend(v.into_iter().map(|(k, v)| (k.to_string(), v)));
        out.params.insert(key.into(), Uses::Custom.value());
        if m.kind == GROOVE {
            out.text = groove::of(doc, m).name;
        }
    }
    out
}

/// Puts the setting `m` picked over its own values.
pub fn overlay(doc: &Document, m: &mut Module) {
    if let Some(v) = picked(doc, m) {
        m.params.extend(v.into_iter().map(|(k, v)| (k.to_string(), v)));
    }
}

/// The value of `key` in the setting `m` picked, if it is one of its values.
pub fn value(doc: &Document, m: &Module, key: &str) -> Option<f32> {
    sort_of(&m.kind)?;
    picked(doc, m)?.into_iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// What `target` is set to, before anything moves it: the value of the
/// setting a module picked where it has one.
pub fn base_value(doc: &Document, target: &ParamTarget) -> Option<f32> {
    if let ParamTarget::Module { module, param } = target
        && let Some(v) = doc.modules.get(module).and_then(|m| value(doc, m, param))
    {
        return Some(v);
    }
    doc.base_value(target)
}

/// The scale `m` plays in, whoever's it is; every pitch for a piano roll
/// without one.
pub fn played_key(doc: &Document, m: &Module) -> Key {
    let u = uses(doc, m);
    if u == Some(Uses::Off) {
        return CHROMATIC;
    }
    if let Some(k) = u.and_then(|u| scale_of(doc, u)) {
        return k;
    }
    let v = |key: &str| {
        let Some(s) = crate::spec(&m.kind, key) else { return 0.0 };
        s.clamp(m.params.get(key).copied().unwrap_or(s.default))
    };
    let i = v("scale") as usize;
    let scale = if m.kind == CHORD_BUILDER { crate::chords::SCALES[i.min(8)].1 } else { i };
    Key { root: v("root") as u8, scale: scale as u8 }
}

/// Where a scale or groove being edited is: a module's (its own, or the one
/// it picked), or one of the song's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// What this module uses.
    Module(ModuleId),
    /// The song's, or a named one.
    Shared(Sort, Uses),
}

impl Place {
    /// The sort of setting there, and whose it is; `None` when it is gone.
    pub fn at(self, doc: &Document) -> Option<(Sort, Uses)> {
        match self {
            Place::Module(id) => {
                let m = doc.modules.get(&id)?;
                Some((sort_of(&m.kind)?, uses(doc, m)?))
            }
            Place::Shared(sort, u) => exists(doc, sort, u).then_some((sort, u)),
        }
    }

    /// The scale there.
    pub fn key(self, doc: &Document) -> Option<Key> {
        match self {
            Place::Module(id) => doc.modules.get(&id).map(|m| played_key(doc, m)),
            Place::Shared(_, u) => scale_of(doc, u),
        }
    }

    /// The groove there.
    pub fn groove(self, doc: &Document) -> Option<Groove> {
        match self {
            Place::Module(id) => doc.modules.get(&id).map(|m| groove::of(doc, m)),
            Place::Shared(_, u) => groove_of(doc, u),
        }
    }

    /// Ops that make it scale `key`, for every module that uses it.
    pub fn put_key(self, doc: &Document, key: Key) -> Vec<Op> {
        let Some((_, u)) = self.at(doc) else { return Vec::new() };
        if let Some(op) = set_scale(doc, u, key) {
            return vec![op];
        }
        let Place::Module(id) = self else { return Vec::new() };
        let k = crate::chords::Key::of_scale(key);
        let chords = doc.modules.get(&id).is_some_and(|m| m.kind == CHORD_BUILDER);
        let scale = if chords { k.scale as f32 } else { key.scale as f32 };
        vec![set(id, "root", key.root as f32), set(id, "scale", scale)]
    }

    /// Ops that make it `groove`, for every module that uses it.
    pub fn put_groove(self, doc: &Document, groove: Groove) -> Vec<Op> {
        let Some((_, u)) = self.at(doc) else { return Vec::new() };
        match (self, u) {
            (Place::Module(id), Uses::Custom) => groove::set_ops(id, &groove),
            _ => set_groove(doc, u, groove).into_iter().collect(),
        }
    }
}

/// What module `m` uses, in a few letters: "a minor · song", "custom", "off".
pub fn uses_label(doc: &Document, m: &Module, values: bool) -> String {
    let (Some(sort), Some(u)) = (sort_of(&m.kind), uses(doc, m)) else { return String::new() };
    let name = name_of(doc, sort, u);
    if u == Uses::Off || !values {
        return name;
    }
    match sort {
        Sort::Scale => format!("{} \u{b7} {name}", key_label(played_key(doc, m))),
        Sort::Groove => format!("{} \u{b7} {name}", groove::of(doc, m).name),
    }
}

/// Every pitch: no scale.
pub const CHROMATIC: Key = Key { root: 0, scale: 0 };

/// The scale module the notes of `source` go into (in `clip`, when one is
/// given: modules it leaves out don't count). The nearest one, through
/// modules that keep pitches.
pub fn scale_after(doc: &Document, source: ModuleId, clip: Option<sat_doc::ClipId>) -> Option<&Module> {
    let mut seen = vec![source];
    let mut i = 0;
    while i < seen.len() {
        let mut next: Vec<&Module> = doc
            .cables
            .values()
            .filter(|k| k.from.module == seen[i] && k.from.port == crate::NOTES_OUT.key)
            .filter_map(|k| match &k.to {
                sat_doc::Endpoint::Port(p) => doc.modules.get(&p.module),
                _ => None,
            })
            .filter(|m| crate::notefx::is_processor(&m.kind) && !seen.contains(&m.id))
            .collect();
        next.sort_by(|a, b| a.pos.1.total_cmp(&b.pos.1).then(a.id.cmp(&b.id)));
        let on = |m: &Module| clip.is_none_or(|c| crate::processes(doc, m.id, c));
        if let Some(m) = next.iter().find(|m| m.kind == SCALE && on(m)) {
            return Some(m);
        }
        let keeps = |m: &Module| [GROOVE, VELOCITY, CHANCE, MERGE_NOTES, ARP].contains(&m.kind.as_str()) || !on(m);
        seen.extend(next.into_iter().filter(|m| keeps(m)).map(|m| m.id));
        i += 1;
    }
    None
}

/// The pitch heard for a note of `pitch` that goes into scale module `m`.
pub fn heard(doc: &Document, m: &Module, pitch: u8) -> u8 {
    let m = crate::macros::resolved(doc, m);
    let n = crate::step_note(sat_doc::sat_time::Ticks(0), sat_doc::sat_time::Ticks(1), pitch, 1.0);
    crate::notefx::process(&m, &[vec![n]], sat_doc::sat_time::Ticks(1), 0).first().map_or(pitch, |n| n.pitch)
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

/// Ops that move the notes written into scale module `m` from one key to
/// another. Notes that pick sounds, not pitches, stay as they are.
fn move_notes(doc: &Document, m: &Module, from: Key, to: Key) -> Vec<Op> {
    let mut ops = Vec::new();
    let Some(track) = doc.zones.get(&m.zone).map(|z| z.track) else { return ops };
    if crate::rack::of_track(doc, track).is_some() {
        return ops;
    }
    let rolls = doc.modules_on(m.zone).filter(|r| r.kind == crate::PIANO_ROLL);
    let rolls: Vec<ModuleId> =
        rolls.filter(|r| scale_after(doc, r.id, None).is_some_and(|s| s.id == m.id)).map(|r| r.id).collect();
    for ((r, c), p) in doc.patterns.iter() {
        if !p.notes.is_empty() && rolls.contains(r) {
            let notes = p.notes.iter().map(|n| Note { pitch: move_pitch(n.pitch, from, to), ..*n }).collect();
            ops.push(Op::WritePattern { module: *r, clip: *c, notes });
        }
    }
    ops
}

fn set(module: ModuleId, key: &str, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module, param: key.into() }, value }
}

/// `ops` with what they mean for shared settings:
/// - a module set to custom starts from what it used until then;
/// - a value of the setting a module picked, changed on the module, makes it
///   custom: others that use the setting stay as they are;
/// - where a scale module has "move notes" on, the notes written into it
///   move along when its scale changes, wherever that was done.
pub fn route(doc: &Document, ops: Vec<Op>) -> Vec<Op> {
    let ours = |id: &ModuleId| doc.modules.get(id).filter(|m| sort_of(&m.kind).is_some());
    let touches = |op: &Op| match op {
        Op::SetValue { target: ParamTarget::Module { module, .. }, .. } | Op::SetModuleText { module, .. } => {
            ours(module).is_some()
        }
        Op::SetKey { .. } | Op::SetNamedScale { .. } => true,
        _ => false,
    };
    if !ops.iter().any(touches) {
        return ops;
    }
    let mut out = Vec::new();
    // modules this batch has given their own settings
    let mut own: Vec<ModuleId> = Vec::new();
    for op in ops {
        let edit = match &op {
            Op::SetValue { target: ParamTarget::Module { module, param }, value } => {
                ours(module).map(|m| (m, param.as_str(), *value))
            }
            Op::SetModuleText { module, .. } => ours(module).map(|m| (m, "", 0.0)),
            _ => None,
        };
        let shared = edit.filter(|(m, ..)| !own.contains(&m.id) && picked(doc, m).is_some());
        if let Some((m, param, v)) = shared {
            let whose = uses_key(&m.kind) == Some(param);
            let custom = whose && Uses::of_value(v) == Uses::Custom;
            let its = param.is_empty() || value(doc, m, param).is_some();
            if custom || its {
                own.push(m.id);
                out.extend(own_ops(doc, m));
            } else if whose {
                // it picks another
                own.push(m.id);
            }
            if custom {
                continue;
            }
        }
        // a piano roll's first scale of its own starts as the song's
        if let Some((m, param, v)) = edit
            && m.kind == PIANO_ROLL
            && uses_key(&m.kind) == Some(param)
            && Uses::of_value(v) == Uses::Custom
            && uses(doc, m) == Some(Uses::Off)
        {
            out.extend([set(m.id, "root", doc.key.root as f32), set(m.id, "scale", doc.key.scale as f32)]);
        }
        out.push(op);
    }
    let follows = |m: &&Module| m.kind == SCALE && crate::macros::value(doc, m.id, MOVE).is_some_and(|v| v >= 0.5);
    let movers: Vec<&Module> = doc.modules.values().filter(follows).collect();
    if !movers.is_empty() {
        let mut after = doc.clone();
        for op in &out {
            let _ = sat_doc::apply(&mut after, op.clone());
        }
        for m in movers {
            let (from, to) = (played_key(doc, m), after.modules.get(&m.id).map(|m| played_key(&after, m)));
            if let Some(to) = to.filter(|to| *to != from) {
                out.extend(move_notes(doc, m, from, to));
            }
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
        Track { roll, fx, clip }
    }

    fn edit(h: &mut History, ops: Vec<Op>) {
        let ops = route(h.doc(), ops);
        h.apply("edit", ops).unwrap();
    }

    fn pitches(h: &History, m: ModuleId, t: &Track) -> Vec<u8> {
        crate::effective_notes(h.doc(), m, t.clip).iter().map(|n| n.pitch).collect()
    }

    fn picks(h: &mut History, m: ModuleId, u: Uses) {
        let key = uses_key(&h.doc().modules[&m].kind).unwrap();
        edit(h, vec![set(m, key, u.value())]);
    }

    #[test]
    fn modules_pick_the_songs_scale_a_named_one_or_their_own() {
        let mut h = History::new(Document::new(1), 100);
        let (a, b) = (track(&mut h, SCALE), track(&mut h, SCALE));
        assert_eq!(uses(h.doc(), &h.doc().modules[&a.fx]), Some(Uses::Song), "new ones start on the song's");
        // the song in c minor: both follow, the written notes stay
        edit(&mut h, vec![Op::SetKey { key: Key { root: 0, scale: 2 } }]);
        assert_eq!((pitches(&h, a.fx, &a), pitches(&h, b.fx, &b)), (vec![60, 63, 67], vec![60, 63, 67]));
        assert_eq!(crate::macros::value(h.doc(), b.fx, "scale"), Some(2.0));
        assert_eq!(pitches(&h, b.roll, &b), [60, 64, 67]);
        // a change on one of them makes it its own, and leaves the other
        edit(&mut h, vec![set(b.fx, "root", 7.0)]);
        assert_eq!(h.doc().key, Key { root: 0, scale: 2 });
        let m = |h: &History, id: ModuleId| h.doc().modules[&id].clone();
        assert_eq!(uses(h.doc(), &m(&h, b.fx)), Some(Uses::Custom));
        assert_eq!(played_key(h.doc(), &m(&h, b.fx)), Key { root: 7, scale: 2 });
        // saved under a name, both use it, and it changes for both
        let (slot, ops) = save(h.doc(), &m(&h, b.fx)).unwrap();
        edit(&mut h, ops);
        let u = Uses::Named(slot);
        picks(&mut h, a.fx, u);
        assert_eq!(users(h.doc(), Sort::Scale, u).len(), 2);
        assert_eq!(name_of(h.doc(), Sort::Scale, u), "scale 1");
        let op = set_scale(h.doc(), u, A_MINOR).unwrap();
        edit(&mut h, vec![op]);
        for t in [&a, &b] {
            assert_eq!(played_key(h.doc(), &m(&h, t.fx)), A_MINOR);
        }
        // a preset takes the scale along: other projects don't have it
        let p = crate::preset::capture(h.doc(), &[a.fx], "p");
        assert_eq!((p.modules[0].params["share"], p.modules[0].params["root"]), (1.0, 9.0));
        // gone, they sound the same on their own
        let was = pitches(&h, a.fx, &a);
        let ops = remove(h.doc(), Sort::Scale, slot);
        edit(&mut h, ops);
        assert_eq!(uses(h.doc(), &m(&h, a.fx)), Some(Uses::Custom));
        assert_eq!(pitches(&h, a.fx, &a), was);
        assert!(h.doc().scales.is_empty());
    }

    #[test]
    fn a_piano_roll_lights_a_scale_and_changes_no_note() {
        let mut h = History::new(Document::new(1), 100);
        let a = track(&mut h, SCALE);
        edit(&mut h, vec![Op::SetKey { key: A_MINOR }]);
        let key = |h: &History| played_key(h.doc(), &h.doc().modules[&a.roll]);
        assert_eq!(key(&h), CHROMATIC, "off to start with, whatever the song's scale");
        picks(&mut h, a.roll, Uses::Song);
        assert_eq!(key(&h), A_MINOR);
        picks(&mut h, a.roll, Uses::Off);
        picks(&mut h, a.roll, Uses::Custom);
        assert_eq!(key(&h), A_MINOR, "its own starts as the song's");
        edit(&mut h, vec![set(a.roll, "root", 1.0)]);
        assert_eq!(pitches(&h, a.roll, &a), [60, 64, 67]);
        // what comes out of the scale module after it
        edit(&mut h, vec![Op::SetKey { key: Key { root: 0, scale: 2 } }]);
        let s = scale_after(h.doc(), a.roll, Some(a.clip)).unwrap();
        assert_eq!((s.id, heard(h.doc(), s, 64), heard(h.doc(), s, 60)), (a.fx, 63, 60));
        // not in a clip that leaves the module out
        edit(&mut h, vec![Op::SetClipThru { clip: a.clip, module: a.fx, thru: true }]);
        assert!(scale_after(h.doc(), a.roll, Some(a.clip)).is_none());
    }

    #[test]
    fn written_notes_move_with_the_scale_when_asked() {
        let mut h = History::new(Document::new(1), 100);
        let (a, b) = (track(&mut h, SCALE), track(&mut h, SCALE));
        edit(&mut h, vec![set(a.fx, MOVE, 1.0)]);
        // changed for the song: only the module that asks for it moves notes
        edit(&mut h, vec![Op::SetKey { key: Key { root: 2, scale: 2 } }]);
        assert_eq!(pitches(&h, a.roll, &a), [62, 65, 69], "d minor");
        assert_eq!(pitches(&h, b.roll, &b), [60, 64, 67]);
        h.undo();
        assert_eq!(pitches(&h, a.roll, &a), [60, 64, 67], "one step back");
        // and changed on the module itself
        edit(&mut h, vec![set(a.fx, "scale", 2.0), set(a.fx, "root", 2.0)]);
        assert_eq!(pitches(&h, a.roll, &a), [62, 65, 69]);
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
    fn grooves_are_picked_taken_apart_and_committed() {
        let mut h = History::new(Document::new(1), 100);
        let (a, b) = (track(&mut h, GROOVE), track(&mut h, GROOVE));
        let starts = |h: &History, m: ModuleId, t: &Track| -> Vec<i64> {
            crate::effective_notes(h.doc(), m, t.clip).iter().map(|n| n.start.0).collect()
        };
        assert_eq!(starts(&h, a.fx, &a), [0, 240 + 38, 480]);
        edit(&mut h, vec![Op::SetGroove { groove: groove::named("mpc 16-66").unwrap() }]);
        assert_eq!(starts(&h, b.fx, &b), [0, 240 + 82, 480]);
        // how strongly a module follows it is its own business
        edit(&mut h, vec![set(b.fx, "amount", 0.0)]);
        assert_eq!(uses(h.doc(), &h.doc().modules[&b.fx]), Some(Uses::Song));
        assert_eq!((starts(&h, b.fx, &b), starts(&h, a.fx, &a)), (vec![0, 240, 480], vec![0, 240 + 82, 480]));
        // a step moved on the module makes the groove its own
        edit(&mut h, vec![set(b.fx, "s1", 0.0), set(b.fx, "amount", 1.0)]);
        let g = groove::of(h.doc(), &h.doc().modules[&b.fx]);
        assert_eq!((uses(h.doc(), &h.doc().modules[&b.fx]), g.name.as_str()), (Some(Uses::Custom), "mpc 16-66"));
        assert_eq!((starts(&h, b.fx, &b), starts(&h, a.fx, &a)), (vec![0, 240, 480], vec![0, 240 + 82, 480]));
        // committed: the notes have it, the module lets them through
        let heard = crate::effective_notes(h.doc(), a.fx, a.clip);
        let ops = groove::commit(h.doc(), a.clip).unwrap();
        edit(&mut h, ops);
        assert_eq!(crate::effective_notes(h.doc(), a.fx, a.clip), heard);
        assert_eq!(crate::effective_notes(h.doc(), a.roll, a.clip), heard);
        assert!(groove::commit(h.doc(), a.clip).is_none(), "once");
    }

    #[test]
    fn projects_from_before_named_settings_sound_the_same() {
        let mut h = History::new(Document::new(1), 100);
        let (a, b) = (track(&mut h, GROOVE), track(&mut h, SCALE));
        let zone = h.doc().modules[&b.fx].zone;
        let (cb, op) = crate::add_module(h.doc(), zone, CHORD_BUILDER, (0.0, 300.0));
        h.apply("cb", [op, set(b.fx, SHARE, 1.0), set(b.fx, "root", 2.0), set(b.fx, "scale", 3.0)]).unwrap();
        // as the build before saved it: the knobs are the project's, the
        // module's own are left over from another time
        let mut g = groove::named("mpc 16-66").unwrap();
        g.values.insert("timing".into(), 0.5);
        h.apply("g", [Op::SetGroove { groove: g }, set(a.fx, "timing", 0.1)]).unwrap();
        let mut doc = h.doc().clone();
        doc.old_sharing = true;
        crate::upgrade::upgrade(&mut doc);
        let v = crate::effective_notes(&doc, a.fx, a.clip);
        assert_eq!(v[1].start.0, 240 + 41);
        assert!(!doc.groove.values.contains_key("timing"));
        // the chord builder followed the scale module on its track
        let p = crate::chords::Params::in_doc(&doc, &doc.modules[&cb]);
        assert_eq!(p.key.label(), "d dorian");
        let once = doc.clone();
        crate::upgrade::upgrade(&mut doc);
        assert_eq!(doc, once);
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
