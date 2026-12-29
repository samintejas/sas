//! Export: renders the song (or the loop) offline, exactly as it plays, and
//! writes it as a WAV file, or as one for each part of the mix (stems).

use std::path::Path;

use sat_disk::Sounds;
use sat_doc::Document;
use sat_doc::sat_time::Ticks;

/// What to export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// From the start to the last clip's end, then the tail until it falls silent.
    Song,
    /// The loop range, with no tail, so the file loops seamlessly.
    Loop,
}

/// Where `span` starts and ends, and whether it rings out.
fn range(doc: &Document, span: Span) -> Result<(Ticks, Ticks, bool), String> {
    let (from, to, tail) = match span {
        Span::Song => (Ticks::ZERO, sat_compile::song_end(doc), true),
        Span::Loop => (doc.loop_range.start, doc.loop_range.end, false),
    };
    match span {
        _ if to > from => Ok((from, to, tail)),
        Span::Song => Err("the song is empty".into()),
        Span::Loop => Err("the loop range is empty".into()),
    }
}

/// Why writing stems stopped.
struct Failed(String);

impl From<sat_compile::CompileError> for Failed {
    fn from(e: sat_compile::CompileError) -> Failed {
        Failed(e.to_string())
    }
}

impl From<sat_disk::DiskError> for Failed {
    fn from(e: sat_disk::DiskError) -> Failed {
        Failed(e.to_string())
    }
}

/// `name` with only what every system takes in a file name.
pub fn safe_name(name: &str) -> String {
    let s: String =
        name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(60).collect();
    let s = s.trim();
    if s.is_empty() { "untitled".into() } else { s.into() }
}

/// Renders `span` once and writes each of `stems` to a WAV file in `dir`,
/// numbered in track order. They are equally long, so they line up when
/// dropped at the same spot. Parts that stay silent (muted ones, say) get
/// no file. Returns how many were written and their length in seconds.
#[allow(clippy::too_many_arguments)]
pub fn export_stems(
    doc: &Document,
    sounds: &Sounds,
    plugins: &dyn sat_compile::Plugins,
    stretches: &sat_compile::Stretches,
    rate: f64,
    span: Span,
    stems: sat_compile::Stems,
    dir: &Path,
) -> Result<(usize, f64), String> {
    let range = range(doc, span)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tracks = stems.of(doc);
    let mut files = Vec::new();
    for (k, t) in tracks.iter().enumerate() {
        let path = dir.join(format!("{:02} {}.wav", k + 1, safe_name(&doc.tracks[t].name)));
        files.push(sat_disk::WavOut::create(&path, rate.round() as u32).map_err(|e| e.to_string())?);
    }
    let len = sat_compile::render_stems(doc, sounds, plugins, stretches, rate, range, &tracks, |k, l, r| {
        files[k].write(l, r).map_err(Failed::from)
    })
    .map_err(|e| e.0)?;
    let mut written = 0;
    for f in files {
        written += f.finish().map_err(|e| e.to_string())? as usize;
    }
    if written == 0 {
        return Err("every track is silent".into());
    }
    Ok((written, len as f64 / rate))
}

/// Renders `span` of `doc` at `rate`, with plugin modules running through
/// `plugins`, and writes it to `path`. Returns the length written, in
/// seconds.
pub fn export(
    doc: &Document,
    sounds: &Sounds,
    plugins: &dyn sat_compile::Plugins,
    stretches: &sat_compile::Stretches,
    rate: f64,
    span: Span,
    path: &Path,
) -> Result<f64, String> {
    let (from, to, tail) = range(doc, span)?;
    let (l, r) = sat_compile::render_range_with(doc, sounds, plugins, stretches, rate, from, to, tail)
        .map_err(|e| e.to_string())?;
    let secs = l.len() as f64 / rate;
    let sample = sat_disk::Sample { rate: rate as f32, l, r };
    sat_disk::encode(path, &sample).map_err(|e| e.to_string())?;
    Ok(secs)
}
