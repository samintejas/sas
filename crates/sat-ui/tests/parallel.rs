//! The multicore engine: the demo set plays sample for sample the same on
//! any number of worker threads as on the audio thread alone, and no thread
//! allocates while it plays (across a schedule swap, the loop and stop).

use std::alloc::System;

use sat_engine::{Command, Engine, engine};
use sat_ui::demo::{bars, demo};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

/// Counts allocations on every thread.
#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const SR: f64 = 48_000.0;

/// The counter is global: tests in this file take turns.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Plays `frames` from `from` in callbacks of `cb` frames on `workers`.
fn play(workers: usize, from: sat_doc::sat_time::Ticks, frames: usize, cb: usize) -> (Vec<f32>, Vec<f32>) {
    let d = demo();
    let c = sat_compile::compile_with(&d.doc, SR, 1024, d.sounds.sounds()).unwrap();
    let start = c.sample(from);
    let (e, mut h) = engine(c.schedule, 8);
    let mut e = e.with_workers(workers, || true);
    assert_eq!(e.workers(), workers);
    h.send(Command::Locate(start)).unwrap();
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
    for (a, b) in l.chunks_mut(cb).zip(r.chunks_mut(cb)) {
        e.process(a, b);
    }
    (l, r)
}

#[test]
fn any_number_of_workers_plays_the_demo_bit_for_bit_like_one_thread() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // into the drop: every kind of node, sends and automation lanes
    let frames = (SR * 4.0) as usize;
    let (l0, r0) = play(0, bars(19), frames, 1024);
    assert!(l0.iter().fold(0f32, |m, x| m.max(x.abs())) > 0.05, "it sounds");
    for (w, cb) in [(1, 1024), (3, 441), (7, 1024)] {
        let (l, r) = play(w, bars(19), frames, cb);
        let first = l.iter().zip(&l0).chain(r.iter().zip(&r0)).position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(first, None, "{w} workers, callbacks of {cb}: first difference at {first:?}");
    }
}

fn counted(e: &mut Engine, blocks: usize, l: &mut [f32], r: &mut [f32]) -> usize {
    let reg = Region::new(GLOBAL);
    for _ in 0..blocks {
        e.process(l, r);
    }
    let c = reg.change();
    c.allocations + c.deallocations + c.reallocations
}

#[test]
fn no_thread_allocates_while_the_demo_plays_on_workers() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    const BLOCK: usize = 1024;
    let d = demo();
    let c = sat_compile::compile_with(&d.doc, SR, 1024, d.sounds.sounds()).unwrap();
    let next = Box::new(sat_compile::compile_with(&d.doc, SR, 1024, d.sounds.sounds()).unwrap().schedule);
    assert!(c.schedule.tasks() > 4, "tracks run as separate tasks: {}", c.schedule.tasks());
    let (e, mut h) = engine(c.schedule, 64);
    let mut e = e.with_workers(3, || true);
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    // workers start up (and park) before counting
    e.process(&mut l, &mut r);
    std::thread::sleep(std::time::Duration::from_millis(20));
    h.send(Command::Play).unwrap();
    // a few seconds each: the test harness itself allocates when it warns
    // about a test running past a minute (slow debug builds on CI)
    let blocks = (SR * 4.0 / BLOCK as f64) as usize;
    assert_eq!(counted(&mut e, blocks, &mut l, &mut r), 0, "playing");
    h.send(Command::Swap(next)).unwrap();
    h.send(Command::SetLoop(Some((0, (SR * 4.0) as i64)))).unwrap();
    assert_eq!(counted(&mut e, blocks, &mut l, &mut r), 0, "after a swap, looping");
    h.send(Command::Stop).unwrap();
    // parked workers are woken for each callback
    let mut n = 0;
    for _ in 0..10 {
        n += counted(&mut e, 2, &mut l, &mut r);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(n, 0, "stopped, workers parking between callbacks");
    assert_eq!(h.collect_garbage(), 1);
}
