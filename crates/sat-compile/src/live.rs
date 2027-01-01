//! Note modules whose knobs signals move, run by the engine as the song
//! plays (see [`sat_modules::run`]), placed on the timeline.

use std::collections::HashMap;
use std::sync::Arc;

use sat_doc::sat_time::{TempoMap, Ticks};
use sat_doc::{CurveId, Document, Note, Placement};
use sat_engine::{LiveNotes, NoteEvent, Running};
use sat_modules::live::LiveKnob;
use sat_modules::run::Runner;

use crate::share::Line;
use crate::{CurveBook, note_expr};

/// What one source plays in a placement of its clip.
#[derive(Debug, Clone)]
pub(crate) struct Live {
    runner: Runner,
    /// Its knobs are `count` of the track's, from `first` on.
    first: usize,
    count: usize,
    /// How many times round the clip came before.
    passed: u64,
    tempo: Arc<TempoMap>,
    sr: f64,
    /// The placement: where it is, and how far into the clip it starts.
    start: i64,
    end: i64,
    offset: i64,
    /// A step of its clock on the song's grid, and how many there are.
    step: i64,
    steps: i64,
    lane: u16,
    feed: u16,
    /// Its curves, as note events name them.
    curves: HashMap<CurveId, u32>,
}

/// Which of the track's knobs a source has.
pub(crate) struct Wired<'a> {
    pub knobs: &'a [LiveKnob],
    pub first: usize,
    /// How many times round the clip came before.
    pub passed: u64,
    /// It goes round for as long as it is placed.
    pub looped: bool,
}

impl Live {
    /// The notes of `line` in placement `p`; `step` is how long its clock's steps are
    /// on the song's grid, if it has one.
    pub fn of(
        doc: &Document,
        p: &Placement,
        line: &Line,
        wired: &Wired,
        step: Option<i64>,
        book: &mut CurveBook,
    ) -> Option<Running> {
        let runner = Runner::new(doc, p.clip, line.source, line.ring, wired.knobs)?;
        let mut curves = HashMap::new();
        for id in runner.curves() {
            // (worked out where the placement starts: they stretch with the
            // tempo there)
            let (n, _) = book.of(&sat_doc::Expr { curves: Some(id), ..sat_doc::Expr::NONE }, p.start);
            curves.insert(id, n);
        }
        let step = step.unwrap_or(1).max(1);
        let clip = &doc.clips[&p.clip];
        let long = if wired.looped { p.length.0 } else { p.length.0.min(clip.length.0 - p.offset.0) };
        Some(Running(Box::new(Live {
            runner,
            first: wired.first,
            count: wired.knobs.len(),
            passed: wired.passed,
            tempo: book.tempo.clone(),
            sr: book.sr,
            start: p.start.0,
            end: p.start.0 + p.length.0,
            offset: p.offset.0,
            step,
            steps: ((long + p.offset.0.rem_euclid(step) + step - 1) / step).max(1),
            lane: line.lane,
            feed: line.feed,
            curves,
        })))
    }

    fn at(&self, tick: i64) -> i64 {
        at(&self.tempo, self.sr, tick)
    }

    /// The first tick at or after sample `t`.
    fn tick(&self, t: i64) -> i64 {
        let mut tick = self.tempo.sample_to_tick(t as f64, self.sr).round().max(0.0) as i64;
        while tick > 0 && self.at(tick - 1) >= t {
            tick -= 1;
        }
        while self.at(tick) < t {
            tick += 1;
        }
        tick
    }

    fn turn(&mut self, knob: &dyn Fn(usize) -> f32) {
        for i in 0..self.count {
            self.runner.turn(i, knob(self.first + i));
        }
    }
}

fn at(tempo: &TempoMap, sr: f64, tick: i64) -> i64 {
    tempo.tick_to_sample(Ticks(tick), sr).round() as i64
}

impl LiveNotes for Live {
    fn play(
        &mut self,
        knob: &dyn Fn(usize) -> f32,
        cycle: u64,
        from: i64,
        to: i64,
        begun: bool,
        out: &mut dyn FnMut(NoteEvent),
    ) {
        let (a, b) = (self.tick(from).max(self.start), self.tick(to).min(self.end));
        if a >= b {
            return;
        }
        self.turn(knob);
        let Live { runner, tempo, sr, start, end, offset, lane, feed, curves, passed, .. } = self;
        let at = |t| at(tempo, *sr, t);
        let into = *offset - *start;
        runner.play(cycle + *passed, a + into, b + into, begun, |n| {
            let (s, e) = (n.start.0 - into, (n.start.0 + n.len.0 - into).min(*end));
            let (from, long) = (at(s), at(e) - at(s));
            out(event(&n, from, long, (*lane, *feed), curves, at(s + n.expr.skip.0) - from));
        });
    }

    fn pulse(&mut self, knob: &dyn Fn(usize) -> f32, cycle: u64, n: u32, when: i64, out: &mut dyn FnMut(NoteEvent)) {
        self.turn(knob);
        let now = self.tick(when);
        let cycle = cycle + self.passed;
        let Live { runner, tempo, sr, start, offset, step, steps, lane, feed, curves, .. } = self;
        let base = at(tempo, *sr, *start);
        let samples = |t: i64| at(tempo, *sr, *start + t) - base;
        let mut play = |n: &Note, s: i64, from: i64| {
            let long = samples(s + n.len.0) - samples(s);
            let into = samples(s + n.expr.skip.0) - samples(s);
            out(event(n, samples(s) - samples(from), long, (*lane, *feed), curves, into));
        };
        if runner.steps_arp() {
            runner.step(cycle, now - *start + *offset, n, *step, |n| play(&n, n.start.0, 0));
            return;
        }
        // the notes as they lie on the grid, step by step
        let k = n as i64 % *steps;
        let zero = *offset - offset.rem_euclid(*step);
        let (a, b) = (zero + k * *step, zero + (k + 1) * *step);
        runner.play(cycle, a.max(*offset), b, a <= *offset, |n| play(&n, n.start.0 - zero, k * *step));
    }

    fn jump(&mut self) {
        self.runner.restart();
    }

    fn most(&self) -> usize {
        self.runner.most()
    }

    fn lane(&self) -> u16 {
        self.lane
    }

    fn copy(&self) -> Box<dyn LiveNotes> {
        Box::new(self.clone())
    }
}

fn event(
    n: &Note,
    at: i64,
    len: i64,
    (lane, feed): (u16, u16),
    curves: &HashMap<CurveId, u32>,
    into: i64,
) -> NoteEvent {
    let curves = n.expr.curves.and_then(|c| curves.get(&c)).copied().unwrap_or(0);
    NoteEvent {
        at,
        len: len.max(1),
        pitch: n.pitch,
        velocity: n.velocity,
        expr: note_expr(&n.expr),
        lane,
        feed,
        curves,
        into: if curves > 0 { into } else { 0 },
    }
}
