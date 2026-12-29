//! The host process side: loads one plugin, reports what it is on stdout
//! (one JSON line), then plays blocks from the shared-memory region until
//! asked to quit or the engine goes away.
//!
//! Two threads, as plugins expect: the audio thread only plays blocks, and
//! the main thread does everything else (commands from the app, the
//! plugin's window, its timers and callbacks). What goes to the app is one
//! JSON line each, a [`Say`].

mod clap;
mod com;
mod vst3;
mod window;

/// The plugins in the file at `path`.
///
/// # Safety
/// Runs the library's code.
pub(crate) unsafe fn scan(path: &str) -> Result<Vec<crate::scan::Found>, String> {
    // SAFETY: per the caller.
    unsafe { if crate::is_vst3(path) { vst3::scan(path) } else { clap::scan(path) } }
}

/// Loads and activates the plugin `spec` names.
///
/// # Safety
/// Runs the plugin's code; on the main thread.
unsafe fn load(spec: &str, rate: f64, max_block: usize) -> Result<Halves, String> {
    // SAFETY: per the caller.
    unsafe { if crate::is_vst3(spec) { vst3::load(spec, rate, max_block) } else { clap::load(spec, rate, max_block) } }
}

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use sat_engine::{PlugEvent, Transport};

use crate::shm::{MAX_EVENTS, MAX_PARAMS, Shm};
use crate::{Command, Hello, Notice, ParamInfo, Reply, Say};
use window::Window;

/// The prefix that names a plugin built into the host.
pub const BUILTIN: &str = "builtin:";

/// The engine is gone: the pipe from the app closed.
static ORPHANED: AtomicBool = AtomicBool::new(false);

/// A parameter and a value, 0–1 across its range.
pub(crate) type Set = (u32, f64);

/// What a plugin asks of its host between blocks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Wish {
    /// Its window to be this size (physical pixels).
    Resize(u32, u32),
    /// Its window to close.
    Close,
    /// To be switched off and on again.
    Restart,
    /// Its delay changed.
    Latency,
    /// Its list of parameters changed.
    Params,
    /// Its parameters have other values, such as after a preset change.
    Values,
    /// Something in its state changed.
    Dirty,
}

/// One block for a plugin to play.
pub(crate) struct Block<'a> {
    /// Left and right input, `frames` samples each.
    pub input: [*const f32; 2],
    /// Left and right output, `frames` samples each.
    pub output: [*mut f32; 2],
    pub frames: usize,
    /// Parameters to set at its start.
    pub sets: &'a [Set],
    pub events: &'a [PlugEvent],
    pub song: &'a Transport,
}

/// A plugin's audio side, used on the audio thread alone.
///
/// # Safety
/// These run the plugin's code; the plugin must be active.
pub(crate) trait Audio: Send {
    unsafe fn start(&mut self);
    unsafe fn stop(&mut self);
    /// Plays a block. `moved` gets the parameters the plugin itself moved.
    unsafe fn process(&mut self, b: &Block<'_>, moved: &mut dyn FnMut(Set));
    /// Lets the plugin pass on parameter moves while nothing plays.
    unsafe fn idle(&mut self, moved: &mut dyn FnMut(Set));
}

/// A plugin's main side, used on the main thread alone.
///
/// # Safety
/// These run the plugin's code.
pub(crate) trait Main {
    fn name(&self) -> String;
    unsafe fn params(&mut self) -> Vec<ParamInfo>;
    unsafe fn latency(&mut self) -> u32;
    /// The value of a parameter now, 0–1.
    unsafe fn value(&mut self, id: u32) -> Option<f64>;
    /// How the plugin writes a value.
    unsafe fn text(&mut self, id: u32, v: f64) -> Option<String>;
    unsafe fn save(&mut self) -> Result<Vec<u8>, String>;
    unsafe fn load(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Timers and callbacks that are due; what the plugin wants done.
    unsafe fn tick(&mut self) -> Vec<Wish>;
    /// Off and on again; the audio side is stopped meanwhile.
    unsafe fn restart(&mut self) -> Result<(), String>;
    fn has_editor(&self) -> bool;
    /// Builds its editor in `parent`; returns its size in physical pixels.
    unsafe fn open(&mut self, parent: &window::Parent, scale: f64) -> Result<(u32, u32), String>;
    unsafe fn close(&mut self);
    unsafe fn resizable(&mut self) -> bool;
    /// Fits the editor to a window of this size; returns the size it took.
    unsafe fn resize(&mut self, w: u32, h: u32) -> (u32, u32);
    /// Files the plugin waits on, with their poll flags (Linux).
    fn fds(&self) -> Vec<(i32, u32)>;
    unsafe fn on_fd(&mut self, fd: i32, flags: u32);
    /// The end: nothing is called after this.
    unsafe fn destroy(&mut self);
}

/// Whether the audio side runs, for a restart.
const RUN: u8 = 0;
const PAUSE: u8 = 1;
const PAUSED: u8 = 2;

/// What the two threads share.
struct Shared {
    shm: Shm,
    state: AtomicU8,
    /// Every knob is to be sent to the plugin again.
    again: AtomicBool,
    /// Which parameter each knob turns, `u32::MAX` for none.
    knobs: [AtomicU32; MAX_PARAMS],
}

/// Runs the host: `args` are the region's file and the plugin (its file's
/// path, with `|` and an id if the file holds several, or a built-in one
/// such as `builtin:crash-test`) and which parameters its knobs turn (ids
/// with commas between, or none), or `--scan` and a plugin file. Returns
/// the exit code.
pub fn main(args: Vec<String>) -> i32 {
    let (shm, plugin, knobs) = match args.as_slice() {
        [scan, file] if scan == "--scan" => return crate::scan::main(file),
        [shm, plugin] => (shm, plugin, ""),
        [shm, plugin, knobs] => (shm, plugin, knobs.as_str()),
        _ => {
            eprintln!("usage: sat-plughost <shared memory file> <plugin> [knobs] | --scan <plugin file>");
            return 2;
        }
    };
    let shm = match Shm::open(Path::new(shm)) {
        Ok(s) => s,
        Err(e) => return fail(&format!("cannot map {shm}: {e}")),
    };
    let mut windows = window::Windows::default();
    windows.ready();
    // SAFETY: loading a plugin runs its code; that is what this process is for.
    let (mut main, audio) = match unsafe { load(plugin, shm.rate(), shm.max_block()) } {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };
    // commands come on stdin; when it closes (the app quit or crashed)
    // there is nobody left to play for
    let (tx, commands) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufRead::lines(std::io::stdin().lock()) {
            let Ok(line) = line else { break };
            let cmd = serde_json::from_str::<Command>(line.trim()).map_err(|e| e.to_string());
            if tx.send(cmd).is_err() {
                break;
            }
        }
        ORPHANED.store(true, Ordering::Relaxed);
    });
    let shared = Arc::new(Shared {
        shm,
        state: AtomicU8::new(RUN),
        again: AtomicBool::new(false),
        knobs: std::array::from_fn(|_| AtomicU32::new(u32::MAX)),
    });
    // SAFETY: on the main thread, as everything on `main` below.
    let params = unsafe { main.params() };
    let mut ids: Vec<u32> = knobs.split(',').filter_map(|k| k.parse().ok()).collect();
    if ids.is_empty() {
        ids = params.iter().filter(|p| p.shown).map(|p| p.id).collect();
    }
    for (k, id) in shared.knobs.iter().zip(ids) {
        k.store(id, Ordering::Relaxed);
    }
    let hello = Hello {
        ok: true,
        error: None,
        name: main.name(),
        params,
        latency: unsafe { main.latency() },
        editor: main.has_editor(),
    };
    let (moves, moved) = rtrb::RingBuffer::new(4096);
    let playing = {
        let shared = shared.clone();
        std::thread::Builder::new().name("audio".into()).spawn(move || play(&shared, audio, moves))
    };
    let Ok(playing) = playing else { return fail("cannot start a thread") };
    say(&hello);
    let mut h = Host {
        main,
        shared,
        moved,
        playing,
        window: None,
        touched: HashMap::new(),
        told: Instant::now(),
        texts: Default::default(),
        texted: Instant::now(),
        dirty: false,
    };
    h.run(&mut windows, &commands)
}

/// Writes one JSON line to stdout, at once.
fn say<T: serde::Serialize>(msg: &T) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", serde_json::to_string(msg).unwrap_or_default());
    let _ = out.flush();
}

fn fail(e: &str) -> i32 {
    say(&Hello { ok: false, error: Some(e.into()), ..Hello::default() });
    1
}

/// A loaded plugin, for the main thread and for the audio thread.
pub(crate) type Halves = (Box<dyn Main>, Box<dyn Audio>);

/// How long the main thread waits for a command before it looks after the
/// plugin again: with a window, and without.
const TICK: Duration = Duration::from_millis(8);
const IDLE_TICK: Duration = Duration::from_millis(20);
/// Long enough for a knob's value to have reached the plugin.
const SETTLED: Duration = Duration::from_millis(25);
/// How often the app hears about moved parameters.
const TELL: Duration = Duration::from_millis(33);

/// The main thread's side of a running plugin.
struct Host {
    main: Box<dyn Main>,
    shared: Arc<Shared>,
    /// Parameters the plugin moved itself, from the audio thread.
    moved: rtrb::Consumer<Set>,
    playing: std::thread::JoinHandle<()>,
    window: Option<Window>,
    /// Moves the app has not heard about.
    touched: HashMap<u32, f64>,
    told: Instant,
    /// What each knob last read, and the value that was for.
    texts: [(u32, f32); MAX_PARAMS],
    texted: Instant,
    dirty: bool,
}

impl Host {
    fn run(
        &mut self,
        windows: &mut window::Windows,
        commands: &std::sync::mpsc::Receiver<Result<Command, String>>,
    ) -> i32 {
        loop {
            if self.shared.shm.header().quit.load(Ordering::Acquire) != 0 || ORPHANED.load(Ordering::Relaxed) {
                break;
            }
            if self.playing.is_finished() {
                // the audio thread only ends early by failing
                return 101;
            }
            let fds = self.main.fds();
            let tick = if self.window.is_some() { TICK } else { IDLE_TICK };
            let cmd = if fds.is_empty() {
                match commands.recv_timeout(tick) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                for (fd, flags) in window::poll_fds(&fds, tick) {
                    // SAFETY: a file the plugin asked to be told about.
                    unsafe { self.main.on_fd(fd, flags) };
                }
                commands.try_recv().ok()
            };
            if let Some(cmd) = cmd {
                let id = cmd.as_ref().map_or(0, |c| c.id);
                let res = cmd.and_then(|c| self.obey(windows, c));
                say(&Say::Reply(Reply { id, ok: res.is_ok(), error: res.err() }));
            }
            // SAFETY: on the main thread.
            for wish in unsafe { self.main.tick() } {
                self.grant(wish);
            }
            self.look_after_window(windows);
            self.report();
        }
        self.close_window();
        // the audio thread sees the same and stops the plugin; one stuck in
        // it takes the process down with it
        let t = Instant::now();
        while !self.playing.is_finished() {
            if t.elapsed() > Duration::from_millis(150) {
                std::process::exit(0);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // SAFETY: the audio side is gone.
        unsafe { self.main.destroy() };
        0
    }

    fn obey(&mut self, windows: &mut window::Windows, cmd: Command) -> Result<(), String> {
        use crate::Do;
        match cmd.what {
            // SAFETY: on the main thread, as below.
            Do::Save(path) => unsafe { self.main.save() }
                .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| format!("cannot write {path}: {e}"))),
            Do::Load(path) => {
                let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
                let done = unsafe { self.main.load(&bytes) };
                self.dirty = false;
                self.texts = Default::default();
                self.shared.again.store(true, Ordering::Release);
                done
            }
            Do::Knobs(ids) => {
                for (k, id) in self.shared.knobs.iter().zip(ids.into_iter().chain(std::iter::repeat(u32::MAX))) {
                    k.store(id, Ordering::Relaxed);
                }
                self.texts = Default::default();
                self.compare();
                Ok(())
            }
            Do::Open(title) => {
                if let Some(w) = &self.window {
                    w.raise();
                    return Ok(());
                }
                if !self.main.has_editor() {
                    return Err(format!("{} has no window of its own", self.main.name()));
                }
                let mut w = windows.open(&title)?;
                let parent = w.parent()?;
                // SAFETY: the window outlives the editor in it.
                match unsafe { self.main.open(&parent, w.scale()) } {
                    Ok((x, y)) => {
                        w.fit(x, y, unsafe { self.main.resizable() });
                        w.show();
                        self.window = Some(w);
                        Ok(())
                    }
                    Err(e) => {
                        unsafe { self.main.close() };
                        Err(e)
                    }
                }
            }
            Do::Close => {
                self.close_window();
                Ok(())
            }
            Do::Front(on) => {
                if let Some(w) = &self.window {
                    w.float(on);
                }
                Ok(())
            }
        }
    }

    fn close_window(&mut self) {
        if let Some(w) = self.window.take() {
            // SAFETY: the editor goes before the window it is in.
            unsafe { self.main.close() };
            drop(w);
        }
    }

    fn look_after_window(&mut self, windows: &mut window::Windows) {
        for e in windows.events() {
            let Some(w) = &mut self.window else { continue };
            match e {
                window::Event::Closed => {
                    self.close_window();
                    say(&Say::Note(Notice::Closed));
                }
                window::Event::Resized(x, y) if w.size() != (x, y) => {
                    // SAFETY: the editor is open.
                    let (a, b) = unsafe { self.main.resize(x, y) };
                    w.took(x, y, a, b);
                }
                window::Event::Resized(..) => {}
                window::Event::Key(k) => say(&Say::Note(Notice::Key(k))),
            }
        }
    }

    fn grant(&mut self, wish: Wish) {
        match wish {
            Wish::Resize(w, h) => {
                if let Some(win) = &mut self.window {
                    win.resize(w, h);
                }
            }
            Wish::Close => {
                if self.window.is_some() {
                    self.close_window();
                    say(&Say::Note(Notice::Closed));
                }
            }
            Wish::Restart => {
                self.pause();
                // SAFETY: the audio side is stopped.
                let done = unsafe { self.main.restart() };
                self.shared.state.store(RUN, Ordering::Release);
                match done {
                    Ok(()) => self.grant(Wish::Latency),
                    Err(e) => eprintln!("plugin {}: {e}", self.main.name()),
                }
            }
            // SAFETY: on the main thread, as below.
            Wish::Latency => say(&Say::Note(Notice::Latency(unsafe { self.main.latency() }))),
            Wish::Params => say(&Say::Note(Notice::Params(unsafe { self.main.params() }))),
            Wish::Values => {
                self.dirty = true;
                self.compare();
            }
            Wish::Dirty => self.dirty = true,
        }
    }

    /// Tells of the parameters that are not where their knobs are, and stay
    /// there: one that is being automated is only a block behind.
    fn compare(&mut self) {
        let first = self.apart();
        if first.is_empty() {
            return;
        }
        std::thread::sleep(SETTLED);
        let again = self.apart();
        self.touched.extend(first.into_iter().filter(|x| again.contains(x)).map(|(id, _, v)| (id, v)));
    }

    /// Parameters that are not where their knob is: where that is, and
    /// where they are.
    fn apart(&mut self) -> Vec<(u32, f64, f64)> {
        let h = self.shared.shm.header();
        let knobs = self.shared.knobs.iter().enumerate();
        let ids = knobs.map(|(i, k)| (i, k.load(Ordering::Relaxed))).filter(|(_, id)| *id != u32::MAX);
        ids.filter_map(|(i, id)| {
            let sent = f32::from_bits(h.params[i].load(Ordering::Relaxed)) as f64;
            // SAFETY: on the main thread.
            let v = unsafe { self.main.value(id) }?;
            let same = (sent - v).abs().partial_cmp(&1e-4) == Some(std::cmp::Ordering::Less);
            (!same).then_some((id, sent, v))
        })
        .collect()
    }

    /// Has the audio thread stop the plugin, and waits until it has.
    fn pause(&self) {
        self.shared.state.store(PAUSE, Ordering::Release);
        let t = Instant::now();
        while self.shared.state.load(Ordering::Acquire) != PAUSED && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Tells the app what moved, a few times a second.
    fn report(&mut self) {
        while let Ok((id, v)) = self.moved.pop() {
            // a plugin with no window open moves nothing for a person
            if self.window.is_some() {
                self.touched.insert(id, v);
                self.dirty = true;
            }
        }
        if self.told.elapsed() >= TELL && (self.dirty || !self.touched.is_empty()) {
            self.told = Instant::now();
            for (id, v) in std::mem::take(&mut self.touched) {
                say(&Say::Note(Notice::Moved(id, v)));
            }
            if std::mem::take(&mut self.dirty) {
                say(&Say::Note(Notice::Dirty));
            }
        }
        if self.texted.elapsed() < Duration::from_millis(80) {
            return;
        }
        self.texted = Instant::now();
        for i in 0..MAX_PARAMS {
            let id = self.shared.knobs[i].load(Ordering::Relaxed);
            let v = f32::from_bits(self.shared.shm.header().params[i].load(Ordering::Relaxed));
            if id == u32::MAX || v.is_nan() || self.texts[i] == (id + 1, v) {
                continue;
            }
            self.texts[i] = (id + 1, v);
            // SAFETY: on the main thread.
            if let Some(text) = unsafe { self.main.text(id, v as f64) } {
                say(&Say::Note(Notice::Text(i, text)));
            }
        }
    }
}

/// The audio thread: wait for a request, play it, answer.
fn play(shared: &Shared, mut plugin: Box<dyn Audio>, mut moves: rtrb::Producer<Set>) {
    // in step with the engine's own thread, which waits for this one
    #[cfg(target_os = "linux")]
    let _ = thread_priority::set_thread_priority_and_policy(
        thread_priority::thread_native_id(),
        thread_priority::ThreadPriority::Crossplatform(70u8.try_into().unwrap()),
        thread_priority::ThreadSchedulePolicy::Realtime(thread_priority::RealtimeThreadSchedulePolicy::Fifo),
    );
    #[cfg(not(target_os = "linux"))]
    let _ = thread_priority::set_current_thread_priority(thread_priority::ThreadPriority::Max);
    clap::AUDIO.set(true);
    let shm = &shared.shm;
    let h = shm.header();
    // from `done`, not `req`: the engine may send a block before this starts
    let mut last = h.done.load(Ordering::Acquire);
    let mut seen = u32::MAX;
    let mut values = [(u32::MAX, f32::NAN); MAX_PARAMS];
    let mut sets: Vec<Set> = Vec::with_capacity(MAX_PARAMS);
    // SAFETY (here and below): the main thread has activated the plugin,
    // and leaves its audio side alone while this runs.
    unsafe { plugin.start() };
    loop {
        h.heartbeat.fetch_add(1, Ordering::Relaxed);
        if h.quit.load(Ordering::Acquire) != 0 || ORPHANED.load(Ordering::Relaxed) {
            break;
        }
        if shared.state.load(Ordering::Acquire) == PAUSE {
            unsafe { plugin.stop() };
            shared.state.store(PAUSED, Ordering::Release);
            while shared.state.load(Ordering::Acquire) != RUN {
                h.heartbeat.fetch_add(1, Ordering::Relaxed);
                if h.quit.load(Ordering::Acquire) != 0 || ORPHANED.load(Ordering::Relaxed) {
                    return;
                }
                // blocks asked for meanwhile are silent
                let req = h.req.load(Ordering::Acquire);
                if req != last {
                    silence(shm);
                    h.done.store(req, Ordering::Release);
                    shm.to_engine.ring(&h.done);
                    last = req;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            unsafe { plugin.start() };
        }
        if !shm.to_host.wait(&h.req, last, Duration::from_millis(50)) {
            unsafe {
                plugin.idle(&mut |s| {
                    let _ = moves.push(s);
                })
            };
            continue;
        }
        let req = h.req.load(Ordering::Acquire);
        // knobs that turned, or turn another parameter now
        sets.clear();
        let seq = h.param_seq.load(Ordering::Acquire);
        if shared.again.swap(false, Ordering::AcqRel) {
            seen = u32::MAX;
            values.iter_mut().for_each(|v| v.1 = f32::NAN);
        }
        for (i, v) in values.iter_mut().enumerate() {
            let id = shared.knobs[i].load(Ordering::Relaxed);
            if id != v.0 {
                // what it reads is for the parameter it turned before
                *v = (id, f32::from_bits(h.params[i].load(Ordering::Relaxed)));
                if seen == u32::MAX {
                    v.1 = f32::NAN;
                }
            }
            if (seq == seen && seen != u32::MAX) || id == u32::MAX {
                continue;
            }
            let x = f32::from_bits(h.params[i].load(Ordering::Relaxed));
            if !x.is_nan() && x.to_bits() != v.1.to_bits() {
                // asked to send everything again, it sends its own too
                let own = !v.1.is_nan() && h.own[i].load(Ordering::Relaxed) != 0;
                v.1 = x;
                if !own {
                    sets.push((id, x.clamp(0.0, 1.0) as f64));
                }
            }
        }
        seen = seq;
        let frames = (h.frames.load(Ordering::Relaxed) as usize).min(shm.max_block());
        // the engine wrote this block and waits until `done`
        unsafe {
            let score = &*shm.score();
            let b = Block {
                input: [shm.buffer(0), shm.buffer(1)],
                output: [shm.buffer(2), shm.buffer(3)],
                frames,
                sets: &sets,
                events: &score.events[..(score.count as usize).min(MAX_EVENTS)],
                song: &score.song,
            };
            plugin.process(&b, &mut |(id, v)| {
                // a move that only repeats what a knob sent is no news
                let echo = values.iter().any(|(k, x)| *k == id && (*x as f64 - v).abs() < 1e-4);
                if !echo {
                    let _ = moves.push((id, v));
                }
            });
        }
        h.done.store(req, Ordering::Release);
        shm.to_engine.ring(&h.done);
        last = req;
    }
    unsafe { plugin.stop() };
}

/// Fills the region's output with silence.
fn silence(shm: &Shm) {
    for k in 2..4 {
        // SAFETY: the engine waits for this side to answer.
        unsafe { std::ptr::write_bytes(shm.buffer(k), 0, shm.max_block()) };
    }
}
