//! Work that takes a while (exports, freezing a track): one job at a time
//! on a thread of its own, on copies of the project and its sounds, so the
//! window and the song carry on meanwhile.

use std::collections::VecDeque;
use std::sync::Arc;
use std::thread::JoinHandle;

use sat_compile::Progress;
use sat_doc::sat_time::Ticks;
use sat_doc::{Document, ParamTarget, TrackId, ZoneId};

/// What a job came to.
pub enum Done {
    /// A sound, ready for the pool.
    Sound(sat_disk::Ready),
    /// An instrument, ready for the pool.
    Instrument(Box<sat_disk::instrument::Loaded>),
    /// Something to tell.
    Said(String),
}

/// What a job is for.
#[derive(Debug, Clone)]
pub enum For {
    /// Freezing a track that sounded like this.
    Freeze(TrackId, Box<Heard>),
    /// Making audio clips one.
    Consolidate(Box<sat_ui::join::AudioJoin>),
    /// Loading an instrument, to go here.
    Instrument(crate::recordings::Where),
    /// Writing files.
    Export,
}

type Work = Box<dyn FnOnce(&Progress) -> Result<Done, String> + Send>;

/// A job, waiting or running.
struct Job {
    label: String,
    what: For,
    progress: Arc<Progress>,
    work: Option<Work>,
    thread: Option<JoinHandle<Result<Done, String>>>,
}

/// The jobs, in the order asked for; the first one runs.
#[derive(Default)]
pub struct Jobs {
    list: VecDeque<Job>,
}

/// Makes way for the audio and the window on every thread of a job.
fn give_way() {
    let _ = thread_priority::set_current_thread_priority(thread_priority::ThreadPriority::Min);
}

impl Jobs {
    /// Adds a job, called `label` in the status bar ("freezing kit").
    pub fn add(
        &mut self,
        label: String,
        what: For,
        work: impl FnOnce(&Progress) -> Result<Done, String> + Send + 'static,
    ) {
        let progress = Arc::new(Progress::with_workers(sat_engine::auto_workers(), give_way));
        self.list.push_back(Job { label, what, progress, work: Some(Box::new(work)), thread: None });
        self.run();
    }

    /// Starts the first job if it has not been.
    fn run(&mut self) {
        while let Some(j) = self.list.front_mut() {
            let Some(work) = j.work.take() else { return };
            if j.progress.cancelled() {
                self.list.pop_front();
                continue;
            }
            let p = j.progress.clone();
            let run = move || {
                give_way();
                work(&p)
            };
            match std::thread::Builder::new().name("job".into()).spawn(run) {
                Ok(t) => j.thread = Some(t),
                Err(e) => {
                    eprintln!("cannot start {}: {e}", j.label);
                    self.list.pop_front();
                }
            }
        }
    }

    /// A job that has ended since the last call, and what came of it.
    /// Cancelled ones just go.
    pub fn take(&mut self) -> Option<(For, Result<Done, String>)> {
        while self.list.front()?.thread.as_ref()?.is_finished() {
            let j = self.list.pop_front()?;
            // (a panic has been logged)
            let r = j.thread?.join().unwrap_or_else(|_| Err("something went wrong inside (see crash.log)".into()));
            self.run();
            if !j.progress.cancelled() {
                return Some((j.what, r));
            }
        }
        None
    }

    /// What is running and how far it is, 0–1, and how many wait.
    pub fn now(&self) -> Option<(&str, f32, usize)> {
        let j = self.list.iter().find(|j| !j.progress.cancelled())?;
        let waiting = self.list.iter().filter(|j| !j.progress.cancelled()).count() - 1;
        Some((&j.label, j.progress.done(), waiting))
    }

    /// Whether anything is left to wait for.
    pub fn busy(&self) -> bool {
        !self.list.is_empty()
    }

    /// Whether files are being written, or are about to be.
    pub fn exporting(&self) -> bool {
        self.list.iter().any(|j| matches!(j.what, For::Export) && !j.progress.cancelled())
    }

    /// Cancels the job [`Jobs::now`] names.
    pub fn cancel(&mut self) {
        if let Some(j) = self.list.iter().find(|j| !j.progress.cancelled()) {
            j.progress.cancel();
        }
    }

    /// Cancels freezing `track` (`None`: any). Returns whether it was.
    pub fn cancel_freeze(&mut self, track: Option<TrackId>) -> bool {
        let mut any = false;
        for j in &self.list {
            if matches!(j.what, For::Freeze(t, _) if track.is_none_or(|x| x == t)) && !j.progress.cancelled() {
                j.progress.cancel();
                any = true;
            }
        }
        any
    }

    /// Cancels everything and waits until it has tidied up.
    pub fn finish(&mut self) {
        self.list.iter().for_each(|j| j.progress.cancel());
        for j in self.list.drain(..) {
            if let Some(t) = j.thread {
                let _ = t.join();
            }
        }
    }

    /// Waits for the running job's thread to end.
    #[cfg(test)]
    pub fn settle(&self) {
        while self.list.front().and_then(|j| j.thread.as_ref()).is_some_and(|t| !t.is_finished()) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// Everything of a track that its frozen sound comes from: a freeze that
/// ends after some of it changed is out of date. (What other tracks send
/// it over buses is left out, as it is once it is frozen.)
#[derive(Debug, Clone, PartialEq)]
pub struct Heard(Document);

macro_rules! keep {
    ($map:expr, $which:expr) => {
        $map = std::mem::take(&mut $map).into_iter().filter($which).collect()
    };
}

impl Heard {
    pub fn of(doc: &Document, track: TrackId) -> Heard {
        let mut d = doc.clone();
        let zones: Vec<ZoneId> = doc.tracks.get(&track).map_or_else(Vec::new, |t| {
            t.source_zone.into_iter().chain(t.instrument_zone).chain(t.fx_zones.iter().copied()).collect()
        });
        // what other tracks have, and what only shows
        d.tracks.clear();
        d.root.clear();
        d.scenes.clear();
        d.slots.clear();
        d.midi_map.clear();
        d.groups.clear();
        d.sections.clear();
        d.audio.clear();
        d.curves.clear();
        d.loop_range.start = Ticks::ZERO;
        d.loop_range.end = Ticks::ZERO;
        d.launch_quant = Default::default();
        keep!(d.zones, |(z, _)| zones.contains(z));
        d.modules = doc
            .modules
            .iter()
            .filter(|(_, m)| zones.contains(&m.zone))
            .map(|(id, m)| {
                let mut m = m.clone();
                m.pos = (0.0, 0.0);
                m.name.clear();
                (*id, m)
            })
            .collect();
        keep!(d.cables, |(_, c)| zones.contains(&c.zone));
        let modules = d.modules.clone();
        keep!(d.mod_routes, |(_, r)| zones.contains(&r.zone));
        d.clips = doc
            .clips
            .iter()
            .filter(|(_, c)| c.track == track)
            .map(|(id, c)| {
                let mut c = c.clone();
                c.name.clear();
                c.color = Default::default();
                c.launch = Default::default();
                (*id, c)
            })
            .collect();
        let clips = d.clips.clone();
        keep!(d.patterns, |((_, c), _)| clips.contains_key(c));
        keep!(d.placements, |(_, p)| clips.contains_key(&p.clip));
        let tempo = d.tempo_lane;
        keep!(d.lanes, |(id, l)| {
            *id == tempo
                || match l.target {
                    ParamTarget::Module { module, .. } => modules.contains_key(&module),
                    ParamTarget::Macro { zone, .. } => zones.contains(&zone),
                    _ => false,
                }
        });
        Heard(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn jobs_run_one_after_the_other_and_can_be_cancelled() {
        static RAN: AtomicU32 = AtomicU32::new(0);
        let mut jobs = Jobs::default();
        let wait = |p: &Progress| {
            while !p.cancelled() {
                std::thread::yield_now();
            }
            Err("cancelled".into())
        };
        jobs.add("one".into(), For::Export, wait);
        jobs.add("two".into(), For::Export, |_| {
            RAN.fetch_add(1, Ordering::SeqCst);
            Ok(Done::Said("two".into()))
        });
        jobs.add("three".into(), For::Export, |_| panic!("a bug in a job"));
        assert_eq!(jobs.now().map(|n| (n.0, n.2)), Some(("one", 2)));
        assert!(jobs.exporting() && jobs.take().is_none());
        assert_eq!(RAN.load(Ordering::SeqCst), 0);
        jobs.cancel();
        assert_eq!(jobs.now().map(|n| n.0), Some("two"));
        let mut next = || {
            loop {
                if let Some(d) = jobs.take() {
                    break d.1;
                }
                std::thread::yield_now();
            }
        };
        assert!(matches!(next(), Ok(Done::Said(s)) if s == "two"));
        assert!(next().is_err());
        assert!(!jobs.busy());
        jobs.add("four".into(), For::Export, wait);
        jobs.finish();
        assert!(!jobs.busy());
    }
}
