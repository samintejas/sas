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
    assert_eq!(l.hit_with(Some(&d.doc), head.center()), Hit::Session(SessionHit::Scene(s1)));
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
        let l = MixerLayout::new(&d.doc, body(), 0.0);
        let kinds: Vec<StripKind> = l.strips.iter().map(|s| s.kind).collect();
        use StripKind::*;
        assert_eq!(kinds, vec![Group, Child, Child, Child, Group, Child, Child, Group, Child, Return, Return, Master]);
        let master = l.strips.last().unwrap();
        assert_eq!(master.track, d.doc.master);
        assert!((master.rect.x1 - (body().x1 - 12.0)).abs() < 1e-9, "master is pinned right");
        // returns sit after a separator
        let sep = l.separators[0];
        assert_eq!(l.separators.len(), 1);
        let first_ret = l.strips.iter().find(|s| s.kind == Return).unwrap();
        assert!(sep < first_ret.rect.x0);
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
        let l = MixerLayout::new(&d.doc, body(), 0.0);
        let vox = d.doc.tracks.values().find(|t| t.name == "vox").unwrap().id;
        let s = l.strip(vox).unwrap();
        assert_eq!(l.hit(s.arm.unwrap().center()), MixHit::Arm(vox));
        assert_eq!(l.hit(s.monitor.unwrap().center()), MixHit::Monitor(vox));
        assert!(s.readout.y1 <= s.arm.unwrap().y0, "the readout sits above the record row");
        let master = l.strips.last().unwrap();
        assert!(master.arm.is_none() && master.monitor.is_none());
    }

    #[test]
    fn controls_hit_where_drawn() {
        let d = fixture();
        let l = MixerLayout::new(&d.doc, body(), 0.0);
        let s = &l.strips[1];
        let t = s.track;
        assert_eq!(l.hit(s.mute.unwrap().center()), MixHit::Mute(t));
        assert_eq!(l.hit(s.solo.unwrap().center()), MixHit::Solo(t));
        assert_eq!(l.hit(s.knobs[2].0.center()), MixHit::Knob(t, Knob::Pan));
        assert_eq!(l.hit(s.cap(0.5).center()), MixHit::Fader(t));
        assert_eq!(l.hit(s.peak.center()), MixHit::Peak(t));
        assert_eq!(l.hit(s.clip.center()), MixHit::Peak(t));
        assert_eq!(l.hit(l.loudness.unwrap().center()), MixHit::Loudness);
        assert_eq!(l.hit(Point::new(s.rect.x0 + 6.0, s.rect.y0 + 8.0)), MixHit::Strip(t));
        assert_eq!(l.hit(Point::new(s.rect.x1 + 1.5, s.rect.center().y)), MixHit::Nothing);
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
        let l = MixerLayout::new(&d.doc, body(), 0.0);
        let n = l.strips.len();
        assert_eq!((l.strips[n - 2].track, l.strips[n - 2].kind), (v, StripKind::Vca));
        assert_eq!(l.strips[n - 3].kind, StripKind::Return);
        assert_eq!(l.separators.len(), 2);
        let s = &l.strips[n - 2];
        assert!(s.knobs.is_empty() && s.grids.is_empty() && s.arm.is_none());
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
        let l0 = MixerLayout::new(&d.doc, body(), 0.0);
        assert!(l0.max_scroll > 0.0);
        let l1 = MixerLayout::new(&d.doc, body(), 1e9);
        let (a, b) = (&l0.strips[0], &l1.strips[0]);
        assert!((a.rect.x0 - b.rect.x0 - l0.max_scroll).abs() < 1e-9, "scroll clamps to the max");
        assert_eq!(l0.strips.last().unwrap().rect, l1.strips.last().unwrap().rect);
        // the strip scrolled under master's left edge is not hit there; master is
        let m = l1.strips.last().unwrap();
        let name_row = Point::new(m.rect.x0 + 20.0, m.rect.y0 + 8.0);
        assert_eq!(l1.hit(name_row), MixHit::Strip(m.track));
        let under = Point::new(m.rect.x0 - 2.0, m.rect.y0 + 8.0);
        assert_eq!(l1.hit(under), MixHit::Nothing);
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
        assert_eq!(g.hit(&notes, g.quantise.center()), RollHit::Quantise);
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
    fn the_key_chooser_hits_roots_and_scales() {
        let d = fixture();
        let open = RollView { key_menu: true, ..Default::default() };
        let g = geometry(&d.doc, Some(d.selected), None, panel(), &open).unwrap();
        let (_, notes) = clip_notes(&d.doc, d.selected, None);
        assert_eq!(g.hit(&notes, g.key.center()), RollHit::KeyButton);
        let m = g.key_menu.as_ref().unwrap();
        assert_eq!(g.hit(&notes, m.roots[9].center()), RollHit::Root(9));
        assert_eq!(g.hit(&notes, m.scales[2].center()), RollHit::Scale(2));
        assert_eq!(g.hit(&notes, g.fold.center()), RollHit::Fold);
        assert_eq!(g.hit(&notes, g.in_key.center()), RollHit::InKey);
        assert_eq!(g.hit(&notes, g.zoom[1].center()), RollHit::Zoom(true));
        assert_eq!(g.hit(&notes, g.zoom[2].center()), RollHit::ZoomFit);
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
    fn every_source_on_the_clips_grid_gets_a_tab() {
        use sat_ui::dock::PanelKind;
        use sat_ui::panel::PanelView;
        use sat_ui::piano_roll::{open_grid_button, source_tabs};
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
        let tabs = source_tabs(&d.doc, Some(clip), None, panel());
        assert_eq!(tabs[0].module, roll, "the wired source comes first and shows");
        assert!(tabs[0].on && tabs[0].wired);
        let t = tabs.iter().find(|t| t.module == eu).expect("the euclid has a tab");
        assert!(!t.on && !t.wired);
        // tabs sit in the header, side by side, clear of the grid button
        for w in tabs.windows(2) {
            assert_eq!(w[0].rect.x1, w[1].rect.x0);
        }
        assert!(tabs.iter().all(|t| t.rect.y1 <= panel().y0 + sat_ui::panel::TABS_H));
        assert!(tabs.last().unwrap().rect.x1 < open_grid_button(panel()).x0);
        // picking it: the panel shows the euclid's step editor, at the shared height
        let pick = Some(eu);
        assert!(source_tabs(&d.doc, Some(clip), pick, panel()).iter().any(|t| t.module == eu && t.on));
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
    fn converted_drum_lanes_hit_where_laid_out() {
        let d = fixture();
        let groove = clip(&d.doc, "groove");
        let g = geometry(&d.doc, Some(groove), None, panel(), &StepView::default()).unwrap();
        // the old drum sequencer is now a euclid: a lane per pad of the rack
        assert_eq!(g.editor, Editor::Euclid);
        assert_eq!(g.pages.len(), 2, "a page per bar");
        let m = &d.doc.modules[&g.module];
        let lanes = euclid::lanes(m);
        assert_eq!(lanes.iter().map(|l| l.note).collect::<Vec<_>>(), [36, 37, 38, 39, 40, 42, 45, 46, 49]);
        assert!(lanes.iter().all(|l| l.hits == 0), "plain step rows");
        let track = d.doc.clips[&groove].track;
        assert_eq!((lane_name(&d.doc, track, 36), lane_name(&d.doc, track, 40)), ("kick".into(), "snare".into()));
        // the panel is short: the lanes scroll
        assert!(g.max_scroll > 0.0);
        let row = g.lane_row(1).unwrap();
        assert_eq!(row.cells.len(), PAGE);
        let (step, r) = row.cells[5];
        assert_eq!(step, 5);
        assert_eq!(g.hit(r.center()), StepHit::LaneCell { lane: 1, step: 5 });
        assert_eq!(g.hit(row.fields[2].1.center()), StepHit::LaneField { lane: 1, key: "hits" });
        assert_eq!(g.hit(row.mute.center()), StepHit::LaneMute(1));
        assert_eq!(g.hit(row.remove.center()), StepHit::LaneRemove(1));
        assert_eq!(g.hit(row.name.center()), StepHit::LaneName(1));
        assert_eq!(g.hit(g.pages[1].center()), StepHit::Page(1));
        assert_eq!(g.hit(g.inspect[2].1.center()), StepHit::Inspect(StepField::Ratchet));
        let (c, rings) = g.dial.clone().unwrap();
        assert_eq!(rings.len(), 9);
        assert_eq!(g.hit(Point::new(c.x, c.y - rings[0])), StepHit::Dial(Some(0)));
        // the second page shows steps 16..32, and an out-of-range page clamps
        let g2 = geometry(&d.doc, Some(groove), None, panel(), &StepView { page: 7, ..Default::default() }).unwrap();
        assert_eq!(g2.page, 1);
        assert_eq!(g2.lane_row(0).unwrap().cells[0].0, 16);
        // cells never overlap and stay inside the panel
        for l in &g.lanes {
            for w in l.cells.windows(2) {
                assert!(w[0].1.x1 < w[1].1.x0);
            }
            assert!(l.cells.iter().all(|(_, c)| c.x1 <= panel().x1));
        }
        // scrolled to the end, the last lane and the add button show
        let end = StepView { scroll: 1e6, ..Default::default() };
        let g3 = geometry(&d.doc, Some(groove), None, panel(), &end).unwrap();
        assert!(g3.lane_row(8).unwrap().row.y1 <= g3.lanes_area.y1 + 0.5);
        assert_eq!(g3.hit(g3.add_lane.unwrap().center()), StepHit::AddLane);
    }

    #[test]
    fn lanes_and_dial_grow_with_the_panel() {
        let d = fixture();
        let groove = clip(&d.doc, "groove");
        let tall = Rect::new(4.0, 300.0, 1436.0, 896.0);
        let short = geometry(&d.doc, Some(groove), None, panel(), &StepView::default()).unwrap();
        let big = geometry(&d.doc, Some(groove), None, tall, &StepView::default()).unwrap();
        let h = |g: &sat_ui::steps::StepGeom| g.lanes[0].row.height();
        assert!(h(&big) > h(&short));
        assert_eq!(big.max_scroll, 0.0, "every lane fits");
        assert_eq!(big.lanes.len(), 9);
        assert!(big.dial.unwrap().1[0] > short.dial.unwrap().1[0]);
    }

    #[test]
    fn euclid_lane_buttons_and_steps_hit_where_laid_out() {
        let d = fixture();
        let eu = clip(&d.doc, "euclid");
        let g = geometry(&d.doc, Some(eu), None, panel(), &StepView::default()).unwrap();
        assert_eq!(g.editor, Editor::Euclid);
        assert_eq!(g.lanes.len(), 1);
        assert!(g.pages.is_empty());
        let row = &g.lanes[0];
        assert_eq!(row.cells.len(), 16);
        let keys: Vec<&str> = row.fields.iter().map(|k| k.0).collect();
        assert_eq!(keys, sat_ui::steps::FIELDS);
        assert_eq!(g.hit(g.bake.unwrap().center()), StepHit::Bake);
        assert_eq!(g.hit(g.clear.unwrap().center()), StepHit::Clear);
        assert_eq!(g.hit(g.mode.unwrap().center()), StepHit::Mode);
        assert_eq!(g.hit(row.cells[9].1.center()), StepHit::LaneCell { lane: 0, step: 9 });
        // the fixture's hand edits (step 3 added, step 9 removed) became step edits
        let on: Vec<i64> = sat_modules::effective_notes(&d.doc, g.module, eu).iter().map(|n| n.start.0 / 240).collect();
        assert_eq!(on, vec![0, 2, 3, 5, 7, 12, 14]);
        let p = d.doc.pattern(g.module, eu).unwrap();
        assert_eq!(p.steps.len(), 2);
        assert!(p.overrides.is_empty());
    }
}

mod patch {
    use sat_ui::fixture::fixture;
    use sat_ui::patch::{PatchHit, PatchView, free_pos, layout, to_pos, to_screen};
    use vello::kurbo::{Point, Rect, Vec2};

    fn area() -> Rect {
        Rect::new(4.0, 44.0, 1436.0, 590.0)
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
            // the strip doesn't zoom: its labels still hit
            for g in l.regions.iter().filter(|g| !g.folded && l.strip.contains(g.fold.center())) {
                assert_eq!(l.hit(g.fold.center()), PatchHit::Fold(g.kind));
            }
        }
    }

    #[test]
    fn the_minimap_shows_the_whole_patch_and_moves_the_view() {
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].instrument_zone.unwrap();
        let l = layout(&d.doc, grid, area(), &PatchView::default()).unwrap();
        let m = l.minimap.clone().expect("three regions don't fit at 100%");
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
        let (zoom, scroll) = sat_ui::patch::fit(&d.doc, track, 0, l.canvas.size());
        let fitted = layout(&d.doc, grid, area(), &PatchView { zoom, scroll, ..PatchView::default() }).unwrap();
        assert!(fitted.minimap.is_none());
    }

    #[test]
    fn fit_shows_every_module() {
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let grid = d.doc.tracks[&track].instrument_zone.unwrap();
        let l = layout(&d.doc, grid, area(), &PatchView::default()).unwrap();
        let (zoom, scroll) = sat_ui::patch::fit(&d.doc, track, 0, l.canvas.size());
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
        assert_eq!(cards.len(), 2, "piano roll and an unwired euclid");
        let pr = cards[0];
        // clips have no cables: the piano roll feeds the instrument's note in,
        // and switches on and off per clip
        let note_in =
            l.cards.iter().find(|c| d.doc.modules[&c.module].kind == sat_modules::instrument::NOTE_IN).unwrap();
        let wires: Vec<_> = l.wires.iter().filter(|w| w.from == pr.outs[0].1).collect();
        assert_eq!(wires.len(), 1);
        assert_eq!(wires[0].to, note_in.ins.iter().find(|(k, _)| *k == "notes").unwrap().1);
        let plays = pr.plays.expect("a feeding source has an on/off switch");
        assert_eq!(l.hit(plays.center()), PatchHit::Plays(pr.module));
        let out = pr.outs[0].1;
        assert_eq!(l.hit(out), PatchHit::Out(pr.module, "notes"));
        assert_eq!(l.hit(Point::new(out.x + 4.0, out.y + 3.0)), PatchHit::Out(pr.module, "notes"));
        assert_eq!(l.hit(pr.header.center()), PatchHit::Header(pr.module));
        let eu = cards[1];
        assert_eq!(l.hit(eu.params[1].1.center()), PatchHit::Param(eu.module, "hits"));
        assert_eq!(l.hit(eu.preview.unwrap().center()), PatchHit::Module(eu.module));
        assert!(cards[1].plays.is_none(), "the unwired euclid feeds nothing");
        assert_eq!(l.hit(l.add_module.center()), PatchHit::AddModule);
        assert_eq!(l.hit(Point::new(l.canvas.x1 - 400.0, l.canvas.y1 - 60.0)), PatchHit::Canvas);
        // one canvas: no tabs, strip, track list or clip list
        assert!(l.kinds.is_empty());
        assert_eq!(l.strip.height(), 0.0);
        assert_eq!(l.canvas.x0, area().x0);
        let ins = l.cards.iter().find(|c| c.kind == sat_doc::ZoneKind::Instrument).unwrap();
        assert_eq!(
            l.zone_at(Point::new(ins.rect.x0, l.canvas.y1 - 4.0)).map(|z| z.0),
            Some(sat_doc::ZoneKind::Instrument)
        );
        // the module button opens the browser, where modules are found
        assert_eq!(l.hit(l.add_module.center()), PatchHit::AddModule);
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
        // the view jumps to the instrument region
        let span = sat_ui::patch::spans(&d.doc, track, 0).into_iter().find(|s| s.zone == grid).unwrap();
        let view = PatchView { scroll: Vec2::new(span.x, 0.0), ..Default::default() };
        let l = layout(&d.doc, grid, area(), &view).unwrap();
        assert_eq!(l.kind, sat_doc::ZoneKind::Instrument);
        assert_eq!(l.canvas.x1, area().x1, "the canvas takes the full width");
        let all = l.cards.clone();
        let mut l = l;
        l.cards.retain(|c| c.kind == sat_doc::ZoneKind::Instrument);
        assert_eq!(l.cards.len(), 6, "the default voice patch");
        let wires: Vec<_> = l.wires.iter().filter(|w| d.doc.cables[&w.cable].zone == grid).collect();
        assert_eq!(wires.len(), 8, "the voice patch's 7 and the piano roll's notes into note in");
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
        // a new module goes right of the patch, along the top
        let (x, y) = free_pos(&d.doc, grid);
        let at = l.canvas.with_origin((l.canvas.x0 + span.x, l.canvas.y0));
        assert!(y == 0.0 && l.cards.iter().all(|c| to_screen(at, view.scroll, (x, y)).x > c.rect.x1));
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
        let span = sat_ui::patch::spans(&d.doc, track, 0).into_iter().find(|s| s.zone == grid).unwrap();
        let view = PatchView { scroll: Vec2::new(span.x, 0.0), ..Default::default() };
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

mod macros {
    use sat_ui::fixture::fixture;
    use sat_ui::macros::{MacroHit, Section, grids_for, layout};
    use vello::kurbo::Rect;

    #[test]
    fn the_page_shows_a_tracks_grids_and_its_fader() {
        let d = fixture();
        let track = d.doc.clips[&d.selected].track;
        let tr = &d.doc.tracks[&track];
        let side = Rect::new(1120.0, 44.0, 1436.0, 896.0);
        let l = layout(&d.doc, Some(track), None, side, 0.0, 0);
        let grids: Vec<_> = l.sections.iter().map(|s| s.grid).collect();
        assert_eq!(grids, vec![tr.source_zone.unwrap(), tr.instrument_zone.unwrap()]);
        let ins = &l.sections[1];
        assert_eq!(ins.knobs.len(), 16);
        let (i, cell) = ins.knobs[2];
        assert_eq!(l.hit(Section::knob_center(cell)), MacroHit::Knob(ins.grid, i));
        assert_eq!(sat_modules::macros::readout(&d.doc, ins.grid, 2).unwrap().0, "pluck");
        assert_eq!(l.hit(l.learn.center()), MacroHit::Learn);
        assert_eq!(l.hit(ins.open.center()), MacroHit::Open(ins.grid));
        assert_eq!(l.hit(l.fader.center()), MacroHit::Fader(track));
        assert!(l.sections.iter().all(|s| s.rect.y0 >= l.track_card.y1), "sections stack under the track card");
        assert!(l.sections.iter().all(|s| s.rect.x1 <= side.x1), "and fit the sidebar");
        // a short sidebar scrolls; scrolled, the knobs move up with it
        assert!(l.max_scroll > 20.0, "{}", l.max_scroll);
        let down = layout(&d.doc, Some(track), None, side, 20.0, 0);
        assert_eq!(down.sections[1].knobs[2].1.y0, ins.knobs[2].1.y0 - 20.0);
        // a wide one lays the macros out eight to a row
        let wide = layout(&d.doc, Some(track), None, Rect::new(0.0, 44.0, 640.0, 896.0), 0.0, 0);
        assert_eq!(wide.sections[0].knobs[7].1.y0, wide.sections[0].knobs[0].1.y0);
        // a folded section keeps only its heading, which unfolds it
        let src = sat_ui::macros::Fold::grid(sat_doc::ZoneKind::Source);
        let folded = layout(&d.doc, Some(track), None, side, 0.0, src);
        assert!(folded.sections[0].knobs.is_empty());
        assert_eq!(folded.sections[0].rect.height(), sat_ui::macros::FOLDED_H);
        assert_eq!(folded.hit(folded.sections[0].rect.center()), MacroHit::Fold(src));
        assert!(folded.sections[1].rect.y0 < l.sections[1].rect.y0, "the next section moves up");
        // with an fx grid on screen, the page shows that grid; a bus shows its fx grid
        let fx = tr.fx_zones[0];
        assert_eq!(grids_for(&d.doc, Some(track), Some(fx)), vec![fx]);
        let master = &d.doc.tracks[&d.doc.master];
        assert_eq!(grids_for(&d.doc, Some(d.doc.master), None), vec![master.fx_zones[0]]);
        assert!(grids_for(&d.doc, None, None).is_empty());
    }
}

#[test]
fn audio_clips_show_take_lanes_and_fade_handles() {
    let (d, l) = layout();
    let vox = d.doc.tracks.values().find(|t| t.name == "vox").unwrap().id;
    assert_eq!(sat_ui::arrange::take_lanes(&d.doc, vox), 3);
    let row = l.rows.iter().find(|r| r.track == vox).unwrap();
    assert_eq!(row.h, sat_ui::arrange::TRACK_H + 3.0 * sat_ui::arrange::TAKE_H + 4.0, "taller, for its take lanes");
    let verse = l.takes.iter().find(|k| k.take == 1 && k.origin == bars(4)).unwrap();
    // a point a bar into the clip on take 2's lane
    let x = l.x_of(bars(5));
    match l.hit(Point::new(x, verse.rect.center().y)) {
        Hit::Take { take, at, .. } => {
            assert_eq!(take, 1);
            assert!((at.0 - bars(1).0).abs() <= 20, "{at:?}");
        }
        h => panic!("{h:?}"),
    }
    let cb = l.clips.iter().find(|c| c.placement == verse.placement).unwrap();
    let (fin, fout) = cb.fades.unwrap();
    assert!(matches!(l.hit(fin), Hit::Fade { out: false, .. }));
    assert!(matches!(l.hit(fout), Hit::Fade { out: true, .. }));
    assert!(cb.rect.y1 <= verse.rect.y0, "lanes sit under the clip");
    // note clips have no fades
    assert!(l.clips.iter().filter(|c| d.doc.clips[&c.clip].audio.is_none()).all(|c| c.fades.is_none()));
}

mod chords {
    use sat_modules::chords::Step;
    use sat_ui::chords::{ChordHit, ChordView, fit_height, geometry};
    use sat_ui::fixture::fixture;
    use vello::kurbo::Rect;

    fn panel() -> Rect {
        Rect::new(4.0, 600.0, 1436.0, 600.0 + fit_height())
    }

    #[test]
    fn pads_lane_and_tools_hit_where_laid_out() {
        let d = fixture();
        let clip = d.doc.clips.values().find(|c| c.name == "chords").unwrap().id;
        let g = geometry(&d.doc, Some(clip), None, panel(), &ChordView::default()).unwrap();
        // seven triads, seven sevenths and seven borrowed chords
        assert_eq!(g.pads.len(), 21);
        assert_eq!(g.pad_for_key(0, 1), Some(Step::Degree(0, 3)));
        assert_eq!(g.pad_for_key(1, 5), Some(Step::Degree(4, 4)));
        assert!(g.pad_for_key(0, 8).is_none() && g.pad_for_key(0, 0).is_none());
        let (s, _, r) = g.pads[9];
        assert_eq!(g.hit(r.center()), ChordHit::Pad(s));
        // the demo's progression: four chords a bar each, across the lane
        assert_eq!(g.slots.len(), 4);
        assert_eq!(g.hit(g.slots[2].center()), ChordHit::Slot(2));
        assert!(g.slots.iter().all(|s| g.lane.contains(s.center())));
        assert!(g.pads.iter().all(|(_, _, r)| r.y1 < g.lane.y0 && panel().contains(r.center())));
        assert!(g.lane.y1 <= panel().y1);
        assert_eq!(g.hit(g.knobs[7].1.center()), ChordHit::Knob("rhythm"));
        // the selected chord's tools show only with a selection
        assert!(!g.buttons.iter().any(|(h, _)| *h == ChordHit::Delete));
        let g = geometry(&d.doc, Some(clip), None, panel(), &ChordView { selected: Some(1), ..Default::default() })
            .unwrap();
        let del = g.buttons.iter().find(|(h, _)| *h == ChordHit::Delete).unwrap().1;
        assert_eq!(g.hit(del.center()), ChordHit::Delete);
        for h in [ChordHit::Apply, ChordHit::ToRoll, ChordHit::Clear, ChordHit::Write, ChordHit::Preset(1)] {
            let r = g.buttons.iter().find(|(b, _)| *b == h).unwrap().1;
            assert_eq!(g.hit(r.center()), h);
        }
        // no chord builder, no chord editor
        let pads = d.doc.clips.values().find(|c| c.name == "pads").unwrap().id;
        assert!(geometry(&d.doc, Some(pads), None, panel(), &ChordView::default()).is_none());
    }
}

#[test]
fn one_row_can_be_resized_on_its_own_from_its_header_edge() {
    use sat_ui::arrange::{RowSize, TRACK_H_RANGE};
    let d = fixture();
    let bounds = Rect::new(0.0, 0.0, 1400.0, 900.0);
    let st = ArrangeState::default();
    let l = ArrangeLayout::new(&d.doc, &st, bounds);
    let row = *l.rows.iter().find(|r| r.kind == RowKind::Track).unwrap();
    // the header's bottom edge grabs the row
    let edge = Point::new(l.headers.x0 + 60.0, row.y + row.h - 1.0);
    assert_eq!(l.hit(edge), Hit::RowEdge(RowSize::Track(row.track)));
    // only that row grows; the rows under it move down
    let mut tall = st.clone();
    tall.sizes.insert(RowSize::Track(row.track), 150.0);
    let l2 = ArrangeLayout::new(&d.doc, &tall, bounds);
    let r2 = l2.rows.iter().find(|r| r.track == row.track && r.kind == RowKind::Track).unwrap();
    assert_eq!(r2.clip_h, 150.0);
    let others = |l: &ArrangeLayout| -> Vec<f64> {
        l.rows.iter().filter(|r| r.kind == RowKind::Track && r.track != row.track).map(|r| r.clip_h).collect()
    };
    assert_eq!(others(&l), others(&l2));
    // its clips fill the taller row
    let cb = l2.clips.iter().find(|c| d.doc.clips[&c.clip].track == row.track).unwrap();
    assert!(cb.rect.height() > 140.0);
    // a size out of range is held to it
    tall.sizes.insert(RowSize::Track(row.track), 9000.0);
    assert_eq!(tall.height(row.track, RowKind::Track), TRACK_H_RANGE.1);
    // growing everything scales the per-row sizes too; reset clears them
    let mut all = ArrangeState::default();
    all.sizes.insert(RowSize::Track(row.track), 100.0);
    all.scale_heights(1.25);
    assert_eq!(all.height(row.track, RowKind::Track), 125.0);
    assert_eq!(all.track_h, sat_ui::arrange::TRACK_H * 1.25);
    all.reset_heights();
    assert!(all.sizes.is_empty());
}

#[test]
fn zoom_to_a_range_fills_the_timeline_and_goes_back() {
    let mut st = ArrangeState::default();
    let before = (st.origin, st.px_per_bar);
    st.zoom_to(bars(8), bars(12), 1000.0);
    let l = ArrangeLayout::new(&fixture().doc, &st, Rect::new(0.0, 0.0, 1400.0, 700.0));
    let w = l.timeline.width();
    st.zoom_back.clear();
    st.zoom_to(bars(8), bars(12), w);
    let l = ArrangeLayout::new(&fixture().doc, &st, Rect::new(0.0, 0.0, 1400.0, 700.0));
    // the range sits inside the timeline with a little room either side
    assert!(l.x_of(bars(8)) > l.timeline.x0 && l.x_of(bars(8)) < l.timeline.x0 + w * 0.06);
    assert!(l.x_of(bars(12)) < l.timeline.x1 && l.x_of(bars(12)) > l.timeline.x1 - w * 0.06);
    assert!(st.zoom_out_back());
    assert_ne!((st.origin, st.px_per_bar), (bars(8), 0.0));
    let mut st = ArrangeState::default();
    st.zoom_to(bars(0), bars(4), 1000.0);
    assert!(st.zoom_out_back());
    assert_eq!((st.origin, st.px_per_bar), before);
    assert!(!st.zoom_out_back());
    // zooming at a point holds the tick under it
    let mut st = ArrangeState { origin: bars(2), ..Default::default() };
    let x0 = 400.0;
    let tick_at = |st: &ArrangeState, x: f64| st.origin.0 as f64 + (x - x0) * 3840.0 / st.px_per_bar;
    let t = tick_at(&st, 700.0);
    st.zoom_at(2.0, 700.0, x0);
    assert!((tick_at(&st, 700.0) - t).abs() < 2.0);
}

mod shell_bars {
    use sat_ui::area::EditorType;
    use sat_ui::dock::{Dock, side_tabs};
    use sat_ui::shell::{ShellLayout, bottom_buttons, top_buttons, transport};
    use vello::kurbo::Rect;

    fn apart(rects: &[Rect], within: Rect) {
        for (i, a) in rects.iter().enumerate() {
            assert!(a.x0 >= within.x0 && a.x1 <= within.x1 && a.y0 >= within.y0 && a.y1 <= within.y1, "{a:?}");
            assert!(rects[i + 1..].iter().all(|b| a.intersect(*b).is_zero_area()), "{a:?}");
        }
    }

    #[test]
    fn bar_buttons_never_overlap_even_in_a_narrow_window() {
        for w in [900.0, 1440.0, 2560.0] {
            let sl = ShellLayout::new(w, 900.0, &Dock::default());
            let t = transport(sl.topbar);
            let mut top: Vec<Rect> = top_buttons(sl.topbar).iter().map(|(_, r)| *r).collect();
            top.extend(t.buttons.iter().map(|(_, r)| *r));
            top.extend([t.pos, t.tempo, t.metre]);
            apart(&top, sl.topbar);
            apart(&bottom_buttons(&sl).map(|(_, r)| r), sl.status);
        }
    }

    #[test]
    fn a_closed_panel_leaves_its_room_to_the_song() {
        let open = ShellLayout::new(1440.0, 900.0, &Dock::default());
        let shut = ShellLayout::new(1440.0, 900.0, &Dock { panel_open: false, ..Dock::default() });
        assert!(open.panel_open() && !shut.panel_open());
        assert_eq!(shut.panel.height(), 0.0);
        assert_eq!(shut.arrange.y1, shut.status.y0);
    }

    #[test]
    fn the_sidebar_tabs_fill_its_top() {
        let left = ShellLayout::new(1440.0, 900.0, &Dock::default()).left.unwrap();
        let tabs = side_tabs(left);
        assert_eq!(tabs[0].0, EditorType::Bank);
        assert_eq!((tabs[0].1.x0, tabs.last().unwrap().1.x1), (left.x0, left.x1));
        apart(&tabs.iter().map(|(_, r)| *r).collect::<Vec<_>>(), left);
    }
}
