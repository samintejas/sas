//! The bottom panel for an audio clip: its comp drawn large, with fields
//! for gain, fades and crossfade time.
//!
//! Fades are stored in ticks but shown and edited in milliseconds, measured
//! on the clip's first placement.
//!
//! Warping: the warp chip makes the clip follow the project tempo, from the
//! tempo its audio was played at (the bpm field, guessed from the sound's
//! length when warp goes on). The mode button lists the ways to stretch:
//! beats (grains cut at the transients), tones (for one voice), complex
//! (for chords and mixes) and repitch, like a tape. The pitch field shifts
//! the clip without changing its speed. The strip along the waveform's top shows the sound's transients;
//! clicking it pins the audio there (at a transient when one is near), and
//! dragging a pin moves what is heard there onto another beat. A double
//! click removes a pin. "slice" chops the clip at its transients onto a new
//! track: a sampler and a clip of notes playing the slices in place. "to
//! midi" writes down what the audio plays as notes on a new track.

use sat_doc::sat_time::{PPQ, TempoMap, Ticks};
use sat_doc::*;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::arrange::{clip_secs, clip_tick_at};
use crate::paint::{Align, Painter, TextStyle};
use crate::panel::TABS_H;
use crate::piano_roll::{clip_bar, tools_rect};
use crate::time_zoom::TimeZoom;

/// An editable value of an audio clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioField {
    /// Gain in dB.
    Gain,
    /// Fade in, in ms.
    FadeIn,
    /// Fade out, in ms.
    FadeOut,
    /// Crossfade at comp boundaries, in ms.
    Xfade,
    /// The tempo the audio was played at; setting it turns warp on.
    Bpm,
    /// Pitch shift in semitones; setting it turns warp on.
    Pitch,
}

/// A button of the audio clip editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTool {
    /// Warp on or off.
    Warp,
    /// The way it is stretched.
    Mode,
    /// Slice to a new track.
    Slice,
    /// Its notes to a new track.
    Midi,
}

/// What is under a point in the waveform's pin strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaveHit {
    /// Pin `i` of the clip's warp.
    Pin(usize),
    /// A place to pin, at this clip time (on a transient when one is near).
    Ruler(Ticks),
}

/// Height of the pin strip along the waveform's top.
pub const PIN_STRIP: f64 = 22.0;

impl AudioField {
    /// Every field, in panel order.
    pub const ALL: [AudioField; 6] = [
        AudioField::Gain,
        AudioField::FadeIn,
        AudioField::FadeOut,
        AudioField::Xfade,
        AudioField::Bpm,
        AudioField::Pitch,
    ];

    /// `v` as a drag sets it: whole semitones for the pitch unless `fine`.
    pub fn stepped(self, v: f64, fine: bool) -> f64 {
        if self == AudioField::Pitch && !fine { v.round() } else { v }
    }

    /// How far one pixel of vertical drag moves the value.
    pub fn per_px(self) -> f64 {
        match self {
            AudioField::Gain => 0.1,
            AudioField::FadeIn | AudioField::FadeOut => 5.0,
            AudioField::Xfade => 1.0,
            AudioField::Bpm => 0.25,
            AudioField::Pitch => 0.1,
        }
    }

    /// The value a double click resets to.
    pub fn default_value(self) -> f64 {
        match self {
            AudioField::Xfade => 20.0,
            _ => 0.0,
        }
    }

    fn label(self) -> &'static str {
        match self {
            AudioField::Gain => "gain",
            AudioField::FadeIn => "fade in",
            AudioField::FadeOut => "fade out",
            AudioField::Xfade => "xfade",
            AudioField::Bpm => "bpm",
            AudioField::Pitch => "pitch",
        }
    }
}

/// The panel laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioEditLayout {
    /// The fields.
    pub fields: Vec<(AudioField, Rect)>,
    /// The buttons.
    pub tools: Vec<(AudioTool, Rect)>,
    /// The waveform.
    pub wave: Rect,
    /// The clip's length, for placing clip time across the waveform.
    pub len: i64,
    /// The stretch of the clip the waveform shows.
    pub zoom: TimeZoom,
}

impl AudioEditLayout {
    /// The panel in `r` (the whole bottom panel).
    pub fn new(r: Rect) -> AudioEditLayout {
        let cy = tools_rect(r).center().y;
        let mut x = tools_rect(r).x0;
        let mut next = |w: f64| {
            let rect = Rect::new(x, cy - 10.0, x + w, cy + 10.0);
            x += w + 8.0;
            rect
        };
        let (mut fields, mut tools) = (Vec::new(), Vec::new());
        for f in AudioField::ALL {
            // the warp chip sits just before the bpm field it goes with
            if f == AudioField::Bpm {
                tools.push((AudioTool::Warp, next(52.0)));
            }
            let w = match f {
                AudioField::Gain => 116.0,
                AudioField::FadeIn => 118.0,
                AudioField::FadeOut => 124.0,
                AudioField::Xfade => 106.0,
                AudioField::Bpm => 96.0,
                AudioField::Pitch => 112.0,
            };
            fields.push((f, next(w)));
            if f == AudioField::Bpm {
                tools.push((AudioTool::Mode, next(70.0)));
            }
        }
        tools.push((AudioTool::Slice, next(52.0)));
        tools.push((AudioTool::Midi, next(66.0)));
        let wave = Rect::new(r.x0 + 12.0, r.y0 + TABS_H + 8.0, r.x1 - 12.0, r.y1 - 12.0);
        AudioEditLayout { fields, tools, wave, len: 0, zoom: TimeZoom::default() }
    }

    /// The button under `pt`.
    pub fn hit_tool(&self, pt: Point) -> Option<AudioTool> {
        self.tools.iter().find(|(_, r)| r.contains(pt)).map(|(t, _)| *t)
    }

    /// The x of clip time `ct` across the waveform.
    pub fn x_of(&self, ct: f64) -> f64 {
        self.wave.x0 + self.zoom.pos(ct, self.len.max(1) as f64) * self.wave.width()
    }

    /// The clip time at `x` across the waveform.
    pub fn tick_at(&self, x: f64) -> f64 {
        self.zoom.time((x - self.wave.x0) / self.wave.width().max(1.0), self.len.max(1) as f64)
    }

    /// The pin strip along the waveform's top.
    pub fn strip(&self) -> Rect {
        Rect::new(self.wave.x0, self.wave.y0, self.wave.x1, self.wave.y0 + PIN_STRIP)
    }

    /// The field under `pt`.
    pub fn hit(&self, pt: Point) -> Option<AudioField> {
        self.fields.iter().find(|(_, r)| r.contains(pt)).map(|(f, _)| *f)
    }
}

/// The placement fades are measured on: the clip's first, else one at 0.
pub(crate) fn placement(doc: &Document, clip: &Clip) -> Placement {
    doc.placements.values().filter(|p| p.clip == clip.id).min_by_key(|p| p.start).cloned().unwrap_or(Placement {
        id: PlacementId::from_u128(0),
        clip: clip.id,
        start: Ticks::ZERO,
        offset: Ticks::ZERO,
        length: clip.length,
    })
}

/// A field's value (dB or ms).
pub fn value(doc: &Document, clip: ClipId, f: AudioField) -> Option<f64> {
    let c = doc.clips.get(&clip)?;
    let a = c.audio.as_ref()?;
    let tempo = doc.tempo_map().ok()?;
    let p = placement(doc, c);
    let ms = |from: i64, to: i64| (clip_secs(&tempo, &p, to as f64) - clip_secs(&tempo, &p, from as f64)) * 1000.0;
    Some(match f {
        AudioField::Gain => a.gain_db as f64,
        AudioField::FadeIn => ms(0, a.fade_in.0),
        AudioField::FadeOut => ms(c.length.0 - a.fade_out.0, c.length.0),
        AudioField::Xfade => a.xfade_ms as f64,
        AudioField::Bpm => a.warp.as_ref().map_or(tempo.bpm_at(p.start - p.offset), |w| w.bpm as f64),
        AudioField::Pitch => a.warp.as_ref().map_or(0.0, |w| w.pitch as f64),
    })
}

/// The clip's audio with field `f` set to `v` (clamped to what it allows).
pub fn with_value(doc: &Document, clip: ClipId, f: AudioField, v: f64) -> Option<AudioClip> {
    let c = doc.clips.get(&clip)?;
    let mut a = c.audio.clone()?;
    let tempo = doc.tempo_map().ok()?;
    let p = placement(doc, c);
    let len = c.length.0;
    match f {
        AudioField::Gain => a.gain_db = v.clamp(-48.0, 12.0) as f32,
        AudioField::FadeIn => {
            let t = clip_tick_at(&tempo, &p, v.max(0.0) / 1000.0).round() as i64;
            a.fade_in = Ticks(t.clamp(0, len - a.fade_out.0));
        }
        AudioField::FadeOut => {
            let end = clip_secs(&tempo, &p, len as f64);
            let t = clip_tick_at(&tempo, &p, end - v.max(0.0) / 1000.0).round() as i64;
            a.fade_out = Ticks((len - t).clamp(0, len - a.fade_in.0));
        }
        AudioField::Xfade => a.xfade_ms = v.clamp(0.0, 500.0) as f32,
        AudioField::Bpm => {
            let bpm = (v.clamp(20.0, 999.0) * 100.0).round() as f32 / 100.0;
            match &mut a.warp {
                Some(w) => w.bpm = bpm,
                None => a.warp = Some(Warp::at(bpm)),
            }
        }
        AudioField::Pitch => {
            a = with_warp(doc, clip)?;
            let max = Warp::MAX_PITCH as f64;
            if let Some(w) = &mut a.warp {
                w.pitch = ((v.clamp(-max, max) * 100.0).round() / 100.0) as f32;
            }
        }
    }
    Some(a)
}

/// The clip's audio with field `f` back at its default; the bpm goes back
/// to the guess from the sound's length.
pub fn reset(doc: &Document, clip: ClipId, f: AudioField) -> Option<AudioClip> {
    match f {
        AudioField::Bpm => with_value(doc, clip, f, guess(doc, clip)?),
        _ => with_value(doc, clip, f, f.default_value()),
    }
}

/// A tempo for a sound `secs` long: the one that makes it a whole number
/// of bars (1 to 16 of 4/4) nearest `project`, between 60 and 200 bpm.
pub fn guess_bpm(secs: f64, project: f64) -> f64 {
    if secs.is_nan() || secs <= 0.1 {
        return project;
    }
    [1.0, 2.0, 4.0, 8.0, 16.0]
        .iter()
        .map(|bars| 240.0 * bars / secs)
        .filter(|b| (60.0..200.0).contains(b))
        .min_by(|a, b| (a / project).ln().abs().total_cmp(&(b / project).ln().abs()))
        .unwrap_or(project)
}

/// The tempo guess for `clip`: from the length of the take playing at its
/// start, after the take's offset.
pub fn guess(doc: &Document, clip: ClipId) -> Option<f64> {
    let c = doc.clips.get(&clip)?;
    let a = c.audio.as_ref()?;
    let take = a.takes.get(a.take_at(Ticks::ZERO)? as usize)?;
    let f = doc.audio.get(&take.audio)?;
    let secs = f.frames.saturating_sub(take.offset) as f64 / f.rate.max(1) as f64;
    let p = placement(doc, c);
    Some(guess_bpm(secs, doc.tempo_map().ok()?.bpm_at(p.start - p.offset)))
}

/// The clip's audio with warp switched: on at the guessed tempo, or off.
pub fn toggled_warp(doc: &Document, clip: ClipId) -> Option<AudioClip> {
    let mut a = doc.clips.get(&clip)?.audio.clone()?;
    a.warp = match a.warp {
        Some(_) => None,
        None => Some(Warp::at(guess(doc, clip)? as f32)),
    };
    Some(a)
}

/// The clip's audio stretched the way `mode` says (warp turns on at the
/// project tempo if it was off, so nothing moves).
pub fn with_mode(doc: &Document, clip: ClipId, mode: WarpMode) -> Option<AudioClip> {
    let mut a = with_warp(doc, clip)?;
    if let Some(w) = &mut a.warp {
        w.mode = mode;
    }
    Some(a)
}

/// The clip's audio, warped: as it is, or turned on at the tempo it plays
/// at now so that nothing moves.
pub fn with_warp(doc: &Document, clip: ClipId) -> Option<AudioClip> {
    let c = doc.clips.get(&clip)?;
    let mut a = c.audio.clone()?;
    if a.warp.is_none() {
        let p = placement(doc, c);
        a.warp = Some(Warp::at(doc.tempo_map().ok()?.bpm_at(p.start - p.offset) as f32));
    }
    Some(a)
}

/// The clip's audio with a pin at `at` (warp turns on first if off).
pub fn with_pin(doc: &Document, clip: ClipId, at: Ticks) -> Option<AudioClip> {
    let mut a = with_warp(doc, clip)?;
    a.warp = a.warp.map(|w| w.pinned(at));
    Some(a)
}

/// The clip's audio without pin `i`.
pub fn without_pin(doc: &Document, clip: ClipId, i: usize) -> Option<AudioClip> {
    let mut a = doc.clips.get(&clip)?.audio.clone()?;
    let w = a.warp.as_mut()?;
    (i < w.markers.len()).then(|| w.markers.remove(i))?;
    Some(a)
}

/// Transients of the take playing at `clip`'s start, as clip times.
pub fn transients(doc: &Document, clip: ClipId, sounds: &sat_disk::Pool) -> Vec<f64> {
    let Some(c) = doc.clips.get(&clip) else { return Vec::new() };
    let Some(a) = &c.audio else { return Vec::new() };
    let Some(take) = a.take_at(Ticks::ZERO).and_then(|k| a.takes.get(k as usize)) else { return Vec::new() };
    let (Some(on), Some(snd), Ok(tempo)) = (sounds.onsets(take.audio), sounds.get(take.audio), doc.tempo_map()) else {
        return Vec::new();
    };
    let rate = snd.rate as f64;
    on.iter()
        .map(|&f| crate::slice::tick_of_frame(doc, &tempo, c, take, rate, f))
        .filter(|t| (0.0..c.length.0 as f64).contains(t))
        .collect()
}

/// What is under `pt` in the pin strip of layout `l`.
pub fn wave_hit(
    doc: &Document,
    clip: ClipId,
    sounds: &sat_disk::Pool,
    l: &AudioEditLayout,
    pt: Point,
) -> Option<WaveHit> {
    if !l.strip().contains(pt) {
        return None;
    }
    let a = doc.clips.get(&clip)?.audio.as_ref()?;
    if let Some(w) = &a.warp {
        let near = w
            .markers
            .iter()
            .enumerate()
            .map(|(i, m)| (i, (l.x_of(m.tick.0 as f64) - pt.x).abs()))
            .filter(|(_, d)| *d <= 6.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = near {
            return Some(WaveHit::Pin(i));
        }
    }
    let at = transients(doc, clip, sounds)
        .into_iter()
        .filter(|t| (l.x_of(*t) - pt.x).abs() <= 6.0)
        .min_by(|a, b| (l.x_of(*a) - pt.x).abs().total_cmp(&(l.x_of(*b) - pt.x).abs()))
        .unwrap_or_else(|| l.tick_at(pt.x));
    Some(WaveHit::Ruler(Ticks(at.round().max(0.0) as i64)))
}

/// Seconds into a take heard at clip time `ct`: through the clip's warp,
/// or at the sound's own speed on placement `pl`.
pub fn take_secs(tempo: &TempoMap, pl: &Placement, a: &AudioClip, ct: f64) -> f64 {
    match &a.warp {
        Some(w) => w.secs_at_f(ct),
        None => clip_secs(tempo, pl, ct),
    }
}

fn field_text(f: AudioField, v: f64) -> String {
    match f {
        AudioField::Gain => format!("{:+.1} db", v),
        AudioField::Bpm => format!("{:.2}", v),
        AudioField::Pitch if v == 0.0 => "0 st".into(),
        AudioField::Pitch if v.fract() == 0.0 => format!("{v:+.0} st"),
        AudioField::Pitch => format!("{v:+.2} st"),
        _ => format!("{:.0} ms", v),
    }
}

/// Draws the panel for audio clip `clip`, with its sounds from `sounds`;
/// `busy` while stretched audio is still being rendered.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    clip: ClipId,
    zoom: TimeZoom,
    sounds: &sat_disk::Pool,
    busy: bool,
    r: Rect,
) -> Option<AudioEditLayout> {
    let c = &th.c;
    let cl = clip_bar(p, th, doc, Some(clip), None, r)?;
    let a = cl.audio.as_ref()?;
    let tempo = doc.tempo_map().ok()?;
    let mut l = AudioEditLayout::new(r);
    l.len = cl.length.0;
    l.zoom = zoom;
    let warped = a.warp.is_some();
    for (f, fr) in &l.fields {
        p.rect(*fr, c.bg_field);
        let cy = fr.center().y;
        p.text(fr.x0 + 10.0, cy, f.label(), &TextStyle::mono(12.0, c.text_secondary), Align::Left);
        let v = value(doc, clip, *f).unwrap_or(0.0);
        let mode = a.warp.as_ref().map(|w| w.mode);
        let dim = match f {
            AudioField::Bpm => mode.is_none(),
            // a repitched clip has the pitch its speed gives it
            AudioField::Pitch => mode == Some(WarpMode::Repitch) || v == 0.0,
            _ => false,
        };
        let col = if dim { c.text_secondary } else { c.text_max };
        p.text(fr.x1 - 10.0, cy, &field_text(*f, v), &TextStyle::mono(12.0, col), Align::Right);
    }
    for (t, tr) in &l.tools {
        match t {
            AudioTool::Warp => crate::area::button(p, th, *tr, "warp", warped),
            AudioTool::Mode => {
                let mode = a.warp.as_ref().map_or(WarpMode::Stretch, |w| w.mode);
                crate::area::button(p, th, *tr, mode.label(), false)
            }
            AudioTool::Midi => crate::area::button(p, th, *tr, "to midi", false),
            AudioTool::Slice => crate::area::button(p, th, *tr, "slice", false),
        }
    }
    let cy = l.fields[0].1.center().y;
    let secs = a
        .takes
        .iter()
        .filter_map(|t| doc.audio.get(&t.audio))
        .map(|f| f.frames as f64 / f.rate.max(1) as f64)
        .fold(0.0, f64::max);
    let secs = secs.round() as u64;
    let info = format!("{} takes · {}:{:02}", a.takes.len(), secs / 60, secs % 60);
    let info = if busy && warped { "stretching…".into() } else { info };
    let st = TextStyle::mono(12.0, c.text_secondary);
    let right = tools_rect(r).x1 - 6.0;
    if right - info.chars().count() as f64 * 7.3 > l.tools.iter().map(|t| t.1.x1).fold(0.0, f64::max) + 12.0 {
        p.text(right, cy, &info, &st, Align::Right);
    }
    draw_wave(p, th, doc, cl, a, &tempo, sounds, &l);
    draw_pins(p, th, doc, cl, a, sounds, &l);
    Some(l)
}

#[allow(clippy::too_many_arguments)]
fn draw_wave(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    cl: &Clip,
    a: &AudioClip,
    tempo: &TempoMap,
    sounds: &sat_disk::Pool,
    l: &AudioEditLayout,
) {
    let c = &th.c;
    let col = th.track(cl.color.0);
    let pl = placement(doc, cl);
    let len = cl.length.0.max(1) as f64;
    let w = l.wave;
    let x_of = |ct: f64| l.x_of(ct);
    let ct_of = |x: f64| l.tick_at(x);
    p.rect(w, th.c.bg_well);
    p.clip(w, |p| {
        // beats and bars of the clip
        let mut k = 0;
        while (k * PPQ) as f64 <= len {
            let x = x_of((k * PPQ) as f64);
            let bar = k % 4 == 0;
            p.vline(x, w.y0, w.y1, if bar { c.border_default } else { th.tint(8) });
            if bar {
                p.text(
                    x + 5.0,
                    w.y0 + PIN_STRIP + 10.0,
                    &(k / 4 + 1).to_string(),
                    &TextStyle::mono(11.0, c.text_primary),
                    Align::Left,
                );
            }
            k += 1;
        }
        let gain = 10f32.powf(a.gain_db / 20.0);
        let (cy, half) = (w.center().y + 6.0, (w.height() - 32.0) / 2.0);
        let mut x = w.x0;
        while x < w.x1 {
            let (ct0, ct1) = (ct_of(x), ct_of(x + 1.0));
            let take = a.take_at(Ticks(ct0.floor() as i64)).and_then(|i| a.takes.get(i as usize));
            let peak = take.and_then(|t| {
                let ov = sounds.overview(t.audio)?;
                let rate = sounds.get(t.audio)?.rate as f64;
                let f = |ct: f64| t.offset as f64 + take_secs(tempo, &pl, a, ct) * rate;
                Some(sat_disk::overview_range(ov, f(ct0), f(ct1)))
            });
            if let Some((lo, hi)) = peak {
                let (lo, hi) = ((lo * gain).max(-1.0) as f64, (hi * gain).min(1.0) as f64);
                p.rect(Rect::new(x, (cy - hi * half).min(cy - 0.5), x + 1.0, (cy - lo * half).max(cy + 0.5)), col);
            }
            x += 1.0;
        }
        // comp boundaries and take names
        for (k, s) in a.comp.iter().enumerate() {
            let x = x_of(s.start.0 as f64);
            if k > 0 {
                p.vline(x, w.y0 + 20.0, w.y1, c.text_max.alpha(0.6));
            }
            if let Some(t) = a.takes.get(s.take as usize) {
                let tag = Rect::new(x + 4.0, w.y1 - 22.0, x + 60.0, w.y1 - 6.0);
                p.rrect(tag, 3.0, col.mix(th.c.bg_surface, 0.35));
                p.text(tag.x0 + 6.0, tag.center().y, &t.name, &TextStyle::mono(10.5, c.text_max), Align::Left);
            }
        }
        // fades
        let (top, bot) = (w.y0 + 22.0, w.y1 - 1.0);
        let curve = |p: &mut Painter<'_>, a0: Point, b0: Point| {
            let pts: Vec<Point> = (0..=24)
                .map(|k| {
                    let u = k as f64 / 24.0;
                    let g = (u * core::f64::consts::FRAC_PI_2).sin();
                    Point::new(a0.x + (b0.x - a0.x) * u, a0.y + (b0.y - a0.y) * g)
                })
                .collect();
            p.polyline(&pts, 1.5, c.text_max);
        };
        let fin = x_of(a.fade_in.0 as f64);
        let fout = x_of((cl.length.0 - a.fade_out.0) as f64);
        if a.fade_in.0 > 0 {
            curve(p, Point::new(x_of(0.0), bot), Point::new(fin, top));
        }
        if a.fade_out.0 > 0 {
            curve(p, Point::new(x_of(len), bot), Point::new(fout, top));
        }
        for x in [fin, fout] {
            p.rect(Rect::new(x - 4.0, top - 4.0, x + 4.0, top + 4.0), c.text_max);
        }
    });
}

/// The pin strip: transients as ticks, pins as markers with a line down
/// the waveform.
fn draw_pins(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    cl: &Clip,
    a: &AudioClip,
    sounds: &sat_disk::Pool,
    l: &AudioEditLayout,
) {
    let c = &th.c;
    let s = l.strip();
    p.clip(l.wave, |p| {
        p.rect(Rect::new(s.x0, s.y1 - 1.0, s.x1, s.y1), th.tint(14));
        for t in transients(doc, cl.id, sounds) {
            let x = l.x_of(t).round() + 0.5;
            p.vline(x, s.y1 - 6.0, s.y1, c.text_secondary.alpha(0.8));
        }
        let Some(w) = &a.warp else { return };
        let col = th.c.text_max;
        for m in &w.markers {
            let x = l.x_of(m.tick.0 as f64).round() + 0.5;
            p.vline(x, s.y1, l.wave.y1, col.alpha(0.35));
            let mut b = vello::kurbo::BezPath::new();
            b.move_to((x - 5.0, s.y1 - 12.0));
            b.line_to((x + 5.0, s.y1 - 12.0));
            b.line_to((x, s.y1 - 3.0));
            b.close_path();
            p.path(&b, col);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_read_and_write_in_ms_and_db() {
        let d = crate::fixture::fixture();
        let vox = d.doc.clips.values().find(|c| c.name == "vox").unwrap().id;
        // 124 bpm: a sixteenth is about 121 ms
        let fin = value(&d.doc, vox, AudioField::FadeIn).unwrap();
        assert!((fin - 120.97).abs() < 0.1, "{fin}");
        let a = with_value(&d.doc, vox, AudioField::FadeIn, 500.0).unwrap();
        let ms = a.fade_in.0 as f64 / 960.0 * 60_000.0 / 124.0;
        assert!((ms - 500.0).abs() < 1.0, "{ms}");
        let a = with_value(&d.doc, vox, AudioField::Gain, 99.0).unwrap();
        assert_eq!(a.gain_db, 12.0, "clamped");
        let a = with_value(&d.doc, vox, AudioField::Xfade, -5.0).unwrap();
        assert_eq!(a.xfade_ms, 0.0);
        // fades never overlap
        let a = with_value(&d.doc, vox, AudioField::FadeOut, 1e6).unwrap();
        assert_eq!(a.fade_out.0 + a.fade_in.0, d.doc.clips[&vox].length.0);
        let l = AudioEditLayout::new(Rect::new(0.0, 0.0, 1400.0, 300.0));
        assert_eq!(l.hit(l.fields[2].1.center()), Some(AudioField::FadeOut));
        assert_eq!(l.hit(l.wave.center()), None);
    }

    #[test]
    fn tempo_guesses_make_whole_bars() {
        // two bars at 90 bpm last 5.333 s: guessed as 90 near a 124 project
        assert!((guess_bpm(16.0 / 3.0, 124.0) - 90.0).abs() < 1e-9);
        // a bar at 120 in a 128 project
        assert!((guess_bpm(2.0, 128.0) - 120.0).abs() < 1e-9);
        assert_eq!(guess_bpm(0.0, 124.0), 124.0);
    }

    #[test]
    fn warp_turns_on_without_moving_anything_and_pins_come_and_go() {
        let d = crate::fixture::fixture();
        let vox = d.doc.clips.values().find(|c| c.name == "vox").unwrap().id;
        let a = with_warp(&d.doc, vox).unwrap();
        let w = a.warp.clone().unwrap();
        assert_eq!(w.bpm, 124.0, "the project tempo: plays as before");
        // a pin where the strip is clicked, then gone on a double click
        let mut l = AudioEditLayout::new(Rect::new(0.0, 0.0, 1400.0, 300.0));
        l.len = d.doc.clips[&vox].length.0;
        let x = l.x_of(1920.0);
        let pt = Point::new(x, l.wave.y0 + 5.0);
        let Some(WaveHit::Ruler(at)) = wave_hit(&d.doc, vox, &d.sounds, &l, pt) else { panic!("strip") };
        let mut doc = d.doc.clone();
        let mut h = History::new(doc.clone(), 10);
        h.apply("pin", [Op::SetClipAudio { clip: vox, audio: with_pin(&doc, vox, at) }]).unwrap();
        doc = h.doc().clone();
        let w = doc.clips[&vox].audio.as_ref().unwrap().warp.clone().unwrap();
        assert_eq!(w.markers.len(), 2, "the pin and one at the start");
        assert_eq!(wave_hit(&doc, vox, &d.sounds, &l, Point::new(l.x_of(at.0 as f64), pt.y)), Some(WaveHit::Pin(1)));
        assert_eq!(without_pin(&doc, vox, 1).unwrap().warp.unwrap().markers.len(), 1);
        assert_eq!(wave_hit(&doc, vox, &d.sounds, &l, l.wave.center()), None, "only the strip pins");
        // the mode is picked from a list, the pitch is a field; the warp chip switches it off
        assert_eq!(with_mode(&doc, vox, WarpMode::Tones).unwrap().warp.unwrap().mode, WarpMode::Tones);
        let a = with_value(&d.doc, vox, AudioField::Pitch, 99.0).unwrap();
        assert_eq!(a.warp.map(|w| (w.bpm, w.pitch)), Some((124.0, 24.0)), "warp on where it plays, clamped");
        assert_eq!(AudioField::Pitch.stepped(2.7, false), 3.0);
        assert!(toggled_warp(&doc, vox).unwrap().warp.is_none());
    }
}
