//! Real-time safety of the demo set: playing every clip, module and
//! automation lane in it never allocates on the audio thread, across a
//! schedule swap, the loop and stop.

// the allocator check only exists in debug builds
#![cfg(debug_assertions)]

use assert_no_alloc::{AllocDisabler, assert_no_alloc};
use sat_engine::{Command, engine};

#[global_allocator]
static A: AllocDisabler = AllocDisabler;

#[test]
fn the_demo_set_plays_without_allocating() {
    const SR: f64 = 48_000.0;
    const BLOCK: usize = 256;
    let d = sat_ui::demo::demo();
    let mut c = sat_compile::compile_with(&d.doc, SR, 1024, d.sounds.sounds()).unwrap();
    // with as many signals looked at as there is room for
    let probes = std::sync::Arc::new(sat_engine::Probes::default());
    let used = d.doc.cables.values().map(|k| sat_modules::signals::port_key(&k.from));
    probes.show(&used.collect::<Vec<_>>(), &[]);
    c.schedule.set_probes(&probes);
    let mut next = Box::new(sat_compile::compile_with(&d.doc, SR, 1024, d.sounds.sounds()).unwrap().schedule);
    next.set_probes(&probes);
    let end = c.tempo.tick_to_secs(sat_compile::song_end(&d.doc).0 as f64);
    let blocks = (end * SR / BLOCK as f64).ceil() as usize;
    let (mut e, mut h) = engine(c.schedule, 64);
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    h.send(Command::Play).unwrap();
    assert_no_alloc(|| {
        for _ in 0..blocks / 2 {
            e.process(&mut l, &mut r);
        }
    });
    h.send(Command::Swap(next)).unwrap();
    h.send(Command::SetLoop(Some((0, (SR * 4.0) as i64)))).unwrap();
    assert_no_alloc(|| {
        for _ in 0..blocks / 2 {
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
