//! Work that was never saved, so it can be offered back.
//!
//! Every autosave lists its project's folder in a small file beside the
//! settings, and a save takes it off the list. What is still listed when
//! the app starts was left behind by a crash, a power cut or a quit without
//! saving.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// Projects the list keeps.
const MAX: usize = 8;

/// The autosave thread and the app both write the list.
static LIST: Mutex<()> = Mutex::new(());

/// Unsaved work found on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// The project's bundle, or the autosave folder of a song never saved.
    pub dir: PathBuf,
    /// Its newest autosave.
    pub backup: PathBuf,
    /// It was offered when the app started before.
    pub asked: bool,
    /// How old the autosave is.
    pub age: Duration,
}

impl Found {
    /// The project's name.
    pub fn name(&self) -> String {
        let n = crate::project::name_of(&self.dir);
        if self.dir.join("project.signals").exists() {
            return n;
        }
        // without the number that keeps a never-saved song's folder apart
        n.rsplit_once('-').map_or(n.clone(), |(n, _)| n.to_string())
    }

    /// How long ago, in words.
    pub fn ago(&self) -> String {
        ago(self.age)
    }
}

/// How long ago something of this `age` was, in words.
pub fn ago(age: Duration) -> String {
    let m = age.as_secs() / 60;
    let (n, what) = match m {
        0 => return "just now".into(),
        1..60 => (m, "minute"),
        60..1440 => (m / 60, "hour"),
        _ => (m / 1440, "day"),
    };
    format!("{n} {what}{} ago", if n == 1 { "" } else { "s" })
}

fn file() -> PathBuf {
    crate::places::data().join("unsaved")
}

/// The list, newest first: each folder, and whether it was offered.
fn read(file: &Path) -> Vec<(PathBuf, bool)> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let line = |l: &str| match l.strip_prefix("asked ") {
        Some(p) => Some((PathBuf::from(p), true)),
        None => l.strip_prefix("new ").map(|p| (PathBuf::from(p), false)),
    };
    text.lines().filter_map(line).collect()
}

fn write(file: &Path, list: &[(PathBuf, bool)]) {
    let text: String =
        list.iter().map(|(p, asked)| format!("{} {}\n", if *asked { "asked" } else { "new" }, p.display())).collect();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = sat_doc::file::write_atomic(file, text.as_bytes()) {
        eprintln!("{}: {e}", file.display());
    }
}

/// Changes the list.
fn change(f: impl FnOnce(&mut Vec<(PathBuf, bool)>)) {
    let _g = LIST.lock().unwrap_or_else(|e| e.into_inner());
    let file = file();
    let old = read(&file);
    let mut list = old.clone();
    f(&mut list);
    if list != old {
        write(&file, &list);
    }
}

/// An autosave went into `dir`.
pub fn mark(dir: &Path) {
    change(|l| {
        l.retain(|(p, _)| p != dir);
        l.insert(0, (dir.to_path_buf(), false));
        l.truncate(MAX);
    });
}

/// The work in `dir` was saved (or thrown away).
pub fn clear(dir: &Path) {
    change(|l| l.retain(|(p, _)| p != dir));
}

/// The user has been told about what is there: it is not offered again by
/// itself, only in the File menu.
pub fn told() {
    change(|l| l.iter_mut().for_each(|(_, asked)| *asked = true));
}

/// The newest autosave in `dir`, unless its project was saved after it.
fn newest(dir: &Path) -> Option<(PathBuf, SystemTime)> {
    let time = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
    let all = std::fs::read_dir(dir.join("backups")).ok()?;
    let last = all
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "signals"))
        .max_by_key(|p| p.file_name().map(|n| n.to_os_string()))?;
    let at = time(&last)?;
    let saved = time(&dir.join("project.signals"));
    saved.is_none_or(|s| s <= at).then_some((last, at))
}

/// The unsaved work there is, newest first, leaving out `open` (what the
/// app has open is not lost).
pub fn found(open: Option<&Path>) -> Vec<Found> {
    let list = {
        let _g = LIST.lock().unwrap_or_else(|e| e.into_inner());
        read(&file())
    };
    list.into_iter()
        .filter(|(dir, _)| Some(dir.as_path()) != open)
        .filter_map(|(dir, asked)| {
            let (backup, at) = newest(&dir)?;
            Some(Found { dir, backup, asked, age: at.elapsed().unwrap_or_default() })
        })
        .collect()
}

/// Notes a panic, with where it came from, in `crash.log` beside the
/// autosaves, as well as on the terminal.
pub fn log_panics() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        let dir = crate::places::data();
        let _ = std::fs::create_dir_all(&dir);
        let log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log"));
        if let Ok(mut f) = log {
            let at = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
            let trace = std::backtrace::Backtrace::force_capture();
            let _ = writeln!(f, "Signals {} at {at}: {info}\n{trace}\n", env!("CARGO_PKG_VERSION"));
        }
        usual(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_work_is_found_until_it_is_saved() {
        let dir = std::env::temp_dir().join(format!("sat-recover-{}", std::process::id()));
        let song = dir.join("song.signals");
        let doc = sat_doc::Document::new(1);
        sat_doc::file::write_backup(&song, &doc, "000000000001-000", 3).unwrap();
        let last = sat_doc::file::write_backup(&song, &doc, "000000000002-000", 3).unwrap();
        mark(&song);
        let here = |open| found(open).into_iter().find(|f| f.dir == song);
        let f = here(None).expect("offered");
        assert_eq!((f.backup, f.asked), (last, false));
        assert!(here(Some(&song)).is_none(), "it is open");
        told();
        assert!(here(None).expect("still in the menu").asked);
        mark(&song);
        assert!(!here(None).unwrap().asked, "newer work is offered again");
        clear(&song);
        assert!(here(None).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
