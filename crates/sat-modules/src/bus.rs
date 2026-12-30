//! Buses between tracks: a send module on one track writes to one of
//! [`BUSES`] buses, and a receive module on any track hears it a block
//! late (so tracks can listen to each other both ways, a kick ducking a
//! bass while the bass shapes the kick). In a voice patch they carry a
//! control signal (the voices summed); in an fx zone, audio.

use sat_doc::{Document, Module, ModuleId};

use crate::spec::{ParamSpec, Unit, p};
use crate::{fx, instrument};

/// Buses a project has.
pub const BUSES: usize = 99;

/// The bus a send or receive uses (`bus`, 0-based, shown 1–99).
pub const BUS: &str = "bus";

const NAMES: &[&str; BUSES] = &[
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17", "18", "19", "20",
    "21", "22", "23", "24", "25", "26", "27", "28", "29", "30", "31", "32", "33", "34", "35", "36", "37", "38", "39",
    "40", "41", "42", "43", "44", "45", "46", "47", "48", "49", "50", "51", "52", "53", "54", "55", "56", "57", "58",
    "59", "60", "61", "62", "63", "64", "65", "66", "67", "68", "69", "70", "71", "72", "73", "74", "75", "76", "77",
    "78", "79", "80", "81", "82", "83", "84", "85", "86", "87", "88", "89", "90", "91", "92", "93", "94", "95", "96",
    "97", "98", "99",
];

const LAST: f32 = BUSES as f32 - 1.0;

/// Parameters of a voice-patch send or receive.
pub const BUS_P: [ParamSpec; 1] = [p(BUS, "bus", 0.0, LAST, 0.0, Unit::Choice(NAMES))];

/// Parameters of an fx send or receive.
pub const FX_BUS_P: [ParamSpec; 2] =
    [p(BUS, "bus", 0.0, LAST, 0.0, Unit::Choice(NAMES)), p("level", "level", -60.0, 6.0, 0.0, Unit::Db)];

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

/// How many buses to offer in a list: those in use and one more, and eight
/// at least.
pub fn offered(doc: &Document) -> usize {
    let used = doc.modules.values().filter(|m| is_send(&m.kind) || is_receive(&m.kind)).map(|m| bus_of(m) + 2);
    used.max().unwrap_or(0).clamp(8, BUSES)
}

/// The sends of the project writing to `bus`, in a stable order.
pub fn sends_to(doc: &Document, bus: usize) -> Vec<ModuleId> {
    doc.modules.values().filter(|m| is_send(&m.kind) && bus_of(m) == bus).map(|m| m.id).collect()
}
