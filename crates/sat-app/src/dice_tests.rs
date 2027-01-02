//! Each play and each loop of the song rolls its dice anew, and the launcher
//! goes on through a clip's passes.

use sat_ui::session::Due;

use super::*;

fn app() -> (App, ModuleId, ClipId) {
    let d = sat_ui::fixture::fixture();
    let m = d.doc.modules.values().find(|m| m.kind == sat_modules::TURING).unwrap().id;
    let clip = d.doc.clips.values().find(|c| sat_modules::clip_sources(&d.doc, c.id).contains(&m)).unwrap().id;
    let mut app = App::new(d.doc, Project::new(None, "dice".into(), 0), None, sat_disk::Pool::new());
    app.lay_out(1600.0, 1000.0);
    (app, m, clip)
}

fn phrase(app: &App, m: ModuleId, clip: ClipId, pass: u64) -> Vec<sat_doc::Note> {
    sat_modules::effective_notes_at(app.history.doc(), m, clip, pass)
}

#[test]
fn every_play_and_every_lap_is_another_take() {
    let (mut app, m, clip) = app();
    let mut takes = vec![app.history.doc().take.play];
    let mut phrases = vec![phrase(&app, m, clip, 1)];
    for _ in 0..3 {
        app.toggle_play(false);
        let now = phrase(&app, m, clip, 1);
        let take = app.history.doc().take.play;
        assert!(!takes.contains(&take), "a take heard before");
        takes.push(take);
        phrases.push(now.clone());
        app.toggle_play(false);
        assert_eq!(phrase(&app, m, clip, 1), now, "stopping keeps what was heard, to see and export");
    }
    // 16 steps have 65536 phrases, so two takes can come to the same one, but
    // not all of them
    assert!(phrases.iter().any(|p| *p != phrases[0]), "every take is the same phrase");
    let doc = app.history.doc().clone();
    let p = *doc.placements.values().find(|p| p.clip == clip).unwrap();
    app.new_lap(1);
    assert_ne!(sat_compile::placement_notes(app.history.doc(), &p), sat_compile::placement_notes(&doc, &p));
    assert_eq!(app.history.undo_label(), None, "no edit");
}

#[test]
fn a_clip_launched_again_goes_on_where_it_left_off() {
    let (app, _, clip) = app();
    let doc = app.history.doc();
    let c = &doc.clips[&clip];
    let (k, len) = (c.track, c.length.0);
    let mut s = SessionView::default();
    let launch = |s: &mut SessionView, clip, at: i64| {
        let due = Due::new(clip, Ticks(at));
        let pass = s.pass_at(doc, k, due);
        s.queue(k, due);
        s.advance(doc, Ticks(at));
        pass
    };
    assert_eq!(launch(&mut s, Some(clip), 0), 0);
    // over itself in its third time round
    assert_eq!(launch(&mut s, Some(clip), 2 * len + 1), 3);
    // and after a stop, in its first
    launch(&mut s, None, 3 * len);
    assert_eq!(launch(&mut s, Some(clip), 4 * len), 4);
}
