//! Arrange layout and hit testing, without a GPU.

use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_ui::arrange::{ArrangeLayout, ArrangeState, Hit, RowKind};
use sat_ui::fixture::{bars, fixture};
use vello::kurbo::{Point, Rect};

fn layout() -> (sat_ui::fixture::Demo, ArrangeLayout) {
    let d = fixture();
    let l = ArrangeLayout::new(&d.doc, &ArrangeState::default(), Rect::new(0.0, 0.0, 1400.0, 700.0));
    (d, l)
}

#[test]
fn rows_follow_the_track_tree_with_returns_and_master_last() {
    let (d, l) = layout();
    let kinds: Vec<RowKind> = l.rows.iter().map(|r| r.kind).collect();
    assert_eq!(kinds.last(), Some(&RowKind::Master));
    assert_eq!(l.rows.last().unwrap().track, d.doc.master);
    assert_eq!(kinds.iter().filter(|k| **k == RowKind::Return).count(), 2);
    // a group comes right before its first child, which is indented one level
    let first = &l.rows[0];
    assert_eq!(first.kind, RowKind::Group);
    assert_eq!(l.rows[1].depth, 1);
    // rows stack without gaps
    for w in l.rows.windows(2) {
        assert_eq!(w[0].y + w[0].h, w[1].y);
    }
}

#[test]
fn time_maps_to_x_and_back() {
    let (_, l) = layout();
    for t in [Ticks::ZERO, bars(3), bars(7) + Ticks::QUARTER] {
        assert_eq!(l.tick_at(l.x_of(t)), t);
    }
}

#[test]
fn clicks_find_clips_headers_and_the_ruler() {
    let (d, l) = layout();
    let cb = l.clips.iter().find(|c| c.clip == d.selected).unwrap();
    assert_eq!(l.hit(cb.rect.center()), Hit::Clip { placement: cb.placement, clip: d.selected });
    let track = d.doc.clips[&d.selected].track;
    let row = l.rows.iter().find(|r| r.track == track && r.kind == RowKind::Track).unwrap();
    assert_eq!(l.hit(Point::new(20.0, row.y + 10.0)), Hit::Header(track));
    let x = l.x_of(bars(2));
    assert_eq!(l.hit(Point::new(x, l.ruler.y1 - 8.0)), Hit::Ruler(bars(2)));
    // the section lane above the bar numbers: the demo's intro covers bars 1-4
    let intro = d.doc.sections[0].id;
    assert_eq!(l.hit(Point::new(x, l.section_lane.center().y)), Hit::Section { id: intro, edge: false });
    // empty space in the bass lane before nothing is placed? every bar has a clip, so use the group lane
    let group_row = &l.rows[0];
    assert!(matches!(l.hit(Point::new(x, group_row.y + 2.0)), Hit::Lane(t, _) if t == group_row.track));
}

#[test]
fn collapsing_a_group_hides_its_children_and_their_clips() {
    let d = fixture();
    let group = d.doc.root[0];
    let mut st = ArrangeState::default();
    st.collapsed.insert(group);
    let l = ArrangeLayout::new(&d.doc, &st, Rect::new(0.0, 0.0, 1400.0, 700.0));
    let kids = &d.doc.tracks[&group].children;
    assert!(l.rows.iter().all(|r| !kids.contains(&r.track)));
    assert!(l.clips.iter().all(|c| !kids.contains(&d.doc.clips[&c.clip].track)));
}

#[test]
fn zoom_and_scroll() {
    let d = fixture();
    let st = ArrangeState { origin: bars(4), px_per_bar: 200.0, ..Default::default() };
    let l = ArrangeLayout::new(&d.doc, &st, Rect::new(0.0, 0.0, 1400.0, 700.0));
    assert_eq!(l.x_of(bars(4)), l.timeline.x0);
    assert_eq!(l.x_of(bars(5)) - l.x_of(bars(4)), 200.0);
    // clips that end before the origin are culled
    assert!(l.clips.iter().all(|c| c.rect.x1 >= l.timeline.x0));
}

#[test]
fn position_display() {
    let d = fixture();
    assert_eq!(sat_ui::shell::format_pos(&d.doc, Ticks::ZERO), "001.01.01");
    assert_eq!(sat_ui::shell::format_pos(&d.doc, bars(6) + Ticks::QUARTER + Ticks::sixteenths(1)), "007.02.02");
    let _ = TrackKind::Track;
}

#[test]
fn headers_mix_the_track_where_it_is() {
    use sat_ui::arrange::header_controls;
    let (d, l) = layout();
    let row = *l.rows.iter().find(|r| r.kind == RowKind::Track).unwrap();
    let hc = header_controls(&row, l.headers);
    let t = row.track;
    for (r, hit) in [
        (hc.mute, Hit::Mute(t)),
        (hc.solo, Hit::Solo(t)),
        (hc.arm, Hit::Arm(t)),
        (hc.auto, Hit::AutoToggle(t)),
        (hc.volume, Hit::Volume(t)),
        (hc.pan, Hit::Pan(t)),
    ] {
        let r = r.unwrap();
        assert_eq!(l.hit(r.center()), hit);
        assert!(r.x1 < hc.meter.unwrap().x0, "clear of the meter at the edge");
    }
    // the name area is still the header
    assert_eq!(l.hit(Point::new(l.headers.x0 + 30.0, row.y + 17.0)), Hit::Header(t));
    // a group folds at its chevron and mixes as a track does
    let g = *l.rows.iter().find(|r| r.kind == RowKind::Group).unwrap();
    let gc = header_controls(&g, l.headers);
    assert_eq!(l.hit(gc.fold.unwrap().center()), Hit::Fold(g.track));
    assert_eq!(l.hit(gc.volume.unwrap().center()), Hit::Volume(g.track));
    assert_eq!(gc.mute.unwrap().x0, hc.mute.unwrap().x0, "icons line up down the list");
    // the master has a level, and nothing to mute or solo
    let master = *l.rows.last().unwrap();
    let mc = header_controls(&master, l.headers);
    assert_eq!(master.track, d.doc.master);
    assert!(mc.mute.is_none() && mc.solo.is_none() && mc.arm.is_none() && mc.volume.is_some());
}

#[test]
fn the_toolbar_shows_the_launcher_the_timeline_or_both() {
    use sat_ui::arrange::{GUTTER_W, Tool, tools};
    let d = fixture();
    let at = Rect::new(0.0, 0.0, 1400.0, 700.0);
    let l =
        |launcher, timeline| ArrangeLayout::new(&d.doc, &ArrangeState { launcher, timeline, ..Default::default() }, at);
    let both = l(true, true);
    for (t, r) in &both.tools {
        assert_eq!(both.hit(r.center()), Hit::Tool(*t));
    }
    let has = |l: &ArrangeLayout, t| l.tools.iter().any(|(x, _)| *x == t);
    let song = l(false, true);
    assert!(song.launcher.is_none() && !has(&song, Tool::Launch) && has(&song, Tool::Snap));
    assert_eq!(song.timeline.x0, song.headers.x1 + GUTTER_W);
    let clips = l(true, false);
    assert!(clips.clips.is_empty() && clips.timeline.width() == 0.0 && !has(&clips, Tool::Snap));
    assert!(clips.slot_w > both.slot_w, "the scenes take the room");
    // buttons never overlap, however narrow the view
    for w in [360.0, 559.0, 560.0, 1400.0] {
        let t = tools(Rect::new(0.0, 0.0, w, 700.0), true, true);
        assert!(t.windows(2).all(|p| p[1].1.x1 <= p[0].1.x0) && t.iter().all(|(_, r)| r.x0 >= 0.0), "{w}");
    }
}

#[test]
fn arrows_back_to_the_arrangement_for_the_song_a_group_a_track_and_a_lane() {
    let (d, l) = layout();
    assert_eq!(l.hit(l.back_all.center()), Hit::Back(None));
    assert_eq!(l.hit(l.add_track.center()), Hit::AddTrack);
    let x = l.gutter.center().x;
    for row in l.rows.iter().filter(|r| r.y + r.h < l.gutter.y1) {
        let hit = l.hit(Point::new(x, row.y + row.h / 2.0));
        match row.kind {
            RowKind::Track | RowKind::Group => assert_eq!(hit, Hit::Back(Some(row.track))),
            RowKind::Lane(id) => assert_eq!(hit, Hit::BackLane(id)),
            _ => assert_eq!(hit, Hit::Nothing),
        }
    }
    // a group is away while any track in it is
    let mut s = sat_ui::session::SessionView::default();
    let group = d.doc.root[0];
    let kid = d.doc.tracks[&group].children[0];
    assert!(!s.away(&d.doc, group));
    s.following.insert(kid);
    assert!(s.away(&d.doc, group) && s.away(&d.doc, kid) && s.any_launcher());
    s.forget(&sat_ui::session::ColKey::Track(kid));
    assert!(!s.away(&d.doc, group) && !s.any_launcher());
}

#[test]
fn track_height_zoom_scales_rows_and_goes_compact() {
    let d = fixture();
    let tall = ArrangeState { track_h: 120.0, ..Default::default() };
    let l = ArrangeLayout::new(&d.doc, &tall, Rect::new(0.0, 0.0, 1400.0, 700.0));
    let row = l.rows.iter().find(|r| r.kind == RowKind::Track).unwrap();
    assert_eq!(row.clip_h, 120.0);
    assert!(!row.compact());
    let clip = l.clips.iter().find(|c| (c.rect.y0 - row.y).abs() < 0.5).unwrap();
    assert!(clip.rect.height() > 100.0, "clips grow with the row");
    let short = ArrangeState { track_h: 30.0, ..Default::default() };
    let l = ArrangeLayout::new(&d.doc, &short, Rect::new(0.0, 0.0, 1400.0, 700.0));
    let row = l.rows.iter().find(|r| r.kind == RowKind::Track).unwrap();
    assert!(row.compact());
    let hc = sat_ui::arrange::header_controls(row, l.headers);
    assert!((hc.mute.unwrap().center().y - (row.y + row.clip_h / 2.0)).abs() < 0.5, "one centred line");
    assert!(hc.volume.is_none(), "the numbers wait for a taller row");
    assert_eq!(l.hit(hc.mute.unwrap().center()), Hit::Mute(row.track));
}

#[test]
fn the_launcher_sits_between_headers_and_timeline_and_hits_slots() {
    use sat_ui::session::SessionHit;
    let d = fixture();
    let st = ArrangeState { launcher: true, ..Default::default() };
    let l = ArrangeLayout::new(&d.doc, &st, Rect::new(0.0, 0.0, 1400.0, 700.0));
    let lr = l.launcher.unwrap();
    assert_eq!(lr.x0, l.headers.x1);
    assert_eq!(l.timeline.x0, lr.x1 + sat_ui::arrange::GUTTER_W, "then the arrows, then the timeline");
    assert_eq!(l.scene_heads.len(), d.doc.scenes.len());
    let (s1, head) = l.scene_heads[0];
    // the triangle plays a scene, its name drags it into the song
    let play = Point::new(head.x0 + 5.0, head.center().y);
    assert_eq!(l.hit_with(Some(&d.doc), play), Hit::Session(SessionHit::Scene(s1)));
    assert_eq!(l.hit_with(Some(&d.doc), head.center()), Hit::Session(SessionHit::SceneName(s1)));
    let drums = d.doc.tracks.values().find(|t| t.name == "drums").unwrap().id;
    let row = *l.rows.iter().find(|r| r.track == drums && r.kind == RowKind::Track).unwrap();
    let cell = l.slot_rect(&row, 0).unwrap();
    let clip = d.doc.slots[&(s1, drums)];
    let doc = Some(&d.doc);
    assert_eq!(
        l.hit_with(doc, Point::new(cell.x0 + 5.0, cell.center().y)),
        Hit::Session(SessionHit::Launch(drums, s1, clip))
    );
    assert_eq!(l.hit_with(doc, Point::new(cell.x1 - 5.0, cell.center().y)), Hit::Session(SessionHit::Select(s1, clip)));
    // clips on the timeline still hit where drawn
    let cb = l.clips.iter().find(|c| c.clip == d.selected).unwrap();
    assert!(cb.rect.x0 >= l.timeline.x0);
    assert_eq!(l.hit_with(doc, cb.rect.center()), Hit::Clip { placement: cb.placement, clip: d.selected });
}

mod mixer {
    use sat_doc::*;
    use sat_ui::fixture::fixture;
    use sat_ui::mixer::{Knob, MixHit, MixerLayout, StripKind, returns};
    use vello::kurbo::{Point, Rect};

    fn body() -> Rect {
        Rect::new(4.0, 500.0, 1436.0, 770.0)
    }

    #[test]
    fn strips_follow_the_tree_with_returns_then_master_on_the_right() {
        let d = fixture();
        let l = MixerLayout::new(&d.doc, body(), 0.0, &Default::default());
        let kinds: Vec<StripKind> = l.strips.iter().map(|s| s.kind).collect();
        use StripKind::*;
        assert_eq!(kinds, vec![Group, Child, Child, Child, Group, Child, Child, Group, Child, Return, Return, Master]);
        let master = l.strips.last().unwrap();
        assert_eq!(master.track, d.doc.master);
        assert_eq!(master.rect.x1, body().x1, "master is pinned right");
        // edge to edge under the lines of the groups
        assert!(l.strips[..11].windows(2).all(|w| w[0].rect.x1 == w[1].rect.x0));
        assert_eq!(l.groups.len(), 3);
        assert_eq!((l.groups[0].1.x0, l.groups[0].1.x1), (l.strips[0].rect.x0, l.strips[3].rect.x1 - 1.0));
        // a folded group hides what is in it
        let shut = MixerLayout::new(&d.doc, body(), 0.0, &[l.strips[0].track].into());
        assert_eq!(shut.strips.len(), l.strips.len() - 3);
        assert_eq!(l.hit(l.strips[0].fold.unwrap().center()), MixHit::Fold(l.strips[0].track));
        // returns sit after a separator
        let sep = l.separators[0];
        assert_eq!(l.separators.len(), 1);
        let first_ret = l.strips.iter().find(|s| s.kind == Return).unwrap();
        assert_eq!(sep, first_ret.rect.x0 - 1.0);
        // tracks and groups get send knobs a, b and pan; returns and master only pan
        let rets = returns(&d.doc);
        let knobs: Vec<Knob> = l.strips[0].knobs.iter().map(|k| k.1).collect();
        assert_eq!(knobs, vec![Knob::Send(rets[0]), Knob::Send(rets[1]), Knob::Pan]);
        assert_eq!(first_ret.knobs.len(), 1);
        assert!(master.mute.is_none());
        assert_eq!(l.max_scroll, 0.0, "the demo fits");
    }

    #[test]
    fn tracks_arm_and_monitor_in_the_mixer() {
        let d = fixture();
        let l = MixerLayout::new(&d.doc, body(), 0.0, &Default::default());
        let vox = d.doc.tracks.values().find(|t| t.name == "vox").unwrap().id;
        let s = l.strip(vox).unwrap();
        assert_eq!(l.hit(s.arm.unwrap().center()), MixHit::Arm(vox));
        assert_eq!(l.hit(s.monitor.unwrap().center()), MixHit::Monitor(vox));
        assert!(s.arm.unwrap().y1 <= s.readout.y0 + 1.0, "the record row sits above the level");
        let master = l.strips.last().unwrap();
        assert!(master.arm.is_none() && master.monitor.is_none());
    }

    #[test]
    fn controls_hit_where_drawn() {
        let d = fixture();
        let l = MixerLayout::new(&d.doc, body(), 0.0, &Default::default());
        let s = &l.strips[1];
        let t = s.track;
        assert_eq!(l.hit(s.mute.unwrap().center()), MixHit::Mute(t));
        assert_eq!(l.hit(s.solo.unwrap().center()), MixHit::Solo(t));
        assert_eq!(l.hit(s.knobs[2].0.center()), MixHit::Knob(t, Knob::Pan));
        assert_eq!(l.hit(s.cap(0.5).center()), MixHit::Fader(t));
        assert_eq!(l.hit(s.peak.center()), MixHit::Peak(t));
        assert_eq!(l.hit(s.clip.center()), MixHit::Peak(t));
        assert_eq!(l.hit(l.loudness.center()), MixHit::Loudness);
        assert_eq!(l.hit(Point::new(s.rect.x0 + 6.0, s.rect.y0 + 8.0)), MixHit::Strip(t));
        assert_eq!(l.hit(s.readout.center()), MixHit::Fader(t));
        for pos in [0.0, 0.25, 0.83, 1.0] {
            assert!((s.fader_pos_at(s.fader_y(pos)) - pos).abs() < 1e-9);
        }
    }

    #[test]
    fn vcas_sit_between_the_returns_and_the_master() {
        let mut d = fixture();
        let t = d.doc.tracks.values().find(|t| t.name == "vox").unwrap().id;
        let (v, op) = Op::add_bus(TrackKind::Vca, "voices", None, 99);
        apply(&mut d.doc, op).unwrap();
        apply(&mut d.doc, Op::SetVca { id: t, vca: Some(v) }).unwrap();
        let l = MixerLayout::new(&d.doc, body(), 0.0, &Default::default());
        let n = l.strips.len();
        assert_eq!((l.strips[n - 2].track, l.strips[n - 2].kind), (v, StripKind::Vca));
        assert_eq!(l.strips[n - 3].kind, StripKind::Return);
        assert_eq!(l.separators.len(), 2);
        let s = &l.strips[n - 2];
        assert!(s.knobs.is_empty() && s.fold.is_none() && s.arm.is_none());
        assert!(s.mute.is_some() && s.solo.is_some());
        // its row in the arrangement, with its gain lane in it
        let st = sat_ui::arrange::ArrangeState::default();
        let a = sat_ui::arrange::ArrangeLayout::new(&d.doc, &st, Rect::new(0.0, 0.0, 1400.0, 2000.0));
        let row = a.rows.iter().position(|r| r.track == v).unwrap();
        assert_eq!(a.rows[row].kind, sat_ui::arrange::RowKind::Vca);
        assert_eq!(a.rows[row + 1].track, d.doc.master);
        assert!(a.autos.iter().any(|x| x.target == ParamTarget::Gain(v)));
        // a copy of a track stays on its VCA, and a VCA is copied too
        for x in [t, v] {
            let (id, ops) = sat_ui::tracks::duplicate_track(&d.doc, x).unwrap();
            let mut h = History::new(d.doc.clone(), 10);
            h.apply("copy", ops).unwrap();
            assert_eq!(h.doc().tracks[&id].vca, d.doc.tracks[&x].vca);
        }
        assert_eq!(sat_ui::tracks::vca_members(&d.doc, v), [t]);
    }

    #[test]
    fn a_meter_holds_its_peak_and_remembers_the_highest() {
        use sat_ui::mixer::{HOLD_SECS, Level, METER_FALL_DB};
        let mut l = Level::default();
        assert!(!l.live());
        l.update((0.5, 1.25), (0.2, 0.3), 0.01);
        assert_eq!((l.peak, l.rms, l.hold, l.max), ((0.5, 1.25), (0.2, 0.3), (0.5, 1.25), 1.25));
        // the bar falls at once, the line only after a while
        l.update((0.0, 0.0), (0.0, 0.0), 0.5);
        let fell = 0.5 * 10f32.powf(-METER_FALL_DB * 0.5 / 20.0);
        assert!((l.peak.0 - fell).abs() < 1e-6 && l.hold.0 == 0.5);
        l.update((0.0, 0.0), (0.0, 0.0), HOLD_SECS);
        assert!(l.hold.0 < 0.5 && l.hold.0 >= l.peak.0);
        for _ in 0..200 {
            l.update((0.0, 0.0), (0.0, 0.0), 0.1);
        }
        assert!(!l.live() && l.clipped() && l.max == 1.25, "the clip light stays on");
        l.reset();
        assert!(!l.clipped() && l.max == 0.0);
    }

    #[test]
    fn scrolling_slides_strips_under_a_fixed_master() {
        let mut d = fixture();
        // enough tracks to overflow
        for i in 0..12 {
            let (_, op) = Op::add_track(format!("t{i}"), None, 0);
            apply(&mut d.doc, op).unwrap();
        }
        let l0 = MixerLayout::new(&d.doc, body(), 0.0, &Default::default());
        assert!(l0.max_scroll > 0.0);
        let l1 = MixerLayout::new(&d.doc, body(), 1e9, &Default::default());
        let (a, b) = (&l0.strips[0], &l1.strips[0]);
        assert!((a.rect.x0 - b.rect.x0 - l0.max_scroll).abs() < 1e-9, "scroll clamps to the max");
        assert_eq!(l0.strips.last().unwrap().rect, l1.strips.last().unwrap().rect);
        // the strip scrolled under master's left edge is not hit there; master is
        let m = l1.strips.last().unwrap();
        let name_row = Point::new(m.rect.x0 + 20.0, m.rect.y0 + 8.0);
        assert_eq!(l1.hit(name_row), MixHit::Strip(m.track));
        let under = Point::new(m.rect.x0 - 2.0, m.rect.y0 + 8.0);
        assert!(matches!(l1.hit(under), MixHit::Strip(t) if t != m.track));
    }
}

mod roll {
    use sat_doc::sat_time::Ticks;
    use sat_ui::fixture::fixture;
    use sat_ui::piano_roll::{RollHit, RollLane, RollView, SNAPS, Tool, clip_notes, geometry, next_snap, snap_label};
    use vello::kurbo::{Point, Rect};

    fn panel() -> Rect {
        Rect::new(4.0, 594.0, 1436.0, 896.0)
    }

    #[test]
    fn note_curves_hit_under_their_notes() {
        use sat_doc::*;
        let mut d = fixture();
        let (module, mut notes) = clip_notes(&d.doc, d.selected, None);
        let id = CurveId::new();
        let p = |tick, value| Breakpoint { tick, value, curve: Curve::Linear };
        let len = notes[0].len;
        let curves = NoteCurves { bend: vec![p(Ticks(0), 0.0), p(len, 20.0)].into(), ..NoteCurves::default() };
        notes[0].expr.curves = Some(id);
        apply(&mut d.doc, Op::SetCurves { id, curves }).unwrap();
        let op = Op::WritePattern { module: module.unwrap(), clip: d.selected, notes: notes.clone().into() };
        apply(&mut d.doc, op).unwrap();
        let mut view = RollView { lane: RollLane::Bend, selected: vec![0], ..RollView::default() };
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &view).unwrap();
        let cl = g.curves.as_ref().unwrap();
        assert_eq!(cl.bend, 24.0, "wide enough for the note");
        assert_eq!(g.hit(&notes, cl.range.unwrap().center()), RollHit::BendRange);
        let (i, at) = cl.points[0][1];
        assert!(matches!(g.hit(&notes, at), RollHit::Curve { note: Some(0), index: Some(k), .. } if k == i));
        // between its points: a place for a new one
        let l = &g.layout;
        let mid = Point::new(l.x_of(notes[0].start + Ticks(len.0 / 2)), l.vel.y1 - 6.0);
        assert!(matches!(g.hit(&notes, mid), RollHit::Curve { note: Some(0), index: None, pos, .. } if pos < 0.1));
        // the chooser has every lane, none over another
        assert!(g.lanes.windows(2).all(|w| w[0].1.y1 <= w[1].1.y0 && w[0].1.height() > 8.0));
        view.lane = RollLane::Velocity;
        assert!(geometry(&d.doc, Some(d.selected), None, panel(), &view).unwrap().curves.is_none());
    }

    #[test]
    fn notes_grid_velocity_and_buttons_hit_where_drawn() {
        let d = fixture();
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &RollView::default()).unwrap();
        let (module, notes) = clip_notes(&d.doc, d.selected, None);
        assert_eq!(g.module, module);
        let l = &g.layout;
        let n = notes[3];
        let r = l.note_rect(&n);
        assert_eq!(g.hit(&notes, Point::new(r.x0 + 2.0, r.center().y)), RollHit::Note { index: 3, edge: false });
        assert_eq!(g.hit(&notes, Point::new(r.x1 - 1.0, r.center().y)), RollHit::Note { index: 3, edge: true });
        // an empty cell maps back to its tick and pitch
        let (t, p) = (Ticks(240 * 31), l.lo);
        assert!(!notes.iter().any(|n| n.pitch == p && n.start <= t && n.start + n.len > t));
        let pt = Point::new(l.x_of(t) + 0.05, l.y_of(p) + l.row_h() / 2.0);
        assert_eq!(g.hit(&notes, pt), RollHit::Grid { tick: t, pitch: p });
        // the velocity lane finds the nearest stem and reads the value
        let vx = l.x_of(notes[0].start) + 1.0;
        let RollHit::Velocity { index, value } = g.hit(&notes, Point::new(vx, l.vel_y(0.5))) else { panic!() };
        assert_eq!(index, Some(0));
        assert!((value - 0.5).abs() < 0.01);
        assert_eq!(g.hit(&notes, g.tools[1].1.center()), RollHit::Tool(Tool::Select));
        assert_eq!(g.hit(&notes, g.snap.center()), RollHit::Snap);
        assert_eq!(g.hit(&notes, g.quantise.center()), RollHit::Side(sat_ui::piano_roll::SidePage::Quantize));
    }

    #[test]
    fn a_fixed_bottom_pitch_holds_the_rows_still() {
        let d = fixture();
        let view = RollView { lo: Some(30), ..Default::default() };
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &view).unwrap();
        assert_eq!(g.layout.lo, 30);
        let top = RollView { lo: Some(127), ..Default::default() };
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &top).unwrap();
        assert_eq!(g.layout.hi, 127, "scrolling up stops with the top row at 127");
    }

    #[test]
    fn zooming_time_holds_the_tick_under_the_pointer() {
        let d = fixture();
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &RollView::default()).unwrap();
        let l = &g.layout;
        assert!(l.fits());
        let x = l.grid.x0 + l.grid.width() * 0.3;
        let at = l.tick_at(x);
        let (zoom, x0) = l.zoomed(3.0, x).unwrap();
        let view = RollView { zoom: Some(zoom), x0, ..Default::default() };
        let g2 = geometry(&d.doc, Some(d.selected), None, panel(), &view).unwrap();
        assert!(!g2.layout.fits());
        assert!((g2.layout.tick_at(x).0 - at.0).abs() <= 2, "the tick under the pointer stays put");
        assert!(l.zoomed(0.2, x).is_none(), "zooming out past the clip fits it again");
    }

    #[test]
    fn row_height_zoom_and_folding_to_the_key() {
        let mut d = fixture();
        let short = RollView { row_h: 8.0, lo: Some(40), ..Default::default() };
        let tall = RollView { row_h: 24.0, lo: Some(40), ..Default::default() };
        let a = geometry(&d.doc, Some(d.selected), None, panel(), &short).unwrap();
        let b = geometry(&d.doc, Some(d.selected), None, panel(), &tall).unwrap();
        assert!(a.layout.rows.len() > 2 * b.layout.rows.len());
        d.doc.key = sat_doc::Key { root: 9, scale: 2 }; // a minor
        let roll = a.module.unwrap();
        d.doc.modules.get_mut(&roll).unwrap().params.insert("key".into(), 0.0);
        let fold = RollView { fold: true, lo: Some(57), ..Default::default() };
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &fold).unwrap();
        let l = &g.layout;
        assert!(l.rows.iter().all(|p| sat_ui::piano_roll::in_key(*p, d.doc.key)));
        assert_eq!(l.lo, 57);
        // rows map back to their pitches
        for &p in &l.rows {
            assert_eq!(l.pitch_at(l.y_of(p) + l.row_h() / 2.0), p);
        }
        // scrolling walks key rows
        assert_eq!(l.scrolled(1), 59);
    }

    #[test]
    fn the_key_buttons_hit_where_drawn() {
        let mut d = fixture();
        let open = RollView::default();
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &open).unwrap();
        let (roll, notes) = clip_notes(&d.doc, d.selected, None);
        // no scale to start with: the buttons are there, and ask for one
        assert_eq!(g.hit(&notes, g.scale.center()), RollHit::Scale);
        assert_eq!(g.hit(&notes, g.in_key.center()), RollHit::InKey);
        d.doc.key = sat_doc::Key { root: 9, scale: 2 };
        d.doc.modules.get_mut(&roll.unwrap()).unwrap().params.insert("key".into(), 0.0);
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &open).unwrap();
        assert_eq!(g.hit(&notes, g.scale.center()), RollHit::Scale);
        assert_eq!(g.hit(&notes, g.fold.center()), RollHit::Fold);
        assert_eq!(g.hit(&notes, g.in_key.center()), RollHit::InKey);
    }

    #[test]
    fn the_lane_under_the_notes_edits_velocity_or_a_clip_envelope() {
        let d = fixture();
        let c = d.doc.clips.values().find(|c| c.name == "bass c").unwrap();
        let (_, notes) = clip_notes(&d.doc, c.id, None);
        let g = geometry(&d.doc, Some(c.id), None, panel(), &RollView::default()).unwrap();
        assert!(g.envelope.is_none(), "velocity by default");
        for (k, r) in g.lanes {
            let want = if k == RollLane::Cc { RollHit::CcMenu } else { RollHit::Lane(k) };
            assert_eq!(g.hit(&notes, r.center()), want);
        }
        // the cc picker lists the track's knobs; picking one is a hit on it
        let v = RollView { cc_menu: true, ..Default::default() };
        let g = geometry(&d.doc, Some(c.id), None, panel(), &v).unwrap();
        let m = g.cc_menu.clone().unwrap();
        let (i, e) = m.entries.iter().enumerate().find(|(_, e)| e.target.is_some()).unwrap();
        assert_eq!(g.hit(&notes, e.rect.center()), RollHit::CcPick(i));
        assert!(m.entries.iter().all(|e| m.rect.contains(e.rect.center())));
        // the pan lane shows the clip's envelope: points hit, empty space adds
        let v = RollView { lane: RollLane::EnvPan, ..Default::default() };
        let g = geometry(&d.doc, Some(c.id), None, panel(), &v).unwrap();
        let (_, pts) = g.envelope.clone().unwrap();
        assert_eq!(pts.len(), 3);
        assert!(matches!(g.hit(&notes, pts[1]), RollHit::Envelope { index: Some(1), .. }));
        let l = &g.layout;
        let empty = Point::new(l.x_of(Ticks(240)), l.vel.y0 + 8.0);
        let RollHit::Envelope { index: None, tick, pos } = g.hit(&notes, empty) else { panic!() };
        assert!((tick.0 - 240).abs() <= 1 && pos > 0.8, "{tick:?} {pos}");
    }

    #[test]
    fn grid_choices_cycle() {
        assert_eq!(snap_label(Some(Ticks(240))), "snap 1/16");
        assert_eq!(snap_label(None), "snap off");
        let mut s = SNAPS[0];
        for _ in 0..SNAPS.len() {
            s = next_snap(s);
        }
        assert_eq!(s, SNAPS[0]);
    }
}

mod steps {
    use sat_doc::*;
    use sat_modules::{Editor, euclid};
    use sat_ui::fixture::fixture;
    use sat_ui::steps::{PAGE, StepField, StepHit, StepView, geometry, lane_name, source};
    use vello::kurbo::{Point, Rect};

    fn panel() -> Rect {
        Rect::new(4.0, 594.0, 1436.0, 896.0)
    }

    fn clip(d: &Document, name: &str) -> ClipId {
        d.clips.values().find(|c| c.name == name).unwrap().id
    }

    #[test]
    fn piano_roll_clips_get_no_step_editor() {
        let d = fixture();
        assert_eq!(source(&d.doc, d.selected, None).unwrap().1, Editor::PianoRoll);
        assert!(geometry(&d.doc, Some(d.selected), None, panel(), &StepView::default()).is_none());
    }

    #[test]
    fn the_panel_edits_the_source_picked_in_the_patch() {
        use sat_ui::dock::PanelKind;
        use sat_ui::panel::PanelView;
        use sat_ui::panel::panel_source;
        let mut d = fixture();
        let clip = d.selected;
        let track = d.doc.clips[&clip].track;
        let grid = d.doc.tracks[&track].source_zone.unwrap();
        // a euclid beside the clip's piano roll, not wired to it
        let roll = sat_modules::editing_source(&d.doc, clip).unwrap();
        let eu = ModuleId::new();
        let kind = sat_modules::EUCLID;
        let (params, pos) = (sat_modules::default_params(kind), (900.0, 900.0));
        let op = Op::AddModule { id: eu, grid, kind: kind.into(), name: "euclid x".into(), params, pos };
        let mut h = History::new(d.doc.clone(), 10);
        h.apply("eu", [op]).unwrap();
        d.doc = h.doc().clone();
        assert_eq!(panel_source(&d.doc, clip, None), Some(roll), "the wired source shows first");
        // picking the euclid: the panel shows its editor, at the shared height
        let pick = Some(eu);
        assert_eq!(panel_source(&d.doc, clip, pick), pick);
        assert_eq!(source(&d.doc, clip, pick).unwrap().1, Editor::Euclid);
        let g = geometry(&d.doc, Some(clip), pick, panel(), &StepView::default()).unwrap();
        assert_eq!((g.module, g.editor), (eu, Editor::Euclid));
        let kind = sat_ui::shell::panel_kind(&d.doc, PanelView::Clip, Some(clip), pick);
        assert_eq!(kind, PanelKind::Tall);
        // a pick that is not one of a clip's sources falls back to its feed
        let other = clip_of_other_track(&d.doc, track);
        assert_eq!(sat_ui::panel::panel_source(&d.doc, other, pick), sat_modules::editing_source(&d.doc, other));
    }

    fn clip_of_other_track(d: &Document, track: TrackId) -> ClipId {
        d.clips.values().find(|c| c.track != track && sat_modules::editing_source(d, c.id).is_some()).unwrap().id
    }

    #[test]
    fn drum_lanes_hit_where_laid_out() {
        let d = fixture();
        let groove = clip(&d.doc, "groove");
        let g = geometry(&d.doc, Some(groove), None, panel(), &StepView::default()).unwrap();
        // a lane per pad of the rack
        assert_eq!(g.editor, Editor::Euclid);
        assert_eq!(g.pages.len(), 2, "a page per bar");
        let m = &d.doc.modules[&g.module];
        let lanes = euclid::lanes(m);
        assert_eq!(lanes.iter().map(|l| l.note).collect::<Vec<_>>(), [36, 37, 38, 39, 40, 42, 45, 46, 49]);
        assert!(lanes.iter().all(|l| l.hits == 0), "plain step rows");
        let track = d.doc.clips[&groove].track;
        assert_eq!((lane_name(&d.doc, track, 36), lane_name(&d.doc, track, 40)), ("kick".into(), "snare".into()));
        // one ring is picked: its steps, numbers and knobs show
        let view = StepView { lane: 1, ..Default::default() };
        let g = geometry(&d.doc, Some(groove), None, panel(), &view).unwrap();
        assert_eq!((g.lane, g.tabs.len(), g.steps_at.len()), (1, 9, PAGE));
        let (step, r) = g.steps_at[5];
        assert_eq!(step, 5);
        assert_eq!(g.hit(r.center()), StepHit::LaneCell { lane: 1, step: 5 });
        for (k, r) in &g.fields {
            assert_eq!(g.hit(r.center()), StepHit::LaneField { lane: 1, key: k });
        }
        let tab = g.tabs[1];
        assert_eq!(g.hit(tab.mute.center()), StepHit::LaneMute(1));
        assert_eq!(g.hit(tab.remove.unwrap().center()), StepHit::LaneRemove(1));
        assert_eq!(g.hit(tab.rect.center()), StepHit::LaneName(1));
        assert!(g.tabs[0].remove.is_none(), "only the picked ring can go");
        assert_eq!(g.hit(g.add_lane.unwrap().center()), StepHit::AddLane);
        assert_eq!(g.hit(g.pages[1].center()), StepHit::Page(1));
        assert_eq!(g.hit(g.inspect[2].1.center()), StepHit::Inspect(StepField::Ratchet));
        // on the circle: the ring under the pointer and its step, from the top
        let dial = g.dial.clone().unwrap().0;
        assert_eq!(dial.rings.len(), 9);
        let c = dial.center;
        assert_eq!(g.hit(Point::new(c.x, c.y - dial.rings[0])), StepHit::Dial(Some((0, 0))));
        assert_eq!(g.hit(Point::new(c.x + dial.rings[8], c.y)), StepHit::Dial(Some((8, 4))));
        assert_eq!(g.hit(c), StepHit::Dial(None));
        // the second page shows steps 16..32, and an out-of-range page clamps
        let g2 = geometry(&d.doc, Some(groove), None, panel(), &StepView { page: 7, ..Default::default() }).unwrap();
        assert_eq!((g2.page, g2.steps_at[0].0), (1, 16));
        let dial = g2.dial.clone().unwrap().0;
        assert_eq!(g2.hit(Point::new(c.x, c.y + dial.rings[0])), StepHit::Dial(Some((0, 24))));
        // nothing overlaps or leaves the panel
        let all: Vec<Rect> = (g.steps_at.iter().map(|s| s.1))
            .chain(g.tabs.iter().map(|t| t.rect))
            .chain(g.fields.iter().map(|f| f.1))
            .chain(g.inspect.iter().map(|f| f.1))
            .chain(g.add_lane)
            .collect();
        for (i, a) in all.iter().enumerate() {
            assert!(panel().inflate(0.5, 0.5).contains_rect(*a), "{a:?}");
            for b in &all[i + 1..] {
                let o = a.intersect(*b);
                assert!(o.width() < 0.01 || o.height() < 0.01, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn the_circle_grows_with_the_panel() {
        let d = fixture();
        let groove = clip(&d.doc, "groove");
        let tall = Rect::new(4.0, 300.0, 1436.0, 896.0);
        let ring = |r| geometry(&d.doc, Some(groove), None, r, &StepView::default()).unwrap().dial.unwrap().0.rings[0];
        assert!(ring(tall) > ring(panel()));
    }

    #[test]
    fn euclid_lane_buttons_and_steps_hit_where_laid_out() {
        let d = fixture();
        let eu = clip(&d.doc, "euclid");
        let g = geometry(&d.doc, Some(eu), None, panel(), &StepView::default()).unwrap();
        assert_eq!(g.editor, Editor::Euclid);
        assert_eq!(g.tabs.len(), 1);
        assert!(g.pages.is_empty());
        assert_eq!(g.steps_at.len(), 16);
        assert_eq!(g.hit(g.bake.unwrap().center()), StepHit::Bake);
        assert_eq!(g.hit(g.clear.unwrap().center()), StepHit::Clear);
        assert_eq!(g.hit(g.mode.unwrap().center()), StepHit::Mode);
        assert_eq!(g.hit(g.steps_at[9].1.center()), StepHit::LaneCell { lane: 0, step: 9 });
        // the fixture's hand edits: step 3 on, step 9 off
        let on: Vec<i64> = sat_modules::effective_notes(&d.doc, g.module, eu).iter().map(|n| n.start.0 / 240).collect();
        assert_eq!(on, vec![0, 2, 3, 5, 7, 12, 14]);
        let p = d.doc.pattern(g.module, eu).unwrap();
        assert_eq!(p.steps.len(), 2);
        assert!(p.overrides.is_empty());
    }
}

mod patch {
    use sat_ui::fixture::fixture;
    use sat_ui::patch::{PatchHit, PatchLayout, PatchView, free_pos, to_pos, to_screen};
    use vello::kurbo::{Point, Rect, Vec2};

    fn area() -> Rect {
        Rect::new(4.0, 44.0, 1436.0, 590.0)
    }

    fn layout(doc: &sat_doc::Document, zone: sat_doc::ZoneId, r: Rect, v: &PatchView) -> Option<PatchLayout> {
        sat_ui::patch::layout(doc, zone, r, v, None)
    }

    #[test]
    fn a_zoomed_canvas_hits_what_it_draws() {
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].instrument_zone.unwrap();
        for zoom in [0.3, 0.5, 0.8, 1.25] {
            let view = PatchView { zoom, ..PatchView::default() };
            let l = layout(&d.doc, grid, area(), &view).unwrap();
            assert_eq!(l.zoom, zoom);
            for c in &l.cards {
                let head = l.to_view(c.header.center());
                if !l.canvas.contains(head) {
                    continue;
                }
                assert_eq!(l.hit(head), PatchHit::Header(c.module), "zoom {zoom}");
                assert!((l.to_world(head) - c.header.center()).hypot() < 1e-9);
                for (k, at) in &c.ins {
                    if l.canvas.contains(l.to_view(*at)) {
                        assert_eq!(l.input_near(l.to_view(*at)), Some((c.module, *k)));
                    }
                }
                // zoomed out, cards are just a name and ports
                if zoom < sat_ui::patch::COMPACT_BELOW {
                    assert!(c.face.is_empty() && c.params.is_empty());
                }
            }
        }
    }

    #[test]
    fn the_minimap_shows_the_whole_patch_and_moves_the_view() {
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].instrument_zone.unwrap();
        let l = layout(&d.doc, grid, area(), &PatchView::default()).unwrap();
        let m = l.minimap.clone().expect("the patch doesn't fit at 100%");
        assert!(l.canvas.contains_rect(m.rect));
        assert_eq!(l.hit(m.rect.center()), PatchHit::Minimap);
        assert!(
            m.cards.len() == l.cards.len() && m.cards.iter().all(|(_, r)| m.rect.inflate(1.0, 1.0).contains_rect(*r))
        );
        // a click at its right edge scrolls the view right; its left edge, back to the start
        let right = m.scroll_at(Point::new(m.rect.x1 - 1.0, m.rect.center().y));
        assert!(right.x > 0.0);
        assert_eq!(m.scroll_at(Point::new(m.rect.x0, m.rect.y0)), Vec2::ZERO);
        // when everything fits there's none
        let (zoom, scroll) = sat_ui::patch::fit(&d.doc, track, l.canvas.size());
        let fitted = layout(&d.doc, grid, area(), &PatchView { zoom, scroll, ..PatchView::default() }).unwrap();
        assert!(fitted.minimap.is_none());
    }

    #[test]
    fn fit_shows_every_module() {
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].instrument_zone.unwrap();
        let l = layout(&d.doc, grid, area(), &PatchView::default()).unwrap();
        let (zoom, scroll) = sat_ui::patch::fit(&d.doc, track, l.canvas.size());
        assert!((sat_ui::patch::ZOOM_MIN..=1.0).contains(&zoom));
        let l = layout(&d.doc, grid, area(), &PatchView { zoom, scroll, ..PatchView::default() }).unwrap();
        assert!(!l.cards.is_empty());
        for c in &l.cards {
            let r = vello::kurbo::Rect::from_points(
                l.to_view(c.rect.origin()),
                l.to_view(Point::new(c.rect.x1, c.rect.y1)),
            );
            assert!(l.canvas.inflate(1.0, 1.0).contains_rect(r), "{r:?} in {:?}", l.canvas);
        }
    }

    #[test]
    fn cards_ports_and_wires_line_up() {
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].source_zone.unwrap();
        let l = layout(&d.doc, grid, area(), &PatchView::default()).unwrap();
        let cards: Vec<_> = l.cards.iter().filter(|c| c.kind == sat_doc::ZoneKind::Source).collect();
        assert_eq!(cards.len(), 3, "a piano roll and a euclid for other regions, joined by a merge");
        let card = |kind: &str| l.cards.iter().find(|c| d.doc.modules[&c.module].kind == kind).unwrap();
        let [pr, eu, merge] =
            [sat_modules::PIANO_ROLL, sat_modules::EUCLID, sat_modules::notefx::MERGE_NOTES].map(card);
        let wire = |a: &sat_ui::patch::Card, out: &str, kind: &str, port: &str| {
            let from = a.outs.iter().find(|(k, _)| *k == out).unwrap().1;
            let to = card(kind).ins.iter().find(|(k, _)| *k == port).unwrap().1;
            l.wires.iter().any(|w| w.from == from && w.to == to)
        };
        assert!(wire(merge, "pitch", sat_modules::instrument::VCO, "pitch"));
        assert!(wire(merge, "gate", sat_modules::instrument::ADSR, "gate"));
        let into = |a: &sat_ui::patch::Card| l.wires.iter().any(|w| w.from == a.outs[0].1);
        assert!(into(pr) && into(eu));
        // one of several note makers always has its row, an effect or an
        // lfo when its button is pressed
        assert!([pr, eu, merge].iter().all(|c| c.rows.is_none()));
        // (on a canvas with room for the whole patch)
        let wide = layout(&d.doc, grid, Rect::new(4.0, 44.0, 9000.0, 3000.0), &PatchView::default()).unwrap();
        let with: Vec<_> = wide.cards.iter().filter(|c| c.rows.is_some()).collect();
        assert!(!with.is_empty());
        for c in with {
            assert_eq!(wide.hit(c.rows.unwrap().center()), PatchHit::Rows(c.module));
            assert!(c.power.is_none_or(|w| c.rows.unwrap().x1 <= w.x0));
        }
        let out = pr.outs[0].1;
        assert_eq!(l.hit(out), PatchHit::Out(pr.module, "pitch"));
        assert_eq!(l.hit(Point::new(out.x + 4.0, out.y + 3.0)), PatchHit::Out(pr.module, "pitch"));
        assert_eq!(l.hit(pr.header.center()), PatchHit::Header(pr.module));
        let hits = eu.face.iter().find(|k| k.key == "hits").unwrap();
        assert_eq!(l.hit(hits.center()), PatchHit::Param(eu.module, "hits"));
        assert_eq!(l.hit(eu.preview.unwrap().center()), PatchHit::Module(eu.module));
        assert_eq!(l.hit(Point::new(l.canvas.x1 - 400.0, l.canvas.y1 - 60.0)), PatchHit::Canvas);
        // the canvas is all there is: the track and clip in one corner, tidy
        // and the zoom in the other
        assert_eq!(l.canvas, area());
        assert_eq!(l.hit(l.place.center()), PatchHit::Place);
        assert_eq!(l.hit(l.tidy.center()), PatchHit::Tidy);
        assert_eq!(l.hit(l.percent.center()), PatchHit::Zoom);
        assert!(l.place.x1 < l.tidy.x0 && l.tidy.x1 <= l.percent.x0);
        let ins = l.cards.iter().find(|c| c.kind == sat_doc::ZoneKind::Instrument).unwrap();
        assert_eq!(l.zone_at(&d.doc, ins.rect.center()).map(|z| z.0), Some(sat_doc::ZoneKind::Instrument));
    }

    #[test]
    fn tidying_lines_cards_up_by_what_feeds_what() {
        use sat_doc::{History, Op};
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let mut h = History::new(d.doc.clone(), 10);
        // every card thrown onto one pile
        let grids: Vec<_> = sat_ui::patch::grid_kinds(&d.doc, track).into_iter().map(|g| g.1).collect();
        let ids: Vec<_> = grids.iter().flat_map(|z| d.doc.modules_on(*z)).map(|m| m.id).collect();
        h.apply("pile", ids.iter().map(|id| Op::MoveModule { id: *id, pos: (40.0, 40.0) })).unwrap();
        let ops = sat_ui::patch::tidy(h.doc(), track);
        h.apply("tidy", ops).unwrap();
        let doc = h.doc();
        let l = layout(doc, grids[0], area(), &PatchView::default()).unwrap();
        for (i, a) in l.cards.iter().enumerate() {
            for b in &l.cards[i + 1..] {
                let o = a.rect.intersect(b.rect);
                assert!(o.width() <= 0.0 || o.height() <= 0.0, "cards don't overlap");
            }
        }
        // sound runs left to right
        for k in doc.cables.values() {
            let to = &k.to;
            let (Some(a), Some(b)) = (l.card(k.from.module), l.card(to.module)) else { continue };
            if a.kind == b.kind && sat_modules::feedback_cables(doc, doc.modules[&a.module].zone).is_empty() {
                assert!(
                    a.rect.x1 <= b.rect.x0,
                    "{} feeds {}",
                    doc.modules[&a.module].name,
                    doc.modules[&b.module].name
                );
            }
        }
        // tidying a tidy patch changes nothing
        assert!(sat_ui::patch::tidy(doc, track).is_empty());
    }

    #[test]
    fn panning_moves_cards_and_positions_round_trip() {
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].source_zone.unwrap();
        let v = PatchView { scroll: Vec2::new(30.0, 10.0), ..Default::default() };
        let a = layout(&d.doc, grid, area(), &PatchView::default()).unwrap();
        let b = layout(&d.doc, grid, area(), &v).unwrap();
        assert_eq!(a.cards[0].rect.origin() - b.cards[0].rect.origin(), Vec2::new(30.0, 10.0));
        let pt = to_screen(b.canvas, v.scroll, (120.0, 64.0));
        assert_eq!(to_pos(b.canvas, v.scroll, pt), (120.0, 64.0));
        let (x, y) = free_pos(&d.doc, grid);
        let low = d.doc.modules_on(grid).map(|m| m.pos.1 + sat_ui::patch::card_h(&d.doc, m) as f32).fold(0.0, f32::max);
        assert!(x == 0.0 && y > low, "below the lowest card");
        // an unknown grid has no grid view
        assert!(layout(&d.doc, sat_doc::ZoneId::new(), area(), &PatchView::default()).is_none());
    }

    #[test]
    fn fx_grids_show_the_chain_with_bypass_switches() {
        use sat_modules::fx;
        let mut d = fixture();
        let grid = d.doc.tracks[&d.doc.master].fx_zones[0];
        let l = layout(&d.doc, grid, area(), &PatchView::default()).unwrap();
        assert_eq!(l.kind, sat_doc::ZoneKind::Fx);
        assert_eq!(l.cards.len(), 4, "in, comp, limiter, out");
        assert_eq!(l.wires.len(), 3);
        let card = |k: &str| l.cards.iter().find(|c| d.doc.modules[&c.module].kind == k).unwrap().clone();
        assert!(card(fx::FX_IN).power.is_none() && card(fx::FX_OUT).power.is_none());
        let comp = card(fx::COMP);
        let power = comp.power.unwrap();
        assert!(comp.header.contains(power.center()));
        assert_eq!(l.hit(power.center()), PatchHit::Bypass(comp.module));
        assert_eq!(l.hit(comp.header.center()), PatchHit::Header(comp.module));
        assert_eq!(comp.ins.iter().map(|(k, _)| *k).collect::<Vec<_>>(), vec!["in", "side"]);
        // a bypassed module reads as bypassed
        let target = sat_doc::ParamTarget::Module { module: comp.module, param: fx::BYPASS.into() };
        sat_doc::apply(&mut d.doc, sat_doc::Op::SetValue { target, value: 1.0 }).unwrap();
        assert!(fx::bypassed(&d.doc.modules[&comp.module]));
    }

    #[test]
    fn instrument_grids_wire_ports_to_ports() {
        use sat_modules::instrument as ins;
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].instrument_zone.unwrap();
        // the view jumps to the instrument
        let view = PatchView { scroll: sat_ui::patch::jump(&d.doc, grid), ..Default::default() };
        let l = layout(&d.doc, grid, area(), &view).unwrap();
        assert_eq!(l.kind, sat_doc::ZoneKind::Instrument);
        assert_eq!(l.canvas.x1, area().x1, "the canvas takes the full width");
        let all = l.cards.clone();
        let mut l = l;
        l.cards.retain(|c| c.kind == sat_doc::ZoneKind::Instrument);
        assert_eq!(l.cards.len(), 5, "the default voice patch");
        let wires: Vec<_> = l.wires.iter().filter(|w| d.doc.cables[&w.cable].zone == grid).collect();
        assert_eq!(wires.len(), 8, "the voice patch's 5 and the piano roll's pitch and gate");
        // every cable ends on an input dot and starts on an output dot
        for w in &l.wires {
            assert!(all.iter().any(|c| c.outs.iter().any(|(_, p)| *p == w.from)));
            assert!(all.iter().any(|c| c.ins.iter().any(|(_, p)| *p == w.to)));
        }
        let kind = |k: &str| l.cards.iter().find(|c| d.doc.modules[&c.module].kind == k).unwrap();
        let filter = kind(ins::FILTER);
        assert!(filter.preview.is_none());
        // a face: type toggles, the response, then knobs
        assert!(filter.params.is_empty());
        assert_eq!(filter.face.len(), 6);
        use sat_ui::face::Ctl;
        let ctl = |k: &str| *filter.face.iter().find(|c| c.key == k).unwrap();
        assert_eq!(ctl("mode").ctl, Ctl::Seg(sat_ui::face::Glyphs::Filter));
        assert!(filter.face.iter().any(|c| matches!(c.ctl, Ctl::Graph(_))));
        let (key, at) = filter.ins[1];
        assert_eq!(key, "cutoff");
        assert_eq!(at.x, filter.rect.x0, "inputs on the left");
        assert_eq!(l.hit(at), PatchHit::In(filter.module, "cutoff"));
        assert_eq!(l.input_near(Point::new(at.x - 10.0, at.y + 4.0)), Some((filter.module, "cutoff")));
        assert_eq!(l.input_near(l.canvas.center() + Vec2::new(0.0, 200.0)), None);
        assert_eq!(l.hit(ctl("cutoff").center()), PatchHit::Param(filter.module, "cutoff"));
        assert_eq!(l.hit(ctl("mode").rect.center()), PatchHit::Choice(filter.module, "mode"));
        let graph = filter.face.iter().find(|c| matches!(c.ctl, Ctl::Graph(_))).unwrap();
        assert_eq!(l.hit(graph.rect.center()), PatchHit::Graph(filter.module));
        assert_eq!(l.hit(filter.outs[0].1), PatchHit::Out(filter.module, "out"));
        // a new module goes under the others
        let at = to_screen(l.canvas, view.scroll, free_pos(&d.doc, grid));
        assert!(l.cards.iter().all(|c| at.y > c.rect.y1) && l.cards.iter().any(|c| at.x == c.rect.x0));
        // cards in the default patch do not overlap
        for (i, a) in l.cards.iter().enumerate() {
            for b in &l.cards[i + 1..] {
                assert!(a.rect.intersect(b.rect).is_zero_area(), "{:?} {:?}", a.rect, b.rect);
            }
        }
    }

    #[test]
    fn a_closed_group_is_one_card_with_its_outside_ports() {
        use sat_modules::instrument as ins;
        let mut d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].instrument_zone.unwrap();
        let of = |doc: &sat_doc::Document, k: &str| doc.modules_on(grid).find(|m| m.kind == k).unwrap().id;
        let (filter, vca) = (of(&d.doc, ins::FILTER), of(&d.doc, ins::VCA));
        let view = PatchView { scroll: sat_ui::patch::jump(&d.doc, grid), ..Default::default() };
        let before = layout(&d.doc, grid, area(), &view).unwrap();
        let id = sat_doc::GroupId::new();
        let group = sat_doc::Group::new(id, "tone", [filter, vca]);
        let mut h = sat_doc::History::new(d.doc.clone(), 4);
        h.apply("group", [sat_doc::Op::SetGroup { id, group: Some(group.clone()) }]).unwrap();
        d.doc = h.doc().clone();
        let l = layout(&d.doc, grid, area(), &view).unwrap();
        assert_eq!(l.cards.len(), before.cards.len() - 1, "two cards became one");
        let card = l.cards.iter().find(|c| c.group == Some(id)).expect("the group's card");
        assert!(l.card(vca).is_none_or(|c| c.group == Some(id)));
        // the cable into the filter and the one out of the vca end on it; the one between is hidden
        let ins: Vec<_> = card.gports.iter().filter(|g| g.input).map(|g| (g.module, g.key)).collect();
        let outs: Vec<_> = card.gports.iter().filter(|g| !g.input).map(|g| (g.module, g.key)).collect();
        assert!(ins.contains(&(filter, "in")) && outs.contains(&(vca, "out")), "{ins:?} {outs:?}");
        assert!(!ins.contains(&(vca, "in")));
        assert_eq!(l.wires.len(), before.wires.len() - 1);
        for g in &card.gports {
            assert!(l.wires.iter().any(|w| if g.input { w.to == g.at } else { w.from == g.at }));
            let hit = l.hit(l.to_view(g.at));
            assert_eq!(hit, if g.input { PatchHit::In(g.module, g.key) } else { PatchHit::Out(g.module, g.key) });
        }
        assert_eq!(l.hit(l.to_view(card.header.center())), PatchHit::Group(id));
        // a subpatch: the filter's cutoff knob and its free cutoff input on the card
        let mut sub = group.clone();
        sub.knobs.push_back((filter, "cutoff".into()));
        sub.knobs.push_back((vca, "level".into()));
        sub.ports.push_back((filter, "cutoff".into()));
        let mut h2 = h.clone();
        h2.apply("sub", [sat_doc::Op::SetGroup { id, group: Some(sub) }]).unwrap();
        let l2 = layout(h2.doc(), grid, area(), &view).unwrap();
        let c2 = l2.cards.iter().find(|c| c.group == Some(id)).unwrap();
        assert_eq!(c2.gknobs.len(), 2);
        assert!(c2.rect.height() > card.rect.height(), "room for the knobs");
        let (m, k) = &c2.gknobs[0];
        assert_eq!(l2.hit(l2.to_view(k.center())), PatchHit::Param(*m, "cutoff"));
        assert!(l2.is_knob(filter, "cutoff") && l2.is_knob(vca, "level"));
        let port = c2.gports.iter().find(|g| g.module == filter && g.key == "cutoff").expect("the shown port");
        assert!(port.input);
        assert_eq!(l2.input_near(l2.to_view(port.at)), Some((filter, "cutoff")));
        // opened: every module again, with a name tab that closes it
        h.apply("open", [sat_doc::Op::SetGroup { id, group: Some(sat_doc::Group { open: true, ..group }) }]).unwrap();
        let l = layout(h.doc(), grid, area(), &view).unwrap();
        assert_eq!(l.cards.len(), before.cards.len());
        assert_eq!(l.wires.len(), before.wires.len());
        let f = &l.frames[0];
        assert_eq!(f.cards.len(), 2);
        assert_eq!(l.hit(l.to_view(f.close.center())), PatchHit::GroupClose(id));
        assert_eq!(l.hit(l.to_view(Point::new(f.label.x0 + 10.0, f.label.center().y))), PatchHit::Group(id));
    }
}

mod quick {
    use sat_doc::*;
    use sat_modules::fx;
    use sat_ui::fixture::fixture;
    use sat_ui::quick::{QuickHit, QuickLayout, QuickView, macros, order};
    use vello::kurbo::{Point, Rect};

    const PANEL: Rect = Rect::new(265.0, 560.0, 1440.0, 866.0);

    #[test]
    fn the_macros_of_every_zone_share_a_card() {
        let d = fixture();
        let t = d.doc.clips[&d.selected].track;
        let l = QuickLayout::new(&d.doc, Some(t), &QuickView::default(), PANEL);
        let card = &l.cards[0];
        assert_eq!((l.cards.len(), card.id), (1, None));
        let mapped = macros(&d.doc, t);
        let slots = |z: Option<ZoneId>| z.map_or(0, |z| d.doc.zones[&z].slots.len());
        let tr = &d.doc.tracks[&t];
        let zones = [tr.source_zone, tr.instrument_zone, tr.fx_zones.front().copied()];
        assert_eq!(mapped.len(), zones.into_iter().map(slots).sum::<usize>());
        assert!(!mapped.is_empty());
        for (m, cell) in &card.knobs {
            assert_eq!(l.hit(cell.center()), QuickHit::Knob(*m));
            assert!(card.body.contains(cell.origin()) && cell.y1 <= card.body.y1 + 1e-9);
        }
        assert_eq!(l.hit(card.learn.unwrap().center()), QuickHit::Learn);
        assert_eq!(l.hit(card.title.center()), QuickHit::Title(None));
        assert_eq!(l.hit(l.add.center()), QuickHit::Add);
        // shown large, each says what it moves
        let view = QuickView { large: Some((t, None)), ..Default::default() };
        let wide = QuickLayout::new(&d.doc, Some(t), &view, PANEL);
        assert_eq!(wide.cards[0].rect, PANEL);
        let b = wide.cards[0].ranges[0];
        assert_eq!(wide.hit(Point::new(b.bar.x1, b.bar.y0)), QuickHit::Range(b.mac, b.bind, true));
        // no track, no cards
        assert!(QuickLayout::new(&d.doc, None, &QuickView::default(), PANEL).cards.is_empty());
    }

    #[test]
    fn cards_stand_edge_to_edge_and_move() {
        let d = fixture();
        let t = d.doc.clips[&d.selected].track;
        let zone = d.doc.tracks[&t].fx_zones[0];
        let mut h = History::new(d.doc.clone(), 20);
        let mut ids = vec![None];
        for kind in [fx::SCOPE, fx::SPECTRUM, fx::HISTORY, fx::NOTES] {
            let (id, ops) = fx::insert(h.doc(), zone, kind);
            h.apply(kind, ops).unwrap();
            ids.push(Some(id));
        }
        assert_eq!(order(h.doc(), t), ids);
        let mut view = QuickView::default();
        let l = QuickLayout::new(h.doc(), Some(t), &view, PANEL);
        assert!(l.cards.windows(2).all(|w| w[0].rect.x1 == w[1].rect.x0));
        assert!(l.cards.iter().all(|c| c.rect.height() == PANEL.height()));
        assert!(l.max_scroll > 0.0, "four more cards don't fit");
        assert_eq!(l.hit(l.cards[1].power.unwrap().center()), QuickHit::Power(ids[1].unwrap()));
        // the scope let go right of the spectrum goes there
        let to = l.moved(ids[1], l.cards[2].rect.center().x + 1.0).unwrap();
        assert_eq!(to, [None, ids[2], ids[1], ids[3], ids[4]]);
        assert_eq!(l.moved(ids[1], l.cards[1].rect.center().x + 9.0), None, "it stays");
        h.apply("move", [Op::SetPanel { track: t, order: to.iter().copied().collect() }]).unwrap();
        assert_eq!(order(h.doc(), t), to);
        // a card taken out leaves the others and the chain whole
        let cables = h.doc().cables_on(zone).count();
        h.apply("out", fx::take_out(h.doc(), ids[2].unwrap())).unwrap();
        assert_eq!(order(h.doc(), t), [None, ids[1], ids[3], ids[4]]);
        assert_eq!(h.doc().cables_on(zone).count(), cables - 1);
        // folded, they all fit and the pictures share the room left
        let fold = CardSize { folded: true, ..Default::default() };
        let size = |sizes: &[(Option<ModuleId>, CardSize)]| Op::SetPanelSizes {
            track: t,
            sizes: sizes.iter().copied().collect(),
        };
        assert!(l.bar.is_some_and(|b| l.hit(b.center()) == QuickHit::Bar));
        assert_eq!(l.add.x1, PANEL.x1, "the + stays in sight");
        h.apply("fold", [size(&[(ids[4], fold)])]).unwrap();
        view.scroll = 1e9;
        let l = QuickLayout::new(h.doc(), Some(t), &view, PANEL);
        assert_eq!(l.cards[3].rect.width(), sat_ui::quick::FOLDED_W);
        assert_eq!((l.max_scroll, l.cards[0].rect.x0), (0.0, PANEL.x0));
        assert_eq!(l.cards[1].rect.width(), l.cards[2].rect.width());
        assert_eq!(l.hit(l.cards[3].body.center()), QuickHit::Nothing);
        assert_eq!(l.hit(l.cards[3].rect.center()), QuickHit::Title(ids[4]));
        // a card sized by hand keeps that; its edge is there to drag
        let wide = |w| CardSize { width: Some(w), folded: false };
        h.apply("size", [size(&[(ids[1], wide(500.0)), (None, wide(20.0)), (ids[4], fold)])]).unwrap();
        let l = QuickLayout::new(h.doc(), Some(t), &view, PANEL);
        assert_eq!(l.cards[1].rect.width(), 500.0);
        let c = &l.cards[0];
        assert!(c.rect.width() >= sat_ui::quick::MIN_W);
        assert!(c.knobs.iter().all(|(_, r)| r.x1 <= c.rect.x1 && r.y1 <= c.rect.y1 + 1e-9), "every macro is in sight");
        assert_eq!(l.hit(Point::new(c.rect.x1 - 2.0, c.rect.center().y)), QuickHit::Edge(None));
        assert_eq!(l.hit(c.fold.unwrap().center()), QuickHit::Fold(None));
        assert!(c.title.contains(c.learn.unwrap().center()), "the + takes no room from the macros");
        // a copy of the track keeps its cards as they stand
        let (copy, ops) = sat_ui::tracks::duplicate_track(h.doc(), t).unwrap();
        h.apply("copy", ops).unwrap();
        let kinds = |t| -> Vec<Option<String>> {
            order(h.doc(), t).iter().map(|c| c.map(|m| h.doc().modules[&m].kind.clone())).collect()
        };
        assert_eq!(kinds(copy), kinds(t));
        assert_eq!(h.doc().tracks[&copy].panel_sizes.len(), 3);
    }

    #[test]
    fn notes_wrap_and_the_caret_goes_where_it_is_put() {
        use sat_ui::quick::{Typing, caret_at, caret_line};
        let th = sat_theme::Theme::dark();
        let mut fonts = sat_ui::paint::Fonts::new();
        let text = "one two three four five six seven\neight";
        let body = Rect::new(0.0, 0.0, 140.0, 300.0);
        assert_eq!(caret_at(&mut fonts, &th, text, None, body, Point::new(0.0, 0.0)), 0);
        assert_eq!(caret_at(&mut fonts, &th, text, None, body, Point::new(900.0, 900.0)), text.len());
        // down from the start: the start of the next line, a word's
        let next = caret_line(&mut fonts, &th, text, 0, body, true);
        assert!(next > 4 && text[..next].ends_with(' '), "{next}");
        assert_eq!(caret_line(&mut fonts, &th, text, next, body, false), 0);
        // typing in the middle, letters of more than one byte too
        let mut t = Typing { module: ModuleId::new(), text: "ab".into(), at: 1 };
        t.insert("é");
        assert_eq!((t.text.as_str(), t.at), ("aéb", 3));
        t.delete(true);
        assert_eq!((t.text.as_str(), t.at), ("ab", 1));
        t.delete(false);
        t.step(true);
        t.step(false);
        t.delete(true);
        assert_eq!((t.text.as_str(), t.at), ("a", 0));
    }
}

#[test]
fn chords_sit_on_the_wheel_the_pads_and_their_own_time() {
    use sat_modules::chords::{self, Step};
    use sat_ui::chords::{ChordHit, ChordView, geometry};
    let d = sat_ui::demo::demo();
    let clip = d.doc.clips.values().find(|c| c.name == "chords").unwrap().id;
    let r = Rect::new(0.0, 0.0, 1200.0, 300.0);
    let view = ChordView { selected: Some(0), ..Default::default() };
    let g = geometry(&d.doc, Some(clip), None, r, &view).unwrap();
    // every chord of the key is on the wheel as its degree
    let w = g.wheel.unwrap();
    let mut degrees: Vec<u8> = (0..12)
        .flat_map(|f| [w.spot(f, false), w.spot(f, true)])
        .filter_map(|p| match g.hit(p) {
            ChordHit::Pad(Step::Degree(n, 3)) => Some(n),
            _ => None,
        })
        .collect();
    degrees.sort();
    assert_eq!(degrees.len(), 6, "all but the diminished one");
    assert_eq!(g.hit(w.center), ChordHit::Nothing);
    // what is drawn is what is hit, and nothing lies on another
    for p in &g.pads {
        assert_eq!(g.hit(p.rect.center()), ChordHit::Pad(p.step));
    }
    for (k, r) in &g.knobs {
        assert_eq!(g.hit(r.center()), ChordHit::Knob(k));
    }
    for (k, r) in &g.drops {
        assert_eq!(g.hit(r.center()), ChordHit::Drop(k));
    }
    for (h, r) in &g.buttons {
        assert_eq!(g.hit(r.center()), *h);
    }
    for (i, r) in g.slots.iter().enumerate() {
        assert_eq!(g.hit(r.center()), ChordHit::Slot(i));
    }
    assert_eq!(g.pad_for_key(1, 5), Some(Step::Degree(4, 4)));
    assert_eq!(g.slots.len(), chords::progression(&d.doc, g.module, clip).len());
    // a narrow editor gives up the wheel, not the chords
    let g = geometry(&d.doc, Some(clip), None, Rect::new(0.0, 0.0, 700.0, 300.0), &view).unwrap();
    assert!(g.wheel.is_none() && g.lane.width() > 200.0);
    assert!(g.drops.iter().all(|(_, r)| r.x1 <= g.lane.x1));
}

#[test]
fn a_patch_is_one_row_of_modules_in_the_order_they_are_cabled() {
    use sat_ui::patch;
    let mut d = sat_ui::demo::demo();
    for t in d.doc.tracks.keys() {
        assert!(!patch::overlap(&d.doc, *t) && patch::tidy(&d.doc, *t).is_empty(), "the demo's patches are tidy");
    }
    // the effects come right after what feeds them
    let right = |m: &sat_doc::Module| m.pos.0 as f64 + patch::card_w(m);
    let track = d.doc.clips[&d.selected].track;
    let t = d.doc.tracks[&track].clone();
    let (ins, fx) = (t.instrument_zone.unwrap(), t.fx_zones[0]);
    let entry = d.doc.modules_on(fx).find(|m| m.kind == sat_modules::fx::FX_IN).unwrap();
    assert!(d.doc.modules_on(ins).all(|m| right(m) < entry.pos.0 as f64));
    // a module that comes in takes its place in the row, and the row stays tidy
    let (id, mut ops) = sat_modules::fx::insert(&d.doc, fx, sat_modules::fx::CRUSH);
    patch::keep_tidy(&d.doc, track, &mut ops);
    for op in ops {
        sat_doc::apply(&mut d.doc, op).unwrap();
    }
    assert!(!patch::overlap(&d.doc, track) && patch::tidy(&d.doc, track).is_empty());
    let out = d.doc.modules_on(fx).find(|m| m.kind == sat_modules::fx::FX_OUT).unwrap();
    assert!(right(&d.doc.modules[&id]) < out.pos.0 as f64);
    // in one set out by hand, nothing moves
    sat_doc::apply(&mut d.doc, sat_doc::Op::MoveModule { id, pos: (900.0, 900.0) }).unwrap();
    let before = d.doc.modules.clone();
    let (_, op) = sat_modules::add_module(&d.doc, ins, sat_modules::instrument::LFO, patch::free_pos(&d.doc, ins));
    let mut ops = vec![op];
    patch::keep_tidy(&d.doc, track, &mut ops);
    for op in ops {
        sat_doc::apply(&mut d.doc, op).unwrap();
    }
    assert!(before.iter().all(|(id, m)| d.doc.modules[id].pos == m.pos));
}

#[test]
fn a_card_goes_anywhere_and_no_other_card_moves() {
    use sat_ui::patch::{self, PatchView, layout};
    use vello::kurbo::Vec2;
    let mut d = sat_ui::demo::demo();
    let track = d.doc.clips[&d.selected].track;
    let t = &d.doc.tracks[&track];
    let (source, ins, fx) = (t.source_zone.unwrap(), t.instrument_zone.unwrap(), t.fx_zones[0]);
    let view = PatchView::default();
    let area = Rect::new(0.0, 0.0, 1200.0, 700.0);
    let at = |doc: &sat_doc::Document| -> std::collections::HashMap<_, _> {
        layout(doc, ins, area, &view, None).unwrap().cards.iter().map(|c| (c.module, c.rect.origin())).collect()
    };
    let held = d.doc.modules_on(ins).next().unwrap().clone();
    let start = [(held.id, held.pos)];
    let before = at(&d.doc);
    let onto = before[&d.doc.modules_on(fx).next().unwrap().id];
    let left = before[&d.doc.modules_on(source).next().unwrap().id];
    // into the effects, then back up over the sources, in one drag
    for to in [onto, left] {
        for op in patch::drag_ops(&d.doc, &start, to - before[&held.id]) {
            sat_doc::apply(&mut d.doc, op).unwrap();
        }
        let now = at(&d.doc);
        assert!((now[&held.id] - to).hypot() < 0.01, "it is where it was dropped");
        for (m, p) in &before {
            assert!(*m == held.id || (now[m] - *p).hypot() < 0.01, "{} stays", d.doc.modules[m].name);
        }
    }
    // it stops at the canvas's corner
    for op in patch::drag_ops(&d.doc, &start, Vec2::new(-1e5, -1e5)) {
        sat_doc::apply(&mut d.doc, op).unwrap();
    }
    assert_eq!(at(&d.doc)[&held.id], area.origin() + Vec2::new(patch::MARGIN, patch::MARGIN));
    // saved as it lies
    let bytes = sat_doc::file::to_bytes(&d.doc).unwrap();
    assert_eq!(at(&sat_doc::file::from_bytes(&bytes).unwrap()), at(&d.doc));
    // a new module lands clear of every card, and moves none
    let pos = d.doc.modules[&held.id].pos;
    let (new, op) = sat_modules::add_module(&d.doc, ins, sat_modules::instrument::LFO, pos);
    let still = at(&d.doc);
    let mut ops = vec![op];
    ops.extend(patch::part_new(&d.doc, &ops));
    for op in ops {
        sat_doc::apply(&mut d.doc, op).unwrap();
    }
    let l = layout(&d.doc, ins, area, &view, None).unwrap();
    let card = l.card(new).unwrap().rect;
    for c in l.cards.iter().filter(|c| c.module != new) {
        assert_eq!(c.rect.origin(), still[&c.module]);
        let o = c.rect.intersect(card);
        assert!(o.width() <= 0.0 || o.height() <= 0.0);
    }
}

#[test]
fn what_splits_notes_has_the_colour_of_the_note_modules() {
    use sat_doc::ZoneKind;
    use sat_modules::instrument as ins;
    use sat_ui::patch::{PatchView, layout};
    let mut d = sat_ui::demo::demo();
    let track = d.doc.clips[&d.selected].track;
    let zone = d.doc.tracks[&track].instrument_zone.unwrap();
    let kinds =
        [(ins::NOTE_SPLIT, ZoneKind::Source), (ins::SAMPLER, ZoneKind::Instrument), (ins::LFO, ZoneKind::Instrument)];
    let ids = kinds.map(|(kind, _)| {
        let (id, op) = sat_modules::add_module(&d.doc, zone, kind, (0.0, 0.0));
        sat_doc::apply(&mut d.doc, op).unwrap();
        id
    });
    let l = layout(&d.doc, zone, Rect::new(0.0, 0.0, 9000.0, 3000.0), &PatchView::default(), None).unwrap();
    for (id, (kind, color)) in ids.iter().zip(kinds) {
        let card = l.card(*id).unwrap();
        assert_eq!((card.kind, card.color), (ZoneKind::Instrument, color), "{kind}");
    }
}

#[test]
fn zoomed_out_every_port_can_still_be_picked() {
    use sat_ui::patch::{self, PatchHit, PatchView, layout};
    let mut d = sat_ui::demo::demo();
    let track = d.doc.clips[&d.selected].track;
    let ins = d.doc.tracks[&track].instrument_zone.unwrap();
    let pos = patch::free_pos(&d.doc, ins);
    let (split, op) = sat_modules::add_module(&d.doc, ins, sat_modules::instrument::NOTE_SPLIT, pos);
    sat_doc::apply(&mut d.doc, op).unwrap();
    let area = Rect::new(0.0, 0.0, 9000.0, 3000.0);
    for zoom in [0.3, 0.5, 1.0] {
        let l = layout(&d.doc, ins, area, &PatchView { zoom, ..Default::default() }, None).unwrap();
        for (k, at) in &l.card(split).unwrap().outs {
            assert_eq!(l.hit(l.to_view(*at)), PatchHit::Out(split, k), "output {k} at {zoom}");
        }
    }
}

#[test]
fn the_clicked_module_shows_its_signals_and_a_cable_shows_its_own() {
    // taking a module away needs more stack in a debug build than a test's thread has
    let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(look_at_a_patch).unwrap();
    thread.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn look_at_a_patch() {
    use sat_modules::{instrument as ins, signals};
    use sat_ui::patch::{self, PatchHit, PatchView};
    let demo = sat_ui::demo::demo();
    let mut h = History::new(demo.doc, 8);
    let track = h.doc().clips[&demo.selected].track;
    let zone = h.doc().tracks[&track].instrument_zone.unwrap();
    let filter = h.doc().modules_on(zone).find(|m| m.kind == ins::FILTER).unwrap().id;
    let room = Rect::new(0.0, 0.0, 1200.0, 600.0);
    let (zoom, scroll) = patch::fit(h.doc(), track, room.size());
    let mut view = PatchView { zoom, scroll, ..Default::default() };
    let lay = |doc: &Document, view: &PatchView| patch::layout(doc, zone, room, view, None).unwrap();
    // nothing is looked at until something is clicked
    let l = lay(h.doc(), &view);
    assert!(l.tiles.is_empty());
    assert!(sat_ui::signals::looked_at(h.doc(), Some(&l), None).is_empty());
    // a cable under the pointer hands over the output it comes from
    let grid = (0..300).step_by(7).flat_map(|y| (0..1200).step_by(11).map(move |x| Point::new(x as f64, y as f64)));
    let on: Vec<_> = grid.filter_map(|p| l.cable_at(h.doc(), p)).collect();
    assert!(!on.is_empty());
    for (port, cable) in on {
        assert!(cable.is_none_or(|k| h.doc().cables[&k].from == port));
    }
    view.selected = Some(filter);
    let l = lay(h.doc(), &view);
    let keys: Vec<_> = l.tiles.iter().map(|t| (t.key, t.input)).collect();
    assert_eq!(keys, [("in", true), ("cutoff", true), ("pitch", true), ("out", false)]);
    assert_eq!(sat_ui::signals::looked_at(h.doc(), Some(&l), None).len(), 3);
    for (i, t) in l.tiles.iter().enumerate() {
        assert!(room.contains_rect(t.rect));
        assert_eq!(l.hit(t.pin.center()), PatchHit::Pin(i));
        assert_eq!(l.hit(t.rect.center()), PatchHit::Scope(i));
    }
    // their settings stand under them
    use sat_ui::signals::Part;
    let bar = l.look.clone().unwrap();
    assert!(room.contains_rect(bar.rect) && l.tiles.iter().all(|t| t.rect.intersect(bar.rect).height() <= 0.0));
    for (part, r) in &bar.parts {
        assert_eq!(l.hit(r.center()), PatchHit::Look(Some(*part)));
    }
    let look = Part::Start.set(Part::Span.set(view.look, 2), 0);
    // pinned, it is a card of the panel and no module of the patch
    let port = l.tiles[3].port.clone();
    let ops = signals::toggle_pin(h.doc(), &port, look);
    h.apply("pin", ops).unwrap();
    let pin = signals::pinned(h.doc(), &port).unwrap();
    assert!(sat_ui::quick::order(h.doc(), track).contains(&Some(pin)));
    assert_eq!(signals::Look::of(&h.doc().modules[&pin]), look, "it keeps the look it had");
    assert!(lay(h.doc(), &view).card(pin).is_none());
    assert_eq!(patch::fit(h.doc(), track, room.size()), (zoom, scroll));
    // a copy of the track watches its own filter
    let (copy, ops) = sat_ui::tracks::duplicate_track(h.doc(), track).unwrap();
    h.apply("copy", ops).unwrap();
    let doc = h.doc();
    let watch = doc.modules_on(doc.tracks[&copy].fx_zones[0]).find_map(|m| m.watch.clone()).unwrap();
    assert_eq!(doc.zones[&doc.modules[&watch.module].zone].track, copy);
    let ops = signals::toggle_pin(h.doc(), &port, look);
    h.apply("unpin", ops).unwrap();
    assert!(signals::pinned(h.doc(), &port).is_none());
    // cables pulled since it was laid out are gone, and it doesn't mind
    let mut after = h.doc().clone();
    after.cables.clear();
    let any = l.wires.iter().map(|w| l.to_view(w.from.midpoint(w.to))).filter_map(|p| l.cable_at(&after, p));
    assert!(any.into_iter().all(|(_, cable)| cable.is_none()));
}

mod topbar {
    use sat_ui::fixture::fixture;
    use sat_ui::shell::{TopButton, song_settings, top_buttons, transport};
    use vello::kurbo::Rect;

    #[test]
    fn the_songs_scale_and_groove_are_as_wide_as_their_names_and_overlap_nothing() {
        let mut doc = fixture().doc;
        let bar = |w: f64| Rect::new(0.0, 0.0, w, 30.0);
        doc.key = sat_doc::Key { root: 9, scale: 2 };
        let short = song_settings(bar(1440.0), &doc);
        doc.key = sat_doc::Key { root: 1, scale: 6 };
        let long = song_settings(bar(1440.0), &doc);
        assert_eq!((short.len(), long.len()), (2, 2));
        assert!(long[0].1.width() > short[0].1.width());
        let find = |b: Rect| top_buttons(b).into_iter().find(|(t, _)| *t == TopButton::Find).unwrap().1;
        for w in (600..1600).step_by(20) {
            let b = bar(w as f64);
            let mut x = transport(b).buttons[4].1.x1;
            for (_, r) in song_settings(b, &doc) {
                assert!(r.x0 >= x && r.x1 <= find(b).x0, "{w}");
                x = r.x1;
            }
        }
    }
}
