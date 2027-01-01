//! The project document: one immutable value, cheap to clone.

use im::{OrdMap, Vector};
use sat_time::{MeterChange, MeterMap, TempoMap, TempoPoint, TempoRamp, Ticks, TimeError, TimeSig};
use serde::{Deserialize, Serialize};

use crate::id::*;
use crate::model::*;
use crate::shelf::Shelf;

/// Tempo of a new project.
pub const DEFAULT_BPM: f32 = 120.0;

/// A whole project.
///
/// Every table is a persistent map, so a clone shares almost everything with
/// the original: the UI can take a copy every frame, and undo keeps old
/// versions around for the price of the parts that changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    /// Project seed; generators derive theirs from it and the clip id.
    pub seed: u64,
    /// The master track.
    pub master: TrackId,
    /// The tempo lane on master.
    pub tempo_lane: LaneId,
    /// Time-signature changes on master.
    pub meter: Vector<MeterChange>,
    /// Top-level tracks, groups and returns in display order (master excluded).
    pub root: Vector<TrackId>,
    /// All track nodes.
    pub tracks: OrdMap<TrackId, Track>,
    /// All zones (a track patch's source, instrument and fx parts).
    #[serde(alias = "grids")]
    pub zones: OrdMap<ZoneId, Zone>,
    /// All modules.
    pub modules: Shelf<ModuleId, Module>,
    /// All cables.
    pub cables: OrdMap<CableId, Cable>,
    /// All clips.
    pub clips: Shelf<ClipId, Clip>,
    /// Patterns keyed by (source module, clip).
    #[serde(with = "entries")]
    pub patterns: OrdMap<(ModuleId, ClipId), Pattern>,
    /// Arrangement placements.
    pub placements: OrdMap<PlacementId, Placement>,
    /// Session scenes in order.
    pub scenes: Vector<Scene>,
    /// Session slots keyed by (scene, track).
    #[serde(with = "entries")]
    pub slots: OrdMap<(SceneId, TrackId), ClipId>,
    /// Automation lanes.
    pub lanes: OrdMap<LaneId, Lane>,
    /// Loop range.
    pub loop_range: LoopRange,
    /// The audio pool: sound files the project uses.
    #[serde(default)]
    pub audio: OrdMap<AudioId, AudioFile>,
    /// The song's scale (C major in projects saved before it existed). It
    /// changes no note by itself: modules pick it.
    #[serde(default)]
    pub key: Key,
    /// The song's groove, for modules to pick.
    #[serde(default, skip_serializing_if = "Groove::is_default")]
    pub groove: Groove,
    /// The scales saved under a name, by slot, for modules to pick.
    #[serde(default, skip_serializing_if = "OrdMap::is_empty")]
    pub scales: OrdMap<u8, NamedScale>,
    /// The grooves saved under a name, by slot, for modules to pick.
    #[serde(default, skip_serializing_if = "OrdMap::is_empty")]
    pub grooves: OrdMap<u8, NamedGroove>,
    /// Saved by a build that shared the project's scale and groove in the
    /// old way; converting the project as it loads clears it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub old_sharing: bool,
    /// Set while loading a project from before instruments were heard
    /// through their cables only, until `sat_modules::upgrade` plugs them in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub old_outs: bool,
    /// Song sections, sorted by start and never overlapping.
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub sections: Vector<Section>,
    /// How long launches in the clip launcher wait (a bar in projects saved
    /// before it existed).
    #[serde(default)]
    pub launch_quant: LaunchQuant,
    /// Automation clips in the launcher, keyed by (scene, parameter): each
    /// automated parameter has a row of slots under its track.
    #[serde(default, with = "entries", skip_serializing_if = "OrdMap::is_empty")]
    pub auto_slots: OrdMap<(SceneId, ParamTarget), ClipId>,
    /// Controller knobs mapped to the values they move (MIDI learn).
    #[serde(default, with = "entries", skip_serializing_if = "OrdMap::is_empty")]
    pub midi_map: OrdMap<MidiCc, ParamTarget>,
    /// Modulation routes (module outputs driving knobs).
    #[serde(default, skip_serializing_if = "OrdMap::is_empty")]
    pub mod_routes: OrdMap<ModRouteId, ModRoute>,
    /// Groups of modules shown as one card.
    #[serde(default, skip_serializing_if = "OrdMap::is_empty")]
    pub groups: OrdMap<GroupId, Group>,
    /// The curves notes play, by the id in [`Expr::curves`]. Ones no note
    /// uses any more are dropped when a project is opened.
    #[serde(default, skip_serializing_if = "OrdMap::is_empty")]
    pub curves: OrdMap<CurveId, NoteCurves>,
    /// Which performance of the song this is (see [`Performance`]); never saved.
    #[serde(skip)]
    pub take: Performance,
}

/// Which performance of the song plays: whatever rolls dice (a turing, a
/// random arp, notes with a chance) rolls others in every take. The app
/// starts a new one each time play starts, and a new lap each time the song
/// loops; in between, all that reads the document sees the same notes.
///
/// It is no part of the project: two documents that differ only here are
/// equal, and it is not saved.
#[derive(Debug, Clone, Copy, Default)]
pub struct Performance {
    /// The performance. 0, as projects load, is always the same one.
    pub play: u64,
    /// Times the song's loop has come round in it.
    pub lap: u64,
}

impl PartialEq for Performance {
    fn eq(&self, _: &Performance) -> bool {
        true
    }
}

impl Document {
    /// An empty project: master with one fx grid, a tempo lane at 120 bpm, 4/4.
    pub fn new(seed: u64) -> Document {
        Document::with_ids(seed, TrackId::new(), ZoneId::new(), LaneId::new())
    }

    /// Like [`Document::new`] with fixed ids, for tests and reproducible files.
    pub fn with_ids(seed: u64, master: TrackId, master_fx: ZoneId, tempo_lane: LaneId) -> Document {
        let master_track = Track {
            id: master,
            name: "master".into(),
            kind: TrackKind::Master,
            parent: None,
            children: Vector::new(),
            color: Color(0),
            mixer: Mixer::default(),
            sends: Vector::new(),
            source_zone: None,
            instrument_zone: None,
            fx_zones: Vector::unit(master_fx),
            armed: false,
            monitor: Monitor::Off,
            vca: None,
            panel: Vector::new(),
            panel_sizes: OrdMap::new(),
            frozen: None,
        };
        let fx = Zone::new(master_fx, master, ZoneKind::Fx);
        let tempo = Lane {
            id: tempo_lane,
            target: ParamTarget::Tempo,
            points: Vector::unit(Breakpoint { tick: Ticks::ZERO, value: DEFAULT_BPM, curve: Curve::Hold }),
        };
        Document {
            seed,
            master,
            tempo_lane,
            meter: Vector::unit(MeterChange { tick: Ticks::ZERO, sig: TimeSig::FOUR_FOUR }),
            root: Vector::new(),
            tracks: OrdMap::unit(master, master_track),
            zones: OrdMap::unit(master_fx, fx),
            modules: Shelf::new(),
            cables: OrdMap::new(),
            clips: Shelf::new(),
            patterns: OrdMap::new(),
            placements: OrdMap::new(),
            scenes: Vector::new(),
            slots: OrdMap::new(),
            lanes: OrdMap::unit(tempo_lane, tempo),
            loop_range: LoopRange { start: Ticks::ZERO, end: Ticks::quarters(16), enabled: false },
            audio: OrdMap::new(),
            key: Key::default(),
            groove: Groove::default(),
            scales: OrdMap::new(),
            grooves: OrdMap::new(),
            old_sharing: false,
            old_outs: false,
            sections: Vector::new(),
            launch_quant: LaunchQuant::Bar,
            auto_slots: OrdMap::new(),
            midi_map: OrdMap::new(),
            mod_routes: OrdMap::new(),
            groups: OrdMap::new(),
            curves: OrdMap::new(),
            take: Performance::default(),
        }
    }

    /// The curves a note with expressions `e` plays, if it has any.
    pub fn curves_of(&self, e: &Expr) -> Option<&NoteCurves> {
        self.curves.get(&e.curves?)
    }

    /// Drops the curves no note uses. Undo could bring such a note back, so
    /// this is only for a document with no history yet.
    pub(crate) fn drop_unused_curves(&mut self) {
        if self.curves.is_empty() {
            return;
        }
        let used: im::OrdSet<CurveId> = self
            .patterns
            .values()
            .flat_map(|p| {
                let notes = p.notes.iter().chain(&p.overrides.added).map(|n| n.expr.curves);
                notes.chain(p.steps.iter().map(|s| s.expr.curves))
            })
            .flatten()
            .collect();
        self.curves = std::mem::take(&mut self.curves).into_iter().filter(|(id, _)| used.contains(id)).collect();
    }

    /// The group `module` is in.
    pub fn group_of(&self, module: ModuleId) -> Option<&Group> {
        self.groups.values().find(|g| g.members.contains(&module))
    }

    /// The master track.
    pub fn master_track(&self) -> &Track {
        &self.tracks[&self.master]
    }

    /// The children of `parent` (`None` = top level), in order.
    pub fn children_of(&self, parent: Option<TrackId>) -> &Vector<TrackId> {
        match parent {
            None => &self.root,
            Some(p) => &self.tracks[&p].children,
        }
    }

    /// Every track node in display order, depth first, master last.
    pub fn tracks_in_order(&self) -> Vec<TrackId> {
        fn walk(d: &Document, ids: &Vector<TrackId>, out: &mut Vec<TrackId>) {
            for id in ids {
                out.push(*id);
                walk(d, &d.tracks[id].children, out);
            }
        }
        let mut out = Vec::with_capacity(self.tracks.len());
        walk(self, &self.root, &mut out);
        out.push(self.master);
        out
    }

    /// Whether `node` is `ancestor` or sits somewhere under it.
    pub fn is_within(&self, node: TrackId, ancestor: TrackId) -> bool {
        let mut cur = Some(node);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.tracks.get(&c).and_then(|t| t.parent);
        }
        false
    }

    /// The modules on a grid.
    pub fn modules_on(&self, grid: ZoneId) -> impl Iterator<Item = &Module> {
        self.modules.values().filter(move |m| m.zone == grid)
    }

    /// The cables on a grid.
    pub fn cables_on(&self, grid: ZoneId) -> impl Iterator<Item = &Cable> {
        self.cables.values().filter(move |c| c.zone == grid)
    }

    /// Whether a signal may run from zone `from` to zone `to`: within one
    /// zone, or forward on one track: source zone to instrument zone,
    /// instrument zone to its (first) fx zone (see [`Document::backward`]
    /// for the way back).
    pub fn forward(&self, from: ZoneId, to: ZoneId) -> bool {
        if from == to {
            return true;
        }
        let (Some(a), Some(b)) = (self.zones.get(&from), self.zones.get(&to)) else { return false };
        let Some(t) = self.tracks.get(&a.track) else { return false };
        a.track == b.track
            && match (a.kind, b.kind) {
                (ZoneKind::Source, ZoneKind::Instrument) => true,
                (ZoneKind::Instrument, ZoneKind::Fx) => t.fx_zones.front() == Some(&to),
                _ => false,
            }
    }

    /// Whether a cable may run back from zone `from` to zone `to`: from a
    /// track's (first) fx zone to its instrument zone. Such a cable arrives
    /// one internal block (64 samples) late.
    pub fn backward(&self, from: ZoneId, to: ZoneId) -> bool {
        let (Some(a), Some(b)) = (self.zones.get(&from), self.zones.get(&to)) else { return false };
        let Some(t) = self.tracks.get(&a.track) else { return false };
        a.track == b.track
            && a.kind == ZoneKind::Fx
            && b.kind == ZoneKind::Instrument
            && t.fx_zones.front() == Some(&from)
    }

    /// Whether a modulation route may run from zone `from` to zone `to`:
    /// [`Document::forward`], or from a track's instrument zone back to its
    /// source zone (moving a note generator's knob live, read as each note
    /// starts).
    pub fn route_reaches(&self, from: ZoneId, to: ZoneId) -> bool {
        self.forward(from, to)
            || match (self.zones.get(&from), self.zones.get(&to)) {
                (Some(a), Some(b)) => {
                    a.track == b.track && a.kind == ZoneKind::Instrument && b.kind == ZoneKind::Source
                }
                _ => false,
            }
    }

    /// The modulation routes on a zone.
    pub fn routes_on(&self, zone: ZoneId) -> impl Iterator<Item = &ModRoute> {
        self.mod_routes.values().filter(move |r| r.zone == zone)
    }

    /// The routes moving any knob of a module.
    pub fn routes_to_module(&self, module: ModuleId) -> impl Iterator<Item = &ModRoute> {
        self.mod_routes.values().filter(move |r| r.module == module)
    }

    /// The routes moving one knob.
    pub fn routes_to<'a>(&'a self, module: ModuleId, param: &'a str) -> impl Iterator<Item = &'a ModRoute> {
        self.mod_routes.values().filter(move |r| r.module == module && r.param == param)
    }

    /// The note and audio clips on a track (not its automation clips).
    pub fn clips_on(&self, track: TrackId) -> impl Iterator<Item = &Clip> {
        self.clips.values().filter(move |c| c.track == track && c.auto.is_none())
    }

    /// Every clip on a track, automation clips included.
    pub fn all_clips_on(&self, track: TrackId) -> impl Iterator<Item = &Clip> {
        self.clips.values().filter(move |c| c.track == track)
    }

    /// The automation clips driving `target`.
    pub fn auto_clips<'a>(&'a self, target: &'a ParamTarget) -> impl Iterator<Item = &'a Clip> + 'a {
        self.clips.values().filter(move |c| c.auto.as_ref() == Some(target))
    }

    /// The track that owns an automatable parameter: a gain's or pan's
    /// track, or the track of a macro's grid or a module's grid.
    pub fn target_track(&self, target: &ParamTarget) -> Option<TrackId> {
        match target {
            ParamTarget::Gain(t) | ParamTarget::Pan(t) => Some(*t),
            ParamTarget::Module { module, .. } => {
                self.modules.get(module).and_then(|m| self.zones.get(&m.zone)).map(|g| g.track)
            }
            ParamTarget::Macro { zone: grid, .. } => self.zones.get(grid).map(|g| g.track),
            ParamTarget::SendLevel { track, .. } => Some(*track),
            ParamTarget::Tempo => None,
        }
    }

    /// The cable feeding a clip's dock inlet, if it is wired.
    pub fn inlet_cable(&self, clip: ClipId) -> Option<&Cable> {
        self.cables.values().find(|c| c.to == Endpoint::Inlet(clip))
    }

    /// The modules of `track`'s source zone whose notes feed its instrument:
    /// cabled into a `notes` input of its instrument zone, in cable order.
    pub fn note_feeds(&self, track: TrackId) -> Vec<ModuleId> {
        let Some(t) = self.tracks.get(&track) else { return Vec::new() };
        let (Some(src), Some(ins)) = (t.source_zone, t.instrument_zone) else { return Vec::new() };
        let mut out: Vec<ModuleId> = Vec::new();
        for k in self.cables_on(ins) {
            if let Endpoint::Port(p) = &k.to
                && p.port == "notes"
                && self.modules.get(&k.from.module).is_some_and(|m| m.zone == src)
                && !out.contains(&k.from.module)
            {
                out.push(k.from.module);
            }
        }
        out
    }

    /// The sources a clip plays: those feeding its track's instrument that
    /// are on in the clip.
    pub fn clip_sources(&self, clip: ClipId) -> Vec<ModuleId> {
        let Some(c) = self.clips.get(&clip) else { return Vec::new() };
        self.note_feeds(c.track).into_iter().filter(|m| c.sources.contains(m)).collect()
    }

    /// The pattern a source module plays for a clip.
    pub fn pattern(&self, module: ModuleId, clip: ClipId) -> Option<&Pattern> {
        self.patterns.get(&(module, clip))
    }

    /// The base value of a parameter (no snapshot, automation or modulation).
    pub fn base_value(&self, target: &ParamTarget) -> Option<f32> {
        match target {
            ParamTarget::Module { module, param } => self.modules.get(module)?.params.get(param).copied(),
            ParamTarget::Macro { zone: grid, index } => self.zones.get(grid)?.macros.get(*index as usize).copied(),
            ParamTarget::Gain(t) => Some(self.tracks.get(t)?.mixer.gain_db),
            ParamTarget::Pan(t) => Some(self.tracks.get(t)?.mixer.pan),
            ParamTarget::SendLevel { track, target } => {
                self.tracks.get(track)?.sends.iter().find(|s| s.target == *target).map(|s| s.level_db)
            }
            ParamTarget::Tempo => self.tempo_lane().points.front().map(|p| p.value),
        }
    }

    /// The tempo lane.
    pub fn tempo_lane(&self) -> &Lane {
        &self.lanes[&self.tempo_lane]
    }

    /// Compiles master's tempo lane into a tempo map.
    pub fn tempo_map(&self) -> Result<TempoMap, TimeError> {
        let pts: Vec<TempoPoint> = self
            .tempo_lane()
            .points
            .iter()
            .map(|p| TempoPoint {
                tick: p.tick,
                bpm: p.value as f64,
                ramp: match p.curve {
                    Curve::Hold => TempoRamp::Step,
                    Curve::Linear | Curve::Bend(_) => TempoRamp::Linear,
                },
            })
            .collect();
        TempoMap::new(&pts)
    }

    /// Compiles master's time-signature changes into a meter map.
    pub fn meter_map(&self) -> Result<MeterMap, TimeError> {
        let v: Vec<MeterChange> = self.meter.iter().copied().collect();
        MeterMap::new(&v)
    }
}
