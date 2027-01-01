//! Clips between the launcher and the arrangement, by mouse and keys.

use sat_doc::sat_time::PPQ;
use sat_doc::{AudioClip, Color};

use super::*;

const BAR: i64 = PPQ * 4;

fn app(doc: Document, sounds: sat_disk::Pool) -> App {
    let mut app = App::new(doc, Project::new(None, "clips".into(), 0), None, sounds);
    app.arrange.launcher = true;
    app.arrange.timeline = true;
    app.arrange.snap = Some(Ticks(BAR));
    app.lay_out(1800.0, 1100.0);
    app
}

fn demo() -> App {
    let d = sat_ui::demo::demo();
    app(d.doc, d.sounds)
}

fn drag(app: &mut App, from: Point, to: Point) {
    app.cursor = from;
    app.last_click = None;
    app.press();
    for t in [0.3, 1.0] {
        app.cursor = from + (to - from) * t;
        app.moved();
        app.lay_out(1800.0, 1100.0);
    }
    app.released();
    app.lay_out(1800.0, 1100.0);
}

fn ctrl(app: &mut App, c: &str) {
    app.mods = ModifiersState::CONTROL;
    app.key(&Key::Character(c.into()));
    app.mods = ModifiersState::empty();
    app.lay_out(1800.0, 1100.0);
}

fn delete(app: &mut App) {
    app.key(&Key::Named(NamedKey::Delete));
    app.lay_out(1800.0, 1100.0);
}

/// A notes clip on screen in the arrangement: its place and where to grab it.
fn a_place(app: &App) -> (PlacementId, Point) {
    let doc = app.history.doc();
    let l = app.layout.as_ref().unwrap();
    let c = l.clips.iter().find(|c| {
        let clip = &doc.clips[&c.clip];
        clip.audio.is_none() && c.rect.width() > 40.0 && l.timeline.contains(c.rect.center())
    });
    c.map(|c| (c.placement, c.rect.center())).unwrap()
}

/// The middle of track `t`'s slot in the `i`th scene.
fn slot(app: &App, t: TrackId, i: usize) -> Point {
    let l = app.layout.as_ref().unwrap();
    let row = l.rows.iter().find(|r| r.track == t && r.kind == RowKind::Track).unwrap();
    let r = l.slot_rect(row, i).unwrap();
    Point::new(r.x1 - 8.0, r.center().y)
}

#[test]
fn cutting_the_last_copy_deletes_the_clip_and_paste_brings_it_back() {
    let mut app = demo();
    let (id, at) = a_place(&app);
    // a clip with one copy
    let p = app.history.doc().placements[&id];
    let (own, pid, ops) = arrange_edit::copy_ops(app.history.doc(), &p, Span::of(&p)).unwrap();
    app.edit("copy", [ops, vec![Op::RemovePlacement { id }]].concat());
    app.lay_out(1800.0, 1100.0);
    drag(&mut app, at, at);
    assert_eq!(app.arrange.selection, [pid].into());
    let notes = sat_modules::clip_notes(app.history.doc(), own);
    let before = app.history.doc().clone();
    ctrl(&mut app, "x");
    assert!(!app.history.doc().clips.contains_key(&own));
    assert_ne!(app.arrange.selected_clip, Some(own));
    app.undo(false);
    assert!(*app.history.doc() == before, "one step");
    app.undo(true);
    ctrl(&mut app, "v");
    let back = app.history.doc().placements[app.arrange.selection.first().unwrap()];
    assert_eq!(sat_modules::clip_notes(app.history.doc(), back.clip), notes);
    assert!(!app.history.doc().clips.contains_key(&own));
}

#[test]
fn a_piece_dragged_to_the_launcher_and_back() {
    let mut app = demo();
    let (id, at) = a_place(&app);
    let doc = app.history.doc().clone();
    let p = doc.placements[&id];
    let t = doc.clips[&p.clip].track;
    // cut a bar into it, and take what is left of the cut
    app.arrange.selection = [id].into();
    app.arrange.time_sel = Some(TimeSel { start: p.start + Ticks(BAR), end: p.start + Ticks(BAR), tracks: [t].into() });
    ctrl(&mut app, "e");
    let cut = app.history.doc().clone();
    assert_eq!(cut.placements[&id].length, Ticks(BAR));
    app.arrange.selection.clear();
    app.arrange.time_sel = None;
    let l = app.layout.as_ref().unwrap();
    let r = l.clips.iter().find(|c| c.placement == id).unwrap().rect;
    let grab = Point::new(r.center().x, at.y);
    let empty = |d: &Document| d.scenes.iter().position(|s| !d.slots.contains_key(&(s.id, t)));
    let i = empty(&cut).unwrap_or(0);
    let to = slot(&app, t, i);
    drag(&mut app, grab, to);
    let d = app.history.doc().clone();
    let scene = d.scenes[i].id;
    let clip = d.slots[&(scene, t)];
    assert_eq!(d.clips[&clip].length, Ticks(BAR));
    assert_eq!(d.placements, cut.placements, "it stays in the arrangement");
    assert_eq!(app.arrange.selected_clip, Some(clip));
    // from the slot onto the timeline, past everything else
    let l = app.layout.as_ref().unwrap();
    let row = l.rows.iter().find(|r| r.track == t && r.kind == RowKind::Track).unwrap();
    let onto = Point::new(l.timeline.x1 - 40.0, row.y + 10.0);
    let from = slot(&app, t, i);
    drag(&mut app, from, onto);
    let d = app.history.doc();
    assert_eq!(d.placements.values().filter(|p| p.clip == clip).count(), 1);
    assert_eq!(d.slots[&(scene, t)], clip);
    // deleted from its slot it is still in the song
    let from = slot(&app, t, i);
    drag(&mut app, from, from);
    delete(&mut app);
    let d = app.history.doc();
    assert!(!d.slots.contains_key(&(scene, t)) && d.clips.contains_key(&clip));
}

#[test]
fn an_empty_slot_takes_a_new_clip_and_delete_removes_it() {
    let mut app = demo();
    let doc = app.history.doc().clone();
    let t = arrange_edit::clip_tracks(&doc)[0];
    let (scene, k) = (doc.scenes[0].id, t);
    app.edit("empty", vec![Op::SetSlot { scene, track: k, clip: None }]);
    app.lay_out(1800.0, 1100.0);
    let n = app.history.doc().clips.len();
    let at = slot(&app, t, 0);
    app.cursor = at;
    app.last_click = None;
    for _ in 0..2 {
        app.press();
        app.released();
        app.lay_out(1800.0, 1100.0);
    }
    let made = app.history.doc().slots[&(scene, t)];
    assert_eq!((app.history.doc().clips.len(), app.arrange.selected_clip), (n + 1, Some(made)));
    ctrl(&mut app, "d");
    assert_eq!(app.history.doc().clips.len(), n + 2);
    let at = slot(&app, t, 0);
    drag(&mut app, at, at);
    delete(&mut app);
    assert!(!app.history.doc().clips.contains_key(&made));
}

/// Two recordings on one track, cut and moved: the second warped, faded and
/// louder.
fn audio() -> (App, TrackId, Vec<PlacementId>) {
    let mut doc = Document::new(3);
    let mut pool = sat_disk::Pool::new();
    let (t, add) = Op::add_track("vox", None, 0);
    let mut ops = vec![add];
    let mut ids = Vec::new();
    for (i, f) in [0.031f32, 0.017].into_iter().enumerate() {
        let l: Vec<f32> = (0..4 * 48_000).map(|n| (n as f32 * f).sin() * 0.4 * (1.0 - n as f32 / 2e5)).collect();
        let r = l.iter().map(|x| x * 0.5).collect();
        let file = pool.add(&format!("take {i}"), sat_disk::Sample { rate: 48_000.0, l, r });
        let mut a = AudioClip::single(sat_doc::Take { audio: file.id, name: file.name.clone(), offset: 100 });
        if i == 1 {
            a.warp = Some(sat_doc::Warp::at(110.0));
            a.fade_in = Ticks(700);
            a.gain_db = 3.0;
        }
        let (clip, id) = (ClipId::new(), PlacementId::new());
        ids.push(id);
        ops.push(Op::AddAudio { file });
        let length = Ticks(BAR);
        let name = format!("take {i}");
        ops.push(Op::AddClip { id: clip, track: t, name, color: Color(2), length, looped: false, seed: 1 });
        ops.push(Op::SetClipAudio { clip, audio: Some(a) });
        // the first loses its first beat, the second its last
        let (start, offset) = [(BAR + PPQ, PPQ), (BAR * 3, 0)][i];
        let (start, offset, length) = (Ticks(start), Ticks(offset), Ticks(BAR - PPQ));
        ops.push(Op::AddPlacement { id, clip, start, offset, length });
    }
    for op in ops {
        sat_doc::apply(&mut doc, op).unwrap();
    }
    (app(doc, pool), t, ids)
}

fn heard(app: &App, doc: &Document) -> Vec<f32> {
    let end = Ticks(BAR * 5);
    let (l, r) = sat_compile::render_range(doc, app.playback.pool.sounds(), 48_000.0, Ticks::ZERO, end, false).unwrap();
    l.into_iter().chain(r).collect()
}

fn apart(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

#[test]
fn audio_consolidates_into_one_clip_that_sounds_the_same() {
    let (mut app, t, ids) = audio();
    let before = heard(&app, app.history.doc());
    assert!(before.iter().any(|x| x.abs() > 0.2));
    app.arrange.selection = ids.iter().copied().collect();
    app.arrange.selected_track = Some(t);
    ctrl(&mut app, "j");
    app.jobs.settle();
    assert!(app.take_jobs());
    let doc = app.history.doc().clone();
    assert_eq!((doc.placements.len(), doc.clips.len()), (1, 1), "in place of both");
    let p = *doc.placements.values().next().unwrap();
    assert_eq!(Span::of(&p), Span { start: Ticks(BAR + PPQ), offset: Ticks::ZERO, length: Ticks(BAR * 3 - PPQ * 2) });
    let after = heard(&app, &doc);
    let d = apart(&before, &after);
    assert!(d < 2e-3, "{d}");
    app.undo(false);
    assert_eq!(app.history.doc().clips.len(), 2, "one step to undo");
    // what changes meanwhile is not lost
    app.arrange.selection = ids.iter().copied().collect();
    ctrl(&mut app, "j");
    app.edit("away", vec![Op::RemovePlacement { id: ids[1] }]);
    app.jobs.settle();
    assert!(app.take_jobs());
    assert_eq!(app.history.doc().placements.len(), 1);
    assert!(app.notice.as_ref().unwrap().0.contains("changed while"));
}

#[test]
fn a_cut_piece_of_audio_in_the_launcher_sounds_the_same() {
    let (app, t, ids) = audio();
    let doc = app.history.doc();
    for id in ids {
        let p = doc.placements[&id];
        // the middle of it
        let p =
            sat_doc::Placement { start: p.start + Ticks(PPQ), offset: p.offset + Ticks(PPQ), length: Ticks(PPQ), ..p };
        let mut cut = doc.clone();
        cut.placements = [(p.id, p)].into_iter().collect();
        let (clip, ops) = sat_ui::join::piece(&cut, &p).unwrap();
        let mut d = cut.clone();
        for op in ops {
            sat_doc::apply(&mut d, op).unwrap();
        }
        assert_eq!((d.clips[&clip].track, d.clips[&clip].length), (t, Ticks(PPQ)));
        let at = sat_doc::Placement { clip, offset: Ticks::ZERO, ..p };
        d.placements = [(at.id, at)].into_iter().collect();
        // (but for the short fades at its edges)
        let (a, b) = (heard(&app, &cut), heard(&app, &d));
        let sr = |t: Ticks| (t.0 as f64 / PPQ as f64 * 24_000.0) as usize;
        let (x, y) = (sr(p.start) + 200, sr(p.start + p.length) - 200);
        assert!(a[x..y].iter().any(|v| v.abs() > 0.1));
        let d = apart(&a[x..y], &b[x..y]);
        assert!(d < 0.02, "{d}");
    }
}

/// Two clips of a track with a euclid each, the first one selected.
fn euclids() -> (App, TrackId, ClipId, ClipId) {
    let mut doc = Document::new(1);
    let (t, op) = Op::add_track("t", None, 0);
    sat_doc::apply(&mut doc, op).unwrap();
    let z = doc.tracks[&t].instrument_zone.unwrap();
    let mut ops = sat_modules::instrument::default_patch_ops(z, &[]).0;
    sat_modules::instrument::plug_in(&doc, &mut ops);
    for op in ops {
        sat_doc::apply(&mut doc, op).unwrap();
    }
    let mut app = app(doc, sat_disk::Pool::default());
    app.arrange.selected_track = Some(t);
    app.draw_clip(t, Ticks::ZERO);
    let a = app.arrange.selected_clip.unwrap();
    // the roll it came with makes way for a euclid, which plays at once
    let roll = sat_modules::clip_sources(app.history.doc(), a)[0];
    app.edit("remove", vec![Op::RemoveModule { id: roll }]);
    let src = app.history.doc().tracks[&t].source_zone.unwrap();
    let (e, op) = sat_modules::add_module(app.history.doc(), src, sat_modules::EUCLID, (0.0, 0.0));
    app.edit("add module", vec![op]);
    assert_eq!(sat_modules::clip_sources(app.history.doc(), a), [e]);
    app.draw_clip(t, Ticks(BAR * 4));
    let b = app.arrange.selected_clip.unwrap();
    assert_ne!(a, b);
    app.select_clip(a);
    (app, t, a, b)
}

fn turn(app: &mut App, module: ModuleId, param: &str, value: f32) {
    app.edit("knob", vec![Op::SetValue { target: ParamTarget::Module { module, param: param.into() }, value }]);
}

#[test]
fn a_euclid_plays_every_region_of_its_track() {
    let (mut app, _, a, b) = euclids();
    let of = |app: &App, c| sat_modules::clip_sources(app.history.doc(), c);
    let e = of(&app, a)[0];
    assert_eq!(of(&app, b), [e], "a new region is played by the same one");
    turn(&mut app, e, "hits", 7.0);
    let heard = |app: &App, c| sat_modules::clip_notes(app.history.doc(), c).len();
    assert!(heard(&app, a) > 0);
    assert_eq!(heard(&app, a), heard(&app, b));
    // what was picked in the patch stays picked
    app.grid.selected = Some(e);
    app.select_clip(b);
    assert_eq!(app.grid.selected, Some(e));
}

#[test]
fn a_second_note_maker_is_enabled_in_the_region_in_view() {
    let (mut app, t, a, b) = euclids();
    let e = sat_modules::clip_sources(app.history.doc(), a)[0];
    app.select_clip(b);
    let src = app.history.doc().tracks[&t].source_zone.unwrap();
    let (m, op) = sat_modules::add_module(app.history.doc(), src, sat_modules::PIANO_ROLL, (0.0, 200.0));
    app.edit("add module", vec![op]);
    let doc = app.history.doc();
    let on = |m, c| sat_modules::blocks::enabled(doc, m, c);
    assert_eq!([on(e, a), on(e, b), on(m, a), on(m, b)], [true, true, false, true]);
    assert!(!sat_modules::clip_sources(doc, b).contains(&m), "the euclid plays on alone until it is cabled");
}

#[test]
fn another_instrument_plays_every_clip() {
    let (mut app, t, a, b) = euclids();
    let doc = app.history.doc();
    let played = [a, b].map(|c| sat_modules::clip_sources(doc, c));
    let z = doc.tracks[&t].instrument_zone.unwrap();
    // in one go, and after a while with none
    for apart in [false, true] {
        let doc = app.history.doc();
        let mut ops: Vec<Op> = doc.modules_on(z).map(|m| Op::RemoveModule { id: m.id }).collect();
        if apart {
            app.edit("remove", std::mem::take(&mut ops));
        }
        let (s, op) = sat_modules::add_module(app.history.doc(), z, sat_modules::instrument::SAMPLER, (0.0, 0.0));
        ops.push(op);
        app.edit("instrument", ops);
        let doc = app.history.doc();
        assert_eq!([a, b].map(|c| sat_modules::clip_sources(doc, c)), played);
        assert_eq!(doc.note_feeds(t).len(), 1, "cabled into {s}");
    }
}

/// Patches `from` into `to`, as a dragged cable does.
fn cable(app: &mut App, from: (ModuleId, &str), to: (ModuleId, &str)) {
    let (from, to) = (PortRef::new(from.0, from.1), PortRef::new(to.0, to.1));
    let ops = sat_modules::patch(app.history.doc(), &from, &to, None).unwrap();
    app.edit("patch", ops);
}

/// A sound that comes with sat, as one of the project.
fn built(app: &mut App, name: &str) -> sat_doc::AudioFile {
    let i = sat_ui::demo_sounds::SAMPLES.iter().position(|s| s.0 == name).unwrap();
    app.project_file(name, &sat_ui::demo_sounds::sample(i))
}

fn peak(app: &App) -> f32 {
    heard(app, app.history.doc()).iter().fold(0.0, |m, x| m.max(x.abs()))
}

#[test]
fn one_euclid_plays_a_sampler_for_each_ring() {
    use sat_modules::instrument as ins;
    let (mut app, t, a, _) = euclids();
    let e = sat_modules::clip_sources(app.history.doc(), a)[0];
    let z = app.history.doc().tracks[&t].instrument_zone.unwrap();
    let gone = app.history.doc().modules_on(z).map(|m| Op::RemoveModule { id: m.id }).collect();
    app.edit("remove", gone);
    let add = |app: &mut App, kind| {
        let (id, op) = sat_modules::add_module(app.history.doc(), z, kind, (0.0, 0.0));
        app.edit("add module", vec![op]);
        id
    };
    let split = add(&mut app, ins::NOTE_SPLIT);
    let (hat, kick) = (add(&mut app, ins::SAMPLER), add(&mut app, ins::SAMPLER));
    let loose = app.history.doc().cables_on(z).map(|k| Op::Disconnect { id: k.id }).collect();
    app.edit("unplug", loose);
    // a ring on c3 and one on c#3, an output for each
    let ops = sat_modules::euclid::add_lane(app.history.doc(), e, 49, 16).unwrap();
    app.edit("add lane", ops);
    for (key, note) in [("lo1", 49.0), ("hi1", 49.0), ("lo2", 48.0), ("hi2", 48.0)] {
        turn(&mut app, split, key, note);
    }
    cable(&mut app, (e, "pitch"), (split, "pitch"));
    cable(&mut app, (e, "gate"), (split, "gate"));
    // the hat's sampler played slices of a longer sound before: they go with it
    let slices = [0u64, 9_000, 20_000].into_iter().collect();
    app.edit("slices", vec![Op::SetModuleSlices { module: hat, slices }]);
    for (m, out, name) in [(hat, "1", "closed hat"), (kick, "2", "kick")] {
        let file = built(&mut app, name);
        app.load_file(Some(m), z, file);
        cable(&mut app, (split, out), (m, "gate"));
    }
    assert!(app.history.doc().modules[&hat].slices.is_empty());
    let both = peak(&app);
    let level = |app: &mut App, m, db| turn(app, m, "level", db);
    level(&mut app, kick, -60.0);
    let hats = peak(&app);
    level(&mut app, hat, -60.0);
    level(&mut app, kick, -6.0);
    let kicks = peak(&app);
    assert!(hats > 0.05 && kicks > 0.05 && both > 0.05, "{hats} {kicks} {both}");
    // the hat's ring off its output: only the kick is left
    level(&mut app, hat, -6.0);
    turn(&mut app, e, "l1.note", 60.0);
    level(&mut app, kick, -60.0);
    assert!(peak(&app) < 0.01);
}

#[test]
fn a_samplers_cable_is_pulled_out_and_put_in_with_the_mouse() {
    use sat_modules::{fx, instrument as ins};
    let (mut app, t, ..) = euclids();
    let (z, fxz) = (app.history.doc().tracks[&t].instrument_zone.unwrap(), app.history.doc().tracks[&t].fx_zones[0]);
    let gone = app.history.doc().modules_on(z).map(|m| Op::RemoveModule { id: m.id }).collect();
    app.edit("remove", gone);
    if !app.history.doc().modules_on(fxz).any(|m| m.kind == fx::FX_IN) {
        app.edit("fx", fx::chain(fxz, &[]));
    }
    let entry = app.history.doc().modules_on(fxz).find(|m| m.kind == fx::FX_IN).unwrap().id;
    let mut ids = Vec::new();
    for (kind, y) in [(ins::SAMPLER, 0.0), (ins::SAMPLER, 250.0), (ins::FILTER, 500.0)] {
        let (id, op) = sat_modules::add_module(app.history.doc(), z, kind, (0.0, y));
        let mut ops = vec![op];
        ins::plug_in(app.history.doc(), &mut ops);
        ops.push(Op::MoveModule { id: entry, pos: (700.0, 0.0) });
        app.edit("add module", ops);
        ids.push(id);
    }
    let [a, b, filter] = ids[..] else { unreachable!() };
    let from = |app: &App, m| {
        let d = app.history.doc();
        let mut v: Vec<_> = d.cables.values().filter(|k| k.from.module == m).map(|k| k.to.clone()).collect();
        assert!(v.len() < 2);
        v.pop()
    };
    let port = |m, k: &str| Some(PortRef::new(m, k));
    // the second one brought a mix for both
    let mix = app.history.doc().modules_on(fxz).find(|m| m.kind == fx::MERGE).unwrap().id;
    assert_eq!((from(&app, a), from(&app, b)), (port(mix, "1"), port(mix, "2")));
    assert_eq!(from(&app, mix), port(entry, "in"));
    app.view = MainView::Grid(z);
    app.dock.panel_open = false;
    app.grid_fit = true;
    app.lay_out(1800.0, 1100.0);
    app.lay_out(1800.0, 1100.0);
    let at = |app: &App, m, k: &str| {
        let l = app.grid_layout.as_ref().unwrap();
        let c = l.card(m).unwrap();
        l.to_view(c.outs.iter().chain(&c.ins).find(|(x, _)| *x == k).unwrap().1)
    };
    // the right-click menu of a cable takes out that one
    let l = app.grid_layout.clone().unwrap();
    let k = app.history.doc().cables.values().find(|k| k.from.module == b).unwrap().id;
    let bounds = l.canvas;
    let on = (0..200)
        .flat_map(|x| (0..200).map(move |y| (x, y)))
        .map(|(x, y)| {
            Point::new(bounds.x0 + bounds.width() * x as f64 / 200.0, bounds.y0 + bounds.height() * y as f64 / 200.0)
        })
        .find(|p| l.cables_at(app.history.doc(), *p).contains(&k))
        .expect("the cable shows");
    app.cursor = on;
    app.right_press();
    let (menu, target) = app.context.take().unwrap();
    let Target::Signal(_, cables) = &target else { panic!("a cable's menu") };
    let i = cables.iter().position(|c| *c == k).unwrap() as u32;
    let offered = |r: &ctx::Row| matches!(r, ctx::Row::Item(x) if matches!(x.act, Some(Act::Unplug(n)) if n == i));
    assert!(menu.rows.iter().any(|(r, _)| offered(r)));
    app.run_act(Act::Unplug(i), target);
    assert_eq!((from(&app, a), from(&app, b)), (port(mix, "1"), None));
    app.lay_out(1800.0, 1100.0);
    // pulled off the input onto nothing
    let (p, nothing) = (at(&app, mix, "1"), Point::new(bounds.x1 - 30.0, bounds.y0 + 200.0));
    drag(&mut app, p, nothing);
    assert_eq!(from(&app, a), None);
    // from the sampler into the filter, and from there into the effects
    let (p, q) = (at(&app, a, "out"), at(&app, filter, "in"));
    drag(&mut app, p, q);
    assert_eq!(from(&app, a), port(filter, "in"));
    let (p, q) = (at(&app, filter, "out"), at(&app, entry, "in"));
    drag(&mut app, p, q);
    assert_eq!(from(&app, filter), port(mix, "1"), "the way in is taken, by the mix");
}

#[test]
fn a_note_modules_knobs_are_modulated_like_any_other() {
    let (mut app, t, a, _) = euclids();
    let doc = app.history.doc();
    let (src, z) = (doc.tracks[&t].source_zone.unwrap(), doc.tracks[&t].instrument_zone.unwrap());
    let euclid = sat_modules::clip_sources(doc, a)[0];
    let (lfo, op) = sat_modules::add_module(doc, z, sat_modules::instrument::LFO, (0.0, 500.0));
    app.edit("lfo", vec![op]);
    let (arp, op) = sat_modules::add_module(app.history.doc(), src, sat_modules::notefx::ARP, (0.0, 400.0));
    app.edit("arp", vec![op]);
    let ops = sat_modules::euclid::add_lane(app.history.doc(), euclid, 60, 3).unwrap();
    app.edit("ring", ops);
    app.open_patch();
    app.select_clip(a);
    app.open_editor();
    app.show_source(euclid);
    app.steps.lane = 1;
    app.lay_out(1800.0, 1100.0);
    app.lay_out(1800.0, 1100.0);
    // right-click, "modulation…", "+ add", and the lfo is there to pick
    let l = app.grid_layout.clone().unwrap();
    let on_card = |m, k: &str| l.to_view(l.card(m).unwrap().face.iter().find(|c| c.key == k).unwrap().rect.center());
    let g = app.step_geom.clone().unwrap();
    let in_editor = |k: &str| g.fields.iter().find(|(x, _)| *x == k).unwrap().1.center();
    for (at, m, key) in [
        (on_card(euclid, "hits"), euclid, "hits"),
        (on_card(arp, "rate"), arp, "rate"),
        (in_editor("hits"), euclid, "l1.hits"),
        (in_editor("vel"), euclid, "l1.vel"),
    ] {
        app.cursor = at;
        app.right_press();
        let (_, target) = app.context.take().unwrap();
        assert!(matches!(target, Target::Knob(x, k) if x == m && k == key), "{key}");
        app.run_act(Act::Modulation, target);
        app.lay_out(1800.0, 1100.0);
        app.press_mod_section(sat_ui::mod_inspector::ModHit::Add, at, false);
        let (_, target) = app.context.take().unwrap();
        let Target::ModSource { sources, .. } = &target else { panic!("a list of sources") };
        let i = sources.iter().position(|s| *s == PortRef::new(lfo, "out")).expect("the lfo is offered");
        app.run_act(Act::Pick(i as u16), target);
        assert_eq!(app.history.doc().routes_to(m, key).count(), 1, "{key}");
        app.pop = None;
        app.lay_out(1800.0, 1100.0);
    }
    assert!(sat_modules::live::clip_is_live(app.history.doc(), a));
}

#[test]
fn blocks_are_drawn_dragged_copied_and_deleted() {
    use sat_ui::blockrow;
    let mut app = demo();
    let (id, at) = a_place(&app);
    let doc = app.history.doc().clone();
    let p = doc.placements[&id];
    let t = doc.clips[&p.clip].track;
    let of = |m: &&sat_doc::Module| doc.zones[&m.zone].track == t && doc.zones[&m.zone].kind == ZoneKind::Fx;
    let fx = doc.modules.values().filter(of).find(|m| sat_modules::blocks::can_row(&doc, m.id)).unwrap().id;
    app.edit("rows", blockrow::toggle(&doc, fx));
    for c in doc.clips_on(t) {
        app.edit("off", vec![Op::SetBlocks { clip: c.id, module: fx, blocks: Default::default() }]);
    }
    app.lay_out(1800.0, 1100.0);
    let row = |app: &App| {
        let l = app.layout.as_ref().unwrap();
        let r = l.rows.iter().find(|r| r.kind == RowKind::Module(fx)).copied().unwrap();
        r.y + r.h / 2.0
    };
    let pt = |app: &App, bar: f64| {
        let l = app.layout.as_ref().unwrap();
        Point::new(l.x_of_f(p.start.0 as f64 + bar * BAR as f64), row(app))
    };
    let blocks = |app: &App| -> Vec<(f64, f64)> {
        let v = app.history.doc().clips[&p.clip].blocks.get(&fx).cloned().unwrap_or_default();
        v.iter().map(|b| (b.start.0 as f64 / BAR as f64, b.end().0 as f64 / BAR as f64)).collect()
    };
    // (the row may be below the fold)
    app.arrange.scroll_y = at.y - 120.0;
    app.lay_out(1800.0, 1100.0);
    let empty = app.history.doc().clone();
    let (a, z) = (pt(&app, 0.5), pt(&app, 0.6));
    drag(&mut app, a, z);
    assert_eq!(blocks(&app), [(0.0, 1.0)]);
    let (a, z) = (pt(&app, 0.5), pt(&app, 1.5));
    drag(&mut app, a, z);
    assert_eq!(blocks(&app), [(1.0, 2.0)]);
    app.mods = ModifiersState::ALT;
    let (a, z) = (pt(&app, 1.5), pt(&app, 0.5));
    drag(&mut app, a, z);
    app.mods = ModifiersState::empty();
    assert_eq!(blocks(&app), [(0.0, 1.0), (1.0, 2.0)]);
    app.press_key(ModifiersState::empty(), Key::Named(NamedKey::Delete));
    assert_eq!(blocks(&app), [(1.0, 2.0)]);
    // each was one step
    for _ in 0..4 {
        app.undo(false);
    }
    assert!(*app.history.doc() == empty);
}

#[test]
fn clicking_a_knob_opens_its_lane_and_what_is_drawn_there_is_the_regions() {
    let (mut app, t, a, b) = euclids();
    let euclid = sat_modules::clip_sources(app.history.doc(), a)[0];
    let hits = ParamTarget::Module { module: euclid, param: "hits".into() };
    let click_knob = |app: &mut App| {
        if app.view == MainView::Arrange {
            app.open_patch();
        }
        for _ in 0..2 {
            app.lay_out(1800.0, 1100.0);
        }
        let l = app.grid_layout.clone().unwrap();
        let knob = l.card(euclid).unwrap().face.iter().find(|c| c.key == "hits").unwrap().rect.center();
        let at = l.to_view(knob);
        drag(app, at, at);
    };
    let has_lane = |app: &App| automation::lane_of(app.history.doc(), &hits).is_some();
    click_knob(&mut app);
    assert!(has_lane(&app));
    // again closes it, as nothing is drawn in it
    click_knob(&mut app);
    assert!(!has_lane(&app));
    click_knob(&mut app);
    // the region goes round twice
    let p = app.history.doc().placements.values().find(|p| p.clip == a).copied().unwrap();
    let len = app.history.doc().clips[&a].length;
    app.edit(
        "longer",
        vec![Op::UpdatePlacement { id: p.id, start: p.start, offset: p.offset, length: Ticks(len.0 * 2) }],
    );
    app.view = MainView::Arrange;
    app.lay_out(1800.0, 1100.0);
    let boxes = |app: &App| -> Vec<sat_ui::arrange::AutoBox> {
        let l = app.layout.as_ref().unwrap();
        l.autos.iter().filter(|x| x.track == t && x.target == hits).cloned().collect()
    };
    let points = |app: &App, clip| -> Vec<i64> {
        let env = app.history.doc().clips[&clip].envelopes.get(&hits).cloned().unwrap_or_default();
        env.iter().map(|p| p.tick.0).collect()
    };
    assert_eq!(boxes(&app).len(), 3, "twice round the first, and the second");
    // drawn the second time round, it is there the first time too
    let at = boxes(&app)[1].rect;
    let at = at.origin() + (at.width() * 0.5, at.height() * 0.3);
    drag(&mut app, at, at);
    assert_eq!(points(&app, a), [len.0 / 2]);
    assert!(points(&app, b).is_empty());
    let drawn: Vec<usize> = boxes(&app).iter().map(|x| x.points.len()).collect();
    assert_eq!(drawn, [1, 1, 0]);
    // dragged past its region's end it stays inside
    let from = boxes(&app)[0].points[0];
    drag(&mut app, from, from + (900.0, 0.0));
    assert!(points(&app, a)[0] <= len.0 && points(&app, a)[0] > len.0 / 2);
    // a lane with something in it is not closed by a click
    click_knob(&mut app);
    assert!(has_lane(&app));
}

#[test]
fn a_generators_notes_are_seen_and_copied_to_the_piano_roll() {
    let (mut app, _, a, b) = euclids();
    let euclid = sat_modules::clip_sources(app.history.doc(), a)[0];
    app.select_clip(a);
    app.open_editor();
    app.show_source(euclid);
    app.lay_out(1800.0, 1100.0);
    assert!(app.step_geom.is_some());
    let press = |app: &mut App, i: usize| {
        let sl = app.shell.unwrap();
        let at = piano_roll::maker_tools(piano_roll::tools_rect(sl.panel))[i].center();
        drag(app, at, at);
    };
    press(&mut app, 1);
    let notes = sat_modules::effective_notes(app.history.doc(), euclid, a);
    let g = app.roll_geom.clone().unwrap();
    assert_eq!(g.made.as_deref(), Some(&notes[..]));
    // looked at, not drawn in
    let before = app.history.doc().clone();
    let at = g.layout.grid.center();
    drag(&mut app, at, at);
    assert!(*app.history.doc() == before);
    press(&mut app, 2);
    let roll = app.arrange.panel_source.unwrap();
    assert_ne!(roll, euclid);
    assert_eq!(sat_modules::effective_notes(app.history.doc(), roll, a), notes);
    assert!(app.roll_geom.as_ref().unwrap().made.is_none());
    // the other region still has its euclid
    let on = |m, c| sat_modules::blocks::enabled(app.history.doc(), m, c);
    assert_eq!([on(euclid, a), on(roll, a), on(euclid, b), on(roll, b)], [false, true, true, false]);
    // both on: the euclid's notes lie behind those of the piano roll
    let ops = sat_modules::blocks::switch(app.history.doc(), euclid, a, true);
    app.edit("on", ops);
    app.lay_out(1800.0, 1100.0);
    let behind = &app.roll_geom.as_ref().unwrap().behind;
    assert!(behind.len() == 1 && behind[0].module == euclid && behind[0].notes == notes);
    app.undo(false);
    app.undo(false);
    assert!(*app.history.doc() == before);
}

#[test]
fn launches_are_recorded_onto_the_timeline() {
    let (mut app, t, a, _) = euclids();
    let scene = sat_doc::SceneId::new();
    app.edit("scene", vec![Op::AddScene { id: scene, name: "one".into(), index: 0 }]);
    app.edit("slot", vec![Op::SetSlot { track: t, scene, clip: Some(a) }]);
    app.edit("bar", vec![Op::SetLaunchQuant { quant: sat_doc::LaunchQuant::Bar }]);
    app.edit("not armed", vec![Op::SetTrackFlag { id: t, flag: TrackFlag::Arm, on: false }]);
    let at = |app: &mut App, bars: f64| {
        app.playback.clock = Some((Instant::now(), Ticks((bars * BAR as f64) as i64)));
        app.run_session();
    };
    // (no engine runs here: the clock moves the playhead)
    app.playback.handle = None;
    // playing from the launcher when recording starts
    app.launch(vec![(t, Some(a), Some(scene))], None);
    at(&mut app, 1.1);
    app.start_recording();
    assert!(!app.history.doc().tracks[&t].armed, "nothing else is recorded");
    at(&mut app, 5.5);
    app.launch(vec![(t, None, None)], None);
    at(&mut app, 6.2);
    at(&mut app, 8.0);
    let before = app.history.doc().clone();
    app.stop_recording();
    let doc = app.history.doc();
    let mut v: Vec<_> = doc.placements.values().filter(|p| p.clip == a).copied().collect();
    v.sort_by_key(|p| p.start);
    let last = v.last().unwrap();
    assert!((last.start.0 - BAR * 11 / 10).abs() < BAR / 50, "{last:?}");
    assert_eq!(last.start + last.length, Ticks(BAR * 6));
    assert_eq!(last.offset.0, last.start.0 % doc.clips[&a].length.0);
    app.undo(false);
    assert!(*app.history.doc() == before);
}

#[test]
fn the_dice_of_a_region_are_held_from_its_header() {
    let (mut app, t, a, b) = euclids();
    let src = app.history.doc().tracks[&t].source_zone.unwrap();
    let (turing, op) = sat_modules::add_module(app.history.doc(), src, sat_modules::TURING, (0.0, 400.0));
    app.edit("turing", vec![op]);
    let ops = sat_modules::wire(app.history.doc(), turing, a);
    app.edit("play", ops);
    app.lay_out(1800.0, 1100.0);
    let click = |app: &mut App, clip| {
        let r = app.layout.as_ref().unwrap().clips.iter().find(|c| c.clip == clip).unwrap().rect;
        let at = sat_ui::session::dice_button(r).unwrap().center();
        drag(app, at, at);
    };
    let held = |app: &App, clip: ClipId| app.history.doc().clips[&clip].hold.is_some();
    app.new_take();
    let notes = |app: &App| sat_modules::effective_notes(app.history.doc(), turing, a);
    let heard = notes(&app);
    click(&mut app, a);
    assert!(held(&app, a));
    app.new_take();
    assert_eq!(notes(&app), heard);
    click(&mut app, a);
    assert!(!held(&app, a));
    // one that rolls none has no dice to hold
    click(&mut app, b);
    assert!(!held(&app, b));
}
