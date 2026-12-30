//! Track management from the arrangement: duplicating, moving, adding and
//! removing tracks, as pure functions from a document to ops.

use std::collections::HashMap;

use sat_doc::{
    CableId, ClipId, Document, Endpoint, LaneId, ModRoute, ModRouteId, ModuleId, NewZones, Op, ParamTarget,
    PlacementId, PortRef, TrackFlag, TrackId, TrackKind, ZoneId,
};

/// Old ids to the copy's ids.
#[derive(Default)]
struct Ids {
    grids: HashMap<ZoneId, ZoneId>,
    modules: HashMap<ModuleId, ModuleId>,
    clips: HashMap<ClipId, ClipId>,
    track: Option<(TrackId, TrackId)>,
}

impl Ids {
    fn target(&self, t: &ParamTarget) -> Option<ParamTarget> {
        let (from, to) = self.track?;
        Some(match t {
            ParamTarget::Module { module, param } => {
                ParamTarget::Module { module: *self.modules.get(module)?, param: param.clone() }
            }
            ParamTarget::Macro { zone: grid, index } => {
                ParamTarget::Macro { zone: *self.grids.get(grid)?, index: *index }
            }
            ParamTarget::Gain(x) if *x == from => ParamTarget::Gain(to),
            ParamTarget::Pan(x) if *x == from => ParamTarget::Pan(to),
            ParamTarget::SendLevel { track, target } if *track == from => {
                ParamTarget::SendLevel { track: to, target: *target }
            }
            _ => return None,
        })
    }

    fn port(&self, p: &PortRef) -> Option<PortRef> {
        Some(PortRef::new(*self.modules.get(&p.module)?, p.port.clone()))
    }
}

/// Where `t` sits: its parent and index among its siblings.
pub fn position(doc: &Document, t: TrackId) -> Option<(Option<TrackId>, usize)> {
    let parent = doc.tracks.get(&t)?.parent;
    let i = doc.children_of(parent).iter().position(|x| *x == t)?;
    Some((parent, i))
}

/// Ops that copy track `t` right below itself: its grids with every module,
/// macro and cable, its clips with their patterns, its placements, session
/// slots, automation lanes, mixer settings and sends. A group is copied
/// without its tracks. The copy's id and the ops; `None` for master.
pub fn duplicate_track(doc: &Document, t: TrackId) -> Option<(TrackId, Vec<Op>)> {
    let tr = doc.tracks.get(&t)?;
    if tr.kind == TrackKind::Master {
        return None;
    }
    let (parent, index) = position(doc, t)?;
    let id = TrackId::new();
    let mut ids = Ids { track: Some((t, id)), ..Default::default() };
    let fresh = |g: Option<ZoneId>, ids: &mut Ids| {
        g.map(|g| {
            let n = ZoneId::new();
            ids.grids.insert(g, n);
            n
        })
    };
    let source = fresh(tr.source_zone, &mut ids);
    let instrument = fresh(tr.instrument_zone, &mut ids);
    // a VCA has none (and ignores the id)
    let fx = fresh(tr.fx_zones.front().copied(), &mut ids).unwrap_or_else(ZoneId::new);
    let mut ops = vec![Op::AddTrack {
        id,
        kind: tr.kind,
        name: format!("{} copy", tr.name),
        color: tr.color,
        parent,
        index: index + 1,
        grids: NewZones { source, instrument, fx },
    }];
    for (i, g) in tr.fx_zones.iter().enumerate().skip(1) {
        let n = ZoneId::new();
        ids.grids.insert(*g, n);
        ops.push(Op::AddFxZone { id: n, track: id, index: i });
    }
    // the cards stay where they were put
    for (g, n) in &ids.grids {
        if let Some(at) = doc.zones.get(g).and_then(|z| z.at) {
            ops.push(Op::PlaceZone { id: *n, at: Some(at) });
        }
    }
    // sends first: lanes and clips may drive them
    for s in tr.sends.iter() {
        ops.push(Op::AddSend { track: id, target: s.target, level_db: s.level_db, pre_fader: s.pre_fader });
    }
    // modules, then their sounds, slices and plugins
    let grids: Vec<ZoneId> = ids.grids.keys().copied().collect();
    for g in &grids {
        for m in doc.modules_on(*g) {
            let n = ModuleId::new();
            ids.modules.insert(m.id, n);
            ops.push(Op::AddModule {
                id: n,
                grid: ids.grids[g],
                kind: m.kind.clone(),
                name: m.name.clone(),
                params: m.params.clone(),
                pos: m.pos,
            });
            if m.audio.is_some() {
                ops.push(Op::SetModuleAudio { module: n, audio: m.audio });
            }
            if !m.slices.is_empty() {
                ops.push(Op::SetModuleSlices { module: n, slices: m.slices.clone() });
            }
            if m.plugin.is_some() {
                ops.push(Op::SetModulePlugin { module: n, plugin: m.plugin.clone() });
                ops.push(Op::SetPluginState { module: n, state: m.plugin_state.clone() });
                ops.push(Op::SetPluginKnobs { module: n, knobs: m.plugin_knobs.clone() });
            }
            if !m.text.is_empty() {
                ops.push(Op::SetModuleText { module: n, text: m.text.clone() });
            }
        }
    }
    for g in &grids {
        for (m, port) in doc.modules_on(*g).filter_map(|m| Some((m.id, m.watch.as_ref()?))) {
            ops.push(Op::SetModuleWatch { module: ids.modules[&m], port: ids.port(port) });
        }
    }
    if !tr.panel.is_empty() {
        let order = tr.panel.iter().filter(|m| m.is_none_or(|m| ids.modules.contains_key(&m)));
        ops.push(Op::SetPanel { track: id, order: order.map(|m| m.map(|m| ids.modules[&m])).collect() });
    }
    if !tr.panel_sizes.is_empty() {
        let of = |m: &Option<ModuleId>| m.map_or(Some(None), |m| ids.modules.get(&m).map(|n| Some(*n)));
        let sizes = tr.panel_sizes.iter().filter_map(|(m, s)| Some((of(m)?, *s))).collect();
        ops.push(Op::SetPanelSizes { track: id, sizes });
    }
    // clips, before the cables that feed their inlets
    for c in doc.all_clips_on(t) {
        let n = ClipId::new();
        ids.clips.insert(c.id, n);
        ops.push(Op::AddClip {
            id: n,
            track: id,
            name: c.name.clone(),
            color: c.color,
            length: c.length,
            looped: c.looped,
            seed: c.seed,
        });
        if c.audio.is_some() {
            ops.push(Op::SetClipAudio { clip: n, audio: c.audio.clone() });
        }
        if !c.launch.is_default() {
            ops.push(Op::SetClipLaunch { clip: n, launch: c.launch });
        }
        if let Some(target) = c.auto.as_ref().and_then(|x| ids.target(x)) {
            ops.push(Op::SetClipAuto { clip: n, target: Some(target) });
        }
    }
    for g in &grids {
        for k in doc.cables_on(*g) {
            let to = match &k.to {
                Endpoint::Port(p) => Endpoint::Port(ids.port(p)?),
                Endpoint::Inlet(c) => Endpoint::Inlet(*ids.clips.get(c)?),
            };
            ops.push(Op::Connect { id: CableId::new(), from: ids.port(&k.from)?, to });
        }
        for r in doc.routes_on(*g) {
            let nid = ModRouteId::new();
            let route = ModRoute {
                id: nid,
                zone: ids.grids[g],
                from: ids.port(&r.from)?,
                module: *ids.modules.get(&r.module)?,
                param: r.param.clone(),
                depth: r.depth,
                via: match &r.via {
                    Some(v) => Some(ids.port(v)?),
                    None => None,
                },
                polarity: r.polarity,
            };
            ops.push(Op::SetModRoute { id: nid, route: Some(route) });
        }
        let grid = &doc.zones[g];
        for (i, slot) in grid.slots.iter() {
            let mut slot = slot.clone();
            for b in slot.binds.iter_mut() {
                b.module = ids.modules[&b.module];
            }
            ops.push(Op::SetMacroSlot { grid: ids.grids[g], index: *i, slot: Some(slot) });
        }
        for (i, v) in grid.macros.iter().enumerate() {
            if *v != 0.0 {
                ops.push(Op::SetValue { target: ParamTarget::Macro { zone: ids.grids[g], index: i as u8 }, value: *v });
            }
        }
    }
    // patterns, clip envelopes and snapshots
    for ((m, c), pat) in doc.patterns.iter() {
        let (Some(nm), Some(nc)) = (ids.modules.get(m), ids.clips.get(c)) else { continue };
        ops.push(Op::WritePattern { module: *nm, clip: *nc, notes: pat.notes.clone() });
        if !pat.overrides.is_empty() {
            ops.push(Op::SetOverrides { module: *nm, clip: *nc, overrides: pat.overrides.clone() });
        }
        if !pat.chords.is_empty() {
            ops.push(Op::WriteChords { module: *nm, clip: *nc, chords: pat.chords.clone() });
        }
        if !pat.steps.is_empty() {
            ops.push(Op::SetSteps { module: *nm, clip: *nc, steps: pat.steps.clone() });
        }
    }
    for c in doc.all_clips_on(t) {
        let n = ids.clips[&c.id];
        for (target, points) in &c.envelopes {
            if let Some(target) = ids.target(target) {
                ops.push(Op::SetClipEnvelope { clip: n, target, points: points.clone() });
            }
        }
        for (target, v) in &c.snapshot {
            if let Some(target) = ids.target(target) {
                ops.push(Op::SetSnapshot { clip: n, target, value: Some(*v) });
            }
        }
        for m in c.sources.iter().filter_map(|m| ids.modules.get(m)) {
            ops.push(Op::SetClipSource { clip: n, module: *m, on: true });
        }
        for m in c.thru.iter().filter_map(|m| ids.modules.get(m)) {
            ops.push(Op::SetClipThru { clip: n, module: *m, thru: true });
        }
    }
    // the arrangement and the session
    for p in doc.placements.values() {
        if let Some(c) = ids.clips.get(&p.clip) {
            ops.push(Op::AddPlacement {
                id: PlacementId::new(),
                clip: *c,
                start: p.start,
                offset: p.offset,
                length: p.length,
            });
        }
    }
    for ((scene, track), clip) in doc.slots.iter() {
        if *track == t
            && let Some(c) = ids.clips.get(clip)
        {
            ops.push(Op::SetSlot { scene: *scene, track: id, clip: Some(*c) });
        }
    }
    for ((scene, target), clip) in doc.auto_slots.iter() {
        if let (Some(c), Some(target)) = (ids.clips.get(clip), ids.target(target)) {
            ops.push(Op::SetAutoSlot { scene: *scene, target, clip: Some(*c) });
        }
    }
    for l in doc.lanes.values() {
        if let Some(target) = ids.target(&l.target) {
            let lane = LaneId::new();
            ops.push(Op::AddLane { id: lane, target });
            ops.push(Op::SetLanePoints { id: lane, points: l.points.clone() });
        }
    }
    // the mixer
    ops.push(Op::SetValue { target: ParamTarget::Gain(id), value: tr.mixer.gain_db });
    ops.push(Op::SetValue { target: ParamTarget::Pan(id), value: tr.mixer.pan });
    if tr.vca.is_some() {
        ops.push(Op::SetVca { id, vca: tr.vca });
    }
    if tr.mixer.mute {
        ops.push(Op::SetTrackFlag { id, flag: TrackFlag::Mute, on: true });
    }
    let default = if tr.kind.has_clips() { sat_doc::Monitor::Auto } else { sat_doc::Monitor::Off };
    if tr.monitor != default {
        ops.push(Op::SetMonitor { id, monitor: tr.monitor });
    }
    Some((id, ops))
}

/// The op that moves `t` one place up (or down) among its siblings, if it can.
pub fn move_by(doc: &Document, t: TrackId, down: bool) -> Option<Op> {
    let (parent, i) = position(doc, t)?;
    let siblings = doc.children_of(parent);
    let j = if down { i + 1 } else { i.checked_sub(1)? };
    let other = *siblings.get(j)?;
    // returns stay below tracks and groups, VCAs below them, master last
    let kind = |x: TrackId| doc.tracks[&x].kind;
    let rank = |k: TrackKind| match k {
        TrackKind::Track | TrackKind::Group => 0,
        TrackKind::Return => 1,
        TrackKind::Vca => 2,
        TrackKind::Master => 3,
    };
    if rank(kind(t)) != rank(kind(other)) || kind(other) == TrackKind::Master {
        return None;
    }
    Some(Op::MoveTrack { id: t, parent, index: j })
}

/// The project's VCAs, in order.
pub fn vcas(doc: &Document) -> Vec<TrackId> {
    doc.tracks_in_order().into_iter().filter(|t| doc.tracks[t].kind == TrackKind::Vca).collect()
}

/// The tracks, groups and returns on VCA `v`, in order.
pub fn vca_members(doc: &Document, v: TrackId) -> Vec<TrackId> {
    doc.tracks_in_order().into_iter().filter(|t| doc.tracks[t].vca == Some(v)).collect()
}

/// The next of the theme's track colours after `c`.
pub fn next_color(c: sat_doc::Color) -> sat_doc::Color {
    sat_doc::Color((c.0 + 1) % 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duplicated_track_plays_the_same_clips_through_the_same_patch() {
        let doc = crate::fixture::fixture().doc;
        let t =
            *doc.clips.values().find(|c| sat_modules::editing_source(&doc, c.id).is_some()).map(|c| &c.track).unwrap();
        let (id, ops) = duplicate_track(&doc, t).unwrap();
        let mut h = sat_doc::History::new(doc.clone(), 10);
        h.apply("dup", ops).unwrap();
        let d = h.doc();
        let (a, b) = (&d.tracks[&t], &d.tracks[&id]);
        assert_eq!(position(d, id).unwrap().1, position(d, t).unwrap().1 + 1);
        let count = |g: Option<ZoneId>| g.map_or(0, |g| d.modules_on(g).count());
        assert_eq!(count(a.instrument_zone), count(b.instrument_zone));
        assert_eq!(count(a.source_zone), count(b.source_zone));
        assert_eq!(d.cables_on(a.instrument_zone.unwrap()).count(), d.cables_on(b.instrument_zone.unwrap()).count());
        let placed = |track: TrackId| {
            let mut v: Vec<_> = d
                .placements
                .values()
                .filter(|p| d.clips[&p.clip].track == track)
                .map(|p| (p.start, p.length))
                .collect();
            v.sort();
            v
        };
        assert_eq!(placed(t), placed(id));
        for c in d.clips_on(t) {
            let copy = d.clips_on(id).find(|x| x.name == c.name && x.length == c.length).unwrap();
            if let (Some(sa), Some(sb)) =
                (sat_modules::editing_source(d, c.id), sat_modules::editing_source(d, copy.id))
            {
                assert_eq!(sat_modules::effective_notes(d, sa, c.id), sat_modules::effective_notes(d, sb, copy.id));
            }
        }
    }

    #[test]
    fn every_track_of_the_demo_duplicates() {
        let doc = crate::fixture::fixture().doc;
        for t in doc.tracks.keys() {
            let Some((_, ops)) = duplicate_track(&doc, *t) else {
                assert_eq!(doc.tracks[t].kind, TrackKind::Master);
                continue;
            };
            let mut h = sat_doc::History::new(doc.clone(), 10);
            h.apply("dup", ops).unwrap_or_else(|e| panic!("{}: {e}", doc.tracks[t].name));
        }
    }

    #[test]
    fn a_copy_keeps_its_automated_sends() {
        use crate::automation::{lane_of, missing_send, send_targets, track_lanes};
        let mut h = sat_doc::History::new(crate::fixture::fixture().doc, 10);
        let d = h.doc();
        let t = d.tracks.values().find(|t| t.kind == TrackKind::Track && t.sends.len() < 2).unwrap().id;
        assert_eq!(send_targets(d, t).len(), 2, "one per return, sent to or not");
        assert!(send_targets(d, d.master).is_empty());
        let target = send_targets(d, t).into_iter().find(|x| d.base_value(x).is_none()).unwrap();
        let mut ops: Vec<Op> = missing_send(d, &target).into_iter().collect();
        assert_eq!(ops.len(), 1);
        ops.push(Op::AddLane { id: LaneId::new(), target: target.clone() });
        h.apply("automate", ops).unwrap();
        assert!(missing_send(h.doc(), &target).is_none());
        assert!(track_lanes(h.doc(), t).iter().any(|l| l.target == target), "it shows under the track");
        let (id, ops) = duplicate_track(h.doc(), t).unwrap();
        h.apply("dup", ops).unwrap();
        let ParamTarget::SendLevel { target: ret, .. } = target else { unreachable!() };
        assert!(lane_of(h.doc(), &ParamTarget::SendLevel { track: id, target: ret }).is_some());
    }

    #[test]
    fn tracks_move_among_their_siblings_but_not_past_the_returns() {
        let doc = crate::fixture::fixture().doc;
        let first = doc.root[0];
        assert!(move_by(&doc, first, false).is_none());
        assert_eq!(move_by(&doc, first, true), Some(Op::MoveTrack { id: first, parent: None, index: 1 }));
        let last_main = *doc
            .root
            .iter()
            .rev()
            .find(|t| !matches!(doc.tracks[*t].kind, TrackKind::Return | TrackKind::Master))
            .unwrap();
        assert!(move_by(&doc, last_main, true).is_none());
    }
}
