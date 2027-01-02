//! The multicore engine: the demo set plays sample for sample the same on
//! any number of worker threads as on the audio thread alone. That no thread
//! allocates meanwhile is in `parallel_no_alloc.rs`.

use sat_engine::{Command, engine};
use sat_ui::demo::{bars, demo};

const SR: f64 = 48_000.0;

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
