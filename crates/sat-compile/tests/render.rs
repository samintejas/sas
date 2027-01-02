mod common;

use common::*;
use im::Vector;
use sat_compile::{compile, placement_notes};
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::{Command, Probes, engine};

/// Adds an instrument cabled into its track's effects, as the app does.
fn plugged(h: &mut History, zone: ZoneId, kind: &str, pos: (f32, f32)) -> ModuleId {
    let (id, op) = sat_modules::add_module(h.doc(), zone, kind, pos);
    let mut ops = vec![op];
    sat_modules::instrument::plug_in(h.doc(), &mut ops);
    h.apply("add", ops).unwrap();
    id
}

#[test]
fn looping_placement_with_offset() {
    let s = song();
    let d = s.h.doc();
    let p = d.placements.values().find(|p| p.clip == s.bass_clip).unwrap();
    let mut p = *p;
    p.offset = Ticks::sixteenths(6);
    p.length = Ticks::sixteenths(12);
    let notes = placement_notes(d, &p);
    let starts: Vec<i64> = notes.iter().map(|n| n.start.0 / 240).collect();
    // clip notes at 16ths 0, 6, 10 of a 16-step loop; window starts at step 6
    assert_eq!(starts, vec![0, 4, 10]);
    // the note at clip step 10 lasts 4 steps but is cut at the loop end (step 16 = window step 10)
    assert_eq!(notes[1].end.0 - notes[1].start.0, Ticks::sixteenths(4).0);
    // the second cycle's first note (3 steps from window step 10) is cut by the placement end
    assert_eq!(notes[2].end, p.start + p.length);
    assert_eq!(notes.len(), 3);
}

#[test]
fn renders_sound_deterministically() {
    let s = song();
    let a = render(s.h.doc(), 24_000);
    let b = render(s.h.doc(), 24_000);
    assert!(rms(&a.0) > 0.01, "rms {}", rms(&a.0));
    assert_eq!(a, b);
}

#[test]
fn mute_and_solo() {
    let mut s = song();
    // solo the lead: drums and bass go silent, the lead and its return play
    s.h.apply("solo", [Op::SetTrackFlag { id: s.lead, flag: TrackFlag::Solo, on: true }]).unwrap();
    let (l, _) = render(s.h.doc(), 96_000);
    // first two beats: the lead has not started and everything else is soloed out
    assert_eq!(rms(&l[..48_000]), 0.0);
    assert!(rms(&l[48_000..]) > 0.0);
    s.h.apply("unsolo", [Op::SetTrackFlag { id: s.lead, flag: TrackFlag::Solo, on: false }]).unwrap();
    // muting the group silences both of its tracks
    s.h.apply("mute", [Op::SetTrackFlag { id: s.group, flag: TrackFlag::Mute, on: true }]).unwrap();
    assert_eq!(rms(&render(s.h.doc(), 24_000).0), 0.0);
}

#[test]
fn tempo_moves_events() {
    let mut s = song();
    let one = |d: &Document| {
        let c = compile(d, SR, BLOCK).unwrap();
        c.sample(Ticks::quarters(1))
    };
    assert_eq!(one(s.h.doc()), 24_000);
    let lane = s.h.doc().tempo_lane;
    s.h.apply(
        "tempo",
        [Op::SetLanePoints {
            id: lane,
            points: Vector::unit(Breakpoint { tick: Ticks::ZERO, value: 60.0, curve: Curve::Hold }),
        }],
    )
    .unwrap();
    assert_eq!(one(s.h.doc()), 48_000);
}

#[test]
fn live_parameter_changes_reach_the_engine() {
    let s = song();
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let cmd = c.param_command(&ParamTarget::Gain(s.group), -120.0).unwrap();
    let send = c.param_command(&ParamTarget::SendLevel { track: s.lead, target: s.ret }, -6.0);
    assert!(matches!(send, Some(Command::SetParam { value, .. }) if (value - 0.501).abs() < 0.01));
    let synth = c.param_command(&ParamTarget::Module { module: s.bass_synth, param: "level".into() }, 0.0);
    assert!(synth.is_some());
    let (mut e, mut h) = engine(c.schedule, 16);
    h.send(Command::Play).unwrap();
    h.send(cmd).unwrap();
    // two blocks to let the fader ramp down, then the group is silent
    let mut l = vec![0.0; BLOCK];
    let mut r = vec![0.0; BLOCK];
    e.process(&mut l, &mut r);
    let mut total = 0.0;
    for _ in 0..80 {
        e.process(&mut l, &mut r);
        total += rms(&l);
    }
    // the lead starts on beat 3 (48_000 samples); 81 blocks is ~10k samples
    assert_eq!(total, 0.0);
}

#[test]
fn recompile_and_swap_keeps_voices() {
    let mut s = song();
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule, 16);
    h.send(Command::Play).unwrap();
    let mut l = vec![0.0; BLOCK];
    let mut r = vec![0.0; BLOCK];
    for _ in 0..10 {
        e.process(&mut l, &mut r);
    }
    let before = l[BLOCK - 1];
    // a structural edit elsewhere (a new empty track) recompiles everything
    let (_, op) = Op::add_track("new", None, 9);
    s.h.apply("add", [op]).unwrap();
    let c2 = compile(s.h.doc(), SR, BLOCK).unwrap();
    h.send(Command::Swap(Box::new(c2.schedule))).unwrap();
    e.process(&mut l, &mut r);
    // the kick and bass that were sounding keep sounding: no jump to silence
    assert!(before.abs() > 0.0 && l[0].abs() > 0.0);
    assert!((l[0] - before).abs() < 0.2, "click: {before} -> {}", l[0]);
    assert_eq!(h.collect_garbage(), 1);
}

#[test]
fn gain_automation_shapes_the_lead() {
    let mut s = song();
    // isolate the lead
    s.h.apply("solo", [Op::SetTrackFlag { id: s.lead, flag: TrackFlag::Solo, on: true }]).unwrap();
    s.h.apply("no send", [Op::RemoveSend { track: s.lead, target: s.ret }]).unwrap();
    let (l, _) = render(s.h.doc(), 6 * 24_000);
    // lane ramps -12 dB at beat 2 up to 0 dB at beat 6; the first note (beats 2–4) is quieter than the second (4–6)
    let early = rms(&l[2 * 24_000 + 2000..4 * 24_000 - 2000]);
    let late = rms(&l[4 * 24_000 + 2000..6 * 24_000 - 2000]);
    assert!(late > early * 1.5, "early {early} late {late}");
}

#[test]
fn loop_wraps_inside_a_block() {
    let s = song();
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule, 16);
    h.send(Command::SetLoop(Some((0, 1000)))).unwrap();
    h.send(Command::Play).unwrap();
    let mut l = vec![0.0; BLOCK];
    let mut r = vec![0.0; BLOCK];
    for _ in 0..20 {
        e.process(&mut l, &mut r);
        assert!((0..1000).contains(&e.position()));
    }
}

#[test]
fn strip_meters_follow_the_signal() {
    let mut s = song();
    s.h.apply("mute", [Op::SetTrackFlag { id: s.drums, flag: TrackFlag::Mute, on: true }]).unwrap();
    let d = s.h.doc();
    let c = compile(d, SR, BLOCK).unwrap();
    let meter = |t| c.meter(t).expect("every strip has a meter").clone();
    let (bass, drums, master) = (meter(s.bass), meter(s.drums), meter(d.master));
    let (out, _) = sat_engine::render(c.schedule.clone(), 0, 24_000, BLOCK);
    let peak = out.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(bass.take().0 > 0.0, "bass plays from the start");
    assert_eq!(drums.take(), (0.0, 0.0), "muted strips read silent");
    // master's meter is the output peak
    assert!((master.take().0 - peak).abs() < 1e-6);
}

#[test]
fn euclid_sources_play_their_steps_and_hand_edits() {
    let mut s = song();
    let d = s.h.doc();
    let grid = d.tracks[&s.bass].source_zone.unwrap();
    let old = sat_modules::clip_sources(d, s.bass_clip)[0];
    let before = render(d, 24_000);
    let eu = ModuleId::new();
    let mut params = sat_modules::default_params(sat_modules::EUCLID);
    params.insert("hits".into(), 3.0);
    params.insert("steps".into(), 8.0);
    s.h.apply(
        "euclid",
        [
            Op::AddModule {
                id: eu,
                grid,
                kind: sat_modules::EUCLID.into(),
                name: "euclid".into(),
                params,
                pos: (0.0, 0.0),
            },
            Op::SetRow { module: old, on: true },
        ],
    )
    .unwrap();
    let starts = |s: &Song| -> Vec<i64> {
        let d = s.h.doc();
        let p = d.placements.values().find(|p| p.clip == s.bass_clip).unwrap();
        let first_bar: Vec<i64> =
            placement_notes(d, p).iter().map(|n| (n.start.0 - p.start.0) / 240).filter(|t| *t < 16).collect();
        first_bar
    };
    // 3 hits over 8 steps, twice per bar
    assert_eq!(starts(&s), vec![0, 3, 6, 8, 11, 14]);
    let note = sat_modules::euclid::Params::of(&s.h.doc().modules[&eu]);
    let edit = sat_modules::step_note(Ticks::sixteenths(3), note.note_len(), note.note, 0.7);
    let ops = sat_modules::toggle_step(s.h.doc(), eu, s.bass_clip, edit);
    s.h.apply("edit", ops).unwrap();
    assert_eq!(starts(&s), vec![0, 6, 8, 11, 14]);
    let after = render(s.h.doc(), 24_000);
    assert!(rms(&after.0) > 0.001);
    assert_ne!(before, after, "the bass now plays the euclid");
}

#[test]
fn instrument_grids_play_patches_and_drums() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let d = s.h.doc();
    let before = render(d, 24_000);
    let grid = d.tracks[&s.bass].instrument_zone.unwrap();
    let dgrid = d.tracks[&s.drums].instrument_zone.unwrap();
    let (mut ops, ids) = synth(s.h.doc(), grid, &[(ins::FILTER, "cutoff", 900.0)]);
    let drum = ModuleId::new();
    ops.push(Op::AddModule {
        id: drum,
        grid: dgrid,
        kind: ins::DRUM_RACK.into(),
        name: "drum synth".into(),
        params: sat_modules::default_params(ins::DRUM_RACK),
        pos: (0.0, 0.0),
    });
    ins::plug_in(s.h.doc(), &mut ops);
    s.h.apply("patch", ops).unwrap();
    let c = sat_compile::compile(s.h.doc(), 48_000.0, 512).unwrap();
    let (patch, slots) = sat_compile::build_patch(s.h.doc(), grid).unwrap();
    // what the roll plays comes first and voice out after the vca it reads
    let pos = |id: ModuleId| slots.iter().position(|x| *x == id).unwrap();
    assert_eq!(pos(ModuleId::from_u128(0)), 0);
    assert!(pos(ids[2]) < pos(ids[3]) && pos(ids[4]) < pos(ids[2]));
    assert_eq!(patch.mods.len(), 6);
    // a live knob reaches the patch without a recompile
    let target = ParamTarget::Module { module: ids[1], param: "cutoff".into() };
    assert!(matches!(c.param_command(&target, 400.0), Some(Command::SetParam { .. })));
    let drum_target = ParamTarget::Module { module: drum, param: "decay".into() };
    assert!(c.param_command(&drum_target, 2.0).is_some());
    let after = render(s.h.doc(), 24_000);
    assert!(rms(&after.0) > 0.01, "rms {}", rms(&after.0));
    assert_ne!(before, after, "bass and drums now play through the grid");
    assert_eq!(after, render(s.h.doc(), 24_000), "deterministic");
    // breaking the patch (no voice out) falls back to the test synth
    s.h.apply("rm", [Op::RemoveModule { id: ids[3] }]).unwrap();
    assert!(sat_compile::build_patch(s.h.doc(), grid).is_none());
}

#[test]
fn fx_grids_process_tracks_and_returns() {
    use sat_modules::fx;
    let mut s = song();
    let before = render(s.h.doc(), 48_000);
    // a grid with only a module and no in/out passes audio through
    let lead_fx = s.h.doc().tracks[&s.lead].fx_zones[0];
    let (_, op) = sat_modules::add_module(s.h.doc(), lead_fx, fx::DRIVE, (0.0, 0.0));
    s.h.apply("lonely drive", [op]).unwrap();
    assert!(sat_compile::build_fx(s.h.doc(), lead_fx).is_none());
    assert_eq!(render(s.h.doc(), 48_000), before, "no in and out: passes through");
    // a reverb on the return, a limiter on the master
    let ret_fx = s.h.doc().tracks[&s.ret].fx_zones[0];
    let (verb, mut ops) = fx::insert(s.h.doc(), ret_fx, fx::REVERB);
    ops.push(Op::SetValue { target: ParamTarget::Module { module: verb, param: "mix".into() }, value: 1.0 });
    s.h.apply("reverb", ops).unwrap();
    let master_fx = s.h.doc().tracks[&s.h.doc().master].fx_zones[0];
    let (lim, ops) = fx::insert(s.h.doc(), master_fx, fx::LIMITER);
    s.h.apply("limiter", ops).unwrap();
    let ceiling = ParamTarget::Module { module: lim, param: "ceiling".into() };
    s.h.apply("ceiling", [Op::SetValue { target: ceiling.clone(), value: -12.0 }]).unwrap();
    let after = render(s.h.doc(), 48_000);
    assert_ne!(before, after);
    let ceil = 10f32.powf(-12.0 / 20.0);
    assert!(after.0.iter().chain(&after.1).all(|x| x.abs() <= ceil + 1e-5), "the master limiter holds -12 db");
    assert!(rms(&after.0) > 0.01);
    assert_eq!(after, render(s.h.doc(), 48_000), "deterministic");
    // knobs and the bypass switch change live
    let c = sat_compile::compile(s.h.doc(), SR, BLOCK).unwrap();
    assert!(c.param_command(&ceiling, -3.0).is_some());
    let bypass = ParamTarget::Module { module: verb, param: fx::BYPASS.into() };
    assert!(c.param_command(&bypass, 1.0).is_some());
    // bypassing the limiter lifts the ceiling
    s.h.apply(
        "bypass",
        [Op::SetValue { target: ParamTarget::Module { module: lim, param: fx::BYPASS.into() }, value: 1.0 }],
    )
    .unwrap();
    let open = render(s.h.doc(), 48_000);
    assert!(open.0.iter().chain(&open.1).any(|x| x.abs() > ceil + 0.01));
}

#[test]
fn a_scope_hears_its_track_and_changes_nothing() {
    use sat_modules::fx;
    let mut s = song();
    let before = render(s.h.doc(), 48_000);
    let zone = s.h.doc().tracks[&s.bass].fx_zones[0];
    let (drive, ops) = fx::insert(s.h.doc(), zone, fx::DRIVE);
    s.h.apply("drive", ops).unwrap();
    let driven = render(s.h.doc(), 48_000);
    let (scope, ops) = fx::insert(s.h.doc(), zone, fx::SCOPE);
    s.h.apply("scope", ops).unwrap();
    assert_eq!(render(s.h.doc(), 48_000), driven);
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let watch = c.watch(scope, 0).unwrap().clone();
    assert!(c.watch(drive, 0).is_none());
    let (mut e, mut h) = engine(c.schedule, 16);
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut run = |e: &mut sat_engine::Engine, blocks: usize| (0..blocks).for_each(|_| e.process(&mut l, &mut r));
    run(&mut e, 48_000 / BLOCK);
    let heard = watch.written();
    assert!(heard > 40_000, "{heard}");
    assert!(watch.last(4096).iter().any(|x| x.0.abs() > 0.001));
    // what it heard stays when the track is built again
    let c2 = compile(s.h.doc(), SR, BLOCK).unwrap();
    let again = c2.watch(scope, 0).unwrap().clone();
    h.send(Command::Swap(Box::new(c2.schedule))).unwrap();
    run(&mut e, 1);
    assert!(again.written() > heard);
    // the scope and the drive taken out, the chain is whole
    s.h.apply("no scope", fx::take_out(s.h.doc(), scope)).unwrap();
    assert_eq!(render(s.h.doc(), 48_000), driven);
    s.h.apply("no drive", fx::take_out(s.h.doc(), drive)).unwrap();
    assert_eq!(render(s.h.doc(), 48_000), before);
}

#[test]
fn a_spectrum_hears_another_track_and_changes_nothing() {
    use sat_modules::{compare, fx};
    let mut s = song();
    let before = render(s.h.doc(), 48_000);
    let zone = s.h.doc().tracks[&s.bass].fx_zones[0];
    let (spec, ops) = fx::insert(s.h.doc(), zone, fx::SPECTRUM);
    s.h.apply("spectrum", ops).unwrap();
    let ops = compare::add(s.h.doc(), spec, s.drums).unwrap();
    s.h.apply("compare", ops).unwrap();
    // one that leads nowhere hears as well
    let (aside, op) = sat_modules::add_module(s.h.doc(), zone, fx::SPECTRUM, (0.0, 600.0));
    s.h.apply("aside", [op]).unwrap();
    let ops = compare::add(s.h.doc(), aside, s.drums).unwrap();
    s.h.apply("compare", ops).unwrap();
    assert_eq!(render(s.h.doc(), 48_000), before);
    let gain = Op::SetValue { target: ParamTarget::Gain(s.drums), value: -6.0 };
    s.h.apply("fader", [gain]).unwrap();
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let watch = |m, j| c.watch(m, j).unwrap().clone();
    let (own, drums, alone) = (watch(spec, 0), watch(spec, 1), watch(aside, 1));
    assert!(c.watch(spec, 2).is_none());
    let meter = c.meter(s.drums).unwrap().clone();
    let (mut e, mut h) = engine(c.schedule, 16);
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    (0..24_000 / BLOCK).for_each(|_| e.process(&mut l, &mut r));
    let level = |w: &sat_engine::Watch| w.history(24).iter().fold(0.0f32, |a, v| a.max(v.0));
    assert!(level(&own) > 0.01 && level(&drums) > 0.01);
    assert_eq!(level(&drums), level(&alone));
    // they are written together, and the fader is told beside them
    assert_eq!(own.written(), drums.written());
    assert!((meter.fader() - 0.501).abs() < 0.01, "{}", meter.fader());
}

#[test]
fn macros_drive_their_parameters() {
    use sat_modules::macros;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (ops, ids) = synth(s.h.doc(), grid, &[]);
    s.h.apply("patch", ops).unwrap();
    let filter = ids[1];
    let (index, ops) = macros::learn(s.h.doc(), filter, "cutoff").unwrap();
    s.h.apply("learn", ops).unwrap();
    let before = render(s.h.doc(), 24_000);
    let target = ParamTarget::Macro { zone: grid, index };
    // a macro is a live value: one command sets it as a modulation source,
    // and the engine moves every parameter it drives
    let c = sat_compile::compile(s.h.doc(), SR, BLOCK).unwrap();
    let cmds = c.param_commands(&target, 0.1);
    assert_eq!(cmds.len(), 1);
    let Command::SetParam { param: sat_engine::Param::ModSource(_), value, .. } = cmds[0] else { panic!("{cmds:?}") };
    assert_eq!(value, 0.1);
    let live = {
        let (mut e, mut h) = engine(c.schedule.clone(), 8);
        for cmd in c.param_commands(&target, 0.1) {
            h.send(cmd).unwrap();
        }
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; 24_000], vec![0.0f32; 24_000]);
        for (a, b) in l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)) {
            e.process(a, b);
        }
        (l, r)
    };
    // the parameter itself no longer answers to its own knob
    let own = ParamTarget::Module { module: filter, param: "cutoff".into() };
    assert!(c.param_commands(&own, 5000.0).is_empty());
    // and a recompile reads the macro, not the stored value
    s.h.apply("macro", [Op::SetValue { target: target.clone(), value: 0.1 }]).unwrap();
    let after = render(s.h.doc(), 24_000);
    assert_ne!(before, after);
    assert_eq!(live, after, "moving the macro live sounds like compiling it at that value");
    s.h.apply("own", [Op::SetValue { target: own, value: 15_000.0 }]).unwrap();
    assert_eq!(render(s.h.doc(), 24_000), after, "the macro decides");
    // automation of the macro in the track's region moves it, and so its parameters
    s.h.apply("macro up", [Op::SetValue { target: target.clone(), value: 0.9 }]).unwrap();
    assert_ne!(render(s.h.doc(), 24_000), after);
    let lane = LaneId::new();
    let flat = |t| Breakpoint { tick: Ticks::quarters(t), value: 0.1, curve: Curve::Hold };
    s.h.apply(
        "lane",
        [
            Op::AddLane { id: lane, target: target.clone() },
            Op::SetClipEnvelope { clip: s.bass_clip, target: target.clone(), points: Vector::unit(flat(0)) },
        ],
    )
    .unwrap();
    assert_eq!(render(s.h.doc(), 24_000), after, "a flat curve at 0.1 plays the macro at 0.1");
    s.h.apply("no lane", [Op::RemoveLane { id: lane }]).unwrap();
    // a macro on a generator reshapes the notes
    let src = s.h.doc().tracks[&s.bass].source_zone.unwrap();
    let (eu, op) = sat_modules::add_module(s.h.doc(), src, sat_modules::EUCLID, (0.0, 0.0));
    s.h.apply("eu", [op]).unwrap();
    s.h.apply("wire", sat_modules::wire(s.h.doc(), eu, s.bass_clip)).unwrap();
    let (j, ops) = macros::learn(s.h.doc(), eu, "hits").unwrap();
    s.h.apply("learn hits", ops).unwrap();
    let hits = ParamTarget::Macro { zone: src, index: j };
    assert!(sat_modules::shapes_notes(s.h.doc(), &hits));
    let n = |s: &Song| sat_modules::effective_notes(s.h.doc(), eu, s.bass_clip).len();
    let few = n(&s);
    s.h.apply("more hits", [Op::SetValue { target: hits, value: 0.25 }]).unwrap();
    assert!(n(&s) > few, "{} > {few}", n(&s));
}

#[test]
fn samplers_play_pool_sounds_and_go_silent_without_one() {
    use sat_modules::instrument as ins;
    use std::sync::Arc;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (smp, op) = sat_modules::add_module(s.h.doc(), grid, ins::SAMPLER, (0.0, 0.0));
    let audio = AudioId::new();
    let file =
        AudioFile { id: audio, name: "saw".into(), file: "saw.wav".into(), rate: 44_100, channels: 1, frames: 44_100 };
    let mut ops = vec![op, Op::AddAudio { file }];
    ins::plug_in(s.h.doc(), &mut ops);
    s.h.apply("sampler", ops).unwrap();
    // removing the test synth leaves the sampler as the bass's instrument
    let synth = s.bass_synth;
    s.h.apply("rm synth", [Op::RemoveModule { id: synth }]).unwrap();
    let saw: Vec<f32> = (0..44_100).map(|i| (i % 100) as f32 / 50.0 - 1.0).collect();
    let mut sounds = sat_compile::Sounds::new();
    sounds.insert(audio, Arc::new(sat_engine::Sample::from_interleaved(44_100.0, 1, &saw)));
    let play = |d: &Document, sounds: &sat_compile::Sounds| {
        let c = sat_compile::compile_with(d, SR, BLOCK, sounds).unwrap();
        sat_engine::render(c.schedule, 0, 96_000, BLOCK)
    };
    assert_eq!(rms(&play(s.h.doc(), &sounds).0), rms(&render(s.h.doc(), 96_000).0), "no sound set yet");
    s.h.apply("set sound", [Op::SetModuleAudio { module: smp, audio: Some(audio) }]).unwrap();
    let with = play(s.h.doc(), &sounds);
    assert!(rms(&with.0) > rms(&render(s.h.doc(), 96_000).0) + 0.005, "the sampler sounds");
    assert_eq!(ins::label(s.h.doc(), grid).as_deref(), Some("sampler · saw"));
    let c = sat_compile::compile_with(s.h.doc(), SR, BLOCK, &sounds).unwrap();
    let tune = ParamTarget::Module { module: smp, param: "tune".into() };
    assert!(c.param_command(&tune, 7.0).is_some(), "knobs are live");
    // removing the sound from the pool unsets it
    s.h.apply("rm sound", [Op::RemoveAudio { id: audio }]).unwrap();
    assert_eq!(s.h.doc().modules[&smp].audio, None);
    assert!(s.h.apply("bad", [Op::SetModuleAudio { module: smp, audio: Some(audio) }]).is_err());
}

#[test]
fn session_clips_launch_over_the_arrangement() {
    let mut s = song();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.lead, flag: TrackFlag::Solo, on: true }]).unwrap();
    let d = s.h.doc();
    let clip = d.clips_on(s.lead).next().unwrap().id;
    let play = |cmds: Vec<Command>, frames: usize| {
        let c = compile(d, SR, BLOCK).unwrap();
        let (mut e, mut h) = engine(c.schedule, 16);
        for cmd in cmds {
            h.send(cmd).unwrap();
        }
        h.send(Command::Play).unwrap();
        let mut out = vec![0.0f32; frames];
        let mut r = vec![0.0f32; frames];
        for (l, r) in out.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)) {
            e.process(l, r);
        }
        out
    };
    let c = compile(d, SR, BLOCK).unwrap();
    // the lead's arrangement starts at beat 2; launched at sample 0 it plays from the start
    assert_eq!(rms(&play(vec![], 96_000)[..48_000]), 0.0);
    let launch = c.launch(s.lead, Some(clip), 0).unwrap();
    let launched = play(vec![launch], 96_000);
    assert!(rms(&launched[..48_000]) > 0.001);
    // a stop at beat 1 silences the track, the arrangement included
    let stop = c.launch(s.lead, None, 24_000).unwrap();
    let stopped = play(vec![c.launch(s.lead, Some(clip), 0).unwrap(), stop], 96_000);
    assert!(rms(&stopped[40_000..]) < 1e-4, "{}", rms(&stopped[40_000..]));
    // back to the arrangement
    let back = play(vec![c.launch(s.lead, None, 0).unwrap(), Command::BackToArrangement], 96_000);
    assert_eq!(back, play(vec![], 96_000));
    assert!(c.launch(s.ret, Some(clip), 0).is_none(), "returns launch nothing");
}

#[test]
fn a_launched_clips_envelope_takes_over_the_tracks_automation() {
    let mut s = song();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.lead, flag: TrackFlag::Solo, on: true }]).unwrap();
    let clip = s.h.doc().clips_on(s.lead).next().unwrap().id;
    let len = s.h.doc().clips[&clip].length;
    let left = |tick| Breakpoint { tick, value: -1.0, curve: Curve::Linear };
    s.h.apply(
        "env",
        [Op::SetClipEnvelope {
            clip,
            target: ParamTarget::Pan(s.lead),
            points: im::Vector::from(vec![left(Ticks::ZERO), left(len)]),
        }],
    )
    .unwrap();
    let d = s.h.doc();
    let c = compile(d, SR, BLOCK).unwrap();
    let play = |cmds: Vec<Command>| {
        let c = compile(d, SR, BLOCK).unwrap();
        let (mut e, mut h) = engine(c.schedule, 16);
        for cmd in cmds {
            h.send(cmd).unwrap();
        }
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; 48_000], vec![0.0f32; 48_000]);
        for (l, r) in l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)) {
            e.process(l, r);
        }
        (rms(&l), rms(&r))
    };
    let launch = || c.launch(s.lead, Some(clip), 0).unwrap();
    // launched with takeover, the clip's envelope pans the track hard left
    let (l, r) = play(vec![launch(), c.launch_envelopes(s.lead, Some(clip), 0, true).unwrap()]);
    // (a little right leaks in while the gains glide from centre)
    assert!(l > 0.001 && r < l * 0.02, "{l} {r}");
    // without takeover the track's own (centre) pan plays
    let (l, r) = play(vec![launch(), c.launch_envelopes(s.lead, Some(clip), 0, false).unwrap()]);
    assert!(l > 0.001 && (l - r).abs() < l * 0.05, "{l} {r}");
}

#[test]
fn audio_clips_play_their_comp_with_fades_and_crossfades() {
    use std::sync::Arc;
    let mut h = History::new(Document::new(1), 10);
    let (t, op) = Op::add_track("vox", None, 0);
    let clip = ClipId::new();
    let (a, b) = (AudioId::new(), AudioId::new());
    let file = |id, n: &str| AudioFile {
        id,
        name: n.into(),
        file: format!("{n}.wav"),
        rate: 48_000,
        channels: 1,
        frames: 96_000,
    };
    h.apply(
        "clip",
        [
            op,
            Op::AddClip {
                id: clip,
                track: t,
                name: "vox".into(),
                color: Color(4),
                length: Ticks::quarters(4),
                looped: false,
                seed: 1,
            },
            Op::AddAudio { file: file(a, "a") },
            Op::AddAudio { file: file(b, "b") },
            Op::AddPlacement {
                id: PlacementId::new(),
                clip,
                start: Ticks::quarters(1),
                offset: Ticks::ZERO,
                length: Ticks::quarters(4),
            },
        ],
    )
    .unwrap();
    let take = |audio, n: u32| Take { audio, name: format!("take {n}"), offset: 0 };
    let mut ac = AudioClip::single(take(a, 1));
    ac.takes.push_back(take(b, 2));
    // take 2 over beats 2–3 of the clip (timeline beats 3–4)
    let ac = ac.comped(Ticks::quarters(2), Ticks::quarters(3), 1, Ticks::quarters(4));
    h.apply("comp", [Op::SetClipAudio { clip, audio: Some(ac) }]).unwrap();
    let mut sounds = sat_compile::Sounds::new();
    sounds.insert(a, Arc::new(sat_engine::Sample { rate: 48_000.0, l: vec![0.2; 96_000], r: vec![0.2; 96_000] }));
    sounds.insert(b, Arc::new(sat_engine::Sample { rate: 48_000.0, l: vec![0.4; 96_000], r: vec![0.4; 96_000] }));
    let c = sat_compile::compile_with(h.doc(), SR, BLOCK, &sounds).unwrap();
    let (l, _) = sat_engine::render(c.schedule, 0, 6 * 24_000, BLOCK);
    let at = |beat: f64| l[(beat * 24_000.0) as usize];
    assert_eq!(rms(&l[..24_000]), 0.0, "silent before the placement");
    let (lo, hi) = (at(1.5), at(3.5));
    assert!(lo > 0.0 && (hi / lo - 2.0).abs() < 1e-3, "take 2 plays twice as loud: {lo} {hi}");
    assert!((at(4.5) - lo).abs() < 1e-6, "and take 1 again after it");
    // the 20 ms crossfades never dip below the quieter take
    let xf = 480;
    for (i, v) in l.iter().enumerate().take(3 * 24_000 + xf).skip(3 * 24_000 - xf) {
        assert!(*v >= lo * 0.999 && *v <= hi * 1.42, "{i}: {v}");
    }
    assert_eq!(rms(&l[5 * 24_000 + 10..]), 0.0, "silent after the clip");
    // a placement trimmed into the clip starts the sound at its offset, declicked
    let p = h.doc().placements.keys().next().copied().unwrap();
    h.apply(
        "trim",
        [Op::UpdatePlacement {
            id: p,
            start: Ticks::quarters(1),
            offset: Ticks::quarters(2),
            length: Ticks::quarters(2),
        }],
    )
    .unwrap();
    let segs = sat_compile::audio_segments(h.doc(), t, &h.doc().tempo_map().unwrap(), SR, &sounds);
    assert_eq!(segs[0].at, 24_000);
    assert_eq!(segs[0].src, 48_000.0, "plays from two beats in");
    assert_eq!(segs[0].fade_in, 96, "a 2 ms declick at the cut");
    // without its sound a take is silent
    let c = sat_compile::compile_with(h.doc(), SR, BLOCK, &sat_compile::Sounds::new()).unwrap();
    assert_eq!(rms(&sat_engine::render(c.schedule, 0, 4 * 24_000, BLOCK).0), 0.0);
}

#[test]
fn armed_tracks_monitor_their_input_through_their_strip() {
    let mut s = song();
    let run = |d: &Document, play: bool| {
        let c = compile(d, SR, BLOCK).unwrap();
        let (mut e, mut h) = engine(c.schedule, 4);
        if play {
            h.send(Command::Locate(10_000_000)).unwrap();
            h.send(Command::Play).unwrap();
        }
        let input = vec![0.25f32; BLOCK];
        let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        for _ in 0..4 {
            e.process_with_input(&input, &input, &mut l, &mut r);
        }
        rms(&l)
    };
    assert_eq!(run(s.h.doc(), false), 0.0, "nothing armed: the input is not heard");
    s.h.apply("arm", [Op::SetTrackFlag { id: s.lead, flag: TrackFlag::Arm, on: true }]).unwrap();
    let heard = run(s.h.doc(), false);
    assert!(heard > 0.05, "auto: heard while stopped ({heard})");
    assert_eq!(run(s.h.doc(), true), 0.0, "auto: not while playing back (past the song's end)");
    s.h.apply("in", [Op::SetMonitor { id: s.lead, monitor: Monitor::In }]).unwrap();
    assert!(run(s.h.doc(), true) > 0.05, "in: always");
    // through the strip: the fader turns it down
    s.h.apply("down", [Op::SetValue { target: ParamTarget::Gain(s.lead), value: -20.0 }]).unwrap();
    assert!(run(s.h.doc(), true) < heard * 0.2);
    s.h.apply("off", [Op::SetMonitor { id: s.lead, monitor: Monitor::Off }]).unwrap();
    assert_eq!(run(s.h.doc(), false), 0.0);
}

#[test]
fn warped_audio_follows_the_tempo_and_its_pins() {
    use std::sync::Arc;
    let mut h = History::new(Document::new(1), 10);
    let (t, op) = Op::add_track("loop", None, 0);
    let (clip, a) = (ClipId::new(), AudioId::new());
    let file = AudioFile { id: a, name: "a".into(), file: "a.wav".into(), rate: 48_000, channels: 1, frames: 240_000 };
    let place = Op::AddPlacement {
        id: PlacementId::new(),
        clip,
        start: Ticks::ZERO,
        offset: Ticks::ZERO,
        length: Ticks::quarters(4),
    };
    let add = Op::AddClip {
        id: clip,
        track: t,
        name: "loop".into(),
        color: Color(4),
        length: Ticks::quarters(4),
        looped: false,
        seed: 1,
    };
    h.apply("clip", [op, add, Op::AddAudio { file }, place]).unwrap();
    // a loop played at 60 bpm: a click every second
    let mut l = vec![0.0f32; 240_000];
    for k in 0..5 {
        l[k * 48_000..k * 48_000 + 64].fill(1.0);
    }
    let mut sounds = sat_compile::Sounds::new();
    sounds.insert(a, Arc::new(sat_engine::Sample { rate: 48_000.0, r: l.clone(), l }));
    let take = Take { audio: a, name: "take 1".into(), offset: 0 };
    let clicks = |h: &History, warp: Option<Warp>, block: usize| {
        let ac = AudioClip { warp, ..AudioClip::single(take.clone()) };
        let mut h = h.clone();
        h.apply("warp", [Op::SetClipAudio { clip, audio: Some(ac) }]).unwrap();
        let c = sat_compile::compile_with(h.doc(), SR, block, &sounds).unwrap();
        let (l, _) = sat_engine::render(c.schedule, 0, 4 * 24_000, block);
        let on: Vec<usize> = (1..l.len()).filter(|&i| l[i] > 0.4 && l[i - 1] <= 0.4).collect();
        (on, l)
    };
    // unwarped it plays at its own speed: a click a second, one inside the clip's four beats
    assert_eq!(clicks(&h, None, BLOCK).0, vec![48_000]);
    // warped at 60 bpm into the project's 120: a click every beat
    let mut w = Warp { mode: WarpMode::Repitch, ..Warp::at(60.0) };
    assert_eq!(clicks(&h, Some(w.clone()), BLOCK).0, vec![24_000, 48_000, 72_000]);
    // a pin on the second click dragged to beat 2: it lands there, the rest follow
    w = w.pinned(Ticks::quarters(1)).moved(1, Ticks::quarters(2));
    let (on, _) = clicks(&h, Some(w.clone()), BLOCK);
    assert_eq!(on, vec![48_000, 72_000]);
    // stretched, the clicks land on the beats too, and any block size renders the same
    let w = Warp::at(60.0);
    let (on, a) = clicks(&h, Some(w.clone()), BLOCK);
    assert!(
        on.len() >= 3 && on.iter().take(3).zip([24_000, 48_000, 72_000]).all(|(x, y)| x.abs_diff(y) < 64),
        "{on:?}"
    );
    let (_, b) = clicks(&h, Some(w), 100);
    assert_eq!(a, b);
    // a warp with crossed pins is refused
    let bad = Warp::at(60.0).pinned(Ticks::quarters(1)).pinned(Ticks::quarters(2));
    let mut bad = bad;
    bad.markers[2].secs = 0.5;
    let ac = AudioClip { warp: Some(bad), ..AudioClip::single(take) };
    assert!(h.clone().apply("bad", [Op::SetClipAudio { clip, audio: Some(ac) }]).is_err());
}

#[test]
fn the_click_grid_follows_the_metre() {
    let mut doc = Document::new(3);
    doc.meter = im::vector![sat_doc::sat_time::MeterChange {
        tick: Ticks::ZERO,
        sig: sat_doc::sat_time::TimeSig { num: 3, den: 4 }
    }];
    let tempo = doc.tempo_map().unwrap();
    let g = sat_compile::click_grid(&doc, &tempo, 48_000.0);
    // 120 bpm: a beat every 24000 samples, three to the bar
    assert_eq!(g.next_at(0), Some((0, true)));
    assert_eq!(g.next_at(1), Some((24_000, false)));
    assert_eq!(g.next_at(48_001), Some((72_000, true)));
    // far past the laid-out bars it carries on
    let far = 24_000 * 3 * 500;
    assert_eq!(g.next_at(far), Some((far, true)));
    assert_eq!(g.next_at(far + 1), Some((far + 24_000, false)));
}

#[test]
fn a_region_automates_the_knobs_of_its_generators() {
    let mut s = song();
    let ins = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    s.h.apply("bare", [Op::RemoveModule { id: s.bass_synth }]).unwrap();
    let (ops, _) = synth(s.h.doc(), ins, &[]);
    s.h.apply("synth", ops).unwrap();
    let src = s.h.doc().tracks[&s.bass].source_zone.unwrap();
    let (eu, op) = sat_modules::add_module(s.h.doc(), src, sat_modules::EUCLID, (0.0, 0.0));
    s.h.apply("eu", [op]).unwrap();
    s.h.apply("wire", sat_modules::wire(s.h.doc(), eu, s.bass_clip)).unwrap();
    let target = ParamTarget::Module { module: eu, param: "hits".into() };
    let set = |h: &History, value| {
        let mut h = h.clone();
        h.apply("hits", [Op::SetValue { target: target.clone(), value }]).unwrap();
        h
    };
    let (few, many) = (set(&s.h, 2.0), set(&s.h, 11.0));
    let mut auto = few.clone();
    let flat = Vector::unit(Breakpoint { tick: Ticks::ZERO, value: 11.0, curve: Curve::Linear });
    auto.apply("auto", [Op::SetClipEnvelope { clip: s.bass_clip, target: target.clone(), points: flat }]).unwrap();
    let [few, many, auto] = [&few, &many, &auto].map(|h| render(h.doc(), 96_000));
    assert_ne!(few, many);
    let off = many.0.iter().zip(&auto.0).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(off < 1e-4, "automated to 11 hits it plays as set there: {off}");
}

#[test]
fn modulation_routes_move_knobs_in_the_voice_patch() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (ops, ids) = synth(s.h.doc(), grid, &[]);
    s.h.apply("patch", ops).unwrap();
    let filter = ids[1];
    let before = render(s.h.doc(), 24_000);
    let (lfo, op) = sat_modules::add_module(s.h.doc(), grid, ins::LFO, (0.0, 0.0));
    s.h.apply("lfo", [op]).unwrap();
    assert_eq!(render(s.h.doc(), 24_000), before, "an lfo going nowhere changes nothing");
    let id = ModRouteId::new();
    let route = |depth| ModRoute::new(id, grid, PortRef::new(lfo, "out"), filter, "cutoff", depth);
    // depth 0 sounds like no route (to rounding)
    s.h.apply("route", [Op::SetModRoute { id, route: Some(route(0.0)) }]).unwrap();
    let flat = render(s.h.doc(), 24_000);
    let diff = flat.0.iter().zip(&before.0).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
    assert!(diff < 1e-3, "depth 0: {diff}");
    // a real depth sweeps the cutoff
    s.h.apply("depth", [Op::SetModRoute { id, route: Some(route(0.4)) }]).unwrap();
    let swept = render(s.h.doc(), 24_000);
    let diff = swept.0.iter().zip(&before.0).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
    assert!(diff > 0.01, "the lfo moves the cutoff: {diff}");
    assert_eq!(render(s.h.doc(), 24_000), swept, "deterministic");
    // the voices publish where the knob is, for the UI to draw
    let c = sat_compile::compile(s.h.doc(), SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule.clone(), 0);
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut seen = Vec::new();
    for _ in 0..24_000 / BLOCK {
        e.process(&mut l, &mut r);
        seen.extend(c.live_mod(filter, "cutoff"));
    }
    assert!(!seen.is_empty(), "voices sounded");
    assert!(seen.iter().all(|p| (0.0..=1.0).contains(p)));
    let (lo, hi) = seen.iter().fold((1.0f32, 0.0f32), |(a, b), p| (a.min(*p), b.max(*p)));
    assert!(hi - lo > 0.05, "and it moves: {lo}..{hi}");
    assert!(c.live_mod(filter, "res").is_empty(), "unmodulated knobs have none");
    // a via scales the route (the envelope fades the sweep in and out), and
    // reading the lfo one way moves the cutoff only up from its base
    let env = s.h.doc().modules_on(grid).find(|m| m.kind == ins::ADSR).unwrap().id;
    let with = |r: ModRoute| [Op::SetModRoute { id, route: Some(r) }];
    s.h.apply("via", with(ModRoute { via: Some(PortRef::new(env, "env")), ..route(0.4) })).unwrap();
    let via = render(s.h.doc(), 24_000);
    assert_ne!(via, swept);
    s.h.apply("uni", with(ModRoute { polarity: Polarity::Uni, ..route(0.4) })).unwrap();
    let uni = render(s.h.doc(), 24_000);
    assert_ne!(uni, swept);
    assert_ne!(uni, via);
    // a via that is always 0 leaves the knob alone
    let (gate, op) = sat_modules::add_module(s.h.doc(), grid, ins::COMPARE, (0.0, 300.0));
    s.h.apply("cmp", [op]).unwrap();
    s.h.apply("off via", with(ModRoute { via: Some(PortRef::new(gate, "gt")), ..route(0.4) })).unwrap();
    let silent = render(s.h.doc(), 24_000);
    let diff = silent.0.iter().zip(&before.0).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
    assert!(diff < 1e-3, "a via at 0 means no modulation: {diff}");
    s.h.apply("back", with(route(0.4))).unwrap();
    // the knob's own value is still the base under the modulation
    let own = ParamTarget::Module { module: filter, param: "cutoff".into() };
    s.h.apply("own", [Op::SetValue { target: own, value: 300.0 }]).unwrap();
    assert_ne!(render(s.h.doc(), 24_000), swept);
    s.h.undo();
    // removing the route puts the patch back exactly
    s.h.apply("unroute", [Op::SetModRoute { id, route: None }]).unwrap();
    assert_eq!(render(s.h.doc(), 24_000), before);
}

#[test]
fn instrument_signals_reach_the_tracks_fx() {
    use sat_modules::{fx, instrument as ins};
    let mut s = song();
    let inst = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let fxz = s.h.doc().tracks[&s.bass].fx_zones[0];
    let (ops, ids) = synth(s.h.doc(), inst, &[]);
    s.h.apply("patch", ops).unwrap();
    let (lfo, op) = sat_modules::add_module(s.h.doc(), inst, ins::LFO, (0.0, 400.0));
    s.h.apply("lfo", [op]).unwrap();
    let (filt, ops) = fx::insert(s.h.doc(), fxz, fx::FX_FILTER);
    s.h.apply("filter", ops).unwrap();
    let cutoff = ParamTarget::Module { module: filt, param: "cutoff".into() };
    s.h.apply("low", [Op::SetValue { target: cutoff, value: 600.0 }]).unwrap();
    let before = render(s.h.doc(), 24_000);
    // the instrument's lfo moves the fx filter's cutoff
    let id = ModRouteId::new();
    let route = ModRoute::new(id, fxz, PortRef::new(lfo, "out"), filt, "cutoff", 0.5);
    s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
    let swept = render(s.h.doc(), 24_000);
    let diff = swept.0.iter().zip(&before.0).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
    assert!(diff > 0.01, "the lfo sweeps the fx cutoff: {diff}");
    assert_eq!(render(s.h.doc(), 24_000), swept, "deterministic");
    // a copied schedule reads its own copy of the patch's signals
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let copy = c.schedule.clone();
    assert_eq!(sat_engine::render(copy, 0, 24_000, BLOCK), swept);
    // the fx knob publishes where it is
    let (mut e, mut h) = engine(c.schedule.clone(), 0);
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut seen = Vec::new();
    for _ in 0..24_000 / BLOCK {
        e.process(&mut l, &mut r);
        seen.extend(c.live_mod(filt, "cutoff"));
    }
    let (lo, hi) = seen.iter().fold((1.0f32, 0.0f32), |(a, b), p| (a.min(*p), b.max(*p)));
    assert!(hi - lo > 0.05, "the fx knob moves: {lo}..{hi}");
    s.h.apply("unroute", [Op::SetModRoute { id, route: None }]).unwrap();
    assert_eq!(render(s.h.doc(), 24_000), before, "removing the route puts it back");
    // the oscillator, cabled across, is the ring mod's carrier
    let (ring, ops) = fx::insert(s.h.doc(), fxz, fx::RING_MOD);
    s.h.apply("ring", ops).unwrap();
    let plain = render(s.h.doc(), 24_000);
    let ops = sat_modules::patch(s.h.doc(), &PortRef::new(ids[0], "out"), &PortRef::new(ring, "carrier"), None)
        .expect("instrument to fx is forward");
    s.h.apply("carrier", ops).unwrap();
    let carried = render(s.h.doc(), 24_000);
    assert_ne!(carried, plain, "the carrier comes from the voices");
    assert!(rms(&carried.0) > 1e-4);
    // an fx-zone source can't move an instrument knob
    let id = ModRouteId::new();
    let r = ModRoute::new(id, inst, PortRef::new(ring, "out"), ids[1], "cutoff", 0.5);
    assert!(s.h.apply("back route", [Op::SetModRoute { id, route: Some(r) }]).is_err());
}

#[test]
fn the_tracks_fx_feeds_its_instrument_back_a_block_late() {
    use sat_modules::{fx, instrument as ins};
    let mut s = song();
    let inst = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let fxz = s.h.doc().tracks[&s.bass].fx_zones[0];
    let (ops, ids) = synth(s.h.doc(), inst, &[]);
    s.h.apply("patch", ops).unwrap();
    let [vco, filter, ..] = ids[..] else { panic!() };
    let cable = |h: &mut History, a: PortRef, b: PortRef| {
        let ops = sat_modules::patch(h.doc(), &a, &b, None).expect("the cable fits");
        h.apply("cable", ops).unwrap();
    };
    // vco -> mixer -> filter, and a delay in the fx
    let (mix, op) = sat_modules::add_module(s.h.doc(), inst, ins::MIXER, (0.0, 300.0));
    s.h.apply("mixer", [op]).unwrap();
    cable(&mut s.h, PortRef::new(vco, "out"), PortRef::new(mix, "1"));
    cable(&mut s.h, PortRef::new(mix, "out"), PortRef::new(filter, "in"));
    let (delay, ops) = fx::insert(s.h.doc(), fxz, fx::DELAY);
    s.h.apply("delay", ops).unwrap();
    let plain = render(s.h.doc(), 48_000);
    assert!(sat_modules::backward_cables(s.h.doc(), inst).is_empty());
    // the delay's output back into the voices' mixer
    cable(&mut s.h, PortRef::new(delay, "out"), PortRef::new(mix, "2"));
    assert_eq!(sat_modules::backward_cables(s.h.doc(), inst).len(), 1);
    let (patch, _) = sat_compile::build_patch(s.h.doc(), inst).unwrap();
    assert!(patch.returns.is_none(), "unlinked, nothing comes back");
    let fed = render(s.h.doc(), 48_000);
    assert_ne!(fed, plain, "the fx feeds the voices");
    assert!(fed.0.iter().all(|x| x.is_finite()));
    assert_eq!(render(s.h.doc(), 48_000), fed, "deterministic");
    // a copied schedule has its own way back; other block sizes play the same
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    assert_eq!(sat_engine::render(c.schedule.clone(), 0, 48_000, BLOCK), fed);
    let odd = compile(s.h.doc(), SR, 1000).unwrap();
    assert_eq!(sat_engine::render(odd.schedule, 0, 48_000, 1000), fed, "block size changes nothing");
    // only back from a track's own fx into its own instrument
    let other = s.h.doc().tracks[&s.lead].instrument_zone.unwrap();
    assert!(!s.h.doc().backward(fxz, other));
    assert!(!s.h.doc().backward(inst, fxz), "instrument to fx is forward, not back");
}

#[test]
fn source_modules_send_their_notes_as_cv() {
    let mut s = song();
    let tr = s.h.doc().tracks[&s.bass].clone();
    let (inst, src) = (tr.instrument_zone.unwrap(), tr.source_zone.unwrap());
    let (ops, ids) = synth(s.h.doc(), inst, &[]);
    s.h.apply("patch", ops).unwrap();
    let filter = ids[1];
    // a euclid nothing plays: its notes only go out as CV
    let (eu, op) = sat_modules::add_module(s.h.doc(), src, sat_modules::EUCLID, (0.0, 400.0));
    s.h.apply("euclid", [op]).unwrap();
    let before = render(s.h.doc(), 48_000);
    // its gate pumps the filter in time with its steps
    let id = ModRouteId::new();
    let route = ModRoute::new(id, inst, PortRef::new(eu, "gate"), filter, "cutoff", 0.5);
    s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
    let pumped = render(s.h.doc(), 48_000);
    let diff = pumped.0.iter().zip(&before.0).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
    assert!(diff > 0.01, "the euclid's gate moves the cutoff: {diff}");
    assert_eq!(render(s.h.doc(), 48_000), pumped, "deterministic");
    // a copy of the schedule plays it the same
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    assert_eq!(sat_engine::render(c.schedule.clone(), 0, 48_000, BLOCK), pumped);
    s.h.apply("unroute", [Op::SetModRoute { id, route: None }]).unwrap();
    assert_eq!(render(s.h.doc(), 48_000), before, "no route, no change");
    // a cable from its pitch into the oscillator plays the euclid's notes
    let ops = sat_modules::patch(s.h.doc(), &PortRef::new(eu, "pitch"), &PortRef::new(ids[0], "pitch"), None)
        .expect("source to instrument is forward");
    s.h.apply("pitch", ops).unwrap();
    assert_ne!(render(s.h.doc(), 48_000), before);
    // sources don't reach the fx zone
    let fxz = tr.fx_zones[0];
    let (drive, ops) = sat_modules::fx::insert(s.h.doc(), fxz, sat_modules::fx::DRIVE);
    s.h.apply("drive", ops).unwrap();
    assert!(sat_modules::route_zone(s.h.doc(), &PortRef::new(eu, "gate"), drive).is_none());
    assert!(sat_modules::route_zone(s.h.doc(), &PortRef::new(eu, "gate"), filter) == Some(inst));
}

#[test]
fn launched_clips_send_source_cv_too() {
    let mut s = song();
    let tr = s.h.doc().tracks[&s.bass].clone();
    let (inst, src) = (tr.instrument_zone.unwrap(), tr.source_zone.unwrap());
    let (ops, ids) = synth(s.h.doc(), inst, &[]);
    s.h.apply("patch", ops).unwrap();
    let (eu, op) = sat_modules::add_module(s.h.doc(), src, sat_modules::EUCLID, (0.0, 400.0));
    s.h.apply("euclid", [op]).unwrap();
    let launch = |doc: &Document| {
        let c = compile(doc, SR, BLOCK).unwrap();
        let clip = doc.clips_on(s.bass).next().unwrap().id;
        let (mut e, mut h) = engine(c.schedule.clone(), 16);
        h.send(c.launch(s.bass, Some(clip), 0).unwrap()).unwrap();
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
        let mut out = Vec::new();
        for _ in 0..48_000 / BLOCK {
            e.process(&mut l, &mut r);
            out.extend_from_slice(&l);
        }
        out
    };
    let before = launch(s.h.doc());
    let id = ModRouteId::new();
    let route = ModRoute::new(id, inst, PortRef::new(eu, "gate"), ids[1], "cutoff", 0.5);
    s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
    assert_ne!(launch(s.h.doc()), before, "the launched clip's euclid moves the cutoff");
}

#[test]
fn a_gate_made_in_the_patch_plays_the_drum_rack() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let dgrid = s.h.doc().tracks[&s.drums].instrument_zone.unwrap();
    let rack = plugged(&mut s.h, dgrid, ins::DRUM_RACK, (0.0, 0.0));
    s.h.apply("solo", [Op::SetTrackFlag { id: s.drums, flag: TrackFlag::Solo, on: true }]).unwrap();
    let plain = render(s.h.doc(), 48_000);
    assert!(rms(&plain.0) > 0.0);
    // unplugged, its clip's notes go nowhere
    let roll = sat_modules::feeds(s.h.doc(), s.drums)[0];
    s.h.apply("unplug", sat_modules::unplug_ops(s.h.doc(), roll)).unwrap();
    assert_eq!(rms(&render(s.h.doc(), 48_000).0), 0.0, "no gate cabled: no notes");
    // a 4 hz square as its gate
    let (lfo, op) = sat_modules::add_module(s.h.doc(), dgrid, ins::LFO, (0.0, 0.0));
    s.h.apply("lfo", [op]).unwrap();
    let set =
        |param: &str, value| Op::SetValue { target: ParamTarget::Module { module: lfo, param: param.into() }, value };
    s.h.apply("square", [set("rate", 4.0), set("wave", 3.0)]).unwrap();
    assert_eq!(rms(&render(s.h.doc(), 48_000).0), 0.0);
    cabled(&mut s.h, lfo, "uni", rack, "gate");
    let played = render(s.h.doc(), 48_000);
    assert!(rms(&played.0) > 0.01, "the gate plays the rack: {}", rms(&played.0));
    for k in 1..4 {
        let at = k * 12_000;
        assert!(
            rms(&played.0[at - 3_000..at]) < 0.5 * rms(&played.0[at..at + 3_000]),
            "a hit every quarter second: {k} {} {}",
            rms(&played.0[at - 3_000..at]),
            rms(&played.0[at..at + 3_000])
        );
    }
    assert_eq!(played, render(s.h.doc(), 48_000), "deterministic");
    s.h.undo();
    s.h.undo();
    s.h.undo();
    s.h.undo();
    assert_eq!(render(s.h.doc(), 48_000), plain);
}

#[test]
fn a_note_split_sends_each_range_to_its_own_808() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let src = sat_modules::clip_sources(s.h.doc(), s.bass_clip)[0];
    let a = plugged(&mut s.h, g, ins::BASS_808, (0.0, 0.0));
    let one = render(s.h.doc(), 48_000);
    assert!(rms(&one.0) > 0.01);
    let (split, op) = sat_modules::add_module(s.h.doc(), g, ins::NOTE_SPLIT, (0.0, 300.0));
    s.h.apply("split", [op]).unwrap();
    let cable = |h: &mut sat_doc::History, a: ModuleId, pa: &str, b: ModuleId| {
        cabled(h, a, pa, b, "gate");
    };
    let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
    // the whole keyboard on out 4 to the first 808: as before
    s.h.apply("range", [set(split, "lo4", 0.0), set(split, "hi4", 127.0)]).unwrap();
    cable(&mut s.h, src, "gate", split);
    cabled(&mut s.h, src, "pitch", split, "pitch");
    cable(&mut s.h, split, "4", a);
    assert_eq!(render(s.h.doc(), 48_000), one);
    // a second 808 on out 1, set to a key nothing plays: silent
    let b = plugged(&mut s.h, g, ins::BASS_808, (300.0, 0.0));
    cable(&mut s.h, split, "1", b);
    s.h.apply("range", [set(split, "lo1", 127.0), set(split, "hi1", 127.0)]).unwrap();
    assert_eq!(render(s.h.doc(), 48_000), one, "nothing in its range");
    assert!(sat_modules::shapes_notes(s.h.doc(), &ParamTarget::Module { module: split, param: "lo1".into() }));
    // over the whole keyboard it doubles the bass
    s.h.apply("range", [set(split, "lo1", 0.0)]).unwrap();
    let both = render(s.h.doc(), 48_000);
    assert!(rms(&both.0) > rms(&one.0) * 1.5, "{} {}", rms(&both.0), rms(&one.0));
    // out 4 shut: the second 808 plays alone, as the first did
    s.h.apply("range", [set(split, "lo4", 127.0)]).unwrap();
    assert_eq!(render(s.h.doc(), 48_000), one);
    // each 808's knobs reach it live
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    assert!(c.param_command(&ParamTarget::Module { module: b, param: "decay".into() }, 0.5).is_some());
}

#[test]
fn an_lfo_on_euclid_pulses_plays_the_clip_live() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let doc = s.h.doc();
    let (g, src) = (doc.tracks[&s.bass].instrument_zone.unwrap(), doc.tracks[&s.bass].source_zone.unwrap());
    let roll = sat_modules::clip_sources(doc, s.bass_clip)[0];
    let bass = plugged(&mut s.h, g, ins::BASS_808, (0.0, 0.0));
    let (euclid, op) = sat_modules::add_module(s.h.doc(), src, sat_modules::EUCLID, (0.0, 200.0));
    s.h.apply("euclid", [op]).unwrap();
    let mut ops = sat_modules::play_ops(s.h.doc(), s.bass, euclid, s.bass_clip);
    ops.extend(sat_modules::blocks::switch(s.h.doc(), roll, s.bass_clip, false));
    s.h.apply("play euclid", ops).unwrap();
    cabled(&mut s.h, euclid, "pitch", bass, "pitch");
    cabled(&mut s.h, euclid, "gate", bass, "gate");
    let plain = render(s.h.doc(), 96_000);
    assert!(rms(&plain.0) > 0.01);
    // a slow square lfo on the pulses knob
    let (lfo, op) = sat_modules::add_module(s.h.doc(), g, ins::LFO, (0.0, 300.0));
    s.h.apply("lfo", [op]).unwrap();
    let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
    s.h.apply("square", [set(lfo, "rate", 0.5), set(lfo, "wave", 3.0)]).unwrap();
    let from = PortRef::new(lfo, "uni");
    assert_eq!(sat_modules::route_zone(s.h.doc(), &from, euclid), Some(src), "a cable reaches a generator's knob");
    let id = ModRouteId::new();
    let route =
        |depth| Op::SetModRoute { id, route: Some(ModRoute::new(id, src, from.clone(), euclid, "hits", depth)) };
    // at no depth nothing changes
    s.h.apply("route", [route(0.0)]).unwrap();
    assert_eq!(render(s.h.doc(), 96_000), plain);
    // a quarter turn: 4 to 20 pulses, picked as each note starts
    s.h.apply("depth", [route(0.25)]).unwrap();
    assert!(sat_modules::live::clip_is_live(s.h.doc(), s.bass_clip));
    let live = render(s.h.doc(), 96_000);
    assert_ne!(live, plain, "the lfo moves the pulses");
    assert_eq!(live, render(s.h.doc(), 96_000), "deterministic");
    // every other knob it has too: each one counts, however many there are
    let mut was = live;
    for key in ["rot", "note", "acc", "gate", "vel", "swing", "steps", "rate"] {
        let id = ModRouteId::new();
        let route = ModRoute::new(id, src, from.clone(), euclid, key, if key == "rate" { 1.0 } else { 0.3 });
        s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
        let now = render(s.h.doc(), 96_000);
        // (the 808 plays as long as it likes, and swing needs odd hits)
        assert!(now != was || ["gate", "swing", "acc"].contains(&key), "{key}");
        was = now;
    }
    assert_eq!(sat_modules::live::knobs(s.h.doc(), s.bass_clip, euclid).len(), 9);
}

#[test]
fn a_track_plays_as_many_voices_as_its_knob_says() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let target = ParamTarget::Module { module: ids[3], param: ins::VOICES.into() };
    let was = render(s.h.doc(), 48_000);
    assert_eq!(sat_compile::build_patch(s.h.doc(), g).unwrap().0.room, 8);
    s.h.apply("voices", [Op::SetValue { target: target.clone(), value: 100.0 }]).unwrap();
    assert_eq!(sat_compile::build_patch(s.h.doc(), g).unwrap().0.room, 100);
    assert!(sat_modules::shapes_notes(s.h.doc(), &target), "turning it makes room");
    assert_eq!(render(s.h.doc(), 48_000), was, "voices that don't play add nothing");
}

#[test]
fn a_note_split_grows_to_sixteen_outputs() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let src = sat_modules::clip_sources(s.h.doc(), s.bass_clip)[0];
    let (a, op) = sat_modules::add_module(s.h.doc(), g, ins::BASS_808, (0.0, 0.0));
    let mut op = vec![op];
    ins::plug_in(s.h.doc(), &mut op);
    let (split, more) = sat_modules::add_module(s.h.doc(), g, ins::NOTE_SPLIT, (0.0, 300.0));
    s.h.apply("add", op).unwrap();
    let one = render(s.h.doc(), 48_000);
    s.h.apply("add", [more]).unwrap();
    let shown = |h: &History| sat_modules::ports_shown(&h.doc().modules[&split]).len();
    assert_eq!(shown(&s.h), 6, "four, as ever");
    let outs = |n| Op::SetValue { target: ParamTarget::Module { module: split, param: ins::OUTPUTS.into() }, value: n };
    s.h.apply("sixteen", [outs(16.0)]).unwrap();
    assert_eq!(shown(&s.h), 18);
    for (a, pa, b, pb) in [(src, "pitch", split, "pitch"), (src, "gate", split, "gate"), (split, "16", a, "gate")] {
        cabled(&mut s.h, a, pa, b, pb);
    }
    assert_eq!(render(s.h.doc(), 48_000), one, "the last passes every note");
    // back to four: the cable waits
    s.h.apply("four", [outs(4.0)]).unwrap();
    assert_ne!(render(s.h.doc(), 48_000), one);
}

#[test]
fn cables_back_in_a_voice_patch_feed_back_a_sample_late() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let [vco, filter, vca, _out, _adsr] = ids[..] else { panic!() };
    let cable = |h: &mut History, a: ModuleId, pa: &str, b: ModuleId, pb: &str| {
        let ops = sat_modules::patch(h.doc(), &PortRef::new(a, pa), &PortRef::new(b, pb), None).unwrap();
        h.apply("cable", ops).unwrap();
    };
    // vco -> mixer -> filter, and the vca's output back into the mixer: a
    // cycle, broken at that cable
    let (mix, op) = sat_modules::add_module(s.h.doc(), g, ins::MIXER, (0.0, 300.0));
    s.h.apply("mixer", [op]).unwrap();
    cable(&mut s.h, vco, "out", mix, "1");
    cable(&mut s.h, mix, "out", filter, "in");
    let plain = render(s.h.doc(), 48_000);
    assert!(sat_modules::feedback_cables(s.h.doc(), g).is_empty());
    cable(&mut s.h, vca, "out", mix, "2");
    let back = sat_modules::feedback_cables(s.h.doc(), g);
    assert_eq!(back.len(), 1);
    assert_eq!(s.h.doc().cables[&back[0]].to, PortRef::new(mix, "2"));
    let (patch, _) = sat_compile::build_patch(s.h.doc(), g).unwrap();
    assert_eq!(patch.feedback.len(), 1);
    assert!(patch.mods.len() >= 7, "nothing in the cycle is left out");
    let fm = render(s.h.doc(), 48_000);
    assert_ne!(fm, plain, "the feedback changes the sound");
    assert!(fm.0.iter().all(|x| x.is_finite()));
    assert_eq!(fm, render(s.h.doc(), 48_000), "deterministic");
    // a module into itself feeds back too
    cable(&mut s.h, mix, "out", mix, "3");
    assert_eq!(sat_modules::feedback_cables(s.h.doc(), g).len(), 2);
    assert_eq!(sat_compile::build_patch(s.h.doc(), g).unwrap().0.feedback.len(), 2);
}

#[test]
fn a_send_on_one_track_reaches_a_receive_on_another() {
    use sat_modules::{bus, fx, instrument as ins};
    let mut s = song();
    let cable = |h: &mut History, a: PortRef, b: PortRef| {
        let ops = sat_modules::patch(h.doc(), &a, &b, None).expect("the cable fits");
        h.apply("cable", ops).unwrap();
    };
    let set = |h: &mut History, m: ModuleId, key: &str, v: f32| {
        h.apply("set", [Op::SetValue { target: ParamTarget::Module { module: m, param: key.into() }, value: v }])
            .unwrap();
    };
    // the kick's fx sends it to bus 3, the bass's comp hears it on its side chain
    let kick_fx = s.h.doc().tracks[&s.drums].fx_zones[0];
    let bass_fx = s.h.doc().tracks[&s.bass].fx_zones[0];
    let (send, ops) = fx::insert(s.h.doc(), kick_fx, fx::FX_SEND);
    s.h.apply("send", ops).unwrap();
    let (comp, ops) = fx::insert(s.h.doc(), bass_fx, fx::COMP);
    s.h.apply("comp", ops).unwrap();
    set(&mut s.h, comp, "thresh", -40.0);
    set(&mut s.h, comp, "ratio", 20.0);
    let (recv, op) = sat_modules::add_module(s.h.doc(), bass_fx, fx::FX_RECEIVE, (0.0, 300.0));
    s.h.apply("receive", [op]).unwrap();
    cable(&mut s.h, PortRef::new(recv, "out"), PortRef::new(comp, "side"));
    set(&mut s.h, recv, bus::BUS, 2.0);
    let apart = render(s.h.doc(), 48_000);
    assert!(sat_modules::shapes_notes(s.h.doc(), &ParamTarget::Module { module: send, param: bus::BUS.into() }));
    set(&mut s.h, send, bus::BUS, 2.0);
    let ducked = render(s.h.doc(), 48_000);
    // the last of the buses does the same
    for m in [send, recv] {
        set(&mut s.h, m, bus::BUS, bus::BUSES as f32 - 1.0);
    }
    assert_eq!(render(s.h.doc(), 48_000), ducked);
    assert_eq!(bus::offered(s.h.doc()), bus::BUSES);
    for m in [send, recv] {
        set(&mut s.h, m, bus::BUS, 2.0);
    }
    assert_eq!(bus::offered(s.h.doc()), 8);
    assert!(ducked.0.iter().all(|x| x.is_finite()));
    assert!(rms(&ducked.0) < rms(&apart.0) * 0.95, "the kick ducks the bass: {} vs {}", rms(&ducked.0), rms(&apart.0));
    assert_eq!(render(s.h.doc(), 48_000), ducked, "deterministic");
    // a copied schedule has its own buses; other block sizes play the same
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    assert_eq!(sat_engine::render(c.schedule.clone(), 0, 48_000, BLOCK), ducked);
    assert_eq!(sat_engine::render(c.schedule, 0, 48_000, BLOCK), ducked);
    let odd = compile(s.h.doc(), SR, 1000).unwrap();
    assert_eq!(sat_engine::render(odd.schedule, 0, 48_000, 1000), ducked, "block size changes nothing");

    // voice patches send and hear control signals: the lead's envelope
    // bends the bass's oscillator
    let lead = s.h.doc().tracks[&s.lead].instrument_zone.unwrap();
    let bass = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (ops, lead_ids) = synth(s.h.doc(), lead, &[]);
    s.h.apply("lead patch", ops).unwrap();
    let (ops, bass_ids) = synth(s.h.doc(), bass, &[]);
    s.h.apply("bass patch", ops).unwrap();
    let (cv_send, op) = sat_modules::add_module(s.h.doc(), lead, ins::BUS_SEND, (300.0, 400.0));
    s.h.apply("cv send", [op]).unwrap();
    let (cv_recv, op) = sat_modules::add_module(s.h.doc(), bass, ins::BUS_RECEIVE, (0.0, 400.0));
    s.h.apply("cv receive", [op]).unwrap();
    cable(&mut s.h, PortRef::new(cv_recv, "out"), PortRef::new(bass_ids[0], "fm"));
    set(&mut s.h, bass_ids[0], "fm", 0.5);
    let alone = render(s.h.doc(), 96_000);
    cable(&mut s.h, PortRef::new(lead_ids[4], "env"), PortRef::new(cv_send, "in"));
    let (patch, _) = sat_compile::build_patch(s.h.doc(), bass).unwrap();
    assert!(patch.buses.is_none(), "unlinked, no buses");
    let bent = render(s.h.doc(), 96_000);
    // nothing changes before the lead comes in, half way
    assert!(bent.0[..48_000] == alone.0[..48_000]);
    assert!(bent.0[48_000..] != alone.0[48_000..], "the lead's envelope reaches the bass");
    assert_eq!(render(s.h.doc(), 96_000), bent, "deterministic");
    let odd = compile(s.h.doc(), SR, 1000).unwrap();
    assert_eq!(sat_engine::render(odd.schedule, 0, 96_000, 1000), bent, "block size changes nothing");
    // on another bus the bass hears nothing
    set(&mut s.h, cv_recv, bus::BUS, 5.0);
    assert!(render(s.h.doc(), 96_000) == alone);
}

#[test]
fn a_sampler_or_808_can_play_into_the_fx_on_its_own() {
    use sat_modules::{fx, instrument as ins};
    let mut s = song();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let fxz = s.h.doc().tracks[&s.bass].fx_zones[0];
    let a = plugged(&mut s.h, g, ins::BASS_808, (0.0, 0.0));
    let bass = s.bass;
    let track = |doc: &Document| sat_compile::render_track(doc, &Default::default(), SR, bass).unwrap();
    let one = track(s.h.doc());
    assert!(rms(&one.0) > 0.01);
    // the track's fx turns everything down
    let (quiet, ops) = fx::insert(s.h.doc(), fxz, fx::UTILITY);
    s.h.apply("utility", ops).unwrap();
    let gain = ParamTarget::Module { module: quiet, param: "gain".into() };
    s.h.apply("gain", [Op::SetValue { target: gain, value: -60.0 }]).unwrap();
    let down = track(s.h.doc());
    assert!(rms(&down.0) < rms(&one.0) * 0.01);
    // the 808's own out straight to the fx out skips it
    let out = s.h.doc().modules_on(fxz).find(|m| m.kind == fx::FX_OUT).unwrap().id;
    let ops = sat_modules::patch(s.h.doc(), &PortRef::new(a, "out"), &PortRef::new(out, "in"), None)
        .expect("instrument to fx is forward");
    s.h.apply("own out", ops).unwrap();
    let own = render(s.h.doc(), 48_000);
    let own_track = track(s.h.doc());
    assert!(own.0.iter().all(|x| x.is_finite()));
    assert!(rms(&own_track.0) > rms(&one.0) * 0.5, "{} vs {}", rms(&own_track.0), rms(&one.0));
    assert!(render(s.h.doc(), 48_000) == own, "deterministic");
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    assert!(sat_engine::render(c.schedule.clone(), 0, 48_000, BLOCK) == own, "a copy plays the same");
    let odd = compile(s.h.doc(), SR, 1000).unwrap();
    assert!(sat_engine::render(odd.schedule, 0, 48_000, 1000) == own, "block size changes nothing");
    // a second 808 without an out of its own still goes through the fx
    let b = plugged(&mut s.h, g, ins::BASS_808, (300.0, 0.0));
    let level = ParamTarget::Module { module: b, param: "level".into() };
    s.h.apply("loud", [Op::SetValue { target: level, value: 6.0 }]).unwrap();
    let two = track(s.h.doc());
    let diff = two.0.iter().zip(&own_track.0).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
    assert!(diff < 0.01, "the second 808 is turned down by the fx: {diff}");
}

#[test]
fn oscillators_play_built_in_and_own_wavetables() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (ops, ids) = synth(s.h.doc(), grid, &[]);
    s.h.apply("patch", ops).unwrap();
    let (osc, op) = sat_modules::add_module(s.h.doc(), grid, ins::WAVETABLE, (196.0, 300.0));
    let from = PortRef::new(ids[1], "in");
    let old = s.h.doc().cables.values().find(|k| k.to == from).unwrap().id;
    let link = Op::Connect { id: CableId::new(), from: PortRef::new(osc, "out"), to: from };
    s.h.apply("wavetable", [op, Op::Disconnect { id: old }, link]).unwrap();
    let table = ParamTarget::Module { module: osc, param: ins::TABLE.into() };
    assert!(sat_modules::shapes_notes(s.h.doc(), &table), "another table is another schedule");
    let audio = AudioId::new();
    let tone: Vec<f32> = (0..4096)
        .map(|i| (i as f32 * std::f32::consts::TAU / 2048.0 * if i < 2048 { 1.0 } else { 3.0 }).sin())
        .collect();
    let mut sounds = sat_compile::Sounds::new();
    sounds.insert(audio, std::sync::Arc::new(sat_engine::Sample::from_interleaved(48_000.0, 1, &tone)));
    let play = |doc: &Document, sounds: &sat_compile::Sounds| {
        let c = sat_compile::compile_with(doc, 48_000.0, 512, sounds).unwrap();
        sat_engine::render(c.schedule, 0, 24_000, 512).0
    };
    let built_in = play(s.h.doc(), &sounds);
    s.h.apply("own", [Op::SetValue { target: table.clone(), value: ins::OWN_TABLE as f32 }]).unwrap();
    let silent = play(s.h.doc(), &sounds);
    let file = AudioFile { id: audio, name: "t".into(), file: "t.wav".into(), rate: 48_000, channels: 1, frames: 4096 };
    s.h.apply("wav", [Op::AddAudio { file }, Op::SetModuleAudio { module: osc, audio: Some(audio) }]).unwrap();
    let own = play(s.h.doc(), &sounds);
    assert!(rms(&built_in) > rms(&silent) && rms(&own) > rms(&silent));
    assert_ne!(built_in, own);
    // the table made from a sound is kept while the sound is
    let sound = &sounds[&audio];
    let (a, b) = (sat_engine::wavetable_of(sound).unwrap(), sat_engine::wavetable_of(sound).unwrap());
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    assert_eq!(a.frames(), 2);
}

#[test]
fn a_tape_colours_the_track_and_hisses_when_told_to() {
    use sat_modules::fx;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].fx_zones[0];
    let play = |doc: &Document| {
        let c = sat_compile::compile(doc, 48_000.0, 512).unwrap();
        sat_engine::render(c.schedule, 0, 24_000, 512).0
    };
    let dry = play(s.h.doc());
    let (tape, ops) = fx::insert(s.h.doc(), grid, fx::TAPE);
    s.h.apply("insert", ops).unwrap();
    let wet = play(s.h.doc());
    assert_ne!(dry, wet);
    assert!((0.5..2.0).contains(&(rms(&wet) / rms(&dry))), "{} {}", rms(&wet), rms(&dry));
    let hiss = ParamTarget::Module { module: tape, param: "hiss".into() };
    s.h.apply("hiss", [Op::SetValue { target: hiss, value: -20.0 }]).unwrap();
    assert!(rms(&play(s.h.doc())) > rms(&wet));
}

#[test]
fn a_granular_plays_its_sound_at_the_notes_pitch() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (ops, ids) = synth(s.h.doc(), grid, &[]);
    s.h.apply("patch", ops).unwrap();
    let (cloud, op) = sat_modules::add_module(s.h.doc(), grid, ins::GRANULAR, (196.0, 300.0));
    let to = PortRef::new(ids[1], "in");
    let old = s.h.doc().cables.values().find(|k| k.to == to).unwrap().id;
    let link = Op::Connect { id: CableId::new(), from: PortRef::new(cloud, "out"), to };
    s.h.apply("cloud", [op, Op::Disconnect { id: old }, link]).unwrap();
    let audio = AudioId::new();
    let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * std::f32::consts::TAU * 110.0 / 48_000.0).sin()).collect();
    let mut sounds = sat_compile::Sounds::new();
    sounds.insert(audio, std::sync::Arc::new(sat_engine::Sample::from_interleaved(48_000.0, 1, &tone)));
    let play = |doc: &Document| {
        let c = sat_compile::compile_with(doc, 48_000.0, 512, &sounds).unwrap();
        sat_engine::render(c.schedule, 0, 24_000, 512).0
    };
    let silent = play(s.h.doc());
    let file =
        AudioFile { id: audio, name: "t".into(), file: "t.wav".into(), rate: 48_000, channels: 1, frames: 48_000 };
    s.h.apply("wav", [Op::AddAudio { file }, Op::SetModuleAudio { module: cloud, audio: Some(audio) }]).unwrap();
    let own = play(s.h.doc());
    assert!(rms(&own) > rms(&silent) + 0.01, "{} {}", rms(&own), rms(&silent));
    // a root an octave lower plays it an octave higher
    let root = ParamTarget::Module { module: cloud, param: "root".into() };
    s.h.apply("root", [Op::SetValue { target: root, value: 48.0 }]).unwrap();
    assert_ne!(own, play(s.h.doc()));
}

#[test]
fn a_convolution_answers_as_its_space_or_its_own_sound() {
    use sat_modules::fx;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].fx_zones[0];
    let (conv, ops) = fx::insert(s.h.doc(), grid, fx::CONVOLUTION);
    s.h.apply("insert", ops).unwrap();
    let set =
        |k: &str, v: f32| Op::SetValue { target: ParamTarget::Module { module: conv, param: k.into() }, value: v };
    let audio = AudioId::new();
    // two clicks, a tenth of a second apart
    let mut clicks = vec![0.0; 9600];
    (clicks[0], clicks[4800]) = (1.0, 1.0);
    let mut sounds = sat_compile::Sounds::new();
    sounds.insert(audio, std::sync::Arc::new(sat_engine::Sample::from_interleaved(48_000.0, 1, &clicks)));
    let play = |doc: &Document| {
        let c = sat_compile::compile_with(doc, 48_000.0, 512, &sounds).unwrap();
        sat_engine::render(c.schedule, 0, 24_000, 512).0
    };
    s.h.apply("dry", [set("mix", 0.0)]).unwrap();
    let dry = play(s.h.doc());
    s.h.apply("wet", [set("mix", 1.0), set("lowcut", 20.0)]).unwrap();
    let church = play(s.h.doc());
    s.h.apply("hall", [set("space", 3.0)]).unwrap();
    let hall = play(s.h.doc());
    assert_ne!(church, hall);
    for (name, y) in [("church", &church), ("hall", &hall)] {
        let ratio = rms(y) / rms(&dry);
        assert!((0.3..2.5).contains(&ratio), "{name}: {ratio}");
    }
    // its own sound: silent until there is one
    s.h.apply("own", [set("space", fx::OWN_SPACE as f32)]).unwrap();
    assert!(rms(&play(s.h.doc())) < 0.9 * rms(&dry));
    let file = AudioFile { id: audio, name: "c".into(), file: "c.wav".into(), rate: 48_000, channels: 1, frames: 9600 };
    s.h.apply("wav", [Op::AddAudio { file }, Op::SetModuleAudio { module: conv, audio: Some(audio) }]).unwrap();
    assert!(rms(&play(s.h.doc())) > 0.5 * rms(&dry));
    // a macro on what is fixed when compiled asks for another schedule
    for (key, fixed) in [("size", true), ("mix", false)] {
        let (i, ops) = sat_modules::macros::learn(s.h.doc(), conv, key).unwrap();
        s.h.apply("learn", ops).unwrap();
        assert_eq!(sat_modules::macros::drives_notes(s.h.doc(), grid, i), fixed, "{key}");
    }
}

#[test]
fn notes_follow_their_curves_through_a_tempo_change() {
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let (ops, _) = synth(s.h.doc(), grid, &[]);
    s.h.apply("patch", ops).unwrap();
    let (p, _) =
        s.h.doc().placements.values().map(|p| (*p, 0)).find(|(p, _)| s.h.doc().clips[&p.clip].track == s.bass).unwrap();
    let module = sat_modules::editing_source(s.h.doc(), p.clip).unwrap();
    let id = CurveId::new();
    let at = |tick, value| Breakpoint { tick: Ticks(tick), value, curve: Curve::Linear };
    let curves = NoteCurves { bend: vec![at(0, 0.0), at(1_920, 12.0)].into(), ..NoteCurves::default() };
    let note = |curves| Note {
        start: Ticks(0),
        len: Ticks(3_840),
        pitch: 48,
        velocity: 1.0,
        chance: 1.0,
        expr: Expr { curves, ..Expr::NONE },
    };
    let mut play = |c: Option<CurveId>| {
        s.h.apply("note", [Op::WritePattern { module, clip: p.clip, notes: vec![note(c)].into() }]).unwrap();
        sat_compile::render_track(s.h.doc(), &Default::default(), SR, s.bass).unwrap().0
    };
    let plain = play(None);
    assert_eq!(plain, play(Some(id)), "a curve that is not there bends nothing");
    s.h.apply("curves", [Op::SetCurves { id, curves }]).unwrap();
    let mut play = |c: Option<CurveId>| {
        s.h.apply("note", [Op::WritePattern { module, clip: p.clip, notes: vec![note(c)].into() }]).unwrap();
        let from = s.h.doc().tempo_map().unwrap().tick_to_sample(p.start, SR) as usize;
        let to = s.h.doc().tempo_map().unwrap().tick_to_sample(p.start + Ticks(1_920), SR) as usize;
        let l = sat_compile::render_track(s.h.doc(), &Default::default(), SR, s.bass).unwrap().0;
        let cycles = |r: std::ops::Range<usize>| l[r].windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        (cycles(from..from + 6_000), cycles(to..to + 6_000))
    };
    let (flat, bent) = (play(None), play(Some(id)));
    assert!(bent.0 < flat.0 * 5 / 4 + 2, "in tune at first: {bent:?} against {flat:?}");
    assert!(bent.1 > flat.1 * 7 / 4, "an octave up by the third beat: {bent:?} against {flat:?}");
    // slower from the note's start on: it still gets there on the third beat
    let lane = s.h.doc().tempo_lane;
    let bpm = |tick, value| Breakpoint { tick, value, curve: Curve::Hold };
    let slow = vec![bpm(Ticks(0), 120.0), bpm(p.start + Ticks(960), 60.0)];
    s.h.apply("tempo", [Op::SetLanePoints { id: lane, points: slow.into() }]).unwrap();
    let mut play = |c: Option<CurveId>| {
        s.h.apply("note", [Op::WritePattern { module, clip: p.clip, notes: vec![note(c)].into() }]).unwrap();
        let to = s.h.doc().tempo_map().unwrap().tick_to_sample(p.start + Ticks(1_920), SR) as usize;
        let l = sat_compile::render_track(s.h.doc(), &Default::default(), SR, s.bass).unwrap().0;
        let cycles = |r: std::ops::Range<usize>| l[r].windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        (cycles(to - 48_000..to - 42_000), cycles(to..to + 6_000))
    };
    let (flat, bent) = (play(None), play(Some(id)));
    assert!(bent.1 > flat.1 * 7 / 4, "{bent:?} against {flat:?}");
    assert!(bent.0 < flat.0 * 5 / 3, "half way at the second beat: {bent:?} against {flat:?}");
}

#[test]
fn audio_and_control_go_into_each_other() {
    use sat_modules::{fx, instrument as ins, patch, route_zone};
    let mut s = song();
    let tr = s.h.doc().tracks[&s.bass].clone();
    let (inst, fxz) = (tr.instrument_zone.unwrap(), tr.fx_zones[0]);
    let (ops, ids) = synth(s.h.doc(), inst, &[]);
    s.h.apply("patch", ops).unwrap();
    let [vco, filter, _vca, _out, adsr] = ids[..] else { panic!() };
    let add = |h: &mut sat_doc::History, zone, kind| {
        let (m, op) = sat_modules::add_module(h.doc(), zone, kind, (90.0, 500.0));
        h.apply("add", [op]).unwrap();
        m
    };
    let cable = |h: &mut sat_doc::History, a: ModuleId, pa: &str, b: ModuleId, pb: &str| {
        let ops = patch(h.doc(), &PortRef::new(a, pa), &PortRef::new(b, pb), None).expect(pb);
        h.apply("cable", ops).unwrap();
    };
    let mut last = render(s.h.doc(), 24_000);
    let mut changed = |doc: &Document, what: &str| {
        let now = render(doc, 24_000);
        assert!(now.0.iter().all(|x| x.is_finite()), "{what}");
        assert_ne!(now, last, "{what}");
        last = now;
    };
    // one fm op into another's fm, cabled by hand
    let (op1, op2) = (add(&mut s.h, inst, ins::FM_OP), add(&mut s.h, inst, ins::FM_OP));
    cable(&mut s.h, op2, "out", filter, "in");
    changed(s.h.doc(), "an fm op plays");
    cable(&mut s.h, op1, "out", op2, "fm");
    changed(s.h.doc(), "audio into fm");
    // an lfo as a ring mod's carrier
    let (ring, lfo) = (add(&mut s.h, inst, ins::RING), add(&mut s.h, inst, ins::LFO));
    cable(&mut s.h, op2, "out", ring, "in");
    cable(&mut s.h, ring, "out", filter, "in");
    cable(&mut s.h, lfo, "out", ring, "carrier");
    changed(s.h.doc(), "control into audio");
    // audio on a knob, and control into an fx input
    let zone = route_zone(s.h.doc(), &PortRef::new(vco, "out"), filter).unwrap();
    let id = ModRouteId::new();
    let route = ModRoute::new(id, zone, PortRef::new(vco, "out"), filter, "cutoff", 0.3);
    s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
    changed(s.h.doc(), "audio on a knob");
    let (fx_ring, ops) = fx::insert(s.h.doc(), fxz, fx::RING_MOD);
    s.h.apply("fx", ops).unwrap();
    changed(s.h.doc(), "a ring mod in the fx");
    cable(&mut s.h, adsr, "env", fx_ring, "carrier");
    changed(s.h.doc(), "the envelope as the carrier");
    // a sampler's sound goes anywhere, a plugin's only to the fx
    let smp = add(&mut s.h, inst, ins::SAMPLER);
    assert!(patch(s.h.doc(), &PortRef::new(smp, "out"), &PortRef::new(filter, "in"), None).is_some());
    assert!(patch(s.h.doc(), &PortRef::new(smp, "out"), &PortRef::new(fx_ring, "carrier"), None).is_some());
}

/// The lowest and highest of each 256 samples of the last few.
fn spans(p: &sat_engine::Probe) -> Vec<(f32, f32)> {
    let at = p.written() as i64;
    (1..60).map(|i| p.range(at - i * 256, at - (i - 1) * 256)).collect()
}

/// Plays `c` for `frames`, looking at `keys`, and returns what came out.
fn play_looking(c: &mut sat_compile::Compiled, keys: &[u64], workers: usize) -> (Vec<f32>, std::sync::Arc<Probes>) {
    let probes = std::sync::Arc::new(Probes::default());
    c.schedule.set_probes(&probes);
    probes.show(keys, &[]);
    let (e, mut h) = engine(c.schedule.clone(), 0);
    let mut e = e.with_workers(workers, || true);
    h.send(Command::Play).unwrap();
    let mut out = Vec::new();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    for _ in 0..24_000 / BLOCK {
        e.process(&mut l, &mut r);
        out.extend_from_slice(&l);
    }
    (out, probes)
}

#[test]
fn signals_can_be_looked_at_without_changing_the_sound() {
    use sat_modules::{fx, instrument as ins, signals::port_key};
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let fxz = s.h.doc().tracks[&s.bass].fx_zones[0];
    let (ops, ids) = synth(s.h.doc(), grid, &[]);
    s.h.apply("patch", ops).unwrap();
    let (drive, ops) = fx::insert(s.h.doc(), fxz, fx::DRIVE);
    s.h.apply("drive", ops).unwrap();
    // an lfo cabled to nothing: only a pinned scope keeps its output
    let (lfo, op) = sat_modules::add_module(s.h.doc(), grid, ins::LFO, (0.0, 400.0));
    s.h.apply("lfo", [op]).unwrap();
    let lfo_out = PortRef::new(lfo, "out");
    let env = s.h.doc().modules_on(grid).find(|m| m.kind == ins::ADSR).unwrap().id;
    let ports = [PortRef::new(env, "env"), PortRef::new(ids[1], "out"), PortRef::new(drive, "out"), lfo_out.clone()];
    let keys = ports.each_ref().map(port_key);
    let mut c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let (plain, probes) = play_looking(&mut c, &[], 0);
    assert!(keys.iter().all(|k| probes.get(*k).is_none()));
    for workers in [0, 2] {
        let mut c = compile(s.h.doc(), SR, BLOCK).unwrap();
        let (seen, probes) = play_looking(&mut c, &keys, workers);
        assert_eq!(seen, plain, "looking changes nothing");
        let of = |i: usize| probes.get(keys[i]).unwrap();
        let env = spans(of(0));
        assert!(env.iter().any(|v| v.1 > 0.5) && env.iter().all(|v| v.0.is_nan() || (0.0..=1.001).contains(&v.0)));
        for i in [1, 2] {
            assert!(of(i).written() >= 24_000 - BLOCK as u64);
            assert!(spans(of(i)).iter().any(|v| v.1 - v.0 > 0.01), "sound swings");
        }
        assert_eq!(of(3).written(), 0, "a loose output is not made");
    }
    // pinned to the panel, it is
    let pin = ModuleId::new();
    let add = Op::AddModule {
        id: pin,
        grid: fxz,
        kind: fx::SIGNAL.into(),
        name: "lfo".into(),
        params: Default::default(),
        pos: (0.0, 0.0),
    };
    s.h.apply("pin", [add, Op::SetModuleWatch { module: pin, port: Some(lfo_out) }]).unwrap();
    let mut c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let (seen, probes) = play_looking(&mut c, &keys, 0);
    assert_eq!(seen, plain, "a pinned scope changes nothing");
    assert!(spans(probes.get(keys[3]).unwrap()).iter().any(|v| v.1 > 0.01));
    // and goes with its module
    s.h.apply("rm", [Op::RemoveModule { id: lfo }]).unwrap();
    assert!(!s.h.doc().modules.contains_key(&pin));
    s.h.undo();
    assert!(s.h.doc().modules.contains_key(&pin));
}

#[test]
fn an_lfo_among_the_effects_moves_an_effects_knob() {
    use sat_modules::fx;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].fx_zones[0];
    let (eq, ops) = fx::insert(s.h.doc(), grid, fx::EQ);
    s.h.apply("eq", ops).unwrap();
    let before = render(s.h.doc(), 24_000);
    let (lfo, ops) = fx::insert(s.h.doc(), grid, fx::FX_LFO);
    s.h.apply("lfo", ops).unwrap();
    let (follow, ops) = fx::insert(s.h.doc(), grid, fx::FX_FOLLOWER);
    s.h.apply("follower", ops).unwrap();
    assert_eq!(render(s.h.doc(), 24_000), before, "beside the chain they change nothing");
    for (from, port) in [(lfo, "out"), (follow, "env")] {
        let id = ModRouteId::new();
        let route = ModRoute::new(id, grid, PortRef::new(from, port), eq, "low", 0.8);
        s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
        let after = render(s.h.doc(), 24_000);
        let diff = after.0.iter().zip(&before.0).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
        assert!(diff > 0.01, "{port}: {diff}");
        assert_eq!(render(s.h.doc(), 24_000), after, "deterministic");
        // and the knob shows it
        let c = compile(s.h.doc(), SR, BLOCK).unwrap();
        let (mut e, mut h) = engine(c.schedule.clone(), 0);
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
        for _ in 0..12_000 / BLOCK {
            e.process(&mut l, &mut r);
        }
        assert_eq!(c.live_mod(eq, "low").len(), 1);
        s.h.apply("off", [Op::SetModRoute { id, route: None }]).unwrap();
    }
}

#[test]
fn a_parametric_eqs_bands_are_heard_turned_moved_and_shown() {
    use sat_modules::{fx, peq};
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].fx_zones[0];
    let plain = render(s.h.doc(), 24_000);
    let (eq, ops) = fx::insert(s.h.doc(), grid, fx::PEQ);
    s.h.apply("eq", ops).unwrap();
    assert_eq!(render(s.h.doc(), 24_000), plain, "flat it changes nothing");
    let far = |a: &(Vec<f32>, Vec<f32>), b: &(Vec<f32>, Vec<f32>)| {
        a.0.iter().zip(&b.0).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
    };
    // a band more, and one turned
    let knob = |i: usize, part: &str| ParamTarget::Module { module: eq, param: peq::key(i, part).into() };
    let (i, ops) = peq::add(&s.h.doc().modules[&eq], 150.0, 9.0).unwrap();
    s.h.apply("add", ops).unwrap();
    let more = render(s.h.doc(), 24_000);
    assert!(far(&more, &plain) > 0.01);
    assert!(sat_modules::shapes_notes(s.h.doc(), &knob(i, peq::ON)));
    assert!(!sat_modules::shapes_notes(s.h.doc(), &knob(i, peq::GAIN)));
    // its knob is live, and the sound after the eq is there to be seen
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule.clone(), 64);
    for cmd in c.param_commands(&knob(i, peq::GAIN), 0.0) {
        h.send(cmd).unwrap();
    }
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut out = Vec::new();
    for _ in 0..24_000 / BLOCK {
        e.process(&mut l, &mut r);
        out.extend_from_slice(&l);
    }
    let diff = out.iter().zip(&plain.0).skip(12_000).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
    assert!(diff < 1e-3, "turned down it is flat again: {diff}");
    let w = c.watch(eq, 0).expect("a picture");
    assert!(w.last(4096).iter().any(|x| x.0.abs() > 0.01));
    // an lfo moves one
    let (lfo, ops) = fx::insert(s.h.doc(), grid, fx::FX_LFO);
    s.h.apply("lfo", ops).unwrap();
    let id = ModRouteId::new();
    let route = ModRoute::new(id, grid, PortRef::new(lfo, "out"), eq, peq::key(i, peq::GAIN), -0.5);
    s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
    assert!(far(&render(s.h.doc(), 24_000), &more) > 0.01);
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule.clone(), 64);
    h.send(Command::Play).unwrap();
    e.process(&mut l, &mut r);
    assert_eq!(c.live_mod(eq, peq::key(i, peq::GAIN)).len(), 1);
    // and without the band all of it is gone
    let ops = peq::remove(s.h.doc(), eq, i);
    s.h.apply("remove", ops).unwrap();
    assert_eq!(render(s.h.doc(), 24_000), plain);
}

/// The samples where a sound sets in after `gap` samples of quiet or less.
fn onsets(l: &[f32]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    let mut quiet = 1000;
    for (k, x) in l.iter().enumerate() {
        if x.abs() > 1e-4 {
            if quiet >= 400 {
                out.push(k);
            }
            quiet = 0;
        } else {
            quiet += 1;
        }
    }
    out
}

#[test]
fn a_clock_steps_through_a_euclid_a_turing_and_an_arp() {
    use sat_modules::{EUCLID, TURING, clocked, instrument as ins, notefx};
    let mut s = song();
    let doc = s.h.doc();
    let (g, src) = (doc.tracks[&s.bass].instrument_zone.unwrap(), doc.tracks[&s.bass].source_zone.unwrap());
    let roll = sat_modules::clip_sources(doc, s.bass_clip)[0];
    let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
    let cable = |h: &mut History, a: ModuleId, pa: &str, b: ModuleId, pb: &str| {
        let ops = sat_modules::patch(h.doc(), &PortRef::new(a, pa), &PortRef::new(b, pb), None).unwrap();
        h.apply("cable", ops).unwrap();
    };
    // a patch that is only heard while a note is on, alone in the song
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let adsr = ids[4];
    let short = [set(adsr, "a", 0.001), set(adsr, "d", 0.01), set(adsr, "s", 1.0), set(adsr, "r", 0.002)];
    s.h.apply("short", short).unwrap();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    let (clk, op) = sat_modules::add_module(s.h.doc(), g, ins::CLOCK, (0.0, 400.0));
    s.h.apply("clock", [op]).unwrap();
    let pulse = |h: &mut History, len| h.apply("pulse", [set(clk, "len", sat_dsp::sync::length(len))]).unwrap();
    let play = |h: &mut History, m: ModuleId, old: ModuleId| {
        h.apply("unplug", sat_modules::unplug_ops(h.doc(), old)).unwrap();
        h.apply("play", sat_modules::play_ops(h.doc(), s.bass, m, s.bass_clip)).unwrap();
    };
    let near = |a: &[usize], b: &[usize]| {
        assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) < 60), "{a:?} {b:?}");
    };
    let mut old = roll;
    for kind in [EUCLID, TURING] {
        let (m, op) = sat_modules::add_module(s.h.doc(), src, kind, (0.0, 200.0));
        s.h.apply("source", [op]).unwrap();
        play(&mut s.h, m, old);
        old = m;
        if kind == EUCLID {
            s.h.apply("three in eight", [set(m, "steps", 8.0), set(m, "hits", 3.0)]).unwrap();
        }
        // the grid, at 1/16 and at 1/8
        let slow = render(s.h.doc(), 96_000).0;
        s.h.apply("rate", [set(m, "rate", 2.0)]).unwrap();
        let eighths = onsets(&render(s.h.doc(), 96_000).0);
        s.h.apply("rate", [set(m, "rate", 1.0)]).unwrap();
        assert!(eighths.len() > 2, "{kind}: {eighths:?}");
        // a clock on 1/16 plays what the grid does; on 1/8 half as fast
        cable(&mut s.h, clk, "pulse", m, "clock");
        assert_eq!(clocked::clocked_by(s.h.doc(), m), Some(m));
        assert!(sat_modules::live::clip_is_live(s.h.doc(), s.bass_clip));
        pulse(&mut s.h, "1/16");
        near(&onsets(&render(s.h.doc(), 96_000).0), &onsets(&slow));
        pulse(&mut s.h, "1/8");
        near(&onsets(&render(s.h.doc(), 96_000).0), &eighths);
        assert_eq!(render(s.h.doc(), 96_000), render(s.h.doc(), 96_000), "deterministic");
    }
    // an arp on the held notes of a roll: triplets no grid rate has
    let (arp, op) = sat_modules::add_module(s.h.doc(), src, notefx::ARP, (300.0, 200.0));
    s.h.apply("arp", [op, set(arp, "gate", 0.4)]).unwrap();
    let note = |at, pitch, len| Note {
        start: Ticks::sixteenths(at),
        len: Ticks::sixteenths(len),
        ..sat_modules::step_note(Ticks::ZERO, Ticks(1), pitch, 0.8)
    };
    let notes = Vector::from(vec![note(0, 48, 8), note(0, 52, 8), note(12, 55, 4)]);
    s.h.apply("chord", [Op::WritePattern { module: roll, clip: s.bass_clip, notes }]).unwrap();
    chained(&mut s.h, roll, arp);
    play(&mut s.h, arp, old);
    cable(&mut s.h, clk, "pulse", arp, "clock");
    pulse(&mut s.h, "1/8t");
    let held = clocked::held(s.h.doc(), arp, arp, s.bass_clip, 0);
    let pitches: Vec<Vec<u8>> = held.iter().map(|h| h.notes.iter().map(|n| n.pitch).collect()).collect();
    assert_eq!(pitches, [vec![48, 52], vec![55]]);
    let got = onsets(&render(s.h.doc(), 96_000).0);
    // a triplet eighth is 8000 samples: six while the chord is held, then
    // three from the fourth beat
    let want: Vec<usize> = (0..6).chain(9..12).map(|k| k * 8000).collect();
    near(&got, &want);
    // one source's notes clock another: the euclid's three hits
    let ops = [set(clk, "len", sat_dsp::sync::length("1/16"))];
    s.h.apply("back", ops).unwrap();
    let euclid = s.h.doc().modules_on(src).find(|m| m.kind == EUCLID).unwrap().id;
    cable(&mut s.h, euclid, "gate", arp, "clock");
    let got = onsets(&render(s.h.doc(), 96_000).0);
    let want: Vec<usize> = [0, 3, 6, 14].iter().map(|k| k * 6000).collect();
    near(&got, &want);
}

/// A track with two note makers, one of them stepped by a clock: in a region
/// where only the other is enabled, that one plays in its own time.
#[test]
fn a_clock_leaves_alone_the_makers_it_does_not_step() {
    use sat_modules::{EUCLID, blocks, clocked, instrument as ins};
    let mut s = song();
    let doc = s.h.doc();
    let (g, src) = (doc.tracks[&s.bass].instrument_zone.unwrap(), doc.tracks[&s.bass].source_zone.unwrap());
    let roll = sat_modules::clip_sources(doc, s.bass_clip)[0];
    let (ops, _) = synth(doc, g, &[]);
    s.h.apply("patch", ops).unwrap();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    let (eu, op) = sat_modules::add_module(s.h.doc(), src, EUCLID, (0.0, 200.0));
    s.h.apply("euclid", [op]).unwrap();
    s.h.apply("both", sat_modules::play_ops(s.h.doc(), s.bass, eu, s.bass_clip)).unwrap();
    let only = |h: &mut History, on: ModuleId| {
        for m in [roll, eu] {
            h.apply("switch", blocks::switch(h.doc(), m, s.bass_clip, m == on)).unwrap();
        }
    };
    only(&mut s.h, roll);
    let free = render(s.h.doc(), 96_000);
    assert!(rms(&free.0) > 0.001);
    // a clock nothing ever pulses
    let (recv, op) = sat_modules::add_module(s.h.doc(), g, ins::BUS_RECEIVE, (0.0, 400.0));
    s.h.apply("clock", [op]).unwrap();
    let ops = sat_modules::patch(s.h.doc(), &PortRef::new(recv, "out"), &PortRef::new(eu, "clock"), None).unwrap();
    s.h.apply("cable", ops).unwrap();
    let last = sat_modules::clip_sources(s.h.doc(), s.bass_clip)[0];
    assert_eq!(clocked::clocked_in(s.h.doc(), last, s.bass_clip), None);
    assert_eq!(render(s.h.doc(), 96_000), free, "the roll plays on");
    only(&mut s.h, eu);
    assert!(rms(&render(s.h.doc(), 96_000).0) < 1e-4, "the euclid waits for its clock");
}

#[test]
fn sound_colours_play_in_a_patch_and_among_the_effects() {
    use sat_modules::{fx, instrument as ins};
    let mut s = song();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let (vco, filter) = (ids[0], ids[1]);
    let cable = |h: &mut History, a: ModuleId, pa: &str, b: ModuleId, pb: &str| {
        let ops = sat_modules::patch(h.doc(), &PortRef::new(a, pa), &PortRef::new(b, pb), None).unwrap();
        h.apply("cable", ops).unwrap();
    };
    let plain = render(s.h.doc(), 48_000);
    // each in turn between the oscillator and the filter
    for (kind, out) in [(ins::LADDER, "out"), (ins::VOWEL, "out"), (ins::SHAPER, "out"), (ins::BANDS, "mid")] {
        let (m, op) = sat_modules::add_module(s.h.doc(), g, kind, (0.0, 300.0));
        s.h.apply("add", [op]).unwrap();
        cable(&mut s.h, vco, "out", m, "in");
        cable(&mut s.h, m, out, filter, "in");
        let got = render(s.h.doc(), 48_000);
        assert_ne!(got, plain, "{kind}");
        let (a, b) = (rms(&got.0), rms(&plain.0));
        assert!(a > 0.02 * b && a < 4.0 * b, "{kind}: {a} {b}");
        assert!(got.0.iter().all(|x| x.is_finite()));
    }
    cable(&mut s.h, vco, "out", filter, "in");
    assert_eq!(render(s.h.doc(), 48_000), plain);
    // a split that meets again is as loud; the pitch shifter is not silent
    let grid = s.h.doc().tracks[&s.bass].fx_zones[0];
    for kind in [fx::BAND_SPLIT, fx::PITCH] {
        let (_, ops) = fx::insert(s.h.doc(), grid, kind);
        s.h.apply("insert", ops).unwrap();
        let got = render(s.h.doc(), 48_000);
        let ratio = rms(&got.0) / rms(&plain.0);
        assert_ne!(got, plain, "{kind}");
        assert!((0.6..1.3).contains(&ratio), "{kind}: {ratio}");
    }
}

#[test]
fn forty_clips_each_play_a_euclid_of_their_own() {
    use sat_modules::EUCLID;
    let mut s = song();
    let doc = s.h.doc();
    let src = doc.tracks[&s.bass].source_zone.unwrap();
    let (eu, op) = sat_modules::add_module(doc, src, EUCLID, (0.0, 200.0));
    s.h.apply("add", [op]).unwrap();
    let ops = sat_modules::wire(s.h.doc(), eu, s.bass_clip);
    s.h.apply("wire", ops).unwrap();
    let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
    s.h.apply("four in sixteen", [set(eu, "steps", 16.0), set(eu, "hits", 4.0)]).unwrap();
    // a beat each, one after another
    let old: Vec<Op> =
        s.h.doc()
            .placements
            .values()
            .filter(|p| p.clip == s.bass_clip)
            .map(|p| p.id)
            .collect::<Vec<_>>()
            .into_iter()
            .map(|id| Op::RemovePlacement { id })
            .collect();
    s.h.apply("clear", old).unwrap();
    let place = |clip, i: i64| Op::AddPlacement {
        id: PlacementId::new(),
        clip,
        start: Ticks::quarters(i),
        offset: Ticks::ZERO,
        length: Ticks::quarters(1),
    };
    for i in 0..40 {
        let new = ClipId::new();
        s.h.apply("copy", [Op::DuplicateClip { src: s.bass_clip, id: new }, place(new, i)]).unwrap();
        let (own, op) = sat_modules::add_module(s.h.doc(), src, EUCLID, (0.0, 200.0));
        let mut ops = vec![op];
        ops.extend(sat_modules::blocks::follow(s.h.doc(), &ops, Some(new)));
        ops.extend([set(own, "steps", 16.0), set(own, "hits", 4.0)]);
        s.h.apply("add", ops).unwrap();
        s.h.apply("wire", sat_modules::wire(s.h.doc(), own, new)).unwrap();
        // every other one is silent: its own knob, not the others'
        if i % 2 == 1 {
            s.h.apply("none", [set(own, "hits", 0.0)]).unwrap();
        }
    }
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    let doc = s.h.doc();
    assert_eq!(doc.modules_on(src).filter(|m| m.kind == EUCLID).count(), 41);
    let mut by: Vec<(i64, usize)> = doc
        .placements
        .values()
        .filter(|p| doc.clips[&p.clip].track == s.bass)
        .map(|p| (p.start.0, placement_notes(doc, p).len()))
        .collect();
    by.sort();
    assert_eq!(by.len(), 40);
    assert!(by.iter().enumerate().all(|(i, (_, n))| *n == 1 - i % 2), "{by:?}");
    // the last one that plays is heard too
    let at = 38 * 24_000;
    assert!(rms(&render(doc, 39 * 24_000).0[at..]) > 0.001);
}

#[test]
fn a_track_has_as_many_clocks_and_modules_as_it_is_given() {
    use sat_modules::{EUCLID, instrument as ins};
    let mut s = song();
    let doc = s.h.doc();
    let (g, src) = (doc.tracks[&s.bass].instrument_zone.unwrap(), doc.tracks[&s.bass].source_zone.unwrap());
    let roll = sat_modules::clip_sources(doc, s.bass_clip)[0];
    let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
    let cable = |h: &mut History, a: ModuleId, pa: &str, b: ModuleId, pb: &str| {
        let ops = sat_modules::patch(h.doc(), &PortRef::new(a, pa), &PortRef::new(b, pb), None).unwrap();
        h.apply("cable", ops).unwrap();
    };
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let adsr = ids[4];
    let short = [set(adsr, "a", 0.001), set(adsr, "d", 0.01), set(adsr, "s", 1.0), set(adsr, "r", 0.002)];
    s.h.apply("short", short).unwrap();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    s.h.apply("unplug", sat_modules::unplug_ops(s.h.doc(), roll)).unwrap();
    // thirty euclids, each stepped by a clock of its own; only the last has notes
    let mut last = roll;
    for i in 0..30 {
        let (clk, op) = sat_modules::add_module(s.h.doc(), g, ins::CLOCK, (0.0, 400.0 + 10.0 * i as f32));
        s.h.apply("clock", [op, set(clk, "len", sat_dsp::sync::length("1/8"))]).unwrap();
        let (eu, op) = sat_modules::add_module(s.h.doc(), src, EUCLID, (0.0, 200.0 + 10.0 * i as f32));
        s.h.apply("euclid", [op, set(eu, "steps", 8.0), set(eu, "hits", 0.0)]).unwrap();
        s.h.apply("play", sat_modules::play_ops(s.h.doc(), s.bass, eu, s.bass_clip)).unwrap();
        cable(&mut s.h, clk, "pulse", eu, "clock");
        last = eu;
    }
    s.h.apply("four", [set(last, "hits", 4.0)]).unwrap();
    let hits = onsets(&render(s.h.doc(), 96_000).0);
    // every other eighth, where the grid would play every other sixteenth
    assert!(hits.len() >= 3 && hits.windows(2).all(|w| (w[1] - w[0]).abs_diff(24_000) < 60), "{hits:?}");

    // the voice through a hundred more modules, each as it comes
    let before = render(s.h.doc(), 24_000);
    let out = ids.iter().copied().find(|m| s.h.doc().modules[m].kind == ins::VOICE_OUT).unwrap();
    let from = s.h.doc().cables_on(g).find(|k| k.to == PortRef::new(out, "in")).unwrap().from.clone();
    let mut at = from;
    for i in 0..100 {
        let (m, op) = sat_modules::add_module(s.h.doc(), g, ins::ATTEN, (300.0 + i as f32, 0.0));
        s.h.apply("atten", [op, set(m, "amount", 1.0), set(m, "offset", 0.0)]).unwrap();
        cable(&mut s.h, at.module, &at.port, m, "in");
        at = PortRef::new(m, "out");
    }
    cable(&mut s.h, at.module, &at.port, out, "in");
    assert_eq!(render(s.h.doc(), 24_000), before, "they pass it on unchanged");
    assert!(sat_compile::build_patch(s.h.doc(), g).unwrap().0.mods.len() > 130);
}

#[test]
fn an_input_reads_the_cable_of_the_clip_that_plays() {
    use sat_modules::{EUCLID, TURING, instrument as ins};
    let mut s = song();
    let doc = s.h.doc();
    let (g, src) = (doc.tracks[&s.bass].instrument_zone.unwrap(), doc.tracks[&s.bass].source_zone.unwrap());
    let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    let old: Vec<PlacementId> = doc_placements(s.h.doc(), s.bass);
    s.h.apply("clear", old.into_iter().map(|id| Op::RemovePlacement { id })).unwrap();
    // the voice through a level the clips move
    let out = ids.iter().copied().find(|m| s.h.doc().modules[m].kind == ins::VOICE_OUT).unwrap();
    let (vca, op) = sat_modules::add_module(s.h.doc(), g, ins::VCA, (900.0, 0.0));
    s.h.apply("vca", [op]).unwrap();
    let cable = |h: &mut History, a: PortRef, b: PortRef| {
        let ops = sat_modules::patch(h.doc(), &a, &b, None).unwrap();
        h.apply("cable", ops).unwrap();
    };
    let into = PortRef::new(out, "in");
    let from = s.h.doc().cables_on(g).find(|k| k.to == into).unwrap().from.clone();
    cable(&mut s.h, from, PortRef::new(vca, "in"));
    cable(&mut s.h, PortRef::new(vca, "out"), PortRef::new(out, "in"));
    // two clips, a bar each: one sends its euclid's gate there, the other
    // its turing's velocity
    let second = ClipId::new();
    s.h.apply("copy", [Op::DuplicateClip { src: s.bass_clip, id: second }]).unwrap();
    for (i, (clip, kind, port)) in [(s.bass_clip, EUCLID, "gate"), (second, TURING, "vel")].into_iter().enumerate() {
        let (eu, op) = sat_modules::add_module(s.h.doc(), src, kind, (0.0, 400.0));
        let on = match kind {
            EUCLID => vec![set(eu, "steps", 16.0), set(eu, "hits", 16.0), set(eu, "gate", 1.0)],
            _ => vec![set(eu, "dens", 1.0), set(eu, "vel", 0.0)],
        };
        let row = Op::SetRow { module: eu, on: true };
        let whole = Op::SetBlocks { clip, module: eu, blocks: Vector::unit(sat_modules::blocks::WHOLE) };
        s.h.apply("euclid", [op, row, whole].into_iter().chain(on)).unwrap();
        let (from, to) = (PortRef::new(eu, port), PortRef::new(vca, "cv"));
        s.h.apply("cv", [Op::Connect { id: CableId::new(), from, to }]).unwrap();
        let place = Op::AddPlacement {
            id: PlacementId::new(),
            clip,
            start: Ticks::quarters(4 * i as i64),
            offset: Ticks::ZERO,
            length: Ticks::quarters(4),
        };
        s.h.apply("place", [place]).unwrap();
    }
    let to = PortRef::new(vca, "cv");
    assert_eq!(s.h.doc().cables_on(g).filter(|k| k.to == to).count(), 2);
    // the gate opens it; a velocity of nothing shuts it
    let bar = 4 * 24_000;
    let l = render(s.h.doc(), 2 * bar).0;
    assert!(rms(&l[..bar]) > 0.01, "{}", rms(&l[..bar]));
    assert!(rms(&l[bar + 100..]) < 1e-6, "{}", rms(&l[bar + 100..]));
}

fn doc_placements(doc: &Document, track: TrackId) -> Vec<PlacementId> {
    doc.placements.values().filter(|p| doc.clips[&p.clip].track == track).map(|p| p.id).collect()
}

/// The song with its bass played by a sampler of `sound` (its audio id
/// `audio`), and the bass alone rendered.
fn sampled(channels: usize, data: &[f32]) -> (Song, ModuleId, sat_compile::Sounds) {
    use sat_modules::instrument as ins;
    let mut s = song();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let synth = s.bass_synth;
    s.h.apply("rm synth", [Op::RemoveModule { id: synth }]).unwrap();
    let fxz = s.h.doc().tracks[&s.bass].fx_zones[0];
    s.h.apply("fx", sat_modules::fx::chain(fxz, &[])).unwrap();
    let smp = plugged(&mut s.h, g, ins::SAMPLER, (0.0, 0.0));
    let audio = AudioId::new();
    let frames = (data.len() / channels) as u64;
    let file = AudioFile {
        id: audio,
        name: "s".into(),
        file: "s.wav".into(),
        rate: 48_000,
        channels: channels as u16,
        frames,
    };
    s.h.apply("sound", [Op::AddAudio { file }, Op::SetModuleAudio { module: smp, audio: Some(audio) }]).unwrap();
    let mut sounds = sat_compile::Sounds::new();
    sounds.insert(audio, std::sync::Arc::new(sat_engine::Sample::from_interleaved(48_000.0, channels, data)));
    (s, smp, sounds)
}

fn cabled(h: &mut History, a: ModuleId, pa: &str, b: ModuleId, pb: &str) {
    let ops = sat_modules::patch(h.doc(), &PortRef::new(a, pa), &PortRef::new(b, pb), None);
    h.apply("cable", ops.unwrap_or_else(|| panic!("{pa} fits {pb}"))).unwrap();
}

fn chained(h: &mut History, a: ModuleId, b: ModuleId) {
    let ops = sat_modules::wires::chain_ops(h.doc(), a, b, "").unwrap();
    h.apply("chain", ops).unwrap();
}

fn unplug(h: &mut History, m: ModuleId) {
    let ops: Vec<Op> =
        h.doc().cables.values().filter(|k| k.from.module == m).map(|k| Op::Disconnect { id: k.id }).collect();
    assert!(!ops.is_empty());
    h.apply("unplug", ops).unwrap();
}

#[test]
fn a_samplers_sound_goes_through_any_module_and_stops_when_unplugged() {
    use sat_modules::{fx, instrument as ins};
    let saw: Vec<f32> = (0..24_000).map(|i| (i % 100) as f32 / 50.0 - 1.0).collect();
    let (mut s, smp, sounds) = sampled(1, &saw);
    let (bass, g) = (s.bass, s.h.doc().tracks[&s.bass].instrument_zone.unwrap());
    let fin = s.h.doc().modules_on(s.h.doc().tracks[&bass].fx_zones[0]).find(|m| m.kind == fx::FX_IN).unwrap().id;
    let play = |h: &History| match sat_compile::render_track(h.doc(), &sounds, SR, bass) {
        Err(sat_compile::CompileError::Silent) => (vec![0.0], vec![0.0]),
        x => x.unwrap(),
    };
    let max = |a: &[f32], b: &[f32]| a.iter().zip(b).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
    for mode in [0.0, 1.0] {
        let target = ParamTarget::Module { module: smp, param: "mode".into() };
        s.h.apply("mode", [Op::SetValue { target, value: mode }]).unwrap();
        let straight = play(&s.h);
        assert!(rms(&straight.0) > 0.01);
        // nothing cabled, nothing heard
        unplug(&mut s.h, smp);
        assert_eq!(rms(&play(&s.h).0), 0.0, "unplugged is silent");
        // through a vca wide open into the effects: as it was, but for the
        // way in and out of the patch's fade
        let (vca, op) = sat_modules::add_module(s.h.doc(), g, ins::VCA, (300.0, 0.0));
        s.h.apply("vca", [op]).unwrap();
        cabled(&mut s.h, smp, "out", vca, "in");
        assert_eq!(rms(&play(&s.h).0), 0.0, "the vca goes nowhere yet");
        cabled(&mut s.h, vca, "out", fin, "in");
        let through = play(&s.h);
        assert!(rms(&through.0) > 0.9 * rms(&straight.0), "{} {}", rms(&through.0), rms(&straight.0));
        assert!((rms(&through.0) / rms(&straight.0) - 1.0).abs() < 0.05);
        // a voice out does the same as the cable into the effects
        s.h.undo();
        let (out, op) = sat_modules::add_module(s.h.doc(), g, ins::VOICE_OUT, (600.0, 0.0));
        s.h.apply("voice out", [op]).unwrap();
        cabled(&mut s.h, vca, "out", out, "in");
        let level = ParamTarget::Module { module: out, param: "level".into() };
        s.h.apply("level", [Op::SetValue { target: level, value: 0.0 }]).unwrap();
        assert!(max(&play(&s.h).0, &through.0) < 1e-6);
        // a filter closes on it
        let (filter, op) = sat_modules::add_module(s.h.doc(), g, ins::FILTER, (450.0, 0.0));
        s.h.apply("filter", [op]).unwrap();
        cabled(&mut s.h, vca, "out", filter, "in");
        cabled(&mut s.h, filter, "out", out, "in");
        let cutoff = ParamTarget::Module { module: filter, param: "cutoff".into() };
        s.h.apply("cutoff", [Op::SetValue { target: cutoff, value: 60.0 }]).unwrap();
        let dark = play(&s.h);
        assert!(rms(&dark.0) > 0.0 && rms(&dark.0) < 0.6 * rms(&through.0));
        assert_eq!(dark, play(&s.h), "deterministic");
        // copies, block sizes and live knobs hold
        let c = sat_compile::compile_with(s.h.doc(), SR, BLOCK, &sounds).unwrap();
        let one = sat_engine::render(c.schedule.clone(), 0, 48_000, BLOCK);
        assert!(sat_engine::render(c.schedule.clone(), 0, 48_000, BLOCK) == one);
        let odd = sat_compile::compile_with(s.h.doc(), SR, 1000, &sounds).unwrap();
        assert!(sat_engine::render(odd.schedule, 0, 48_000, 1000) == one, "block size changes nothing");
        assert!(c.param_command(&ParamTarget::Module { module: smp, param: "tune".into() }, 7.0).is_some());
        // back to the start
        for m in [vca, filter, out] {
            s.h.apply("rm", [Op::RemoveModule { id: m }]).unwrap();
        }
        cabled(&mut s.h, smp, "out", fin, "in");
        assert_eq!(play(&s.h), straight);
    }
}

#[test]
fn instruments_in_the_patch_and_beside_it_play_together() {
    use sat_modules::{fx, instrument as ins};
    let mut s = song();
    let (bass, g) = (s.bass, s.h.doc().tracks[&s.bass].instrument_zone.unwrap());
    let fxz = s.h.doc().tracks[&bass].fx_zones[0];
    s.h.apply("fx", fx::chain(fxz, &[])).unwrap();
    let fin = s.h.doc().modules_on(fxz).find(|m| m.kind == fx::FX_IN).unwrap().id;
    let play = |h: &History| sat_compile::render_track(h.doc(), &Default::default(), SR, bass).unwrap();
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let synth = play(&s.h);
    // an 808 and a drum rack beside the voices
    let rack = plugged(&mut s.h, g, ins::DRUM_RACK, (0.0, 900.0));
    let both = play(&s.h);
    let a = plugged(&mut s.h, g, ins::BASS_808, (0.0, 600.0));
    let three = play(&s.h);
    assert!(both.0 != synth.0 && three.0 != both.0);
    let pad = ParamTarget::Module { module: rack, param: sat_modules::rack::key(36, sat_modules::rack::Part::Tune) };
    let live = |h: &History| compile(h.doc(), SR, BLOCK).unwrap().param_command(&pad, 3.0).is_some();
    assert!(live(&s.h));
    // unplugged, the synth is left as it was
    for m in [rack, a] {
        unplug(&mut s.h, m);
    }
    assert_eq!(play(&s.h), synth);
    // each through the synth's own filter, in its voices
    for m in [rack, a] {
        cabled(&mut s.h, m, "out", ids[1], "in");
        let y = play(&s.h);
        assert!(rms(&y.0) > 0.001 && y != synth);
        assert!(y.0.iter().all(|x| x.is_finite()));
        assert_eq!(live(&s.h), m == rack);
        unplug(&mut s.h, m);
        cabled(&mut s.h, ids[0], "out", ids[1], "in");
        assert_eq!(play(&s.h), synth);
    }
    // the 808 alone in the patch slides and rings as it does outside
    for id in &ids {
        s.h.apply("rm", [Op::RemoveModule { id: *id }]).unwrap();
    }
    cabled(&mut s.h, a, "out", fin, "in");
    let straight = play(&s.h);
    unplug(&mut s.h, a);
    let (vca, op) = sat_modules::add_module(s.h.doc(), g, ins::VCA, (300.0, 0.0));
    s.h.apply("vca", [op]).unwrap();
    cabled(&mut s.h, a, "out", vca, "in");
    cabled(&mut s.h, vca, "out", fin, "in");
    let through = play(&s.h);
    assert!((rms(&through.0) / rms(&straight.0) - 1.0).abs() < 0.05, "{} {}", rms(&through.0), rms(&straight.0));
}

/// The bass track's clip on an 808, played by an arp on a transposed euclid
/// of two rings: (808, euclid, transpose, arp, lfo).
fn note_chain(s: &mut Song) -> [ModuleId; 5] {
    use sat_modules::{EUCLID, euclid, instrument as ins, notefx};
    let t = s.h.doc().tracks[&s.bass].clone();
    let (g, src) = (t.instrument_zone.unwrap(), t.source_zone.unwrap());
    let roll = sat_modules::clip_sources(s.h.doc(), s.bass_clip)[0];
    let bass = plugged(&mut s.h, g, ins::BASS_808, (0.0, 0.0));
    let mut add = |zone, kind, x| {
        let (id, op) = sat_modules::add_module(s.h.doc(), zone, kind, (x, 200.0));
        s.h.apply("add", [op]).unwrap();
        id
    };
    let [eu, tr, arp] = [(EUCLID, 0.0), (notefx::TRANSPOSE, 300.0), (notefx::ARP, 600.0)].map(|(k, x)| add(src, k, x));
    let lfo = add(g, ins::LFO, 300.0);
    s.h.apply("ring", euclid::add_lane(s.h.doc(), eu, 55, 5).unwrap()).unwrap();
    chained(&mut s.h, eu, tr);
    chained(&mut s.h, tr, arp);
    s.h.apply("unplug", sat_modules::unplug_ops(s.h.doc(), roll)).unwrap();
    s.h.apply("play", sat_modules::play_ops(s.h.doc(), s.bass, arp, s.bass_clip)).unwrap();
    let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
    s.h.apply(
        "square",
        [
            set(lfo, "rate", 0.7),
            set(lfo, "wave", 3.0),
            set(arp, "gate", 0.9),
            set(arp, "rate", 0.0),
            set(eu, "gate", 1.0),
            set(eu, "l1.gate", 1.0),
        ],
    )
    .unwrap();
    [bass, eu, tr, arp, lfo]
}

/// Routes `from` onto knob `key` of `module`.
fn modulate(
    h: &mut History,
    from: PortRef,
    module: ModuleId,
    key: &str,
    depth: f32,
    via: Option<PortRef>,
) -> ModRouteId {
    let id = ModRouteId::new();
    let zone = sat_modules::route_zone(h.doc(), &from, module).expect("a signal reaches the knob");
    let route = ModRoute { via, ..ModRoute::new(id, zone, from, module, key, depth) };
    h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
    id
}

#[test]
fn a_signal_moves_any_knob_of_any_note_module() {
    use sat_modules::{live, notefx};
    let mut s = song();
    let [_, eu, tr, arp, lfo] = note_chain(&mut s);
    let plain = render(s.h.doc(), 96_000);
    assert!(rms(&plain.0) > 0.01);
    let uni = PortRef::new(lfo, "uni");
    // the second ring of the euclid, and modules that only pass notes on
    for (m, key, depth) in [
        (eu, "l1.note", 0.1),
        (eu, "l1.hits", 0.2),
        (tr, "semis", 0.25),
        (arp, "rate", 0.9),
        (arp, "mode", 0.8),
        (arp, "octaves", 0.7),
    ] {
        let id = modulate(&mut s.h, uni.clone(), m, key, depth, None);
        assert_eq!(live::knobs(s.h.doc(), s.bass_clip, arp).len(), 1, "{key}");
        let moved = render(s.h.doc(), 96_000);
        assert!(moved != plain, "{key}");
        assert!(moved == render(s.h.doc(), 96_000), "{key}: deterministic");
        s.h.apply("off", [Op::SetModRoute { id, route: None }]).unwrap();
    }
    assert!(render(s.h.doc(), 96_000) == plain);
    // launched, a clip that a signal hardly moves plays as it does at rest
    let launched = |doc: &Document| {
        let c = compile(doc, SR, BLOCK).unwrap();
        let cmd = c.launch(s.bass, Some(s.bass_clip), 4800).expect("a clip to launch");
        let (mut e, mut h) = engine(c.schedule, 4);
        h.send(cmd).unwrap();
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
        let mut out = Vec::new();
        for _ in 0..192_000 / BLOCK {
            e.process(&mut l, &mut r);
            out.extend_from_slice(&l);
        }
        out
    };
    let still = launched(s.h.doc());
    let id = modulate(&mut s.h, uni.clone(), tr, "semis", 0.0, None);
    assert!(launched(s.h.doc()) == still, "launched");
    s.h.apply("off", [Op::SetModRoute { id, route: None }]).unwrap();
    // the ones that come between a source and what it plays
    for (kind, key, depth) in [
        (notefx::CHORD, "chord", 0.5),
        (notefx::CHANCE, "chance", 0.5),
        (notefx::VELOCITY, "scale", -0.4),
        (notefx::SCALE, "shift", 0.2),
        (notefx::GROOVE, "timing", -1.0),
    ] {
        let doc = s.h.doc();
        let (m, op) = sat_modules::add_module(doc, doc.modules[&arp].zone, kind, (450.0, 400.0));
        let mut h = History::new(doc.clone(), 4);
        h.apply("add", [op]).unwrap();
        unplug(&mut h, tr);
        for (a, b) in [(tr, m), (m, arp)] {
            chained(&mut h, a, b);
        }
        assert!(live::takes_live(kind, key), "{kind} {key}");
        // (an arp plays by its own chances and times: heard without it)
        let thru = [notefx::CHANCE, notefx::GROOVE].contains(&kind);
        if thru {
            let ops = sat_modules::blocks::switch(h.doc(), arp, s.bass_clip, false);
            h.apply("thru", ops).unwrap();
        }
        let still = render(h.doc(), 96_000);
        modulate(&mut h, uni.clone(), m, key, depth, None);
        assert_eq!(live::knobs(h.doc(), s.bass_clip, arp).len(), 1, "{kind}");
        assert!(render(h.doc(), 96_000) != still, "{kind}");
    }
}

/// A signal sent from one track steps a note module of another through a bus.
#[test]
fn a_bus_clocks_a_note_module_on_another_track() {
    use sat_modules::{EUCLID, bus, instrument as ins};
    let mut s = song();
    let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
    let cable = |h: &mut History, a: ModuleId, pa: &str, b: ModuleId, pb: &str| {
        let ops = sat_modules::patch(h.doc(), &PortRef::new(a, pa), &PortRef::new(b, pb), None).unwrap();
        h.apply("cable", ops).unwrap();
    };
    let doc = s.h.doc();
    let (lead, bass) = (doc.tracks[&s.lead].instrument_zone.unwrap(), doc.tracks[&s.bass].instrument_zone.unwrap());
    let src = doc.tracks[&s.bass].source_zone.unwrap();
    let roll = sat_modules::clip_sources(doc, s.bass_clip)[0];
    // the lead's envelope goes out on a bus
    let (ops, lead_ids) = synth(s.h.doc(), lead, &[]);
    s.h.apply("lead patch", ops).unwrap();
    let (send, op) = sat_modules::add_module(s.h.doc(), lead, ins::BUS_SEND, (300.0, 400.0));
    s.h.apply("send", [op, set(send, bus::BUS, 4.0)]).unwrap();
    cable(&mut s.h, lead_ids[4], "env", send, "in");
    // the bass plays a note each time the bus it hears goes up
    let (ops, _) = synth(s.h.doc(), bass, &[]);
    s.h.apply("bass patch", ops).unwrap();
    s.h.apply("unplug", sat_modules::unplug_ops(s.h.doc(), roll)).unwrap();
    let (eu, op) = sat_modules::add_module(s.h.doc(), src, EUCLID, (0.0, 200.0));
    s.h.apply("euclid", [op, set(eu, "steps", 4.0), set(eu, "hits", 4.0)]).unwrap();
    s.h.apply("play", sat_modules::play_ops(s.h.doc(), s.bass, eu, s.bass_clip)).unwrap();
    let (recv, op) = sat_modules::add_module(s.h.doc(), bass, ins::BUS_RECEIVE, (0.0, 400.0));
    s.h.apply("receive", [op, set(recv, bus::BUS, 5.0)]).unwrap();
    cable(&mut s.h, recv, "out", eu, "clock");
    let alone = render(s.h.doc(), 96_000);
    s.h.apply("same bus", [set(recv, bus::BUS, 4.0)]).unwrap();
    let heard = render(s.h.doc(), 96_000);
    // the lead comes in half way
    assert!(heard.0[..48_000] == alone.0[..48_000]);
    assert!(heard.0[48_000..] != alone.0[48_000..], "the lead's envelope plays the bass");
    // a copied schedule has its own buses; other block sizes play the same
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    assert!(sat_engine::render(c.schedule.clone(), 0, 96_000, BLOCK) == heard);
    assert!(sat_engine::render(c.schedule, 0, 96_000, BLOCK) == heard);
    let odd = compile(s.h.doc(), SR, 1000).unwrap();
    assert!(sat_engine::render(odd.schedule, 0, 96_000, 1000) == heard, "block size changes nothing");
}

/// Two note modules a signal moves alike, each playing an instrument of its
/// own, both follow it.
#[test]
fn a_signal_moves_the_same_knob_of_two_note_modules() {
    use sat_modules::{EUCLID, instrument as ins};
    let mut s = song();
    let [bass, eu, _, arp, lfo] = note_chain(&mut s);
    let (g, src) = (s.h.doc().modules[&bass].zone, s.h.doc().modules[&eu].zone);
    s.h.apply("unplug", sat_modules::unplug_ops(s.h.doc(), arp)).unwrap();
    let other = plugged(&mut s.h, g, ins::BASS_808, (0.0, 400.0));
    let (two, op) = sat_modules::add_module(s.h.doc(), src, EUCLID, (0.0, 500.0));
    s.h.apply("second", [op]).unwrap();
    let loose: Vec<Op> = s.h.doc().cables_on(g).map(|k| Op::Disconnect { id: k.id }).collect();
    s.h.apply("loose", loose).unwrap();
    for (from, to) in [(eu, bass), (two, other)] {
        for port in ["pitch", "gate"] {
            let (from, to) = (PortRef::new(from, port), PortRef::new(to, port));
            s.h.apply("cable", [Op::Connect { id: CableId::new(), from, to }]).unwrap();
        }
    }
    let uni = PortRef::new(lfo, "uni");
    modulate(&mut s.h, uni.clone(), eu, "note", 0.2, None);
    let first = render(s.h.doc(), 96_000);
    assert!(rms(&first.0) > 0.01);
    modulate(&mut s.h, uni, two, "note", 0.2, None);
    assert!(render(s.h.doc(), 96_000) != first, "the second follows too");
}

#[test]
fn signals_on_a_note_knob_add_up_and_show_where_it_is() {
    let mut s = song();
    let [bass, eu, tr, arp, lfo] = note_chain(&mut s);
    let g = s.h.doc().modules[&bass].zone;
    let bi = PortRef::new(lfo, "out");
    let one = modulate(&mut s.h, bi.clone(), tr, "semis", 0.25, None);
    let alone = render(s.h.doc(), 96_000);
    // the same again the other way round cancels it
    let other = PortRef::new(lfo, "uni");
    modulate(&mut s.h, other, tr, "semis", -0.25, None);
    let both = render(s.h.doc(), 96_000);
    assert!(both != alone, "two signals on one knob");
    // scaled by the euclid's own gate
    let r = s.h.doc().mod_routes[&one].clone();
    let r = ModRoute { via: Some(PortRef::new(eu, "gate")), ..r };
    s.h.apply("via", [Op::SetModRoute { id: one, route: Some(r) }]).unwrap();
    assert!(render(s.h.doc(), 96_000) != both, "what scales it counts");
    // while it plays, the knob says where it is
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule.clone(), 0);
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut seen = Vec::new();
    for _ in 0..96_000 / BLOCK {
        e.process(&mut l, &mut r);
        seen.extend(c.live_mod(tr, "semis"));
    }
    let (lo, hi) = seen.iter().fold((1.0f32, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
    assert!(lo < hi && lo >= 0.0 && hi <= 1.0, "{lo} {hi}");
    assert!(c.live_mod(arp, "rate").is_empty());
    // another note module's pitch is a signal like any other
    let ids: Vec<ModRouteId> = s.h.doc().mod_routes.keys().copied().collect();
    s.h.apply("off", ids.into_iter().map(|id| Op::SetModRoute { id, route: None })).unwrap();
    let plain = render(s.h.doc(), 96_000);
    modulate(&mut s.h, PortRef::new(eu, "gate"), arp, "octaves", 1.0, None);
    assert!(render(s.h.doc(), 96_000) != plain, "a gate opens the arp's octaves");
    // and an arp a clock steps through still follows its knobs
    let (clk, op) = sat_modules::add_module(s.h.doc(), g, sat_modules::instrument::CLOCK, (0.0, 700.0));
    s.h.apply("clock", [op]).unwrap();
    let ops = sat_modules::patch(s.h.doc(), &PortRef::new(clk, "pulse"), &PortRef::new(arp, "clock"), None).unwrap();
    s.h.apply("cable", ops).unwrap();
    let clocked = render(s.h.doc(), 96_000);
    modulate(&mut s.h, bi, tr, "semis", 0.25, None);
    assert!(render(s.h.doc(), 96_000) != clocked);
}

#[test]
fn sounds_meet_in_a_mix_on_the_way_into_the_effects() {
    use sat_modules::{fx, instrument as ins};
    let mut s = song();
    let (bass, g) = (s.bass, s.h.doc().tracks[&s.bass].instrument_zone.unwrap());
    let fxz = s.h.doc().tracks[&bass].fx_zones[0];
    s.h.apply("fx", fx::chain(fxz, &[])).unwrap();
    let fin = s.h.doc().modules_on(fxz).find(|m| m.kind == fx::FX_IN).unwrap().id;
    let play = |h: &History| match sat_compile::render_track(h.doc(), &Default::default(), SR, bass) {
        Err(sat_compile::CompileError::Silent) => (vec![0.0], vec![0.0]),
        x => x.unwrap(),
    };
    let set = |h: &mut History, module, param: &str, value| {
        h.apply("set", [Op::SetValue { target: ParamTarget::Module { module, param: param.into() }, value }]).unwrap();
    };
    let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
    let sum = |a: &[f32], b: &[f32]| -> Vec<f32> {
        let at = |v: &[f32], i| v.get(i).copied().unwrap_or(0.0);
        (0..a.len().max(b.len())).map(|i| at(a, i) + at(b, i)).collect()
    };
    // a synth panned to one side, then an 808 beside it
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let voice = s.h.doc().modules_on(g).find(|m| m.kind == ins::VOICE_OUT).unwrap().id;
    set(&mut s.h, voice, "pan", -0.8);
    let synth = play(&s.h);
    let low = plugged(&mut s.h, g, ins::BASS_808, (0.0, 600.0));
    let into = |h: &History, m| h.doc().cables.values().filter(|k| k.to.module == m).count();
    let mix = s.h.doc().modules_on(fxz).find(|m| m.kind == fx::MERGE).expect("a mix").id;
    assert_eq!((into(&s.h, fin), into(&s.h, mix)), (1, 2));
    let both = play(&s.h);
    // each level turns its own sound
    set(&mut s.h, mix, "g1", -60.0);
    let quiet = play(&s.h);
    set(&mut s.h, mix, "g1", 0.0);
    unplug(&mut s.h, voice);
    let bassline = play(&s.h);
    assert!(rms(&bassline.0) > 0.001 && rms(&synth.0) > 1.5 * rms(&synth.1), "the synth is on the left");
    assert!(near(&both.0, &sum(&synth.0, &bassline.0)) && near(&both.1, &sum(&synth.1, &bassline.1)));
    assert!((rms(&quiet.1) / rms(&bassline.1) - 1.0).abs() < 0.02);
    // a module of the patch goes in like a voice out does, and a third sound
    // opens an input
    cabled(&mut s.h, ids[2], "out", fin, "in");
    assert_eq!((into(&s.h, fin), into(&s.h, mix)), (1, 2));
    let rack = plugged(&mut s.h, g, ins::DRUM_RACK, (0.0, 900.0));
    assert_eq!((into(&s.h, fin), into(&s.h, mix)), (1, 3));
    assert_eq!(fx::mix_ins(&s.h.doc().modules[&mix]), 3);
    assert!(play(&s.h) != both);
    unplug(&mut s.h, rack);
    unplug(&mut s.h, low);
    set(&mut s.h, voice, "level", 0.0);
    set(&mut s.h, voice, "pan", 0.0);
    let straight = play(&s.h);
    unplug(&mut s.h, ids[2]);
    cabled(&mut s.h, ids[2], "out", voice, "in");
    cabled(&mut s.h, voice, "out", mix, "1");
    let through = play(&s.h);
    assert!(rms(&straight.0) > 0.001 && near(&straight.0, &through.0) && near(&straight.1, &through.1));
    // an effect that looks ahead before the way in holds the rest back too
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let before = c.schedule.latency();
    let (lim, op) = sat_modules::add_module(s.h.doc(), fxz, fx::LIMITER, (0.0, 300.0));
    s.h.apply("limiter", [op]).unwrap();
    unplug(&mut s.h, mix);
    cabled(&mut s.h, mix, "out", lim, "in");
    cabled(&mut s.h, lim, "out", fin, "in");
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    assert!(c.schedule.latency() > before);
    assert!((rms(&play(&s.h).0) / rms(&through.0) - 1.0).abs() < 0.2);
    // pulled out of the way in, nothing is heard
    unplug(&mut s.h, lim);
    assert_eq!(rms(&play(&s.h).0), 0.0);
}

/// The song's bass alone on [`synth`], its voice only heard while its
/// envelope's gate is up: (song, roll, modules).
fn plucked() -> (Song, ModuleId, Vec<ModuleId>) {
    let mut s = song();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let roll = sat_modules::clip_sources(s.h.doc(), s.bass_clip)[0];
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let set = |k: &str, value| Op::SetValue { target: ParamTarget::Module { module: ids[4], param: k.into() }, value };
    s.h.apply("short", [set("a", 0.001), set("d", 0.01), set("s", 1.0), set("r", 0.002)]).unwrap();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    let one =
        Note { start: Ticks::ZERO, len: Ticks::quarters(4), ..sat_modules::step_note(Ticks::ZERO, Ticks(1), 48, 1.0) };
    let hold = Op::WritePattern { module: roll, clip: s.bass_clip, notes: vec![one].into() };
    s.h.apply("hold", [hold]).unwrap();
    (s, roll, ids)
}

#[test]
fn only_what_is_cabled_is_heard() {
    let (mut s, roll, ids) = plucked();
    let loud = |s: &Song| rms(&render(s.h.doc(), 24_000).0);
    let plain = render(s.h.doc(), 24_000);
    assert!(loud(&s) > 0.01);
    let cut = |h: &mut History, m: ModuleId, port: &str| {
        let id = h.doc().cables.values().find(|k| k.to == PortRef::new(m, port)).unwrap().id;
        h.apply("cut", [Op::Disconnect { id }]).unwrap();
    };
    // without its pitch cable the oscillator stays where it is, whatever is
    // played
    cut(&mut s.h, ids[0], "pitch");
    let still = render(s.h.doc(), 24_000);
    assert!(rms(&still.0) > 0.01 && still != plain);
    let higher =
        Note { start: Ticks::ZERO, len: Ticks::quarters(4), ..sat_modules::step_note(Ticks::ZERO, Ticks(1), 72, 1.0) };
    // (nor does the filter follow it)
    cut(&mut s.h, ids[1], "pitch");
    let still = render(s.h.doc(), 24_000);
    s.h.apply("higher", [Op::WritePattern { module: roll, clip: s.bass_clip, notes: vec![higher].into() }]).unwrap();
    assert!(render(s.h.doc(), 24_000) == still);
    // without its gate cable nothing plays
    cut(&mut s.h, ids[4], "gate");
    assert_eq!(loud(&s), 0.0);
}

#[test]
fn one_cable_carries_a_chord_and_another_sources_gate_chops_it() {
    use sat_modules::{EUCLID, instrument as ins};
    let (mut s, roll, ids) = plucked();
    let src = s.h.doc().modules[&roll].zone;
    let g = s.h.doc().modules[&ids[0]].zone;
    let one = render(s.h.doc(), 96_000);
    let held = |pitch| Note {
        start: Ticks::ZERO,
        len: Ticks::quarters(4),
        ..sat_modules::step_note(Ticks::ZERO, Ticks(1), pitch, 1.0)
    };
    let notes = [48, 55, 64].map(held).to_vec().into();
    s.h.apply("chord", [Op::WritePattern { module: roll, clip: s.bass_clip, notes }]).unwrap();
    let chord = render(s.h.doc(), 96_000);
    assert!(rms(&chord.0) > 1.3 * rms(&one.0));
    // the chord through a vca a euclid of eighths opens
    let (vca, op) = sat_modules::add_module(s.h.doc(), g, ins::VCA, (900.0, 0.0));
    let (eu, op2) = sat_modules::add_module(s.h.doc(), src, EUCLID, (0.0, 400.0));
    let set = |k: &str, value| Op::SetValue { target: ParamTarget::Module { module: eu, param: k.into() }, value };
    let steps = [set("steps", 16.0), set("hits", 8.0), set("gate", 0.9), set("vel", 1.0)];
    s.h.apply("add", [op, op2].into_iter().chain(steps)).unwrap();
    cabled(&mut s.h, ids[2], "out", vca, "in");
    cabled(&mut s.h, vca, "out", ids[3], "in");
    cabled(&mut s.h, eu, "gate", vca, "cv");
    let cut = render(s.h.doc(), 96_000).0;
    for k in 0..8 {
        let at = k * 12_000;
        assert!(rms(&cut[at + 1_000..at + 5_000]) > 0.01, "open on step {k}");
        assert!(rms(&cut[at + 6_500..at + 11_500]) < 1e-4, "shut after step {k}");
    }
    assert!(rms(&cut) < rms(&chord.0));
}

#[test]
fn each_ring_of_a_euclid_plays_what_it_is_cabled_to() {
    use sat_modules::{EUCLID, euclid, instrument as ins};
    let mut s = song();
    let t = s.h.doc().tracks[&s.bass].clone();
    let (g, src) = (t.instrument_zone.unwrap(), t.source_zone.unwrap());
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    let (eu, op) = sat_modules::add_module(s.h.doc(), src, EUCLID, (0.0, 200.0));
    let set = |k: &str, value| Op::SetValue { target: ParamTarget::Module { module: eu, param: k.into() }, value };
    s.h.apply("euclid", [op]).unwrap();
    s.h.apply("ring", euclid::add_lane(s.h.doc(), eu, 55, 5).unwrap()).unwrap();
    let (a, b) = (plugged(&mut s.h, g, ins::BASS_808, (0.0, 0.0)), plugged(&mut s.h, g, ins::BASS_808, (0.0, 300.0)));
    for m in s.h.doc().note_feeds(s.bass) {
        s.h.apply("unplug", sat_modules::unplug_ops(s.h.doc(), m)).unwrap();
    }
    assert_eq!(rms(&render(s.h.doc(), 48_000).0), 0.0, "nothing is cabled");
    s.h.apply(
        "beats",
        [set("steps", 16.0), set("hits", 1.0), set("l1.steps", 16.0), set("l1.hits", 1.0), set("l1.rot", 4.0)],
    )
    .unwrap();
    let first = |s: &Song| render(s.h.doc(), 48_000).0.iter().position(|x| x.abs() > 1e-4);
    cabled(&mut s.h, eu, "2", b, "gate");
    let second = first(&s).expect("the second ring plays the second 808");
    cabled(&mut s.h, eu, "1", a, "gate");
    let both = first(&s).unwrap();
    assert!(both < 200 && second > 10_000, "{both} {second}");
}

#[test]
fn a_track_without_clips_can_be_played_live() {
    use sat_modules::instrument as ins;
    for kind in [None, Some(ins::BASS_808)] {
        let mut s = song();
        let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
        let clips: Vec<ClipId> = s.h.doc().clips_on(s.bass).map(|c| c.id).collect();
        s.h.apply("no clips", clips.into_iter().map(|id| Op::RemoveClip { id })).unwrap();
        let src = s.h.doc().tracks[&s.bass].source_zone.unwrap();
        let left: Vec<ModuleId> = s.h.doc().modules_on(src).map(|m| m.id).collect();
        s.h.apply("no rolls", left.into_iter().map(|id| Op::RemoveModule { id })).unwrap();
        match kind {
            None => s.h.apply("patch", synth(s.h.doc(), g, &[]).0).map(|_| ()).unwrap(),
            Some(k) => _ = plugged(&mut s.h, g, k, (0.0, 0.0)),
        }
        let c = compile(s.h.doc(), SR, BLOCK).unwrap();
        let node = c.player(s.bass).unwrap();
        let (mut e, mut h) = engine(c.schedule, 16);
        h.send(Command::LiveTargets(sat_engine::LiveTargets::new([node, node]))).unwrap();
        let (mut l, mut r) = (vec![0.0f32; 12_000], vec![0.0f32; 12_000]);
        let mut play = |e: &mut sat_engine::Engine| {
            l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)).for_each(|(l, r)| e.process(l, r));
            rms(&l)
        };
        assert_eq!(play(&mut e), 0.0);
        e.midi(sat_engine::MidiIn::Note { pitch: 50, velocity: 0.9, on: true });
        assert!(play(&mut e) > 0.01, "{kind:?}");
    }
}
