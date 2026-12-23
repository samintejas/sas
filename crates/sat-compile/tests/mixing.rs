//! Mixing: send automation, delay compensation and VCAs.

mod common;

use common::*;
use im::Vector;
use sat_compile::compile;
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::{Command, engine};
use sat_modules::fx;

fn point(tick: Ticks, value: f32) -> Breakpoint {
    Breakpoint { tick, value, curve: Curve::Linear }
}

/// The song with only the lead's send heard: the lead itself is silent
/// (its send is taken before the fader).
fn send_only() -> (Song, ParamTarget) {
    let mut s = song();
    let gain = s.h.doc().lanes.values().find(|l| l.target == ParamTarget::Gain(s.lead)).unwrap().id;
    s.h.apply(
        "send only",
        [
            Op::SetSendPre { track: s.lead, target: s.ret, pre_fader: true },
            Op::RemoveLane { id: gain },
            Op::SetValue { target: ParamTarget::Gain(s.lead), value: -120.0 },
            Op::SetTrackFlag { id: s.group, flag: TrackFlag::Mute, on: true },
        ],
    )
    .unwrap();
    let send = ParamTarget::SendLevel { track: s.lead, target: s.ret };
    (s, send)
}

fn render_blocks(d: &Document, frames: usize, block: usize) -> Vec<f32> {
    let c = compile(d, SR, 512).unwrap();
    sat_engine::render(c.schedule, 0, frames, block).0
}

#[test]
fn a_send_follows_its_lane() {
    let (mut s, send) = send_only();
    let flat = render_blocks(s.h.doc(), 144_000, 128);
    assert!(rms(&flat[52_000..90_000]) > 0.01);
    // silent up to beat 4, then full
    let id = LaneId::new();
    let points = Vector::from(vec![
        point(Ticks::ZERO, -120.0),
        Breakpoint { tick: Ticks::quarters(4), value: 0.0, curve: Curve::Hold },
        point(Ticks::quarters(5), 0.0),
    ]);
    let hold = points.iter().map(|p| Breakpoint { curve: Curve::Hold, ..*p }).collect::<Vector<_>>();
    s.h.apply("lane", [Op::AddLane { id, target: send.clone() }, Op::SetLanePoints { id, points: hold }]).unwrap();
    let auto = render_blocks(s.h.doc(), 144_000, 128);
    assert!(rms(&auto[50_000..95_000]) < 1e-5, "silent while the lane is down");
    // -6 dB by hand, 0 dB on the lane: twice as loud
    let ratio = rms(&auto[100_000..140_000]) / rms(&flat[100_000..140_000]);
    assert!((ratio - 1.995).abs() < 0.02, "{ratio}");
    // the same whatever the block sizes
    s.h.apply("ramp", [Op::SetLanePoints { id, points }]).unwrap();
    let want = render_blocks(s.h.doc(), 96_000, 512);
    for block in [64, 100, 333] {
        assert_eq!(render_blocks(s.h.doc(), 96_000, block), want, "blocks of {block}");
    }
}

#[test]
fn a_send_plays_automation_clips_and_clip_envelopes() {
    let (mut s, send) = send_only();
    let id = ClipId::new();
    s.h.apply(
        "auto clip",
        [
            Op::AddClip {
                id,
                track: s.lead,
                name: "send".into(),
                color: Color(1),
                length: Ticks::quarters(4),
                looped: true,
                seed: 1,
            },
            Op::SetClipAuto { clip: id, target: Some(send.clone()) },
            Op::SetClipEnvelope { clip: id, target: send.clone(), points: Vector::unit(point(Ticks::ZERO, -120.0)) },
        ],
    )
    .unwrap();
    let play = |cmds: &dyn Fn(&sat_compile::Compiled) -> Vec<Command>| {
        let c = compile(s.h.doc(), SR, BLOCK).unwrap();
        let cmds = cmds(&c);
        let (mut e, mut h) = engine(c.schedule, 16);
        for cmd in cmds {
            h.send(cmd).unwrap();
        }
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; 96_000], vec![0.0f32; 96_000]);
        for (l, r) in l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)) {
            e.process(l, r);
        }
        rms(&l[52_000..])
    };
    assert!(play(&|_| vec![]) > 0.01, "not launched: the send's own level");
    assert!(play(&|c| vec![c.launch_lane(&send, s.lead, Some(id), 0).unwrap()]) < 1e-5);
}

#[test]
fn a_recompile_keeps_an_automated_send_where_it_was() {
    let (mut s, send) = send_only();
    let id = LaneId::new();
    // the knob is down, the lane up
    s.h.apply(
        "lane",
        [
            Op::SetValue { target: send.clone(), value: -120.0 },
            Op::AddLane { id, target: send },
            Op::SetLanePoints { id, points: Vector::unit(point(Ticks::ZERO, 0.0)) },
        ],
    )
    .unwrap();
    let whole = render_blocks(s.h.doc(), 96_000, 128);
    let (mut e, mut h) = engine(compile(s.h.doc(), SR, 512).unwrap().schedule, 16);
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; 96_000], vec![0.0f32; 96_000]);
    for (i, (l, r)) in l.chunks_mut(128).zip(r.chunks_mut(128)).enumerate() {
        if i == 500 {
            let again = compile(s.h.doc(), SR, 512).unwrap().schedule;
            h.send(Command::Swap(Box::new(again))).unwrap();
        }
        e.process(l, r);
    }
    let off = l.iter().zip(&whole).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(off < 1e-4, "{off}");
}

#[test]
fn removing_a_send_or_its_return_removes_what_drives_it() {
    let (mut s, send) = send_only();
    let (lane, clip) = (LaneId::new(), ClipId::new());
    s.h.apply(
        "drive it",
        [
            Op::AddLane { id: lane, target: send.clone() },
            Op::AddClip {
                id: clip,
                track: s.lead,
                name: "send".into(),
                color: Color(1),
                length: Ticks::quarters(4),
                looped: true,
                seed: 1,
            },
            Op::SetClipAuto { clip, target: Some(send.clone()) },
            Op::MapMidi { cc: MidiCc { channel: 0, cc: 7 }, target: Some(send.clone()) },
        ],
    )
    .unwrap();
    for op in [Op::RemoveSend { track: s.lead, target: s.ret }, Op::RemoveTrack { id: s.ret }] {
        let mut h = History::new(s.h.doc().clone(), 10);
        h.apply("remove", [op]).unwrap();
        let d = h.doc();
        assert!(!d.lanes.contains_key(&lane) && !d.clips.contains_key(&clip) && d.midi_map.is_empty());
        compile(d, SR, BLOCK).unwrap();
    }
    // a clip cannot drive a send its track does not have
    let other = ParamTarget::SendLevel { track: s.bass, target: s.ret };
    let env = Op::SetClipEnvelope { clip: s.bass_clip, target: other, points: Vector::unit(point(Ticks::ZERO, 0.0)) };
    assert!(s.h.apply("no", [env]).is_err());
}

/// Puts a limiter that never has anything to do in the track's fx, so all
/// it does is look ahead.
fn look_ahead(s: &mut Song, track: TrackId, bypass: bool) {
    let zone = s.h.doc().tracks[&track].fx_zones[0];
    let (m, mut ops) = fx::insert(s.h.doc(), zone, fx::LIMITER);
    for (param, value) in [("ceiling", 0.0), (fx::BYPASS, bypass as u8 as f32)] {
        ops.push(Op::SetValue { target: ParamTarget::Module { module: m, param: param.into() }, value });
    }
    s.h.apply("limiter", ops).unwrap();
}

/// Limiter look-ahead at the tests' rate.
const AHEAD: usize = 72;

#[test]
fn a_track_that_looks_ahead_stays_in_time() {
    let mut s = song();
    let want = render_blocks(s.h.doc(), 96_000, 256);
    for bypass in [false, true] {
        let mut s = song();
        let (lead, group, master) = (s.lead, s.group, s.h.doc().master);
        // on the lead (with its gain automation and its send) and, further
        // on, on the group the bass is in
        look_ahead(&mut s, lead, bypass);
        assert_eq!(compile(s.h.doc(), SR, 512).unwrap().schedule.latency(), AHEAD);
        look_ahead(&mut s, group, bypass);
        look_ahead(&mut s, master, bypass);
        let c = compile(s.h.doc(), SR, 512).unwrap();
        assert!(c.schedule.latency() >= 2 * AHEAD);
        let got = render_blocks(s.h.doc(), 96_000, 256);
        let off = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(off < 1e-5, "bypass {bypass}: off by {off}");
        for block in [64, 100, 512] {
            assert_eq!(render_blocks(s.h.doc(), 96_000, block), got, "blocks of {block}");
        }
    }
    let ret = s.ret;
    look_ahead(&mut s, ret, false);
    let got = render_blocks(s.h.doc(), 96_000, 256);
    let off = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(off < 1e-5, "on a return: off by {off}");
}

#[test]
fn automation_follows_the_audio_round_a_loop() {
    let play = |s: &Song| {
        let c = compile(s.h.doc(), SR, 512).unwrap();
        let late = c.schedule.latency();
        let (mut e, mut h) = engine(c.schedule, 16);
        // half a beat, the gain falling all the way through it
        h.send(Command::SetLoop(Some((24_000, 36_000)))).unwrap();
        h.send(Command::Locate(24_000)).unwrap();
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; 60_000 + late], vec![0.0f32; 60_000 + late]);
        for (l, r) in l.chunks_mut(100).zip(r.chunks_mut(100)) {
            e.process(l, r);
        }
        l.split_off(late)
    };
    let mut s = song();
    let gain = s.h.doc().lanes.values().find(|l| l.target == ParamTarget::Gain(s.lead)).unwrap().id;
    let points = Vector::from(vec![point(Ticks::quarters(1), 0.0), point(Ticks::quarters(2), -40.0)]);
    s.h.apply("fall", [Op::SetLanePoints { id: gain, points }]).unwrap();
    let want = play(&s);
    assert!(rms(&want) > 0.01);
    let lead = s.lead;
    look_ahead(&mut s, lead, false);
    let got = play(&s);
    let off = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(off < 1e-5, "off by {off}");
}

#[test]
fn the_metronome_waits_with_the_tracks() {
    let play = |s: &Song| {
        let c = compile(s.h.doc(), SR, 512).unwrap();
        let (mut e, mut h) = engine(c.schedule, 16);
        h.send(Command::Metronome { on: true, level: 0.5 }).unwrap();
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; 48_000], vec![0.0f32; 48_000]);
        for (l, r) in l.chunks_mut(300).zip(r.chunks_mut(300)) {
            e.process(l, r);
        }
        l
    };
    let mut s = song();
    let want = play(&s);
    let bass = s.bass;
    look_ahead(&mut s, bass, false);
    let got = play(&s);
    assert!(got[..AHEAD].iter().all(|x| *x == 0.0));
    let off = got[AHEAD..].iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(off < 1e-5, "off by {off}");
}

/// Adds a VCA with `members` on it.
fn vca(s: &mut Song, members: &[TrackId]) -> TrackId {
    let (v, op) = Op::add_bus(TrackKind::Vca, "vca", None, 99);
    let on = members.iter().map(|t| Op::SetVca { id: *t, vca: Some(v) });
    let ops: Vec<Op> = std::iter::once(op).chain(on).collect();
    s.h.apply("vca", ops).unwrap();
    v
}

fn off_by(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn a_vca_moves_the_faders_on_it() {
    let mut s = song();
    let plain = render_blocks(s.h.doc(), 96_000, 256);
    let (lead, bass) = (s.lead, s.bass);
    let v = vca(&mut s, &[lead, bass]);
    assert_eq!(render_blocks(s.h.doc(), 96_000, 256), plain, "at 0 dB it changes nothing");
    // the same as pulling both faders down by as much: the bass by hand,
    // the lead along its whole gain lane
    s.h.apply("down", [Op::SetValue { target: ParamTarget::Gain(v), value: -9.0 }]).unwrap();
    let got = render_blocks(s.h.doc(), 96_000, 256);
    let mut by_hand = song();
    let lane = by_hand.h.doc().lanes.values().find(|l| l.target == ParamTarget::Gain(lead)).unwrap().clone();
    let points = lane.points.iter().map(|p| Breakpoint { value: p.value - 9.0, ..*p }).collect();
    let gain = |t: TrackId, d: &Document| d.base_value(&ParamTarget::Gain(t)).unwrap() - 9.0;
    let ops = [
        Op::SetLanePoints { id: lane.id, points },
        Op::SetValue { target: ParamTarget::Gain(lead), value: gain(lead, by_hand.h.doc()) },
        Op::SetValue { target: ParamTarget::Gain(bass), value: gain(bass, by_hand.h.doc()) },
    ];
    by_hand.h.apply("by hand", ops).unwrap();
    let want = render_blocks(by_hand.h.doc(), 96_000, 256);
    assert!(off_by(&got, &want) < 1e-4, "{}", off_by(&got, &want));
    assert!(off_by(&got, &plain) > 0.01);
    // moved while playing, without a recompile
    let mut up = song();
    let v = vca(&mut up, &[lead, bass]);
    let c = compile(up.h.doc(), SR, 512).unwrap();
    let cmds = c.param_commands(&ParamTarget::Gain(v), -9.0);
    assert_eq!(cmds.len(), 2);
    let (mut e, mut h) = engine(c.schedule, 16);
    cmds.into_iter().for_each(|c| h.send(c).unwrap());
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; 96_000], vec![0.0f32; 96_000]);
    for (l, r) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
        e.process(l, r);
    }
    assert!(off_by(&l[1000..], &want[1000..]) < 1e-4);
    // all the way down is silence, however far up the faders are
    let ops = [
        Op::SetValue { target: ParamTarget::Gain(v), value: -120.0 },
        Op::SetValue { target: ParamTarget::Gain(bass), value: 6.0 },
        Op::SetTrackFlag { id: up.drums, flag: TrackFlag::Mute, on: true },
    ];
    up.h.apply("floor", ops).unwrap();
    assert_eq!(rms(&render_blocks(up.h.doc(), 96_000, 256)), 0.0);
}

#[test]
fn a_vcas_automation_mute_and_solo_reach_its_tracks() {
    let mut s = song();
    let bass = s.bass;
    let v = vca(&mut s, &[bass]);
    // soloed, its tracks are what is heard
    s.h.apply("solo", [Op::SetTrackFlag { id: v, flag: TrackFlag::Solo, on: true }]).unwrap();
    let solo = render_blocks(s.h.doc(), 96_000, 256);
    let mut direct = song();
    direct.h.apply("solo", [Op::SetTrackFlag { id: bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    assert_eq!(solo, render_blocks(direct.h.doc(), 96_000, 256));
    assert!(rms(&solo) > 0.01);
    // its lane fades them, the same whatever the blocks
    let id = LaneId::new();
    let points = Vector::from(vec![
        point(Ticks::ZERO, 0.0),
        point(Ticks::quarters(4), -120.0),
        point(Ticks::quarters(8), -120.0),
    ]);
    s.h.apply("fade", [Op::AddLane { id, target: ParamTarget::Gain(v) }, Op::SetLanePoints { id, points }]).unwrap();
    let fade = render_blocks(s.h.doc(), 144_000, 256);
    let (start, end) = (rms(&fade[..10_000]), rms(&fade[100_000..]));
    assert!(end < 1e-5 && start > 0.01, "{start} {end}");
    for block in [64, 333, 512] {
        assert_eq!(render_blocks(s.h.doc(), 144_000, block), fade, "blocks of {block}");
    }
    // muted, they are silent
    s.h.apply("mute", [Op::RemoveLane { id }, Op::SetTrackFlag { id: v, flag: TrackFlag::Mute, on: true }]).unwrap();
    assert_eq!(rms(&render_blocks(s.h.doc(), 96_000, 256)), 0.0);
    // a VCA with nothing on it solos nothing
    let ops = [Op::SetVca { id: bass, vca: None }, Op::SetTrackFlag { id: v, flag: TrackFlag::Mute, on: false }];
    s.h.apply("empty", ops).unwrap();
    assert_eq!(render_blocks(s.h.doc(), 96_000, 256), render_blocks(song().h.doc(), 96_000, 256));
}
