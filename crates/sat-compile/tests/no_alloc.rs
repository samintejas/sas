//! Real-time safety: the audio thread never allocates.
//!
//! This binary installs an allocator that aborts if anything allocates inside
//! `assert_no_alloc`, then drives the engine through playback, parameter
//! changes, locate, loop, a schedule swap and stop.

mod common;

use assert_no_alloc::{AllocDisabler, assert_no_alloc};
use common::*;
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::{Command, engine};

#[global_allocator]
static A: AllocDisabler = AllocDisabler;

#[test]
fn engine_process_does_not_allocate() {
    let mut s = song();
    // effects that turn on and off on the way
    let fx = s.h.doc().tracks[&s.lead].fx_zones[0];
    let clip = s.h.doc().clips_on(s.lead).next().unwrap().id;
    for kind in [sat_modules::fx::DELAY, sat_modules::fx::CHORUS, sat_modules::fx::LIMITER] {
        let (module, mut ops) = sat_modules::fx::insert(s.h.doc(), fx, kind);
        let blocks = im::Vector::unit(Block::over(Ticks::quarters(1), Ticks::quarters(2)));
        ops.extend([Op::SetRow { module, on: true }, Op::SetBlocks { clip, module, blocks }]);
        s.h.apply("row", ops).unwrap();
    }
    let c = sat_compile::compile(s.h.doc(), SR, BLOCK).unwrap();
    let gain = c.param_command(&ParamTarget::Gain(s.bass), -6.0).unwrap();
    let send = c.param_command(&ParamTarget::SendLevel { track: s.lead, target: s.ret }, -3.0).unwrap();
    let clip = s.h.doc().clips_on(s.lead).next().unwrap().id;
    let launch = c.launch(s.lead, Some(clip), 20_000).unwrap();
    let stop = c.launch(s.bass, None, 40_000).unwrap();
    let (mut e, mut h) = engine(c.schedule, 64);
    let (_, op) = Op::add_track("extra", None, 9);
    s.h.apply("add", [op]).unwrap();
    let next = Box::new(sat_compile::compile(s.h.doc(), SR, BLOCK).unwrap().schedule);

    let mut l = vec![0.0f32; BLOCK];
    let mut r = vec![0.0f32; BLOCK];
    h.send(Command::Play).unwrap();
    h.send(gain).unwrap();
    h.send(send).unwrap();
    h.send(launch).unwrap();
    h.send(stop).unwrap();
    h.send(Command::SetLoop(Some((10_000, 70_000)))).unwrap();
    assert_no_alloc(|| {
        for _ in 0..400 {
            e.process(&mut l, &mut r);
        }
    });
    h.send(Command::Swap(next)).unwrap();
    h.send(Command::Locate(30_000)).unwrap();
    assert_no_alloc(|| {
        for _ in 0..200 {
            e.process(&mut l, &mut r);
        }
    });
    h.send(Command::BackToArrangement).unwrap();
    h.send(Command::Stop).unwrap();
    assert_no_alloc(|| {
        for _ in 0..50 {
            e.process(&mut l, &mut r);
        }
    });
    assert_eq!(h.collect_garbage(), 1);
}

#[test]
fn sixty_four_tracks_do_not_allocate() {
    let doc = sixty_four();
    let c = sat_compile::compile(&doc, SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule, 16);
    h.send(Command::Play).unwrap();
    let mut l = vec![0.0f32; BLOCK];
    let mut r = vec![0.0f32; BLOCK];
    assert_no_alloc(|| {
        for _ in 0..300 {
            e.process(&mut l, &mut r);
        }
    });
    assert!(l.iter().any(|v| *v != 0.0));
}

#[test]
fn instrument_patches_drums_and_samplers_do_not_allocate() {
    use sat_modules::instrument as ins;
    let mut s = song();
    let grid = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let dgrid = s.h.doc().tracks[&s.drums].instrument_zone.unwrap();
    let (mut ops, ids) = synth(s.h.doc(), grid, &[]);
    ops.push(Op::AddModule {
        id: ModuleId::new(),
        grid: dgrid,
        kind: ins::DRUM_RACK.into(),
        name: "drum synth".into(),
        params: sat_modules::default_params(ins::DRUM_RACK),
        pos: (0.0, 0.0),
    });
    ins::plug_in(s.h.doc(), &mut ops);
    s.h.apply("patch", ops).unwrap();
    // every oscillator into the bass's filter and voice out
    let mut osc = Vec::new();
    for (i, kind) in [ins::WAVETABLE, ins::UNISON, ins::FM_OP, ins::STRING].into_iter().enumerate() {
        let (m, op) = sat_modules::add_module(s.h.doc(), grid, kind, (200.0, 300.0 * (i + 1) as f32));
        s.h.apply("osc", [op]).unwrap();
        osc.push(m);
    }
    let cable = |a: ModuleId, pa: &str, b: ModuleId, pb: &str| Op::Connect {
        id: CableId::new(),
        from: PortRef::new(a, pa),
        to: PortRef::new(b, pb),
    };
    s.h.apply(
        "cables",
        [
            cable(osc[0], "out", osc[3], "in"),
            cable(osc[2], "out", osc[1], "fm"),
            cable(osc[1], "out", ids[0], "sync"),
            cable(osc[3], "out", ids[3], "right"),
        ],
    )
    .unwrap();
    // its notes bend
    let id = CurveId::new();
    let p = |tick, value| Breakpoint { tick: Ticks(tick), value, curve: Curve::Linear };
    let curves = NoteCurves { bend: vec![p(0, 0.0), p(480, 3.0)].into(), ..NoteCurves::default() };
    let mut ops = vec![Op::SetCurves { id, curves }];
    for ((module, clip), pattern) in &s.h.doc().patterns {
        if s.h.doc().clips[clip].track == s.bass {
            let mut notes = pattern.notes.clone();
            notes.iter_mut().for_each(|n| n.expr.curves = Some(id));
            ops.push(Op::WritePattern { module: *module, clip: *clip, notes });
        }
    }
    assert!(ops.len() > 1);
    s.h.apply("bend", ops).unwrap();
    // a looping sampler on the lead
    let lgrid = s.h.doc().tracks[&s.lead].instrument_zone.unwrap();
    let (smp, op) = sat_modules::add_module(s.h.doc(), lgrid, ins::SAMPLER, (0.0, 0.0));
    let audio = AudioId::new();
    let file = AudioFile { id: audio, name: "s".into(), file: "s.wav".into(), rate: 44_100, channels: 1, frames: 4410 };
    let mut ops = vec![op, Op::AddAudio { file }, Op::SetModuleAudio { module: smp, audio: Some(audio) }];
    ins::plug_in(s.h.doc(), &mut ops);
    s.h.apply("sampler", ops).unwrap();
    // a cloud of the same sound in the bass's voices
    let (cloud, op) = sat_modules::add_module(s.h.doc(), grid, ins::GRANULAR, (200.0, 1500.0));
    let own = Op::SetModuleAudio { module: cloud, audio: Some(audio) };
    s.h.apply("cloud", [op, own, cable(cloud, "out", osc[0], "pos")]).unwrap();
    // an 808 beside the bass's voices, and another and a drum rack in them
    let mut ops = Vec::new();
    for (kind, port) in [
        (ins::BASS_808, None),
        (ins::BASS_808, Some("carrier")),
        (ins::GUITAR, None),
        (ins::GUITAR, Some("carrier")),
        (ins::DRUM_RACK, Some("in")),
    ] {
        let (m, op) = sat_modules::add_module(s.h.doc(), grid, kind, (0.0, 1500.0));
        ops.push(op);
        if let Some(port) = port {
            let ring = ring_of(&mut ops, s.h.doc(), grid);
            ops.push(cable(m, "out", ring, port));
        }
    }
    ins::plug_in(s.h.doc(), &mut ops);
    s.h.apply("players", ops).unwrap();
    s.h.apply("loop", [Op::SetValue { target: ParamTarget::Module { module: smp, param: "mode".into() }, value: 2.0 }])
        .unwrap();
    let tone: Vec<f32> = (0..4410).map(|i| (i as f32 * 0.05).sin()).collect();
    let mut sounds = sat_compile::Sounds::new();
    sounds.insert(audio, std::sync::Arc::new(sat_engine::Sample::from_interleaved(44_100.0, 1, &tone)));
    // an audio clip of two comped takes on the lead
    let clip = ClipId::new();
    let take = |n: u32| Take { audio, name: format!("take {n}"), offset: 0 };
    let mut ac = AudioClip::single(take(1));
    ac.takes.push_back(take(2));
    let ac = ac.comped(Ticks::sixteenths(2), Ticks::sixteenths(5), 1, Ticks::quarters(2));
    s.h.apply(
        "audio clip",
        [
            Op::AddClip {
                id: clip,
                track: s.lead,
                name: "vox".into(),
                color: Color(4),
                length: Ticks::quarters(2),
                looped: false,
                seed: 1,
            },
            Op::SetClipAudio { clip, audio: Some(ac) },
            Op::AddPlacement {
                id: PlacementId::new(),
                clip,
                start: Ticks::ZERO,
                offset: Ticks::ZERO,
                length: Ticks::quarters(2),
            },
        ],
    )
    .unwrap();
    // the lead monitors its input
    s.h.apply("monitor", [Op::SetMonitor { id: s.lead, monitor: Monitor::In }]).unwrap();
    // and a full fx chain on the bass
    let fx_grid = s.h.doc().tracks[&s.bass].fx_zones[0];
    use sat_modules::fx;
    for k in [
        fx::EQ,
        fx::PEQ,
        fx::COMP,
        fx::DRIVE,
        fx::AMP,
        fx::TAPE,
        fx::FX_FILTER,
        fx::DELAY,
        fx::REVERB,
        fx::CONVOLUTION,
        fx::LIMITER,
    ] {
        let (_, ops) = fx::insert(s.h.doc(), fx_grid, k);
        s.h.apply("fx", ops).unwrap();
    }
    assert_eq!(sat_compile::build_fx(s.h.doc(), fx_grid).unwrap().0.len(), 13);
    // an arp on the bass's notes, with an lfo on two of its knobs
    let src = s.h.doc().tracks[&s.bass].source_zone.unwrap();
    let roll = sat_modules::clip_sources(s.h.doc(), s.bass_clip)[0];
    let (arp, op) = sat_modules::add_module(s.h.doc(), src, sat_modules::notefx::ARP, (300.0, 0.0));
    let (lfo, lfo_op) = sat_modules::add_module(s.h.doc(), grid, ins::LFO, (600.0, 0.0));
    s.h.apply("arp", [op, lfo_op]).unwrap();
    let ops = sat_modules::wires::chain_ops(s.h.doc(), roll, arp, "").unwrap();
    s.h.apply("cable", ops).unwrap();
    let mut ops = sat_modules::play_ops(s.h.doc(), s.bass, arp, s.bass_clip);
    for key in ["rate", "gate"] {
        let id = ModRouteId::new();
        let route = ModRoute::new(id, src, PortRef::new(lfo, "out"), arp, key, 0.5);
        ops.push(Op::SetModRoute { id, route: Some(route) });
    }
    s.h.apply("modulate", ops).unwrap();
    assert_eq!(sat_modules::live::knobs(s.h.doc(), s.bass_clip, arp).len(), 2);
    let c = sat_compile::compile_with(s.h.doc(), SR, BLOCK, &sounds).unwrap();
    let c_nodes = (c.player(s.bass).unwrap(), c.player(s.lead).unwrap());
    let cutoff = c.param_command(&ParamTarget::Module { module: ids[1], param: "cutoff".into() }, 300.0).unwrap();
    let (mut e, mut h) = engine(c.schedule, 64);
    // a knob change that recompiles (a new cable) swaps in a schedule that adopts the voices
    let ops = sat_modules::patch(s.h.doc(), &PortRef::new(arp, "vel"), &PortRef::new(ids[0], "fm"), None).unwrap();
    s.h.apply("patch", ops).unwrap();
    // and into another space: the old one rings out beside it
    let conv = s.h.doc().modules_on(fx_grid).find(|m| m.kind == fx::CONVOLUTION).unwrap().id;
    let size = ParamTarget::Module { module: conv, param: "size".into() };
    assert!(sat_modules::shapes_notes(s.h.doc(), &size));
    s.h.apply("size", [Op::SetValue { target: size, value: 1.5 }]).unwrap();
    let next = Box::new(sat_compile::compile_with(s.h.doc(), SR, BLOCK, &sounds).unwrap().schedule);
    let mut l = vec![0.0f32; BLOCK];
    let mut r = vec![0.0f32; BLOCK];
    h.send(Command::Play).unwrap();
    h.send(cutoff).unwrap();
    h.send(Command::SetRecording(true)).unwrap();
    // and both are played by an expressive controller
    let nodes = [c_nodes.0, c_nodes.1];
    h.send(Command::LiveTargets(sat_engine::LiveTargets::new(nodes))).unwrap();
    let input = vec![0.1f32; BLOCK];
    assert_no_alloc(|| {
        for k in 0..400u32 {
            let pitch = 60 + (k / 40) as u8;
            match k % 40 {
                0 => e.midi(sat_engine::MidiIn::Note { pitch, velocity: 0.8, on: true }),
                39 => e.midi(sat_engine::MidiIn::Note { pitch, velocity: 0.0, on: false }),
                n => e.midi(sat_engine::MidiIn::Touch { pitch, dim: (n % 3) as u8, value: n as f32 / 40.0 }),
            }
            e.process_with_input(&input, &input, &mut l, &mut r);
        }
    });
    assert!(l.iter().any(|v| *v != 0.0));
    h.send(Command::Swap(next)).unwrap();
    h.send(Command::Locate(30_000)).unwrap();
    assert_no_alloc(|| {
        for _ in 0..200 {
            e.process(&mut l, &mut r);
        }
    });
    h.send(Command::Stop).unwrap();
    assert_no_alloc(|| {
        for _ in 0..50 {
            e.process(&mut l, &mut r);
        }
    });
    assert_eq!(h.collect_garbage(), 1);
}

/// The ring modulator `ops` add to `grid`, added now if they don't yet.
fn ring_of(ops: &mut Vec<Op>, doc: &Document, grid: ZoneId) -> ModuleId {
    let found = ops.iter().find_map(|o| match o {
        Op::AddModule { id, kind, .. } if kind == "ring" => Some(*id),
        _ => None,
    });
    found.unwrap_or_else(|| {
        let (id, op) = sat_modules::add_module(doc, grid, "ring", (300.0, 1500.0));
        ops.push(op);
        id
    })
}

#[test]
fn a_recorded_instrument_does_not_allocate() {
    use sat_modules::library::{PATTERNS, play_recorded};
    let mut h = History::new(Document::new(1), 10);
    let bar = Ticks::quarters(4);
    for (i, name) in ["grand piano", "string section"].into_iter().enumerate() {
        let (t, op) = Op::add_track(name, None, i);
        h.apply("track", [op]).unwrap();
        let x = sat_modules::keymap::recorded(name).unwrap();
        let ops = play_recorded(h.doc(), t, x);
        h.apply("instrument", ops).unwrap();
        let p = PATTERNS.iter().find(|p| p.name == "rolling arp").unwrap();
        let (clip, ops) = p.ops(h.doc(), t, bar, (0.0, 0.0)).unwrap();
        h.apply("notes", ops).unwrap();
        let (id, start, offset) = (PlacementId::new(), Ticks::ZERO, Ticks::ZERO);
        h.apply("place", [Op::AddPlacement { id, clip, start, offset, length: bar }]).unwrap();
    }
    let mut pool = sat_disk::Pool::new();
    assert!(pool.load(std::path::Path::new(""), h.doc()).is_empty());
    let c = sat_compile::compile_with(h.doc(), SR, BLOCK, pool.sounds()).unwrap();
    let (mut e, mut h) = engine(c.schedule, 16);
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    assert!(h.send(Command::Play).is_ok());
    let mut peak = 0f32;
    for _ in 0..(SR as usize * 3 / BLOCK) {
        assert_no_alloc(|| e.process(&mut l, &mut r));
        peak = l.iter().fold(peak, |a, v| a.max(v.abs()));
    }
    assert!(peak > 0.05, "it was heard: {peak}");
}
