//! Granular playing: a sound as a cloud of short, overlapping pieces
//! (grains), so that where it is read, how fast and at what pitch are three
//! separate things.

use crate::{Noise, flush, pan_gains};

/// Most grains one cloud has sounding at once.
pub const GRAINS: usize = 32;
/// Numbers a grain keeps: its phase (0: not sounding), where it reads (in
/// steps of [`STEP`] frames, the frames past that, and the fraction), how
/// far it moves a sample, and its left and right level.
const EACH: usize = 7;
/// Frames a grain's place is counted in, so that an f32 is exact however
/// long the sound.
const STEP: f32 = 4096.0;
/// Numbers a cloud keeps: its grains, then its place in the sound (whole
/// seconds and the rest), samples until the next grain, and whether it runs.
pub const AUX: usize = GRAINS * EACH + 4;

/// How a cloud plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cloud {
    /// Where it reads, 0–1 of the sound.
    pub pos: f32,
    /// How fast it moves on from there: 1 is the sound's own speed, 0 stands
    /// still, below 0 goes back.
    pub speed: f32,
    /// How long a grain is, in seconds.
    pub size: f32,
    /// How many grains sound at once.
    pub density: f32,
    /// How far around its place a grain may start, in seconds.
    pub spray: f32,
    /// How far off its pitch a grain may be, in cents.
    pub scatter: f32,
    /// How far from the middle a grain may be, 0–1.
    pub spread: f32,
}

/// The next sample (left, right) of the cloud in `aux` over the sound `l`,
/// `r` at `rate`, played `ratio` times its own pitch. `fresh` starts it over.
#[allow(clippy::too_many_arguments)]
pub fn next(
    aux: &mut [f32],
    c: &Cloud,
    (l, r): (&[f32], &[f32]),
    rate: f32,
    ratio: f32,
    fresh: bool,
    sr: f32,
    noise: &mut Noise,
) -> (f32, f32) {
    let n = l.len().min(r.len());
    if n < 4 {
        return (0.0, 0.0);
    }
    let (grains, at) = aux.split_at_mut(GRAINS * EACH);
    if fresh || at[3] == 0.0 {
        // (the grains of a voice taken over fade out on their own)
        at.copy_from_slice(&[0.0, 0.0, 0.0, 1.0]);
    }
    let density = c.density.clamp(0.1, GRAINS as f32 * 0.75);
    let size = (c.size.max(0.002) * sr).max(8.0);
    at[2] -= 1.0;
    if at[2] <= 0.0 {
        // spread out, they start at uneven times too
        let uneven = 1.0 + 0.5 * (c.spray * sr / size).min(1.0) * noise.sample();
        at[2] += (size / density * uneven).max(1.0);
        if let Some(g) = grains.chunks_exact_mut(EACH).find(|g| g[0] == 0.0) {
            let step = ratio * (c.scatter * noise.sample() / 1200.0).exp2() * rate / sr;
            let len = n as f64;
            let from = c.pos.clamp(0.0, 1.0) as f64 * len + (at[0] as f64 + at[1] as f64) * rate as f64;
            // one that would run past either end starts inside it
            let last = (len - 4.0 - (size * step) as f64).max(0.0);
            let from = (from.rem_euclid(len) + (c.spray * noise.sample() * rate) as f64).abs().min(last);
            let far = (from / STEP as f64).floor();
            let rest = from - far * STEP as f64;
            let (gl, gr) = pan_gains((c.spread * noise.sample()).clamp(-1.0, 1.0));
            // as loud whatever the number of them
            let level = 1.0 / density.max(1.0).sqrt();
            g.copy_from_slice(&[
                f32::MIN_POSITIVE,
                far as f32,
                rest.floor() as f32,
                rest.fract() as f32,
                step,
                gl * level,
                gr * level,
            ]);
        }
    }
    // on through the sound, round and round
    at[1] += c.speed / sr;
    if !(0.0..1.0).contains(&at[1]) {
        let whole = at[1].floor();
        at[1] -= whole;
        let secs = n as f32 / rate;
        at[0] = if secs > 1.0 { at[0] + whole } else { 0.0 };
        if at[0].abs() > secs * 4.0 {
            at[0] -= (secs * 4.0).copysign(at[0]);
        }
    }
    let (mut a, mut b) = (0.0, 0.0);
    let grow = 1.0 / size;
    for g in grains.chunks_exact_mut(EACH).filter(|g| g[0] > 0.0) {
        let i = (g[1] as usize) * STEP as usize + g[2] as usize;
        let t = g[3];
        // four point hermite, the same for both sides
        let (t2, t3) = (t * t, t * t * t);
        let k =
            [-0.5 * t3 + t2 - 0.5 * t, 1.5 * t3 - 2.5 * t2 + 1.0, -1.5 * t3 + 2.0 * t2 + 0.5 * t, 0.5 * t3 - 0.5 * t2];
        let read = |x: &[f32]| x.get(i..i + 4).map_or(0.0, |y| y[0] * k[0] + y[1] * k[1] + y[2] * k[2] + y[3] * k[3]);
        let bell = 4.0 * g[0] * (1.0 - g[0]);
        let w = bell * bell;
        a += read(l) * w * g[5];
        b += read(r) * w * g[6];
        g[3] += g[4];
        let whole = g[3].floor();
        g[3] -= whole;
        g[2] += whole;
        g[0] += grow;
        if g[0] >= 1.0 {
            g[0] = 0.0;
        }
    }
    (flush(a), flush(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::f32::consts::TAU;

    const SR: f32 = 48_000.0;
    const CLOUD: Cloud =
        Cloud { pos: 0.0, speed: 1.0, size: 0.08, density: 4.0, spray: 0.0, scatter: 0.0, spread: 0.0 };

    fn play(c: &Cloud, x: &[f32], ratio: f32, n: usize) -> Vec<(f32, f32)> {
        let (mut aux, mut noise) = (vec![0.0; AUX], Noise::new(3));
        (0..n).map(|i| next(&mut aux, c, (x, x), SR, ratio, i == 0, SR, &mut noise)).collect()
    }

    fn rises(y: &[(f32, f32)]) -> usize {
        y.windows(2).filter(|w| w[0].0 < 0.0 && w[1].0 >= 0.0).count()
    }

    /// Two seconds: 200 Hz, then 1000 Hz.
    fn two_tones() -> Vec<f32> {
        (0..96_000).map(|i| (TAU * if i < 48_000 { 200.0 } else { 1000.0 } * i as f32 / SR).sin()).collect()
    }

    #[test]
    fn place_speed_and_pitch_are_three_things() {
        let x = two_tones();
        // (the last quarter of a second)
        let hz = |c: Cloud, ratio| 4 * rises(&play(&c, &x, ratio, 48_000)[36_000..]);
        // standing still in the first tone, and in the second
        let still = Cloud { speed: 0.0, ..CLOUD };
        let near = |got: usize, want: usize| assert!(got.abs_diff(want) * 20 <= want, "{got} not {want}");
        near(hz(still, 1.0), 200);
        near(hz(Cloud { pos: 0.6, ..still }, 1.0), 1000);
        // an octave up, no faster
        near(hz(still, 2.0), 400);
        // twice as fast it has come to the second tone
        near(hz(Cloud { speed: 1.98, ..CLOUD }, 1.0), 1000);
    }

    #[test]
    fn a_cloud_keeps_its_level_and_spreads() {
        let mut z = Noise::new(9);
        let x: Vec<f32> = (0..96_000).map(|_| z.sample() * 0.5).collect();
        let rms = |y: &[(f32, f32)]| (y.iter().map(|(l, _)| l * l).sum::<f32>() / y.len() as f32).sqrt();
        let c = Cloud { spray: 0.3, spread: 1.0, scatter: 20.0, speed: 0.1, ..CLOUD };
        let thin = play(&Cloud { density: 2.0, ..c }, &x, 1.0, 48_000);
        let thick = play(&Cloud { density: 20.0, ..c }, &x, 1.0, 48_000);
        let ratio = rms(&thick[9600..]) / rms(&thin[9600..]);
        assert!((0.7..1.4).contains(&ratio), "{ratio}");
        assert!(thick.iter().any(|(l, r)| (l - r).abs() > 0.05));
        assert!(thick.iter().all(|(l, r)| l.is_finite() && l.abs() < 4.0 && r.abs() < 4.0));
        // the shortest sounds and the oddest settings do no harm
        for n in [0, 3, 4, 50] {
            for speed in [-2.0, 0.0, 2.0] {
                let c = Cloud { speed, size: 1.0, density: 32.0, spray: 1.0, scatter: 1200.0, ..c };
                assert!(play(&c, &x[..n], 8.0, 9600).iter().all(|(l, r)| l.is_finite() && r.is_finite()));
            }
        }
    }
}
