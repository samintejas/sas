//! Plugin hosting.
//!
//! Plugins never load in the app. Each runs in a host process (the
//! `sat-plughost` binary, or the app re-run with `--plughost`) and swaps
//! audio with the engine through a shared-memory region in the same block,
//! so hosting adds no latency of its own (a plugin that looks ahead says by
//! how much when it loads, and the engine holds the other tracks back). The engine writes a block's input, wakes the
//! host and waits for its output within a budget; a host that dies or
//! hangs leaves its node silent and the rest of the set playing.
//!
//! Control goes as JSON lines: the host says what the plugin is called and
//! what parameters it has when it has loaded it ([`Hello`]), then answers
//! commands on its stdin ([`Command`]) and tells of what happens in the
//! plugin's own window ([`Notice`]).
//!
//! Offline renders use a [`PlugHost::offline_processor`], which waits for
//! each block as long as the plugin needs instead of dropping it.
//!
//! [`testplug`] is a crash-test plugin built into the host (as
//! `builtin:crash-test`; `builtin:late-test` is the same one, late, and
//! `builtin:synth-test` a small instrument).

pub mod host;
pub mod scan;
pub mod shm;
pub mod testplug;
pub mod wake;

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use sat_engine::{PlugEvent, Transport};
use serde::{Deserialize, Serialize};

use shm::{MAX_EVENTS, MAX_PARAMS, Shm};

/// What a host reports once it has loaded its plugin.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Hello {
    /// Loaded and running.
    pub ok: bool,
    /// Why not.
    pub error: Option<String>,
    /// The plugin's name.
    pub name: String,
    /// Its parameters, in order.
    pub params: Vec<ParamInfo>,
    /// How late its output is, in samples, as it says once it is active.
    pub latency: u32,
    /// It has a window of its own.
    pub editor: bool,
}

/// A command to a host, sent as one JSON line on its stdin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Command {
    /// Named in the answer.
    pub id: u32,
    /// What to do.
    pub what: Do,
}

/// What a [`Command`] asks for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Do {
    /// Write the plugin's state to this file.
    Save(String),
    /// Give the plugin the state in this file.
    Load(String),
    /// The parameters the knobs turn from now on, by id. Those that are not
    /// where their knob is are told of as moved.
    Knobs(Vec<u32>),
    /// Show the plugin's window, under this title.
    Open(String),
    /// Close it.
    Close,
    /// Keep it above other windows, or not.
    Front(bool),
}

/// What a host says after its [`Hello`], one JSON line each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Say {
    /// The answer to a command.
    Reply(Reply),
    /// Something happened.
    Note(Notice),
}

/// A host's answer to a [`Command`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    /// The command's id.
    pub id: u32,
    /// Done.
    pub ok: bool,
    /// Why not.
    pub error: Option<String>,
}

/// Something that happened in a plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Notice {
    /// A parameter was moved in the plugin's window: its id and value, 0–1.
    Moved(u32, f64),
    /// What a knob reads, as the plugin writes it.
    Text(usize, String),
    /// The plugin's state is not what it was last saved as.
    Dirty,
    /// The window was closed.
    Closed,
    /// The plugin's delay is this many samples now.
    Latency(u32),
    /// The plugin's parameters are these now.
    Params(Vec<ParamInfo>),
    /// A key pressed in the window that the plugin did not take.
    Key(String),
}

/// One plugin parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamInfo {
    /// The plugin's id for it.
    pub id: u32,
    /// Name.
    pub name: String,
    /// The group it is in, if any.
    pub group: String,
    /// Default, 0–1 across its range.
    pub default: f64,
    /// What it was when this was asked.
    #[serde(default)]
    pub now: f64,
    /// Worth a knob: not hidden, read-only or a bypass switch.
    pub shown: bool,
}

/// A plugin as a module names it: its file, and its id there after a `|`
/// if it is not simply the first in it.
pub fn split_spec(spec: &str) -> (&str, Option<&str>) {
    match spec.rsplit_once('|') {
        Some((path, id)) if !id.is_empty() => (path, Some(id)),
        _ => (spec, None),
    }
}

/// Is the plugin `spec` names a VST3 one (rather than CLAP)?
pub fn is_vst3(spec: &str) -> bool {
    Path::new(split_spec(spec).0).extension().is_some_and(|x| x.eq_ignore_ascii_case("vst3"))
}

/// How many frames the audio device asks for at a time, or 0 if unknown:
/// how much a plugin's slow block may lean on its quick ones.
static BUFFER: AtomicU32 = AtomicU32::new(0);

/// Says how many frames the audio device asks for at a time.
pub fn set_buffer(frames: usize) {
    BUFFER.store(frames as u32, Ordering::Relaxed);
}

/// How a host is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Running.
    Running,
    /// Stuck inside the plugin for over a second: its node is silent.
    Hung,
    /// The process ended.
    Crashed,
}

const RUNNING: u8 = 0;
const CRASHED: u8 = 2;

/// A host whose loop has not moved for this long is hung.
pub const HANG_TIME: Duration = Duration::from_secs(1);

/// The most latency (samples) a plugin is believed about.
pub const MAX_LATENCY: u32 = 1 << 18;

/// How long a host may take to load its plugin.
pub const LOAD_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a host may take to answer a command.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

/// How long an offline render waits for one block before giving up on the
/// plugin (it is hung).
pub const OFFLINE_BUDGET: Duration = Duration::from_secs(5);

/// A running host process, owned by the app (not the audio thread).
pub struct PlugHost {
    child: Child,
    stdin: Option<std::process::ChildStdin>,
    /// What the host says.
    said: std::sync::mpsc::Receiver<Say>,
    shm: Arc<Shm>,
    link: Arc<Link>,
    /// The heartbeat last seen, and when it last moved.
    beat: (u64, Instant),
    next: u32,
    notices: VecDeque<Notice>,
    replies: Vec<Reply>,
    /// What the host reported, kept up to date.
    pub hello: Hello,
}

/// What a host's processors share with it on this side.
struct Link {
    state: AtomicU8,
    /// Per knob, the value the engine last had, and one that came from the
    /// plugin itself, which is not sent back to it (f32 bits).
    had: [AtomicU32; MAX_PARAMS],
    own: [AtomicU32; MAX_PARAMS],
}

/// Not a number any knob has.
const UNSET: u32 = u32::MAX;

static NEXT: AtomicU32 = AtomicU32::new(0);

impl PlugHost {
    /// Starts `exe` (with `args` before the host's own, such as
    /// `--plughost`) hosting `plugin` for blocks of up to `max_block`
    /// frames at `rate`, and waits until it has loaded it. The knobs turn
    /// the parameters `knobs` (none: the first ones).
    pub fn spawn(
        exe: &Path,
        args: &[&str],
        plugin: &str,
        knobs: &[u32],
        rate: f64,
        max_block: usize,
    ) -> Result<PlugHost, String> {
        let name = format!("sat-plug-{}-{}.shm", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        let shm = Arc::new(Shm::create(&path, max_block, rate).map_err(|e| format!("shared memory: {e}"))?);
        let knobs: Vec<String> = knobs.iter().map(u32::to_string).collect();
        let mut child = std::process::Command::new(exe)
            .args(args)
            .arg(&path)
            .arg(plugin)
            .arg(knobs.join(","))
            // the host quits when this pipe closes, even if the app crashed
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
        let out = child.stdout.take().ok_or("no stdout")?;
        let stdin = child.stdin.take();
        let (hi, hello) = std::sync::mpsc::channel::<Hello>();
        let (tx, said) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut greeted = false;
            // a plugin may print lines of its own: those are not ours
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if !greeted {
                    if let Ok(h) = serde_json::from_str(line.trim()) {
                        greeted = true;
                        let _ = hi.send(h);
                    }
                } else if let Ok(s) = serde_json::from_str(line.trim())
                    && tx.send(s).is_err()
                {
                    break;
                }
            }
        });
        let hello = match hello.recv_timeout(LOAD_TIMEOUT) {
            Ok(h) => h,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match e {
                    std::sync::mpsc::RecvTimeoutError::Timeout => {
                        format!("{plugin} did not load within {} s", LOAD_TIMEOUT.as_secs())
                    }
                    _ => format!("{plugin}: the host stopped while loading it"),
                });
            }
        };
        if !hello.ok {
            let _ = child.wait();
            return Err(hello.error.unwrap_or_else(|| "the plugin failed to load".into()));
        }
        let beat = (shm.header().heartbeat.load(Ordering::Relaxed), Instant::now());
        let link = Arc::new(Link {
            state: AtomicU8::new(RUNNING),
            had: std::array::from_fn(|_| AtomicU32::new(UNSET)),
            own: std::array::from_fn(|_| AtomicU32::new(UNSET)),
        });
        Ok(PlugHost {
            child,
            stdin,
            said,
            shm,
            link,
            beat,
            next: 0,
            notices: VecDeque::new(),
            replies: Vec::new(),
            hello,
        })
    }

    /// A handle for the engine to process audio through this host.
    pub fn processor(&self) -> Processor {
        Processor {
            shm: self.shm.clone(),
            link: self.link.clone(),
            offline: false,
            latency: self.hello.latency.min(MAX_LATENCY) as usize,
            credit: 0.0,
        }
    }

    /// A handle for offline renders: it waits up to [`OFFLINE_BUDGET`] for
    /// each block, so a slow plugin is rendered, not dropped.
    pub fn offline_processor(&self) -> Processor {
        Processor { offline: true, ..self.processor() }
    }

    /// Sends a command without waiting; [`PlugHost::reply`] has the answer
    /// to it later, by the id returned.
    pub fn send(&mut self, what: Do) -> Result<u32, String> {
        if self.status() == Status::Crashed {
            return Err(format!("{} has crashed", self.hello.name));
        }
        self.next = self.next.wrapping_add(1);
        let id = self.next;
        let line = serde_json::to_string(&Command { id, what }).map_err(|e| e.to_string())?;
        let stdin = self.stdin.as_mut().ok_or("the host has no stdin")?;
        writeln!(stdin, "{line}")
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("the host stopped listening: {e}"))?;
        Ok(id)
    }

    fn hear(&mut self, s: Say) {
        match s {
            Say::Reply(r) => {
                // nobody asks for most of them
                if self.replies.len() >= 64 {
                    self.replies.remove(0);
                }
                self.replies.push(r);
            }
            Say::Note(n) => {
                match &n {
                    Notice::Latency(l) => self.hello.latency = *l,
                    Notice::Params(p) => self.hello.params = p.clone(),
                    _ => {}
                }
                self.notices.push_back(n);
            }
        }
    }

    /// The answer to command `id`, once it is there.
    pub fn reply(&mut self, id: u32) -> Option<Result<(), String>> {
        while let Ok(s) = self.said.try_recv() {
            self.hear(s);
        }
        let i = self.replies.iter().position(|r| r.id == id)?;
        let r = self.replies.remove(i);
        Some(if r.ok { Ok(()) } else { Err(r.error.unwrap_or_else(|| "the command failed".into())) })
    }

    /// The next thing that happened in the plugin.
    pub fn notice(&mut self) -> Option<Notice> {
        while let Ok(s) = self.said.try_recv() {
            self.hear(s);
        }
        self.notices.pop_front()
    }

    /// Sends a command and waits for the answer.
    pub fn ask(&mut self, what: Do) -> Result<(), String> {
        let id = self.send(what)?;
        let until = Instant::now() + COMMAND_TIMEOUT;
        loop {
            if let Some(r) = self.reply(id) {
                return r;
            }
            let left = until.saturating_duration_since(Instant::now());
            match self.said.recv_timeout(left) {
                Ok(s) => self.hear(s),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(format!("{} has crashed", self.hello.name));
                }
                Err(_) => {
                    let secs = COMMAND_TIMEOUT.as_secs();
                    return Err(format!("{} did not answer within {secs} s", self.hello.name));
                }
            }
        }
    }

    /// Writes the plugin's state to `path`.
    pub fn save_state(&mut self, path: &Path) -> Result<(), String> {
        self.ask(Do::Save(path.to_string_lossy().into_owned()))
    }

    /// Gives the plugin the state saved in `path`. Knobs are then sent
    /// again, over what the state says.
    pub fn load_state(&mut self, path: &Path) -> Result<(), String> {
        self.ask(Do::Load(path.to_string_lossy().into_owned()))
    }

    /// Knob `i` is about to be set to `v` because the plugin moved it there
    /// itself: the engine does not send that value back.
    pub fn came_from_plugin(&self, i: usize, v: f32) {
        if let Some(o) = self.link.own.get(i) {
            o.store(v.to_bits(), Ordering::Relaxed);
        }
    }

    /// How the host is doing: it crashed once its process ended, and hangs
    /// while its loop has not moved for [`HANG_TIME`] (stuck in the plugin).
    pub fn status(&mut self) -> Status {
        let state = &self.link.state;
        if state.load(Ordering::Relaxed) != CRASHED && !matches!(self.child.try_wait(), Ok(None)) {
            state.store(CRASHED, Ordering::Relaxed);
        }
        if state.load(Ordering::Relaxed) == CRASHED {
            return Status::Crashed;
        }
        let beat = self.shm.header().heartbeat.load(Ordering::Relaxed);
        if beat != self.beat.0 {
            self.beat = (beat, Instant::now());
        }
        if self.beat.1.elapsed() >= HANG_TIME { Status::Hung } else { Status::Running }
    }

    /// Blocks the host did not answer in time so far (each was a dropout
    /// in its track).
    pub fn dropouts(&self) -> u32 {
        self.shm.header().dropouts.load(Ordering::Relaxed)
    }

    /// The region's file (for tests).
    pub fn shm_path(&self) -> PathBuf {
        self.shm.path().to_path_buf()
    }
}

impl Drop for PlugHost {
    fn drop(&mut self) {
        self.shm.header().quit.store(1, Ordering::Release);
        // the pipe closing wakes its main thread at once
        self.stdin = None;
        // a well-behaved host quits within a few ms; a hung one is killed
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(200) {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The engine's handle on a host: runs a block through it within a time
/// budget, or writes silence. It never allocates.
pub struct Processor {
    shm: Arc<Shm>,
    link: Arc<Link>,
    offline: bool,
    latency: usize,
    /// Seconds of waiting saved up by blocks that were quick.
    credit: f64,
}

impl Processor {
    /// How long a block may take: half its own length, and what quicker
    /// blocks before it left over, up to half the device's buffer, within
    /// 0.5–20 ms (offline, [`OFFLINE_BUDGET`]).
    fn budget(&mut self, frames: usize) -> Duration {
        if self.offline {
            return OFFLINE_BUDGET;
        }
        let half = |n: usize| n as f64 / self.shm.rate().max(1.0) * 0.5;
        let most = half(BUFFER.load(Ordering::Relaxed) as usize).max(half(frames)).clamp(0.0005, 0.020);
        self.credit = (self.credit + half(frames)).min(most);
        Duration::from_secs_f64(self.credit.max(0.0005))
    }

    /// Runs `l` and `r` through the plugin in place, with the notes and
    /// changed knobs that go with them. Returns false and leaves silence
    /// when the host could not answer within the budget: a late block is a
    /// dropout, the host carries on and the next block tries again once it
    /// has caught up, and a dead host costs no waiting after its first
    /// missed block.
    pub fn run(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        params: &[f32],
        events: &[PlugEvent],
        song: &Transport,
    ) -> bool {
        let n = l.len().min(r.len());
        let max = self.shm.max_block();
        let mut done = 0;
        let mut ok = true;
        while done < n && ok {
            let k = (n - done).min(max);
            let at = done as u32;
            let now = events.iter().filter(|e| e.at >= at && ((e.at - at) as usize) < k);
            let now = now.map(|e| PlugEvent { at: e.at - at, ..*e });
            let song = song.moved(done as f64, self.shm.rate());
            ok = self.block(&mut l[done..done + k], &mut r[done..done + k], params, now, &song);
            done += k;
        }
        if !ok {
            l.fill(0.0);
            r.fill(0.0);
        }
        ok
    }

    fn block(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        params: &[f32],
        events: impl Iterator<Item = PlugEvent>,
        song: &Transport,
    ) -> bool {
        let k = l.len();
        let budget = self.budget(k);
        let h = self.shm.header();
        let req = h.req.load(Ordering::Relaxed);
        // a crashed host, or one still busy with an earlier block
        if self.link.state.load(Ordering::Relaxed) != RUNNING || h.done.load(Ordering::Acquire) != req {
            return false;
        }
        let mut changed = false;
        for (i, v) in params.iter().enumerate().take(MAX_PARAMS) {
            let v = v.to_bits();
            if self.link.had[i].load(Ordering::Relaxed) == v {
                continue;
            }
            self.link.had[i].store(v, Ordering::Relaxed);
            h.params[i].store(v, Ordering::Relaxed);
            let own = self.link.own[i].load(Ordering::Relaxed) == v;
            if own {
                self.link.own[i].store(UNSET, Ordering::Relaxed);
            }
            h.own[i].store(own as u32, Ordering::Relaxed);
            changed = true;
        }
        if changed {
            h.param_seq.fetch_add(1, Ordering::Release);
        }
        // SAFETY: the host only reads the block after `req` changes and only
        // writes the output before setting `done`; we checked it has
        // finished the last block, and wait for this one.
        unsafe {
            std::ptr::copy_nonoverlapping(l.as_ptr(), self.shm.buffer(0), k);
            std::ptr::copy_nonoverlapping(r.as_ptr(), self.shm.buffer(1), k);
            let score = &mut *self.shm.score();
            score.song = *song;
            let mut count = 0;
            for (to, e) in score.events.iter_mut().take(MAX_EVENTS).zip(events) {
                *to = e;
                count += 1;
            }
            score.count = count;
        }
        h.frames.store(k as u32, Ordering::Relaxed);
        let req = req.wrapping_add(1);
        h.req.store(req, Ordering::Release);
        self.shm.to_host.ring(&h.req);
        let start = Instant::now();
        while h.done.load(Ordering::Acquire) != req {
            let left = budget.saturating_sub(start.elapsed());
            if left.is_zero() {
                h.dropouts.fetch_add(1, Ordering::Relaxed);
                self.credit = 0.0;
                return false;
            }
            self.shm.to_engine.wait(&h.done, req.wrapping_sub(1), left);
        }
        self.credit = (self.credit - start.elapsed().as_secs_f64()).max(0.0);
        // SAFETY: the host has finished this block.
        unsafe {
            std::ptr::copy_nonoverlapping(self.shm.buffer(2), l.as_mut_ptr(), k);
            std::ptr::copy_nonoverlapping(self.shm.buffer(3), r.as_mut_ptr(), k);
        }
        true
    }
}

impl sat_engine::External for Processor {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], params: &[f32], events: &[PlugEvent], song: &Transport) {
        self.run(l, r, params, events, song);
    }

    fn latency(&self) -> usize {
        self.latency
    }

    fn boxed_clone(&self) -> Box<dyn sat_engine::External> {
        Box::new(Processor { shm: self.shm.clone(), link: self.link.clone(), ..*self })
    }
}
