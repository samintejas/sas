//! Playing the clip launcher: presses on its slots, clips held down, and
//! keeping what the interface shows in step with the engine.

use sat_compile::SourcePart;
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::{Command, LaunchAt};
use sat_ui::arrange::Rename;
use sat_ui::context::{self as ctx, Act};
use sat_ui::launch_inspector::{self, LaunchHit};
use sat_ui::links;
use sat_ui::session::{self, ColKey, Due, Press, SessionHit};
use vello::kurbo::{Point, Rect};

use crate::{App, Target};

/// A gate or repeat clip whose launch triangle is held down.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    key: ColKey,
    scene: SceneId,
    clip: ClipId,
    mode: LaunchMode,
}

/// A clip (or a stop) for a column, and the scene it is launched in.
type Launch = (ColKey, Option<ClipId>, Option<SceneId>);

impl App {
    /// Brings the session up to date with the engine: moves it along when
    /// the transport looped or was located, lands what is due, and sends
    /// the follow actions that come next. Returns the playhead.
    pub fn run_session(&mut self) -> Ticks {
        let doc = self.history.doc();
        let laps = self.playback.new_laps();
        if laps > 0 {
            let l = doc.loop_range;
            self.session.wrapped(Ticks((l.end - l.start).0 * laps as i64));
            self.new_lap(laps);
        }
        let doc = self.history.doc();
        let mut send: Vec<(ColKey, Option<Due>)> = Vec::new();
        for (from, to) in std::mem::take(&mut self.playback.jumps) {
            let moved = self.session.located(doc, from, to);
            send.extend(moved.into_iter().map(|(k, d)| (k, Some(d))));
        }
        let now = self.playback.playhead();
        self.session.advance(doc, now);
        // a repeat clip held down starts over on every line
        if let Some(h) = self.held.as_ref().filter(|h| h.mode == LaunchMode::Repeat)
            && self.playback.playing
            && self.session.queued_in(h.key.col()).is_none()
            && self.session.plays(h.key.col(), Some(h.scene), h.clip)
        {
            let quant = match self.quant_of(h.clip) {
                LaunchQuant::None => LaunchQuant::Sixteenth,
                q => q,
            };
            let at = session::launch_line(doc, quant, now, true);
            let due = Due::new(Some(h.clip), at).in_scene(Some(h.scene));
            self.session.queue(h.key.clone(), due);
            send.push((h.key.clone(), Some(due)));
        }
        send.extend(self.session.follow(doc, now));
        for (k, due) in send {
            match due {
                Some(d) => {
                    self.send_launch(&k, d);
                }
                None => self.cancel_launch(&k),
            }
        }
        now
    }

    /// The line a clip's launches wait for: its own setting, or the project's.
    fn quant_of(&self, clip: ClipId) -> LaunchQuant {
        let doc = self.history.doc();
        doc.clips.get(&clip).and_then(|c| c.launch.quant).unwrap_or(doc.launch_quant)
    }

    /// Sends a launch (or stop) to the engine; false if the column has
    /// nothing to launch it on (a frozen track).
    pub fn send_launch(&mut self, k: &ColKey, d: Due) -> bool {
        let doc = self.history.doc();
        let c = &self.playback.compiled;
        let at = LaunchAt { pass: self.session.pass_at(doc, k, d), ..c.launch_at(d.at, d.phase) };
        let cmds: Vec<Command> = match k {
            ColKey::Track(t) => {
                let mut cmds = c.launches(*t, d.clip, at);
                if !cmds.is_empty() {
                    let takeover = d.clip.is_some_and(|c| session::takes_over(doc, c));
                    cmds.extend(c.launch_envelopes(*t, d.clip, at, takeover));
                }
                cmds
            }
            ColKey::Lane(x) => doc.target_track(x).and_then(|t| c.launch_lane(x, t, d.clip, at)).into_iter().collect(),
        };
        if cmds.is_empty() {
            return false;
        }
        self.playback.send_timed(cmds);
        true
    }

    /// Drops the launch the engine has waiting in a column.
    fn cancel_launch(&mut self, k: &ColKey) {
        let c = &self.playback.compiled;
        let cmds = match k {
            ColKey::Track(t) => c.cancel(*t, None),
            ColKey::Lane(x) => self.history.doc().target_track(x).map(|t| c.cancel(t, Some(x))).unwrap_or_default(),
        };
        for cmd in cmds {
            self.playback.send(cmd);
        }
    }

    /// Acts on a press in the clip launcher beside the arrangement.
    pub fn session_hit(&mut self, hit: SessionHit, double: bool, pt: Point) {
        self.run_session();
        let doc = self.history.doc();
        let lane_key = |id: LaneId| doc.lanes.get(&id).map(|l| ColKey::Lane(l.target.clone()));
        if let (true, SessionHit::LaneStop(id, scene)) = (double, hit) {
            // double-click an empty automation slot: a new clip to draw in
            if let Some(l) = doc.lanes.get(&id) {
                let target = l.target.clone();
                return self.new_auto_clip(target, scene, Vec::new(), Ticks::quarters(16));
            }
        }
        let launches: Vec<Launch> = match hit {
            SessionHit::Launch(t, scene, c) => return self.press_clip(ColKey::Track(t), scene, c),
            SessionHit::LaneLaunch(id, scene, c) => match lane_key(id) {
                Some(k) => return self.press_clip(k, scene, c),
                None => return,
            },
            SessionHit::LaneStop(id, _) => lane_key(id).map(|k| (k, None, None)).into_iter().collect(),
            SessionHit::Group(g, scene) => self.scene_launches(scene, &session::tracks_of(doc, g)),
            SessionHit::Scene(scene) => {
                let columns: Vec<TrackId> =
                    doc.tracks_in_order().into_iter().filter(|t| doc.tracks[t].kind == TrackKind::Track).collect();
                self.scene_launches(scene, &columns)
            }
            SessionHit::SceneName(scene) => {
                self.scene_drag = Some((scene, pt));
                return;
            }
            SessionHit::Stop(t, scene) => {
                if double {
                    // double-click an empty slot: a new clip to write in
                    return self.new_slot_clip(t, Some(scene));
                }
                // an empty slot is its track's, like empty timeline
                self.focus_track(t);
                self.track_focus = true;
                let doc = self.history.doc();
                session::tracks_of(doc, t).into_iter().map(|t| (ColKey::Track(t), None, None)).collect()
            }
            SessionHit::Record(t, scene) => return self.record_slot(t, scene),
            SessionHit::StopAll => {
                let s = &self.session;
                let tracks = s.playing.keys().chain(s.queued.keys()).map(|t| ColKey::Track(*t));
                let lanes = s.lanes.keys().chain(s.lane_queued.keys()).map(|x| ColKey::Lane(x.clone()));
                let all: std::collections::BTreeSet<ColKey> = tracks.chain(lanes).collect();
                all.into_iter().map(|k| (k, None, None)).collect()
            }
            SessionHit::Select(scene, c) => {
                self.select_clip(c);
                self.slot_focus = doc_key(self.history.doc(), c).map(|k| (k, scene));
                if double {
                    return self.open_editor();
                }
                // dragged on, the clip goes where it is dropped (the
                // arrangement, or another slot of its own)
                self.slot_drag = Some((c, pt));
                return;
            }
            SessionHit::AddScene => return self.add_scene(),
            SessionHit::Nothing => return,
        };
        self.launch(launches, None);
    }

    /// A new clip of one bar on track `t`, in `scene` or its first empty slot,
    /// open to write in.
    pub fn new_slot_clip(&mut self, t: TrackId, scene: Option<SceneId>) {
        let doc = self.history.doc();
        let bar = sat_ui::song::bar_at(doc, Ticks::ZERO).1;
        let Some((id, mut ops)) = self.new_clip_ops(t, bar) else { return };
        let k = ColKey::Track(t);
        let (scene, add) = scene.map_or_else(|| sat_ui::homes::free_scene(doc, &k), |s| (s, None));
        ops.extend(add);
        ops.push(k.set_slot(scene, Some(id)));
        self.edit("new region", ops);
        self.select_clip(id);
        self.slot_focus = Some((k, scene));
    }

    /// Keys for the launcher slot clicked last: delete its clip, or
    /// duplicate it (with shift, linked).
    pub fn slot_key(&mut self, key: &winit::keyboard::Key) -> bool {
        use winit::keyboard::{Key, NamedKey};
        let Some((k, scene)) = self.slot_focus.clone() else { return false };
        if self.panel_focus || k.slot(self.history.doc(), scene).is_none() {
            return false;
        }
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let act = match key {
            Key::Named(NamedKey::Delete | NamedKey::Backspace) if !ctrl => Act::ClearSlot,
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("d") => {
                if self.mods.shift_key() {
                    Act::DuplicateLinked
                } else {
                    Act::Duplicate
                }
            }
            _ => return false,
        };
        self.slot_act(act, k, scene);
        true
    }

    /// A scene's name held and moved: over the timeline it shows where in
    /// the song it would go.
    pub fn scene_drag_to(&mut self) {
        let Some((scene, from)) = self.scene_drag else { return };
        let to = self.layout.as_ref().filter(|l| {
            let over = self.cursor.x >= l.timeline.x0 && self.cursor.y >= l.ruler.y0;
            over && l.bounds.contains(self.cursor) && (self.cursor - from).hypot() > 4.0
        });
        let at = to.map(|l| l.tick_at(self.cursor.x));
        let doc = self.history.doc();
        self.arrange.scene_drop = at.and_then(|t| sat_ui::song::landing(doc, t, None)).map(|t| (scene, t));
    }

    /// Lets go of a scene's name: on the timeline the scene goes into the
    /// song as a section, where it was pressed it plays.
    pub fn end_scene_drag(&mut self, scene: SceneId, from: Point) {
        let Some((_, at)) = self.arrange.scene_drop.take() else {
            if (self.cursor - from).hypot() <= 4.0 {
                self.session_hit(SessionHit::Scene(scene), false, from);
            }
            return;
        };
        match sat_ui::song::place_scene(self.history.doc(), scene, at) {
            Some((id, ops)) => {
                self.edit("scene into the song", ops);
                self.arrange.selected_section = Some(id);
                self.update_title();
            }
            None => self.say("this scene has no regions yet".into()),
        }
    }

    /// The scene new clips belong in: the one playing (most of it), else the
    /// selected clip's, else the first.
    fn scene_now(&self) -> Option<SceneId> {
        let doc = self.history.doc();
        let playing = |s: &SceneId| self.session.scenes.values().filter(|x| *x == s).count();
        let most = doc.scenes.iter().map(|s| s.id).filter(|s| playing(s) > 0).max_by_key(playing);
        let picked = self.arrange.selected_clip;
        most.or_else(|| doc.slots.iter().find(|(_, c)| Some(**c) == picked).map(|((s, _), _)| *s))
            .or(doc.scenes.front().map(|s| s.id))
    }

    /// Adds a ready-made track: its clip goes into the scene at hand, and
    /// plays along when the launcher is playing.
    pub fn add_ready(&mut self, i: usize) {
        let Some(s) = sat_ui::starter::STARTERS.get(i) else { return };
        let scene = self.scene_now();
        let (sound, slices) = sat_ui::demo_sounds::kit();
        let kit = s.takes_kit().then(|| self.project_file("drum kit", sound));
        let near = self.arrange.selected_track;
        let mut made = None;
        self.add_track_with(TrackKind::Track, near, |doc, t| {
            let mut b = sat_ui::arrange_edit::Batch::new(doc);
            if let Some(file) = kit.as_ref().filter(|f| !doc.audio.contains_key(&f.id)) {
                b.push(vec![Op::AddAudio { file: file.clone() }]);
            }
            if let Some((clip, ops)) = s.ops(b.doc(), t, scene, kit.as_ref().map(|f| (f.id, slices))) {
                b.push(ops);
                made = Some((t, clip));
            }
            b.ops
        });
        let Some((t, clip)) = made else { return };
        self.select_clip(clip);
        let doc = self.history.doc();
        let slot = doc.slots.iter().find(|(_, c)| **c == clip).map(|((s, _), _)| *s);
        if let Some(sc) = doc.scenes.iter().find(|x| Some(x.id) == slot) {
            let msg = format!("{} has its first region in {}", doc.tracks[&t].name, sc.name);
            self.say(msg);
        }
        if self.session.any_launcher() {
            self.launch(vec![(ColKey::Track(t), Some(clip), slot)], None);
        }
        self.follow_added();
    }

    /// What launching `scene` on `tracks` launches: the clip in each slot,
    /// a stop where it is empty, and every automation lane of those tracks
    /// with a clip in the scene, or playing one.
    fn scene_launches(&self, scene: SceneId, tracks: &[TrackId]) -> Vec<Launch> {
        let doc = self.history.doc();
        let targets: std::collections::BTreeSet<ParamTarget> =
            doc.clips.values().filter(|c| tracks.contains(&c.track)).filter_map(|c| c.auto.clone()).collect();
        let lanes = targets.into_iter().map(ColKey::Lane).filter(|k| {
            k.slot(doc, scene).is_some()
                || self.session.playing_in(k.col()).is_some()
                || self.session.queued_in(k.col()).is_some_and(|d| d.clip.is_some())
        });
        let columns = tracks.iter().map(|t| ColKey::Track(*t)).chain(lanes);
        columns.map(|k| (k.slot(doc, scene), k)).map(|(c, k)| (k, c, c.map(|_| scene))).collect()
    }

    /// A press on a clip's launch triangle: what it does goes by the clip's
    /// launch mode, and it waits for the clip's own quantization.
    fn press_clip(&mut self, k: ColKey, scene: SceneId, clip: ClipId) {
        self.select_clip(clip);
        let doc = self.history.doc();
        let quant = Some(self.quant_of(clip));
        match self.session.press(doc, &k, Some(scene), clip) {
            Press::Launch => {
                let mode = doc.clips.get(&clip).map_or(LaunchMode::Trigger, |c| c.launch.mode);
                if matches!(mode, LaunchMode::Gate | LaunchMode::Repeat) {
                    self.held = Some(Held { key: k.clone(), scene, clip, mode });
                }
                self.launch(vec![(k, Some(clip), Some(scene))], quant);
            }
            Press::Stop => self.launch(vec![(k, None, None)], quant),
            Press::Cancel => {
                self.session.unqueue(&k);
                self.cancel_launch(&k);
            }
        }
    }

    /// The mouse let go of a clip held down: a gate clip stops (or never
    /// starts, if it was still waiting), a repeat clip plays on.
    pub fn release_held(&mut self) {
        if self.held.is_none() {
            return;
        }
        self.run_session();
        let Some(h) = self.held.take() else { return };
        let col = h.key.col();
        let waits = self.session.queued_in(col).is_some_and(|d| d.clip == Some(h.clip) && d.scene == Some(h.scene));
        let plays = self.session.plays(col, Some(h.scene), h.clip);
        if waits && (plays || h.mode == LaunchMode::Gate) {
            self.session.unqueue(&h.key);
            self.cancel_launch(&h.key);
        }
        if plays && h.mode == LaunchMode::Gate {
            let quant = self.quant_of(h.clip);
            self.launch(vec![(h.key, None, None)], Some(quant));
        }
    }

    /// Launches clips (or stops, with `None`) in columns at the next line
    /// of `quant` (the project's when `None`), starting the transport if it
    /// is stopped (then they start now).
    pub fn launch(&mut self, launches: Vec<Launch>, quant: Option<LaunchQuant>) {
        if launches.is_empty() {
            return;
        }
        let now = self.run_session();
        let was_playing = self.playback.playing;
        let doc = self.history.doc();
        let at = session::launch_line(doc, quant.unwrap_or(doc.launch_quant), now, was_playing);
        let mut starts = false;
        for (k, clip, scene) in launches {
            let due = self.session.due(self.history.doc(), &k, clip, scene, at);
            if self.send_launch(&k, due) {
                starts |= clip.is_some();
                self.session.queue(k, due);
            }
        }
        if !was_playing && starts {
            self.new_take();
            self.playback.toggle();
        }
    }

    /// Track `t` (or every track in group `t`) plays the arrangement
    /// again, at once: what it had launched stops, and its automation and
    /// automation clips give way to its lanes.
    pub fn track_back(&mut self, t: TrackId) {
        self.run_session();
        let doc = self.history.doc();
        if !self.session.away(doc, t) {
            return;
        }
        let s = &self.session;
        let tracks: Vec<TrackId> = session::tracks_of(doc, t);
        let lanes = s.lanes.keys().chain(s.lane_queued.keys());
        let lanes: std::collections::BTreeSet<ParamTarget> =
            lanes.filter(|x| doc.target_track(x).is_some_and(|x| doc.is_within(x, t))).cloned().collect();
        for x in lanes {
            self.lane_back(x);
        }
        let at = self.playback.compiled.sample(self.playback.playhead());
        for t in tracks {
            let k = ColKey::Track(t);
            self.cancel_launch(&k);
            self.session.forget(&k);
            let c = &self.playback.compiled;
            // the launched clip's envelopes stop with it
            let mut cmds: Vec<Command> = c.launch_envelopes(t, None, at, false).into_iter().collect();
            cmds.extend(c.source(t, SourcePart::Clips, false, at));
            cmds.extend(c.source(t, SourcePart::Automation, false, at));
            for cmd in cmds {
                self.playback.send(cmd);
            }
            if self.held.as_ref().is_some_and(|h| h.key == k) {
                self.held = None;
            }
        }
    }

    /// The automation lane of `target` follows the arrangement again, at once.
    pub fn lane_back(&mut self, target: ParamTarget) {
        let k = ColKey::Lane(target);
        if self.session.playing_in(k.col()).is_none() && self.session.queued_in(k.col()).is_none() {
            return;
        }
        self.cancel_launch(&k);
        self.send_launch(&k, Due::new(None, self.playback.playhead()));
        self.session.forget(&k);
    }

    /// Every track plays the arrangement again.
    pub fn back_to_arrangement(&mut self) {
        self.held = None;
        self.playback.send(Command::BackToArrangement);
        self.session.clear();
    }
}

/// The launcher column of clip `c`.
fn doc_key(doc: &Document, c: ClipId) -> Option<ColKey> {
    doc.clips.get(&c).map(ColKey::of)
}

/// Which of a clip's launch settings an open list is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchList {
    /// Its quantization.
    Quant,
    /// The first (0) or second follow action.
    Action(usize),
}

/// The menu of the clip in a launcher slot.
pub fn slot_menu(doc: &Document, clip: ClipId) -> Vec<ctx::Row> {
    let looped = doc.clips.get(&clip).is_some_and(|c| c.looped);
    let shared = links::uses(doc, clip) > 1;
    vec![
        ctx::item("region settings", "", Act::ClipSettings),
        ctx::item("edit in the patch", "double-click", Act::OpenClip),
        ctx::Row::Line,
        ctx::item("duplicate", "ctrl d", Act::Duplicate),
        ctx::item("duplicate linked", "ctrl shift d", Act::DuplicateLinked),
        if shared { ctx::item("make unique", "", Act::MakeUnique) } else { ctx::off("make unique", "") },
        ctx::Row::Line,
        ctx::item("rename", "", Act::RenameClip),
        ctx::item("colour", "", Act::ColorClip),
        ctx::item(if looped { "loop region off" } else { "loop region on" }, "", Act::ToggleClipLoop),
        ctx::Row::Line,
        ctx::item("delete", "del", Act::ClearSlot),
    ]
}

impl App {
    /// Does what was picked in the menu of the clip in column `k`'s slot in
    /// `scene`.
    pub fn slot_act(&mut self, act: Act, k: ColKey, scene: SceneId) {
        let doc = self.history.doc();
        let Some(clip) = k.slot(doc, scene).and_then(|c| doc.clips.get(&c)) else { return };
        let id = clip.id;
        let update = |props| vec![Op::UpdateClip { id, props }];
        match act {
            Act::Duplicate | Act::DuplicateLinked => {
                let linked = act == Act::DuplicateLinked;
                if let Some((made, ops)) = links::duplicate_slot(doc, &k, scene, linked) {
                    self.edit(if linked { "duplicate linked" } else { "duplicate region" }, ops);
                    self.select_clip(made);
                }
            }
            Act::MakeUnique => {
                if let Some((made, ops)) = links::unique_slot(doc, &k, scene) {
                    self.edit("make unique", ops);
                    self.select_clip(made);
                }
            }
            Act::RenameClip => self.start_rename(Rename::Clip(id)),
            Act::ColorClip => {
                let color = Some(sat_ui::tracks::next_color(clip.color));
                self.edit("region colour", update(ClipProps { color, ..Default::default() }));
            }
            Act::ToggleClipLoop => {
                let looped = Some(!clip.looped);
                self.edit("loop region", update(ClipProps { looped, ..Default::default() }));
            }
            Act::ClearSlot => self.edit("delete region", vec![k.set_slot(scene, None)]),
            Act::OpenClip => self.open_editor(),
            Act::ClipSettings => self.open_clip_settings(self.cursor),
            _ => {}
        }
    }

    /// Changes a clip's launch settings.
    fn set_launch(&mut self, clip: ClipId, label: &str, change: impl FnOnce(&mut ClipLaunch)) {
        let Some(old) = self.history.doc().clips.get(&clip).map(|c| c.launch) else { return };
        let mut launch = old;
        change(&mut launch);
        if launch != old {
            self.edit(label, vec![Op::SetClipLaunch { clip, launch }]);
        }
    }

    /// Changes a clip's follow action, if it has one.
    fn set_follow(&mut self, clip: ClipId, change: impl FnOnce(&mut Follow)) {
        self.set_launch(clip, "follow action", |l| {
            if let Some(f) = &mut l.follow {
                change(f);
            }
        });
    }

    /// A press on the launch settings of a clip's card.
    pub fn press_launch_section(&mut self, hit: LaunchHit, pt: Point, double: bool) {
        let Some(sec) = self.pop_layout.as_ref().and_then(|l| l.launch.clone()) else { return };
        let k = sec.controls;
        let clip = sec.clip;
        match hit {
            LaunchHit::Mode(m) => self.set_launch(clip, "launch mode", |l| l.mode = m),
            LaunchHit::Legato => self.set_launch(clip, "legato", |l| l.legato = !l.legato),
            LaunchHit::Follow => self.set_launch(clip, "follow action", |l| {
                l.follow = if l.follow.is_some() { None } else { Some(Follow::default()) };
            }),
            LaunchHit::Count(by) => {
                self.set_follow(clip, |f| f.after = f.after.with_count(f.after.count() as i32 + by));
            }
            LaunchHit::Bars(bars) => self.set_follow(clip, |f| {
                let n = f.after.count();
                f.after = if bars { FollowAfter::Bars(n) } else { FollowAfter::Loops(n) };
            }),
            LaunchHit::Quant => self.open_launch_list(clip, LaunchList::Quant, k.quant),
            LaunchHit::Action(i) => {
                if let Some(t) = &k.then {
                    self.open_launch_list(clip, LaunchList::Action(i), t.actions[i]);
                }
            }
            LaunchHit::Chance if double => self.set_follow(clip, |f| f.chance = 1.0),
            LaunchHit::Chance => {
                if let Some(t) = &k.then {
                    self.history.begin_gesture("follow chance");
                    self.chance_drag = Some((clip, t.chance));
                    self.cursor = pt;
                    self.chance_drag_to();
                }
            }
        }
    }

    /// Follows the pointer on the chance bar.
    pub fn chance_drag_to(&mut self) {
        if let Some((clip, bar)) = self.chance_drag {
            let chance = launch_inspector::chance_at(bar, self.cursor.x);
            self.set_follow(clip, |f| f.chance = chance);
        }
    }

    /// Opens the list for one of a clip's launch settings under its button.
    fn open_launch_list(&mut self, clip: ClipId, list: LaunchList, button: Rect) {
        let doc = self.history.doc();
        let Some(l) = doc.clips.get(&clip).map(|c| c.launch) else { return };
        let row = |name: String, on: bool, n: usize| {
            ctx::item(if on { format!("{name}  \u{2713}") } else { name }, "", Act::Pick(n as u16))
        };
        let rows = match list {
            LaunchList::Quant => {
                let mut rows = vec![row(format!("project ({})", doc.launch_quant.label()), l.quant.is_none(), 0)];
                rows.push(ctx::Row::Line);
                let all = LaunchQuant::ALL.iter().enumerate();
                rows.extend(all.map(|(i, q)| row(q.label().into(), l.quant == Some(*q), i + 1)));
                rows
            }
            LaunchList::Action(i) => {
                let now = l.follow.map(|f| if i == 0 { f.a } else { f.b });
                let all = launch_inspector::actions(doc).into_iter().enumerate();
                all.map(|(n, a)| row(launch_inspector::action_name(doc, a), now == Some(a), n)).collect()
            }
        };
        self.open_menu(rows, Target::ClipLaunch(clip, list), Point::new(button.x0, button.y1 + 2.0));
    }

    /// Sets what was picked in a launch setting's list.
    pub fn pick_launch(&mut self, clip: ClipId, list: LaunchList, n: usize) {
        match list {
            LaunchList::Quant => {
                let quant = n.checked_sub(1).and_then(|i| LaunchQuant::ALL.get(i)).copied();
                self.set_launch(clip, "region quantization", |l| l.quant = quant);
            }
            LaunchList::Action(i) => {
                let Some(a) = launch_inspector::actions(self.history.doc()).get(n).copied() else { return };
                self.set_follow(clip, |f| *(if i == 0 { &mut f.a } else { &mut f.b }) = a);
            }
        }
    }
}
