//! What the browser does: trying a thing out, keeping it or putting it
//! back, adding it, and dragging it into the song or the patch.
//!
//! Picking a sound puts it on the selected track at once, as one step of
//! the edit history. While nothing else has been edited since, "put back"
//! is an undo of that step; keeping it just forgets that it was a try.

use std::sync::mpsc;

use sat_engine::{Preview, Sample};
use sat_modules::instrument::{MULTI, SAMPLER, takes_sound};

use crate::recordings::Where;
use sat_modules::library::{self, PATTERNS, SETTINGS, SOUNDS};
use sat_ui::browser::{self, BrowserHit, DragItem, Folder, Item};
use sat_ui::demo_sounds;

use super::*;

/// Sounds up to this long go into a sampler, longer ones onto the timeline.
const SHORT: f64 = 2.0;
/// The most of a file that is played when it is picked.
const HEAR: f64 = 12.0;

/// Something put on a track to hear it there.
struct Trial {
    track: Option<TrackId>,
    /// The history's version right after: any other edit and it stays.
    version: u64,
}

/// Notes being played on a track while the song is stopped (or over it).
struct Phrase {
    track: TrackId,
    /// When, from `from`; the pitch; its velocity, 0 to let go. In order.
    events: Vec<(Duration, u8, f32)>,
    next: usize,
    from: Instant,
    /// The keys down.
    held: Vec<u8>,
}

/// The browser's doings.
#[derive(Default)]
pub(super) struct Browse {
    trial: Option<Trial>,
    phrase: Option<Phrase>,
    /// What was pressed, where, to drag it from there.
    pub(super) drag: Option<(Item, Point)>,
    /// The user's folders of samples.
    pub(super) folders: Vec<PathBuf>,
    /// Folders being read.
    scans: Vec<mpsc::Receiver<Folder>>,
    /// The file last read, so that hearing it again is instant.
    file: Option<(PathBuf, Arc<Sample>)>,
}

impl Browse {
    /// With the user's folders of samples, still to be read.
    pub(super) fn new(folders: Vec<PathBuf>) -> Browse {
        Browse { folders, ..Browse::default() }
    }
}

/// Where a dragged item lands.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// On a track.
    Track(TrackId),
    /// On a new track.
    NewTrack,
    /// In the song, where imports go.
    Song,
    /// In a scene's slot.
    Slot(TrackId, sat_doc::SceneId),
    /// At a time on a track.
    Time(TrackId, Ticks),
    /// On the patch canvas, at a module position of a zone.
    Canvas(TrackId, (f32, f32)),
    /// On a module.
    Module(ModuleId),
}

impl App {
    /// The track a recorded instrument can become the sound of.
    pub(super) fn instrument_track(&self) -> Option<TrackId> {
        self.browse_track().filter(|t| self.takes(*t, &Item::Recorded(PathBuf::new())))
    }

    /// The track the browser adds to: the patch's, else the selected one.
    fn browse_track(&self) -> Option<TrackId> {
        let shown = match self.view {
            MainView::Grid(z) => self.history.doc().zones.get(&z).map(|z| z.track),
            _ => None,
        };
        shown.or(self.arrange.selected_track).filter(|t| self.history.doc().tracks.contains_key(t))
    }

    /// Does the browser show?
    pub(super) fn browsing(&self) -> bool {
        self.dock.side_open(Side::Left)
    }

    /// The module of the patch showing that is selected.
    fn patch_module(&self) -> Option<&sat_doc::Module> {
        let MainView::Grid(z) = self.view else { return None };
        let doc = self.history.doc();
        let track = doc.zones.get(&z)?.track;
        let m = doc.modules.get(&self.grid.selected?)?;
        (doc.zones.get(&m.zone)?.track == track).then_some(m)
    }

    /// What is being tried is still the last thing done, and in view.
    fn tried(&self) -> bool {
        self.browse.trial.as_ref().is_some_and(|t| t.version == self.history.version())
    }

    /// Brings the browser up to date with the rest, before it is drawn.
    pub(super) fn browse_view(&mut self) {
        if self.browse.trial.is_some() {
            let track = self.browse_track();
            if !self.tried() {
                // edited since: it stays
                self.browse.trial = None;
            } else if !self.browsing() || self.browse.trial.as_ref().is_some_and(|t| t.track != track) {
                self.put_back();
            }
        }
        if !self.browsing() {
            return;
        }
        self.browser.trying = self.browse.trial.is_some();
        let doc = self.history.doc();
        self.browser.suits =
            browser::suits(doc, self.arrange.selected_track, self.arrange.selected_clip, self.patch_module());
        if let Some(item) = self.browser.item(doc) {
            self.browser.action = self.action(&item);
        }
    }

    /// Whether `t` can take `item` as it is.
    fn takes(&self, t: TrackId, item: &Item) -> bool {
        let doc = self.history.doc();
        let Some(track) = doc.tracks.get(&t) else { return false };
        // a track of audio clips has no instrument to change
        let audio = doc.clips_on(t).any(|c| c.audio.is_some());
        match item {
            _ if item.kind().is_some() => {
                let zone = patch::module_zone(item.kind().unwrap());
                patch::grid_kinds(doc, t).iter().any(|(k, _)| *k == zone)
            }
            Item::Preset(_) | Item::Sound(_) | Item::Pattern(_) | Item::Recorded(_) => {
                track.kind == TrackKind::Track && !audio
            }
            _ => track.kind == TrackKind::Track && !audio && self.sampler_on(t).is_some(),
        }
    }

    /// The module of `t` a sample goes into: the selected
    /// sampler, or the only one. `Some(None)` when nothing is on the
    /// track yet, so a sampler can be added.
    fn sampler_on(&self, t: TrackId) -> Option<Option<ModuleId>> {
        let doc = self.history.doc();
        let zone = doc.tracks.get(&t)?.instrument_zone?;
        if let Some(m) = self.patch_module().filter(|m| m.zone == zone && m.kind == SAMPLER) {
            return Some(Some(m.id));
        }
        let mut samplers = doc.modules_on(zone).filter(|m| m.kind == SAMPLER);
        match (samplers.next(), samplers.next()) {
            (Some(m), None) => Some(Some(m.id)),
            (None, _) if doc.modules_on(zone).next().is_none() => Some(None),
            _ => None,
        }
    }

    /// What the button for `item` says.
    fn action(&self, item: &Item) -> String {
        let doc = self.history.doc();
        if item.is_sample() && !self.is_short(item) {
            return "add to the song".into();
        }
        if let (Item::Setting(i), Some(m)) = (item, self.patch_module())
            && m.kind == SETTINGS[*i].kind
        {
            return "load".into();
        }
        match self.browse_track().filter(|t| self.takes(*t, item)) {
            Some(_) if matches!(item, Item::Pattern(_)) => "make a region".into(),
            Some(t) => {
                let name = if t == doc.master { "master" } else { &doc.tracks[&t].name };
                if name.chars().count() <= 18 { format!("add to {name}") } else { "add to the track".into() }
            }
            None => "add on a new track".into(),
        }
    }

    fn is_short(&self, item: &Item) -> bool {
        let secs = |frames: usize, rate: f64| frames as f64 / rate.max(1.0);
        match item {
            Item::Built(i) => !demo_sounds::SAMPLES[*i].1.contains(&"long"),
            Item::InProject(id) => {
                self.history.doc().audio.get(id).is_none_or(|a| secs(a.frames as usize, a.rate as f64) <= SHORT)
            }
            Item::File(p) => match &self.browse.file {
                Some((at, s)) if at == p => secs(s.frames(), s.rate as f64) <= SHORT,
                _ => true,
            },
            _ => true,
        }
    }

    /// A press in the browser.
    pub(super) fn press_browser(&mut self, pt: Point, double: bool) {
        let Some(l) = self.browser_layout.clone() else { return };
        self.browser.focus = true;
        match l.hit(&self.browser, pt) {
            BrowserHit::Search => self.browser.typing = true,
            BrowserHit::Clear => {
                self.browser.query.clear();
                self.browser.shut.clear();
                self.browser.like = None;
                self.browser.reveal = true;
            }
            BrowserHit::CloseAll => self.browser.close_all(),
            BrowserHit::Row(row, true) => self.browser.set_open(&row.key, row.open != Some(true)),
            BrowserHit::Row(row, false) => match row.item {
                None => {
                    self.browser.set_open(&row.key, row.open != Some(true));
                    self.pick(row.key, None);
                }
                Some(Item::AddFolder) => self.add_folder(),
                Some(Item::AddPlugin) => self.add_plugin_file(),
                Some(item) if double => self.keep(&item),
                Some(item) => {
                    self.browse.drag = Some((item.clone(), pt));
                    self.pick(row.key, Some(item));
                }
            },
            BrowserHit::Star => {
                if let Some(f) = &l.foot {
                    self.browser.star(&f.item);
                    self.prefs().save();
                }
            }
            BrowserHit::Like => {
                let item = l.foot.map(|f| f.item);
                self.browser.like = if self.browser.like.is_some() { None } else { item };
                self.browser.shut.clear();
                self.browser.query.clear();
                self.browser.scroll = 0.0;
            }
            BrowserHit::Keep => {
                if let Some(f) = l.foot {
                    self.keep(&f.item);
                }
            }
            BrowserHit::Back => self.put_back(),
            BrowserHit::Nothing => {}
        }
    }

    /// Makes row `key` the picked one, and tries what it holds.
    fn pick(&mut self, key: String, item: Option<Item>) {
        let again = self.browser.at.as_ref() == Some(&key);
        if !(again && self.tried()) {
            self.put_back();
        }
        self.browser.at = Some(key);
        self.stop_browsed();
        if let Some(item) = item {
            self.try_item(&item);
        }
    }

    /// Lets the user hear `item` where it would go.
    fn try_item(&mut self, item: &Item) {
        let track = self.browse_track();
        // not while recording: a take must stay as it is
        let free = self.rec.is_none();
        match item {
            Item::Sound(i) => {
                let Some(t) = track.filter(|t| self.takes(*t, item)) else { return };
                if free && !self.tried() {
                    let ops = SOUNDS[*i].ops(self.history.doc(), t);
                    self.try_edit("try sound", ops);
                }
                if !self.playback.playing {
                    self.play_clip(t);
                }
            }
            Item::Setting(i) => {
                if let Some(m) = self.patch_module().filter(|m| m.kind == SETTINGS[*i].kind).map(|m| m.id)
                    && free
                    && !self.tried()
                {
                    self.try_edit("try settings", SETTINGS[*i].load_ops(m));
                }
            }
            Item::Pattern(i) => {
                let Some(t) = track.filter(|t| self.takes(*t, item)) else { return };
                let doc = self.history.doc();
                let (notes, len) = PATTERNS[*i].notes(doc.key, sat_ui::song::bar_at(doc, Ticks::ZERO).1);
                self.play_phrase(t, notes, len);
            }
            _ if item.is_sample() => {
                if let Some(s) = self.sound_of(item) {
                    let to = (s.rate as f64 * HEAR) as usize;
                    self.playback.send(Command::Preview(Some(Box::new(Preview::new(s, 0, to, 0.7)))));
                }
            }
            _ => {}
        }
    }

    /// Edits as a try: one step that [`App::put_back`] takes back.
    fn try_edit(&mut self, label: &str, ops: Vec<Op>) {
        let before = self.history.version();
        self.edit(label, ops);
        if self.history.version() != before {
            self.browse.trial = Some(Trial { track: self.browse_track(), version: self.history.version() });
        }
    }

    /// Puts the track back as it was before the try, if nothing else has
    /// been done since.
    fn put_back(&mut self) {
        let undo = self.tried();
        self.browse.trial = None;
        self.browser.trying = false;
        self.stop_browsed();
        if undo {
            self.undo(false);
        }
    }

    /// The recording `item` stands for.
    fn sound_of(&mut self, item: &Item) -> Option<Arc<Sample>> {
        match item {
            Item::Built(i) => Some(Arc::new(demo_sounds::sample(*i))),
            Item::InProject(id) => self.playback.pool.get(*id).cloned(),
            Item::File(p) => {
                if let Some((at, s)) = &self.browse.file
                    && at == p
                {
                    return Some(s.clone());
                }
                match sat_disk::decode(p) {
                    Ok(s) => {
                        self.browser.heard = Some((p.clone(), sat_disk::overview(&s)));
                        let s = Arc::new(s);
                        self.browse.file = Some((p.clone(), s.clone()));
                        Some(s)
                    }
                    Err(e) => {
                        self.say(format!("cannot read {}: {e}", p.display()));
                        None
                    }
                }
            }
            _ => None,
        }
    }

    /// `item`'s recording as a sound of the project (still to be added to
    /// the document, unless it is there).
    fn file_of(&mut self, item: &Item) -> Option<sat_doc::AudioFile> {
        if let Item::InProject(id) = item {
            return self.history.doc().audio.get(id).cloned();
        }
        let sound = self.sound_of(item)?;
        let name = item.label(self.history.doc());
        Some(self.project_file(&name, &sound))
    }

    /// `sound` as a sound of the project called `name` (still to be added
    /// to the document, unless it is there).
    pub(super) fn project_file(&mut self, name: &str, sound: &Sample) -> sat_doc::AudioFile {
        // the same sound again is the one already there
        let mut there = self.history.doc().audio.values().filter(|a| a.name == name);
        if let Some(a) = there.find(|a| self.playback.pool.get(a.id).is_some_and(|s| s.l == sound.l && s.r == sound.r))
        {
            return a.clone();
        }
        self.playback.pool.add(name, sound.clone())
    }

    /// Plays what the selected clip of `t` plays, two bars at most.
    fn play_clip(&mut self, t: TrackId) {
        let doc = self.history.doc();
        let bars = Ticks(sat_ui::song::bar_at(doc, Ticks::ZERO).1.0 * 2);
        let clip = self.arrange.selected_clip.and_then(|c| doc.clips.get(&c)).filter(|c| c.track == t);
        let mut notes = clip.map_or_else(Vec::new, |c| sat_modules::clip_notes(doc, c.id));
        // a clip that starts late is heard from its first note
        let first = notes.first().map_or(Ticks::ZERO, |n| n.start);
        for n in &mut notes {
            n.start -= first;
        }
        notes.retain(|n| n.start < bars);
        if notes.is_empty() {
            let s = PATTERNS.iter().find(|p| p.name == "rolling arp").unwrap_or(&PATTERNS[0]);
            notes = s.notes(doc.key, Ticks(bars.0 / 2)).0;
            notes.retain(|n| n.start < bars);
        }
        self.play_phrase(t, notes, bars);
    }

    /// Plays `notes` once on `t`'s instrument; over a playing song, from
    /// where the song is in a phrase `len` long.
    fn play_phrase(&mut self, t: TrackId, notes: Vec<Note>, len: Ticks) {
        self.stop_browsed();
        let secs = 60.0 / self.bpm().max(1.0) / sat_doc::sat_time::PPQ as f64;
        let at = |t: Ticks| Duration::from_secs_f64(t.0.max(0) as f64 * secs);
        let mut events: Vec<(Duration, u8, f32)> = Vec::new();
        for n in &notes {
            events.push((at(n.start), n.pitch, n.velocity.max(0.01)));
            // let go just before the next note on the same key
            events.push((at(n.start + n.len).saturating_sub(Duration::from_millis(4)), n.pitch, 0.0));
        }
        events.sort_by_key(|e| e.0);
        let into = if self.playback.playing {
            at(Ticks(self.playback.playhead().0.rem_euclid(len.0.max(1))))
        } else {
            Duration::ZERO
        };
        let next = events.partition_point(|e| e.0 < into);
        let now = Instant::now();
        let from = now.checked_sub(into).unwrap_or(now);
        self.browse.phrase = Some(Phrase { track: t, events, next, from, held: Vec::new() });
        self.browse_tick();
    }

    /// Stops what the browser plays.
    pub(super) fn stop_browsed(&mut self) {
        if let Some(p) = self.browse.phrase.take() {
            for pitch in p.held {
                if let Some(c) = self.playback.compiled.live(p.track, pitch, 0.0, false) {
                    self.playback.send(c);
                }
            }
        }
        self.playback.send(Command::Preview(None));
    }

    /// Plays the phrase's notes that are due and takes in folders that have
    /// been read. Returns when to look again.
    pub(super) fn browse_tick(&mut self) -> Option<Instant> {
        let mut read = Vec::new();
        self.browse.scans.retain(|rx| match rx.try_recv() {
            Ok(f) => {
                read.push(f);
                false
            }
            Err(e) => e == mpsc::TryRecvError::Empty,
        });
        if !read.is_empty() {
            for f in read.into_iter().filter(|f| self.browse.folders.contains(&f.path)) {
                match self.browser.folders.iter_mut().find(|x| x.path == f.path) {
                    Some(x) => *x = f,
                    None => self.browser.folders.push(f),
                }
            }
            if let Some(g) = &self.gfx {
                g.window.request_redraw();
            }
        }
        let scan = (!self.browse.scans.is_empty()).then(|| Instant::now() + Duration::from_millis(100));
        let mut due = None;
        if let Some(mut p) = self.browse.phrase.take() {
            let now = Instant::now();
            while let Some((at, pitch, vel)) = p.events.get(p.next).copied().filter(|e| p.from + e.0 <= now) {
                let _ = at;
                p.next += 1;
                let on = vel > 0.0;
                if !on && !p.held.contains(&pitch) {
                    continue;
                }
                p.held.retain(|x| *x != pitch);
                if on {
                    p.held.push(pitch);
                }
                if let Some(c) = self.playback.compiled.live(p.track, pitch, vel, on) {
                    self.playback.send(c);
                }
            }
            due = p.events.get(p.next).map(|e| p.from + e.0);
            if due.is_some() {
                self.browse.phrase = Some(p);
            }
        }
        due.into_iter().chain(scan).min()
    }

    /// Adds `item`, or keeps it if it is being tried.
    fn keep(&mut self, item: &Item) {
        if self.tried() && self.browser.item(self.history.doc()).as_ref() == Some(item) {
            self.browse.trial = None;
            return;
        }
        self.stop_browsed();
        if let (Item::Setting(i), Some(m)) = (item, self.patch_module())
            && m.kind == SETTINGS[*i].kind
        {
            let id = m.id;
            return self.edit("load settings", SETTINGS[*i].load_ops(id));
        }
        let place = match self.browse_track().filter(|t| self.takes(*t, item)) {
            _ if item.is_sample() && !self.is_short(item) => Place::Song,
            Some(t) => Place::Track(t),
            None => Place::NewTrack,
        };
        self.add_item(item, place);
    }

    /// Adds `item` on a new track.
    #[cfg(test)]
    pub(super) fn add_new(&mut self, item: &Item) {
        self.add_item(item, Place::NewTrack);
    }

    /// Adds `item` at `place`.
    fn add_item(&mut self, item: &Item, place: Place) {
        if item.is_sample() {
            self.add_sample(item, place);
            return self.follow_added();
        }
        let doc = self.history.doc();
        let track = match &place {
            Place::Track(t) | Place::Slot(t, _) | Place::Time(t, _) | Place::Canvas(t, _) => Some(*t),
            Place::Module(m) => doc.modules.get(m).and_then(|m| doc.zones.get(&m.zone)).map(|z| z.track),
            Place::NewTrack | Place::Song => None,
        };
        let near = self.arrange.selected_track;
        let track = track.filter(|t| self.takes(*t, item));
        match item {
            Item::Recorded(path) => {
                let to = match place {
                    Place::Module(m) if self.is_multi(m) => Where::Module(m),
                    Place::Canvas(t, at) => Where::Canvas(t, at),
                    _ => Where::Track(track),
                };
                return self.load_instrument(vec![path.clone()], to);
            }
            Item::Preset(name) => {
                let Some(n) = self.presets.iter().position(|p| p.name == *name) else { return };
                if track.is_none() {
                    self.add_track_after(TrackKind::Track, near);
                }
                if let Some(t) = track.or(self.arrange.selected_track) {
                    self.add_preset(n, t);
                }
            }
            Item::Sound(i) => {
                let s = &SOUNDS[*i];
                match track {
                    Some(t) => {
                        let ops = s.ops(self.history.doc(), t);
                        self.edit("add sound", ops);
                        self.select_track(t);
                    }
                    None => self.add_track_with(TrackKind::Track, near, |doc, t| {
                        let mut ops = vec![Op::RenameTrack { id: t, name: s.name.into() }];
                        ops.extend(s.ops(doc, t));
                        ops
                    }),
                }
            }
            Item::Pattern(i) => {
                let mut made = None;
                match track {
                    Some(t) => {
                        if let Some((clip, ops)) = pattern_ops(doc, *i, t, &place) {
                            made = Some(clip);
                            self.edit("add pattern", ops);
                        }
                    }
                    None => self.add_track_with(TrackKind::Track, near, |doc, t| {
                        let Some((clip, ops)) = pattern_ops(doc, *i, t, &place) else { return Vec::new() };
                        made = Some(clip);
                        ops
                    }),
                }
                if let Some(c) = made {
                    self.select_clip(c);
                    let doc = self.history.doc();
                    let slot = doc.slots.iter().find(|(_, x)| **x == c).map(|((s, _), _)| *s);
                    if let Some(s) = doc.scenes.iter().find(|s| Some(s.id) == slot) {
                        let msg = format!("{} is in {}", PATTERNS[*i].name, s.name);
                        self.say(msg);
                    }
                }
            }
            _ => return self.add_kind(item, track, place),
        }
        self.follow_added();
    }

    /// A patch on screen goes to the track something was added to.
    pub(super) fn follow_added(&mut self) {
        if matches!(self.view, MainView::Grid(_))
            && self.browse_track() != self.arrange.selected_track
            && let Some(t) = self.arrange.selected_track
        {
            self.select_track(t);
        }
        self.update_title();
    }

    /// Adds a module, or one with ready-made settings, and shows it in the
    /// patch.
    fn add_kind(&mut self, item: &Item, track: Option<TrackId>, place: Place) {
        let Some(kind) = item.kind() else { return };
        let setting = if let Item::Setting(i) = item { Some(*i) } else { None };
        let doc = self.history.doc();
        // dropped on a module of its kind, settings load into it
        if let (Place::Module(m), Some(s)) = (&place, setting)
            && doc.modules.get(m).is_some_and(|m| m.kind == kind)
        {
            let ops = SETTINGS[s].load_ops(*m);
            self.grid.selected = Some(*m);
            return self.edit("load settings", ops);
        }
        let plug = if let Item::Plugin(p) = item { Some(p.clone()) } else { None };
        // an instrument takes another's place, and an effect an empty one's
        if let (Place::Module(m), Some(p)) = (&place, &plug)
            && self.swaps(*m, kind)
        {
            let m = *m;
            self.grid.selected = Some(m);
            self.edit("change plugin", hosting::plug_ops(m, p));
            return self.playback.hosts.pick(m);
        }
        let doc = self.history.doc();
        let (after, at) = match place {
            Place::Module(m) => (Some(m), None),
            Place::Canvas(_, pos) => (None, Some(pos)),
            Place::Track(t) if self.browse_track() == Some(t) => (self.patch_module().map(|m| m.id), None),
            _ => (None, None),
        };
        // in the patch an instrument goes beside the others
        let alone = !matches!(self.view, MainView::Grid(_));
        let free = at.is_none();
        let room = |doc: &Document, t: TrackId, id: ModuleId| match doc.tracks[&t].instrument_zone {
            Some(z) if hosting::plays(kind) => hosting::room_ops(doc, z, id, alone, free),
            _ => Vec::new(),
        };
        let mut made = None;
        match track {
            Some(t) => {
                if let Some((id, mut ops)) = module_ops(doc, t, kind, setting, after, at, |id| room(doc, t, id)) {
                    made = Some(id);
                    if let Some(p) = &plug {
                        ops.extend(hosting::plug_ops(id, p));
                    }
                    self.edit(if plug.is_some() { "add plugin" } else { "add module" }, ops);
                }
            }
            None => {
                let near = self.arrange.selected_track;
                self.add_track_with(TrackKind::Track, near, |doc, t| {
                    let Some((id, mut ops)) = module_ops(doc, t, kind, setting, None, None, |id| room(doc, t, id))
                    else {
                        return Vec::new();
                    };
                    if let Some(p) = &plug {
                        ops.extend(hosting::plug_ops(id, p));
                        ops.push(Op::RenameTrack { id: t, name: p.name.to_lowercase() });
                    }
                    made = Some(id);
                    ops
                });
            }
        }
        if let Some(id) = made.filter(|_| plug.is_some()) {
            self.playback.hosts.pick(id);
        }
        if let Some((z, pos)) = made.and_then(|m| self.history.doc().modules.get(&m)).map(|m| (m.zone, m.pos)) {
            // a patch already showing stays where it is scrolled to
            let track = self.history.doc().zones[&z].track;
            match self.view {
                MainView::Grid(g) if self.history.doc().zones.get(&g).is_some_and(|g| g.track == track) => {
                    self.view = MainView::Grid(z);
                }
                _ => self.show_grid(z),
            }
            self.grid.selected = made;
            self.grid.picked.clear();
            self.bring_into_view(pos);
        }
        self.update_title();
    }

    /// Does a plugin of `kind` dropped on `m` go in place of what is there?
    fn swaps(&self, m: ModuleId, kind: &str) -> bool {
        let there = self.history.doc().modules.get(&m).filter(|m| m.kind == kind);
        there.is_some_and(|m| hosting::plays(kind) || m.plugin.is_none())
    }

    /// Pans the patch so that the card at `pos` shows.
    fn bring_into_view(&mut self, pos: (f32, f32)) {
        let room = self.grid_layout.as_ref().map_or(self.shell.map(|s| s.arrange.size()), |l| Some(l.canvas.size()));
        let Some(room) = room.map(|r| r / self.grid.zoom()) else { return };
        let (x, y) = (patch::MARGIN + pos.0 as f64, patch::MARGIN + pos.1 as f64);
        let s = &mut self.grid.scroll;
        if x < s.x || x + patch::CARD_W + patch::MARGIN > s.x + room.width {
            s.x = (x - room.width / 2.0).max(0.0);
        }
        // tall cards may reach under the edge, their tops don't
        if y < s.y || y + 200.0 > s.y + room.height {
            s.y = (y - patch::MARGIN).max(0.0);
        }
    }

    /// Adds a recording: a short one into a sampler, a long one (or one
    /// dropped on the timeline) as an audio clip.
    fn add_sample(&mut self, item: &Item, place: Place) {
        let Some(file) = self.file_of(item) else { return };
        let doc = self.history.doc();
        let near = self.arrange.selected_track;
        match place {
            Place::Time(t, at) => return self.place_audio(file, Some(t), at),
            Place::Song => return self.place_audio(file, near, self.insert_point()),
            Place::Module(m) if doc.modules.get(&m).is_some_and(|m| takes_sound(&m.kind)) => {
                let zone = doc.modules[&m].zone;
                return self.load_file(Some(m), zone, file);
            }
            Place::Canvas(t, pos) => {
                let doc = self.history.doc();
                if let Some((id, mut ops)) = module_ops(doc, t, SAMPLER, None, None, Some(pos), |_| Vec::new()) {
                    let zone = doc.tracks[&t].instrument_zone;
                    if !doc.audio.contains_key(&file.id) {
                        ops.push(Op::AddAudio { file: file.clone() });
                    }
                    ops.push(Op::SetModuleAudio { module: id, audio: Some(file.id) });
                    self.edit("add sampler", ops);
                    self.grid.selected = Some(id);
                    if let Some(z) = zone {
                        self.view = MainView::Grid(z);
                    }
                }
                return;
            }
            _ => {}
        }
        let track = match place {
            Place::Track(t) | Place::Slot(t, _) => Some(t).filter(|t| self.takes(*t, item)),
            _ => None,
        };
        if let Some((t, m)) = track.and_then(|t| Some((t, self.sampler_on(t)?)))
            && let Some(zone) = self.history.doc().tracks[&t].instrument_zone
        {
            let msg = format!("{} is in {}'s sampler", file.name, self.history.doc().tracks[&t].name);
            self.load_file(m, zone, file);
            return self.say(msg);
        }
        self.add_track_with(TrackKind::Track, near, |doc, t| {
            let Some(zone) = doc.tracks[&t].instrument_zone else { return Vec::new() };
            let mut ops: Vec<Op> = doc.modules_on(zone).map(|m| Op::RemoveModule { id: m.id }).collect();
            ops.push(Op::RenameTrack { id: t, name: file.name.clone() });
            let (id, op) = sat_modules::add_module(doc, zone, SAMPLER, (0.0, 0.0));
            ops.push(op);
            if !doc.audio.contains_key(&file.id) {
                ops.push(Op::AddAudio { file: file.clone() });
            }
            ops.push(Op::SetModuleAudio { module: id, audio: Some(file.id) });
            sat_modules::instrument::plug_in(doc, &mut ops);
            ops
        });
    }

    /// Keys the browser takes when it has them; true if used. Typing goes
    /// into the search field, the arrows walk the tree either way.
    pub(super) fn browser_key(&mut self, key: &Key, ctrl: bool) -> bool {
        let typing = self.browser.typing;
        if !(typing || self.browser.focus) || !self.browsing() || self.mods.alt_key() {
            return false;
        }
        match key {
            Key::Named(k @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) => {
                let by = if *k == NamedKey::ArrowUp { -1 } else { 1 };
                let was = self.browser.at.clone();
                if let Some(row) = self.browser.step(self.history.doc(), by) {
                    self.browser.at = was;
                    self.pick(row.key, row.item);
                }
            }
            Key::Named(k @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) => {
                let was = self.browser.at.clone();
                if let Some(row) = self.browser.sideways(self.history.doc(), *k == NamedKey::ArrowRight) {
                    self.browser.at = was;
                    self.pick(row.key, row.item);
                }
            }
            Key::Named(NamedKey::Enter) => {
                self.browser.typing = false;
                let doc = self.history.doc();
                let picked = self.browser.picked(doc);
                // after a search, enter with nothing picked takes the first find
                let row = picked.or_else(|| if typing { self.browser.best(doc) } else { None });
                match row {
                    Some(r) if r.item == Some(Item::AddFolder) => self.add_folder(),
                    Some(r) if r.item == Some(Item::AddPlugin) => self.add_plugin_file(),
                    Some(r) => match r.item {
                        Some(item) => {
                            if self.browser.at.as_ref() != Some(&r.key) {
                                self.browser.at = Some(r.key);
                                self.browser.reveal = true;
                            }
                            self.keep(&item);
                        }
                        None => self.browser.set_open(&r.key, r.open != Some(true)),
                    },
                    None => return typing,
                }
            }
            Key::Named(NamedKey::Escape) => {
                if self.tried() {
                    self.put_back();
                } else if !self.browser.query.is_empty() || self.browser.like.is_some() {
                    self.browser.query.clear();
                    self.browser.shut.clear();
                    self.browser.like = None;
                    self.browser.reveal = true;
                } else {
                    self.browser.typing = false;
                    self.browser.focus = false;
                }
                self.stop_browsed();
            }
            Key::Named(NamedKey::Backspace) if typing => {
                self.browser.query.pop();
                self.searched();
            }
            Key::Named(NamedKey::Space) if typing => self.browser.query.push(' '),
            Key::Character(c) if typing && !ctrl => {
                self.browser.query.push_str(&c.to_lowercase());
                self.searched();
            }
            _ => return false,
        }
        true
    }

    /// The search changed: all it finds is open, from the top.
    fn searched(&mut self) {
        self.browser.scroll = 0.0;
        self.browser.shut.clear();
        self.browser.like = None;
        if !self.tried() {
            self.browser.at = None;
        }
    }

    /// Does holding `key` down repeat it?
    pub(super) fn browser_repeats(&self, key: &Key) -> bool {
        (self.browser.typing || self.browser.focus)
            && matches!(key, Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Backspace))
            && (self.browser.typing || !matches!(key, Key::Named(NamedKey::Backspace)))
    }

    /// The menu of a folder of samples right-clicked in the browser.
    pub(super) fn browser_menu(&self, pt: Point) -> Option<(Vec<ctx::Row>, Target)> {
        if !self.browsing() {
            return None;
        }
        let l = self.browser_layout.as_ref()?;
        let BrowserHit::Row(row, _) = l.hit(&self.browser, pt) else { return None };
        if row.key == browser::PLUGINS {
            return Some((vec![ctx::item("look for new plugins", "", Act::FindPlugins)], Target::Plugins));
        }
        // a folder of recordings, the key of which ends in its path
        let path = row.key.strip_prefix("samples>").filter(|_| row.item.is_none())?;
        let path = PathBuf::from(path.rsplit('>').next()?);
        if !path.is_dir() {
            return None;
        }
        let mut rows = vec![ctx::item("play it as one instrument", "", Act::PlayFolder)];
        if self.browse.folders.contains(&path) {
            rows.push(ctx::item("remove from the browser", "", Act::RemoveFolder));
        }
        Some((rows, Target::Folder(path)))
    }

    /// Takes a folder out of the browser (it stays on disk).
    pub(super) fn remove_folder(&mut self, path: &Path) {
        self.browse.folders.retain(|f| f != path);
        self.browser.folders.retain(|f| f.path != path);
        self.prefs().save();
    }

    /// Asks for a folder of samples to list.
    fn add_folder(&mut self) {
        let Some(path) = crate::places::Dialog::new().set_title("Add a folder of samples").pick_folder() else {
            return;
        };
        if !self.browse.folders.contains(&path) {
            self.browse.folders.push(path.clone());
            self.prefs().save();
        }
        self.browser.set_open(&format!("samples>{}", path.display()), true);
        self.scan(path);
    }

    /// Reads the user's folders of samples.
    pub(super) fn scan_folders(&mut self) {
        for f in self.browse.folders.clone() {
            self.scan(f);
        }
    }

    /// Reads one, beside the interface.
    fn scan(&mut self, path: PathBuf) {
        let (tx, rx) = mpsc::channel();
        self.browse.scans.push(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Folder::read(&path));
        });
    }

    /// The item being dragged, once it has moved.
    fn dragged(&self) -> Option<&Item> {
        let (item, from) = self.browse.drag.as_ref()?;
        ((self.cursor - *from).hypot() > 4.0).then_some(item)
    }

    /// The dragged item, to draw.
    pub(super) fn browser_ghost(&self) -> Option<DragItem> {
        let item = self.dragged()?;
        let target = self.browser_target(item).map(|(r, _)| r);
        Some(DragItem { label: item.label(self.history.doc()), at: self.cursor, target })
    }

    /// Drops the item being dragged, if one is.
    pub(super) fn drop_browser(&mut self) {
        let item = self.dragged().cloned();
        let place = item.as_ref().and_then(|x| self.browser_target(x));
        self.browse.drag = None;
        if let (Some(item), Some((_, place))) = (item, place) {
            self.put_back();
            self.add_item(&item, place);
        }
    }

    /// Where `item` would land under the pointer, and its outline.
    fn browser_target(&self, item: &Item) -> Option<(Rect, Place)> {
        let pt = self.cursor;
        let doc = self.history.doc();
        let sl = self.shell?;
        if sl.left.is_some_and(|r| r.contains(pt))
            || sl.topbar.contains(pt)
            || sl.status.contains(pt)
            || sl.panel.contains(pt)
        {
            return None;
        }
        if matches!(self.view, MainView::Grid(_)) {
            let l = self.grid_layout.as_ref()?;
            if !l.canvas.contains(pt) {
                return None;
            }
            let world = l.to_world(pt);
            let outline = |r: Rect| {
                let (a, b) = (l.to_view(r.origin()), l.to_view(Point::new(r.x1, r.y1)));
                Rect::from_points(a, b).intersect(l.canvas)
            };
            let on = l.cards.iter().rev().find(|c| c.rect.contains(world));
            if let Some(c) = on {
                let kind = &doc.modules.get(&c.module)?.kind;
                let ok = match item {
                    Item::Setting(i) if SETTINGS[*i].kind == kind => true,
                    Item::Plugin(p) if self.swaps(c.module, p.kind()) => true,
                    _ if item.is_sample() => takes_sound(kind),
                    Item::Recorded(_) => kind == MULTI,
                    _ => item.kind().is_some_and(|k| follows(doc, c.module, k)),
                };
                if ok {
                    return Some((outline(c.rect), Place::Module(c.module)));
                }
            }
            let zone = match item.kind() {
                Some(k) => patch::module_zone(k),
                None if item.is_sample() || matches!(item, Item::Recorded(_)) => ZoneKind::Instrument,
                // a sound, pattern or preset is for the whole track
                None => return self.takes(l.track, item).then_some((l.canvas, Place::Track(l.track))),
            };
            patch::grid_kinds(doc, l.track).into_iter().find(|(k, _)| *k == zone)?;
            let at = patch::to_pos(l.canvas, self.grid.scroll, world);
            let pos = (at.0.max(0.0), at.1.max(0.0));
            return Some((l.canvas, Place::Canvas(l.track, pos)));
        }
        let l = self.layout.as_ref()?;
        if !l.bounds.contains(pt) {
            return None;
        }
        let row = l.row_at(pt.y).filter(|r| r.kind == RowKind::Track);
        let below = l.rows.last().map_or(l.headers.y0, |r| r.y + r.h);
        if pt.y > below {
            return Some((Rect::new(l.bounds.x0, below, l.bounds.x1, l.bounds.y1), Place::NewTrack));
        }
        let row = row.filter(|_| pt.y >= l.headers.y0)?;
        let t = row.track;
        let whole = Rect::new(l.bounds.x0, row.y, l.bounds.x1, row.y + row.h - 1.0);
        if matches!(item, Item::Pattern(_)) && self.takes(t, item) {
            if l.launcher.is_some_and(|r| r.contains(pt)) {
                let i = l.scene_heads.iter().position(|(_, h)| (h.x0..h.x1).contains(&pt.x))?;
                return Some((l.slot_rect(row, i)?, Place::Slot(t, l.scene_heads[i].0)));
            }
            if l.timeline.contains(pt)
                && let Item::Pattern(i) = item
            {
                let at = sat_ui::song::snap_round(doc, l.tick_at(pt.x), self.arrange.snap).max(Ticks::ZERO);
                let len = Ticks(sat_ui::song::bar_at(doc, Ticks::ZERO).1.0 * PATTERNS[*i].bars);
                let r = Rect::new(l.x_of(at), row.y, l.x_of(at + len), row.y + row.h - 1.0);
                return Some((r.intersect(l.timeline), Place::Time(t, at)));
            }
        }
        if item.is_sample() && l.timeline.contains(pt) {
            let at = sat_ui::song::snap_round(doc, l.tick_at(pt.x), self.arrange.snap).max(Ticks::ZERO);
            let r = Rect::new(l.x_of(at), row.y, l.timeline.x1, row.y + row.h - 1.0);
            return Some((r.intersect(l.timeline), Place::Time(t, at)));
        }
        // a sample on the header of a track without a sampler makes a track of its own
        self.takes(t, item).then_some((whole, Place::Track(t)))
    }
}

/// Can a module of `kind` go behind `after`?
fn follows(doc: &Document, after: ModuleId, kind: &str) -> bool {
    let Some(m) = doc.modules.get(&after) else { return false };
    let same = doc.zones.get(&m.zone).is_some_and(|z| z.kind == patch::module_zone(kind));
    same && library::insert_after(doc, m, ModuleId::new(), kind).is_some()
}

/// Ops that add a module of `kind` to `t`, with ready-made settings if any:
/// wired in behind `after`, at `at`, or at the end of its zone. `room` has
/// the ops that make room for it.
#[allow(clippy::too_many_arguments)]
fn module_ops(
    doc: &Document,
    t: TrackId,
    kind: &str,
    setting: Option<usize>,
    after: Option<ModuleId>,
    at: Option<(f32, f32)>,
    room: impl FnOnce(ModuleId) -> Vec<Op>,
) -> Option<(ModuleId, Vec<Op>)> {
    let zone = patch::module_zone(kind);
    let (_, g) = patch::grid_kinds(doc, t).into_iter().find(|(k, _)| *k == zone)?;
    let after = after.filter(|a| follows(doc, *a, kind)).and_then(|a| doc.modules.get(&a));
    let (id, mut ops) = if let Some(a) = after {
        const GAP: f32 = 24.0;
        let x = a.pos.0 + patch::card_w(a) as f32 + GAP;
        let (id, op) = sat_modules::add_module(doc, g, kind, (x, a.pos.1));
        let mut ops = vec![op];
        // what is to the right makes room, if it is in the way
        let new = sat_doc::Module { id, zone: g, kind: kind.into(), ..a.clone() };
        let step = patch::card_w(&new) as f32 + GAP;
        let zones = patch::grid_kinds(doc, t);
        let all = zones.iter().flat_map(|(_, z)| doc.modules_on(*z));
        let right: Vec<_> = all.filter(|m| m.id != a.id && m.pos.0 >= x - GAP).collect();
        if right.iter().any(|m| m.pos.0 < x + step) {
            ops.extend(right.iter().map(|m| Op::MoveModule { id: m.id, pos: (m.pos.0 + step, m.pos.1) }));
        }
        ops.extend(library::insert_after(doc, a, id, kind)?);
        (id, ops)
    } else if zone == ZoneKind::Fx && at.is_none() {
        sat_modules::fx::insert(doc, g, kind)
    } else {
        let pos = at.unwrap_or_else(|| patch::free_pos(doc, g));
        let (id, op) = sat_modules::add_module(doc, g, kind, pos);
        (id, vec![op])
    };
    if let Some(s) = setting {
        ops.extend(SETTINGS[s].load_ops(id));
    }
    ops.extend(room(id));
    sat_modules::instrument::plug_in(doc, &mut ops);
    // one that wasn't dropped somewhere goes where its cables say
    if at.is_none() {
        patch::keep_tidy(doc, t, &mut ops);
    }
    Some((id, ops))
}

/// Ops that make pattern `i` a clip of `t`: in the slot or at the time it
/// was dropped, else in the first scene with room.
fn pattern_ops(doc: &Document, i: usize, t: TrackId, place: &Place) -> Option<(ClipId, Vec<Op>)> {
    let bar = sat_ui::song::bar_at(doc, Ticks::ZERO).1;
    let pos = patch::free_pos(doc, doc.tracks.get(&t)?.source_zone?);
    let (clip, mut ops) = PATTERNS[i].ops(doc, t, bar, pos)?;
    match place {
        Place::Slot(_, scene) => ops.push(Op::SetSlot { scene: *scene, track: t, clip: Some(clip) }),
        Place::Time(_, at) => {
            let id = PlacementId::new();
            let length = Ticks(bar.0 * PATTERNS[i].bars);
            ops.push(Op::AddPlacement { id, clip, start: *at, offset: Ticks::ZERO, length });
            ops = arrange_edit::with_room(doc, ops, &[id].into());
        }
        _ => {
            let free = doc.scenes.iter().find(|s| !doc.slots.contains_key(&(s.id, t))).map(|s| s.id);
            let scene = free.unwrap_or_else(|| {
                let (id, n) = (sat_doc::SceneId::new(), doc.scenes.len());
                ops.push(Op::AddScene { id, name: format!("scene {}", n + 1), index: n });
                id
            });
            ops.push(Op::SetSlot { scene, track: t, clip: Some(clip) });
        }
    }
    Some((clip, ops))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> (Document, TrackId) {
        let d = sat_ui::demo::demo();
        let t = d.doc.tracks.values().find(|t| t.name == "saws").unwrap().id;
        (d.doc, t)
    }

    fn run(doc: &mut Document, ops: Vec<Op>) {
        for op in ops {
            sat_doc::apply(doc, op).unwrap();
        }
    }

    #[test]
    fn a_pattern_goes_where_it_is_dropped() {
        let (mut doc, t) = demo();
        let scenes = doc.scenes.len();
        // the first scene with room, or a new one
        for _ in 0..scenes + 1 {
            let before = doc.slots.len();
            let (clip, ops) = pattern_ops(&doc, 0, t, &Place::Track(t)).unwrap();
            run(&mut doc, ops);
            assert_eq!(doc.slots.len(), before + 1);
            assert!(doc.slots.values().any(|c| *c == clip));
        }
        assert!(doc.scenes.len() > scenes);
        let at = Ticks(sat_doc::sat_time::PPQ * 8);
        let (clip, ops) = pattern_ops(&doc, 0, t, &Place::Time(t, at)).unwrap();
        run(&mut doc, ops);
        assert!(doc.placements.values().any(|p| p.clip == clip && p.start == at));
    }

    #[test]
    fn a_module_goes_behind_the_one_picked() {
        let (mut doc, t) = demo();
        let fx = doc.tracks[&t].fx_zones[0];
        let first = doc.modules_on(fx).find(|m| m.kind == sat_modules::fx::FX_IN).unwrap().id;
        let (id, ops) = module_ops(&doc, t, sat_modules::fx::CRUSH, None, Some(first), None, |_| Vec::new()).unwrap();
        run(&mut doc, ops);
        let feeds =
            |doc: &Document, to: ModuleId| doc.cables.values().any(|k| k.from.module == first && k.to.module == to);
        assert!(feeds(&doc, id));
        // nothing lies on top of it
        assert!(!patch::overlap(&doc, t));
        // settings come with it
        let s = SETTINGS.iter().position(|s| !s.knobs.is_empty()).unwrap();
        let (id, ops) =
            module_ops(&doc, t, SETTINGS[s].kind, Some(s), None, Some((40.0, 60.0)), |_| Vec::new()).unwrap();
        run(&mut doc, ops);
        let (k, v) = SETTINGS[s].knobs[0];
        assert_eq!(doc.modules[&id].params.get(k), Some(&v));
        assert_eq!(doc.modules[&id].pos, (40.0, 60.0));
    }

    #[test]
    fn a_sound_already_in_the_project_is_placed_again() {
        let (mut doc, t) = demo();
        let file = doc.audio.values().next().unwrap().clone();
        let files = doc.audio.len();
        let p = sat_ui::import::audio_clip_ops(&doc, &file, Some(t), Ticks::ZERO).unwrap();
        assert!(!p.ops.is_empty());
        run(&mut doc, p.ops);
        assert_eq!(doc.audio.len(), files);
        assert!(doc.placements.contains_key(&p.placement));
    }
}
