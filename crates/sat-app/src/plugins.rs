//! The plugins of the open project: one host process per plugin module,
//! started when the module gets a plugin and kept across recompiles, so
//! editing the set never restarts a plugin.
//!
//! Hosts load beside the interface: a module is silent (or lets its input
//! through) until its plugin is there. The document names the state each
//! plugin is in (see [`crate::states`]) and which parameters the module's
//! knobs turn; [`Hosts::poll`] brings the hosts in line with it, and says
//! what was done in the plugins' own windows. Renders use a second set of
//! hosts that start from what the document says and wait for every block.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use sat_doc::{Document, Module, ModuleId, PluginKnob};
use sat_modules::instrument::{PLUGIN_KNOBS, hosts_plugin};
use sat_plug::{Do, Notice, ParamInfo, PlugHost, Status};
use sat_ui::patch::{PluginState, PluginView, PluginViews};

use crate::states;

/// A window's changes are taken in once nothing has moved for this long...
const SETTLED: Duration = Duration::from_millis(400);
/// ...or after this long, if something always moves.
const AT_LAST: Duration = Duration::from_secs(3);
/// What a plugin says of itself this soon after it was given a state is
/// about that.
const AFTER_LOAD: Duration = Duration::from_millis(300);

/// How a module's plugin is.
enum Run {
    Loading(Receiver<Result<Loaded, String>>),
    Up(Box<PlugHost>),
    Failed(String),
}

/// A plugin fresh from its loading thread.
struct Loaded {
    host: PlugHost,
    /// The state it is in.
    state: Option<String>,
    /// The state it came with, if it was given none.
    first: Option<String>,
}

/// One plugin module's host.
struct Slot {
    plugin: String,
    rate: f64,
    run: Run,
    status: Status,
    /// The parameters its knobs turn, as it was last told.
    knobs: Vec<u32>,
    /// The state it was given or last said it was in.
    state: Option<String>,
    first: Option<String>,
    /// The state being written, by command, and where.
    saving: Option<(u32, PathBuf)>,
    /// Something changed in its window: when first, and when last.
    dirty: Option<(Instant, Instant)>,
    /// Something changed by itself: taken in when the project is saved.
    loose: bool,
    /// The state being given to it, by command.
    giving: Option<u32>,
    deaf_until: Option<Instant>,
    /// Something was said meanwhile.
    missed: bool,
    /// It was given a state while its window was open: when.
    given: Option<Instant>,
    /// Its window is open.
    open: bool,
    opening: Option<u32>,
    /// What each knob reads, as the plugin writes it.
    texts: [String; PLUGIN_KNOBS],
    /// The parameter last moved in its window.
    last: Option<u32>,
}

/// Something that happened to a plugin.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// It is there: to be compiled in. With what its knobs turn, when the
    /// document does not say, and where they are if it was just picked.
    Loaded(ModuleId, Vec<(PluginKnob, Option<f32>)>),
    /// It was just picked, and it has a window to show.
    Picked(ModuleId),
    /// Knob `.1` turns a parameter that was moved in the window, to this.
    Moved(ModuleId, usize, f32),
    /// It is in this state now.
    State(ModuleId, String),
    /// It is late by another amount.
    Latency,
    /// The space bar was pressed in its window.
    Play,
    /// To tell the user.
    Said(String),
    /// It looks different.
    Changed,
}

/// The hosts, by plugin module.
#[derive(Default)]
pub struct Hosts {
    slots: HashMap<ModuleId, Slot>,
    /// Hosts for an offline render: processors wait for every block.
    offline: bool,
    /// Modules whose plugin was just picked: their knobs take its values.
    picked: HashSet<ModuleId>,
}

/// A plugin's text for a value, with no more decimals than say something:
/// many write every one a float has.
fn short(text: &str) -> String {
    let t = text.trim();
    let end = t.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(t.len());
    let (num, unit) = t.split_at(end);
    match (num.split_once('.'), num.parse::<f64>()) {
        (Some((whole, part)), Ok(v)) if part.len() > 2 => {
            let digits = whole.trim_start_matches(['-', '+']).len();
            format!("{v:.*}{unit}", 3usize.saturating_sub(digits).max(usize::from(digits < 4)))
        }
        _ => t.to_string(),
    }
}

/// A plugin that takes the keyboard on a new state does so within this.
const GRABS: Duration = Duration::from_millis(1000);

/// The binary a plugin runs in: this one, as `signals --plughost`.
pub fn exe() -> PathBuf {
    let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("signals"));
    // unit tests run from somewhere in target/<profile>, where the app is
    #[cfg(test)]
    if let Some(app) =
        me.ancestors().skip(1).map(|d| d.join(format!("signals{}", std::env::consts::EXE_SUFFIX))).find(|p| p.is_file())
    {
        return app;
    }
    me
}

/// The arguments that make [`exe`] a host.
pub const HOST_ARGS: [&str; 1] = ["--plughost"];

/// Has the plugin say what state it is in, and keeps that.
fn take_state(host: &mut PlugHost) -> Result<String, String> {
    let f = states::fresh().map_err(|e| e.to_string())?;
    host.save_state(&f)?;
    states::keep(&f).map_err(|e| e.to_string())
}

/// Starts a host and gives it its state; takes a while.
fn load(plugin: &str, knobs: &[u32], rate: f64, max_block: usize, state: Option<String>) -> Result<Loaded, String> {
    let mut host = PlugHost::spawn(&exe(), &HOST_ARGS, plugin, knobs, rate, max_block)?;
    let mut first = None;
    match state.as_deref().map(states::file) {
        // (a plugin without a state to save has none to go back to)
        None => first = take_state(&mut host).ok(),
        Some(None) => eprintln!("plugin {}: the project does not have its settings", host.hello.name),
        Some(Some(f)) => {
            if let Err(e) = host.load_state(&f) {
                eprintln!("plugin {}: {e}", host.hello.name);
            }
        }
    }
    Ok(Loaded { host, state: state.or_else(|| first.clone()), first })
}

fn ids(m: &Module) -> Vec<u32> {
    m.plugin_knobs.iter().map(|k| k.param).collect()
}

/// The parameters a plugin's knobs turn when nobody has said which.
fn usual(params: &[ParamInfo]) -> impl Iterator<Item = &ParamInfo> {
    params.iter().filter(|p| p.shown).take(PLUGIN_KNOBS)
}

/// Ends a host beside the interface: some take their time.
fn retire(run: Run) {
    if let Run::Up(h) = run {
        std::thread::spawn(move || drop(h));
    }
}

impl Slot {
    fn start(m: &Module, plugin: &str, rate: f64, max_block: usize) -> Slot {
        let (tx, rx) = std::sync::mpsc::channel();
        let (p, knobs, state) = (plugin.to_string(), ids(m), m.plugin_state.clone());
        let (k, s) = (knobs.clone(), state.clone());
        std::thread::spawn(move || {
            // nobody waits for it when the module has gone meanwhile
            let _ = tx.send(load(&p, &k, rate, max_block, s));
        });
        Slot {
            plugin: plugin.into(),
            rate,
            run: Run::Loading(rx),
            status: Status::Running,
            knobs,
            state,
            first: None,
            saving: None,
            dirty: None,
            loose: false,
            giving: None,
            deaf_until: None,
            missed: false,
            given: None,
            open: false,
            opening: None,
            texts: Default::default(),
            last: None,
        }
    }

    fn host(&self) -> Option<&PlugHost> {
        if let Run::Up(h) = &self.run { Some(h) } else { None }
    }

    /// Takes in what the loading thread came to. True when that is new.
    fn arrive(&mut self, r: Result<Result<Loaded, String>, TryRecvError>) -> bool {
        match r {
            Err(TryRecvError::Empty) => return false,
            Err(_) => self.run = Run::Failed("something went wrong inside".into()),
            Ok(Err(e)) => {
                eprintln!("plugin {}: {e}", self.plugin);
                self.run = Run::Failed(e);
            }
            Ok(Ok(l)) => {
                self.run = Run::Up(Box::new(l.host));
                self.state = l.state;
                self.first = l.first;
                self.deaf_until = Some(Instant::now() + AFTER_LOAD);
            }
        }
        true
    }

    /// Waits until it has loaded, or has not.
    fn wait(&mut self) {
        if let Run::Loading(rx) = &self.run {
            let r = rx.recv().map_err(|_| TryRecvError::Disconnected);
            self.arrive(r);
        }
    }

    /// Brings the host in line with its module.
    fn follow(&mut self, m: &Module) {
        let Run::Up(h) = &mut self.run else { return };
        let mut knobs = ids(m);
        if knobs.is_empty() {
            knobs = usual(&h.hello.params).map(|p| p.id).collect();
        }
        if knobs != self.knobs && h.send(Do::Knobs(knobs.clone())).is_ok() {
            self.knobs = knobs;
            self.texts = Default::default();
            // it answers with where the parameters are
            self.deaf_until = None;
        }
        let want = m.plugin_state.as_ref().or(self.first.as_ref());
        if want.is_some() && want != self.state.as_ref() {
            // (undo went back past what was done in the window)
            if let Some(f) = want.and_then(|s| states::file(s)) {
                self.giving = h.send(Do::Load(f.to_string_lossy().into_owned())).ok();
            }
            self.given = self.open.then(Instant::now);
            self.state = want.cloned();
            (self.saving, self.dirty, self.loose) = (None, None, false);
            self.deaf_until = Some(Instant::now() + AFTER_LOAD);
        }
    }

    /// What a running plugin has to say.
    fn listen(&mut self, id: ModuleId, out: &mut Vec<News>) {
        let Run::Up(h) = &mut self.run else { return };
        let now = Instant::now();
        if let Some(r) = self.giving.and_then(|cmd| h.reply(cmd)) {
            self.giving = None;
            self.deaf_until = Some(now + AFTER_LOAD);
            if let Err(e) = r {
                out.push(News::Said(e));
            }
        }
        let deaf = self.giving.is_some() || self.deaf_until.is_some_and(|t| now < t);
        if !deaf && std::mem::take(&mut self.missed) {
            let _ = h.send(Do::Knobs(self.knobs.clone()));
        }
        while let Some(n) = h.notice() {
            match n {
                // most likely the state it was given, but its window is there
                // to be used: asked again afterwards
                Notice::Moved(..) | Notice::Dirty if deaf => self.missed |= self.open,
                Notice::Moved(param, v) => {
                    if self.open {
                        self.last = Some(param);
                        // (the word that something changed may have been missed)
                        self.dirty = Some((self.dirty.map_or(now, |d| d.0), now));
                    }
                    if let Some(k) = self.knobs.iter().take(PLUGIN_KNOBS).position(|p| *p == param) {
                        h.came_from_plugin(k, v as f32);
                        // only where it ended up counts
                        out.retain(|n| !matches!(n, News::Moved(m, i, _) if *m == id && *i == k));
                        out.push(News::Moved(id, k, v as f32));
                    }
                }
                Notice::Dirty if self.open => {
                    self.dirty = Some((self.dirty.map_or(now, |d| d.0), now));
                }
                Notice::Dirty => self.loose = true,
                Notice::Text(k, t) => {
                    let t = short(&t);
                    if let Some(x) = self.texts.get_mut(k).filter(|x| **x != t) {
                        *x = t;
                        out.push(News::Changed);
                    }
                }
                Notice::Closed => {
                    self.open = false;
                    out.push(News::Changed);
                }
                Notice::Latency(_) => out.push(News::Latency),
                Notice::Params(_) => out.push(News::Changed),
                Notice::Key(_) => out.push(News::Play),
            }
        }
        if let Some(cmd) = self.opening
            && let Some(r) = h.reply(cmd)
        {
            self.opening = None;
            if let Err(e) = r {
                self.open = false;
                out.push(News::Said(e));
            }
            out.push(News::Changed);
        }
        // what was changed in the window becomes a state of its own
        let due = |d: (Instant, Instant)| now.duration_since(d.1) >= SETTLED || now.duration_since(d.0) >= AT_LAST;
        if self.saving.is_none()
            && self.dirty.is_some_and(due)
            && let Ok(f) = states::fresh()
        {
            self.dirty = None;
            self.saving = h.send(Do::Save(f.to_string_lossy().into_owned())).ok().map(|c| (c, f));
        }
        if let Some((cmd, f)) = &self.saving
            && let Some(r) = h.reply(*cmd)
        {
            let name = r.and_then(|()| states::keep(f).map_err(|e| e.to_string()));
            self.saving = None;
            if let Ok(s) = name
                && self.state.as_ref() != Some(&s)
            {
                self.state = Some(s.clone());
                out.push(News::State(id, s));
            }
        }
        let status = h.status();
        if status != std::mem::replace(&mut self.status, status) {
            if status == Status::Crashed {
                (self.open, self.opening, self.saving, self.dirty, self.giving) = (false, None, None, None, None);
                out.push(News::Said(format!("{} crashed: click it to start it again", h.hello.name)));
            }
            out.push(News::Changed);
        }
    }
}

impl Hosts {
    /// Hosts for an offline render of `doc` (blocks of
    /// [`sat_compile::RENDER_BLOCK`]), all loaded.
    pub fn for_render(doc: &Document, rate: f64) -> Hosts {
        let mut h = Hosts { offline: true, ..Hosts::default() };
        h.sync(doc, rate, sat_compile::RENDER_BLOCK);
        h.wait();
        h
    }

    /// Waits until every plugin has loaded, or has not.
    pub fn wait(&mut self) {
        self.slots.values_mut().for_each(Slot::wait);
    }

    /// Starts hosts for plugin modules that need one and stops those whose
    /// module is gone, hosts another plugin now or runs at another rate.
    pub fn sync(&mut self, doc: &Document, rate: f64, max_block: usize) {
        let gone = |id: &ModuleId, s: &Slot| {
            doc.modules.get(id).and_then(|m| m.plugin.as_deref()) != Some(s.plugin.as_str()) || s.rate != rate
        };
        let ids: Vec<ModuleId> = self.slots.iter().filter(|(id, s)| gone(id, s)).map(|(id, _)| *id).collect();
        for id in ids {
            self.slots.remove(&id).into_iter().for_each(|s| retire(s.run));
        }
        self.picked.retain(|id| doc.modules.contains_key(id));
        for m in doc.modules.values().filter(|m| hosts_plugin(&m.kind)) {
            if let Some(p) = &m.plugin {
                self.slots.entry(m.id).or_insert_with(|| Slot::start(m, p, rate, max_block));
            }
        }
    }

    /// Module `id`'s plugin is about to be one just picked: its knobs start
    /// where the plugin has them.
    pub fn pick(&mut self, id: ModuleId) {
        self.picked.insert(id);
    }

    /// Starts `module`'s plugin again, in the state the document has.
    pub fn restart(&mut self, module: ModuleId) {
        // (the next sync does)
        self.slots.remove(&module).into_iter().for_each(|s| retire(s.run));
    }

    /// Takes in what loaded, brings the hosts in line with `doc` and
    /// returns what happened. Moves of a plugin whose module is locked by
    /// something else (a drag) wait their turn at the caller.
    pub fn poll(&mut self, doc: &Document) -> Vec<News> {
        let mut out = Vec::new();
        for (id, slot) in &mut self.slots {
            let Some(m) = doc.modules.get(id) else { continue };
            if let Run::Loading(rx) = &slot.run {
                let r = rx.try_recv();
                if !slot.arrive(r) {
                    continue;
                }
                let mut knobs = Vec::new();
                let mut show = false;
                if let Some(h) = slot.host() {
                    eprintln!("plugin: {} ({} parameters)", h.hello.name, h.hello.params.len());
                    let picked = self.picked.remove(id);
                    show = picked && h.hello.editor;
                    if m.plugin_knobs.is_empty() {
                        let knob = |p: &ParamInfo| PluginKnob { param: p.id, name: p.name.clone() };
                        knobs = usual(&h.hello.params).map(|p| (knob(p), picked.then_some(p.now as f32))).collect();
                    }
                    slot.knobs = if knobs.is_empty() { ids(m) } else { knobs.iter().map(|k| k.0.param).collect() };
                }
                out.push(News::Loaded(*id, knobs));
                if show {
                    out.push(News::Picked(*id));
                }
            }
            slot.follow(m);
            slot.listen(*id, &mut out);
        }
        out
    }

    /// When [`Hosts::poll`] has to be called again.
    pub fn next_wake(&self) -> Option<Instant> {
        let busy = |s: &Slot| {
            matches!(s.run, Run::Loading(_))
                || s.open
                || s.opening.is_some()
                || s.saving.is_some()
                || s.giving.is_some()
                || s.dirty.is_some()
        };
        let soon = if self.slots.values().any(busy) { 30 } else { 1000 };
        (!self.slots.is_empty()).then(|| Instant::now() + Duration::from_millis(soon))
    }

    /// The states of plugins that have changed in ways the document does
    /// not know, by asking each now.
    pub fn settle(&mut self) -> Vec<(ModuleId, String)> {
        let mut out = Vec::new();
        for (id, s) in &mut self.slots {
            let Run::Up(h) = &mut s.run else { continue };
            if !(s.loose || s.dirty.is_some() || s.saving.is_some()) || h.status() != Status::Running {
                continue;
            }
            (s.saving, s.dirty, s.loose) = (None, None, false);
            match take_state(h) {
                Ok(n) if s.state.as_ref() != Some(&n) => {
                    s.state = Some(n.clone());
                    out.push((*id, n));
                }
                Ok(_) => {}
                Err(e) => eprintln!("plugin {}: {e}", h.hello.name),
            }
        }
        out
    }

    /// Opens `module`'s window under `title`, or closes it. Says why not.
    pub fn toggle_window(&mut self, module: ModuleId, title: &str) -> Result<(), String> {
        let Some(s) = self.slots.get_mut(&module) else { return Ok(()) };
        let Run::Up(h) = &mut s.run else { return Ok(()) };
        if s.open {
            s.open = false;
            return h.send(Do::Close).map(|_| ());
        }
        if !h.hello.editor {
            return Err(format!("{} has no window of its own: its knobs are on the card", h.hello.name));
        }
        s.opening = Some(h.send(Do::Open(title.into()))?);
        s.open = true;
        Ok(())
    }

    /// Did a plugin just take the keyboard because it was given a state?
    /// Some do, and the next undo would go to them. Said once a state.
    pub fn grabbed(&mut self) -> bool {
        let mut it = false;
        for s in self.slots.values_mut() {
            it |= s.given.take().is_some_and(|t| t.elapsed() < GRABS);
        }
        it
    }

    /// Is `module`'s window about to open?
    #[cfg(test)]
    pub fn opening(&self, module: ModuleId) -> bool {
        self.slots.get(&module).is_some_and(|s| s.opening.is_some())
    }

    /// Keeps the windows above the app's while it has the focus.
    pub fn front(&mut self, on: bool) {
        for s in self.slots.values_mut().filter(|s| s.open) {
            if let Run::Up(h) = &mut s.run {
                let _ = h.send(Do::Front(on));
            }
        }
    }

    /// Does `module`'s plugin not run (crashed, hung or never started)?
    pub fn down(&self, module: ModuleId) -> bool {
        self.slots.get(&module).is_none_or(|s| match s.run {
            Run::Loading(_) => false,
            Run::Up(_) => s.status != Status::Running,
            Run::Failed(_) => true,
        })
    }

    /// The parameters of `module`'s plugin that can have a knob.
    pub fn params(&self, module: ModuleId) -> Vec<&ParamInfo> {
        let host = self.slots.get(&module).and_then(Slot::host);
        host.map_or_else(Vec::new, |h| h.hello.params.iter().filter(|p| p.shown).collect())
    }

    /// The parameter last moved in `module`'s window.
    pub fn last_moved(&self, module: ModuleId) -> Option<&ParamInfo> {
        let s = self.slots.get(&module)?;
        s.host()?.hello.params.iter().find(|p| Some(p.id) == s.last && p.shown)
    }

    /// What each plugin module shows.
    pub fn views(&self) -> PluginViews {
        self.slots
            .iter()
            .map(|(id, s)| {
                let state = match (&s.run, s.status) {
                    (Run::Loading(_), _) => PluginState::Loading,
                    (Run::Failed(e), _) => PluginState::Failed(e.clone()),
                    (Run::Up(_), Status::Running) => PluginState::Running,
                    (Run::Up(_), Status::Hung) => PluginState::Hung,
                    (Run::Up(_), Status::Crashed) => PluginState::Crashed,
                };
                let name = s.host().map_or_else(String::new, |h| h.hello.name.clone());
                let window = s.host().is_some_and(|h| h.hello.editor);
                (*id, PluginView { name, texts: s.texts.to_vec(), state, window, open: s.open })
            })
            .collect()
    }
}

impl sat_compile::Plugins for Hosts {
    fn processor(&self, module: ModuleId) -> Option<Box<dyn sat_engine::External>> {
        let h = self.slots.get(&module)?.host()?;
        Some(Box::new(if self.offline { h.offline_processor() } else { h.processor() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_value_texts_are_shortened() {
        for (from, to) in [
            ("0.000000", "0.00"),
            ("80.0000", "80.0"),
            ("89.99999 %", "90.0 %"),
            ("-12.3456 dB", "-12.3 dB"),
            ("7600.000 Hz", "7600 Hz"),
            ("1.5 s", "1.5 s"),
            ("Small Hall", "Small Hall"),
            ("1.2.3456", "1.2.3456"),
            ("", ""),
        ] {
            assert_eq!(short(from), to, "{from}");
        }
    }
}
