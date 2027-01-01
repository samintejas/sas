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
    time: Time,
    /// The time round it starts with.
    cycle: u64,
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

/// How a source steps with its clock.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Steps {
    /// A step on the song's grid, in ticks.
    pub len: i64,
    /// For a launched clip, its length: each time round lies as the first
    /// does.
    pub round: Option<i64>,
}

/// Where ticks are, in samples.
#[derive(Debug, Clone)]
struct Time {
    tempo: Arc<TempoMap>,
    sr: f64,
    /// See [`Steps::round`], in ticks and samples.
    round: Option<(i64, i64)>,
}

impl Time {
    fn song(&self, tick: i64) -> i64 {
        self.tempo.tick_to_sample(Ticks(tick), self.sr).round() as i64
    }

    fn at(&self, tick: i64) -> i64 {
        match self.round {
            Some((len, long)) => tick.div_euclid(len) * long + self.song(tick.rem_euclid(len)),
            None => self.song(tick),
        }
    }

    /// The first tick at or after sample `t`.
    fn tick(&self, t: i64) -> i64 {
        let (zero, t) = match self.round {
            Some((len, long)) => (t.div_euclid(long) * len, t.rem_euclid(long)),
            None => (0, t),
        };
        let mut tick = self.tempo.sample_to_tick(t as f64, self.sr).round().max(0.0) as i64;
        while tick > 0 && self.song(tick - 1) >= t {
            tick -= 1;
        }
        while self.song(tick) < t {
            tick += 1;
        }
        zero + tick
    }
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
    /// The notes of `line` in placement `p`; `steps` says how its clock steps,
    /// if it has one.
    pub fn of(
        doc: &Document,
        p: &Placement,
        line: &Line,
        wired: &Wired,
        steps: Option<Steps>,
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
        let step = steps.map_or(1, |s| s.len).max(1);
        let mut time = Time { tempo: book.tempo.clone(), sr: book.sr, round: None };
        let round = steps.and_then(|s| s.round);
        time.round = round.map(|len| (len, time.song(len).max(1)));
        let clip = &doc.clips[&p.clip];
        let long =
            if wired.looped || round.is_some() { p.length.0 } else { p.length.0.min(clip.length.0 - p.offset.0) };
        Some(Running(Box::new(Live {
            runner,
            first: wired.first,
            count: wired.knobs.len(),
            time,
            cycle: wired.passed,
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

    /// Turns the knobs to where they are at tick `at` of the clip.
    fn turn(&mut self, knob: &dyn Fn(usize) -> f32, at: i64) {
        for i in 0..self.count {
            self.runner.turn(i, knob(self.first + i), at);
        }
    }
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
        let (a, b) = (self.time.tick(from).max(self.start), self.time.tick(to).min(self.end));
        if a >= b {
            return;
        }
        self.turn(knob, a - self.start + self.offset);
        let Live { runner, time, cycle: first, start, end, offset, lane, feed, curves, .. } = self;
        let at = |t| time.at(t);
        let into = *offset - *start;
        runner.play(*first + cycle, a + into, b + into, begun, |n| {
            let (s, e) = (n.start.0 - into, (n.start.0 + n.len.0 - into).min(*end));
            let (from, long) = (at(s), at(e) - at(s));
            out(event(&n, from, long, (*lane, *feed), curves, at(s + n.expr.skip.0) - from));
        });
    }

    fn pulse(&mut self, knob: &dyn Fn(usize) -> f32, cycle: u64, n: u32, when: i64, out: &mut dyn FnMut(NoteEvent)) {
        let now = self.time.tick(when);
        if !self.runner.on_at(now - self.start + self.offset) {
            return;
        }
        self.turn(knob, now - self.start + self.offset);
        let Live { runner, time, cycle: first, start, offset, step, steps, lane, feed, curves, .. } = self;
        let base = time.at(*start);
        let samples = |t: i64| time.at(*start + t) - base;
        let mut play = |n: &Note, s: i64, from: i64| {
            let long = samples(s + n.len.0) - samples(s);
            let into = samples(s + n.expr.skip.0) - samples(s);
            out(event(n, samples(s) - samples(from), long, (*lane, *feed), curves, into));
        };
        if runner.steps_arp() {
            runner.step(*first + cycle, now - *start + *offset, n, *step, |n| play(&n, n.start.0, 0));
            return;
        }
        // the notes as they lie on the grid, step by step
        let k = n as i64 % *steps;
        let zero = *offset - offset.rem_euclid(*step);
        let (a, b) = (zero + k * *step, zero + (k + 1) * *step);
        runner.play(*first + cycle, a.max(*offset), b, a <= *offset, |n| play(&n, n.start.0 - zero, k * *step));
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
