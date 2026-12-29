//! Stretched audio, rendered ahead of playing.
//!
//! The clean ways to stretch (see [`sat_dsp::stretch`]) are too slow, and
//! look too far around, to run while a clip plays. So each passage of a
//! warped clip is rendered once, kept here, and played like any sound. The
//! app compiles without waiting for one: until it is ready the passage
//! plays through the engine's own grains, and the app compiles again when
//! [`Stretches::arrived`] says so. An export waits for them all.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};

use sat_doc::AudioId;
use sat_dsp::stretch::{Job, Kind, stretch};
use sat_engine::{Sample, WarpMap};

/// Rendered sound kept past what the last compile used, in bytes.
const KEEP: usize = 512 << 20;

/// What a rendered passage depends on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    audio: AudioId,
    kind: Kind,
    /// Bits of the pitch factor and of the sample rate.
    pitch: u64,
    rate: u64,
    len: usize,
    /// The map's points, frames as bits.
    points: Vec<(i64, u64)>,
}

/// A passage to render.
#[derive(Debug, Clone)]
pub(crate) struct Passage {
    pub(crate) audio: AudioId,
    pub(crate) sound: Arc<Sample>,
    pub(crate) kind: Kind,
    /// Where it reads the sound, from sample 0 of the passage.
    pub(crate) map: WarpMap,
    /// Transients as (sample of the passage, sound frame).
    pub(crate) onsets: Vec<(f64, f64)>,
    pub(crate) len: usize,
    /// The engine's sample rate.
    pub(crate) rate: f64,
}

impl Passage {
    fn key(&self) -> Key {
        Key {
            audio: self.audio,
            kind: self.kind,
            pitch: self.map.pitch.to_bits(),
            rate: self.rate.to_bits(),
            len: self.len,
            points: self.map.points.iter().map(|p| (p.0, p.1.to_bits())).collect(),
        }
    }

    fn render(&self, cancel: &dyn Fn() -> bool) -> Option<Arc<Sample>> {
        let map = |t: f64| self.map.frame_at(t);
        let job = Job {
            l: &self.sound.l,
            r: &self.sound.r,
            rate: self.sound.rate as f64,
            map: &map,
            len: self.len,
            ratio: self.sound.rate as f64 / self.rate,
            pitch: self.map.pitch,
            onsets: &self.onsets,
            kind: self.kind,
        };
        let (l, r) = stretch(&job, cancel)?;
        Some(Arc::new(Sample { rate: self.rate as f32, l, r }))
    }
}

#[derive(Default)]
struct State {
    /// Rendered passages, with the last compile that used each.
    done: HashMap<Key, (Arc<Sample>, u64)>,
    /// Where sounds' transients start, by the sound's address.
    onsets: HashMap<usize, (Weak<Sample>, Arc<Vec<u64>>)>,
    /// Still to render, in the order asked for; those being rendered stay
    /// in until they are done.
    wanted: Vec<(Key, Passage)>,
    working: Vec<Key>,
    /// Counts compiles.
    now: u64,
    arrived: bool,
    quit: bool,
}

impl State {
    /// Drops the longest unused passages over the limit; what the last
    /// compile used always stays.
    fn trim(&mut self) {
        let size = |s: &Sample| s.frames() * 8;
        let mut total: usize = self.done.values().map(|d| size(&d.0)).sum();
        while total > KEEP {
            let old = self.done.iter().filter(|d| d.1.1 < self.now).min_by_key(|d| d.1.1).map(|d| d.0.clone());
            let Some(s) = old.and_then(|k| self.done.remove(&k)) else { break };
            total -= size(&s.0);
        }
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) {
        let mut s = self.lock();
        while !s.quit {
            let next = s.wanted.iter().find(|(k, _)| !s.working.contains(k)).cloned();
            let Some((key, passage)) = next else {
                s = self.wake.wait(s).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            s.working.push(key.clone());
            drop(s);
            let off = || {
                let s = self.lock();
                s.quit || !s.wanted.iter().any(|w| w.0 == key)
            };
            let sound = passage.render(&off);
            s = self.lock();
            s.working.retain(|k| *k != key);
            s.wanted.retain(|w| w.0 != key);
            if let Some(sound) = sound {
                let now = s.now;
                s.done.insert(key, (sound, now));
                s.arrived = true;
            }
        }
    }
}

/// The rendered passages, and the threads that render more.
pub struct Stretches {
    shared: Arc<Shared>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Default for Stretches {
    fn default() -> Stretches {
        Stretches::new()
    }
}

impl Stretches {
    /// An empty store without threads: passages are rendered only by
    /// compiles that wait for them.
    pub fn new() -> Stretches {
        Stretches { shared: Arc::default(), threads: Vec::new() }
    }

    /// An empty store that renders on `threads` threads of its own.
    pub fn in_background(threads: usize) -> Stretches {
        let shared: Arc<Shared> = Arc::default();
        let threads = (0..threads.max(1))
            .map(|_| {
                let shared = shared.clone();
                std::thread::spawn(move || shared.work())
            })
            .collect();
        Stretches { shared, threads }
    }

    /// A store without threads that starts with what this one has: for a
    /// render that goes on beside later compiles.
    pub fn copy(&self) -> Stretches {
        let (done, onsets) = {
            let s = self.shared.lock();
            (s.done.clone(), s.onsets.clone())
        };
        let shared = Shared { state: Mutex::new(State { done, onsets, ..State::default() }), wake: Condvar::new() };
        Stretches { shared: Arc::new(shared), threads: Vec::new() }
    }

    /// Whether passages have been rendered since the last call: compile
    /// again to hear them.
    pub fn arrived(&self) -> bool {
        std::mem::take(&mut self.shared.lock().arrived)
    }

    /// How many passages are still to come.
    pub fn waiting(&self) -> usize {
        if self.threads.is_empty() { 0 } else { self.shared.lock().wanted.len() }
    }

    /// Where the transients of `sound` start, in frames: worked out once,
    /// as it takes a moment.
    pub(crate) fn onsets(&self, sound: &Arc<Sample>) -> Arc<Vec<u64>> {
        let at = Arc::as_ptr(sound) as usize;
        if let Some((of, v)) = self.shared.lock().onsets.get(&at)
            && of.strong_count() > 0
        {
            return v.clone();
        }
        let v = Arc::new(sat_engine::onsets(sound, 0.5));
        let mut s = self.shared.lock();
        s.onsets.retain(|_, o| o.0.strong_count() > 0);
        s.onsets.insert(at, (Arc::downgrade(sound), v.clone()));
        v
    }

    /// Starts a compile's requests.
    pub(crate) fn begin(&self) {
        self.shared.lock().now += 1;
    }

    /// A passage, if it has been rendered.
    pub(crate) fn get(&self, p: &Passage) -> Option<Arc<Sample>> {
        let mut s = self.shared.lock();
        let now = s.now;
        let d = s.done.get_mut(&p.key())?;
        d.1 = now;
        Some(d.0.clone())
    }

    /// The passages the last compile lacked: the background threads render
    /// these and give up on any others.
    pub(crate) fn want(&self, missing: Vec<Passage>) {
        if self.threads.is_empty() {
            return;
        }
        let mut s = self.shared.lock();
        s.wanted.clear();
        for p in missing {
            let key = p.key();
            if !s.done.contains_key(&key) && !s.wanted.iter().any(|w| w.0 == key) {
                s.wanted.push((key, p));
            }
        }
        s.trim();
        self.shared.wake.notify_all();
    }

    /// Renders `missing` now, on the cores `progress` allows.
    pub(crate) fn render(&self, missing: Vec<Passage>, progress: &crate::Progress) {
        let mut todo: Vec<(Key, Passage)> = Vec::new();
        for p in missing {
            let key = p.key();
            if !todo.iter().any(|t| t.0 == key) {
                todo.push((key, p));
            }
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let n = (progress.workers + 1).min(todo.len());
        std::thread::scope(|scope| {
            for _ in 0..n {
                scope.spawn(|| {
                    (progress.setup)();
                    while let Some((key, p)) = todo.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let Some(sound) = p.render(&|| progress.cancelled()) else { continue };
                        let mut s = self.shared.lock();
                        let now = s.now;
                        s.done.insert(key.clone(), (sound, now));
                    }
                });
            }
        });
    }
}

impl Drop for Stretches {
    fn drop(&mut self) {
        self.shared.lock().quit = true;
        self.shared.wake.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}
