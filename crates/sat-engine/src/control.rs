//! The sound colours and the control modules that work on whatever signal they are given: math,
//! a switch, pulse tools, a step counter, a latch, a chance gate and an
//! envelope follower. One sample at a time, for both voice runners and for
//! the modulators that sit among the effects.

use sat_dsp::color;
use sat_dsp::db_gain;
use sat_dsp::sync::SongAt;

use crate::instrument::{MAX_PARAMS, ModState, VKind, high, smooth_coef};

/// Numbers a delaying pulse module keeps: how many edges are on their way,
/// then how many samples each comes after the one before (below 0: a fall).
pub(crate) const PULSE_AUX: usize = 1 + EDGES;
const EDGES: usize = 30;

/// Is `kind` run by [`step`]?
pub(crate) fn is_control(kind: VKind) -> bool {
    use VKind::*;
    matches!(
        kind,
        Math | Ladder
            | Vowel
            | Shaper
            | Bands
            | Curve
            | Steps
            | Phase
            | Switch
            | Pulse
            | Count
            | Latch
            | Chance
            | Follower
    )
}

fn bit(x: bool) -> f32 {
    if x { 1.0 } else { 0.0 }
}

/// What a math module makes of `a` and `b`; never a number that is none.
pub(crate) fn math(mode: f32, a: f32, b: f32) -> f32 {
    let y = match mode.round() as i32 {
        0 => a + b,
        1 => a - b,
        2 => a * b,
        3 if b.abs() > 1e-6 => a / b,
        3 => 0.0,
        4 => a.min(b),
        5 => a.max(b),
        6 => (a + b) * 0.5,
        7 => (a - b).abs(),
        8 if b.abs() > 1e-6 => a.rem_euclid(b.abs()),
        8 => 0.0,
        9 => a.abs().powf(b).copysign(a),
        10 if b.abs() > 1e-6 => (a / b).round() * b,
        10 => a,
        11 => a.abs(),
        12 => -a,
        13 => 1.0 - a,
        _ => (core::f32::consts::TAU * a).sin(),
    };
    if y.is_finite() { y.clamp(-1e6, 1e6) } else { 0.0 }
}

/// What a phase module makes of the phase `x`; `a` is how much, 0–1.
fn phase(mode: f32, x: f32, a: f32, st: &mut ModState) -> f32 {
    let x = x.rem_euclid(1.0);
    // `a` as a whole number, 1–16
    let n = 1.0 + (a * 15.0).round();
    let y = match mode.round() as i32 {
        0 => x + a,
        1 => x * n,
        // slower: which of its rounds this is, counted
        2 => {
            st.n = (st.n + (x < st.a - 0.5) as u32) % n as u32;
            st.a = x;
            return (st.n as f32 + x) / n;
        }
        3 => return 1.0 - x,
        // the middle of the round comes sooner or later
        4 => {
            let m = a.clamp(0.01, 0.99);
            return if x < m { 0.5 * x / m } else { 0.5 + 0.5 * (x - m) / (1.0 - m) };
        }
        // there and back
        5 => return 1.0 - (2.0 * x - 1.0).abs(),
        // in steps
        _ => return (x * n).floor() / n,
    };
    y.rem_euclid(1.0)
}

/// The next sample of a control module: `ins(j, d)` reads input `j` (`d`
/// with nothing cabled), `cabled` says which are, `aux` is the module's own
/// memory, `k` the sample in `now` and `pitch` the voice's note.
#[allow(clippy::too_many_arguments)]
pub(crate) fn step(
    kind: VKind,
    st: &mut ModState,
    aux: &mut [f32],
    p: &[f32; MAX_PARAMS],
    ins: impl Fn(usize, f32) -> f32,
    cabled: impl Fn(usize) -> bool,
    now: &SongAt,
    k: usize,
    pitch: f32,
    sr: f32,
) -> [f32; 4] {
    match kind {
        VKind::Math => [math(p[0], ins(0, 0.0), ins(1, p[1])), 0.0, 0.0, 0.0],
        VKind::Ladder => {
            let oct = ins(1, 0.0) * p[3] * 5.0 + (pitch - 60.0) / 12.0 * p[4];
            let mode = p[0].round() as usize;
            [color::ladder(aux, ins(0, 0.0), p[1] * oct.exp2(), p[2], p[5], mode, sr), 0.0, 0.0, 0.0]
        }
        VKind::Vowel => {
            let at = p[0] + ins(1, 0.0) * p[1];
            [color::vowel(aux, ins(0, 0.0), at, p[2], p[3], sr), 0.0, 0.0, 0.0]
        }
        VKind::Shaper => {
            let x = ins(0, 0.0);
            let y = color::shape(p[0].round() as usize, x + p[2], p[1] + ins(1, 0.0));
            [x + (y - x) * p[3], 0.0, 0.0, 0.0]
        }
        VKind::Bands => {
            let [l, m, h] = color::bands(aux, ins(0, 0.0), p[0], p[1], sr);
            [l, m, h, 0.0]
        }
        VKind::Curve => {
            let gate = high(ins(1, 0.0));
            let at = if cabled(0) {
                let x = ins(0, 0.0);
                // a phase at its very end is the end, not the start
                if x == 1.0 { 1.0 } else { x.rem_euclid(1.0) }
            } else if cabled(1) {
                // once through for each gate, then it stays at the end
                if gate && !st.hi {
                    (st.a, st.n) = (0.0, 1);
                }
                let at = st.a;
                if st.n > 0 {
                    st.a = (st.a + now.rate(p[9])).min(1.0);
                }
                at
            } else {
                now.cycle(p[9], k).1
            };
            st.hi = gate;
            let points: [f32; color::POINTS] = std::array::from_fn(|j| p[j]);
            let y = color::curve(&points, at, p[8] >= 0.5);
            [y, 2.0 * y - 1.0, 0.0, 0.0]
        }
        VKind::Steps => {
            // params: four steps, how many play, the other four, the length
            let count = p[4].round().clamp(1.0, 8.0) as u32;
            let clk = high(ins(0, 0.0));
            let reset = high(ins(1, 0.0));
            if reset && !st.hi2 {
                st.n = 0;
            }
            // `n` pulses so far: the first plays the first step
            st.n = st.n.wrapping_add((clk && !st.hi) as u32);
            (st.hi, st.hi2) = (clk, reset);
            let (i, up) = if cabled(2) {
                let at = ins(2, 0.0).rem_euclid(1.0) * count as f32;
                ((at as u32).min(count - 1), at.fract() < 0.5)
            } else if cabled(0) {
                (st.n.saturating_sub(1) % count, clk)
            } else {
                let (step, at) = now.cycle(p[9], k);
                (step.rem_euclid(count as i64) as u32, at < 0.5)
            };
            let started = !cabled(0) || cabled(2) || st.n > 0;
            [p[(i + (i >= 4) as u32) as usize], bit(up && started), bit(up && started && i == count - 1), 0.0]
        }
        VKind::Phase => [phase(p[0], ins(0, 0.0), (p[1] + ins(1, 0.0)).clamp(0.0, 1.0), st), 0.0, 0.0, 0.0],
        VKind::Switch => {
            let to = bit(if cabled(2) { high(ins(2, 0.0)) } else { p[0] >= 0.5 });
            if st.n == 0 {
                (st.a, st.n) = (to, 1);
            }
            let by = 1.0 / (p[1] * sr).max(1.0);
            st.a += (to - st.a).clamp(-by, by);
            let (a, b) = (ins(0, 0.0), ins(1, 0.0));
            [a + (b - a) * st.a, 0.0, 0.0, 0.0]
        }
        VKind::Pulse => [pulse(st, aux, p, ins(0, 0.0), cabled(1).then(|| ins(1, 0.0)), now, k, sr), 0.0, 0.0, 0.0],
        VKind::Count => {
            let steps = p[0].round().max(1.0) as u32;
            let reset = high(ins(1, 0.0));
            if reset && !st.hi2 {
                st.n = 0;
                st.b = 0.0;
            }
            st.hi2 = reset;
            let clk = high(ins(0, 0.0));
            if clk && !st.hi {
                // `n` pulses so far: the first plays the first step
                let i = st.n;
                st.n = st.n.wrapping_add(1);
                let at = match p[1].round() as i32 {
                    0 => i % steps,
                    1 => steps - 1 - i % steps,
                    2 => {
                        let j = i % (2 * steps - 2).max(1);
                        if j < steps { j } else { 2 * steps - 2 - j }
                    }
                    _ => (((st.noise.sample() + 1.0) * 0.5 * steps as f32) as u32).min(steps - 1),
                };
                st.a = at as f32;
                st.b = bit(i % steps == steps - 1);
            }
            st.hi = clk;
            [st.a / (steps - 1).max(1) as f32, st.a, if clk { st.b } else { 0.0 }, 0.0]
        }
        VKind::Latch => {
            let (set, reset) = (high(ins(0, 0.0)), high(ins(1, 0.0)));
            if set && !st.hi {
                st.a = if p[0] >= 0.5 { 1.0 - st.a } else { 1.0 };
            }
            if reset && !st.hi2 {
                st.a = 0.0;
            }
            (st.hi, st.hi2) = (set, reset);
            [st.a, 1.0 - st.a, 0.0, 0.0]
        }
        VKind::Chance => {
            let gate = high(ins(0, 0.0));
            if gate && !st.hi {
                st.a = bit((st.noise.sample() + 1.0) * 0.5 < p[0]);
            }
            st.hi = gate;
            let x = ins(0, 0.0);
            if gate { [x * st.a, x * (1.0 - st.a), 0.0, 0.0] } else { [0.0; 4] }
        }
        VKind::Follower => {
            let x = (ins(0, 0.0) * db_gain(p[2])).abs().min(1.0);
            let c = smooth_coef(if x > st.a { p[0] } else { p[1] }, sr);
            st.a = x + (st.a - x) * c;
            [st.a, 0.0, 0.0, 0.0]
        }
        _ => [0.0; 4],
    }
}

/// A pulse module: what it makes of the gate `x`, with `clock` if one is
/// cabled. Params: mode, time (s), repeats, sync, length.
#[allow(clippy::too_many_arguments)]
fn pulse(
    st: &mut ModState,
    aux: &mut [f32],
    p: &[f32; MAX_PARAMS],
    x: f32,
    clock: Option<f32>,
    now: &SongAt,
    k: usize,
    sr: f32,
) -> f32 {
    let on_song = p[3] >= 0.5;
    let time = if on_song { 1.0 / now.rate(p[4]).max(1e-9) } else { p[1] * sr }.max(1.0);
    let gate = high(x);
    let (rise, fall) = (gate && !st.hi, !gate && st.hi);
    st.hi = gate;
    match p[0].round() as i32 {
        // a gate of one length, however long the one in
        0 => {
            if rise {
                st.a = time;
            }
            let out = bit(st.a > 0.0);
            st.a = (st.a - 1.0).max(0.0);
            out
        }
        // the same gate, later
        1 => {
            let [count, edges @ ..] = aux else { return 0.0 };
            let mut n = *count as usize;
            if n > 0 && edges[0].abs() > 1.0 {
                edges[0] -= edges[0].signum();
            } else if n > 0 {
                st.a = bit(edges[0] > 0.0);
                edges.copy_within(1..n, 0);
                n -= 1;
            }
            if rise || fall {
                if n < edges.len() {
                    // the ones before it are on their way already
                    let ahead: f32 = edges[..n].iter().map(|e| e.abs()).sum();
                    let wait = (time - ahead).max(1.0);
                    edges[n] = if rise { wait } else { -wait };
                    n += 1;
                } else if fall {
                    // too many: the last one on its way ends here
                    edges[n - 1] = -edges[n - 1].abs();
                }
            }
            *count = n as f32;
            st.a
        }
        // a run of pulses
        2 => {
            if rise {
                st.n = p[2].round().max(1.0) as u32;
                st.a = 0.0;
            }
            let out = bit(st.n > 0 && st.a < 0.5);
            if st.n > 0 {
                st.a += 1.0 / time;
                if st.a >= 1.0 {
                    st.a -= 1.0;
                    st.n -= 1;
                }
            }
            out
        }
        // held until the next pulse of the clock, for one of its steps
        _ => {
            let tick = match clock {
                Some(c) => {
                    let c = high(c);
                    let up = c && !st.hi2;
                    st.hi2 = c;
                    up
                }
                None if on_song => {
                    let (step, at) = now.cycle(p[4], k);
                    // (a voice starting mid-step waits for the next)
                    let was = st.n;
                    st.n = (step as u32).wrapping_shl(1) | 1;
                    if was == 0 { at < now.rate(p[4]) } else { was != st.n }
                }
                None => {
                    st.osc.phase += 1.0 / time;
                    let up = st.n == 0 || st.osc.phase >= 1.0;
                    st.osc.phase -= st.osc.phase.floor();
                    st.n = 1;
                    up
                }
            };
            // a gate that came and went since the last tick counts
            st.b = if gate { 1.0 } else { st.b };
            if tick {
                (st.a, st.b) = (st.b, 0.0);
            }
            st.a
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Transport;

    /// Runs a module on gates for its inputs (a signal per input, `None` is
    /// uncabled) at 1000 samples a second, 120 bpm.
    fn run(kind: VKind, params: &[f32], ins: [Option<&[f32]>; 3], frames: usize) -> Vec<[f32; 4]> {
        let mut p = [0.0; MAX_PARAMS];
        p[..params.len()].copy_from_slice(params);
        let (mut st, mut aux) = (ModState::default(), vec![0.0; PULSE_AUX]);
        let song = Transport { playing: 1, bpm: 120.0, ..Transport::default() };
        let now = Transport::default().follow(&song, 0, 1000.0);
        let read = |k: usize| move |j: usize, d: f32| ins[j].map_or(d, |v| v.get(k).copied().unwrap_or(0.0));
        (0..frames)
            .map(|k| step(kind, &mut st, &mut aux, &p, read(k), |j| ins[j].is_some(), &now, k, 60.0, 1000.0))
            .collect()
    }

    /// A signal that is up in the given ranges.
    fn gates(on: &[(usize, usize)]) -> Vec<f32> {
        (0..4000).map(|k| bit(on.iter().any(|(a, b)| (*a..*b).contains(&k)))).collect()
    }

    /// Where output `j` is up, as ranges.
    fn ups(out: &[[f32; 4]], j: usize) -> Vec<(usize, usize)> {
        let mut v = Vec::new();
        for (k, o) in out.iter().enumerate() {
            let was = k > 0 && out[k - 1][j] > 0.0;
            match (was, o[j] > 0.0) {
                (false, true) => v.push((k, out.len())),
                (true, false) => v.last_mut().unwrap().1 = k,
                _ => {}
            }
        }
        v
    }

    #[test]
    fn math_does_the_sums_and_never_breaks() {
        let at = |mode: usize| math(mode as f32, -7.0, 2.0);
        let want = [-5.0, -9.0, -14.0, -3.5, -7.0, 2.0, -2.5, 9.0, 1.0, -49.0, -8.0, 7.0, 7.0, 8.0];
        for (mode, w) in want.iter().enumerate() {
            assert_eq!(at(mode), *w, "{mode}");
        }
        assert!((math(14.0, 0.25, 0.0) - 1.0).abs() < 1e-6);
        for mode in 0..15 {
            for a in [0.0, -1.0, 1e30, f32::INFINITY, f32::NAN] {
                for b in [0.0, -3.0, 1e30] {
                    assert!(math(mode as f32, a, b).is_finite(), "{mode} {a} {b}");
                }
            }
        }
    }

    #[test]
    fn a_switch_fades_from_one_to_the_other() {
        let (a, b, pick) = (vec![1.0; 200], vec![3.0; 200], gates(&[(50, 150)]));
        let out = run(VKind::Switch, &[0.0, 0.02], [Some(&a), Some(&b), Some(&pick)], 200);
        assert_eq!((out[49][0], out[149][0], out[199][0]), (1.0, 3.0, 1.0));
        assert!((out[59][0] - 2.0).abs() < 0.11, "half way: {}", out[59][0]);
        // with nothing cabled the knob picks, at once
        assert_eq!(run(VKind::Switch, &[1.0, 1.0], [Some(&a), Some(&b), None], 1)[0][0], 3.0);
    }

    #[test]
    fn pulses_get_a_length_a_delay_and_repeats() {
        let near = |got: Vec<(usize, usize)>, want: &[(usize, usize)]| {
            assert_eq!(got.len(), want.len(), "{got:?}");
            for (g, w) in got.iter().zip(want) {
                assert!(g.0.abs_diff(w.0) <= 1 && g.1.abs_diff(w.1) <= 1, "{got:?}");
            }
        };
        let x = gates(&[(100, 105), (500, 900)]);
        let one = |p: &[f32], x: &[f32]| ups(&run(VKind::Pulse, p, [Some(x), None, None], 2000), 0);
        near(one(&[0.0, 0.05], &x), &[(100, 150), (500, 550)]);
        // delayed, also by longer than the gates are apart
        near(one(&[1.0, 0.05], &x), &[(150, 155), (550, 950)]);
        near(one(&[1.0, 0.6], &x), &[(700, 705), (1100, 1500)]);
        near(one(&[2.0, 0.1, 3.0], &gates(&[(100, 105)])), &[(100, 150), (200, 250), (300, 350)]);
        // on the song: an eighth is 250 samples
        near(one(&[1.0, 0.05, 1.0, 1.0, sat_dsp::sync::length("1/8")], &x), &[(350, 355), (750, 1150)]);
        // far more edges than fit never leave it stuck on
        let many: Vec<(usize, usize)> = (0..100).map(|k| (k * 4, k * 4 + 2)).collect();
        assert_eq!(run(VKind::Pulse, &[1.0, 0.5], [Some(&gates(&many)), None, None], 2000)[1999][0], 0.0);
    }

    #[test]
    fn a_gate_waits_for_the_clock() {
        let x = gates(&[(110, 120), (500, 900)]);
        let clk = gates(&[(0, 10), (200, 210), (400, 410), (600, 610), (800, 810), (1000, 1010), (1200, 1210)]);
        let out = run(VKind::Pulse, &[3.0], [Some(&x), Some(&clk), None], 1500);
        assert_eq!(ups(&out, 0), [(200, 400), (600, 1200)]);
        // with none cabled, the song's
        let p = [3.0, 0.1, 1.0, 1.0, sat_dsp::sync::length("1/8")];
        let out = ups(&run(VKind::Pulse, &p, [Some(&gates(&[(110, 120)])), None, None], 1500), 0);
        assert!(out.len() == 1 && out[0].0.abs_diff(250) <= 1 && out[0].1.abs_diff(500) <= 1, "{out:?}");
    }

    #[test]
    fn a_counter_steps_each_way_and_starts_over() {
        let ticks: Vec<(usize, usize)> = (0..9).map(|k| (k * 10, k * 10 + 5)).collect();
        let clk = gates(&ticks);
        let steps = |order: f32, reset: Option<&[f32]>| -> Vec<f32> {
            let out = run(VKind::Count, &[4.0, order], [Some(&clk), reset, None], 90);
            out.iter().skip(2).step_by(10).map(|o| o[1]).collect()
        };
        assert_eq!(steps(0.0, None), [0., 1., 2., 3., 0., 1., 2., 3., 0.]);
        assert_eq!(steps(1.0, None), [3., 2., 1., 0., 3., 2., 1., 0., 3.]);
        assert_eq!(steps(2.0, None), [0., 1., 2., 3., 2., 1., 0., 1., 2.]);
        assert!(steps(3.0, None).iter().all(|s| (0.0..4.0).contains(s)));
        assert_eq!(steps(0.0, Some(&gates(&[(18, 22)]))), [0., 1., 0., 1., 2., 3., 0., 1., 2.]);
        let out = run(VKind::Count, &[4.0], [Some(&clk), None, None], 90);
        assert_eq!(ups(&out, 2), [(30, 35), (70, 75)]);
        assert_eq!(out[32][0], 1.0);
    }

    #[test]
    fn steps_follow_a_clock_a_phase_or_the_song() {
        let p = [0.1, 0.2, 0.3, 0.4, 3.0, 0.5, 0.6, 0.7, 0.8, sat_dsp::sync::length("1/8")];
        let clk = gates(&(0..5).map(|k| (100 + k * 100, 120 + k * 100)).collect::<Vec<_>>());
        let at = |o: &[[f32; 4]], ks: &[usize]| ks.iter().map(|k| o[*k][0]).collect::<Vec<_>>();
        let out = run(VKind::Steps, &p, [Some(&clk), None, None], 600);
        assert_eq!(at(&out, &[50, 150, 250, 350, 450]), [0.1, 0.1, 0.2, 0.3, 0.1]);
        assert_eq!(ups(&out, 1).len(), 5);
        assert_eq!(ups(&out, 2), [(300, 320)]);
        let out = run(VKind::Steps, &p, [Some(&clk), Some(&gates(&[(200, 201)])), None], 600);
        assert_eq!(at(&out, &[150, 250, 350]), [0.1, 0.1, 0.2]);
        let ramp: Vec<f32> = (0..600).map(|k| k as f32 / 300.0).collect();
        let out = run(VKind::Steps, &p, [None, None, Some(&ramp)], 600);
        assert_eq!(at(&out, &[50, 150, 250, 350, 550]), [0.1, 0.2, 0.3, 0.1, 0.3]);
        let all: [f32; 10] = std::array::from_fn(|j| if j == 4 { 8.0 } else { p[j] });
        let out = run(VKind::Steps, &all, [None, None, Some(&ramp)], 300);
        assert_eq!(at(&out, &[100, 160, 290]), [0.3, 0.5, 0.8]);
        // an eighth is 250 samples
        let out = run(VKind::Steps, &p, [None, None, None], 1000);
        assert_eq!(at(&out, &[50, 300, 550, 800]), [0.1, 0.2, 0.3, 0.1]);
    }

    #[test]
    fn a_curve_follows_a_phase_a_gate_or_the_song() {
        let mut p: [f32; 10] = std::array::from_fn(|j| j as f32 / 7.0);
        (p[8], p[9]) = (0.0, sat_dsp::sync::length("1/8"));
        let near = |x: f32, y: f32| assert!((x - y).abs() < 0.01, "{x} {y}");
        let ramp: Vec<f32> = (0..=100).map(|k| k as f32 / 100.0).collect();
        let out = run(VKind::Curve, &p, [Some(&ramp), None, None], 101);
        near(out[25][0], 0.25);
        near(out[25][1], -0.5);
        near(out[100][0], 1.0);
        // an eighth is 250 samples: once through for each gate
        let out = run(VKind::Curve, &p, [None, Some(&gates(&[(100, 110), (600, 610)])), None], 800);
        for (k, y) in [(50, 0.0), (225, 0.5), (400, 1.0), (599, 1.0), (725, 0.5)] {
            near(out[k][0], y);
        }
        near(run(VKind::Curve, &p, [None, None, None], 400)[375][0], 0.5);
    }

    #[test]
    fn a_phase_is_shifted_scaled_bent_and_stepped() {
        let ramp: Vec<f32> = (0..400).map(|k| (k as f32 / 100.0) % 1.0).collect();
        let at = |mode: f32, a: f32, k: usize| run(VKind::Phase, &[mode, a], [Some(&ramp), None, None], 400)[k][0];
        let near = |x: f32, y: f32| assert!((x - y).abs() < 1e-3, "{x} {y}");
        near(at(0.0, 0.25, 10), 0.35);
        near(at(1.0, 1.0 / 15.0, 60), 0.2);
        near(at(2.0, 1.0 / 15.0, 150), 0.75);
        near(at(2.0, 1.0 / 15.0, 250), 0.25);
        near(at(3.0, 0.0, 30), 0.7);
        near(at(4.0, 0.2, 20), 0.5);
        near(at(5.0, 0.0, 75), 0.5);
        near(at(6.0, 3.0 / 15.0, 60), 0.5);
        for mode in 0..7 {
            for a in [0.0, 0.5, 1.0] {
                let out = run(VKind::Phase, &[mode as f32, a], [Some(&ramp), None, None], 400);
                assert!(out.iter().all(|o| (0.0..=1.0).contains(&o[0])), "{mode} {a}");
            }
        }
    }

    #[test]
    fn a_latch_remembers_and_a_chance_gate_picks_one_way() {
        let (set, reset) = (gates(&[(10, 12), (30, 32), (50, 52)]), gates(&[(40, 42)]));
        let out = run(VKind::Latch, &[0.0], [Some(&set), Some(&reset), None], 80);
        assert_eq!(ups(&out, 0), [(10, 40), (50, 80)]);
        let out = run(VKind::Latch, &[1.0], [Some(&set), None, None], 80);
        assert_eq!(ups(&out, 0), [(10, 30), (50, 80)]);
        let ticks: Vec<(usize, usize)> = (0..400).map(|k| (k * 10, k * 10 + 5)).collect();
        let x = gates(&ticks);
        let out = run(VKind::Chance, &[0.25], [Some(&x), None, None], 4000);
        let (yes, no) = (ups(&out, 0).len(), ups(&out, 1).len());
        assert_eq!(yes + no, 400);
        assert!((60..140).contains(&yes), "{yes}");
        assert_eq!(ups(&run(VKind::Chance, &[1.0], [Some(&x), None, None], 4000), 0).len(), 400);
        assert!(ups(&run(VKind::Chance, &[0.0], [Some(&x), None, None], 4000), 0).is_empty());
    }

    #[test]
    fn a_follower_rises_and_falls_with_the_level() {
        let x: Vec<f32> = (0..2000).map(|k| if k < 1000 { (k as f32 * 0.9).sin() } else { 0.0 }).collect();
        let out = run(VKind::Follower, &[0.001, 0.1, 0.0], [Some(&x), None, None], 2000);
        assert!(out[900][0] > 0.7 && out[1010][0] > 0.4 && out[1900][0] < 0.01);
    }
}
