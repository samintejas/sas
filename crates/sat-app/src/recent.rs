//! Recently opened or saved projects, for File → open recent: a plain list
//! of paths, newest first, one per line, in the user's config folder.

use std::path::{Path, PathBuf};

/// How many projects the list keeps.
pub const MAX: usize = 8;

fn path() -> Option<PathBuf> {
    Some(crate::places::config()?.join("recent"))
}

/// Parses the list, dropping blank lines and repeats.
pub fn parse(text: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let p = PathBuf::from(line);
        if !out.contains(&p) && out.len() < MAX {
            out.push(p);
        }
    }
    out
}

/// Reads the list; projects that are gone are left out.
pub fn load() -> Vec<PathBuf> {
    let text = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    parse(&text).into_iter().filter(|p| p.exists()).collect()
}

/// Puts `p` at the top of `list`.
pub fn push(list: &mut Vec<PathBuf>, p: &Path) {
    list.retain(|x| x != p);
    list.insert(0, p.to_path_buf());
    list.truncate(MAX);
}

/// Writes the list out (quietly: it is a convenience).
pub fn save(list: &[PathBuf]) {
    let Some(p) = path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text: String = list.iter().map(|p| format!("{}\n", p.display())).collect();
    let _ = std::fs::write(p, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_without_repeats() {
        let mut l = parse("/a.signals\n\n/b.signals\n/a.signals\n");
        assert_eq!(l, vec![PathBuf::from("/a.signals"), PathBuf::from("/b.signals")]);
        push(&mut l, Path::new("/b.signals"));
        assert_eq!(l[0], PathBuf::from("/b.signals"));
        assert_eq!(l.len(), 2);
        for i in 0..20 {
            push(&mut l, Path::new(&format!("/{i}.signals")));
        }
        assert_eq!(l.len(), MAX);
    }
}
