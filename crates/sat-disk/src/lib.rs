//! Sound files for sat.
//!
//! The document's audio pool ([`sat_doc::Document::audio`]) only records
//! which sounds a project uses. Their samples live in the bundle's `audio/`
//! folder as WAV files, and while the project is open, decoded, in a
//! [`Pool`]. A sound imported or generated in a session sits in the pool
//! first and reaches `audio/` when the project is saved
//! ([`write_sounds`]), so an unsaved project can use sounds too.

#![warn(missing_docs)]

pub mod instrument;

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sat_doc::{AudioFile, AudioId, Document};
pub use sat_engine::Sample;

/// Decoded sounds by id (the same map the compiler takes).
pub type Sounds = HashMap<AudioId, Arc<Sample>>;

/// The bundle subfolder sounds are kept in.
pub const AUDIO_DIR: &str = "audio";
/// The bundle subfolder frozen track renders are kept in.
pub const FREEZE_DIR: &str = "freeze";

/// Why a sound could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum DiskError {
    /// Disk trouble.
    #[error("io: {0}")]
    Io(#[from] io::Error),
    /// Not a WAV file sat can read.
    #[error("wav: {0}")]
    Wav(#[from] hound::Error),
    /// Not a file sat can read.
    #[error("{0}")]
    Other(#[from] symphonia::core::errors::Error),
    /// The file holds no audio.
    #[error("the file holds no audio")]
    Empty,
}

/// The files [`decode`] reads, by extension.
pub const SOUND_FILES: [&str; 5] = ["wav", "flac", "ogg", "aif", "aiff"];

/// Is `path` a sound file, by its extension?
pub fn is_sound(path: &Path) -> bool {
    path.extension().is_some_and(|x| SOUND_FILES.iter().any(|s| x.eq_ignore_ascii_case(s)))
}

/// Decodes a sound file: WAV, FLAC, Ogg Vorbis or AIFF.
pub fn decode(path: &Path) -> Result<Sample, DiskError> {
    if path.extension().is_none_or(|x| x.eq_ignore_ascii_case("wav")) {
        return decode_wav(path);
    }
    decode_any(Box::new(fs::File::open(path)?), path.extension().and_then(|x| x.to_str()))
}

/// Decodes what symphonia can tell the format of.
fn decode_any(src: Box<dyn symphonia::core::io::MediaSource>, ext: Option<&str>) -> Result<Sample, DiskError> {
    use symphonia::core::{audio::SampleBuffer, codecs, errors::Error, io::MediaSourceStream, probe::Hint};
    let mut hint = Hint::new();
    ext.into_iter().for_each(|x| {
        hint.with_extension(x);
    });
    let stream = MediaSourceStream::new(src, Default::default());
    // what an encoder put before and after the sound is no part of it
    let gapless = symphonia::core::formats::FormatOptions { enable_gapless: true, ..Default::default() };
    let found = symphonia::default::get_probe().format(&hint, stream, &gapless, &Default::default())?;
    let mut format = found.format;
    let track = format.default_track().ok_or(DiskError::Empty)?;
    let (id, rate) = (track.id, track.codec_params.sample_rate.unwrap_or(44_100));
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &codecs::DecoderOptions::default())?;
    let mut out = Sample { rate: rate as f32, l: Vec::new(), r: Vec::new() };
    let mut buf: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            // the end of the file
            Err(Error::IoError(_) | Error::ResetRequired) => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id() != id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(a) => a,
            // a damaged bit is skipped
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        let (spec, room) = (*audio.spec(), audio.capacity() as u64);
        let b = match &mut buf {
            Some(b) if b.capacity() >= audio.frames() * spec.channels.count() => b,
            _ => buf.insert(SampleBuffer::new(room, spec)),
        };
        b.copy_interleaved_ref(audio);
        let n = spec.channels.count().max(1);
        out.l.extend(b.samples().chunks_exact(n).map(|f| f[0]));
        out.r.extend(b.samples().chunks_exact(n).map(|f| f[1.min(n - 1)]));
    }
    if out.frames() == 0 {
        return Err(DiskError::Empty);
    }
    Ok(out)
}

/// Decodes a sound that comes with the app (see [`sat_library`]).
pub fn decode_library(file: &str) -> Result<Sample, DiskError> {
    let bytes = sat_library::bytes(file)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "it does not come with this version of the app"))?;
    let mut s = decode_any(Box::new(io::Cursor::new(bytes)), Some("ogg"))?;
    // its last block may be read to the end: the sound stops sooner
    let frames = sat_library::frames(file).unwrap_or(s.frames());
    s.l.truncate(frames);
    s.r.truncate(frames);
    Ok(s)
}

/// Does `each` for every one of `all` on a few threads at once, in any order;
/// the results are in order.
pub(crate) fn at_once<T: Sync, R: Send>(all: &[T], each: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8).min(all.len());
    let work = || {
        let mut out = Vec::new();
        while let Some((i, x)) = {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            all.get(i).map(|x| (i, x))
        } {
            out.push((i, each(x)));
        }
        out
    };
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        all.into_iter().flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

/// Decodes a WAV file (8–32 bit integer or 32-bit float, any channel count;
/// channels past the second are dropped).
fn decode_wav(path: &Path) -> Result<Sample, DiskError> {
    let mut r = hound::WavReader::open(path)?;
    let spec = r.spec();
    let data: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample.clamp(1, 32) - 1)) as f32;
            r.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
        }
    };
    let s = Sample::from_interleaved(spec.sample_rate as f32, spec.channels as usize, &data);
    if s.frames() == 0 {
        return Err(DiskError::Empty);
    }
    Ok(s)
}

/// Is the sound the same on both channels?
pub fn is_mono(s: &Sample) -> bool {
    s.l == s.r
}

/// The fewest bits (16, 24 or 32) that hold `s` exactly.
fn bits(s: &Sample) -> u16 {
    let fits = |bits: u32| {
        let top = (1u32 << (bits - 1)) as f32;
        let whole = |x: &f32| (x * top).fract() == 0.0 && (-1.0..1.0).contains(x);
        s.l.iter().chain(&s.r).all(whole)
    };
    if fits(16) {
        16
    } else if fits(24) {
        24
    } else {
        32
    }
}

/// Writes a sound as a WAV (mono when both channels match): 32-bit float, or
/// 16 or 24 bits where nothing is lost by it.
pub fn encode(path: &Path, s: &Sample) -> Result<(), DiskError> {
    let channels = if is_mono(s) { 1 } else { 2 };
    let bits = bits(s);
    let float = bits == 32;
    let spec = hound::WavSpec {
        channels,
        sample_rate: s.rate.round().max(1.0) as u32,
        bits_per_sample: bits,
        sample_format: if float { hound::SampleFormat::Float } else { hound::SampleFormat::Int },
    };
    let top = (1u64 << (bits - 1)) as f32;
    // write beside the target and rename, so a crash never leaves half a file
    let tmp = path.with_extension("wav.tmp");
    {
        let mut w = hound::WavWriter::create(&tmp, spec)?;
        let mut put = |x: f32| if float { w.write_sample(x) } else { w.write_sample((x * top) as i32) };
        for i in 0..s.frames() {
            put(s.l[i])?;
            if channels == 2 {
                put(s.r[i])?;
            }
        }
        w.finalize()?;
    }
    fs::File::options().write(true).open(&tmp)?.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// A stereo 32-bit float WAV written as it is rendered, so that many long
/// ones can be written at once without keeping them in memory.
pub struct WavOut {
    w: Option<hound::WavWriter<io::BufWriter<fs::File>>>,
    tmp: PathBuf,
    path: PathBuf,
    loud: bool,
    finished: bool,
}

impl Drop for WavOut {
    /// One given up half way leaves nothing behind.
    fn drop(&mut self) {
        if !self.finished {
            self.w = None;
            let _ = fs::remove_file(&self.tmp);
        }
    }
}

impl WavOut {
    /// Starts the file at `path`; it appears there once finished.
    pub fn create(path: &Path, rate: u32) -> Result<WavOut, DiskError> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: rate.max(1),
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let tmp = path.with_extension("wav.tmp");
        Ok(WavOut {
            w: Some(hound::WavWriter::create(&tmp, spec)?),
            tmp,
            path: path.into(),
            loud: false,
            finished: false,
        })
    }

    /// Adds samples.
    pub fn write(&mut self, l: &[f32], r: &[f32]) -> Result<(), DiskError> {
        let Some(w) = &mut self.w else { return Ok(()) };
        for (l, r) in l.iter().zip(r) {
            self.loud |= *l != 0.0 || *r != 0.0;
            w.write_sample(*l)?;
            w.write_sample(*r)?;
        }
        Ok(())
    }

    /// Finishes the file and puts it in place, unless nothing but silence
    /// was written: then no file is left. Returns whether one is.
    pub fn finish(mut self) -> Result<bool, DiskError> {
        if let Some(w) = self.w.take() {
            w.finalize()?;
        }
        if self.loud {
            fs::rename(&self.tmp, &self.path)?;
        } else {
            fs::remove_file(&self.tmp)?;
        }
        self.finished = true;
        Ok(self.loud)
    }
}

/// A stereo 32-bit float WAV that can be read after every write, as far as
/// it goes, whatever happens next.
pub struct Growing {
    w: hound::WavWriter<io::BufWriter<fs::File>>,
    file: fs::File,
}

impl Growing {
    /// Starts the file at `path`.
    pub fn create(path: &Path, rate: u32) -> Result<Growing, DiskError> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: rate.max(1),
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let file = fs::File::create(path)?;
        Ok(Growing { w: hound::WavWriter::new(io::BufWriter::new(file.try_clone()?), spec)?, file })
    }

    /// Adds samples, and has them on the disk when it returns.
    pub fn write(&mut self, l: &[f32], r: &[f32]) -> Result<(), DiskError> {
        for (l, r) in l.iter().zip(r) {
            self.w.write_sample(*l)?;
            self.w.write_sample(*r)?;
        }
        self.w.flush()?;
        self.file.sync_data()?;
        Ok(())
    }
}

/// A file name for a new sound: its name made safe, plus part of its id.
fn file_name(name: &str, id: AudioId) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' })
        .take(40)
        .collect();
    let safe = safe.trim_matches('-');
    let tag = id.0.simple().to_string();
    let tag = &tag[tag.len() - 8..];
    if safe.is_empty() { format!("sound-{tag}.wav") } else { format!("{safe}-{tag}.wav") }
}

/// Where a pool file lives in a bundle.
pub fn path_in(bundle: &Path, f: &AudioFile) -> PathBuf {
    match f.file.strip_prefix(FREEZE_DIR).and_then(|r| r.strip_prefix('/')) {
        Some(name) => bundle.join(FREEZE_DIR).join(name),
        None => bundle.join(AUDIO_DIR).join(&f.file),
    }
}

/// The decoded sounds of an open project.
#[derive(Debug, Clone, Default)]
pub struct Pool {
    sounds: Sounds,
    overviews: HashMap<AudioId, Vec<(f32, f32)>>,
    onsets: HashMap<AudioId, Vec<u64>>,
}

/// A sound with what the pool keeps beside it worked out, which takes a
/// moment for a long one (any thread can do it).
#[derive(Debug, Clone)]
pub struct Ready {
    sample: Arc<Sample>,
    overview: Vec<(f32, f32)>,
    onsets: Vec<u64>,
}

impl Ready {
    /// Works them out for `sample`.
    pub fn new(sample: Sample) -> Ready {
        Ready { overview: overview(&sample), onsets: sat_engine::onsets(&sample, 0.5), sample: Arc::new(sample) }
    }
}

/// Frames per entry of a sound's overview.
pub const OVERVIEW_FRAMES: usize = 256;

/// Min and max of a sound (both channels) over every [`OVERVIEW_FRAMES`]
/// frames, the coarse waveform views draw from.
pub fn overview(s: &Sample) -> Vec<(f32, f32)> {
    let n = s.frames();
    (0..n.div_ceil(OVERVIEW_FRAMES))
        .map(|k| {
            let (a, b) = (k * OVERVIEW_FRAMES, ((k + 1) * OVERVIEW_FRAMES).min(n));
            (a..b).fold((0.0f32, 0.0f32), |(lo, hi), i| (lo.min(s.l[i]).min(s.r[i]), hi.max(s.l[i]).max(s.r[i])))
        })
        .collect()
}

/// Min and max of an overview over frames `a..b` of its sound (at least
/// the entry holding `a`; nothing outside the sound).
pub fn overview_range(ov: &[(f32, f32)], a: f64, b: f64) -> (f32, f32) {
    if b < 0.0 || ov.is_empty() {
        return (0.0, 0.0);
    }
    let i = (a.max(0.0) as usize) / OVERVIEW_FRAMES;
    let j = (b.max(0.0) as usize).div_ceil(OVERVIEW_FRAMES).max(i + 1).min(ov.len());
    ov.get(i..j).unwrap_or(&[]).iter().fold((0.0f32, 0.0f32), |(lo, hi), (l, h)| (lo.min(*l), hi.max(*h)))
}

impl Pool {
    /// An empty pool.
    pub fn new() -> Pool {
        Pool::default()
    }

    /// Every loaded sound.
    pub fn sounds(&self) -> &Sounds {
        &self.sounds
    }

    /// A loaded sound.
    pub fn get(&self, id: AudioId) -> Option<&Arc<Sample>> {
        self.sounds.get(&id)
    }

    /// Adds a sound made in this session (generated, recorded or imported)
    /// and returns the pool entry to add to the document with
    /// [`sat_doc::Op::AddAudio`].
    pub fn add(&mut self, name: &str, sample: Sample) -> AudioFile {
        self.add_with_id(AudioId::new(), name, sample)
    }

    /// Adds a frozen track render; it is saved in the bundle's `freeze/`
    /// folder rather than `audio/`.
    pub fn add_frozen(&mut self, name: &str, sound: Ready) -> AudioFile {
        let mut f = self.add_ready_with(AudioId::new(), name, sound);
        f.file = format!("{FREEZE_DIR}/{}", f.file);
        f
    }

    /// Like [`Pool::add`] with a fixed id, for reproducible projects.
    pub fn add_with_id(&mut self, id: AudioId, name: &str, sample: Sample) -> AudioFile {
        self.add_ready_with(id, name, Ready::new(sample))
    }

    /// [`Pool::add`] for a sound made ready on another thread.
    pub fn add_ready(&mut self, name: &str, sound: Ready) -> AudioFile {
        self.add_ready_with(AudioId::new(), name, sound)
    }

    fn add_ready_with(&mut self, id: AudioId, name: &str, sound: Ready) -> AudioFile {
        let sample = &sound.sample;
        let f = AudioFile {
            id,
            name: name.into(),
            file: file_name(name, id),
            rate: sample.rate.round().max(1.0) as u32,
            channels: if is_mono(sample) { 1 } else { 2 },
            frames: sample.frames() as u64,
        };
        self.insert(id, sound);
        f
    }

    fn insert(&mut self, id: AudioId, sound: Ready) {
        self.overviews.insert(id, sound.overview);
        self.onsets.insert(id, sound.onsets);
        self.sounds.insert(id, sound.sample);
    }

    /// Where a sound's transients start, in frames (see [`sat_engine::onsets`]).
    pub fn onsets(&self, id: AudioId) -> Option<&[u64]> {
        self.onsets.get(&id).map(|v| v.as_slice())
    }

    /// A sound's overview (see [`overview`]).
    pub fn overview(&self, id: AudioId) -> Option<&[(f32, f32)]> {
        self.overviews.get(&id).map(|v| v.as_slice())
    }

    /// Decodes a WAV file into the pool, named after the file.
    pub fn import(&mut self, path: &Path) -> Result<AudioFile, DiskError> {
        let s = decode(path)?;
        let name = path.file_stem().map_or_else(|| "sound".into(), |n| n.to_string_lossy().into_owned());
        Ok(self.add(&name, s))
    }

    /// Loads every sound of `doc` that is not loaded yet from `bundle`'s
    /// `audio/` folder. Returns the sounds that could not be read; the
    /// project still opens, and their samplers stay silent.
    pub fn load(&mut self, bundle: &Path, doc: &Document) -> Vec<(String, DiskError)> {
        let wants: Vec<AudioId> = self.wants(doc).iter().map(|f| f.id).collect();
        let wanted = |f: &&AudioFile| !self.sounds.contains_key(&f.id) && (!f.in_library() || wants.contains(&f.id));
        let wanted: Vec<&AudioFile> = doc.audio.values().filter(wanted).collect();
        let read = at_once(&wanted, |f| {
            let sound = if f.in_library() { decode_library(&f.file) } else { decode(&path_in(bundle, f)) };
            sound.map(Ready::new)
        });
        let mut failed = Vec::new();
        for (f, r) in wanted.into_iter().zip(read) {
            match r {
                Ok(s) => self.insert(f.id, s),
                Err(e) => failed.push((f.name.clone(), e)),
            }
        }
        failed
    }

    /// The sounds that come with the app, that `doc` plays and that are not
    /// loaded yet.
    pub fn wants(&self, doc: &Document) -> Vec<AudioFile> {
        let mut played = std::collections::BTreeSet::new();
        for m in doc.modules.values() {
            played.extend(m.map.iter().map(|z| z.audio).chain(m.audio));
        }
        for a in doc.clips.values().filter_map(|c| c.audio.as_ref()) {
            played.extend(a.takes.iter().map(|t| t.audio));
        }
        let files = played.iter().filter_map(|id| doc.audio.get(id));
        files.filter(|f| f.in_library() && !self.sounds.contains_key(&f.id)).cloned().collect()
    }

    /// Takes in a sound made ready on another thread, as `id`.
    pub fn put(&mut self, id: AudioId, sound: Ready) {
        self.insert(id, sound);
    }

    /// Min and max of the left channel over `n` equal parts of a sound,
    /// for drawing its waveform.
    pub fn peaks(&self, id: AudioId, n: usize) -> Option<Vec<(f32, f32)>> {
        let s = self.sounds.get(&id)?;
        Some(peaks(s, n))
    }
}

/// Min and max of a sound (both channels) over `n` equal parts.
pub fn peaks(s: &Sample, n: usize) -> Vec<(f32, f32)> {
    let frames = s.frames();
    (0..n)
        .map(|k| {
            let a = k * frames / n.max(1);
            let b = ((k + 1) * frames / n.max(1)).max(a + 1).min(frames);
            (a..b).fold((0.0f32, 0.0f32), |(lo, hi), i| (lo.min(s.l[i]).min(s.r[i]), hi.max(s.l[i]).max(s.r[i])))
        })
        .collect()
}

/// Writes every sound `doc` uses that `bundle/audio/` does not hold yet.
/// Returns how many files were written. Sounds the pool lacks are skipped
/// (their files are expected to be there already).
pub fn write_sounds(bundle: &Path, doc: &Document, sounds: &Sounds) -> Result<usize, DiskError> {
    let mut n = 0;
    for f in doc.audio.values().filter(|f| !f.in_library()) {
        let path = path_in(bundle, f);
        if path.exists() {
            continue;
        }
        if let Some(s) = sounds.get(&f.id) {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            encode(&path, s)?;
            n += 1;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::{History, Op};

    fn tone(rate: f32, frames: usize, stereo: bool) -> Sample {
        let l: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        let r = if stereo { l.iter().map(|x| -x).collect() } else { l.clone() };
        Sample { rate, l, r }
    }

    #[test]
    fn wavs_round_trip_and_int_wavs_decode() {
        let dir = tempfile::tempdir().unwrap();
        for stereo in [false, true] {
            let s = tone(44_100.0, 1000, stereo);
            let p = dir.path().join(format!("t{stereo}.wav"));
            encode(&p, &s).unwrap();
            assert_eq!(decode(&p).unwrap(), s);
        }
        // a 16-bit stereo file, as most sample packs ship
        let p = dir.path().join("int.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&p, spec).unwrap();
        for v in [16_384i16, -16_384, 32_767, 0] {
            w.write_sample(v).unwrap();
        }
        w.finalize().unwrap();
        let s = decode(&p).unwrap();
        assert_eq!((s.rate, s.frames()), (48_000.0, 2));
        assert_eq!((s.l[0], s.r[0]), (0.5, -0.5));
        assert!((s.l[1] - 1.0).abs() < 1e-4);
        assert!(decode(&dir.path().join("missing.wav")).is_err());
    }

    #[test]
    fn imported_sounds_reach_the_bundle_on_save_and_load_back() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("Kick 01.wav");
        encode(&src, &tone(44_100.0, 500, false)).unwrap();
        let mut pool = Pool::new();
        let f = pool.import(&src).unwrap();
        assert_eq!(f.name, "Kick 01");
        assert!(f.file.starts_with("kick-01-") && f.file.ends_with(".wav"), "{}", f.file);
        assert_eq!((f.rate, f.channels, f.frames), (44_100, 1, 500));
        let mut h = History::new(Document::new(1), 10);
        h.apply("import", [Op::AddAudio { file: f.clone() }]).unwrap();
        let bundle = dir.path().join("song.signals");
        sat_doc::file::save_bundle(&bundle, h.doc()).unwrap();
        assert_eq!(write_sounds(&bundle, h.doc(), pool.sounds()).unwrap(), 1);
        assert_eq!(write_sounds(&bundle, h.doc(), pool.sounds()).unwrap(), 0, "already there");
        let doc = sat_doc::file::load_bundle(&bundle).unwrap();
        let mut fresh = Pool::new();
        assert!(fresh.load(&bundle, &doc).is_empty());
        assert_eq!(fresh.get(f.id), pool.get(f.id));
        let ov = fresh.overview(f.id).unwrap();
        assert_eq!(ov.len(), 2, "500 frames in entries of 256");
        let (lo, hi) = overview_range(ov, 0.0, 500.0);
        assert!(lo < -0.4 && hi > 0.4);
        assert_eq!(overview_range(ov, 600.0, 900.0), (0.0, 0.0), "past the end");
        let p = fresh.peaks(f.id, 10).unwrap();
        assert_eq!(p.len(), 10);
        assert!(p.iter().any(|(_, hi)| *hi > 0.4) && p.iter().any(|(lo, _)| *lo < -0.4));
        // a missing file is reported, not fatal
        fs::remove_file(path_in(&bundle, &f)).unwrap();
        let failed = Pool::new().load(&bundle, &doc);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, "Kick 01");
    }
}
