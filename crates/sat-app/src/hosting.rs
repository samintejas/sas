//! What the app does with plugins: takes in what is done in their windows,
//! adds the installed ones to tracks, and says which parameter a knob turns.

use std::sync::mpsc;

use sat_doc::PluginKnob;
use sat_modules::fx::NOTES;
use sat_modules::instrument::{PLUGIN_SYNTH, VOICE_OUT, hosts_plugin, plugin_knob};
use sat_plug::scan::{self, Installed, Known};
use sat_ui::browser::Plug;

use super::plugins::{HOST_ARGS, News, exe};
use super::*;

/// Turning things in a window with no longer pause than this is one step
/// to undo.
const ONE_MOVE: Duration = Duration::from_millis(900);

/// The undo step the last change in a plugin's window became.
#[derive(Debug, Clone, Copy)]
pub(super) struct Step {
    module: ModuleId,
    /// The history's version right after it: any other edit ends it.
    version: u64,
    at: Instant,
}

/// Looks for installed plugins, beside the interface.
#[derive(Default)]
pub(super) struct Finder {
    rx: Option<mpsc::Receiver<Found>>,
    known: Known,
    /// A file the user picked: said what is in it once it is known.
    asked: Option<PathBuf>,
}

struct Found {
    known: Known,
    /// Nothing more comes.
    last: bool,
}

fn known_file() -> PathBuf {
    places::data().join("plugins.json")
}

/// The plugins to show. One installed as CLAP and as VST3 is there once, as
/// CLAP, which passes on more of what a note does.
fn listed(plugins: Vec<Installed>) -> Vec<Arc<Plug>> {
    let vst3 = |i: &Installed| sat_plug::is_vst3(&i.spec);
    let key = |i: &Installed| (i.found.name.to_lowercase(), i.found.instrument);
    let clap: std::collections::HashSet<_> = plugins.iter().filter(|i| !vst3(i)).map(key).collect();
    let both = |i: Installed| {
        let plug = |instrument| {
            Arc::new(Plug {
                spec: i.spec.clone(),
                name: i.found.name.clone(),
                vendor: i.found.vendor.clone(),
                instrument,
            })
        };
        // one that says neither is tried as an effect
        let effect = i.found.effect || !i.found.instrument;
        [i.found.instrument.then(|| plug(true)), effect.then(|| plug(false))]
    };
    let shown = plugins.into_iter().filter(|i| !vst3(i) || !clap.contains(&key(i)));
    shown.flat_map(both).flatten().collect()
}

impl App {
    /// Looks for installed plugins; what was found last time shows at once.
    pub(super) fn find_plugins(&mut self) {
        if self.finder.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.finder.rx = Some(rx);
        let mut known = std::mem::take(&mut self.finder.known);
        std::thread::spawn(move || {
            if known == Known::default() {
                let old = std::fs::read(known_file()).ok();
                known = old.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
                let _ = tx.send(Found { known: known.clone(), last: false });
            }
            let was = known.clone();
            known.refresh(&exe(), &HOST_ARGS, &scan::files(&scan::folders()), &|_| {});
            if known != was
                && let Ok(b) = serde_json::to_vec(&known)
                && let Err(e) = std::fs::create_dir_all(places::data()).and_then(|_| std::fs::write(known_file(), b))
            {
                eprintln!("{}: {e}", known_file().display());
            }
            let _ = tx.send(Found { known, last: true });
        });
    }

    /// Asks for a plugin file that is in none of the usual folders.
    pub(super) fn add_plugin_file(&mut self) {
        // a VST3 plugin can be a folder, which is picked by the library in it
        let mut kinds = scan::EXTENSIONS.to_vec();
        if cfg!(target_os = "linux") {
            kinds.push("so");
        }
        let dialog = places::Dialog::new().set_title("Add a plugin").add_filter("plugin", &kinds);
        if let Some(path) = dialog.pick_file() {
            self.add_plugin(&path);
        }
    }

    /// Has the browser list the plugins in the file at `path`.
    pub(super) fn add_plugin(&mut self, path: &Path) {
        let path = scan::plugin_of(path);
        if self.finder.rx.is_some() {
            return self.say("still looking for plugins: try again in a moment".into());
        }
        self.finder.known.add(&path);
        self.finder.asked = Some(path);
        self.find_plugins();
    }

    /// Takes in plugins that were found. Returns whether any were.
    fn take_found(&mut self) -> bool {
        let Some(rx) = &self.finder.rx else { return false };
        let f = match rx.try_recv() {
            Ok(f) => f,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => {
                self.finder.rx = None;
                return false;
            }
        };
        self.browser.plugins = listed(f.known.plugins());
        self.finder.known = f.known;
        if f.last {
            self.finder.rx = None;
            if let Some(path) = self.finder.asked.take() {
                let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                match self.finder.known.found_in(&path) {
                    [] => self.say(format!("there is no plugin in {name} that works here")),
                    [one] => {
                        self.browser.query = one.name.to_lowercase();
                        self.browser.shut.clear();
                        self.say(format!("{} is in the browser", one.name));
                    }
                    more => self.say(format!("{} plugins of {name} are in the browser", more.len())),
                }
            }
        }
        true
    }

    /// Looks after the plugins, between events. Returns whether anything
    /// looks different, and when to look again.
    pub(super) fn run_plugins(&mut self) -> (bool, Option<Instant>) {
        let mut changed = self.take_found();
        let looking = self.finder.rx.is_some().then(|| Instant::now() + Duration::from_millis(100));
        // a drag in the window stays an undo step of its own
        if !self.history.in_gesture() {
            let mut again = false;
            for n in self.playback.hosts.poll(self.history.doc()) {
                changed = true;
                match n {
                    News::Loaded(module, knobs) => {
                        again = true;
                        self.plugin_there(module, knobs);
                    }
                    // tests have no screen
                    News::Picked(module) if self.gfx.is_some() => self.press_plugin(module),
                    News::Picked(_) => {}
                    News::Latency => again = true,
                    News::Moved(module, knob, v) => self.plugin_moved(module, knob, v),
                    News::State(module, state) => self.plugin_changed(module, state),
                    News::Play => self.key(&Key::Named(NamedKey::Space)),
                    News::Said(s) => self.say(s),
                    News::Changed => {}
                }
            }
            if again {
                self.playback.recompile(self.history.doc());
            }
        }
        (changed, looking.into_iter().chain(self.playback.hosts.next_wake()).min())
    }

    /// Changes the document along with the last undo step.
    fn amend(&mut self, ops: Vec<Op>) {
        match self.history.amend(ops) {
            Ok(tx) => self.after_change(tx.is_structural(), &tx.changes),
            Err(e) => eprintln!("plugin: {e}"),
        }
    }

    /// A plugin is there: its module takes the names of what its knobs
    /// turn, as part of adding it.
    fn plugin_there(&mut self, module: ModuleId, knobs: Vec<(PluginKnob, Option<f32>)>) {
        if knobs.is_empty() || !self.history.doc().modules.contains_key(&module) {
            return;
        }
        let mut ops = vec![Op::SetPluginKnobs { module, knobs: knobs.iter().map(|k| k.0.clone()).collect() }];
        ops.extend(
            knobs
                .iter()
                .enumerate()
                .filter_map(|(i, (_, v))| Some(Op::SetValue { target: knob_target(module, i), value: (*v)? })),
        );
        self.amend(ops);
        self.update_title();
    }

    /// Makes what was done in `module`'s window an undo step, or more of
    /// the last one.
    fn plugin_step(&mut self, module: ModuleId, joins: bool, ops: Vec<Op>) {
        let doc = self.history.doc();
        let Some(m) = doc.modules.get(&module) else { return };
        let label = format!("change {}", m.name);
        let same = |s: Step| s.module == module && s.version == self.history.version();
        if self.plug_step.is_some_and(|s| same(s) && (joins || s.at.elapsed() < ONE_MOVE)) {
            self.amend(ops);
        } else {
            self.edit(&label, ops);
        }
        self.plug_step = Some(Step { module, version: self.history.version(), at: Instant::now() });
        self.update_title();
    }

    fn plugin_moved(&mut self, module: ModuleId, knob: usize, v: f32) {
        let target = knob_target(module, knob);
        if self.history.doc().base_value(&target).is_some_and(|x| (x - v).abs() < 1e-4) {
            return;
        }
        self.plugin_step(module, false, vec![Op::SetValue { target, value: v }]);
    }

    fn plugin_changed(&mut self, module: ModuleId, state: String) {
        self.plugin_step(module, true, vec![Op::SetPluginState { module, state: Some(state) }]);
    }

    /// Brings the document up to date with the plugins, before it is
    /// saved, rendered or copied from.
    pub(super) fn settle_plugins(&mut self) {
        let ops: Vec<Op> = (self.playback.hosts.settle().into_iter())
            .filter(|(m, _)| self.history.doc().modules.contains_key(m))
            .map(|(module, state)| Op::SetPluginState { module, state: Some(state) })
            .collect();
        if !ops.is_empty() {
            self.amend(ops);
        }
    }

    /// A click on a plugin module's strip: its window, or another start.
    pub(super) fn press_plugin(&mut self, id: ModuleId) {
        let doc = self.history.doc();
        let Some(m) = doc.modules.get(&id) else { return };
        if m.plugin.is_none() {
            // they are picked in the browser, as everything is
            if !self.browsing() {
                self.toggle_dock(DockButton::Left);
            }
            self.browser.set_open(browser_plugins(), true);
            self.browser.at = Some(browser_plugins().into());
            self.browser.reveal = true;
            return;
        }
        if self.playback.hosts.down(id) {
            self.playback.hosts.restart(id);
            return self.playback.recompile(self.history.doc());
        }
        let track = doc.zones.get(&m.zone).and_then(|z| doc.tracks.get(&z.track)).map_or("", |t| t.name.as_str());
        let title = format!("{} · {track}", m.name);
        if let Err(e) = self.playback.hosts.toggle_window(id, &title) {
            self.say(e);
        }
    }

    /// Rows for the menu of a plugin module's knob, on what it turns.
    pub(super) fn plugin_knob_rows(&self, m: ModuleId, key: &str) -> Vec<ctx::Row> {
        let Some(module) = self.history.doc().modules.get(&m).filter(|m| hosts_plugin(&m.kind)) else {
            return Vec::new();
        };
        let Some(k) = plugin_knob(key) else { return Vec::new() };
        let now = module.plugin_knobs.get(k).map(|k| k.param);
        let mut rows = Vec::new();
        if let Some(p) = self.playback.hosts.last_moved(m).filter(|p| Some(p.id) != now) {
            rows.push(ctx::item(format!("turn {}, moved last", p.name), "", Act::TurnLast));
        }
        if !self.playback.hosts.params(m).is_empty() {
            rows.push(ctx::item("turn something else\u{2026}", "", Act::TurnOther));
        }
        rows
    }

    /// The list of what a knob can turn: the plugin's groups when it has
    /// many parameters, else (or in `group`) the parameters.
    pub(super) fn open_turns(&mut self, m: ModuleId, key: &'static str, group: Option<&str>) {
        const MANY: usize = 40;
        let params = self.playback.hosts.params(m);
        let mut groups: Vec<&str> = Vec::new();
        for p in &params {
            if !groups.contains(&p.group.as_str()) {
                groups.push(&p.group);
            }
        }
        let at = self.cursor;
        if group.is_none() && params.len() > MANY && groups.len() > 1 {
            let name =
                |g: &str| if g.is_empty() { "main".to_string() } else { g.trim_matches('/').replace('/', " \u{b7} ") };
            let rows = groups.iter().enumerate().map(|(i, g)| ctx::item(name(g), "", Act::Pick(i as u16))).collect();
            let groups = groups.iter().map(|g| g.to_string()).collect();
            return self.open_menu(rows, Target::TurnGroup(m, key, groups), at);
        }
        let shown: Vec<_> =
            params.into_iter().filter(|p| group.is_none_or(|g| g == p.group)).take(u16::MAX as usize).collect();
        let rows = shown.iter().enumerate().map(|(i, p)| ctx::item(p.name.clone(), "", Act::Pick(i as u16))).collect();
        let picks = shown.iter().map(|p| PluginKnob { param: p.id, name: p.name.clone() }).collect();
        self.open_menu(rows, Target::Turn(m, key, picks), at);
    }

    /// Has knob `key` of `m` turn parameter `to`. (The host then says where
    /// that is, and the knob follows.)
    pub(super) fn turn(&mut self, m: ModuleId, key: &str, to: PluginKnob) {
        let Some(module) = self.history.doc().modules.get(&m) else { return };
        let (Some(i), mut knobs) = (plugin_knob(key), module.plugin_knobs.clone()) else { return };
        if i < knobs.len() {
            knobs.set(i, to);
            self.edit("choose what a knob turns", vec![Op::SetPluginKnobs { module: m, knobs }]);
            self.plug_step = Some(Step { module: m, version: self.history.version(), at: Instant::now() });
        }
    }

    /// [`App::turn`] for the parameter moved last in the plugin's window.
    pub(super) fn turn_last(&mut self, m: ModuleId, key: &str) {
        let last = self.playback.hosts.last_moved(m).map(|p| PluginKnob { param: p.id, name: p.name.clone() });
        if let Some(p) = last {
            self.turn(m, key, p);
        }
    }
}

fn browser_plugins() -> &'static str {
    sat_ui::browser::PLUGINS
}

/// The parameter behind knob `i` of a plugin module.
fn knob_target(module: ModuleId, i: usize) -> ParamTarget {
    ParamTarget::Module { module, param: format!("p{}", i + 1) }
}

/// Ops that make room for plugin instrument `new` on the track of
/// instrument zone `zone`, in place of what was there if `place`. A patch with a voice out is the track's sound by
/// itself, so it goes; with `all`, whatever else plays there does too.
pub(super) fn room_ops(doc: &Document, zone: sat_doc::ZoneId, new: ModuleId, all: bool, place: bool) -> Vec<Op> {
    let there: Vec<_> = doc.modules_on(zone).filter(|m| m.id != new).collect();
    if !(all || there.iter().any(|m| m.kind == VOICE_OUT)) {
        return Vec::new();
    }
    let mut ops = Vec::new();
    // it starts where they did, and hears what they heard
    if let Some(pos) = there.iter().map(|m| m.pos).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))
        && place
    {
        ops.push(Op::MoveModule { id: new, pos });
    }
    let mut heard: Vec<&PortRef> = Vec::new();
    for c in doc.cables.values() {
        let Endpoint::Port(to) = &c.to else { continue };
        if to.port != NOTES || !there.iter().any(|m| m.id == to.module) || there.iter().any(|m| m.id == c.from.module) {
            continue;
        }
        if !heard.contains(&&c.from) {
            heard.push(&c.from);
            let to = Endpoint::Port(PortRef::new(new, NOTES));
            ops.push(Op::Connect { id: CableId::new(), from: c.from.clone(), to });
        }
    }
    ops.extend(there.iter().map(|m| Op::RemoveModule { id: m.id }));
    ops
}

/// Ops that put `plug` into module `m`.
pub(super) fn plug_ops(m: ModuleId, plug: &Plug) -> Vec<Op> {
    vec![
        Op::RenameModule { id: m, name: plug.name.clone() },
        Op::SetModulePlugin { module: m, plugin: Some(plug.spec.clone()) },
        Op::SetPluginState { module: m, state: None },
        Op::SetPluginKnobs { module: m, knobs: Default::default() },
    ]
}

/// Is `kind` a plugin that plays notes?
pub(super) fn plays(kind: &str) -> bool {
    kind == PLUGIN_SYNTH
}

/// The plugins built into the host.
#[cfg(test)]
pub(super) fn test_plugs() -> Vec<Arc<Plug>> {
    [("builtin:synth-test", "synth test", true), ("builtin:crash-test", "gain test", false)]
        .map(|(spec, name, instrument)| {
            Arc::new(Plug { spec: spec.into(), name: name.into(), vendor: "sat".into(), instrument })
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_ui::browser::Item;

    fn app() -> Option<App> {
        if !exe().exists() {
            eprintln!("skipped: {} is not built", exe().display());
            return None;
        }
        let project = Project::new(None, "plugins".into(), 0);
        Some(App::new(Document::new(1), project, None, sat_disk::Pool::new()))
    }

    /// Looks after the plugins until `done`, or fails.
    fn until(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
        let from = Instant::now();
        while !done(app) {
            assert!(from.elapsed() < Duration::from_secs(40), "{what}: {:?}", app.notice);
            app.run_plugins();
            // blocks go by, as they would in a device
            let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
            app.playback.bench.as_mut().unwrap().process(&mut l, &mut r);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn module<'a>(app: &'a App, kind: &str) -> Option<&'a sat_doc::Module> {
        app.history.doc().modules.values().find(|m| m.kind == kind)
    }

    fn up(app: &App, m: ModuleId) -> bool {
        !app.playback.hosts.params(m).is_empty()
    }

    #[test]
    fn a_plugin_in_both_formats_is_listed_once() {
        let there = |spec: &str, name: &str, instrument| Installed {
            spec: spec.into(),
            found: scan::Found { name: name.into(), instrument, effect: !instrument, ..Default::default() },
        };
        let all = vec![
            there("/a/Hall.clap|x", "Hall", false),
            there("/b/hall.vst3|y", "hall", false),
            there("/b/Hall.vst3|z", "Hall", true),
            there("/b/Room.vst3|r", "Room", false),
        ];
        let specs: Vec<_> = listed(all).iter().map(|p| p.spec.clone()).collect();
        assert_eq!(specs, ["/a/Hall.clap|x", "/b/Hall.vst3|z", "/b/Room.vst3|r"]);
    }

    #[test]
    fn a_plugin_instrument_takes_the_place_and_the_notes_of_a_synth_patch() {
        let doc = sat_ui::demo::demo().doc;
        let (zone, note_in) = doc
            .modules
            .values()
            .filter(|m| m.kind == sat_modules::instrument::NOTE_IN)
            .find(|m| doc.cables.values().any(|c| matches!(&c.to, Endpoint::Port(p) if p.module == m.id)))
            .map(|m| (m.zone, m))
            .expect("a cabled synth patch");
        let new = ModuleId::new();
        let ops = room_ops(&doc, zone, new, false, true);
        assert!(ops.iter().any(|o| matches!(o, Op::Connect { to: Endpoint::Port(p), .. } if p.module == new)));
        assert!(ops.iter().any(|o| matches!(o, Op::MoveModule { id, pos } if *id == new && *pos == note_in.pos)));
        assert!(!room_ops(&doc, zone, new, false, false).iter().any(|o| matches!(o, Op::MoveModule { .. })));
    }

    #[test]
    fn a_plugin_instrument_from_the_browser_plays_and_is_one_step_to_undo() {
        let Some(mut app) = app() else { return };
        let before = app.history.doc().clone();
        app.add_new(&Item::Plugin(test_plugs()[0].clone()));
        let m = module(&app, PLUGIN_SYNTH).expect("added").id;
        until(&mut app, "loads", |a| up(a, m));
        let doc = app.history.doc();
        let zone = doc.modules[&m].zone;
        assert_eq!(doc.modules_on(zone).count(), 1, "the voice patch of a new track made room");
        let names: Vec<_> = doc.modules[&m].plugin_knobs.iter().map(|k| k.name.as_str()).collect();
        assert_eq!(names[0], "gain");
        assert_eq!(doc.modules[&m].name, "synth test");
        let track = doc.zones[&zone].track;
        // (on a busy machine blocks can be late, and silent)
        let note = |app: &mut App, on| {
            let c = app.playback.compiled.live(track, 60, 0.8, on).expect("an instrument");
            app.playback.send(c);
            let mut peak = 0.0f32;
            for k in 0..40 {
                if k < 20 || !on {
                    peak = 0.0;
                }
                let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
                app.playback.bench.as_mut().unwrap().process(&mut l, &mut r);
                peak = l.iter().fold(peak, |a: f32, x| a.max(x.abs()));
            }
            peak
        };
        assert!(note(&mut app, true) > 0.1, "it is heard");
        assert!(note(&mut app, false) < 1e-3, "and let go");
        // it all goes at once, and comes back as it was
        let with = app.history.doc().clone();
        app.undo(false);
        assert!(app.history.doc().modules == before.modules);
        app.undo(true);
        assert!(app.history.doc() == &with);
        until(&mut app, "loads again", |a| up(a, m));
        assert!(app.history.doc() == &with, "loading changes nothing");
    }

    #[test]
    fn a_knob_turns_another_parameter() {
        let Some(mut app) = app() else { return };
        app.add_new(&Item::Plugin(test_plugs()[1].clone()));
        let m = module(&app, sat_modules::fx::PLUGIN).expect("added").id;
        until(&mut app, "loads", |a| up(a, m));
        let gain = |a: &App| a.history.doc().modules[&m].params["p1"];
        let (was, leak) = (gain(&app), app.playback.hosts.params(m)[2].clone());
        app.edit("knob", vec![Op::SetValue { target: knob_target(m, 0), value: 0.9 }]);
        // it has reached the plugin before the knob turns something else
        let blocks = std::cell::Cell::new(0);
        until(&mut app, "is heard", |_| blocks.replace(blocks.get() + 1) == 50);
        app.turn(m, "p1", PluginKnob { param: leak.id, name: leak.name.clone() });
        // the knob goes to where the parameter is, all in one step
        until(&mut app, "follows", |a| (gain(a) as f64 - leak.now).abs() < 1e-3);
        assert_eq!(app.history.doc().modules[&m].plugin_knobs[0].name, leak.name);
        app.undo(false);
        assert_eq!(gain(&app), 0.9);
        app.undo(false);
        assert_eq!(gain(&app), was);
    }

    #[test]
    fn what_is_done_in_a_window_is_saved_and_undone() {
        let Some(mut app) = app() else { return };
        app.add_new(&Item::Plugin(test_plugs()[0].clone()));
        let m = module(&app, PLUGIN_SYNTH).expect("added").id;
        until(&mut app, "loads", |a| up(a, m));
        app.press_plugin(m);
        until(&mut app, "opens or not", |a| !a.playback.hosts.opening(m));
        if !app.playback.hosts.views()[&m].open {
            eprintln!("skipped: no window here ({:?})", app.notice);
            return;
        }
        // this plugin moves its gain by itself when its third knob turns
        let value = |a: &App, k: &str| a.history.doc().modules[&m].params[k];
        let was = value(&app, "p1");
        app.edit("knob", vec![Op::SetValue { target: knob_target(m, 2), value: 0.5 }]);
        let steps = app.history.version();
        until(&mut app, "the knob follows", |a| value(a, "p1") != was);
        until(&mut app, "its state is kept", |a| a.history.doc().modules[&m].plugin_state.is_some());
        assert!(app.history.version() > steps);
        let (moved, state) = (value(&app, "p1"), app.history.doc().modules[&m].plugin_state.clone());
        // saved and opened again, the state is there
        let dir = std::env::temp_dir().join(format!("sat-window-{}", std::process::id()));
        let v = app.history.version();
        let p = app.project.save_as(&dir.join("song"), app.history.doc(), app.playback.pool.sounds(), v).unwrap();
        let name = state.clone().unwrap();
        assert!(p.join(states::DIR).join(format!("{name}.state")).exists());
        // one step takes back the move and what came with it
        app.undo(false);
        assert_eq!((value(&app, "p1"), app.history.doc().modules[&m].plugin_state.clone()), (was, None));
        app.undo(true);
        assert_eq!((value(&app, "p1"), app.history.doc().modules[&m].plugin_state.clone()), (moved, state));
        let _ = std::fs::remove_dir_all(dir);
    }
}
