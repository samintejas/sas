//! Audio clips stretched and shifted in the background play in time and in
//! tune, however they are rendered.

use std::sync::Arc;

use sat_compile::{NoPlugins, Sounds, Stretches};
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::Sample;

const SR: f64 = 48_000.0;

/// A track playing `l` (recorded at `bpm`) for a bar at 120 bpm.
fn clip(l: Vec<f32>, bpm: f32, mode: WarpMode, pitch: f32) -> (Document, Sounds) {
    let id = AudioId::new();
    let file =
        AudioFile { id, name: "a".into(), file: "a.wav".into(), frames: l.len() as u64, rate: SR as u32, channels: 1 };
    let mut h = History::new(Document::new(1), 5);
    let (track, add) = Op::add_track("t", None, 0);
    let c = ClipId::new();
    let mut audio = AudioClip::single(Take { audio: id, name: "a".into(), offset: 0 });
    audio.warp = Some(Warp { mode, pitch, ..Warp::at(bpm) });
    let length = Ticks::quarters(4);
    h.apply(
        "clip",
        vec![
            add,
            Op::AddAudio { file },
            Op::AddClip { id: c, track, name: "a".into(), color: Color(0), length, looped: false, seed: 1 },
            Op::SetClipAudio { clip: c, audio: Some(audio) },
            Op::AddPlacement { id: PlacementId::new(), clip: c, start: Ticks::ZERO, offset: Ticks::ZERO, length },
        ],
    )
    .unwrap();
    let sounds = Sounds::from([(id, Arc::new(Sample { rate: SR as f32, r: l.clone(), l }))]);
    (h.doc().clone(), sounds)
}

fn render(doc: &Document, sounds: &Sounds) -> Vec<f32> {
    sat_compile::render_range(doc, sounds, SR, Ticks::ZERO, Ticks::quarters(4), false).unwrap().0
}

/// Zero crossings upward a second, over the middle of `x`.
fn pitch_of(x: &[f32]) -> f64 {
    let m = &x[x.len() / 4..x.len() * 3 / 4];
    m.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64 / (m.len() as f64 / SR)
}

/// Which of `freqs` is strongest in the middle of `x`.
fn strongest(x: &[f32], freqs: &[f64]) -> f64 {
    let m = &x[x.len() / 4..x.len() * 3 / 4];
    let level = |f: f64| {
        let at = |i: usize| i as f64 * f * std::f64::consts::TAU / SR;
        let (c, s) = m
            .iter()
            .enumerate()
            .fold((0.0, 0.0), |(c, s), (i, v)| (c + *v as f64 * at(i).cos(), s + *v as f64 * at(i).sin()));
        c.hypot(s)
    };
    *freqs.iter().max_by(|a, b| level(**a).total_cmp(&level(**b))).unwrap()
}

#[test]
fn a_stretched_tone_keeps_its_pitch_or_takes_the_one_asked_for() {
    // four beats at 100 bpm, squeezed into four at 120
    let tone = |n: usize| (0..n).map(|i| (i as f64 * 220.0 * std::f64::consts::TAU / SR).sin() as f32 * 0.5).collect();
    let shifts = [(0.0, 220.0), (7.0, 329.6), (-12.0, 110.0)];
    for (semis, want) in shifts {
        for mode in [WarpMode::Tones, WarpMode::Complex] {
            let (doc, sounds) = clip(tone(115_200), 100.0, mode, semis);
            let got = pitch_of(&render(&doc, &sounds));
            assert!((got / want - 1.0).abs() < 0.01, "{mode:?} {semis}: {got} Hz, want {want}");
        }
        // the grains of `beats` put a long tone on the nearest multiple of
        // their own rate, 47 a second: near, but rough
        let (doc, sounds) = clip(tone(115_200), 100.0, WarpMode::Stretch, semis);
        let around: Vec<f64> = (-30..=30).map(|k| want * (k as f64 / 48.0).exp2()).collect();
        let got = strongest(&render(&doc, &sounds), &around);
        assert!((got - want).abs() < 24.0, "beats {semis}: {got} Hz, want {want}");
    }
}

#[test]
fn stretched_hits_land_on_the_beat() {
    // a click on every beat at 100 bpm
    let mut x = vec![0.0f32; 115_200];
    for b in 0..4 {
        for k in 0..400 {
            x[b * 28_800 + k] = (1.0 - k as f32 / 400.0) * if k % 12 < 6 { 0.8 } else { -0.8 };
        }
    }
    for mode in [WarpMode::Tones, WarpMode::Complex] {
        let (doc, sounds) = clip(x.clone(), 100.0, mode, 0.0);
        let out = render(&doc, &sounds);
        for b in 1..4 {
            // half a second a beat at 120
            let at = b * 24_000;
            let first = (at - 6_000..at + 6_000).find(|&i| out[i].abs() > 0.3).expect("a hit") as i64;
            assert!((first - at as i64).abs() < 240, "{mode:?} beat {b}: {} samples off", first - at as i64);
        }
    }
}

#[test]
fn background_stretches_end_up_as_an_export_has_them() {
    let noise = |i: u32| (i.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_536.0 - 0.5;
    let (doc, sounds) = clip((0..115_200).map(noise).collect(), 100.0, WarpMode::Complex, 2.0);
    let want = render(&doc, &sounds);
    let store = Stretches::in_background(1);
    let play = || {
        let c = sat_compile::compile_with_plugins(&doc, SR, 256, &sounds, &NoPlugins, &store).unwrap();
        sat_engine::render(c.schedule, 0, want.len(), 256).0
    };
    // there is something to hear at once
    assert!(play().iter().any(|v| v.abs() > 0.1));
    let t0 = std::time::Instant::now();
    while store.waiting() > 0 {
        assert!(t0.elapsed().as_secs() < 60, "never done");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(store.arrived());
    assert!(play() == want, "playback and export differ");
}
