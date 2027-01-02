//! Presets: a group of modules (or a track's whole patch) saved with their
//! knobs, cables and modulation, to drop into any track again.
//!
//! A preset keeps module kinds, names, knob values, canvas positions
//! (relative to the group), sounds and slices, the cables between its
//! modules and the modulation routes among them. Cables and routes to
//! modules outside the group are left out, and so are a source's notes
//! (they belong to clips).

use std::collections::HashMap;

use im::OrdMap;
use sat_doc::{AudioId, CableId, Document, ModRoute, ModRouteId, ModuleId, Op, Polarity, PortRef, TrackId, ZoneId};
use serde::{Deserialize, Serialize};

/// A saved group of modules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    /// What it is called (also its file name).
    pub name: String,
    /// The modules, in a stable order; cables and routes point at them by index.
    pub modules: Vec<Part>,
    /// Cables between the modules: (from module, port, to module, port).
    pub cables: Vec<(usize, String, usize, String)>,
    /// Modulation between the modules.
    pub routes: Vec<Route>,
    /// Knobs its card shows when placed: (module, parameter).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knobs: Vec<(usize, String)>,
    /// Ports its card shows when placed: (module, port).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<(usize, String)>,
}

/// One module of a preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// Module kind.
    pub kind: String,
    /// Display name.
    pub name: String,
    /// Knob values.
    pub params: OrdMap<String, f32>,
    /// Position from the top-left of the group's modules in its zone.
    pub pos: (f32, f32),
    /// Its sound, if the project it lands in has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioId>,
    /// Its plugin's path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// The state its plugin is in (see `sat_doc::Module::plugin_state`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_state: Option<String>,
    /// What its plugin knobs turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_knobs: Vec<sat_doc::PluginKnob>,
    /// Slice starts in its sound.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slices: Vec<u64>,
    /// The recordings it plays, those the project it lands in has or that
    /// come with the app.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub map: Vec<sat_doc::KeyZone>,
    /// Those of them that come with the app.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<sat_doc::AudioFile>,
    /// What is written on it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

/// A modulation route of a preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    /// The output moving the knob: (module, port).
    pub from: (usize, String),
    /// The knob: (module, parameter).
    pub to: (usize, String),
    /// How far it moves it.
    pub depth: f32,
    /// What scales it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<(usize, String)>,
    /// How the source is read.
    pub polarity: Polarity,
}

/// The modules `ids` (in document order) as a preset called `name`.
pub fn capture(doc: &Document, ids: &[ModuleId], name: &str) -> Preset {
    let mut mods: Vec<&sat_doc::Module> = doc
        .modules
        .values()
        // a pinned scope belongs to the panel
        .filter(|m| ids.contains(&m.id) && m.kind != crate::fx::SIGNAL)
        .collect();
    mods.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
    let index: HashMap<ModuleId, usize> = mods.iter().enumerate().map(|(i, m)| (m.id, i)).collect();
    // positions from the group's corner, zone by zone
    let mut corner: HashMap<ZoneId, (f32, f32)> = HashMap::new();
    for m in &mods {
        let c = corner.entry(m.zone).or_insert(m.pos);
        *c = (c.0.min(m.pos.0), c.1.min(m.pos.1));
    }
    let modules = mods
        .iter()
        .map(|m| {
            let c = corner[&m.zone];
            let m = &crate::shared::portable(doc, m);
            Part {
                kind: m.kind.clone(),
                name: m.name.clone(),
                params: m.params.clone(),
                pos: (m.pos.0 - c.0, m.pos.1 - c.1),
                audio: m.audio,
                plugin: m.plugin.clone(),
                plugin_state: m.plugin_state.clone(),
                plugin_knobs: m.plugin_knobs.iter().cloned().collect(),
                slices: m.slices.iter().copied().collect(),
                map: m.map.iter().cloned().collect(),
                files: library_files(doc, m),
                text: m.text.clone(),
            }
        })
        .collect();
    let at = |p: &PortRef| index.get(&p.module).map(|i| (*i, p.port.clone()));
    let mut cables: Vec<(usize, String, usize, String)> = doc
        .cables
        .values()
        .filter_map(|k| {
            let to = &k.to;
            let ((a, pa), (b, pb)) = (at(&k.from)?, at(to)?);
            Some((a, pa, b, pb))
        })
        .collect();
    cables.sort();
    let mut routes: Vec<Route> = doc
        .mod_routes
        .values()
        .filter_map(|r| {
            let to = (*index.get(&r.module)?, r.param.clone());
            let via = match &r.via {
                Some(v) => Some(at(v)?),
                None => None,
            };
            Some(Route { from: at(&r.from)?, to, depth: r.depth, via, polarity: r.polarity })
        })
        .collect();
    routes.sort_by(|a, b| (&a.to, &a.from).cmp(&(&b.to, &b.from)));
    // a group saved whole keeps the knobs and ports its card shows
    let group = ids
        .first()
        .and_then(|m| doc.group_of(*m))
        .filter(|g| g.members.len() == ids.len() && ids.iter().all(|m| g.members.contains(m)));
    let pick = |v: &im::Vector<(ModuleId, String)>| -> Vec<(usize, String)> {
        v.iter().filter_map(|(m, k)| Some((*index.get(m)?, k.clone()))).collect()
    };
    let (knobs, ports) = group.map_or((Vec::new(), Vec::new()), |g| (pick(&g.knobs), pick(&g.ports)));
    Preset { name: name.to_string(), modules, cables, routes, knobs, ports }
}

/// The recordings of `m` that come with the app.
fn library_files(doc: &Document, m: &sat_doc::Module) -> Vec<sat_doc::AudioFile> {
    let ids: std::collections::BTreeSet<AudioId> = m.map.iter().map(|z| z.audio).collect();
    ids.iter().filter_map(|a| doc.audio.get(a)).filter(|f| f.in_library()).cloned().collect()
}

/// Every module of `track`'s zones.
pub fn track_modules(doc: &Document, track: TrackId) -> Vec<ModuleId> {
    let Some(t) = doc.tracks.get(&track) else { return Vec::new() };
    let zones: Vec<ZoneId> =
        t.source_zone.into_iter().chain(t.instrument_zone).chain(t.fx_zones.iter().copied()).collect();
    let ours = |m: &&sat_doc::Module| zones.contains(&m.zone);
    doc.modules.values().filter(ours).map(|m| m.id).collect()
}

/// The zone of `track` a module kind goes in.
pub fn zone_for(doc: &Document, track: TrackId, kind: &str) -> Option<ZoneId> {
    let t = doc.tracks.get(&track)?;
    if crate::SOURCES.iter().any(|(k, _)| *k == kind) || crate::notefx::MODULES.iter().any(|(k, _)| *k == kind) {
        t.source_zone
    } else if crate::fx::is_fx(kind) {
        t.fx_zones.front().copied()
    } else {
        t.instrument_zone
    }
}

/// Ops that put `preset` on `track`: each module in its own zone, offset
/// by `at(zone)` (where the group's corner goes there), with its cables
/// and routes. Modules whose zone the track lacks, sounds the project
/// doesn't have and cables the zones don't allow are left out. Several
/// modules are grouped as one card, named after the preset. Returns the
/// new modules too.
pub fn place(
    doc: &Document,
    track: TrackId,
    preset: &Preset,
    mut at: impl FnMut(ZoneId) -> (f32, f32),
) -> (Vec<ModuleId>, Vec<Op>) {
    let mut ops = Vec::new();
    let mut ids: Vec<Option<(ModuleId, ZoneId)>> = Vec::new();
    let mut corners: HashMap<ZoneId, (f32, f32)> = HashMap::new();
    let mut added: std::collections::HashSet<AudioId> = Default::default();
    for p in &preset.modules {
        let Some(zone) = zone_for(doc, track, &p.kind) else {
            ids.push(None);
            continue;
        };
        let c = *corners.entry(zone).or_insert_with(|| at(zone));
        let id = ModuleId::new();
        ops.push(Op::AddModule {
            id,
            grid: zone,
            kind: p.kind.clone(),
            name: p.name.clone(),
            params: p.params.clone(),
            pos: (c.0 + p.pos.0, c.1 + p.pos.1),
        });
        if let Some(a) = p.audio.filter(|a| doc.audio.contains_key(a)) {
            ops.push(Op::SetModuleAudio { module: id, audio: Some(a) });
            if !p.slices.is_empty() {
                ops.push(Op::SetModuleSlices { module: id, slices: p.slices.iter().copied().collect() });
            }
        }
        if !p.map.is_empty() {
            for f in &p.files {
                if !doc.audio.contains_key(&f.id) && added.insert(f.id) {
                    ops.push(Op::AddAudio { file: f.clone() });
                }
            }
            let there = |z: &&sat_doc::KeyZone| doc.audio.contains_key(&z.audio) || added.contains(&z.audio);
            ops.push(Op::SetModuleMap { module: id, map: p.map.iter().filter(there).cloned().collect() });
        }
        if p.plugin.is_some() {
            ops.push(Op::SetModulePlugin { module: id, plugin: p.plugin.clone() });
            ops.push(Op::SetPluginState { module: id, state: p.plugin_state.clone() });
            ops.push(Op::SetPluginKnobs { module: id, knobs: p.plugin_knobs.iter().cloned().collect() });
        }
        if !p.text.is_empty() {
            ops.push(Op::SetModuleText { module: id, text: p.text.clone() });
        }
        ids.push(Some((id, zone)));
    }
    let port = |i: usize, key: &str| ids.get(i).copied().flatten().map(|(m, z)| (PortRef::new(m, key), z));
    for (a, pa, b, pb) in &preset.cables {
        let (Some((from, fz)), Some((to, tz))) = (port(*a, pa), port(*b, pb)) else { continue };
        if fz == tz || doc.route_reaches(fz, tz) || doc.backward(fz, tz) {
            ops.push(Op::Connect { id: CableId::new(), from, to });
        }
    }
    for r in &preset.routes {
        let (Some((from, _)), Some((knob, zone))) = (port(r.from.0, &r.from.1), port(r.to.0, &r.to.1)) else {
            continue;
        };
        let id = ModRouteId::new();
        let mut route = ModRoute::new(id, zone, from, knob.module, &r.to.1, r.depth);
        route.via = r.via.as_ref().and_then(|(i, k)| port(*i, k)).map(|(p, _)| p);
        route.polarity = r.polarity;
        ops.push(Op::SetModRoute { id, route: Some(route) });
    }
    crate::instrument::plug_in(doc, &mut ops);
    let made: Vec<ModuleId> = ids.iter().flatten().map(|(m, _)| *m).collect();
    // several modules land as one card, opened with a double-click
    if made.len() > 1 {
        let id = sat_doc::GroupId::new();
        let mut group = sat_doc::Group::new(id, preset.name.clone(), made.iter().copied());
        let mine = |v: &[(usize, String)]| -> im::Vector<(ModuleId, String)> {
            v.iter().filter_map(|(i, k)| Some((ids.get(*i).copied().flatten()?.0, k.clone()))).collect()
        };
        group.knobs = mine(&preset.knobs);
        group.ports = mine(&preset.ports);
        ops.push(Op::SetGroup { id, group: Some(group) });
    }
    (made, ops)
}

/// A preset as the text of its file.
pub fn to_json(p: &Preset) -> String {
    serde_json::to_string_pretty(p).unwrap_or_default()
}

/// A preset read from its file's text.
pub fn from_json(s: &str) -> Option<Preset> {
    serde_json::from_str(s).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instrument as ins;

    #[test]
    fn a_patch_saves_and_lands_on_another_track_whole() {
        let mut h = sat_doc::History::new(Document::new(1), 8);
        let (a, op) = Op::add_track("a", None, 0);
        h.apply("a", [op]).unwrap();
        let (b, op) = Op::add_track("b", None, 1);
        h.apply("b", [op]).unwrap();
        let ig = h.doc().tracks[&a].instrument_zone.unwrap();
        let (mut ops, ids) = ins::default_patch_ops(ig, &[(ins::FILTER, "cutoff", 900.0)]);
        let lfo = ModuleId::new();
        ops.push(Op::AddModule {
            id: lfo,
            grid: ig,
            kind: ins::LFO.into(),
            name: "wobble".into(),
            params: crate::default_params(ins::LFO),
            pos: (40.0, 500.0),
        });
        h.apply("patch", ops).unwrap();
        let rid = ModRouteId::new();
        let r = ModRoute::new(rid, ig, PortRef::new(lfo, "out"), ids[1], "cutoff", 0.4);
        h.apply("route", [Op::SetModRoute { id: rid, route: Some(r) }]).unwrap();
        let doc = h.doc().clone();
        let p = capture(&doc, &track_modules(&doc, a), "wobble bass");
        let p = from_json(&to_json(&p)).unwrap();
        assert_eq!(p.name, "wobble bass");
        assert_eq!(p.routes.len(), 1);
        let n_mods = p.modules.len();
        let n_cables = p.cables.len();
        assert!(n_mods >= 6 && n_cables >= 5, "{n_mods} {n_cables}");
        let (made, ops) = place(&doc, b, &p, |_| (100.0, 100.0));
        h.apply("preset", ops).unwrap();
        let d = h.doc();
        assert_eq!(made.len(), n_mods);
        let ig_b = d.tracks[&b].instrument_zone.unwrap();
        assert!(made.iter().all(|m| d.modules[m].zone == ig_b || Some(d.modules[m].zone) == d.tracks[&b].source_zone));
        assert_eq!(d.cables.values().filter(|k| made.contains(&k.from.module)).count(), n_cables);
        let r = d.mod_routes.values().find(|r| r.zone == ig_b).expect("the route came too");
        assert_eq!(d.modules[&r.module].params.get("cutoff"), Some(&900.0));
        assert_eq!(d.modules[&r.from.module].name, "wobble");
        // the group keeps its shape: the lfo is still 500 below the top
        let w = made.iter().find(|m| d.modules[*m].name == "wobble").unwrap();
        assert!(d.modules[w].pos.1 >= 500.0);
        // and lands as one card, closed, named after the preset
        let g = d.group_of(made[0]).expect("grouped");
        assert_eq!((g.name.as_str(), g.members.len(), g.open), ("wobble bass", n_mods, false));
        // a group saved whole keeps the knobs and ports its card shows
        let mut g = g.clone();
        let filt = *made.iter().find(|m| d.modules[*m].kind == ins::FILTER).unwrap();
        g.knobs.push_back((filt, "cutoff".into()));
        g.ports.push_back((filt, "cutoff".into()));
        h.apply("knobs", [Op::SetGroup { id: g.id, group: Some(g.clone()) }]).unwrap();
        let again = capture(h.doc(), &made, "sub");
        assert_eq!((again.knobs.len(), again.ports.len()), (1, 1));
        let doc2 = h.doc().clone();
        let (made2, ops) = place(&doc2, a, &again, |_| (900.0, 100.0));
        h.apply("again", ops).unwrap();
        let g2 = h.doc().group_of(made2[0]).unwrap();
        assert_eq!(h.doc().modules[&g2.knobs[0].0].kind, ins::FILTER);
        assert_eq!(g2.ports[0].1, "cutoff");
        // a part of it: only what's between the picked modules
        let part = capture(&doc, &[ids[1], lfo], "two");
        assert_eq!(part.modules.len(), 2);
        assert!(part.cables.is_empty() && part.routes.len() == 1);
    }
}
