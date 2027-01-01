//! What rolls dice sounds different each time it comes round: in the
//! launcher, in the arrangement and its loop, and from one play to the next.

mod common;

use common::*;
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::{Command, LaunchAt, engine};
use sat_modules::{TURING, dice, instrument as ins, notefx};

/// Samples in a sixteenth at 120 bpm.
const STEP: usize = 6_000;

fn set(m: ModuleId, k: &str, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value }
}

fn cable(h: &mut History, a: ModuleId, pa: &str, b: ModuleId, pb: &str) {
    let ops = sat_modules::patch(h.doc(), &PortRef::new(a, pa), &PortRef::new(b, pb), None).unwrap();
    h.apply("cable", ops).unwrap();
}

/// The song with only its bass heard, and that only while a note is on; the
/// one-bar clip plays a turing as the module comes.
fn turing() -> (Song, ModuleId) {
    let mut s = song();
    let doc = s.h.doc();
    let (g, src) = (doc.tracks[&s.bass].instrument_zone.unwrap(), doc.tracks[&s.bass].source_zone.unwrap());
    let roll = sat_modules::clip_sources(doc, s.bass_clip)[0];
    let (ops, ids) = synth(s.h.doc(), g, &[]);
    s.h.apply("patch", ops).unwrap();
    let adsr = ids[4];
    let short = [set(adsr, "a", 0.001), set(adsr, "d", 0.01), set(adsr, "s", 1.0), set(adsr, "r", 0.002)];
    s.h.apply("short", short).unwrap();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    let (m, op) = sat_modules::add_module(s.h.doc(), src, TURING, (0.0, 200.0));
    s.h.apply("turing", [op]).unwrap();
    s.h.apply("unplug", sat_modules::unplug_ops(s.h.doc(), roll)).unwrap();
    s.h.apply("play", sat_modules::play_ops(s.h.doc(), s.bass, m, s.bass_clip)).unwrap();
    (s, m)
}

/// Which sixteenths sound, bar by bar, with the clip launched at 0.
fn launched(s: &Song, pass: u32, bars: usize) -> Vec<Vec<bool>> {
    let c = sat_compile::compile(s.h.doc(), SR, BLOCK).unwrap();
    let (mut e, mut h) = engine(c.schedule.clone(), 64);
    for cmd in c.launches(s.bass, Some(s.bass_clip), LaunchAt { at: 0, start: 0, pass }) {
        h.send(cmd).unwrap();
    }
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; STEP * 16 * bars], vec![0.0f32; STEP * 16 * bars]);
    for (l, r) in l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)) {
        e.process(l, r);
    }
    let on: Vec<bool> = l.chunks(STEP).map(|x| rms(&x[500..2000]) > 1e-3).collect();
    on.chunks(16).map(|b| b.to_vec()).collect()
}

/// How many bars differ from the one before.
fn changes(bars: &[Vec<bool>]) -> usize {
    bars.windows(2).filter(|w| w[0] != w[1]).count()
}

#[test]
fn a_launched_turing_drifts_each_time_round() {
    let (mut s, m) = turing();
    // on the song's grid, and stepped by a clock
    for clocked in [false, true] {
        if clocked {
            let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
            let (clk, op) = sat_modules::add_module(s.h.doc(), g, ins::CLOCK, (0.0, 400.0));
            s.h.apply("clock", [op, set(clk, "len", sat_dsp::sync::length("1/16"))]).unwrap();
            cable(&mut s.h, clk, "pulse", m, "clock");
        }
        let bars = launched(&s, 0, 8);
        assert!(bars.iter().flatten().any(|x| *x), "it sounds");
        assert!(changes(&bars) >= 3, "clocked {clocked}: {bars:?}");
        // launched again it goes on from the pass it is told
        assert_eq!(launched(&s, 3, 4), bars[3..7], "clocked {clocked}");
    }
    // locked, it repeats
    s.h.apply("lock", [set(m, "change", 0.0)]).unwrap();
    assert_eq!(changes(&launched(&s, 0, 4)), 0);
    assert_eq!(dice::passes(s.h.doc(), s.bass_clip), 1);
}

#[test]
fn a_turing_a_signal_moves_drifts_as_one_at_rest_does() {
    let (mut s, m) = turing();
    let g = s.h.doc().tracks[&s.bass].instrument_zone.unwrap();
    let zone = s.h.doc().modules[&m].zone;
    let (lfo, op) = sat_modules::add_module(s.h.doc(), g, ins::LFO, (0.0, 300.0));
    s.h.apply("lfo", [op]).unwrap();
    s.h.set_take(Performance { play: 3, lap: 0 });
    for clocked in [false, true] {
        if clocked {
            let (clk, op) = sat_modules::add_module(s.h.doc(), g, ins::CLOCK, (0.0, 400.0));
            s.h.apply("clock", [op, set(clk, "len", sat_dsp::sync::length("1/16"))]).unwrap();
            cable(&mut s.h, clk, "pulse", m, "clock");
        }
        let rest = launched(&s, 2, 6);
        assert!(changes(&rest) >= 2, "{rest:?}");
        let id = ModRouteId::new();
        let route = ModRoute::new(id, zone, PortRef::new(lfo, "out"), m, "gate", 0.0);
        s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
        assert!(!sat_modules::live::knobs(s.h.doc(), s.bass_clip, m).is_empty());
        assert_eq!(launched(&s, 2, 6), rest, "clocked {clocked}");
        s.h.apply("unroute", [Op::SetModRoute { id, route: None }]).unwrap();
    }
}

#[test]
fn notes_with_a_chance_are_drawn_each_time_a_launched_clip_comes_round() {
    let mut s = song();
    let roll = sat_modules::clip_sources(s.h.doc(), s.bass_clip)[0];
    let notes = (0..8).map(|k| Note { chance: 0.5, ..note(k * 2, 1, 40, 1.0) }).collect();
    s.h.apply("half", [Op::WritePattern { module: roll, clip: s.bass_clip, notes }]).unwrap();
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }]).unwrap();
    assert!(changes(&launched(&s, 0, 8)) >= 5);
}

fn heard(doc: &Document, clip: ClipId) -> Vec<(i64, u8, u32)> {
    let p = doc.placements.values().find(|p| p.clip == clip).unwrap();
    sat_compile::placement_notes(doc, p).iter().map(|n| (n.start.0, n.pitch, n.velocity.to_bits())).collect()
}

#[test]
fn every_module_with_dice_plays_another_take_and_another_lap() {
    let (mut s, t) = turing();
    let src = s.h.doc().tracks[&s.bass].source_zone.unwrap();
    let clip = s.bass_clip;
    let check = |h: &mut History, what: &str| {
        let mut seen = Vec::new();
        for (play, lap) in [(0, 0), (1, 0), (2, 0), (2, 1), (2, 2), (2, 3)] {
            h.set_take(Performance { play, lap });
            assert!(dice::rolls(h.doc()), "{what}");
            let notes = heard(h.doc(), clip);
            assert_eq!(notes, heard(h.doc(), clip), "{what}: one take is one performance");
            assert!(!seen.contains(&notes), "{what}: take {play}, lap {lap} was heard before");
            seen.push(notes);
        }
        h.set_take(Performance::default());
    };
    // a loop around the clip's first bar: the turing drifts from lap to lap
    let loop_range = LoopRange { start: Ticks::ZERO, end: Ticks::quarters(4), enabled: true };
    s.h.apply("loop", [Op::SetLoop { range: loop_range }]).unwrap();
    s.h.apply("drift", [set(t, "change", 0.3)]).unwrap();
    check(&mut s.h, "turing");
    s.h.apply("reseed", [set(t, "change", 0.0), set(t, "reseed", 1.0)]).unwrap();
    check(&mut s.h, "turing, reseeding");
    // the processors, each after a turing that repeats
    s.h.apply("lock", [set(t, "reseed", 0.0), set(t, "gate", 1.0)]).unwrap();
    s.h.set_take(Performance { play: 3, lap: 0 });
    assert!(!dice::rolls(s.h.doc()), "nothing random is left");
    for (kind, knob, v) in [
        (notefx::CHANCE, "chance", 0.5),
        (notefx::VELOCITY, "random", 0.5),
        (notefx::GROOVE, "random", 1.0),
        (notefx::ARP, "mode", 3.0),
    ] {
        let mut h = s.h.clone();
        let (m, op) = sat_modules::add_module(h.doc(), src, kind, (200.0, 200.0));
        h.apply("fx", [op, set(m, knob, v)]).unwrap();
        if kind == notefx::ARP {
            h.apply("octaves", [set(m, "octaves", 4.0)]).unwrap();
        }
        if kind == notefx::GROOVE {
            h.apply("own groove", [set(m, sat_modules::shared::SHARE, 1.0)]).unwrap();
        }
        let ops = sat_modules::wires::chain_ops(h.doc(), t, m, "").unwrap();
        h.apply("chain", ops).unwrap();
        let ops = sat_modules::play_ops(h.doc(), s.bass, m, clip);
        h.apply("play", ops).unwrap();
        check(&mut h, kind);
    }
}

#[test]
fn a_take_is_no_edit() {
    let (s, m) = turing();
    let mut h = s.h.clone();
    h.set_take(Performance { play: 7, lap: 2 });
    assert_eq!(h.doc(), s.h.doc());
    h.apply("turn", [set(m, "dens", 0.2)]).unwrap();
    h.set_take(Performance { play: 8, lap: 0 });
    h.undo();
    assert_eq!(h.doc().take.play, 8, "undo goes back in the project, not to an old take");
}

#[test]
fn a_region_with_its_dice_held_plays_the_same_in_every_take() {
    let (mut s, _) = turing();
    let p = *s.h.doc().placements.values().find(|p| p.clip == s.bass_clip).unwrap();
    let take = |play, lap| Performance { play, lap };
    let notes = |s: &mut Song, t| {
        s.h.set_take(t);
        sat_compile::placement_notes(s.h.doc(), &p).iter().map(|n| (n.start, n.pitch)).collect::<Vec<_>>()
    };
    let heard = notes(&mut s, take(5, 2));
    assert_ne!(notes(&mut s, take(6, 0)), heard);
    // what was heard is what stays, launched too
    s.h.apply("hold", [Op::SetClipHold { clip: s.bass_clip, hold: Some(take(5, 2)) }]).unwrap();
    for t in [take(6, 0), take(7, 3), take(5, 2)] {
        assert_eq!(notes(&mut s, t), heard);
    }
    let bars = launched(&s, 0, 4);
    s.h.set_take(take(9, 1));
    assert_eq!(launched(&s, 0, 4), bars);
    s.h.apply("roll", [Op::SetClipHold { clip: s.bass_clip, hold: None }]).unwrap();
    assert_ne!(notes(&mut s, take(8, 0)), heard);
}
