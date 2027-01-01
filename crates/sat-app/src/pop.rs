//! The cards that float over the window (a clip's settings, a knob's
//! modulation), the list of tracks and clips a patch can switch to, and
//! moving between the song and the patch.

use sat_doc::*;
use sat_theme::Rgba;
use sat_ui::context::{self as ctx, Act};
use sat_ui::dock::Dock;
use sat_ui::panel::PanelView;
use sat_ui::patch;
use sat_ui::pop::{Pop, PopHit, PopView};
use sat_ui::shell::MainView;
use vello::kurbo::{Point, Vec2};

use crate::{App, Target};

/// Something the patch can switch to: a track, or a clip of the track open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Another track's patch.
    Track(TrackId),
    /// A clip of the same track.
    Clip(ClipId),
    /// A new clip on that track, in the launcher.
    NewClip(TrackId),
}

/// Goes to view `to`. The song and the patch each remember what the bottom
/// panel shows with them (`other` is the one that is away).
pub fn switch_view(
    view: &mut MainView,
    to: MainView,
    panel: &mut PanelView,
    dock: &mut Dock,
    other: &mut (PanelView, bool),
) {
    let patch = |v: &MainView| matches!(v, MainView::Grid(_));
    if patch(view) != patch(&to) {
        let now = (*panel, dock.panel_open);
        (*panel, dock.panel_open) = *other;
        *other = now;
        dock.zoom = None;
    }
    *view = to;
}

impl App {
    /// Shows `to` in the main area.
    pub fn go(&mut self, to: MainView) {
        switch_view(&mut self.view, to, &mut self.panel, &mut self.dock, &mut self.other_panel);
    }

    /// The patch is on screen.
    pub fn in_patch(&self) -> bool {
        matches!(self.view, MainView::Grid(_))
    }

    /// Opens the selected clip's patch with its notes below: where clips
    /// are edited. A track with no patch shows the editor in the song.
    pub fn open_editor(&mut self) {
        if !self.in_patch() {
            self.open_patch();
        }
        self.panel = PanelView::Clip;
        self.dock.open_panel();
    }

    /// The clip panel edits `module`, when it is one of the selected clip's
    /// sources: a click on its card turns the clip panel to it, a
    /// double-click (`open`) opens that panel. A click leaves the track's
    /// panel and the mixer where they are.
    pub fn edit_module(&mut self, module: ModuleId, open: bool) {
        let Some(clip) = self.arrange.selected_clip else { return };
        if !sat_modules::editing_sources(self.history.doc(), clip).iter().any(|(m, _)| *m == module) {
            return;
        }
        self.show_source(module);
        if open {
            self.panel = PanelView::Clip;
            self.dock.open_panel();
        }
    }

    /// Opens a card at `at`.
    pub fn open_pop(&mut self, what: Pop, at: Point) {
        self.pop = Some(PopView { what, at });
    }

    /// Opens the selected clip's settings at `at`.
    pub fn open_clip_settings(&mut self, at: Point) {
        if let Some(c) = self.arrange.selected_clip {
            self.open_pop(Pop::Clip(c), at);
        }
    }

    /// A press while a card is open: true when it was on the card. A press
    /// elsewhere closes the card and does what it does.
    pub fn press_pop(&mut self, pt: Point, double: bool) -> bool {
        let Some(l) = self.pop_layout.clone().filter(|_| self.pop.is_some()) else { return false };
        let Some(hit) = l.hit(pt) else {
            self.pop = None;
            // the button that opened it only closes it
            return match l.what {
                Pop::Clip(_) => self.on_settings_button(pt),
                Pop::Setting(place) => self.on_setting_button(place, pt),
                _ => false,
            };
        };
        match (hit, l.what) {
            (PopHit::Length(longer), Pop::Clip(c)) => self.step_clip_length(c, longer),
            (PopHit::Loop, Pop::Clip(c)) => {
                let looped = self.history.doc().clips.get(&c).is_some_and(|c| !c.looped);
                let props = ClipProps { looped: Some(looped), ..Default::default() };
                self.edit("loop region", vec![Op::UpdateClip { id: c, props }]);
            }
            (PopHit::Capture(m), Pop::Clip(c)) => {
                if let Some((roll, ops)) = sat_modules::chords::to_piano_roll(self.history.doc(), m, c) {
                    self.edit("capture to piano roll", ops);
                    self.show_source(roll);
                    self.pop = None;
                }
            }
            (PopHit::Commit, Pop::Clip(c)) => {
                if let Some(ops) = sat_modules::groove::commit(self.history.doc(), c) {
                    self.edit("write groove", ops);
                    self.say("the groove is in the notes now, and off for this region".into());
                }
            }
            (PopHit::Launch(h), _) => self.press_launch_section(h, pt, double),
            (PopHit::Setting(h), Pop::Setting(place)) => self.press_setting(place, h, pt, double),
            (PopHit::Mod(h), _) => self.press_mod_section(h, pt, double),
            _ => {}
        }
        true
    }

    /// `pt` is on the clip's length in the note editor's header.
    pub fn on_settings_button(&self, pt: Point) -> bool {
        self.panel == PanelView::Clip
            && self.arrange.selected_clip.is_some()
            && self
                .shell
                .is_some_and(|sl| sl.panel_open() && sat_ui::piano_roll::settings_button(sl.panel).contains(pt))
    }

    /// Opens the list of tracks, the open one's clips under it.
    pub fn open_places(&mut self, track: TrackId, at: Point) {
        let doc = self.history.doc();
        let mut places = Vec::new();
        let mut rows = Vec::new();
        let mut row = |label: String, color: Rgba, deep: usize, on: bool, place: Place| {
            let label = if on { format!("{label}  \u{2713}") } else { label };
            rows.push(ctx::marked(label, color, deep, Act::Pick(places.len() as u16)));
            places.push(place);
        };
        for t in doc.tracks_in_order() {
            if patch::grid_kinds(doc, t).is_empty() {
                continue;
            }
            let tr = &doc.tracks[&t];
            row(tr.name.clone(), self.theme.track(tr.color.0), 0, false, Place::Track(t));
            if t != track {
                continue;
            }
            let mut clips: Vec<&Clip> = doc.clips.values().filter(|c| c.track == t).collect();
            clips.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
            for c in clips {
                let on = self.arrange.selected_clip == Some(c.id);
                row(c.name.clone(), self.theme.track(c.color.0), 1, on, Place::Clip(c.id));
            }
            row("+ new region".into(), self.theme.c.text_secondary, 1, false, Place::NewClip(t));
        }
        self.open_menu(rows, Target::Places(places), at);
    }

    /// Goes to a track or clip picked in that list.
    pub fn go_to_place(&mut self, place: Place) {
        match place {
            Place::Track(t) => self.select_track(t),
            Place::Clip(c) => self.select_clip(c),
            Place::NewClip(t) => self.new_slot_clip(t, None),
        }
    }

    /// Lines the patch's cards up by what feeds what, as one undo step, and
    /// shows it from its start.
    pub fn tidy_patch(&mut self, track: TrackId) {
        let ops = patch::tidy(self.history.doc(), track);
        if !ops.is_empty() {
            self.edit("tidy", ops);
        }
        self.grid_back = None;
        if let Some(size) = self.grid_layout.as_ref().map(|l| l.canvas.size()) {
            (self.grid.zoom, self.grid.scroll) = patch::open(self.history.doc(), track, size);
        }
    }

    /// The zoom number: 100%, or everything in view when it is at 100%.
    pub fn toggle_zoom(&mut self) {
        if (self.grid.zoom() - 1.0).abs() < 0.005 {
            self.grid_back = None;
            return self.fit_grid();
        }
        self.grid.zoom = 1.0;
        self.grid.scroll = Vec2::ZERO;
        self.grid_back = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_song_and_the_patch_each_keep_their_panel() {
        let mut dock = Dock { panel_open: false, ..Dock::default() };
        let (mut view, mut panel, mut other) = (MainView::Arrange, PanelView::Mixer, (PanelView::Clip, true));
        let patch = MainView::Grid(ZoneId::new());
        switch_view(&mut view, patch, &mut panel, &mut dock, &mut other);
        assert_eq!((view, panel, dock.panel_open), (patch, PanelView::Clip, true));
        // another track's patch keeps what shows
        panel = PanelView::Quick;
        switch_view(&mut view, MainView::Grid(ZoneId::new()), &mut panel, &mut dock, &mut other);
        assert_eq!(panel, PanelView::Quick);
        switch_view(&mut view, MainView::Arrange, &mut panel, &mut dock, &mut other);
        assert_eq!((panel, dock.panel_open), (PanelView::Mixer, false));
        assert_eq!(other, (PanelView::Quick, true));
    }

    /// The panel, the instrument and the fx are the track's: which of its
    /// clips is picked changes only the notes on screen.
    #[test]
    fn the_panel_is_the_tracks_whatever_clip_is_picked() {
        let d = sat_ui::demo::demo();
        let project = crate::project::Project::new(None, "panel test".into(), 0);
        let mut app = App::new(d.doc, project, Some(d.selected), d.sounds);
        let doc = app.history.doc().clone();
        let track = doc.tracks.values().find(|t| t.name == "lead").unwrap().id;
        let clips: Vec<ClipId> = doc.clips_on(track).map(|c| c.id).collect();
        assert!(clips.len() > 1);
        app.open_editor();
        app.panel = PanelView::Quick;
        for c in clips {
            app.select_clip(c);
            assert_eq!((app.panel, app.arrange.selected_track), (PanelView::Quick, Some(track)));
            let (source, _) = sat_modules::editing_sources(&doc, c)[0];
            // one click on a source leaves the panel, two open its editor
            app.edit_module(source, false);
            assert_eq!(app.panel, PanelView::Quick);
            app.edit_module(source, true);
            assert_eq!(app.panel, PanelView::Clip);
            app.panel = PanelView::Quick;
        }
        // an empty launcher slot is its track's too
        let other = doc.tracks.values().find(|t| t.name == "808").unwrap().id;
        let scene = doc.scenes[0].id;
        app.session_hit(sat_ui::session::SessionHit::Stop(other, scene), false, Point::ZERO);
        assert_eq!(app.arrange.selected_track, Some(other));
    }

    #[test]
    fn a_song_without_clips_opens_on_its_first_track() {
        let mut doc = sat_ui::demo::demo().doc;
        for c in doc.clips.keys().copied().collect::<Vec<_>>() {
            sat_doc::apply(&mut doc, Op::RemoveClip { id: c }).unwrap();
        }
        let shown = crate::track_shown(&doc, None).expect("a track");
        assert_eq!(doc.tracks[&shown].kind, TrackKind::Track);
    }
}
