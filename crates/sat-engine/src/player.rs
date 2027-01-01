//! Audio clip playback: a track's audio as segments on the timeline.
//!
//! The compiler turns clips, comps and fades into [`AudioSeg`]s: a piece of
//! one sound placed at a timeline sample, with its own fade in and out.
//! Crossfades are two segments overlapping with opposite fades, both
//! equal-power, so a comp boundary keeps its loudness. The arrangement
//! plays statelessly: any block at any position renders the same samples.
//! The clip launcher can take the track over: a launched clip plays from
//! its own segments, looping on its own length.

use std::sync::Arc;

use crate::sampler::Sample;
use crate::sequencer::LaunchAt;

/// A piece of a sound on the timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSeg {
    /// Timeline sample where it starts.
    pub at: i64,
    /// Length in timeline samples.
    pub len: i64,
    /// The sound.
    pub sound: Arc<Sample>,
    /// Frame of the sound heard at `at`.
    pub src: f64,
    /// Fade in, in samples from `at`.
    pub fade_in: i64,
    /// Fade out, in samples before the end.
    pub fade_out: i64,
    /// Linear gain.
    pub gain: f32,
    /// Warping: where in the sound each timeline sample reads, instead of
    /// running from `src` at the sound's own speed.
    pub warp: Option<Arc<WarpMap>>,
}

/// A warped segment's read position over the timeline: points of
/// (timeline sample, sound frame), rising, joined by straight lines and
/// extended past both ends along the end slopes.
#[derive(Debug, Clone, PartialEq)]
pub struct WarpMap {
    /// The points.
    pub points: Vec<(i64, f64)>,
    /// Time stretch (pitch kept) rather than varispeed.
    pub stretch: bool,
    /// Frequency factor of a stretched sound (1 as it is, 2 an octave up).
    pub pitch: f64,
    /// Timeline samples where the sound's transients land, rising. The
    /// stretcher starts its grains afresh at each, so hits stay sharp.
    pub onsets: Vec<i64>,
}

/// How long a stretched slice rings on under the next hit, in samples.
const SLICE_XF: i64 = 96;

/// Grain length of the stretcher, in timeline samples. Grains start every
/// half grain on a grid fixed to the timeline, so any block renders the same.
pub const GRAIN: i64 = 2048;

impl WarpMap {
    /// The sound frame read at timeline sample `t`.
    pub fn frame_at(&self, t: f64) -> f64 {
        let p = &self.points;
        match p.len() {
            0 => 0.0,
            1 => p[0].1,
            n => {
                let i = p.partition_point(|q| (q.0 as f64) <= t).clamp(1, n - 1);
                let (a, b) = (p[i - 1], p[i]);
                a.1 + (t - a.0 as f64) * (b.1 - a.1) / (b.0 - a.0).max(1) as f64
            }
        }
    }

    /// One frame of the warped sound at timeline sample `t`. Repitch reads
    /// straight along the map; stretch overlaps grains, each read at the
    /// sound's own speed from where the map puts the grain's start.
    fn read(&self, sound: &Sample, t: i64, ratio: f64) -> (f32, f32) {
        if !self.stretch {
            return sound.at(self.frame_at(t as f64));
        }
        let ratio = ratio * self.pitch;
        let i = self.onsets.partition_point(|&o| o <= t);
        let anchor = i.checked_sub(1).map(|k| self.onsets[k]);
        let (mut l, mut r) = self.grains(sound, anchor, t, ratio);
        // the slice before rings on briefly under a new hit, unless it plays
        // the same (at the sound's own tempo), which would double the hit
        let before = i.checked_sub(2).map(|k| self.onsets[k]);
        if let Some(a) = anchor
            && t - a < SLICE_XF
            && !self.runs_on(before, a, t, ratio)
        {
            let (pl, pr) = self.grains(sound, before, t, ratio);
            let g = 1.0 - (t - a) as f32 / SLICE_XF as f32;
            l += pl * g;
            r += pr * g;
        }
        (l, r)
    }

    /// Whether the grains from `before` read the sound at `t` just where the
    /// slice from `anchor` does.
    fn runs_on(&self, before: Option<i64>, anchor: i64, t: i64, ratio: f64) -> bool {
        let hop = GRAIN / 2;
        let base = before.unwrap_or(0);
        let last = base + (t - base).div_euclid(hop) * hop;
        let origin = |g: i64| self.frame_at(g as f64) - g as f64 * ratio;
        let here = origin(anchor);
        [last, last - hop].into_iter().all(|g| (origin(g) - here).abs() < 1.0)
    }

    /// Two grains overlapping at `t` on a grid every half grain from
    /// `anchor` (or from the timeline's start), under a sin² window, which
    /// sums to one at that spacing. The first grain after an anchor plays
    /// at full level from its start.
    fn grains(&self, sound: &Sample, anchor: Option<i64>, t: i64, ratio: f64) -> (f32, f32) {
        let hop = GRAIN / 2;
        let base = anchor.unwrap_or(0);
        let k0 = (t - base).div_euclid(hop);
        let (mut l, mut r) = (0.0, 0.0);
        for k in [k0, k0 - 1] {
            let g = base + k * hop;
            let w = if anchor.is_some() && k < 0 {
                continue;
            } else if anchor.is_some() && k0 == 0 {
                1.0
            } else {
                let x = (t - g) as f64 / GRAIN as f64;
                (x * core::f64::consts::PI).sin().powi(2) as f32
            };
            let (a, b) = sound.at(self.frame_at(g as f64) + (t - g) as f64 * ratio);
            l += a * w;
            r += b * w;
        }
        (l, r)
    }
}

/// An audio clip the launcher can play: its segments, counted from the
/// clip's start.
#[derive(Debug, Clone)]
pub struct AudioClipSegs {
    /// Stable key (from the document's clip id), so launches survive recompiles.
    pub key: u64,
    /// Its segments, `at` from 0 to `len`, sorted by [`AudioPlayer::with_clips`].
    pub segs: Vec<AudioSeg>,
    /// Length in samples (at least 1).
    pub len: i64,
    /// Loops until stopped; otherwise plays once.
    pub looped: bool,
}

/// What a player plays from.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum From {
    /// The arrangement's segments.
    #[default]
    Arrangement,
    /// The launcher, with nothing (or no audio clip) launched.
    Silence,
    /// The launcher's clip (index), from the sample it started at.
    Clip(usize, i64),
}

/// The node playing a track's audio: its arrangement's segments, or the
/// audio clip launched over them.
#[derive(Debug, Clone)]
pub struct AudioPlayer {
    segs: Vec<AudioSeg>,
    clips: Vec<AudioClipSegs>,
    now: From,
    /// A launch (or a stop) waiting for its sample.
    pending: Option<(Option<u64>, LaunchAt)>,
    /// What the last launch or stop cut off, fading out from that sample.
    tail: Option<(From, i64)>,
    /// The timeline sample the next block would start at while playing, and
    /// how far a stop's fade-out has got.
    stopping: Option<(i64, usize)>,
}

/// Seconds a sound fades out over when the transport stops in it.
const STOP_FADE_S: f64 = 0.005;

/// Equal-power fade gain for `x` from 0 (silent) to 1 (full).
fn fade(x: f64) -> f32 {
    (x.clamp(0.0, 1.0) * core::f64::consts::FRAC_PI_2).sin() as f32
}

/// Adds the part of `segs` from `t0` (in their own time) for `len` frames
/// to `out` from frame `off`, scaled by `env` (by frame).
fn add_segs(
    segs: &[AudioSeg],
    out: &mut crate::Buf,
    off: usize,
    t0: i64,
    len: usize,
    sr: f64,
    env: impl Fn(usize) -> f32,
) {
    let t1 = t0 + len as i64;
    // segments starting after this block are all later in the list
    let end = segs.partition_point(|s| s.at < t1);
    for s in &segs[..end] {
        let (a, b) = (t0.max(s.at), t1.min(s.at + s.len));
        if a >= b {
            continue;
        }
        let ratio = s.sound.rate as f64 / sr;
        for t in a..b {
            let rel = t - s.at;
            let mut g = s.gain;
            if rel < s.fade_in {
                g *= fade((rel as f64 + 0.5) / s.fade_in as f64);
            }
            let left = s.len - rel;
            if left <= s.fade_out {
                g *= fade((left as f64 - 0.5) / s.fade_out as f64);
            }
            let (l, r) = match &s.warp {
                Some(w) => w.read(&s.sound, t, ratio),
                None => s.sound.at(s.src + rel as f64 * ratio),
            };
            let i = off + (t - t0) as usize;
            let g = g * env((t - t0) as usize);
            out.l[i] += l * g;
            out.r[i] += r * g;
        }
    }
}

fn sorted(mut segs: Vec<AudioSeg>) -> Vec<AudioSeg> {
    segs.retain(|s| s.len > 0);
    segs.sort_by_key(|s| s.at);
    segs
}

impl AudioPlayer {
    /// A player for `segs` (sorted here by start).
    pub fn new(segs: Vec<AudioSeg>) -> AudioPlayer {
        AudioPlayer {
            segs: sorted(segs),
            clips: Vec::new(),
            now: From::Arrangement,
            pending: None,
            tail: None,
            stopping: None,
        }
    }

    /// Adds the track's audio clips, for the launcher.
    pub fn with_clips(mut self, clips: Vec<AudioClipSegs>) -> AudioPlayer {
        self.clips =
            clips.into_iter().map(|c| AudioClipSegs { segs: sorted(c.segs), len: c.len.max(1), ..c }).collect();
        self
    }

    /// Queues audio clip `key` (or silence, with `None`) for sample `at`,
    /// in place of whatever was queued. What plays until then fades out
    /// there over a few ms. Returns false if the track has no such clip.
    pub fn launch(&mut self, key: Option<u64>, at: impl Into<LaunchAt>) -> bool {
        if key.is_some_and(|k| !self.clips.iter().any(|c| c.key == k)) {
            return false;
        }
        self.pending = Some((key, at.into()));
        true
    }

    /// Drops the launch or stop waiting, if any: what plays plays on.
    pub(crate) fn cancel(&mut self) {
        self.pending = None;
    }

    /// Plays the arrangement's audio again.
    pub fn back_to_arrangement(&mut self) {
        self.now = From::Arrangement;
        self.pending = None;
        self.tail = None;
    }

    /// Whether the track has been handed to the launcher, or is about to be.
    pub fn follows_launcher(&self) -> bool {
        self.now != From::Arrangement || self.pending.is_some()
    }

    /// The transport looped back `by` samples: what the launcher plays
    /// carries on as if it had not.
    pub(crate) fn wrapped(&mut self, by: i64) {
        let back = |f: &mut From| {
            if let From::Clip(_, start) = f {
                *start -= by;
            }
        };
        back(&mut self.now);
        if let Some((f, cut)) = &mut self.tail {
            back(f);
            *cut -= by;
        }
        if let Some((_, at)) = &mut self.pending {
            *at = at.back(by);
        }
    }

    /// Carries what is launched over from the player this one replaces.
    pub(crate) fn adopt(&mut self, old: &AudioPlayer) {
        self.now = match old.now {
            From::Clip(i, start) => {
                let new = old.clips.get(i).and_then(|o| self.clips.iter().position(|c| c.key == o.key));
                new.map_or(From::Silence, |i| From::Clip(i, start))
            }
            f => f,
        };
        self.pending = old.pending.filter(|(k, _)| k.is_none_or(|k| self.clips.iter().any(|c| c.key == k)));
        self.tail = None;
    }

    /// The arrangement's segments, by start.
    pub fn segments(&self) -> &[AudioSeg] {
        &self.segs
    }

    pub(crate) fn process(&mut self, out: &mut crate::Buf, off: usize, len: usize, pos: Option<i64>, sr: f64) {
        let Some(t0) = pos else {
            // stopped mid-sound: let it fade rather than click
            let Some((t0, done)) = self.stopping else { return };
            let total = ((STOP_FADE_S * sr) as usize).max(1);
            let n = len.min(total - done);
            self.add(self.now, out, off, t0, n, sr, |k| 1.0 - (done + k) as f32 / total as f32);
            self.stopping = (done + n < total).then_some((t0 + n as i64, done + n));
            return;
        };
        let t1 = t0 + len as i64;
        let mut from = t0;
        if let Some((key, at)) = self.pending.filter(|(_, at)| at.at < t1) {
            // a launch or a stop lands in this block
            from = at.at.max(t0);
            self.add(self.now, out, off, t0, (from - t0) as usize, sr, |_| 1.0);
            self.pending = None;
            self.tail = Some((self.now, from));
            self.now = key
                .and_then(|k| self.clips.iter().position(|c| c.key == k))
                .map_or(From::Silence, |i| From::Clip(i, at.start));
        }
        self.add(self.now, out, off + (from - t0) as usize, from, (t1 - from) as usize, sr, |_| 1.0);
        if let Some((f, cut)) = self.tail {
            let fade_n = ((STOP_FADE_S * sr) as i64).max(1);
            let (a, b) = (cut.max(t0), (cut + fade_n).min(t1));
            if a < b {
                let done = a - cut;
                let env = |k: usize| 1.0 - (done + k as i64) as f32 / fade_n as f32;
                self.add(f, out, off + (a - t0) as usize, a, (b - a) as usize, sr, env);
            }
            // over, or the playhead moved away
            if cut + fade_n <= t1 || cut > t1 {
                self.tail = None;
            }
        }
        self.stopping = Some((t1, 0));
    }

    /// Adds `len` frames of `what` from timeline sample `t0`, scaled by
    /// `env` (by frame of the block).
    #[allow(clippy::too_many_arguments)]
    fn add(
        &self,
        what: From,
        out: &mut crate::Buf,
        off: usize,
        t0: i64,
        len: usize,
        sr: f64,
        env: impl Fn(usize) -> f32,
    ) {
        match what {
            From::Silence => {}
            From::Arrangement => add_segs(&self.segs, out, off, t0, len, sr, env),
            From::Clip(i, start) => {
                let Some(c) = self.clips.get(i) else { return };
                let mut k = 0;
                while k < len {
                    // up to where the clip comes round
                    let rel = t0 + k as i64 - start;
                    let rel = if c.looped { rel.rem_euclid(c.len) } else { rel };
                    if rel >= c.len {
                        return;
                    }
                    let n = ((c.len - rel) as usize).min(len - k);
                    add_segs(&c.segs, out, off + k, rel, n, sr, |j| env(k + j));
                    k += n;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Buf;

    fn dc(v: f32, frames: usize) -> Arc<Sample> {
        Arc::new(Sample { rate: 48_000.0, l: vec![v; frames], r: vec![v; frames] })
    }

    fn render(p: &mut AudioPlayer, from: i64, frames: usize) -> Vec<f32> {
        let mut out = Vec::new();
        let mut b = Buf { l: vec![0.0; 64], r: vec![0.0; 64] };
        let mut t = from;
        while out.len() < frames {
            b.l.fill(0.0);
            b.r.fill(0.0);
            p.process(&mut b, 0, 64, Some(t), 48_000.0);
            out.extend_from_slice(&b.l);
            t += 64;
        }
        out
    }

    #[test]
    fn segments_play_in_place_with_fades_and_crossfades() {
        let seg = |at, len, v, fi, fo| AudioSeg {
            at,
            len,
            sound: dc(v, 10_000),
            src: 0.0,
            fade_in: fi,
            fade_out: fo,
            gain: 1.0,
            warp: None,
        };
        // two takes of the same level crossfaded over 200 samples: no dip in power
        let mut p = AudioPlayer::new(vec![seg(1100, 1000, 0.5, 200, 0), seg(100, 1200, 0.5, 0, 200)]);
        let v = render(&mut p, 0, 2_400);
        assert!(v[..100].iter().all(|x| *x == 0.0));
        assert_eq!(v[500], 0.5);
        for x in &v[1100..1300] {
            // equal power: amplitudes sum above, never below, the level
            assert!((0.5..=0.71).contains(x), "{x}");
        }
        assert_eq!(v[1500], 0.5);
        assert!(v[2100..].iter().all(|x| *x == 0.0));
        // stateless: the same samples from any start
        assert_eq!(render(&mut p, 1024, 512), v[1024..1536].to_vec());
    }

    #[test]
    fn handed_to_the_launcher_the_audio_fades_out_and_comes_back() {
        let seg = AudioSeg {
            at: 0,
            len: 10_000,
            sound: dc(0.5, 10_000),
            src: 0.0,
            fade_in: 0,
            fade_out: 0,
            gain: 1.0,
            warp: None,
        };
        let mut p = AudioPlayer::new(vec![seg]);
        assert!(p.launch(None, 1_000));
        assert!(p.follows_launcher());
        let v = render(&mut p, 0, 3_072);
        assert_eq!(v[999], 0.5);
        assert!(v[1_100] < 0.5 && v[1_100] > 0.0, "a short fade, not a click");
        assert!(v[2_000..].iter().all(|x| *x == 0.0));
        p.back_to_arrangement();
        assert_eq!(render(&mut p, 2_048, 64)[0], 0.5);
    }

    #[test]
    fn launched_audio_clips_loop_swap_and_ride_over_transport_loops() {
        let seg = |v, len| AudioSeg {
            at: 0,
            len,
            sound: dc(v, 20_000),
            src: 0.0,
            fade_in: 0,
            fade_out: 0,
            gain: 1.0,
            warp: None,
        };
        // clip 1 sounds for its first half only
        let clips = vec![
            AudioClipSegs { key: 1, segs: vec![seg(0.5, 1_000)], len: 2_000, looped: true },
            AudioClipSegs { key: 2, segs: vec![seg(0.25, 1_000)], len: 1_000, looped: false },
        ];
        let mut p = AudioPlayer::new(vec![seg(1.0, 20_000)]).with_clips(clips);
        assert!(!p.launch(Some(9), 0), "no such clip");
        assert!(p.launch(Some(1), 1_000));
        let v = render(&mut p, 0, 6_400);
        assert_eq!(v[999], 1.0, "the arrangement until the launch");
        assert_eq!((v[1_500], v[2_500], v[3_500], v[4_500]), (0.5, 0.0, 0.5, 0.0), "then the clip, looping");
        // legato: another comes in 600 samples along, and plays once
        p.launch(Some(2), LaunchAt { at: 6_400, start: 5_800, pass: 0 });
        let v = render(&mut p, 6_400, 640);
        assert_eq!((v[300], v[500]), (0.25, 0.0));
        // a transport loop leaves the launched clip where it was
        p.launch(Some(1), 7_040);
        render(&mut p, 7_040, 960);
        p.wrapped(8_000);
        let v = render(&mut p, 0, 1_600);
        assert_eq!((v[20], v[60], v[1_100]), (0.5, 0.0, 0.5), "960 in, silent at 1000, round at 2000");
        // carried over a recompile, wherever the clip now is in the list
        let mut n = AudioPlayer::new(vec![]).with_clips(vec![
            AudioClipSegs { key: 5, segs: vec![], len: 10, looped: true },
            AudioClipSegs { key: 1, segs: vec![seg(0.5, 1_000)], len: 2_000, looped: true },
        ]);
        n.adopt(&p);
        assert_eq!(render(&mut n, 1_600, 64)[0], 0.5);
    }

    #[test]
    fn sources_play_from_their_offset_at_their_own_rate() {
        let ramp: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        let sound = Arc::new(Sample { rate: 24_000.0, l: ramp.clone(), r: ramp });
        let mut p = AudioPlayer::new(vec![AudioSeg {
            at: 0,
            len: 100,
            sound,
            src: 10.0,
            fade_in: 0,
            fade_out: 0,
            gain: 1.0,
            warp: None,
        }]);
        let v = render(&mut p, 0, 128);
        // at half the engine rate the sound moves half a frame per sample
        assert_eq!(v[0], 10.0);
        assert_eq!(v[40], 30.0);
        assert_eq!(v[100], 0.0);
    }

    #[test]
    fn stopping_mid_sound_fades_out_instead_of_cutting() {
        let seg = AudioSeg {
            at: 0,
            len: 48_000,
            sound: dc(1.0, 48_000),
            src: 0.0,
            fade_in: 0,
            fade_out: 0,
            gain: 1.0,
            warp: None,
        };
        let mut p = AudioPlayer::new(vec![seg]);
        assert_eq!(render(&mut p, 0, 640)[639], 1.0);
        let mut out = Vec::new();
        let mut b = Buf { l: vec![0.0; 64], r: vec![0.0; 64] };
        for _ in 0..8 {
            b.l.fill(0.0);
            p.process(&mut b, 0, 64, None, 48_000.0);
            out.extend_from_slice(&b.l);
        }
        // 5 ms at 48 kHz: 240 samples down to silence, no step bigger than a ramp's
        assert!(out[0] > 0.99);
        assert!(out.windows(2).all(|w| (w[0] - w[1]).abs() < 0.01));
        assert!(out[240..].iter().all(|v| *v == 0.0));
    }

    fn sine(freq: f64, frames: usize) -> Arc<Sample> {
        let l: Vec<f32> =
            (0..frames).map(|i| (i as f64 * freq * core::f64::consts::TAU / 48_000.0).sin() as f32).collect();
        Arc::new(Sample { rate: 48_000.0, r: l.clone(), l })
    }

    fn crossings(v: &[f32]) -> usize {
        v.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
    }

    fn warped(sound: Arc<Sample>, len: i64, speed: f64, stretch: bool) -> AudioPlayer {
        let map =
            WarpMap { points: vec![(0, 0.0), (len, len as f64 * speed)], stretch, pitch: 1.0, onsets: Vec::new() };
        AudioPlayer::new(vec![AudioSeg {
            at: 0,
            len,
            sound,
            src: 0.0,
            fade_in: 0,
            fade_out: 0,
            gain: 1.0,
            warp: Some(Arc::new(map)),
        }])
    }

    #[test]
    fn repitch_reads_faster_and_raises_the_pitch() {
        let mut p = warped(sine(200.0, 96_000), 24_000, 2.0, false);
        // half a second at double speed: a second of 200 Hz, heard as 400 Hz
        let v = render(&mut p, 0, 24_000);
        assert!((198..=201).contains(&crossings(&v)), "{}", crossings(&v));
    }

    #[test]
    fn stretch_keeps_the_pitch_and_follows_the_map() {
        // half speed: 0.5 s of sound fills a second, still at 200 Hz
        let mut p = warped(sine(200.0, 48_000), 48_000, 0.5, true);
        let v = render(&mut p, 0, 48_000);
        let n = crossings(&v[2048..46_000]);
        assert!((170..=195).contains(&n), "{n}");
        // and it is no quieter for being stretched (the windows sum to one)
        let peak = v[24_000..26_000].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.7, "{peak}");
    }

    #[test]
    fn stretch_at_the_sounds_own_speed_is_the_plain_sound() {
        let snd = sine(300.0, 20_000);
        let mut a = warped(snd.clone(), 16_000, 1.0, true);
        let plain =
            AudioSeg { at: 0, len: 16_000, sound: snd, src: 0.0, fade_in: 0, fade_out: 0, gain: 1.0, warp: None };
        let mut b = AudioPlayer::new(vec![plain]);
        let (x, y) = (render(&mut a, 0, 16_000), render(&mut b, 0, 16_000));
        for (i, (x, y)) in x.iter().zip(&y).enumerate().skip(GRAIN as usize) {
            assert!((x - y).abs() < 1e-4, "{i}: {x} {y}");
        }
    }

    #[test]
    fn hits_at_the_sounds_own_speed_are_not_doubled() {
        let snd = sine(300.0, 20_000);
        let map = WarpMap {
            points: vec![(0, 0.0), (16_000, 16_000.0)],
            stretch: true,
            pitch: 1.0,
            onsets: vec![0, 5_000, 9_100],
        };
        let seg = |warp| AudioSeg {
            at: 0,
            len: 16_000,
            sound: snd.clone(),
            src: 0.0,
            fade_in: 0,
            fade_out: 0,
            gain: 1.0,
            warp,
        };
        let (mut a, mut b) = (AudioPlayer::new(vec![seg(Some(Arc::new(map)))]), AudioPlayer::new(vec![seg(None)]));
        let (x, y) = (render(&mut a, 0, 16_000), render(&mut b, 0, 16_000));
        for (i, (x, y)) in x.iter().zip(&y).enumerate() {
            assert!((x - y).abs() < 1e-3, "{i}: {x} {y}");
        }
    }
}
