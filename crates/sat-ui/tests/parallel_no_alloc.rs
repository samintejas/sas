//! The multicore engine: no thread allocates while the demo set plays on
//! workers (across a schedule swap, the loop and stop).
//!
//! Keep this the only test in the file. The counter sees every thread, and the
//! test harness itself allocates when a test has run for a minute, waiting for
//! another test's turn included.

use std::alloc::System;

use sat_engine::{Command, Engine, engine};
use sat_ui::demo::demo;
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

/// Counts allocations on every thread.
#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const SR: f64 = 48_000.0;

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
