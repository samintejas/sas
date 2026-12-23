//! The demo song exports exactly as it plays: patches, drums, samplers,
//! comped audio clips, fx, sends and automation, whatever block sizes the
//! audio device asks for.

use sat_doc::sat_time::Ticks;
use sat_engine::{Command, engine};
use sat_ui::fixture::{bars, fixture};

const SR: f64 = 48_000.0;

/// Plays from `from` like the app does: a schedule for blocks of 1024,
/// device callbacks of `cb` frames, the loop off. Returns `frames` from
/// when `from` is heard (live, the master's limiter makes it late).
fn playback(d: &sat_ui::fixture::Demo, from: Ticks, cb: usize, frames: usize) -> Vec<f32> {
    let c = sat_compile::compile_with(&d.doc, SR, 1024, d.sounds.sounds()).unwrap();
    let start = c.sample(from);
    let late = c.schedule.latency();
    let frames = late + frames;
    let (mut e, mut h) = engine(c.schedule, 8);
    h.send(Command::Locate(start)).unwrap();
    h.send(Command::Play).unwrap();
    let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
    let mut i = 0;
    while i < frames {
        let n = cb.min(frames - i);
        let mut k = 0;
        while k < n {
            let m = 1024.min(n - k);
            e.process(&mut l[i + k..i + k + m], &mut r[i + k..i + k + m]);
            k += m;
        }
        i += n;
    }
    l.split_off(late)
}

#[test]
fn the_demo_exports_sample_for_sample_as_it_plays() {
    let d = fixture();
    // bars 5–6: the verse, with the comped vocal and its crossfades
    let (from, to) = (bars(4), bars(6));
    let (l, r) = sat_compile::render_range(&d.doc, d.sounds.sounds(), SR, from, to, false).unwrap();
    assert_eq!(l.len(), r.len());
    let frames = l.len();
    assert!(l.iter().fold(0.0f32, |a, x| a.max(x.abs())) > 0.05, "it sounds");
    for cb in [240, 441] {
        let p = playback(&d, from, cb, frames);
        let first = p.iter().zip(&l).position(|(a, b)| a != b);
        assert_eq!(first, None, "callbacks of {cb}: first difference at {first:?}");
    }
}

#[test]
fn a_song_export_runs_on_until_its_tail_falls_silent() {
    let d = fixture();
    let end = sat_compile::song_end(&d.doc);
    assert_eq!(end, bars(16));
    // the last bar, with the reverb and echo ringing out after it
    let (l, _) = sat_compile::render_range(&d.doc, d.sounds.sounds(), SR, bars(15), end, true).unwrap();
    let bar = (60.0 / 124.0 * 4.0 * SR) as usize;
    assert!(l.len() > bar + 4_800, "a tail: {} frames past the bar", l.len() as i64 - bar as i64);
    assert!(l.len() <= bar + (sat_compile::MAX_TAIL_SECS * SR) as usize);
    assert!(l[l.len() - 100..].iter().all(|x| x.abs() < 1e-3), "it ends quiet");
}

/// The demo with the bass clip "bass b" carrying a lane for its voice-out
/// level (a CC lane): `points` as (sixteenth, dB, hold).
fn with_level_lane(points: &[(i64, f32, bool)]) -> (sat_ui::fixture::Demo, sat_doc::TrackId) {
    use sat_doc::{Breakpoint, Curve, Op, ParamTarget};
    let mut d = fixture();
    let clip = d.doc.clips.values().find(|c| c.name == "bass b").unwrap().clone();
    let grid = d.doc.tracks[&clip.track].instrument_zone.unwrap();
    let vo = d
        .doc
        .modules
        .values()
        .find(|m| m.zone == grid && m.kind == sat_modules::instrument::VOICE_OUT)
        .expect("a voice out")
        .id;
    let pts: Vec<Breakpoint> = points
        .iter()
        .map(|&(s, v, hold)| Breakpoint {
            tick: Ticks::sixteenths(s),
            value: v,
            curve: if hold { Curve::Hold } else { Curve::Linear },
        })
        .collect();
    let mut h = sat_doc::History::new(d.doc.clone(), 4);
    h.apply(
        "lane",
        vec![Op::SetClipEnvelope {
            clip: clip.id,
            target: ParamTarget::Module { module: vo, param: "level".into() },
            points: pts.into(),
        }],
    )
    .unwrap();
    d.doc = h.doc().clone();
    (d, clip.track)
}

#[test]
fn a_clip_lane_drives_its_parameter_where_the_clip_plays() {
    let peak = |x: &[f32]| x.iter().fold(0f32, |m, v| m.max(v.abs()));
    let (plain, track) = with_level_lane(&[]);
    // bars 5–6, where "bass b" plays
    let bar = (60.0 / 124.0 * 4.0 * SR) as usize;
    let (l0, _) = sat_compile::render_track(&plain.doc, plain.sounds.sounds(), SR, track).unwrap();
    let l0 = &l0[4 * bar + bar / 4..6 * bar];
    // every demo gets fresh ids, so each render names its own track
    let (quiet, qtrack) = with_level_lane(&[(0, -60.0, true)]);
    let (l1, _) = sat_compile::render_track(&quiet.doc, quiet.sounds.sounds(), SR, qtrack).unwrap();
    // from the second beat (the bar before rings into the first)
    let l1 = &l1[4 * bar + bar / 4..6 * bar];
    assert!(peak(l0) > 0.05, "the bass plays");
    assert!(peak(l1) < peak(l0) * 0.05, "the lane holds it at -60 dB: {} vs {}", peak(l1), peak(l0));
    // a ramp exports sample for sample as it plays, whatever the callbacks
    let (ramp, _) = with_level_lane(&[(0, -40.0, false), (16, 0.0, false)]);
    let (from, to) = (bars(4), bars(6));
    let (l, _) = sat_compile::render_range(&ramp.doc, ramp.sounds.sounds(), SR, from, to, false).unwrap();
    for cb in [240, 441] {
        let p = playback(&ramp, from, cb, l.len());
        assert_eq!(p.iter().zip(&l).position(|(a, b)| a != b), None, "callbacks of {cb}");
    }
}

#[test]
fn an_arrangement_lane_drives_a_module_parameter_where_no_clip_lane_plays() {
    use sat_doc::{Breakpoint, Curve, LaneId, Op, ParamTarget};
    let peak = |x: &[f32]| x.iter().fold(0f32, |m, v| m.max(v.abs()));
    let bar = (60.0 / 124.0 * 4.0 * SR) as usize;
    let lane = |db: Option<f32>| {
        let mut d = fixture();
        let clip = d.doc.clips.values().find(|c| c.name == "bass b").unwrap().clone();
        let grid = d.doc.tracks[&clip.track].instrument_zone.unwrap();
        let vo =
            d.doc.modules.values().find(|m| m.zone == grid && m.kind == sat_modules::instrument::VOICE_OUT).unwrap().id;
        if let Some(db) = db {
            let id = LaneId::new();
            let target = ParamTarget::Module { module: vo, param: "level".into() };
            let pts = vec![Breakpoint { tick: Ticks::ZERO, value: db, curve: Curve::Linear }];
            let mut h = sat_doc::History::new(d.doc.clone(), 4);
            h.apply("lane", vec![Op::AddLane { id, target }, Op::SetLanePoints { id, points: pts.into() }]).unwrap();
            d.doc = h.doc().clone();
        }
        let (l, _) = sat_compile::render_track(&d.doc, d.sounds.sounds(), SR, clip.track).unwrap();
        peak(&l[4 * bar + bar / 4..6 * bar])
    };
    let (plain, quiet) = (lane(None), lane(Some(-60.0)));
    assert!(plain > 0.05, "the bass plays");
    assert!(quiet < plain * 0.05, "the arrangement lane holds it at -60 dB: {quiet} vs {plain}");
}
