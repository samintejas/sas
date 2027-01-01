//! Writing down what the launcher plays while recording: the same regions,
//! laid onto the timeline where they were heard.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use sat_doc::sat_time::Ticks;
use sat_doc::{ClipId, Document, Op, PlacementId, TrackId};

use crate::arrange_edit::{Batch, clear_range};
use crate::session::SessionView;

/// What a track plays from the launcher: a clip and where it counts from,
/// or nothing (the track is silent, whatever the arrangement has there).
type Heard = Option<(ClipId, Ticks)>;

/// A stretch of a track's time in the launcher.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stretch {
    track: TrackId,
    heard: Heard,
    from: Ticks,
    to: Ticks,
}

/// The launches of a recording so far.
#[derive(Debug, Clone, Default)]
pub struct LaunchRecord {
    /// What each track that has left the arrangement plays, and since when.
    now: BTreeMap<TrackId, (Heard, Ticks)>,
    /// What is over, the oldest first.
    done: Vec<Stretch>,
    /// When the launches that wait land, as of the last look.
    due: HashMap<TrackId, Ticks>,
}

fn heard(session: &SessionView, t: TrackId) -> Heard {
    Some((session.playing_in(t)?, session.started_in(t)?))
}

impl LaunchRecord {
    /// Starts at `at`, with what plays already.
    pub fn new(session: &SessionView, at: Ticks) -> LaunchRecord {
        let now = session.following.iter().map(|t| (*t, (heard(session, *t), at))).collect();
        LaunchRecord { now, ..LaunchRecord::default() }
    }

    fn close(&mut self, track: TrackId, heard: Heard, from: Ticks, to: Ticks) {
        if to > from {
            self.done.push(Stretch { track, heard, from, to });
        }
    }

    /// Notes when the launches that wait are due, before the session lands
    /// them.
    pub fn expect(&mut self, session: &SessionView) {
        let next = session.next.iter().filter(|(_, n)| !n.keep).map(|(t, n)| (*t, n.due.at));
        self.due = next.chain(session.queued.iter().map(|(t, d)| (*t, d.at))).collect();
    }

    /// The transport went from `from` to `to`, `laps` times round the loop
    /// or moved by hand; before the session moves along with it.
    pub fn jumped(&mut self, from: Ticks, to: Ticks, looped: bool) {
        let by = if looped { from - to } else { Ticks::ZERO };
        for (t, (heard, since)) in self.now.clone() {
            self.close(t, heard, since, from);
            let heard = heard.map(|(c, start)| (c, start - by));
            self.now.insert(t, (heard, to));
        }
        self.due.values_mut().for_each(|t| *t -= by);
    }

    /// Takes in what changed by the time the playhead is at `here`: what the
    /// session has landed since [`LaunchRecord::expect`].
    pub fn look(&mut self, doc: &Document, session: &SessionView, here: Ticks) {
        let tracks: BTreeSet<TrackId> = self.now.keys().chain(&session.following).copied().collect();
        for t in tracks {
            let (was, is) = (self.now.get(&t).copied(), heard(session, t));
            let follows = session.following.contains(&t);
            if was.is_some_and(|w| w.0 == is) && follows {
                continue;
            }
            // it came in on its line, which may be a little behind `here`
            let over = || {
                let (clip, start) = was?.0?;
                doc.clips.get(&clip).filter(|c| !c.looped).map(|c| start + c.length)
            };
            let at = match is {
                Some(_) => session.landed.get(&t).copied().or_else(|| session.started_in(t)),
                None if follows => self.due.get(&t).copied().filter(|d| *d <= here).or_else(over),
                None => None,
            };
            let at = at.unwrap_or(here).min(here);
            if let Some((heard, since)) = self.now.remove(&t) {
                self.close(t, heard, since, at);
            }
            if follows {
                self.now.insert(t, (is, at));
            }
        }
    }

    /// Ops that lay it all onto the timeline of `doc` up to `here`, in place
    /// of what was there on those tracks, and how many regions that makes.
    pub fn ops(mut self, doc: &Document, here: Ticks) -> (usize, Vec<Op>) {
        for (t, (heard, since)) in std::mem::take(&mut self.now) {
            self.close(t, heard, since, here);
        }
        let mut batch = Batch::new(doc);
        let mut laid = BTreeSet::new();
        for s in self.done {
            let clear = clear_range(batch.doc(), &BTreeSet::from([s.track]), s.from, s.to);
            batch.push(clear);
            let Some((clip, start)) = s.heard else { continue };
            let Some(c) = batch.doc().clips.get(&clip) else { continue };
            let rel = (s.from - start).0;
            let (offset, length) = match c.looped {
                true => (rel.rem_euclid(c.length.0.max(1)), s.to - s.from),
                false => (rel.max(0), (s.to - s.from).min(c.length - Ticks(rel.max(0)))),
            };
            let id = PlacementId::new();
            let place = Op::AddPlacement { id, clip, start: s.from, offset: Ticks(offset), length };
            if length > Ticks::ZERO && batch.push(vec![place]) {
                laid.insert(id);
            }
        }
        let n = laid.iter().filter(|p| batch.doc().placements.contains_key(p)).count();
        (n, batch.ops)
    }
}

#[cfg(test)]
mod tests {
    use sat_doc::{Color, History, SceneId};

    use super::*;
    use crate::session::Due;

    const BAR: i64 = 3840;

    fn set() -> (History, TrackId, ClipId, ClipId) {
        let mut h = History::new(Document::new(1), 20);
        let (t, op) = Op::add_track("t", None, 0);
        let clip = |looped| {
            let id = ClipId::new();
            let length = Ticks(BAR * 2);
            (id, Op::AddClip { id, track: t, name: "c".into(), color: Color(0), length, looped, seed: 0 })
        };
        let ((a, one), (b, two)) = (clip(true), clip(false));
        h.apply("set", [op, one, two]).unwrap();
        for c in [a, b] {
            let scene = SceneId::new();
            let add = Op::AddScene { id: scene, name: "s".into(), index: 0 };
            h.apply("slot", [add, Op::SetSlot { track: t, scene, clip: Some(c) }]).unwrap();
        }
        (h, t, a, b)
    }

    /// Where each region lies: clip, start, offset and length in beats.
    fn laid(doc: &Document) -> Vec<(ClipId, i64, i64, i64)> {
        let beats = |t: Ticks| t.0 / 960;
        let mut v: Vec<_> =
            doc.placements.values().map(|p| (p.clip, beats(p.start), beats(p.offset), beats(p.length))).collect();
        v.sort_by_key(|p| p.1);
        v
    }

    fn run(doc: &Document, s: &mut SessionView, r: &mut LaunchRecord, here: i64) {
        r.expect(s);
        s.advance(doc, Ticks(here));
        r.look(doc, s, Ticks(here));
    }

    #[test]
    fn launches_and_stops_are_laid_on_their_lines() {
        let (mut h, t, a, b) = set();
        // what the arrangement has there gives way
        let old = Op::AddPlacement {
            id: PlacementId::new(),
            clip: a,
            start: Ticks::ZERO,
            offset: Ticks::ZERO,
            length: Ticks(BAR * 20),
        };
        h.apply("old", [old]).unwrap();
        let doc = h.doc().clone();
        let mut s = SessionView::default();
        let mut r = LaunchRecord::new(&s, Ticks(0));
        s.queue(t, Due::new(Some(a), Ticks(BAR)));
        run(&doc, &mut s, &mut r, 10);
        run(&doc, &mut s, &mut r, BAR + 37);
        s.queue(t, Due::new(Some(b), Ticks(BAR * 6)));
        run(&doc, &mut s, &mut r, BAR * 5);
        run(&doc, &mut s, &mut r, BAR * 6 + 11);
        // it plays out by itself, then is launched again and stopped
        run(&doc, &mut s, &mut r, BAR * 9);
        s.queue(t, Due::new(Some(a), Ticks(BAR * 10)));
        run(&doc, &mut s, &mut r, BAR * 10 + 5);
        s.queue(t, Due::new(None, Ticks(BAR * 11)));
        run(&doc, &mut s, &mut r, BAR * 11 + 5);
        let (n, ops) = r.ops(&doc, Ticks(BAR * 12));
        h.apply("record", ops).unwrap();
        assert_eq!(n, 3);
        let v = laid(h.doc());
        assert_eq!(v[..4], [(a, 0, 0, 4), (a, 4, 0, 20), (b, 24, 0, 8), (a, 40, 0, 4)]);
        // (what is left of the old one after all that)
        assert_eq!((v.len(), v[4].1, v[4].3), (5, 48, 32));
    }

    #[test]
    fn what_goes_round_the_loop_is_laid_over_the_last_lap() {
        let (mut h, t, a, _) = set();
        let doc = h.doc().clone();
        let mut s = SessionView::default();
        s.queue(t, Due::new(Some(a), Ticks(0)));
        s.advance(&doc, Ticks(0));
        // recording starts with it playing, two beats in
        let mut r = LaunchRecord::new(&s, Ticks(BAR / 2));
        run(&doc, &mut s, &mut r, BAR * 2);
        // three bars round
        r.jumped(Ticks(BAR * 3), Ticks(0), true);
        s.wrapped(Ticks(BAR * 3));
        run(&doc, &mut s, &mut r, BAR);
        let (n, ops) = r.ops(&doc, Ticks(BAR));
        h.apply("record", ops).unwrap();
        assert_eq!(n, 2);
        assert_eq!(laid(h.doc()), [(a, 0, 4, 4), (a, 4, 4, 8)]);
    }
}
