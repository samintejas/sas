//! Modules with a row on the timeline work only where a region has a block
//! for them: to the sample, without a click, in the arrangement and in the
//! launcher.

mod common;

use std::sync::Arc;

use common::rms;
use sat_compile::{Compiled, Sounds};
use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::*;
use sat_engine::{Command, Sample, engine};
use sat_modules::{blocks, fx};

const SR: f64 = 48_000.0;
/// Samples of a quarter note at 120 bpm.
const BEAT: usize = 24_000;
/// The fade of an effect.
const FADE: usize = 240;

/// A track that plays a level of 0.5 for eight beats.
struct Steady {
    h: History,
    sounds: Sounds,
    track: TrackId,
    clip: ClipId,
    fx: ZoneId,
}

fn steady() -> Steady {
    let id = AudioId::new();
    let l = vec![0.5f32; 8 * BEAT];
    let file =
        AudioFile { id, name: "a".into(), file: "a.wav".into(), frames: l.len() as u64, rate: SR as u32, channels: 1 };
    let mut h = History::new(Document::new(1), 50);
    let (track, add) = Op::add_track("t", None, 0);
    let clip = ClipId::new();
    let audio = AudioClip::single(Take { audio: id, name: "a".into(), offset: 0 });
    let length = Ticks::quarters(8);
    h.apply(
        "clip",
        vec![
            add,
            Op::AddAudio { file },
            Op::AddClip { id: clip, track, name: "a".into(), color: Color(0), length, looped: false, seed: 1 },
            Op::SetClipAudio { clip, audio: Some(audio) },
            Op::AddPlacement { id: PlacementId::new(), clip, start: Ticks::ZERO, offset: Ticks::ZERO, length },
        ],
    )
    .unwrap();
    let sounds = Sounds::from([(id, Arc::new(Sample { rate: SR as f32, r: l.clone(), l }))]);
    let fx = h.doc().tracks[&track].fx_zones[0];
    Steady { h, sounds, track, clip, fx }
}

impl Steady {
    fn add(&mut self, kind: &str, params: &[(&str, f32)]) -> ModuleId {
        let (m, mut ops) = fx::insert(self.h.doc(), self.fx, kind);
        ops.extend(
            params.iter().map(|(k, v)| Op::SetValue {
                target: ParamTarget::Module { module: m, param: (*k).into() },
                value: *v,
            }),
        );
        self.h.apply("add", ops).unwrap();
        m
    }

    /// Gives `m` a row with these blocks, in quarter beats: start, end and
    /// how far in the left edge is.
    fn row(&mut self, m: ModuleId, v: &[(i64, i64, i64)]) {
        assert!(blocks::can_row(self.h.doc(), m));
        let q = |x: i64| Ticks(x * PPQ / 4);
        let blocks = v.iter().map(|(a, b, from)| Block { start: q(*a), len: q(b - a), from: q(*from) }).collect();
        let row = Op::SetRow { module: m, on: true };
        self.h.apply("row", [row, Op::SetBlocks { clip: self.clip, module: m, blocks }]).unwrap();
    }

    fn compiled(&self) -> Compiled {
        sat_compile::compile_with(self.h.doc(), SR, 512, &self.sounds).unwrap()
    }

    fn play(&self, from: usize, to: usize, block: usize) -> Vec<f32> {
        sat_engine::render(self.compiled().schedule, from as i64, to - from, block).0
    }
}

/// The same sound, to the last sample.
fn same(a: &[f32], b: &[f32], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    if let Some(i) = a.iter().zip(b).position(|(x, y)| (x - y).abs() > 1e-5) {
        panic!("{what}: {} is not {} at {i}", a[i], b[i]);
    }
}

/// The largest step from one sample to the next.
fn step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |a, w| a.max((w[1] - w[0]).abs()))
}

#[test]
fn an_effect_works_in_its_blocks_only_and_does_not_click() {
    let mut s = steady();
    let dry = s.play(0, 6 * BEAT, 512);
    let m = s.add(fx::UTILITY, &[("gain", -12.0)]);
    let wet = s.play(0, 6 * BEAT, 512);
    s.row(m, &[(4, 8, 0), (13, 16, 0)]);
    let y = s.play(0, 6 * BEAT, 512);
    for (a, b, want) in [
        (0, BEAT, &dry),
        (BEAT + FADE, 2 * BEAT, &wet),
        (2 * BEAT + FADE, 13 * BEAT / 4, &dry),
        (13 * BEAT / 4 + FADE, 4 * BEAT, &wet),
        (4 * BEAT + FADE, 6 * BEAT, &dry),
    ] {
        same(&y[a..b], &want[a..b], &format!("{a}..{b}"));
        assert_ne!(y[b], want[b], "the change starts at {b}");
        if b == 4 * BEAT {
            break;
        }
    }
    assert!(step(&y[BEAT - 10..6 * BEAT]) < 0.005, "{}", step(&y[BEAT - 10..]));
    for block in [64, 100, 333] {
        same(&s.play(0, 6 * BEAT, block), &y, &format!("blocks of {block}"));
    }
    // from the middle of a block it is on at once
    same(&s.play(3 * BEAT / 2, 2 * BEAT, 512)[1000..], &wet[3 * BEAT / 2 + 1000..2 * BEAT], "from inside");
}

#[test]
fn a_limiter_turns_where_what_it_hears_is() {
    let mut s = steady();
    let m = s.add(fx::LIMITER, &[("ceiling", -12.0)]);
    s.row(m, &[(4, 8, 0)]);
    let y = s.play(0, 3 * BEAT, 512);
    let mid = y[BEAT - 1000];
    // (a render leaves out the look-ahead of the whole song)
    assert!(s.compiled().schedule.latency() > 0);
    let first = y.iter().skip(1000).position(|x| (x - mid).abs() > 1e-6).unwrap() + 1000;
    assert!((BEAT - 80..BEAT + 80).contains(&first), "{first}");
    assert!(step(&y[1000..]) < 0.005);
}

#[test]
fn echoes_ring_out_after_their_block() {
    for (kind, mix) in [(fx::DELAY, "mix"), (fx::REVERB, "mix"), (fx::HALL, "mix"), (fx::FILTER_DELAY, "mix")] {
        let mut s = steady();
        let dry = s.play(0, 4 * BEAT, 512);
        let m = s.add(kind, &[(mix, 0.5)]);
        s.row(m, &[(4, 6, 0)]);
        let y = s.play(0, 4 * BEAT, 512);
        same(&y[..BEAT], &dry[..BEAT], kind);
        let tail: Vec<f32> = (6 * BEAT / 4 + 2000..2 * BEAT).map(|i| y[i] - dry[i]).collect();
        assert!(rms(&tail) > 3e-4, "{kind}: {}", rms(&tail));
        for block in [64, 333] {
            same(&s.play(0, 4 * BEAT, block), &y, &format!("{kind}, blocks of {block}"));
        }
    }
}

/// A slow lfo in the effects that moves a level.
fn wobble(s: &mut Steady, params: &[(&str, f32)]) -> ModuleId {
    let gain = s.add(fx::UTILITY, &[("gain", -12.0)]);
    let lfo = s.add(fx::FX_LFO, params);
    let id = ModRouteId::new();
    let route = ModRoute::new(id, s.fx, PortRef::new(lfo, "out"), gain, "gain", 0.3);
    s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
    lfo
}

#[test]
fn an_lfo_starts_over_at_the_left_edge_of_its_block() {
    let close = |a: &[f32], b: &[f32], what: &str| {
        // (an effect's knobs move every few samples, from where a run starts)
        let worst = a.iter().zip(b).position(|(x, y)| (x - y).abs() > 0.012);
        assert!(worst.is_none(), "{what}: {worst:?} of {}", a.len());
    };
    for (what, params) in [("free", vec![("rate", 1.3)]), ("in the song's time", vec![("rate", 1.3), ("sync", 1.0)])] {
        let mut s = steady();
        let lfo = wobble(&mut s, &params);
        s.row(lfo, &[]);
        let still = s.play(0, 6 * BEAT, 512);
        s.row(lfo, &[(0, 24, 0)]);
        let whole = s.play(0, 6 * BEAT, 512);
        assert!(whole.iter().zip(&still).any(|(a, b)| (a - b).abs() > 0.1));
        // the same wave from beat 1.5 on
        s.row(lfo, &[(6, 12, 0)]);
        let at = 3 * BEAT / 2;
        let y = s.play(0, 6 * BEAT, 512);
        close(&y[..at], &still[..at], what);
        close(&y[at..3 * BEAT], &whole[..3 * BEAT - at], what);
        close(&y[3 * BEAT + 2000..], &still[3 * BEAT + 2000..], what);
        for block in [64, 333] {
            close(&s.play(0, 6 * BEAT, block), &y, what);
        }
        // starting to play inside the block it is where it would have been
        close(&s.play(2 * BEAT, 3 * BEAT, 512)[500..], &y[2 * BEAT + 500..3 * BEAT], what);
        // cut in two, the right half goes on
        s.row(lfo, &[(6, 9, 0), (9, 12, 3)]);
        close(&s.play(0, 6 * BEAT, 512), &y, what);
        // without its left half too
        s.row(lfo, &[(9, 12, 3)]);
        let at = 9 * BEAT / 4 + 32;
        close(&s.play(0, 3 * BEAT, 512)[at..], &y[at..3 * BEAT], what);
    }
}

#[test]
fn a_launched_region_brings_its_blocks() {
    let mut s = steady();
    let m = s.add(fx::UTILITY, &[("gain", -12.0)]);
    s.row(m, &[(4, 8, 0)]);
    let c = s.compiled();
    let run = |block: usize| {
        let (mut e, mut h) = engine(c.schedule.clone(), 16);
        for cmd in c.launches(s.track, Some(s.clip), BEAT as i64) {
            h.send(cmd).unwrap();
        }
        h.send(Command::Play).unwrap();
        let (mut l, mut r) = (vec![0.0f32; 5 * BEAT], vec![0.0f32; 5 * BEAT]);
        l.chunks_mut(block).zip(r.chunks_mut(block)).for_each(|(l, r)| e.process(l, r));
        l
    };
    let y = run(512);
    // the region starts at beat 1, so its block is from beat 2 to 3
    let (loud, soft) = (y[3 * BEAT / 2], y[5 * BEAT / 2]);
    assert!(soft < loud * 0.3 && soft > 0.0, "{loud} {soft}");
    let turn = |from: usize, was: f32| (from..).find(|i| (y[*i] - was).abs() > 1e-6).unwrap();
    assert_eq!((turn(3 * BEAT / 2, loud), turn(5 * BEAT / 2, soft)), (2 * BEAT, 3 * BEAT));
    same(&run(100), &y, "blocks of 100");
}

#[test]
fn a_modulator_of_the_patch_works_in_its_blocks_only() {
    use common::{render, song};
    use sat_modules::instrument as ins;
    let mut s = song();
    let zone = s.h.doc().tracks[&s.lead].instrument_zone.unwrap();
    let (ops, _) = common::synth(s.h.doc(), zone, &[]);
    s.h.apply("synth", ops).unwrap();
    let of = |h: &History, kind: &str| h.doc().modules_on(zone).find(|m| m.kind == kind).unwrap().id;
    let filter = of(&s.h, ins::FILTER);
    let (lfo, op) = sat_modules::add_module(s.h.doc(), zone, ins::LFO, (0.0, 400.0));
    let set = Op::SetValue { target: ParamTarget::Module { module: lfo, param: "rate".into() }, value: 6.0 };
    let id = ModRouteId::new();
    let route = ModRoute::new(id, zone, PortRef::new(lfo, "out"), filter, "cutoff", 0.3);
    s.h.apply("lfo", [op, set]).unwrap();
    let still = render(s.h.doc(), 6 * BEAT).0;
    s.h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
    let moved = render(s.h.doc(), 6 * BEAT).0;
    let clip = s.h.doc().clips_on(s.lead).next().unwrap().id;
    // the lead starts on beat 2; on from its second beat to its third
    let on = Block { start: Ticks(PPQ), len: Ticks(PPQ), from: Ticks::ZERO };
    let blocks = im::Vector::unit(on);
    assert!(blocks::can_row(s.h.doc(), lfo) && !blocks::can_row(s.h.doc(), filter));
    s.h.apply("row", [Op::SetRow { module: lfo, on: true }, Op::SetBlocks { clip, module: lfo, blocks }]).unwrap();
    let y = render(s.h.doc(), 6 * BEAT).0;
    let apart = |b: &[f32], from: usize, to: usize| {
        let d: Vec<f32> = y[from..to].iter().zip(&b[from..to]).map(|(x, y)| x - y).collect();
        rms(&d)
    };
    assert!(apart(&moved, 2 * BEAT, 3 * BEAT) > 1e-4);
    assert!(apart(&still, 0, 3 * BEAT) < 1e-6, "{}", apart(&still, 0, 3 * BEAT));
    assert!(apart(&still, 3 * BEAT, 4 * BEAT) > 1e-4);
    for block in [64, 100] {
        let c = sat_compile::compile(s.h.doc(), SR, 512).unwrap();
        same(&sat_engine::render(c.schedule, 0, 6 * BEAT, block).0, &y, "blocks");
    }
}

#[test]
fn a_song_that_stands_still_has_every_module_on() {
    let mut s = steady();
    let m = s.add(fx::UTILITY, &[]);
    s.row(m, &[]);
    let c = s.compiled();
    let (mut e, mut h) = engine(c.schedule, 16);
    let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
    e.process(&mut l, &mut r);
    h.send(Command::Play).unwrap();
    (0..20).for_each(|_| e.process(&mut l, &mut r));
    assert!(l.iter().all(|x| x.is_finite()));
}
