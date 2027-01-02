//! The browser: one tree with everything there is to add, in the manner of
//! Ableton's plugin list. What suits the selected track comes first, then
//! what was saved, every module with its ready-made settings, whole sounds,
//! note patterns and samples. The foot shows what is picked: the module as
//! it will look, a sound's wave, a pattern's notes.
//!
//! The tree is worked out from [`BrowserView`] and the document for every
//! frame, so drawing, hit testing and the keys all read the same
//! [`rows`]. Picking tries a thing out; adding it is the app's part.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{AudioId, Document, Note, Op, TrackId, ZoneKind};
use sat_modules::library::{self, PATTERNS, SETTINGS, SOUNDS};
use sat_theme::{Rgba, Theme};
use vello::kurbo::{Point, Rect};

use crate::area;
use crate::demo_sounds;
use crate::icons::{self, Icon};
use crate::paint::{Align, Painter, TextStyle};

/// Height of the search row.
pub const SEARCH_H: f64 = 32.0;
/// Height of a row.
pub const ROW_H: f64 = 22.0;
/// Height of a row at the top of the tree.
pub const ROOT_H: f64 = 26.0;
/// How far each level is set in.
pub const STEP: f64 = 14.0;

/// The module folders and the kinds in each, in order.
pub const MODULES: [(&str, &[&str]); 8] = {
    use sat_modules::{chords::CHORD_BUILDER, fx, instrument as i, notefx as n};
    [
        (
            "note generators",
            &[sat_modules::PIANO_ROLL, sat_modules::EUCLID, CHORD_BUILDER, sat_modules::TURING, sat_modules::RECORDER],
        ),
        (
            "note effects",
            &[
                n::SCALE,
                n::GROOVE,
                n::ARP,
                n::CHORD,
                n::TRANSPOSE,
                n::CHANCE,
                n::VELOCITY,
                n::MERGE_NOTES,
                i::NOTE_SPLIT,
            ],
        ),
        (
            "instruments",
            &[
                i::WAVETABLE,
                i::GRANULAR,
                i::VCO,
                i::UNISON,
                i::FM_OP,
                i::STRING,
                i::NOISE,
                i::SAMPLER,
                i::MULTI,
                i::BASS_808,
                i::GUITAR,
                i::DRUM_RACK,
                i::VOICE_OUT,
            ],
        ),
        (
            "filter and modulation",
            &[
                i::FILTER,
                i::LADDER,
                i::VOWEL,
                i::ADSR,
                i::LFO,
                i::VCA,
                i::MIXER,
                i::RANDOM,
                i::FOLD,
                i::SHAPER,
                i::BANDS,
                i::RING,
                i::SPREAD,
                i::FOLLOWER,
            ],
        ),
        (
            "control",
            &[
                i::ATTEN,
                i::CV_MIX,
                i::SLEW,
                i::SAMPLE_HOLD,
                i::QUANTIZE,
                i::COMPARE,
                i::LOGIC,
                i::MATH,
                i::SWITCH,
                i::CLOCK,
                i::CLOCK_DIV,
                i::COUNT,
                i::STEPS,
                i::CURVE,
                i::PHASE,
                i::PULSE,
                i::CHANCE_GATE,
                i::LATCH,
                i::BUS_SEND,
                i::BUS_RECEIVE,
            ],
        ),
        (
            "audio effects",
            &[
                fx::EQ,
                fx::PEQ,
                fx::COMP,
                fx::LIMITER,
                fx::GATE,
                fx::DRIVE,
                fx::AMP,
                fx::TAPE,
                fx::CRUSH,
                fx::FX_FILTER,
                fx::DELAY,
                fx::FILTER_DELAY,
                fx::REVERB,
                fx::HALL,
                fx::CONVOLUTION,
                fx::CHORUS,
                fx::FLANGER,
                fx::PHASER,
                fx::TREMOLO,
                fx::RING_MOD,
                fx::PITCH,
                fx::FX_LFO,
                fx::FX_RANDOM,
                fx::FX_FOLLOWER,
            ],
        ),
        ("mix and routing", &[fx::UTILITY, fx::SPLIT, fx::BAND_SPLIT, fx::MERGE, fx::FX_SEND, fx::FX_RECEIVE]),
        ("for the panel", &[fx::SCOPE, fx::SPECTRUM, fx::HISTORY, fx::STEREO, fx::TUNER, fx::NOTES]),
    ]
};

/// Something the browser can add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A module, by kind.
    Module(&'static str),
    /// Ready-made settings of a module (an index into [`SETTINGS`]).
    Setting(usize),
    /// A whole sound (an index into [`SOUNDS`]).
    Sound(usize),
    /// A note pattern (an index into [`PATTERNS`]).
    Pattern(usize),
    /// A preset the user saved, by name.
    Preset(String),
    /// A sample that comes with sat (an index into [`demo_sounds::SAMPLES`]).
    Built(usize),
    /// A sound already in the project.
    InProject(AudioId),
    /// A sound file in one of the user's folders.
    File(PathBuf),
    /// A recorded instrument, an SFZ file in one of the user's folders.
    Recorded(PathBuf),
    /// Pick another folder of samples.
    AddFolder,
    /// A plugin installed on this computer.
    Plugin(std::sync::Arc<Plug>),
    /// Pick a plugin file that is somewhere else.
    AddPlugin,
}

/// An installed plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plug {
    /// How a module names it (see `sat_doc::Module::plugin`).
    pub spec: String,
    /// Its name.
    pub name: String,
    /// Who made it.
    pub vendor: String,
    /// It plays notes; an effect if not.
    pub instrument: bool,
}

impl Plug {
    fn id(&self) -> String {
        format!("c:{}:{}", if self.instrument { "i" } else { "e" }, self.spec)
    }

    /// The module that hosts it.
    pub fn kind(&self) -> &'static str {
        if self.instrument { sat_modules::instrument::PLUGIN_SYNTH } else { sat_modules::fx::PLUGIN }
    }
}

impl Item {
    /// A name that stays the same between runs, to remember what is saved
    /// (`None` for what can't be).
    pub fn id(&self) -> Option<String> {
        Some(match self {
            Item::Module(k) => format!("m:{k}"),
            Item::Setting(i) => format!("k:{}/{}", SETTINGS[*i].kind, SETTINGS[*i].name),
            Item::Sound(i) => format!("s:{}", SOUNDS[*i].name),
            Item::Pattern(i) => format!("n:{}", PATTERNS[*i].name),
            Item::Built(i) => format!("b:{}", demo_sounds::SAMPLES[*i].0),
            Item::File(p) => format!("f:{}", p.to_str()?),
            Item::Recorded(p) => format!("r:{}", p.to_str()?),
            Item::Plugin(x) => x.id(),
            Item::Preset(_) | Item::InProject(_) | Item::AddFolder | Item::AddPlugin => return None,
        })
    }

    /// The item [`Item::id`] names, if there still is one.
    pub fn from_id(id: &str) -> Option<Item> {
        let (sort, name) = id.split_once(':')?;
        match sort {
            "m" => all_kinds().find(|k| *k == name).map(Item::Module),
            "k" => SETTINGS.iter().position(|s| name.split_once('/') == Some((s.kind, s.name))).map(Item::Setting),
            "s" => SOUNDS.iter().position(|s| s.name == name).map(Item::Sound),
            "n" => PATTERNS.iter().position(|s| s.name == name).map(Item::Pattern),
            "b" => demo_sounds::SAMPLES.iter().position(|s| s.0 == name).map(Item::Built),
            "f" => Some(Item::File(name.into())),
            "r" => Some(Item::Recorded(name.into())),
            _ => None,
        }
    }

    /// Its name.
    pub fn label(&self, doc: &Document) -> String {
        match self {
            Item::Module(k) => sat_modules::label_of(k).into(),
            Item::Setting(i) => SETTINGS[*i].name.into(),
            Item::Sound(i) => SOUNDS[*i].name.into(),
            Item::Pattern(i) => PATTERNS[*i].name.into(),
            Item::Preset(n) => n.clone(),
            Item::Built(i) => demo_sounds::SAMPLES[*i].0.into(),
            Item::InProject(id) => doc.audio.get(id).map_or_else(String::new, |a| a.name.clone()),
            Item::File(p) | Item::Recorded(p) => stem(p),
            Item::AddFolder => "add a folder…".into(),
            Item::Plugin(x) => x.name.clone(),
            Item::AddPlugin => "add a plugin file…".into(),
        }
    }

    /// The words that describe it, which a search finds too.
    pub fn tags(&self) -> &'static [&'static str] {
        match self {
            Item::Sound(i) => SOUNDS[*i].tags,
            Item::Pattern(i) => PATTERNS[*i].tags,
            Item::Built(i) => demo_sounds::SAMPLES[*i].1,
            _ => &[],
        }
    }

    /// The module it adds, for a module or its settings.
    pub fn kind(&self) -> Option<&'static str> {
        match self {
            Item::Module(k) => Some(k),
            Item::Setting(i) => Some(SETTINGS[*i].kind),
            Item::Plugin(x) => Some(x.kind()),
            _ => None,
        }
    }

    /// Is it a module as it comes, marked with its zone's colour?
    fn lone(&self) -> bool {
        matches!(self, Item::Module(_) | Item::Plugin(_))
    }

    /// Does it ask for a file, rather than add something?
    pub fn asks(&self) -> bool {
        matches!(self, Item::AddFolder | Item::AddPlugin)
    }

    /// Is it a sound recording?
    pub fn is_sample(&self) -> bool {
        matches!(self, Item::Built(_) | Item::InProject(_) | Item::File(_))
    }
}

fn all_kinds() -> impl Iterator<Item = &'static str> {
    MODULES.iter().flat_map(|(_, kinds)| kinds.iter().copied())
}

fn stem(p: &Path) -> String {
    p.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

/// A folder of sound files on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    /// Where it is.
    pub path: PathBuf,
    /// The folders in it that hold sounds, by name.
    pub dirs: Vec<Folder>,
    /// Its sound files, by name.
    pub files: Vec<PathBuf>,
    /// Its recorded instruments (SFZ files), by name.
    pub instruments: Vec<PathBuf>,
}

/// Most sound files listed from one folder.
const MOST_FILES: usize = 20_000;
/// How deep folders are followed.
const DEEPEST: usize = 8;

impl Folder {
    /// Reads `path`: its sound files, SFZ files and the folders in it that have any.
    /// Links to folders are not followed, and a very large folder is cut
    /// short. It can take a while: call it off the interface's thread.
    pub fn read(path: &Path) -> Folder {
        let mut left = MOST_FILES;
        Folder::read_in(path, 0, &mut left)
    }

    fn read_in(path: &Path, depth: usize, left: &mut usize) -> Folder {
        let mut f = Folder { path: path.into(), ..Folder::default() };
        let mut dirs = Vec::new();
        for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
            let (Ok(ty), at) = (e.file_type(), e.path()) else { continue };
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if ty.is_dir() {
                dirs.push(at);
            } else if *left > 0 && sat_disk::is_sound(&at) {
                *left -= 1;
                f.files.push(at);
            } else if sat_disk::instrument::is_instrument(&at) {
                f.instruments.push(at);
            }
        }
        f.files.sort_by_key(|p| stem(p).to_lowercase());
        f.instruments.sort_by_key(|p| stem(p).to_lowercase());
        dirs.sort_by_key(|p| stem(p).to_lowercase());
        if depth < DEEPEST {
            for d in dirs {
                let d = Folder::read_in(&d, depth + 1, left);
                if !(d.dirs.is_empty() && d.files.is_empty() && d.instruments.is_empty()) {
                    f.dirs.push(d);
                }
            }
        }
        f
    }

    /// Its name.
    pub fn name(&self) -> String {
        self.path.file_name().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

/// A sound file and its overview, to draw its wave.
pub type Heard = (PathBuf, Vec<(f32, f32)>);

/// The browser's state.
#[derive(Debug, Clone, PartialEq)]
pub struct BrowserView {
    /// The search text.
    pub query: String,
    /// The search field takes the keys.
    pub typing: bool,
    /// The tree takes the arrow keys.
    pub focus: bool,
    /// The folders that are open.
    pub open: BTreeSet<String>,
    /// The folders closed by hand while a search shows them all open.
    pub shut: BTreeSet<String>,
    /// The picked row, by [`Row::key`].
    pub at: Option<String>,
    /// Vertical scroll.
    pub scroll: f64,
    /// Bring the picked row into view.
    pub reveal: bool,
    /// Saved presets' names.
    pub presets: Vec<String>,
    /// What was starred, by [`Item::id`].
    pub saved: BTreeSet<String>,
    /// The user's sample folders.
    pub folders: Vec<Folder>,
    /// The plugins installed here, by name.
    pub plugins: Vec<std::sync::Arc<Plug>>,
    /// What suits the selected track or module: a heading and the items.
    pub suits: Option<(String, Vec<Item>)>,
    /// Show only what is like this.
    pub like: Option<Item>,
    /// The picked item is being tried out on the track, so it can be kept or
    /// put back.
    pub trying: bool,
    /// The overview of the sound file last heard.
    pub heard: Option<Heard>,
    /// What adding the picked item does, for its button.
    pub action: String,
}

impl Default for BrowserView {
    fn default() -> BrowserView {
        BrowserView {
            query: String::new(),
            typing: false,
            focus: false,
            open: ["suits", "modules"].map(String::from).into(),
            shut: BTreeSet::new(),
            at: None,
            scroll: 0.0,
            reveal: false,
            presets: Vec::new(),
            saved: BTreeSet::new(),
            folders: Vec::new(),
            plugins: Vec::new(),
            suits: None,
            like: None,
            trying: false,
            heard: None,
            action: "add".into(),
        }
    }
}

/// A row of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Its place in the tree, folder by folder.
    pub key: String,
    /// How many folders it is in.
    pub depth: usize,
    /// What it says.
    pub label: String,
    /// What it adds, unless it is only a folder.
    pub item: Option<Item>,
    /// Whether it opens, and is open.
    pub open: Option<bool>,
}

struct Node {
    key: String,
    label: String,
    item: Option<Item>,
    kids: Vec<Node>,
}

fn leaf(doc: &Document, item: Item) -> Node {
    let key = item.id().unwrap_or_else(|| match &item {
        Item::Preset(n) => format!("p:{n}"),
        Item::InProject(id) => format!("a:{}", id.0),
        Item::AddPlugin => "add plugin".into(),
        _ => "add".into(),
    });
    Node { key, label: item.label(doc), item: Some(item), kids: Vec::new() }
}

fn dir(key: &str, label: impl Into<String>, kids: Vec<Node>) -> Node {
    Node { key: key.into(), label: label.into(), item: None, kids }
}

fn module(doc: &Document, kind: &'static str) -> Node {
    let mut n = leaf(doc, Item::Module(kind));
    n.kids = library::settings_of(kind).map(|i| leaf(doc, Item::Setting(i))).collect();
    n
}

/// Folders of `items` by their first tag, in the order they come.
fn by_use(doc: &Document, items: impl Iterator<Item = Item>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for x in items {
        let use_ = x.tags().first().copied().unwrap_or("other");
        match out.iter_mut().find(|n| n.key == use_) {
            Some(n) => n.kids.push(leaf(doc, x)),
            None => out.push(dir(use_, use_, vec![leaf(doc, x)])),
        }
    }
    out
}

/// The branch for a folder on disk at `path` of the tree. What is in a
/// closed one is left out: there can be thousands of files.
fn folder(view: &BrowserView, doc: &Document, f: &Folder, path: &str) -> Node {
    let key = f.path.display().to_string();
    let path = format!("{path}>{key}");
    let kids = if view.query.trim().is_empty() && !view.open.contains(&path) {
        Vec::new()
    } else {
        (f.dirs.iter().map(|d| folder(view, doc, d, &path)))
            .chain(f.instruments.iter().map(|p| leaf(doc, Item::Recorded(p.clone()))))
            .chain(f.files.iter().map(|p| leaf(doc, Item::File(p.clone()))))
            .collect()
    };
    Node { key, label: f.name(), item: None, kids }
}

/// How alike two items are: the words they share, their use counting twice.
fn alike(a: &Item, b: &Item) -> usize {
    if std::mem::discriminant(a) != std::mem::discriminant(b) {
        return 0;
    }
    let (x, y) = (a.tags(), b.tags());
    x.iter().filter(|t| y.contains(t)).count() + usize::from(!x.is_empty() && x.first() == y.first())
}

/// The key of the folder with the installed plugins.
pub const PLUGINS: &str = "plugins";
/// More plugins than this are in folders by who made them.
const LONG_LIST: usize = 24;

fn plugins(view: &BrowserView, doc: &Document) -> Vec<Node> {
    let mut out = Vec::new();
    for (label, instrument) in [("instruments", true), ("effects", false)] {
        let all: Vec<_> = view.plugins.iter().filter(|p| p.instrument == instrument).collect();
        let put = |p: &std::sync::Arc<Plug>| leaf(doc, Item::Plugin(p.clone()));
        let kids = if all.len() > LONG_LIST {
            let mut makers: std::collections::BTreeMap<String, Vec<Node>> = Default::default();
            for p in all {
                let who = if p.vendor.is_empty() { "other" } else { p.vendor.trim() };
                makers.entry(who.to_string()).or_default().push(put(p));
            }
            let mut dirs: Vec<Node> = makers.into_iter().map(|(who, kids)| dir(&who, who.clone(), kids)).collect();
            dirs.sort_by_key(|d| d.label.to_lowercase());
            dirs
        } else {
            all.into_iter().map(put).collect()
        };
        if !kids.is_empty() {
            out.push(dir(label, label, kids));
        }
    }
    out.push(leaf(doc, Item::AddPlugin));
    out
}

fn tree(view: &BrowserView, doc: &Document) -> Vec<Node> {
    if let Some(like) = &view.like {
        let mut found: Vec<(usize, Item)> = (0..SOUNDS.len())
            .map(Item::Sound)
            .chain((0..PATTERNS.len()).map(Item::Pattern))
            .map(|x| (alike(like, &x), x))
            .filter(|(n, x)| *n > 1 && x != like)
            .collect();
        found.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
        let kids = found.into_iter().map(|(_, x)| leaf(doc, x)).collect();
        return vec![dir("like", format!("like {}", like.label(doc)), kids)];
    }
    let mut out = Vec::new();
    if let Some((label, items)) = &view.suits {
        out.push(dir("suits", label.clone(), items.iter().map(|x| leaf(doc, x.clone())).collect()));
    }
    let mut saved: Vec<Node> = view.presets.iter().map(|n| leaf(doc, Item::Preset(n.clone()))).collect();
    let plugin = |id: &str| view.plugins.iter().find(|p| p.id() == id).cloned().map(Item::Plugin);
    saved.extend(view.saved.iter().filter_map(|id| Item::from_id(id).or_else(|| plugin(id))).map(|x| leaf(doc, x)));
    out.push(dir("saved", "saved", saved));
    let mods = MODULES.iter().map(|(n, kinds)| dir(n, *n, kinds.iter().map(|k| module(doc, k)).collect())).collect();
    out.push(dir("modules", "modules", mods));
    out.push(dir(PLUGINS, "plugins", plugins(view, doc)));
    out.push(dir("sounds", "sounds", by_use(doc, (0..SOUNDS.len()).map(Item::Sound))));
    out.push(dir("notes", "notes", by_use(doc, (0..PATTERNS.len()).map(Item::Pattern))));
    let mut samples = by_use(doc, (0..demo_sounds::SAMPLES.len()).map(Item::Built));
    // frozen tracks are the project's own business, and the app's recorded
    // instruments are among the sounds
    let shown = |a: &&sat_doc::AudioFile| !a.file.starts_with("freeze/") && !a.in_library();
    let mut own: Vec<_> = doc.audio.values().filter(shown).collect();
    own.sort_by_key(|a| a.name.to_lowercase());
    if !own.is_empty() {
        let kids = own.into_iter().map(|a| leaf(doc, Item::InProject(a.id))).collect();
        samples.push(dir("project", "in this project", kids));
    }
    samples.extend(view.folders.iter().map(|f| folder(view, doc, f, "samples")));
    samples.push(leaf(doc, Item::AddFolder));
    out.push(dir("samples", "samples", samples));
    out
}

/// The rows showing, top to bottom. A search leaves only the branches it
/// finds something in, all open.
pub fn rows(view: &BrowserView, doc: &Document) -> Vec<Row> {
    let query = view.query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut out = Vec::new();
    for n in tree(view, doc) {
        // these list again what is found further down
        if !words.is_empty() && (n.key == "suits" || n.key == "saved") {
            continue;
        }
        walk(view, &words, n, 0, "", "", &mut out);
    }
    out
}

/// The words `n` is found by: the folders it is in, its name and its tags.
fn found_by(n: &Node, above: &str) -> String {
    let tags = n.item.as_ref().map_or(&[][..], |x| x.tags());
    let maker = if let Some(Item::Plugin(p)) = &n.item { p.vendor.to_lowercase() } else { String::new() };
    format!("{above} {} {} {maker}", n.label.to_lowercase(), tags.join(" "))
}

fn finds(words: &[&str], n: &Node, above: &str) -> bool {
    let text = found_by(n, above);
    (n.item.as_ref().is_some_and(|x| !x.asks()) && words.iter().all(|w| text.contains(w)))
        || n.kids.iter().any(|k| finds(words, k, &text))
}

fn walk(view: &BrowserView, words: &[&str], n: Node, depth: usize, path: &str, above: &str, out: &mut Vec<Row>) {
    if !words.is_empty() && !finds(words, &n, above) {
        return;
    }
    let text = found_by(&n, above);
    let key = if path.is_empty() { n.key } else { format!("{path}>{}", n.key) };
    let all_open = !words.is_empty() || view.like.is_some();
    let open = (!n.kids.is_empty() || n.item.is_none())
        .then(|| if all_open { !view.shut.contains(&key) } else { view.open.contains(&key) });
    out.push(Row { key: key.clone(), depth, label: n.label, item: n.item, open });
    if open == Some(true) {
        for k in n.kids {
            walk(view, words, k, depth + 1, &key, &text, out);
        }
    }
}

impl BrowserView {
    /// Opens or closes folder `key`.
    pub fn set_open(&mut self, key: &str, open: bool) {
        let (set, put) = if self.query.trim().is_empty() && self.like.is_none() {
            (&mut self.open, open)
        } else {
            (&mut self.shut, !open)
        };
        if put {
            set.insert(key.into());
        } else {
            set.remove(key);
        }
    }

    /// Closes every folder.
    pub fn close_all(&mut self) {
        self.open.clear();
        self.scroll = 0.0;
    }

    /// The picked row.
    pub fn picked(&self, doc: &Document) -> Option<Row> {
        let at = self.at.as_ref()?;
        rows(self, doc).into_iter().find(|r| r.key == *at)
    }

    /// The picked item.
    pub fn item(&self, doc: &Document) -> Option<Item> {
        self.picked(doc)?.item.filter(|x| !x.asks())
    }

    fn go(&mut self, key: String) {
        self.at = Some(key);
        self.reveal = true;
    }

    /// What a search found best: the item whose own name has the words, else
    /// the first one found through its folder or tags.
    pub fn best(&self, doc: &Document) -> Option<Row> {
        let query = self.query.trim().to_lowercase();
        let mut found: Vec<Row> = rows(self, doc).into_iter().filter(|r| r.item.is_some()).collect();
        let misses = |r: &Row| {
            let name = r.label.to_lowercase();
            if name.starts_with(&query) {
                0
            } else {
                1 + query.split_whitespace().filter(|w| !name.contains(w)).count()
            }
        };
        let best = (0..found.len()).min_by_key(|i| misses(&found[*i]))?;
        Some(found.swap_remove(best))
    }

    /// Up or down arrow: picks the row `by` away; the new row.
    pub fn step(&mut self, doc: &Document, by: isize) -> Option<Row> {
        if self.at.is_none() && by > 0 && !self.query.trim().is_empty() {
            let row = self.best(doc)?;
            self.go(row.key.clone());
            return Some(row);
        }
        let rows = rows(self, doc);
        let i = self.at.as_ref().and_then(|k| rows.iter().position(|r| r.key == *k));
        let to = match i {
            Some(i) => i.saturating_add_signed(by).min(rows.len().checked_sub(1)?),
            None if by > 0 => 0,
            None => rows.len().checked_sub(1)?,
        };
        let row = rows.into_iter().nth(to)?;
        self.go(row.key.clone());
        Some(row)
    }

    /// Right opens a folder or steps into it; left closes it or steps out
    /// to the one it is in.
    pub fn sideways(&mut self, doc: &Document, right: bool) -> Option<Row> {
        let all = rows(self, doc);
        let Some(i) = self.at.as_ref().and_then(|k| all.iter().position(|r| r.key == *k)) else {
            return self.step(doc, 1);
        };
        match (right, all[i].open) {
            (true, Some(false)) => self.set_open(&all[i].key, true),
            (false, Some(true)) => self.set_open(&all[i].key, false),
            (true, Some(true)) => return self.step(doc, 1).filter(|r| r.depth > all[i].depth),
            (true, None) => {}
            (false, _) => {
                let up = all[..i].iter().rev().find(|r| r.depth < all[i].depth)?.clone();
                self.go(up.key.clone());
                return Some(up);
            }
        }
        None
    }

    /// Stars or unstars `item`.
    pub fn star(&mut self, item: &Item) {
        if let Some(id) = item.id()
            && !self.saved.remove(&id)
        {
            self.saved.insert(id);
        }
    }

    /// Is `item` starred?
    pub fn starred(&self, item: &Item) -> bool {
        item.id().is_some_and(|id| self.saved.contains(&id))
    }
}

/// What suits the selection: what often comes after `after` when a module of
/// the patch showing is selected, else sounds and patterns for what the
/// selected clip plays.
pub fn suits(
    doc: &Document,
    track: Option<TrackId>,
    clip: Option<sat_doc::ClipId>,
    after: Option<&sat_doc::Module>,
) -> Option<(String, Vec<Item>)> {
    if let Some(m) = after {
        let next: Vec<Item> = library::next_after(&m.kind).iter().map(|k| Item::Module(k)).collect();
        return (!next.is_empty()).then(|| (format!("after {}", m.name), next));
    }
    let t = doc.tracks.get(&track?)?;
    let clip = clip.filter(|c| doc.clips.get(c).is_some_and(|c| c.track == t.id))?;
    let (sounds, notes): (&[&str], &str) = match library::role(doc, clip)? {
        "drums" => (&["drums"], "drums"),
        "bass" => (&["bass"], "bass"),
        "pad" => (&["pad", "keys"], "chords"),
        _ => (&["lead", "pluck"], "melody"),
    };
    let mut items: Vec<Item> = sounds
        .iter()
        .flat_map(|u| (0..SOUNDS.len()).filter(move |i| SOUNDS[*i].tags[0] == *u))
        .map(Item::Sound)
        .take(3)
        .collect();
    items.extend((0..PATTERNS.len()).filter(|i| PATTERNS[*i].tags[0] == notes).take(2).map(Item::Pattern));
    Some((format!("suits {}", t.name), items))
}

/// What is under a point in the browser.
#[derive(Debug, Clone, PartialEq)]
pub enum BrowserHit {
    /// The search field.
    Search,
    /// Clear the search.
    Clear,
    /// Close every folder.
    CloseAll,
    /// A row; `true` on the arrow that opens it.
    Row(Row, bool),
    /// Star the picked item, or take its star off.
    Star,
    /// Show what is like the picked item.
    Like,
    /// Add or keep the picked item.
    Keep,
    /// Undo trying it.
    Back,
    /// Nothing.
    Nothing,
}

/// The foot: what is picked.
#[derive(Debug, Clone, PartialEq)]
pub struct Foot {
    /// The item.
    pub item: Item,
    /// The whole foot.
    pub rect: Rect,
    /// Its picture.
    pub picture: Option<Rect>,
    /// The star.
    pub star: Option<Rect>,
    /// "More like this".
    pub like: Option<Rect>,
    /// The button that adds or keeps it, and its label.
    pub keep: (Rect, String),
    /// Puts the track back as it was.
    pub back: Option<Rect>,
}

/// The browser's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct BrowserLayout {
    /// The search field.
    pub search: Rect,
    /// The button at its end: clears the search, or closes all folders.
    pub end: Rect,
    /// The scrolling tree.
    pub body: Rect,
    /// The rows on screen.
    pub rows: Vec<(Row, Rect)>,
    /// What is picked.
    pub foot: Option<Foot>,
    /// How far the tree scrolls.
    pub max_scroll: f64,
    /// Where it is scrolled to, the picked row brought into view if asked.
    pub scroll: f64,
}

/// A text button's width.
fn button_w(label: &str) -> f64 {
    label.chars().count() as f64 * 6.4 + 20.0
}

/// The size a module's card is shown at in a foot `w` wide.
fn card_size(kind: &str, w: f64) -> (f64, f64, f64) {
    let (doc, m) = alone(kind, None);
    let m = &doc.modules[&m];
    let (cw, ch) = (crate::patch::card_w(m), crate::patch::card_h(&doc, m));
    let z = (w / cw).min(PICTURE_MAX / ch).min(1.0);
    (cw * z, ch * z, z)
}

/// The tallest picture of a module.
const PICTURE_MAX: f64 = 210.0;
/// The height of the other pictures.
const PICTURE_H: f64 = 64.0;

/// A document with just one module, to draw it as it will look.
fn alone(kind: &str, setting: Option<usize>) -> (Document, sat_doc::ModuleId) {
    let mut doc = Document::new(1);
    let (_, op) = Op::add_track("", None, 0);
    let grids = if let Op::AddTrack { grids, .. } = &op { *grids } else { unreachable!() };
    let zone = match crate::patch::module_zone(kind) {
        ZoneKind::Source => grids.source,
        ZoneKind::Instrument => grids.instrument,
        ZoneKind::Fx => Some(grids.fx),
    };
    let _ = sat_doc::apply(&mut doc, op);
    let (id, mut op) = sat_modules::add_module(&doc, zone.expect("a track has every zone"), kind, (0.0, 0.0));
    if let (Op::AddModule { params, .. }, Some(s)) = (&mut op, setting) {
        *params = SETTINGS[s].params();
    }
    let _ = sat_doc::apply(&mut doc, op);
    (doc, id)
}

impl BrowserLayout {
    /// Lays out the browser in the area `r`.
    pub fn new(view: &BrowserView, doc: &Document, r: Rect) -> BrowserLayout {
        let y = r.y0;
        let end = Rect::new(r.x1 - 28.0, y, r.x1 - 4.0, y + SEARCH_H);
        let search = Rect::new(r.x0, y, end.x0, y + SEARCH_H);
        let top = y + SEARCH_H;
        let foot = view.item(doc).map(|x| Foot::new(view, x, Rect::new(r.x0, top, r.x1, r.y1.max(top))));
        let body = Rect::new(r.x0, top, r.x1, foot.as_ref().map_or(r.y1.max(top), |f| f.rect.y0));
        let mut at = 4.0;
        let mut placed: Vec<(Row, Rect)> = Vec::new();
        for row in rows(view, doc) {
            let h = if row.depth == 0 { ROOT_H } else { ROW_H };
            placed.push((row, Rect::new(body.x0, at, body.x1, at + h)));
            at += h;
        }
        let max_scroll = (at + 8.0 - body.height()).max(0.0);
        let mut scroll = view.scroll;
        if view.reveal
            && let Some((_, q)) = placed.iter().find(|(r, _)| Some(&r.key) == view.at.as_ref())
        {
            scroll = scroll.min(q.y0 - 4.0).max(q.y1 + 4.0 - body.height());
        }
        let scroll = scroll.clamp(0.0, max_scroll);
        let rows = placed
            .into_iter()
            .map(|(row, q)| (row, Rect::new(q.x0, q.y0 + body.y0 - scroll, q.x1, q.y1 + body.y0 - scroll)))
            .filter(|(_, q)| q.y1 > body.y0 && q.y0 < body.y1)
            .collect();
        BrowserLayout { search, end, body, rows, foot, max_scroll, scroll }
    }

    /// Where a row's arrow is.
    pub fn arrow(row: &Row, r: Rect) -> Rect {
        let x = r.x0 + 6.0 + row.depth as f64 * STEP;
        Rect::new(x, r.y0, x + 16.0, r.y1)
    }

    /// What is under `pt`.
    pub fn hit(&self, view: &BrowserView, pt: Point) -> BrowserHit {
        if self.end.contains(pt) {
            let found = !view.query.is_empty() || view.like.is_some();
            return if found { BrowserHit::Clear } else { BrowserHit::CloseAll };
        }
        if self.search.contains(pt) {
            return BrowserHit::Search;
        }
        if let Some(f) = self.foot.as_ref().filter(|f| f.rect.contains(pt)) {
            let on = |r: Option<Rect>| r.is_some_and(|r| r.contains(pt));
            return match () {
                _ if on(f.star) => BrowserHit::Star,
                _ if on(f.like) => BrowserHit::Like,
                _ if f.keep.0.contains(pt) => BrowserHit::Keep,
                _ if on(f.back) => BrowserHit::Back,
                _ => BrowserHit::Nothing,
            };
        }
        if !self.body.contains(pt) {
            return BrowserHit::Nothing;
        }
        self.rows.iter().find(|(_, r)| r.contains(pt)).map_or(BrowserHit::Nothing, |(row, r)| {
            BrowserHit::Row(row.clone(), row.open.is_some() && BrowserLayout::arrow(row, *r).contains(pt))
        })
    }
}

impl Foot {
    fn new(view: &BrowserView, item: Item, all: Rect) -> Foot {
        let inner = all.width() - 24.0;
        let pic = match &item {
            Item::Module(_) | Item::Setting(_) => card_size(item.kind().unwrap_or_default(), inner).1,
            Item::Preset(_) | Item::Plugin(_) | Item::Recorded(_) => 0.0,
            _ => PICTURE_H,
        };
        // a short window keeps its tree and leaves the picture out
        let pic = if pic + 72.0 > all.height() * 0.6 { 0.0 } else { pic };
        let h = pic + if pic > 0.0 { 82.0 } else { 72.0 };
        let rect = Rect::new(all.x0, (all.y1 - h).max(all.y0), all.x1, all.y1);
        let picture =
            (pic > 0.0).then(|| Rect::new(rect.x0 + 12.0, rect.y0 + 12.0, rect.x1 - 12.0, rect.y0 + 12.0 + pic));
        let y = rect.y1 - 66.0;
        let small = |i: f64| Rect::new(rect.x1 - 32.0 - 24.0 * i, y, rect.x1 - 8.0 - 24.0 * i, y + 24.0);
        let star = item.id().map(|_| small(0.0));
        let like = matches!(item, Item::Sound(_) | Item::Pattern(_)).then(|| small(1.0));
        let label = if view.trying { "keep".to_string() } else { view.action.clone() };
        let by = rect.y1 - 34.0;
        let keep = Rect::new(rect.x0 + 12.0, by, rect.x0 + 12.0 + button_w(&label), by + 22.0);
        let back = view.trying.then(|| Rect::new(keep.x1 + 6.0, by, keep.x1 + 6.0 + button_w("put back"), by + 22.0));
        Foot { item, rect, picture, star, like, keep: (keep, label), back }
    }
}

/// The colour of a module's square, as on its card.
fn zone_col(kind: &str) -> Rgba {
    use crate::patch::{color_zone, kind_color, module_zone};
    kind_color(color_zone(kind, module_zone(kind)))
}

/// Another kind goes by the same name: which one is meant needs saying.
fn twin(kind: &str) -> bool {
    all_kinds().filter(|k| sat_modules::label_of(k) == sat_modules::label_of(kind)).count() > 1
}

fn root_icon(key: &str) -> Icon {
    match key {
        "suits" => Icon::Check,
        "saved" => Icon::Star,
        "modules" => Icon::Module,
        "sounds" | "like" => Icon::Wave,
        "notes" => Icon::Notes,
        PLUGINS => Icon::Expand,
        _ => Icon::Bars,
    }
}

/// Draws the browser in the area `r` and returns its layout.
pub fn draw(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    sounds: &sat_disk::Pool,
    view: &BrowserView,
    r: Rect,
) -> BrowserLayout {
    let c = &th.c;
    let l = BrowserLayout::new(view, doc, r);
    area::region(p, th, r);
    draw_search(p, th, view, &l);
    let words = view.query.to_lowercase();
    let word = words.split_whitespace().max_by_key(|w| w.len()).filter(|w| w.len() > 1);
    p.clip(l.body, |p| {
        for (row, q) in &l.rows {
            let at = view.at.as_ref() == Some(&row.key);
            let folder = row.item.is_none();
            let cy = q.center().y;
            if at {
                p.rect(*q, c.text_max.mix(c.bg_surface, if view.focus || view.typing { 0.14 } else { 0.09 }));
            }
            for d in 0..row.depth {
                p.vline(q.x0 + 13.0 + d as f64 * STEP, q.y0, q.y1, c.border_subtle);
            }
            let arrow = BrowserLayout::arrow(row, *q);
            if let Some(open) = row.open {
                let ic = if open { Icon::ChevronDown } else { Icon::ChevronRight };
                let ink = if at { c.text_max } else { c.text_secondary };
                icons::draw(p, ic, Rect::from_center_size(arrow.center(), (11.0, 11.0)), ink);
            }
            let mut x = arrow.x1 + 4.0;
            let mut style = TextStyle::sans(12.0, if at { c.text_max } else { c.text_primary });
            if row.depth == 0 {
                let ic = root_icon(row.key.split('>').next().unwrap_or(""));
                icons::draw(p, ic, Rect::from_center_size(Point::new(x + 6.0, cy), (14.0, 14.0)), c.text_strong);
                x += 20.0;
                style = TextStyle::sans(12.5, c.text_max).medium();
            } else if let Some(k) = row.item.as_ref().filter(|x| x.lone()).and_then(Item::kind) {
                p.rect(Rect::new(x, cy - 3.5, x + 7.0, cy + 3.5), zone_col(k));
                x += 13.0;
            } else if folder {
                style = TextStyle::sans(12.0, if at { c.text_max } else { c.text_strong });
            }
            let mut right = q.x1 - 10.0;
            let small = TextStyle::mono(10.0, c.text_secondary);
            if let Some(Item::Module(k)) = row.item
                && twin(k)
            {
                let zone = if crate::patch::module_zone(k) == ZoneKind::Fx { "fx" } else { "voice" };
                right -= p.text(right, cy, zone, &small, Align::Right) + 6.0;
            }
            if let Some(x) = &row.item
                && !row.key.starts_with("saved")
                && view.starred(x)
            {
                icons::draw(
                    p,
                    Icon::StarFull,
                    Rect::from_center_size(Point::new(right - 5.0, cy), (11.0, 11.0)),
                    c.text_secondary,
                );
                right -= 16.0;
            }
            if folder
                && row.depth == 0
                && row.key == "saved"
                && view.saved.is_empty()
                && view.presets.is_empty()
                && row.open == Some(true)
            {
                p.text(right, cy, "star things to keep them here", &small, Align::Right);
            }
            // what the search found, marked
            if let Some(w) = word
                && let Some(i) = row.label.to_lowercase().find(w).filter(|i| row.label.is_char_boundary(*i))
                && let Some(hit) = row.label.get(i..i + w.len())
            {
                let a = x + if i == 0 { 0.0 } else { p.fonts.measure(&row.label[..i], &style) as f64 };
                let b = a + p.fonts.measure(hit, &style) as f64;
                p.rect(Rect::new(a, cy - 8.0, b, cy + 8.0), c.text_max.mix(c.bg_surface, 0.16));
            }
            p.text_fit(x, cy, &row.label, &style, right - x);
        }
        if l.rows.is_empty() {
            let t = TextStyle::sans(12.0, c.text_secondary);
            p.text(l.body.center().x, l.body.y0 + 30.0, "nothing matches", &t, Align::Center);
        }
    });
    if l.max_scroll > 0.0 {
        let all = l.body.height();
        let h = (all * all / (all + l.max_scroll)).max(24.0);
        let y = l.body.y0 + (all - h) * l.scroll / l.max_scroll;
        p.rect(Rect::new(r.x1 - 3.0, y, r.x1 - 1.0, y + h), c.border_strong.alpha(0.6));
    }
    if let Some(f) = &l.foot {
        draw_foot(p, th, doc, sounds, view, f);
    }
    l
}

fn draw_search(p: &mut Painter<'_>, th: &Theme, view: &BrowserView, l: &BrowserLayout) {
    let c = &th.c;
    let s = l.search;
    let cy = s.center().y;
    icons::draw(p, Icon::Search, Rect::new(s.x0 + 10.0, cy - 6.0, s.x0 + 22.0, cy + 6.0), c.text_secondary);
    let st = TextStyle::sans(12.0, c.text_max);
    let tx = s.x0 + 30.0;
    let room = s.x1 - tx - 8.0;
    if view.query.is_empty() && !view.typing {
        p.text(tx, cy, "search", &TextStyle::sans(12.0, c.text_secondary), Align::Left);
    }
    let w = if view.query.is_empty() { 0.0 } else { p.fonts.measure(&view.query, &st) as f64 };
    // a long search shows its end, where the typing is
    let x = tx - (w - room).max(0.0);
    p.clip(Rect::new(tx, s.y0, s.x1 - 6.0, s.y1), |p| {
        if !view.query.is_empty() {
            p.text(x, cy, &view.query, &st, Align::Left);
        }
    });
    if view.typing {
        p.vline(x + w + 1.0, cy - 7.0, cy + 7.0, c.accent_primary);
    }
    let line = if view.typing { c.accent_primary } else { c.border_default };
    p.hline(s.x0, l.end.x1 + 4.0, s.y1 - 1.0, line);
    let ic = if view.query.is_empty() && view.like.is_none() { Icon::FoldAll } else { Icon::Close };
    icons::draw(p, ic, Rect::from_center_size(l.end.center(), (12.0, 12.0)), c.text_secondary);
}

fn draw_foot(p: &mut Painter<'_>, th: &Theme, doc: &Document, sounds: &sat_disk::Pool, view: &BrowserView, f: &Foot) {
    let c = &th.c;
    p.hline(f.rect.x0, f.rect.x1, f.rect.y0, c.border_default);
    if let Some(r) = f.picture {
        p.clip(r, |p| draw_picture(p, th, doc, sounds, view, &f.item, r));
    }
    let y = f.rect.y1 - 54.0;
    let end = f.like.or(f.star).map_or(f.rect.x1 - 12.0, |r| r.x0 - 4.0);
    let x = f.rect.x0 + 12.0;
    let name = f.item.label(doc);
    let style = TextStyle::sans(12.5, c.text_max).medium();
    p.text_fit(x, y, &name, &style, end - x);
    let note = about(sounds, &f.item);
    let nx = x + p.fonts.measure(&name, &style) as f64 + 10.0;
    if !note.is_empty() && nx + 30.0 < end {
        p.text_fit(nx, y, &note, &TextStyle::sans(11.0, c.text_secondary), end - nx);
    }
    if let Some(r) = f.star {
        let (ic, ink) =
            if view.starred(&f.item) { (Icon::StarFull, c.text_max) } else { (Icon::Star, c.text_secondary) };
        icons::draw(p, ic, Rect::from_center_size(r.center(), (14.0, 14.0)), ink);
    }
    if let Some(r) = f.like {
        let ink = if view.like.is_some() { c.text_max } else { c.text_secondary };
        icons::draw(p, Icon::Alike, Rect::from_center_size(r.center(), (14.0, 14.0)), ink);
    }
    for (r, label) in [Some((f.keep.0, f.keep.1.as_str())), f.back.map(|r| (r, "put back"))].into_iter().flatten() {
        p.rect(r, area::widget_bg(th));
        p.text(r.center().x, r.center().y, label, &TextStyle::sans(11.5, c.text_max), Align::Center);
    }
}

/// A word on what an item is.
fn about(sounds: &sat_disk::Pool, item: &Item) -> String {
    match item {
        Item::Setting(i) => format!("{} settings", sat_modules::label_of(SETTINGS[*i].kind)),
        Item::Sound(i) => SOUNDS[*i].tags.join(", "),
        Item::Pattern(i) => {
            let k = sat_modules::label_of(PATTERNS[*i].kind());
            format!("{k}, {} bar{}", PATTERNS[*i].bars, if PATTERNS[*i].bars == 1 { "" } else { "s" })
        }
        Item::Preset(_) => "your preset".into(),
        Item::InProject(id) => sounds.get(*id).map_or_else(String::new, |s| secs(s.l.len(), s.rate)),
        Item::Built(i) => demo_sounds::SAMPLES[*i].1.join(", "),
        Item::File(p) => {
            p.parent().and_then(|p| p.file_name()).map_or_else(String::new, |n| n.to_string_lossy().into())
        }
        Item::Recorded(_) => "recorded instrument".into(),
        Item::Module(k) => zone_word(k).into(),
        Item::Plugin(x) => {
            let what = if x.instrument { "instrument" } else { "effect" };
            if x.vendor.is_empty() { what.into() } else { format!("{what}, {}", x.vendor.trim()) }
        }
        Item::AddFolder | Item::AddPlugin => String::new(),
    }
}

fn zone_word(kind: &str) -> &'static str {
    match crate::patch::module_zone(kind) {
        ZoneKind::Source => "notes",
        ZoneKind::Instrument => "every voice",
        ZoneKind::Fx => "the whole track",
    }
}

fn secs(frames: usize, rate: f32) -> String {
    format!("{:.1} s", frames as f32 / rate.max(1.0))
}

fn draw_picture(
    p: &mut Painter<'_>,
    th: &Theme,
    doc: &Document,
    sounds: &sat_disk::Pool,
    view: &BrowserView,
    item: &Item,
    r: Rect,
) {
    let ink = th.c.text_strong;
    match item {
        Item::Module(_) | Item::Setting(_) => {
            let kind = item.kind().unwrap();
            let setting = if let Item::Setting(i) = item { Some(*i) } else { None };
            let (_, _, z) = card_size(kind, r.width());
            let (doc, m) = alone(kind, setting);
            crate::patch::draw_alone(p, th, &doc, m, z, r.origin());
        }
        Item::Sound(i) => {
            let wave = SOUNDS[*i].picture((r.width() * 2.0) as usize);
            let y = |v: f32| r.center().y - v as f64 * (r.height() / 2.0 - 3.0);
            let pts: Vec<Point> =
                wave.iter().enumerate().map(|(k, v)| Point::new(r.x0 + k as f64 / 2.0, y(*v))).collect();
            p.polyline(&pts, 1.3, ink);
        }
        Item::Pattern(i) => {
            let bar = crate::song::bar_at(doc, Ticks::ZERO).1;
            let (notes, len) = PATTERNS[*i].notes(doc.key, bar);
            draw_notes(p, th, &notes, len, r);
        }
        Item::InProject(id) => {
            if let Some(ov) = sounds.overview(*id) {
                draw_wave(p, ov, r, ink);
            }
        }
        Item::Built(i) => draw_wave(p, demo_sounds::sample_overview(*i), r, ink),
        Item::File(path) => {
            if let Some((_, ov)) = view.heard.as_ref().filter(|(p, _)| p == path) {
                draw_wave(p, ov, r, ink);
            }
        }
        Item::Preset(_) | Item::Plugin(_) | Item::Recorded(_) | Item::AddFolder | Item::AddPlugin => {}
    }
}

fn draw_wave(p: &mut Painter<'_>, ov: &[(f32, f32)], r: Rect, ink: Rgba) {
    let top = ov.iter().fold(1e-3f32, |a, (lo, hi)| a.max(-lo).max(*hi)) as f64;
    let half = r.height() / 2.0 - 2.0;
    let n = r.width() as usize;
    let frames = (ov.len() * sat_disk::OVERVIEW_FRAMES) as f64;
    for i in 0..n {
        let (a, b) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
        let (lo, hi) = sat_disk::overview_range(ov, a * frames, b * frames);
        let (y0, y1) = (r.center().y - hi as f64 / top * half, r.center().y - lo as f64 / top * half);
        p.rect(Rect::new(r.x0 + i as f64, y0, r.x0 + i as f64 + 1.0, y1.max(y0 + 1.0)), ink);
    }
}

fn draw_notes(p: &mut Painter<'_>, th: &Theme, notes: &[Note], len: Ticks, r: Rect) {
    let (lo, hi) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
    let x = |t: i64| r.x0 + r.width() * t as f64 / len.0.max(1) as f64;
    for beat in 0..=(len.0 / PPQ) {
        p.vline(x(beat * PPQ), r.y0, r.y1, th.c.border_subtle);
    }
    let rows = (hi.saturating_sub(lo) as f64).max(6.0);
    for n in notes {
        let y = r.y1 - 6.0 - (n.pitch - lo) as f64 / rows * (r.height() - 10.0);
        let x0 = x(n.start.0);
        p.rect(Rect::new(x0, y, (x(n.start.0 + n.len.0) - 1.0).max(x0 + 2.0), y + 3.0), th.c.text_strong);
    }
}

/// Something dragged out of the browser: its name, the pointer, and what it
/// would land on.
#[derive(Debug, Clone, PartialEq)]
pub struct DragItem {
    /// What it says.
    pub label: String,
    /// The pointer.
    pub at: Point,
    /// What it would land on.
    pub target: Option<Rect>,
}

/// Draws a [`DragItem`] over everything.
pub fn draw_drag(p: &mut Painter<'_>, th: &Theme, d: &DragItem) {
    let c = &th.c;
    if let Some(r) = d.target {
        p.rect(r, c.accent_primary.alpha(0.1));
        p.rrect_stroke(r, 0.0, 1.0, c.accent_primary);
    }
    let st = TextStyle::sans(12.0, c.bg_surface);
    let w = p.fonts.measure(&d.label, &st) as f64;
    let r = Rect::new(d.at.x + 12.0, d.at.y + 8.0, d.at.x + 28.0 + w, d.at.y + 30.0);
    p.rect(r, c.text_max);
    p.text(r.x0 + 8.0, r.center().y, &d.label, &st, Align::Left);
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Rect = Rect::new(0.0, 0.0, 264.0, 800.0);

    fn labels(v: &BrowserView, doc: &Document) -> Vec<String> {
        rows(v, doc).into_iter().map(|r| r.label).collect()
    }

    #[test]
    fn plugins_are_listed_by_what_they_do_and_found_by_who_made_them() {
        let doc = Document::new(1);
        let plug = |i: usize, instrument, vendor: &str| {
            std::sync::Arc::new(Plug {
                spec: format!("/p/{i}.clap|{i}"),
                name: format!("plug {i:02}"),
                vendor: vendor.into(),
                instrument,
            })
        };
        let mut v = BrowserView {
            open: ["plugins", "plugins>instruments", "plugins>effects"].map(String::from).into(),
            ..Default::default()
        };
        let labels = |v: &BrowserView| rows(v, &doc).into_iter().map(|r| r.label).collect::<Vec<_>>();
        assert!(labels(&v).contains(&"add a plugin file…".to_string()));
        v.plugins = vec![plug(0, true, "ann")];
        v.plugins.extend((1..40).map(|i| plug(i, false, if i % 2 == 0 { "bob" } else { "cat" })));
        let l = labels(&v);
        assert!(l.contains(&"plug 00".into()) && l.contains(&"bob".into()) && !l.contains(&"plug 02".into()));
        v.query = "bob".into();
        let found: Vec<_> = rows(&v, &doc).into_iter().filter_map(|r| r.item).collect();
        assert_eq!(found.len(), 19);
        assert_eq!(found[0].kind(), Some(sat_modules::fx::PLUGIN));
        // starred, it is kept by its file and shown while it is installed
        v.query.clear();
        v.star(&found[0]);
        v.open = ["saved".to_string()].into();
        assert!(labels(&v).contains(&"plug 02".into()));
        v.plugins.clear();
        assert!(!labels(&v).contains(&"plug 02".into()));
    }

    #[test]
    fn every_module_is_listed_once() {
        for z in [ZoneKind::Source, ZoneKind::Instrument, ZoneKind::Fx] {
            for (k, _) in sat_modules::catalogue(z) {
                use sat_modules::{fx, instrument as i};
                // the effects' ends come with every track
                let end = [fx::FX_IN, fx::FX_OUT].contains(k);
                // and plugins are listed one by one
                let listed = !end && !i::hosts_plugin(k);
                assert_eq!(all_kinds().filter(|x| x == k).count(), usize::from(listed), "{k}");
            }
        }
        for s in SETTINGS {
            assert!(all_kinds().any(|k| k == s.kind), "{} has settings but is not listed", s.kind);
        }
    }

    #[test]
    fn folders_open_and_close() {
        let doc = Document::new(1);
        let mut v = BrowserView::default();
        assert_eq!(labels(&v, &doc)[..3], ["saved", "modules", "note generators"]);
        let l = BrowserLayout::new(&v, &doc, R);
        let (row, r) = l.rows.iter().find(|(r, _)| r.label == "instruments").unwrap();
        assert_eq!(l.hit(&v, r.center()), BrowserHit::Row(row.clone(), false));
        assert_eq!(l.hit(&v, BrowserLayout::arrow(row, *r).center()), BrowserHit::Row(row.clone(), true));
        assert_eq!(l.hit(&v, l.search.center()), BrowserHit::Search);
        assert_eq!(l.hit(&v, l.end.center()), BrowserHit::CloseAll);
        v.set_open(&row.key.clone(), true);
        v.set_open("modules>instruments>m:wavetable", true);
        let all = rows(&v, &doc);
        let glass = all.iter().find(|r| r.label == "glass").unwrap();
        assert_eq!(glass.depth, 3);
        assert_eq!(glass.item.as_ref().and_then(|i| i.kind()), Some(sat_modules::instrument::WAVETABLE));
        v.close_all();
        assert_eq!(labels(&v, &doc), ["saved", "modules", "plugins", "sounds", "notes", "samples"]);
    }

    #[test]
    fn a_search_keeps_the_folders_of_what_it_finds() {
        let doc = Document::new(1);
        let mut v = BrowserView { query: "dark bass".into(), ..Default::default() };
        // the words may be in the folder, the name or the tags
        assert_eq!(labels(&v, &doc), ["sounds", "bass", "round sub", "reese", "long 808"]);
        v.set_open("sounds>bass", false);
        assert_eq!(labels(&v, &doc), ["sounds", "bass"]);
        v.query = "rever".into();
        assert!(labels(&v, &doc).contains(&"cathedral".to_string()) || labels(&v, &doc).contains(&"plate".to_string()));
        // the best find is the one named so, not the module it is a setting of
        v.query = "super wide".into();
        v.set_open("sounds>bass", true);
        assert_eq!(v.best(&doc).unwrap().label, "super wide");
        assert_eq!(v.step(&doc, 1).unwrap().label, "super wide");
        v.query = "zzz".into();
        assert!(labels(&v, &doc).is_empty());
        assert_eq!(BrowserLayout::new(&v, &doc, R).hit(&v, Point::new(250.0, 10.0)), BrowserHit::Clear);
    }

    #[test]
    fn arrows_walk_the_tree() {
        let doc = Document::new(1);
        let mut v = BrowserView { open: BTreeSet::new(), ..Default::default() };
        assert_eq!(v.step(&doc, 1).unwrap().label, "saved");
        assert_eq!(v.step(&doc, 1).unwrap().label, "modules");
        v.sideways(&doc, true);
        assert_eq!(v.sideways(&doc, true).unwrap().label, "note generators");
        v.sideways(&doc, true);
        assert_eq!(v.sideways(&doc, true).unwrap().label, "piano roll");
        assert_eq!(v.sideways(&doc, false).unwrap().label, "note generators");
        v.sideways(&doc, false);
        assert_eq!(v.step(&doc, 1).unwrap().label, "note effects");
        // the picked row is brought into view
        v.set_open("samples", true);
        v.step(&doc, 1000);
        let l = BrowserLayout::new(&v, &doc, Rect::new(0.0, 0.0, 264.0, 200.0));
        assert!(l.scroll > 0.0);
        assert!(l.rows.iter().any(|(r, _)| Some(&r.key) == v.at.as_ref()));
    }

    #[test]
    fn stars_and_likes() {
        let doc = Document::new(1);
        let mut v = BrowserView::default();
        for (i, s) in SOUNDS.iter().enumerate() {
            let x = Item::Sound(i);
            assert_eq!(x.id().and_then(|id| Item::from_id(&id)), Some(x), "{}", s.name);
        }
        for x in
            [Item::Module("vco"), Item::Setting(3), Item::Pattern(1), Item::Built(0), Item::File("/a/b.wav".into())]
        {
            assert_eq!(Item::from_id(&x.id().unwrap()), Some(x));
        }
        v.star(&Item::Pattern(1));
        v.set_open("saved", true);
        assert_eq!(rows(&v, &doc)[1].item, Some(Item::Pattern(1)));
        v.star(&Item::Pattern(1));
        assert!(v.saved.is_empty());
        v.like = Some(Item::Sound(0));
        let like = rows(&v, &doc);
        assert_eq!(like[0].label, "like rubber bass");
        assert!(like.len() > 2 && like[1..].iter().all(|r| r.item != v.like));
    }

    #[test]
    fn the_foot_shows_what_is_picked() {
        let doc = Document::new(1);
        let mut v = BrowserView::default();
        v.set_open("sounds", true);
        v.set_open("sounds>bass", true);
        v.at = Some("sounds>bass>s:reese".into());
        let l = BrowserLayout::new(&v, &doc, R);
        let f = l.foot.clone().unwrap();
        assert_eq!(l.hit(&v, f.star.unwrap().center()), BrowserHit::Star);
        assert_eq!(l.hit(&v, f.like.unwrap().center()), BrowserHit::Like);
        assert_eq!(l.hit(&v, f.keep.0.center()), BrowserHit::Keep);
        assert!(f.back.is_none() && f.picture.is_some());
        v.trying = true;
        let l = BrowserLayout::new(&v, &doc, R);
        assert_eq!(l.hit(&v, l.foot.as_ref().unwrap().back.unwrap().center()), BrowserHit::Back);
        // a folder has none
        v.at = Some("sounds>bass".into());
        assert!(BrowserLayout::new(&v, &doc, R).foot.is_none());
    }

    #[test]
    fn sample_folders_are_read() {
        let d = std::env::temp_dir().join(format!("sat-browser-{}", std::process::id()));
        std::fs::create_dir_all(d.join("kicks")).unwrap();
        std::fs::create_dir_all(d.join("empty")).unwrap();
        for f in ["b.wav", "a.WAV", "notes.txt", ".hidden.wav", "kicks/k.wav"] {
            std::fs::write(d.join(f), b"").unwrap();
        }
        let f = Folder::read(&d);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(f.files, [d.join("a.WAV"), d.join("b.wav")]);
        assert_eq!(f.dirs.len(), 1);
        let doc = Document::new(1);
        let mut v = BrowserView { folders: vec![f], query: "kicks".into(), ..Default::default() };
        assert!(rows(&v, &doc).iter().any(|r| r.item == Some(Item::File(d.join("kicks/k.wav")))));
        v.query.clear();
        v.set_open("samples", true);
        assert_eq!(rows(&v, &doc).last().unwrap().item, Some(Item::AddFolder));
    }
}
