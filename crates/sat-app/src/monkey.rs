//! Plays the app at random: clicks, drags, wheels, menus and keys all over
//! the window while the song plays, with no window and no audio device. A
//! run must end with a project that still compiles, sounds finite and
//! comes back the same from its file, and nothing may panic on the way.
//!
//! `SAT_MONKEY=seed` replays one seed, `SAT_MONKEY=from..to` runs a range,
//! and `SAT_MONKEY_STEPS` sets how long each run is. A failure prints its
//! seed and the last things it did.

use std::collections::VecDeque;

use super::*;

/// splitmix64.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / u64::MAX as f64
    }
    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    fn of<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len())]
    }
    fn inside(&mut self, r: Rect) -> Point {
        Point::new(r.x0 + self.unit() * r.width(), r.y0 + self.unit() * r.height())
    }
}

/// A folder of its own for one run, gone afterwards.
struct Home(PathBuf);

impl std::ops::Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Monkey {
    app: App,
    dice: Dice,
    log: VecDeque<String>,
    size: (f64, f64),
    home: Home,
}

const KEYS: [&str; 26] = [
    "1", "2", "3", "4", "l", "c", "m", "s", "q", "f", "z", "x", "[", "]", "=", "-", "a", "0", "7", "b", "t", "g", "e",
    "r", " ", "/",
];
/// With ctrl; q (quit) and k's palette are on their own.
const CTRL: [&str; 26] = [
    "z", "z", "z", "d", "e", "c", "x", "v", "a", "l", "i", "t", "b", "j", "=", "-", "0", "m", "k", "f", "g", "s", ",",
    "u", "r", "y",
];
const NAMED: [NamedKey; 13] = [
    NamedKey::Delete,
    NamedKey::Backspace,
    NamedKey::Escape,
    NamedKey::Enter,
    NamedKey::Tab,
    NamedKey::Space,
    NamedKey::Home,
    NamedKey::ArrowLeft,
    NamedKey::ArrowRight,
    NamedKey::ArrowUp,
    NamedKey::ArrowDown,
    NamedKey::End,
    NamedKey::Space,
];

impl Monkey {
    fn new(seed: u64) -> Monkey {
        let home = Home(std::env::temp_dir().join(format!("sat-monkey-{}-{seed}", std::process::id())));
        let d = sat_ui::demo::demo();
        let project = Project::new(None, format!("monkey {seed}"), 0);
        let app = if seed.is_multiple_of(4) {
            App::new(Document::new(seed), project, None, sat_disk::Pool::new())
        } else {
            App::new(d.doc, project, Some(d.selected), d.sounds)
        };
        let mut app = app;
        // plugins to add, that run in hosts of their own
        app.browser.plugins = crate::hosting::test_plugs();
        let mut m = Monkey { app, dice: Dice(seed), log: VecDeque::new(), size: (1600.0, 1000.0), home };
        // saves have somewhere to go
        let path = m.home.0.join("song.signals");
        let v = m.app.history.version();
        m.app.project.save_as(&path, m.app.history.doc(), m.app.playback.pool.sounds(), v).expect("saves");
        m
    }

    fn note(&mut self, what: String) {
        if self.log.len() == 40 {
            self.log.pop_front();
        }
        self.log.push_back(what);
    }

    /// What the event loop does between events, and the next frame.
    fn settle(&mut self) {
        let a = &mut self.app;
        a.sync_live();
        a.playback.take_stretched(a.history.doc());
        a.run_session();
        // (waited for, so that a seed always plays the same)
        a.jobs.settle();
        a.take_jobs();
        a.browse_tick();
        a.playback.hosts.wait();
        a.run_plugins();
        a.lay_out(self.size.0, self.size.1);
    }

    /// Lets the engine play a little.
    fn hear(&mut self, blocks: usize) {
        let mut l = [0.0f32; 512];
        let mut r = [0.0f32; 512];
        for _ in 0..blocks {
            let Some(e) = self.app.playback.bench.as_mut() else { return };
            e.process(&mut l, &mut r);
            assert!(l.iter().chain(&r).all(|x| x.is_finite()), "the engine put out a number that is not one");
        }
    }

    fn mods(&mut self, p: f64) {
        let mut m = ModifiersState::empty();
        for k in [ModifiersState::SHIFT, ModifiersState::CONTROL, ModifiersState::ALT] {
            if self.dice.chance(p) {
                m |= k;
            }
        }
        self.app.mods = m;
    }

    /// Somewhere worth pressing: on what is open, else anywhere.
    fn target(&mut self) -> Point {
        let a = &self.app;
        let open = a
            .context
            .as_ref()
            .map(|(m, _)| m.rect)
            .or(a.palette_layout.as_ref().filter(|_| a.palette.is_some()).map(|l| l.rect))
            .or(a.settings_layout.as_ref().filter(|_| a.settings.is_some()).map(|l| l.rect))
            .or(a.pop_layout.as_ref().map(|l| l.rect));
        let near = a.cursor;
        match open {
            Some(r) if self.dice.chance(0.85) => self.dice.inside(r),
            _ if self.dice.chance(0.25) => {
                let (x, y) = (self.dice.unit() * 60.0 - 30.0, self.dice.unit() * 60.0 - 30.0);
                Point::new((near.x + x).clamp(0.0, self.size.0), (near.y + y).clamp(0.0, self.size.1))
            }
            _ => self.dice.inside(Rect::new(0.0, 0.0, self.size.0, self.size.1)),
        }
    }

    fn step(&mut self) {
        let what = self.dice.below(100);
        match what {
            // click, double-click or drag
            0..60 => {
                let pt = self.target();
                let held = if self.dice.chance(0.3) { 0.5 } else { 0.0 };
                self.mods(held);
                let double = self.dice.chance(0.2);
                let drag = !double && self.dice.chance(0.5);
                self.note(format!("press {pt:.0?} double {double} drag {drag} {:?}", self.app.mods));
                self.app.cursor = pt;
                self.app.moved();
                self.app.update_cursor();
                if double {
                    self.app.last_click = None;
                    self.app.press();
                    self.app.released();
                    self.settle();
                } else {
                    self.app.last_click = None;
                }
                self.app.press();
                self.settle();
                if drag {
                    let far = if self.dice.chance(0.5) { 1.0 } else { 0.1 };
                    for _ in 0..1 + self.dice.below(5) {
                        let (dx, dy) = (
                            (self.dice.unit() - 0.5) * self.size.0 * far,
                            (self.dice.unit() - 0.5) * self.size.1 * far,
                        );
                        self.app.cursor = Point::new(pt.x + dx, pt.y + dy);
                        self.note(format!("  to {:.0?}", self.app.cursor));
                        self.app.moved();
                        if self.dice.chance(0.3) {
                            self.settle();
                        }
                        // a key while something is held
                        if self.dice.chance(0.04) {
                            self.key();
                        }
                    }
                }
                self.app.released();
            }
            60..70 => {
                let pt = self.target();
                self.note(format!("right-click {pt:.0?}"));
                self.app.cursor = pt;
                self.app.moved();
                self.app.right_press();
            }
            70..78 => {
                self.app.cursor = self.target();
                self.mods(0.25);
                let (x, y) = if self.dice.chance(0.8) { (0.0, 1.0) } else { (1.0, 0.0) };
                let d = (self.dice.unit() - 0.5) * 400.0;
                self.note(format!("wheel {d:.0} at {:.0?} {:?}", self.app.cursor, self.app.mods));
                self.app.scroll(x * d, y * d);
            }
            78..90 => self.key(),
            90..96 => self.jump(),
            96..98 => self.controller(),
            _ => {
                let n = self.dice.below(40);
                self.note(format!("listen {n}"));
                self.hear(n);
            }
        }
        self.settle();
        self.hear(1);
    }

    /// Goes somewhere else in the app, so no part of it is left alone.
    fn jump(&mut self) {
        let doc = self.app.history.doc();
        let tracks: Vec<TrackId> = doc.tracks.keys().copied().collect();
        let clips: Vec<ClipId> = doc.clips.keys().copied().collect();
        let t = tracks[self.dice.below(tracks.len())];
        match self.dice.below(12) {
            0..4 => {
                self.note(format!("patch of {:?}", doc.tracks[&t].name));
                self.app.open_track(t);
            }
            4..7 if !clips.is_empty() => {
                let c = clips[self.dice.below(clips.len())];
                self.note(format!("edit region {:?}", doc.clips[&c].name));
                self.app.select_clip(c);
                self.app.open_editor();
            }
            7 => {
                self.note("song".into());
                self.app.leave_grid();
            }
            8 => {
                self.size = self.dice.of(&[(1600.0, 1000.0), (900.0, 560.0), (643.0, 400.0), (3800.0, 2100.0)]);
                self.note(format!("window {:?}", self.size));
            }
            9 => {
                self.note("save and open again".into());
                let path = self.home.0.join("song.signals");
                self.app.released();
                self.app.save(false);
                self.app.open_path(&path);
            }
            // (each time doubles the song)
            10 if tracks.len() < 40 => {
                let bytes = midi_file::write_song(self.app.history.doc(), "tune");
                self.note(format!("midi out and in {}", bytes.is_ok()));
                if let Ok(b) = bytes {
                    let path = self.home.0.join("tune.mid");
                    std::fs::write(&path, b).expect("writes");
                    self.app.bring_in(&path);
                }
            }
            _ => {
                let path = self.home.0.join("tone 90bpm.wav");
                self.note("drop a wav".into());
                let l: Vec<f32> = (0..30_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
                sat_disk::encode(&path, &sat_disk::Sample { rate: 44_100.0, r: l.clone(), l }).expect("writes");
                self.app.bring_in(&path);
            }
        }
    }

    /// Plays a few messages from a MIDI controller.
    fn controller(&mut self) {
        use sat_engine::MidiIn;
        self.note("controller".into());
        for _ in 0..self.dice.below(12) {
            let pitch = 36 + self.dice.below(60) as u8;
            let msg = match self.dice.below(8) {
                0..3 => MidiIn::Note { pitch, velocity: self.dice.unit() as f32, on: true },
                3..5 => MidiIn::Note { pitch, velocity: 0.0, on: false },
                5 => MidiIn::Touch { pitch, dim: self.dice.below(3) as u8, value: self.dice.unit() as f32 },
                6 => MidiIn::Sustain(self.dice.chance(0.5)),
                _ => MidiIn::AllOff,
            };
            if let Some(e) = self.app.playback.bench.as_mut() {
                e.midi(msg);
            }
            self.hear(1);
        }
    }

    fn key(&mut self) {
        self.mods(0.2);
        let key = match self.dice.below(10) {
            0..4 => Key::Named(self.dice.of(&NAMED)),
            4..7 => Key::Character(self.dice.of(&KEYS).into()),
            _ => {
                self.app.mods |= ModifiersState::CONTROL;
                Key::Character(self.dice.of(&CTRL).into())
            }
        };
        self.note(format!("key {key:?} {:?}", self.app.mods));
        self.app.key(&key);
    }

    /// The project still works.
    fn check(&mut self) {
        let doc = self.app.history.doc().clone();
        let back = sat_doc::file::from_bytes(&sat_doc::file::to_bytes(&doc).expect("saves")).expect("opens");
        // curves no note uses are only kept for undo
        let mut kept = doc.clone();
        kept.curves = back.curves.clone();
        assert!(back == kept, "the project comes back different from its file{}", apart(&back, &kept));
        let homes = sat_ui::homes::housed(&doc);
        assert!(doc.clips.keys().all(|c| homes.contains(c)), "a clip is in no slot and in no place");
        let p = &self.app.playback;
        let fresh = sat_compile::compile_with_plugins(
            &doc,
            p.compiled.schedule.sample_rate(),
            MAX_BLOCK,
            p.pool.sounds(),
            &p.hosts,
            &p.stretches,
        );
        if let Err(e) = fresh {
            panic!("the project does not compile: {e}");
        }
    }

    /// Everything taken back and done again ends where it was.
    fn undo_all(&mut self) {
        self.app.released();
        let end = self.app.history.doc().clone();
        let mut n = 0;
        while self.app.history.undo_label().is_some() {
            self.app.undo(false);
            n += 1;
            if n % 8 == 0 {
                self.settle();
            }
        }
        self.settle();
        for _ in 0..n {
            self.app.undo(true);
        }
        self.settle();
        assert!(
            self.app.history.doc() == &end,
            "redoing everything ends somewhere else{}",
            apart(self.app.history.doc(), &end)
        );
    }
}

/// Where two documents first differ, for the failure message.
fn apart(a: &Document, b: &Document) -> String {
    let (a, b) = (format!("{a:?}"), format!("{b:?}"));
    let at = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let near =
        |s: &str| String::from_utf8_lossy(&s.as_bytes()[at.saturating_sub(300)..(at + 100).min(s.len())]).into_owned();
    format!(":\n{}\n-- against --\n{}", near(&a), near(&b))
}

fn run(seed: u64, steps: usize) -> Result<(), String> {
    let mut m = Monkey::new(seed);
    let mut at = 0;
    let r = catch_unwind(AssertUnwindSafe(|| {
        m.settle();
        while at < steps {
            let t = Instant::now();
            m.step();
            if t.elapsed() > Duration::from_millis(400) {
                let n = m.app.history.doc().tracks.len();
                eprintln!("slow: {:?} ({n} tracks) {}", t.elapsed(), m.log.back().map_or("", |s| s));
            }
            if at % 100 == 99 {
                m.note("check".into());
                m.check();
            }
            at += 1;
        }
        m.check();
        m.note("undo all".into());
        m.undo_all();
        m.check();
    }));
    r.map_err(|_| format!("seed {seed} failed at step {at} after:\n  {}", Vec::from(m.log.clone()).join("\n  ")))
}

/// The demo in an app of its own, edited once.
fn edited(name: &str) -> App {
    let d = sat_ui::demo::demo();
    let mut app = App::new(d.doc, Project::new(None, name.into(), 0), Some(d.selected), d.sounds);
    app.lay_out(1600.0, 1000.0);
    let t = app.arrange.selected_track.expect("a track");
    app.edit("gain", vec![Op::SetValue { target: ParamTarget::Gain(t), value: -7.5 }]);
    app
}

#[test]
fn a_panic_drops_one_action_and_keeps_the_work() {
    let mut app = edited("panicky");
    let doc = app.history.doc().clone();
    let went_on = app.survive(|a| {
        a.history.begin_gesture("drag");
        a.tempo_drag = Some((Point::ZERO, 120.0));
        panic!("in the middle of a drag");
    });
    assert!(went_on);
    assert!(app.tempo_drag.is_none() && !app.history.in_gesture());
    assert!(app.history.doc() == &doc);
    app.lay_out(1600.0, 1000.0);
    // the work was kept on disk as well
    app.project.finish();
    let dir = app.project.autosave_dir();
    let f = recover::found(None).into_iter().find(|f| f.dir == dir).expect("listed as unsaved");
    assert_eq!(f.name(), "panicky");
    // one that happens every time takes edits back, and then gives up
    let mut n = 0;
    while app.survive(|_| panic!("every time")) {
        n += 1;
        assert!(n < 20, "never gives up");
    }
    assert!(app.history.undo_label().is_none(), "the edit that may have caused it was taken back");
}

#[test]
fn unsaved_work_opens_again_and_saves_somewhere() {
    // on as much stack as the app's own thread has, see below
    let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(open_unsaved_work).expect("a thread");
    thread.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn open_unsaved_work() {
    let mut app = edited("lost song");
    let doc = app.history.doc().clone();
    app.keep_unsaved();
    app.project.finish();
    let dir = app.project.autosave_dir();
    drop(app);
    let mut app = App::new(Document::new(1), Project::new(None, "untitled".into(), 0), None, sat_disk::Pool::new());
    app.open_unsaved(&dir);
    assert_eq!((app.project.name.as_str(), &app.project.path), ("lost song", &None));
    assert!(app.history.doc().tracks == doc.tracks, "the edit is there");
    assert!(app.project.edited(app.history.version()), "and still to be saved");
    let first = doc.audio.keys().next().expect("the demo has sounds");
    assert!(app.playback.pool.get(*first).is_some(), "its sounds came along");
    let to = Home(std::env::temp_dir().join(format!("sat-found-{}", std::process::id())));
    let v = app.history.version();
    let p = app.project.save_as(&to.0.join("found"), app.history.doc(), app.playback.pool.sounds(), v).unwrap();
    app.project.finish();
    assert!(recover::found(None).iter().all(|f| f.dir != dir), "saved, so no longer offered");
    assert!(sat_doc::file::load_bundle(&p).unwrap().tracks == doc.tracks);
}

#[test]
fn random_use_never_breaks_the_app() {
    let seeds = match std::env::var("SAT_MONKEY") {
        Ok(s) => match s.split_once("..") {
            Some((a, b)) => a.parse().expect("a seed")..b.parse().expect("a seed"),
            None => s.parse::<u64>().map(|s| s..s + 1).expect("a seed"),
        },
        Err(_) => 0..4,
    };
    let steps = std::env::var("SAT_MONKEY_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(150);
    // on as much stack as the app's own thread has: a debug build copies whole
    // tree nodes of modules on it, more than the 2 MB a test's thread gets
    let all = move || seeds.filter_map(|s| run(s, steps).err()).collect::<Vec<String>>();
    let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(all).expect("a thread");
    let failed = thread.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

#[test]
fn a_track_freezes_while_the_work_goes_on() {
    let mut app = edited("freezing");
    let named = |app: &App, name: &str| app.history.doc().tracks.values().find(|t| t.name == name).unwrap().id;
    let (lead, pads) = (named(&app, "saws"), named(&app, "pads"));
    let gain = |app: &mut App, t: TrackId, db: f32| {
        app.edit("gain", vec![Op::SetValue { target: ParamTarget::Gain(t), value: db }]);
    };
    let sound = |app: &mut App, t: TrackId| {
        let zone = app.history.doc().tracks[&t].instrument_zone.unwrap();
        app.edit("macro", vec![Op::SetValue { target: ParamTarget::Macro { zone, index: 0 }, value: 0.9 }]);
    };
    let frozen = |app: &App, t: TrackId| app.history.doc().tracks[&t].frozen.is_some();
    // mixing it and working on other tracks changes nothing about it
    app.toggle_freeze(lead);
    assert!(app.jobs.busy() && !frozen(&app, lead));
    gain(&mut app, lead, -3.0);
    sound(&mut app, pads);
    // not in the middle of a drag
    app.history.begin_gesture("drag");
    app.jobs.settle();
    assert!(!app.take_jobs() && !frozen(&app, lead));
    app.history.end_gesture();
    assert!(app.take_jobs() && frozen(&app, lead) && !app.jobs.busy());
    app.undo(false);
    assert!(!frozen(&app, lead), "one step to undo");
    // what changed meanwhile is out of date
    app.toggle_freeze(lead);
    sound(&mut app, lead);
    app.jobs.settle();
    assert!(app.take_jobs() && !frozen(&app, lead));
    assert!(app.notice.as_ref().unwrap().0.contains("changed while"));
    // the same again stops it
    app.toggle_freeze(lead);
    app.toggle_freeze(lead);
    app.jobs.settle();
    assert!(!app.take_jobs() && !frozen(&app, lead) && !app.jobs.busy());
}
