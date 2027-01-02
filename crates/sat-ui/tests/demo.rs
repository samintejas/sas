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
    // into the first drop: riser, impact, harp, guitar, wall and 808
    let (from, to) = (bars(15), bars(17));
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
    assert_eq!(names, ["near", "dusk", "lift", "glow", "dream", "lift 2", "both", "home"]);
    let level = |bar: i64| {
        let (l, _) = sat_compile::render_range(&d.doc, d.sounds.sounds(), SR, bars(bar), bars(bar + 1), false).unwrap();
        assert!(l.iter().all(|x| x.is_finite() && x.abs() <= 1.0), "bar {bar} clips");
        rms(&l)
    };
    let levels: Vec<f32> = d.doc.sections.iter().map(|s| level(s.start.0 / bars(1).0 + 1)).collect();
    for (n, v) in names.iter().zip(&levels) {
        assert!(*v > 0.01, "{n} is silent: {v}");
    }
    for drop in [levels[3], levels[6]] {
        assert!([0, 1, 4, 7].iter().all(|i| drop > levels[*i] * 1.3), "{levels:?}");
    }
}

#[test]
fn the_demo_shows_off_the_toolbox() {
    let d = demo();
    let doc = &d.doc;
    let kinds: Vec<&str> = doc.modules.values().map(|m| m.kind.as_str()).collect();
    for k in [
        sat_modules::fx::HALL,
        sat_modules::instrument::MULTI,
        sat_modules::instrument::SAMPLER,
        sat_modules::instrument::BASS_808,
        sat_modules::instrument::UNISON,
        sat_modules::instrument::FM_OP,
        sat_modules::chords::CHORD_BUILDER,
        sat_modules::EUCLID,
    ] {
        assert!(kinds.contains(&k), "no {k}");
    }
    // arrangement lanes on its sounds, with curves
    let module_lanes = doc.lanes.values().filter(|l| matches!(l.target, ParamTarget::Module { .. })).count();
    let in_clips = doc.clips.values().flat_map(|c| c.envelopes.keys());
    let module_lanes = module_lanes + in_clips.filter(|t| matches!(t, ParamTarget::Module { .. })).count();
    assert!(module_lanes >= 5, "{module_lanes}");
    let points = doc.clips.values().flat_map(|c| c.envelopes.values()).chain(doc.lanes.values().map(|l| &l.points));
    assert!(points.flatten().any(|p| matches!(p.curve, Curve::Bend(_))));
    assert_eq!(sat_compile::song_end(doc), bars(72));
    assert!(doc.clips.contains_key(&d.selected));
}

#[test]
fn the_tune_is_in_key_and_the_guitar_bends() {
    let d = demo();
    let notes = |clip: &str| {
        let c = d.doc.clips.values().find(|c| c.name == clip).unwrap().id;
        let p = d.doc.patterns.iter().find(|(k, _)| k.1 == c).unwrap().1;
        p.notes.iter().copied().collect::<Vec<_>>()
    };
    let guitar = notes("dreaming");
    // e major, and the c of its borrowed a minor
    for n in guitar.iter().chain(&notes("figure")).chain(&notes("bells")) {
        assert!([4, 6, 8, 9, 11, 1, 3, 0].contains(&(n.pitch % 12)), "{}", n.pitch);
    }
    let bent = guitar.iter().filter_map(|n| n.expr.curves).filter(|c| !d.doc.curves[c].bend.is_empty()).count();
    assert!(bent > 5, "{bent}");
}
