//! Export matches playback sample for sample, whatever block sizes the
//! device asks for.

mod common;

use common::*;
use sat_engine::{Command, engine};

/// Plays `frames` from the start in device callbacks of `cb` frames, like
/// the app's output stream (schedule built for blocks of `max`).
fn playback(doc: &sat_doc::Document, max: usize, cb: usize, frames: usize) -> Vec<f32> {
    let c = sat_compile::compile(doc, SR, max).unwrap();
    let (mut e, mut h) = engine(c.schedule, 8);
    h.send(Command::SetLoop(None)).unwrap();
    h.send(Command::Play).unwrap();
    let mut out = vec![0.0f32; frames];
    let mut r = vec![0.0f32; frames];
    let mut i = 0;
    while i < frames {
        let n = cb.min(frames - i);
        let (a, b) = (&mut out[i..i + n], &mut r[i..i + n]);
        // the callback splits into blocks no larger than the schedule's
        let mut k = 0;
        while k < n {
            let m = max.min(n - k);
            e.process(&mut a[k..k + m], &mut b[k..k + m]);
            k += m;
        }
        i += n;
    }
    out
}

#[test]
fn export_matches_playback_for_any_callback_size() {
    let s = song();
    let frames = 4 * 48_000;
    let export = playback(s.h.doc(), 1024, 1024, frames);
    assert!(rms(&export) > 0.01);
    for cb in [240, 441, 64, 1, 1000] {
        let p = playback(s.h.doc(), 1024, cb, frames);
        let first = p.iter().zip(&export).position(|(a, b)| a != b);
        assert_eq!(first, None, "callbacks of {cb}: first difference at sample {first:?}");
    }
}

/// Everything `which` renders to, with the tail.
fn stems(doc: &sat_doc::Document, which: sat_compile::Stems) -> Vec<(sat_doc::TrackId, Vec<f32>)> {
    use sat_doc::sat_time::Ticks;
    let tracks = which.of(doc);
    let mut out: Vec<_> = tracks.iter().map(|t| (*t, Vec::new())).collect();
    let (sounds, stretches) = (sat_compile::Sounds::new(), sat_compile::Stretches::new());
    let span = (Ticks::ZERO, sat_compile::song_end(doc), true);
    let len = sat_compile::render_stems(
        doc,
        &sounds,
        &sat_compile::NoPlugins,
        &stretches,
        SR,
        span,
        &tracks,
        &sat_compile::Progress::new(),
        {
            let out = &mut out;
            move |k, l, _| {
                out[k].1.extend_from_slice(l);
                Ok::<(), sat_compile::CompileError>(())
            }
        },
    )
    .unwrap();
    assert!(out.iter().all(|s| s.1.len() == len), "stems are equally long");
    out
}

#[test]
fn stems_add_up_to_the_mix() {
    use sat_doc::sat_time::Ticks;
    let mut s = song();
    // a limiter that looks ahead on the lead, and another on the master:
    // the stems still line up with the mix
    let zones = [s.lead, s.h.doc().master].map(|t| *s.h.doc().tracks[&t].fx_zones.front().unwrap());
    let (_, ops) = sat_modules::fx::insert(s.h.doc(), zones[0], sat_modules::fx::LIMITER);
    s.h.apply("limit", ops).unwrap();
    let doc = s.h.doc().clone();
    let (mix, _) = sat_compile::render_range(
        &doc,
        &sat_compile::Sounds::new(),
        SR,
        Ticks::ZERO,
        sat_compile::song_end(&doc),
        true,
    )
    .unwrap();
    let parts = stems(&doc, sat_compile::Stems::Groups);
    assert_eq!(parts.iter().map(|p| p.0).collect::<Vec<_>>(), [s.group, s.ret, s.lead]);
    assert!(parts.iter().all(|p| rms(&p.1) > 1e-3), "each has something to say");
    let worst = (0..mix.len()).map(|i| (parts.iter().map(|p| p.1[i]).sum::<f32>() - mix[i]).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-5, "off by {worst}");

    let single = stems(&doc, sat_compile::Stems::Tracks);
    assert_eq!(single.iter().map(|p| p.0).collect::<Vec<_>>(), [s.drums, s.bass, s.ret, s.lead]);
    // the group has no fx and its fader is at 0 dB, so its tracks make it up
    let worst = (0..mix.len()).map(|i| (single[0].1[i] + single[1].1[i] - parts[0].1[i]).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-5, "off by {worst}");

    // what the master adds, its look-ahead too, leaves the stems alone
    let (_, ops) = sat_modules::fx::insert(&doc, zones[1], sat_modules::fx::LIMITER);
    s.h.apply("limit", ops).unwrap();
    let after = stems(s.h.doc(), sat_compile::Stems::Groups);
    for (a, b) in parts.iter().zip(&after) {
        let n = a.1.len().min(b.1.len());
        assert!(n >= 4 * 48_000 && a.1[..n] == b.1[..n]);
    }
}
