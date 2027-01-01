//! Slicing an audio clip to a new track: a sampler cut at the clip's hits
//! and a clip of notes that plays them where the audio played.

use sat_doc::sat_time::Ticks;
use sat_doc::*;

const SR: f64 = 48_000.0;

/// A project with one track holding a four-beat audio clip of a click every
/// second (a loop played at 60 bpm), placed at the start. Returns the
/// project, the pool, the clip and the sound.
fn clicks() -> (History, sat_disk::Pool, ClipId, AudioId) {
    let mut h = History::new(Document::new(1), 10);
    let mut pool = sat_disk::Pool::default();
    let mut l = vec![0.0f32; 240_000];
    for k in 0..5 {
        for j in 0..2_000 {
            l[k * 48_000 + j] = (-(j as f32) / 300.0).exp() * if j % 2 == 0 { 0.9 } else { -0.9 };
        }
    }
    let file = pool.add("loop", sat_engine::Sample { rate: 48_000.0, r: l.clone(), l });
    let a = file.id;
    let (t, op) = Op::add_track("drums", None, 0);
    let clip = ClipId::new();
    h.apply(
        "region",
        [
            op,
            Op::AddClip {
                id: clip,
                track: t,
                name: "loop".into(),
                color: Color(3),
                length: Ticks::quarters(4),
                looped: false,
                seed: 1,
            },
            Op::AddAudio { file },
            Op::AddPlacement {
                id: PlacementId::new(),
                clip,
                start: Ticks::ZERO,
                offset: Ticks::ZERO,
                length: Ticks::quarters(4),
            },
        ],
    )
    .unwrap();
    let take = Take { audio: a, name: "take 1".into(), offset: 0 };
    let ac = AudioClip { warp: Some(Warp::at(60.0)), ..AudioClip::single(take) };
    h.apply("warp", [Op::SetClipAudio { clip, audio: Some(ac) }]).unwrap();
    (h, pool, clip, a)
}

#[test]
fn a_warped_clip_slices_into_notes_on_its_beats() {
    let (mut h, pool, clip, a) = clicks();
    let onsets = pool.onsets(a).unwrap().to_vec();
    assert_eq!(onsets.len(), 5, "{onsets:?}");
    let tempo = h.doc().tempo_map().unwrap();
    let (track, ops) = sat_ui::slice::slice_to_track(h.doc(), &tempo, clip, &onsets, 48_000.0).unwrap();
    h.apply("slice", ops).unwrap();
    let d = h.doc();
    // a sampler with the sound and a slice per hit heard in the clip
    let ins = d.tracks[&track].instrument_zone.unwrap();
    let smp = d.modules_on(ins).find(|m| m.kind == sat_modules::instrument::SAMPLER).unwrap();
    assert_eq!(smp.audio, Some(a));
    assert_eq!(smp.slices.len(), 4, "{:?}", smp.slices);
    // and notes on the beats, C1 up, placed where the audio clip is
    let c = d.clips.values().find(|c| c.track == track).unwrap();
    let roll = d.modules_on(d.tracks[&track].source_zone.unwrap()).next().unwrap().id;
    let notes = sat_modules::base_notes(d, roll, c.id);
    let starts: Vec<(i64, u8)> = notes.iter().map(|n| (n.start.0, n.pitch)).collect();
    assert_eq!(starts, vec![(0, 36), (960, 37), (1920, 38), (2880, 39)]);
    assert_eq!(d.placements.values().filter(|p| p.clip == c.id).count(), 1);

    // muted, the original is silent and the slices play the hits on the beats
    let orig = d.clips[&clip].track;
    h.apply("mute", [Op::SetTrackFlag { id: orig, flag: TrackFlag::Mute, on: true }]).unwrap();
    let c = sat_compile::compile_with(h.doc(), SR, 256, pool.sounds()).unwrap();
    let (l, _) = sat_engine::render(c.schedule, 0, 4 * 24_000, 256);
    let loud = |at: usize| l[at..at + 400].iter().fold(0.0f32, |m, x| m.max(x.abs()));
    for beat in 0..4 {
        assert!(loud(beat * 24_000) > 0.2, "a hit on beat {beat}");
        assert!(loud(beat * 24_000 + 12_000) < 0.01, "quiet between hits");
    }
}
