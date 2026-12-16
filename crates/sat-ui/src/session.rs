//! The session: clips in slots, launched from the clip launcher beside the
//! arrangement (a column per scene, a slot per track row). Launching waits
//! for the project's launch quantization (the next bar by default); a track that has launched a clip follows the
//! session, overriding its arrangement clips (its automation still plays)
//! until the set goes back to the arrangement.

use std::collections::{HashMap, HashSet};

use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_theme::{Rgba, Theme};
use vello::kurbo::Rect;

use crate::arrange::TransportView;
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};

/// Width of a cell's launch triangle area.
pub const PLAY_W: f64 = 22.0;

/// What the session is doing, as the app has asked the engine.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionView {
    /// The clip each track is playing.
    pub playing: HashMap<TrackId, ClipId>,
    /// Launches (a clip, or a stop) waiting for their bar.
    pub queued: HashMap<TrackId, (Option<ClipId>, Ticks)>,
    /// Tracks whose clips come from the launcher instead of the arrangement.
    pub following: HashSet<TrackId>,
    /// Tracks whose automation comes from the launcher (the arrangement's
    /// lanes are ignored) instead of the arrangement.
    pub auto: HashSet<TrackId>,
    /// When each playing clip started.
    pub started: HashMap<TrackId, Ticks>,
    /// The slot being recorded into, and where recording starts.
    pub recording: Option<(TrackId, SceneId, Ticks)>,
    /// Tracks whose playing clip is being overdubbed.
    pub overdub: HashSet<TrackId>,
    /// The automation clip each automation lane plays, by its parameter.
    pub lanes: HashMap<ParamTarget, ClipId>,
    /// Automation clip launches (or stops) waiting for their line.
    pub lane_queued: HashMap<ParamTarget, (Option<ClipId>, Ticks)>,
    /// When each playing automation clip started.
    pub lane_started: HashMap<ParamTarget, Ticks>,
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

impl SessionView {
    /// Promotes launches whose bar has come; returns true if anything changed.
    /// A one-shot clip that has played out stops.
    pub fn advance(&mut self, doc: &Document, playhead: Ticks) -> bool {
        let due: Vec<TrackId> = self.queued.iter().filter(|(_, (_, at))| *at <= playhead).map(|(t, _)| *t).collect();
        let mut changed = !due.is_empty();
        for t in due {
            let (clip, at) = self.queued.remove(&t).unwrap();
            self.following.insert(t);
            match clip {
                Some(c) => {
                    self.playing.insert(t, c);
                    self.started.insert(t, at);
                }
                None => {
                    self.playing.remove(&t);
                }
            }
        }
        let ended: Vec<TrackId> = self
            .playing
            .iter()
            .filter(|(t, c)| {
                let Some(clip) = doc.clips.get(c) else { return true };
                !clip.looped && self.started.get(t).is_some_and(|s| playhead >= *s + clip.length)
            })
            .map(|(t, _)| *t)
            .collect();
        changed |= !ended.is_empty();
        for t in ended {
            self.playing.remove(&t);
        }
        // automation lanes the same way
        let due: Vec<ParamTarget> =
            self.lane_queued.iter().filter(|(_, (_, at))| *at <= playhead).map(|(x, _)| x.clone()).collect();
        changed |= !due.is_empty();
        for x in due {
            let (clip, at) = self.lane_queued.remove(&x).unwrap();
            match clip {
                Some(c) => {
                    self.lanes.insert(x.clone(), c);
                    self.lane_started.insert(x, at);
                }
                None => {
                    self.lanes.remove(&x);
                }
            }
        }
        let ended: Vec<ParamTarget> = self
            .lanes
            .iter()
            .filter(|(x, c)| {
                let Some(clip) = doc.clips.get(c) else { return true };
                !clip.looped && self.lane_started.get(*x).is_some_and(|s| playhead >= *s + clip.length)
            })
            .map(|(x, _)| x.clone())
            .collect();
        changed |= !ended.is_empty();
        for x in ended {
            self.lanes.remove(&x);
        }
        changed
    }

    /// Whether any track takes its clips or automation from the launcher.
    pub fn any_launcher(&self) -> bool {
        !self.following.is_empty()
            || !self.auto.is_empty()
            || !self.queued.is_empty()
            || !self.lanes.is_empty()
            || !self.lane_queued.is_empty()
    }

    /// The clip playing in a column.
    pub fn playing_in(&self, col: Col<'_>) -> Option<ClipId> {
        match col {
            Col::Track(t) => self.playing.get(&t).copied(),
            Col::Lane(x) => self.lanes.get(x).copied(),
        }
    }

    /// The launch (a clip, or a stop) waiting in a column, and its line.
    pub fn queued_in(&self, col: Col<'_>) -> Option<(Option<ClipId>, Ticks)> {
        match col {
            Col::Track(t) => self.queued.get(&t).copied(),
            Col::Lane(x) => self.lane_queued.get(x).copied(),
        }
    }

    /// When the clip playing in a column started.
    pub fn started_in(&self, col: Col<'_>) -> Option<Ticks> {
        match col {
            Col::Track(t) => self.started.get(&t).copied(),
            Col::Lane(x) => self.lane_started.get(x).copied(),
        }
    }

    /// Back to the arrangement: nothing plays or waits.
    pub fn clear(&mut self) {
        self.playing.clear();
        self.queued.clear();
        self.following.clear();
        self.auto.clear();
        self.started.clear();
        self.overdub.clear();
        self.lanes.clear();
        self.lane_queued.clear();
        self.lane_started.clear();
    }
}

/// The tick a launch made at `playhead` waits for: the next beat, bar or
/// bar group line the project's launch quantization asks for (see
/// [`LaunchQuant`]), kept
/// inside the loop when it is on (a bar past the loop end is the loop start).
pub fn launch_tick(doc: &Document, playhead: Ticks, playing: bool) -> Ticks {
    if !playing || doc.launch_quant == LaunchQuant::None {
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
    let next = match doc.launch_quant {
        LaunchQuant::None => playhead,
        LaunchQuant::Beat => within(sat_doc::sat_time::PPQ),
        LaunchQuant::HalfBar => within((next_bar.0 - m.bar_start(bar).0) / 2),
        LaunchQuant::Bar => next_bar,
        LaunchQuant::Bars2 => every(2),
        LaunchQuant::Bars4 => every(4),
        LaunchQuant::Bars8 => every(8),
    };
    let l = doc.loop_range;
    if l.enabled && playhead < l.end && next >= l.end { l.start } else { next }
}

/// Where "back to arrangement" sits in the arrange toolbar of the main
/// area `r`, left of the snap control (shown while any track takes its
/// clips or automation from the launcher): the global switch back.
pub fn back_button(r: Rect) -> Rect {
    let s = crate::arrange::snap_button(r);
    Rect::new(s.x0 - 52.0 - s.height() * 1.4, s.y0, s.x0 - 52.0, s.y1)
}

/// Draws "back to arrangement" in the main area `r`.
pub fn draw_back(p: &mut Painter<'_>, th: &Theme, r: Rect) {
    let c = &th.c;
    let b = back_button(r);
    p.rrect(b, 4.0, c.bg_base);
    p.rrect(b, 4.0, c.accent_primary.alpha(0.18));
    p.rrect_stroke(b.inset(-0.5), 4.0, 1.0, c.accent_primary);
    crate::icons::draw(p, crate::icons::Icon::BackToArrangement, b.inset(-4.0), c.accent_primary);
}

/// What a track takes from the launcher or the arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    /// Its notes and audio.
    Clips,
    /// Its automation.
    Automation,
}

/// What is under a point in the clip launcher.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionHit {
    /// A scene's launch cell.
    Scene(SceneId),
    /// A clip's launch triangle.
    Launch(TrackId, ClipId),
    /// A clip's body: select it.
    Select(ClipId),
    /// A group's cell in a scene: launch its tracks' clips there.
    Group(TrackId, SceneId),
    /// An empty slot or a stop button: stop that track (or group).
    Stop(TrackId),
    /// An empty slot on an armed track (or the slot recording): record a
    /// clip into it (or finish the one recording).
    Record(TrackId, SceneId),
    /// An automation clip's launch triangle, in its lane's row.
    LaneLaunch(LaneId, ClipId),
    /// An empty slot in an automation lane's row, in a scene: stop the lane.
    LaneStop(LaneId, SceneId),
    /// Stop every clip.
    StopAll,
    /// Every track plays the arrangement again.
    BackToArrangement,
    /// Add a scene.
    AddScene,
    /// The launch quantization button: the next setting (shift: the one before).
    Quant,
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
            let playing = view.playing_in(col) == Some(clip.id);
            let queued = view.queued_in(col).is_some_and(|(q, _)| q == Some(clip.id));
            let sel = selected_clip == Some(clip.id);
            p.rrect(cell, 1.0, if playing { ccol.alpha(0.85) } else { ccol.alpha(0.28) });
            let play_w = PLAY_W.min(cell.height().max(16.0));
            let play_r = Rect::new(cell.x0, cell.y0, cell.x0 + play_w, cell.y1);
            p.rrect(play_r, 1.0, Rgba::new(0, 0, 0, if playing { 60 } else { 40 }));
            let tri = Rect::new(
                play_r.center().x - 5.0,
                cell.center().y - 5.0,
                play_r.center().x + 5.0,
                cell.center().y + 5.0,
            );
            let tcol = if playing {
                c.text_max
            } else if queued && blink {
                c.accent_primary
            } else {
                c.text_secondary
            };
            icons::draw(p, Icon::Play, tri, tcol);
            let ink = if playing { Rgba::hex(0x0b0b0b) } else { c.text_strong };
            if playing && matches!(col, Col::Track(t) if view.overdub.contains(&t)) {
                // overdubbing: the launch area turns red
                p.rrect(play_r, 1.0, c.accent_danger.alpha(0.85));
                icons::draw(p, Icon::Play, tri, c.text_max);
            }
            // a clip carrying automation shows a small envelope at its right
            let env_w = if clip.envelopes.is_empty() || clip.is_auto() { 0.0 } else { 16.0 };
            let live_w =
                if slot.live { live_badge(p, th, cell.x1 - 4.0 - env_w, cell.center().y, playing) } else { 0.0 };
            let tag_w = env_w + live_w;
            p.text_fit(
                cell.x0 + play_w + 6.0,
                cell.center().y,
                &clip.name,
                &TextStyle::mono(11.0, ink),
                cell.width() - play_w - 10.0 - tag_w,
            );
            if env_w > 0.0 {
                let r = Rect::new(cell.x1 - 17.0, cell.center().y - 6.0, cell.x1 - 5.0, cell.center().y + 6.0);
                icons::draw(p, Icon::Envelope, r, ink.alpha(0.8));
            }
            if playing && let Some(start) = view.started_in(col) {
                // how far through its loop the clip is
                let len = clip.length.0.max(1) as f64;
                let f = ((transport.playhead.0 - start.0).max(0) as f64 % len) / len;
                let bar = Rect::new(
                    cell.x0 + play_w,
                    cell.y1 - 3.0,
                    cell.x0 + play_w + (cell.width() - play_w) * f,
                    cell.y1 - 1.0,
                );
                p.rect(bar, Rgba::hex(0x0b0b0b).alpha(0.6));
            }
            if queued {
                p.rrect_stroke(cell.inset(-0.5), 3.0, 1.0, if blink { c.accent_primary } else { c.border_default });
            }
            if sel {
                p.rrect_stroke(cell.inset(-0.5), 1.0, 1.5, c.text_max);
            }
        }
        None if slot.recording => {
            // recording: red, the dot blinking until recording starts
            let start = view.recording.map_or(Ticks::ZERO, |(_, _, s)| s);
            let waiting = transport.playhead < start || transport.count_in.is_some();
            p.rrect(cell, 1.0, c.accent_danger.alpha(0.55));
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
            p.rrect(cell, 1.0, c.bg_surface.alpha(0.45));
            let r =
                Rect::new(cell.center().x - 5.0, cell.center().y - 5.0, cell.center().x + 5.0, cell.center().y + 5.0);
            icons::draw(p, Icon::Record, r, c.accent_danger.alpha(0.75));
        }
        None => {
            p.rrect(cell, 1.0, c.bg_surface.alpha(0.45));
            // empty slots stop the track: bright while it plays something
            // to stop, blinking once a stop is queued (until it lands)
            let stopping = view.queued_in(col).filter(|(q, _)| q.is_none()).map(|(_, at)| at);
            let live = view.playing_in(col).is_some() || view.queued_in(col).is_some_and(|(q, _)| q.is_some());
            let sq =
                Rect::new(cell.center().x - 4.0, cell.center().y - 4.0, cell.center().x + 4.0, cell.center().y + 4.0);
            let col = match stopping {
                Some(_) if blink => c.accent_primary,
                Some(_) => c.text_max,
                None if live => c.text_primary,
                None if follows => c.text_secondary.alpha(0.7),
                None => c.border_default,
            };
            if stopping.is_some() {
                p.rrect_stroke(cell.inset(-0.5), 1.0, 1.0, if blink { c.accent_primary } else { c.border_default });
            }
            p.rect(sq, col);
        }
    }
}

/// Draws the small "live" tag of a clip that plays live, its right edge at
/// `x1`, and returns the width it takes (with a gap).
pub fn live_badge(p: &mut Painter<'_>, th: &Theme, x1: f64, cy: f64, on_color: bool) -> f64 {
    let st = TextStyle::mono(9.0, if on_color { Rgba::hex(0x0b0b0b) } else { th.c.accent_primary });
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
        assert_eq!(launch_tick(&doc, Ticks(bar.0 * 2 + 5), true), bar, "wraps to the loop start");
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
        v.queued.insert(drums, (Some(clip), Ticks::quarters(4)));
        assert!(!v.advance(doc, Ticks::quarters(2)));
        assert!(v.advance(doc, Ticks::quarters(4)));
        assert_eq!(v.playing.get(&drums), Some(&clip));
        assert!(v.following.contains(&drums));
        let rhythm = doc.tracks.values().find(|t| t.kind == TrackKind::Group).unwrap().id;
        assert!(tracks_of(doc, rhythm).contains(&drums));
        v.clear();
        assert!(v.playing.is_empty() && v.following.is_empty());
    }
}
