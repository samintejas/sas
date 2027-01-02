//! Instruments recorded note by note.
//!
//! [`RECORDED`] are the ones that come with sat. Their recordings are part of
//! the program, so a song that uses them names them (see
//! [`sat_doc::AudioFile::in_library`]) and holds no copies. `tools/prepare.py`
//! made them from free recordings; `about.txt` in each folder says whose.
//!
//! [`sfz`] reads what an instrument plays from an SFZ file, the way the ones
//! here are written down too, and [`names`] from the names of its files.

#![warn(missing_docs)]

pub mod names;
pub mod sfz;

use im::Vector;
use sat_doc::{AudioFile, AudioId, KeyZone, LIBRARY};

/// A recording that comes with sat.
#[derive(Debug, Clone, Copy)]
pub struct File {
    /// Its name.
    pub name: &'static str,
    /// Sample rate in Hz.
    pub rate: u32,
    /// Channels, 1 or 2.
    pub channels: u16,
    /// Length in frames.
    pub frames: u64,
    /// The Ogg Vorbis file.
    pub bytes: &'static [u8],
}

/// An instrument that comes with sat.
#[derive(Debug, Clone, Copy)]
pub struct Recorded {
    /// The folder it is in.
    pub dir: &'static str,
    /// Its name.
    pub name: &'static str,
    /// What it is for, then words that describe it.
    pub tags: &'static [&'static str],
    /// Who recorded it.
    pub from: &'static str,
    /// Where the recordings are.
    pub link: &'static str,
    /// The licence they are under.
    pub licence: &'static str,
    /// What its recordings play.
    pub sfz: &'static str,
    /// Its recordings.
    pub files: &'static [File],
}

/// The instruments that come with sat.
pub const RECORDED: &[Recorded] = include!(concat!(env!("OUT_DIR"), "/recorded.rs"));

/// The one called `name`.
pub fn recorded(name: &str) -> Option<&'static Recorded> {
    RECORDED.iter().find(|r| r.name == name)
}

/// The Ogg Vorbis file a sound of the library stands for (see
/// [`sat_doc::AudioFile::file`]).
pub fn bytes(file: &str) -> Option<&'static [u8]> {
    find(file).map(|f| f.bytes)
}

/// The length of a sound of the library, in frames.
pub fn frames(file: &str) -> Option<usize> {
    find(file).map(|f| f.frames as usize)
}

fn find(file: &str) -> Option<&'static File> {
    let (dir, name) = file.strip_prefix(LIBRARY)?.split_once('/')?;
    RECORDED.iter().find(|r| r.dir == dir)?.files.iter().find(|f| f.name == name)
}

/// The id of the library's sound at `file`: the same in every song.
fn id_of(file: &str) -> AudioId {
    let hash = |seed: u64| {
        file.bytes().fold(0xCBF2_9CE4_8422_2325 ^ seed, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01B3))
    };
    AudioId(uuid::Uuid::from_u64_pair(hash(0), hash(0x9E37_79B9_7F4A_7C15)))
}

impl Recorded {
    /// Its recording `f` as a sound of a song.
    fn audio(&self, f: &File) -> AudioFile {
        let file = format!("{LIBRARY}{}/{}", self.dir, f.name);
        let name = format!("{} {}", self.name, f.name.trim_end_matches(".ogg"));
        AudioFile { id: id_of(&file), name, file, rate: f.rate, channels: f.channels, frames: f.frames }
    }

    /// What a multisampler needs to be it: its recordings as sounds of a
    /// song, what each plays, and its knobs.
    pub fn instrument(&self) -> (Vec<AudioFile>, Vector<KeyZone>, sfz::Knobs) {
        let files: Vec<AudioFile> = self.files.iter().map(|f| self.audio(f)).collect();
        let read = sfz::read(self.sfz, &mut |_| None);
        let zone = |r: &sfz::Region| {
            let i = self.files.iter().position(|f| f.name == r.sample)?;
            Some(r.zone(files[i].id, files[i].rate, None))
        };
        let map = read.regions.iter().filter_map(zone).collect();
        (files, map, read.knobs)
    }

    /// The recording nearest to middle C, to hear what it is like.
    pub fn taste(&self) -> Option<AudioFile> {
        let (files, map, _) = self.instrument();
        let at = map.iter().filter(|z| !z.tail && z.plays(60, 100)).chain(map.iter()).next()?.audio;
        files.into_iter().find(|f| f.id == at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hats_of_the_kit_cut_each_other_off() {
        let (_, map, _) = recorded("drum kit").unwrap().instrument();
        assert!(map.iter().all(|z| z.once && (z.choke > 0) == [42, 44, 46].contains(&z.keys.0)));
    }

    #[test]
    fn every_recorded_instrument_plays_all_its_recordings() {
        assert!(RECORDED.len() >= 10);
        let mut ids = std::collections::HashSet::new();
        for r in RECORDED {
            let (files, map, knobs) = r.instrument();
            assert!(files.iter().all(|f| ids.insert(f.id)), "{}: every sound is its own", r.name);
            assert!(files.iter().all(|f| map.iter().any(|z| z.audio == f.id)), "{}: one is never heard", r.name);
            assert!(files.iter().all(|f| bytes(&f.file).is_some() && f.frames > 1000), "{}", r.name);
            assert!(knobs.contains_key("release"), "{}", r.name);
            // no key or strength between the lowest and the highest is silent
            let hits = || map.iter().filter(|z| !z.tail);
            let (lo, hi) = (hits().map(|z| z.keys.0).min().unwrap(), hits().map(|z| z.keys.1).max().unwrap());
            // a kit has a drum here and there
            let kit = [36, 38, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51];
            for key in (lo..=hi).filter(|k| r.tags[0] != "drums" || kit.contains(k)) {
                for vel in [1, 40, 64, 80, 100, 127] {
                    assert!(hits().any(|z| z.plays(key, vel)), "{}: key {key} at {vel}", r.name);
                }
            }
            assert!(hi - lo >= 36, "{}", r.name);
            assert!(!r.licence.to_lowercase().contains("nc"), "{}", r.name);
            assert!(r.taste().is_some());
        }
        let (_, strings, _) = recorded("string section").unwrap().instrument();
        assert!(strings.iter().all(|z| z.looped.is_some()), "held notes go on");
        let (_, cellos, _) = recorded("short cellos").unwrap().instrument();
        assert_eq!(cellos.iter().filter(|z| z.plays(48, 100)).count(), 2, "two takes");
    }
}
