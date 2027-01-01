//! Benchmark for the modular redesign: the engine's patch runner (a block
//! at a time per voice since PR 4, bit-identical to the old per-sample
//! runner) against a hand-written block prototype on the same synth patch (2 saws, mixer, adsr, filter with envelope and key
//! tracking, vca, voice out).
//!
//! `cargo run --release -p sat-engine --example poly_bench [seconds]`

use std::hint::black_box;
use std::time::Instant;

use sat_dsp::{Adsr, AdsrParams, Mode, Osc, Shape, Svf, db_gain, midi_hz, pan_gains};
use sat_engine::{
    Instrument, NONE, Node, NodeId, NodeKind, NoteEvent, NoteExpr, Patch, ScheduleBuilder, VKind, VModule,
};

const SR: f32 = 48_000.0;
const BLOCK: usize = 64;
const VOICES: usize = 8;

fn old_patch() -> Patch {
    let mut note = VModule::new(VKind::Source);
    note.outs = [0, 1, 2, NONE, NONE, NONE, NONE];
    let mut vco1 = VModule::new(VKind::Vco);
    vco1.ins[0] = 0;
    vco1.outs[0] = 3;
    vco1.params[..5].copy_from_slice(&[2.0, 0.0, 0.0, 0.0, 1.0]);
    let mut vco2 = VModule::new(VKind::Vco);
    vco2.ins[0] = 0;
    vco2.outs[0] = 4;
    vco2.params[..5].copy_from_slice(&[2.0, 7.0, 5.0, 0.0, 1.0]);
    let mut mix = VModule::new(VKind::Mixer);
    mix.ins = [3, 4, NONE, NONE];
    mix.outs[0] = 5;
    let mut env = VModule::new(VKind::Adsr);
    env.ins[0] = 1;
    env.outs[0] = 6;
    env.params[..4].copy_from_slice(&[0.005, 0.3, 0.6, 0.2]);
    let mut filt = VModule::new(VKind::Filter);
    filt.ins = [5, 6, 0, NONE];
    filt.outs[0] = 7;
    filt.params[..5].copy_from_slice(&[0.0, 800.0, 0.3, 0.5, 0.5]);
    let mut vca = VModule::new(VKind::Vca);
    vca.ins = [7, 6, NONE, NONE];
    vca.outs[0] = 8;
    vca.params[0] = -6.0;
    let mut out = VModule::new(VKind::VoiceOut);
    out.ins[0] = 8;
    out.params[2] = VOICES as f32;
    let all = Node { feeds: (0, 1), lane: 0, starts: true, with: false, out: None };
    let mods = vec![note, vco1, vco2, mix, env, filt, vca, out];
    Patch { mods, sources: vec![vec![all]], ..Patch::default() }
}

fn notes(n: usize, frames: usize) -> Vec<NoteEvent> {
    (0..n)
        .map(|i| NoteEvent {
            at: 0,
            len: frames as i64,
            pitch: 48 + (i as u8) * 3,
            velocity: 1.0,
            expr: NoteExpr::NONE,
            lane: 0,
            feed: 0,
            live: Default::default(),
            set: 0,
            curves: 0,
            into: 0,
        })
        .collect()
}

fn run_old(n: usize, frames: usize) -> f64 {
    let inst = Instrument::patch(notes(n, frames), old_patch());
    let mut b = ScheduleBuilder::new(SR as f64, 1024);
    b.node(NodeId(1), NodeKind::Instrument(Box::new(inst)), vec![]);
    let sched = b.build(NodeId(1)).expect("schedule");
    let t = Instant::now();
    let (l, _) = sat_engine::render(sched, 0, frames, 1024);
    let s = t.elapsed().as_secs_f64();
    black_box(l);
    s
}

/// The prototype: every module runs over all live voices for a whole
/// block before the next module runs. Buffers are `[voice][BLOCK]`.
#[derive(Clone, Copy, Default)]
struct VoiceState {
    pitch: f32,
    gate: f32,
    o1: Osc,
    o2: Osc,
    env: Adsr,
    svf: Svf,
}

struct PolyRunner {
    live: [bool; VOICES],
    st: [VoiceState; VOICES],
    a: [[f32; BLOCK]; VOICES],
    b: [[f32; BLOCK]; VOICES],
    e: [[f32; BLOCK]; VOICES],
}

impl PolyRunner {
    fn new(n: usize) -> PolyRunner {
        let mut r = PolyRunner {
            live: [false; VOICES],
            st: [VoiceState::default(); VOICES],
            a: [[0.0; BLOCK]; VOICES],
            b: [[0.0; BLOCK]; VOICES],
            e: [[0.0; BLOCK]; VOICES],
        };
        for i in 0..n {
            r.live[i] = true;
            r.st[i].pitch = 48.0 + 3.0 * i as f32;
            r.st[i].gate = 1.0;
        }
        r
    }

    fn block(&mut self, l: &mut [f32], r: &mut [f32]) {
        // params resolved once per block (in the real runner: base + modulation at the tick)
        let (s1, s2) = (Shape::Saw, Shape::Saw);
        let (t2, f2) = (7.0f32, 5.0f32 / 100.0);
        let ap = AdsrParams { a: 0.005, d: 0.3, s: 0.6, r: 0.2, looped: false };
        let (cut, res, amt, key) = (800.0f32, 0.3f32, 0.5f32, 0.5f32);
        let lvl = db_gain(-6.0);
        let (gl, gr) = pan_gains(0.0);
        for v in 0..VOICES {
            if !self.live[v] {
                continue;
            }
            let st = &mut self.st[v];
            let (a, b, e) = (&mut self.a[v], &mut self.b[v], &mut self.e[v]);
            // vco 1 + vco 2 -> mixer (a)
            let inc1 = midi_hz(st.pitch) / SR;
            let inc2 = midi_hz(st.pitch + t2 + f2) / SR;
            for x in a.iter_mut() {
                *x = st.o1.next(s1, inc1, 0.0) + st.o2.next(s2, inc2, 0.0);
            }
            // adsr (e)
            let gate = st.gate > 0.5;
            for x in e.iter_mut() {
                *x = st.env.next(gate, &ap, SR);
            }
            // filter (b), cutoff modulated per sample by the envelope
            let kt = (st.pitch - 60.0) / 12.0 * key;
            for i in 0..BLOCK {
                let hz = cut * (e[i] * amt * 5.0 + kt).exp2();
                b[i] = st.svf.process(a[i], hz, res, SR, Mode::LowPass);
            }
            // vca + voice sum
            for i in 0..BLOCK {
                let s = b[i] * e[i] * lvl;
                l[i] += s * gl;
                r[i] += s * gr;
            }
        }
    }
}

fn run_new(n: usize, frames: usize) -> f64 {
    let mut p = PolyRunner::new(n);
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut acc = 0.0f32;
    let t = Instant::now();
    for _ in 0..frames / BLOCK {
        l.fill(0.0);
        r.fill(0.0);
        p.block(&mut l, &mut r);
        acc += l[0];
    }
    let s = t.elapsed().as_secs_f64();
    black_box(acc);
    s
}

fn main() {
    let secs: f64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(20.0);
    let frames = (secs * SR as f64) as usize / BLOCK * BLOCK;
    println!("{secs} s of audio, {VOICES}-voice patch, block {BLOCK}");
    println!("{:>8} {:>12} {:>12} {:>8}", "voices", "engine % rt", "proto % rt", "ratio");
    for n in [1, 2, 4, 8] {
        // best of 3 to skip warm-up noise
        let old = (0..3).map(|_| run_old(n, frames)).fold(f64::MAX, f64::min);
        let new = (0..3).map(|_| run_new(n, frames)).fold(f64::MAX, f64::min);
        println!("{:>8} {:>11.2}% {:>11.2}% {:>7.2}x", n, old / secs * 100.0, new / secs * 100.0, old / new);
    }
    // voice groups on worker threads: the same 8 voices, one track
    println!("\n8 voices in 1024-frame callbacks, worker threads helping");
    println!("{:>8} {:>12} {:>8}", "workers", "engine % rt", "speedup");
    let mut one = 0.0;
    for w in [0, 1, 3] {
        let t = (0..3).map(|_| run_threads(w, frames)).fold(f64::MAX, f64::min);
        if w == 0 {
            one = t;
        }
        println!("{:>8} {:>11.2}% {:>7.2}x", w, t / secs * 100.0, one / t);
    }
}

fn run_threads(workers: usize, frames: usize) -> f64 {
    let inst = Instrument::patch(notes(VOICES, frames), old_patch());
    let mut b = ScheduleBuilder::new(SR as f64, 1024);
    b.node(NodeId(1), NodeKind::Instrument(Box::new(inst)), vec![]);
    let sched = b.build(NodeId(1)).expect("schedule");
    let (e, mut h) = sat_engine::engine(sched, 16);
    let mut e = e.with_workers(workers, || true);
    h.send(sat_engine::Command::Play).expect("queue");
    let (mut l, mut r) = (vec![0.0f32; 1024], vec![0.0f32; 1024]);
    let t = Instant::now();
    for _ in 0..frames / 1024 {
        e.process(&mut l, &mut r);
    }
    let s = t.elapsed().as_secs_f64();
    black_box(l);
    s
}
