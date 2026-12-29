//! Finding the plugins installed on this computer.
//!
//! What is in a plugin file is only known by loading it, so each is asked
//! in a host process of its own: one that crashes or hangs is passed over.
//! What a file held is remembered until the file changes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// A plugin in a file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Found {
    /// Its id in the file.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Who made it.
    pub vendor: String,
    /// It plays notes.
    pub instrument: bool,
    /// It changes audio.
    pub effect: bool,
}

/// An installed plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// How a module names it (see [`crate::split_spec`]).
    pub spec: String,
    /// What it is.
    pub found: Found,
}

/// What was in each file, and the file's time when it was looked at.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Known {
    /// Files the user pointed at, in no folder for plugins.
    #[serde(default)]
    extra: Vec<PathBuf>,
    files: BTreeMap<PathBuf, (u64, Vec<Found>)>,
}

/// What plugin files are called.
pub const EXTENSIONS: [&str; 1] = ["clap"];

/// How long one file may take.
const TIMEOUT: Duration = Duration::from_secs(20);

/// The folders plugins are installed in here, those that exist.
pub fn folders() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    let home = dirs::home_dir().unwrap_or_default();
    if let Some(p) = std::env::var_os("CLAP_PATH") {
        v.extend(std::env::split_paths(&p));
    }
    if cfg!(windows) {
        for var in ["CommonProgramFiles", "LOCALAPPDATA"] {
            let Some(d) = std::env::var_os(var).map(PathBuf::from) else { continue };
            v.push(if var == "LOCALAPPDATA" { d.join("Programs/Common/CLAP") } else { d.join("CLAP") });
        }
    } else if cfg!(target_os = "macos") {
        v.extend([home.join("Library/Audio/Plug-Ins/CLAP"), "/Library/Audio/Plug-Ins/CLAP".into()]);
    } else {
        v.extend([home.join(".clap"), "/usr/lib/clap".into(), "/usr/local/lib/clap".into()]);
        // where multiarch distributions put them
        v.push(format!("/usr/lib/{}-linux-gnu/clap", std::env::consts::ARCH).into());
        v.push("/usr/lib64/clap".into());
    }
    v.retain(|d| d.is_dir());
    v.dedup();
    v
}

/// Is it named as a plugin file is?
fn is_plugin(p: &Path) -> bool {
    p.extension().is_some_and(|x| EXTENSIONS.iter().any(|e| x.eq_ignore_ascii_case(e)))
}

/// The plugin files in `folders` and the folders in them, in order.
pub fn files(folders: &[PathBuf]) -> Vec<PathBuf> {
    fn look(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if is_plugin(&p) {
                out.push(p);
            } else if depth < 4 && p.is_dir() {
                look(&p, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    folders.iter().for_each(|d| look(d, 0, &mut out));
    // one reached through a link is the same one
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.canonicalize().unwrap_or_else(|_| p.clone())));
    out.sort();
    out
}

/// The library to load for a plugin file: some plugins, all of them on
/// macOS, are a folder with the library inside.
pub fn library(path: &str) -> String {
    let p = Path::new(path);
    if p.is_dir()
        && let Some(stem) = p.file_stem()
    {
        let mac = p.join("Contents").join("MacOS").join(stem);
        // some Linux ones are a folder too
        let inner = [mac, p.join(stem).with_extension("clap")].into_iter().find(|i| i.is_file());
        if let Some(i) = inner {
            return i.to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

fn time_of(p: &Path) -> u64 {
    let t = std::fs::metadata(p).and_then(|m| m.modified()).ok();
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

impl Known {
    /// Looks at the files that are new or changed, asking `exe` (with
    /// `args` first, as for [`crate::PlugHost::spawn`]) about each, a few
    /// at a time, and forgets those that are gone. `each` is told of every
    /// file done.
    pub fn refresh(&mut self, exe: &Path, args: &[&str], files: &[PathBuf], each: &(dyn Fn(&Path) + Sync)) {
        self.extra.retain(|p| p.exists() && !files.contains(p));
        let files = &[files, &self.extra].concat();
        self.files.retain(|p, _| files.contains(p));
        let todo: Vec<&PathBuf> =
            files.iter().filter(|p| self.files.get(*p).is_none_or(|(t, _)| *t != time_of(p))).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let found = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..4.min(todo.len()) {
                s.spawn(|| {
                    while let Some(p) = todo.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        let f = ask(exe, args, p).unwrap_or_else(|e| {
                            eprintln!("plugin file {}: {e}", p.display());
                            Vec::new()
                        });
                        found.lock().unwrap_or_else(|e| e.into_inner()).push(((*p).clone(), (time_of(p), f)));
                        each(p);
                    }
                });
            }
        });
        self.files.extend(found.into_inner().unwrap_or_else(|e| e.into_inner()));
    }

    /// Has the next [`Known::refresh`] look at `file` too, wherever it is.
    pub fn add(&mut self, file: &Path) {
        // one that did not load before may now
        self.files.remove(file);
        if !self.extra.iter().any(|p| p == file) {
            self.extra.push(file.into());
        }
    }

    /// The plugins found in `file`.
    pub fn found_in(&self, file: &Path) -> &[Found] {
        self.files.get(file).map_or(&[], |(_, f)| f)
    }

    /// Every plugin known, by name.
    pub fn plugins(&self) -> Vec<Installed> {
        let mut v: Vec<Installed> = self
            .files
            .iter()
            .flat_map(|(p, (_, found))| {
                let path = p.to_string_lossy();
                found.iter().map(move |f| Installed { spec: format!("{path}|{}", f.id), found: f.clone() })
            })
            .collect();
        v.sort_by_cached_key(|i| (i.found.name.to_lowercase(), i.spec.clone()));
        v
    }
}

/// Asks a host process what is in `file`.
fn ask(exe: &Path, args: &[&str], file: &Path) -> Result<Vec<Found>, String> {
    let mut child = std::process::Command::new(exe)
        .args(args)
        .arg("--scan")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("no stdout")?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        s
    });
    let t = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if t.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err("it takes too long to load".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let said = reader.join().unwrap_or_default();
    // the plugin may have printed something itself
    said.lines()
        .find_map(|l| serde_json::from_str::<Result<Vec<Found>, String>>(l).ok())
        .unwrap_or_else(|| Err("it crashed while loading".into()))
}

/// In the host process: prints what is in `file`.
pub(crate) fn main(file: &str) -> i32 {
    // SAFETY: loading a plugin runs its code; that is what this process is for.
    let found = unsafe { crate::host::scan(file) };
    println!("{}", serde_json::to_string(&found).unwrap_or_default());
    // without unloading it: some plugins cannot be
    std::process::exit(found.is_err() as i32)
}
