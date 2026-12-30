//! The demo song: it plays the same exported as live, every section sounds,
//! and it shows off what the DAW can do.

use sat_doc::{Curve, ParamTarget};
use sat_engine::{Command, engine};
use sat_ui::demo::{bars, demo};

const SR: f64 = 48_000.0;

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

#[test]
fn the_demo_exports_sample_for_sample_as_it_plays() {
    let d = demo();
    // into the drop: impact, crash, guitars, the reese and its cc lane
    let (from, to) = (bars(35), bars(37));
    let (l, _) = sat_compile::render_range(&d.doc, d.sounds.sounds(), SR, from, to, false).unwrap();
    let c = sat_compile::compile_with(&d.doc, SR, 1024, d.sounds.sounds()).unwrap();
    let start = c.sample(from);
    // live, the master's limiter looks ahead: what plays is that much late
    let late = c.schedule.latency();
    let (mut e, mut h) = engine(c.schedule, 8);
    h.send(Command::Locate(start)).unwrap();
    h.send(Command::Play).unwrap();
    let (mut pl, mut pr) = (vec![0.0f32; late + l.len()], vec![0.0f32; late + l.len()]);
    for (a, b) in pl.chunks_mut(441).zip(pr.chunks_mut(441)) {
        e.process(a, b);
    }
    assert_eq!(pl[late..].iter().zip(&l).position(|(a, b)| a != b), None);
}

#[test]
fn every_section_sounds_and_the_drops_hit_hardest() {
    let d = demo();
    let names: Vec<&str> = d.doc.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["intro", "riff", "verse", "build", "drop", "riff 2", "break", "build 2", "drop 2", "outro"]);
    let level = |bar: i64| {
        let (l, _) = sat_compile::render_range(&d.doc, d.sounds.sounds(), SR, bars(bar), bars(bar + 1), false).unwrap();
        assert!(l.iter().all(|x| x.is_finite() && x.abs() <= 1.0), "bar {bar} clips");
        rms(&l)
    };
    let levels: Vec<f32> = d.doc.sections.iter().map(|s| level(s.start.0 / bars(1).0 + 1)).collect();
    for (n, v) in names.iter().zip(&levels) {
        assert!(*v > 0.01, "{n} is silent: {v}");
    }
    assert!(levels[4] > levels[0] * 1.5 && levels[4] > levels[2] && levels[8] > levels[6], "{levels:?}");
}

#[test]
fn the_demo_shows_off_the_toolbox() {
    let d = demo();
    let doc = &d.doc;
    let kinds: Vec<&str> = doc.modules.values().map(|m| m.kind.as_str()).collect();
    for k in [
        sat_modules::fx::HALL,
        sat_modules::fx::FILTER_DELAY,
        sat_modules::instrument::BASS_808,
        sat_modules::instrument::STRING,
        sat_modules::instrument::UNISON,
        sat_modules::instrument::FM_OP,
        sat_modules::instrument::FOLD,
        sat_modules::chords::CHORD_BUILDER,
        sat_modules::EUCLID,
    ] {
        assert!(kinds.contains(&k), "no {k}");
    }
    // the drums are multi-lane euclids now (the old drum sequencer converted)
    assert!(!kinds.contains(&sat_modules::DRUM_SEQ));
    assert!(doc.modules.values().any(|m| m.kind == sat_modules::EUCLID && sat_modules::euclid::lane_count(m) > 4));
    // two sliced kits and the sliced vocal
    assert_eq!(doc.modules.values().filter(|m| !m.slices.is_empty()).count(), 3);
    // a warped, comped vocal
    let warped = doc.clips.values().filter_map(|c| c.audio.as_ref()).filter(|a| a.warp.is_some()).count();
    assert!(warped >= 2);
    assert!(
        doc.clips
            .values()
            .filter_map(|c| c.audio.as_ref())
            .any(|a| a.warp.as_ref().is_some_and(|w| w.markers.len() > 9))
    );
    // cc lanes on clips, arrangement lanes with curves
    let cc = doc.clips.values().flat_map(|c| c.envelopes.keys()).filter(|t| matches!(t, ParamTarget::Module { .. }));
    assert!(cc.count() >= 3);
    let module_lanes: Vec<_> = doc.lanes.values().filter(|l| matches!(l.target, ParamTarget::Module { .. })).collect();
    assert!(module_lanes.len() >= 5);
    assert!(module_lanes.iter().flat_map(|l| l.points.iter()).any(|p| matches!(p.curve, Curve::Bend(_))));
    // notes that roll a new velocity, pan or chance each time
    let rolled =
        doc.patterns.values().flat_map(|p| p.notes.iter()).filter(|n| n.expr.random() || n.chance < 1.0).count();
    assert!(rolled > 50, "{rolled}");
    assert_eq!(sat_compile::song_end(doc), bars(96));
    assert!(d.selected != sat_doc::ClipId::from_u128(0));
}

#[test]
fn the_singer_is_in_time() {
    let d = demo();
    let named = |n: &str| d.doc.clips.values().find(|c| c.name == n).unwrap();
    for n in ["verse", "chorus", "chorus 2"] {
        let c = named(n);
        let warp = c.audio.as_ref().unwrap().warp.as_ref().unwrap();
        // every pin moves forward, inside the clip, and only the breath after
        // "sun" is stretched past what a voice can take
        for (a, b) in warp.markers.iter().zip(warp.markers.iter().skip(1)) {
            let beats = (b.tick.0 - a.tick.0) as f64 / sat_doc::sat_time::PPQ as f64;
            let speed = (b.secs - a.secs) / (beats * 60.0 / sat_ui::demo::BPM as f64);
            assert!((0.7..1.6).contains(&speed) || a.secs == 8.95, "{n}: {speed} at {}", a.secs);
            assert!(b.tick < c.length);
        }
    }
}
