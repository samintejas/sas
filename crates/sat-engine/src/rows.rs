//! Modules that work only where the timeline has a block for them: a track's
//! [`TrackRows`] know where that is, in the arrangement and in the clips the
//! launcher plays, and the schedule tells the modules ([`Turn`]) at the very
//! sample a block starts or ends. A module holds what it was told last as an
//! [`On`], with the short ramps that keep the change from clicking.

use sat_dsp::sync::SongAt;

use crate::LaunchAt;
use crate::latency::Behind;
use crate::schedule::NodeId;

/// A stretch of a row where the module works, in samples: of the timeline
/// in the arrangement, from the clip's start in a clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    /// First sample.
    pub start: i64,
    /// The sample after the last.
    pub end: i64,
    /// Where its block's left edge is: before `start` when a cut took the
    /// block's start away.
    pub edge: i64,
}

/// A clip as the launcher plays a row of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipRow {
    /// The clip's key.
    pub key: u64,
    /// Its length in samples (at least 1).
    pub len: i64,
    /// Loops; otherwise plays once.
    pub looped: bool,
    /// Where the module works in it, in order, none over another.
    pub on: Vec<Stretch>,
}

/// Where a module is in a node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    /// The track's instrument or fx node.
    pub node: NodeId,
    /// In the instrument's control patch, not in its voices.
    pub control: bool,
    /// Its slot there.
    pub slot: u16,
}

/// What a module is told when a block of it starts or ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turn {
    /// Off from the next sample on.
    Off,
    /// On, the next sample being this many after its block's left edge.
    On(i64),
    /// On, in no block (the song is stopped).
    Free,
}

/// A module's row.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Where the module runs.
    pub seats: Vec<Seat>,
    /// Where it works in the arrangement, in order, none over another.
    pub arranged: Vec<Stretch>,
    /// Where it works in the track's clips.
    pub clips: Vec<ClipRow>,
    /// For each seat: how late it hears the song, in samples, and what it
    /// was told (the age being the next sample's).
    pub(crate) told: Vec<(i64, Option<Turn>)>,
}

impl Row {
    /// A row nothing has been told of yet.
    pub fn new(seats: Vec<Seat>, arranged: Vec<Stretch>, clips: Vec<ClipRow>) -> Row {
        let told = vec![(0, None); seats.len()];
        Row { seats, arranged, clips, told }
    }
}

/// The rows of a track, and what its launcher plays.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackRows {
    /// The nodes that play the track's clips: they are told of launches.
    pub players: Vec<NodeId>,
    /// The rows.
    pub rows: Vec<Row>,
    /// The launcher plays the track (else the arrangement does).
    launcher: bool,
    /// The clip launched and the sample it started at.
    playing: Option<(u64, i64)>,
    pending: Option<(Option<u64>, LaunchAt)>,
}

impl TrackRows {
    /// The rows of the track whose clips `players` play. A track has them
    /// even with no row, so that one made while it plays knows what does.
    pub fn new(players: Vec<NodeId>, rows: Vec<Row>) -> TrackRows {
        TrackRows { players, rows, ..TrackRows::default() }
    }

    /// Goes on with what `old` was playing. (The modules know what they
    /// were told last: see [`On::turn`].)
    pub(crate) fn adopt(&mut self, old: &TrackRows) {
        (self.launcher, self.playing, self.pending) = (old.launcher, old.playing, old.pending);
    }

    pub(crate) fn launch(&mut self, clip: Option<u64>, at: LaunchAt) {
        self.pending = Some((clip, at));
    }

    pub(crate) fn cancel(&mut self) {
        self.pending = None;
    }

    /// Plays the launcher's clips only, from `at` on.
    pub(crate) fn follow(&mut self, at: LaunchAt) {
        if !self.launcher && self.pending.is_none() {
            self.launch(None, at);
        }
    }

    pub(crate) fn back_to_arrangement(&mut self) {
        (self.launcher, self.playing, self.pending) = (false, None, None);
    }

    /// The transport looped back `by` samples.
    pub(crate) fn wrapped(&mut self, by: i64) {
        if let Some((_, start)) = &mut self.playing {
            *start -= by;
        }
        if let Some((_, at)) = &mut self.pending {
            *at = at.back(by);
        }
    }

    /// Takes the launch over for good once every seat has reached it.
    pub(crate) fn settle(&mut self, playhead: i64) {
        let late = self.rows.iter().flat_map(|r| &r.told).map(|t| t.0).max().unwrap_or(0);
        if let Some((clip, at)) = self.pending
            && playhead - late >= at.at
        {
            (self.launcher, self.playing, self.pending) = (true, clip.map(|c| (c, at.start)), None);
        }
    }

    /// Calls `tell` for every seat whose module changes at `playhead`, and
    /// gives how many samples later the next change may be.
    pub(crate) fn run(&mut self, playhead: i64, wrap: Option<(i64, i64)>, tell: &mut impl FnMut(Seat, Turn)) -> i64 {
        let TrackRows { rows, launcher, playing, pending, .. } = self;
        let mut next = i64::MAX;
        for r in rows {
            for (seat, (lat, told)) in r.seats.iter().zip(&mut r.told) {
                let head = playhead - *lat;
                let (launcher, playing) = match pending {
                    Some((clip, at)) if head >= at.at => (true, clip.map(|c| (c, at.start))),
                    Some((_, at)) => {
                        next = next.min(at.at - head);
                        (*launcher, *playing)
                    }
                    None => (*launcher, *playing),
                };
                let (on, left) = if launcher {
                    launched(&r.clips, playing, head)
                } else {
                    let pos = Behind { lat: *lat, wrap }.at(playhead);
                    // just after the song loops, a late module is still
                    // before the loop's end
                    if let Some((start, _)) = wrap.filter(|w| playhead >= w.0 && head < w.0) {
                        next = next.min(start - head);
                    }
                    stretch(&r.arranged, pos)
                };
                next = next.min(left);
                let turn = on.map_or(Turn::Off, Turn::On);
                if *told != Some(turn) {
                    tell(*seat, turn);
                    *told = Some(turn);
                }
            }
        }
        next.max(1)
    }

    /// The song went on by `n` samples.
    pub(crate) fn advance(&mut self, n: i64) {
        for (_, told) in self.rows.iter_mut().flat_map(|r| &mut r.told) {
            if let Some(Turn::On(age)) = told {
                *age += n;
            }
        }
    }

    /// The song is stopped: every module works, to be played by hand.
    pub(crate) fn free(&mut self, tell: &mut impl FnMut(Seat, Turn)) {
        for r in &mut self.rows {
            for (seat, (_, told)) in r.seats.iter().zip(&mut r.told) {
                if *told != Some(Turn::Free) {
                    tell(*seat, Turn::Free);
                    *told = Some(Turn::Free);
                }
            }
        }
    }
}

/// How far `pos` is from the left edge of the block it is in, if it is in
/// one, and how many samples later that may change.
fn stretch(on: &[Stretch], pos: i64) -> (Option<i64>, i64) {
    let i = on.partition_point(|s| s.end <= pos);
    match on.get(i) {
        Some(s) if s.start <= pos => (Some(pos - s.edge), s.end - pos),
        Some(s) => (None, s.start - pos),
        None => (None, i64::MAX),
    }
}

/// The same in the launched clip, `head` being where the launcher is.
fn launched(clips: &[ClipRow], playing: Option<(u64, i64)>, head: i64) -> (Option<i64>, i64) {
    let Some((key, start)) = playing else { return (None, i64::MAX) };
    let Some(c) = clips.iter().find(|c| c.key == key) else { return (None, i64::MAX) };
    let rel = head - start;
    if rel < 0 {
        return (None, -rel);
    }
    if !c.looped && rel >= c.len {
        return (None, i64::MAX);
    }
    let at = rel.rem_euclid(c.len);
    let (on, left) = stretch(&c.on, at);
    (on, left.min(c.len - at))
}

/// What a module was told, and its level: 1 on, 0 off. Sample `s` counts
/// from the start of the job (the stretch the schedule runs in one go).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct On {
    turn: Turn,
    /// The level before the job's first sample.
    from: f32,
    /// It has run: a change from here on is a fade.
    ran: bool,
}

impl Default for On {
    fn default() -> On {
        On { turn: Turn::Free, from: 1.0, ran: false }
    }
}

impl On {
    /// Tells the module. True if it starts over: it comes on, or jumps to
    /// another place in a block.
    pub(crate) fn turn(&mut self, turn: Turn) -> bool {
        let new = self.turn != turn;
        self.turn = turn;
        if !self.ran {
            self.from = self.goal();
        }
        new && matches!(turn, Turn::On(_))
    }

    /// Goes on from `old`.
    pub(crate) fn adopt(&mut self, old: &On) {
        *self = On { ran: true, ..*old };
    }

    /// Fully on, with nothing to work out.
    pub(crate) fn plain(&self) -> bool {
        self.from == 1.0 && self.turn == Turn::Free
    }

    fn goal(&self) -> f32 {
        if self.turn == Turn::Off { 0.0 } else { 1.0 }
    }

    /// The level holds over the job.
    pub(crate) fn holds(&self) -> Option<f32> {
        (self.from == self.goal()).then_some(self.from)
    }

    /// The level at sample `s`, moving by `step` a sample.
    pub(crate) fn level(&self, s: i64, step: f32) -> f32 {
        let by = step * (s + 1) as f32;
        if self.goal() > 0.5 { (self.from + by).min(1.0) } else { (self.from - by).max(0.0) }
    }

    /// The level of a modulator: on at once, as it starts over there, and
    /// off over a moment.
    pub(crate) fn control(&self, s: i64, step: f32) -> f32 {
        if self.goal() > 0.5 { 1.0 } else { self.level(s, step) }
    }

    /// `n` samples have run.
    pub(crate) fn advance(&mut self, n: usize, step: f32, control: bool) {
        if n > 0 {
            self.from = if control { self.control(n as i64 - 1, step) } else { self.level(n as i64 - 1, step) };
            self.ran = true;
            if let Turn::On(age) = &mut self.turn {
                *age += n as i64;
            }
        }
    }

    /// The song as the module counts it: in a block, from its left edge.
    pub(crate) fn song(&self, now: &SongAt) -> SongAt {
        match self.turn {
            Turn::On(age) => {
                let beat = age as f64 * now.inc;
                SongAt { beat, bar: beat / now.bar_beats, ..*now }
            }
            _ => *now,
        }
    }

    /// Something for a random module to draw other numbers from in every
    /// block: where the block's left edge is in the song.
    pub(crate) fn salt(&self, now: &SongAt) -> u32 {
        match self.turn {
            Turn::On(age) => {
                let edge = ((now.beat - age as f64 * now.inc) * 16.0).round() as i64 as u32;
                edge.wrapping_mul(0x9e37_79b1) >> 8
            }
            _ => 0,
        }
    }
}

/// How fast an effect fades in and out, and a modulator out, in levels a
/// sample.
pub(crate) fn fx_step(sr: f32) -> f32 {
    1.0 / (0.005 * sr)
}

/// See [`fx_step`].
pub(crate) fn control_step(sr: f32) -> f32 {
    1.0 / (0.002 * sr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seat() -> Seat {
        Seat { node: NodeId(1), control: false, slot: 0 }
    }

    /// Every change in the first `to` samples, running jobs up to `job`.
    fn turns(t: &mut TrackRows, to: i64, job: i64) -> Vec<(i64, Turn)> {
        let (mut p, mut out) = (0, Vec::new());
        while p < to {
            let n = t.run(p, None, &mut |_, x| out.push((p, x))).min(job).min(to - p);
            t.settle(p);
            t.advance(n);
            p += n;
        }
        out
    }

    fn rows() -> TrackRows {
        let s = |start, end, edge| Stretch { start, end, edge };
        let clip = ClipRow { key: 7, len: 100, looped: true, on: vec![s(0, 30, 0), s(50, 60, 45)] };
        let row = Row::new(vec![seat()], vec![s(100, 200, 100), s(200, 250, 200), s(300, 400, 280)], vec![clip]);
        TrackRows::new(vec![NodeId(2)], vec![row])
    }

    #[test]
    fn a_module_turns_at_the_sample_its_blocks_start_and_end() {
        for job in [1, 7, 64, 1000] {
            let want = [
                (0, Turn::Off),
                (100, Turn::On(0)),
                (200, Turn::On(0)),
                (250, Turn::Off),
                (300, Turn::On(20)),
                (400, Turn::Off),
            ];
            assert_eq!(turns(&mut rows(), 500, job), want, "{job}");
        }
    }

    #[test]
    fn a_launched_clip_brings_its_own_blocks_and_loops_with_them() {
        for job in [1, 7, 1000] {
            let mut t = rows();
            t.launch(Some(7), LaunchAt { at: 110, start: 110, pass: 0 });
            let want = [
                (0, Turn::Off),
                (100, Turn::On(0)),
                (110, Turn::On(0)),
                (140, Turn::Off),
                (160, Turn::On(5)),
                (170, Turn::Off),
                (210, Turn::On(0)),
                (240, Turn::Off),
            ];
            assert_eq!(turns(&mut t, 250, job), want, "{job}");
        }
    }

    #[test]
    fn a_late_module_turns_as_much_later() {
        let mut t = rows();
        t.rows[0].told[0].0 = 10;
        t.launch(Some(7), LaunchAt { at: 110, start: 110, pass: 0 });
        let got: Vec<i64> = turns(&mut t, 200, 64).iter().map(|x| x.0).collect();
        assert_eq!(got, [0, 110, 120, 150, 170, 180]);
    }

    #[test]
    fn the_level_ramps_and_holds() {
        let mut on = On::default();
        on.turn(Turn::Off);
        assert_eq!(on.holds(), Some(0.0), "off from the start");
        let mut on = On::default();
        on.advance(1, 0.25, false);
        on.turn(Turn::Off);
        assert_eq!((on.level(0, 0.25), on.level(3, 0.25), on.level(9, 0.25)), (0.75, 0.0, 0.0));
        on.advance(2, 0.25, false);
        on.turn(Turn::On(0));
        assert_eq!((on.level(0, 0.25), on.level(5, 0.25), on.control(0, 0.25)), (0.75, 1.0, 1.0));
        assert_eq!(on.holds(), None);
        on.advance(2, 0.25, false);
        assert_eq!(on.holds(), Some(1.0));
    }
}
