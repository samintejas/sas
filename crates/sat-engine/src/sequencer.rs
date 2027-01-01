//! Which notes a track's instrument starts, sample by sample: the
//! arrangement's notes, or a session clip launched over them.
//!
//! A launched clip starts at a timeline sample (the app quantises it) and
//! loops on its own length from there, whatever the transport's loop does:
//! where the transport loops back, everything the launcher has placed on
//! the timeline moves back with it (see [`Sequencer::wrapped`]). Once a
//! clip has been launched the track follows the session, even after the
//! clip stops, until [`crate::Command::BackToArrangement`].

use crate::running::{LivePart, Running};
use crate::synth::NoteEvent;

/// When a launch takes effect, and where the clip then is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunchAt {
    /// The timeline sample it takes effect at. With the transport looping
    /// it may lie past the loop's end: it is then that far into the next
    /// time round.
    pub at: i64,
    /// The timeline sample the clip counts from: `at` to play from its
    /// start, earlier to come in part way through (legato).
    pub start: i64,
    /// Which of the clip's passes it starts with (see
    /// [`SessionClip::passes`]).
    pub pass: u32,
}

impl From<i64> for LaunchAt {
    fn from(at: i64) -> LaunchAt {
        LaunchAt { at, start: at, pass: 0 }
    }
}

impl LaunchAt {
    /// Both moved `by` samples earlier.
    pub(crate) fn back(self, by: i64) -> LaunchAt {
        LaunchAt { at: self.at - by, start: self.start - by, ..self }
    }
}

/// A clip a track can launch: its notes relative to the clip start.
#[derive(Debug, Clone)]
pub struct SessionClip {
    /// Stable key (from the document's clip id), so launches survive recompiles.
    pub key: u64,
    /// Notes, `at` from 0 to `len` times `passes`, sorted here.
    pub events: Vec<NoteEvent>,
    /// Length in samples (at least 1).
    pub len: i64,
    /// Loops until stopped; otherwise plays once.
    pub looped: bool,
    /// How many times round the notes are for, one after the other (at
    /// least 1): a clip with dice in it plays something else each time,
    /// until these are used up.
    pub passes: u32,
    /// What a clock plays while the clip does, counted from its start,
    /// through all the passes.
    pub clocked: Vec<Clocked>,
    /// What is worked out as it plays, from its start.
    pub live: Vec<LivePart>,
}

impl SessionClip {
    /// Where among its notes it is at sample `t`, launched as `p`: `None`
    /// before a one-shot clip starts and after it ends.
    fn at(&self, t: i64, p: Playing) -> Option<i64> {
        let first = self.len * p.pass as i64;
        let all = self.len * self.passes as i64;
        let rel = t - p.start;
        if self.looped {
            return Some((rel + first).rem_euclid(all));
        }
        (0..self.len).contains(&rel).then(|| first.rem_euclid(all) + rel)
    }

    /// Which pass through it sample `t` is in, launched as `p`.
    fn pass(&self, t: i64, p: Playing) -> u64 {
        let round = if self.looped { (t - p.start).div_euclid(self.len) } else { 0 };
        (p.pass as i64 + round).max(0) as u64
    }
}

/// The clip a track plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Playing {
    /// Its place among the clips.
    clip: usize,
    /// The sample it counts from, in its pass `pass`.
    start: i64,
    /// See `start`.
    pass: u32,
}

/// Notes a clock plays rather than the song: a row of steps, one for each
/// pulse, round and round, while the position is in `from..until`.
#[derive(Debug, Clone)]
pub struct Clocked {
    /// Where it plays, in samples.
    pub from: i64,
    /// See `from`.
    pub until: i64,
    /// Which of the instrument's clocks plays it.
    pub clock: u16,
    /// Its count starts here; otherwise it carries on from the part before.
    pub restart: bool,
    /// Steps in a round (at least 1).
    pub count: u32,
    /// A step's length on the song's grid, in samples: the notes are
    /// stretched from it to the clock's pace.
    pub step: f32,
    /// The notes by step, each starting `at` samples into its step.
    pub notes: Vec<(u32, NoteEvent)>,
    /// What works the steps out as they come, in place of `notes`.
    pub live: Option<Running>,
}

/// Samples of live notes worked out at a time.
pub(crate) const LOOK: i64 = 32;

/// Room for notes waiting for their place inside a step, on top of
/// [`STEPS_AHEAD`] times what the clocks' fullest steps have.
const WAITING: usize = 64;
/// See [`WAITING`].
const STEPS_AHEAD: usize = 4;
/// A pulse this long after the last (samples) says nothing of the pace.
const SLOWEST: i64 = 48_000 * 20;

/// Where a clock is.
#[derive(Debug, Clone, Copy, Default)]
struct Count {
    /// Steps played since the start or the last reset.
    n: u32,
    /// The part the count started in.
    from: Option<i64>,
    /// When the last pulse came.
    last: Option<i64>,
    /// A pulse, and a reset, come this sample.
    tick: bool,
    reset: bool,
}

/// What happens at a sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Cue<'a> {
    /// A launch or stop took effect: cut the sounding notes (comes first).
    Cut,
    /// A note starts.
    Start(&'a NoteEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Launch {
    Clip(u64),
    Stop,
}

/// The note source of an instrument node.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sequencer {
    events: Vec<NoteEvent>,
    cursor: usize,
    clips: Vec<SessionClip>,
    /// The session has taken over from the arrangement.
    session: bool,
    playing: Option<Playing>,
    /// Next event of the playing clip, and the clip position it is for.
    ccur: usize,
    crel: Option<i64>,
    pending: Option<(Launch, LaunchAt)>,
    /// The sample the next block should start at; anything else is a jump.
    expect: Option<i64>,
    /// What the clocks play in the arrangement.
    clocked: Vec<Clocked>,
    /// Where each clock is: as many as the parts name.
    counts: Box<[Count]>,
    /// Any clock had a pulse or a reset since the last sample.
    ticked: bool,
    /// The notes waiting for their place in a step.
    waiting: Box<[Option<(i64, NoteEvent)>]>,
    /// The first sample a waiting note is due.
    due: Option<i64>,
    /// What is worked out as the arrangement plays.
    live: Vec<LivePart>,
    /// Live notes are worked out up to here.
    told: Option<i64>,
    /// A clip was just launched.
    fresh: bool,
    /// The node was just replaced: the counts carry on over the gap.
    carry: bool,
}

fn tidy(parts: &mut Vec<Clocked>) {
    parts.retain(|p| p.count > 0);
    for p in parts.iter_mut() {
        p.notes.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.at.cmp(&b.1.at)).then(a.1.pitch.cmp(&b.1.pitch)));
    }
    parts.sort_by_key(|p| p.from);
}

fn sort(events: &mut [NoteEvent]) {
    // (control lanes first: what a note reads is there when it starts)
    events.sort_by_key(|e| (e.at, e.lane == 0, e.pitch));
}

/// Has `e` wait for sample `at`.
fn wait(waiting: &mut [Option<(i64, NoteEvent)>], due: &mut Option<i64>, at: i64, e: NoteEvent) {
    if let Some(slot) = waiting.iter_mut().find(|s| s.is_none()) {
        *slot = Some((at, e));
        *due = Some(due.map_or(at, |n| n.min(at)));
    }
}

impl Sequencer {
    pub(crate) fn new(mut events: Vec<NoteEvent>) -> Sequencer {
        sort(&mut events);
        Sequencer { events, ..Sequencer::default() }
    }

    pub(crate) fn set_clips(&mut self, mut clips: Vec<SessionClip>) {
        for c in &mut clips {
            c.len = c.len.max(1);
            c.passes = c.passes.max(1);
            sort(&mut c.events);
            tidy(&mut c.clocked);
        }
        self.clips = clips;
        self.make_room();
    }

    /// Room for every clock and what waits inside its steps.
    fn make_room(&mut self) {
        let parts = || self.clips.iter().flat_map(|c| &c.clocked).chain(&self.clocked);
        let clocks = parts().map(|p| p.clock as usize + 1).max().unwrap_or(0);
        let mut full = vec![0; clocks];
        for p in parts() {
            for step in p.notes.chunk_by(|a, b| a.0 == b.0) {
                let late = step.iter().filter(|(_, e)| e.at > 0).count();
                full[p.clock as usize] = late.max(full[p.clock as usize]);
            }
        }
        self.counts = vec![Count::default(); clocks].into();
        let live = self.clips.iter().flat_map(|c| &c.live).chain(&self.live).map(|l| &l.notes);
        let live = live.chain(parts().filter_map(|p| p.live.as_ref())).map(|r| r.0.most()).max();
        let steps = STEPS_AHEAD * full.iter().sum::<usize>();
        let room = if clocks == 0 && live.is_none() { 0 } else { WAITING + steps + STEPS_AHEAD * live.unwrap_or(0) };
        self.waiting = vec![None; room].into();
    }

    /// Control lanes its notes play on.
    pub(crate) fn lanes(&self) -> usize {
        let clocked = self.clips.iter().flat_map(|c| &c.clocked).chain(&self.clocked);
        let live = self.clips.iter().flat_map(|c| &c.live).chain(&self.live).map(|l| &l.notes);
        let live = live.chain(clocked.clone().filter_map(|p| p.live.as_ref())).map(|r| r.0.lane());
        let notes = self.events.iter().chain(self.clips.iter().flat_map(|c| &c.events));
        let notes = notes.chain(clocked.flat_map(|p| p.notes.iter().map(|(_, e)| e))).map(|e| e.lane);
        notes.chain(live).max().unwrap_or(0) as usize
    }

    /// What is worked out as the arrangement plays.
    pub(crate) fn set_live(&mut self, parts: Vec<LivePart>) {
        self.live = parts;
        self.make_room();
    }

    /// Everything that is worked out as it plays.
    fn running(&mut self) -> impl Iterator<Item = &mut Running> {
        let clips = self.clips.iter_mut().map(|c| (&mut c.live, &mut c.clocked));
        clips.chain([(&mut self.live, &mut self.clocked)]).flat_map(|(live, clocked)| {
            live.iter_mut().map(|l| &mut l.notes).chain(clocked.iter_mut().filter_map(|p| p.live.as_mut()))
        })
    }

    /// What the clocks play in the arrangement.
    pub(crate) fn set_clocked(&mut self, mut parts: Vec<Clocked>) {
        tidy(&mut parts);
        self.clocked = parts;
        self.make_room();
    }

    /// Clock `c` has a pulse this sample (call before [`Sequencer::step`]).
    pub(crate) fn tick(&mut self, c: usize) {
        if let Some(c) = self.counts.get_mut(c) {
            c.tick = true;
            self.ticked = true;
        }
    }

    /// Clock `c` starts over this sample, at or before its next pulse.
    pub(crate) fn reset(&mut self, c: usize) {
        if let Some(c) = self.counts.get_mut(c) {
            c.reset = true;
            self.ticked = true;
        }
    }

    /// Drops the notes waiting inside a step.
    fn drop_waiting(&mut self) {
        if self.due.take().is_some() {
            self.waiting.fill(None);
        }
    }

    /// Carries the session state over from the node this one replaces.
    pub(crate) fn adopt(&mut self, old: &Sequencer) {
        self.session = old.session;
        self.playing = old.playing.and_then(|p| {
            let key = old.clips.get(p.clip)?.key;
            Some(Playing { clip: self.clips.iter().position(|c| c.key == key)?, ..p })
        });
        self.pending = old.pending.filter(|(l, _)| match l {
            Launch::Clip(k) => self.clips.iter().any(|c| c.key == *k),
            Launch::Stop => true,
        });
        self.expect = None;
        self.crel = None;
        for (c, o) in self.counts.iter_mut().zip(&old.counts) {
            *c = *o;
        }
        // (copied in place: this runs on the audio thread)
        self.due = None;
        for (slot, o) in self.waiting.iter_mut().zip(old.waiting.iter().filter(|w| w.is_some())) {
            *slot = *o;
            self.due = o.map(|(d, _)| self.due.map_or(d, |n| n.min(d)));
        }
        (self.told, self.fresh) = (old.told, old.fresh);
        self.carry = true;
    }

    /// Queues clip `key` (or a stop, with `None`) for sample `at`, in place
    /// of whatever was queued. Returns false if the node has no such clip.
    pub(crate) fn launch(&mut self, key: Option<u64>, at: impl Into<LaunchAt>) -> bool {
        let l = match key {
            Some(k) if self.clips.iter().any(|c| c.key == k) => Launch::Clip(k),
            Some(_) => return false,
            None => Launch::Stop,
        };
        self.pending = Some((l, at.into()));
        true
    }

    /// Drops the launch or stop waiting, if any: what plays plays on.
    pub(crate) fn cancel(&mut self) {
        self.pending = None;
    }

    /// The transport looped back `by` samples: what the launcher plays
    /// carries on as if it had not.
    pub(crate) fn wrapped(&mut self, by: i64) {
        if let Some(p) = &mut self.playing {
            p.start -= by;
        }
        if let Some((_, at)) = &mut self.pending {
            *at = at.back(by);
        }
        if self.session {
            // not a jump: held notes ring on
            self.expect = self.expect.map(|e| e - by);
            for c in &mut self.counts {
                c.last = c.last.map(|t| t - by);
            }
            for (t, _) in self.waiting.iter_mut().flatten() {
                *t -= by;
            }
            self.due = self.due.map(|t| t - by);
            self.told = self.told.map(|t| t - by);
        }
    }

    /// Hands the track back to the arrangement. Returns true if notes
    /// should be cut.
    pub(crate) fn back_to_arrangement(&mut self) -> bool {
        let was = self.session;
        self.session = false;
        self.playing = None;
        self.pending = None;
        self.expect = None;
        was
    }

    /// The next block carries on from here, wherever it is.
    pub(crate) fn keep(&mut self) {
        self.carry = true;
    }

    /// Forgets where the transport was, so the next block reseeks.
    pub(crate) fn invalidate(&mut self) {
        self.expect = None;
        self.crel = None;
    }

    /// Whether the session has taken over (or a launch is waiting to).
    pub(crate) fn following(&self) -> bool {
        self.session || self.pending.is_some()
    }

    /// The key of the playing clip, if any.
    pub fn playing(&self) -> Option<u64> {
        self.playing.and_then(|p| self.clips.get(p.clip)).map(|c| c.key)
    }

    /// Is the block at `pos` a fresh start (playback starting, or a jump)?
    pub(crate) fn starts(&self, pos: Option<i64>) -> bool {
        pos.is_some() && self.expect != pos && !self.carry
    }

    /// Starts a block at `pos` of `len` frames. Returns true on a jump
    /// (locate or loop), when sounding notes should be cut.
    pub(crate) fn begin(&mut self, pos: Option<i64>, len: usize) -> bool {
        let mut jumped = false;
        if self.starts(pos) {
            self.counts.fill(Count::default());
            self.drop_waiting();
            self.told = None;
            self.running().for_each(|r| r.0.jump());
        }
        self.carry = false;
        if let Some(t0) = pos
            && self.expect != Some(t0)
        {
            jumped = self.expect.is_some();
            self.cursor = self.events.partition_point(|e| e.at < t0);
            self.crel = None;
        }
        self.expect = pos.map(|p| p + len as i64);
        jumped
    }

    /// Calls `cue` with what happens at sample `t`: a cut when a launch or
    /// stop takes effect, then every note that starts. `knob` says where the
    /// live knobs are.
    pub(crate) fn step(&mut self, t: i64, knob: &dyn Fn(usize) -> f32, mut cue: impl FnMut(Cue<'_>)) {
        self.on_launch(t, &mut cue);
        if self.told.is_none_or(|u| u <= t) {
            self.look(t, knob);
        }
        self.on_time(t, true, &mut cue);
        self.on_grid(t, &mut cue);
        if self.ticked {
            self.ticked = false;
            self.on_pulse(t, knob, &mut cue);
        }
        self.on_time(t, false, &mut cue);
    }

    /// The waiting notes that are due, those of the control lanes only with
    /// `lanes`.
    fn on_time(&mut self, t: i64, lanes: bool, cue: &mut impl FnMut(Cue<'_>)) {
        if self.due.is_none_or(|d| d > t) {
            return;
        }
        let mut next: Option<i64> = None;
        for slot in &mut self.waiting {
            match slot {
                Some((d, e)) if *d <= t && (!lanes || e.lane > 0) => {
                    cue(Cue::Start(e));
                    *slot = None;
                }
                Some((d, _)) => next = Some(next.map_or(*d, |n| n.min(*d))),
                None => {}
            }
        }
        self.due = next;
    }

    /// Works out the live notes that start from sample `t` on, up to where
    /// it looks next, and has them wait for their time.
    fn look(&mut self, t: i64, knob: &dyn Fn(usize) -> f32) {
        let mut to = t - t.rem_euclid(LOOK) + LOOK;
        let fresh = std::mem::take(&mut self.fresh);
        let (waiting, due) = (&mut self.waiting, &mut self.due);
        match (self.session, self.playing) {
            (false, _) => {
                for p in self.live.iter_mut().filter(|p| p.from < to && p.until > t) {
                    let from = p.from.max(t);
                    let mut out = |e: NoteEvent| wait(waiting, due, e.at, e);
                    p.notes.0.play(knob, 0, from, to.min(p.until), from == p.from, &mut out);
                }
            }
            (true, Some(p)) => {
                let c = &mut self.clips[p.clip];
                let rel = if c.looped { (t - p.start).rem_euclid(c.len) } else { t - p.start };
                let cycle = c.pass(t, p);
                if (0..c.len).contains(&rel) {
                    to = to.min(t + c.len - rel);
                    for p in &mut c.live {
                        let mut out = |e: NoteEvent| wait(waiting, due, t + e.at - rel, e);
                        p.notes.0.play(knob, cycle, rel, rel + to - t, fresh || rel == 0, &mut out);
                    }
                }
            }
            (true, None) => {}
        }
        self.told = Some(to);
    }

    /// The steps the clocks with a pulse this sample play.
    fn on_pulse(&mut self, t: i64, knob: &dyn Fn(usize) -> f32, cue: &mut impl FnMut(Cue<'_>)) {
        // where the parts are counted from: the song, or the playing clip
        let (parts, at, first, cycle) = match (self.session, self.playing) {
            (false, _) => (&mut self.clocked, t, 0, 0),
            (true, Some(p)) => {
                let c = &mut self.clips[p.clip];
                let Some(at) = c.at(t, p) else { return self.quiet() };
                // (the passes of whole rounds are behind `at`)
                let cycle = c.pass(t, p) - (at / c.len) as u64;
                (&mut c.clocked, at, c.len * (p.pass % c.passes) as i64, cycle)
            }
            (true, None) => return self.quiet(),
        };
        for (k, c) in self.counts.iter_mut().enumerate() {
            if std::mem::take(&mut c.reset) {
                c.n = 0;
            }
            if !std::mem::take(&mut c.tick) {
                continue;
            }
            let gap = c.last.map(|l| t - l).filter(|g| (1..SLOWEST).contains(g));
            c.last = Some(t);
            let mut counted = false;
            for i in 0..parts.len() {
                let p = &parts[i];
                if p.clock as usize != k || !(p.from..p.until).contains(&at) {
                    continue;
                }
                // the start of its run: the last part to restart, up to it
                if !counted {
                    let run = parts
                        .iter()
                        .filter(|q| q.clock == p.clock && q.restart && q.from <= p.from)
                        .map(|q| q.from)
                        .max();
                    if c.from != run {
                        // launched on a later pass, it starts with the
                        // steps of that one
                        let into = (first - run.unwrap_or(0)).max(0) as f32 / p.step.max(1.0);
                        (c.from, c.n) = (run, into.round() as u32);
                    }
                    counted = true;
                }
                let (waiting, due) = (&mut self.waiting, &mut self.due);
                let pace = gap.map_or(1.0, |g| g as f32 / p.step.max(1.0));
                let mut play = |e: &NoteEvent| {
                    let scaled = |x: i64| (x as f32 * pace).round() as i64;
                    let e = NoteEvent { at: scaled(e.at), len: scaled(e.len).max(1), ..*e };
                    if e.at <= 0 {
                        cue(Cue::Start(&e));
                    } else {
                        wait(waiting, due, t + e.at, e);
                    }
                };
                if let Some(live) = &mut parts[i].live {
                    live.0.pulse(knob, cycle, c.n, at, &mut |e| play(&e));
                    continue;
                }
                let p = &parts[i];
                let step = c.n % p.count;
                let first = p.notes.partition_point(|(s, _)| *s < step);
                p.notes[first..].iter().take_while(|(s, _)| *s == step).for_each(|(_, e)| play(e));
            }
            if counted {
                c.n = c.n.wrapping_add(1);
            }
        }
    }

    /// Forgets the pulses of this sample.
    fn quiet(&mut self) {
        for c in &mut self.counts {
            (c.tick, c.reset) = (false, false);
        }
    }

    /// The launch or stop that takes effect at sample `t`.
    fn on_launch(&mut self, t: i64, cue: &mut impl FnMut(Cue<'_>)) {
        if let Some((l, at)) = self.pending
            && t >= at.at
        {
            self.pending = None;
            self.session = true;
            cue(Cue::Cut);
            self.drop_waiting();
            (self.told, self.fresh) = (None, true);
            self.running().for_each(|r| r.0.jump());
            for c in &mut self.counts {
                (c.n, c.from) = (0, None);
            }
            self.playing = match l {
                Launch::Clip(k) => {
                    let i = self.clips.iter().position(|c| c.key == k);
                    i.map(|clip| Playing { clip, start: at.start, pass: at.pass })
                }
                Launch::Stop => None,
            };
            self.crel = None;
            if let Some(p) = self.playing.filter(|p| t > p.start) {
                // coming in part way through, notes already under way start
                // now and end where they would have
                let c = &self.clips[p.clip];
                if let Some(rel) = c.at(t, p).filter(|r| r % c.len > 0) {
                    for e in c.events.iter().take_while(|e| e.at < rel).filter(|e| e.at + e.len > rel) {
                        cue(Cue::Start(&NoteEvent {
                            at: rel,
                            len: e.at + e.len - rel,
                            into: e.into + rel - e.at,
                            ..*e
                        }));
                    }
                }
            }
        }
    }

    /// The notes on the song's grid at sample `t`.
    fn on_grid(&mut self, t: i64, cue: &mut impl FnMut(Cue<'_>)) {
        if !self.session {
            while let Some(e) = self.events.get(self.cursor) {
                if e.at > t {
                    break;
                }
                if e.at == t {
                    cue(Cue::Start(e));
                }
                self.cursor += 1;
            }
            return;
        }
        let Some(p) = self.playing else { return };
        let c = &self.clips[p.clip];
        let Some(rel) = c.at(t, p) else {
            if t >= p.start + c.len {
                self.playing = None;
            }
            return;
        };
        if self.crel != Some(rel) {
            self.ccur = c.events.partition_point(|e| e.at < rel);
        }
        while let Some(e) = c.events.get(self.ccur) {
            if e.at != rel {
                break;
            }
            cue(Cue::Start(e));
            self.ccur += 1;
        }
        self.crel = Some(if c.looped && rel + 1 == c.len * c.passes as i64 { 0 } else { rel + 1 });
        if self.crel == Some(0) {
            self.ccur = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(at: i64, pitch: u8) -> NoteEvent {
        NoteEvent {
            at,
            len: 10,
            pitch,
            velocity: 1.0,
            expr: crate::NoteExpr::NONE,
            lane: 0,
            feed: 0,
            curves: 0,
            into: 0,
        }
    }

    /// Runs samples `from..to` in blocks of 7 and collects (sample, pitch) starts.
    fn run(s: &mut Sequencer, from: i64, to: i64) -> Vec<(i64, u8)> {
        let mut out = Vec::new();
        let mut t = from;
        while t < to {
            let n = 7.min(to - t) as usize;
            s.begin(Some(t), n);
            for k in 0..n as i64 {
                s.step(t + k, &|_| 0.0, |c| {
                    if let Cue::Start(e) = c {
                        out.push((t + k, e.pitch))
                    }
                });
            }
            t += n as i64;
        }
        out
    }

    #[test]
    fn clips_launch_on_time_loop_and_stop() {
        let mut s = Sequencer::new(vec![ev(5, 60), ev(50, 61), ev(120, 62)]);
        s.set_clips(vec![
            SessionClip {
                key: 1,
                events: vec![ev(0, 70), ev(10, 71)],
                len: 20,
                looped: true,
                passes: 1,
                clocked: vec![],
                live: vec![],
            },
            SessionClip {
                key: 2,
                events: vec![ev(3, 80)],
                len: 30,
                looped: false,
                passes: 1,
                clocked: vec![],
                live: vec![],
            },
        ]);
        assert_eq!(run(&mut s, 0, 40), vec![(5, 60)], "the arrangement plays");
        assert!(s.launch(Some(1), 45));
        assert!(!s.launch(Some(9), 45), "unknown clip");
        assert!(s.launch(Some(1), 45));
        // the arrangement note at 50 is replaced by the clip from 45 on
        assert_eq!(run(&mut s, 40, 90), vec![(45, 70), (55, 71), (65, 70), (75, 71), (85, 70)]);
        assert_eq!(s.playing(), Some(1));
        s.launch(Some(2), 100);
        assert_eq!(run(&mut s, 90, 200), vec![(95, 71), (103, 80)], "a one-shot plays once");
        assert_eq!(s.playing(), None);
        // stopped: the session still owns the track until handed back
        assert!(run(&mut s, 200, 300).is_empty());
        assert!(s.back_to_arrangement());
        assert_eq!(run(&mut s, 100, 130), vec![(120, 62)]);
    }

    #[test]
    fn launches_survive_recompiles_and_jumps() {
        let mut s = Sequencer::new(vec![]);
        let clip = SessionClip {
            key: 7,
            events: vec![ev(0, 70)],
            len: 16,
            looped: true,
            passes: 1,
            clocked: vec![],
            live: vec![],
        };
        s.set_clips(vec![clip.clone()]);
        s.launch(Some(7), 0);
        run(&mut s, 0, 20);
        let mut next = Sequencer::new(vec![]);
        next.set_clips(vec![
            SessionClip { key: 3, events: vec![], len: 4, looped: true, passes: 1, clocked: vec![], live: vec![] },
            clip,
        ]);
        next.adopt(&s);
        assert_eq!(next.playing(), Some(7));
        assert_eq!(run(&mut next, 20, 40), vec![(32, 70)], "same phase after the swap");
        // a jump back keeps the clip's phase
        assert_eq!(run(&mut next, 8, 20), vec![(16, 70)]);
    }

    #[test]
    fn a_transport_loop_does_not_disturb_what_is_launched() {
        // the transport loops 0..30, the clip is 20 long
        let clip = |key, pitch| SessionClip {
            key,
            events: vec![ev(0, pitch)],
            len: 20,
            looped: true,
            passes: 1,
            clocked: vec![],
            live: vec![],
        };
        let mut s = Sequencer::new(vec![ev(3, 60)]);
        s.set_clips(vec![clip(1, 70), clip(2, 80)]);
        s.launch(Some(1), 0);
        assert_eq!(run(&mut s, 0, 30), vec![(0, 70), (20, 70)]);
        s.wrapped(30);
        assert!(!s.begin(Some(0), 0), "no jump: held notes ring on");
        // 30 samples in, it is half way through and comes round at 40
        assert_eq!(run(&mut s, 0, 25), vec![(10, 70)]);
        // a launch for the loop's end waits for it, then lands at its start
        s.launch(Some(2), 30);
        assert_eq!(run(&mut s, 25, 30), vec![]);
        assert_eq!(s.playing(), Some(1));
        s.wrapped(30);
        assert_eq!(run(&mut s, 0, 25), vec![(0, 80), (20, 80)]);
        // and one for further round waits as long as it should
        s.launch(Some(1), 30 + 12);
        run(&mut s, 25, 30);
        s.wrapped(30);
        assert_eq!(run(&mut s, 0, 30), vec![(10, 80), (12, 70)]);
    }

    #[test]
    fn a_legato_launch_comes_in_where_it_is_told_with_its_held_notes() {
        let mut s = Sequencer::new(vec![]);
        let long = NoteEvent { len: 30, ..ev(0, 71) };
        s.set_clips(vec![
            SessionClip {
                key: 1,
                events: vec![ev(0, 70)],
                len: 40,
                looped: true,
                passes: 1,
                clocked: vec![],
                live: vec![],
            },
            SessionClip {
                key: 2,
                events: vec![long, ev(2, 72), ev(20, 73)],
                len: 40,
                looped: true,
                passes: 1,
                clocked: vec![],
                live: vec![],
            },
        ]);
        s.launch(Some(1), 0);
        run(&mut s, 0, 10);
        s.launch(Some(2), LaunchAt { at: 15, start: 0, pass: 0 });
        let mut got = Vec::new();
        s.begin(Some(10), 40);
        for t in 10..50 {
            s.step(t, &|_| 0.0, |c| {
                if let Cue::Start(e) = c {
                    got.push((t, e.pitch, e.len))
                }
            });
        }
        // the long note sounds for what is left of it; the short one is over
        assert_eq!(got, vec![(15, 71, 15), (20, 73, 10), (40, 71, 30), (42, 72, 10)]);
        // a cancelled launch never lands
        s.launch(Some(1), 60);
        s.cancel();
        run(&mut s, 50, 70);
        assert_eq!(s.playing(), Some(2));
    }

    #[test]
    fn a_clip_plays_its_passes_one_after_the_other_from_the_one_it_is_told() {
        let events: Vec<NoteEvent> = (0..3).map(|k| ev(k * 20, 70 + k as u8)).collect();
        let clip = |key, looped| SessionClip {
            key,
            events: events.clone(),
            len: 20,
            looped,
            passes: 3,
            clocked: vec![],
            live: vec![],
        };
        let mut s = Sequencer::new(vec![]);
        s.set_clips(vec![clip(1, true), clip(2, false)]);
        s.launch(Some(1), 5);
        assert_eq!(run(&mut s, 0, 80), vec![(5, 70), (25, 71), (45, 72), (65, 70)]);
        // it carries on over a recompile, and starts where a launch says
        let mut next = s.clone();
        next.adopt(&s);
        assert_eq!(run(&mut next, 80, 90), vec![(85, 71)]);
        next.launch(Some(1), LaunchAt { at: 100, start: 100, pass: 2 });
        assert_eq!(run(&mut next, 90, 130), vec![(100, 72), (120, 70)]);
        // a one-shot plays the pass it is told, and only that
        next.launch(Some(2), LaunchAt { at: 130, start: 130, pass: 4 });
        assert_eq!(run(&mut next, 130, 200), vec![(130, 71)]);
        assert_eq!(next.playing(), None);
        // a clock steps through the pass it starts with
        let steps = Clocked {
            until: 60,
            count: 6,
            notes: (0..6).map(|k| (k, ev(0, 60 + k as u8))).collect(),
            ..steps(0, 60, 0, true)
        };
        next.set_clips(vec![SessionClip { key: 3, events: vec![], clocked: vec![steps], ..clip(3, true) }]);
        next.launch(Some(3), LaunchAt { at: 200, start: 200, pass: 1 });
        let got: Vec<u8> = pulsed(&mut next, 200, 230, &[200, 210, 220], &[]).iter().map(|x| x.1).collect();
        assert_eq!(got, [62, 63, 64]);
    }

    /// Four steps of 10 samples, a note on each, the third half way in.
    fn steps(from: i64, until: i64, pitch: u8, restart: bool) -> Clocked {
        let notes = (0..4).map(|k| (k, NoteEvent { at: if k == 2 { 5 } else { 0 }, ..ev(0, pitch + k as u8) }));
        Clocked { from, until, clock: 0, restart, count: 4, step: 10.0, notes: notes.collect(), live: None }
    }

    /// Runs `from..to` with pulses (and resets) at the given samples.
    fn pulsed(s: &mut Sequencer, from: i64, to: i64, ticks: &[i64], resets: &[i64]) -> Vec<(i64, u8, i64)> {
        let mut out = Vec::new();
        s.begin(Some(from), (to - from) as usize);
        for t in from..to {
            if resets.contains(&t) {
                s.reset(0);
            }
            if ticks.contains(&t) {
                s.tick(0);
            }
            s.step(t, &|_| 0.0, |c| {
                if let Cue::Start(e) = c {
                    out.push((t, e.pitch, e.len))
                }
            });
        }
        out
    }

    #[test]
    fn each_pulse_plays_the_next_step_at_the_clocks_pace() {
        let mut s = Sequencer::new(vec![]);
        s.set_clocked(vec![steps(0, 1000, 60, true)]);
        // 20 apart, twice the grid: notes twice as long, the late one 10 in
        let got = pulsed(&mut s, 0, 100, &[0, 20, 40, 60, 80], &[]);
        assert_eq!(got, [(0, 60, 10), (20, 61, 20), (50, 62, 20), (60, 63, 20), (80, 60, 20)]);
        // a reset starts over, on its pulse or before it
        let got = pulsed(&mut s, 100, 160, &[100, 120, 140], &[120]);
        assert_eq!(got, [(100, 61, 20), (120, 60, 20), (140, 61, 20)]);
        // a jump too; past the end nothing plays
        assert_eq!(pulsed(&mut s, 500, 505, &[500], &[]), [(500, 60, 10)]);
        assert!(pulsed(&mut s, 1000, 1010, &[1000], &[]).is_empty());
    }

    #[test]
    fn a_count_carries_on_over_parts_and_recompiles_and_starts_with_a_clip() {
        let parts = || vec![steps(0, 50, 60, true), steps(50, 100, 70, false), steps(200, 300, 80, true)];
        let mut s = Sequencer::new(vec![]);
        s.set_clocked(parts());
        let p = |v: Vec<(i64, u8, i64)>| v.into_iter().map(|x| x.1).collect::<Vec<_>>();
        assert_eq!(p(pulsed(&mut s, 0, 60, &[0, 21, 51], &[])), [60, 61]);
        let mut next = Sequencer::new(vec![]);
        next.set_clocked(parts());
        next.adopt(&s);
        // the third step's note was on its way, 15 after its pulse
        assert_eq!(p(pulsed(&mut next, 60, 250, &[90, 210], &[])), [72, 73, 80]);
        // a launched clip counts from its start and wraps on its own steps
        let clip = SessionClip {
            key: 1,
            events: vec![],
            len: 30,
            looped: true,
            passes: 1,
            clocked: vec![steps(0, 30, 90, true)],
            live: vec![],
        };
        next.set_clips(vec![clip]);
        next.launch(Some(1), 260);
        assert_eq!(p(pulsed(&mut next, 250, 340, &[261, 271, 295, 305, 325], &[])), [90, 91, 93, 92, 90]);
        next.wrapped(300);
        assert_eq!(p(pulsed(&mut next, 40, 60, &[45], &[])), [91]);
    }
}
