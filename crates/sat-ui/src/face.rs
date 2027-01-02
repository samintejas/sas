//! Module faces: the controls on a module's card. Numbers are rotary knobs,
//! a handful of choices is a row of toggles (waves and filter types drawn as
//! pictures), longer lists are dropdowns, and most modules get a display of
//! what they do to tweak directly (see [`crate::display`]).
//!
//! Each kind has a layout of its own, as wide as it needs, but only two
//! heights: a module with a display is [`FULL`], one of a few knobs is a
//! row of them. The parts are the same on all.

use sat_doc::{Document, Module};
use sat_modules::Unit;
use sat_modules::instrument::{hosts_plugin, plugin_knob};
use sat_modules::notefx::{GROOVE, SCALE};
use sat_modules::shared::SHARE;
use sat_modules::spec::{LEN, SYNC};
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::paint::{Align, Painter, TextStyle};
use crate::patch::{LiveMods, PatchView, PluginViews, owner_color, shown_routes};

/// Height of a row of knobs (label, knob, value).
pub const KNOB_ROW_H: f64 = 58.0;
/// Height of toggles and dropdowns.
pub const SEG_H: f64 = 22.0;
/// Height of the face of a module with a display.
pub const FULL: f64 = 148.0;
/// Width a knob takes, and the most it gets in a wide row.
const CELL: f64 = 46.0;
const CELL_MAX: f64 = 64.0;
/// Space between a display and what is under it.
const GAP: f64 = 6.0;
/// Room for a parameter's name left of named toggles.
const SEG_LABEL_W: f64 = 46.0;
/// A knob's radius.
pub const KNOB_R: f64 = 12.5;
/// Space between a knob and its first modulation ring, and between rings.
const RING_GAP: f64 = 3.5;
/// A modulation ring's width.
const RING_W: f64 = 2.5;
/// A knob's arc: where it starts (7:30) and how far it sweeps.
const ARC_START: f64 = std::f64::consts::PI * 0.75;
const ARC_SWEEP: f64 = std::f64::consts::PI * 1.5;

/// How choices are drawn on toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyphs {
    /// Bare words: what clock a module follows, in its header.
    Words,
    /// Their names.
    Text,
    /// Little waveforms (sine, triangle, saw, square).
    Wave,
    /// Little filter responses (low, band, high pass).
    Filter,
}

/// A display on a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Graph {
    /// An envelope's shape; its corners drag attack, decay, sustain and release.
    Adsr,
    /// A filter's response (mode, cutoff, res).
    Filter,
    /// A three band eq's curve.
    Eq,
    /// A parametric eq's curve over its sound, a point for each band (see
    /// [`crate::eq`]).
    Peq,
    /// A compressor's transfer curve.
    Comp,
    /// A gate's transfer curve.
    Gate,
    /// An oscillator's wave.
    Wave,
    /// A unison stack: each voice's detune, level and side.
    Fan,
    /// An fm operator's wave.
    Fm,
    /// A string pulled at its pick.
    Pluck,
    /// What a wave folder makes of a level.
    Fold,
    /// What a saturator makes of a level.
    Drive,
    /// A wave as a tape plays it back, its wobble drawn larger than it is.
    Tape,
    /// A sine through a bit crusher.
    Crush,
    /// A chorus's delays swaying, left and right.
    Chorus,
    /// The comb a flanger cuts.
    Comb,
    /// The notches a phaser cuts.
    Notches,
    /// The level a tremolo leaves.
    Tremolo,
    /// An lfo's wave.
    Lfo,
    /// An 808's tail, and its pitch at the hit.
    Bass,
    /// A delay's echoes over time.
    Echoes,
    /// A guitar's strings, where they are picked and where they are heard.
    Strings,
    /// The tone of an amplifier and its cabinet.
    Amp,
    /// A reverb's tail over time.
    Tail,
    /// What a convolution answers to a click; dragging shortens its tail.
    Space,
    /// A wavetable's cycles; dragging moves through them.
    Table,
    /// What a multisampler's recordings play, over the keys; dragging moves
    /// their edges (see [`crate::keymap`]).
    Map,
    /// A sampler's sound; dragging moves where notes start and loop.
    Sound,
    /// A granular's sound and the part its grains come from; dragging moves
    /// it, up makes the grains longer.
    Cloud,
    /// A ladder filter's response.
    Ladder,
    /// The formants of a vowel.
    Vowel,
    /// What a wave shaper makes of a level.
    Shape,
    /// The bands of a splitter.
    Bands,
    /// A drawn curve; its points drag up and down.
    Curve,
    /// The notes a source plays in the clip.
    Notes,
    /// A euclid's rings.
    Dial,
    /// A scale on an octave of keys; a click sets the root.
    Keys,
    /// A groove's sixteen steps: how late and how loud each plays.
    Steps,
}

/// What a control is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ctl {
    /// A rotary knob (drag up and down).
    Knob,
    /// A row of toggles, one per choice.
    Seg(Glyphs),
    /// A dropdown of choices.
    Drop,
    /// A display.
    Graph(Graph),
    /// The name of the sound a module plays; a click loads another.
    Load,
    /// The note, tuning, gain and side of a multisampler's picked recording.
    Recording,
    /// Whose setting a module uses, by name; a click opens the list.
    Uses,
    /// An eq's bands: a button for each, and one that adds a band.
    Bands,
    /// Turns the picked one on and off.
    BandOn,
    /// Removes it.
    BandRemove,
}

/// One control on a card: what it is, the parameter it sets (empty for a
/// display) and where it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Control {
    /// What it is.
    pub ctl: Ctl,
    /// The parameter key.
    pub key: &'static str,
    /// Where it is.
    pub rect: Rect,
}

impl Control {
    /// Is it in the card's header (whose settings a module uses, or whose
    /// clock)?
    pub fn in_header(&self) -> bool {
        self.ctl == Ctl::Seg(Glyphs::Words)
    }

    /// A knob's centre.
    pub fn center(&self) -> Point {
        Point::new(self.rect.center().x, self.rect.y0 + 12.0 + KNOB_R + 1.5)
    }

    /// Where a row of toggles' toggles are (named choices leave room for
    /// the parameter's name on the left).
    pub fn toggles(&self) -> Rect {
        match self.ctl {
            Ctl::Seg(Glyphs::Text) if named(self.key) => {
                Rect::new(self.rect.x0 + SEG_LABEL_W, self.rect.y0, self.rect.x1, self.rect.y1)
            }
            _ => self.rect,
        }
    }

    /// The toggle under `pt`, for a row of toggles of `n` choices.
    pub fn choice_at(&self, pt: Point, n: usize) -> usize {
        let r = self.toggles();
        (((pt.x - r.x0) / r.width() * n as f64).floor().max(0.0) as usize).min(n.saturating_sub(1))
    }
}

/// Do these toggles need their parameter's name beside them? (Waves, filter
/// types and colours speak for themselves.)
fn named(key: &str) -> bool {
    matches!(key, "invert" | sat_modules::shared::MOVE)
}

/// Modules with a face: all but drum racks and the ones with nothing to set.
pub fn has_face(kind: &str) -> bool {
    kind != sat_modules::instrument::DRUM_RACK
        && (!sat_modules::params_of(kind).is_empty() || kind == sat_modules::PIANO_ROLL)
}

/// The display a kind has.
pub fn graph_of(kind: &str) -> Option<Graph> {
    use sat_modules::{fx, instrument as ins};
    Some(match kind {
        ins::ADSR => Graph::Adsr,
        ins::FILTER | fx::FX_FILTER => Graph::Filter,
        ins::VCO => Graph::Wave,
        ins::UNISON => Graph::Fan,
        ins::FM_OP => Graph::Fm,
        ins::STRING => Graph::Pluck,
        ins::LADDER => Graph::Ladder,
        ins::VOWEL => Graph::Vowel,
        ins::SHAPER => Graph::Shape,
        ins::BANDS | fx::BAND_SPLIT => Graph::Bands,
        ins::CURVE => Graph::Curve,
        ins::FOLD => Graph::Fold,
        ins::LFO | fx::FX_LFO => Graph::Lfo,
        ins::BASS_808 => Graph::Bass,
        ins::GUITAR => Graph::Strings,
        ins::WAVETABLE => Graph::Table,
        ins::SAMPLER => Graph::Sound,
        ins::MULTI => Graph::Map,
        ins::GRANULAR => Graph::Cloud,
        fx::EQ => Graph::Eq,
        fx::PEQ => Graph::Peq,
        fx::COMP => Graph::Comp,
        fx::GATE => Graph::Gate,
        fx::DRIVE => Graph::Drive,
        fx::AMP => Graph::Amp,
        fx::TAPE => Graph::Tape,
        fx::CRUSH => Graph::Crush,
        fx::CHORUS => Graph::Chorus,
        fx::FLANGER => Graph::Comb,
        fx::PHASER => Graph::Notches,
        fx::TREMOLO => Graph::Tremolo,
        fx::DELAY | fx::FILTER_DELAY => Graph::Echoes,
        fx::REVERB | fx::HALL => Graph::Tail,
        fx::CONVOLUTION => Graph::Space,
        sat_modules::EUCLID => Graph::Dial,
        sat_modules::PIANO_ROLL
        | sat_modules::TURING
        | sat_modules::chords::CHORD_BUILDER
        | sat_modules::notefx::ARP => Graph::Notes,
        _ => return None,
    })
}

/// The parameters a card shows, in order: the generators keep the rest for
/// their editors. A note split shows the ranges of its `n` outputs, a mix the
/// levels of its `n` inputs.
fn shown(kind: &str, n: usize) -> Vec<&'static str> {
    match kind {
        sat_modules::instrument::NOTE_SPLIT | sat_modules::fx::MERGE => {
            let all = sat_modules::params_of(kind).iter().map(|s| s.key);
            all.filter(|k| sat_modules::row_knob(kind, k).is_none_or(|i| i < n)).collect()
        }
        sat_modules::EUCLID => vec!["steps", "hits", "rot", "acc", "note"],
        sat_modules::TURING => vec!["change", "steps", "low", "range", "dens", "gate"],
        sat_modules::chords::CHORD_BUILDER => vec!["voicing", "rhythm", "strum", "octave", "gate", "vel"],
        SCALE | GROOVE | sat_modules::PIANO_ROLL => Vec::new(),
        // its points are on its display
        sat_modules::instrument::CURVE => vec!["shape", LEN],
        // a length takes its rate's or time's place (see [`layout`]), and
        // what a module follows is in its header
        _ => {
            let timed = sat_modules::timed(kind).is_some();
            let shown = |k: &&str| ![SHARE, SYNC].contains(k) && !(timed && *k == LEN);
            sat_modules::params_of(kind).iter().map(|s| s.key).filter(shown).collect()
        }
    }
}

/// A kind's toggles, dropdowns (with the widths they need) and knobs.
struct Parts {
    segs: Vec<(&'static str, Glyphs, f64)>,
    drops: Vec<(&'static str, f64)>,
    knobs: Vec<&'static str>,
    /// Most knobs side by side.
    row: usize,
}

fn parts(kind: &str, n: usize) -> Parts {
    // a note split's ranges stand two to a row
    let row = if kind == sat_modules::instrument::NOTE_SPLIT { 4 } else { 5 };
    let mut out = Parts { segs: Vec::new(), drops: Vec::new(), knobs: Vec::new(), row };
    // (a guitar has three choices side by side)
    let room = if kind == sat_modules::instrument::GUITAR { 8.0 } else { 10.0 };
    let longest = |names: &[&str]| names.iter().map(|n| n.chars().count()).max().unwrap_or(0) as f64;
    for key in shown(kind, n) {
        let Some(s) = sat_modules::spec(kind, key) else { continue };
        match s.unit {
            Unit::Choice(names) if names.len() <= 4 => {
                let n = names.len() as f64;
                if s.key == "wave" && names.iter().all(|n| ["sine", "tri", "saw", "square"].contains(n)) {
                    out.segs.push((s.key, Glyphs::Wave, 25.0 * n));
                } else if names == ["lp", "bp", "hp"] {
                    out.segs.push((s.key, Glyphs::Filter, 25.0 * n));
                } else {
                    let label = if named(s.key) { SEG_LABEL_W } else { 0.0 };
                    out.segs.push((s.key, Glyphs::Text, label + (longest(names) * 5.8 + room) * n));
                }
            }
            Unit::Choice(names) => out.drops.push((s.key, (longest(names) * 6.4 + 24.0).min(104.0))),
            _ => out.knobs.push(s.key),
        }
    }
    out
}

impl Parts {
    /// The width of the toggles and dropdowns left of the knobs, with the
    /// space after them: two dropdowns stand one over the other.
    fn left(&self) -> f64 {
        let segs: f64 = self.segs.iter().map(|s| s.2 + 8.0).sum();
        let drops: f64 = self.drops.chunks(2).map(|c| c.iter().map(|d| d.1).fold(0.0, f64::max) + 8.0).sum();
        segs + drops
    }

    /// The width of the toggles and dropdowns in a row of their own.
    fn flat(&self) -> f64 {
        let w: f64 = self.segs.iter().map(|s| s.2 + 8.0).chain(self.drops.iter().map(|d| d.1 + 8.0)).sum();
        (w - 8.0).max(0.0)
    }

    /// Do the toggles get a row to themselves? (Beside many knobs they
    /// would make the card too wide.)
    fn split(&self) -> bool {
        self.left() > 0.0 && self.left() + self.knobs.len() as f64 * CELL > 300.0
    }

    /// Knobs in a row, and rows of them.
    fn rows(&self, graph: bool) -> (usize, usize) {
        let n = self.knobs.len();
        let rows = if graph || n <= self.row { 1 } else { n.div_ceil(self.row) };
        let per = if self.row < 5 && rows > 1 { self.row } else { n.div_ceil(rows).max(1) };
        (per, rows)
    }
}

/// Toggles and dropdowns from `x0`, in the middle of a knob row at `y`.
fn left_controls(out: &mut Vec<Control>, parts: &Parts, x0: f64, y: f64, h: f64) {
    // two dropdowns stand over each other when there is the height
    let pile = if h > 2.0 * SEG_H { 2 } else { 1 };
    let mut x = x0;
    let mid = y + (h - SEG_H) / 2.0;
    for (key, g, w) in &parts.segs {
        out.push(Control { ctl: Ctl::Seg(*g), key, rect: Rect::new(x, mid, x + w, mid + SEG_H) });
        x += w + 8.0;
    }
    for pair in parts.drops.chunks(pile) {
        let w = pair.iter().map(|d| d.1).fold(0.0, f64::max);
        for (i, (key, _)) in pair.iter().enumerate() {
            let at = if pair.len() == 1 { mid } else { y + (h - 2.0 * SEG_H - 4.0) / 2.0 + (SEG_H + 4.0) * i as f64 };
            out.push(Control { ctl: Ctl::Drop, key, rect: Rect::new(x, at, x + w, at + SEG_H) });
        }
        x += w + 8.0;
    }
}

/// Knobs spread between `x0` and `x1`, or against `x1` when something
/// stands left of them.
fn knob_row(out: &mut Vec<Control>, keys: &[&'static str], x0: f64, x1: f64, y: f64, right: bool) {
    let n = keys.len().max(1) as f64;
    let w = if right { CELL } else { ((x1 - x0) / n).min(CELL_MAX) };
    let left = if right { x1 - w * n } else { (x0 + x1 - w * n) / 2.0 };
    for (i, key) in keys.iter().enumerate() {
        let r = Rect::new(left + w * i as f64, y, left + w * (i + 1) as f64, y + KNOB_ROW_H);
        out.push(Control { ctl: Ctl::Knob, key, rect: r });
    }
}

/// A sound's face: the wave on the left under its name, eight knobs right.
fn sound_face(kind: &str, x0: f64, x1: f64, y: f64) -> Vec<Control> {
    let c = |ctl, key, rect| Control { ctl, key, rect };
    let mid = x0 + SOUND_W;
    let mut out = Vec::new();
    let parts = parts(kind, 0);
    if let Some((choice, _)) = sat_modules::instrument::own_sound(kind) {
        out.push(c(Ctl::Drop, choice, Rect::new(x0, y, x0 + 84.0, y + SEG_H)));
        out.push(c(Ctl::Load, "", Rect::new(x0 + 88.0, y, mid, y + SEG_H)));
        let (graph, seg) = (graph_of(kind).unwrap_or(Graph::Table), parts.segs.first().map(|s| s.0));
        let under = if seg.is_some() { SEG_H + 4.0 } else { 0.0 };
        out.push(c(Ctl::Graph(graph), "", Rect::new(x0, y + SEG_H + 4.0, mid, y + FULL - under)));
        if let Some(key) = seg {
            out.push(c(Ctl::Seg(Glyphs::Text), key, Rect::new(x0, y + FULL - SEG_H, mid, y + FULL)));
        }
    } else {
        out.push(c(Ctl::Load, "", Rect::new(x0, y, mid, y + SEG_H)));
        let (graph, seg) = (graph_of(kind).unwrap_or(Graph::Sound), parts.segs.first().map(|s| s.0));
        let under = if seg.is_some() { SEG_H + 4.0 } else { 0.0 };
        out.push(c(Ctl::Graph(graph), "", Rect::new(x0, y + SEG_H + 4.0, mid, y + FULL - under)));
        if let Some(key) = seg {
            out.push(c(Ctl::Seg(Glyphs::Text), key, Rect::new(x0, y + FULL - SEG_H, mid, y + FULL)));
        }
    }
    let (first, step) = (y + 6.0, FULL - KNOB_ROW_H - 10.0);
    for (i, row) in parts.knobs.chunks(parts.knobs.len().div_ceil(2)).enumerate() {
        knob_row(&mut out, row, mid + 8.0, x1, first + step * i as f64, false);
    }
    out
}

/// A multisampler's face: its recordings over the keys under its name, with
/// the values of the picked one, and its knobs right.
fn multi_face(x0: f64, x1: f64, y: f64) -> Vec<Control> {
    let c = |ctl, key, rect| Control { ctl, key, rect };
    let (mid, y1) = (x0 + MAP_W, y + FULL);
    let mut out = vec![
        c(Ctl::Load, "", Rect::new(x0, y, mid, y + SEG_H)),
        c(Ctl::Graph(Graph::Map), "", Rect::new(x0, y + SEG_H + 4.0, mid, y1 - SEG_H - 4.0)),
        c(Ctl::Recording, "", Rect::new(x0, y1 - SEG_H, mid, y1)),
    ];
    let right = mid + 8.0;
    out.push(c(Ctl::Seg(Glyphs::Text), "by", Rect::new(right, y, right + 106.0, y + SEG_H)));
    out.push(c(Ctl::Drop, "takes", Rect::new(right + 110.0, y, x1, y + SEG_H)));
    let low = y1 - KNOB_ROW_H;
    knob_row(&mut out, &["level", "tune", "attack", "release"], right, x1, low - KNOB_ROW_H - 2.0, false);
    knob_row(&mut out, &["vel", "blend", "dynamics", "voices"], right, x1, low, false);
    out
}

/// Width of a multisampler's map.
const MAP_W: f64 = 252.0;

/// Width of a sound's wave.
const SOUND_W: f64 = 208.0;

/// A euclid's face: its rings, then the notes they play over the knobs of
/// the first ring.
fn euclid_face(x0: f64, x1: f64, y: f64) -> Vec<Control> {
    let g = |g, r| Control { ctl: Ctl::Graph(g), key: "", rect: r };
    let mid = x0 + FULL + GAP;
    let top = FULL - KNOB_ROW_H - GAP;
    let mut out =
        vec![g(Graph::Dial, Rect::new(x0, y, x0 + FULL, y + FULL)), g(Graph::Notes, Rect::new(mid, y, x1, y + top))];
    knob_row(&mut out, &shown(sat_modules::EUCLID, 0), mid, x1, y + top + GAP, false);
    out
}

/// Knobs in a row of a guitar, and the height of its strings.
const GUITAR_ROW: usize = 7;
const STRINGS_H: f64 = 66.0;

/// A guitar's face: its strings, what it is and how it is played, then two
/// rows of knobs.
fn guitar_face(x0: f64, x1: f64, y: f64) -> Vec<Control> {
    use sat_modules::instrument::GUITAR;
    let parts = parts(GUITAR, 0);
    let mut out = vec![Control { ctl: Ctl::Graph(Graph::Strings), key: "", rect: Rect::new(x0, y, x1, y + STRINGS_H) }];
    let y = y + STRINGS_H + GAP;
    left_controls(&mut out, &parts, x0, y, SEG_H);
    for (i, row) in parts.knobs.chunks(GUITAR_ROW).enumerate() {
        let w = (x1 - x0) / GUITAR_ROW as f64 * row.len() as f64;
        knob_row(&mut out, row, x0, x0 + w, y + SEG_H + GAP + KNOB_ROW_H * i as f64, false);
    }
    out
}

/// An lfo's face, one row high: its wave over the toggles, then its knobs.
fn lfo_face(x0: f64, x1: f64, y: f64) -> Vec<Control> {
    let w = 100.0;
    let mut out = vec![
        Control { ctl: Ctl::Graph(Graph::Lfo), key: "", rect: Rect::new(x0, y, x0 + w, y + 33.0) },
        Control {
            ctl: Ctl::Seg(Glyphs::Wave),
            key: "wave",
            rect: Rect::new(x0, y + KNOB_ROW_H - SEG_H, x0 + w, y + KNOB_ROW_H),
        },
    ];
    knob_row(&mut out, &["rate", "depth"], x0 + w + 8.0, x1, y, false);
    out
}

/// A groove's preset dropdown (it sets every value, so it is no parameter).
pub const PRESET: &str = "preset";
/// Height of a scale's keys and of a groove's steps.
const KEYS_H: f64 = 66.0;
const STEPS_H: f64 = 96.0;

/// Whose setting a module uses (the song's, a named one or its own), or whose
/// clock, for its header.
pub fn share(kind: &str, header: Rect) -> Option<Control> {
    let key = [SHARE, SYNC].into_iter().find(|k| sat_modules::spec(kind, k).is_some())?;
    let w = if key == SHARE { 86.0 } else { 33.0 * choices_of(kind, key).len() as f64 };
    // the switch of an effect is further right
    let rect = Rect::new(header.x1 - 30.0 - w, header.y0 + 3.0, header.x1 - 30.0, header.y1 - 3.0);
    let ctl = if key == SHARE { Ctl::Uses } else { Ctl::Seg(Glyphs::Words) };
    Some(Control { ctl, key, rect })
}

/// The controls of a scale: its keys, the root and scale by name, whether
/// written notes move with it, and how far along it notes go.
fn scale_face(x0: f64, x1: f64, y: f64) -> Vec<Control> {
    let c = |ctl, key, rect| Control { ctl, key, rect };
    let y1 = y + KEYS_H + 6.0;
    let right = x1 - 46.0;
    vec![
        c(Ctl::Graph(Graph::Keys), "", Rect::new(x0, y, x1, y + KEYS_H)),
        c(Ctl::Drop, "root", Rect::new(x0, y1, x0 + 40.0, y1 + 22.0)),
        c(Ctl::Drop, "scale", Rect::new(x0 + 44.0, y1, right - 4.0, y1 + 22.0)),
        c(Ctl::Seg(Glyphs::Text), sat_modules::shared::MOVE, Rect::new(x0, y1 + 29.0, right - 4.0, y1 + 51.0)),
        c(Ctl::Knob, "shift", Rect::new(right, y1 - 3.0, x1, y1 - 3.0 + KNOB_ROW_H)),
    ]
}

/// The controls of a groove: its steps, its name and its knobs.
fn groove_face(x0: f64, x1: f64, y: f64) -> Vec<Control> {
    let y1 = y + STEPS_H + 4.0;
    let mut out = vec![
        Control { ctl: Ctl::Graph(Graph::Steps), key: "", rect: Rect::new(x0, y, x1, y + STEPS_H) },
        Control { ctl: Ctl::Drop, key: PRESET, rect: Rect::new(x0, y1 + 16.0, x0 + 106.0, y1 + 38.0) },
    ];
    let w = 47.0;
    let left = x1 - w * sat_modules::groove::KNOBS.len() as f64;
    for (i, k) in sat_modules::groove::KNOBS.iter().enumerate() {
        let r = Rect::new(left + w * i as f64, y1, left + w * (i + 1) as f64, y1 + KNOB_ROW_H);
        out.push(Control { ctl: Ctl::Knob, key: k.key, rect: r });
    }
    out
}

/// The width of `m`'s face.
pub fn width(m: &Module) -> f64 {
    width_of(&m.kind, count(m))
}

/// How many plugin knobs, note split outputs or mix inputs `m` has.
fn count(m: &Module) -> usize {
    sat_modules::counted(m).unwrap_or(m.plugin_knobs.len())
}

fn width_of(kind: &str, n: usize) -> f64 {
    use sat_modules::instrument as ins;
    match kind {
        _ if hosts_plugin(kind) => return PLUGIN_CELL * PLUGIN_ROW as f64,
        SCALE => return 184.0,
        GROOVE => return 352.0,
        ins::MULTI => return MAP_W + 8.0 + CELL * 4.0,
        ins::WAVETABLE | sat_modules::fx::CONVOLUTION => return SOUND_W + 8.0 + CELL * 4.0,
        ins::SAMPLER | ins::GRANULAR => return SOUND_W + 8.0 + CELL * 5.0,
        ins::GUITAR => return parts(kind, n).flat().max(CELL * GUITAR_ROW as f64),
        ins::LFO | sat_modules::fx::FX_LFO => return 108.0 + CELL * 2.0,
        sat_modules::EUCLID => return FULL + GAP + CELL * 5.0,
        sat_modules::PIANO_ROLL => return 232.0,
        sat_modules::fx::PEQ => return crate::eq::WIDTH,
        _ => {}
    }
    let p = parts(kind, n);
    let graph = graph_of(kind).is_some();
    let knobs = p.rows(graph).0 as f64 * if p.knobs.is_empty() { 0.0 } else { CELL };
    let w = if p.split() || p.knobs.is_empty() { p.flat().max(knobs) } else { p.left() + knobs };
    // a switch in the header needs room beside the name
    let header = share(kind, Rect::ZERO).map_or(0.0, |c| c.rect.width() + 112.0);
    w.max(if graph { 208.0 } else { 64.0 }).max(header)
}

/// The height of `m`'s face.
pub fn height(m: &Module) -> f64 {
    height_of(&m.kind, count(m))
}

/// The height of a face of `kind`, with `n` knobs for a plugin or outputs for
/// a note split.
fn height_of(kind: &str, n: usize) -> f64 {
    match kind {
        _ if hosts_plugin(kind) => {
            return plugin_keys(kind, n).len().div_ceil(PLUGIN_ROW) as f64 * KNOB_ROW_H + 6.0;
        }
        SCALE => return KEYS_H + 66.0,
        GROOVE => return STEPS_H + KNOB_ROW_H + 8.0,
        sat_modules::fx::PEQ => return crate::eq::HEIGHT,
        sat_modules::instrument::GUITAR => return STRINGS_H + SEG_H + 2.0 * (GAP + KNOB_ROW_H) + 6.0,
        sat_modules::instrument::LFO | sat_modules::fx::FX_LFO => return KNOB_ROW_H + 6.0,
        _ => {}
    }
    if graph_of(kind).is_some() {
        return FULL + 4.0;
    }
    let p = parts(kind, n);
    let rows = if p.knobs.is_empty() { 0 } else { p.rows(false).1 };
    let split = if p.split() || rows == 0 { SEG_H + GAP } else { 0.0 };
    rows as f64 * KNOB_ROW_H + split + 6.0
}

/// Lays `m`'s face out between `x0` and `x1`, from `y`.
pub fn layout(m: &Module, x0: f64, x1: f64, y: f64) -> Vec<Control> {
    let mut out = layout_of(&m.kind, count(m), x0, x1, y);
    if sat_modules::synced(m) {
        let timed = sat_modules::timed(&m.kind);
        for c in out.iter_mut().filter(|c| Some(c.key) == timed) {
            c.key = LEN;
        }
    }
    out
}

/// A plugin's knobs, those that turn something, in rows of four.
const PLUGIN_ROW: usize = 4;
const PLUGIN_CELL: f64 = 58.0;

fn plugin_keys(kind: &str, n: usize) -> Vec<&'static str> {
    let keys = sat_modules::params_of(kind).iter().map(|s| s.key);
    keys.filter(|k| *k != sat_modules::fx::BYPASS && plugin_knob(k).is_none_or(|i| i < n)).collect()
}

fn plugin_face(kind: &str, n: usize, x0: f64, y: f64) -> Vec<Control> {
    let place = |(i, key): (usize, &'static str)| {
        let (x, y) = (x0 + PLUGIN_CELL * (i % PLUGIN_ROW) as f64, y + KNOB_ROW_H * (i / PLUGIN_ROW) as f64);
        Control { ctl: Ctl::Knob, key, rect: Rect::new(x, y, x + PLUGIN_CELL, y + KNOB_ROW_H) }
    };
    plugin_keys(kind, n).into_iter().enumerate().map(place).collect()
}

fn layout_of(kind: &str, n: usize, x0: f64, x1: f64, y: f64) -> Vec<Control> {
    use sat_modules::instrument as ins;
    let y = y + 4.0;
    match kind {
        _ if hosts_plugin(kind) => return plugin_face(kind, n, x0, y),
        SCALE => return scale_face(x0, x1, y),
        GROOVE => return groove_face(x0, x1, y),
        ins::MULTI => return multi_face(x0, x1, y),
        ins::WAVETABLE | ins::SAMPLER | ins::GRANULAR | sat_modules::fx::CONVOLUTION => {
            return sound_face(kind, x0, x1, y);
        }
        ins::LFO | sat_modules::fx::FX_LFO => return lfo_face(x0, x1, y),
        ins::GUITAR => return guitar_face(x0, x1, y),
        sat_modules::EUCLID => return euclid_face(x0, x1, y),
        sat_modules::fx::PEQ => return crate::eq::face(x0, x1, y),
        _ => {}
    }
    let mut out = Vec::new();
    let parts = parts(kind, n);
    let graph = graph_of(kind);
    let (per, rows) = parts.rows(graph.is_some());
    let bare = parts.knobs.is_empty() && parts.left() == 0.0;
    // toggles on a row of their own stand over the knobs
    let own_row = parts.split() || parts.knobs.is_empty() && parts.left() > 0.0;
    let mut at = y;
    if let Some(g) = graph {
        let under = if bare { 0.0 } else { KNOB_ROW_H + GAP + if own_row { SEG_H + GAP } else { 0.0 } };
        out.push(Control { ctl: Ctl::Graph(g), key: "", rect: Rect::new(x0, y, x1, y + FULL - under) });
        at += FULL - under + GAP;
    }
    if own_row {
        left_controls(&mut out, &parts, x0, at, SEG_H);
        at += SEG_H + GAP;
    } else {
        left_controls(&mut out, &parts, x0, at, KNOB_ROW_H * rows as f64);
    }
    let beside = !own_row && parts.left() > 0.0;
    let kx = if beside { x0 + parts.left() } else { x0 };
    for (i, row) in parts.knobs.chunks(per).enumerate() {
        knob_row(&mut out, row, kx, x1, at + KNOB_ROW_H * i as f64, beside);
    }
    out
}

/// A parameter's value (macros applied).
pub(crate) fn value(doc: &Document, m: &Module, key: &str) -> f32 {
    let def = sat_modules::spec(&m.kind, key).map_or(0.0, |s| s.default);
    sat_modules::macros::value(doc, m.id, key).unwrap_or(def)
}

pub(crate) fn pos(doc: &Document, m: &Module, key: &str) -> f64 {
    sat_modules::spec(&m.kind, key).map_or(0.0, |s| s.pos(value(doc, m, key))) as f64
}

/// Where a knob's ring `i` is.
pub fn ring_r(i: usize) -> f64 {
    KNOB_R + RING_GAP + (RING_GAP + RING_W) * i as f64
}

/// The modulation ring of a knob under `pt`, if any: its index.
pub fn ring_at(c: &Control, rings: usize, pt: Point) -> Option<usize> {
    let d = (pt - c.center()).hypot();
    (0..rings).find(|i| (d - ring_r(*i)).abs() <= RING_W / 2.0 + 1.5)
}

/// An angle on a knob's arc, for position `p` (0–1).
fn angle(p: f64) -> f64 {
    ARC_START + ARC_SWEEP * p.clamp(0.0, 1.0)
}

fn on_arc(c: Point, r: f64, p: f64) -> Point {
    let a = angle(p);
    Point::new(c.x + r * a.cos(), c.y + r * a.sin())
}

/// What a face needs to draw.
pub struct Ctx<'a> {
    /// The project.
    pub doc: &'a Document,
    /// The grid view (selection and hover decide which rings show).
    pub view: &'a PatchView,
    /// Live knob positions.
    pub live: &'a LiveMods,
    /// What hosted plugins say.
    pub plugins: &'a PluginViews,
    /// The zone's macro colour, for macro-bound knobs.
    pub macro_color: Rgba,
}

/// Marks control `key` of `m`, in `r`, as moved by a signal (if one does):
/// a dot in its first source's colour. Of a knob in the middle of `r` also
/// where it is now, and of choices the one it is at.
pub fn mod_mark(p: &mut Painter<'_>, th: &Theme, doc: &Document, live: &LiveMods, m: &Module, key: &str, r: Rect) {
    let Some(first) = doc.routes_to(m.id, key).next() else { return };
    let col = owner_color(th, first.from.module);
    let now = live.get(&(m.id, key.to_string())).and_then(|v| v.first()).map(|v| *v as f64);
    let Some(spec) = sat_modules::spec(&m.kind, key) else { return };
    match spec.unit {
        Unit::Choice(names) => {
            p.circle(Point::new(r.x1 - 1.0, r.y0 + 1.0), 2.0, col);
            if let Some(v) = now {
                // a line under the choice it is at, or along a dropdown
                let n = names.len().max(1) as f64;
                let (a, w) = (spec.at(v) as f64 / n, r.width() / n);
                let x = r.x0 + r.width() * a;
                p.rect(Rect::new(x, r.y1 - 1.5, x + w.max(3.0), r.y1), col);
            }
        }
        _ => {
            let c = r.center();
            p.circle(Point::new(c.x + 15.0, c.y - 11.0), 2.0, col);
            if let Some(v) = now {
                p.circle(on_arc(c, ring_r(0), v), 2.2, col);
            }
        }
    }
}

/// Draws a module's face.
pub fn draw(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, controls: &[Control]) {
    for c in controls {
        match c.ctl {
            Ctl::Knob => draw_knob(p, th, cx, m, c),
            Ctl::Seg(g) => {
                draw_seg(p, th, cx.doc, m, c, g);
                mod_mark(p, th, cx.doc, cx.live, m, c.key, c.toggles());
            }
            Ctl::Drop => {
                draw_drop(p, th, cx.doc, m, c);
                mod_mark(p, th, cx.doc, cx.live, m, c.key, c.rect);
            }
            Ctl::Uses => draw_uses(p, th, cx.doc, m, c.rect),
            Ctl::Graph(Graph::Keys) => draw_keys(p, th, cx.doc, m, c.rect),
            Ctl::Graph(Graph::Steps) => draw_steps(p, th, cx.doc, m, c.rect),
            // the patch draws these: they show a clip, or a sound
            Ctl::Graph(Graph::Notes | Graph::Dial | Graph::Sound | Graph::Cloud | Graph::Table | Graph::Space)
            | Ctl::Load => {}
            Ctl::Graph(Graph::Map) => crate::keymap::draw(p, th, cx, m, c.rect),
            Ctl::Bands => crate::eq::draw_chips(p, th, cx, m, c.rect),
            Ctl::BandOn | Ctl::BandRemove => crate::eq::draw_button(p, th, cx, m, c),
            Ctl::Recording => crate::keymap::draw_values(p, th, cx, m, c.rect),
            Ctl::Graph(g) => crate::display::draw(p, th, cx, m, c.rect, g),
        }
    }
}

fn draw_knob(p: &mut Painter<'_>, th: &Theme, cx: &Ctx<'_>, m: &Module, k: &Control) {
    let c = &th.c;
    let Some(spec) = sat_modules::spec(&m.kind, k.key) else { return };
    let v = value(cx.doc, m, k.key);
    let at = spec.pos(v);
    let ctr = k.center();
    let bound = sat_modules::macros::bound(cx.doc, m.id, k.key).is_some();
    let hot = cx.view.knob.is_some_and(|(mm, kk)| mm == m.id && kk == k.key);
    // label over the knob
    let label = TextStyle::mono(9.0, if hot { c.text_strong } else { c.text_secondary });
    let room = k.rect.width() - 5.0;
    let plugged = plugin_knob(k.key).filter(|_| hosts_plugin(&m.kind));
    if plugged.is_some() {
        // the plugin's own name for it, as much as there is room for
        p.text_mid(ctr.x, k.rect.y0 + 6.0, sat_modules::param_label(m, k.key), &label, room);
    } else {
        let name = if spec.label.len() > 8 { spec.label.replace(' ', "") } else { spec.label.to_string() };
        p.text(ctr.x, k.rect.y0 + 6.0, &name, &label, Align::Center);
    }
    // body, track, then the value arc (from the middle for centred values)
    p.circle(ctr, KNOB_R - 3.5, th.grey(0x20));
    p.circle_stroke(ctr, KNOB_R - 3.5, 1.0, th.tint(22));
    p.arc(ctr, KNOB_R, ARC_START, ARC_SWEEP, 2.5, th.tint(26));
    let centred = spec.min < 0.0 && spec.max > 0.0;
    let from = if centred { 0.5 } else { 0.0 };
    let col = if bound { cx.macro_color } else { c.text_strong };
    p.arc(ctr, KNOB_R, angle(from), ARC_SWEEP * (at - from), 2.5, col);
    // the pointer
    p.line(on_arc(ctr, 2.5, at), on_arc(ctr, KNOB_R - 5.0, at), 2.0, c.text_max);
    // modulation: one ring when it shows (the selected source's span, or
    // all sources' together), one live dot; a small dot at rest
    let mut live_pos = None;
    let all: Vec<_> = cx.doc.routes_to(m.id, k.key).collect();
    if let Some(first) = all.first() {
        let shown = shown_routes(cx.doc, cx.view, m.id, k.key);
        let own = shown.iter().find(|(_, r)| cx.view.selected == Some(r.from.module));
        let routes: Vec<_> = match own {
            Some((_, r)) => vec![*r],
            None => shown.iter().map(|(_, r)| *r).collect(),
        };
        if routes.is_empty() {
            p.circle(Point::new(ctr.x + KNOB_R + 3.0, ctr.y - KNOB_R + 1.0), 2.0, owner_color(th, first.from.module));
        } else {
            // how far the sources together can push the knob down and up
            let (mut lo, mut hi) = (0.0f64, 0.0f64);
            for r in &routes {
                let d = r.depth as f64;
                if crate::patch::bipolar(cx.doc, r) {
                    lo -= d.abs();
                    hi += d.abs();
                } else if d < 0.0 {
                    lo += d;
                } else {
                    hi += d;
                }
            }
            let col = owner_color(th, routes[0].from.module);
            let rr = ring_r(0);
            let (a, z) = ((at + lo).clamp(0.0, 1.0), (at + hi).clamp(0.0, 1.0));
            p.arc(ctr, rr, angle(a), ARC_SWEEP * (z - a).max(0.01), RING_W, col.alpha(0.85));
            if let Some(v) = cx.live.get(&(m.id, k.key.to_string())).and_then(|v| v.first()) {
                p.circle(on_arc(ctr, rr, *v as f64), 2.2, c.text_max);
                live_pos = Some((*v, col));
            }
        }
    }
    // value under the knob (live while modulated and shown)
    let (shown_v, vcol) = match live_pos {
        Some((pos, col)) => (spec.at(pos as f64), col),
        None => (v, if hot { c.text_max } else { c.text_strong }),
    };
    let style = TextStyle::mono(10.0, vcol);
    let said = plugged.filter(|_| live_pos.is_none()).and_then(|i| cx.plugins.get(&m.id)?.texts.get(i));
    match said.filter(|t| !t.is_empty()) {
        Some(t) => p.text_mid(ctr.x, k.rect.y1 - 11.0, t.trim(), &style, room),
        None => {
            p.text(ctr.x, k.rect.y1 - 11.0, &compact(&spec.show(shown_v)), &style, Align::Center);
        }
    }
}

/// A value short enough to sit under a knob: no space before the unit,
/// and no ".0" once it runs long ("-4.0 db" is "-4db").
fn compact(s: &str) -> String {
    let t = s.replace(' ', "");
    if t.chars().count() <= 5 {
        t
    } else if let Some(k) = t.strip_suffix("0k") {
        format!("{k}k")
    } else {
        t.replacen(".0", "", 1)
    }
}

fn choices(m: &Module, key: &str) -> &'static [&'static str] {
    choices_of(&m.kind, key)
}

fn choices_of(kind: &str, key: &str) -> &'static [&'static str] {
    match sat_modules::spec(kind, key).map(|s| s.unit) {
        Some(Unit::Choice(n)) => n,
        _ => &[],
    }
}

fn draw_seg(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, s: &Control, g: Glyphs) {
    let c = &th.c;
    let names = choices(m, s.key);
    let n = names.len().max(1);
    let sel = value(doc, m, s.key).round() as usize;
    if g == Glyphs::Words {
        let w = s.rect.width() / n as f64;
        for (i, name) in names.iter().enumerate() {
            let on = i == sel;
            let x = s.rect.x0 + w * (i as f64 + 0.5);
            let col = if on { c.text_max } else { c.text_secondary };
            let tw = p.text(x, s.rect.center().y, name, &TextStyle::mono(9.5, col), Align::Center);
            if on {
                p.hline(x - tw / 2.0, x + tw / 2.0, s.rect.y1 - 1.0, c.text_max);
            }
        }
        return;
    }
    let t = s.toggles();
    if t != s.rect
        && let Some(spec) = sat_modules::spec(&m.kind, s.key)
    {
        p.text(s.rect.x0 + 2.0, t.center().y, spec.label, &TextStyle::mono(9.5, c.text_secondary), Align::Left);
    }
    p.rect(t, c.bg_field);
    let w = t.width() / n as f64;
    for (i, name) in names.iter().enumerate() {
        let r = Rect::new(t.x0 + w * i as f64, t.y0, t.x0 + w * (i + 1) as f64, t.y1);
        let on = i == sel;
        if on {
            p.rect(r, c.bg_control);
        }
        let col = if on { c.text_max } else { c.text_secondary };
        match g {
            Glyphs::Text | Glyphs::Words => {
                p.text(r.center().x, r.center().y, name, &TextStyle::mono(9.5, col), Align::Center);
            }
            Glyphs::Wave => wave_glyph(p, r.inset((-1.0, -6.0)), name, col),
            Glyphs::Filter => filter_glyph(p, r.inset((-3.0, -6.0)), i, col),
        }
    }
}

/// A small picture of a waveform in `r`.
fn wave_glyph(p: &mut Painter<'_>, r: Rect, name: &str, col: Rgba) {
    let (x0, x1, top, bot) = (r.x0 + 4.0, r.x1 - 4.0, r.y0 + 1.0, r.y1 - 1.0);
    let mid = (top + bot) / 2.0;
    let x = |t: f64| x0 + (x1 - x0) * t;
    let pts: Vec<Point> = match name {
        "sine" => (0..=24)
            .map(|i| {
                let t = i as f64 / 24.0;
                Point::new(x(t), mid - (t * std::f64::consts::TAU).sin() * (bot - top) / 2.0)
            })
            .collect(),
        "tri" => {
            vec![Point::new(x(0.0), mid), Point::new(x(0.25), top), Point::new(x(0.75), bot), Point::new(x(1.0), mid)]
        }
        "saw" => {
            vec![Point::new(x(0.0), bot), Point::new(x(0.5), top), Point::new(x(0.5), bot), Point::new(x(1.0), top)]
        }
        _ => vec![
            Point::new(x(0.0), bot),
            Point::new(x(0.0), top),
            Point::new(x(0.5), top),
            Point::new(x(0.5), bot),
            Point::new(x(1.0), bot),
            Point::new(x(1.0), top),
        ],
    };
    p.polyline(&pts, 1.5, col);
}

/// A small picture of a low (0), band (1) or high (2) pass response.
fn filter_glyph(p: &mut Painter<'_>, r: Rect, mode: usize, col: Rgba) {
    let pts: Vec<Point> = (0..=24)
        .map(|i| {
            let t = i as f64 / 24.0;
            let f = 10f64.powf(-1.2 + 2.4 * t);
            let db = crate::display::response(mode, f, 0.35);
            Point::new(
                r.x0 + 3.0 + (r.width() - 6.0) * t,
                r.y0 + 2.0 + (-db / 30.0).clamp(0.0, 1.0) * (r.height() - 3.0),
            )
        })
        .collect();
    p.polyline(&pts, 1.5, col);
}

fn draw_drop(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, d: &Control) {
    let name = (d.key == PRESET).then(|| sat_modules::groove::of(doc, m).name);
    let spec = sat_modules::spec(&m.kind, d.key);
    if name.is_none() && spec.is_none() {
        return;
    }
    let v = name.unwrap_or_else(|| spec.map_or(String::new(), |s| s.show(value(doc, m, d.key))));
    // (an eq's say which band they are of)
    let label = spec.filter(|_| m.kind != sat_modules::fx::PEQ).map_or("", |s| s.label);
    drop_box(p, th, d.rect, label, &v);
}

/// Whose setting `m` uses, right-aligned before a chevron.
fn draw_uses(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, r: Rect) {
    let c = &th.c;
    let name = sat_modules::shared::uses_label(doc, m, false);
    let st = TextStyle::mono(10.5, c.text_strong);
    let cut: String =
        if name.chars().count() > 11 { name.chars().take(10).chain(['\u{2026}']).collect() } else { name };
    p.text(r.x1 - 14.0, r.center().y, &cut, &st, Align::Right);
    chevron(p, Point::new(r.x1 - 6.0, r.center().y), c.text_secondary);
}

fn chevron(p: &mut Painter<'_>, at: Point, col: Rgba) {
    let (x, y) = (at.x, at.y);
    p.polyline(&[Point::new(x - 3.0, y - 1.5), Point::new(x, y + 1.5), Point::new(x + 3.0, y - 1.5)], 1.2, col);
}

/// A dropdown: what is chosen, with its name before it when there is room.
pub(crate) fn drop_box(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str, v: &str) {
    let c = &th.c;
    p.rect(r, c.bg_field);
    let cy = r.center().y;
    if r.width() > 110.0 && !label.is_empty() {
        p.text(r.x0 + 7.0, cy, label, &TextStyle::mono(9.5, c.text_secondary), Align::Left);
        p.text(r.x1 - 16.0, cy, v, &TextStyle::mono(10.5, c.text_max), Align::Right);
    } else {
        p.text_fit(r.x0 + 7.0, cy, v, &TextStyle::mono(10.5, c.text_max), r.width() - 22.0);
    }
    chevron(p, Point::new(r.x1 - 9.0, cy), c.text_secondary);
}

/// The keys of an octave in `r`: each pitch class and its key, the white
/// ones first (the black ones lie over them).
pub fn octave(r: Rect) -> Vec<(u8, Rect)> {
    let w = r.width() / 7.0;
    let white = [0, 2, 4, 5, 7, 9, 11].iter().enumerate();
    let mut out: Vec<(u8, Rect)> = white
        .map(|(i, pc)| (*pc, Rect::new(r.x0 + w * i as f64, r.y0, r.x0 + w * (i + 1) as f64 - 1.0, r.y1)))
        .collect();
    for (pc, at) in [(1, 0.68), (3, 1.78), (6, 3.66), (8, 4.7), (10, 5.76)] {
        let x = r.x0 + w * at;
        out.push((pc, Rect::new(x, r.y0, x + w * 0.58, r.y0 + r.height() * 0.6)));
    }
    out
}

/// The pitch class of the key at `pt`.
pub fn key_at(r: Rect, pt: Point) -> Option<u8> {
    octave(r).into_iter().rev().find(|(_, k)| k.contains(pt)).map(|(pc, _)| pc)
}

fn draw_keys(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, r: Rect) {
    draw_octave(p, th, sat_doc::Key { root: value(doc, m, "root") as u8, scale: value(doc, m, "scale") as u8 }, r);
}

/// An octave of keys in `r` with scale `key` lit and its root marked.
pub fn draw_octave(p: &mut Painter<'_>, th: &Theme, key: sat_doc::Key, r: Rect) {
    let c = &th.c;
    let (root, scale) = (key.root as i32, key.scale as usize);
    for (i, (pc, k)) in octave(r).into_iter().enumerate() {
        let black = i >= 7;
        let lit = sat_dsp::scale::contains(pc as i32, root, scale);
        // a black key covers the white ones it lies over
        p.rect(k, if black { c.text_secondary } else { c.bg_well });
        if pc as i32 == root {
            p.rect(k, c.accent_warning);
        } else if lit {
            p.rect(k, c.accent_warning.alpha(if black { 0.55 } else { 0.3 }));
        }
        if black {
            p.rect_stroke_px(k, c.bg_surface);
        } else if lit {
            let col = if pc as i32 == root { c.bg_well } else { c.text_strong };
            let name = sat_dsp::scale::ROOTS[pc as usize];
            p.text(k.center().x, k.y1 - 9.0, name, &TextStyle::mono(9.0, col), Align::Center);
        }
    }
}

/// How high a groove's step stands for its loudness.
const LOUD: f64 = 0.6;

/// Where step `i` of a groove stands in `r`: the top of its stem.
fn step_top(r: Rect, i: usize, late: f32, loud: f32) -> Point {
    let w = r.width() / sat_modules::groove::STEPS as f64;
    Point::new(r.x0 + w * (i as f64 + late as f64), r.y1 - (loud as f64 * LOUD).clamp(0.05, 0.96) * r.height())
}

/// The step nearest to `pt` on a groove's display.
pub fn step_at(r: Rect, pt: Point) -> usize {
    let n = sat_modules::groove::STEPS;
    let x = (pt.x - r.x0) / r.width() * n as f64;
    (x - 0.1).round().clamp(0.0, (n - 1) as f64) as usize
}

/// The shift and accent that put step `i` of groove `m` under `pt`, with its
/// knobs as they are.
pub fn step_for(doc: &Document, m: &Module, r: Rect, i: usize, pt: Point) -> (f32, f32) {
    let k = |key| value(doc, m, key);
    step_under(r, i, pt, k("timing") * k("amount"), k("velocity") * k("amount"))
}

/// The shift and accent that put step `i` under `pt`, played with `timing`
/// and `velocity`.
pub fn step_under(r: Rect, i: usize, pt: Point, timing: f32, velocity: f32) -> (f32, f32) {
    use sat_modules::groove::{SHIFT, STEPS};
    let undo = |v: f32, by: f32| if by.abs() < 0.05 { v } else { v / by };
    let late = ((pt.x - r.x0) / r.width() * STEPS as f64 - i as f64) as f32;
    let loud = ((r.y1 - pt.y) / r.height() / LOUD) as f32 - 1.0;
    (undo(late, timing).clamp(SHIFT.0, SHIFT.1), undo(loud, velocity).clamp(-1.0, 1.0))
}

fn draw_steps(p: &mut Painter<'_>, th: &Theme, doc: &Document, m: &Module, r: Rect) {
    draw_groove(p, th, &sat_modules::macros::resolved(doc, m), r);
}

/// The steps of groove module `m` (its values resolved) in `r`.
pub fn draw_groove(p: &mut Painter<'_>, th: &Theme, m: &Module, r: Rect) {
    let c = &th.c;
    let n = sat_modules::groove::STEPS;
    p.rect(r, c.bg_well);
    let w = r.width() / n as f64;
    let col = c.accent_warning;
    for i in 0..n {
        let x = r.x0 + w * i as f64;
        if i > 0 {
            p.vline(x, r.y0, r.y1, th.tint(if i % 4 == 0 { 40 } else { 12 }));
        }
        let (late, loud) = sat_modules::groove::step(m, i);
        let top = step_top(r, i, late, loud);
        // how far off its place it plays
        if (top.x - x).abs() > 0.5 {
            p.rect(Rect::new(x.min(top.x), top.y, x.max(top.x), r.y1), col.alpha(0.25));
        }
        p.rect(Rect::new(top.x, top.y, top.x + 2.0, r.y1), col);
        p.rect(Rect::new(top.x, top.y, top.x + 7.0, top.y + 2.0), col);
    }
}

/// Whether module `module`'s face has a control for `key` that is a knob.
pub fn is_knob(controls: &[Control], key: &str) -> bool {
    controls.iter().any(|c| c.ctl == Ctl::Knob && c.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_groove_step_goes_where_it_is_dragged() {
        let mut doc = Document::new(1);
        let (t, op) = sat_doc::Op::add_track("t", None, 0);
        sat_doc::apply(&mut doc, op).unwrap();
        let zone = doc.tracks[&t].source_zone.unwrap();
        let (id, op) = sat_modules::add_module(&doc, zone, GROOVE, (0.0, 0.0));
        sat_doc::apply(&mut doc, op).unwrap();
        let r = Rect::new(0.0, 0.0, 320.0, 100.0);
        let pt = Point::new(20.0 * 5.0 + 6.0, 30.0);
        assert_eq!(step_at(r, pt), 5);
        let (s, v) = step_for(&doc, &doc.modules[&id], r, 5, pt);
        let mut m = sat_modules::macros::resolved(&doc, &doc.modules[&id]);
        let (sk, vk) = sat_modules::groove::step_keys(5);
        m.params.insert(sk.into(), s);
        m.params.insert(vk.into(), v);
        let (late, loud) = sat_modules::groove::step(&m, 5);
        let at = step_top(r, 5, late, loud);
        assert!((at - pt).hypot() < 1.0, "{at:?}");
        // the keys: black ones lie over white ones
        assert_eq!(key_at(r, Point::new(10.0, 90.0)), Some(0));
        assert_eq!(key_at(r, Point::new(40.0, 10.0)), Some(1));
        assert_eq!(key_at(r, Point::new(40.0, 90.0)), Some(0));
    }

    #[test]
    fn every_module_gets_a_face_that_fits() {
        use sat_modules::{SOURCES, fx, instrument};
        for (k, _) in instrument::MODULES.iter().chain(fx::MODULES.iter()).chain(SOURCES.iter()) {
            if !has_face(k) {
                continue;
            }
            let w = width_of(k, 7);
            let c = layout_of(k, 7, 0.0, w, 0.0);
            // every parameter has a control, but for the generators', whose
            // editors have the rest
            let whole = ![
                sat_modules::EUCLID,
                sat_modules::PIANO_ROLL,
                sat_modules::TURING,
                sat_modules::chords::CHORD_BUILDER,
            ]
            .contains(k);
            for s in sat_modules::params_of(k).iter().filter(|_| whole) {
                let hidden = sat_modules::row_knob(k, s.key).is_some_and(|i| i >= 7);
                let shared = hidden
                    || share(k, Rect::new(0.0, 0.0, 156.0, 24.0)).is_some_and(|c| c.key == s.key)
                    || s.key == LEN && sat_modules::timed(k).is_some()
                    || *k == instrument::CURVE && crate::display::POINTS.contains(&s.key);
                assert!(shared || c.iter().any(|c| c.key == s.key), "{k}.{}", s.key);
            }
            for (i, a) in c.iter().enumerate() {
                assert!(a.rect.y1 <= height_of(k, 7) + 0.5 && a.rect.x0 >= -0.5 && a.rect.x1 <= w + 0.5, "{k} {a:?}");
                for b in &c[i + 1..] {
                    let o = a.rect.intersect(b.rect);
                    assert!(o.width() <= 0.5 || o.height() <= 0.5, "{k}: {a:?} {b:?}");
                }
            }
            assert!(w <= 450.0, "{k} is {w} wide");
        }
        let has = |k: &str, ctl| layout_of(k, 7, 0.0, width_of(k, 7), 0.0).iter().any(|c| c.ctl == ctl);
        assert!(has("adsr", Ctl::Graph(Graph::Adsr)));
        assert!(has("filter", Ctl::Seg(Glyphs::Filter)));
        assert!(has("vco", Ctl::Seg(Glyphs::Wave)));
        assert!(has(sat_modules::EUCLID, Ctl::Graph(Graph::Dial)));
    }

    #[test]
    fn a_note_split_shows_the_ranges_of_its_outputs() {
        use sat_modules::instrument as ins;
        let mut h = sat_doc::History::new(sat_doc::Document::new(1), 4);
        let (track, op) = sat_doc::Op::add_track("t", None, 0);
        h.apply("track", [op]).unwrap();
        let zone = h.doc().tracks[&track].instrument_zone.unwrap();
        let (split, op) = sat_modules::add_module(h.doc(), zone, ins::NOTE_SPLIT, (0.0, 0.0));
        h.apply("split", [op]).unwrap();
        let mut m = h.doc().modules[&split].clone();
        for n in [1, 4, 16] {
            m.params.insert(ins::OUTPUTS.into(), n as f32);
            let face = layout(&m, 0.0, width(&m), 0.0);
            assert_eq!(face.len(), 2 * n + 1, "{n} outputs");
            assert!(face.iter().all(|c| c.rect.y1 <= height(&m) + 0.5));
        }
    }
}
