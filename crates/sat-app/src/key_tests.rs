//! Keys and wheel gestures that work as in other music programs.

use super::*;

const SIZE: (f64, f64) = (1800.0, 1100.0);

fn app() -> App {
    let d = sat_ui::demo::demo();
    let mut app = App::new(d.doc, Project::new(None, "keys".into(), 0), None, d.sounds);
    app.arrange.launcher = true;
    app.arrange.timeline = true;
    app.lay_out(SIZE.0, SIZE.1);
    app
}

fn press(app: &mut App, mods: ModifiersState, key: Key) {
    app.press_key(mods, key);
    app.lay_out(SIZE.0, SIZE.1);
}

fn ch(app: &mut App, mods: ModifiersState, c: &str) {
    press(app, mods, Key::Character(c.into()));
}

fn named(app: &mut App, mods: ModifiersState, k: NamedKey) {
    press(app, mods, Key::Named(k));
}

fn wheel(app: &mut App, mods: ModifiersState, dx: f64, dy: f64) {
    app.mods = mods;
    app.scroll(dx, dy);
    app.mods = ModifiersState::empty();
    app.lay_out(SIZE.0, SIZE.1);
}

const NONE: ModifiersState = ModifiersState::empty();
const CTRL: ModifiersState = ModifiersState::CONTROL;
const SHIFT: ModifiersState = ModifiersState::SHIFT;
const ALT: ModifiersState = ModifiersState::ALT;

/// A region in the song whose clip `f` takes.
fn placed(app: &App, f: impl Fn(&sat_doc::Clip) -> bool) -> sat_doc::Placement {
    let doc = app.history.doc();
    *doc.placements.values().filter(|p| f(&doc.clips[&p.clip])).min_by_key(|p| p.start).unwrap()
}

fn select(app: &mut App, p: sat_doc::Placement) {
    app.arrange.selection = [p.id].into();
    app.arrange.time_sel = None;
    app.select_clip(p.clip);
    app.lay_out(SIZE.0, SIZE.1);
}

#[test]
fn tab_goes_between_the_song_and_the_patch_as_it_was() {
    let mut app = app();
    let p = placed(&app, |c| c.audio.is_none());
    select(&mut app, p);
    named(&mut app, NONE, NamedKey::Tab);
    assert!(app.in_patch());
    app.cursor = app.grid_layout.as_ref().unwrap().canvas.center();
    wheel(&mut app, CTRL, 0.0, 80.0);
    wheel(&mut app, NONE, -30.0, 0.0);
    let (zoom, at) = (app.grid.zoom(), app.grid.scroll);
    named(&mut app, NONE, NamedKey::Tab);
    assert!(app.view == MainView::Arrange);
    // alt+tab is the system's
    named(&mut app, ALT, NamedKey::Tab);
    assert!(app.view == MainView::Arrange);
    named(&mut app, NONE, NamedKey::Tab);
    assert!(app.in_patch());
    assert_eq!((app.grid.zoom(), app.grid.scroll), (zoom, at));
    // shift+tab steps the panel
    let panel = app.panel;
    named(&mut app, SHIFT, NamedKey::Tab);
    assert!(app.in_patch() && app.panel != panel);
}

#[test]
fn another_tracks_patch_opens_after_the_last_one() {
    let mut app = app();
    let doc = app.history.doc().clone();
    let t: Vec<TrackId> = arrange_edit::clip_tracks(&doc).into_iter().take(2).collect();
    app.select_track(t[0]);
    named(&mut app, NONE, NamedKey::Tab);
    named(&mut app, NONE, NamedKey::Tab);
    app.select_track(t[1]);
    named(&mut app, NONE, NamedKey::Tab);
    assert_eq!(app.grid_layout.as_ref().unwrap().track, t[1]);
}

#[test]
fn ctrl_r_renames_what_is_selected_and_typing_reaches_only_the_name() {
    let mut app = app();
    let before = app.history.doc().clone();
    let p = placed(&app, |c| c.audio.is_none());
    let track = before.clips[&p.clip].track;
    select(&mut app, p);
    let typed = |app: &mut App| {
        ch(app, CTRL, "r");
        for _ in 0..32 {
            named(app, NONE, NamedKey::Backspace);
        }
        // letters that are keys elsewhere
        for c in ["f", "b", "m"] {
            ch(app, NONE, c);
        }
        named(app, NONE, NamedKey::Enter);
    };
    typed(&mut app);
    assert_eq!(app.history.doc().clips[&p.clip].name, "fbm");
    app.undo(false);
    // the same region in its patch, with a module picked
    app.open_patch();
    app.lay_out(SIZE.0, SIZE.1);
    app.grid.selected =
        app.history.doc().modules.values().find(|m| app.track_of_zone(m.zone) == Some(track)).map(|m| m.id);
    typed(&mut app);
    assert_eq!(app.history.doc().clips[&p.clip].name, "fbm");
    assert_eq!(app.history.doc().modules.len(), before.modules.len());
    app.undo(false);
    app.leave_grid();
    // a track clicked last
    app.select_track(track);
    typed(&mut app);
    assert_eq!(app.history.doc().tracks[&track].name, "fbm");
    app.undo(false);
    assert!(*app.history.doc() == before);
}

#[test]
fn ctrl_shift_d_duplicates_time_and_alt_d_a_linked_region() {
    let mut app = app();
    let p = placed(&app, |c| c.audio.is_none());
    let before = app.history.doc().clone();
    let end = |d: &Document| d.placements.values().map(|p| p.start + p.length).max().unwrap();
    select(&mut app, p);
    ch(&mut app, CTRL | SHIFT, "d");
    assert_eq!(end(app.history.doc()), end(&before) + p.length);
    ch(&mut app, CTRL, "y");
    app.undo(false);
    assert!(*app.history.doc() == before);
    ch(&mut app, CTRL, "y");
    assert_eq!(end(app.history.doc()), end(&before) + p.length);
    app.undo(false);
    select(&mut app, p);
    let uses = |d: &Document| d.placements.values().filter(|q| q.clip == p.clip).map(|q| q.start).collect::<Vec<_>>();
    ch(&mut app, ALT, "d");
    assert!(uses(app.history.doc()).contains(&(p.start + p.length)));
    assert_eq!(app.history.doc().clips.len(), before.clips.len());
}

#[test]
fn b_switches_the_piano_rolls_tool() {
    let mut app = app();
    let t = app.history.doc().modules.values().find(|m| m.kind == sat_modules::PIANO_ROLL).unwrap().zone;
    let t = app.track_of_zone(t).unwrap();
    app.select_track(t);
    app.open_editor();
    app.lay_out(SIZE.0, SIZE.1);
    assert!(app.roll_geom.is_some() && app.roll.tool == Tool::Draw);
    ch(&mut app, NONE, "b");
    assert_eq!(app.roll.tool, Tool::Select);
    ch(&mut app, NONE, "b");
    assert_eq!(app.roll.tool, Tool::Draw);
}

#[test]
fn the_wheel_zooms_and_scrolls_alike_in_the_song_and_every_editor() {
    let mut app = app();
    // the song, with shift turned sideways by the program or by the system
    let l = app.layout.clone().unwrap();
    app.cursor = Point::new(l.timeline.x0 + 300.0, l.timeline.center().y);
    let px = app.arrange.px_per_bar;
    wheel(&mut app, CTRL, 0.0, 40.0);
    let by = app.arrange.px_per_bar / px;
    assert!(by > 1.05);
    wheel(&mut app, SHIFT, 0.0, -400.0);
    let at = app.arrange.origin;
    assert!(at > Ticks::ZERO);
    wheel(&mut app, SHIFT, -400.0, 0.0);
    assert!(app.arrange.origin > at);

    // an audio region's waveform: the time under the pointer stays
    let p = placed(&app, |c| c.audio.is_some());
    select(&mut app, p);
    app.panel = PanelView::Clip;
    app.dock.open_panel();
    app.lay_out(SIZE.0, SIZE.1);
    let l = app.audio_layout.clone().unwrap();
    app.cursor = Point::new(l.wave.x0 + 500.0, l.wave.center().y);
    let px = app.arrange.px_per_bar;
    wheel(&mut app, CTRL, 0.0, 40.0);
    app.zoom_here(1.5);
    app.lay_out(SIZE.0, SIZE.1);
    let z = app.audio_layout.clone().unwrap();
    let width = |l: &sat_ui::audio_edit::AudioEditLayout| l.x_of(l.len as f64) - l.x_of(0.0);
    assert!((width(&z) / width(&l) - by * 1.5).abs() < 1e-6, "as far as in the song");
    assert!((z.tick_at(app.cursor.x) - l.tick_at(app.cursor.x)).abs() < 1e-3);
    assert_eq!(app.arrange.px_per_bar, px, "the song stays as it is");
    wheel(&mut app, SHIFT, 0.0, -100.0);
    let s = app.audio_layout.clone().unwrap();
    assert!((s.x_of(0.0) - (z.x_of(0.0) - 100.0)).abs() < 1e-6);
}

#[test]
fn the_piano_roll_follows_small_trackpad_steps() {
    let mut app = app();
    let t = app.history.doc().modules.values().find(|m| m.kind == sat_modules::PIANO_ROLL).unwrap().zone;
    let t = app.track_of_zone(t).unwrap();
    app.select_track(t);
    app.open_editor();
    app.lay_out(SIZE.0, SIZE.1);
    let l = app.roll_geom.as_ref().unwrap().layout.clone();
    app.cursor = l.grid.center();
    for _ in 0..8 {
        wheel(&mut app, NONE, 0.0, 5.0);
    }
    assert_eq!(app.roll_geom.as_ref().unwrap().layout.lo, l.scrolled(2));
    let px = l.px_per_tick;
    wheel(&mut app, CTRL, 0.0, 200.0);
    assert!(app.roll_geom.as_ref().unwrap().layout.px_per_tick > px);
}

#[test]
fn notes_are_copied_cut_pasted_and_duplicated() {
    let mut app = app();
    let zone = app.history.doc().modules.values().find(|m| m.kind == sat_modules::PIANO_ROLL).unwrap().zone;
    let t = app.track_of_zone(zone).unwrap();
    app.select_track(t);
    app.open_editor();
    app.lay_out(SIZE.0, SIZE.1);
    app.panel_focus = true;
    let grid = app.roll.snap.unwrap();
    let one = Note { start: Ticks::ZERO, len: grid, pitch: 60, velocity: 0.8, chance: 1.0, expr: Default::default() };
    app.write_notes("one note", Edited { notes: vec![one], selected: vec![0] });
    app.lay_out(SIZE.0, SIZE.1);
    let starts = |app: &App| app.roll_target().unwrap().2.iter().map(|n| n.start.0 / grid.0).collect::<Vec<_>>();
    app.cursor = Point::ZERO;
    ch(&mut app, CTRL, "d");
    ch(&mut app, CTRL, "d");
    assert_eq!(starts(&app), [0, 1, 2]);
    // the last one is selected: cut it, and paste it by the pointer
    ch(&mut app, CTRL, "x");
    assert_eq!(starts(&app), [0, 1]);
    let l = app.roll_geom.as_ref().unwrap().layout.clone();
    app.cursor = Point::new(l.x_of(Ticks(grid.0 * 5)) + 1.0, l.grid.center().y);
    // also right after a click elsewhere
    app.panel_focus = false;
    ch(&mut app, CTRL, "v");
    assert_eq!(starts(&app), [0, 1, 5]);
    // with the pointer elsewhere, behind what is selected
    app.panel_focus = true;
    app.cursor = Point::ZERO;
    ch(&mut app, CTRL, "v");
    assert_eq!(starts(&app), [0, 1, 5, 6]);
    app.undo(false);
    assert_eq!(starts(&app), [0, 1, 5]);
}

#[test]
fn the_wheel_never_loses_the_song() {
    let mut app = app();
    let l = app.layout.clone().unwrap();
    app.cursor = Point::new(l.timeline.x0 + 300.0, l.timeline.center().y);
    for _ in 0..40 {
        wheel(&mut app, SHIFT, 0.0, -4000.0);
    }
    let l = app.layout.clone().unwrap();
    let end = sat_ui::arrange::song_span(app.history.doc()).1;
    assert!(app.arrange.origin > Ticks::ZERO && l.x_of(end) > l.timeline.x0 + 100.0);
    assert!(!l.clips.is_empty(), "the last regions are still there");
    for _ in 0..40 {
        wheel(&mut app, NONE, 0.0, -4000.0);
    }
    let l = app.layout.clone().unwrap();
    let last = l.rows.last().unwrap();
    assert!(app.arrange.scroll_y > 0.0 && last.y + last.h > l.timeline.center().y);
    // one turn back moves at once: nothing was scrolled up out of sight
    let y = last.y;
    wheel(&mut app, NONE, 0.0, 30.0);
    assert_eq!(app.layout.as_ref().unwrap().rows.last().unwrap().y, y + 30.0);
}

#[test]
fn a_hidden_timeline_says_so_and_shows_again() {
    let mut app = app();
    let tool = |app: &App| {
        let l = app.layout.as_ref().unwrap();
        l.tools.iter().find(|(t, _)| *t == sat_ui::arrange::Tool::Timeline).unwrap().1.center()
    };
    assert!(app.layout.as_ref().unwrap().show_timeline.is_none());
    app.cursor = tool(&app);
    app.press();
    app.released();
    app.lay_out(SIZE.0, SIZE.1);
    assert!(!app.arrange.timeline && app.layout.as_ref().unwrap().clips.is_empty());
    app.cursor = app.layout.as_ref().unwrap().show_timeline.unwrap().center();
    app.press();
    app.released();
    app.lay_out(SIZE.0, SIZE.1);
    assert!(app.arrange.timeline && !app.layout.as_ref().unwrap().clips.is_empty());
}
