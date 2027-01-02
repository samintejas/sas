//! Loads recorded instruments for a multisampler: an SFZ file with the
//! recordings it names, or a folder of recordings named after their notes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use im::Vector;
use sat_doc::{AudioFile, AudioId, KeyZone};
use sat_library::{names, sfz};

use crate::{DiskError, Pool, Ready, at_once, decode, decode_library, is_sound};

/// Most sound an instrument may hold, in bytes once decoded: it is all kept in
/// memory.
pub const MOST_BYTES: u64 = 4 << 30;

/// An instrument read from disk.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// Its name.
    pub name: String,
    /// Its recordings, named after their files.
    pub sounds: Vec<(String, Ready)>,
    /// What they play: the recording by its place in `sounds`.
    zones: Vec<(usize, KeyZone)>,
    /// Knobs it sets.
    pub knobs: sfz::Knobs,
    /// What to tell about it, in words.
    pub notes: Vec<String>,
}

impl Loaded {
    /// Puts its sounds into `pool`. Returns them as sounds of a song, and
    /// what they play.
    pub fn into_pool(self, pool: &mut Pool) -> (Vec<AudioFile>, Vector<KeyZone>) {
        let files: Vec<AudioFile> = self.sounds.into_iter().map(|(n, s)| pool.add_ready(&n, s)).collect();
        let map = self.zones.into_iter().map(|(i, z)| KeyZone { audio: files[i].id, ..z }).collect();
        (files, map)
    }
}

/// Is `path` a folder or file [`load`] can make an instrument of?
pub fn is_instrument(path: &Path) -> bool {
    path.is_dir() || path.extension().is_some_and(|x| x.eq_ignore_ascii_case("sfz"))
}

fn stem(p: &Path) -> String {
    p.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

/// Loads the instrument at `path`, an SFZ file or a folder. `step` is told how
/// far it is, 0–1, and returns false to give up.
pub fn load(path: &Path, step: &(dyn Fn(f32) -> bool + Sync)) -> Result<Loaded, String> {
    if path.is_dir() {
        // a folder with one SFZ file in it is that instrument
        let all: Vec<PathBuf> = list(path)?;
        let sfz: Vec<&PathBuf> =
            all.iter().filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sfz"))).collect();
        return match sfz[..] {
            [one] => from_sfz(one, step),
            _ => from_files(&stem_of_dir(path), all.into_iter().filter(|p| is_sound(p)).collect(), step),
        };
    }
    from_sfz(path, step)
}

fn stem_of_dir(path: &Path) -> String {
    path.file_name().map_or_else(|| "instrument".into(), |n| n.to_string_lossy().into_owned())
}

fn list(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let read = fs::read_dir(dir).map_err(|e| e.to_string())?;
    let mut all: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    all.retain(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')));
    all.sort();
    Ok(all)
}

/// The file `name` stands for next to `dir`, whatever the case of its letters
/// (most libraries were made on Windows). Nothing outside the folder that
/// holds `dir` is opened: an SFZ file comes from who knows where.
fn find(dir: &Path, name: &str, seen: &mut BTreeMap<PathBuf, Vec<PathBuf>>) -> Option<PathBuf> {
    let mut at = dir.to_path_buf();
    let mut up = 0;
    for c in Path::new(name).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if up == 0 && at == dir => {
                up += 1;
                at = at.parent()?.to_path_buf();
            }
            Component::Normal(n) => {
                let direct = at.join(n);
                at = if direct.exists() {
                    direct
                } else {
                    let there = seen.entry(at.clone()).or_insert_with(|| {
                        fs::read_dir(&at).into_iter().flatten().flatten().map(|e| e.path()).collect()
                    });
                    let n = n.to_string_lossy().to_lowercase();
                    let same = |p: &&PathBuf| p.file_name().is_some_and(|f| f.to_string_lossy().to_lowercase() == n);
                    there.iter().find(same)?.clone()
                };
            }
            _ => return None,
        }
    }
    // a link must not lead out either
    let (real, root) = (at.canonicalize().ok()?, dir.parent().unwrap_or(dir).canonicalize().ok()?);
    (real.is_file() && real.starts_with(root)).then_some(at)
}

fn from_sfz(path: &Path, step: &(dyn Fn(f32) -> bool + Sync)) -> Result<Loaded, String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let text = |p: &Path| -> io::Result<String> {
        if fs::metadata(p)?.len() > 1 << 26 {
            return Err(io::Error::other("it is too big"));
        }
        Ok(String::from_utf8_lossy(&fs::read(p)?).into_owned())
    };
    let mut seen = BTreeMap::new();
    let top = text(path).map_err(|e| e.to_string())?;
    let mut read = sfz::read(&top, &mut |name| text(&find(dir, name, &mut seen)?).ok());
    let wanted: BTreeSet<String> = read.regions.iter().map(|r| r.sample.clone()).collect();
    if wanted.is_empty() {
        return Err("it names no recordings".into());
    }
    let mut missing = 0;
    let mut files: BTreeMap<String, (usize, PathBuf)> = BTreeMap::new();
    for name in wanted {
        match find(dir, &name, &mut seen).filter(|p| is_sound(p)) {
            Some(p) => {
                files.insert(name, (files.len(), p));
            }
            None => missing += 1,
        }
    }
    let n = missing + files.len();
    if files.is_empty() {
        return Err("none of its recordings are there as WAV, FLAC, Ogg or AIFF files".into());
    }
    let paths: Vec<PathBuf> = files.values().map(|f| f.1.clone()).collect();
    let (sounds, place, broken) = decode_all(&paths, step)?;
    let loops: Vec<Option<(u64, u64)>> = paths.iter().map(|p| own_loop(p)).collect();
    let zone = |r: &sfz::Region| {
        let i = files.get(&r.sample)?.0;
        let s = place[i]?;
        Some((s, r.zone(AudioId(Default::default()), sounds[s].1.sample.rate as u32, loops[i])))
    };
    let zones = read.regions.iter().filter_map(zone).collect();
    let mut notes = Vec::new();
    if missing + broken > 0 {
        notes.push(format!("{} of its {n} recordings could not be read", missing + broken));
    }
    if !read.left_out.is_empty() {
        let all: Vec<&str> = std::mem::take(&mut read.left_out).into_iter().collect();
        notes.push(format!("left out: {}", all.join(", ")));
    }
    Ok(Loaded { name: stem(path), sounds, zones, knobs: read.knobs, notes })
}

/// An instrument of the recordings `paths`, each for the note in its name or,
/// with none there, the one heard in it.
pub fn from_files(name: &str, paths: Vec<PathBuf>, step: &(dyn Fn(f32) -> bool + Sync)) -> Result<Loaded, String> {
    if paths.is_empty() {
        return Err("there are no WAV, FLAC, Ogg or AIFF files in it".into());
    }
    let (sounds, place, broken) = decode_all(&paths, step)?;
    let mut said: Vec<names::Said> = Vec::new();
    for (path, _) in paths.iter().zip(&place).filter(|(_, p)| p.is_some()) {
        said.push(names::said(&stem(path)));
    }
    // heard where no name says it; and where names count octaves another way
    // than c4 = 60, most of them are off by the same one
    let heard = at_once(&sounds, |(_, s)| crate::instrument::heard(&s.sample));
    let mut off: Vec<i32> = Vec::new();
    for (s, h) in said.iter_mut().zip(&heard) {
        match (s.key, h) {
            (Some(k), Some(h)) => off.push(((*h - k as f32) / 12.0).round() as i32),
            (None, Some(h)) => s.key = Some(h.round().clamp(0.0, 127.0) as u8),
            _ => {}
        }
    }
    off.sort_unstable();
    let shift = off.get(off.len() / 2).copied().unwrap_or(0);
    let agree = off.iter().filter(|o| **o == shift).count() * 3 >= off.len() * 2;
    if shift.abs() == 1 && agree && off.len() >= 3 {
        for s in &mut said {
            s.key = s.key.and_then(|k| u8::try_from(k as i32 + 12 * shift).ok()).filter(|k| *k < 128).or(s.key);
        }
    }
    let mut notes = Vec::new();
    if broken > 0 {
        notes.push(format!("{broken} of its {} recordings could not be read", paths.len()));
    }
    let map = names::lay_out(&said);
    let lost = map.iter().filter(|z| z.is_none()).count();
    if lost == map.len() {
        return Err("no note could be told from the names or sounds of its recordings".into());
    }
    if lost > 0 {
        notes.push(format!("{lost} recordings have no note in their name and none could be heard: left out"));
    }
    // only those that play
    let mut zones = Vec::new();
    let mut kept = Vec::new();
    for (s, z) in sounds.into_iter().zip(map) {
        if let Some(z) = z {
            zones.push((kept.len(), z));
            kept.push(s);
        }
    }
    let knobs = [("release", 0.3), ("attack", 0.002), ("vel", 0.5)].into();
    Ok(Loaded { name: name.into(), sounds: kept, zones, knobs, notes })
}

/// The note heard in a recording, in MIDI notes, if it is clear.
pub fn heard(s: &sat_engine::Sample) -> Option<f32> {
    let n = s.frames();
    let (a, b) = ((0.1 * s.rate) as usize, (1.6 * s.rate) as usize);
    let part = if n > b { a..b } else { 0..n };
    let mono: Vec<f32> = part.map(|i| (s.l[i] + s.r[i]) * 0.5).collect();
    let notes = sat_dsp::transcribe::melody(&mono, s.rate as f64, &[0.0]);
    let long = notes.iter().max_by(|a, b| (a.end - a.start).total_cmp(&(b.end - b.start)))?;
    Some(long.pitch as f32)
}

type Decoded = (Vec<(String, Ready)>, Vec<Option<usize>>, usize);

/// Decodes `paths`: the sounds read, which of them each path is, and how many
/// could not be read.
fn decode_all(paths: &[PathBuf], step: &(dyn Fn(f32) -> bool + Sync)) -> Result<Decoded, String> {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
    let (done, bytes) = (AtomicUsize::new(0), AtomicU64::new(0));
    let read = at_once(paths, |p| {
        let n = done.fetch_add(1, Relaxed);
        if !step(n as f32 / paths.len() as f32) || bytes.load(Relaxed) > MOST_BYTES {
            return None;
        }
        let s = decode(p);
        if let Ok(s) = &s {
            bytes.fetch_add(s.frames() as u64 * 8, Relaxed);
        }
        Some(s.map(Ready::new))
    });
    if bytes.load(Relaxed) > MOST_BYTES {
        return Err(format!("it holds more than {} GB of sound", MOST_BYTES >> 30));
    }
    let (mut sounds, mut place, mut broken) = (Vec::new(), Vec::new(), 0);
    for (p, r) in paths.iter().zip(read) {
        match r.ok_or("stopped")? {
            Ok(s) => {
                place.push(Some(sounds.len()));
                sounds.push((stem(p), s));
            }
            Err(e) => {
                eprintln!("cannot read {}: {e}", p.display());
                place.push(None);
                broken += 1;
            }
        }
    }
    if sounds.is_empty() {
        return Err("none of its recordings could be read".into());
    }
    Ok((sounds, place, broken))
}

/// Decodes sounds that come with the app, on a few threads.
pub fn from_library(files: &[AudioFile]) -> Vec<(AudioFile, Result<Ready, DiskError>)> {
    let read = at_once(files, |f| decode_library(&f.file).map(Ready::new));
    files.iter().cloned().zip(read).collect()
}

/// The loop written into a WAV file by a sampler: its first frame, and one
/// past the last.
fn own_loop(path: &Path) -> Option<(u64, u64)> {
    use io::{Read, Seek, SeekFrom};
    if !path.extension()?.eq_ignore_ascii_case("wav") {
        return None;
    }
    let mut f = io::BufReader::new(fs::File::open(path).ok()?);
    let mut head = [0u8; 12];
    f.read_exact(&mut head).ok()?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return None;
    }
    loop {
        let mut h = [0u8; 8];
        f.read_exact(&mut h).ok()?;
        let size = u32::from_le_bytes(h[4..].try_into().ok()?);
        if &h[..4] == b"smpl" {
            let mut b = [0u8; 60];
            f.read_exact(&mut b).ok()?;
            let at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as u64;
            let (count, start, end) = (at(28), at(44), at(48) + 1);
            return (count > 0 && start < end).then_some((start, end));
        }
        f.seek(SeekFrom::Current(size as i64 + (size & 1) as i64)).ok()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_engine::Sample;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sat-instrument-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("samples")).unwrap();
        d
    }

    fn tone(hz: f32) -> Sample {
        let x: Vec<f32> = (0..22_050).map(|i| (i as f32 / 22_050.0 * hz * 6.2831855).sin() * 0.5).collect();
        Sample { rate: 22_050.0, l: x.clone(), r: x }
    }

    #[test]
    fn an_sfz_file_loads_what_it_names_and_says_what_is_missing() {
        let d = dir("sfz");
        crate::encode(&d.join("samples/C4.wav"), &tone(261.6)).unwrap();
        let text = "<region> sample=Samples\\c4.WAV key=60\n<region> sample=gone.wav key=61\n\
                    <region> sample=../../etc/passwd.wav key=62";
        fs::write(d.join("my piano.sfz"), text).unwrap();
        let l = load(&d.join("my piano.sfz"), &|_| true).unwrap();
        assert_eq!((l.name.as_str(), l.sounds.len(), l.zones.len()), ("my piano", 1, 1));
        assert_eq!(l.notes, ["2 of its 3 recordings could not be read"]);
        // its folder is the same instrument
        assert_eq!(load(&d, &|_| true).unwrap().name, "my piano");
        assert!(load(&d, &|_| false).is_err(), "told to stop");
        let mut pool = Pool::default();
        let (files, map) = l.into_pool(&mut pool);
        assert_eq!(map[0].audio, files[0].id);
        assert!(pool.sounds().contains_key(&files[0].id));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_folder_plays_by_names_and_else_by_ear() {
        let d = dir("folder").join("samples");
        crate::encode(&d.join("harp a3.wav"), &tone(220.0)).unwrap();
        crate::encode(&d.join("harp e4.wav"), &tone(329.6)).unwrap();
        crate::encode(&d.join("mystery.wav"), &tone(440.0)).unwrap();
        let l = load(&d, &|_| true).unwrap();
        let mut roots: Vec<u8> = l.zones.iter().map(|z| z.1.root).collect();
        roots.sort_unstable();
        assert_eq!(roots, [57, 64, 69]);
        assert!((45..=81).all(|k| l.zones.iter().any(|z| z.1.plays(k, 100))));
        fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }

    #[test]
    fn sounds_of_the_app_are_read_from_it_and_never_written_out() {
        let harp = sat_library::recorded("harp").unwrap();
        let (files, map, _) = harp.instrument();
        let mut doc = sat_doc::Document::new(1);
        for f in &files {
            doc.audio.insert(f.id, f.clone());
        }
        assert!(Pool::default().wants(&doc).is_empty(), "nothing plays them");
        let (t, op) = sat_doc::Op::add_track("t", None, 0);
        sat_doc::apply(&mut doc, op).unwrap();
        let (id, grid) = (sat_doc::ModuleId::new(), doc.tracks[&t].instrument_zone.unwrap());
        let (kind, name) = ("multi_sampler".to_string(), String::new());
        let op = sat_doc::Op::AddModule { id, grid, kind, name, params: Default::default(), pos: (0.0, 0.0) };
        sat_doc::apply(&mut doc, op).unwrap();
        sat_doc::apply(&mut doc, sat_doc::Op::SetModuleMap { module: id, map: map.clone() }).unwrap();
        let mut pool = Pool::default();
        assert_eq!(pool.wants(&doc).len(), files.len());
        let d = dir("library");
        assert!(pool.load(&d, &doc).is_empty());
        assert!(pool.wants(&doc).is_empty() && !map.is_empty());
        for f in &files {
            let s = &pool.sounds()[&f.id];
            assert!(s.frames().abs_diff(f.frames as usize) < 8, "{}: {} {}", f.name, s.frames(), f.frames);
        }
        crate::write_sounds(&d, &doc, pool.sounds()).unwrap();
        let out = fs::read_dir(d.join("audio")).map_or(0, |r| r.count());
        assert_eq!(out, 0);
        fs::remove_dir_all(d).unwrap();
    }
}
