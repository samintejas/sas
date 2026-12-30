//! Every change to a project is an [`Op`]. [`apply`] is the reducer.

use im::{OrdMap, OrdSet, Vector};
use sat_time::{MeterChange, Ticks};
use serde::{Deserialize, Serialize};

use crate::doc::Document;
use crate::id::*;
use crate::model::*;
use crate::own::{self, ClipNotes};

/// Why an op was refused. A refused op leaves the document untouched.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum OpError {
    /// The id is already in use.
    #[error("id already exists: {0}")]
    Exists(String),
    /// The id does not name anything.
    #[error("not found: {0}")]
    NotFound(String),
    /// The op does not apply to this kind of entity.
    #[error("not allowed: {0}")]
    NotAllowed(&'static str),
    /// A value is out of range or not finite.
    #[error("bad value: {0}")]
    BadValue(&'static str),
    /// Moving a group into itself.
    #[error("a group cannot contain itself")]
    Cycle,
    /// A dock inlet already has a path wired to it.
    #[error("clip inlet already wired")]
    InletTaken,
    /// The tempo or meter lane would be invalid.
    #[error(transparent)]
    Time(#[from] sat_time::TimeError),
}

/// What a track flag op sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackFlag {
    /// Mute.
    Mute,
    /// Solo.
    Solo,
    /// Record arm.
    Arm,
}

/// Zone ids for a new track. Tracks need all three; groups and returns only `fx`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NewZones {
    /// Source grid (tracks only).
    pub source: Option<ZoneId>,
    /// Instrument grid (tracks only).
    pub instrument: Option<ZoneId>,
    /// The first fx grid.
    pub fx: ZoneId,
}

/// A clip's editable properties; `None` leaves a field as it is.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ClipProps {
    /// New name.
    pub name: Option<String>,
    /// New colour.
    pub color: Option<Color>,
    /// New length.
    pub length: Option<Ticks>,
    /// Loop on or off.
    pub looped: Option<bool>,
    /// New seed.
    pub seed: Option<u64>,
}

/// One change to a project.
///
/// Ops carry every id they create, so a list of ops replays to exactly the
/// same document. Agents, scripts and the UI all edit through these.
#[allow(missing_docs)] // fields are named after what they hold
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    // --- tracks ---
    /// Adds a track, group, return or VCA under `parent` at `index` (clamped).
    AddTrack {
        id: TrackId,
        kind: TrackKind,
        name: String,
        color: Color,
        parent: Option<TrackId>,
        index: usize,
        grids: NewZones,
    },
    /// Removes a track node, everything under it, and everything that refers to it.
    RemoveTrack { id: TrackId },
    /// Moves a node to `parent` at `index` (clamped).
    MoveTrack { id: TrackId, parent: Option<TrackId>, index: usize },
    /// Renames a node.
    RenameTrack { id: TrackId, name: String },
    /// Recolours a node.
    SetTrackColor { id: TrackId, color: Color },
    /// Sets mute, solo or arm.
    SetTrackFlag { id: TrackId, flag: TrackFlag, on: bool },
    /// Sets input monitoring.
    SetMonitor { id: TrackId, monitor: Monitor },
    /// Freezes a track to a render in the audio pool, or unfreezes it.
    SetFrozen { id: TrackId, frozen: Option<Frozen> },
    /// Assigns a track, group or return to a VCA, or to none.
    SetVca { id: TrackId, vca: Option<TrackId> },
    /// Adds a send to a return.
    AddSend { track: TrackId, target: TrackId, level_db: f32, pre_fader: bool },
    /// Takes a send before (or after) the fader.
    SetSendPre { track: TrackId, target: TrackId, pre_fader: bool },
    /// Removes a send, with its automation.
    RemoveSend { track: TrackId, target: TrackId },

    // --- grids and modules ---
    /// Adds an fx grid to a node at `index` in its fx chain (clamped).
    AddFxZone { id: ZoneId, track: TrackId, index: usize },
    /// Removes an fx grid and its modules and cables.
    RemoveFxZone { id: ZoneId },
    /// Adds a module to a grid.
    AddModule { id: ModuleId, grid: ZoneId, kind: String, name: String, params: OrdMap<String, f32>, pos: (f32, f32) },
    /// Removes a module, its cables and its patterns.
    RemoveModule { id: ModuleId },
    /// Moves a module on the canvas.
    MoveModule { id: ModuleId, pos: (f32, f32) },
    /// Sets where a zone's positions count from (see [`Zone::at`]).
    PlaceZone { id: ZoneId, at: Option<(f32, f32)> },
    /// Wires an output port to a port or a dock inlet on the same grid.
    Connect { id: CableId, from: PortRef, to: Endpoint },
    /// Removes a cable.
    Disconnect { id: CableId },
    /// Adds a sound file to the audio pool.
    AddAudio { file: AudioFile },
    /// Removes a sound file from the pool; modules playing it go silent.
    RemoveAudio { id: AudioId },
    /// Sets (or clears) the sound a module plays.
    SetModuleAudio { module: ModuleId, audio: Option<AudioId> },
    /// Set a module's slice starts, in frames of its sound.
    SetModuleSlices { module: ModuleId, slices: Vector<u64> },
    /// Renames a module.
    RenameModule { id: ModuleId, name: String },
    /// Sets the plugin a plugin module hosts (see `Module::plugin`).
    SetModulePlugin { module: ModuleId, plugin: Option<String> },
    /// Names the state a plugin module's plugin is in.
    SetPluginState { module: ModuleId, state: Option<String> },
    /// Sets which plugin parameters a plugin module's knobs turn.
    SetPluginKnobs { module: ModuleId, knobs: Vector<PluginKnob> },
    /// Writes on a notes module.
    SetModuleText { module: ModuleId, text: String },
    /// Sets the output a pinned scope shows.
    SetModuleWatch { module: ModuleId, port: Option<PortRef> },
    /// Puts a track's quick-tweak cards in order (`None`: the macros).
    SetPanel { track: TrackId, order: Vector<Option<ModuleId>> },
    /// Sizes and folds a track's quick-tweak cards.
    SetPanelSizes { track: TrackId, sizes: OrdMap<Option<ModuleId>, CardSize> },

    // --- values ---
    /// Sets the base value of a parameter, macro, fader, pan or send level.
    SetValue { target: ParamTarget, value: f32 },
    /// Assigns (names and binds) or clears one of a grid's macros.
    SetMacroSlot { grid: ZoneId, index: u8, slot: Option<MacroSlot> },
    /// Adds, changes or (with `None`) removes a modulation route.
    SetModRoute { id: ModRouteId, route: Option<ModRoute> },
    /// Adds, changes or (with `None`) removes a group of modules.
    SetGroup { id: GroupId, group: Option<Group> },

    // --- clips and patterns ---
    /// Adds or replaces the curves with this id (points sorted by the
    /// reducer). Notes play them through [`Expr::curves`].
    SetCurves { id: CurveId, curves: NoteCurves },
    /// Adds a clip (a dock slot) to a track.
    AddClip { id: ClipId, track: TrackId, name: String, color: Color, length: Ticks, looped: bool, seed: u64 },
    /// Removes a clip, its inlet cable, patterns, placements and slots.
    RemoveClip { id: ClipId },
    /// Changes a clip's properties.
    UpdateClip { id: ClipId, props: ClipProps },
    /// Copies a clip, with its own copy of its note modules, their patterns
    /// and cables. It plays the same phrase (see [`crate::Clip::dice`]).
    DuplicateClip { src: ClipId, id: ClipId, cable: Option<CableId> },
    /// Turns a source module on or off in a clip (see [`crate::Clip::sources`]).
    SetClipSource { clip: ClipId, module: ModuleId, on: bool },
    /// Gives a note module nobody owns to a clip (see [`Module::clip`]), or
    /// takes it back.
    SetModuleClip { module: ModuleId, clip: Option<ClipId> },
    /// Hands the note modules a track's clips share out to the clips: what
    /// a project from before clips had their own needs, and a new clip on a
    /// track that has only modules yet.
    OwnNotes { track: TrackId, uses: Vector<ClipNotes> },
    /// Gives a clip its own copies of another clip's note modules, next to
    /// those it has; with `patterns`, also what is written on them, and the
    /// clip plays the same phrase. On another track they are not wired into
    /// its instrument.
    CopyNotes { from: ClipId, to: ClipId, patterns: bool },
    /// Lets a clip's notes through a note processor unchanged, or not (see
    /// [`crate::Clip::thru`]).
    SetClipThru { clip: ClipId, module: ModuleId, thru: bool },
    /// Sets how a clip answers to the clip launcher.
    SetClipLaunch { clip: ClipId, launch: ClipLaunch },
    /// Makes a clip an audio clip (takes and comp), or a notes clip with `None`.
    SetClipAudio { clip: ClipId, audio: Option<AudioClip> },
    /// Replaces a clip's envelope for its track's gain, pan, a send, or a macro or
    /// module parameter on one of its grids (sorted by the
    /// reducer); no points removes it.
    SetClipEnvelope { clip: ClipId, target: ParamTarget, points: Vector<Breakpoint> },
    /// Sets (or clears, with `None`) a clip's snapshot value for a target.
    SetSnapshot { clip: ClipId, target: ParamTarget, value: Option<f32> },
    /// Replaces the notes a source module plays for a clip.
    WritePattern { module: ModuleId, clip: ClipId, notes: Vector<Note> },
    /// Replaces the hand-edit layer of a pattern.
    SetOverrides { module: ModuleId, clip: ClipId, overrides: Overrides },
    /// Replaces the per-step lane edits of a pattern (creating the pattern);
    /// plain steps are dropped and the rest sorted.
    SetSteps { module: ModuleId, clip: ClipId, steps: Vector<Step> },
    /// Replaces the chord progression of a pattern (creating the pattern).
    WriteChords { module: ModuleId, clip: ClipId, chords: Vector<ChordSlot> },

    // --- arrangement and session ---
    /// Places a clip on the arrangement.
    AddPlacement { id: PlacementId, clip: ClipId, start: Ticks, offset: Ticks, length: Ticks },
    /// Moves or trims a placement.
    UpdatePlacement { id: PlacementId, start: Ticks, offset: Ticks, length: Ticks },
    /// Removes a placement (the clip stays).
    RemovePlacement { id: PlacementId },
    /// Adds a scene at `index` (clamped).
    AddScene { id: SceneId, name: String, index: usize },
    /// Removes a scene and its slots.
    RemoveScene { id: SceneId },
    /// Puts a clip in a session slot, or empties it with `None`.
    SetSlot { scene: SceneId, track: TrackId, clip: Option<ClipId> },
    /// Makes a clip an automation clip for one of its track's parameters
    /// (gain, pan, a send, a macro or a module parameter), or a plain clip again
    /// with `None` (which empties its automation slots).
    SetClipAuto { clip: ClipId, target: Option<ParamTarget> },
    /// Puts an automation clip in its parameter's launcher slot in a
    /// scene, or empties the slot with `None`.
    SetAutoSlot { scene: SceneId, target: ParamTarget, clip: Option<ClipId> },

    // --- automation and time ---
    /// Adds an automation lane.
    AddLane { id: LaneId, target: ParamTarget },
    /// Replaces a lane's breakpoints (sorted by the reducer).
    SetLanePoints { id: LaneId, points: Vector<Breakpoint> },
    /// Removes a lane (not the tempo lane).
    RemoveLane { id: LaneId },
    /// Replaces master's time-signature changes.
    SetMeter { changes: Vector<MeterChange> },
    /// Sets the loop range.
    SetLoop { range: LoopRange },
    /// Sets the song's scale (root 0–11; scale indexes the scale list).
    SetKey { key: Key },
    /// Sets the song's groove.
    SetGroove { groove: Groove },
    /// Sets or removes the scale saved in a slot.
    SetNamedScale { slot: u8, scale: Option<NamedScale> },
    /// Sets or removes the groove saved in a slot.
    SetNamedGroove { slot: u8, groove: Option<NamedGroove> },
    /// Sets how long launches in the clip launcher wait.
    SetLaunchQuant { quant: LaunchQuant },
    /// Maps a controller knob to a value (dropping any other knob mapped to
    /// it), or unmaps it with `None`.
    MapMidi { cc: MidiCc, target: Option<ParamTarget> },
    /// Replaces the song sections (sorted by the reducer; they must not
    /// overlap and must have a length).
    SetSections { sections: Vector<Section> },
}

/// What an applied op changed, so the app knows how to react.
#[allow(missing_docs)]
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A value changed: send it to the engine as a parameter event.
    Value { target: ParamTarget, value: f32 },
    /// A pattern's notes changed: the engine rereads the pattern.
    Pattern { module: ModuleId, clip: ClipId },
    /// The structure changed: recompile the schedule.
    Structure,
    /// Something only the UI cares about (names, colours, positions).
    Cosmetic,
}

/// `retain` and in-place updates for persistent maps, which `im` lacks.
trait MapExt<K, V> {
    fn retain(&mut self, keep: impl FnMut(&K, &V) -> bool);
    fn update_where(&mut self, pred: impl FnMut(&V) -> bool, f: impl FnMut(&mut V));
}

impl<K: Ord + Clone, V: Clone> MapExt<K, V> for OrdMap<K, V> {
    fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        let gone: Vec<K> = self.iter().filter(|(k, v)| !keep(k, v)).map(|(k, _)| k.clone()).collect();
        for k in gone {
            self.remove(&k);
        }
    }

    fn update_where(&mut self, mut pred: impl FnMut(&V) -> bool, mut f: impl FnMut(&mut V)) {
        let hit: Vec<K> = self.iter().filter(|(_, v)| pred(v)).map(|(k, _)| k.clone()).collect();
        for k in hit {
            if let Some(v) = self.get_mut(&k) {
                f(v);
            }
        }
    }
}

fn nf(what: &str, id: impl core::fmt::Display) -> OpError {
    OpError::NotFound(format!("{what} {id}"))
}

fn exists(what: &str, id: impl core::fmt::Display) -> OpError {
    OpError::Exists(format!("{what} {id}"))
}

fn finite(v: f32, what: &'static str) -> Result<(), OpError> {
    if v.is_finite() { Ok(()) } else { Err(OpError::BadValue(what)) }
}

fn track(d: &Document, id: TrackId) -> Result<&Track, OpError> {
    d.tracks.get(&id).ok_or_else(|| nf("track", id))
}

fn insert_at<T: Clone>(v: &mut Vector<T>, index: usize, x: T) {
    let i = index.min(v.len());
    v.insert(i, x);
}

fn remove_from<T: Clone + PartialEq>(v: &mut Vector<T>, x: &T) {
    if let Some(i) = v.index_of(x) {
        v.remove(i);
    }
}

fn children_mut(d: &mut Document, parent: Option<TrackId>) -> &mut Vector<TrackId> {
    match parent {
        None => &mut d.root,
        Some(p) => &mut d.tracks.get_mut(&p).expect("parent checked").children,
    }
}

fn check_parent(d: &Document, parent: Option<TrackId>) -> Result<(), OpError> {
    if let Some(p) = parent
        && track(d, p)?.kind != TrackKind::Group
    {
        return Err(OpError::NotAllowed("parent must be a group"));
    }
    Ok(())
}

fn check_grid_free(d: &Document, id: ZoneId) -> Result<(), OpError> {
    if d.zones.contains_key(&id) { Err(exists("grid", id)) } else { Ok(()) }
}

fn sort_notes(notes: &mut Vector<Note>) {
    notes.sort_by(|a, b| a.start.cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
}

/// Whether `clip` may have a pattern on `m`.
fn check_own(m: &Module, clip: ClipId) -> Result<(), OpError> {
    match m.clip {
        Some(c) if c != clip => Err(OpError::NotAllowed("the module is another clip's")),
        _ => Ok(()),
    }
}

fn check_note(n: &Note) -> Result<(), OpError> {
    if n.pitch > 127 {
        return Err(OpError::BadValue("pitch above 127"));
    }
    if n.len.0 <= 0 || n.start.0 < 0 {
        return Err(OpError::BadValue("note start or length"));
    }
    if !(0.0..=1.0).contains(&n.velocity) || !(0.0..=1.0).contains(&n.chance) {
        return Err(OpError::BadValue("velocity and chance are 0–1"));
    }
    if !n.expr.valid() {
        return Err(OpError::BadValue("note pan, gain or a range out of bounds"));
    }
    Ok(())
}

/// Removes a grid and everything on it.
fn drop_grid(d: &mut Document, g: ZoneId) {
    let mods: Vec<ModuleId> = d.modules_on(g).map(|m| m.id).collect();
    for m in mods {
        drop_module(d, m);
    }
    d.midi_map.retain(|_, t| !matches!(t, ParamTarget::Macro { zone: grid, .. } if *grid == g));
    d.zones.remove(&g);
}

fn drop_module(d: &mut Document, m: ModuleId) {
    d.groups.update_where(
        |g| g.members.contains(&m),
        |g| {
            g.members.retain(|x| *x != m);
            g.knobs.retain(|(x, _)| *x != m);
            g.ports.retain(|(x, _)| *x != m);
        },
    );
    d.groups.retain(|_, g| !g.members.is_empty());
    d.mod_routes.retain(|_, r| r.from.module != m && r.module != m);
    d.mod_routes.update_where(|r| r.via.as_ref().is_some_and(|v| v.module == m), |r| r.via = None);
    d.cables.retain(|_, c| c.from.module != m && !matches!(&c.to, Endpoint::Port(p) if p.module == m));
    d.patterns.retain(|(pm, _), _| *pm != m);
    d.lanes.retain(|_, l| !matches!(&l.target, ParamTarget::Module { module, .. } if *module == m));
    d.midi_map.retain(|_, t| !matches!(t, ParamTarget::Module { module, .. } if *module == m));
    let hit = |t: &ParamTarget| matches!(t, ParamTarget::Module { module, .. } if *module == m);
    d.clips.update_where(|c| c.snapshot.keys().any(hit), |c| c.snapshot.retain(|t, _| !hit(t)));
    d.clips.update_where(
        |c| c.sources.contains(&m) || c.thru.contains(&m),
        |c| {
            c.sources.remove(&m);
            c.thru.remove(&m);
        },
    );
    drop_auto_clips(d, hit);
    // macros stop driving it
    let drives = |s: &MacroSlot| s.binds.iter().any(|b| b.module == m);
    d.zones.update_where(
        |g| g.slots.values().any(drives),
        |g| g.slots.update_where(drives, |s| s.binds.retain(|b| b.module != m)),
    );
    // a scope pinned to one of its ports goes with it
    let pins: Vec<ModuleId> =
        d.modules.values().filter(|x| x.watch.as_ref().is_some_and(|w| w.module == m)).map(|x| x.id).collect();
    d.modules.remove(&m);
    for p in pins {
        drop_module(d, p);
    }
}

fn drop_clip(d: &mut Document, c: ClipId) {
    d.cables.retain(|_, k| k.to != Endpoint::Inlet(c));
    d.patterns.retain(|(_, pc), _| *pc != c);
    // the notes go with the clip
    let own: Vec<ModuleId> = d.notes_of(c).map(|m| m.id).collect();
    for m in own {
        // (a scope pinned to one may be gone with it)
        if d.modules.contains_key(&m) {
            drop_module(d, m);
        }
    }
    d.placements.retain(|_, p| p.clip != c);
    d.slots.retain(|_, s| *s != c);
    d.auto_slots.retain(|_, s| *s != c);
    d.clips.remove(&c);
}

/// Removes the automation clips whose parameter `gone` says is going away.
fn drop_auto_clips(d: &mut Document, gone: impl Fn(&ParamTarget) -> bool) {
    let clips: Vec<ClipId> = d.clips.values().filter(|c| c.auto.as_ref().is_some_and(&gone)).map(|c| c.id).collect();
    for c in clips {
        drop_clip(d, c);
    }
}

/// Removes everything that drives send `target`: its lane, automation
/// clips, clip envelopes, snapshots and controller knob.
fn drop_send_target(d: &mut Document, target: &ParamTarget) {
    d.lanes.retain(|_, l| l.target != *target);
    d.midi_map.retain(|_, t| t != target);
    drop_auto_clips(d, |t| t == target);
    d.clips.update_where(
        |c| c.envelopes.contains_key(target) || c.snapshot.contains_key(target),
        |c| {
            c.envelopes.remove(target);
            c.snapshot.remove(target);
        },
    );
}

/// Whether `target` is one of `track`'s own parameters a clip can carry:
/// its gain, pan or one of its sends, or a macro or module parameter on one
/// of its grids.
fn own_target(d: &Document, track: TrackId, target: &ParamTarget) -> bool {
    match target {
        ParamTarget::Gain(t) | ParamTarget::Pan(t) => *t == track,
        ParamTarget::SendLevel { track: t, .. } => *t == track && d.base_value(target).is_some(),
        ParamTarget::Module { .. } | ParamTarget::Macro { .. } => d.target_track(target) == Some(track),
        _ => false,
    }
}

fn target_mentions_track(t: &ParamTarget, d: &Document, track: TrackId) -> bool {
    match t {
        ParamTarget::Gain(x) | ParamTarget::Pan(x) => *x == track,
        ParamTarget::SendLevel { track: a, target: b } => *a == track || *b == track,
        ParamTarget::Macro { zone: grid, .. } => d.zones.get(grid).is_none_or(|g| g.track == track),
        ParamTarget::Module { module, .. } => {
            d.modules.get(module).is_none_or(|m| d.zones.get(&m.zone).is_none_or(|g| g.track == track))
        }
        ParamTarget::Tempo => false,
    }
}

fn drop_track(d: &mut Document, id: TrackId) {
    let t = d.tracks[&id].clone();
    for c in t.children.iter() {
        drop_track(d, *c);
    }
    let clips: Vec<ClipId> = d.all_clips_on(id).map(|c| c.id).collect();
    for c in clips {
        drop_clip(d, c);
    }
    let lanes_gone: Vec<LaneId> =
        d.lanes.values().filter(|l| target_mentions_track(&l.target, d, id)).map(|l| l.id).collect();
    for l in lanes_gone {
        d.lanes.remove(&l);
    }
    let knobs_gone: Vec<MidiCc> =
        d.midi_map.iter().filter(|(_, t)| target_mentions_track(t, d, id)).map(|(k, _)| *k).collect();
    for k in knobs_gone {
        d.midi_map.remove(&k);
    }
    for g in t.source_zone.into_iter().chain(t.instrument_zone).chain(t.fx_zones.iter().copied()) {
        drop_grid(d, g);
    }
    d.slots.retain(|(_, tr), _| *tr != id);
    let senders: Vec<TrackId> =
        d.tracks.values().filter(|t| t.sends.iter().any(|s| s.target == id)).map(|t| t.id).collect();
    for s in senders {
        drop_send_target(d, &ParamTarget::SendLevel { track: s, target: id });
    }
    d.tracks.update_where(|t| t.sends.iter().any(|s| s.target == id), |t| t.sends.retain(|s| s.target != id));
    d.tracks.update_where(|t| t.vca == Some(id), |t| t.vca = None);
    remove_from(children_mut(d, t.parent), &id);
    d.tracks.remove(&id);
}

fn validate_value(target: &ParamTarget, value: f32) -> Result<(), OpError> {
    finite(value, "value must be finite")?;
    match target {
        ParamTarget::Macro { .. } if !(0.0..=1.0).contains(&value) => Err(OpError::BadValue("macros are 0–1")),
        ParamTarget::Pan(_) if !(-1.0..=1.0).contains(&value) => Err(OpError::BadValue("pan is -1–1")),
        ParamTarget::Tempo => Err(OpError::NotAllowed("tempo is set through the tempo lane")),
        _ => Ok(()),
    }
}

/// Applies one op to `d`, returning what changed. On error `d` may be partly
/// changed; callers apply transactions to a copy (see [`crate::History`]).
pub fn apply(d: &mut Document, op: Op) -> Result<Change, OpError> {
    use Change::*;
    Ok(match op {
        Op::AddTrack { id, kind, name, color, parent, index, grids } => {
            if d.tracks.contains_key(&id) {
                return Err(exists("track", id));
            }
            if kind == TrackKind::Master {
                return Err(OpError::NotAllowed("there is only one master"));
            }
            check_parent(d, parent)?;
            if kind.top_level() && parent.is_some() {
                return Err(OpError::NotAllowed("returns and VCAs live at the top level"));
            }
            let (src, ins) = match (kind.has_clips(), grids.source, grids.instrument) {
                (true, Some(s), Some(i)) => (Some(s), Some(i)),
                (true, _, _) => return Err(OpError::NotAllowed("tracks need source and instrument grids")),
                (false, None, None) => (None, None),
                (false, _, _) => return Err(OpError::NotAllowed("only tracks have source and instrument grids")),
            };
            // a VCA passes no audio: it has no patch
            let mut new_grids = Vec::new();
            if kind.has_audio() {
                new_grids.push((grids.fx, ZoneKind::Fx));
            }
            if let (Some(s), Some(i)) = (src, ins) {
                new_grids.push((s, ZoneKind::Source));
                new_grids.push((i, ZoneKind::Instrument));
            }
            for (i, (g, _)) in new_grids.iter().enumerate() {
                check_grid_free(d, *g)?;
                if new_grids[..i].iter().any(|(h, _)| h == g) {
                    return Err(exists("grid", g));
                }
            }
            for (g, k) in new_grids {
                d.zones.insert(g, Zone::new(g, id, k));
            }
            d.tracks.insert(
                id,
                Track {
                    id,
                    name,
                    kind,
                    parent,
                    children: Vector::new(),
                    color,
                    mixer: Mixer::default(),
                    sends: Vector::new(),
                    source_zone: src,
                    instrument_zone: ins,
                    fx_zones: if kind.has_audio() { Vector::unit(grids.fx) } else { Vector::new() },
                    armed: false,
                    monitor: if kind.has_clips() { Monitor::Auto } else { Monitor::Off },
                    vca: None,
                    panel: Vector::new(),
                    panel_sizes: OrdMap::new(),
                    frozen: None,
                },
            );
            insert_at(children_mut(d, parent), index, id);
            Structure
        }
        Op::RemoveTrack { id } => {
            if track(d, id)?.kind == TrackKind::Master {
                return Err(OpError::NotAllowed("master cannot be removed"));
            }
            drop_track(d, id);
            Structure
        }
        Op::MoveTrack { id, parent, index } => {
            let t = track(d, id)?;
            if t.kind == TrackKind::Master {
                return Err(OpError::NotAllowed("master cannot move"));
            }
            if t.kind.top_level() && parent.is_some() {
                return Err(OpError::NotAllowed("returns and VCAs live at the top level"));
            }
            check_parent(d, parent)?;
            if let Some(p) = parent
                && d.is_within(p, id)
            {
                return Err(OpError::Cycle);
            }
            let old = t.parent;
            remove_from(children_mut(d, old), &id);
            insert_at(children_mut(d, parent), index, id);
            d.tracks.get_mut(&id).unwrap().parent = parent;
            Structure
        }
        Op::RenameTrack { id, name } => {
            track(d, id)?;
            d.tracks.get_mut(&id).unwrap().name = name;
            Cosmetic
        }
        Op::SetTrackColor { id, color } => {
            track(d, id)?;
            d.tracks.get_mut(&id).unwrap().color = color;
            Cosmetic
        }
        Op::SetTrackFlag { id, flag, on } => {
            let t = track(d, id)?;
            if flag == TrackFlag::Arm && !t.kind.has_clips() {
                return Err(OpError::NotAllowed("only tracks can be armed"));
            }
            if flag == TrackFlag::Solo && t.kind == TrackKind::Master {
                return Err(OpError::NotAllowed("master cannot be soloed"));
            }
            let t = d.tracks.get_mut(&id).unwrap();
            match flag {
                TrackFlag::Mute => t.mixer.mute = on,
                TrackFlag::Solo => t.mixer.solo = on,
                TrackFlag::Arm => t.armed = on,
            }
            Structure
        }
        Op::SetMonitor { id, monitor } => {
            if !track(d, id)?.kind.has_clips() {
                return Err(OpError::NotAllowed("only tracks monitor input"));
            }
            d.tracks.get_mut(&id).unwrap().monitor = monitor;
            Structure
        }
        Op::SetFrozen { id, frozen } => {
            if !track(d, id)?.kind.has_clips() {
                return Err(OpError::NotAllowed("only tracks freeze"));
            }
            if let Some(f) = frozen
                && !d.audio.contains_key(&f.audio)
            {
                return Err(OpError::NotAllowed("the render is not in the audio pool"));
            }
            d.tracks.get_mut(&id).unwrap().frozen = frozen;
            Structure
        }
        Op::SetVca { id, vca } => {
            if !track(d, id)?.kind.takes_vca() {
                return Err(OpError::NotAllowed("the master and VCAs take no VCA"));
            }
            if let Some(v) = vca
                && track(d, v)?.kind != TrackKind::Vca
            {
                return Err(OpError::NotAllowed("not a VCA"));
            }
            d.tracks.get_mut(&id).unwrap().vca = vca;
            Structure
        }
        Op::AddSend { track: from, target, level_db, pre_fader } => {
            finite(level_db, "send level")?;
            let t = track(d, from)?;
            if matches!(t.kind, TrackKind::Master | TrackKind::Vca) || t.kind == TrackKind::Return && from == target {
                return Err(OpError::NotAllowed("cannot send from here"));
            }
            if track(d, target)?.kind != TrackKind::Return {
                return Err(OpError::NotAllowed("sends go to returns"));
            }
            if t.kind == TrackKind::Return {
                return Err(OpError::NotAllowed("returns do not send"));
            }
            if t.sends.iter().any(|s| s.target == target) {
                return Err(exists("send to", target));
            }
            d.tracks.get_mut(&from).unwrap().sends.push_back(Send { target, level_db, pre_fader });
            Structure
        }
        Op::RemoveSend { track: from, target } => {
            let t = track(d, from)?;
            if !t.sends.iter().any(|s| s.target == target) {
                return Err(nf("send to", target));
            }
            d.tracks.get_mut(&from).unwrap().sends.retain(|s| s.target != target);
            drop_send_target(d, &ParamTarget::SendLevel { track: from, target });
            Structure
        }
        Op::SetSendPre { track: from, target, pre_fader } => {
            track(d, from)?;
            let t = d.tracks.get_mut(&from).unwrap();
            let s = t.sends.iter_mut().find(|s| s.target == target).ok_or_else(|| nf("send to", target))?;
            s.pre_fader = pre_fader;
            Structure
        }
        Op::AddFxZone { id, track: t, index } => {
            if !track(d, t)?.kind.has_audio() {
                return Err(OpError::NotAllowed("a VCA has no fx"));
            }
            check_grid_free(d, id)?;
            d.zones.insert(id, Zone::new(id, t, ZoneKind::Fx));
            insert_at(&mut d.tracks.get_mut(&t).unwrap().fx_zones, index, id);
            Structure
        }
        Op::RemoveFxZone { id } => {
            let g = d.zones.get(&id).ok_or_else(|| nf("grid", id))?;
            if g.kind != ZoneKind::Fx {
                return Err(OpError::NotAllowed("only fx grids can be removed"));
            }
            let t = g.track;
            remove_from(&mut d.tracks.get_mut(&t).unwrap().fx_zones, &id);
            d.lanes.retain(|_, l| !matches!(l.target, ParamTarget::Macro { zone: grid, .. } if grid == id));
            let hit = |k: &ParamTarget| matches!(k, ParamTarget::Macro { zone: grid, .. } if *grid == id);
            d.clips.update_where(|c| c.snapshot.keys().any(hit), |c| c.snapshot.retain(|k, _| !hit(k)));
            drop_auto_clips(d, hit);
            drop_grid(d, id);
            Structure
        }
        Op::AddModule { id, grid, kind, name, params, pos } => {
            if d.modules.contains_key(&id) {
                return Err(exists("module", id));
            }
            if !d.zones.contains_key(&grid) {
                return Err(nf("grid", grid));
            }
            for v in params.values() {
                finite(*v, "parameter")?;
            }
            d.modules.insert(
                id,
                Module {
                    id,
                    zone: grid,
                    kind,
                    name,
                    params,
                    pos,
                    audio: None,
                    plugin: None,
                    plugin_state: None,
                    plugin_knobs: Vector::new(),
                    slices: Vector::new(),
                    text: String::new(),
                    watch: None,
                    clip: None,
                },
            );
            Structure
        }
        Op::RemoveModule { id } => {
            if !d.modules.contains_key(&id) {
                return Err(nf("module", id));
            }
            drop_module(d, id);
            Structure
        }
        Op::AddAudio { file } => {
            if d.audio.contains_key(&file.id) {
                return Err(exists("audio file", file.id));
            }
            // a plain name inside audio/, or inside freeze/ for a frozen render
            let name = file.file.strip_prefix("freeze/").unwrap_or(&file.file);
            if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
                return Err(OpError::BadValue("audio file names are plain names inside audio/ or freeze/"));
            }
            if file.rate == 0 || !(1..=2).contains(&file.channels) {
                return Err(OpError::BadValue("audio needs a rate and 1 or 2 channels"));
            }
            d.audio.insert(file.id, file);
            Structure
        }
        Op::RemoveAudio { id } => {
            if d.clips.values().any(|c| c.audio.as_ref().is_some_and(|a| a.takes.iter().any(|t| t.audio == id))) {
                return Err(OpError::NotAllowed("a take still plays this sound"));
            }
            if d.audio.remove(&id).is_none() {
                return Err(nf("audio file", id));
            }
            d.modules.update_where(|m| m.audio == Some(id), |m| m.audio = None);
            Structure
        }
        Op::SetModuleAudio { module, audio } => {
            if let Some(a) = audio
                && !d.audio.contains_key(&a)
            {
                return Err(nf("audio file", a));
            }
            d.modules.get_mut(&module).ok_or_else(|| nf("module", module))?.audio = audio;
            Structure
        }
        Op::SetModuleSlices { module, slices } => {
            if slices.iter().zip(slices.iter().skip(1)).any(|(a, b)| a >= b) || slices.len() > 128 {
                return Err(OpError::BadValue("slices rise, at most 128"));
            }
            d.modules.get_mut(&module).ok_or_else(|| nf("module", module))?.slices = slices;
            Structure
        }
        Op::SetModulePlugin { module, plugin } => {
            if plugin.as_deref().is_some_and(str::is_empty) {
                return Err(OpError::BadValue("a plugin path cannot be empty"));
            }
            d.modules.get_mut(&module).ok_or_else(|| nf("module", module))?.plugin = plugin;
            Structure
        }
        Op::RenameModule { id, name } => {
            d.modules.get_mut(&id).ok_or_else(|| nf("module", id))?.name = name;
            Cosmetic
        }
        Op::SetPluginState { module, state } => {
            d.modules.get_mut(&module).ok_or_else(|| nf("module", module))?.plugin_state = state;
            Cosmetic
        }
        Op::SetPluginKnobs { module, knobs } => {
            d.modules.get_mut(&module).ok_or_else(|| nf("module", module))?.plugin_knobs = knobs;
            Cosmetic
        }
        Op::SetModuleText { module, text } => {
            d.modules.get_mut(&module).ok_or_else(|| nf("module", module))?.text = text;
            Cosmetic
        }
        Op::SetModuleWatch { module, port } => {
            if let Some(p) = &port
                && !d.modules.contains_key(&p.module)
            {
                return Err(nf("module", p.module));
            }
            d.modules.get_mut(&module).ok_or_else(|| nf("module", module))?.watch = port;
            // the port may need a place in the engine of its own
            Structure
        }
        Op::SetPanel { track, order } => {
            d.tracks.get_mut(&track).ok_or_else(|| nf("track", track))?.panel = order;
            Cosmetic
        }
        Op::SetPanelSizes { track, sizes } => {
            if sizes.values().any(|s| s.width.is_some_and(|w| !w.is_finite() || w < 0.0)) {
                return Err(OpError::BadValue("card width"));
            }
            d.tracks.get_mut(&track).ok_or_else(|| nf("track", track))?.panel_sizes = sizes;
            Cosmetic
        }
        Op::MoveModule { id, pos } => {
            let m = d.modules.get_mut(&id).ok_or_else(|| nf("module", id))?;
            m.pos = pos;
            Cosmetic
        }
        Op::PlaceZone { id, at } => {
            d.zones.get_mut(&id).ok_or_else(|| nf("zone", id))?.at = at;
            Cosmetic
        }
        Op::Connect { id, from, to } => {
            if d.cables.contains_key(&id) {
                return Err(exists("cable", id));
            }
            let grid = d.modules.get(&from.module).ok_or_else(|| nf("module", from.module))?.zone;
            match &to {
                Endpoint::Port(p) => {
                    let g2 = d.modules.get(&p.module).ok_or_else(|| nf("module", p.module))?.zone;
                    if !d.route_reaches(grid, g2) && !d.backward(grid, g2) {
                        return Err(OpError::NotAllowed(
                            "a cable runs within a zone, forward to the track's fx or back from it",
                        ));
                    }
                    let clip = |m: ModuleId| d.modules[&m].clip;
                    if let (Some(a), Some(b)) = (clip(from.module), clip(p.module))
                        && a != b
                    {
                        return Err(OpError::NotAllowed("a clip's note modules are its own"));
                    }
                    // in a voice patch it can: the cable feeds back a sample late
                    let patch = d.zones.get(&grid).is_some_and(|z| z.kind == ZoneKind::Instrument);
                    if p.module == from.module && (!patch || p.port == "notes") {
                        return Err(OpError::NotAllowed("a module cannot feed itself"));
                    }
                }
                Endpoint::Inlet(c) => {
                    let clip = d.clips.get(c).ok_or_else(|| nf("clip", c))?;
                    if d.tracks[&clip.track].source_zone != Some(grid) {
                        return Err(OpError::NotAllowed("inlets are on the clip's own source grid"));
                    }
                    if d.inlet_cable(*c).is_some() {
                        return Err(OpError::InletTaken);
                    }
                    if clip.is_auto() {
                        return Err(OpError::NotAllowed("an automation clip has no inlet"));
                    }
                }
            }
            if d.cables.values().any(|c| c.from == from && c.to == to) {
                return Err(OpError::NotAllowed("already connected"));
            }
            // a cable across zones belongs to the zone it feeds
            let zone = match &to {
                Endpoint::Port(p) => d.modules[&p.module].zone,
                Endpoint::Inlet(_) => grid,
            };
            d.cables.insert(id, Cable { id, zone, from, to });
            Structure
        }
        Op::Disconnect { id } => {
            d.cables.remove(&id).ok_or_else(|| nf("cable", id))?;
            Structure
        }
        Op::SetValue { target, value } => {
            validate_value(&target, value)?;
            match &target {
                ParamTarget::Module { module, param } => {
                    let m = d.modules.get_mut(module).ok_or_else(|| nf("module", module))?;
                    m.params.insert(param.clone(), value);
                }
                ParamTarget::Macro { zone: grid, index } => {
                    let g = d.zones.get_mut(grid).ok_or_else(|| nf("grid", grid))?;
                    *g.macros.get_mut(*index as usize).ok_or(OpError::BadValue("macro index"))? = value;
                }
                ParamTarget::Gain(t) => d.tracks.get_mut(t).ok_or_else(|| nf("track", t))?.mixer.gain_db = value,
                ParamTarget::Pan(t) => d.tracks.get_mut(t).ok_or_else(|| nf("track", t))?.mixer.pan = value,
                ParamTarget::SendLevel { track: t, target: r } => {
                    let tr = d.tracks.get_mut(t).ok_or_else(|| nf("track", t))?;
                    let i = tr.sends.iter().position(|s| s.target == *r).ok_or_else(|| nf("send to", r))?;
                    tr.sends[i].level_db = value;
                }
                ParamTarget::Tempo => unreachable!("validated"),
            }
            Value { target, value }
        }
        Op::SetMacroSlot { grid, index, slot } => {
            if index as usize >= MACROS {
                return Err(OpError::BadValue("macro index"));
            }
            if let Some(s) = &slot {
                for b in s.binds.iter() {
                    let m = d.modules.get(&b.module).ok_or_else(|| nf("module", b.module))?;
                    if m.zone != grid {
                        return Err(OpError::NotAllowed("macros drive modules on their own grid"));
                    }
                    finite(b.lo, "macro range must be finite")?;
                    finite(b.hi, "macro range must be finite")?;
                    if !(0.0..=1.0).contains(&b.lo) || !(0.0..=1.0).contains(&b.hi) {
                        return Err(OpError::BadValue("macro ranges are knob positions, 0–1"));
                    }
                }
            }
            let g = d.zones.get_mut(&grid).ok_or_else(|| nf("grid", grid))?;
            match slot {
                Some(s) => {
                    g.slots.insert(index, s);
                }
                None => {
                    g.slots.remove(&index);
                }
            }
            Structure
        }
        Op::SetModRoute { id, route } => {
            match route {
                Some(r) => {
                    if r.id != id {
                        return Err(OpError::BadValue("route id"));
                    }
                    let from = d.modules.get(&r.from.module).ok_or_else(|| nf("module", r.from.module))?;
                    let to = d.modules.get(&r.module).ok_or_else(|| nf("module", r.module))?;
                    if to.zone != r.zone || !d.route_reaches(from.zone, r.zone) {
                        return Err(OpError::NotAllowed("a route runs within a zone or forward to the track's fx"));
                    }
                    if let Some(v) = &r.via {
                        let via = d.modules.get(&v.module).ok_or_else(|| nf("module", v.module))?;
                        if !d.route_reaches(via.zone, r.zone) {
                            return Err(OpError::NotAllowed("a route runs within a zone or forward to the track's fx"));
                        }
                    }
                    finite(r.depth, "depth must be finite")?;
                    if !(-1.0..=1.0).contains(&r.depth) {
                        return Err(OpError::BadValue("depth is -1–1"));
                    }
                    if d.mod_routes
                        .values()
                        .any(|o| o.id != id && o.from == r.from && o.module == r.module && o.param == r.param)
                    {
                        return Err(OpError::NotAllowed("already routed"));
                    }
                    d.mod_routes.insert(id, r);
                }
                None => {
                    d.mod_routes.remove(&id).ok_or_else(|| nf("route", id))?;
                }
            }
            Structure
        }
        Op::SetGroup { id, group } => {
            match group {
                Some(mut g) => {
                    g.id = id;
                    if g.members.is_empty() {
                        return Err(OpError::BadValue("a group has modules"));
                    }
                    for m in &g.members {
                        d.modules.get(m).ok_or_else(|| nf("module", *m))?;
                        if d.groups.values().any(|o| o.id != id && o.members.contains(m)) {
                            return Err(OpError::NotAllowed("a module is in one group at most"));
                        }
                    }
                    if g.knobs.iter().chain(&g.ports).any(|(m, _)| !g.members.contains(m)) {
                        return Err(OpError::NotAllowed("a group shows its own modules' knobs and ports"));
                    }
                    d.groups.insert(id, g);
                }
                None => {
                    d.groups.remove(&id).ok_or_else(|| nf("group", id))?;
                }
            }
            Cosmetic
        }
        Op::SetCurves { id, mut curves } => {
            for dim in Dim::ALL {
                let (lo, hi) = dim.range();
                let points = curves.get_mut(dim);
                for p in points.iter() {
                    if p.tick.0 < 0 || !(lo..=hi).contains(&p.value) {
                        return Err(OpError::BadValue("a note curve's point"));
                    }
                    if let Curve::Bend(b) = p.curve
                        && !(-1.0..=1.0).contains(&b)
                    {
                        return Err(OpError::BadValue("bend is -1–1"));
                    }
                }
                points.sort_by(|a, b| a.tick.cmp(&b.tick));
            }
            d.curves.insert(id, curves);
            Structure
        }
        Op::AddClip { id, track: t, name, color, length, looped, seed } => {
            if d.clips.contains_key(&id) {
                return Err(exists("clip", id));
            }
            if !track(d, t)?.kind.has_clips() {
                return Err(OpError::NotAllowed("only tracks hold clips"));
            }
            if length.0 <= 0 {
                return Err(OpError::BadValue("clip length"));
            }
            d.clips.insert(
                id,
                Clip {
                    id,
                    track: t,
                    name,
                    color,
                    length,
                    looped,
                    snapshot: OrdMap::new(),
                    seed,
                    dice: None,
                    audio: None,
                    envelopes: OrdMap::new(),
                    auto: None,
                    sources: OrdSet::new(),
                    thru: OrdSet::new(),
                    launch: ClipLaunch::default(),
                },
            );
            Structure
        }
        Op::RemoveClip { id } => {
            if !d.clips.contains_key(&id) {
                return Err(nf("clip", id));
            }
            drop_clip(d, id);
            Structure
        }
        Op::UpdateClip { id, props } => {
            let c = d.clips.get_mut(&id).ok_or_else(|| nf("clip", id))?;
            let structural = props.length.is_some() || props.looped.is_some() || props.seed.is_some();
            if let Some(l) = props.length {
                if l.0 <= 0 {
                    return Err(OpError::BadValue("clip length"));
                }
                c.length = l;
            }
            if let Some(n) = props.name {
                c.name = n;
            }
            if let Some(col) = props.color {
                c.color = col;
            }
            if let Some(lp) = props.looped {
                c.looped = lp;
            }
            if let Some(s) = props.seed {
                c.seed = s;
            }
            if structural { Structure } else { Cosmetic }
        }
        Op::DuplicateClip { src, id, cable } => {
            if d.clips.contains_key(&id) {
                return Err(exists("clip", id));
            }
            let mut c = d.clips.get(&src).ok_or_else(|| nf("clip", src))?.clone();
            c.id = id;
            c.name = format!("{} copy", c.name);
            let feed = d.inlet_cable(src).cloned();
            match (feed, cable) {
                (Some(f), Some(cid)) => {
                    if d.cables.contains_key(&cid) {
                        return Err(exists("cable", cid));
                    }
                    d.cables.insert(cid, Cable { id: cid, zone: f.zone, from: f.from, to: Endpoint::Inlet(id) });
                }
                (Some(_), None) => return Err(OpError::NotAllowed("a wired clip's copy needs a cable id")),
                (None, _) => {}
            }
            let pats: Vec<(ModuleId, crate::model::Pattern)> =
                d.patterns.iter().filter(|((_, pc), _)| *pc == src).map(|((m, _), p)| (*m, p.clone())).collect();
            for (m, p) in pats {
                // (its own modules' go to its copies of them)
                if d.modules.get(&m).is_none_or(|m| m.clip.is_none()) {
                    d.patterns.insert((m, id), p);
                }
            }
            c.dice = Some(d.dice_of(src));
            d.clips.insert(id, c);
            own::copy_notes(d, src, id, true);
            Structure
        }
        Op::SetClipAudio { clip, audio } => {
            if let Some(a) = &audio {
                if a.takes.is_empty() {
                    return Err(OpError::BadValue("an audio clip needs a take"));
                }
                if let Some(t) = a.takes.iter().find(|t| !d.audio.contains_key(&t.audio)) {
                    return Err(nf("audio file", t.audio));
                }
                let starts_ok = a.comp.front().is_some_and(|s| s.start == Ticks::ZERO)
                    && a.comp.iter().zip(a.comp.iter().skip(1)).all(|(x, y)| x.start < y.start);
                if !starts_ok || a.comp.iter().any(|s| s.take as usize >= a.takes.len()) {
                    return Err(OpError::BadValue("comp segments start at 0, rise, and name takes"));
                }
                finite(a.gain_db, "gain")?;
                finite(a.xfade_ms, "crossfade")?;
                if a.fade_in.0 < 0 || a.fade_out.0 < 0 || !(0.0..=500.0).contains(&a.xfade_ms) {
                    return Err(OpError::BadValue("fades are positive, crossfades 0–500 ms"));
                }
                if a.warp.as_ref().is_some_and(|w| !w.valid()) {
                    return Err(OpError::BadValue(
                        "warp: 20–999 bpm, up to 24 semitones, pins rise in time and source",
                    ));
                }
            }
            d.clips.get_mut(&clip).ok_or_else(|| nf("clip", clip))?.audio = audio;
            Structure
        }
        Op::SetClipEnvelope { clip, target, mut points } => {
            let c = d.clips.get(&clip).ok_or_else(|| nf("clip", clip))?;
            if !own_target(d, c.track, &target) {
                return Err(OpError::NotAllowed(
                    "a clip carries envelopes for its own track's gain, pan, sends, macros and module parameters",
                ));
            }
            for p in points.iter() {
                finite(p.value, "breakpoint value")?;
                validate_value(&target, p.value)?;
                if p.tick.0 < 0 || p.tick > c.length {
                    return Err(OpError::BadValue("envelope points lie within the clip"));
                }
                if let Curve::Bend(b) = p.curve
                    && !(-1.0..=1.0).contains(&b)
                {
                    return Err(OpError::BadValue("bend is -1–1"));
                }
            }
            points.sort_by(|a, b| a.tick.cmp(&b.tick));
            let c = d.clips.get_mut(&clip).unwrap();
            if points.is_empty() {
                c.envelopes.remove(&target);
            } else {
                c.envelopes.insert(target, points);
            }
            Structure
        }
        Op::SetSnapshot { clip, target, value } => {
            if let Some(v) = value {
                validate_value(&target, v)?;
            }
            let c = d.clips.get_mut(&clip).ok_or_else(|| nf("clip", clip))?;
            match value {
                Some(v) => {
                    c.snapshot.insert(target, v);
                }
                None => {
                    c.snapshot.remove(&target);
                }
            }
            Structure
        }
        Op::WritePattern { module, clip, mut notes } => {
            let m = d.modules.get(&module).ok_or_else(|| nf("module", module))?;
            let c = d.clips.get(&clip).ok_or_else(|| nf("clip", clip))?;
            if d.zones[&m.zone].kind != ZoneKind::Source || d.tracks[&c.track].source_zone != Some(m.zone) {
                return Err(OpError::NotAllowed("patterns belong to source modules on the clip's track"));
            }
            check_own(m, clip)?;
            for n in notes.iter() {
                check_note(n)?;
            }
            sort_notes(&mut notes);
            match d.patterns.get_mut(&(module, clip)) {
                Some(p) => p.notes = notes,
                None => {
                    d.patterns.insert((module, clip), crate::model::Pattern { notes, ..Default::default() });
                }
            }
            Pattern { module, clip }
        }
        Op::WriteChords { module, clip, mut chords } => {
            let m = d.modules.get(&module).ok_or_else(|| nf("module", module))?;
            let c = d.clips.get(&clip).ok_or_else(|| nf("clip", clip))?;
            if d.zones[&m.zone].kind != ZoneKind::Source || d.tracks[&c.track].source_zone != Some(m.zone) {
                return Err(OpError::NotAllowed("patterns belong to source modules on the clip's track"));
            }
            check_own(m, clip)?;
            for k in chords.iter() {
                if k.len.0 <= 0
                    || k.start.0 < 0
                    || k.root > 11
                    || k.stack > 5
                    || k.inversion > 5
                    || !(-3..=3).contains(&k.octave)
                {
                    return Err(OpError::BadValue("chord slot"));
                }
            }
            let mut v: Vec<ChordSlot> = chords.iter().copied().collect();
            v.sort_by_key(|k| k.start);
            chords = Vector::from(v);
            d.patterns.entry((module, clip)).or_default().chords = chords;
            Pattern { module, clip }
        }
        Op::SetSteps { module, clip, steps } => {
            let m = d.modules.get(&module).ok_or_else(|| nf("module", module))?;
            let c = d.clips.get(&clip).ok_or_else(|| nf("clip", clip))?;
            if d.zones[&m.zone].kind != ZoneKind::Source || d.tracks[&c.track].source_zone != Some(m.zone) {
                return Err(OpError::NotAllowed("patterns belong to source modules on the clip's track"));
            }
            check_own(m, clip)?;
            if steps.iter().any(|s| !s.valid()) {
                return Err(OpError::BadValue("step"));
            }
            let mut v: Vec<Step> = steps.iter().copied().filter(|s| !s.is_plain()).collect();
            v.sort_by_key(|s| (s.lane, s.step));
            v.dedup_by_key(|s| (s.lane, s.step));
            d.patterns.entry((module, clip)).or_default().steps = Vector::from(v);
            Pattern { module, clip }
        }
        Op::SetOverrides { module, clip, overrides } => {
            for n in overrides.added.iter() {
                check_note(n)?;
            }
            let p = d.patterns.get_mut(&(module, clip)).ok_or_else(|| nf("pattern for clip", clip))?;
            p.overrides = overrides;
            Pattern { module, clip }
        }
        Op::AddPlacement { id, clip, start, offset, length } => {
            if d.placements.contains_key(&id) {
                return Err(exists("placement", id));
            }
            if !d.clips.contains_key(&clip) {
                return Err(nf("clip", clip));
            }
            check_span(start, offset, length)?;
            d.placements.insert(id, Placement { id, clip, start, offset, length });
            Structure
        }
        Op::UpdatePlacement { id, start, offset, length } => {
            check_span(start, offset, length)?;
            let p = d.placements.get_mut(&id).ok_or_else(|| nf("placement", id))?;
            p.start = start;
            p.offset = offset;
            p.length = length;
            Structure
        }
        Op::RemovePlacement { id } => {
            d.placements.remove(&id).ok_or_else(|| nf("placement", id))?;
            Structure
        }
        Op::AddScene { id, name, index } => {
            if d.scenes.iter().any(|s| s.id == id) {
                return Err(exists("scene", id));
            }
            insert_at(&mut d.scenes, index, Scene { id, name });
            Structure
        }
        Op::RemoveScene { id } => {
            let i = d.scenes.iter().position(|s| s.id == id).ok_or_else(|| nf("scene", id))?;
            d.scenes.remove(i);
            // no clip jumps there any more
            let gone = FollowAction::Scene(id);
            d.clips.update_where(
                |c| c.launch.follow.is_some_and(|f| f.a == gone || f.b == gone),
                |c| {
                    if let Some(f) = &mut c.launch.follow {
                        for a in [&mut f.a, &mut f.b].into_iter().filter(|a| **a == gone) {
                            *a = FollowAction::None;
                        }
                    }
                },
            );
            d.slots.retain(|(s, _), _| *s != id);
            d.auto_slots.retain(|(s, _), _| *s != id);
            Structure
        }
        Op::SetSlot { scene, track: t, clip } => {
            if !d.scenes.iter().any(|s| s.id == scene) {
                return Err(nf("scene", scene));
            }
            track(d, t)?;
            match clip {
                Some(c) => {
                    let cl = d.clips.get(&c).ok_or_else(|| nf("clip", c))?;
                    if cl.track != t {
                        return Err(OpError::NotAllowed("a slot holds a clip of its own track"));
                    }
                    d.slots.insert((scene, t), c);
                }
                None => {
                    d.slots.remove(&(scene, t));
                }
            }
            Structure
        }
        Op::SetClipLaunch { clip, launch } => {
            if !launch.valid() {
                return Err(OpError::BadValue("follow after 1–64, chance 0–1"));
            }
            d.clips.get_mut(&clip).ok_or_else(|| nf("clip", clip))?.launch = launch;
            // the launcher reads it as it launches: nothing to recompile
            Cosmetic
        }
        Op::SetClipThru { clip, module, thru } => {
            let c = d.clips.get(&clip).ok_or_else(|| nf("clip", clip))?;
            let m = d.modules.get(&module).ok_or_else(|| nf("module", module))?;
            if d.tracks.get(&c.track).and_then(|t| t.source_zone) != Some(m.zone) {
                return Err(OpError::NotAllowed("a clip plays through modules of its own track"));
            }
            let c = d.clips.get_mut(&clip).expect("checked");
            if thru {
                c.thru.insert(module);
            } else {
                c.thru.remove(&module);
            }
            Structure
        }
        Op::SetModuleClip { module, clip } => {
            let m = d.modules.get(&module).ok_or_else(|| nf("module", module))?;
            if let Some(c) = clip {
                let c = d.clips.get(&c).ok_or_else(|| nf("clip", c))?;
                if d.tracks.get(&c.track).and_then(|t| t.source_zone) != Some(m.zone) {
                    return Err(OpError::NotAllowed("a clip owns note modules of its own track"));
                }
                if c.is_auto() {
                    return Err(OpError::NotAllowed("an automation clip plays no notes"));
                }
            }
            d.modules.get_mut(&module).expect("checked").clip = clip;
            // what the other clips had on it goes
            d.patterns.retain(|(m, c), _| *m != module || clip.is_none_or(|k| k == *c));
            d.clips.update_where(
                |c| c.sources.contains(&module) || (Some(c.id) != clip && c.thru.contains(&module)),
                |c| {
                    c.sources.remove(&module);
                    if Some(c.id) != clip {
                        c.thru.remove(&module);
                    }
                },
            );
            Structure
        }
        Op::OwnNotes { track: t, uses } => {
            let zone = track(d, t)?.source_zone.ok_or(OpError::NotAllowed("only tracks hold clips"))?;
            for u in uses.iter() {
                let c = d.clips.get(&u.clip).ok_or_else(|| nf("clip", u.clip))?;
                if c.track != t || c.is_auto() {
                    return Err(OpError::NotAllowed("a clip owns note modules of its own track"));
                }
                for m in u.modules.iter() {
                    let m = d.modules.get(m).ok_or_else(|| nf("module", *m))?;
                    if m.zone != zone || m.clip.is_some() {
                        return Err(OpError::NotAllowed("only note modules nobody owns are handed out"));
                    }
                }
            }
            own::own_notes(d, zone, &uses.iter().cloned().collect::<Vec<_>>());
            Structure
        }
        Op::CopyNotes { from, to, patterns } => {
            for c in [from, to] {
                if d.clips.get(&c).ok_or_else(|| nf("clip", c))?.is_auto() {
                    return Err(OpError::NotAllowed("an automation clip plays no notes"));
                }
            }
            if from == to || d.notes_of(from).any(|m| d.modules.contains_key(&own::copy_of(m.id, to))) {
                return Err(OpError::NotAllowed("the clip has them"));
            }
            if patterns && d.notes_of(to).next().is_none() {
                let dice = d.dice_of(from);
                d.clips.get_mut(&to).expect("checked").dice = Some(dice).filter(|c| *c != to);
            }
            own::copy_notes(d, from, to, patterns);
            Structure
        }
        Op::SetClipSource { clip, module, on } => {
            let c = d.clips.get(&clip).ok_or_else(|| nf("clip", clip))?;
            let m = d.modules.get(&module).ok_or_else(|| nf("module", module))?;
            if d.tracks.get(&c.track).and_then(|t| t.source_zone) != Some(m.zone) {
                return Err(OpError::NotAllowed("a clip plays sources of its own track"));
            }
            if m.clip.is_some() {
                return Err(OpError::NotAllowed("a clip's own modules play by their cables"));
            }
            if c.is_auto() {
                return Err(OpError::NotAllowed("an automation clip plays no notes"));
            }
            if c.sources.contains(&module) == on {
                return Ok(Cosmetic);
            }
            d.clips.update_where(
                |c| c.id == clip,
                |c| {
                    if on {
                        c.sources.insert(module);
                    } else {
                        c.sources.remove(&module);
                    }
                },
            );
            Structure
        }
        Op::SetClipAuto { clip, target } => {
            let c = d.clips.get(&clip).ok_or_else(|| nf("clip", clip))?;
            if let Some(t) = &target {
                if !own_target(d, c.track, t) {
                    return Err(OpError::NotAllowed(
                        "an automation clip drives its own track's gain, pan, a send, a macro or a module parameter",
                    ));
                }
                if c.audio.is_some() || d.inlet_cable(clip).is_some() || !c.sources.is_empty() {
                    return Err(OpError::NotAllowed("an automation clip plays no notes or audio"));
                }
            }
            if c.auto != target {
                d.auto_slots.retain(|_, s| *s != clip);
            }
            d.clips.get_mut(&clip).unwrap().auto = target;
            Structure
        }
        Op::SetAutoSlot { scene, target, clip } => {
            if !d.scenes.iter().any(|s| s.id == scene) {
                return Err(nf("scene", scene));
            }
            match clip {
                Some(c) => {
                    let cl = d.clips.get(&c).ok_or_else(|| nf("clip", c))?;
                    if cl.auto.as_ref() != Some(&target) {
                        return Err(OpError::NotAllowed("an automation slot holds a clip of its own parameter"));
                    }
                    d.auto_slots.insert((scene, target), c);
                }
                None => {
                    d.auto_slots.remove(&(scene, target));
                }
            }
            Structure
        }
        Op::AddLane { id, target } => {
            if d.lanes.contains_key(&id) {
                return Err(exists("lane", id));
            }
            if target == ParamTarget::Tempo {
                return Err(OpError::NotAllowed("there is one tempo lane"));
            }
            if d.lanes.values().any(|l| l.target == target) {
                return Err(OpError::NotAllowed("target already has a lane"));
            }
            if d.base_value(&target).is_none() {
                return Err(nf("automation target", format!("{target:?}")));
            }
            d.lanes.insert(id, Lane { id, target, points: Vector::new() });
            Structure
        }
        Op::SetLanePoints { id, mut points } => {
            let lane = d.lanes.get(&id).ok_or_else(|| nf("lane", id))?;
            for p in points.iter() {
                finite(p.value, "breakpoint value")?;
                if let Curve::Bend(b) = p.curve
                    && !(-1.0..=1.0).contains(&b)
                {
                    return Err(OpError::BadValue("bend is -1–1"));
                }
            }
            points.sort_by(|a, b| a.tick.cmp(&b.tick));
            let is_tempo = lane.target == ParamTarget::Tempo;
            d.lanes.get_mut(&id).unwrap().points = points;
            if is_tempo {
                d.tempo_map()?;
            }
            Structure
        }
        Op::RemoveLane { id } => {
            if id == d.tempo_lane {
                return Err(OpError::NotAllowed("the tempo lane stays"));
            }
            d.lanes.remove(&id).ok_or_else(|| nf("lane", id))?;
            Structure
        }
        Op::SetMeter { changes } => {
            let v: Vec<MeterChange> = changes.iter().copied().collect();
            sat_time::MeterMap::new(&v)?;
            d.meter = changes;
            Structure
        }
        Op::SetLoop { range } => {
            if range.end <= range.start {
                return Err(OpError::BadValue("loop end must be after start"));
            }
            d.loop_range = range;
            Structure
        }
        Op::SetKey { key } => {
            if key.root > 11 {
                return Err(OpError::BadValue("key root must be 0-11"));
            }
            d.key = key;
            // sources may follow the key, so recompile
            Structure
        }
        Op::SetGroove { groove } => {
            for v in groove.values.values() {
                finite(*v, "groove")?;
            }
            d.groove = groove;
            Structure
        }
        Op::SetNamedScale { slot, scale } => {
            match scale {
                Some(s) if s.key.root > 11 => return Err(OpError::BadValue("key root must be 0-11")),
                Some(s) => d.scales.insert(slot, s),
                None => d.scales.remove(&slot),
            };
            Structure
        }
        Op::SetNamedGroove { slot, groove } => {
            match groove {
                Some(g) => {
                    for v in g.groove.values.values() {
                        finite(*v, "groove")?;
                    }
                    d.grooves.insert(slot, g)
                }
                None => d.grooves.remove(&slot),
            };
            Structure
        }
        Op::SetLaunchQuant { quant } => {
            d.launch_quant = quant;
            Structure
        }
        Op::MapMidi { cc, target } => {
            match target {
                Some(t) => {
                    d.midi_map.retain(|_, v| *v != t);
                    d.midi_map.insert(cc, t);
                }
                None => {
                    d.midi_map.remove(&cc);
                }
            }
            Cosmetic
        }
        Op::SetSections { mut sections } => {
            sections.sort_by(|a, b| a.start.cmp(&b.start));
            for (i, x) in sections.iter().enumerate() {
                if x.length.0 <= 0 || x.start.0 < 0 {
                    return Err(OpError::BadValue("section start and length"));
                }
                if sections.get(i + 1).is_some_and(|n| n.start < x.end()) {
                    return Err(OpError::BadValue("sections overlap"));
                }
            }
            d.sections = sections;
            Cosmetic
        }
    })
}

fn check_span(start: Ticks, offset: Ticks, length: Ticks) -> Result<(), OpError> {
    if start.0 < 0 || offset.0 < 0 || length.0 <= 0 {
        return Err(OpError::BadValue("placement start, offset or length"));
    }
    Ok(())
}

impl Op {
    /// Adds a track with fresh ids for it and its grids.
    pub fn add_track(name: impl Into<String>, parent: Option<TrackId>, index: usize) -> (TrackId, Op) {
        let id = TrackId::new();
        let grids = NewZones { source: Some(ZoneId::new()), instrument: Some(ZoneId::new()), fx: ZoneId::new() };
        (id, Op::AddTrack { id, kind: TrackKind::Track, name: name.into(), color: Color(0), parent, index, grids })
    }

    /// Adds a group or return with fresh ids.
    pub fn add_bus(kind: TrackKind, name: impl Into<String>, parent: Option<TrackId>, index: usize) -> (TrackId, Op) {
        let id = TrackId::new();
        let grids = NewZones { source: None, instrument: None, fx: ZoneId::new() };
        (id, Op::AddTrack { id, kind, name: name.into(), color: Color(0), parent, index, grids })
    }
}
