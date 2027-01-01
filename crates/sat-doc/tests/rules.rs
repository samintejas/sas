//! The product rules from the architecture doc, as tests.

use im::{OrdMap, Vector};
use sat_doc::sat_time::{MeterChange, Ticks, TimeSig};
use sat_doc::*;

struct Fx {
    h: History,
    track: TrackId,
    src: ZoneId,
    seq: ModuleId,
    clip: ClipId,
    cable: CableId,
}

fn note(start: i64, pitch: u8) -> Note {
    Note {
        start: Ticks::sixteenths(start),
        len: Ticks::sixteenths(1),
        pitch,
        velocity: 0.8,
        chance: 1.0,
        expr: sat_doc::Expr::NONE,
    }
}

/// A project with one track, a step sequencer on its source grid wired into
/// one clip, and a pattern in that clip.
fn fixture() -> Fx {
    let mut h = History::new(Document::new(7), 100);
    let (track, op) = Op::add_track("bass", None, 0);
    h.apply("add track", [op]).unwrap();
    let src = h.doc().tracks[&track].source_zone.unwrap();
    let seq = ModuleId::new();
    let clip = ClipId::new();
    let cable = CableId::new();
    h.apply(
        "build",
        [
            Op::AddModule {
                id: seq,
                grid: src,
                kind: "step_seq".into(),
                name: "steps".into(),
                params: OrdMap::new(),
                pos: (0.0, 0.0),
            },
            Op::AddClip {
                id: clip,
                track,
                name: "bass a".into(),
                color: Color(3),
                length: Ticks::quarters(4),
                looped: true,
                seed: 1,
            },
            Op::Connect { id: cable, from: PortRef::new(seq, "notes"), to: Endpoint::Inlet(clip) },
            Op::WritePattern { module: seq, clip, notes: Vector::from(vec![note(4, 40), note(0, 36)]) },
        ],
    )
    .unwrap();
    Fx { h, track, src, seq, clip, cable }
}

#[test]
fn a_track_owns_source_instrument_and_fx_grids() {
    let f = fixture();
    let t = &f.h.doc().tracks[&f.track];
    let kinds: Vec<ZoneKind> = [t.source_zone.unwrap(), t.instrument_zone.unwrap(), t.fx_zones[0]]
        .iter()
        .map(|g| f.h.doc().zones[g].kind)
        .collect();
    assert_eq!(kinds, [ZoneKind::Source, ZoneKind::Instrument, ZoneKind::Fx]);
}

#[test]
fn patterns_are_sorted_and_keyed_by_module_and_clip() {
    let f = fixture();
    let p = f.h.doc().pattern(f.seq, f.clip).unwrap();
    assert_eq!(p.notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [36, 40]);
}

#[test]
fn one_inlet_is_one_clip() {
    let mut f = fixture();
    let other = ModuleId::new();
    let err =
        f.h.apply(
            "second feed",
            [
                Op::AddModule {
                    id: other,
                    grid: f.src,
                    kind: "euclid".into(),
                    name: "e".into(),
                    params: OrdMap::new(),
                    pos: (1.0, 0.0),
                },
                Op::Connect { id: CableId::new(), from: PortRef::new(other, "notes"), to: Endpoint::Inlet(f.clip) },
            ],
        )
        .unwrap_err();
    assert_eq!(err, OpError::InletTaken);
    // the whole transaction was refused, including the module
    assert!(!f.h.doc().modules.contains_key(&other));
}

#[test]
fn a_copy_is_a_second_wire_from_the_same_path() {
    let mut f = fixture();
    let copy = ClipId::new();
    let modules_before = f.h.doc().modules.len();
    f.h.apply("duplicate", [Op::DuplicateClip { src: f.clip, id: copy, cable: Some(CableId::new()) }]).unwrap();
    let d = f.h.doc();
    // the patch is not duplicated
    assert_eq!(d.modules.len(), modules_before);
    // the pattern is
    assert_eq!(d.pattern(f.seq, copy), d.pattern(f.seq, f.clip));
    // and the new inlet is fed from the same port
    assert_eq!(d.inlet_cable(copy).unwrap().from, d.cables[&f.cable].from);
    // editing the copy does not touch the original
    let mut f2 = f;
    f2.h.apply("edit copy", [Op::WritePattern { module: f2.seq, clip: copy, notes: Vector::new() }]).unwrap();
    assert_eq!(f2.h.doc().pattern(f2.seq, f2.clip).unwrap().notes.len(), 2);
}

#[test]
fn session_and_arrange_share_the_clip() {
    let mut f = fixture();
    let scene = SceneId::new();
    let pl = PlacementId::new();
    f.h.apply(
        "place",
        [
            Op::AddScene { id: scene, name: "1".into(), index: 0 },
            Op::SetSlot { scene, track: f.track, clip: Some(f.clip) },
            Op::AddPlacement {
                id: pl,
                clip: f.clip,
                start: Ticks::ZERO,
                offset: Ticks::ZERO,
                length: Ticks::quarters(8),
            },
        ],
    )
    .unwrap();
    assert_eq!(f.h.doc().slots[&(scene, f.track)], f.h.doc().placements[&pl].clip);
    // removing the clip empties both
    f.h.apply("remove clip", [Op::RemoveClip { id: f.clip }]).unwrap();
    let d = f.h.doc();
    assert!(d.slots.is_empty() && d.placements.is_empty() && d.patterns.is_empty() && d.cables.is_empty());
}

#[test]
fn groups_nest_and_cannot_contain_themselves() {
    let mut h = History::new(Document::new(0), 10);
    let (g1, a) = Op::add_bus(TrackKind::Group, "drums", None, 0);
    let (g2, b) = Op::add_bus(TrackKind::Group, "tops", Some(g1), 0);
    let (t, c) = Op::add_track("hat", Some(g2), 0);
    h.apply("tree", [a, b, c]).unwrap();
    assert_eq!(h.doc().tracks_in_order(), vec![g1, g2, t, h.doc().master]);
    assert_eq!(h.apply("cycle", [Op::MoveTrack { id: g1, parent: Some(g2), index: 0 }]).unwrap_err(), OpError::Cycle);
    // removing the outer group removes everything under it
    h.apply("rm", [Op::RemoveTrack { id: g1 }]).unwrap();
    assert_eq!(h.doc().tracks.len(), 1);
    assert_eq!(h.doc().zones.len(), 1);
}

#[test]
fn sends_go_to_returns_and_vanish_with_them() {
    let mut f = fixture();
    let (ret, op) = Op::add_bus(TrackKind::Return, "verb", None, 1);
    f.h.apply("return", [op]).unwrap();
    f.h.apply("send", [Op::AddSend { track: f.track, target: ret, level_db: -6.0, pre_fader: false }]).unwrap();
    let ch = f
        .h
        .apply("lvl", [Op::SetValue { target: ParamTarget::SendLevel { track: f.track, target: ret }, value: -3.0 }])
        .unwrap();
    assert!(!ch.is_structural());
    f.h.apply("rm", [Op::RemoveTrack { id: ret }]).unwrap();
    assert!(f.h.doc().tracks[&f.track].sends.is_empty());
    let err =
        f.h.apply("bad", [Op::AddSend { track: f.track, target: f.track, level_db: 0.0, pre_fader: false }])
            .unwrap_err();
    assert_eq!(err, OpError::NotAllowed("sends go to returns"));
}

#[test]
fn a_vca_takes_tracks_and_lets_them_go_with_it() {
    let mut f = fixture();
    let (v, op) = Op::add_bus(TrackKind::Vca, "vca", None, 1);
    f.h.apply("vca", [op]).unwrap();
    assert!(f.h.doc().tracks[&v].fx_zones.is_empty(), "no audio, no patch");
    f.h.apply("on", [Op::SetVca { id: f.track, vca: Some(v) }]).unwrap();
    assert_eq!(f.h.doc().tracks[&f.track].vca, Some(v));
    let json = serde_json::to_string(f.h.doc()).unwrap();
    assert_eq!(serde_json::from_str::<Document>(&json).unwrap(), *f.h.doc());
    let master = f.h.doc().master;
    for bad in [
        Op::SetVca { id: v, vca: Some(v) },
        Op::SetVca { id: master, vca: Some(v) },
        Op::SetVca { id: f.track, vca: Some(master) },
        Op::AddSend { track: v, target: v, level_db: 0.0, pre_fader: false },
        Op::AddFxZone { id: ZoneId::new(), track: v, index: 0 },
        Op::SetTrackFlag { id: v, flag: TrackFlag::Arm, on: true },
    ] {
        assert!(f.h.apply("bad", [bad.clone()]).is_err(), "{bad:?}");
    }
    f.h.apply("rm", [Op::RemoveTrack { id: v }]).unwrap();
    assert_eq!(f.h.doc().tracks[&f.track].vca, None);
}

#[test]
fn value_changes_are_not_structural() {
    let mut f = fixture();
    let tx = f.h.apply("knob", [Op::SetValue { target: ParamTarget::Gain(f.track), value: -4.5 }]).unwrap();
    assert_eq!(tx.changes, vec![Change::Value { target: ParamTarget::Gain(f.track), value: -4.5 }]);
    assert!(!tx.is_structural());
    let tx = f.h.apply("wire", [Op::Disconnect { id: f.cable }]).unwrap();
    assert!(tx.is_structural());
}

#[test]
fn snapshot_lives_in_the_clip() {
    let mut f = fixture();
    let grid = f.src;
    f.h.apply(
        "snap",
        [Op::SetSnapshot { clip: f.clip, target: ParamTarget::Macro { zone: grid, index: 2 }, value: Some(0.25) }],
    )
    .unwrap();
    assert_eq!(f.h.doc().clips[&f.clip].snapshot[&ParamTarget::Macro { zone: grid, index: 2 }], 0.25);
    let err = f.h.apply(
        "bad",
        [Op::SetSnapshot { clip: f.clip, target: ParamTarget::Macro { zone: grid, index: 2 }, value: Some(2.0) }],
    );
    assert!(err.is_err());
}

#[test]
fn clips_carry_envelopes_for_their_own_tracks_gain_and_pan() {
    let mut f = fixture();
    let pt = |tick: i64, value: f32| Breakpoint { tick: Ticks(tick), value, curve: Curve::Linear };
    let pan = ParamTarget::Pan(f.track);
    // points come back sorted
    f.h.apply(
        "env",
        [Op::SetClipEnvelope {
            clip: f.clip,
            target: pan.clone(),
            points: Vector::from(vec![pt(480, 0.5), pt(0, -0.5)]),
        }],
    )
    .unwrap();
    let got: Vec<i64> = f.h.doc().clips[&f.clip].envelopes[&pan].iter().map(|p| p.tick.0).collect();
    assert_eq!(got, vec![0, 480]);
    // out of range, past the clip, or another track's target: refused
    let len = f.h.doc().clips[&f.clip].length.0;
    for (target, points) in [
        (pan.clone(), vec![pt(0, 2.0)]),
        (pan.clone(), vec![pt(len + 1, 0.0)]),
        (ParamTarget::Gain(TrackId::new()), vec![pt(0, 0.0)]),
    ] {
        assert!(
            f.h.apply("bad", [Op::SetClipEnvelope { clip: f.clip, target, points: Vector::from(points) }]).is_err()
        );
    }
    // no points removes it
    f.h.apply("clear", [Op::SetClipEnvelope { clip: f.clip, target: pan, points: Vector::new() }]).unwrap();
    assert!(f.h.doc().clips[&f.clip].envelopes.is_empty());
    // its own grids' macros and module parameters too (CC lanes); not another track's
    let grid = f.h.doc().tracks[&f.track].source_zone.unwrap();
    let mac = ParamTarget::Macro { zone: grid, index: 0 };
    f.h.apply("cc", [Op::SetClipEnvelope { clip: f.clip, target: mac, points: Vector::from(vec![pt(0, 0.5)]) }])
        .unwrap();
    let (other, op) = Op::add_track("keys", None, 1);
    f.h.apply("add track", [op]).unwrap();
    let theirs = ParamTarget::Macro { zone: f.h.doc().tracks[&other].source_zone.unwrap(), index: 0 };
    assert!(
        f.h.apply(
            "bad",
            [Op::SetClipEnvelope { clip: f.clip, target: theirs, points: Vector::from(vec![pt(0, 0.5)]) }]
        )
        .is_err()
    );
}

#[test]
fn tempo_lives_on_master() {
    let mut h = History::new(Document::new(0), 10);
    let lane = h.doc().tempo_lane;
    assert_eq!(h.doc().tempo_map().unwrap().bpm_at(Ticks::ZERO), 120.0);
    let pts = Vector::from(vec![
        Breakpoint { tick: Ticks::quarters(4), value: 90.0, curve: Curve::Hold },
        Breakpoint { tick: Ticks::ZERO, value: 140.0, curve: Curve::Hold },
    ]);
    h.apply("tempo", [Op::SetLanePoints { id: lane, points: pts }]).unwrap();
    let m = h.doc().tempo_map().unwrap();
    assert_eq!(m.bpm_at(Ticks::quarters(5)), 90.0);
    // a tempo lane that does not start at 0 is refused
    let bad = Vector::unit(Breakpoint { tick: Ticks(5), value: 100.0, curve: Curve::Hold });
    assert!(h.apply("bad", [Op::SetLanePoints { id: lane, points: bad }]).is_err());
    assert_eq!(h.apply("rm", [Op::RemoveLane { id: lane }]).unwrap_err(), OpError::NotAllowed("the tempo lane stays"));
    // meter
    let ch = Vector::from(vec![
        MeterChange { tick: Ticks::ZERO, sig: TimeSig::FOUR_FOUR },
        MeterChange { tick: Ticks(3840), sig: TimeSig { num: 3, den: 4 } },
    ]);
    h.apply("meter", [Op::SetMeter { changes: ch }]).unwrap();
    assert_eq!(h.doc().meter_map().unwrap().bar_start(2), Ticks(3840 + 2880));
}

#[test]
fn a_gesture_is_one_undo_step() {
    let mut f = fixture();
    let before = f.h.doc().clone();
    f.h.begin_gesture("drag fader");
    for i in 0..10 {
        f.h.apply("fader", [Op::SetValue { target: ParamTarget::Gain(f.track), value: -(i as f32) }]).unwrap();
    }
    f.h.end_gesture();
    assert_eq!(f.h.undo_label(), Some("drag fader"));
    f.h.undo();
    assert_eq!(f.h.doc(), &before);
    f.h.redo();
    assert_eq!(f.h.doc().tracks[&f.track].mixer.gain_db, -9.0);
}

#[test]
fn removing_a_module_cleans_up() {
    let mut f = fixture();
    let lane = LaneId::new();
    let target = ParamTarget::Module { module: f.seq, param: "rate".into() };
    f.h.apply(
        "auto",
        [
            Op::SetValue { target: target.clone(), value: 0.5 },
            Op::AddLane { id: lane, target: target.clone() },
            Op::SetSnapshot { clip: f.clip, target, value: Some(0.1) },
        ],
    )
    .unwrap();
    f.h.apply("rm", [Op::RemoveModule { id: f.seq }]).unwrap();
    let d = f.h.doc();
    assert!(d.cables.is_empty() && d.patterns.is_empty() && !d.lanes.contains_key(&lane));
    assert!(d.clips[&f.clip].snapshot.is_empty());
}

#[test]
fn bundle_round_trip() {
    let f = fixture();
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("song.signals");
    file::save_bundle(&bundle, f.h.doc()).unwrap();
    for sub in file::BUNDLE_DIRS {
        assert!(bundle.join(sub).is_dir());
    }
    assert_eq!(&file::load_bundle(&bundle).unwrap(), f.h.doc());
    for i in 0..5 {
        file::write_backup(&bundle, f.h.doc(), &format!("2026112{i}"), 3).unwrap();
    }
    assert_eq!(std::fs::read_dir(bundle.join("backups")).unwrap().count(), 3);
}

#[test]
fn rejects_newer_schema_and_foreign_files() {
    let newer = serde_json::json!({"format": "signals-project", "schema": 999, "doc": {}});
    let bytes = zstd_bytes(&newer);
    assert!(matches!(file::from_bytes(&bytes), Err(file::FileError::TooNew(999))));
    let other = serde_json::json!({"format": "nope", "schema": 1, "doc": {}});
    assert!(matches!(file::from_bytes(&zstd_bytes(&other)), Err(file::FileError::NotAProject)));
}

fn zstd_bytes(v: &serde_json::Value) -> Vec<u8> {
    zstd::encode_all(&serde_json::to_vec(v).unwrap()[..], 1).unwrap()
}

#[test]
fn macros_bind_parameters_on_their_own_grid() {
    let mut f = fixture();
    let ins = f.h.doc().tracks[&f.track].instrument_zone.unwrap();
    let synth = ModuleId::new();
    let add = Op::AddModule {
        id: synth,
        grid: ins,
        kind: "vco".into(),
        name: "vco".into(),
        params: OrdMap::new(),
        pos: (0.0, 0.0),
    };
    f.h.apply("synth", [add]).unwrap();
    let bind = |module, lo, hi| MacroBind { module, param: "tune".into(), lo, hi };
    let slot = |b: MacroBind| Some(MacroSlot { name: "pitch".into(), binds: Vector::unit(b) });
    // a macro drives modules on its own grid only, over knob positions 0–1
    let other = f.h.apply("bad", [Op::SetMacroSlot { grid: f.src, index: 0, slot: slot(bind(synth, 0.0, 1.0)) }]);
    assert!(other.is_err());
    let range = f.h.apply("bad", [Op::SetMacroSlot { grid: ins, index: 0, slot: slot(bind(synth, 0.0, 2.0)) }]);
    assert!(range.is_err());
    let index = f.h.apply("bad", [Op::SetMacroSlot { grid: ins, index: 16, slot: slot(bind(synth, 0.0, 1.0)) }]);
    assert!(index.is_err());
    f.h.apply("map", [Op::SetMacroSlot { grid: ins, index: 2, slot: slot(bind(synth, 0.25, 0.75)) }]).unwrap();
    assert_eq!(f.h.doc().zones[&ins].slots[&2].name, "pitch");
    // saved and loaded
    let back = file::from_bytes(&file::to_bytes(f.h.doc()).unwrap()).unwrap();
    assert_eq!(back.zones[&ins].slots, f.h.doc().zones[&ins].slots);
    // removing the module leaves the macro with nothing to drive; undo brings it back
    f.h.apply("rm", [Op::RemoveModule { id: synth }]).unwrap();
    assert!(f.h.doc().zones[&ins].slots[&2].binds.is_empty());
    f.h.undo();
    assert_eq!(f.h.doc().zones[&ins].slots[&2].binds.len(), 1);
    f.h.apply("clear", [Op::SetMacroSlot { grid: ins, index: 2, slot: None }]).unwrap();
    assert!(f.h.doc().zones[&ins].slots.is_empty());
}

#[test]
fn automation_clips_drive_one_parameter_and_sit_in_its_lane_slots() {
    let mut f = fixture();
    let gain = ParamTarget::Gain(f.track);
    let scene = SceneId::new();
    let auto = ClipId::new();
    f.h.apply(
        "auto",
        [
            Op::AddScene { id: scene, name: "a".into(), index: 0 },
            Op::AddClip {
                id: auto,
                track: f.track,
                name: "riser".into(),
                color: Color(1),
                length: Ticks::quarters(16),
                looped: true,
                seed: 1,
            },
            Op::SetClipAuto { clip: auto, target: Some(gain.clone()) },
            Op::SetAutoSlot { scene, target: gain.clone(), clip: Some(auto) },
        ],
    )
    .unwrap();
    let d = f.h.doc();
    assert!(d.clips[&auto].is_auto());
    assert!(!d.clips_on(f.track).any(|c| c.id == auto), "not one of the track's note clips");
    assert_eq!(d.all_clips_on(f.track).count(), 2);
    assert_eq!(d.auto_slots.get(&(scene, gain.clone())), Some(&auto));
    // a wired clip cannot drive automation, nor another track's parameter,
    // and a slot holds only its own parameter's clips
    let refuse = |h: &mut History, op: Op| assert!(h.apply("x", [op]).is_err());
    refuse(&mut f.h, Op::SetClipAuto { clip: f.clip, target: Some(gain.clone()) });
    refuse(&mut f.h, Op::SetClipAuto { clip: auto, target: Some(ParamTarget::Tempo) });
    refuse(&mut f.h, Op::SetAutoSlot { scene, target: ParamTarget::Pan(f.track), clip: Some(auto) });
    refuse(&mut f.h, Op::Connect { id: CableId::new(), from: PortRef::new(f.seq, "notes"), to: Endpoint::Inlet(auto) });
    // saved and loaded, it is the same
    let json = serde_json::to_string(f.h.doc()).unwrap();
    let back: Document = serde_json::from_str(&json).unwrap();
    assert_eq!(&back, f.h.doc());
    // a plain clip again empties its slots; removing the scene or clip does too
    let mut h2 = History::new(f.h.doc().clone(), 10);
    h2.apply("plain", [Op::SetClipAuto { clip: auto, target: None }]).unwrap();
    assert!(h2.doc().auto_slots.is_empty());
    let mut h3 = History::new(f.h.doc().clone(), 10);
    h3.apply("rm", [Op::RemoveScene { id: scene }]).unwrap();
    assert!(h3.doc().auto_slots.is_empty());
    f.h.apply("rm", [Op::RemoveClip { id: auto }]).unwrap();
    assert!(f.h.doc().auto_slots.is_empty());
}

#[test]
fn projects_saved_before_automation_clips_still_load() {
    let f = fixture();
    let mut v = serde_json::to_value(f.h.doc()).unwrap();
    // an older file has neither field
    v.as_object_mut().unwrap().remove("auto_slots");
    for c in v["clips"].as_object_mut().unwrap().values_mut() {
        c.as_object_mut().unwrap().remove("auto");
    }
    let d: Document = serde_json::from_value(v).unwrap();
    assert_eq!(&d, f.h.doc());
    assert!(d.clips.values().all(|c| !c.is_auto()));
}

#[test]
fn removing_a_module_removes_the_automation_clips_driving_it() {
    let mut f = fixture();
    let ins = f.h.doc().tracks[&f.track].instrument_zone.unwrap();
    let m = ModuleId::new();
    let target = ParamTarget::Module { module: m, param: "cutoff".into() };
    let auto = ClipId::new();
    let mut params = OrdMap::new();
    params.insert("cutoff".to_string(), 0.5);
    f.h.apply(
        "auto",
        [
            Op::AddModule { id: m, grid: ins, kind: "filter".into(), name: "f".into(), params, pos: (0.0, 0.0) },
            Op::AddClip {
                id: auto,
                track: f.track,
                name: "sweep".into(),
                color: Color(1),
                length: Ticks::quarters(4),
                looped: true,
                seed: 1,
            },
            Op::SetClipAuto { clip: auto, target: Some(target) },
        ],
    )
    .unwrap();
    f.h.apply("rm", [Op::RemoveModule { id: m }]).unwrap();
    assert!(!f.h.doc().clips.contains_key(&auto));
}

#[test]
fn a_knob_maps_to_one_value_and_is_saved() {
    let mut f = fixture();
    let a = MidiCc { channel: 0, cc: 21 };
    let b = MidiCc { channel: 0, cc: 22 };
    let gain = ParamTarget::Gain(f.track);
    let rate = ParamTarget::Module { module: f.seq, param: "rate".into() };
    f.h.apply("learn", [Op::MapMidi { cc: a, target: Some(gain.clone()) }]).unwrap();
    f.h.apply("learn", [Op::MapMidi { cc: b, target: Some(rate.clone()) }]).unwrap();
    assert_eq!(f.h.doc().midi_map.len(), 2);
    // learning the gain on another knob moves it there
    f.h.apply("learn", [Op::MapMidi { cc: b, target: Some(gain.clone()) }]).unwrap();
    assert_eq!(f.h.doc().midi_map.get(&b), Some(&gain));
    assert!(!f.h.doc().midi_map.contains_key(&a));
    f.h.apply("learn", [Op::MapMidi { cc: a, target: Some(rate) }]).unwrap();
    let bytes = file::to_bytes(f.h.doc()).unwrap();
    assert_eq!(file::from_bytes(&bytes).unwrap().midi_map, f.h.doc().midi_map);
    // removing what a knob moves forgets the knob
    f.h.apply("rm", [Op::RemoveModule { id: f.seq }]).unwrap();
    assert!(!f.h.doc().midi_map.contains_key(&a));
    f.h.apply("unmap", [Op::MapMidi { cc: b, target: None }]).unwrap();
    assert!(f.h.doc().midi_map.is_empty());
}

#[test]
fn modulation_routes_stay_on_one_zone_and_go_with_their_modules() {
    let mut f = fixture();
    let ins = f.h.doc().tracks[&f.track].instrument_zone.unwrap();
    let (lfo, vco) = (ModuleId::new(), ModuleId::new());
    let add = |id, kind: &str, grid| Op::AddModule {
        id,
        grid,
        kind: kind.into(),
        name: kind.into(),
        params: OrdMap::new(),
        pos: (0.0, 0.0),
    };
    f.h.apply("mods", [add(lfo, "lfo", ins), add(vco, "vco", ins)]).unwrap();
    let id = ModRouteId::new();
    let route = |zone, depth| ModRoute::new(id, zone, PortRef::new(lfo, "out"), vco, "tune", depth);
    assert!(f.h.apply("bad", [Op::SetModRoute { id, route: Some(route(f.src, 0.5)) }]).is_err());
    assert!(f.h.apply("bad", [Op::SetModRoute { id, route: Some(route(ins, 1.5)) }]).is_err());
    f.h.apply("route", [Op::SetModRoute { id, route: Some(route(ins, 0.5)) }]).unwrap();
    // a second route from the same output to the same knob is refused
    let twin = ModRouteId::new();
    let dup = ModRoute { id: twin, ..route(ins, 0.2) };
    assert!(f.h.apply("dup", [Op::SetModRoute { id: twin, route: Some(dup) }]).is_err());
    // changing the depth keeps the id
    f.h.apply("depth", [Op::SetModRoute { id, route: Some(route(ins, -0.25)) }]).unwrap();
    assert_eq!(f.h.doc().routes_to(vco, "tune").map(|r| r.depth).collect::<Vec<_>>(), [-0.25]);
    let back = file::from_bytes(&file::to_bytes(f.h.doc()).unwrap()).unwrap();
    assert_eq!(back.mod_routes, f.h.doc().mod_routes);
    // removing either end removes the route; undo brings it back
    f.h.apply("rm", [Op::RemoveModule { id: lfo }]).unwrap();
    assert!(f.h.doc().mod_routes.is_empty());
    f.h.undo();
    assert_eq!(f.h.doc().routes_on(ins).count(), 1);
    f.h.apply("clear", [Op::SetModRoute { id, route: None }]).unwrap();
    assert!(f.h.doc().mod_routes.is_empty());
}

#[test]
fn a_clips_launch_settings_are_checked_saved_and_copied() {
    let mut f = fixture();
    let clip = *f.h.doc().clips.keys().next().unwrap();
    let scene = SceneId::new();
    f.h.apply("scene", [Op::AddScene { id: scene, name: "b".into(), index: 0 }]).unwrap();
    // a clip with nothing set writes nothing
    assert!(!serde_json::to_string(&f.h.doc().clips[&clip]).unwrap().contains("launch"));
    let follow = Follow { a: FollowAction::Scene(scene), b: FollowAction::Other, chance: 0.75, ..Follow::default() };
    let launch =
        ClipLaunch { mode: LaunchMode::Gate, quant: Some(LaunchQuant::Sixteenth), legato: true, follow: Some(follow) };
    f.h.apply("launch", [Op::SetClipLaunch { clip, launch }]).unwrap();
    let back = file::from_bytes(&file::to_bytes(f.h.doc()).unwrap()).unwrap();
    assert_eq!(back.clips[&clip].launch, launch);
    let bad = |follow| Op::SetClipLaunch { clip, launch: ClipLaunch { follow: Some(follow), ..launch } };
    assert!(f.h.apply("bad", [bad(Follow { chance: 1.5, ..follow })]).is_err());
    assert!(f.h.apply("bad", [bad(Follow { chance: f32::NAN, ..follow })]).is_err());
    assert!(f.h.apply("bad", [bad(Follow { after: FollowAfter::Bars(0), ..follow })]).is_err());
    let copy = ClipId::new();
    let cable = f.h.doc().inlet_cable(clip).map(|_| CableId::new());
    f.h.apply("copy", [Op::DuplicateClip { src: clip, id: copy, cable }]).unwrap();
    assert_eq!(f.h.doc().clips[&copy].launch, launch);
    // a jump to a scene that goes becomes nothing; undo brings both back
    f.h.apply("rm", [Op::RemoveScene { id: scene }]).unwrap();
    let left = f.h.doc().clips[&clip].launch.follow.unwrap();
    assert_eq!((left.a, left.b), (FollowAction::None, FollowAction::Other));
    f.h.undo();
    assert_eq!(f.h.doc().clips[&clip].launch, launch);
}

#[test]
fn note_curves_are_checked_sorted_and_dropped_on_load_when_unused() {
    let p = |tick, value| Breakpoint { tick: Ticks(tick), value, curve: Curve::Linear };
    let mut doc = Document::new(3);
    let (used, unused) = (CurveId::new(), CurveId::new());
    let bend = NoteCurves { bend: vec![p(480, 2.0), p(0, 0.0)].into(), ..NoteCurves::default() };
    for id in [used, unused] {
        sat_doc::apply(&mut doc, Op::SetCurves { id, curves: bend.clone() }).unwrap();
    }
    assert_eq!(doc.curves[&used].value(Dim::Bend, Ticks(240)), 1.0, "sorted");
    assert_eq!(doc.curves[&used].value(Dim::Bend, Ticks(9_000)), 2.0, "holds its last value");
    assert_eq!(doc.curves[&used].value(Dim::Slide, Ticks(240)), 0.0);
    for bad in [p(-1, 0.0), p(0, 49.0), p(0, f32::NAN)] {
        let curves = NoteCurves { bend: vec![bad].into(), ..NoteCurves::default() };
        assert!(sat_doc::apply(&mut doc, Op::SetCurves { id: used, curves }).is_err());
    }
    let expr = Expr { curves: Some(used), ..Expr::NONE };
    let note = Note { start: Ticks(0), len: Ticks(960), pitch: 60, velocity: 1.0, chance: 1.0, expr };
    let (m, c) = (ModuleId::new(), ClipId::new());
    doc.patterns.insert((m, c), Pattern { notes: vec![note].into(), ..Pattern::default() });
    let back = file::from_bytes(&file::to_bytes(&doc).unwrap()).unwrap();
    assert_eq!(back.curves.keys().collect::<Vec<_>>(), vec![&used]);
    assert_eq!(back.patterns, doc.patterns);
    // cut in two, the second half goes on from where the first stopped
    assert_eq!(expr.from(Ticks(480)).skip, Ticks(480));
    assert_eq!(Expr::NONE.from(Ticks(480)), Expr::NONE);
}

#[test]
fn a_clips_note_modules_are_its_own() {
    let Fx { mut h, src, seq, clip, cable, .. } = fixture();
    h.apply("unplug", [Op::Disconnect { id: cable }, Op::SetModuleClip { module: seq, clip: Some(clip) }]).unwrap();
    // a copy gets modules of its own, notes and all
    let id = ClipId::new();
    h.apply("copy", [Op::DuplicateClip { src: clip, id, cable: None }]).unwrap();
    let own = copy_of(seq, id);
    let d = h.doc();
    assert_eq!(d.notes_of(id).map(|m| m.id).collect::<Vec<_>>(), [own]);
    assert_eq!(d.pattern(own, id), d.pattern(seq, clip));
    // a knob of one is not the other's
    let target = ParamTarget::Module { module: own, param: "steps".into() };
    h.apply("knob", [Op::SetValue { target, value: 5.0 }]).unwrap();
    assert!(h.doc().modules[&seq].params.is_empty());
    // no notes, cables or sources across clips
    let across = Op::Connect {
        id: CableId::new(),
        from: PortRef::new(seq, "notes"),
        to: Endpoint::Port(PortRef::new(own, "notes")),
    };
    for op in [
        Op::WritePattern { module: seq, clip: id, notes: Vector::new() },
        Op::SetClipSource { clip: id, module: seq, on: true },
        across,
    ] {
        assert!(h.apply("no", [op]).is_err());
    }
    // blank ones for a clip that starts empty
    let (new, blank) = (ClipId::new(), h.doc().clips[&clip].clone());
    let add = Op::AddClip {
        id: new,
        track: blank.track,
        name: "new".into(),
        color: blank.color,
        length: blank.length,
        looped: true,
        seed: 2,
    };
    h.apply("new", [add, Op::CopyNotes { from: clip, to: new, patterns: false }]).unwrap();
    assert_eq!(h.doc().notes_of(new).count(), 1);
    assert!(h.doc().pattern(copy_of(seq, new), new).is_none_or(|p| p.notes.is_empty()));
    // they go with their clip
    let was = h.doc().modules_on(src).count();
    h.apply("remove", [Op::RemoveClip { id }]).unwrap();
    assert_eq!(h.doc().modules_on(src).count(), was - 1);
    assert!(h.doc().modules.contains_key(&seq));
}
