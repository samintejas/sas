//! MIDI input: every controller the system offers, each one switched on
//! or off in Settings › midi (on by default, so plugging in a keyboard
//! just works). Their notes go to the audio callback through a lock-free
//! ring, stamped with when they arrived, so the callback can place them
//! inside its buffer at a steady delay instead of all at its start.
//!
//! Ports are listed again every couple of seconds, so a controller
//! plugged in (or out) while the app runs shows up without a restart.
//!
//! `SAT_MIDI_TEST=1` adds a "test keys" input that plays a slow
//! arpeggio, for headless runs and screenshots.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use sat_engine::MidiIn;

/// How often the port list is read again.
pub const RESCAN: Duration = Duration::from_secs(2);
/// Messages the ring to the callback holds.
const RING: usize = 1024;
/// The test input's name.
const TEST_PORT: &str = "test keys";

/// A message and when it arrived, in microseconds since the clock's epoch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stamped {
    /// Microseconds since [`Midi::epoch`].
    pub at_us: u64,
    /// The message.
    pub msg: MidiIn,
}

/// How far a pitch wheel bends unless the controller says otherwise, in
/// semitones: a plain keyboard's, and a note's own channel in MPE.
const WHEEL_RANGE: f32 = 2.0;
const MPE_RANGE: f32 = 48.0;

/// Reads one input's messages, any channel, keeping track of what bends,
/// presses and slides the notes that are down.
///
/// A plain keyboard's pitch wheel and aftertouch move every note held on
/// its channel. An MPE controller plays each note on a channel of its own
/// (a *member*), so each finger moves only its note, while the wheel of the
/// zone's *master* channel (1, or 16 for the upper zone) moves them all.
/// Controllers announce this when they start; since the app may be opened
/// later, notes spread over several channels, or a member channel sending
/// slide, count as well. Running status is resolved by the system's MIDI
/// layer before it reaches us.
///
/// The engine names a note by its pitch, so one pitch held on two channels
/// is one note, and the last to start moves it.
#[derive(Debug, Clone)]
pub struct Reader {
    ch: [Channel; 16],
    /// Members of the lower zone (channels 2 up) and the upper one (15
    /// down), if the controller set them.
    zones: Option<(u8, u8)>,
    /// It behaves like MPE though it never said so.
    guessed: bool,
    /// The channel each pitch was last started on, while it sounds.
    owner: [Option<u8>; 128],
    /// The keys that are down (the pedal may hold others).
    down: u128,
    pedal: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Channel {
    /// The wheel, -1 to 1, and its range if the controller set it.
    wheel: f32,
    range: Option<f32>,
    pressure: f32,
    slide: f32,
    /// The channel has played a note.
    used: bool,
    /// The registered parameter being set (`None`: none).
    rpn: [Option<u8>; 2],
}

impl Default for Reader {
    fn default() -> Reader {
        Reader { ch: [Channel::default(); 16], zones: None, guessed: false, owner: [None; 128], down: 0, pedal: false }
    }
}

/// The dimensions of [`MidiIn::Touch`].
const BEND: u8 = 0;
const PRESSURE: u8 = 1;
const SLIDE: u8 = 2;

impl Reader {
    /// The master channel of `ch`, if `ch` is a member of an MPE zone.
    fn master(&self, ch: u8) -> Option<u8> {
        match self.zones {
            Some((lower, _)) if ch >= 1 && ch <= lower => Some(0),
            Some((_, upper)) if ch <= 14 && ch + upper >= 15 => Some(15),
            None if self.guessed && (1..15).contains(&ch) => Some(0),
            _ => None,
        }
    }

    fn range(&self, ch: u8) -> f32 {
        let default = if self.master(ch).is_some() { MPE_RANGE } else { WHEEL_RANGE };
        self.ch[ch as usize].range.unwrap_or(default)
    }

    /// Where dimension `dim` of a note on `ch` is.
    fn value(&self, ch: u8, dim: u8) -> f32 {
        let c = &self.ch[ch as usize];
        let master = self.master(ch);
        match dim {
            BEND => {
                let own = c.wheel * self.range(ch);
                own + master.map_or(0.0, |m| self.ch[m as usize].wheel * self.range(m))
            }
            PRESSURE => c.pressure.max(master.map_or(0.0, |m| self.ch[m as usize].pressure)),
            // a slide on a plain channel is just a knob (see `parse_cc`)
            _ => master.map_or(0.0, |_| c.slide),
        }
    }

    /// Tells the notes that `ch` moves where dimension `dim` is now.
    fn moved(&self, ch: u8, dim: u8, out: &mut dyn FnMut(MidiIn)) {
        for (p, o) in self.owner.iter().enumerate() {
            if let Some(o) = *o
                && (o == ch || self.master(o) == Some(ch))
            {
                out(MidiIn::Touch { pitch: p as u8, dim, value: self.value(o, dim) });
            }
        }
    }

    /// Reads a message, handing what it plays to `out`. Returns false for
    /// one that plays nothing.
    pub fn read(&mut self, bytes: &[u8], out: &mut dyn FnMut(MidiIn)) -> bool {
        self.take(bytes, out).is_some()
    }

    fn take(&mut self, bytes: &[u8], out: &mut dyn FnMut(MidiIn)) -> Option<()> {
        let (&status, data) = bytes.split_first()?;
        let d = |i: usize| data.get(i).copied().map(|b| b & 0x7f);
        let ch = status & 0x0f;
        let c = ch as usize;
        let unit = |v: u8| v as f32 / 127.0;
        match status & 0xf0 {
            0x90 if d(1)? > 0 => {
                let pitch = d(0)?;
                self.ch[c].used = true;
                // chords over several channels of their own: MPE
                if self.zones.is_none() && !self.guessed {
                    self.guessed = self.ch[1..15].iter().filter(|c| c.used).count() > 1;
                }
                self.owner[pitch as usize] = Some(ch);
                self.down |= 1 << pitch;
                out(MidiIn::Note { pitch, velocity: unit(d(1)?), on: true });
                // what the finger did before the note started
                for dim in [BEND, PRESSURE, SLIDE] {
                    let value = self.value(ch, dim);
                    if value != 0.0 {
                        out(MidiIn::Touch { pitch, dim, value });
                    }
                }
            }
            0x90 | 0x80 => {
                let pitch = d(0)?;
                d(1)?;
                let owner = &mut self.owner[pitch as usize];
                if owner.is_some_and(|o| o != ch) {
                    // another channel plays this pitch now
                    return Some(());
                }
                self.down &= !(1 << pitch);
                // the pedal keeps a plain keyboard's notes on its wheel
                if !self.pedal || self.master(ch).is_some() {
                    self.owner[pitch as usize] = None;
                }
                out(MidiIn::Note { pitch, velocity: 0.0, on: false });
            }
            0xa0 => {
                let (pitch, v) = (d(0)?, d(1)?);
                if self.owner[pitch as usize] == Some(ch) {
                    out(MidiIn::Touch { pitch, dim: PRESSURE, value: unit(v) });
                }
            }
            0xd0 => {
                self.ch[c].pressure = unit(d(0)?);
                self.moved(ch, PRESSURE, out);
            }
            0xe0 => {
                let v = (d(0)? as i32 | (d(1)? as i32) << 7) - 8192;
                self.ch[c].wheel = if v < 0 { v as f32 / 8192.0 } else { v as f32 / 8191.0 };
                self.moved(ch, BEND, out);
            }
            0xb0 => {
                let v = d(1)?;
                match d(0)? {
                    64 => {
                        self.pedal = v >= 64;
                        if !self.pedal {
                            // notes released under the pedal are over
                            for (p, o) in self.owner.iter_mut().enumerate() {
                                *o = o.filter(|_| self.down >> p & 1 == 1);
                            }
                        }
                        out(MidiIn::Sustain(self.pedal));
                    }
                    120 | 123 => {
                        self.owner = [None; 128];
                        self.down = 0;
                        self.pedal = false;
                        out(MidiIn::AllOff);
                    }
                    74 => {
                        if self.zones.is_none() && (1..15).contains(&ch) && self.ch[c].wheel != 0.0 {
                            self.guessed = true;
                        }
                        self.master(ch)?;
                        self.ch[c].slide = unit(v);
                        self.moved(ch, SLIDE, out);
                    }
                    101 => self.ch[c].rpn[0] = (v != 127).then_some(v),
                    100 => self.ch[c].rpn[1] = (v != 127).then_some(v),
                    6 => match self.ch[c].rpn {
                        [Some(0), Some(0)] => self.set_range(ch, v as f32),
                        [Some(0), Some(6)] if ch == 0 || ch == 15 => self.set_zone(ch, v.min(15)),
                        _ => return None,
                    },
                    _ => return None,
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// A pitch wheel range; one member's is every member's of its zone.
    fn set_range(&mut self, ch: u8, semis: f32) {
        let semis = semis.min(96.0);
        let zone = self.master(ch);
        for o in 0..16 {
            if o == ch || (zone.is_some() && self.master(o) == zone) {
                self.ch[o as usize].range = Some(semis);
            }
        }
    }

    /// An MPE configuration message: `master`'s zone takes `n` members (0
    /// ends it), out of the other zone's if they overlap.
    fn set_zone(&mut self, master: u8, n: u8) {
        let (mut lower, mut upper) = self.zones.unwrap_or((0, 0));
        if master == 0 {
            lower = n;
            upper = upper.min(14u8.saturating_sub(lower));
        } else {
            upper = n;
            lower = lower.min(14u8.saturating_sub(upper));
        }
        self.guessed = false;
        self.zones = Some((lower, upper));
        // ranges start over at the zone's own
        for c in &mut self.ch {
            c.range = None;
        }
    }
}

/// A controller move (knob, fader) that is not one the engine plays:
/// these go to the interface, which maps them onto parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cc {
    /// 0–15.
    pub channel: u8,
    /// The controller number.
    pub cc: u8,
    /// 0–127.
    pub value: u8,
}

/// Reads a control change the engine does not take (sustain and the
/// all-off messages go to the engine instead).
pub fn parse_cc(bytes: &[u8]) -> Option<Cc> {
    let (&status, data) = bytes.split_first()?;
    if status & 0xf0 != 0xb0 {
        return None;
    }
    let cc = *data.first()? & 0x7f;
    let value = *data.get(1)? & 0x7f;
    match cc {
        64 | 120 | 123 => None,
        _ => Some(Cc { channel: status & 0x0f, cc, value }),
    }
}

/// Controller moves waiting for the interface. Only MIDI threads and the
/// interface touch it, so a mutex is fine.
type CcQueue = Arc<Mutex<Vec<Cc>>>;
/// Most moves kept between two interface frames (a fast knob sends a
/// few hundred a second; older ones are dropped first).
const CC_KEEP: usize = 512;

/// A port's name without the ALSA client:port numbers at its end, which
/// change when a device is plugged in again, so a choice sticks to the
/// device.
pub fn stable_name(raw: &str) -> String {
    match raw.rsplit_once(' ') {
        Some((head, tail))
            if tail.split_once(':').is_some_and(|(a, b)| {
                !a.is_empty() && !b.is_empty() && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())
            }) =>
        {
            head.to_string()
        }
        _ => raw.to_string(),
    }
}

/// What to show for a port: "client:port" loses the client part when the
/// port's own name already starts with it.
pub fn label(name: &str) -> String {
    match name.split_once(':') {
        Some((client, port)) if port.starts_with(client) => port.to_string(),
        Some((client, port)) => format!("{client} · {port}"),
        None => name.to_string(),
    }
}

/// Whether a port no one switched yet starts on. ALSA's "Midi Through"
/// only echoes other software, so it starts off.
pub fn on_by_default(name: &str) -> bool {
    !name.starts_with("Midi Through")
}

enum Conn {
    Device(#[allow(dead_code)] midir::MidiInputConnection<()>),
    Test(Arc<AtomicBool>),
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Conn::Test(stop) = self {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// One input the system offers.
pub struct Port {
    /// Its stable name (the settings key).
    pub name: String,
    /// What to show.
    pub label: String,
    /// Switched on.
    pub on: bool,
    /// Messages received so far.
    pub count: Arc<AtomicU32>,
    conn: Option<Conn>,
    /// Why it could not be opened.
    pub error: Option<String>,
    /// Messages seen at the last poll, and when the last one came.
    seen: u32,
    last: Option<Instant>,
}

impl Port {
    /// Open and listening.
    pub fn is_open(&self) -> bool {
        self.conn.is_some()
    }

    /// A message arrived just now.
    pub fn lit(&self) -> bool {
        self.last.is_some_and(|t| t.elapsed() < LIGHT)
    }
}

/// The ring's sending end, shared by every port's thread (never by the
/// audio thread, so a mutex is fine here).
type Sender = Arc<Mutex<Option<rtrb::Producer<Stamped>>>>;

/// Wakes the interface when a message arrives (set once the event loop runs).
type Waker = Arc<OnceLock<Box<dyn Fn() + Send + Sync>>>;

/// How long the activity light stays lit after a message.
pub const LIGHT: Duration = Duration::from_millis(150);

/// Every MIDI input.
pub struct Midi {
    epoch: Instant,
    /// Lists the ports; `None` when the system has no MIDI.
    scanner: Option<midir::MidiInput>,
    /// Why there is no MIDI.
    pub error: Option<String>,
    /// The ports, in the order the system lists them.
    pub ports: Vec<Port>,
    tx: Sender,
    ccs: CcQueue,
    waker: Waker,
    /// Switched ports, by stable name (kept for ports that are unplugged).
    choices: BTreeMap<String, bool>,
    test: bool,
    next_scan: Instant,
    /// When the last message arrived (for the activity light).
    pub last_activity: Option<Instant>,
}

impl Midi {
    /// Opens the system's MIDI and every input, keeping `choices`.
    pub fn new(choices: BTreeMap<String, bool>) -> Midi {
        let (scanner, error) = match midir::MidiInput::new("Signals") {
            Ok(m) => (Some(m), None),
            Err(e) => (None, Some(format!("no MIDI system ({e})"))),
        };
        let mut m = Midi {
            epoch: Instant::now(),
            scanner,
            error,
            ports: Vec::new(),
            tx: Arc::new(Mutex::new(None)),
            ccs: Arc::new(Mutex::new(Vec::new())),
            waker: Arc::new(OnceLock::new()),
            choices,
            test: std::env::var_os("SAT_MIDI_TEST").is_some_and(|v| !v.is_empty() && v != "0"),
            next_scan: Instant::now(),
            last_activity: None,
        };
        m.scan();
        m
    }

    /// The clock messages are stamped against.
    pub fn epoch(&self) -> Instant {
        self.epoch
    }

    /// A fresh ring for a (re)opened audio callback; the old one is dropped.
    pub fn attach(&mut self) -> rtrb::Consumer<Stamped> {
        let (tx, rx) = rtrb::RingBuffer::new(RING);
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        rx
    }

    /// Calls `wake` (from MIDI threads) whenever a message arrives, so an
    /// idle interface notices it.
    pub fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.waker.set(Box::new(wake));
    }

    /// The controller moves that arrived since the last call, oldest first.
    pub fn take_ccs(&self) -> Vec<Cc> {
        std::mem::take(&mut *self.ccs.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Whether the activity light is lit.
    pub fn lit(&self) -> bool {
        self.last_activity.is_some_and(|t| t.elapsed() < LIGHT)
    }

    /// The switched ports, for the settings file.
    pub fn choices(&self) -> &BTreeMap<String, bool> {
        &self.choices
    }

    /// Switches port `i` on or off.
    pub fn set_on(&mut self, i: usize, on: bool) {
        let Some(p) = self.ports.get_mut(i) else { return };
        p.on = on;
        self.choices.insert(p.name.clone(), on);
        if !on {
            p.conn = None;
            p.error = None;
        }
        self.connect_all();
    }

    /// Whether any input is switched on and open.
    pub fn listening(&self) -> bool {
        self.ports.iter().any(|p| p.conn.is_some())
    }

    /// Lists the ports again if it is time. Returns whether the list or
    /// the activity changed (worth a redraw).
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if Instant::now() >= self.next_scan {
            changed = self.scan();
        }
        let now = Instant::now();
        for p in &mut self.ports {
            let n = p.count.load(Ordering::Relaxed);
            if n != p.seen {
                p.seen = n;
                p.last = Some(now);
                self.last_activity = Some(now);
                changed = true;
            }
        }
        changed
    }

    /// When [`Midi::poll`] next has something to do.
    pub fn next_wake(&self) -> Instant {
        self.next_scan
    }

    /// Reads the port list; opens new ports that are on, forgets gone ones.
    fn scan(&mut self) -> bool {
        self.next_scan = Instant::now() + RESCAN;
        let mut names: Vec<String> = match &self.scanner {
            Some(s) => s.ports().iter().filter_map(|p| s.port_name(p).ok()).map(|n| stable_name(&n)).collect(),
            None => Vec::new(),
        };
        if self.test {
            names.push(TEST_PORT.to_string());
        }
        names.dedup();
        let before: Vec<&str> = self.ports.iter().map(|p| p.name.as_str()).collect();
        if before == names.iter().map(String::as_str).collect::<Vec<_>>() {
            // the same ports: only retry ones that failed to open
            return self.connect_all();
        }
        let mut old = std::mem::take(&mut self.ports);
        for name in names {
            let port = match old.iter().position(|p| p.name == name) {
                Some(i) => old.swap_remove(i),
                None => Port {
                    on: self.choices.get(&name).copied().unwrap_or_else(|| on_by_default(&name)),
                    label: label(&name),
                    name,
                    count: Arc::new(AtomicU32::new(0)),
                    conn: None,
                    error: None,
                    seen: 0,
                    last: None,
                },
            };
            self.ports.push(port);
        }
        self.connect_all();
        true
    }

    /// Opens every port that is on and not open yet. Returns whether one opened.
    fn connect_all(&mut self) -> bool {
        let mut changed = false;
        for i in 0..self.ports.len() {
            let p = &self.ports[i];
            if !p.on || p.conn.is_some() {
                continue;
            }
            let res = if p.name == TEST_PORT && self.test {
                Ok(Conn::Test(test_keys(
                    self.tx.clone(),
                    self.ccs.clone(),
                    self.waker.clone(),
                    self.epoch,
                    p.count.clone(),
                )))
            } else {
                self.open_device(&p.name.clone(), p.count.clone())
            };
            let p = &mut self.ports[i];
            match res {
                Ok(c) => {
                    p.conn = Some(c);
                    p.error = None;
                    changed = true;
                }
                Err(e) => {
                    if p.error.as_deref() != Some(&e) {
                        eprintln!("midi: {}: {e}", p.name);
                        changed = true;
                    }
                    p.error = Some(e);
                }
            }
        }
        changed
    }

    fn open_device(&self, name: &str, count: Arc<AtomicU32>) -> Result<Conn, String> {
        let mut input = midir::MidiInput::new("Signals").map_err(|e| e.to_string())?;
        input.ignore(midir::Ignore::All);
        let port = input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).is_ok_and(|n| stable_name(&n) == name))
            .ok_or("unplugged")?;
        let (tx, ccs, waker, epoch) = (self.tx.clone(), self.ccs.clone(), self.waker.clone(), self.epoch);
        let mut reader = Reader::default();
        let conn = input
            .connect(
                &port,
                "Signals in",
                move |_, bytes, _| {
                    if reader.read(bytes, &mut |msg| send(&tx, &waker, epoch, msg)) {
                        count.fetch_add(1, Ordering::Relaxed);
                    } else if let Some(cc) = parse_cc(bytes) {
                        count.fetch_add(1, Ordering::Relaxed);
                        send_cc(&ccs, &waker, cc);
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        Ok(Conn::Device(conn))
    }
}

fn send(tx: &Sender, waker: &Waker, epoch: Instant, msg: MidiIn) {
    let at_us = epoch.elapsed().as_micros() as u64;
    if let Some(tx) = tx.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        // a full ring means the audio has stopped: drop the message
        let _ = tx.push(Stamped { at_us, msg });
    }
    if let Some(wake) = waker.get() {
        wake();
    }
}

fn send_cc(ccs: &CcQueue, waker: &Waker, cc: Cc) {
    {
        let mut q = ccs.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= CC_KEEP {
            q.remove(0);
        }
        q.push(cc);
    }
    if let Some(wake) = waker.get() {
        wake();
    }
}

/// The test input: a C minor arpeggio, a note every 250 ms, and a knob
/// (CC 1, channel 1) that sweeps up and down over four seconds.
fn test_keys(tx: Sender, ccs: CcQueue, waker: Waker, epoch: Instant, count: Arc<AtomicU32>) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    std::thread::spawn(move || {
        let notes = [48u8, 55, 60, 63, 67, 63, 60, 55];
        let mut i = 0;
        while !s.load(Ordering::Relaxed) {
            let p = notes[i % notes.len()];
            send(&tx, &waker, epoch, MidiIn::Note { pitch: p, velocity: 0.8, on: true });
            count.fetch_add(1, Ordering::Relaxed);
            let phase = (i % 16) as i32;
            let value = (127 - (phase - 8).abs() * 127 / 8) as u8;
            send_cc(&ccs, &waker, Cc { channel: 0, cc: 1, value });
            std::thread::sleep(Duration::from_millis(200));
            send(&tx, &waker, epoch, MidiIn::Note { pitch: p, velocity: 0.0, on: false });
            std::thread::sleep(Duration::from_millis(50));
            i += 1;
        }
    });
    stop
}

/// Where a message lands inside a callback of `frames` frames that starts
/// now (`now_us`): its age is subtracted from the end of the buffer, so
/// every message is heard one buffer after it arrived, without jitter.
/// Messages older than a buffer land at its start; offsets are rounded
/// down to `grain` frames so the engine is not cut into slivers.
pub fn offset(at_us: u64, now_us: u64, frames: usize, rate: f64, grain: usize) -> usize {
    let age = now_us.saturating_sub(at_us) as f64 * 1e-6 * rate;
    let off = (frames as f64 - age).max(0.0) as usize;
    let off = off.min(frames.saturating_sub(1));
    off - off % grain.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_mpe_controller_moves_each_note_on_its_own() {
        let mut r = Reader::default();
        let mut got = |bytes: &[u8]| {
            let mut v = Vec::new();
            r.read(bytes, &mut |m| v.push(m));
            v
        };
        let touch = |pitch, dim, value| MidiIn::Touch { pitch, dim, value };
        let full = [0x7f, 0x7f];
        // it announces a lower zone of 15 members
        for (cc, v) in [(101, 0), (100, 6), (6, 15)] {
            assert_eq!(got(&[0xb0, cc, v]), vec![]);
        }
        // a finger lands already bent and pressed: right after its note
        got(&[0xe1, full[0], full[1]]);
        got(&[0xd1, 127]);
        let on = MidiIn::Note { pitch: 60, velocity: 1.0, on: true };
        assert_eq!(got(&[0x91, 60, 127]), vec![on, touch(60, 0, 48.0), touch(60, 1, 1.0)]);
        got(&[0x92, 64, 127]);
        // each channel moves its own note; the master's wheel moves both
        assert_eq!(got(&[0xb2, 74, 127]), vec![touch(64, 2, 1.0)]);
        assert_eq!(got(&[0xe2, 0, 0]), vec![touch(64, 0, -48.0)]);
        assert_eq!(got(&[0xe0, full[0], full[1]]), vec![touch(60, 0, 50.0), touch(64, 0, -46.0)]);
        // a member's bend range is the whole zone's
        for (cc, v) in [(101, 0), (100, 0), (6, 24)] {
            got(&[0xb1, cc, v]);
        }
        assert_eq!(got(&[0xe2, full[0], full[1]]), vec![touch(64, 0, 26.0)]);
        // the pitch struck again on a new channel: that finger has it
        got(&[0x93, 60, 100]);
        assert_eq!(got(&[0xe1, 0, 64]), vec![], "the first finger lets go of it");
        assert_eq!(got(&[0x81, 60, 0]), vec![]);
        assert_eq!(got(&[0x83, 60, 0]), vec![MidiIn::Note { pitch: 60, velocity: 0.0, on: false }]);
        assert_eq!(got(&[0xe3, 0, 0]), vec![], "a note that ended is not moved");
    }

    #[test]
    fn a_plain_keyboards_wheel_and_aftertouch_move_all_its_notes() {
        let mut r = Reader::default();
        let mut got = |bytes: &[u8]| {
            let mut v = Vec::new();
            let played = r.read(bytes, &mut |m| v.push(m));
            (v, played)
        };
        let touch = |pitch, dim, value| MidiIn::Touch { pitch, dim, value };
        got(&[0x90, 60, 100]);
        got(&[0x90, 67, 100]);
        assert_eq!(got(&[0xe0, 0x7f, 0x7f]).0, vec![touch(60, 0, 2.0), touch(67, 0, 2.0)]);
        assert_eq!(got(&[0xe0, 0, 64]).0, vec![touch(60, 0, 0.0), touch(67, 0, 0.0)]);
        assert_eq!(got(&[0xd0, 127]).0, vec![touch(60, 1, 1.0), touch(67, 1, 1.0)]);
        assert_eq!(got(&[0xa0, 67, 0]).0, vec![touch(67, 1, 0.0)], "one key's own aftertouch");
        assert_eq!(got(&[0xb0, 74, 5]), (vec![], false), "a cutoff knob stays a knob");
        // under the pedal a released note still follows the wheel, until it ends
        got(&[0xb0, 64, 127]);
        got(&[0x80, 60, 0]);
        assert_eq!(got(&[0xe0, 0, 0]).0.len(), 2);
        got(&[0xb0, 64, 0]);
        assert_eq!(got(&[0xe0, 0, 64]).0, vec![touch(67, 0, 0.0)]);
        // notes spread over channels: MPE that was never announced
        got(&[0x91, 50, 100]);
        got(&[0x92, 52, 100]);
        assert_eq!(got(&[0xe1, 0x7f, 0x7f]).0, vec![touch(50, 0, 48.0)]);
    }

    /// One message on a fresh input.
    fn parse(bytes: &[u8]) -> Option<MidiIn> {
        let mut got = None;
        Reader::default().read(bytes, &mut |m| got = got.or(Some(m)));
        got
    }

    #[test]
    fn parses_notes_pedal_and_all_off_on_any_channel() {
        assert_eq!(parse(&[0x93, 60, 127]), Some(MidiIn::Note { pitch: 60, velocity: 1.0, on: true }));
        assert_eq!(parse(&[0x90, 60, 0]), Some(MidiIn::Note { pitch: 60, velocity: 0.0, on: false }));
        assert_eq!(parse(&[0x8f, 61, 40]), Some(MidiIn::Note { pitch: 61, velocity: 0.0, on: false }));
        assert_eq!(parse(&[0xb0, 64, 127]), Some(MidiIn::Sustain(true)));
        assert_eq!(parse(&[0xb2, 64, 10]), Some(MidiIn::Sustain(false)));
        assert_eq!(parse(&[0xb0, 123, 0]), Some(MidiIn::AllOff));
        assert_eq!(parse(&[0xb0, 1, 64]), None);
        assert_eq!(parse_cc(&[0xb3, 1, 64]), Some(Cc { channel: 3, cc: 1, value: 64 }));
        assert_eq!(parse_cc(&[0xb0, 64, 127]), None, "the pedal plays");
        assert_eq!(parse_cc(&[0xb0, 123, 0]), None);
        assert_eq!(parse_cc(&[0x90, 1, 64]), None);
        assert_eq!(parse_cc(&[0xb0, 1]), None);
        assert_eq!(parse(&[0x90, 60]), None, "cut short");
        assert_eq!(parse(&[]), None);
    }

    #[test]
    fn names_drop_the_alsa_numbers_and_the_repeated_client() {
        assert_eq!(stable_name("nanoKEY2:nanoKEY2 MIDI 1 24:0"), "nanoKEY2:nanoKEY2 MIDI 1");
        assert_eq!(
            stable_name("Launchkey Mini MK3:Launchkey Mini MK3 MIDI 1 20:0"),
            "Launchkey Mini MK3:Launchkey Mini MK3 MIDI 1"
        );
        assert_eq!(stable_name("Some Port 2"), "Some Port 2");
        assert_eq!(stable_name("test keys"), "test keys");
        assert_eq!(label("nanoKEY2:nanoKEY2 MIDI 1"), "nanoKEY2 MIDI 1");
        assert_eq!(label("Arturia:KeyStep 32"), "Arturia · KeyStep 32");
        assert!(!on_by_default("Midi Through:Midi Through Port-0"));
        assert!(on_by_default("nanoKEY2:nanoKEY2 MIDI 1"));
    }

    #[test]
    fn messages_land_one_buffer_after_they_arrived() {
        // 1024 frames at 48 kHz is 21.33 ms
        assert_eq!(offset(1_000_000, 1_000_000, 1024, 48_000.0, 1), 1023, "just now: the end");
        assert_eq!(offset(990_000, 1_000_000, 1024, 48_000.0, 1), 544, "10 ms ago");
        assert_eq!(offset(900_000, 1_000_000, 1024, 48_000.0, 1), 0, "older than a buffer: the start");
        assert_eq!(offset(990_000, 1_000_000, 1024, 48_000.0, 32), 544);
        assert_eq!(offset(989_900, 1_000_000, 1024, 48_000.0, 32), 512, "rounded down to the grain");
        assert_eq!(offset(2_000_000, 1_000_000, 64, 48_000.0, 16), 48, "from the future: the end");
    }

    #[test]
    fn the_test_input_plays_through_the_ring() {
        let mut m = Midi { test: true, ..Midi::new(BTreeMap::new()) };
        m.scan();
        let mut rx = m.attach();
        let i = m.ports.iter().position(|p| p.name == TEST_PORT).expect("listed");
        m.ports[i].conn = None;
        m.connect_all();
        // the keys play on a thread of their own, which a busy machine can start late
        let until = Instant::now() + Duration::from_secs(20);
        let (mut first, mut ccs) = (None, Vec::new());
        while (first.is_none() || ccs.is_empty()) && Instant::now() < until {
            first = first.or_else(|| rx.pop().ok());
            ccs.extend(m.take_ccs());
            std::thread::sleep(Duration::from_millis(5));
        }
        let first = first.expect("a note arrived");
        assert!(matches!(first.msg, MidiIn::Note { on: true, .. }));
        assert_eq!(ccs.first().map(|c| c.cc), Some(1), "the knob turned");
        assert!(m.listening());
        m.set_on(i, false);
        assert!(!m.listening());
        assert_eq!(m.choices().get(TEST_PORT), Some(&false));
    }
}
