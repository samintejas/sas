//! The clip launcher through the engine: audio clips, launches that come in
//! part way, launches timed across the transport's loop, and taking one
//! back.

mod common;

use std::sync::Arc;

use common::*;
use sat_compile::{Compiled, Sounds, compile, compile_with};
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::{Command, Engine, EngineHandle, LaunchAt, Sample, engine};

/// Samples in a beat at 120 bpm.
const BEAT: usize = 24_000;

/// An engine playing `c`, in blocks of [`BLOCK`].
struct Run {
    e: Engine,
    h: EngineHandle,
}

impl Run {
    fn new(c: &Compiled) -> Run {
        let (e, h) = engine(c.schedule.clone(), 64);
        Run { e, h }
    }

    fn send(&mut self, cmds: impl IntoIterator<Item = Command>) {
        for c in cmds {
            self.h.send(c).unwrap();
        }
    }

    fn play(&mut self, frames: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
        for (l, r) in l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)) {
            self.e.process(l, r);
        }
        l
    }
}

/// A track with one looping audio clip, a beat long, whose sound rises from
/// nothing over the beat: how loud it is says where in the clip it is. The
/// clip is nowhere in the arrangement.
fn rising() -> (Compiled, TrackId, ClipId) {
    let mut h = History::new(Document::new(1), 10);
    let (track, op) = Op::add_track("loop", None, 0);
    let (clip, audio) = (ClipId::new(), AudioId::new());
    let file = AudioFile {
        id: audio,
        name: "r".into(),
        file: "r.wav".into(),
        rate: SR as u32,
        channels: 1,
        frames: BEAT as u64,
    };
    let take = Take { audio, name: "take 1".into(), offset: 0 };
    let length = Ticks::quarters(1);
    h.apply(
        "clip",
        [
            op,
            Op::AddAudio { file },
            Op::AddClip { id: clip, track, name: "r".into(), color: Color(1), length, looped: true, seed: 1 },
            Op::SetClipAudio { clip, audio: Some(AudioClip::single(take)) },
        ],
    )
    .unwrap();
    let data: Vec<f32> = (0..BEAT).map(|i| i as f32 / BEAT as f32 * 0.5).collect();
    let sounds: Sounds = [(audio, Arc::new(Sample::from_interleaved(SR as f32, 1, &data)))].into();
    (compile_with(h.doc(), SR, BLOCK, &sounds).unwrap(), track, clip)
}

#[test]
fn a_launched_audio_clip_plays_from_its_start_and_loops() {
    let (c, track, clip) = rising();
    let mut run = Run::new(&c);
    run.send(c.launches(track, Some(clip), BEAT as i64));
    run.send([Command::Play]);
    let out = run.play(BEAT * 4);
    assert_eq!(rms(&out[..BEAT]), 0.0, "it waits for its line");
    // twice round, the same both times and rising in each
    let at = |beat: usize, part: f32| out[beat * BEAT + (part * BEAT as f32) as usize];
    for beat in [1, 2, 3] {
        assert!(at(beat, 0.25) > 0.01);
        assert!((at(beat, 0.75) / at(beat, 0.25) - 3.0).abs() < 0.02, "beat {beat}");
        assert!((at(beat, 0.5) - at(1, 0.5)).abs() < 1e-4);
    }
    run.send(c.launches(track, None, BEAT as i64 * 5));
    let out = run.play(BEAT * 2);
    assert!(rms(&out[..BEAT]) > 0.01);
    assert!(rms(&out[BEAT + 1000..]) < 1e-6, "stopped at the next beat");
}

#[test]
fn a_legato_launch_comes_in_part_way() {
    let (c, track, clip) = rising();
    let play = |phase: Ticks| {
        let mut run = Run::new(&c);
        let at = c.launch_at(Ticks::quarters(1), phase);
        run.send(c.launches(track, Some(clip), at));
        run.send([Command::Play]);
        run.play(BEAT * 2)
    };
    let (whole, half) = (play(Ticks::ZERO), play(Ticks::sixteenths(2)));
    let quarter = BEAT + BEAT / 4;
    assert!((half[quarter] / whole[quarter] - 3.0).abs() < 0.02, "a quarter in, it is at three quarters");
    assert_eq!(rms(&half[..BEAT]), 0.0);
}

#[test]
fn a_launch_taken_back_leaves_what_plays_alone() {
    let (c, track, clip) = rising();
    let play = |cancel: bool| {
        let mut run = Run::new(&c);
        run.send(c.launches(track, Some(clip), 0));
        run.send([Command::Play]);
        run.play(BLOCK);
        run.send(c.launches(track, None, BEAT as i64));
        if cancel {
            run.send(c.cancel(track, None));
        }
        run.play(BEAT * 2)
    };
    assert!(rms(&play(false)[BEAT + 1000..]) < 1e-6);
    assert!(rms(&play(true)[BEAT + 1000..]) > 0.01);
}

/// The song's bass alone, looping its first bar, with its clip.
fn looping() -> (Compiled, TrackId, ClipId, Option<(i64, i64)>) {
    let mut s = song();
    let range = LoopRange { start: Ticks::ZERO, end: Ticks::quarters(4), enabled: true };
    s.h.apply("solo", [Op::SetTrackFlag { id: s.bass, flag: TrackFlag::Solo, on: true }, Op::SetLoop { range }])
        .unwrap();
    let c = compile(s.h.doc(), SR, BLOCK).unwrap();
    let range = c.loop_samples(s.h.doc());
    (c, s.bass, s.bass_clip, range)
}

#[test]
fn a_launch_past_the_loops_end_waits_for_the_next_time_round() {
    let (c, bass, clip, range) = looping();
    let bar = BEAT * 4;
    let mut run = Run::new(&c);
    // the launcher has the track, silent, and the clip comes in on beat 2
    // of the next time round
    run.send([Command::SetLoop(range)]);
    run.send(c.launches(bass, None, 0));
    run.send([Command::Play]);
    run.play(BLOCK);
    run.send(c.launches(bass, Some(clip), (bar + BEAT) as i64));
    let out = run.play(bar * 2 - BLOCK);
    let first = bar - BLOCK;
    assert!(rms(&out[..first + BEAT - BLOCK]) < 1e-6, "not this time round, nor on its first beat");
    assert!(rms(&out[first + BEAT..first + BEAT + 9000]) > 0.01, "on the second beat");
    let (at, laps) = run.h.telemetry().clock();
    assert_eq!((at as usize, laps), (0, 2));
}

#[test]
fn a_launch_timed_before_the_transport_looped_still_lands_on_its_beat() {
    let (c, bass, clip, range) = looping();
    let bar = BEAT * 4;
    // when the launch is sent the transport is just into its second round,
    // but the app timed it in the first: a bar and a beat from the start
    let play = |lap: u16| {
        let mut run = Run::new(&c);
        run.send([Command::SetLoop(range)]);
        run.send(c.launches(bass, None, 0));
        run.send([Command::Play]);
        run.play(bar + BLOCK);
        assert_eq!(run.h.telemetry().clock().1, 1);
        run.send([Command::LaunchLap(lap)]);
        run.send(c.launches(bass, Some(clip), LaunchAt::from((bar + BEAT) as i64)));
        run.play(bar - BLOCK)
    };
    assert!(rms(&play(0)[BEAT..BEAT + 9000]) > 0.01, "moved back with the loop");
    assert!(rms(&play(1)) < 1e-6, "timed in this round, it is for the next");
}
