//! Audio being recorded, kept on disk as it comes in: the song only has it
//! once the recording stops, and a crash or a power cut may come first.
//!
//! Each recording writes to a file of its own in the `takes` folder beside
//! the autosaves, which goes once an autosave holds the recording. One that
//! is there when the app starts was cut off, and is offered back.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use sat_doc::sat_time::Ticks;

/// How much is gathered between writes, in seconds.
const EVERY: f64 = 0.5;

/// A recording being kept.
pub struct Keeper {
    path: PathBuf,
    tx: Option<mpsc::Sender<(Vec<f32>, Vec<f32>)>>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Frames sent so far.
    sent: usize,
    every: usize,
}

fn folder() -> PathBuf {
    crate::places::data().join("takes")
}

impl Keeper {
    /// Starts keeping a recording at `rate` whose frame `skip` is heard at
    /// `at` in the song.
    pub fn start(rate: f32, at: Ticks, skip: usize) -> Keeper {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
        let path = folder().join(format!("{now}_{}_{skip}.wav", at.0.max(0)));
        let (tx, rx) = mpsc::channel::<(Vec<f32>, Vec<f32>)>();
        let to = path.clone();
        let write = move || {
            let kept = || -> Result<(), sat_disk::DiskError> {
                std::fs::create_dir_all(folder())?;
                let mut f = sat_disk::Growing::create(&to, rate.round() as u32)?;
                for (l, r) in rx {
                    f.write(&l, &r)?;
                }
                Ok(())
            };
            if let Err(e) = kept() {
                eprintln!("the recording is not kept on disk: {e}");
            }
        };
        let thread = std::thread::Builder::new().name("sat-takes".into()).spawn(write).ok();
        Keeper { path, tx: Some(tx), thread, sent: 0, every: (rate as f64 * EVERY) as usize }
    }

    /// Writes what is new of the recording so far, now and then.
    pub fn keep(&mut self, l: &[f32], r: &[f32]) {
        let n = l.len().min(r.len());
        if n < self.sent + self.every.max(1) {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send((l[self.sent..n].to_vec(), r[self.sent..n].to_vec()));
        }
        self.sent = n;
    }

    /// The recording is over: where it is kept, to remove once it is safe
    /// elsewhere.
    pub fn end(mut self) -> PathBuf {
        self.tx.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.path
    }
}

/// A recording that was cut off.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    pub path: PathBuf,
    /// Where it started in the song.
    pub at: Ticks,
    skip: usize,
    /// How long ago it was cut off.
    pub age: Duration,
}

/// The newest recording that was cut off, if one was.
pub fn cut_off() -> Option<Cut> {
    std::fs::read_dir(folder()).ok()?.filter_map(|e| cut(e.ok()?.path())).min_by_key(|c| c.age)
}

/// The recording kept at `path`.
pub fn cut(path: PathBuf) -> Option<Cut> {
    let mut parts = path.file_stem()?.to_str()?.split('_');
    let _started: u64 = parts.next()?.parse().ok()?;
    let at = Ticks(parts.next()?.parse().ok()?);
    let skip = parts.next()?.parse().ok()?;
    let age = path.metadata().ok()?.modified().ok()?.elapsed().unwrap_or_default();
    Some(Cut { path, at, skip, age })
}

impl Cut {
    /// The sound, from where the recording started.
    pub fn sound(&self) -> Result<sat_disk::Sample, String> {
        let mut s = sat_disk::decode(&self.path).map_err(|e| e.to_string())?;
        let skip = self.skip.min(s.l.len());
        s.l.drain(..skip);
        s.r.drain(..skip.min(s.r.len()));
        if s.l.is_empty() { Err("there is nothing in it".into()) } else { Ok(s) }
    }

    /// Puts it where it is not offered again. Returns where that is.
    pub fn set_aside(&self) -> PathBuf {
        let to = folder().join("old");
        let _ = std::fs::create_dir_all(&to);
        let to = to.join(self.path.file_name().unwrap_or_default());
        match std::fs::rename(&self.path, &to) {
            Ok(()) => to,
            Err(_) => self.path.clone(),
        }
    }
}

/// Removes a recording kept at `path`, which is safe elsewhere now.
pub fn remove(path: &Path) {
    if let Err(e) = std::fs::remove_file(path) {
        eprintln!("{}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_cut_off_is_there_the_next_time() {
        let (mut l, mut r) = (Vec::new(), Vec::new());
        let mut k = Keeper::start(1000.0, Ticks(960), 100);
        for i in 0..2600 {
            l.push(i as f32);
            r.push(-(i as f32));
            k.keep(&l, &r);
        }
        // the app is gone without ending it
        let path = k.path.clone();
        drop(k.tx.take());
        k.thread.take().unwrap().join().unwrap();
        std::mem::forget(k);
        let cut = cut_off().unwrap();
        assert_eq!((cut.path.clone(), cut.at), (path, Ticks(960)));
        let s = cut.sound().unwrap();
        // all but what came since the last write, without what came before the start
        assert_eq!((s.l.len(), s.l[0], s.r[0]), (2400, 100.0, -100.0));
        let old = cut.set_aside();
        assert!(old.exists() && cut_off().is_none());
        remove(&old);
        // one that ended well is removed by whoever has it
        let mut k = Keeper::start(1000.0, Ticks(0), 0);
        k.keep(&l, &r);
        remove(&k.end());
        assert!(cut_off().is_none());
    }
}
