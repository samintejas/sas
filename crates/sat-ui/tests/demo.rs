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
    // into the drop: impact, wall, arp, the bass and its cc lane
    let (from, to) = (bars(43), bars(45));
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
    assert_eq!(names, ["intro", "arps", "groove", "build", "drop", "break", "build 2", "drop 2", "outro"]);
    let level = |bar: i64| {
        let (l, _) = sat_compile::render_range(&d.doc, d.sounds.sounds(), SR, bars(bar), bars(bar + 1), false).unwrap();
        assert!(l.iter().all(|x| x.is_finite() && x.abs() <= 1.0), "bar {bar} clips");
        rms(&l)
    };
    let levels: Vec<f32> = d.doc.sections.iter().map(|s| level(s.start.0 / bars(1).0 + 1)).collect();
    for (n, v) in names.iter().zip(&levels) {
        assert!(*v > 0.01, "{n} is silent: {v}");
    }
    assert!(levels[4] > levels[0] * 1.5 && levels[4] > levels[2] && levels[7] > levels[5] * 1.5, "{levels:?}");
}

#[test]
fn the_demo_shows_off_the_toolbox() {
    let d = demo();
    let doc = &d.doc;
    let kinds: Vec<&str> = doc.modules.values().map(|m| m.kind.as_str()).collect();
    for k in [
        sat_modules::fx::HALL,
        sat_modules::fx::FILTER_DELAY,
        sat_modules::instrument::LADDER,
        sat_modules::instrument::RANDOM,
        sat_modules::instrument::STRING,
        sat_modules::instrument::UNISON,
        sat_modules::instrument::WAVETABLE,
        sat_modules::instrument::FM_OP,
        sat_modules::instrument::NOTE_SPLIT,
        sat_modules::chords::CHORD_BUILDER,
        sat_modules::notefx::ARP,
        sat_modules::notefx::CHANCE,
        sat_modules::EUCLID,
        sat_modules::TURING,
    ] {
        assert!(kinds.contains(&k), "no {k}");
    }
    // a ring for every drum
    assert!(doc.modules.values().any(|m| m.kind == sat_modules::EUCLID && sat_modules::euclid::lane_count(m) >= 4));
    // cc lanes on clips, arrangement lanes with curves
    let cc = doc.clips.values().flat_map(|c| c.envelopes.keys()).filter(|t| matches!(t, ParamTarget::Module { .. }));
    assert!(cc.count() >= 3);
    let module_lanes: Vec<_> = doc.lanes.values().filter(|l| matches!(l.target, ParamTarget::Module { .. })).collect();
    assert!(module_lanes.len() >= 5);
    assert!(module_lanes.iter().flat_map(|l| l.points.iter()).any(|p| matches!(p.curve, Curve::Bend(_))));
    assert_eq!(sat_compile::song_end(doc), bars(104));
    assert!(d.selected != sat_doc::ClipId::from_u128(0));
}

#[test]
fn most_of_it_is_generated_and_every_pass_is_in_key() {
    let d = demo();
    let doc = &d.doc;
    let (mut drawn, mut made) = (0, 0);
    for c in doc.clips.values().filter(|c| sat_modules::own::plays_notes(c)) {
        let from = sat_modules::clip_sources(doc, c.id);
        assert_eq!(from.len(), 1, "{} plays one chain", c.name);
        let track = doc.tracks[&c.track].name.as_str();
        // another pass of the chance and random modules still fits the chords
        for cycle in 0..8 {
            let notes = sat_modules::effective_notes_at(doc, from[0], c.id, cycle);
            assert!(!notes.is_empty(), "{} is empty", c.name);
            if !["kick", "kit", "percussion"].contains(&track) {
                // d major
                let off = notes.iter().find(|n| ![2, 4, 6, 7, 9, 11, 1].contains(&(n.pitch % 12)));
                assert!(off.is_none(), "{}: {off:?}", c.name);
            }
        }
        if doc.modules[&from[0]].kind == sat_modules::PIANO_ROLL { drawn += 1 } else { made += 1 }
    }
    assert!(made > drawn * 2, "{made} generated, {drawn} drawn");
}

#[test]
fn the_lead_is_phrased_with_bends_and_pressure() {
    let d = demo();
    let c = d.doc.clips.values().find(|c| c.name == "tune").unwrap().id;
    let p = d.doc.patterns.iter().find(|(k, _)| k.1 == c).unwrap().1;
    let shaped = p.notes.iter().filter_map(|n| n.expr.curves).filter(|c| !d.doc.curves[c].bend.is_empty()).count();
    assert!(shaped > 10, "{shaped}");
}
