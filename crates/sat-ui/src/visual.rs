//! Pictures of the sound going past: a scope's wave, a spectrum and the
//! level over the last seconds, drawn alike in the panel and the patch.

use std::sync::OnceLock;

use sat_dsp::fft::{C, Fft, power};
use sat_engine::{WATCH_LEVELS, Watch};
use sat_modules::fx;
use sat_theme::Theme;
use vello::kurbo::{BezPath, Point, Rect};

use crate::controls::meter_pos;
use crate::paint::{Align, Painter, TextStyle};

/// Frames a scope shows.
const SCOPE: usize = 2048;
/// Frames a spectrum is worked out from.
const FRAMES: usize = 4096;
/// The quietest a spectrum shows, in dB.
const FLOOR: f32 = -84.0;

/// Draws what a `kind` of module shows of `heard` in `r`.
pub fn draw(p: &mut Painter<'_>, th: &Theme, kind: &str, heard: Option<&Watch>, rate: f64, r: Rect) {
    p.rect(r, th.c.bg_well);
    p.clip(r, |p| match kind {
        fx::SCOPE => scope(p, th, heard, r),
        fx::SPECTRUM => spectrum(p, th, heard, rate, r),
        _ => history(p, th, heard, rate, r),
    });
}

/// Where a scope starts in `x` so the wave stands still: the steepest way
/// up through zero that leaves `n` frames after it.
fn trigger(x: &[f32], n: usize) -> usize {
    let room = x.len().saturating_sub(n);
    (1..room)
        .filter(|i| x[i - 1] < 0.0 && x[*i] >= 0.0)
        .max_by(|a, b| (x[*a] - x[a - 1]).total_cmp(&(x[*b] - x[b - 1])))
        .unwrap_or(room)
}

fn scope(p: &mut Painter<'_>, th: &Theme, heard: Option<&Watch>, r: Rect) {
    let c = &th.c;
    let mid = r.center().y;
    for i in 1..4 {
        p.vline((r.x0 + r.width() * i as f64 / 4.0).round(), r.y0, r.y1, c.border_subtle);
    }
    p.hline(r.x0, r.x1, mid.round(), c.border_default);
    let Some(w) = heard else { return };
    let mono: Vec<f32> = w.last(SCOPE * 2).into_iter().map(|(l, r)| (l + r) * 0.5).collect();
    wave(p, &mono, SCOPE, c.text_strong, r);
}

/// Draws `shown` samples out of `x` as a standing wave across `r`.
pub fn wave(p: &mut Painter<'_>, x: &[f32], shown: usize, col: sat_theme::Rgba, r: Rect) {
    let n = shown;
    let from = trigger(x, n);
    let shown = &x[from..from + n];
    let half = r.height() / 2.0 - 4.0;
    let y = |v: f32| r.center().y - v.clamp(-1.0, 1.0) as f64 * half;
    // a point or two per pixel: its lowest and highest
    let cols = r.width().max(1.0) as usize;
    let mut pts = Vec::with_capacity(cols * 2);
    for i in 0..cols {
        let (a, b) = (i * n / cols, ((i + 1) * n / cols).clamp(i * n / cols + 1, n));
        let s = &shown[a.min(n - 1)..b];
        let x = r.x0 + i as f64;
        if s.len() < 3 {
            pts.push(Point::new(x, y(s[0])));
            continue;
        }
        let (lo, hi) = s.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        let up = s[s.len() - 1] >= s[0];
        pts.extend([Point::new(x, y(if up { lo } else { hi })), Point::new(x + 0.5, y(if up { hi } else { lo }))]);
    }
    p.polyline(&pts, 1.3, col);
}

/// The spectrum of the last frames, in dB, one number for each of `cols`
/// steps from 20 Hz to 20 kHz.
fn levels(w: &Watch, rate: f64, cols: usize) -> Vec<f32> {
    static PLAN: OnceLock<(Fft, Vec<f32>)> = OnceLock::new();
    let (fft, window) = PLAN.get_or_init(|| {
        let hann = |i: usize| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAMES as f32).cos();
        (Fft::new(FRAMES), (0..FRAMES).map(hann).collect())
    });
    let mut x: Vec<C> = w.last(FRAMES).iter().zip(window).map(|((l, r), w)| ((l + r) * 0.5 * w, 0.0)).collect();
    fft.forward(&mut x);
    // a full sine reads 0 dB: half the frames, and the window's half
    let mag: Vec<f32> = x[..FRAMES / 2].iter().map(|v| power(*v).sqrt() * 4.0 / FRAMES as f32).collect();
    let bin = |i: usize| 20.0 * 1000f64.powf(i as f64 / cols as f64) / rate * FRAMES as f64;
    (0..cols)
        .map(|i| {
            let (a, b) = (bin(i), bin(i + 1));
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

fn spectrum(p: &mut Painter<'_>, th: &Theme, heard: Option<&Watch>, rate: f64, r: Rect) {
    let c = &th.c;
    let small = TextStyle::mono(9.5, c.text_secondary);
    let y = |db: f32| r.y0 + r.height() * (db / FLOOR).clamp(0.0, 1.0) as f64;
    for db in [-24.0, -48.0, -72.0] {
        p.hline(r.x0, r.x1, y(db).round(), c.border_subtle);
        p.text(r.x0 + 4.0, y(db) - 6.0, &format!("{db}"), &small, Align::Left);
    }
    for (hz, name) in [(100.0, "100"), (1000.0, "1k"), (10_000.0, "10k")] {
        let x = (r.x0 + r.width() * (hz / 20.0f64).log10() / 3.0).round();
        p.vline(x, r.y0, r.y1, c.border_subtle);
        p.text(x + 4.0, r.y0 + 9.0, name, &small, Align::Left);
    }
    let Some(w) = heard else { return };
    let cols = r.width().max(2.0) as usize;
    let v = levels(w, rate, cols);
    if v.iter().all(|v| *v <= FLOOR) {
        return;
    }
    let pts: Vec<Point> = v.iter().enumerate().map(|(i, v)| Point::new(r.x0 + i as f64, y(*v))).collect();
    area(p, &pts, r, c.text_strong.alpha(0.16));
    p.polyline(&pts, 1.3, c.text_strong);
}

/// Fills under a line down to the foot of `r`.
fn area(p: &mut Painter<'_>, pts: &[Point], r: Rect, col: sat_theme::Rgba) {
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

fn history(p: &mut Painter<'_>, th: &Theme, heard: Option<&Watch>, rate: f64, r: Rect) {
    let c = &th.c;
    let small = TextStyle::mono(9.5, c.text_secondary);
    let y = |gain: f32| r.y1 - r.height() * meter_pos(gain);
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
    let Some(w) = heard else { return };
    let v = w.history(WATCH_LEVELS);
    if v.iter().all(|v| v.0 <= 0.0) {
        return;
    }
    let x = |i: usize| r.x0 + r.width() * i as f64 / (v.len() - 1) as f64;
    let line = |f: fn(&(f32, f32)) -> f32| -> Vec<Point> {
        v.iter().enumerate().map(|(i, v)| Point::new(x(i), y(f(v)))).collect()
    };
    area(p, &line(|v| v.1), r, c.accent_success.alpha(0.55));
    p.polyline(&line(|v| v.0), 1.2, c.text_strong);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_sine_peaks_near_zero_db_where_it_sounds() {
        let w = Watch::default();
        let x: Vec<f32> = (0..8192).map(|i| (i as f32 * std::f32::consts::TAU * 1000.0 / 48_000.0).sin()).collect();
        w.write(&x, &x);
        let v = levels(&w, 48_000.0, 300);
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
}
