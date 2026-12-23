//! Buses between tracks: a send module on one track writes to one of
//! [`BUSES`] buses, and a receive module on any track hears it a block
//! late (so tracks can listen to each other both ways, a kick ducking a
//! bass while the bass shapes the kick). In a voice patch they carry a
//! control signal (the voices summed); in an fx zone, audio.

use sat_doc::{Document, Module, ModuleId};

use crate::spec::{ParamSpec, Unit, p};
use crate::{fx, instrument};

/// Buses a project has.
pub const BUSES: usize = 8;

/// The bus a send or receive uses (`bus`, 0-based, shown 1–8).
pub const BUS: &str = "bus";

const NAMES: &[&str] = &["1", "2", "3", "4", "5", "6", "7", "8"];

/// Parameters of a voice-patch send or receive.
pub const BUS_P: [ParamSpec; 1] = [p(BUS, "bus", 0.0, 7.0, 0.0, Unit::Choice(NAMES))];

/// Parameters of an fx send or receive.
pub const FX_BUS_P: [ParamSpec; 2] =
    [p(BUS, "bus", 0.0, 7.0, 0.0, Unit::Choice(NAMES)), p("level", "level", -60.0, 6.0, 0.0, Unit::Db)];

/// Does `kind` write to a bus?
pub fn is_send(kind: &str) -> bool {
    kind == instrument::BUS_SEND || kind == fx::FX_SEND
}

/// Does `kind` hear a bus?
pub fn is_receive(kind: &str) -> bool {
    kind == instrument::BUS_RECEIVE || kind == fx::FX_RECEIVE
}

/// The bus (0-based) a send or receive uses.
pub fn bus_of(m: &Module) -> usize {
    let v = m.params.get(BUS).copied().unwrap_or(0.0);
    (v.round().max(0.0) as usize).min(BUSES - 1)
}

/// The sends of the project writing to `bus`, in a stable order.
pub fn sends_to(doc: &Document, bus: usize) -> Vec<ModuleId> {
    doc.modules.values().filter(|m| is_send(&m.kind) && bus_of(m) == bus).map(|m| m.id).collect()
}
