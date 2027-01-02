//! What happens in the film: the song put together just ahead of where it
//! plays. What the mouse does here is what is heard.

use sat_doc::*;
use sat_modules::{fx, instrument as ins};
use sat_ui::context::Act;
use sat_ui::demo;
use sat_ui::face::{Ctl, Graph};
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
    for more in [by_chance, grains, guitar, clash] {
        let ops = more(h.doc());
        h.apply("more", ops).expect("more of the set");
    }
    (h.doc().clone(), d.sounds, NAME)
}

/// A new region of `track`, `len` bars long and placed at bar `at`.
fn add_clip(track: TrackId, name: &str, color: u8, at: i64, len: i64) -> (ClipId, Vec<Op>) {
    let id = ClipId::new();
    let clip =
        Op::AddClip { id, track, name: name.into(), color: Color(color), length: bars(len), looped: true, seed: 5 };
    let place =
        Op::AddPlacement { id: PlacementId::new(), clip: id, start: bars(at), offset: Ticks::ZERO, length: bars(len) };
    (id, vec![clip, place])
}

fn value(module: ModuleId, param: &str, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module, param: param.into() }, value }
}

/// Soft bells that make up their own tune while the song is quiet.
fn by_chance(doc: &Document) -> Vec<Op> {
    let t = track_named(doc, "bells");
    let (clip, mut ops) = add_clip(t, "by chance", 3, 4, 8);
    let (m, add) = sat_modules::add_module(doc, doc.tracks[&t].source_zone.unwrap(), sat_modules::TURING, (0.0, 300.0));
    ops.push(add);
    ops.extend(sat_modules::blocks::play_new(doc, t, m, sat_modules::TURING, clip));
    let knobs =
        [("steps", 16.0), ("change", 0.0), ("low", 76.0), ("range", 9.0), ("dens", 0.7), ("rate", 1.0), ("vel", 0.4)];
    ops.extend(knobs.map(|(k, v)| value(m, k, v)));
    let reseed = |seed: u64| Op::UpdateClip { id: clip, props: ClipProps { seed: Some(seed), ..ClipProps::default() } };
    // the throw of the dice that gives the liveliest tune
    let lively = |seed: &u64| {
        let mut h = History::new(doc.clone(), 10);
        h.apply("dice", [ops.clone(), vec![reseed(*seed)]].concat()).expect("a tune");
        let notes = sat_modules::effective_notes(h.doc(), m, clip);
        let first: Vec<i32> = notes.iter().filter(|n| n.start < bars(1)).map(|n| n.pitch as i32).collect();
        let jumps = first.windows(2).filter(|w| (1..=7).contains(&(w[0] - w[1]).abs())).count();
        let mut all = first.clone();
        all.sort();
        all.dedup();
        jumps + 2 * all.len()
    };
    let seed = (1..60).max_by_key(lively).expect("a seed");
    ops.push(reseed(seed));
    ops
}

/// A cloud of grains, out of a note of the strings, before the big part.
fn grains(doc: &Document) -> Vec<Op> {
    let (t, add) = Op::add_track("cloud", doc.tracks[&track_named(doc, "pads")].parent, 99);
    let Op::AddTrack { grids, .. } = &add else { unreachable!() };
    let (src, inst) = (grids.source.unwrap(), grids.instrument.unwrap());
    let strings = module(doc, "strings", ins::MULTI);
    let near = |z: &&KeyZone| ((z.root as i32 - 66).abs(), 127 - z.vels.1);
    let zone = doc.modules[&strings].map.iter().filter(|z| !z.tail).min_by_key(near).expect("a recording");
    let mut ops = vec![add, Op::SetTrackColor { id: t, color: Color(4) }];
    let mut add = |grid: ZoneId, kind: &str, x: f32, knobs: &[(&str, f32)]| {
        let id = ModuleId::new();
        let (name, params) = (sat_modules::label_of(kind).into(), sat_modules::params_with(kind, knobs));
        ops.push(Op::AddModule { id, grid, kind: kind.into(), name, params, pos: (x, 0.0) });
        id
    };
    let roll = add(src, sat_modules::PIANO_ROLL, 0.0, &[]);
    let knobs = [
        ("pos", 0.15),
        ("speed", 0.05),
        ("size", 0.3),
        ("density", 12.0),
        ("spray", 0.05),
        ("spread", 1.0),
        ("root", zone.root as f32),
        ("level", 1.0),
    ];
    let cloud = add(inst, ins::GRANULAR, 400.0, &knobs);
    let env = add(inst, ins::ADSR, 400.0, &[("a", 0.5), ("d", 0.5), ("s", 0.9), ("r", 1.0)]);
    let vca = add(inst, ins::VCA, 980.0, &[]);
    let out = add(inst, ins::VOICE_OUT, 1180.0, &[("voices", 6.0), ("level", 12.0)]);
    ops.push(Op::MoveModule { id: env, pos: (400.0, 300.0) });
    ops.push(Op::SetModuleAudio { module: cloud, audio: Some(zone.audio) });
    for (a, x, b, y) in [
        (roll, "pitch", cloud, "pitch"),
        (roll, "gate", env, "gate"),
        (cloud, "out", vca, "in"),
        (env, "env", vca, "cv"),
        (vca, "out", out, "in"),
    ] {
        ops.push(Op::Connect { id: CableId::new(), from: PortRef::new(a, x), to: PortRef::new(b, y) });
    }
    let (clip, more) = add_clip(t, "cloud", 4, 11, 5);
    ops.extend(more);
    let n = |start: i64, len: i64, pitch: u8| Note {
        start: Ticks::sixteenths(start),
        len: Ticks::sixteenths(len),
        pitch,
        velocity: 0.8,
        chance: 1.0,
        expr: Expr::NONE,
    };
    // (two notes that suit every chord on the way up)
    let notes = [n(0, 80, 66), n(0, 80, 71), n(48, 32, 78)].into_iter().collect();
    ops.push(Op::WritePattern { module: roll, clip, notes });
    ops
}

/// The guitar is the one made of strings rather than of recordings.
fn guitar(doc: &Document) -> Vec<Op> {
    let old = module(doc, "guitar", ins::MULTI);
    let zone = doc.modules[&old].zone;
    let id = ModuleId::new();
    let params = sat_modules::params_with(ins::GUITAR, &[("play", 1.0), ("legato", 2.0), ("level", 0.0)]);
    let pos = doc.modules[&old].pos;
    let mut ops = vec![Op::AddModule { id, grid: zone, kind: ins::GUITAR.into(), name: "guitar".into(), params, pos }];
    for c in doc.cables.values().filter(|c| c.to.module == old || c.from.module == old) {
        let on = |p: &PortRef| if p.module == old { PortRef::new(id, &p.port) } else { p.clone() };
        ops.push(Op::Disconnect { id: c.id });
        ops.push(Op::Connect { id: CableId::new(), from: on(&c.from), to: on(&c.to) });
    }
    ops.push(Op::RemoveModule { id: old });
    ops
}

/// An eq on the 808 that does nothing yet, and a spectrum after it.
fn clash(doc: &Document) -> Vec<Op> {
    let mut h = History::new(doc.clone(), 10);
    let zone = *doc.tracks[&track_named(doc, "sub")].fx_zones.front().unwrap();
    let (eq, mut ops) = fx::insert(h.doc(), zone, fx::PEQ);
    ops.extend([("b2.shape", 0.0), ("b2.freq", CLASH as f32), ("b2.q", 1.2)].map(|(k, v)| value(eq, k, v)));
    h.apply("eq", ops.clone()).expect("an eq");
    let (sees, more) = fx::insert(h.doc(), zone, fx::SPECTRUM);
    h.apply("spectrum", more.clone()).expect("a spectrum");
    ops.extend(more);
    // (in the panel it is wide, and the macros, which there are none of, are folded)
    let sizes = [
        (None, CardSize { folded: true, ..CardSize::default() }),
        (Some(sees), CardSize { width: Some(620.0), ..CardSize::default() }),
    ];
    ops.push(Op::SetPanelSizes { track: track_named(doc, "sub"), sizes: sizes.into_iter().collect() });
    // (side by side, with room for each)
    let (x, y) = h.doc().modules[&eq].pos;
    let out = h.doc().modules_on(zone).find(|m| m.kind == fx::FX_OUT).expect("its end").id;
    ops.extend([(sees, 480.0), (out, 820.0)].map(|(id, dx)| Op::MoveModule { id, pos: (x + dx, y) }));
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

/// The patch of region `name`'s track, at its module `m`.
fn patch(f: &mut Film, name: &str, m: ModuleId) {
    let id = clip_named(f.doc(), name);
    f.app.select_clip(id);
    let zone = f.doc().modules[&m].zone;
    f.app.show_grid(zone);
}

fn control(f: &Film, m: ModuleId, key: &str) -> Point {
    let c = card(f, m);
    let r = c
        .params
        .iter()
        .find(|p| p.0 == key)
        .map(|p| p.1)
        .or_else(|| c.face.iter().find(|x| x.key == key).map(|x| x.rect));
    on_screen(f, r.unwrap_or_else(|| panic!("no {key}: {:?}", c.face)).center())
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

/// The point that moves where granular `m` takes its grains from.
fn grain(f: &Film, m: ModuleId) -> Point {
    let r = card(f, m).preview.expect("its sound");
    let at = sat_ui::display::handles(f.doc(), &f.doc().modules[&m], sat_ui::face::Graph::Cloud, r);
    on_screen(f, at[0].at)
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

    // ---- a tune nobody wrote (bars 3.3 to 5.4)
    f.cam(740.0, (-6.0, 8.0, 0.0), 0.25, Point::new(700.0, 330.0), 0.4);
    f.rest(0.18);
    song(f, "harp", 74.0, 0, 52.0, false);
    open(f, "by chance", 0.3, 0.45);
    f.rest(0.1);
    f.say("Let chance write one");
    let g = f.app.step_geom.clone().expect("the turing");
    let knob = |k: &str| mid(g.knobs.iter().find(|x| x.0 == k).expect("a knob").1);
    f.cam(640.0, (8.0, 7.0, 1.0), 0.3, mid(g.cells[5].rect), 0.5);
    f.drag(knob("range"), 0.45, knob("range") - Vec2::new(0.0, 46.0), 0.8);
    f.drag(knob("change"), 0.4, knob("change") - Vec2::new(0.0, 36.0), 0.6);
    f.say("");
    f.until(5.35);

    // ---- a sound (bars 5.4 to 8)
    f.cam(900.0, (4.0, 7.0, 0.0), 0.1, Point::new(800.0, 450.0), 0.4);
    f.rest(0.1);
    let to = module(f.doc(), "arp", ins::LADDER);
    patch(f, "arp wanders 1", to);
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
    f.until(7.75);
    f.app.dock.left_open = false;

    // ---- a beat (bars 8 to 9.7)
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
    f.drag(hits, 0.35, hits - Vec2::new(0.0, 3.5 * KNOB_TRAVEL / 32.0), 0.5);
    f.rest(0.1);
    // and the outer ring a step on
    let n = turns[0].0 as f64;
    let on = |k: f64| {
        let a = (k / n - 0.25) * std::f64::consts::TAU;
        dial.center + Vec2::new(a.cos(), a.sin()) * dial.rings[0]
    };
    f.go(on(1.0), 0.35);
    f.press();
    for i in 1..=30 {
        f.app.cursor = on(1.0 + 3.0 * i as f64 / 30.0);
        f.app.moved();
        f.frame();
    }
    f.release();
    f.say("");
    f.rest(0.15);

    // ---- two makers of notes in one region (bars 9.7 to 11.2)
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

    f.app.arrange.hidden_lanes.insert(perc);

    // ---- a cloud of grains (bars 11.2 to 13)
    f.cam(760.0, (-5.0, 7.0, 0.0), 0.2, Point::new(800.0, 400.0), 0.4);
    f.rest(0.12);
    let m = module(f.doc(), "cloud", ins::GRANULAR);
    patch(f, "cloud", m);
    f.app.dock.panel_open = false;
    look_at(f, m, 1.15, 0.45, 0.42);
    f.say("Scatter a sound into grains");
    let from = grain(f, m);
    f.cam(430.0, (-9.0, 9.0, -1.0), 0.3, on_screen(f, card(f, m).rect.center()), 0.45);
    f.drag(from, 0.5, from + Vec2::new(95.0, -30.0), 0.9);
    f.drag(control(f, m, "scatter"), 0.35, control(f, m, "scatter") - Vec2::new(0.0, 16.0), 0.5);
    f.say("");
    f.until(13.0);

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
    f.cam(900.0, (6.0, 7.0, 0.0), 0.15, Point::new(800.0, 500.0), 0.35);
    f.rest(0.1);
    f.app.dock.panel_open = true;
    f.app.panel = PanelView::Quick;
    f.app.quick.scroll = 0.0;
    let (eq, sees) = (module(f.doc(), "sub", fx::PEQ), module(f.doc(), "sub", fx::SPECTRUM));
    patch(f, "808", eq);
    look_at(f, eq, 1.0, 0.36, 0.6);
    let card_of = |f: &Film| {
        let l = f.app.quick_layout.as_ref().expect("the panel");
        l.cards.iter().find(|c| c.id == Some(sees)).expect("the spectrum").clone()
    };
    let c = card_of(f);
    f.say("See where sounds clash");
    f.cam(520.0, (-9.0, 8.0, -1.0), 0.3, mid(c.rect), 0.45);
    f.click(mid(c.more.expect("its +")), 0.5);
    f.rest(0.1);
    let kick = track_named(f.doc(), "kick");
    let i = sat_modules::compare::others(f.doc(), sees).iter().position(|t| *t == kick).unwrap();
    let at = menu_row(f, Act::Pick(i as u16));
    f.click(at, 0.35);
    f.until(21.35);
    f.say("Make room");
    let to = |f: &Film, db: f64| {
        let r = card(f, eq).face.iter().find(|k| k.ctl == Ctl::Graph(Graph::Peq)).expect("its curve").rect;
        on_screen(f, Point::new(sat_ui::visual::hz_x(r, CLASH), sat_ui::eq::db_y(r, db)))
    };
    f.cam(760.0, (8.0, 8.0, 1.0), 0.3, Point::new(mid(c.rect).x, 480.0), 0.5);
    f.drag(to(f, 0.0), 0.5, to(f, -8.0), 0.9);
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

    // the guitar's strings
    f.cam(740.0, (5.0, 8.0, 0.0), 0.25, Point::new(700.0, 400.0), 0.35);
    f.rest(0.15);
    let m = module(f.doc(), "guitar", ins::GUITAR);
    patch(f, "answer, guitar", m);
    f.app.dock.panel_open = false;
    look_at(f, m, 1.15, 0.5, 0.42);
    f.say("Pluck a modelled guitar");
    let r = on_screen(f, card(f, m).rect.center());
    f.cam(430.0, (9.0, 9.0, 1.0), 0.25, r, 0.5);
    let pick = f.doc().modules[&m].clone();
    let g = card(f, m).face.iter().find(|k| k.ctl == Ctl::Graph(Graph::Strings)).expect("its strings").rect;
    let at = on_screen(f, sat_ui::display::handles(f.doc(), &pick, Graph::Strings, g)[0].at);
    f.drag(at, 0.6, at + Vec2::new(120.0, 0.0), 1.2);
    f.cam(400.0, (-8.0, 8.0, -1.0), 0.2, r, 1.2);
    f.go(at + Vec2::new(10.0, 50.0), 0.9);
    f.say("");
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
