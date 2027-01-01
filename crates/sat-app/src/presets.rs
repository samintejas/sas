//! Saved presets: one JSON file per preset in the user's config folder
//! (`signals/presets/<name>.json`), listed by name.

use std::path::PathBuf;

use sat_modules::preset::{self, Preset};

fn dir() -> Option<PathBuf> {
    Some(crate::places::config()?.join("presets"))
}

/// The states of a preset's plugins, by name.
fn states(p: &Preset) -> impl Iterator<Item = &str> {
    p.modules.iter().filter_map(|p| p.plugin_state.as_deref())
}

/// Takes in the states of `p`'s plugins, before it is placed.
pub fn ready(p: &Preset) {
    if let Some(d) = dir() {
        crate::states::read(&d.join(crate::states::DIR), states(p));
    }
}

/// Every preset that reads, by name.
pub fn load() -> Vec<Preset> {
    let Some(d) = dir() else { return Vec::new() };
    let mut out: Vec<Preset> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| preset::from_json(&std::fs::read_to_string(e.path()).ok()?))
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// A file name for `name`: letters, digits, spaces, `-` and `_` kept.
pub fn file_name(name: &str) -> String {
    let s: String =
        name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect();
    format!("{}.json", s.trim())
}

/// Writes `p` (over a preset of the same name).
pub fn save(p: &Preset) -> std::io::Result<()> {
    let d = dir().ok_or_else(|| std::io::Error::other("no config folder"))?;
    std::fs::create_dir_all(&d)?;
    crate::states::write(&d.join(crate::states::DIR), states(p))?;
    std::fs::write(d.join(file_name(&p.name)), preset::to_json(p))
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_make_safe_files() {
        assert_eq!(super::file_name("wobble bass"), "wobble bass.json");
        assert_eq!(super::file_name("a/b:c"), "a_b_c.json");
    }
}
