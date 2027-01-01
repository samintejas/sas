//! What plugins have in them, one file per state, named after what is in
//! it. The document only holds the name, so undo, duplicates and presets
//! carry a plugin's whole state without copying it.
//!
//! While the app runs the states are in a folder of its own; a project
//! keeps those it uses in its bundle's `plugins/` folder, a preset beside
//! the presets.

use std::path::{Path, PathBuf};

use sat_doc::{Document, Module};

/// The bundle folder states are kept in.
pub const DIR: &str = "plugins";
const EXT: &str = "state";

/// The folder of this run.
fn here() -> PathBuf {
    std::env::temp_dir().join(format!("sat-states-{}", std::process::id()))
}

/// Is it a name this module gives? (One in a project file could be
/// anything, such as a path to somewhere else.)
fn is_name(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn file_in(dir: &Path, name: &str) -> PathBuf {
    dir.join(name).with_extension(EXT)
}

/// The file with state `name`, if it is here.
pub fn file(name: &str) -> Option<PathBuf> {
    Some(file_in(&here(), name)).filter(|p| is_name(name) && p.exists())
}

/// A path to write a state to before it has a name.
pub fn fresh() -> std::io::Result<PathBuf> {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    std::fs::create_dir_all(here())?;
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(here().join(format!("{n}.new")))
}

/// FNV-1a over the bytes.
fn name_of(bytes: &[u8]) -> String {
    let mut h: u128 = 0x6c62272e07bb014262b821756295c58d;
    for b in bytes {
        h = (h ^ *b as u128).wrapping_mul(0x0000000001000000000000000000013b);
    }
    format!("{h:032x}")
}

/// Keeps the state written to `path` (from [`fresh`]), and names it.
pub fn keep(path: &Path) -> std::io::Result<String> {
    let name = name_of(&std::fs::read(path)?);
    std::fs::rename(path, file_in(&here(), &name))?;
    Ok(name)
}

/// Copies through another name, so a state is there whole or not at all.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Ok(());
    }
    let tmp = to.with_extension(format!("{:?}.tmp", std::thread::current().id()));
    std::fs::copy(from, &tmp)?;
    std::fs::rename(&tmp, to)
}

/// Copies the states `names` into `dir`.
pub fn write<'a>(dir: &Path, names: impl Iterator<Item = &'a str>) -> std::io::Result<()> {
    for name in names {
        if let Some(f) = file(name) {
            std::fs::create_dir_all(dir)?;
            copy(&f, &file_in(dir, name))?;
        }
    }
    Ok(())
}

/// Takes in the states `names` kept in `dir`; those not there stay unknown.
pub fn read<'a>(dir: &Path, names: impl Iterator<Item = &'a str>) {
    for name in names.filter(|n| is_name(n) && file(n).is_none()) {
        let f = file_in(dir, name);
        if f.exists()
            && let Err(e) = std::fs::create_dir_all(here()).and_then(|_| copy(&f, &file_in(&here(), name)))
        {
            eprintln!("{}: {e}", f.display());
        }
    }
}

/// The states `doc` uses.
pub fn of(doc: &Document) -> impl Iterator<Item = &str> {
    doc.modules.values().filter_map(|m| m.plugin_state.as_deref())
}

/// Takes in what `bundle` has for `doc`. Projects from before states had
/// names keep one per module.
pub fn open(bundle: &Path, doc: &mut Document) {
    let dir = bundle.join(DIR);
    read(&dir, of(doc));
    let old = |m: &Module| m.plugin.is_some() && m.plugin_state.is_none();
    let ids: Vec<_> = doc.modules.values().filter(|m| old(m)).map(|m| m.id).collect();
    for id in ids {
        let was = dir.join(format!("{id}.{EXT}"));
        let name = was.exists().then(|| {
            let new = fresh()?;
            std::fs::copy(&was, &new)?;
            keep(&new)
        });
        match name {
            Some(Ok(n)) => doc.modules.get_mut(&id).into_iter().for_each(|m| m.plugin_state = Some(n.clone())),
            Some(Err(e)) => eprintln!("{}: {e}", was.display()),
            None => {}
        }
    }
}

/// Removes the states in `bundle` that neither its project, `doc`, nor any
/// of its backups uses.
pub fn tidy(bundle: &Path, doc: &Document) {
    let dir = bundle.join(DIR);
    let list = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path());
    let used: std::collections::HashSet<&str> = of(doc).collect();
    let stem = |p: &Path| p.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let spare = |p: &PathBuf| p.extension().is_some_and(|x| x == EXT) && !used.contains(stem(p).as_str());
    let mut spare: Vec<PathBuf> = list(&dir).filter(spare).collect();
    if spare.is_empty() {
        return;
    }
    for b in list(&bundle.join("backups")) {
        // one that cannot be read may need them all
        let Some(text) = std::fs::read(&b).ok().and_then(|b| sat_doc::file::text(&b).ok()) else { return };
        spare.retain(|p| !text.contains(&stem(p)));
    }
    for p in spare {
        let _ = std::fs::remove_file(p);
    }
}

/// Removes this run's folder, at the end.
pub fn clear() {
    let _ = std::fs::remove_dir_all(here());
}

/// Removes what runs that ended badly left behind, once it is old enough
/// that no app still open uses it.
pub fn sweep() {
    const OLD: std::time::Duration = std::time::Duration::from_secs(14 * 24 * 3600);
    let Ok(dir) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in dir.flatten() {
        let name = e.file_name();
        let number = |s: Option<&str>| s.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
        let ours = name.to_str().is_some_and(|n| number(n.strip_prefix("sat-states-")));
        let old = || e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t > OLD));
        if ours && old() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::{Op, apply};

    pub fn state(bytes: &[u8]) -> String {
        let f = fresh().unwrap();
        std::fs::write(&f, bytes).unwrap();
        keep(&f).unwrap()
    }

    #[test]
    fn states_go_with_the_project_and_unused_ones_go() {
        let bundle = std::env::temp_dir().join(format!("sat-states-test-{}.signals", std::process::id()));
        let _ = std::fs::remove_dir_all(&bundle);
        let (one, two, three) = (state(b"one"), state(b"two"), state(b"three"));
        assert_eq!(one, state(b"one"), "the same state is one file");
        let mut doc = sat_ui::fixture::fixture().doc;
        let zone = *doc.tracks.values().find(|t| t.name == "keys").unwrap().fx_zones.front().unwrap();
        let (m, ops) = sat_modules::fx::insert(&doc, zone, sat_modules::fx::PLUGIN);
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        apply(&mut doc, Op::SetModulePlugin { module: m, plugin: Some("x".into()) }).unwrap();
        let mut with = |s: &str| {
            apply(&mut doc, Op::SetPluginState { module: m, state: Some(s.into()) }).unwrap();
            doc.clone()
        };
        let dir = bundle.join(DIR);
        // the first is in a backup, the second only was in the project once
        for (s, backup) in [(&one, true), (&two, false), (&three, false)] {
            let doc = with(s);
            write(&dir, of(&doc)).unwrap();
            if backup {
                sat_doc::file::write_backup(&bundle, &doc, "1", 5).unwrap();
            }
        }
        let mut doc = with(&three);
        tidy(&bundle, &doc);
        let left = |s: &str| file_in(&dir, s).exists();
        assert!(left(&one) && !left(&two) && left(&three));
        // a project from before is read by its module's name
        std::fs::write(dir.join(format!("{m}.state")), b"four").unwrap();
        doc.modules.get_mut(&m).unwrap().plugin_state = None;
        open(&bundle, &mut doc);
        assert_eq!(doc.modules[&m].plugin_state.as_deref(), Some(name_of(b"four").as_str()));
        // a name that leads elsewhere is nothing
        assert_eq!(file("../../etc/passwd"), None);
        let _ = std::fs::remove_dir_all(&bundle);
    }
}
