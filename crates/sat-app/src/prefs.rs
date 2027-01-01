//! Settings kept between runs: the interface scale, how snapping
//! and drawing start, and the docked layout. A plain `key = value` file in
//! the user's config folder, so it is easy to read and to reset by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use sat_doc::sat_time::Ticks;
use sat_modules::signals::{Look, SPANS, STARTS, VIEWS};
use sat_ui::dock::Dock;

/// The settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    /// The theme.
    pub look: sat_theme::Look,
    /// The interface scale.
    pub ui_scale: f64,
    /// The arrangement's snap, `None` off.
    pub snap: Option<Ticks>,
    /// The clip launcher shows in the song view.
    pub launcher: bool,
    /// The timeline shows in the song view.
    pub timeline: bool,
    /// The length a drawn note starts at.
    pub note_len: Ticks,
    /// Stopping returns the playhead to where play started (Shift+Space
    /// does the other).
    pub stop_returns: bool,
    /// The audio callback's buffer in frames (`None`: the device's default).
    pub buffer: Option<u32>,
    /// Threads the engine runs on, the audio thread included (`None`:
    /// chosen from the cores there are).
    pub threads: Option<u8>,
    /// The metronome clicks while playing.
    pub metronome: bool,
    /// Its level in dB.
    pub click_db: i8,
    /// Bars of count-in when recording from a stop.
    pub count_in: u8,
    /// Record quantize grid (`None`: as played).
    pub rec_quantize: Option<Ticks>,
    /// MIDI recording adds to the clips there instead of replacing them.
    pub overdub: bool,
    /// How the patch's scopes show their signals.
    pub scopes: Look,
    /// MIDI inputs switched on or off, by name (unlisted ones keep their default).
    pub midi_inputs: BTreeMap<String, bool>,
    /// The folders of samples in the browser.
    pub folders: Vec<PathBuf>,
    /// What is starred in the browser.
    pub saved: BTreeSet<String>,
    /// The docked layout.
    pub dock: Dock,
}

fn path() -> Option<PathBuf> {
    Some(crate::places::config()?.join("settings"))
}

impl Prefs {
    /// The settings before any are changed.
    pub fn defaults() -> Prefs {
        Prefs {
            look: sat_theme::Look::default(),
            ui_scale: crate::UI_SCALE,
            snap: Some(Ticks(sat_doc::sat_time::PPQ * 4)),
            launcher: true,
            timeline: true,
            note_len: Ticks::sixteenths(1),
            stop_returns: true,
            buffer: crate::audio::DEFAULT_BUFFER,
            threads: None,
            metronome: false,
            click_db: -6,
            count_in: 1,
            rec_quantize: None,
            overdub: false,
            scopes: Look::default(),
            midi_inputs: BTreeMap::new(),
            folders: Vec::new(),
            saved: BTreeSet::new(),
            dock: Dock::default(),
        }
    }

    /// Reads the settings over `defaults`; a missing or odd line keeps its default.
    pub fn load(defaults: Prefs) -> Prefs {
        let text = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        Prefs::parse(&text, defaults)
    }

    /// Parses `text` over `defaults`.
    pub fn parse(text: &str, mut p: Prefs) -> Prefs {
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let num = v.parse::<f64>().ok();
            let flag = match v {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
            match k {
                "theme" => p.look = sat_theme::Look::named(v).unwrap_or(p.look),
                "ui_scale" => p.ui_scale = num.map_or(p.ui_scale, |s| s.clamp(0.7, 1.4)),
                "snap" => p.snap = if v == "off" { None } else { v.parse().ok().map(Ticks).or(p.snap) },
                "launcher" => p.launcher = flag.unwrap_or(p.launcher),
                "timeline" => p.timeline = flag.unwrap_or(p.timeline),
                "note_len" => p.note_len = v.parse().ok().filter(|t| *t > 0).map_or(p.note_len, Ticks),
                "stop_returns" => p.stop_returns = flag.unwrap_or(p.stop_returns),
                "audio_buffer" => {
                    if v == "default" {
                        p.buffer = None
                    } else if let Ok(n) = v.parse::<u32>() {
                        p.buffer = Some(n.clamp(16, 8192))
                    }
                }
                "engine_threads" => {
                    if v == "auto" {
                        p.threads = None
                    } else if let Ok(n) = v.parse::<u8>() {
                        p.threads = Some(n.clamp(1, sat_engine::MAX_WORKERS as u8 + 1))
                    }
                }
                "metronome" => p.metronome = flag.unwrap_or(p.metronome),
                "click_db" => p.click_db = v.parse::<i8>().ok().map_or(p.click_db, |d| d.clamp(-40, 6)),
                "count_in" => p.count_in = v.parse::<u8>().ok().map_or(p.count_in, |n| n.min(8)),
                "rec_quantize" => {
                    p.rec_quantize =
                        if v == "off" { None } else { v.parse().ok().filter(|t| *t > 0).map(Ticks).or(p.rec_quantize) }
                }
                "overdub" => p.overdub = flag.unwrap_or(p.overdub),
                // "1 bar, in song, spectrum"
                "scopes" => {
                    let words: Vec<&str> = v.split(',').map(str::trim).collect();
                    let find = |names: &[&str]| names.iter().position(|n| words.contains(n)).map(|i| i as u8);
                    p.scopes = Look {
                        span: find(&SPANS).unwrap_or(p.scopes.span),
                        per_note: find(&STARTS).map_or(p.scopes.per_note, |i| i > 0),
                        view: find(&VIEWS).unwrap_or(p.scopes.view),
                    }
                }
                // "on name | off name | …" (names may hold anything but '|')
                "midi_inputs" => {
                    p.midi_inputs = v
                        .split('|')
                        .filter_map(|e| {
                            let e = e.trim();
                            e.strip_prefix("on ")
                                .map(|n| (n, true))
                                .or_else(|| e.strip_prefix("off ").map(|n| (n, false)))
                        })
                        .map(|(n, on)| (n.trim().to_string(), on))
                        .collect()
                }
                // a line for each
                "browser_folder" if !v.is_empty() => p.folders.push(v.into()),
                "browser_saved" if !v.is_empty() => {
                    p.saved.insert(v.into());
                }
                "left_open" => p.dock.left_open = flag.unwrap_or(p.dock.left_open),
                "panel_open" => p.dock.panel_open = flag.unwrap_or(p.dock.panel_open),
                "left_w" => p.dock.left_w = num.map_or(p.dock.left_w, |w| w.clamp(160.0, 900.0)),
                "roll_h" => p.dock.roll_h = num.map_or(p.dock.roll_h, |h| h.clamp(120.0, 1400.0)),
                _ => {}
            }
        }
        // one of the two always shows
        p.timeline |= !p.launcher;
        p
    }

    /// The settings as text.
    pub fn to_text(&self) -> String {
        let d = &self.dock;
        let folders = self.folders.iter().filter_map(|f| Some(("browser_folder", f.to_str()?)));
        let lists: String = folders
            .chain(self.saved.iter().map(|s| ("browser_saved", s.as_str())))
            .filter(|(_, v)| !v.contains('\n'))
            .map(|(k, v)| format!("{k} = {v}\n"))
            .collect();
        format!(
            "# Signals settings\ntheme = {}\nui_scale = {:.2}\nsnap = {}\nlauncher = {}\ntimeline = {}\nnote_len = {}\nstop_returns = {}\naudio_buffer = {}\nengine_threads = {}\n\
             left_open = {}\nleft_w = {:.0}\n\
             panel_open = {}\nroll_h = {:.0}\nmidi_inputs = {}\n\
             metronome = {}\nclick_db = {}\ncount_in = {}\nrec_quantize = {}\noverdub = {}\nscopes = {}, {}, {}\n{lists}",
            self.look.label(),
            self.ui_scale,
            self.snap.map_or("off".to_string(), |t| t.0.to_string()),
            self.launcher,
            self.timeline,
            self.note_len.0,
            self.stop_returns,
            self.buffer.map_or("default".to_string(), |n| n.to_string()),
            self.threads.map_or("auto".to_string(), |n| n.to_string()),
            d.left_open,
            d.left_w,
            d.panel_open,
            d.roll_h,
            self.midi_inputs
                .iter()
                .filter(|(n, _)| !n.contains('|'))
                .map(|(n, on)| format!("{} {n}", if *on { "on" } else { "off" }))
                .collect::<Vec<_>>()
                .join(" | "),
            self.metronome,
            self.click_db,
            self.count_in,
            self.rec_quantize.map_or("off".to_string(), |t| t.0.to_string()),
            self.overdub,
            SPANS[self.scopes.span as usize],
            STARTS[self.scopes.per_note as usize],
            VIEWS[self.scopes.view as usize],
        )
    }

    /// Writes the settings out (quietly: settings are a convenience).
    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, self.to_text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> Prefs {
        Prefs {
            look: sat_theme::Look::default(),
            ui_scale: 0.9,
            snap: Some(Ticks(3840)),
            launcher: false,
            timeline: true,
            note_len: Ticks(240),
            stop_returns: true,
            buffer: Some(1024),
            threads: None,
            metronome: false,
            click_db: -6,
            count_in: 1,
            rec_quantize: None,
            overdub: false,
            scopes: Look::default(),
            midi_inputs: BTreeMap::new(),
            folders: Vec::new(),
            saved: BTreeSet::new(),
            dock: Dock::default(),
        }
    }

    #[test]
    fn round_trips_and_ignores_junk() {
        let mut p = defaults();
        p.look = sat_theme::Look::Graphite;
        p.ui_scale = 1.1;
        p.snap = None;
        p.stop_returns = false;
        p.buffer = None;
        p.threads = Some(2);
        p.dock.left_w = 300.0;
        p.dock.panel_open = false;
        p.folders = vec!["/music/one = two".into(), "/kits".into()];
        p.saved = ["s:reese", "f:/kits/a.wav"].map(String::from).into();
        p.metronome = true;
        p.click_db = -12;
        p.count_in = 2;
        p.rec_quantize = Some(Ticks(240));
        p.overdub = true;
        p.scopes = Look { span: 2, per_note: true, view: 1 };
        p.midi_inputs.insert("nanoKEY2:nanoKEY2 MIDI 1".into(), true);
        p.midi_inputs.insert("Midi Through:Midi Through Port-0".into(), false);
        let back = Prefs::parse(&p.to_text(), defaults());
        assert_eq!(back, p);
        let odd = Prefs::parse("ui_scale = lots\nwhat = 3\nleft_shows = mixer\nnonsense", defaults());
        assert_eq!(odd, defaults());
    }
}
