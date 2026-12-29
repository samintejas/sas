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
pub const EXTENSIONS: [&str; 2] = ["clap", "vst3"];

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
            let d = if var == "LOCALAPPDATA" { d.join("Programs/Common") } else { d };
            v.extend([d.join("CLAP"), d.join("VST3")]);
        }
    } else if cfg!(target_os = "macos") {
        for d in [home.join("Library/Audio/Plug-Ins"), "/Library/Audio/Plug-Ins".into()] {
            v.extend([d.join("CLAP"), d.join("VST3")]);
        }
    } else {
        for kind in EXTENSIONS {
            v.push(home.join(format!(".{kind}")));
            v.extend(["/usr/lib", "/usr/local/lib"].map(|d| Path::new(d).join(kind)));
            // where multiarch distributions put them
            v.push(format!("/usr/lib/{}-linux-gnu/{kind}", std::env::consts::ARCH).into());
            v.push(Path::new("/usr/lib64").join(kind));
        }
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

/// The plugin that `file` is, or is the library in.
pub fn plugin_of(file: &Path) -> PathBuf {
    file.ancestors().filter(|p| is_plugin(p)).last().unwrap_or(file).to_path_buf()
}

/// The library to load for a plugin file: VST3 plugins, and all of them on
/// macOS, are a folder with the library inside.
pub fn library(path: &str) -> String {
    let p = Path::new(path);
    if !p.is_dir() {
        return path.to_string();
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let arch = std::env::consts::ARCH;
    // VST3's folders are named after what is in them
    let dirs = if cfg!(target_os = "macos") {
        vec!["Contents/MacOS".to_string()]
    } else if cfg!(windows) {
        let arch = if arch == "aarch64" { "arm64" } else { arch };
        vec![format!("Contents/{arch}-win")]
    } else {
        vec![format!("Contents/{arch}-linux"), String::new()]
    };
    let library = |f: &Path| {
        let ext = f.extension().and_then(|x| x.to_str());
        f.is_file() && (cfg!(target_os = "macos") || ext.is_some_and(|x| ["so", "vst3", "clap"].contains(&x)))
    };
    let named =
        |d: &PathBuf| ["", ".so", ".vst3", ".clap"].iter().map(|x| d.join(format!("{stem}{x}"))).find(|f| library(f));
    // one that was renamed is the only one there
    let any = |d: &PathBuf| std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).find(|f| library(f));
    let dirs: Vec<PathBuf> = dirs.into_iter().map(|d| p.join(d)).collect();
    let inner = dirs.iter().find_map(named).or_else(|| dirs.iter().find_map(any));
    inner.map_or(path.to_string(), |i| i.to_string_lossy().into_owned())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_in_a_plugin_folder_stands_for_the_plugin() {
        let of = |p: &str| plugin_of(Path::new(p));
        assert_eq!(of("/a/X.vst3/Contents/x86_64-linux/X.so"), Path::new("/a/X.vst3"));
        assert_eq!(of("/a/X.vst3/Contents/x86_64-win/X.vst3"), Path::new("/a/X.vst3"));
        assert_eq!(of("/a/X.clap"), Path::new("/a/X.clap"));
        assert_eq!(of("/a/X.so"), Path::new("/a/X.so"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_library_in_a_plugin_folder_is_found_by_name_or_by_being_there() {
        let dir = std::env::temp_dir().join(format!("sat-scan-{}", std::process::id()));
        let inner = dir.join(format!("My 1.2.vst3/Contents/{}-linux", std::env::consts::ARCH));
        std::fs::create_dir_all(&inner).unwrap();
        let path = dir.join("My 1.2.vst3").to_string_lossy().into_owned();
        assert_eq!(library(&path), path, "there is none");
        std::fs::write(inner.join("other.so"), "").unwrap();
        assert_eq!(library(&path), inner.join("other.so").to_string_lossy());
        std::fs::write(inner.join("My 1.2.so"), "").unwrap();
        assert_eq!(library(&path), inner.join("My 1.2.so").to_string_lossy());
        let _ = std::fs::remove_dir_all(dir);
    }
}
