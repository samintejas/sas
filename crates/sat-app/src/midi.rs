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

/// Reads a raw MIDI message (any channel). Running status is resolved by
/// the system's MIDI layer before it reaches us.
pub fn parse(bytes: &[u8]) -> Option<MidiIn> {
    let (&status, data) = bytes.split_first()?;
    let d = |i: usize| data.get(i).copied().map(|b| b & 0x7f);
    match status & 0xf0 {
        0x90 if d(1)? > 0 => Some(MidiIn::Note { pitch: d(0)?, velocity: d(1)? as f32 / 127.0, on: true }),
        0x90 | 0x80 => Some(MidiIn::Note { pitch: d(0)?, velocity: 0.0, on: false }),
        0xb0 => match d(0)? {
            64 => Some(MidiIn::Sustain(d(1)? >= 64)),
            120 | 123 => Some(MidiIn::AllOff),
            _ => None,
        },
        _ => None,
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
        let (scanner, error) = match midir::MidiInput::new("sat") {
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
        let mut input = midir::MidiInput::new("sat").map_err(|e| e.to_string())?;
        input.ignore(midir::Ignore::All);
        let port = input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).is_ok_and(|n| stable_name(&n) == name))
            .ok_or("unplugged")?;
        let (tx, ccs, waker, epoch) = (self.tx.clone(), self.ccs.clone(), self.waker.clone(), self.epoch);
        let conn = input
            .connect(
                &port,
                "sat in",
                move |_, bytes, _| {
                    if let Some(msg) = parse(bytes) {
                        count.fetch_add(1, Ordering::Relaxed);
                        send(&tx, &waker, epoch, msg);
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
        assert_eq!(parse(&[0xe0, 0, 64]), None);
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
        std::thread::sleep(Duration::from_millis(80));
        let first = rx.pop().expect("a note arrived");
        assert!(matches!(first.msg, MidiIn::Note { on: true, .. }));
        assert_eq!(m.take_ccs().first().map(|c| c.cc), Some(1), "the knob turned");
        assert!(m.listening());
        m.set_on(i, false);
        assert!(!m.listening());
        assert_eq!(m.choices().get(TEST_PORT), Some(&false));
    }
}
