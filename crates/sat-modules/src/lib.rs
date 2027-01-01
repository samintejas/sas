//! Built-in source modules: what they are called, which editor the bottom
//! panel opens for them, and how generators turn parameters into notes.
//!
//! A source module holds no notes itself; it reads the pattern stored under
//! (module, clip). For a generator (euclid) the notes come from its
//! parameters instead, and the pattern's override layer (notes added and
//! removed by hand) is applied on top. Baking writes the combined result into
//! the pattern, clears the layer and marks the module fixed, so it plays the
//! pattern from then on; switching back to generative ignores the baked notes.

#![warn(missing_docs)]

pub mod bus;
pub mod chords;
pub mod clocked;
pub mod dice;
pub mod euclid;
pub mod fx;
pub mod groove;
pub mod instrument;
pub mod library;
pub mod live;
pub mod macros;
pub mod notefx;
pub mod own;
pub mod preset;
pub mod rack;
pub mod run;
pub mod shared;
pub mod signals;
pub mod spec;
pub mod turing;
pub mod wires;

pub use spec::{ParamSpec, Unit};
pub use wires::{clip_sources, feed_ops, feeds, takes_notes, unplug_ops};

use im::Vector;
use sat_doc::sat_time::Ticks;
use sat_doc::*;

/// Module kind of the piano roll.
pub const PIANO_ROLL: &str = "piano_roll";
/// Module kind of the euclidean generator.
pub const EUCLID: &str = "euclid";
/// Module kind of the turing (shift register) generator.
pub const TURING: &str = "turing";

/// Module kind of the recorder: the track's audio input, feeding the clips
/// recorded through it.
pub const RECORDER: &str = "recorder";

/// The recorder's input choices (its `input` parameter).
pub const INPUTS: &[&str] = &["in 1+2", "in 1", "in 2"];

/// The recorder's parameters.
pub const RECORDER_PARAMS: [ParamSpec; 1] = [spec::p("input", "input", 0.0, 2.0, 0.0, Unit::Choice(INPUTS))];

/// A piano roll's parameters: the scale it lights and helps draw in, off to
/// start with. They change no note.
pub const ROLL_PARAMS: [ParamSpec; 4] = [
    spec::p("key", "scale of", 0.0, shared::OFF, shared::OFF, Unit::Choice(shared::WHOSE)),
    spec::p("root", "root", 0.0, 11.0, 0.0, Unit::Choice(sat_dsp::scale::ROOTS)),
    spec::p("scale", "scale", 0.0, 13.0, 1.0, Unit::Choice(sat_dsp::scale::NAMES)),
    MORE_P,
];

/// The knob of [`MORE`].
pub(crate) const MORE_P: ParamSpec = spec::p(MORE, "pan, pressure, slide", 0.0, 1.0, 0.0, Unit::Choice(&["off", "on"]));

/// The audio output of the recorder.
pub const AUDIO_OUT: PortSpec = PortSpec { key: "audio", kind: PortKind::Audio, input: false };

/// The parameter that marks a generator as baked into a fixed pattern.
pub const FIXED: &str = "fixed";

/// What flows through a port. Audio and control are the same thing at the
/// same rate, so each goes into the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKind {
    /// Audio.
    Audio,
    /// A control signal.
    Mod,
}

/// A port on a module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortSpec {
    /// Port key, as cables name it.
    pub key: &'static str,
    /// What flows through it.
    pub kind: PortKind,
    /// An input (left side) rather than an output (right side).
    pub input: bool,
}

const fn out(key: &'static str) -> PortSpec {
    PortSpec { key, kind: PortKind::Mod, input: false }
}

/// The signals of a note source: pitch (MIDI, bends included), a gate as
/// high as the note is strong, and velocity. Each carries all the notes that
/// sound, a voice to each.
pub const SOURCE_PORTS: [PortSpec; 3] = [out("pitch"), out("gate"), out("vel")];

/// A piano roll's: those and, switched on by [`MORE`], what else its notes
/// carry.
const ROLL_PORTS: [PortSpec; 6] =
    [SOURCE_PORTS[0], SOURCE_PORTS[1], SOURCE_PORTS[2], out("pan"), out("pressure"), out("slide")];

/// The parameter that shows a module's ports for pan, pressure and slide.
pub const MORE: &str = "more";

/// The same for a source a clock can step through.
const CLOCKED_PORTS: [PortSpec; 5] =
    [clocked::CLOCK_IN, clocked::RESET_IN, SOURCE_PORTS[0], SOURCE_PORTS[1], SOURCE_PORTS[2]];

/// Ports of an euclid before those of its rings.
const EUCLID_FIRST: usize = 4;

/// An euclid's: pitch and gate of all its rings, then a gate for each.
fn euclid_ports() -> &'static [PortSpec] {
    static PORTS: std::sync::LazyLock<Vec<PortSpec>> = std::sync::LazyLock::new(|| {
        let ring = |i: usize| out(Box::leak((i + 1).to_string().into_boxed_str()));
        let first = [clocked::CLOCK_IN, clocked::RESET_IN, SOURCE_PORTS[0], SOURCE_PORTS[1]];
        first.into_iter().chain((0..euclid::MAX_LANES).map(ring)).collect()
    });
    &PORTS
}

/// Is `kind` a module whose outputs are the signals of notes (a source or a
/// note processor)?
pub fn sends_cv(kind: &str) -> bool {
    gives_notes(kind)
}

/// The ports of a module kind.
pub fn ports(kind: &str) -> &'static [PortSpec] {
    match kind {
        EUCLID => euclid_ports(),
        TURING => &CLOCKED_PORTS,
        PIANO_ROLL => &ROLL_PORTS,
        chords::CHORD_BUILDER => &SOURCE_PORTS,
        RECORDER => &[AUDIO_OUT],
        k if notefx::is_processor(k) => notefx::ports(k),
        k if fx::is_fx(k) => fx::ports(k),
        _ => instrument::ports(kind),
    }
}

/// The parameters of a module kind, in knob (and engine) order.
pub fn params_of(kind: &str) -> &'static [ParamSpec] {
    match kind {
        EUCLID => &euclid::PARAMS,
        TURING => &turing::PARAMS,
        chords::CHORD_BUILDER => &chords::PARAMS,
        RECORDER => &RECORDER_PARAMS,
        PIANO_ROLL => &ROLL_PARAMS,
        k if notefx::is_processor(k) => notefx::params(k),
        k if fx::is_fx(k) => fx::params(k),
        _ => instrument::params(kind),
    }
}

/// The spec of one parameter of a module kind.
pub fn spec(kind: &str, key: &str) -> Option<&'static ParamSpec> {
    params_of(kind).iter().find(|p| p.key == key).or_else(|| match kind {
        instrument::DRUM_RACK => rack::spec(key),
        EUCLID => euclid::spec(key),
        notefx::GROOVE => groove::step_spec(key),
        _ => None,
    })
}

/// The parameters of `m` there are controls for: a plugin module has no
/// more knobs than its plugin has a use for.
pub fn params_shown(m: &Module) -> impl Iterator<Item = &'static ParamSpec> {
    let plugin = instrument::hosts_plugin(&m.kind);
    let knobs = m.plugin_knobs.len();
    let rows = counted(m).unwrap_or(usize::MAX);
    params_of(&m.kind).iter().filter(move |s| {
        (!plugin || instrument::plugin_knob(s.key).is_none_or(|i| i < knobs))
            && (rows == usize::MAX || row_knob(&m.kind, s.key).is_none_or(|i| i < rows))
    })
}

/// How many of its numbered ports `m` shows, if a knob of its sets that:
/// the outputs of a note split, the inputs of a mix.
pub fn counted(m: &Module) -> Option<usize> {
    match m.kind.as_str() {
        instrument::NOTE_SPLIT => Some(instrument::split_outs(m)),
        fx::MERGE => Some(fx::mix_ins(m)),
        _ => None,
    }
}

/// The numbered port of a module of `kind` (see [`counted`]) that knob `key`
/// belongs to (0-based).
pub fn row_knob(kind: &str, key: &str) -> Option<usize> {
    match kind {
        instrument::NOTE_SPLIT => instrument::split_knob(key),
        fx::MERGE => fx::mix_knob(key),
        _ => None,
    }
}

/// The ports `m` shows: all of its kind's, but a note split and an euclid
/// have as many gates out, and a mix as many inputs, as they are set to, and
/// those for pan, pressure and slide have a switch.
pub fn ports_shown(m: &Module) -> &'static [PortSpec] {
    let all = ports(&m.kind);
    // (those that come and go are the last)
    let n = match m.kind.as_str() {
        instrument::NOTE_SPLIT => 2 + instrument::split_outs(m),
        fx::MERGE => 1 + fx::mix_ins(m),
        EUCLID => EUCLID_FIRST + euclid::lane_count(m),
        PIANO_ROLL | notefx::MERGE_NOTES if m.params.get(MORE).is_none_or(|v| *v < 0.5) => {
            if m.kind == PIANO_ROLL {
                SOURCE_PORTS.len()
            } else {
                notefx::MERGE_FIRST
            }
        }
        _ => all.len(),
    };
    &all[..n.min(all.len())]
}

/// What `m` calls parameter `key`: a plugin's knobs go by the plugin's
/// names.
pub fn param_label<'a>(m: &'a Module, key: &'a str) -> &'a str {
    let named = instrument::plugin_knob(key).filter(|_| instrument::hosts_plugin(&m.kind));
    match named.and_then(|i| m.plugin_knobs.get(i)) {
        Some(k) => &k.name,
        None => spec(&m.kind, key).map_or(key, |s| s.label),
    }
}

/// The modules that can be added to a grid of `kind`: kind and label.
pub fn catalogue(kind: ZoneKind) -> &'static [(&'static str, &'static str)] {
    match kind {
        ZoneKind::Source => &SOURCES,
        ZoneKind::Instrument => &instrument::MODULES,
        ZoneKind::Fx => &fx::MODULES,
    }
}

/// Source modules that can be added to a source grid: kind and label. The
/// note processors (see [`notefx`]) come after the sources.
pub const SOURCES: [(&str, &str); 13] = [
    (PIANO_ROLL, "piano roll"),
    (EUCLID, "euclid"),
    (TURING, "turing"),
    (chords::CHORD_BUILDER, "chord builder"),
    (RECORDER, "recorder"),
    notefx::MODULES[0],
    notefx::MODULES[1],
    notefx::MODULES[2],
    notefx::MODULES[3],
    notefx::MODULES[4],
    notefx::MODULES[5],
    notefx::MODULES[6],
    notefx::MODULES[7],
];

/// The recorder on a track's source grid, if it has one.
pub fn recorder(doc: &Document, track: TrackId) -> Option<&Module> {
    let g = doc.tracks.get(&track)?.source_zone?;
    doc.modules_on(g).find(|m| m.kind == RECORDER)
}

/// The label of a module kind.
pub fn label_of(kind: &str) -> &str {
    SOURCES
        .iter()
        .chain(instrument::MODULES.iter())
        .chain(fx::MODULES.iter())
        .find(|(k, _)| *k == kind)
        .map_or(kind, |(_, l)| l)
}

/// An op that adds a source module of `kind` to `grid` at `pos`, named after
/// its kind and numbered when the grid already has one ("euclid 2").
pub fn add_module(doc: &Document, grid: ZoneId, kind: &str, pos: (f32, f32)) -> (ModuleId, Op) {
    add_module_in(doc, grid, kind, pos, None)
}

/// [`add_module`], numbered among those of `clip` (and of no clip) only
/// when one is given.
pub fn add_module_in(
    doc: &Document,
    grid: ZoneId,
    kind: &str,
    pos: (f32, f32),
    clip: Option<ClipId>,
) -> (ModuleId, Op) {
    let label = label_of(kind);
    let seen = |m: &&Module| clip.is_none_or(|c| m.clip.is_none_or(|x| x == c));
    let taken: Vec<&str> = doc.modules_on(grid).filter(seen).map(|m| m.name.as_str()).collect();
    let name = if !taken.contains(&label) {
        label.to_string()
    } else {
        (2..).map(|i| format!("{label} {i}")).find(|n| !taken.contains(&n.as_str())).unwrap()
    };
    let id = ModuleId::new();
    (id, Op::AddModule { id, grid, kind: kind.into(), name, params: default_params(kind), pos })
}

/// Does a module kind put out notes (a source or a note processor)?
pub fn gives_notes(kind: &str) -> bool {
    matches!(kind, PIANO_ROLL | EUCLID | TURING | chords::CHORD_BUILDER) || notefx::is_processor(kind)
}

/// Every note a clip plays (one pass), its sources merged in time order.
pub fn clip_notes(doc: &Document, clip: ClipId) -> Vec<Note> {
    let mut v: Vec<Note> = clip_sources(doc, clip).into_iter().flat_map(|m| effective_notes(doc, m, clip)).collect();
    v.sort_by_key(|n| n.start);
    v
}

/// Ops that make `module` play in `clip` (of `track`): its notes cabled into
/// the instrument, and it the clip's own. Both may be added in the same
/// batch.
pub fn play_ops(doc: &Document, track: TrackId, module: ModuleId, clip: ClipId) -> Vec<Op> {
    let mut ops = Vec::new();
    if doc.modules.get(&module).is_none_or(|m| m.clip != Some(clip)) {
        ops.push(Op::SetModuleClip { module, clip: Some(clip) });
    }
    ops.extend(feed_ops(doc, track, module));
    ops
}

/// Ops that make `module` the only source `clip` plays.
pub fn wire(doc: &Document, module: ModuleId, clip: ClipId) -> Vec<Op> {
    let Some(c) = doc.clips.get(&clip) else { return Vec::new() };
    let mut ops = play_ops(doc, c.track, module, clip);
    for m in c.sources.iter().filter(|m| **m != module) {
        ops.push(Op::SetClipSource { clip, module: *m, on: false });
    }
    ops.extend(clip_sources(doc, clip).into_iter().filter(|m| *m != module).flat_map(|m| unplug_ops(doc, m)));
    wires::once(ops)
}

/// Ops that patch output `from` into input `to` (on the same zone, or from
/// the instrument zone forward to the track's fx zone, or from that fx zone
/// back to the instrument zone, a block late), moving the cable
/// `moving` if one is being dragged and replacing whatever fed `to`.
/// The way into the effects takes one sound: what is cabled there beside
/// another goes through a mix, added if there is none (see
/// [`instrument::join_up`]).
/// `None` when there are no such ports, when the cable
/// would make a loop where none may be, or when nothing could play it.
pub fn patch(doc: &Document, from: &PortRef, to: &PortRef, moving: Option<CableId>) -> Option<Vec<Op>> {
    let (a, b) = (doc.modules.get(&from.module)?, doc.modules.get(&to.module)?);
    ports(&a.kind).iter().find(|p| p.key == from.port && !p.input)?;
    let inp = ports(&b.kind).iter().find(|p| p.key == to.port && p.input)?;
    // a voice patch takes cables back to earlier modules (and a module's
    // own inputs): they feed back, a sample late
    let feeds_back = a.zone == b.zone && doc.zones.get(&a.zone).is_some_and(|z| z.kind == ZoneKind::Instrument);
    // the track's fx can feed its instrument zone back, a block late
    let across = doc.backward(a.zone, b.zone);
    // and a patch module's signal can clock a note source
    let clocks = inp.kind == PortKind::Mod && doc.route_reaches(a.zone, b.zone);
    if !(doc.forward(a.zone, b.zone) || across || clocks) || (a.id == b.id && !feeds_back) {
        return None;
    }
    if !plays_into(doc, a, b, inp) {
        return None;
    }
    let cables: Vec<&Cable> = doc.cables_on(b.zone).filter(|k| Some(k.id) != moving).collect();
    // a loop if `from` is downstream of `to`
    let mut seen = vec![to.module];
    let mut i = 0;
    while i < seen.len() && !feeds_back && !across {
        let m = seen[i];
        if m == from.module {
            return None;
        }
        for k in &cables {
            if k.from.module == m && !seen.contains(&k.to.module) {
                seen.push(k.to.module);
            }
        }
        i += 1;
    }
    let mut ops: Vec<Op> = moving.map(|id| Op::Disconnect { id }).into_iter().collect();
    if cables.iter().any(|k| k.from == *from && k.to == *to) && moving.is_none() {
        return Some(Vec::new());
    }
    // an input takes one cable
    let entry = b.kind == fx::FX_IN;
    if !entry {
        // (each clip has one of its own there, from its note modules)
        let clip = |m: ModuleId| doc.modules.get(&m).and_then(|m| m.clip);
        let others = |k: &Cable| clip(k.from.module).is_some_and(|c| a.clip.is_some_and(|x| x != c));
        for k in cables.iter().filter(|k| k.to == *to && !others(k)) {
            ops.push(Op::Disconnect { id: k.id });
        }
    }
    ops.push(Op::Connect { id: CableId::new(), from: from.clone(), to: to.clone() });
    if entry {
        instrument::join_up(doc, &mut ops);
    }
    Some(ops)
}

/// Is there a signal in the outputs of `a` that an input of `b` can hear?
/// A plugin instrument runs beside the voice patch, so its sound only goes
/// to the fx zone, as does a voice out's, and only notes play it; a
/// recorder's goes to its clips.
fn plays_into(doc: &Document, a: &Module, b: &Module, inp: &PortSpec) -> bool {
    let fx = doc.zones.get(&b.zone).is_some_and(|z| z.kind == ZoneKind::Fx);
    if a.kind == instrument::VOICE_OUT {
        return fx;
    }
    if b.kind == instrument::PLUGIN_SYNTH {
        return gives_notes(&a.kind) || a.kind == instrument::NOTE_SPLIT;
    }
    // what reshapes notes works on notes
    if notefx::is_processor(&b.kind) && !gives_notes(&a.kind) && ![clocked::CLOCK, clocked::RESET].contains(&inp.key) {
        return false;
    }
    let inside = instrument::plays_inside(&a.kind) && a.zone == b.zone;
    a.kind != RECORDER && (!instrument::plays(&a.kind) || fx || inside)
}

/// [`patch`], and a source nobody owns that now feeds the instrument
/// (straight or through a note split) given to `clip` if it plays notes on
/// the source's track, else switched on in every clip there that does.
pub fn patch_in(
    doc: &Document,
    from: &PortRef,
    to: &PortRef,
    moving: Option<CableId>,
    clip: Option<ClipId>,
) -> Option<Vec<Op>> {
    let mut ops = patch(doc, from, to, moving)?;
    let zone = doc.modules.get(&from.module).and_then(|m| doc.zones.get(&m.zone))?;
    let into = doc.modules.get(&to.module).is_some_and(|m| doc.zones[&m.zone].kind == ZoneKind::Instrument);
    let fed = doc.note_feeds(zone.track).contains(&from.module);
    let owned = doc.modules.get(&from.module).is_some_and(|m| m.clip.is_some());
    if zone.kind == ZoneKind::Source && into && is_gate(&from.port) && !fed && !owned {
        let notes = |c: &&Clip| c.audio.is_none() && !c.is_auto();
        let picked = clip.and_then(|c| doc.clips.get(&c)).filter(|c| c.track == zone.track).filter(notes);
        let module = from.module;
        match picked {
            Some(c) => ops.push(Op::SetModuleClip { module, clip: Some(c.id) }),
            None => {
                let clips = doc.clips_on(zone.track).filter(notes);
                ops.extend(clips.map(|c| Op::SetClipSource { clip: c.id, module, on: true }));
            }
        }
    }
    Some(ops)
}

/// Modules `0..x.len()` in dependency order along `edges` (from, to),
/// lowest index first (Kahn's algorithm, for a stable order). Without
/// `feedback`, modules caught in a cycle are left out; with it, a cycle is
/// broken at the leftmost module left on the canvas (`x`): the cables into
/// it from modules not yet placed (and its own) become feedback cables,
/// listed by index into `edges`.
pub fn order_of(x: &[f32], edges: &[(usize, usize)], feedback: bool) -> (Vec<usize>, Vec<usize>) {
    let n = x.len();
    let mut fed: Vec<usize> = Vec::new();
    if feedback {
        fed.extend((0..edges.len()).filter(|&e| edges[e].0 == edges[e].1));
    }
    let mut indeg = vec![0usize; n];
    for (a, b) in edges {
        if a != b {
            indeg[*b] += 1;
        }
    }
    let mut ready: std::collections::BTreeSet<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut order = Vec::new();
    let mut placed = vec![false; n];
    loop {
        while let Some(i) = ready.pop_first() {
            order.push(i);
            placed[i] = true;
            for (e, (a, b)) in edges.iter().enumerate() {
                if *a == i && *b != i && !fed.contains(&e) {
                    indeg[*b] -= 1;
                    if indeg[*b] == 0 {
                        ready.insert(*b);
                    }
                }
            }
        }
        if !feedback {
            break;
        }
        let Some(i) = (0..n).filter(|&i| !placed[i]).min_by(|&a, &b| x[a].total_cmp(&x[b]).then(a.cmp(&b))) else {
            break;
        };
        // the cables into it from modules still waiting feed back
        for (e, (a, b)) in edges.iter().enumerate() {
            if *b == i && *a != i && !placed[*a] && !fed.contains(&e) {
                fed.push(e);
            }
        }
        indeg[i] = 0;
        ready.insert(i);
    }
    (order, fed)
}

/// The cables of voice patch zone `zone` that feed back (to an earlier
/// module, or into the module itself), arriving a sample late: where the
/// compiler breaks its cycles.
pub fn feedback_cables(doc: &Document, zone: ZoneId) -> Vec<CableId> {
    if doc.zones.get(&zone).is_none_or(|z| z.kind != ZoneKind::Instrument) {
        return Vec::new();
    }
    let mods: Vec<&Module> = doc.modules_on(zone).filter(|m| !instrument::plays(&m.kind)).collect();
    let idx = |id: ModuleId| mods.iter().position(|m| m.id == id);
    let mut ids = Vec::new();
    let mut edges = Vec::new();
    for k in doc.cables_on(zone) {
        if let (Some(a), Some(b)) = (idx(k.from.module), idx(k.to.module)) {
            ids.push(k.id);
            edges.push((a, b));
        }
    }
    let x: Vec<f32> = mods.iter().map(|m| m.pos.0).collect();
    order_of(&x, &edges, true).1.into_iter().map(|e| ids[e]).collect()
}

/// The cables into voice patch zone `zone` from its track's fx zone: they
/// arrive one internal block (64 samples) late.
pub fn backward_cables(doc: &Document, zone: ZoneId) -> Vec<CableId> {
    doc.cables_on(zone)
        .filter(|k| doc.modules.get(&k.from.module).is_some_and(|m| doc.backward(m.zone, zone)))
        .map(|k| k.id)
        .collect()
}

/// The zone a route from output `from` to a knob of `module` belongs to:
/// the knob's zone, when `from` is an output (control or audio) of a patch module
/// in that zone or the track's instrument zone feeding its fx zone, or one
/// that reaches a note module of the track.
pub fn route_zone(doc: &Document, from: &PortRef, module: ModuleId) -> Option<ZoneId> {
    let (a, b) = (doc.modules.get(&from.module)?, doc.modules.get(&module)?);
    let zone = doc.zones.get(&a.zone)?;
    ports(&a.kind).iter().find(|p| p.key == from.port && !p.input)?;
    let to = doc.zones.get(&b.zone)?;
    // patch modules move knobs in their zone and the fx zone; sources move
    // the instrument zone's
    let reaches = match zone.kind {
        ZoneKind::Instrument => true,
        ZoneKind::Source => to.kind == ZoneKind::Instrument,
        ZoneKind::Fx => a.zone == b.zone && fx::modulates(&a.kind),
    };
    // the instrument zone's signals, and those of the note modules of the
    // same clip, move note modules live (see [`live`])
    let near = match zone.kind {
        ZoneKind::Instrument => true,
        ZoneKind::Source => a.clip.is_none() || b.clip.is_none() || a.clip == b.clip,
        ZoneKind::Fx => false,
    };
    let live = near && to.kind == ZoneKind::Source && zone.track == to.track && makes_notes(&b.kind);
    let moves = ![RECORDER, instrument::VOICE_OUT].contains(&a.kind.as_str()) && !instrument::plays(&a.kind);
    (moves && a.id != b.id && ((reaches && doc.forward(a.zone, b.zone)) || live)).then_some(b.zone)
}

/// Which editor the bottom panel opens for a source module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Editor {
    /// Notes on a pitch-by-time grid.
    PianoRoll,
    /// The euclid's lanes: a row of steps per lane, with its settings.
    Euclid,
    /// The turing's knobs over its steps, each with its own pitch.
    Turing,
    /// The chord builder: the key's chords to play and a progression lane.
    Chords,
}

/// The editor for a module kind; unknown kinds open the piano roll.
pub fn editor_of(kind: &str) -> Editor {
    match kind {
        EUCLID => Editor::Euclid,
        TURING => Editor::Turing,
        chords::CHORD_BUILDER => Editor::Chords,
        _ => Editor::PianoRoll,
    }
}

/// Does this module kind generate its notes from parameters?
pub fn is_generator(kind: &str) -> bool {
    kind == EUCLID || kind == TURING || kind == chords::CHORD_BUILDER
}

/// Is this module a generator that is currently generating (not baked)?
pub fn generating(m: &Module) -> bool {
    is_generator(&m.kind) && m.params.get(FIXED).copied().unwrap_or(0.0) < 0.5
}

/// Do this module kind's parameters decide notes (a generator or a note
/// processor)?
pub fn makes_notes(kind: &str) -> bool {
    is_generator(kind) || notefx::is_processor(kind)
}

/// The module whose notes a clip's editor edits: the module feeding the clip,
/// or, when that is a chain of note processors, the module at its head
/// (following each processor's first input).
pub fn editing_source(doc: &Document, clip: ClipId) -> Option<ModuleId> {
    let mut m = *clip_sources(doc, clip).first()?;
    for _ in 0..MAX_CHAIN {
        let kind = &doc.modules.get(&m)?.kind;
        if !notefx::is_processor(kind) {
            return Some(m);
        }
        m = notefx::note_ins(kind).find_map(|p| upstream(doc, m, p.key))?.module;
    }
    None
}

/// Is `kind` a note source with its own clip editor (piano roll,
/// euclid, turing, chord builder)?
pub fn edits_notes(kind: &str) -> bool {
    matches!(kind, PIANO_ROLL | EUCLID | TURING) || kind == chords::CHORD_BUILDER
}

/// Every source a clip's editor can switch to, in tab order, each with
/// whether it is wired to the clip: first the sources that feed the clip
/// (through note processors, every input in turn, so both sides of a merge
/// show), then the other note sources on the clip's source grid, which play
/// nothing for the clip until they are wired in.
pub fn editing_sources(doc: &Document, clip: ClipId) -> Vec<(ModuleId, bool)> {
    fn walk(doc: &Document, m: ModuleId, depth: usize, out: &mut Vec<(ModuleId, bool)>) {
        let Some(kind) = doc.modules.get(&m).map(|m| m.kind.as_str()) else { return };
        if !notefx::is_processor(kind) {
            if !out.iter().any(|(id, _)| *id == m) {
                out.push((m, true));
            }
            return;
        }
        if depth >= MAX_CHAIN {
            return;
        }
        for port in notefx::note_ins(kind) {
            if let Some(up) = upstream(doc, m, port.key) {
                walk(doc, up.module, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    for m in clip_sources(doc, clip) {
        walk(doc, m, 0, &mut out);
    }
    let grid = doc.clips.get(&clip).and_then(|c| doc.tracks.get(&c.track)).and_then(|t| t.source_zone);
    if let Some(g) = grid {
        let mut rest: Vec<&Module> = doc
            .modules_on(g)
            .filter(|m| edits_notes(&m.kind) && doc.in_clip(m.id, clip) && !out.iter().any(|(id, _)| *id == m.id))
            .collect();
        rest.sort_by(|a, b| a.pos.0.total_cmp(&b.pos.0).then(a.pos.1.total_cmp(&b.pos.1)).then(a.id.cmp(&b.id)));
        out.extend(rest.into_iter().map(|m| (m.id, false)));
    }
    out
}

/// Longest chain of note processors followed.
const MAX_CHAIN: usize = 256;

/// The output patched into `port` of `module`.
pub(crate) fn upstream(doc: &Document, module: ModuleId, port: &str) -> Option<PortRef> {
    let to = PortRef::new(module, port);
    doc.cables.values().find(|k| k.to == to).map(|k| k.from.clone())
}

/// `module` and, when it is a note processor, everything that feeds it, the
/// nearest first.
pub fn chain(doc: &Document, module: ModuleId) -> Vec<ModuleId> {
    let mut out = vec![module];
    let mut i = 0;
    while let Some(m) = out.get(i).and_then(|m| doc.modules.get(m)) {
        i += 1;
        for p in notefx::note_ins(&m.kind) {
            if let Some(u) = upstream(doc, m.id, p.key).map(|u| u.module).filter(|u| !out.contains(u)) {
                out.push(u);
            }
        }
    }
    out
}

/// Whether a clip's notes play through processor `m`: it is on in the clip,
/// as far as the clip can say.
pub fn processes(doc: &Document, m: ModuleId, clip: ClipId) -> bool {
    let Some(c) = doc.clips.get(&clip) else { return false };
    let own = doc.modules.get(&m).is_some_and(|m| m.clip == Some(clip));
    !c.thru.contains(&m) && (own || c.sources.contains(&m) || !feeds(doc, c.track).contains(&m))
}

/// Does changing `target` change notes, a bus or a wavetable (so the schedule must be
/// recompiled rather than sent a parameter event)?
pub fn shapes_notes(doc: &Document, target: &ParamTarget) -> bool {
    match target {
        ParamTarget::Module { module, param } => doc.modules.get(module).is_some_and(|m| {
            makes_notes(&m.kind)
                || m.kind == instrument::NOTE_SPLIT
                || (m.kind == fx::MERGE && param == fx::INPUTS)
                // a send's lane and a receive's signal are fixed when compiled
                || (param == bus::BUS && (bus::is_send(&m.kind) || bus::is_receive(&m.kind)))
                // so is the room for an instrument's voices
                || param == instrument::VOICES && instrument::has_voices(&m.kind)
                // and the table an oscillator reads
                || (param == instrument::TABLE && m.kind == instrument::WAVETABLE)
        }),
        ParamTarget::Macro { zone: grid, index } => macros::drives_notes(doc, *grid, *index),
        _ => false,
    }
}

/// Default parameters for a new module of `kind`.
pub fn default_params(kind: &str) -> im::OrdMap<String, f32> {
    let mut v: im::OrdMap<String, f32> = params_of(kind).iter().map(|p| (p.key.to_string(), p.default)).collect();
    if kind == instrument::DRUM_RACK {
        v.extend(rack::default_pads());
    }
    v
}

/// [`default_params`] with `knobs` set. A time or rate set without a word on
/// what it follows is meant as it is, and so is a scale.
pub fn params_with(kind: &str, knobs: &[(&str, f32)]) -> im::OrdMap<String, f32> {
    let mut v = default_params(kind);
    v.extend(knobs.iter().map(|(k, x)| (k.to_string(), *x)));
    let has = |k: &str| knobs.iter().any(|(q, _)| *q == k);
    if (has("time") || has("rate")) && !has(spec::SYNC) && v.contains_key(spec::SYNC) {
        v.insert(spec::SYNC.into(), 0.0);
    }
    if (has("root") || has("scale")) && [notefx::CHORD, instrument::QUANTIZE].contains(&kind) && !has(shared::SHARE) {
        v.insert(shared::SHARE.into(), 1.0);
    }
    v
}

/// The parameter a module's length stands in for (a rate or a time), if it
/// can follow the song.
pub fn timed(kind: &str) -> Option<&'static str> {
    let specs = params_of(kind);
    specs.iter().find(|s| s.key == spec::SYNC)?;
    specs.iter().map(|s| s.key).find(|k| matches!(*k, "rate" | "time"))
}

/// Does `m` run on a length rather than its own rate or time?
pub fn synced(m: &Module) -> bool {
    let follows = |s: &ParamSpec| m.params.get(spec::SYNC).copied().unwrap_or(s.default) >= 0.5;
    timed(&m.kind).is_some() && spec(&m.kind, spec::SYNC).is_some_and(follows)
}

fn sort(v: &mut [Note]) {
    v.sort_by(|a, b| a.start.cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
}

/// The seed a generator uses for a clip: from the project seed and the
/// clip (its id and own seed), and the module, plus the loop count when it
/// reseeds each time round. Another take rolls others (see
/// [`sat_doc::Performance`]).
pub fn seed_for(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64) -> u64 {
    phrase_seed(doc, module, clip, cycle) ^ dice::salt(doc)
}

/// [`seed_for`], the same in every take.
fn phrase_seed(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64) -> u64 {
    roll(dice_for(doc, module, clip), cycle)
}

/// The dice of one time round.
pub(crate) fn roll(dice: u64, cycle: u64) -> u64 {
    turing::mix(dice ^ turing::mix(cycle.wrapping_add(0x5eed)))
}

/// [`phrase_seed`] before the loop count is rolled in.
pub(crate) fn dice_for(doc: &Document, module: ModuleId, clip: ClipId) -> u64 {
    let c = doc.clips.get(&clip).map_or(0, |c| c.seed);
    let ids = (doc.dice_of(clip).0.as_u128() as u64) ^ ((module.0.as_u128() >> 64) as u64).rotate_left(17);
    doc.seed ^ turing::mix(c ^ ids)
}

/// Does `module` play a new phrase each time round a looping clip? A note
/// processor does when anything feeding it does, or when it rolls dice of its
/// own (a random arp, random velocity), and a turing unless it is locked. A
/// cable on the knob that decides counts: it may turn it up.
pub fn reseeds(doc: &Document, module: ModuleId) -> bool {
    reseeds_in(doc, module, 0)
}

fn reseeds_in(doc: &Document, module: ModuleId, depth: usize) -> bool {
    let Some(m) = doc.modules.get(&module) else { return false };
    let moved = |param: &str| doc.mod_routes.values().any(|r| r.module == module && r.param == param);
    if notefx::is_processor(&m.kind) {
        if depth >= MAX_CHAIN {
            return false;
        }
        let r = macros::resolved(doc, m);
        let r = &r.params;
        let dice = match m.kind.as_str() {
            notefx::ARP => r.get("mode").is_some_and(|v| v.round() == 3.0) || moved("mode"),
            notefx::VELOCITY | notefx::GROOVE => r.get("random").is_some_and(|v| *v > 0.0) || moved("random"),
            _ => false,
        };
        return dice
            || notefx::note_ins(&m.kind)
                .filter_map(|p| upstream(doc, module, p.key))
                .any(|u| reseeds_in(doc, u.module, depth + 1));
    }
    if !generating(m) || m.kind != TURING {
        return false;
    }
    let p = turing::Params::in_doc(doc, m);
    p.reseed || p.change > 0.0 || moved("change") || moved("reseed")
}

/// The `n` steps a turing plays the `cycle`th time round.
fn turing_steps(doc: &Document, m: &Module, clip: ClipId, cycle: u64, n: usize) -> Vec<turing::Step> {
    let p = turing::Params::in_doc(doc, m);
    if p.reseed {
        return p.sequence(n, seed_for(doc, m.id, clip, cycle));
    }
    let seed = phrase_seed(doc, m.id, clip, 0);
    let (dice, rounds) = turing::drift(seed ^ dice::salt(doc), cycle);
    p.drifted(n, seed, dice, rounds)
}

/// The notes a module produces for a clip before hand edits: its generator's
/// output when it is generating, otherwise the stored pattern.
pub fn base_notes(doc: &Document, module: ModuleId, clip: ClipId) -> Vec<Note> {
    base_notes_at(doc, module, clip, 0)
}

/// [`base_notes`] for the `cycle`th time round a looping clip (only a
/// generator that [`reseeds`] differs from cycle to cycle).
pub fn base_notes_at(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64) -> Vec<Note> {
    base_in(doc, module, None, clip, cycle, 0, None)
}

/// A module's notes, worked out already.
type Given<'a> = Option<(ModuleId, &'a [Note])>;

/// The notes that come out of `side` of processor `module`'s inputs (see
/// [`notefx::sides`]): those of its gate cable (else of what else is there),
/// with the pitches and velocities the cables beside it bring.
fn side_notes(
    doc: &Document,
    module: ModuleId,
    side: &str,
    clip: ClipId,
    cycle: u64,
    depth: usize,
    given: Given,
) -> Vec<Note> {
    let up = |sig: &str| upstream(doc, module, &format!("{sig}{side}"));
    let (gate, pitch, vel) = (up("gate"), up("pitch"), up("vel"));
    let Some(base) = gate.as_ref().or(pitch.as_ref()).or(vel.as_ref()) else { return Vec::new() };
    let of = |p: &PortRef| effective_in(doc, p.module, wires::ring_of(&p.port), clip, cycle, depth + 1, given);
    let mut notes = of(base);
    match &pitch {
        None => notes.iter_mut().for_each(|n| n.pitch = 60),
        Some(p) if p.module != base.module => {
            wires::tie(&mut notes, &of(p), |n, o| n.pitch = o.map_or(60, |o| o.pitch));
        }
        _ => {}
    }
    if let Some(v) = vel.as_ref().filter(|v| v.module != base.module) {
        wires::tie(&mut notes, &of(v), |n, o| n.velocity = o.map_or(0.0, |o| o.velocity));
    }
    notes
}

/// Does `module` send out a gate: is it a source, or a processor with one
/// coming in?
pub fn gated(doc: &Document, module: ModuleId) -> bool {
    fn at(doc: &Document, m: ModuleId, depth: usize) -> bool {
        let Some(kind) = doc.modules.get(&m).map(|m| m.kind.as_str()) else { return false };
        let up = |s: &&str| upstream(doc, m, &format!("gate{s}"));
        !notefx::is_processor(kind)
            || depth < MAX_CHAIN && notefx::sides(kind).iter().filter_map(up).any(|u| at(doc, u.module, depth + 1))
    }
    at(doc, module, 0)
}

/// The rows of notes processor `module` works on, one for each of its sides;
/// one of several that no gate comes into has none.
pub(crate) fn sides_in(
    doc: &Document,
    module: ModuleId,
    clip: ClipId,
    cycle: u64,
    depth: usize,
    given: Given,
) -> Vec<Vec<Note>> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let sides = notefx::sides(&m.kind);
    let on =
        |s: &str| sides.len() == 1 || upstream(doc, module, &format!("gate{s}")).is_some_and(|u| gated(doc, u.module));
    let notes = |s: &&str| if on(s) { side_notes(doc, module, s, clip, cycle, depth, given) } else { Vec::new() };
    sides.iter().map(notes).collect()
}

fn base_in(
    doc: &Document,
    module: ModuleId,
    ring: Option<usize>,
    clip: ClipId,
    cycle: u64,
    depth: usize,
    given: Given,
) -> Vec<Note> {
    if let Some((_, notes)) = given.filter(|(m, _)| *m == module) {
        return notes.to_vec();
    }
    let (Some(m), Some(c)) = (doc.modules.get(&module), doc.clips.get(&clip)) else { return Vec::new() };
    if notefx::is_processor(&m.kind) {
        if depth >= MAX_CHAIN {
            return Vec::new();
        }
        let inputs = sides_in(doc, module, clip, cycle, depth, given);
        if c.thru.contains(&module) {
            return inputs.into_iter().flatten().collect();
        }
        let seed = seed_for(doc, module, clip, cycle);
        return notefx::process(&macros::resolved(doc, m), &inputs, c.length, seed);
    }
    if generating(m) {
        return match m.kind.as_str() {
            EUCLID => {
                let steps: Vec<sat_doc::Step> =
                    doc.pattern(module, clip).map(|p| p.steps.iter().copied().collect()).unwrap_or_default();
                let m = macros::resolved(doc, m);
                match ring {
                    Some(i) if i >= euclid::lane_count(&m) => Vec::new(),
                    Some(i) => euclid::Params::lane(&m, i).generate_lane(i as u16, &steps, c.length),
                    None => euclid::generate(&m, &steps, c.length),
                }
            }
            TURING => {
                let p = turing::Params::in_doc(doc, m);
                p.notes(c.length, |n| turing_steps(doc, m, clip, cycle, n))
            }
            chords::CHORD_BUILDER => {
                chords::generate(&chords::Params::in_doc(doc, m), &chords::progression(doc, module, clip), c.length)
            }
            _ => Vec::new(),
        };
    }
    let mut v: Vec<Note> = doc.pattern(module, clip).map(|p| p.notes.iter().copied().collect()).unwrap_or_default();
    if let Some(i) = ring {
        v.retain(|n| euclid::ring_at(m, n.pitch) == i);
    }
    v
}

/// What a generator's step editor shows for a clip: one pitch per step
/// (where a click adds a note), and the length and velocity of such a note.
#[derive(Debug, Clone, PartialEq)]
pub struct GenSteps {
    /// Step length.
    pub rate: Ticks,
    /// The pitch of each step across the clip.
    pub pitches: Vec<u8>,
    /// Length of a note added by hand.
    pub note_len: Ticks,
    /// Velocity of a note added by hand.
    pub velocity: f32,
}

/// The steps of a generator module for a clip (its first time round).
pub fn gen_steps(doc: &Document, module: ModuleId, clip: ClipId) -> Option<GenSteps> {
    gen_steps_at(doc, module, clip, 0)
}

/// [`gen_steps`] for the `cycle`th time round a looping clip.
pub fn gen_steps_at(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64) -> Option<GenSteps> {
    let (m, c) = (doc.modules.get(&module)?, doc.clips.get(&clip)?);
    let resolved = macros::resolved(doc, m);
    let count = |rate: Ticks| ((c.length.0 + rate.0 - 1) / rate.0.max(1)).max(1) as usize;
    match m.kind.as_str() {
        EUCLID => {
            let p = euclid::Params::of(&resolved);
            Some(GenSteps {
                rate: p.rate,
                pitches: vec![p.note; count(p.rate)],
                note_len: p.note_len(),
                velocity: p.vel,
            })
        }
        TURING => {
            let p = turing::Params::in_doc(doc, m);
            let seq = turing_steps(doc, m, clip, cycle, count(p.rate));
            Some(GenSteps {
                rate: p.rate,
                pitches: seq.iter().map(|s| s.pitch).collect(),
                note_len: p.note_len(),
                velocity: p.vel,
            })
        }
        _ => None,
    }
}

/// The notes a clip plays from `module`: [`base_notes`] minus hand-removed
/// notes plus hand-added ones, sorted by start then pitch, one note per slot.
pub fn effective_notes(doc: &Document, module: ModuleId, clip: ClipId) -> Vec<Note> {
    effective_notes_at(doc, module, clip, 0)
}

/// [`effective_notes`] for the `cycle`th time round a looping clip.
pub fn effective_notes_at(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64) -> Vec<Note> {
    effective_in(doc, module, None, clip, cycle, 0, None)
}

/// [`effective_notes_at`] that come out of ring `ring` of an euclid (all of
/// them with none).
pub fn ring_notes_at(doc: &Document, module: ModuleId, ring: Option<usize>, clip: ClipId, cycle: u64) -> Vec<Note> {
    effective_in(doc, module, ring, clip, cycle, 0, None)
}

/// [`effective_notes_at`], with the notes of a module in its chain given.
pub(crate) fn effective_after(
    doc: &Document,
    module: ModuleId,
    clip: ClipId,
    cycle: u64,
    given: (ModuleId, &[Note]),
) -> Vec<Note> {
    effective_in(doc, module, None, clip, cycle, 0, Some(given))
}

fn effective_in(
    doc: &Document,
    module: ModuleId,
    ring: Option<usize>,
    clip: ClipId,
    cycle: u64,
    depth: usize,
    given: Given,
) -> Vec<Note> {
    let mut v = base_in(doc, module, ring, clip, cycle, depth, given);
    if let Some(p) = doc.pattern(module, clip) {
        let o = &p.overrides;
        // a hand-added note replaces a generated one in the same slot
        v.retain(|n| {
            !o.removed.contains(&(n.start, n.pitch))
                && !o.added.iter().any(|a| a.start == n.start && a.pitch == n.pitch)
        });
        let of =
            |n: &&Note| ring.is_none_or(|i| doc.modules.get(&module).is_some_and(|m| euclid::ring_at(m, n.pitch) == i));
        v.extend(o.added.iter().filter(of).copied());
    }
    sort(&mut v);
    v
}

/// The least of a note already sounding where a window into its clip opens
/// that is still played: less is a note that ran on a touch.
const CHASE_MIN: i64 = sat_doc::sat_time::PPQ / 16;

/// How a clip's note sounds in a window into the clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    /// The note, from the window's start.
    pub note: Note,
    /// It began before the window, and only the rest of it plays.
    pub begun: bool,
    /// It would have gone on past the window's end.
    pub cut: bool,
}

/// How note `n` of a clip `len` long sounds the `cycle`th time round, in
/// the window `length` long that opens `offset` into the clip (looped as
/// often as it takes): a note stops where the clip comes round and where the
/// window ends, and one the window opens in the middle of plays from there,
/// so that a clip cut in two sounds as it did.
pub fn in_window(n: &Note, len: Ticks, cycle: i64, offset: Ticks, length: Ticks) -> Option<Heard> {
    if n.start >= len {
        return None;
    }
    let at = cycle * len.0 + n.start.0 - offset.0;
    let end = (at + n.len.0).min((cycle + 1) * len.0 - offset.0);
    if at >= length.0 || (at < 0 && end < CHASE_MIN) {
        return None;
    }
    let start = at.max(0);
    let note = Note {
        start: Ticks(start),
        len: Ticks((end.min(length.0) - start).max(1)),
        expr: if at < 0 { n.expr.from(Ticks(-at)) } else { n.expr },
        ..*n
    };
    Some(Heard { note, begun: at < 0, cut: end > length.0 })
}

/// The clip's hand edits over a generator: (added, removed).
pub fn edit_counts(doc: &Document, module: ModuleId, clip: ClipId) -> (usize, usize) {
    doc.pattern(module, clip).map(|p| (p.overrides.added.len(), p.overrides.removed.len())).unwrap_or((0, 0))
}

/// Ops that turn the step at (`note.start`, `note.pitch`) on or off.
///
/// For a generating module the edit goes into the override layer: a
/// generated note is removed (or restored), anything else is added (or
/// taken back). For other modules the stored pattern is edited directly.
pub fn toggle_step(doc: &Document, module: ModuleId, clip: ClipId, note: Note) -> Vec<Op> {
    toggle_step_at(doc, module, clip, 0, note)
}

/// [`toggle_step`] on what a generator plays the `cycle`th time round. The
/// edit holds every time round.
pub fn toggle_step_at(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64, note: Note) -> Vec<Op> {
    let Some(m) = doc.modules.get(&module) else { return Vec::new() };
    let pat = doc.pattern(module, clip);
    let slot = |n: &Note| n.start == note.start && n.pitch == note.pitch;
    if generating(m) {
        let mut ops = Vec::new();
        if pat.is_none() {
            ops.push(Op::WritePattern { module, clip, notes: Vector::new() });
        }
        let mut o = pat.map(|p| p.overrides.clone()).unwrap_or_default();
        if let Some(i) = o.added.iter().position(slot) {
            o.added.remove(i);
        } else if base_notes_at(doc, module, clip, cycle).iter().any(slot) {
            if o.removed.remove(&(note.start, note.pitch)).is_none() {
                o.removed.insert((note.start, note.pitch));
            }
        } else {
            o.added.push_back(note);
        }
        ops.push(Op::SetOverrides { module, clip, overrides: o });
        return ops;
    }
    let mut notes: Vec<Note> = pat.map(|p| p.notes.iter().copied().collect()).unwrap_or_default();
    match notes.iter().position(slot) {
        Some(i) => {
            notes.remove(i);
        }
        None => notes.push(note),
    }
    sort(&mut notes);
    vec![Op::WritePattern { module, clip, notes: Vector::from(notes) }]
}

/// Ops that clear a clip's hand edits.
pub fn clear_edits(doc: &Document, module: ModuleId, clip: ClipId) -> Vec<Op> {
    match doc.pattern(module, clip) {
        Some(p) if !p.overrides.is_empty() => vec![Op::SetOverrides { module, clip, overrides: Overrides::default() }],
        _ => Vec::new(),
    }
}

/// Ops that bake a generator and its hand edits into a fixed pattern.
pub fn bake(doc: &Document, module: ModuleId, clip: ClipId) -> Vec<Op> {
    bake_at(doc, module, clip, 0)
}

/// [`bake`], keeping what it plays the `cycle`th time round.
pub fn bake_at(doc: &Document, module: ModuleId, clip: ClipId, cycle: u64) -> Vec<Op> {
    let notes = Vector::from(effective_notes_at(doc, module, clip, cycle));
    vec![
        Op::WritePattern { module, clip, notes },
        Op::SetOverrides { module, clip, overrides: Overrides::default() },
        Op::SetValue { target: ParamTarget::Module { module, param: FIXED.into() }, value: 1.0 },
    ]
}

/// Ops that switch a baked generator back to generating.
pub fn unbake(module: ModuleId) -> Vec<Op> {
    vec![Op::SetValue { target: ParamTarget::Module { module, param: FIXED.into() }, value: 0.0 }]
}

/// The note at a step for editors that write one note per step.
pub fn step_note(start: Ticks, len: Ticks, pitch: u8, velocity: f32) -> Note {
    Note { start, len: Ticks(len.0.max(1)), pitch, velocity, chance: 1.0, expr: sat_doc::Expr::NONE }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn patching_checks_kinds_loops_and_replaces() {
        use instrument as ins;
        let mut doc = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut doc, op).unwrap();
        let grid = doc.tracks[&t].instrument_zone.unwrap();
        let (ops, ids) = ins::default_patch_ops(grid, &[]);
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        let [vco, filter, vca, _out, adsr] = ids[..] else { panic!() };
        let pr = |m, k: &str| PortRef::new(m, k);
        // audio goes into a control input and control into an audio one
        assert!(patch(&doc, &pr(vco, "out"), &pr(filter, "cutoff"), None).is_some());
        assert!(patch(&doc, &pr(adsr, "env"), &pr(vca, "in"), None).is_some());
        assert_eq!(route_zone(&doc, &pr(vco, "out"), filter), Some(grid));
        // but an input is no output
        assert!(patch(&doc, &pr(vco, "pitch"), &pr(filter, "in"), None).is_none());
        // a voice patch takes cables back (they feed back a sample late),
        // into the module itself too
        assert!(patch(&doc, &pr(filter, "out"), &pr(filter, "in"), None).is_some());
        assert!(patch(&doc, &pr(vca, "out"), &pr(filter, "in"), None).is_some());
        // an fx chain does not
        let fx_zone = doc.tracks[&t].fx_zones[0];
        let (a, op) = add_module(&doc, fx_zone, fx::DRIVE, (0.0, 0.0));
        apply(&mut doc, op).unwrap();
        let (b, op) = add_module(&doc, fx_zone, fx::DRIVE, (200.0, 0.0));
        apply(&mut doc, op).unwrap();
        for op in patch(&doc, &pr(a, "out"), &pr(b, "in"), None).unwrap() {
            apply(&mut doc, op).unwrap();
        }
        assert!(patch(&doc, &pr(b, "out"), &pr(a, "in"), None).is_none());
        assert!(patch(&doc, &pr(a, "out"), &pr(a, "in"), None).is_none());
        // the same cable again changes nothing
        assert_eq!(patch(&doc, &pr(vco, "out"), &pr(filter, "in"), None), Some(Vec::new()));
        // the envelope into the vco's fm replaces nothing; into the vca cv it replaces
        let ops = patch(&doc, &pr(adsr, "env"), &pr(vco, "fm"), None).unwrap();
        assert_eq!(ops.len(), 1);
        let ops = patch(&doc, &pr(vco, "out"), &pr(vca, "cv"), None).unwrap();
        assert!(matches!(ops[..], [Op::Disconnect { .. }, Op::Connect { .. }]));
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        let into_cv: Vec<_> = doc.cables.values().filter(|k| k.to == pr(vca, "cv")).map(|k| k.from.clone()).collect();
        assert_eq!(into_cv, vec![pr(vco, "out")]);
    }

    /// A document with one track, a source module of `kind` and a one-bar clip
    /// wired to it.
    pub(crate) fn setup(kind: &str) -> (History, ModuleId, ClipId) {
        let mut h = History::new(Document::new(1), 50);
        let (track, op) = Op::add_track("t", None, 0);
        let Op::AddTrack { grids, .. } = &op else { unreachable!() };
        let (src, grids_ins) = (grids.source.unwrap(), grids.instrument.unwrap());
        let module = ModuleId::new();
        let clip = ClipId::new();
        h.apply(
            "setup",
            [
                op,
                Op::AddModule {
                    id: module,
                    grid: src,
                    kind: kind.into(),
                    name: kind.into(),
                    params: default_params(kind),
                    pos: (0.0, 0.0),
                },
                add_module(&Document::new(1), grids_ins, instrument::SAMPLER, (0.0, 0.0)).1,
                Op::AddClip {
                    id: clip,
                    track,
                    name: "c".into(),
                    color: Color(0),
                    length: Ticks::quarters(4),
                    looped: true,
                    seed: 0,
                },
                Op::SetClipSource { clip, module, on: true },
            ],
        )
        .unwrap();
        (h, module, clip)
    }

    fn starts(v: &[Note]) -> Vec<i64> {
        v.iter().map(|n| n.start.0 / 240).collect()
    }

    #[test]
    fn euclid_generates_and_hand_edits_sit_on_top() {
        let (mut h, m, c) = setup(EUCLID);
        assert_eq!(starts(&effective_notes(h.doc(), m, c)), vec![0, 4, 8, 12]);
        // remove a generated hit, add an off-grid one
        let pitch = euclid::Params::of(&h.doc().modules[&m]).note;
        let at = |s: i64| step_note(Ticks::sixteenths(s), Ticks(120), pitch, 0.7);
        h.apply("off", toggle_step(h.doc(), m, c, at(4))).unwrap();
        h.apply("on", toggle_step(h.doc(), m, c, at(6))).unwrap();
        assert_eq!(starts(&effective_notes(h.doc(), m, c)), vec![0, 6, 8, 12]);
        assert_eq!(edit_counts(h.doc(), m, c), (1, 1));
        // the edits survive a parameter change
        h.apply("hits", [Op::SetValue { target: ParamTarget::Module { module: m, param: "hits".into() }, value: 8.0 }])
            .unwrap();
        assert_eq!(starts(&effective_notes(h.doc(), m, c)), vec![0, 2, 6, 8, 10, 12, 14]);
        // toggling again takes both edits back
        h.apply("undo off", toggle_step(h.doc(), m, c, at(4))).unwrap();
        h.apply("undo on", toggle_step(h.doc(), m, c, at(6))).unwrap();
        assert_eq!(edit_counts(h.doc(), m, c), (0, 0));
    }

    #[test]
    fn bake_fixes_the_result_and_unbake_regenerates() {
        let (mut h, m, c) = setup(EUCLID);
        let pitch = euclid::Params::of(&h.doc().modules[&m]).note;
        h.apply("on", toggle_step(h.doc(), m, c, step_note(Ticks::sixteenths(2), Ticks(120), pitch, 0.7))).unwrap();
        let before = effective_notes(h.doc(), m, c);
        h.apply("bake", bake(h.doc(), m, c)).unwrap();
        assert!(!generating(&h.doc().modules[&m]));
        assert_eq!(edit_counts(h.doc(), m, c), (0, 0));
        assert_eq!(effective_notes(h.doc(), m, c), before);
        // a baked generator ignores its knobs
        h.apply("hits", [Op::SetValue { target: ParamTarget::Module { module: m, param: "hits".into() }, value: 1.0 }])
            .unwrap();
        assert_eq!(effective_notes(h.doc(), m, c), before);
        h.apply("gen", unbake(m)).unwrap();
        assert_eq!(starts(&effective_notes(h.doc(), m, c)), vec![0]);
        assert!(clear_edits(h.doc(), m, c).is_empty());
    }

    #[test]
    fn modules_are_numbered_and_wiring_replaces_the_feed() {
        let (mut h, m, c) = setup(PIANO_ROLL);
        let grid = h.doc().modules[&m].zone;
        let (e, op) = add_module(h.doc(), grid, EUCLID, (200.0, 0.0));
        h.apply("add", [op]).unwrap();
        let (e2, op) = add_module(h.doc(), grid, EUCLID, (400.0, 0.0));
        h.apply("add", [op]).unwrap();
        assert_eq!(h.doc().modules[&e].name, "euclid");
        assert_eq!(h.doc().modules[&e2].name, "euclid 2");
        assert_eq!(ports_shown(&h.doc().modules[&m]), &SOURCE_PORTS);
        assert_eq!(ports_shown(&h.doc().modules[&e])[2..], [out("pitch"), out("gate"), out("1")]);
        h.apply("wire", wire(h.doc(), e, c)).unwrap();
        // the euclid alone plays the clip
        assert_eq!(clip_sources(h.doc(), c), vec![e]);
        assert_eq!(starts(&effective_notes(h.doc(), e, c)), vec![0, 4, 8, 12]);
        assert!(!h.doc().clips[&c].sources.contains(&m));
    }

    #[test]
    fn every_source_of_a_clip_is_editable() {
        let (mut h, roll, c) = setup(PIANO_ROLL);
        let grid = h.doc().modules[&roll].zone;
        let (eu, op) = add_module(h.doc(), grid, EUCLID, (200.0, 0.0));
        h.apply("add", [op]).unwrap();
        let (tu, op) = add_module(h.doc(), grid, TURING, (400.0, 0.0));
        h.apply("add", [op]).unwrap();
        // the roll feeds the clip; the others follow in grid order, unwired
        h.apply("wire", wire(h.doc(), roll, c)).unwrap();
        assert_eq!(editing_sources(h.doc(), c), vec![(roll, true), (eu, false), (tu, false)]);
        // roll and euclid merged into the clip: both wired, a first, then the rest
        let (mg, op) = add_module(h.doc(), grid, notefx::MERGE_NOTES, (0.0, 200.0));
        h.apply("add", [op]).unwrap();
        h.apply("a", wires::chain_ops(h.doc(), eu, mg, " 1").unwrap()).unwrap();
        h.apply("b", wires::chain_ops(h.doc(), roll, mg, " 2").unwrap()).unwrap();
        h.apply("wire", wire(h.doc(), mg, c)).unwrap();
        assert_eq!(editing_source(h.doc(), c), Some(eu));
        assert_eq!(editing_sources(h.doc(), c), vec![(eu, true), (roll, true), (tu, false)]);
    }

    #[test]
    fn note_processors_chain_between_a_source_and_its_clip() {
        let (mut h, roll, c) = setup(PIANO_ROLL);
        let grid = h.doc().modules[&roll].zone;
        let note = step_note(Ticks::ZERO, Ticks::quarters(1), 60, 0.8);
        h.apply("note", toggle_step(h.doc(), roll, c, note)).unwrap();
        let (tr, op) = add_module(h.doc(), grid, notefx::TRANSPOSE, (0.0, 200.0));
        h.apply("add", [op]).unwrap();
        let (ch, op) = add_module(h.doc(), grid, notefx::CHORD, (0.0, 400.0));
        h.apply("add", [op]).unwrap();
        h.apply(
            "semis",
            [Op::SetValue { target: ParamTarget::Module { module: tr, param: "semis".into() }, value: 2.0 }],
        )
        .unwrap();
        let pr = |m, k: &str| PortRef::new(m, k);
        // roll -> transpose -> chord -> clip
        let ops = wires::chain_ops(h.doc(), roll, tr, "").unwrap();
        h.apply("p1", ops).unwrap();
        let ops = wires::chain_ops(h.doc(), tr, ch, "").unwrap();
        h.apply("p2", ops).unwrap();
        h.apply("wire", wire(h.doc(), ch, c)).unwrap();
        // a cable back into the head would loop
        assert!(patch(h.doc(), &pr(ch, "pitch"), &pr(tr, "pitch"), None).is_none());
        let out: Vec<u8> = effective_notes(h.doc(), ch, c).iter().map(|n| n.pitch).collect();
        assert_eq!(out, vec![62, 66, 69], "d major from a c two semitones up");
        // the clip's editor edits the head of the chain
        assert_eq!(editing_source(h.doc(), c), Some(roll));
        assert!(shapes_notes(h.doc(), &ParamTarget::Module { module: tr, param: "semis".into() }));
        assert!(!reseeds(h.doc(), ch));
        // an unpatched processor plays nothing
        let cables: Vec<Op> =
            h.doc().cables.values().filter(|k| k.from.module == roll).map(|k| Op::Disconnect { id: k.id }).collect();
        h.apply("unplug", cables).unwrap();
        assert!(effective_notes(h.doc(), ch, c).is_empty());
        assert_eq!(editing_source(h.doc(), c), None);
    }

    #[test]
    fn plain_patterns_toggle_in_place() {
        let (mut h, m, c) = setup(PIANO_ROLL);
        let kick = |s: i64| step_note(Ticks::sixteenths(s), Ticks(240), 36, 1.0);
        h.apply("a", toggle_step(h.doc(), m, c, kick(4))).unwrap();
        h.apply("b", toggle_step(h.doc(), m, c, kick(0))).unwrap();
        assert_eq!(starts(&effective_notes(h.doc(), m, c)), vec![0, 4]);
        h.apply("c", toggle_step(h.doc(), m, c, kick(4))).unwrap();
        assert_eq!(starts(&effective_notes(h.doc(), m, c)), vec![0]);
        assert_eq!(edit_counts(h.doc(), m, c), (0, 0));
        assert!(!shapes_notes(h.doc(), &ParamTarget::Module { module: m, param: "x".into() }));
        assert_eq!(editor_of("anything"), Editor::PianoRoll);
        assert_eq!(shared::Uses::of_value(default_params(PIANO_ROLL)["key"]), shared::Uses::Off);
    }

    #[test]
    fn euclid_lanes_toggle_add_and_remove() {
        let (mut h, m, c) = setup(EUCLID);
        h.apply("lane", euclid::add_lane(h.doc(), m, 42, 0).unwrap()).unwrap();
        h.apply("lane", euclid::add_lane(h.doc(), m, 38, 2).unwrap()).unwrap();
        assert_eq!(euclid::lane_count(&h.doc().modules[&m]), 3);
        // lane 1 is a blank row: click two steps in; lane 0 drops a hit
        h.apply("on", euclid::toggle(h.doc(), m, c, 1, 2)).unwrap();
        h.apply("on", euclid::toggle(h.doc(), m, c, 1, 3)).unwrap();
        h.apply("off", euclid::toggle(h.doc(), m, c, 0, 4)).unwrap();
        let hats: Vec<i64> =
            effective_notes(h.doc(), m, c).iter().filter(|n| n.pitch == 42).map(|n| n.start.0 / 240).collect();
        assert_eq!(hats, vec![2, 3]);
        assert_eq!(euclid::edit_count(h.doc(), m, c), 3);
        // toggling back lets the step go to the generator: no edit left
        h.apply("on", euclid::toggle(h.doc(), m, c, 0, 4)).unwrap();
        assert_eq!(euclid::edit_count(h.doc(), m, c), 2);
        // removing lane 1 takes its edits; lane 2 moves up
        h.apply("rm", euclid::remove_lane(h.doc(), m, 1)).unwrap();
        let em = &h.doc().modules[&m];
        assert_eq!(euclid::lane_count(em), 2);
        assert_eq!(euclid::Params::lane(em, 1).note, 38);
        assert_eq!(euclid::edit_count(h.doc(), m, c), 0);
        assert!(euclid::remove_lane(h.doc(), m, 0).len() > 1);
        h.apply("rm", euclid::remove_lane(h.doc(), m, 0)).unwrap();
        assert!(euclid::remove_lane(h.doc(), m, 0).is_empty(), "the last lane stays");
        // lane knobs reshape the notes
        assert!(shapes_notes(h.doc(), &ParamTarget::Module { module: m, param: "l1.hits".into() }));
    }

    #[test]
    fn a_split_cables_into_a_sampler_and_what_feeds_it_plays() {
        use instrument as ins;
        let mut doc = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut doc, op).unwrap();
        let (src, zone) = (doc.tracks[&t].source_zone.unwrap(), doc.tracks[&t].instrument_zone.unwrap());
        let add = |doc: &mut Document, zone, kind| {
            let (id, op) = add_module(doc, zone, kind, (0.0, 0.0));
            apply(doc, op).unwrap();
            id
        };
        let euclid = add(&mut doc, src, EUCLID);
        let split = add(&mut doc, zone, ins::NOTE_SPLIT);
        let sampler = add(&mut doc, zone, ins::SAMPLER);
        let clip = ClipId::new();
        let (color, length) = (doc.tracks[&t].color, Ticks(3840));
        apply(&mut doc, Op::AddClip { id: clip, track: t, name: "c".into(), color, length, looped: true, seed: 1 })
            .unwrap();
        let links = [
            ((split, "1"), (sampler, "gate")),
            ((euclid, "gate"), (split, "gate")),
            ((euclid, "pitch"), (split, "pitch")),
        ];
        for ((a, out), (b, to)) in links {
            let ops = patch_in(&doc, &PortRef::new(a, out), &PortRef::new(b, to), None, Some(clip)).unwrap();
            for op in ops {
                apply(&mut doc, op).unwrap();
            }
        }
        assert_eq!(clip_sources(&doc, clip), vec![euclid], "on in the clip, as nothing else feeds it");
        let route = wires::route(&doc, &doc.modules[&sampler]).unwrap();
        assert_eq!(
            route,
            wires::Route { from: vec![(PortRef::new(euclid, "gate"), ins::pitch_mask(36, 36))], pitched: false }
        );
    }

    #[test]
    fn new_delays_follow_the_song() {
        for k in [fx::DELAY, fx::FILTER_DELAY] {
            assert_eq!(default_params(k)[spec::SYNC], 1.0);
            assert_eq!(params_with(k, &[("time", 0.2)])[spec::SYNC], 0.0);
            assert_eq!(params_with(k, &[("mix", 0.2)])[spec::SYNC], 1.0);
            assert_eq!(timed(k), Some("time"));
        }
        assert_eq!(timed(instrument::LFO), Some("rate"));
        assert_eq!(timed(fx::CRUSH), None);
        assert_eq!(default_params(instrument::LFO)[spec::SYNC], 0.0);
    }

    #[test]
    fn a_quantizer_follows_the_song_scale_or_has_its_own() {
        let mut h = History::new(Document::new(1), 100);
        let (t, op) = Op::add_track("t", None, 0);
        h.apply("t", [op, Op::SetKey { key: sat_doc::Key { root: 9, scale: 2 } }]).unwrap();
        let zone = h.doc().tracks[&t].instrument_zone.unwrap();
        let (q, op) = add_module(h.doc(), zone, instrument::QUANTIZE, (0.0, 0.0));
        h.apply("q", [op]).unwrap();
        let root = |h: &History| macros::resolved(h.doc(), &h.doc().modules[&q]).params["root"];
        assert_eq!(root(&h), 9.0);
        // its own, from the song's
        let set = |k: &str, value| Op::SetValue { target: ParamTarget::Module { module: q, param: k.into() }, value };
        let ops = shared::route(h.doc(), vec![set("root", 4.0)]);
        h.apply("own", ops).unwrap();
        assert_eq!(root(&h), 4.0);
        assert_eq!(h.doc().key.root, 9);
    }
}
