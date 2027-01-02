//! Recorded instruments: loading them into a multisampler, and changing what
//! its recordings play. Also reads the sounds that come with the app, beside
//! playback, when a song starts to use them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use im::Vector;
use sat_doc::{AudioFile, AudioId, Document, KeyZone, ModuleId, Op, TrackId, TrackKind};
use sat_engine::{Command, Preview};
use sat_modules::instrument::MULTI;
use sat_modules::keymap as map;
use sat_ui::context::{self as ctx, Act};
use sat_ui::keymap::{self, Part};
use vello::kurbo::{Point, Rect};
use winit::window::CursorIcon;

use super::*;

/// The menu's first choke group, none.
const CHOKE: u16 = 2;

type Read = (AudioFile, Result<sat_disk::Ready, sat_disk::DiskError>);

/// Reads the app's own sounds on a thread of its own.
#[derive(Default)]
pub struct Fetch {
    asked: HashSet<AudioId>,
    coming: Vec<mpsc::Receiver<Vec<Read>>>,
}

impl Fetch {
    /// Starts reading what `doc` plays and `pool` does not have.
    pub fn want(&mut self, pool: &sat_disk::Pool, doc: &Document) {
        let mut files = pool.wants(doc);
        files.retain(|f| self.asked.insert(f.id));
        if files.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let read = move || {
            let _ = tx.send(sat_disk::instrument::from_library(&files));
        };
        match std::thread::Builder::new().name("sounds".into()).spawn(read) {
            Ok(_) => self.coming.push(rx),
            Err(e) => eprintln!("cannot read sounds: {e}"),
        }
    }

    /// Whether any are still to come.
    pub fn busy(&self) -> bool {
        !self.coming.is_empty()
    }
}

impl Playback {
    /// Takes in the app's sounds that have been read. Returns whether there
    /// were any.
    pub fn take_fetched(&mut self, doc: &Document) -> bool {
        self.fetched(doc, false)
    }

    /// Waits for the sounds still being read.
    pub fn finish_fetch(&mut self, doc: &Document) {
        self.fetched(doc, true);
    }

    fn fetched(&mut self, doc: &Document, wait: bool) -> bool {
        let mut got = Vec::new();
        self.fetch.coming.retain(|rx| {
            let read = if wait { rx.recv().map_err(|_| mpsc::TryRecvError::Disconnected) } else { rx.try_recv() };
            match read {
                Ok(all) => got.extend(all),
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            false
        });
        let any = !got.is_empty();
        for (f, sound) in got {
            self.fetch.asked.remove(&f.id);
            match sound {
                Ok(s) => self.pool.put(f.id, s),
                Err(e) => self.trouble = Some(format!("cannot read {}: {e}", f.name)),
            }
        }
        if any {
            self.recompile(doc);
        }
        any
    }
}

/// Where an instrument goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Where {
    /// Into this multisampler.
    Module(ModuleId),
    /// It becomes the sound of this track, or of a new one.
    Track(Option<TrackId>),
    /// Into a new multisampler at this place of a track's patch.
    Canvas(TrackId, (f32, f32)),
}

/// File extensions for a file dialog, in small and in capital letters.
pub fn both(lists: &[&[&'static str]]) -> Vec<&'static str> {
    let all = || lists.iter().flat_map(|l| l.iter().copied());
    let big = |x: &str| {
        ["WAV", "FLAC", "OGG", "AIF", "AIFF", "MID", "MIDI", "SFZ"].into_iter().find(|b| b.eq_ignore_ascii_case(x))
    };
    all().chain(all().filter_map(big)).collect()
}

fn name_of(p: &Path) -> String {
    p.file_stem().map_or_else(|| "instrument".into(), |n| n.to_string_lossy().into_owned())
}

impl App {
    /// Is `m` a multisampler?
    pub fn is_multi(&self, m: ModuleId) -> bool {
        self.history.doc().modules.get(&m).is_some_and(|m| m.kind == MULTI)
    }

    /// Asks for an SFZ file, or recordings, to play on multisampler `module`.
    pub fn pick_recordings(&mut self, module: ModuleId) {
        let dialog = places::Dialog::new()
            .set_title("Load an SFZ file, or all the recordings of an instrument")
            .add_filter("SFZ instruments, audio", &both(&[&["sfz"], &sat_disk::SOUND_FILES]));
        let Some(paths) = dialog.pick_files().filter(|p| !p.is_empty()) else { return };
        self.load_instrument(paths, Where::Module(module));
    }

    /// Loads the instrument in `paths` (an SFZ file, a folder, or recordings
    /// named after their notes) beside playback, to go to `to`.
    pub fn load_instrument(&mut self, paths: Vec<PathBuf>, to: Where) {
        use sat_disk::instrument as disk;
        let Some(first) = paths.iter().find(|p| disk::is_instrument(p)).or(paths.first()).cloned() else { return };
        let name = name_of(&first);
        self.jobs.add(format!("loading {name}"), jobs::For::Instrument(to), move |p| {
            let step = |done: f32| {
                p.set(done as f64);
                !p.cancelled()
            };
            let read = if disk::is_instrument(&first) {
                disk::load(&first, &step)
            } else {
                // the folder they are in names them
                let name = first.parent().map_or(name.clone(), name_of);
                disk::from_files(&name, paths, &step)
            };
            read.map(|x| jobs::Done::Instrument(Box::new(x))).map_err(|e| format!("cannot load {name}: {e}"))
        });
    }

    /// An instrument dropped on the window: into the picked multisampler, or
    /// onto the selected track.
    pub fn drop_instrument(&mut self, path: &Path) {
        let multi = self.grid.selected.filter(|m| matches!(self.view, MainView::Grid(_)) && self.is_multi(*m));
        let to = multi.map_or(Where::Track(self.instrument_track()), Where::Module);
        self.load_instrument(vec![path.into()], to);
    }

    /// Makes an instrument of a folder in the browser.
    pub fn play_folder(&mut self, path: &Path) {
        self.drop_instrument(path);
    }

    /// Puts a loaded instrument where it goes, and tells what was left out.
    pub fn place_instrument(&mut self, x: sat_disk::instrument::Loaded, to: Where) {
        let (name, knobs, notes) = (x.name.clone(), x.knobs.clone(), x.notes.join("; "));
        let n = x.sounds.len();
        let (files, zones) = x.into_pool(&mut self.playback.pool);
        let x = map::Instrument { name: name.clone(), files, map: zones, knobs };
        let doc = self.history.doc();
        let there = match to {
            Where::Module(m) => doc.modules.get(&m).is_some_and(|m| m.kind == MULTI),
            Where::Track(Some(t)) | Where::Canvas(t, _) => doc.tracks.contains_key(&t),
            Where::Track(None) => true,
        };
        match to {
            // what it was for has gone meanwhile
            _ if !there => return self.say(format!("{name} has nowhere to go: its track or module is gone")),
            Where::Module(m) => {
                let ops = map::load(doc, m, x);
                self.edit("load instrument", ops);
                self.grid.selected = Some(m);
                self.grid.recording = None;
            }
            Where::Canvas(t, at) => {
                let Some(zone) = doc.tracks[&t].instrument_zone else { return };
                let (id, op) = sat_modules::add_module(doc, zone, MULTI, at);
                let mut ops = vec![op];
                ops.extend(map::load(doc, id, x));
                sat_modules::instrument::plug_in(doc, &mut ops);
                self.edit("load instrument", ops);
                self.grid.selected = Some(id);
            }
            Where::Track(Some(t)) => {
                let ops = sat_modules::library::play_recorded(doc, t, x);
                self.edit("load instrument", ops);
                self.select_track(t);
            }
            Where::Track(None) => {
                let near = self.arrange.selected_track;
                let label = name.clone();
                self.add_track_with(TrackKind::Track, near, |doc, t| {
                    let mut ops = vec![Op::RenameTrack { id: t, name: label }];
                    ops.extend(sat_modules::library::play_recorded(doc, t, x));
                    ops
                });
            }
        }
        self.follow_added();
        let more = if notes.is_empty() { String::new() } else { format!(" ({notes})") };
        self.say(format!("{name}: {n} recordings{more}"));
    }

    /// Adds `file` to the recordings of multisampler `module`, for the note in
    /// its name or else the one heard in it.
    pub fn add_recording(&mut self, module: ModuleId, file: AudioFile) {
        let heard = || self.playback.pool.get(file.id).and_then(|s| sat_disk::instrument::heard(s));
        let root = map::named(&file.name).or_else(|| heard().map(|h| h.round().clamp(0.0, 127.0) as u8));
        let doc = self.history.doc();
        let Some(m) = doc.modules.get(&module) else { return };
        let (zones, i) = map::add(&m.map, file.id, root.unwrap_or(60));
        let mut ops = Vec::new();
        if !doc.audio.contains_key(&file.id) {
            ops.push(Op::AddAudio { file: file.clone() });
        }
        ops.push(Op::SetModuleMap { module, map: zones });
        self.edit("add recording", ops);
        self.grid.selected = Some(module);
        self.grid.recording = Some((module, i));
        let note = sat_modules::spec::note_name(root.unwrap_or(60));
        self.say(match root {
            Some(_) => format!("{} plays {note}", file.name),
            None => format!("no note could be told from {}: it is at {note}, change that below the map", file.name),
        });
    }

    fn zones(&self, module: ModuleId) -> Vector<KeyZone> {
        self.history.doc().modules.get(&module).map(|m| (*m.map).clone()).unwrap_or_default()
    }

    /// The recording picked on `module`'s map, if it is still there.
    fn picked_recording(&self, module: ModuleId) -> Option<usize> {
        let there = self.history.doc().modules.get(&module)?.map.len();
        self.grid.recording.filter(|(m, i)| *m == module && *i < there).map(|(_, i)| i)
    }

    /// A press on the map of `module` in `rect`: picks a recording and lets
    /// it be heard, and takes hold of it or an edge.
    pub fn press_recording(&mut self, module: ModuleId, rect: Rect, pt: Point) {
        let zones = self.zones(module);
        let Some((zone, part)) = keymap::press(&zones, rect, pt, self.picked_recording(module)) else {
            self.grid.recording = None;
            return;
        };
        self.grid.recording = Some((module, zone));
        if part == Part::All
            && let Some(s) = self.playback.pool.get(zones[zone].audio).cloned()
        {
            let to = (s.rate as f64 * 2.5) as usize;
            self.playback.send(Command::Preview(Some(Box::new(Preview::new(s, 0, to, 0.7)))));
        }
        self.hold_recording(module, zone, part, rect, pt, zones);
    }

    fn hold_recording(
        &mut self,
        module: ModuleId,
        zone: usize,
        part: Part,
        rect: Rect,
        from: Point,
        start: Vector<KeyZone>,
    ) {
        self.history.begin_gesture("recording");
        self.grid_drag = Some(PatchDrag::Recording { module, zone, part, rect, from, start });
    }

    /// A press on the values of `module`'s picked recording.
    pub fn press_recording_value(&mut self, module: ModuleId, pt: Point, double: bool) {
        use sat_ui::face::Ctl;
        let Some(zone) = self.picked_recording(module) else { return };
        let row = self.grid_layout.as_ref().and_then(|l| l.card(module));
        let Some(rect) = row.and_then(|c| c.face.iter().find(|k| k.ctl == Ctl::Recording)).map(|k| k.rect) else {
            return;
        };
        let (zones, value) = (self.zones(module), keymap::value_at(rect, pt));
        if double {
            return self.set_zones("recording", module, keymap::reset(&zones, zone, value));
        }
        self.hold_recording(module, zone, Part::Value(value), rect, pt, zones);
    }

    fn set_zones(&mut self, label: &str, module: ModuleId, zones: Vector<KeyZone>) {
        if self.zones(module) != zones {
            self.edit(label, vec![Op::SetModuleMap { module, map: zones }]);
        }
    }

    /// Moves `part` of recording `zone` from and to a place on the canvas.
    pub fn drag_recording(
        &mut self,
        module: ModuleId,
        zone: usize,
        part: Part,
        rect: Rect,
        (from, to): (Point, Point),
        start: &Vector<KeyZone>,
    ) {
        let fine = if self.mods.shift_key() { 0.1 } else { 1.0 };
        self.set_zones("recording", module, keymap::dragged(start, rect, zone, part, from, to, fine));
    }

    /// Removes the picked recording of the selected module; false if none is.
    pub fn remove_recording(&mut self) -> bool {
        let Some((m, i)) = self.grid.selected.and_then(|m| Some((m, self.picked_recording(m)?))) else { return false };
        self.recording_act(Act::Delete, m, i);
        true
    }

    /// The map under `pt` and its module.
    fn map_at(&self, pt: Point) -> Option<(ModuleId, Rect, Point)> {
        use sat_ui::face::{Ctl, Graph};
        let l = self.grid_layout.as_ref()?;
        let PatchHit::Graph(id) = l.hit(pt) else { return None };
        let k = l.card(id)?.face.iter().find(|k| k.ctl == Ctl::Graph(Graph::Map))?;
        Some((id, k.rect, l.to_world(pt)))
    }

    /// The pointer over an edge of the picked recording.
    pub fn recording_cursor(&self) -> Option<CursorIcon> {
        use map::Edge;
        let of = |e| if matches!(e, Edge::Low | Edge::High) { CursorIcon::EwResize } else { CursorIcon::NsResize };
        if let Some(PatchDrag::Recording { part, .. }) = &self.grid_drag {
            return if let Part::Edge(e) = part { Some(of(*e)) } else { None };
        }
        if !matches!(self.view, MainView::Grid(_)) {
            return None;
        }
        let (m, rect, pt) = self.map_at(self.cursor)?;
        keymap::edge_at(&self.history.doc().modules.get(&m)?.map, rect, pt, self.picked_recording(m)?).map(of)
    }

    /// The menu of the recording right-clicked on a map, which it picks.
    pub(super) fn recording_menu(&mut self, pt: Point) -> Option<(Vec<ctx::Row>, Target)> {
        let (m, rect, at) = self.map_at(pt)?;
        let zones = self.zones(m);
        let picked = self.picked_recording(m);
        // the picked one stays, if it is there
        let same = |i: &usize| {
            let (z, o) = keymap::press(&zones, rect, at, None).map(|(j, _)| (&zones[*i], &zones[j]))?;
            ((z.keys, z.vels, z.tail) == (o.keys, o.vels, o.tail)).then_some(*i)
        };
        let i = picked.as_ref().and_then(same).or_else(|| Some(keymap::press(&zones, rect, at, None)?.0))?;
        self.grid.selected = Some(m);
        self.grid.recording = Some((m, i));
        let z = &zones[i];
        let when = if z.tail { "play it when a key is hit" } else { "play it when a key is let go" };
        let long = if z.once { "stop it when the key is let go" } else { "always play it to its end" };
        let mut rows = vec![ctx::item(when, "", Act::Pick(0))];
        if !z.tail {
            rows.push(ctx::item(long, "", Act::Pick(1)));
        }
        if !z.tail {
            // recordings of one choke group cut each other off
            rows.push(ctx::Row::Line);
            let last = zones.iter().map(|z| z.choke).max().unwrap_or(0).max(3).saturating_add(1);
            rows.extend((0..=last).map(|n| {
                let tick = if z.choke == n { " \u{2713}" } else { "" };
                let name = if n == 0 { "no choke group".into() } else { format!("choke group {n}") };
                ctx::item(name + tick, "", Act::Pick(CHOKE + n as u16))
            }));
        }
        rows.push(ctx::Row::Line);
        rows.push(ctx::item("remove this recording", "delete", Act::Delete));
        Some((rows, Target::Recording(m, i)))
    }

    /// Does what that menu says.
    pub fn recording_act(&mut self, act: Act, module: ModuleId, i: usize) {
        let mut zones = self.zones(module);
        let Some(z) = zones.get_mut(i) else { return };
        match act {
            Act::Pick(0) => z.tail = !z.tail,
            Act::Pick(1) => z.once = !z.once,
            Act::Pick(n) if n >= CHOKE => z.choke = (n - CHOKE) as u8,
            Act::Delete => {
                zones.remove(i);
                self.grid.recording = None;
            }
            _ => return,
        }
        self.set_zones(if act == Act::Delete { "remove recording" } else { "recording" }, module, zones);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_ui::browser::Item;
    use sat_ui::face::{Ctl, Graph};

    fn app() -> App {
        let mut app =
            App::new(Document::new(1), Project::new(None, "recordings".into(), 0), None, sat_disk::Pool::new());
        app.add_track_with(TrackKind::Track, None, |_, _| Vec::new());
        app.lay_out(1800.0, 1100.0);
        app
    }

    fn multi(app: &App) -> sat_doc::Module {
        app.history.doc().modules.values().find(|m| m.kind == MULTI).expect("a multisampler").clone()
    }

    fn show(app: &mut App) -> ModuleId {
        let m = multi(app);
        app.show_grid(m.zone);
        app.lay_out(1800.0, 1100.0);
        m.id
    }

    /// The place on screen `across` and `up` a part of `m`'s face, 0–1.
    fn on(app: &App, m: ModuleId, ctl: Ctl, across: f64, up: f64) -> Point {
        let l = app.grid_layout.as_ref().unwrap();
        let r = l.card(m).unwrap().face.iter().find(|k| k.ctl == ctl).unwrap().rect;
        l.to_view(Point::new(r.x0 + r.width() * across, r.y1 - r.height() * up))
    }

    fn drag(app: &mut App, from: Point, to: Point) {
        app.cursor = from;
        app.last_click = None;
        app.press();
        app.cursor = to;
        app.grid_drag_to();
        if let Some(d) = app.grid_drag.take() {
            app.end_grid_drag(d);
        }
        app.lay_out(1800.0, 1100.0);
    }

    fn library(name: &str) -> Item {
        Item::Sound(sat_modules::library::SOUNDS.iter().position(|s| s.name == name).unwrap())
    }

    #[test]
    fn a_recorded_sound_is_read_beside_playback_and_stays_through_undo() {
        let mut app = app();
        app.add_new(&library("harp"));
        let m = multi(&app);
        assert_eq!(m.name, "harp");
        assert!(app.playback.fetch.busy() && app.playback.pool.get(m.map[0].audio).is_none());
        // what is rendered from here has all its sounds
        let (doc, sounds, ..) = app.render_copy();
        assert!(!app.playback.fetch.busy());
        assert!(m.map.iter().all(|z| sounds.contains_key(&z.audio) && doc.audio.contains_key(&z.audio)));
        app.undo(false);
        assert!(app.history.doc().modules.values().all(|m| m.kind != MULTI));
        app.undo(true);
        assert!(!app.playback.fetch.busy(), "still there");
        // the browser does not list its recordings as the project's own
        let view = sat_ui::browser::BrowserView { query: "harp".into(), ..Default::default() };
        let rows = sat_ui::browser::rows(&view, app.history.doc());
        assert!(rows.iter().all(|r| !matches!(r.item, Some(Item::InProject(_)))));
    }

    #[test]
    fn a_folder_of_recordings_becomes_an_instrument_to_edit() {
        let dir = std::env::temp_dir().join(format!("sat-recordings-{}", std::process::id())).join("my bells");
        std::fs::create_dir_all(&dir).unwrap();
        let tone: Vec<f32> = (0..9000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        for n in ["bell C4", "bell C5"] {
            let s = sat_disk::Sample { rate: 44_100.0, l: tone.clone(), r: tone.clone() };
            sat_disk::encode(&dir.join(format!("{n}.wav")), &s).unwrap();
        }
        let mut app = app();
        app.load_instrument(vec![dir.clone()], Where::Track(None));
        app.jobs.settle();
        assert!(app.take_jobs());
        let m = show(&mut app);
        assert_eq!((multi(&app).name.as_str(), multi(&app).map.len()), ("my bells", 2));
        assert_eq!(multi(&app).map[0].keys, (48, 66));

        // press a recording: it is picked; drag its upper edge
        let map = Ctl::Graph(Graph::Map);
        let (first, count) = (48.0, 48.0);
        let at = |key: f64| (key - first) / count;
        let p = on(&app, m, map, at(55.0), 0.5);
        drag(&mut app, p, p);
        assert_eq!(app.grid.recording, Some((m, 0)));
        let (a, b) = (on(&app, m, map, at(67.0) - 0.002, 0.5), on(&app, m, map, at(63.0), 0.5));
        drag(&mut app, a, b);
        let z = multi(&app).map;
        assert_eq!((z[0].keys, z[1].keys), ((48, 62), (63, 84)), "the other follows");
        // one step to undo
        app.undo(false);
        assert_eq!(multi(&app).map[0].keys, (48, 66));
        // its gain, and back with a double click
        let p = on(&app, m, Ctl::Recording, 0.6, 0.5);
        drag(&mut app, p, Point::new(p.x, p.y - 20.0));
        assert_eq!(multi(&app).map[0].gain_db, 2.0);
        app.press_recording_value(m, app.grid_layout.as_ref().unwrap().to_world(p), true);
        assert_eq!(multi(&app).map[0].gain_db, 0.0);

        // another recording goes in by its name
        let file = app.playback.pool.import(&dir.join("bell C4.wav")).unwrap();
        app.add_recording(m, AudioFile { name: "bell F4".into(), ..file });
        let z = multi(&app).map;
        assert_eq!((z[2].root, z[2].keys, z[0].keys), (65, (63, 68), (48, 62)));
        // the right-click menu; delete removes the recording, then the module
        let p = on(&app, m, map, at(65.0), 0.5);
        app.lay_out(1800.0, 1100.0);
        let (_, target) = app.recording_menu(p).unwrap();
        assert!(matches!(target, Target::Recording(x, 2) if x == m));
        app.recording_act(Act::Pick(CHOKE + 2), m, 2);
        assert_eq!(multi(&app).map[2].choke, 2);
        app.recording_act(Act::Pick(0), m, 2);
        assert!(multi(&app).map[2].tail);
        app.grid_key(&Key::Named(NamedKey::Delete));
        assert_eq!(multi(&app).map.len(), 2);
        app.grid_key(&Key::Named(NamedKey::Delete));
        assert!(!app.history.doc().modules.contains_key(&m));
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}
