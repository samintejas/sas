//! What happens in the film: the song put together just ahead of where it
//! plays. What the mouse does here is what is heard.

use sat_doc::*;
use sat_modules::chords::Step as Chord;
use sat_modules::fx;
use sat_ui::context::Act;
use sat_ui::demo;
use sat_ui::piano_roll::RollLane;

use super::*;

/// Seconds in a bar of the song.
pub const BAR: f64 = 240.0 / 143.0;
/// The song's name on screen.
const NAME: &str = "Ember Tide";
/// The big part of the song lies this many bars too late until it is dragged
/// into place.
const AWAY: i64 = 24;
/// The second line of the harp's figure, drawn live: start, length, pitch.
const LINE: [(i64, i64, u8); 9] =
    [(0, 2, 88), (2, 2, 87), (4, 5, 83), (10, 2, 78), (12, 2, 80), (14, 6, 87), (20, 2, 85), (22, 2, 83), (24, 6, 80)];
/// Where the kick and the 808 are in each other's way, in Hz.
const CLASH: f64 = 57.0;
/// The bar at which a scene is launched.
const ANSWER: i64 = 24;
/// The note the 808 slides up to: start in its region, length, pitch.
const SLIDE: (i64, i64, u8) = (60, 3, 49);

fn bars(n: i64) -> Ticks {
    Ticks::quarters(n * 4)
}

fn module(doc: &Document, track: &str, kind: &str) -> ModuleId {
    let t = track_named(doc, track);
    let on = |m: &&Module| doc.zones[&m.zone].track == t && m.kind == kind;
    doc.modules.values().filter(on).min_by_key(|m| m.id).unwrap_or_else(|| panic!("no {kind} on {track}")).id
}

fn track_named(doc: &Document, name: &str) -> TrackId {
    doc.tracks.values().find(|t| t.name == name).unwrap_or_else(|| panic!("no track {name}")).id
}

fn clip_named(doc: &Document, name: &str) -> ClipId {
    doc.clips.values().find(|t| t.name == name).unwrap_or_else(|| panic!("no region {name}")).id
}

/// The song as it is before the film starts.
pub fn set() -> (Document, sat_disk::Pool, &'static str) {
    let d = demo::demo();
    let mut h = History::new(d.doc, 10);
    let doc = h.doc().clone();
    let mut ops = vec![Op::SetLoop { range: LoopRange { enabled: false, ..doc.loop_range } }];
    for p in doc.placements.values() {
        if p.start >= bars(36) {
            ops.push(Op::RemovePlacement { id: p.id });
        } else if p.start >= bars(16) {
            let start = p.start + bars(AWAY);
            ops.push(Op::UpdatePlacement { id: p.id, start, offset: p.offset, length: p.length });
        }
    }
    let sections = doc.sections.iter().filter(|s| s.start <= bars(32)).cloned().collect();
    ops.push(Op::SetSections { sections });
    // the harp's second line is not there yet
    let harp = clip_named(&doc, "figure, near");
    let roll = doc.patterns_of(harp);
    ops.push(Op::WritePattern {
        module: roll,
        clip: harp,
        notes: doc.pattern(roll, harp).unwrap().notes.iter().filter(|n| n.start < bars(2)).copied().collect(),
    });
    // nor the slide
    let low = clip_named(&doc, "808, one slide");
    let roll = doc.patterns_of(low);
    let slide = Ticks::sixteenths(SLIDE.0);
    ops.push(Op::WritePattern {
        module: roll,
        clip: low,
        notes: doc
            .pattern(roll, low)
            .unwrap()
            .notes
            .iter()
            .filter(|n| !(n.start == slide && n.pitch == SLIDE.2))
            .copied()
            .collect(),
    });
    // of the chords there is only the first
    let pads = clip_named(&doc, "dusk 1");
    let builder = doc.patterns_of(pads);
    let first = sat_modules::chords::progression(&doc, builder, pads)[..1].to_vec();
    ops.push(sat_modules::chords::write(builder, pads, first));
    // one ring of the percussion is silent
    let perc = clip_named(&doc, "three and five");
    let euclid = doc.patterns_of(perc);
    let hits = ParamTarget::Module { module: euclid, param: sat_modules::euclid::key(1, "hits") };
    ops.push(Op::SetValue { target: hits, value: 0.0 });
    // (it plays there for just as long as the region, so that its end shows)
    let all = Block { start: Ticks::ZERO, len: bars(8), from: Ticks::ZERO };
    ops.push(Op::SetBlocks { clip: perc, module: euclid, blocks: [all].into_iter().collect() });
    // and nothing plucks the arp's filter
    let ladder = module(&doc, "arp", sat_modules::instrument::LADDER);
    let cable = doc.cables.values().find(|c| c.to == PortRef::new(ladder, "cutoff")).expect("a cable");
    ops.push(Op::Disconnect { id: cable.id });
    // the launcher holds what the song plays from there on, so that launching a
    // scene in time changes nothing
    let scene = |name: &str| doc.scenes.iter().find(|s| s.name == name).expect("a scene").id;
    let answer = SceneId::new();
    ops.push(Op::AddScene { id: answer, name: "answer".into(), index: 2 });
    for (scene, bar) in [(scene("drop"), 16), (answer, ANSWER), (scene("dream"), 32)] {
        for t in doc.tracks.values().filter(|t| t.kind == TrackKind::Track) {
            let at = doc.placements.values().find(|p| {
                let c = &doc.clips[&p.clip];
                c.track == t.id && c.audio.is_none() && p.start <= bars(bar) && bars(bar) < p.start + p.length
            });
            ops.push(Op::SetSlot { scene, track: t.id, clip: at.map(|p| p.clip) });
        }
    }
    h.apply("set", ops).expect("the set");
    let ops = clash(h.doc());
    h.apply("spectrum", ops).expect("a spectrum");
    (h.doc().clone(), d.sounds, NAME)
}

/// A spectrum of the 808, wide in the panel (the macros there, none of them
/// used, are folded).
fn clash(doc: &Document) -> Vec<Op> {
    let track = track_named(doc, "sub");
    let (sees, mut ops) = fx::insert(doc, *doc.tracks[&track].fx_zones.front().unwrap(), fx::SPECTRUM);
    let sizes = [
        (None, CardSize { folded: true, ..CardSize::default() }),
        (Some(sees), CardSize { width: Some(760.0), ..CardSize::default() }),
    ];
    ops.push(Op::SetPanelSizes { track, sizes: sizes.into_iter().collect() });
    ops
}

/// Finding things in a region.
trait Made {
    /// The first note module that plays in `clip`.
    fn patterns_of(&self, clip: ClipId) -> ModuleId;
}

impl Made for Document {
    fn patterns_of(&self, clip: ClipId) -> ModuleId {
        use sat_modules::{EUCLID, PIANO_ROLL, chords::CHORD_BUILDER};
        sat_modules::clip_sources(self, clip)
            .into_iter()
            .flat_map(|s| sat_modules::chain(self, s))
            .find(|m| [EUCLID, PIANO_ROLL, CHORD_BUILDER].contains(&self.modules[m].kind.as_str()))
            .expect("a note maker")
    }
}

fn mid(r: Rect) -> Point {
    r.center()
}

/// The song view, with the rows from `track` on at the top.
fn song(f: &mut Film, from: &str, px_per_bar: f64, origin: i64, row: f64, panel: bool) {
    f.app.go(MainView::Arrange);
    f.app.dock.panel_open = panel;
    let a = &mut f.app.arrange;
    a.launcher = false;
    a.track_h = row;
    a.px_per_bar = px_per_bar;
    a.origin = bars(origin);
    a.scroll_y = 0.0;
    f.app.lay_out(WIN.0, WIN.1);
    let t = track_named(f.doc(), from);
    let l = f.app.layout.as_ref().unwrap();
    let y = l.rows.iter().find(|r| r.track == t).map_or(0.0, |r| r.y - l.timeline.y0);
    f.app.arrange.scroll_y = y.max(0.0);
    f.app.lay_out(WIN.0, WIN.1);
}

/// Where region `name` is in the song, `x` of the way along it.
fn region(f: &Film, name: &str, x: f64) -> Point {
    let id = clip_named(f.doc(), name);
    let l = f.app.layout.as_ref().unwrap();
    let r = l.clips.iter().find(|c| c.clip == id).unwrap_or_else(|| panic!("{name} is not in view")).rect;
    let r = r.intersect(l.timeline);
    Point::new(r.x0 + r.width() * x, r.y0 + (r.height() * 0.5).min(30.0))
}

/// Opens region `name` in its editor by a double-click.
fn open(f: &mut Film, name: &str, x: f64, secs: f64) {
    let at = region(f, name, x);
    f.click(at, secs);
    f.rest(0.03);
    f.app.last_click = Some((Instant::now(), at));
    f.app.press();
    f.rest(0.05);
    f.release();
    f.app.lay_out(WIN.0, WIN.1);
}

/// Where the open menu has the row that does `act`.
fn menu_row(f: &Film, act: Act) -> Point {
    let m = &f.app.context.as_ref().expect("a menu").0;
    let r = m.rect;
    let at = (r.y0 as i64..r.y1 as i64).map(|y| Point::new(r.x0 + 40.0, y as f64 + 0.5));
    let on: Vec<Point> = at.filter(|p| m.hit(*p) == Some(act)).collect();
    on[on.len() / 2]
}

fn note(f: &Film, start: i64, len: i64, pitch: u8) -> Rect {
    let g = f.app.roll_geom.as_ref().expect("the piano roll");
    g.layout.note_rect(&Note {
        start: Ticks::sixteenths(start),
        len: Ticks::sixteenths(len),
        pitch,
        velocity: 1.0,
        chance: 1.0,
        expr: Expr::NONE,
    })
}

/// Draws a note: presses at its start, and drags out its length.
fn draw(f: &mut Film, (start, len, pitch): (i64, i64, u8), secs: f64) {
    let r = note(f, start, len, pitch);
    let y = r.center().y;
    let six = r.width() / len as f64;
    let from = Point::new(r.x0 + six * 0.45, y);
    f.go(from, secs);
    f.app.note_len = Ticks::sixteenths(1);
    f.press();
    f.go(from + Vec2::new(six * (len - 1) as f64, 0.0), 0.05 + 0.022 * len as f64);
    f.release();
}

fn card(f: &Film, m: ModuleId) -> &sat_ui::patch::Card {
    f.app.grid_layout.as_ref().unwrap().cards.iter().find(|c| c.module == m).expect("a card")
}

/// A point of the patch's canvas on screen.
fn on_screen(f: &Film, p: Point) -> Point {
    let l = f.app.grid_layout.as_ref().unwrap();
    l.canvas.origin() + (p - l.world.origin()) * l.zoom
}

/// Shows the patch at `zoom` with `m` at (x, y) of the canvas.
fn look_at(f: &mut Film, m: ModuleId, zoom: f64, x: f64, y: f64) {
    f.app.lay_out(WIN.0, WIN.1);
    f.app.grid.zoom = zoom;
    f.app.lay_out(WIN.0, WIN.1);
    let c = on_screen(f, card(f, m).rect.center());
    let canvas = f.app.grid_layout.as_ref().unwrap().canvas;
    let want = Point::new(canvas.x0 + canvas.width() * x, canvas.y0 + canvas.height() * y);
    f.app.grid.scroll += (c - want) / zoom;
    f.app.lay_out(WIN.0, WIN.1);
}

/// The place on screen nearest to `to` where a card of `size` lies on no other.
fn empty(f: &Film, to: Rect, size: (f64, f64)) -> Point {
    let l = f.app.grid_layout.as_ref().unwrap();
    let mut all: Vec<(f64, Point)> = Vec::new();
    for x in (l.canvas.x0 as i64 + 10..l.canvas.x1 as i64 - 200).step_by(10) {
        for y in (l.canvas.y0 as i64 + 10..l.canvas.y1 as i64 - 150).step_by(10) {
            let at = l.to_world(Point::new(x as f64, y as f64));
            let pos = sat_ui::patch::to_pos(l.canvas, f.app.grid.scroll, at);
            let r = Rect::from_origin_size(at, size).inflate(14.0, 14.0);
            if pos.0 >= 0.0 && pos.1 >= 0.0 && !l.cards.iter().any(|c| c.rect.intersect(r).area() > 0.0) {
                all.push(((at - to.origin()).hypot(), Point::new(x as f64, y as f64)));
            }
        }
    }
    all.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).expect("room in the patch").1
}

pub fn tell(f: &mut Film) {
    let all: Vec<TrackId> = f.doc().tracks.keys().copied().collect();
    f.app.arrange.hidden_lanes.extend(all);
    f.app.arrange.launcher = false;

    // ---- a tune (bars 0 to 4)
    let harp = clip_named(f.doc(), "figure, near");
    f.app.select_clip(harp);
    f.app.open_editor();
    f.app.dock.roll_h = 470.0;
    f.app.lay_out(WIN.0, WIN.1);
    f.app.lay_out(WIN.0, WIN.1);
    let bar = sat_ui::shell::transport(f.app.shell.unwrap().topbar);
    let play = mid(bar.buttons.iter().find(|b| b.0 == TransportButton::Play).unwrap().1);
    f.app.cursor = play + Vec2::new(-120.0, 95.0);
    f.cam(480.0, (-9.0, 7.0, -1.5), 0.35, play + Vec2::new(70.0, 18.0), 0.5);
    f.rest(0.25);
    f.go(play, 0.55);
    f.rest(0.12);
    f.starts();
    f.press();
    f.app.take(Performance { play: 7, lap: 0 });
    f.rest(0.08);
    f.release();
    f.rest(0.05);
    f.say("Draw a tune");
    let first = note(f, 36, 2, 84).center();
    f.cam(660.0, (7.0, 9.0, 1.0), 0.3, first + Vec2::new(60.0, 0.0), 0.45);
    f.until(0.9);
    for (i, (s, l, p)) in LINE.into_iter().enumerate() {
        let secs = if i == 0 { 0.6 } else { 0.2 };
        draw(f, (s + 32, l, p), secs);
        f.rest(0.05);
    }
    eprintln!("the tune is there {:.2} s before its last note", f.left(2.0 + 24.0 / 16.0));
    f.say("");
    f.rest(0.07);

    // ---- chords (bars 4 to 7)
    f.cam(740.0, (-6.0, 8.0, 0.0), 0.25, Point::new(700.0, 330.0), 0.4);
    f.rest(0.18);
    song(f, "pads", 74.0, 0, 52.0, false);
    open(f, "dusk 1", 0.3, 0.5);
    f.rest(0.1);
    f.say("Pick the chords");
    let g = f.app.chord_geom.clone().expect("the chord builder");
    let wheel = g.wheel.expect("its wheel").center;
    let pad = |c: Chord| mid(g.pads.iter().find(|p| p.step == c).expect("a pad").rect);
    f.cam(660.0, (8.0, 7.0, 1.0), 0.3, wheel + Vec2::new(430.0, -20.0), 0.5);
    for (c, at) in [(Chord::Degree(3, 5), 4.65), (Chord::Degree(0, 5), 5.3), (Chord::Degree(4, 3), 5.9)] {
        let secs = (f.left(at) - 0.02).clamp(0.2, 0.6);
        f.until(at - secs / BAR);
        f.click(pad(c), secs);
        f.rest(0.1);
        f.press();
        f.rest(0.07);
        f.release();
    }
    f.say("");
    f.rest(0.2);

    // ---- a beat (bars 7 to 10)
    f.cam(720.0, (7.0, 7.0, 0.0), 0.25, Point::new(700.0, 330.0), 0.4);
    f.rest(0.18);
    song(f, "percussion", 74.0, 2, 52.0, false);
    open(f, "three and five", 0.25, 0.45);
    f.rest(0.1);
    f.say("Turn the beat around");
    let g = f.app.step_geom.clone().expect("the euclid");
    let (dial, turns) = g.dial.clone().expect("its rings");
    f.cam(640.0, (-9.0, 8.0, -1.0), 0.35, dial.center + Vec2::new(190.0, 45.0), 0.5);
    f.click(mid(g.tabs[1].rect), 0.4);
    let g = f.app.step_geom.clone().unwrap();
    let hits = mid(g.fields.iter().find(|x| x.0 == "hits").expect("hits").1);
    f.drag(hits, 0.35, hits - Vec2::new(0.0, 3.5 * KNOB_TRAVEL / 32.0), 0.7);
    f.rest(0.15);
    // and the outer ring a step on
    let n = turns[0].0 as f64;
    let on = |k: f64| {
        let a = (k / n - 0.25) * std::f64::consts::TAU;
        dial.center + Vec2::new(a.cos(), a.sin()) * dial.rings[0]
    };
    f.go(on(1.0), 0.35);
    f.press();
    for i in 1..=40 {
        f.app.cursor = on(1.0 + 3.0 * i as f64 / 40.0);
        f.app.moved();
        f.frame();
    }
    f.release();
    f.say("");
    f.rest(0.15);

    // ---- two makers of notes in one region (bars 8.5 to 10.5)
    f.cam(740.0, (-6.0, 8.0, 0.0), 0.3, Point::new(760.0, 330.0), 0.4);
    f.rest(0.18);
    let perc = track_named(f.doc(), "percussion");
    f.app.arrange.hidden_lanes.remove(&perc);
    song(f, "percussion", 84.0, 4, 56.0, false);
    f.say("Mix note sources in a region");
    let few = f.doc().patterns_of(clip_named(f.doc(), "three and five"));
    let more = sat_modules::blocks::makers(f.doc(), perc).into_iter().find(|m| *m != few).expect("another euclid");
    let l = f.app.layout.clone().unwrap();
    let (x, tick) = (|b: i64| l.x_of(bars(b)), l.x_of(bars(1)) - l.x_of(Ticks::ZERO));
    let row = |m: ModuleId| l.regions.iter().find(|r| r.module == m).expect("its row").rect.center().y;
    f.drag(Point::new(x(16) - 2.0, row(few)), 0.5, Point::new(x(12), row(few)), 0.6);
    f.drag(Point::new(x(12) + tick * 0.05, row(more)), 0.3, Point::new(x(16) - 4.0, row(more)), 0.65);
    f.rest(0.3);
    f.say("");

    // ---- a sound (bars 10.5 to 13)
    f.cam(900.0, (4.0, 7.0, 0.0), 0.1, Point::new(800.0, 450.0), 0.4);
    f.rest(0.1);
    f.app.arrange.hidden_lanes.insert(perc);
    let arp = clip_named(f.doc(), "arp wanders 1");
    f.app.select_clip(arp);
    f.app.open_editor();
    f.app.dock.panel_open = false;
    f.app.dock.left_open = true;
    f.app.lay_out(WIN.0, WIN.1);
    let doc = f.doc();
    let (env, ladder) =
        (module(doc, "arp", sat_modules::instrument::CV_MIX), module(doc, "arp", sat_modules::instrument::LADDER));
    look_at(f, ladder, 0.9, 0.62, 0.3);
    f.say("Pick any module");
    let row = |f: &Film, label: &str| {
        let l = f.app.browser_layout.as_ref().expect("the browser");
        let r = l.rows.iter().find(|r| r.0.label == label);
        mid(r.unwrap_or_else(|| panic!("no {label}: {:?}", l.rows.iter().map(|r| &r.0.label).collect::<Vec<_>>())).1)
    };
    let folder = row(f, "filter and modulation");
    f.cam(760.0, (-7.0, 7.0, 0.0), 0.35, Point::new(600.0, 430.0), 0.5);
    f.click(folder, 0.5);
    f.rest(0.15);
    let lfo = row(f, "lfo");
    let had: Vec<ModuleId> = f.doc().modules.keys().copied().collect();
    let free = empty(f, card(f, env).rect, (250.0, 210.0));
    f.drag(lfo, 0.35, free, 0.7);
    f.say("Patch it in");
    let lfo = *f.doc().modules.keys().find(|m| !had.contains(m)).expect("the new module");
    let (from, to) = (card(f, lfo).outs[0].1, card(f, env).ins[2].1);
    let (from, to) = (on_screen(f, from), on_screen(f, to));
    f.cam(700.0, (7.0, 8.0, 1.0), 0.3, on_screen(f, card(f, ladder).rect.center()) - Vec2::new(140.0, 0.0), 0.5);
    f.drag(from, 0.35, to, 0.5);
    let out = card(f, env).outs[0].1;
    let to = card(f, ladder).ins.iter().find(|i| i.0 == "cutoff").unwrap().1;
    let (out, to) = (on_screen(f, out), on_screen(f, to));
    f.drag(out, 0.35, to, 0.45);
    let head = on_screen(f, card(f, ladder).header.center());
    f.click(head, 0.3);
    f.say("");
    f.until(13.0);
    f.app.dock.left_open = false;

    // ---- the song (bars 13 to 16): the big part dragged into place
    song(f, "drums", 23.0, 8, 27.0, false);
    let l = f.app.layout.clone().unwrap();
    f.cam(900.0, (0.0, 6.0, 0.0), 0.12, Point::new(830.0, 450.0), 0.45);
    f.say("Build the song");
    let x = |b: f64| l.timeline.x0 + (b - 8.0) * 23.0;
    let top = l.rows[0].y + 6.0;
    let bottom = l.rows.last().map_or(l.timeline.y1, |r| r.y + r.h).min(l.timeline.y1) - 6.0;
    f.drag(Point::new(x(39.2), top), 0.55, Point::new(x(61.0), bottom), 0.75);
    let grab = region(f, "808", 0.5);
    f.drag(grab, 0.45, grab - Vec2::new(23.0 * AWAY as f64, 0.0), 1.0);
    eprintln!("the song is there {:.2} s before its drop", f.left(16.0));
    f.say("");
    // for two beats all is still: a colour to go with it
    let gear = sat_ui::shell::top_buttons(f.app.shell.unwrap().topbar);
    let gear = mid(gear.iter().find(|b| b.0 == TopButton::Settings).unwrap().1);
    f.rest(0.15);
    f.click(gear, 0.5);
    let to = f.app.settings_layout.as_ref().expect("the settings").controls.iter();
    let dark = to.clone().find(|c| c.0 == SettingsHit::Look(sat_theme::Look::Carbon)).expect("a theme").1;
    f.cam(580.0, (6.0, 5.0, 0.0), 0.8, mid(dark), 0.3);
    f.go(mid(dark), (f.left(16.0) - 0.05).clamp(0.2, 0.7));
    f.until(16.0);
    f.press();
    f.frame();
    f.release();
    f.key("esc", false);
    f.app.arrange.selection.clear();

    // ---- it drops (bars 16 to 32)
    f.cam(1120.0, (-15.0, 13.0, -2.0), 0.0, Point::new(800.0, 440.0), 0.16);
    f.rest(0.5);
    f.go(Point::new(900.0, 420.0), 1.0);
    f.cam(1000.0, (12.0, 11.0, 1.5), 0.0, Point::new(800.0, 440.0), 1.1);
    f.until(17.6);

    // the guitar's hands
    f.cam(740.0, (5.0, 8.0, 0.0), 0.25, Point::new(700.0, 330.0), 0.35);
    f.rest(0.18);
    song(f, "harp", 52.0, 13, 46.0, false);
    open(f, "figure, guitar", 0.4, 0.4);
    f.app.roll.lane = RollLane::Bend;
    f.app.roll.lo = None;
    f.app.roll.zoom = Some(95.0);
    f.app.roll.x0 = bars(2);
    f.app.lay_out(WIN.0, WIN.1);
    f.app.lay_out(WIN.0, WIN.1);
    f.say("Bend every note");
    let long = f
        .app
        .roll_target()
        .unwrap()
        .2
        .iter()
        .enumerate()
        .find(|(_, n)| n.start >= Ticks::sixteenths(44) && n.len >= Ticks::sixteenths(5))
        .map(|(i, n)| (i, *n))
        .expect("a long note");
    let r = {
        let g = f.app.roll_geom.as_ref().unwrap();
        g.layout.note_rect(&long.1)
    };
    f.cam(610.0, (-9.0, 9.0, -1.0), 0.55, r.center() + Vec2::new(0.0, 60.0), 0.5);
    f.click(r.center(), 0.5);
    f.app.lay_out(WIN.0, WIN.1);
    let pts = f.app.roll_geom.as_ref().unwrap().curves.as_ref().expect("bends").points[long.0].clone();
    // (it slides in from further down)
    let p = pts[0].1;
    f.drag(p, 0.45, p + Vec2::new(0.0, 10.0), 0.5);
    f.say("");
    f.until(19.6);

    // the kick and the 808 in each other's way, and out of it
    f.cam(900.0, (6.0, 7.0, 0.0), 0.15, Point::new(700.0, 500.0), 0.35);
    f.rest(0.1);
    song(f, "drums", 52.0, 15, 46.0, true);
    f.app.select_clip(clip_named(f.doc(), "808"));
    f.app.panel = PanelView::Quick;
    f.app.quick.scroll = 0.0;
    let sees = module(f.doc(), "sub", fx::SPECTRUM);
    f.app.lay_out(WIN.0, WIN.1);
    let card_of = |f: &Film| {
        let l = f.app.quick_layout.as_ref().expect("the panel");
        l.cards.iter().find(|c| c.id == Some(sees)).expect("the spectrum").clone()
    };
    let c = card_of(f);
    f.say("See where sounds clash");
    let low = c.rect.origin() + Vec2::new(300.0, 150.0);
    f.cam(500.0, (-9.0, 8.0, -1.0), 0.35, low, 0.45);
    f.click(mid(c.more.expect("its +")), 0.5);
    f.rest(0.1);
    let kick = track_named(f.doc(), "kick");
    let i = sat_modules::compare::others(f.doc(), sees).iter().position(|t| *t == kick).unwrap();
    let at = menu_row(f, Act::Pick(i as u16));
    f.click(at, 0.35);
    f.cam(440.0, (-7.0, 8.0, -1.0), 0.15, low, 0.5);
    f.until(21.0);
    f.say("Make room right there");
    f.click(mid(card_of(f).eq.expect("its eq")), 0.5);
    f.rest(0.1);
    let (_, r) = card_of(f).curve.expect("the eq's curve");
    let on = |hz: f64, db: f64| Point::new(sat_ui::visual::hz_x(r, hz), sat_ui::eq::db_y(r, db));
    f.cam(430.0, (8.0, 8.0, 1.0), 0.25, low + Vec2::new(0.0, 65.0), 0.6);
    f.drag(on(400.0, 0.0), 0.5, on(CLASH, -3.0), 0.9);
    f.say("");
    f.until(23.1);

    // the launcher: a scene starts on the bar
    f.cam(900.0, (9.0, 9.0, 1.0), 0.15, Point::new(700.0, 420.0), 0.4);
    f.rest(0.12);
    song(f, "drums", 33.0, 14, 27.0, false);
    f.app.arrange.launcher = true;
    f.app.lay_out(WIN.0, WIN.1);
    f.say("Launch a scene");
    f.cam(720.0, (9.0, 9.0, 1.0), 0.35, Point::new(560.0, 330.0), 0.4);
    let l = f.app.layout.clone().unwrap();
    let scene = f.doc().scenes.iter().find(|s| s.name == "answer").unwrap().id;
    let head = l.scene_heads.iter().find(|s| s.0 == scene).expect("its head").1;
    f.click(Point::new(head.x0 + 10.0, head.center().y), (f.left(23.75)).clamp(0.3, 0.6));
    eprintln!("launched {:.2} s before the bar", f.left(ANSWER as f64));
    f.go(Point::new(head.center().x + 20.0, head.y1 + 130.0), 0.7);
    f.until(24.75);
    f.say("");
    // and back to the song as it is laid out
    f.click(mid(l.back_all), 0.4);
    f.until(25.15);

    f.aim.open = 0.5;

    // the 808 slides
    f.cam(740.0, (5.0, 8.0, 0.0), 0.25, Point::new(700.0, 330.0), 0.35);
    f.rest(0.18);
    song(f, "bass", 52.0, 20, 46.0, false);
    open(f, "808, one slide", 0.3, 0.4);
    f.app.roll.lo = Some(31);
    f.app.roll.row_h = 14.0;
    f.app.roll.zoom = None;
    f.app.roll.lane = RollLane::Velocity;
    f.app.lay_out(WIN.0, WIN.1);
    f.app.lay_out(WIN.0, WIN.1);
    f.say("Slide the 808");
    let r = note(f, SLIDE.0, SLIDE.1, SLIDE.2);
    f.cam(640.0, (9.0, 8.0, 1.0), 0.2, r.center() + Vec2::new(0.0, 70.0), 0.5);
    f.rest(0.25);
    draw(f, SLIDE, 0.6);
    eprintln!("the slide is there {:.2} s before it plays", f.left(24.0 + SLIDE.0 as f64 / 16.0));
    f.cam(560.0, (-8.0, 7.0, -1.0), 0.1, r.center() + Vec2::new(0.0, 45.0), 1.3);
    f.rest(0.6);
    f.say("");
    f.go(r.center() + Vec2::new(70.0, 60.0), 0.7);
    f.until(28.15);

    // the whole of it
    song(f, "drums", 33.0, 0, 27.0, false);
    let l = f.app.layout.as_ref().unwrap().timeline;
    f.go(Point::new(l.x0 + 33.0 * 30.0, l.y0 + 330.0), 0.01);
    while f.left(29.9) > 0.0 {
        // close on where it plays
        let bar = 29.9 - f.left(29.9) / BAR;
        f.cam(580.0, (10.0, 8.0, 1.0), 0.0, Point::new(l.x0 + 33.0 * bar, l.y0 + 90.0 + 140.0 * (bar - 28.0)), 0.3);
        f.frame();
    }
    f.cam(1090.0, (-10.0, 11.0, -1.0), 0.0, Point::new(800.0, 440.0), 1.5);
    f.until(31.0);
    f.cam(1030.0, (0.0, 5.0, 0.0), 0.0, Point::new(800.0, 450.0), 1.2);
    f.until(32.55);
    // (the logo is laid over this)
    f.end();
    f.until(36.7);
}
