//! The session: clips in slots, launched from the clip launcher beside the
//! arrangement (a column per scene, a slot per track row). Launching waits
//! for the project's launch quantization (the next bar by default); a track that has launched a clip follows the
//! session, overriding its arrangement clips (its automation still plays)
//! until the set goes back to the arrangement.

use std::collections::{HashMap, HashSet};

use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_theme::Theme;
use vello::kurbo::Rect;

use crate::arrange::TransportView;
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};

/// Width of a cell's launch triangle area.
pub const PLAY_W: f64 = 22.0;

/// What the session is doing, as the app has asked the engine.
///
/// Every time in it is a tick of the timeline. With the transport looping a
/// launch may lie past the loop's end: it is then that far into the next
/// time round, and [`SessionView::wrapped`] moves everything back when the
/// transport does, as the engine does with what it plays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionView {
    /// The clip each track is playing.
    pub playing: HashMap<TrackId, ClipId>,
    /// Launches (a clip, or a stop) waiting for their line.
    pub queued: HashMap<TrackId, Due>,
    /// Tracks whose clips come from the launcher instead of the arrangement.
    pub following: HashSet<TrackId>,
    /// Tracks whose automation comes from the launcher (the arrangement's
    /// lanes are ignored) instead of the arrangement.
    pub auto: HashSet<TrackId>,
    /// Where each playing clip counts from: when it started, or earlier for
    /// one that came in part way through.
    pub started: HashMap<TrackId, Ticks>,
    /// The slot being recorded into, and where recording starts.
    pub recording: Option<(TrackId, SceneId, Ticks)>,
    /// Tracks whose playing clip is being overdubbed.
    pub overdub: HashSet<TrackId>,
    /// The automation clip each automation lane plays, by its parameter.
    pub lanes: HashMap<ParamTarget, ClipId>,
    /// Automation clip launches (or stops) waiting for their line.
    pub lane_queued: HashMap<ParamTarget, Due>,
    /// Where each playing automation clip counts from.
    pub lane_started: HashMap<ParamTarget, Ticks>,
    /// The scene each playing clip was launched in (one clip can sit in
    /// several).
    pub scenes: HashMap<ColKey, SceneId>,
    /// When each playing clip came in; follow actions count from here.
    pub landed: HashMap<ColKey, Ticks>,
    /// What each playing clip's follow action does next.
    pub next: HashMap<ColKey, Next>,
    /// State of the dice follow actions roll.
    pub dice: u64,
    /// The pass through its clip each playing track started with: one with
    /// dice in it plays something else in each (see
    /// [`sat_modules::dice::passes`]).
    pub pass: HashMap<TrackId, u32>,
    /// The pass each clip that has played starts with next: it goes on
    /// where it left off.
    pub then: HashMap<ClipId, u32>,
}

/// A launch (a clip, or a stop with none) waiting to land.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Due {
    /// The clip, or `None` for a stop.
    pub clip: Option<ClipId>,
    /// When it lands.
    pub at: Ticks,
    /// How far into the clip it comes in (zero: at its start).
    pub phase: Ticks,
    /// The scene the clip was launched in.
    pub scene: Option<SceneId>,
}

impl Due {
    /// `clip` from its start (or a stop) at `at`.
    pub fn new(clip: Option<ClipId>, at: Ticks) -> Due {
        Due { clip, at, phase: Ticks::ZERO, scene: None }
    }

    /// The same, launched in `scene`.
    pub fn in_scene(self, scene: Option<SceneId>) -> Due {
        Due { scene, ..self }
    }
}

/// A follow action on its way: chosen as soon as the clip comes in, so the
/// engine has it well before it is due.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Next {
    /// What it launches. When it only plays on, the clip itself.
    pub due: Due,
    /// It plays on: nothing is launched, the choice comes up again.
    pub keep: bool,
    /// The settings and clip length it was worked out from.
    from: (Follow, Ticks),
}

/// A column of launcher slots: a track's clips, or the automation clips
/// of one of its parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Col<'a> {
    /// A track's note and audio clips.
    Track(TrackId),
    /// The automation clips driving a parameter.
    Lane(&'a ParamTarget),
}

/// [`Col`], owned.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ColKey {
    /// A track's note and audio clips.
    Track(TrackId),
    /// The automation clips driving a parameter.
    Lane(ParamTarget),
}

impl Col<'_> {
    /// It, owned.
    pub fn key(&self) -> ColKey {
        match self {
            Col::Track(t) => ColKey::Track(*t),
            Col::Lane(x) => ColKey::Lane((*x).clone()),
        }
    }
}

impl ColKey {
    /// It, borrowed.
    pub fn col(&self) -> Col<'_> {
        match self {
            ColKey::Track(t) => Col::Track(*t),
            ColKey::Lane(x) => Col::Lane(x),
        }
    }

    /// The column `clip` goes in.
    pub fn of(clip: &Clip) -> ColKey {
        clip.auto.clone().map_or(ColKey::Track(clip.track), ColKey::Lane)
    }

    /// The clip in its slot in `scene`.
    pub fn slot(&self, doc: &Document, scene: SceneId) -> Option<ClipId> {
        match self {
            ColKey::Track(t) => doc.slots.get(&(scene, *t)).copied(),
            ColKey::Lane(x) => doc.auto_slots.get(&(scene, x.clone())).copied(),
        }
    }

    /// The op that puts `clip` in its slot in `scene`, or empties it.
    pub fn set_slot(&self, scene: SceneId, clip: Option<ClipId>) -> Op {
        match self {
            ColKey::Track(t) => Op::SetSlot { scene, track: *t, clip },
            ColKey::Lane(x) => Op::SetAutoSlot { scene, target: x.clone(), clip },
        }
    }
}

/// What pressing a clip's launch triangle does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Launches it.
    Launch,
    /// Stops it (a toggle clip that plays).
    Stop,
    /// Takes its launch back (a toggle clip still waiting).
    Cancel,
}

impl SessionView {
    /// Lands the launches whose line has come, follow actions included;
    /// returns true if anything changed. A one-shot clip that has played
    /// out stops, unless a follow action is still to come.
    pub fn advance(&mut self, doc: &Document, playhead: Ticks) -> bool {
        let due: Vec<ColKey> = (self.queued.iter().filter(|(_, d)| d.at <= playhead))
            .map(|(t, _)| ColKey::Track(*t))
            .chain(self.lane_queued.iter().filter(|(_, d)| d.at <= playhead).map(|(x, _)| ColKey::Lane(x.clone())))
            .collect();
        let follows: Vec<ColKey> =
            self.next.iter().filter(|(_, n)| n.due.at <= playhead).map(|(k, _)| k.clone()).collect();
        let mut changed = !due.is_empty() || !follows.is_empty();
        for k in due {
            if let Some(d) = self.unqueue(&k) {
                self.land(doc, k, d);
            }
        }
        for k in follows {
            // (gone if a launch landed at the same time)
            let Some(n) = self.next.remove(&k) else { continue };
            if !n.keep {
                self.land(doc, k, n.due);
            } else if n.due.clip.and_then(|c| doc.clips.get(&c)).is_some_and(|c| c.looped) {
                self.landed.insert(k, n.due.at);
            } else {
                self.stop(&k);
            }
        }
        let ended: Vec<ColKey> = self
            .columns()
            .filter(|(k, c)| {
                let Some(clip) = doc.clips.get(c) else { return true };
                !clip.looped
                    && !self.next.contains_key(k)
                    && self.started_in(k.col()).is_some_and(|s| playhead >= s + clip.length)
            })
            .map(|(k, _)| k)
            .collect();
        changed |= !ended.is_empty();
        for k in ended {
            if let ColKey::Track(t) = &k
                && let (Some(c), Some(n)) = (self.playing.get(t).copied(), self.left_at(doc, *t, playhead))
            {
                self.then.insert(c, n);
            }
            self.stop(&k);
        }
        changed
    }

    /// Every column playing something, with its clip.
    fn columns(&self) -> impl Iterator<Item = (ColKey, ClipId)> + '_ {
        let tracks = self.playing.iter().map(|(t, c)| (ColKey::Track(*t), *c));
        tracks.chain(self.lanes.iter().map(|(x, c)| (ColKey::Lane(x.clone()), *c)))
    }

    /// The pass through its clip that launch `d` in column `k` starts with.
    pub fn pass_at(&self, doc: &Document, k: &ColKey, d: Due) -> u32 {
        let (ColKey::Track(t), Some(c)) = (k, d.clip) else { return 0 };
        if self.playing.get(t) == Some(&c) { self.left_at(doc, *t, d.at) } else { self.then.get(&c).copied() }
            .unwrap_or(0)
    }

    /// The pass after the one track `t`'s clip is in just before `at`.
    fn left_at(&self, doc: &Document, t: TrackId, at: Ticks) -> Option<u32> {
        let (clip, start) = (doc.clips.get(self.playing.get(&t)?)?, *self.started.get(&t)?);
        let len = clip.length.0.max(1);
        let times = ((at - start).0.max(1) + len - 1) / len;
        let times = if clip.looped { times } else { 1 };
        let n = sat_modules::dice::passes(doc, clip.id) as i64;
        Some(((self.pass.get(&t).copied().unwrap_or(0) as i64 + times) % n) as u32)
    }

    fn land(&mut self, doc: &Document, k: ColKey, d: Due) {
        self.next.remove(&k);
        let pass = self.pass_at(doc, &k, d);
        if let ColKey::Track(t) = &k {
            if let (Some(c), Some(n)) = (self.playing.get(t).copied(), self.left_at(doc, *t, d.at)) {
                self.then.insert(c, n);
            }
            self.following.insert(*t);
            // a clip carrying envelopes takes over the track's automation;
            // one without hands it back to the arrangement
            if d.clip.is_some_and(|c| takes_over(doc, c)) {
                self.auto.insert(*t);
            } else {
                self.auto.remove(t);
            }
        }
        let Some(c) = d.clip else { return self.stop(&k) };
        match &k {
            ColKey::Track(t) => {
                self.playing.insert(*t, c);
                self.started.insert(*t, d.at - d.phase);
                self.pass.insert(*t, pass);
            }
            ColKey::Lane(x) => {
                self.lanes.insert(x.clone(), c);
                self.lane_started.insert(x.clone(), d.at - d.phase);
            }
        }
        match d.scene {
            Some(s) => self.scenes.insert(k.clone(), s),
            None => self.scenes.remove(&k),
        };
        self.landed.insert(k, d.at);
    }

    fn stop(&mut self, k: &ColKey) {
        match k {
            ColKey::Track(t) => {
                self.playing.remove(t);
                self.started.remove(t);
                self.pass.remove(t);
            }
            ColKey::Lane(x) => {
                self.lanes.remove(x);
                self.lane_started.remove(x);
            }
        }
        self.scenes.remove(k);
        self.landed.remove(k);
        self.next.remove(k);
    }

    /// Forgets what a column plays and waits for: it is back with the
    /// arrangement.
    pub fn forget(&mut self, k: &ColKey) {
        self.unqueue(k);
        self.stop(k);
        if let ColKey::Track(t) = k {
            self.following.remove(t);
            self.auto.remove(t);
        }
    }

    /// Puts a launch in the queue, in place of what waited there. The
    /// follow action that was coming gives way to it.
    pub fn queue(&mut self, k: ColKey, d: Due) {
        self.next.remove(&k);
        match k {
            ColKey::Track(t) => self.queued.insert(t, d),
            ColKey::Lane(x) => self.lane_queued.insert(x, d),
        };
    }

    /// Takes the launch waiting in a column back out.
    pub fn unqueue(&mut self, k: &ColKey) -> Option<Due> {
        match k {
            ColKey::Track(t) => self.queued.remove(t),
            ColKey::Lane(x) => self.lane_queued.remove(x),
        }
    }

    /// The transport looped back by `by`: everything moves with it.
    pub fn wrapped(&mut self, by: Ticks) {
        let starts = self.started.values_mut().chain(self.lane_started.values_mut()).chain(self.landed.values_mut());
        let dues = self.queued.values_mut().chain(self.lane_queued.values_mut());
        let dues = dues.chain(self.next.values_mut().map(|n| &mut n.due)).map(|d| &mut d.at);
        for t in starts.chain(dues).chain(self.recording.as_mut().map(|r| &mut r.2)) {
            *t -= by;
        }
    }

    /// The playhead was moved from `from` to `to`. Clips keep their place
    /// on the grid, and follow actions the times round they have left:
    /// returns those that moved, to be sent again.
    pub fn located(&mut self, doc: &Document, from: Ticks, to: Ticks) -> Vec<(ColKey, Due)> {
        let mut out = Vec::new();
        for (k, n) in &mut self.next {
            let clip = match k {
                ColKey::Track(t) => self.playing.get(t),
                ColKey::Lane(x) => self.lanes.get(x),
            };
            let Some(clip) = clip.and_then(|c| doc.clips.get(c)).filter(|c| c.looped) else { continue };
            let Some(landed) = self.landed.get_mut(k) else { continue };
            let len = clip.length.0.max(1);
            let round = |t: Ticks| (t.0 - landed.0).div_euclid(len);
            let by = Ticks((round(to) - round(from).max(0)) * len);
            *landed += by;
            n.due.at += by;
            if !n.keep {
                out.push((k.clone(), n.due));
            }
        }
        out
    }

    /// `clip` (or a stop) landing in column `k` at `at`: a legato clip
    /// comes in where the one it replaces has got to.
    pub fn due(&self, doc: &Document, k: &ColKey, clip: Option<ClipId>, scene: Option<SceneId>, at: Ticks) -> Due {
        let phase = (|| {
            let new = clip.and_then(|c| doc.clips.get(&c)).filter(|c| c.launch.legato)?;
            let old = self.playing_in(k.col()).filter(|c| *c != new.id).and_then(|c| doc.clips.get(&c))?;
            let rel = (at - self.started_in(k.col())?).0;
            let rel = if old.looped { rel.rem_euclid(old.length.0.max(1)) } else { rel };
            if !(0..old.length.0).contains(&rel) {
                // it had played out
                return None;
            }
            Some(Ticks(if new.looped { rel.rem_euclid(new.length.0.max(1)) } else { rel }))
        })();
        Due { clip, at, phase: phase.unwrap_or(Ticks::ZERO), scene }
    }

    /// Keeps the follow actions of the playing clips up to date: picks one
    /// for every clip that has just come in, and picks again where the
    /// clip, its settings or the slots changed. Returns what the engine
    /// should be told, in order: a launch, or `None` to drop the one it has.
    pub fn follow(&mut self, doc: &Document, playhead: Ticks) -> Vec<(ColKey, Option<Due>)> {
        let mut out = Vec::new();
        let playing: HashMap<ColKey, ClipId> = self.columns().collect();
        let stale: Vec<ColKey> = self
            .next
            .iter()
            .filter(|(k, n)| {
                let clip = playing.get(k).and_then(|c| doc.clips.get(c));
                clip.is_none_or(|c| c.launch.follow != Some(n.from.0) || c.length != n.from.1)
                    || n.due.scene.is_some_and(|s| k.slot(doc, s) != n.due.clip)
                    || n.due.clip.is_some_and(|c| !doc.clips.contains_key(&c))
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in stale {
            if self.next.remove(&k).is_some_and(|n| !n.keep) {
                out.push((k, None));
            }
        }
        for (k, c) in playing {
            if self.next.contains_key(&k) || self.queued_in(k.col()).is_some() {
                continue;
            }
            let Some(clip) = doc.clips.get(&c) else { continue };
            let (Some(f), Some(landed)) = (clip.launch.follow, self.landed.get(&k).copied()) else { continue };
            let every = follow_len(doc, clip, f, landed).0.max(1);
            // the first time it comes up from here on
            let n = ((playhead - landed).0.div_euclid(every) + 1).max(1);
            let at = landed + Ticks(every * n);
            let action = if self.roll() < f.chance as f64 { f.a } else { f.b };
            let (due, keep) = match self.target(doc, &k, c, action) {
                None => (Due::new(Some(c), at), true),
                Some((clip, scene)) => (self.due(doc, &k, clip, scene, at), false),
            };
            self.next.insert(k.clone(), Next { due, keep, from: (f, clip.length) });
            if !keep {
                out.push((k, Some(due)));
            }
        }
        out
    }

    /// What `action` launches after clip `c` in column `k`: a clip and its
    /// scene, or a stop; `None` to play on.
    fn target(
        &mut self,
        doc: &Document,
        k: &ColKey,
        c: ClipId,
        action: FollowAction,
    ) -> Option<(Option<ClipId>, Option<SceneId>)> {
        let here = self.scenes.get(k).copied().filter(|s| k.slot(doc, *s) == Some(c));
        let slot = |s: SceneId| k.slot(doc, s).map(|c| (Some(c), Some(s)));
        match action {
            FollowAction::None => return None,
            FollowAction::Stop => return Some((None, None)),
            FollowAction::Again => return Some((Some(c), here)),
            FollowAction::Scene(s) => return slot(s),
            _ => {}
        }
        // the slots around it with no gap between
        let scenes: Vec<SceneId> = doc.scenes.iter().map(|s| s.id).collect();
        let i = match here {
            Some(h) => scenes.iter().position(|s| *s == h)?,
            None => scenes.iter().position(|s| k.slot(doc, *s) == Some(c))?,
        };
        let full = |i: &usize| k.slot(doc, scenes[*i]).is_some();
        let lo = (0..i).rev().take_while(full).last().unwrap_or(i);
        let hi = (i + 1..scenes.len()).take_while(full).last().unwrap_or(i);
        let n = hi - lo + 1;
        let at = i - lo;
        let to = match action {
            FollowAction::Previous => (at + n - 1) % n,
            FollowAction::Next => (at + 1) % n,
            FollowAction::First => 0,
            FollowAction::Last => n - 1,
            FollowAction::Any => (self.roll() * n as f64) as usize % n,
            // alone in its group there is no other
            FollowAction::Other if n == 1 => return None,
            _ => (at + 1 + (self.roll() * (n - 1) as f64) as usize % (n - 1)) % n,
        };
        slot(scenes[lo + to])
    }

    /// A random number from 0 up to 1 (splitmix64).
    fn roll(&mut self) -> f64 {
        self.dice = self.dice.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.dice;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// What pressing the launch triangle of `clip`, in column `k`'s slot in
    /// `scene`, does.
    pub fn press(&self, doc: &Document, k: &ColKey, scene: Option<SceneId>, clip: ClipId) -> Press {
        if doc.clips.get(&clip).is_none_or(|c| c.launch.mode != LaunchMode::Toggle) {
            return Press::Launch;
        }
        match self.queued_in(k.col()) {
            Some(d) if d.clip == Some(clip) && d.scene == scene => Press::Cancel,
            // already stopping, or something else is coming: this one instead
            Some(_) => Press::Launch,
            None if self.plays(k.col(), scene, clip) => Press::Stop,
            None => Press::Launch,
        }
    }

    /// Whether any track takes its clips or automation from the launcher.
    pub fn any_launcher(&self) -> bool {
        !self.following.is_empty()
            || !self.auto.is_empty()
            || !self.queued.is_empty()
            || !self.lanes.is_empty()
            || !self.lane_queued.is_empty()
    }

    /// Whether anything on `t` (its clips, its automation or one of its
    /// lanes) has left the arrangement for the launcher; for a group, on
    /// any track in it.
    pub fn away(&self, doc: &Document, t: TrackId) -> bool {
        let on = |x: TrackId| x == t || doc.is_within(x, t);
        self.following.iter().chain(&self.auto).chain(self.queued.keys()).any(|x| on(*x))
            || self.lanes.keys().chain(self.lane_queued.keys()).any(|x| doc.target_track(x).is_some_and(on))
    }

    /// The clip playing in a column.
    pub fn playing_in(&self, col: Col<'_>) -> Option<ClipId> {
        match col {
            Col::Track(t) => self.playing.get(&t).copied(),
            Col::Lane(x) => self.lanes.get(x).copied(),
        }
    }

    /// Whether a column plays `clip` from its slot in `scene` (a clip can
    /// sit in several slots; only the one launched is playing).
    pub fn plays(&self, col: Col<'_>, scene: Option<SceneId>, clip: ClipId) -> bool {
        self.playing_in(col) == Some(clip)
            && self.scenes.get(&col.key()).is_none_or(|s| scene.is_none_or(|here| *s == here))
    }

    /// The launch (a clip, or a stop) waiting in a column.
    pub fn queued_in(&self, col: Col<'_>) -> Option<Due> {
        match col {
            Col::Track(t) => self.queued.get(&t).copied(),
            Col::Lane(x) => self.lane_queued.get(x).copied(),
        }
    }

    /// Where the clip playing in a column counts from.
    pub fn started_in(&self, col: Col<'_>) -> Option<Ticks> {
        match col {
            Col::Track(t) => self.started.get(&t).copied(),
            Col::Lane(x) => self.lane_started.get(x).copied(),
        }
    }

    /// Back to the arrangement: nothing plays or waits.
    pub fn clear(&mut self) {
        let dice = self.dice;
        let recording = self.recording;
        *self = SessionView { dice, recording, ..SessionView::default() };
    }
}

/// Whether launching `clip` takes over its track's automation.
pub fn takes_over(doc: &Document, clip: ClipId) -> bool {
    doc.clips.get(&clip).is_some_and(|c| !c.envelopes.is_empty())
}

/// How long `clip`, come in at `landed`, plays before follow action `f`.
fn follow_len(doc: &Document, clip: &Clip, f: Follow, landed: Ticks) -> Ticks {
    match f.after {
        FollowAfter::Loops(n) => Ticks(clip.length.0 * n as i64),
        FollowAfter::Bars(n) => {
            let bar = doc.meter_map().map_or(Ticks::quarters(4), |m| m.sig_at(landed.max(Ticks::ZERO)).bar_len());
            Ticks(bar.0 * n as i64)
        }
    }
}

/// The tick a launch made at `playhead` waits for: the next beat, bar or
/// bar group line the project's launch quantization asks for (see
/// [`LaunchQuant`]). With the loop on, a line past the loop's end is the
/// loop's end: where the transport goes back to the start.
pub fn launch_tick(doc: &Document, playhead: Ticks, playing: bool) -> Ticks {
    launch_line(doc, doc.launch_quant, playhead, playing)
}

/// [`launch_tick`] for a launch quantized to `quant`.
pub fn launch_line(doc: &Document, quant: LaunchQuant, playhead: Ticks, playing: bool) -> Ticks {
    if !playing || quant == LaunchQuant::None {
        return playhead;
    }
    let Ok(m) = doc.meter_map() else { return playhead };
    let bar = m.bar_beat(playhead).bar;
    let next_bar = m.bar_start(bar + 1);
    let every = |n: i64| m.bar_start((bar.div_euclid(n) + 1) * n);
    let within = |g: i64| {
        // the next beat or half bar, never past the bar line
        let bs = m.bar_start(bar);
        Ticks(bs.0 + ((playhead.0 - bs.0) / g + 1) * g).min(next_bar)
    };
    let next = match quant {
        LaunchQuant::None => playhead,
        LaunchQuant::Sixteenth => within(sat_doc::sat_time::PPQ / 4),
        LaunchQuant::Eighth => within(sat_doc::sat_time::PPQ / 2),
        LaunchQuant::Beat => within(sat_doc::sat_time::PPQ),
        LaunchQuant::HalfBar => within((next_bar.0 - m.bar_start(bar).0) / 2),
        LaunchQuant::Bar => next_bar,
        LaunchQuant::Bars2 => every(2),
        LaunchQuant::Bars4 => every(4),
        LaunchQuant::Bars8 => every(8),
    };
    let l = doc.loop_range;
    if l.enabled && l.end > l.start && playhead < l.end { next.min(l.end) } else { next }
}

/// What is under a point in the clip launcher.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionHit {
    /// A scene's launch triangle.
    Scene(SceneId),
    /// A scene's name: dragged onto the timeline it goes into the song.
    SceneName(SceneId),
    /// A clip's launch triangle.
    Launch(TrackId, SceneId, ClipId),
    /// A clip's body, in a scene's slot: select it.
    Select(SceneId, ClipId),
    /// A group's cell in a scene: launch its tracks' clips there.
    Group(TrackId, SceneId),
    /// An empty slot: stop that track (double-click: a new clip there).
    Stop(TrackId, SceneId),
    /// An empty slot on an armed track (or the slot recording): record a
    /// clip into it (or finish the one recording).
    Record(TrackId, SceneId),
    /// An automation clip's launch triangle, in its lane's row.
    LaneLaunch(LaneId, SceneId, ClipId),
    /// An empty slot in an automation lane's row, in a scene: stop the lane.
    LaneStop(LaneId, SceneId),
    /// Stop every clip.
    StopAll,
    /// Add a scene.
    AddScene,
    /// Nothing.
    Nothing,
}

/// The tracks a column launches: itself, or a group's tracks (all depths).
pub fn tracks_of(doc: &Document, col: TrackId) -> Vec<TrackId> {
    match doc.tracks.get(&col) {
        Some(t) if t.kind == TrackKind::Group => doc
            .tracks_in_order()
            .into_iter()
            .filter(|x| *x != col && doc.tracks[x].kind == TrackKind::Track && doc.is_within(*x, col))
            .collect(),
        Some(_) => vec![col],
        None => Vec::new(),
    }
}

/// One session slot to draw: its track, the clip in it, whether the track
/// follows the session and the queued-launch blink phase.
#[derive(Debug, Clone, Copy)]
pub struct Slot<'d> {
    /// The column: a track, or one of its automation lanes.
    pub col: Col<'d>,
    /// The scene the slot is in.
    pub scene: SceneId,
    /// The clip in the slot.
    pub clip: Option<&'d Clip>,
    /// The track follows the session.
    pub follows: bool,
    /// Blink phase for queued launches.
    pub blink: bool,
    /// The track is armed to record notes: empty slots record.
    pub armed: bool,
    /// This slot is recording.
    pub recording: bool,
    /// Its clip plays live (a cable moves a generator's knob).
    pub live: bool,
    /// Its clip sits in other slots too: they are linked copies.
    pub linked: bool,
    /// The clip's new name, while it is being typed.
    pub typing: Option<&'d str>,
}

/// How many launcher slots `clip` sits in.
pub fn slots_of(doc: &Document, clip: ClipId) -> usize {
    doc.slots.values().chain(doc.auto_slots.values()).filter(|c| **c == clip).count()
}

/// Draws a session slot in `cell`: a clip with its launch triangle, play
/// progress and queued/selected outlines, or an empty slot's stop square.
/// The session view and the launcher beside the arrangement both use it.
pub fn draw_slot(
    p: &mut Painter<'_>,
    th: &Theme,
    view: &SessionView,
    selected_clip: Option<ClipId>,
    transport: &TransportView,
    slot: &Slot<'_>,
    cell: Rect,
) {
    let c = &th.c;
    let (col, blink, follows) = (slot.col, slot.blink, slot.follows);
    match slot.clip {
        Some(clip) => {
            let ccol = th.track(clip.color.0);
            let playing = view.plays(col, Some(slot.scene), clip.id);
            let here = |d: &Due| d.clip == Some(clip.id) && d.scene.is_none_or(|s| s == slot.scene);
            // a follow action's clip blinks like a launch in its last bar
            let soon = |n: &&Next| !n.keep && n.due.at - transport.playhead <= Ticks::quarters(4);
            let next = view.next.get(&col.key()).filter(soon).map(|n| n.due);
            let queued = view.queued_in(col).or(next).is_some_and(|d| here(&d));
            let sel = selected_clip == Some(clip.id);
            p.rect(cell, if playing { ccol.mix(c.bg_base, 0.88) } else { ccol.mix(c.bg_base, 0.3) });
            let play_w = PLAY_W.min(cell.height().max(16.0));
            let play_r = Rect::new(cell.x0, cell.y0, cell.x0 + play_w, cell.y1);
            let tri = Rect::new(
                play_r.center().x - 5.0,
                cell.center().y - 5.0,
                play_r.center().x + 5.0,
                cell.center().y + 5.0,
            );
            let tcol = if playing {
                th.on_color
            } else if queued && blink {
                c.accent_primary
            } else {
                c.text_secondary
            };
            icons::draw(p, Icon::Play, tri, tcol);
            let ink = if playing { th.on_color } else { c.text_strong };
            if playing && matches!(col, Col::Track(t) if view.overdub.contains(&t)) {
                // overdubbing: the launch area turns red
                p.rect(play_r, c.accent_danger);
                icons::draw(p, Icon::Play, tri, c.text_max);
            }
            // a clip carrying automation shows a small envelope at its right
            let env_w = if clip.envelopes.is_empty() || clip.is_auto() { 0.0 } else { 16.0 };
            let live_w =
                if slot.live { live_badge(p, th, cell.x1 - 4.0 - env_w, cell.center().y, playing) } else { 0.0 };
            // small marks: it is a linked copy, it has a follow action
            // (in the corner of a tall slot, beside the name in a low one)
            let tall = cell.height() >= 40.0;
            let (mut mark_x, mark_y) =
                if tall { (cell.x1 - 5.0, cell.y0 + 10.0) } else { (cell.x1 - 4.0 - env_w - live_w, cell.center().y) };
            for (on, icon) in [(clip.launch.follow.is_some(), Icon::Follow), (slot.linked, Icon::Link)] {
                if on {
                    let r = Rect::new(mark_x - 11.0, mark_y - 5.5, mark_x, mark_y + 5.5);
                    icons::draw(p, icon, r, ink.alpha(0.75));
                    mark_x -= 14.0;
                }
            }
            let tag_w = if tall { env_w + live_w } else { cell.x1 - 4.0 - mark_x };
            p.text_fit(
                cell.x0 + play_w + 1.0,
                cell.center().y,
                slot.typing.unwrap_or(&clip.name),
                &TextStyle::sans(11.5, ink),
                cell.width() - play_w - 4.0 - tag_w,
            );
            if env_w > 0.0 {
                let r = Rect::new(cell.x1 - 17.0, cell.center().y - 6.0, cell.x1 - 5.0, cell.center().y + 6.0);
                icons::draw(p, Icon::Envelope, r, ink.alpha(0.8));
            }
            if playing && let Some(start) = view.started_in(col) {
                // how far through its loop the clip is
                let len = clip.length.0.max(1) as f64;
                let f = ((transport.playhead.0 - start.0) as f64).rem_euclid(len) / len;
                let bar = Rect::new(cell.x0, cell.y1 - 2.0, cell.x0 + cell.width() * f, cell.y1);
                p.rect(bar, th.on_color.alpha(0.6));
            }
            if queued {
                p.rrect_stroke(cell, 0.0, 1.0, if blink { c.accent_primary } else { c.border_default });
            }
            if sel {
                p.rrect_stroke(cell, 0.0, 1.0, c.text_max);
            }
        }
        None if slot.recording => {
            // recording: red, the dot blinking until recording starts
            let start = view.recording.map_or(Ticks::ZERO, |(_, _, s)| s);
            let waiting = transport.playhead < start || transport.count_in.is_some();
            p.rect(cell, c.accent_danger.alpha(0.55));
            let dot = Rect::new(cell.x0 + 6.0, cell.center().y - 5.0, cell.x0 + 16.0, cell.center().y + 5.0);
            let lit = !waiting || blink;
            icons::draw(p, Icon::Record, dot, if lit { c.text_max } else { c.accent_danger });
            p.text_fit(
                cell.x0 + 22.0,
                cell.center().y,
                if waiting { "waiting" } else { "recording" },
                &TextStyle::mono(11.0, c.text_max),
                cell.width() - 26.0,
            );
        }
        None if slot.armed => {
            // an armed track's empty slot records
            let r =
                Rect::new(cell.center().x - 5.0, cell.center().y - 5.0, cell.center().x + 5.0, cell.center().y + 5.0);
            icons::draw(p, Icon::Record, r, c.accent_danger.alpha(0.75));
        }
        None => {
            // empty slots stop the track: bright while it plays something
            // to stop, blinking once a stop is queued (until it lands)
            let stopping = view.queued_in(col).filter(|d| d.clip.is_none());
            let live = view.playing_in(col).is_some() || view.queued_in(col).is_some_and(|d| d.clip.is_some());
            let sq =
                Rect::new(cell.center().x - 3.0, cell.center().y - 3.0, cell.center().x + 3.0, cell.center().y + 3.0);
            let col = match stopping {
                Some(_) if blink => c.accent_primary,
                Some(_) => c.text_max,
                None if live => c.text_primary,
                None if follows => c.text_secondary.alpha(0.7),
                None => c.border_default,
            };
            if stopping.is_some() {
                p.rrect_stroke(cell, 0.0, 1.0, if blink { c.accent_primary } else { c.border_default });
            }
            p.rect(sq, col);
        }
    }
}

/// Draws the small "live" tag of a clip that plays live, its right edge at
/// `x1`, and returns the width it takes (with a gap).
pub fn live_badge(p: &mut Painter<'_>, th: &Theme, x1: f64, cy: f64, on_color: bool) -> f64 {
    let st = TextStyle::mono(9.0, if on_color { th.on_color } else { th.c.accent_primary });
    let w = p.fonts.measure("live", &st) as f64 + 8.0;
    let r = Rect::new(x1 - w, cy - 6.5, x1, cy + 6.5);
    p.rrect_stroke(r.inset(-0.5), 3.0, 1.0, st.color.alpha(0.8));
    p.text(r.center().x, cy, "live", &st, Align::Center);
    w + 4.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launches_wait_for_the_next_bar_inside_the_loop() {
        let mut doc = Document::new(1);
        let bar = Ticks::quarters(4);
        assert_eq!(launch_tick(&doc, Ticks(10), true), bar);
        assert_eq!(launch_tick(&doc, Ticks(10), false), Ticks(10), "stopped: now");
        doc.loop_range = LoopRange { start: bar, end: Ticks(bar.0 * 3), enabled: true };
        assert_eq!(launch_tick(&doc, Ticks(bar.0 * 2 + 5), true), Ticks(bar.0 * 3), "the loop's end");
        doc.loop_range.end = Ticks(bar.0 * 2 + bar.0 / 2);
        assert_eq!(launch_tick(&doc, Ticks(bar.0 * 2 + 5), true), doc.loop_range.end, "before the next bar");
    }

    #[test]
    fn launch_quantization_picks_the_line_launches_wait_for() {
        let mut doc = Document::new(1);
        let bar = Ticks::quarters(4).0;
        let at = Ticks(bar * 5 + 10); // early in bar 6
        let wait = |doc: &Document| launch_tick(doc, at, true).0;
        doc.launch_quant = LaunchQuant::None;
        assert_eq!(wait(&doc), at.0);
        doc.launch_quant = LaunchQuant::Beat;
        assert_eq!(wait(&doc), bar * 5 + Ticks::QUARTER.0);
        doc.launch_quant = LaunchQuant::HalfBar;
        assert_eq!(wait(&doc), bar * 5 + bar / 2);
        doc.launch_quant = LaunchQuant::Bar;
        assert_eq!(wait(&doc), bar * 6);
        doc.launch_quant = LaunchQuant::Bars2;
        assert_eq!(wait(&doc), bar * 6);
        doc.launch_quant = LaunchQuant::Bars4;
        assert_eq!(wait(&doc), bar * 8);
        doc.launch_quant = LaunchQuant::Bars8;
        assert_eq!(wait(&doc), bar * 8);
        // late in a bar, a beat never waits past the bar line
        doc.launch_quant = LaunchQuant::Beat;
        assert_eq!(launch_tick(&doc, Ticks(bar * 6 - 5), true).0, bar * 6);
        assert_eq!(LaunchQuant::Bars8.next(false), LaunchQuant::None);
        assert_eq!(LaunchQuant::None.next(true), LaunchQuant::Bars8);
    }

    #[test]
    fn queued_launches_play_on_their_bar() {
        let d = crate::fixture::fixture();
        let doc = &d.doc;
        let mut v = SessionView::default();
        let s1 = doc.scenes[0].id;
        let drums = doc.tracks.values().find(|t| t.name == "drums").unwrap().id;
        let clip = doc.slots[&(s1, drums)];
        v.queue(ColKey::Track(drums), Due::new(Some(clip), Ticks::quarters(4)));
        assert!(!v.advance(doc, Ticks::quarters(2)));
        assert!(v.advance(doc, Ticks::quarters(4)));
        assert_eq!(v.playing.get(&drums), Some(&clip));
        assert!(v.following.contains(&drums));
        let rhythm = doc.tracks.values().find(|t| t.kind == TrackKind::Group).unwrap().id;
        assert!(tracks_of(doc, rhythm).contains(&drums));
        v.clear();
        assert!(v.playing.is_empty() && v.following.is_empty());
    }

    const BAR: i64 = Ticks::QUARTER.0 * 4;

    /// A track with a 1-bar clip per scene (none where `slots` says so),
    /// and scene ids.
    fn column(slots: &[bool]) -> (Document, ColKey, Vec<SceneId>, Vec<Option<ClipId>>) {
        let mut doc = Document::new(1);
        let (t, op) = Op::add_track("a", None, 0);
        apply(&mut doc, op).unwrap();
        let (mut scenes, mut clips) = (Vec::new(), Vec::new());
        for (i, full) in slots.iter().enumerate() {
            let scene = SceneId::new();
            apply(&mut doc, Op::AddScene { id: scene, name: format!("{i}"), index: i }).unwrap();
            scenes.push(scene);
            clips.push(full.then(|| {
                let id = ClipId::new();
                let (name, color, length) = (format!("{i}"), Color(0), Ticks(BAR));
                apply(&mut doc, Op::AddClip { id, track: t, name, color, length, looped: true, seed: 0 }).unwrap();
                apply(&mut doc, Op::SetSlot { scene, track: t, clip: Some(id) }).unwrap();
                id
            }));
        }
        (doc, ColKey::Track(t), scenes, clips)
    }

    fn follows(doc: &mut Document, clip: ClipId, a: FollowAction, after: FollowAfter) {
        let follow = Some(Follow { a, after, ..Follow::default() });
        apply(doc, Op::SetClipLaunch { clip, launch: ClipLaunch { follow, ..Default::default() } }).unwrap();
    }

    fn start(v: &mut SessionView, doc: &Document, k: &ColKey, clip: Option<ClipId>, scene: SceneId) {
        v.queue(k.clone(), Due::new(clip, Ticks::ZERO).in_scene(Some(scene)));
        assert!(v.advance(doc, Ticks::ZERO));
    }

    #[test]
    fn follow_actions_go_round_their_group_of_neighbouring_slots() {
        // three clips together, a gap, and one on its own
        let (mut doc, k, sc, c) = column(&[true, true, true, false, true]);
        let to = |doc: &mut Document, from: usize, a: FollowAction| {
            follows(doc, c[from].unwrap(), a, FollowAfter::Loops(1));
            let mut v = SessionView::default();
            start(&mut v, doc, &k, c[from], sc[from]);
            let out = v.follow(doc, Ticks::ZERO);
            assert!(v.follow(doc, Ticks(10)).is_empty(), "chosen once");
            out.first().map(|(_, d)| {
                let d = d.unwrap();
                assert_eq!(d.at, Ticks(BAR));
                d.scene.and_then(|s| sc.iter().position(|x| *x == s))
            })
        };
        assert_eq!(to(&mut doc, 0, FollowAction::Next), Some(Some(1)));
        assert_eq!(to(&mut doc, 2, FollowAction::Next), Some(Some(0)), "round to the first");
        assert_eq!(to(&mut doc, 0, FollowAction::Previous), Some(Some(2)));
        assert_eq!(to(&mut doc, 1, FollowAction::First), Some(Some(0)));
        assert_eq!(to(&mut doc, 1, FollowAction::Last), Some(Some(2)));
        assert_eq!(to(&mut doc, 1, FollowAction::Again), Some(Some(1)));
        assert_eq!(to(&mut doc, 4, FollowAction::Next), Some(Some(4)), "alone: itself");
        assert_eq!(to(&mut doc, 4, FollowAction::Other), None, "no other: it plays on");
        assert_eq!(to(&mut doc, 0, FollowAction::Scene(sc[4])), Some(Some(4)));
        assert_eq!(to(&mut doc, 0, FollowAction::Scene(sc[3])), None, "an empty slot: it plays on");
        assert_eq!(to(&mut doc, 0, FollowAction::Stop), Some(None));
        assert_eq!(to(&mut doc, 0, FollowAction::None), None);
    }

    #[test]
    fn follow_actions_land_and_carry_on_over_a_transport_loop() {
        let (mut doc, k, sc, c) = column(&[true, true]);
        let ColKey::Track(t) = k else { unreachable!() };
        follows(&mut doc, c[0].unwrap(), FollowAction::Next, FollowAfter::Loops(3));
        follows(&mut doc, c[1].unwrap(), FollowAction::Next, FollowAfter::Bars(2));
        let mut v = SessionView::default();
        start(&mut v, &doc, &k, c[0], sc[0]);
        assert_eq!(v.follow(&doc, Ticks::ZERO), vec![(k.clone(), Some(v.next[&k].due))]);
        // the transport loops over 2 bars: the third time round ends in the
        // second pass
        assert!(!v.advance(&doc, Ticks(BAR * 2 - 1)));
        v.wrapped(Ticks(BAR * 2));
        assert_eq!(v.next[&k].due.at, Ticks(BAR));
        assert!(!v.advance(&doc, Ticks(BAR - 1)));
        assert!(v.advance(&doc, Ticks(BAR + 5)));
        assert_eq!(v.playing[&t], c[1].unwrap());
        assert_eq!(v.started[&t], Ticks(BAR), "from its own line, however late the frame");
        assert!(v.plays(k.col(), Some(sc[1]), c[1].unwrap()));
        // and the next one is under way
        v.follow(&doc, Ticks(BAR + 5));
        assert_eq!((v.next[&k].due.at, v.next[&k].due.clip), (Ticks(BAR * 3), c[0]));
    }

    #[test]
    fn a_launch_or_an_edit_replaces_the_follow_action_coming() {
        let (mut doc, k, sc, c) = column(&[true, true]);
        follows(&mut doc, c[0].unwrap(), FollowAction::Next, FollowAfter::Loops(4));
        let mut v = SessionView::default();
        start(&mut v, &doc, &k, c[0], sc[0]);
        v.follow(&doc, Ticks::ZERO);
        // pressing something queues it instead; taking it back brings the
        // follow action back
        v.queue(k.clone(), Due::new(None, Ticks(BAR)));
        assert!(v.next.is_empty() && v.follow(&doc, Ticks(1)).is_empty());
        v.unqueue(&k);
        assert_eq!(v.follow(&doc, Ticks(1)).len(), 1);
        // a changed setting drops the old one and sends the new
        follows(&mut doc, c[0].unwrap(), FollowAction::Next, FollowAfter::Loops(1));
        let out = v.follow(&doc, Ticks(BAR + 1));
        assert_eq!(out[0], (k.clone(), None));
        assert_eq!(out[1].1.unwrap().at, Ticks(BAR * 2), "the next time it comes round");
        // so does emptying the slot it was going to
        apply(&mut doc, k.set_slot(sc[1], None)).unwrap();
        let out = v.follow(&doc, Ticks(BAR + 2));
        assert_eq!((out[0].1, out[1].1.unwrap().clip), (None, c[0]), "alone now: itself");
        // and switching it off
        apply(&mut doc, Op::SetClipLaunch { clip: c[0].unwrap(), launch: Default::default() }).unwrap();
        assert_eq!(v.follow(&doc, Ticks(BAR + 3)), vec![(k.clone(), None)]);
        assert!(v.next.is_empty());
    }

    #[test]
    fn chance_picks_between_the_two_actions() {
        let (mut doc, k, sc, c) = column(&[true, true]);
        let follow = Some(Follow { a: FollowAction::Stop, b: FollowAction::Next, chance: 0.25, ..Follow::default() });
        let launch = ClipLaunch { follow, ..Default::default() };
        apply(&mut doc, Op::SetClipLaunch { clip: c[0].unwrap(), launch }).unwrap();
        let mut v = SessionView { dice: 7, ..Default::default() };
        let mut stops = 0;
        for _ in 0..2000 {
            start(&mut v, &doc, &k, c[0], sc[0]);
            v.follow(&doc, Ticks::ZERO);
            stops += v.next[&k].due.clip.is_none() as u32;
        }
        assert!((400..600).contains(&stops), "{stops}");
    }

    #[test]
    fn playing_on_rolls_again_and_a_one_shot_waits_for_its_action() {
        let (mut doc, k, sc, c) = column(&[true, true]);
        let ColKey::Track(t) = k else { unreachable!() };
        follows(&mut doc, c[0].unwrap(), FollowAction::None, FollowAfter::Loops(2));
        let mut v = SessionView::default();
        start(&mut v, &doc, &k, c[0], sc[0]);
        v.follow(&doc, Ticks::ZERO);
        v.advance(&doc, Ticks(BAR * 2));
        assert_eq!(v.started[&t], Ticks::ZERO, "it was not started again");
        v.follow(&doc, Ticks(BAR * 2));
        assert_eq!(v.next[&k].due.at, Ticks(BAR * 4));
        // a one-shot bar with two bars to its action stays in its slot
        let props = ClipProps { looped: Some(false), ..Default::default() };
        apply(&mut doc, Op::UpdateClip { id: c[0].unwrap(), props }).unwrap();
        follows(&mut doc, c[0].unwrap(), FollowAction::Next, FollowAfter::Bars(2));
        let mut v = SessionView::default();
        start(&mut v, &doc, &k, c[0], sc[0]);
        v.follow(&doc, Ticks::ZERO);
        v.advance(&doc, Ticks(BAR + 1));
        assert_eq!(v.playing.get(&t), c[0].as_ref());
        v.advance(&doc, Ticks(BAR * 2));
        assert_eq!(v.playing.get(&t), c[1].as_ref());
    }

    #[test]
    fn moving_the_playhead_keeps_the_rounds_left() {
        let (mut doc, k, sc, c) = column(&[true, true]);
        follows(&mut doc, c[0].unwrap(), FollowAction::Next, FollowAfter::Loops(4));
        let mut v = SessionView::default();
        start(&mut v, &doc, &k, c[0], sc[0]);
        v.follow(&doc, Ticks::ZERO);
        // in its second time round, on to bar 21: the second there too
        let out = v.located(&doc, Ticks(BAR + 9), Ticks(BAR * 20 + 3));
        assert_eq!(out, vec![(k.clone(), Due { at: Ticks(BAR * 23), ..v.next[&k].due })]);
        assert!(v.follow(&doc, Ticks(BAR * 20 + 3)).is_empty());
        // and back to the start
        v.located(&doc, Ticks(BAR * 20 + 3), Ticks::ZERO);
        assert_eq!(v.next[&k].due.at, Ticks(BAR * 3));
    }

    #[test]
    fn legato_comes_in_where_the_old_clip_was_and_toggles_stop() {
        let (mut doc, k, sc, c) = column(&[true, true]);
        let (a, b) = (c[0].unwrap(), c[1].unwrap());
        let props = ClipProps { length: Some(Ticks(BAR * 4)), ..Default::default() };
        apply(&mut doc, Op::UpdateClip { id: a, props }).unwrap();
        let mut v = SessionView::default();
        start(&mut v, &doc, &k, c[0], sc[0]);
        let at = Ticks(BAR * 5 + BAR / 2);
        assert_eq!(v.due(&doc, &k, Some(b), Some(sc[1]), at).phase, Ticks::ZERO);
        let set = |doc: &mut Document, clip, mode, legato| {
            let launch = ClipLaunch { mode, legato, ..Default::default() };
            apply(doc, Op::SetClipLaunch { clip, launch }).unwrap();
        };
        set(&mut doc, b, LaunchMode::Toggle, true);
        let d = v.due(&doc, &k, Some(b), Some(sc[1]), at);
        assert_eq!(d.phase, Ticks(BAR / 2), "a bar and a half into four, in a one-bar region");
        assert_eq!(v.press(&doc, &k, Some(sc[1]), b), Press::Launch);
        v.queue(k.clone(), d);
        assert_eq!(v.press(&doc, &k, Some(sc[1]), b), Press::Cancel);
        v.advance(&doc, at);
        assert_eq!(v.started_in(k.col()), Some(Ticks(BAR * 5)));
        assert_eq!(v.press(&doc, &k, Some(sc[1]), b), Press::Stop);
        // started from its beginning again, not from itself
        assert_eq!(v.due(&doc, &k, Some(b), Some(sc[1]), at).phase, Ticks::ZERO);
        assert_eq!(v.press(&doc, &k, Some(sc[0]), a), Press::Launch);
    }

    #[test]
    fn a_clip_in_two_slots_plays_in_the_one_launched() {
        let (mut doc, k, sc, c) = column(&[true, false, true]);
        apply(&mut doc, k.set_slot(sc[1], c[0])).unwrap();
        follows(&mut doc, c[0].unwrap(), FollowAction::Next, FollowAfter::Loops(1));
        let mut v = SessionView::default();
        start(&mut v, &doc, &k, c[0], sc[1]);
        assert!(v.plays(k.col(), Some(sc[1]), c[0].unwrap()));
        assert!(!v.plays(k.col(), Some(sc[0]), c[0].unwrap()));
        v.follow(&doc, Ticks::ZERO);
        assert_eq!(v.next[&k].due.clip, c[2], "next from the slot it plays in");
    }
}
