//! Notes belong to the clip, sound belongs to the track: each clip owns
//! the note modules that make its notes ([`Module::clip`]), with their
//! cables, knobs and patterns. Here they are copied for a copy of the clip,
//! and handed out to the clips of a track that still shares them.

use std::collections::BTreeMap;

use im::{OrdMap, OrdSet, Vector};
use serde::{Deserialize, Serialize};

use crate::doc::Document;
use crate::id::*;
use crate::model::*;

/// Which of its track's shared note modules a clip gets (see
/// [`crate::Op::OwnNotes`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipNotes {
    /// The clip.
    pub clip: ClipId,
    /// The modules it gets: the first clip to name one gets the module
    /// itself, the others a copy each.
    pub modules: Vector<ModuleId>,
    /// Those of them it plays; the others keep no cable into the
    /// instrument's notes.
    pub plays: Vector<ModuleId>,
}

/// The id of `clip`'s copy of a thing with id `id`: the same each time, and
/// alike in the upper half, which is what a module's dice are rolled from.
fn derived(id: u128, clip: ClipId) -> u128 {
    let mut x = (id as u64) ^ (clip.0.as_u128() as u64).rotate_left(23) ^ ((clip.0.as_u128() >> 64) as u64);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (id >> 64 << 64) | (x ^ (x >> 31)) as u128
}

/// The id `clip`'s own copy of note module `id` has.
pub fn copy_of(id: ModuleId, clip: ClipId) -> ModuleId {
    ModuleId::from_u128(derived(id.0.as_u128(), clip))
}

/// What one clip's modules are called: old id to new.
type Names = OrdMap<ModuleId, ModuleId>;

/// `t`, on the module that stands for its own.
fn renamed(t: &ParamTarget, names: &Names) -> Option<ParamTarget> {
    let ParamTarget::Module { module, param } = t else { return None };
    Some(ParamTarget::Module { module: *names.get(module)?, param: param.clone() })
}

impl Document {
    /// The note modules `clip` owns.
    pub fn notes_of(&self, clip: ClipId) -> impl Iterator<Item = &Module> {
        self.modules.values().filter(move |m| m.clip == Some(clip))
    }

    /// Whether module `m` can play in `clip`, or be heard with it: it is
    /// its own, or no clip's.
    pub fn in_clip(&self, m: ModuleId, clip: ClipId) -> bool {
        self.modules.get(&m).is_some_and(|m| m.clip.is_none_or(|c| c == clip))
    }

    /// The clip whose dice `clip` rolls (see [`Clip::dice`]).
    pub fn dice_of(&self, clip: ClipId) -> ClipId {
        self.clips.get(&clip).and_then(|c| c.dice).unwrap_or(clip)
    }
}

/// The cables and routes at these modules, as they were.
struct Wiring {
    cables: Vec<Cable>,
    routes: Vec<ModRoute>,
}

impl Wiring {
    fn at(d: &Document, names: &Names) -> Wiring {
        let has = |m: &ModuleId| names.contains_key(m);
        let cable = |k: &&Cable| has(&k.from.module) || matches!(&k.to, Endpoint::Port(p) if has(&p.module));
        let route =
            |r: &&ModRoute| has(&r.from.module) || has(&r.module) || r.via.as_ref().is_some_and(|v| has(&v.module));
        Wiring {
            cables: d.cables.values().filter(cable).cloned().collect(),
            routes: d.mod_routes.values().filter(route).cloned().collect(),
        }
    }

    /// Wires `clip`'s modules like the ones they stand for. `plays` says
    /// which of the old ones may feed the instrument's notes, `shared` which
    /// were anybody's: those without a name here are not in this clip.
    fn lay(&self, d: &mut Document, names: &Names, shared: &Names, clip: ClipId, plays: impl Fn(&ModuleId) -> bool) {
        // a module of the clip's own, or one of the track's
        let end = |d: &Document, m: &ModuleId| -> Option<ModuleId> {
            let tracks = |x: &&Module| x.clip.is_none() && !shared.contains_key(m);
            names.get(m).copied().or_else(|| d.modules.get(m).filter(tracks).map(|x| x.id))
        };
        let port = |d: &Document, p: &PortRef| Some(PortRef { module: end(d, &p.module)?, port: p.port.clone() });
        for k in &self.cables {
            let Endpoint::Port(to) = &k.to else { continue };
            if to.port == "notes" && !names.contains_key(&to.module) && !plays(&k.from.module) {
                continue;
            }
            let (Some(from), Some(to)) = (port(d, &k.from), port(d, to)) else { continue };
            if !names.contains_key(&k.from.module) && d.modules[&from.module].zone == d.modules[&to.module].zone {
                // from a module of the same zone nobody owns: it is not in
                // the clip
                continue;
            }
            let id = match d.cables.contains_key(&k.id) {
                true => CableId::from_u128(derived(k.id.0.as_u128(), clip)),
                false => k.id,
            };
            d.cables.insert(id, Cable { id, zone: k.zone, from, to: Endpoint::Port(to) });
        }
        for r in &self.routes {
            let (Some(from), Some(module)) = (port(d, &r.from), end(d, &r.module)) else { continue };
            let via = r.via.as_ref().and_then(|v| port(d, v));
            let id = match d.mod_routes.contains_key(&r.id) {
                true => ModRouteId::from_u128(derived(r.id.0.as_u128(), clip)),
                false => r.id,
            };
            d.mod_routes.insert(id, ModRoute { id, from, module, via, ..r.clone() });
        }
    }
}

/// Makes the copies in `names` (those with another name than their own),
/// for `clip`, in zone `zone`, with what is set on them elsewhere: macros,
/// groups and the panel.
fn copy_modules(d: &mut Document, names: &Names, clip: ClipId, zone: ZoneId) {
    for (old, new) in names.iter() {
        let Some(mut m) = d.modules.get(old).cloned() else { continue };
        let same_zone = m.zone == zone;
        m.id = *new;
        m.clip = Some(clip);
        m.zone = zone;
        d.modules.insert(*new, m);
        if old == new || !same_zone {
            continue;
        }
        // the macros that turn a knob turn it on the copy too
        let drives = |z: &Zone| z.slots.values().any(|s| s.binds.iter().any(|b| b.module == *old));
        let zones: Vec<ZoneId> = d.zones.values().filter(|z| drives(z)).map(|z| z.id).collect();
        for z in zones {
            let z = d.zones.get_mut(&z).expect("listed");
            let slots: Vec<u8> = z.slots.keys().copied().collect();
            for i in slots {
                let s = z.slots.get_mut(&i).expect("listed");
                let more: Vec<MacroBind> = s
                    .binds
                    .iter()
                    .filter(|b| b.module == *old)
                    .map(|b| MacroBind { module: *new, ..b.clone() })
                    .collect();
                s.binds.extend(more);
            }
        }
        if let Some(t) = d.zones.get(&zone).map(|z| z.track).and_then(|t| d.tracks.get_mut(&t)) {
            if let Some(i) = t.panel.iter().position(|m| *m == Some(*old)) {
                t.panel.insert(i + 1, Some(*new));
            }
            if let Some(s) = t.panel_sizes.get(&Some(*old)).copied() {
                t.panel_sizes.insert(Some(*new), s);
            }
        }
    }
}

/// Copies the groups made up of nothing but modules in `names`.
fn copy_groups(d: &mut Document, groups: &[Group], names: &Names, clip: ClipId) {
    for g in groups {
        let members: Vector<ModuleId> = g.members.iter().filter_map(|m| names.get(m)).copied().collect();
        if members.is_empty() {
            continue;
        }
        let of = |v: &Vector<(ModuleId, String)>| {
            v.iter().filter_map(|(m, k)| Some((*names.get(m)?, k.clone()))).collect::<Vector<_>>()
        };
        let id = match d.groups.contains_key(&g.id) {
            true => GroupId::from_u128(derived(g.id.0.as_u128(), clip)),
            false => g.id,
        };
        let (knobs, ports) = (of(&g.knobs), of(&g.ports));
        d.groups.insert(id, Group { id, members, knobs, ports, ..g.clone() });
    }
}

/// The groups made up of nothing but modules in `names`.
fn groups_of(d: &Document, names: &Names) -> Vec<Group> {
    d.groups.values().filter(|g| g.members.iter().all(|m| names.contains_key(m))).cloned().collect()
}

/// What is set on a clip's modules in the clip itself, on their new names.
fn rename_in(c: &mut Clip, names: &Names) {
    c.thru = c.thru.iter().map(|m| names.get(m).copied().unwrap_or(*m)).collect();
    c.envelopes = c.envelopes.iter().map(|(t, v)| (renamed(t, names).unwrap_or(t.clone()), v.clone())).collect();
    c.snapshot = c.snapshot.iter().map(|(t, v)| (renamed(t, names).unwrap_or(t.clone()), *v)).collect();
}

/// Gives `to` its own copy of the note modules `from` owns, with their
/// patterns if wanted, and what `from` has set on them. On another track the copies
/// are wired to each other only: that track's instrument is another.
pub(crate) fn copy_notes(d: &mut Document, from: ClipId, to: ClipId, patterns: bool) {
    let names: Names = d.notes_of(from).map(|m| (m.id, copy_of(m.id, to))).collect();
    let (Some(a), Some(b)) = (d.clips.get(&from).cloned(), d.clips.get(&to)) else { return };
    let home = d.tracks.get(&b.track).and_then(|t| t.source_zone);
    let Some(zone) = home else { return };
    let same = a.track == b.track;
    let mut wiring = Wiring::at(d, &names);
    if !same {
        let own = |m: &ModuleId| names.contains_key(m);
        wiring.cables.retain(|k| own(&k.from.module) && matches!(&k.to, Endpoint::Port(p) if own(&p.module)));
        wiring.cables.iter_mut().for_each(|k| k.zone = zone);
        wiring.routes.clear();
    }
    let groups = groups_of(d, &names);
    copy_modules(d, &names, to, zone);
    wiring.lay(d, &names, &names, to, |_| true);
    copy_groups(d, &groups, &names, to);
    // (its patterns for modules it shares are copied with it)
    let pats: Vec<(ModuleId, Pattern)> = names
        .iter()
        .filter(|_| patterns)
        .filter_map(|(m, n)| Some((*n, d.patterns.get(&(*m, from))?.clone())))
        .collect();
    for (m, p) in pats {
        d.patterns.insert((m, to), p);
    }
    let c = d.clips.get_mut(&to).expect("checked");
    if same {
        rename_in(c, &names);
    }
    c.thru.extend(a.thru.iter().filter_map(|m| names.get(m).copied()));
}

/// Hands the shared note modules of a track out to its clips.
pub(crate) fn own_notes(d: &mut Document, zone: ZoneId, uses: &[ClipNotes]) {
    // who gets what under which name
    let mut taken: OrdSet<ModuleId> = OrdSet::new();
    let mut names: Vec<Names> = Vec::new();
    for u in uses {
        let mut n = Names::new();
        for m in &u.modules {
            n.insert(*m, if taken.insert(*m).is_some() { copy_of(*m, u.clip) } else { *m });
        }
        names.push(n);
    }
    let all: Names = taken.iter().map(|m| (*m, *m)).collect();
    // take apart what they share, then lay it again for each clip
    let wiring = Wiring::at(d, &all);
    for k in &wiring.cables {
        d.cables.remove(&k.id);
    }
    for r in &wiring.routes {
        d.mod_routes.remove(&r.id);
    }
    let groups = groups_of(d, &all);
    for g in &groups {
        d.groups.remove(&g.id);
    }
    let mut patterns: BTreeMap<(ModuleId, ClipId), Pattern> = BTreeMap::new();
    for (key, p) in d.patterns.clone() {
        if all.contains_key(&key.0) {
            d.patterns.remove(&key);
            patterns.insert(key, p);
        }
    }
    for (u, n) in uses.iter().zip(&names) {
        copy_modules(d, n, u.clip, zone);
        wiring.lay(d, n, &all, u.clip, |m| u.plays.contains(m) || !all.contains_key(m));
        copy_groups(d, &groups, n, u.clip);
        for (old, new) in n.iter() {
            if let Some(p) = patterns.get(&(*old, u.clip)) {
                d.patterns.insert((*new, u.clip), p.clone());
            }
        }
        if let Some(c) = d.clips.get_mut(&u.clip) {
            rename_in(c, n);
        }
    }
    let ids: Vec<ClipId> = d.clips.keys().copied().collect();
    for c in ids {
        let c = d.clips.get_mut(&c).expect("listed");
        c.sources = c.sources.iter().filter(|m| !all.contains_key(m)).copied().collect();
    }
}
