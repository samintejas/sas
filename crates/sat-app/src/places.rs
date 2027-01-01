//! Where the app keeps its own files, and asking the user for theirs.
//! Tests get folders of their own and answer every dialog with "cancel".

use std::path::PathBuf;

/// The folder for settings, presets and recent projects.
pub fn config() -> Option<PathBuf> {
    #[cfg(test)]
    return Some(tests_own());
    #[cfg(not(test))]
    Some(dirs::config_dir()?.join("signals"))
}

/// The folder for what must outlive the app but belongs to no project.
pub fn data() -> PathBuf {
    #[cfg(test)]
    return tests_own();
    #[cfg(not(test))]
    dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("signals")
}

#[cfg(test)]
fn tests_own() -> PathBuf {
    std::env::temp_dir().join(format!("sat-app-test-{}", std::process::id())).join("home")
}

/// A file dialog.
#[cfg(not(test))]
pub use rfd::FileDialog as Dialog;

/// A file dialog that is always cancelled.
#[cfg(test)]
pub struct Dialog;

#[cfg(test)]
impl Dialog {
    pub fn new() -> Dialog {
        Dialog
    }
    pub fn set_title(self, _: impl Into<String>) -> Dialog {
        self
    }
    pub fn add_filter(self, _: impl Into<String>, _: &[&str]) -> Dialog {
        self
    }
    pub fn set_file_name(self, _: impl Into<String>) -> Dialog {
        self
    }
    pub fn set_directory(self, _: impl AsRef<std::path::Path>) -> Dialog {
        self
    }
    pub fn pick_file(self) -> Option<PathBuf> {
        None
    }
    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        None
    }
    pub fn pick_folder(self) -> Option<PathBuf> {
        None
    }
    pub fn save_file(self) -> Option<PathBuf> {
        None
    }
}
