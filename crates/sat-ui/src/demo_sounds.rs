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
            let hz = 49.0 + 260.0 * (-t / 0.012).exp() + 60.0 * (-t / 0.05).exp();
            let body = osc.next(Shape::Sine, hz / rate, 0.0) * env(t, 0.38);
            let tick = click.process(noise.sample(), 5200.0, 0.3, rate, Mode::BandPass) * env(t, 0.012);
            let out = ((i as f32 / n as f32 - 0.9) / 0.1).clamp(0.0, 1.0);
            (body * 2.1 + tick * 0.9).tanh() * (1.0 - out)
        })
        .collect()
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

/// The demo song's electronic drums, a sound each.
fn club() -> Vec<(&'static str, Sample)> {
    let rate = RATE;
    let hit = |name, (mut l, mut r): (Vec<f32>, Vec<f32>), peak: f32| {
        normalize(&mut l, &mut r, peak);
        (name, Sample { rate, l, r })
    };
    vec![
        // the kick stays dry, so the low end stays clean
        hit("club kick", (club_kick(rate), club_kick(rate)), 0.95),
        hit("club clap", roomy(clap(rate), 0.35, 0.9, rate), 0.85),
        hit("tight hat", roomy(club_hat(rate, 0.06, 37), 0.05, 0.3, rate), 0.7),
        hit("airy hat", roomy(club_hat(rate, 0.26, 41), 0.12, 0.6, rate), 0.7),
        hit("shaker", roomy(shaker(rate), 0.1, 0.4, rate), 0.7),
        hit("click", roomy(bleep(rate, 1900.0, 1.41, 2.0, 0.6, 0.07), 0.25, 0.8, rate), 0.7),
        hit("blip", roomy(bleep(rate, 620.0, 2.76, 1.6, 0.8, 0.16), 0.25, 0.9, rate), 0.7),
        hit("fm tom", roomy(bleep(rate, 190.0, 1.5, 1.8, 1.0, 0.32), 0.25, 0.9, rate), 0.8),
        hit("zap", roomy(bleep(rate, 3200.0, 0.5, 3.0, 4.0, 0.2), 0.3, 1.2, rate), 0.6),
        hit("club snare", roomy(snare(rate), 0.25, 0.8, rate), 0.8),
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
        let p = 220.0 * 2f32.powf(k);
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

/// The demo's generated sounds: (name, sound), plus the kit's slices.
pub struct Sounds {
    /// The drum kit (all pads in one sound).
    pub kit: Sample,
    /// Where each kit pad starts, in frames.
    pub slices: Vec<u64>,
    /// The demo song's electronic drums: name and sound.
    pub club: Vec<(&'static str, Sample)>,
    /// A 4-bar riser at the demo tempo.
    pub riser: Sample,
    /// A 2-bar downlifter.
    pub downlifter: Sample,
    /// A drop impact.
    pub impact: Sample,
    /// A reversed crash.
    pub reverse: Sample,
    /// A vinyl bed.
    pub vinyl: Sample,
}

/// The sounds, made on first use. `bar` is a bar's length in seconds.
pub fn sounds(bar: f32) -> &'static Sounds {
    static SOUNDS: OnceLock<Sounds> = OnceLock::new();
    SOUNDS.get_or_init(|| {
        let (kit, slices) = make_kit();
        Sounds {
            kit,
            slices,
            club: club(),
            riser: sweep(bar * 4.0, true, 3),
            downlifter: sweep(bar * 2.0, false, 9),
            impact: impact(),
            reverse: reverse_crash(),
            vinyl: vinyl(bar * 4.0),
        }
    })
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
