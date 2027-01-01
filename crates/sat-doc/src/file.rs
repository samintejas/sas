//! The project file.
//!
//! A project is a bundle folder `name.signals/`:
//!
//! - `project.signals`: the document, serde JSON in a versioned envelope, zstd compressed
//! - `audio/`: recordings; `freeze/`: frozen renders; `peaks/`: waveform caches
//! - `backups/`: autosaves
//!
//! Only files of this build's [`SCHEMA`] open.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::doc::Document;

/// The schema version this build reads and writes.
pub const SCHEMA: u32 = 12;
const FORMAT: &str = "signals-project";
const ZSTD_LEVEL: i32 = 3;

/// Subfolders of a project bundle.
pub const BUNDLE_DIRS: [&str; 4] = ["audio", "freeze", "peaks", "backups"];

/// Why a project could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    /// Disk trouble.
    #[error("io: {0}")]
    Io(#[from] io::Error),
    /// The data is not valid JSON or does not match the schema.
    #[error("bad project data: {0}")]
    Json(#[from] serde_json::Error),
    /// Not a Signals project.
    #[error("not a Signals project")]
    NotAProject,
    /// Written by a build with another schema.
    #[error("the project was saved by another version of Signals (format {0}, this one opens {SCHEMA})")]
    OtherVersion(u32),
}

#[derive(Serialize)]
struct EnvelopeOut<'a> {
    format: &'static str,
    schema: u32,
    doc: &'a Document,
}

#[derive(Deserialize)]
struct EnvelopeIn {
    format: String,
    schema: u32,
    doc: Value,
}

/// Encodes a document as compressed `project.signals` bytes.
pub fn to_bytes(doc: &Document) -> Result<Vec<u8>, FileError> {
    let json = serde_json::to_vec(&EnvelopeOut { format: FORMAT, schema: SCHEMA, doc })?;
    Ok(zstd::encode_all(&json[..], ZSTD_LEVEL)?)
}

/// Decodes `project.signals` bytes.
pub fn from_bytes(bytes: &[u8]) -> Result<Document, FileError> {
    let json = zstd::decode_all(bytes)?;
    let env: EnvelopeIn = serde_json::from_slice(&json)?;
    if env.format != FORMAT {
        return Err(FileError::NotAProject);
    }
    if env.schema != SCHEMA {
        return Err(FileError::OtherVersion(env.schema));
    }
    let mut doc: Document = serde_json::from_value(env.doc)?;
    doc.drop_unused_curves();
    Ok(doc)
}

/// The text in `project.signals` bytes, to look for a name in without reading
/// the whole document.
pub fn text(bytes: &[u8]) -> Result<String, FileError> {
    Ok(String::from_utf8_lossy(&zstd::decode_all(bytes)?).into_owned())
}

/// Writes `file` atomically: to a temporary name, on the disk before it is
/// renamed over the old one, so a crash or a power cut leaves one or the
/// other whole.
pub fn write_atomic(file: &Path, bytes: &[u8]) -> io::Result<()> {
    use io::Write;
    let tmp = file.with_extension("signals.tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, file)
}

/// Saves a project bundle at `dir` (created if needed).
pub fn save_bundle(dir: &Path, doc: &Document) -> Result<(), FileError> {
    make_bundle(dir)?;
    write_atomic(&dir.join("project.signals"), &to_bytes(doc)?)?;
    Ok(())
}

/// Creates the bundle folder `dir` and those in it.
pub fn make_bundle(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    BUNDLE_DIRS.iter().try_for_each(|sub| fs::create_dir_all(dir.join(sub)))
}

/// Loads the project in bundle `dir`.
pub fn load_bundle(dir: &Path) -> Result<Document, FileError> {
    from_bytes(&fs::read(dir.join("project.signals"))?)
}

/// Writes an autosave into `dir/backups/`, named by `stamp` (such as a
/// timestamp), and keeps only the newest `keep` backups. Call it off the
/// audio and UI threads; a document clone is all it needs.
pub fn write_backup(dir: &Path, doc: &Document, stamp: &str, keep: usize) -> Result<PathBuf, FileError> {
    let b = dir.join("backups");
    fs::create_dir_all(&b)?;
    let path = b.join(format!("project-{stamp}.signals"));
    write_atomic(&path, &to_bytes(doc)?)?;
    let mut all: Vec<PathBuf> = fs::read_dir(&b)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "signals"))
        .collect();
    all.sort();
    let excess = all.len().saturating_sub(keep.max(1));
    for old in &all[..excess] {
        fs::remove_file(old)?;
    }
    Ok(path)
}
