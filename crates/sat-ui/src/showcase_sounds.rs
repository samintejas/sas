//! Sounds the app comes with, synthesised so they need no files: an
//! acoustic-style drum kit cut into slices (one per note from 36), the demo
//! song's electronic drums (a sound each), and ear
//! candy for transitions (a riser, a downlifter, an impact, a reversed
//! cymbal and a vinyl bed). Each is made once per process and cloned.

use std::sync::OnceLock;

use sat_disk::Sample;
use sat_dsp::fx::{Biquad, Reverb};
use sat_dsp::{Mode, Noise, Osc, Shape, Svf};

/// Rate of the generated sounds.
const RATE: f32 = 44_100.0;
/// Rate of the long transition sounds (less to compute, nothing lost).
const FX_RATE: f32 = 32_000.0;

/// The kit's pads, in slice order: note 36 + index plays pad `index`, laid
/// out on the General MIDI drum notes so the drum sequencer's rows fit.
pub const KIT: [&str; 16] = [
    "kick",
    "rim",
    "snare",
    "clap",
    "ghost",
    "floor tom",
    "ch hat",
    "low tom",
    "pedal hat",
    "mid tom",
    "op hat",
    "mid tom 2",
    "hi tom",
    "crash",
    "hi tom 2",
    "ride",
];

/// Note of a kit pad by name.
pub fn pad(name: &str) -> u8 {
    36 + KIT.iter().position(|k| *k == name).expect("kit pad") as u8
}

fn env(t: f32, len: f32) -> f32 {
    (-6.9 * t / len.max(1e-4)).exp()
}

fn secs(s: f32, rate: f32) -> usize {
    (s * rate) as usize
}

/// Six detuned squares through band-passes: the metal of hats and cymbals.
struct Metal {
    osc: [Osc; 6],
    bp: Svf,
    hp: Svf,
}

impl Metal {
    const HZ: [f32; 6] = [317.0, 465.0, 563.0, 712.0, 847.0, 1123.0];

    fn new() -> Metal {
        Metal { osc: [Osc::default(); 6], bp: Svf::default(), hp: Svf::default() }
    }

    fn next(&mut self, tune: f32, center: f32, rate: f32) -> f32 {
        let s: f32 = self.osc.iter_mut().zip(Metal::HZ).map(|(o, f)| o.next(Shape::Square, f * tune / rate, 0.0)).sum();
        let b = self.bp.process(s / 6.0, center, 0.35, rate, Mode::BandPass);
        self.hp.process(b, center * 0.7, 0.1, rate, Mode::HighPass)
    }
}

fn kick(rate: f32) -> Vec<f32> {
    let n = secs(0.55, rate);
    let (mut osc, mut noise, mut click) = (Osc::default(), Noise::new(11), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let hz = 52.0 + 110.0 * (-t / 0.028).exp();
            let body = osc.next(Shape::Sine, hz / rate, 0.0) * env(t, 0.42);
            let beater = click.process(noise.sample(), 3200.0, 0.3, rate, Mode::BandPass) * env(t, 0.012);
            ((body * 1.6 + beater * 0.9).tanh()) * 0.95
        })
        .collect()
}

fn snare(rate: f32) -> Vec<f32> {
    let n = secs(0.5, rate);
    let (mut a, mut b, mut noise) = (Osc::default(), Osc::default(), Noise::new(23));
    let (mut hp, mut lp) = (Svf::default(), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let drop = 1.0 + 0.4 * (-t / 0.008).exp();
            let shell = a.next(Shape::Sine, 185.0 * drop / rate, 0.0) * 0.8
                + b.next(Shape::Sine, 332.0 * drop / rate, 0.0) * 0.45;
            let x = noise.sample();
            let wires = lp.process(hp.process(x, 1400.0, 0.1, rate, Mode::HighPass), 9000.0, 0.0, rate, Mode::LowPass);
            (shell * env(t, 0.13) + wires * env(t, 0.26) * 1.1) * (t / 0.0008).min(1.0)
        })
        .collect()
}

fn clap(rate: f32) -> Vec<f32> {
    let n = secs(0.35, rate);
    let (mut noise, mut bp) = (Noise::new(29), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let burst =
                [0.0, 0.009, 0.019, 0.027].iter().map(|s| if t >= *s { env(t - s, 0.01) } else { 0.0 }).sum::<f32>();
            let tail = if t > 0.027 { env(t - 0.027, 0.2) * 0.7 } else { 0.0 };
            bp.process(noise.sample(), 1300.0, 0.45, rate, Mode::BandPass) * (burst + tail) * 1.8
        })
        .collect()
}

fn rim(rate: f32) -> Vec<f32> {
    let n = secs(0.12, rate);
    let (mut osc, mut noise, mut bp) = (Osc::default(), Noise::new(5), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let tone = osc.next(Shape::Triangle, 1650.0 / rate, 0.0) * 0.7;
            let click = bp.process(noise.sample(), 2600.0, 0.5, rate, Mode::BandPass);
            (tone + click) * env(t, 0.05)
        })
        .collect()
}

fn hat(rate: f32, len: f32, open: bool) -> Vec<f32> {
    let n = secs(len, rate);
    let mut metal = Metal::new();
    let (mut noise, mut hp) = (Noise::new(if open { 41 } else { 37 }), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let m = metal.next(1.4, 9500.0, rate);
            let air = hp.process(noise.sample(), 7000.0, 0.1, rate, Mode::HighPass);
            let decay = if open { env(t, len * 0.85) } else { env(t, 0.055) };
            (m * 1.4 + air * 0.6) * decay * (t / 0.0005).min(1.0)
        })
        .collect()
}

fn cymbal(rate: f32, len: f32, ride: bool) -> Vec<f32> {
    let n = secs(len, rate);
    let (mut metal, mut bell) = (Metal::new(), Osc::default());
    let (mut noise, mut hp, mut lp) = (Noise::new(if ride { 71 } else { 67 }), Svf::default(), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let m = metal.next(if ride { 1.9 } else { 1.15 }, if ride { 7000.0 } else { 6000.0 }, rate);
            let wash = lp.process(
                hp.process(noise.sample(), 4500.0, 0.1, rate, Mode::HighPass),
                13_000.0,
                0.0,
                rate,
                Mode::LowPass,
            );
            let ping = if ride { bell.next(Shape::Sine, 2950.0 / rate, 0.0) * env(t, 0.5) * 0.25 } else { 0.0 };
            let swell = if ride { 1.0 } else { 0.6 + 0.4 * (t / 0.03).min(1.0) };
            let y = if ride { m * 0.9 + wash * 0.35 } else { m * 0.8 + wash * 0.9 };
            (y * env(t, len * 0.9) * swell + ping) * (t / 0.0005).min(1.0)
        })
        .collect()
}

fn tom(rate: f32, hz: f32) -> Vec<f32> {
    let n = secs(0.7, rate);
    let (mut osc, mut noise, mut bp) = (Osc::default(), Noise::new(hz as u32), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let f = hz * (1.0 + 0.35 * (-t / 0.05).exp());
            let body = osc.next(Shape::Sine, f / rate, 0.0) * env(t, 0.55);
            let stick = bp.process(noise.sample(), hz * 6.0, 0.4, rate, Mode::BandPass) * env(t, 0.03);
            (body * 1.3 + stick * 0.6).tanh()
        })
        .collect()
}

/// Puts a hit in a small room: a short stereo reverb mixed under it.
fn roomy(dry: Vec<f32>, mix: f32, decay: f32, rate: f32) -> (Vec<f32>, Vec<f32>) {
    let mut l = dry.clone();
    let mut r = dry;
    let mut room = Reverb::new(rate);
    for (cl, cr) in l.chunks_mut(512).zip(r.chunks_mut(512)) {
        room.process(cl, cr, &[0.25, decay, 0.008, 200.0, mix], rate);
    }
    (l, r)
}

fn normalize(l: &mut [f32], r: &mut [f32], peak: f32) {
    let m = l.iter().chain(r.iter()).fold(0.0f32, |a, x| a.max(x.abs())).max(1e-6);
    for x in l.iter_mut().chain(r.iter_mut()) {
        *x *= peak / m;
    }
}

/// A club kick: a fast sweep into a round, driven low note.
fn club_kick(rate: f32) -> Vec<f32> {
    let n = secs(0.42, rate);
    let (mut osc, mut noise, mut click) = (Osc::default(), Noise::new(13), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let hz = 43.65 + 260.0 * (-t / 0.012).exp() + 60.0 * (-t / 0.05).exp();
            let body = osc.next(Shape::Sine, hz / rate, 0.0) * env(t, 0.38);
            let tick = click.process(noise.sample(), 5200.0, 0.3, rate, Mode::BandPass) * env(t, 0.012);
            let out = ((i as f32 / n as f32 - 0.9) / 0.1).clamp(0.0, 1.0);
            (body * 2.1 + tick * 0.9).tanh() * (1.0 - out)
        })
        .collect()
}

/// A deep kick: a soft sweep into a long, round low f.
fn deep_kick(rate: f32) -> Vec<f32> {
    let n = secs(0.5, rate);
    let (mut osc, mut noise, mut click) = (Osc::default(), Noise::new(13), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let hz = 43.65 + 150.0 * (-t / 0.016).exp() + 40.0 * (-t / 0.06).exp();
            let body = osc.next(Shape::Sine, hz / rate, 0.0) * env(t, 0.45);
            let tick = click.process(noise.sample(), 2600.0, 0.2, rate, Mode::BandPass) * env(t, 0.01);
            let out = ((i as f32 / n as f32 - 0.85) / 0.15).clamp(0.0, 1.0);
            (body * 1.5 + tick * 0.35).tanh() * (1.0 - out)
        })
        .collect()
}

/// Outside: wind that wanders in width and colour, and a little rain.
fn air(len: f32) -> Sample {
    use std::f32::consts::TAU;
    let rate = FX_RATE;
    let n = secs(len, rate);
    let mut sides = [(5u32, 0.0f32), (77, 1.9)].map(|(seed, turn)| {
        let (mut noise, mut low, mut high, mut rain) = (Noise::new(seed), Svf::default(), Svf::default(), 0.0f32);
        let mut drops = Noise::new(seed + 1);
        (0..n)
            .map(|i| {
                // (whole turns, so it loops)
                let x = i as f32 / n as f32 * TAU;
                let gust = 0.5 + 0.25 * (x * 3.0 + turn).sin() + 0.25 * (x * 7.0 + turn * 2.0).sin();
                let hiss = noise.sample();
                let wind = low.process(hiss, 260.0 + 900.0 * gust * gust, 0.25, rate, Mode::BandPass) * (0.3 + gust);
                if drops.sample() > 0.9996 {
                    rain = drops.sample().abs();
                }
                rain *= 0.985;
                wind + high.process(hiss * rain, 4200.0, 0.3, rate, Mode::BandPass) * 0.35
            })
            .collect::<Vec<f32>>()
    });
    let [l, r] = &mut sides;
    normalize(l, r, 0.5);
    let [l, r] = sides;
    Sample { rate, l, r }
}

/// A tight noise hat, `len` seconds long: thin, high and clean.
fn club_hat(rate: f32, len: f32, seed: u32) -> Vec<f32> {
    let (mut noise, mut metal) = (Noise::new(seed), Metal::new());
    let (mut hp, mut soft, mut softer) = (Svf::default(), Svf::default(), Svf::default());
    (0..secs(len, rate))
        .map(|i| {
            let t = i as f32 / rate;
            let x = hp.process(noise.sample(), 8200.0, 0.25, rate, Mode::HighPass) + metal.next(1.9, 10_500.0, rate);
            // without its very top, which would only hiss and overshoot
            let x = soft.process(x, 11_500.0, 0.1, rate, Mode::LowPass);
            let x = softer.process(x, 13_000.0, 0.1, rate, Mode::LowPass);
            x * env(t, len * 0.9) * (t / 0.002).min(1.0)
        })
        .collect()
}

/// A shaker: noise that swells for a moment before it stops.
fn shaker(rate: f32) -> Vec<f32> {
    let (mut noise, mut bp) = (Noise::new(61), Svf::default());
    (0..secs(0.13, rate))
        .map(|i| {
            let t = i as f32 / rate;
            let shape = (t / 0.03).min(1.0).powi(2) * env((t - 0.03).max(0.0), 0.09);
            bp.process(noise.sample(), 7400.0, 0.3, rate, Mode::BandPass) * shape
        })
        .collect()
}

/// A note of two sines, one bending the other: `hz` falling by `fall`
/// octaves as it dies away over `len` seconds.
fn bleep(rate: f32, hz: f32, ratio: f32, bend: f32, fall: f32, len: f32) -> Vec<f32> {
    let (mut car, mut bender) = (0.0f32, 0.0f32);
    (0..secs(len, rate))
        .map(|i| {
            let t = i as f32 / rate;
            let f = hz * 2f32.powf(-fall * (1.0 - (-t / (len * 0.15)).exp()));
            car = (car + f / rate).fract();
            bender = (bender + f * ratio / rate).fract();
            let m = (bender * std::f32::consts::TAU).sin() * bend * env(t, len * 0.5);
            (car * std::f32::consts::TAU + m).sin() * env(t, len) * (t / 0.0006).min(1.0)
        })
        .collect()
}

/// `x` without what lies above `hz`.
fn dull(x: Vec<f32>, hz: f32, rate: f32) -> Vec<f32> {
    let mut low = Svf::default();
    x.into_iter().map(|x| low.process(x, hz, 0.0, rate, Mode::LowPass)).collect()
}

/// The demo song's electronic drums, a sound each, the tuned ones `up`
/// semitones higher.
fn club(up: f32) -> Vec<(&'static str, Sample)> {
    let rate = RATE;
    let bleep = |rate, hz: f32, ratio, bend, fall, len| bleep(rate, hz * 2f32.powf(up / 12.0), ratio, bend, fall, len);
    let hit = |name, (mut l, mut r): (Vec<f32>, Vec<f32>), peak: f32| {
        normalize(&mut l, &mut r, peak);
        (name, Sample { rate, l, r })
    };
    vec![
        // the kick stays dry, so the low end stays clean
        hit("club kick", (club_kick(rate), club_kick(rate)), 0.95),
        hit("deep kick", (deep_kick(rate), deep_kick(rate)), 0.95),
        hit("deep clap", roomy(dull(clap(rate), 3200.0, rate), 0.5, 1.4, rate), 0.8),
        hit("club clap", roomy(clap(rate), 0.35, 0.9, rate), 0.85),
        hit("tight hat", roomy(club_hat(rate, 0.06, 37), 0.05, 0.3, rate), 0.7),
        hit("airy hat", roomy(club_hat(rate, 0.26, 41), 0.12, 0.6, rate), 0.7),
        hit("shaker", roomy(shaker(rate), 0.1, 0.4, rate), 0.7),
        hit("click", roomy(bleep(rate, 2093.0, 1.41, 2.0, 0.6, 0.07), 0.25, 0.8, rate), 0.7),
        hit("blip", roomy(bleep(rate, 698.5, 2.76, 1.6, 0.8, 0.16), 0.25, 0.9, rate), 0.7),
        hit("fm tom", roomy(bleep(rate, 174.6, 1.5, 1.8, 1.0, 0.32), 0.25, 0.9, rate), 0.8),
        hit("zap", roomy(bleep(rate, 3200.0, 0.5, 3.0, 4.0, 0.2), 0.3, 1.2, rate), 0.6),
        hit("wood", roomy(bleep(rate, 415.3, 2.4, 0.9, 0.25, 0.09), 0.2, 0.5, rate), 0.7),
        hit("low wood", roomy(bleep(rate, 261.6, 1.9, 0.8, 0.3, 0.14), 0.2, 0.5, rate), 0.75),
        hit("club snare", roomy(snare(rate), 0.25, 0.8, rate), 0.8),
    ]
}

/// A hard, short kick that leaves the low end to the 808 under it: a fast
/// sweep driven into the ceiling, with a knock and a click on top.
fn street_kick(rate: f32) -> Vec<f32> {
    let n = secs(0.26, rate);
    let (mut osc, mut knock, mut noise, mut click) = (Osc::default(), Osc::default(), Noise::new(71), Svf::default());
    (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let hz = 54.0 + 330.0 * (-t / 0.007).exp() + 75.0 * (-t / 0.035).exp();
            let body = osc.next(Shape::Sine, hz / rate, 0.0) * env(t, 0.24);
            let wood = knock.next(Shape::Triangle, 410.0 * (1.0 + 0.5 * (-t / 0.01).exp()) / rate, 0.0) * env(t, 0.045);
            let tick = click.process(noise.sample(), 3800.0, 0.3, rate, Mode::BandPass) * env(t, 0.014);
            let out = ((i as f32 / n as f32 - 0.8) / 0.2).clamp(0.0, 1.0);
            (body * 3.2 + wood * 0.7 + tick * 1.2).tanh() * (1.0 - out)
        })
        .collect()
}

/// A tight snare: a short cracking shell under wires that are cut off early,
/// all of it driven.
fn street_snare(rate: f32) -> Vec<f32> {
    let (mut a, mut b, mut noise) = (Osc::default(), Osc::default(), Noise::new(83));
    let (mut hp, mut lp, mut crack) = (Svf::default(), Svf::default(), Svf::default());
    (0..secs(0.3, rate))
        .map(|i| {
            let t = i as f32 / rate;
            let drop = 1.0 + 0.9 * (-t / 0.006).exp();
            let shell =
                a.next(Shape::Sine, 207.7 * drop / rate, 0.0) + b.next(Shape::Triangle, 370.0 * drop / rate, 0.0) * 0.5;
            let x = noise.sample();
            let wires =
                lp.process(hp.process(x, 1900.0, 0.1, rate, Mode::HighPass), 10_000.0, 0.0, rate, Mode::LowPass);
            let snap = crack.process(x, 2600.0, 0.5, rate, Mode::BandPass) * env(t, 0.03);
            // the wires hold, then stop
            let gate = env(t, 0.34) * (1.0 - ((t - 0.13) / 0.05).clamp(0.0, 1.0));
            ((shell * env(t, 0.09) * 1.3 + wires * gate * 1.1 + snap * 1.4) * 1.7).tanh() * (t / 0.0005).min(1.0)
        })
        .collect()
}

/// A drum machine's cowbell: two squares, `hz` and a fifth above, through a
/// band-pass, with a knock before the ring.
fn cowbell(rate: f32, hz: f32) -> Vec<f32> {
    let (mut a, mut b, mut bp) = (Osc::default(), Osc::default(), Svf::default());
    (0..secs(0.42, rate))
        .map(|i| {
            let t = i as f32 / rate;
            let two = a.next(Shape::Square, hz / rate, 0.0) + b.next(Shape::Square, hz * 1.498 / rate, 0.0);
            let x = bp.process(two * 0.5, hz * 1.9, 0.35, rate, Mode::BandPass);
            (x * (env(t, 0.05) * 0.9 + env(t, 0.38) * 0.6) * 1.8).tanh() * (t / 0.0008).min(1.0)
        })
        .collect()
}

/// Drums for a darker, southern kind of beat: short, driven and nearly dry.
/// The cowbells ring c sharp and f sharp, each with its fifth.
pub fn street() -> Vec<(&'static str, Sample)> {
    let rate = RATE;
    let hit = |name, (mut l, mut r): (Vec<f32>, Vec<f32>), peak: f32| {
        normalize(&mut l, &mut r, peak);
        (name, Sample { rate, l, r })
    };
    let metal = |len: f32, tune: f32| -> Vec<f32> {
        let (mut metal, mut noise, mut hp) = (Metal::new(), Noise::new(53), Svf::default());
        (0..secs(len, rate))
            .map(|i| {
                let t = i as f32 / rate;
                let hiss = hp.process(noise.sample(), 7000.0 * tune, 0.3, rate, Mode::HighPass);
                let x = metal.next(1.5 * tune, 8600.0 * tune, rate) * 2.2 + hiss * 0.45;
                x.tanh() * env(t, len * 0.9) * (t / 0.0007).min(1.0)
            })
            .map({
                let mut top = Svf::default();
                move |x| top.process(x, 12_500.0, 0.05, rate, Mode::LowPass)
            })
            .collect()
    };
    vec![
        hit("hard kick", (street_kick(rate), street_kick(rate)), 0.95),
        hit("hard snare", roomy(street_snare(rate), 0.1, 0.5, rate), 0.9),
        hit("dry clap", roomy(clap(rate), 0.12, 0.5, rate), 0.85),
        hit("hat", roomy(metal(0.055, 1.0), 0.03, 0.3, rate), 0.7),
        hit("hat up", roomy(metal(0.045, 1.19), 0.03, 0.3, rate), 0.7),
        hit("hat down", roomy(metal(0.06, 0.84), 0.03, 0.3, rate), 0.7),
        hit("open hat", roomy(metal(0.3, 1.0), 0.06, 0.4, rate), 0.7),
        hit("rim", roomy(rim(rate), 0.15, 0.5, rate), 0.75),
        hit("cowbell", roomy(cowbell(rate, 554.4), 0.12, 0.6, rate), 0.75),
        hit("high cowbell", roomy(cowbell(rate, 740.0), 0.12, 0.6, rate), 0.75),
    ]
}

/// The drum kit as one sound and where each pad's slice starts (frames).
fn make_kit() -> (Sample, Vec<u64>) {
    let rate = RATE;
    type Hit = ((Vec<f32>, Vec<f32>), f32);
    let hits: Vec<Hit> = vec![
        (roomy(kick(rate), 0.12, 0.5, rate), 1.0),
        (roomy(rim(rate), 0.2, 0.6, rate), 0.55),
        (roomy(snare(rate), 0.32, 0.9, rate), 0.9),
        (roomy(clap(rate), 0.3, 0.8, rate), 0.7),
        (roomy(snare(rate), 0.12, 0.5, rate), 0.45),
        (roomy(tom(rate, 82.0), 0.3, 0.9, rate), 0.85),
        (roomy(hat(rate, 0.14, false), 0.1, 0.5, rate), 0.42),
        (roomy(tom(rate, 98.0), 0.3, 0.9, rate), 0.85),
        (roomy(hat(rate, 0.08, false), 0.06, 0.4, rate), 0.32),
        (roomy(tom(rate, 123.0), 0.3, 0.8, rate), 0.8),
        (roomy(hat(rate, 0.7, true), 0.12, 0.6, rate), 0.4),
        (roomy(tom(rate, 138.0), 0.3, 0.8, rate), 0.8),
        (roomy(tom(rate, 155.0), 0.3, 0.8, rate), 0.8),
        (roomy(cymbal(rate, 2.6, false), 0.12, 1.2, rate), 0.5),
        (roomy(tom(rate, 175.0), 0.3, 0.8, rate), 0.78),
        (roomy(cymbal(rate, 1.8, true), 0.1, 1.0, rate), 0.36),
    ];
    let (mut l, mut r, mut slices) = (Vec::new(), Vec::new(), Vec::new());
    for ((mut hl, mut hr), peak) in hits {
        normalize(&mut hl, &mut hr, peak);
        slices.push(l.len() as u64);
        l.extend(hl);
        r.extend(hr);
        // a little silence between hits, so a slice never clicks into the next
        l.extend(std::iter::repeat_n(0.0, 64));
        r.extend(std::iter::repeat_n(0.0, 64));
    }
    (Sample { rate, l, r }, slices)
}

/// A noise sweep rising over `len` seconds with a tone climbing an octave
/// under it, swelling in; reversed, it falls away (a downlifter).
fn sweep(len: f32, up: bool, seed: u32) -> Sample {
    let rate = FX_RATE;
    let n = secs(len, rate);
    let (mut nl, mut nr) = (Noise::new(seed), Noise::new(seed.wrapping_mul(7) | 1));
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    let (mut tone, mut tone2) = (Osc::default(), Osc::default());
    let (mut l, mut r) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for i in 0..n {
        let x = i as f32 / n as f32;
        // where the sweep is, 0 (low, quiet) to 1 (high, loud)
        let k = if up { x } else { 1.0 - x };
        let hz = 250.0 * 40f32.powf(k * k);
        let amp = if up { k.powf(1.6) * (1.0 - ((x - 0.985) / 0.015).clamp(0.0, 1.0)) } else { k.powf(2.2) };
        let a = fl.process(nl.sample(), hz, 0.55, rate, Mode::BandPass);
        let b = fr.process(nr.sample(), hz * 1.06, 0.55, rate, Mode::BandPass);
        let p = 174.6 * 2f32.powf(k);
        let t = tone.next(Shape::Saw, p / rate, 0.0) * 0.12 + tone2.next(Shape::Saw, p * 1.007 / rate, 0.0) * 0.12;
        let fade = (i as f32 / (0.02 * rate)).min(1.0);
        l.push((a * 1.2 + t * k) * amp * fade);
        r.push((b * 1.2 + t * k) * amp * fade);
    }
    normalize(&mut l, &mut r, 0.8);
    Sample { rate, l, r }
}

/// A big hit for the downbeat of a drop: a falling sub boom, a noise
/// burst and a long dark tail.
fn impact() -> Sample {
    let rate = FX_RATE;
    let n = secs(3.5, rate);
    let (mut osc, mut noise, mut lp) = (Osc::default(), Noise::new(97), Svf::default());
    let dry: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let hz = 38.0 + 90.0 * (-t / 0.09).exp();
            let boom = osc.next(Shape::Sine, hz / rate, 0.0) * env(t, 2.2);
            let cut = 300.0 + 9000.0 * (-t / 0.25).exp();
            let burst = lp.process(noise.sample(), cut, 0.2, rate, Mode::LowPass) * env(t, 1.4);
            (boom * 1.4 + burst * 0.7).tanh()
        })
        .collect();
    let (mut l, mut r) = roomy(dry, 0.35, 3.0, rate);
    normalize(&mut l, &mut r, 0.85);
    Sample { rate, l, r }
}

/// The crash reversed: swells into the next downbeat.
fn reverse_crash() -> Sample {
    let rate = FX_RATE;
    let (mut l, mut r) = roomy(cymbal(rate, 2.2, false), 0.3, 1.8, rate);
    l.reverse();
    r.reverse();
    normalize(&mut l, &mut r, 0.7);
    Sample { rate, l, r }
}

/// Dusty vinyl: soft hiss under random crackles, `len` seconds.
fn vinyl(len: f32) -> Sample {
    let rate = FX_RATE;
    let n = secs(len, rate);
    let (mut noise, mut pops, mut lp, mut hp) = (Noise::new(131), Noise::new(17), Biquad::default(), Svf::default());
    lp.low_pass(5000.0, rate);
    let mut crackle = 0.0f32;
    let mut side = 1.0f32;
    let (mut l, mut r) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for _ in 0..n {
        let hiss = lp.process(noise.sample()) * 0.05;
        if pops.sample() > 0.9993 {
            crackle = pops.sample().abs() * 0.9 + 0.1;
            side = pops.sample();
        }
        let c = hp.process(crackle * noise.sample(), 1500.0, 0.2, rate, Mode::HighPass);
        crackle *= 0.93;
        l.push(hiss + c * (1.0 + side) * 0.5);
        r.push(hiss + c * (1.0 - side) * 0.5);
    }
    normalize(&mut l, &mut r, 0.5);
    Sample { rate, l, r }
}

/// Small things that happen once in a song, each panned about and a beat or
/// so long; `bar` is a bar's length in seconds, `up` how many semitones above f
/// minor they are.
fn candy(bar: f32, up: f32) -> Vec<(&'static str, Sample)> {
    use std::f32::consts::TAU;
    let rate = FX_RATE;
    let beat = bar / 4.0;
    // the sum of `parts`: start and length (s), pan, and what sounds at `t`
    // seconds into it
    type Part<'a> = (f32, f32, f32, Box<dyn FnMut(f32) -> f32 + 'a>);
    let mix = |len: f32, peak: f32, room: f32, parts: Vec<Part>| {
        let n = secs(len, rate);
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        for (at, long, pan, mut f) in parts {
            let (gl, gr) = (((1.0 - pan) * 0.5).sqrt(), ((1.0 + pan) * 0.5).sqrt());
            for i in 0..secs(long, rate) {
                let (t, k) = (i as f32 / rate, secs(at, rate) + i);
                if k < n {
                    let x = f(t) * (t / 0.002).min(1.0) * ((long - t) / 0.004).clamp(0.0, 1.0);
                    l[k] += x * gl;
                    r[k] += x * gr;
                }
            }
        }
        let mut verb = Reverb::new(rate);
        for (cl, cr) in l.chunks_mut(512).zip(r.chunks_mut(512)) {
            verb.process(cl, cr, &[0.4, 1.0, 0.01, 300.0, room], rate);
        }
        normalize(&mut l, &mut r, peak);
        Sample { rate, l, r }
    };
    // a sine that goes from `a` to `b` Hz, getting there fast at first
    let chirp = |a: f32, b: f32, long: f32, bend: f32| {
        let (mut p, mut q) = (0.0f32, 0.0f32);
        move |t: f32| {
            let hz = a * (b / a).powf((t / long).powf(0.5));
            p = (p + hz / rate).fract();
            q = (q + hz * 1.5 / rate).fract();
            (p * TAU + (q * TAU).sin() * bend).sin() * (1.0 - t / long).max(0.0)
        }
    };
    let hz = |note: f32| 440.0 * 2f32.powf((note + up - 69.0) / 12.0);
    let mut dice = Noise::new(271);
    let mut roll = move || dice.sample();
    let bubbles = (0..9)
        .map(|i| {
            let (from, long) = (420.0 * 2f32.powf(roll() * 1.1 + 0.6), 0.05 + 0.03 * roll().abs());
            let at = i as f32 * beat / 8.0;
            (at, long, roll() * 0.9, Box::new(chirp(from, from * 2.4, long, 0.0)) as Box<dyn FnMut(f32) -> f32>)
        })
        .collect();
    // slices of a crushed chord, some of them twice as fast
    let slice = beat / 8.0;
    let glitch = (0..8)
        .filter(|i| *i != 3 && *i != 6)
        .map(|i| {
            let note = hz([65.0, 77.0, 72.0, 84.0, 68.0, 89.0, 65.0, 80.0][i]);
            let (mut p, mut held, mut k) = (0.0f32, 0.0f32, 0u32);
            let skip = 4 + 5 * (i as u32 % 4);
            let twice = i % 3 == 1;
            let f = move |t: f32| {
                p = (p + note / rate).fract();
                if k % skip == 0 {
                    held = ((p * TAU * 2.0).sin() + (p * 2.0 - 1.0) * 0.6) * 4.0;
                    held = held.round() / 4.0;
                }
                k += 1;
                let gate = if twice && (t / slice * 4.0) as i32 % 2 == 1 { 0.0 } else { 1.0 };
                held * gate * (1.0 - t / slice * 0.6)
            };
            (i as f32 * slice, slice, roll(), Box::new(f) as Box<dyn FnMut(f32) -> f32>)
        })
        .collect();
    // a mouth that says "ah" faster and faster
    let mut stutter: Vec<Part> = Vec::new();
    let (mut at, mut step) = (0.0, beat / 4.0);
    while at < beat - 0.005 {
        let (mut p, mut a, mut o) = (0.0f32, Svf::default(), Svf::default());
        let long = step * 0.75;
        let open = at / beat;
        let f = move |t: f32| {
            p = (p + hz(65.0) / rate).fract();
            let x = p * 2.0 - 1.0;
            let y = a.process(x, 450.0 + 500.0 * open, 0.85, rate, Mode::BandPass)
                + o.process(x, 1000.0 + 1300.0 * open, 0.85, rate, Mode::BandPass) * 0.7;
            y * (1.0 - t / long * 0.5)
        };
        stutter.push((at, long, if stutter.len() % 2 == 0 { -0.5 } else { 0.5 }, Box::new(f)));
        at += step;
        step = (step * 0.75).max(beat / 16.0);
    }
    let chimes = [89.0, 92.0, 96.0, 99.0, 96.0, 103.0]
        .iter()
        .enumerate()
        .map(|(i, note)| {
            let (mut p, mut q, f0) = (0.0f32, 0.0f32, hz(*note - 12.0));
            let f = move |t: f32| {
                p = (p + f0 / rate).fract();
                q = (q + f0 * 2.76 / rate).fract();
                (p * TAU).sin() * env(t, 0.9) + (q * TAU).sin() * 0.4 * env(t, 0.3)
            };
            let pan = if i % 2 == 0 { -0.7 } else { 0.7 };
            (i as f32 * beat / 4.0, 0.9, pan, Box::new(f) as Box<dyn FnMut(f32) -> f32>)
        })
        .collect();
    // a bell chord backwards
    let bells = [77.0, 80.0, 84.0, 87.0, 91.0]
        .iter()
        .enumerate()
        .map(|(i, note)| {
            let (mut p, mut q, f0) = (0.0f32, 0.0f32, hz(*note));
            let f = move |t: f32| {
                p = (p + f0 / rate).fract();
                q = (q + f0 * 3.5 / rate).fract();
                (p * TAU + (q * TAU).sin() * 1.2 * env(t, 0.6)).sin() * env(t, bar * 0.9)
            };
            (0.0, bar, i as f32 * 0.4 - 0.8, Box::new(f) as Box<dyn FnMut(f32) -> f32>)
        })
        .collect();
    let mut swell = mix(bar, 0.7, 0.4, bells);
    swell.l.reverse();
    swell.r.reverse();
    // wind from one side to the other
    let n = secs(bar, rate);
    let (mut noise, mut bp) = (Noise::new(83), Svf::default());
    let wind: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let x = i as f32 / n as f32;
            let hill = (x * std::f32::consts::PI).sin();
            let y = bp.process(noise.sample(), 500.0 + 4500.0 * hill * hill, 0.5, rate, Mode::BandPass) * hill.powi(2);
            (y * (1.0 - x).sqrt(), y * x.sqrt())
        })
        .collect();
    let (mut l, mut r): (Vec<f32>, Vec<f32>) = wind.into_iter().unzip();
    normalize(&mut l, &mut r, 0.6);
    vec![
        ("bubbles", mix(beat * 1.5, 0.7, 0.15, bubbles)),
        ("glitch", mix(beat * 1.1, 0.6, 0.08, glitch)),
        ("stutter", mix(beat, 0.8, 0.1, stutter)),
        ("chimes", mix(beat * 3.5, 0.6, 0.3, chimes)),
        (
            "laser",
            mix(beat * 1.5, 0.6, 0.25, vec![(0.0, beat * 0.9, 0.2, Box::new(chirp(5200.0, 140.0, beat * 0.9, 1.6)))]),
        ),
        ("bell swell", swell),
        ("whoosh", Sample { rate, l, r }),
        ("sub drop", mix(bar, 0.85, 0.0, vec![(0.0, bar, 0.0, Box::new(chirp(87.3, 32.0, bar, 0.2)))])),
    ]
}

/// The tempo [`breaks`] are played at.
pub const BREAK_BPM: f32 = 126.0;

/// Two takes of the same drummer: two bars of a broken beat on the acoustic
/// kit, in a small room, pushed hard into a tape. The second take turns
/// around at the end.
fn breaks(kit: &Sample, slices: &[u64]) -> [Sample; 2] {
    // sixteenth, pad, strength
    const ONE: &[(f32, &str, f32)] = &[
        (0.0, "kick", 1.0),
        (2.0, "kick", 0.8),
        (4.0, "snare", 1.0),
        (7.0, "ghost", 0.35),
        (9.0, "ghost", 0.3),
        (10.0, "kick", 0.95),
        (11.0, "kick", 0.6),
        (12.0, "snare", 1.0),
        (15.0, "ghost", 0.4),
        (16.0, "kick", 1.0),
        (19.0, "kick", 0.7),
        (20.0, "snare", 1.0),
        (23.0, "ghost", 0.4),
        (25.0, "ghost", 0.3),
        (26.0, "kick", 0.95),
        (28.0, "snare", 0.95),
        (31.0, "ghost", 0.45),
    ];
    const TWO: &[(f32, &str, f32)] = &[
        (0.0, "kick", 1.0),
        (3.0, "ghost", 0.3),
        (4.0, "snare", 1.0),
        (6.0, "kick", 0.8),
        (9.0, "ghost", 0.35),
        (10.0, "kick", 1.0),
        (12.0, "snare", 1.0),
        (14.0, "kick", 0.6),
        (16.0, "kick", 1.0),
        (18.0, "ghost", 0.35),
        (20.0, "snare", 1.0),
        (22.0, "kick", 0.9),
        (23.0, "ghost", 0.5),
        (25.0, "snare", 0.85),
        (26.0, "hi tom", 0.7),
        (27.0, "snare", 0.6),
        (28.0, "mid tom", 0.8),
        (29.0, "snare", 0.7),
        (30.0, "floor tom", 0.9),
        (31.0, "snare", 0.9),
    ];
    let rate = kit.rate;
    let six = 60.0 / BREAK_BPM / 4.0;
    let n = secs(six * 32.0, rate);
    let take = |hits: &[(f32, &str, f32)], seed: u32| {
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        let mut hand = Noise::new(seed);
        let ride = (0..16).map(|i| {
            let open = i == 15;
            (i as f32 * 2.0, if open { "op hat" } else { "ch hat" }, if i % 2 == 0 { 0.75 } else { 0.5 })
        });
        for (at, name, loud) in hits.iter().copied().chain(ride) {
            let k = KIT.iter().position(|x| *x == name).expect("kit pad");
            let (from, to) = (slices[k] as usize, slices.get(k + 1).map_or(kit.l.len(), |x| *x as usize));
            // off sixteenths lean back a little, and no hand is exact
            let late = if at as i32 % 2 == 1 { 0.1 } else { 0.0 };
            let start = secs((at + late) * six + hand.sample().abs() * 0.003, rate);
            let loud = loud * (1.0 + hand.sample() * 0.08);
            for i in 0..(to - from) {
                // what rings past the end comes round again
                let j = (start + i) % n;
                l[j] += kit.l[from + i] * loud;
                r[j] += kit.r[from + i] * loud;
            }
        }
        let (mut a, mut b) = (Svf::default(), Svf::default());
        for (x, y) in l.iter_mut().zip(r.iter_mut()) {
            *x = a.process((*x * 2.2).tanh(), 11_000.0, 0.0, rate, Mode::LowPass);
            *y = b.process((*y * 2.2).tanh(), 11_000.0, 0.0, rate, Mode::LowPass);
        }
        normalize(&mut l, &mut r, 0.9);
        Sample { rate, l, r }
    };
    [take(ONE, 9), take(TWO, 33)]
}

/// The demo's generated sounds: (name, sound), plus the kit's slices.
pub struct Sounds {
    /// The drum kit (all pads in one sound).
    pub kit: Sample,
    /// Where each kit pad starts, in frames.
    pub slices: Vec<u64>,
    /// The demo song's electronic drums: name and sound.
    pub club: Vec<(&'static str, Sample)>,
    /// Its small one-off sounds: name and sound.
    pub candy: Vec<(&'static str, Sample)>,
    /// Two takes of a two bar break.
    pub breaks: [Sample; 2],
    /// A 4-bar riser at the demo tempo.
    pub riser: Sample,
    /// A 2-bar downlifter.
    pub downlifter: Sample,
    /// A drop impact.
    pub impact: Sample,
    /// A reversed crash.
    pub reverse: Sample,
    /// Wind and rain, 16 bars at the demo tempo.
    pub air: Sample,
    /// A vinyl bed.
    pub vinyl: Sample,
}

/// The sounds, made on first use. `bar` is a bar's length in seconds.
pub fn sounds(bar: f32) -> &'static Sounds {
    static SOUNDS: OnceLock<Sounds> = OnceLock::new();
    SOUNDS.get_or_init(|| tuned(bar, 0.0))
}

/// The same with what has a pitch `up` semitones above f minor's.
pub fn tuned(bar: f32, up: f32) -> Sounds {
    let (kit, slices) = make_kit();
    Sounds {
        breaks: breaks(&kit, &slices),
        kit,
        slices,
        club: club(up),
        candy: candy(bar, up),
        riser: sweep(bar * 4.0, true, 3),
        downlifter: sweep(bar * 2.0, false, 9),
        impact: impact(),
        reverse: reverse_crash(),
        air: air(bar * 16.0),
        vinyl: vinyl(bar * 4.0),
    }
}

/// The samples the browser offers without any files: name, what it is for
/// and words that describe it.
pub const SAMPLES: [(&str, &[&str]); 14] = [
    ("kick", &["one-shots", "drums", "dark"]),
    ("rim", &["one-shots", "drums", "warm"]),
    ("snare", &["one-shots", "drums", "bright"]),
    ("clap", &["one-shots", "drums", "bright"]),
    ("closed hat", &["one-shots", "drums", "bright"]),
    ("open hat", &["one-shots", "drums", "bright"]),
    ("low tom", &["one-shots", "drums", "warm"]),
    ("crash", &["one-shots", "drums", "bright"]),
    ("ride", &["one-shots", "drums", "bright"]),
    ("riser", &["transitions", "long", "bright"]),
    ("downlifter", &["transitions", "long", "dark"]),
    ("impact", &["transitions", "dark"]),
    ("reversed crash", &["transitions", "bright"]),
    ("vinyl", &["transitions", "long", "texture"]),
];

/// The drum kit in one recording, and where its pads start (note 36 plays
/// the first). The first call makes the sounds.
pub fn kit() -> (&'static Sample, &'static [u64]) {
    let s = sounds(BAR_SECS);
    (&s.kit, &s.slices)
}

/// A bar's length for the long sounds, when no song says.
const BAR_SECS: f32 = 60.0 / 104.0 * 4.0;

/// Pad `name` of the kit on its own.
pub fn hit(name: &str) -> Sample {
    let s = sounds(BAR_SECS);
    let k = KIT.iter().position(|x| *x == name).expect("kit pad");
    let from = s.slices[k] as usize;
    let to = s.slices.get(k + 1).map_or(s.kit.l.len(), |x| *x as usize);
    Sample { rate: s.kit.rate, l: s.kit.l[from..to].to_vec(), r: s.kit.r[from..to].to_vec() }
}

/// Sample `i` of [`SAMPLES`] on its own. The first call makes the sounds.
pub fn sample(i: usize) -> Sample {
    let s = sounds(BAR_SECS);
    let hit = |pad: &str| {
        let k = KIT.iter().position(|x| *x == pad).expect("kit pad");
        let from = s.slices[k] as usize;
        let to = s.slices.get(k + 1).map_or(s.kit.l.len(), |x| *x as usize);
        Sample { rate: s.kit.rate, l: s.kit.l[from..to].to_vec(), r: s.kit.r[from..to].to_vec() }
    };
    match SAMPLES[i].0 {
        "closed hat" => hit("ch hat"),
        "open hat" => hit("op hat"),
        "riser" => s.riser.clone(),
        "downlifter" => s.downlifter.clone(),
        "impact" => s.impact.clone(),
        "reversed crash" => s.reverse.clone(),
        "vinyl" => s.vinyl.clone(),
        pad => hit(pad),
    }
}

/// The picture of sample `i`.
pub fn sample_overview(i: usize) -> &'static [(f32, f32)] {
    static MADE: [OnceLock<Vec<(f32, f32)>>; SAMPLES.len()] = [const { OnceLock::new() }; SAMPLES.len()];
    MADE[i].get_or_init(|| sat_disk::overview(&sample(i)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_browser_sample_is_heard() {
        for (i, (name, _)) in SAMPLES.iter().enumerate() {
            let s = sample(i);
            assert!(s.l.len() > 1000 && s.l.len() == s.r.len(), "{name}");
            assert!(s.l.iter().fold(0f32, |a, v| a.max(v.abs())) > 0.2, "{name}");
        }
    }

    #[test]
    fn kit_pads_sound_and_fx_are_finite() {
        let s = sounds(BAR_SECS);
        assert_eq!(s.slices.len(), KIT.len());
        assert_eq!((pad("snare"), pad("ch hat"), pad("crash")), (38, 42, 49));
        for (k, w) in s.slices.windows(2).enumerate() {
            let peak = s.kit.l[w[0] as usize..w[1] as usize].iter().fold(0f32, |a, x| a.max(x.abs()));
            assert!(peak > 0.3, "{} is too quiet: {peak}", KIT[k]);
        }
        for x in [&s.riser, &s.downlifter, &s.impact, &s.reverse, &s.vinyl] {
            assert!(x.l.iter().chain(&x.r).all(|v| v.is_finite() && v.abs() <= 1.0));
            assert_eq!(x.l.len(), x.r.len());
        }
        // the riser rises
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
        let n = s.riser.l.len();
        assert!(rms(&s.riser.l[n * 3 / 4..n * 9 / 10]) > rms(&s.riser.l[..n / 4]) * 3.0);
    }
}
