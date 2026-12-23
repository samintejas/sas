//! Mixing: send automation, delay compensation and VCAs.

mod common;

use common::*;
use im::Vector;
use sat_compile::compile;
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::{Command, engine};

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
