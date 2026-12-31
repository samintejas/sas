//! Looking at signals: which output a port shows, and scopes pinned to the
//! track's panel.

use sat_doc::*;

use crate::fx;

/// The spans of time a scope can show.
pub const SPANS: [&str; 7] = ["1/16", "1/8", "1/4", "1/2", "1 bar", "2 bars", "4 bars"];
/// Where its picture starts: each time the song comes round to it, or at
/// each new note.
pub const STARTS: [&str; 2] = ["in song", "per note"];
/// What it shows of a sound.
pub const VIEWS: [&str; 3] = ["spectrum", "level", "wave"];

/// How a scope shows a signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    /// Its place in [`SPANS`].
    pub span: u8,
    /// It starts at each new note.
    pub per_note: bool,
    /// Its place in [`VIEWS`].
    pub view: u8,
}

impl Default for Look {
    fn default() -> Look {
        Look { span: 4, per_note: false, view: 0 }
    }
}

impl Look {
    /// How the pinned scope `m` shows its signal.
    pub fn of(m: &Module) -> Look {
        let get = |key: &str, or: u8| m.params.get(key).map_or(or, |v| v.round().clamp(0.0, 255.0) as u8);
        let d = Look::default();
        Look {
            span: get("span", d.span).min(SPANS.len() as u8 - 1),
            per_note: get("start", 0) > 0,
            view: get("view", d.view).min(VIEWS.len() as u8 - 1),
        }
    }

    /// The parameters that keep it in a module.
    pub fn params(self) -> [(&'static str, f32); 3] {
        [("span", self.span as f32), ("start", self.per_note as u8 as f32), ("view", self.view as f32)]
    }

    /// The span as a length of [`sat_dsp::sync::LENGTHS`].
    pub fn length(self) -> f32 {
        let name = SPANS[(self.span as usize).min(SPANS.len() - 1)];
        sat_dsp::sync::LENGTHS.iter().position(|l| *l == name).unwrap_or(0) as f32
    }
}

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
/// there away. The scope starts out showing it as `look` says.
pub fn toggle_pin(doc: &Document, port: &PortRef, look: Look) -> Vec<Op> {
    if let Some(id) = pinned(doc, port) {
        return vec![Op::RemoveModule { id }];
    }
    let zone = track_of(doc, port).and_then(|t| doc.tracks.get(&t)).and_then(|t| t.fx_zones.front().copied());
    let Some(grid) = zone else { return Vec::new() };
    let id = ModuleId::new();
    let name = fx::SIGNAL.to_string();
    let params = look.params().into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    // where it stands says only its order in the panel: after the others
    let x = doc.modules_on(grid).map(|m| m.pos.0 + 1.0).fold(0.0f32, f32::max);
    vec![
        Op::AddModule { id, grid, kind: fx::SIGNAL.into(), name, params, pos: (x, 0.0) },
        Op::SetModuleWatch { module: id, port: Some(port.clone()) },
    ]
}
