//! Pictures of the sound going past: a scope's wave, a spectrum, the level
//! over the last seconds, the stereo image and a tuner, drawn alike in the
//! panel and the patch.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::OnceLock;

use sat_dsp::fft::{C, Fft, power};
use sat_dsp::pitch::Pitch;
use sat_engine::{WATCH_FRAMES, WATCH_LEVELS, Watch};
use sat_modules::fx;
use sat_theme::{Rgba, Theme};
use vello::kurbo::{BezPath, Point, Rect};

use crate::controls::meter_pos;
use crate::paint::{Align, Painter, TextStyle};

/// Frames a spectrum is worked out from.
pub const FRAMES: usize = 4096;
/// The quietest a spectrum shows, in dB.
const FLOOR: f32 = -84.0;
/// How fast a spectrum falls back, in dB a second.
const FALL: f32 = 30.0;
/// How often a standing wave and a number are taken anew, in seconds.
const PACE: f64 = 0.2;
/// Bands two spectra are held against each other in.
const CLASHES: usize = 96;
/// Bands of the stereo image's widths.
const BANDS: usize = 30;
/// Directions its field is cut into.
const RAYS: usize = 45;

/// What pictures were a moment ago, so that they move no faster than an eye
/// follows. A picture whose signal stands still does too.
#[derive(Debug, Default)]
pub struct Memory {
    kept: HashMap<(u64, u8, usize), (u64, Vec<f32>)>,
    said: HashMap<u64, (u64, String)>,
}

/// The memory as the pictures share it.
pub type Kept = Rc<RefCell<Memory>>;

/// One signal's part of the memory.
#[derive(Clone, Copy)]
pub struct Seen<'a> {
    /// Where its pictures are kept.
    pub mem: &'a RefCell<Memory>,
    /// What it is known by.
    pub key: u64,
    /// Samples of it so far.
    pub at: u64,
    /// Its rate, in Hz.
    pub rate: f64,
}

impl Seen<'_> {
    /// `n` numbers of picture `what`: `next` turns the ones before (none at
    /// first) and the seconds since into the new ones, at most every `pace`
    /// seconds.
    fn keep(&self, what: u8, n: usize, pace: f64, next: impl FnOnce(Option<&[f32]>, f32) -> Vec<f32>) -> Vec<f32> {
        let mut m = self.mem.borrow_mut();
        if m.kept.len() > 256 {
            m.kept.clear();
        }
        let old = m.kept.get(&(self.key, what, n));
        let secs = old.map_or(0.0, |o| self.at.wrapping_sub(o.0) as i64 as f64 / self.rate);
        if let Some((_, v)) = old
            && (0.0..pace.max(1e-9)).contains(&secs)
        {
            return v.clone();
        }
        let old = old.map(|o| &o.1[..]).filter(|_| (0.0..1.0).contains(&secs));
        let v = next(old, secs as f32);
        m.kept.insert((self.key, what, n), (self.at, v.clone()));
        v
    }

    /// `n` numbers of picture `what` that stay however long ago they were
    /// drawn: `next` turns the ones before and the seconds since into the
    /// new ones (`None`: there is nothing to keep yet).
    fn hold(&self, what: u8, n: usize, next: impl FnOnce(Option<&[f32]>, f32) -> Option<Vec<f32>>) -> Vec<f32> {
        let mut m = self.mem.borrow_mut();
        let old = m.kept.get(&(self.key, what, n));
        let secs = old.map_or(0.0, |o| self.at.wrapping_sub(o.0) as i64 as f64 / self.rate);
        if let Some((_, v)) = old
            && (0.0..0.012).contains(&secs)
        {
            return v.clone();
        }
        let v = next(old.map(|o| &o.1[..]).filter(|_| secs >= 0.0), secs as f32).unwrap_or_default();
        m.kept.insert((self.key, what, n), (self.at, v.clone()));
        v
    }

    /// Words that change a few times a second at most.
    pub fn say(&self, words: impl FnOnce() -> String) -> String {
        let mut m = self.mem.borrow_mut();
        if m.said.len() > 256 {
            m.said.clear();
        }
        if let Some((at, s)) = m.said.get(&self.key)
            && (0.0..PACE).contains(&(self.at.wrapping_sub(*at) as i64 as f64 / self.rate))
        {
            return s.clone();
        }
        let s = words();
        m.said.insert(self.key, (self.at, s.clone()));
        s
    }
}

/// The key a module's own picture is remembered under.
pub fn key(module: sat_doc::ModuleId) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    module.hash(&mut h);
    h.finish()
}

/// Moves `old` towards `new`: most of the way within `secs`.
fn ease(old: Option<&[f32]>, new: Vec<f32>, dt: f32, secs: f32) -> Vec<f32> {
    let Some(old) = old else { return new };
    let k = 1.0 - (-dt / secs).exp();
    old.iter().zip(new).map(|(a, b)| a + (b - a) * k).collect()
}

/// One of the signals drawn over each other.
#[derive(Debug, Clone, Copy)]
pub struct Line<'a> {
    /// The sound.
    pub heard: &'a Watch,
    /// What it is turned up or down by before it is drawn (linear).
    pub gain: f32,
    /// Its colour.
    pub col: Rgba,
    /// It is in front.
    pub front: bool,
}

/// Draws what a `kind` of module shows of `heard` in `r`; `key` is its
/// place in `mem`.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    kind: &str,
    heard: Option<&Watch>,
    rate: f64,
    mem: &RefCell<Memory>,
    key: u64,
    r: Rect,
) {
    p.rect(r, th.c.bg_well);
    let seen = Seen { mem, key, at: heard.map_or(0, Watch::written), rate };
    let mono = |n: usize| heard.map(|w| w.last(n).into_iter().map(|(l, r)| (l + r) * 0.5).collect::<Vec<f32>>());
    p.clip(r, |p| match kind {
        fx::SCOPE => {
            scope_grid(p, th, r);
            if let Some(x) = mono(FRAMES * 2) {
                wave(p, seen, &x, th.c.text_strong, r);
            }
        }
        fx::SPECTRUM => spectrum(p, th, seen, mono(FRAMES).as_deref(), th.c.text_strong, true, r),
        fx::STEREO => stereo(p, th, seen, heard, r),
        fx::TUNER => tuner(p, th, seen, mono(FRAMES).as_deref(), r),
        _ => history(p, th, heard, rate, r),
    });
}

fn scope_grid(p: &mut Painter<'_>, th: &Theme, r: Rect) {
    for i in 1..4 {
        p.vline((r.x0 + r.width() * i as f64 / 4.0).round(), r.y0, r.y1, th.c.border_subtle);
    }
    p.hline(r.x0, r.x1, r.center().y.round(), th.c.border_default);
}

/// The lines in the order they are drawn: the one in front last.
fn back_to_front<'a, 'b>(lines: &'b [Line<'a>]) -> impl Iterator<Item = (usize, &'b Line<'a>)> {
    let of = move |front: bool| lines.iter().enumerate().filter(move |(_, l)| l.front == front);
    of(false).chain(of(true))
}

/// How a line is drawn: filled under how much, how wide and how strong.
fn stroke(lines: &[Line<'_>], l: &Line<'_>) -> (f32, f64, f32) {
    match (l.front, lines.iter().any(|l| l.front)) {
        (true, _) => (0.22, 1.8, 1.0),
        (_, true) => (0.0, 1.1, 0.85),
        _ => (0.07, 1.4, 1.0),
    }
}

/// Draws several signals over each other in `r`, as a `kind` of module that
/// takes them does. A conflict in a spectrum fades over `hold` seconds;
/// returns the worst one: the two lines and where, in Hz.
#[allow(clippy::too_many_arguments)]
pub fn compare(
    p: &mut Painter<'_>,
    th: &Theme,
    kind: &str,
    lines: &[Line<'_>],
    rate: f64,
    hold: f64,
    mem: &RefCell<Memory>,
    key: u64,
    r: Rect,
) -> Option<(usize, usize, f64)> {
    p.rect(r, th.c.bg_well);
    // (they are written together)
    let seen = Seen { mem, key, at: lines.first().map_or(0, |l| l.heard.written()), rate };
    let of = |i: usize| Seen { key: key.wrapping_add(i as u64 + 1), ..seen };
    let mono = |l: &Line<'_>, n: usize| l.heard.last(n).into_iter().map(|(a, b)| (a + b) * 0.5).collect::<Vec<f32>>();
    let mut worst = None;
    p.clip(r, |p| match kind {
        fx::SCOPE => {
            scope_grid(p, th, r);
            let x: Vec<Vec<f32>> = lines.iter().map(|l| mono(l, FRAMES * 2)).collect();
            let lead = lines.iter().position(|l| l.front).unwrap_or(0);
            waves(p, seen, &x, lead, lines, r);
        }
        fx::SPECTRUM => {
            let x: Vec<Vec<f32>> = lines.iter().map(|l| mono(l, FRAMES)).collect();
            worst = clashes(p, th, seen, &x, lines, hold, r);
            spectrum_grid(p, th, true, r);
            for (i, l) in back_to_front(lines) {
                let (fill, wide, ink) = stroke(lines, l);
                curve(p, of(i), &x[i], l.gain, l.col, (fill, wide, ink), r);
            }
        }
        _ => {
            history_grid(p, th, rate, r);
            for (_, l) in back_to_front(lines) {
                let (fill, wide, ink) = stroke(lines, l);
                let v = l.heard.history(WATCH_LEVELS);
                if v.iter().all(|v| v.0 <= 0.0) {
                    continue;
                }
                let x = |i: usize| r.x0 + r.width() * i as f64 / (v.len() - 1) as f64;
                let at = |(i, v): (usize, &(f32, f32))| Point::new(x(i), history_y(r, v.0 * l.gain));
                let pts: Vec<Point> = v.iter().enumerate().map(at).collect();
                area(p, &pts, r, l.col.alpha(fill));
                p.polyline(&pts, wide, l.col.alpha(ink));
            }
        }
    });
    worst
}

/// Draws the same stretch of several sounds over each other, as loud as
/// they are beside each other: three cycles of sound `lead`.
fn waves(p: &mut Painter<'_>, seen: Seen<'_>, x: &[Vec<f32>], lead: usize, lines: &[Line<'_>], r: Rect) {
    let cols = r.width().max(2.0) as usize;
    let v = seen.keep(0, cols * 2 * x.len(), PACE, |_, _| {
        let (n, from) = window(&x[lead], seen.rate);
        x.iter().flat_map(|x| columns(x, from, n, cols)).collect()
    });
    let peak = v.chunks(cols * 2).zip(lines).map(|(v, l)| v.iter().fold(0.0f32, |a, v| a.max(v.abs())) * l.gain);
    let full = full_scale(peak.fold(0.0, f32::max));
    for (i, l) in back_to_front(lines) {
        let (_, wide, ink) = stroke(lines, l);
        trace(p, &v[i * cols * 2..(i + 1) * cols * 2], l.gain / full, wide, l.col.alpha(ink), r);
    }
}

/// How much two sounds get in each other's way in each of [`CLASHES`]
/// bands, 0-1, from their levels there in dB: both loud, by what is loud
/// here (`top`), and about as loud as each other. High bands count as much
/// as low ones, which are always louder.
fn clash(a: &[f32], b: &[f32], top: f32) -> Vec<f32> {
    let of = |(i, (a, b)): (usize, (&f32, &f32))| {
        let quiet = a.min(*b) + tilt(i);
        let loud = ((quiet - (top - 30.0)) / 15.0).clamp(0.0, 1.0);
        let alike = (1.0 - ((a - b).abs() - 6.0) / 12.0).clamp(0.0, 1.0);
        // (two that are all but silent are in nobody's way)
        loud * alike * ((a.min(*b) + 66.0) / 6.0).clamp(0.0, 1.0)
    };
    a.iter().zip(b).enumerate().map(of).collect()
}

/// What band `i` is raised by to count as much as the others: 3 dB an
/// octave.
fn tilt(i: usize) -> f32 {
    3.0 * (i as f32 + 0.5) / CLASHES as f32 * 1000f32.log2()
}

/// Lights up the bands where two of the lines get in each other's way at
/// the same moment (with one in front: in its way), and remembers them for
/// `hold` seconds of sound. Returns the worst.
fn clashes(
    p: &mut Painter<'_>,
    th: &Theme,
    seen: Seen<'_>,
    x: &[Vec<f32>],
    lines: &[Line<'_>],
    hold: f64,
    r: Rect,
) -> Option<(usize, usize, f64)> {
    let n = lines.len();
    let pairs: Vec<(usize, usize)> = (0..n).flat_map(|a| (a + 1..n).map(move |b| (a, b))).collect();
    // each pair's bands, and the loudest there was lately
    let v = seen.hold(6, pairs.len() * CLASHES + 1, |old, dt| {
        let now: Vec<Vec<f32>> = (x.iter().zip(lines))
            .map(|(x, l)| levels(x, seen.rate, CLASHES).into_iter().map(|v| v + db(l.gain)).collect())
            .collect();
        let tilted = now.iter().flat_map(|v| v.iter().enumerate().map(|(i, v)| v + tilt(i)));
        let loudest = tilted.fold(f32::MIN, f32::max);
        // once it is quiet, what was there can be read at leisure
        if x.iter().all(|x| x.iter().all(|v| v.abs() < 1e-4)) {
            return old.map(<[f32]>::to_vec);
        }
        let top = old.and_then(|o| o.last()).map_or(loudest, |t| loudest.max(t - dt));
        let up = 1.0 - (-dt.min(0.1) / 0.04).exp();
        let fall = dt / hold.max(0.1) as f32;
        let mut out: Vec<f32> = pairs.iter().flat_map(|(a, b)| clash(&now[*a], &now[*b], top)).collect();
        if let Some(old) = old {
            for (new, old) in out.iter_mut().zip(old) {
                *new = if *new > *old { old + (*new - old) * up } else { new.max(old - fall) };
            }
        }
        out.push(top);
        Some(out)
    });
    let front = lines.iter().position(|l| l.front);
    let told = |(a, b): &(usize, usize)| front.is_none_or(|f| f == *a || f == *b);
    let at = |pair: usize, i: usize| v.get(pair * CLASHES + i).copied().unwrap_or(0.0);
    let mut worst = (0.4, None);
    let mut glow = [0.0f32; CLASHES];
    for (i, most) in glow.iter_mut().enumerate() {
        for (k, (a, b)) in pairs.iter().enumerate().filter(|(_, p)| told(p)) {
            let g = at(k, i);
            *most = most.max(g);
            if g > worst.0 {
                worst = (g, Some([*a as f32, *b as f32, i as f32]));
            }
        }
    }
    // the bands run into each other
    let (x0, strips) = (r.x0.round(), (r.width() / 3.0).ceil() as usize);
    for s in 0..strips {
        let x = x0 + 3.0 * s as f64;
        let at = ((x + 1.5 - r.x0) / r.width() * CLASHES as f64 - 0.5).clamp(0.0, CLASHES as f64 - 1.0);
        let (i, t) = (at as usize, at.fract() as f32);
        let g = glow[i] + (glow[(i + 1).min(CLASHES - 1)] - glow[i]) * t;
        if g > 0.02 {
            p.rect(Rect::new(x, r.y0, x + 3.0, r.y1), th.c.accent_danger.alpha(0.3 * g));
            p.rect(Rect::new(x, r.y1 - 3.0, x + 3.0, r.y1), th.c.accent_danger.alpha(g));
        }
    }
    // named for a while, so that it can be read
    match seen.keep(7, 3 + front.map_or(0, |f| f + 1), 1.0, |_, _| worst.1.map_or(Vec::new(), |w| w.to_vec()))[..] {
        [a, b, i] => Some((a as usize, b as usize, 20.0 * 1000f64.powf((i as f64 + 0.5) / CLASHES as f64))),
        _ => None,
    }
}

/// A gain in dB, down to what no picture shows.
fn db(gain: f32) -> f32 {
    20.0 * gain.max(1e-6).log10()
}

/// Where a wave starts in `x` so that it stands still: the steepest way up
/// through zero that leaves `n` samples after it.
fn trigger(x: &[f32], n: usize) -> usize {
    let room = x.len().saturating_sub(n);
    (1..room)
        .filter(|i| x[i - 1] < 0.0 && x[*i] >= 0.0)
        .max_by(|a, b| (x[*a] - x[a - 1]).total_cmp(&(x[*b] - x[b - 1])))
        .unwrap_or(room)
}

fn pitch() -> &'static Pitch {
    static PITCH: OnceLock<Pitch> = OnceLock::new();
    PITCH.get_or_init(|| Pitch::new(FRAMES))
}

/// Draws `x`, the last of a sound, as a standing wave across `r`: three
/// cycles of it, whatever its pitch.
pub fn wave(p: &mut Painter<'_>, seen: Seen<'_>, x: &[f32], col: Rgba, r: Rect) {
    let cols = r.width().max(2.0) as usize;
    let v = seen.keep(0, cols * 2, PACE, |_, _| {
        let (n, from) = window(x, seen.rate);
        columns(x, from, n, cols)
    });
    let peak = v.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    trace(p, &v, 1.0 / full_scale(peak), 1.3, col, r);
}

/// The stretch of `x` that stands still, near its end: how many samples
/// (three cycles), and where it starts.
fn window(x: &[f32], rate: f64) -> (usize, usize) {
    let cycle = pitch().period(x, rate);
    let n = cycle.map_or(FRAMES / 2, |c| (c * 3.0).round() as usize).clamp(16, FRAMES);
    // one cycle to look for the start in
    let look = cycle.map_or(n, |c| c.ceil() as usize + 1);
    let skip = x.len().saturating_sub(n + look + 1);
    (n, skip + trigger(&x[skip..], n + 1))
}

/// The `n` samples of `x` at `from` over `cols` pixels, two numbers each:
/// the lowest and the highest there.
fn columns(x: &[f32], from: usize, n: usize, cols: usize) -> Vec<f32> {
    let at = |t: f64| {
        let i = (from + t as usize).min(x.len() - 2);
        x[i] + (x[i + 1] - x[i]) * t.fract() as f32
    };
    let step = n as f64 / cols as f64;
    let mut out = Vec::with_capacity(cols * 2);
    for c in 0..cols {
        let (a, b) = (at(c as f64 * step), at((c + 1) as f64 * step));
        let (mut lo, mut hi) = (a.min(b), a.max(b));
        for i in (c as f64 * step) as usize + 1..((c + 1) as f64 * step) as usize {
            let v = x[(from + i).min(x.len() - 1)];
            (lo, hi) = (lo.min(v), hi.max(v));
        }
        // drawn the way it runs
        out.extend(if b >= a { [lo, hi] } else { [hi, lo] });
    }
    out
}

/// The level at the edge of a wave's picture: a quiet one is drawn larger,
/// in steps so that its size stands still.
fn full_scale(peak: f32) -> f32 {
    [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 4.0].into_iter().find(|f| peak <= *f).unwrap_or(peak)
}

/// Draws a wave of [`columns`].
fn trace(p: &mut Painter<'_>, v: &[f32], gain: f32, wide: f64, col: Rgba, r: Rect) {
    let half = r.height() / 2.0 - 4.0;
    let at = |(i, v): (usize, &f32)| Point::new(r.x0 + i as f64 / 2.0, r.center().y - (v * gain) as f64 * half);
    p.polyline(&v.iter().enumerate().map(at).collect::<Vec<_>>(), wide, col);
}

/// The size of each bin of the last [`FRAMES`] of `x`: a full sine is 1.
fn bins(x: impl Iterator<Item = f32>) -> Vec<f32> {
    static PLAN: OnceLock<(Fft, Vec<f32>)> = OnceLock::new();
    let (fft, window) = PLAN.get_or_init(|| {
        let hann = |i: usize| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAMES as f32).cos();
        (Fft::new(FRAMES), (0..FRAMES).map(hann).collect())
    });
    let mut x: Vec<C> = x.zip(window).map(|(x, w)| (x * w, 0.0)).collect();
    x.resize(FRAMES, (0.0, 0.0));
    fft.forward(&mut x);
    // half the frames, and the window's half
    x[..FRAMES / 2].iter().map(|v| power(*v).sqrt() * 4.0 / FRAMES as f32).collect()
}

/// Where `hz` is across a picture from 20 Hz to 20 kHz.
pub fn hz_x(r: Rect, hz: f64) -> f64 {
    r.x0 + r.width() * ((hz / 20.0).log10() / 3.0).clamp(0.0, 1.0)
}

/// The frequency at `x` across it, in Hz.
pub fn x_hz(r: Rect, x: f64) -> f64 {
    20.0 * 1000f64.powf(((x - r.x0) / r.width()).clamp(0.0, 1.0))
}

/// The bin step `i` of `n` from 20 Hz to 20 kHz starts at.
fn bin(i: usize, n: usize, rate: f64) -> f64 {
    20.0 * 1000f64.powf(i as f64 / n as f64) / rate * FRAMES as f64
}

/// The spectrum of the last frames, in dB, one number for each of `cols`
/// steps from 20 Hz to 20 kHz.
fn levels(x: &[f32], rate: f64, cols: usize) -> Vec<f32> {
    let mag = bins(x[x.len().saturating_sub(FRAMES)..].iter().copied());
    (0..cols)
        .map(|i| {
            let (a, b) = (bin(i, cols, rate), bin(i + 1, cols, rate));
            let top = mag.len() - 2;
            let m = if b - a < 1.0 {
                // between two bins down low
                let k = (a as usize).min(top);
                let t = (a - k as f64).clamp(0.0, 1.0) as f32;
                mag[k] + (mag[k + 1] - mag[k]) * t
            } else {
                mag[(a as usize).min(top)..(b as usize).min(top) + 1].iter().copied().fold(0.0, f32::max)
            };
            (20.0 * m.max(1e-6).log10()).max(FLOOR)
        })
        .collect()
}

/// Draws the spectrum of `x`: it rises with the sound and falls back
/// slowly. `scale` writes its numbers.
pub fn spectrum(p: &mut Painter<'_>, th: &Theme, seen: Seen<'_>, x: Option<&[f32]>, col: Rgba, scale: bool, r: Rect) {
    spectrum_grid(p, th, scale, r);
    if let Some(x) = x {
        curve(p, seen, x, 1.0, col, (0.16, 1.3, 1.0), r);
    }
}

/// Where `db` is up `r` in a spectrum.
fn spectrum_y(r: Rect, db: f32) -> f64 {
    r.y0 + 2.0 + (r.height() - 2.0) * (db / FLOOR).clamp(0.0, 1.0) as f64
}

fn spectrum_grid(p: &mut Painter<'_>, th: &Theme, scale: bool, r: Rect) {
    let c = &th.c;
    let small = TextStyle::mono(9.5, c.text_secondary);
    let y = |db: f32| spectrum_y(r, db);
    for db in [-24.0, -48.0, -72.0].into_iter().filter(|_| scale) {
        p.hline(r.x0, r.x1, y(db).round(), c.border_subtle);
        p.text(r.x0 + 4.0, y(db) - 6.0, &format!("{db}"), &small, Align::Left);
    }
    for (hz, name) in [(100.0, "100"), (1000.0, "1k"), (10_000.0, "10k")] {
        let x = hz_x(r, hz).round();
        p.vline(x, r.y0, r.y1, c.border_subtle);
        if scale && x + 24.0 < r.x1 {
            p.text(x + 4.0, r.y0 + 9.0, name, &small, Align::Left);
        }
    }
}

/// Draws the spectrum of `x` turned up by `gain`; `how` is how much is
/// filled under it, how wide the line is and how strong.
fn curve(p: &mut Painter<'_>, seen: Seen<'_>, x: &[f32], gain: f32, col: Rgba, how: (f32, f64, f32), r: Rect) {
    let cols = r.width().max(2.0) as usize;
    let v = seen.keep(1, cols, 0.012, |old, dt| {
        let new = levels(x, seen.rate, cols);
        let up = 1.0 - (-dt / 0.06).exp();
        match old {
            Some(old) => {
                old.iter().zip(new).map(|(a, b)| if b > *a { a + (b - a) * up } else { b.max(a - FALL * dt) }).collect()
            }
            None => new,
        }
    });
    if v.iter().all(|v| *v <= FLOOR) {
        return;
    }
    let more = db(gain);
    let at = |(i, v): (usize, &f32)| Point::new(r.x0 + i as f64, spectrum_y(r, v + more));
    let pts: Vec<Point> = v.iter().enumerate().map(at).collect();
    area(p, &pts, r, col.alpha(how.0));
    p.polyline(&pts, how.1, col.alpha(how.2));
}

/// The note a pitch is nearest, and how many cents above it is.
fn nearest(hz: f64) -> (u8, f64) {
    let note = (69.0 + 12.0 * (hz / 440.0).log2()).clamp(0.0, 127.0);
    (note.round() as u8, (note - note.round()) * 100.0)
}

fn tuner(p: &mut Painter<'_>, th: &Theme, seen: Seen<'_>, x: Option<&[f32]>, r: Rect) {
    let c = &th.c;
    let hz = x.map_or(0.0, |x| {
        let v = seen.keep(2, 1, PACE / 2.0, |old, dt| {
            let new = pitch().period(x, seen.rate).map_or(0.0, |n| (seen.rate / n) as f32);
            // a held note settles, another one shows at once
            match old {
                Some([o]) if new > 0.0 && (new / o).log2().abs() < 0.04 => ease(old, vec![new], dt, 0.2),
                _ => vec![new],
            }
        });
        v[0] as f64
    });
    let (mid, y) = (r.center().x, r.y0 + r.height() * 0.42);
    let half = (r.width() / 2.0 - 16.0).min(160.0);
    let foot = (y + 30.0).min(r.y1 - 22.0);
    for i in -5..=5 {
        let h = if i == 0 { 9.0 } else { 4.0 };
        p.vline(
            (mid + half * i as f64 / 5.0).round(),
            foot - h,
            foot,
            if i == 0 { c.text_strong } else { c.border_strong },
        );
    }
    let (note, cents) = nearest(hz.max(1.0));
    let near = hz > 0.0;
    let name = if near { sat_modules::euclid::note_name(note).to_string() } else { "\u{2013}".into() };
    let ink = if near { c.text_strong } else { c.text_disabled };
    p.text(mid, y, &name, &TextStyle::sans(34.0f64.min(r.height() * 0.4) as f32, ink), Align::Center);
    if near {
        let col = if cents.abs() < 5.0 { c.accent_success } else { c.accent_warning };
        let x = mid + half * cents / 50.0;
        p.rect(Rect::new(x - 1.5, foot - 12.0, x + 1.5, foot + 3.0), col);
        let st = TextStyle::mono(10.5, c.text_secondary);
        p.text(mid, foot + 13.0, &format!("{cents:+.0} cents   {hz:.1} Hz"), &st, Align::Center);
    }
}

/// How alike the two sides of `x` are: 1 the same, 0 unrelated, -1 one the
/// other upside down (which vanishes in mono).
fn agree(x: &[(f32, f32)]) -> f32 {
    let (mut lr, mut l2, mut r2) = (0.0f64, 0.0f64, 0.0f64);
    for (l, r) in x.iter().map(|(l, r)| (*l as f64, *r as f64)) {
        (lr, l2, r2) = (lr + l * r, l2 + l * l, r2 + r * r);
    }
    let size = (l2 * r2).sqrt();
    if size < 1e-9 { if l2 + r2 < 1e-9 { 1.0 } else { 0.0 } } else { (lr / size) as f32 }
}

/// How loud `x` is in each of [`RAYS`] directions, 0-1 over 48 dB: from left
/// out of phase, over left, the middle and right, to right out of phase.
fn field(x: &[(f32, f32)]) -> Vec<f32> {
    let mut sum = [0.0f32; RAYS];
    for (l, r) in x {
        let (mut m, mut s) = ((l + r) * 0.5, (r - l) * 0.5);
        if m < 0.0 {
            (m, s) = (-m, -s);
        }
        let turn = s.atan2(m) / std::f32::consts::PI + 0.5;
        sum[((turn * RAYS as f32) as usize).min(RAYS - 1)] += m * m + s * s;
    }
    let n = x.len().max(1) as f32;
    // a direction shares a little with those beside it
    let near = |i: usize| (sum[i.saturating_sub(1)] + 2.0 * sum[i] + sum[(i + 1).min(RAYS - 1)]) / 4.0;
    (0..RAYS).map(near).map(|e| (1.0 + 10.0 * (e / n * 2.0).max(1e-9).log10() / 48.0).clamp(0.0, 1.0)).collect()
}

/// How wide each of [`BANDS`] bands is: 0 is mono, 1 all in the sides, and
/// less than 0 is a band with nothing in it.
fn widths(x: &[(f32, f32)], rate: f64) -> Vec<f32> {
    let x = &x[x.len().saturating_sub(FRAMES)..];
    let (m, s) = (bins(x.iter().map(|(l, r)| (l + r) * 0.5)), bins(x.iter().map(|(l, r)| (l - r) * 0.5)));
    (0..BANDS)
        .map(|i| {
            let a = (bin(i, BANDS, rate) as usize).min(m.len() - 1);
            let b = (bin(i + 1, BANDS, rate) as usize).clamp(a + 1, m.len());
            let e = |v: &[f32]| v[a..b].iter().map(|v| v * v).sum::<f32>().sqrt();
            let (m, s) = (e(&m), e(&s));
            if m + s < 1e-4 { -1.0 } else { s / (m + s) }
        })
        .collect()
}

/// The stereo image: the field as seen from above, whether the sides agree
/// under it, and with room beside it how wide each part of the spectrum is.
fn stereo(p: &mut Painter<'_>, th: &Theme, seen: Seen<'_>, heard: Option<&Watch>, r: Rect) {
    let c = &th.c;
    let small = TextStyle::mono(9.5, c.text_secondary);
    let x = heard.map(|w| w.last(WATCH_FRAMES / 2)).unwrap_or_default();
    let quiet = x.iter().all(|(l, r)| l.abs().max(r.abs()) < 1e-4);
    let foot = 24.0;
    // the widths take what room is left: beside the field, or over it
    let (side, over) = (r.width() - (r.height() - foot) * 2.0 - 8.0, r.height() - foot - r.width() / 2.0);
    let (left, bands) = if side > 142.0 {
        (Rect::new(r.x0, r.y0, r.x1 - side, r.y1), Some(Rect::new(r.x1 - side + 8.0, r.y0, r.x1, r.y1 - 15.0)))
    } else if over > 64.0 {
        (Rect::new(r.x0, r.y0 + over, r.x1, r.y1), Some(Rect::new(r.x0 + 8.0, r.y0, r.x1 - 8.0, r.y0 + over - 17.0)))
    } else {
        (r, None)
    };
    // the field: straight up is the middle, the lines are left and right
    let at = Point::new(left.center().x, left.y1 - foot);
    let size = (left.width() / 2.0 - 8.0).min(left.height() - foot - 8.0).max(4.0);
    let ray = |turn: f64, len: f64| {
        let a = (turn - 0.5) * std::f64::consts::PI;
        Point::new(at.x + a.sin() * len * size, at.y - a.cos() * len * size)
    };
    let arc = |len: f64| (0..=48).map(|i| ray(i as f64 / 48.0, len)).collect::<Vec<_>>();
    p.polyline(&arc(1.0), 1.0, c.border_default);
    p.polyline(&arc(0.5), 1.0, c.border_subtle);
    p.hline(at.x - size, at.x + size, at.y, c.border_default);
    for (turn, name) in [(0.25, "L"), (0.5, ""), (0.75, "R")] {
        p.line(at, ray(turn, 1.0), 1.0, c.border_subtle);
        p.text(ray(turn, 1.0).x + (turn - 0.5) * 28.0, ray(turn, 1.0).y - 4.0, name, &small, Align::Center);
    }
    if !quiet || heard.is_some() {
        let v = seen.keep(3, RAYS, 0.012, |old, dt| match old {
            // out at once, back slowly
            Some(old) => old.iter().zip(field(&x)).map(|(a, b)| b.max(a - 0.5 * dt)).collect(),
            None => field(&x),
        });
        if v.iter().any(|v| *v > 0.0) {
            let mut path = BezPath::new();
            path.move_to(at);
            for (i, v) in v.iter().enumerate() {
                path.line_to(ray((i as f64 + 0.5) / RAYS as f64, *v as f64));
            }
            path.close_path();
            p.path(&path, c.accent_primary.alpha(0.22));
            p.stroke_path(&path, 1.2, c.text_strong);
        }
    }
    // whether the sides agree
    let same = seen.keep(4, 1, 0.012, |old, dt| if quiet { vec![1.0] } else { ease(old, vec![agree(&x)], dt, 0.3) })[0];
    let bar = Rect::new(left.x0 + 26.0, left.y1 - 9.0, left.x1 - 26.0, left.y1 - 6.0);
    p.rect(bar, th.tint(26));
    p.vline(bar.center().x.round(), bar.y0 - 2.0, bar.y1 + 2.0, c.border_strong);
    p.text(bar.x0 - 6.0, bar.center().y, "-1", &small, Align::Right);
    p.text(bar.x1 + 6.0, bar.center().y, "+1", &small, Align::Left);
    if !quiet {
        let x = bar.x0 + bar.width() * (same as f64 + 1.0) / 2.0;
        let col = if same < 0.0 { c.accent_danger } else { c.accent_success };
        p.rect(Rect::new(bar.center().x.min(x), bar.y0, bar.center().x.max(x), bar.y1), col.alpha(0.6));
        p.rect(Rect::new(x - 1.5, bar.y0 - 3.0, x + 1.5, bar.y1 + 3.0), col);
    }
    // how wide each band is: from the line of mono at the foot
    let Some(g) = bands else { return };
    let v = seen.keep(5, BANDS, 0.012, |old, dt| {
        let new = widths(&x, seen.rate);
        let near = |(a, b): (&f32, f32)| if *a < 0.0 || b < 0.0 { b } else { a + (b - a) * (1.0 - (-dt / 0.3).exp()) };
        old.map(|o| o.iter().zip(new.clone()).map(near).collect()).unwrap_or(new)
    });
    let tall = g.height() > 90.0;
    let y = |w: f64| g.y1 - w * (g.height() - if tall { 18.0 } else { 6.0 });
    p.hline(g.x0, g.x1, y(0.5).round(), c.border_subtle);
    p.hline(g.x0, g.x1, g.y1, c.border_default);
    p.text(g.x0, y(0.5) - 7.0, "wide", &small, Align::Left);
    if tall {
        p.text(g.x0, g.y1 - 7.0, "mono", &small, Align::Left);
        p.text(g.x0, g.y0 + 9.0, "sides only", &small, Align::Left);
    }
    let w = g.width() / BANDS as f64;
    for (i, v) in v.iter().enumerate().filter(|(_, v)| **v >= 0.0 && !quiet) {
        let x = g.x0 + i as f64 * w;
        let col = if *v > 0.5 { c.accent_warning } else { c.accent_primary };
        p.rect(Rect::new(x + 0.5, y(*v as f64).min(g.y1 - 1.5), x + w - 0.5, g.y1), col.alpha(0.55));
    }
    for (hz, name) in [(100.0, "100"), (1000.0, "1k"), (10_000.0, "10k")] {
        p.text(hz_x(g, hz), g.y1 + 8.0, name, &small, Align::Center);
    }
}

/// Fills under a line down to the foot of `r`.
pub fn area(p: &mut Painter<'_>, pts: &[Point], r: Rect, col: Rgba) {
    let (Some(a), Some(b)) = (pts.first(), pts.last()) else { return };
    let mut path = BezPath::new();
    path.move_to((a.x, r.y1));
    for pt in pts {
        path.line_to(*pt);
    }
    path.line_to((b.x, r.y1));
    path.close_path();
    p.path(&path, col);
}

/// Where level `gain` is up `r` in a level history.
fn history_y(r: Rect, gain: f32) -> f64 {
    r.y1 - r.height() * meter_pos(gain)
}

fn history_grid(p: &mut Painter<'_>, th: &Theme, rate: f64, r: Rect) {
    let c = &th.c;
    let small = TextStyle::mono(9.5, c.text_secondary);
    let y = |gain: f32| history_y(r, gain);
    for db in [0, -6, -12, -24] {
        let at = y(10f32.powf(db as f32 / 20.0)).round();
        p.hline(r.x0, r.x1, at, if db == 0 { c.border_strong } else { c.border_subtle });
        p.text(r.x0 + 4.0, at - 6.0, &db.to_string(), &small, Align::Left);
    }
    let secs = (WATCH_LEVELS * sat_engine::WATCH_STEP) as f64 / rate;
    for s in 1..(secs / 2.0) as usize + 1 {
        let x = (r.x1 - r.width() * 2.0 * s as f64 / secs).round();
        p.vline(x, r.y0, r.y1, c.border_subtle);
        p.text(x + 4.0, r.y1 - 8.0, &format!("-{}s", 2 * s), &small, Align::Left);
    }
}

fn history(p: &mut Painter<'_>, th: &Theme, heard: Option<&Watch>, rate: f64, r: Rect) {
    let c = &th.c;
    history_grid(p, th, rate, r);
    let Some(w) = heard else { return };
    let v = w.history(WATCH_LEVELS);
    if v.iter().all(|v| v.0 <= 0.0) {
        return;
    }
    let x = |i: usize| r.x0 + r.width() * i as f64 / (v.len() - 1) as f64;
    let line = |f: fn(&(f32, f32)) -> f32| -> Vec<Point> {
        v.iter().enumerate().map(|(i, v)| Point::new(x(i), history_y(r, f(v)))).collect()
    };
    area(p, &line(|v| v.1), r, c.accent_success.alpha(0.55));
    p.polyline(&line(|v| v.0), 1.2, c.text_strong);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_sine_peaks_near_zero_db_where_it_sounds() {
        let x: Vec<f32> = (0..8192).map(|i| (i as f32 * std::f32::consts::TAU * 1000.0 / 48_000.0).sin()).collect();
        let v = levels(&x, 48_000.0, 300);
        let (i, db) = v.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        assert!(db.abs() < 1.5, "{db}");
        // 1 kHz is where the scale puts it
        let at = (1000.0f64 / 20.0).log10() / 3.0 * 300.0;
        assert!((i as f64 - at).abs() < 3.0, "{i} {at}");
        assert!(v[250] < -60.0);
    }

    #[test]
    fn a_scope_starts_where_the_wave_rises() {
        let x: Vec<f32> = (0..4096).map(|i| (i as f32 * 0.05 + 1.0).sin()).collect();
        let t = trigger(&x, 2048);
        assert!(x[t - 1] < 0.0 && x[t] >= 0.0);
        // silence starts at the end of what there is
        assert_eq!(trigger(&[0.0; 4096], 2048), 2048);
    }

    #[test]
    fn pictures_move_no_faster_than_they_are_read() {
        let mem = RefCell::default();
        let at = |at: u64| Seen { mem: &mem, key: 1, at, rate: 1000.0 };
        let next = |v: f32| move |_: Option<&[f32]>, _: f32| vec![v];
        assert_eq!(at(1000).keep(0, 1, 0.2, next(1.0)), [1.0]);
        assert_eq!(at(1100).keep(0, 1, 0.2, next(2.0)), [1.0]);
        assert_eq!(at(1200).keep(0, 1, 0.2, next(3.0)), [3.0]);
        // another picture, or another signal's start over, is its own
        assert_eq!(at(1200).keep(1, 1, 0.2, next(4.0)), [4.0]);
        assert_eq!(at(10).keep(0, 1, 0.2, next(5.0)), [5.0]);
        assert_eq!(at(1000).say(|| "a".into()), "a");
        assert_eq!((at(1199).say(|| "b".into()), at(1200).say(|| "c".into())), ("a".into(), "c".into()));
    }

    #[test]
    fn the_stereo_image_tells_mono_wide_and_upside_down_apart() {
        let sine = |i: usize, hz: f32| (i as f32 * std::f32::consts::TAU * hz / 48_000.0).sin() * 0.5;
        let of = |f: &dyn Fn(usize) -> (f32, f32)| (0..FRAMES).map(f).collect::<Vec<_>>();
        let loudest = |x: &[(f32, f32)]| {
            let v = field(x);
            (0..RAYS).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap()
        };
        let mono = of(&|i| (sine(i, 200.0), sine(i, 200.0)));
        assert!(agree(&mono) > 0.999 && loudest(&mono) == RAYS / 2);
        let turned = of(&|i| (sine(i, 200.0), -sine(i, 200.0)));
        assert!(agree(&turned) < -0.999);
        let left = of(&|i| (sine(i, 200.0), 0.0));
        assert!((RAYS / 4 - 1..=RAYS / 4 + 1).contains(&loudest(&left)));
        // a mono bass under wide highs
        let both = of(&|i| (sine(i, 100.0) + sine(i, 5000.0), sine(i, 100.0) - sine(i, 5000.0)));
        assert!(agree(&both).abs() < 0.05);
        let w = widths(&both, 48_000.0);
        let band = |hz: f64| ((hz / 20.0).log10() / 3.0 * BANDS as f64) as usize;
        assert!((0.0..0.02).contains(&w[band(100.0)]) && w[band(5000.0)] > 0.98, "{w:?}");
        assert!(widths(&of(&|_| (0.0, 0.0)), 48_000.0).iter().all(|w| *w < 0.0));
    }

    #[test]
    fn two_sounds_clash_where_both_are_loud_at_once() {
        let sine = |hz: f32, g: f32| -> Vec<f32> {
            (0..FRAMES).map(|i| (i as f32 * std::f32::consts::TAU * hz / 48_000.0).sin() * g).collect()
        };
        let of = |x: &[f32]| levels(x, 48_000.0, CLASHES);
        let band = |hz: f64| (hz_x(Rect::new(0.0, 0.0, CLASHES as f64, 1.0), hz)) as usize;
        let (bass, kick) = (of(&sine(60.0, 0.5)), of(&sine(60.0, 0.4)));
        let c = clash(&bass, &kick, 0.0);
        assert!(c[band(60.0)] > 0.5, "{c:?}");
        assert!(c[band(300.0)..].iter().all(|c| *c == 0.0), "{c:?}");
        // one far under the other, somewhere else, or not there is no clash
        for other in [sine(60.0, 0.03), sine(400.0, 0.5), vec![0.0; FRAMES]] {
            assert!(clash(&bass, &of(&other), 0.0).iter().all(|c| *c < 0.05));
        }
        // nor are two silences
        let none = of(&vec![0.0; FRAMES]);
        assert!(clash(&none, &none, FLOOR).iter().all(|c| *c == 0.0));
    }

    #[test]
    fn what_is_held_outlasts_a_pause() {
        let mem = RefCell::default();
        let at = |at: u64| Seen { mem: &mem, key: 1, at, rate: 1000.0 };
        assert!(at(0).hold(0, 1, |_, _| None).is_empty());
        assert_eq!(at(100).hold(0, 1, |_, _| Some(vec![1.0])), [1.0]);
        let later = at(9100).hold(0, 1, |old, dt| Some(vec![old.unwrap()[0] + dt]));
        assert_eq!(later, [10.0]);
    }

    #[test]
    fn a_tuner_names_the_nearest_note() {
        assert_eq!(nearest(440.0), (69, 0.0));
        let (n, c) = nearest(110.0 * 2f64.powf(-0.2 / 12.0));
        assert!(n == 45 && (c + 20.0).abs() < 0.01);
    }
}
