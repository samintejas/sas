//! Reads SFZ files: a plain list of recordings and what each plays.
//!
//! Every recording becomes a [`sat_doc::KeyZone`]. What a multisampler does
//! not do (filters, envelopes of single recordings, switches on other keys)
//! is left out, and [`Read::left_out`] says what was.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use sat_doc::{AudioId, KeyLoop, KeyZone};

/// Values for a multisampler's knobs, by parameter key.
pub type Knobs = BTreeMap<&'static str, f32>;

/// Most regions read from one file.
const MOST: usize = 20_000;
/// How deep files include each other.
const DEEPEST: usize = 8;

/// A recording in an SFZ file and what it plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    /// The file, as the SFZ file names it, with `/` between folders.
    pub sample: String,
    /// What it plays; its sound is still to be filled in.
    zone: KeyZone,
    /// A loop said in the SFZ file: first and last frame.
    points: Option<(u64, u64)>,
    /// How long its loop fades, in seconds.
    fade: f32,
    /// Loop, don't, or as the recording itself says.
    repeat: Option<bool>,
}

/// What an SFZ file says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    /// Its recordings.
    pub regions: Vec<Region>,
    /// Knobs all of it shares.
    pub knobs: Knobs,
    /// What it asks for that a multisampler doesn't do, in words.
    pub left_out: BTreeSet<&'static str>,
}

impl Region {
    /// What it plays with `audio` as its sound, recorded at `rate`. `own` is
    /// the loop in the recording itself (first frame, and one past the last).
    pub fn zone(&self, audio: AudioId, rate: u32, own: Option<(u64, u64)>) -> KeyZone {
        let own = own.filter(|_| self.repeat != Some(false));
        let said = self.points.filter(|_| self.repeat != Some(false)).map(|(a, b)| (a, b + 1));
        // points alone do not make a recording loop, unless it says so
        let looped = said.filter(|_| self.repeat == Some(true) || own.is_some()).or(own);
        let looped = looped.filter(|(a, b)| a < b).map(|(start, end)| KeyLoop {
            start,
            end,
            fade: (self.fade.max(0.0) * rate as f32) as u64,
        });
        KeyZone { audio, looped, ..self.zone.clone() }
    }
}

/// A note as SFZ writes it: a number, or a name such as `c#4` (60 is `c4`).
pub fn note(s: &str) -> Option<i32> {
    if let Ok(n) = s.trim().parse::<i32>() {
        return Some(n);
    }
    let s = s.trim().to_ascii_lowercase();
    let mut c = s.chars();
    let base = match c.next()? {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };
    let rest = c.as_str();
    let (by, octave) = match rest.chars().next()? {
        '#' => (1, &rest[1..]),
        'b' => (-1, &rest[1..]),
        _ => (0, rest),
    };
    Some(base + by + 12 * (octave.parse::<i32>().ok()? + 1))
}

/// The text with comments out, files it includes in, and what it defines
/// put in place.
fn expand(
    text: &str,
    file: &mut dyn FnMut(&str) -> Option<String>,
    defs: &mut Vec<(String, String)>,
    deep: usize,
) -> String {
    let mut out = String::new();
    // comments between /* and */
    let mut plain = String::new();
    let mut rest = text;
    while let Some(a) = rest.find("/*") {
        plain.push_str(&rest[..a]);
        plain.push('\n');
        rest = rest[a + 2..].find("*/").map_or("", |b| &rest[a + 2 + b + 2..]);
    }
    plain.push_str(rest);
    for line in plain.lines() {
        // a path can hold a slash pair only in a web address
        let line = line.split("//").next().unwrap_or("");
        let mut line = line.to_string();
        let mut words = line.split_whitespace();
        match words.next() {
            Some("#define") => {
                if let (Some(k), Some(v)) = (words.next(), words.next())
                    && k.len() > 1
                {
                    let v = defs.iter().fold(v.to_string(), |v, (k, x)| v.replace(k, x));
                    defs.retain(|d| d.0 != k);
                    defs.push((k.into(), v));
                    // the longest first: $KEY2 before $KEY
                    defs.sort_by_key(|d| std::cmp::Reverse(d.0.len()));
                }
                continue;
            }
            Some("#include") => {
                let name = line.split('"').nth(1).unwrap_or("").to_string();
                let name = defs.iter().fold(name, |v, (k, x)| v.replace(k, x));
                if deep < DEEPEST
                    && out.len() < 1 << 24
                    && let Some(t) = file(&name.replace('\\', "/"))
                {
                    out.push_str(&expand(&t, file, defs, deep + 1));
                }
                continue;
            }
            _ => {}
        }
        if line.contains('$') {
            line = defs.iter().fold(line, |l, (k, v)| l.replace(k, v));
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// Something in an SFZ file.
#[derive(Debug, PartialEq)]
enum Token {
    Header(String),
    Opcode(String, String),
}

/// Splits `text` up. A value runs to the next opcode or the end of its line,
/// since file names have spaces in them.
fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim();
        while !rest.is_empty() {
            if let Some(r) = rest.strip_prefix('<') {
                let Some((name, after)) = r.split_once('>') else { break };
                out.push(Token::Header(name.trim().to_ascii_lowercase()));
                rest = after.trim_start();
                continue;
            }
            let Some((key, value)) = rest.split_once('=') else { break };
            // words that are no opcode before this one
            let key = key.split_whitespace().last().unwrap_or("");
            // up to a header, or the word before the next `=`
            let head = value.find('<').unwrap_or(value.len());
            let next = value[..head].find('=').map_or(head, |e| {
                let before = value[..e].trim_end();
                before.rfind(char::is_whitespace).unwrap_or(0)
            });
            out.push(Token::Opcode(key.to_ascii_lowercase(), value[..next].trim().to_string()));
            rest = value[next..].trim_start();
        }
    }
    out
}

type Ops = HashMap<String, String>;

/// Reads the SFZ file `text`. `file` gives the text of a file it includes.
pub fn read(text: &str, file: &mut dyn FnMut(&str) -> Option<String>) -> Read {
    let text = expand(text, file, &mut Vec::new(), 0);
    let mut out = Read::default();
    let (mut folder, mut shift) = (String::new(), 0);
    // what global, master, group and region say; each starts the ones below over
    let mut levels: [Ops; 4] = Default::default();
    let mut at: Option<usize> = None;
    let mut all: Vec<(Ops, String, i32)> = Vec::new();
    let done = |levels: &[Ops; 4], folder: &str, shift: i32, all: &mut Vec<(Ops, String, i32)>| {
        if all.len() < MOST {
            let mut ops = Ops::new();
            levels.iter().for_each(|l| ops.extend(l.iter().map(|(k, v)| (k.clone(), v.clone()))));
            all.push((ops, folder.to_string(), shift));
        }
    };
    let mut control = false;
    for t in tokens(&text) {
        match t {
            Token::Header(h) => {
                if at == Some(3) {
                    done(&levels, &folder, shift, &mut all);
                }
                control = h == "control";
                at = ["global", "master", "group", "region"].iter().position(|x| *x == h);
                if let Some(i) = at {
                    levels[i..].iter_mut().for_each(Ops::clear);
                }
            }
            Token::Opcode(k, v) if control => match k.as_str() {
                "default_path" => folder = v.replace('\\', "/"),
                "note_offset" => shift += v.parse::<i32>().unwrap_or(0),
                "octave_offset" => shift += 12 * v.parse::<i32>().unwrap_or(0),
                _ => {}
            },
            Token::Opcode(k, v) => {
                if let Some(i) = at {
                    levels[i].insert(k, v);
                }
            }
        }
    }
    if at == Some(3) {
        done(&levels, &folder, shift, &mut all);
    }
    // the key that picks how it is played, where that is another key's job
    let mut ways: Option<i32> = None;
    let chokes = choke_groups(&all);
    for (ops, folder, shift) in &all {
        region(&mut out, ops, folder, *shift, &chokes, &mut ways);
    }
    stacked(&mut out);
    if let Some((ops, ..)) = all.first() {
        let num = |k: &str| ops.get(k).and_then(|v| v.parse::<f32>().ok()).filter(|x| x.is_finite());
        out.knobs.insert("release", num("ampeg_release").unwrap_or(0.05).clamp(0.002, 12.0));
        out.knobs.insert("attack", num("ampeg_attack").unwrap_or(0.0).clamp(0.0005, 4.0));
        out.knobs.insert("vel", (num("amp_veltrack").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0));
    }
    out
}

/// The choke group of each `group` that cuts something off, or is cut off by
/// one that does. Groups that cut each other off are one.
fn choke_groups(all: &[(Ops, String, i32)]) -> HashMap<String, u8> {
    let mut out: HashMap<String, u8> = HashMap::new();
    for (ops, ..) in all {
        let Some(by) = ops.get("off_by") else { continue };
        let own = ops.get("group").unwrap_or(by);
        let next = out.values().max().map_or(1, |n| n.saturating_add(1));
        let (a, b) = (out.get(by).copied().unwrap_or(next), out.get(own).copied().unwrap_or(next));
        out.values_mut().filter(|n| **n == a || **n == b).for_each(|n| *n = a.min(b));
        out.insert(by.clone(), a.min(b));
        out.insert(own.clone(), a.min(b));
    }
    out
}

fn region(out: &mut Read, ops: &Ops, folder: &str, shift: i32, chokes: &HashMap<String, u8>, ways: &mut Option<i32>) {
    let get = |k: &str| ops.get(k).map(String::as_str);
    let num = |k: &str| get(k).and_then(|v| v.parse::<f32>().ok()).filter(|x| x.is_finite());
    let key = |k: &str| get(k).and_then(note).map(|n| n + shift);
    let Some(sample) = get("sample").filter(|s| !s.is_empty()) else { return };
    if sample.starts_with('*') {
        out.left_out.insert("made waves");
        return;
    }
    // only the way of playing it starts with
    if let Some(way) = key("sw_last").or_else(|| key("sw_down")) {
        let first = *ways.get_or_insert_with(|| key("sw_default").unwrap_or(way));
        if way != first {
            out.left_out.insert("other ways of playing");
            return;
        }
    }
    let pedal = ops.iter().any(|(k, v)| {
        let on = k.strip_prefix("locc").or_else(|| k.strip_prefix("on_locc"));
        on.is_some_and(|n| n.parse::<u8>().is_ok()) && v.parse::<f32>().is_ok_and(|v| v > 0.0)
    });
    if pedal {
        out.left_out.insert("sounds of pedals and controllers");
        return;
    }
    let tail = match get("trigger") {
        Some("release" | "release_key") => true,
        Some("legato") => {
            out.left_out.insert("slurred notes");
            return;
        }
        _ => false,
    };
    let only = key("key");
    let keys = (key("lokey").or(only).unwrap_or(0), key("hikey").or(only).unwrap_or(127));
    let vels = (num("lovel").unwrap_or(0.0) as i32, num("hivel").unwrap_or(127.0) as i32);
    // a region off the keyboard is how some files turn it off
    if keys.0 > keys.1 || keys.1 < 0 || keys.0 > 127 || vels.0 > vels.1 {
        return;
    }
    let small = |x: i32| x.clamp(0, 127) as u8;
    let (mode, frames) = (get("loop_mode").or_else(|| get("loopmode")), |k: &str| num(k).map(|x| x.max(0.0) as u64));
    let root = key("pitch_keycenter").or(only).unwrap_or(60 + shift);
    if ["cutoff", "fil_type", "ampeg_sustain", "ampeg_decay"].iter().any(|k| ops.contains_key(*k)) {
        out.left_out.insert("filters and envelopes of single recordings");
    }
    let start = frames("offset").unwrap_or(0);
    let zone = KeyZone {
        keys: (small(keys.0), small(keys.1)),
        vels: (small(vels.0), small(vels.1)),
        // cents, as far as a tenth of a cent
        tune: num("tune").or_else(|| num("pitch")).unwrap_or(0.0) / 100.0 + num("transpose").unwrap_or(0.0),
        gain_db: num("volume").unwrap_or(0.0).clamp(-144.0, 24.0),
        pan: (num("pan").unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0),
        start,
        end: frames("end").map_or(0, |e| e + 1),
        tail,
        once: mode == Some("one_shot"),
        choke: chokes.get(get("off_by").or(get("group")).unwrap_or("")).copied().unwrap_or(0),
        ..KeyZone::new(AudioId(uuid::Uuid::nil()), small(root))
    };
    // an end before the start: silent
    if zone.end != 0 && zone.end <= zone.start {
        return;
    }
    let points = frames("loop_start").or_else(|| frames("loopstart"));
    let points = points.zip(frames("loop_end").or_else(|| frames("loopend")));
    out.regions.push(Region {
        sample: format!("{folder}{}", sample.replace('\\', "/")),
        zone,
        points,
        fade: num("loop_crossfade").unwrap_or(0.0),
        repeat: mode.map(|m| m.starts_with("loop")),
    });
    // takes are told apart by their turn or their luck
    let take = num("seq_position").map(|p| (p * 1000.0) as i64).or_else(|| num("lorand").map(|r| (r * 1000.0) as i64));
    out.regions.last_mut().unwrap().zone.audio = AudioId(uuid::Uuid::from_u128(take.unwrap_or(-1) as u128));
}

/// Leaves out recordings that sound along with another (a second microphone,
/// say): a note plays one recording of each strength.
fn stacked(out: &mut Read) {
    let mut seen = BTreeSet::new();
    let n = out.regions.len();
    out.regions.retain(|r| seen.insert((r.zone.keys, r.zone.vels, r.zone.tail, r.zone.audio)));
    if out.regions.len() < n {
        out.left_out.insert("recordings that sound along with others, such as further microphones");
    }
    out.regions.iter_mut().for_each(|r| r.zone.audio = AudioId(uuid::Uuid::nil()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zones(text: &str) -> Vec<(String, KeyZone)> {
        let id = AudioId(uuid::Uuid::nil());
        read(text, &mut |_| None).regions.iter().map(|r| (r.sample.clone(), r.zone(id, 48_000, None))).collect()
    }

    #[test]
    fn groups_and_regions_say_what_plays_where() {
        let z = zones(
            "// a piano\n<control> default_path=samples\\ note_offset=0\n<global> ampeg_release=0.5 volume=-3\n\
             <group> lovel=64 hivel=127 /* loud\nones */ pan=-50\n\
             <region> sample=Loud C 4.wav key=c4\n<region> sample=d.wav lokey=61 hikey=64 pitch_keycenter=62 tune=-25\n\
             <group> <region> sample=soft.wav hivel=63 offset=100 end=999",
        );
        assert_eq!(z.len(), 3);
        assert_eq!(z[0].0, "samples/Loud C 4.wav");
        assert_eq!((z[0].1.root, z[0].1.keys, z[0].1.vels), (60, (60, 60), (64, 127)));
        assert_eq!((z[0].1.gain_db, z[0].1.pan), (-3.0, -0.5));
        assert_eq!((z[1].1.root, z[1].1.keys, z[1].1.tune), (62, (61, 64), -0.25));
        assert_eq!((z[2].1.vels, z[2].1.pan, z[2].1.start, z[2].1.end), ((0, 63), 0.0, 100, 1000));
        let r = read("<global> ampeg_release=0.5 amp_veltrack=40 <region> sample=a.wav", &mut |_| None);
        assert_eq!((r.knobs["release"], r.knobs["vel"]), (0.5, 0.4));
    }

    #[test]
    fn files_define_and_include() {
        let mut more = |name: &str| (name == "map/keys.txt").then(|| "<region> sample=$NAME.wav key=$KEY".to_string());
        let r = read("#define $NAME kick\n#define $KEY 36\n#include \"map\\keys.txt\"", &mut more);
        assert_eq!((r.regions[0].sample.as_str(), r.regions[0].zone.root), ("kick.wav", 36));
        // one that includes itself ends
        let r = read("#include \"a\"", &mut |_| Some("#include \"a\"\n<region> sample=a.wav".into()));
        assert!(!r.regions.is_empty());
    }

    #[test]
    fn loops_come_from_the_file_or_the_recording() {
        let text = "<region> sample=a.wav loop_mode=loop_continuous loop_start=10 loop_end=99 loop_crossfade=0.001\n\
                    <region> key=61 sample=b.wav\n<region> key=62 sample=c.wav loop_mode=no_loop\n<region> key=63 sample=d.wav loop_mode=one_shot";
        let r = read(text, &mut |_| None);
        let id = AudioId(uuid::Uuid::nil());
        let of = |i: usize, own| r.regions[i].zone(id, 48_000, own).looped.map(|l| (l.start, l.end, l.fade));
        assert_eq!(of(0, None), Some((10, 100, 48)));
        assert_eq!((of(1, None), of(1, Some((5, 50)))), (None, Some((5, 50, 0))));
        assert_eq!(of(2, Some((5, 50))), None);
        assert!(r.regions[3].zone.once && !r.regions[0].zone.once);
    }

    #[test]
    fn a_closed_hat_cuts_off_an_open_one() {
        let text = "<region> key=36 group=3 sample=kick.wav\n<region> key=42 group=900 sample=closed.wav\n\
                    <region> key=46 group=7 off_by=900 sample=open.wav\n<region> key=49 group=8 off_by=9 sample=crash.wav\n\
                    <region> key=50 group=9 off_by=8 sample=stop.wav";
        let all: Vec<u8> = zones(text).iter().map(|(_, z)| z.choke).collect();
        assert_eq!(all, [0, 1, 1, 2, 2]);
    }

    #[test]
    fn takes_stay_and_what_sounds_along_goes() {
        let text = "<group> key=60\n<region> sample=a1.wav seq_length=2 seq_position=1\n<region> sample=a2.wav seq_length=2 seq_position=2\n\
                    <group> key=61\n<region> sample=r1.wav hirand=0.5\n<region> sample=r2.wav lorand=0.5\n\
                    <group> key=62\n<region> sample=near.wav\n<region> sample=far.wav\n\
                    <group> key=62 trigger=release\n<region> sample=off.wav\n\
                    <group> key=63 sw_default=24\n<region> sample=long.wav sw_last=24\n<region> sample=short.wav sw_last=25\n\
                    <region> sample=*sine key=70\n<region> sample=ped.wav on_locc64=127 key=71";
        let r = read(text, &mut |_| None);
        let names: Vec<&str> = r.regions.iter().map(|r| r.sample.as_str()).collect();
        assert_eq!(names, ["a1.wav", "a2.wav", "r1.wav", "r2.wav", "near.wav", "off.wav", "long.wav"]);
        assert!(r.regions[5].zone.tail);
        assert_eq!(r.left_out.len(), 4, "{:?}", r.left_out);
    }

    #[test]
    fn notes_by_name_and_number() {
        assert_eq!(["60", "c4", "C#4", "db4", "a-1", "b3"].map(note), [60, 60, 61, 61, 9, 59].map(Some));
        assert_eq!(["", "h4", "c", "cx"].map(note), [None; 4]);
    }

    #[test]
    fn broken_files_do_no_harm() {
        for t in [
            "<",
            "<region",
            "=",
            "<region> = = =",
            "sample=a",
            "<region> sample=",
            "#define",
            "#include",
            "/*",
            "<region> sample=a key=999",
            "<region> sample=é.wav lovel=x hivel=nan",
            "<region> sample=a lokey=90 hikey=10",
            "\u{feff}<region>\nsample=ü<group>",
        ] {
            read(t, &mut |_| None);
        }
    }
}
