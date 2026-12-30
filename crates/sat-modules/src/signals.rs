//! Looking at signals: which output a port shows, and scopes pinned to the
//! track's panel.

use sat_doc::*;

use crate::fx;

/// The engine's key for a module's output port, to look at its signal
/// (never 0).
pub fn port_key(port: &PortRef) -> u64 {
    use std::hash::{Hash, Hasher};
    // the default hasher's keys are fixed, so a port keeps its key when the
    // project is compiled again
    let mut h = std::hash::DefaultHasher::new();
    port.hash(&mut h);
    h.finish().max(1)
}

/// The output cabled into `module`'s input `port`.
pub fn into(doc: &Document, module: ModuleId, port: &str) -> Option<PortRef> {
    let to = Endpoint::Port(PortRef::new(module, port));
    doc.cables.values().find(|k| k.to == to).map(|k| k.from.clone())
}

/// Whether a cable or a modulation leaves `port`.
pub fn used(doc: &Document, port: &PortRef) -> bool {
    doc.cables.values().any(|k| k.from == *port)
        || doc.mod_routes.values().any(|r| r.from == *port || r.via.as_ref() == Some(port))
}

/// The track `port`'s module is on.
fn track_of(doc: &Document, port: &PortRef) -> Option<TrackId> {
    doc.modules.get(&port.module).and_then(|m| doc.zones.get(&m.zone)).map(|z| z.track)
}

/// The scope in the panel that shows `port`.
pub fn pinned(doc: &Document, port: &PortRef) -> Option<ModuleId> {
    doc.modules.values().find(|m| m.kind == fx::SIGNAL && m.watch.as_ref() == Some(port)).map(|m| m.id)
}

/// Ops that pin a scope of `port` to its track's panel, or take the one
/// there away.
pub fn toggle_pin(doc: &Document, port: &PortRef) -> Vec<Op> {
    if let Some(id) = pinned(doc, port) {
        return vec![Op::RemoveModule { id }];
    }
    let zone = track_of(doc, port).and_then(|t| doc.tracks.get(&t)).and_then(|t| t.fx_zones.front().copied());
    let Some(grid) = zone else { return Vec::new() };
    let id = ModuleId::new();
    let name = fx::SIGNAL.to_string();
    // where it stands says only its order in the panel: after the others
    let x = doc.modules_on(grid).map(|m| m.pos.0 + 1.0).fold(0.0f32, f32::max);
    vec![
        Op::AddModule { id, grid, kind: fx::SIGNAL.into(), name, params: Default::default(), pos: (x, 0.0) },
        Op::SetModuleWatch { module: id, port: Some(port.clone()) },
    ]
}
