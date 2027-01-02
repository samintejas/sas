//! Every sound and pattern the browser offers can be heard, and none of
//! them is far louder than the others.

use sat_doc::sat_time::{PPQ, Ticks};
use sat_doc::{Document, Op, PlacementId, TrackId, apply};
use sat_engine::{Command, engine};
use sat_modules::library::{PATTERNS, Pattern, SOUNDS, Sound};

const SR: f64 = 48_000.0;
const BLOCK: usize = 512;

/// The recordings that come with the app, as far as `doc` plays them.
fn sounds(doc: &Document) -> sat_disk::Sounds {
    let mut pool = sat_disk::Pool::new();
    assert!(pool.load(std::path::Path::new(""), doc).is_empty());
    pool.sounds().clone()
}

/// Two bars of `p` on a track with sound `s`: the peak and the rms.
fn hear(s: &Sound, p: &Pattern) -> (f32, f32) {
    let mut doc = Document::new(1);
    let (t, op) = Op::add_track("t", None, 0);
    apply(&mut doc, op).unwrap();
    let all = |doc: &mut Document, ops: Vec<Op>| ops.into_iter().for_each(|op| drop(apply(doc, op).unwrap()));
    let ops = s.ops(&doc, t);
    all(&mut doc, ops);
    place(&mut doc, t, p);
    let c = sat_compile::compile_with(&doc, SR, BLOCK, &sounds(&doc)).unwrap();
    let (mut e, mut h) = engine(c.schedule, 16);
    assert!(h.send(Command::Play).is_ok());
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let (mut peak, mut sum, mut n) = (0f32, 0f32, 0);
    for _ in 0..(SR as usize * 4 / BLOCK) {
        e.process(&mut l, &mut r);
        for v in l.iter().chain(&r) {
            assert!(v.is_finite());
            peak = peak.max(v.abs());
            sum += v * v;
            n += 1;
        }
    }
    (peak, (sum / n as f32).sqrt())
}

fn place(doc: &mut Document, t: TrackId, p: &Pattern) {
    let bar = Ticks(PPQ * 4);
    let (clip, ops) = p.ops(doc, t, bar, (0.0, 0.0)).unwrap();
    for op in ops {
        apply(doc, op).unwrap();
    }
    let length = Ticks(bar.0 * 2);
    let op = Op::AddPlacement { id: PlacementId::new(), clip, start: Ticks::ZERO, offset: Ticks::ZERO, length };
    apply(doc, op).unwrap();
}

#[test]
fn every_sound_is_heard_at_a_sane_level() {
    let named = |n: &str| PATTERNS.iter().find(|p| p.name == n).unwrap();
    let mut bad = Vec::new();
    for s in SOUNDS {
        let p = match s.tags[0] {
            "drums" => named("four on the floor"),
            "bass" => named("walking octaves"),
            "lead" | "pluck" | "bells" | "mallet" => named("restless line"),
            _ => named("slow sevenths"),
        };
        let (peak, rms) = hear(s, p);
        eprintln!("{:14} {:16} peak {peak:.2} rms {:.1} dB", s.name, p.name, 20.0 * rms.log10());
        if !(0.05..=1.0).contains(&peak) || rms < 0.006 {
            bad.push(s.name);
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn every_pattern_plays() {
    for p in PATTERNS {
        let s = if p.tags[0] == "drums" { "tight kit" } else { "bright saw" };
        let (peak, _) = hear(SOUNDS.iter().find(|x| x.name == s).unwrap(), p);
        assert!(peak > 0.03, "{}: {peak}", p.name);
    }
}

/// `key` held for `secs` on a multisampler alone with recorded instrument
/// `name`, and the second after it is let go.
fn held(name: &str, key: u8, velocity: f32, secs: f64) -> Vec<f32> {
    let mut doc = Document::new(1);
    let (t, op) = Op::add_track("t", None, 0);
    apply(&mut doc, op).unwrap();
    let all = |doc: &mut Document, ops: Vec<Op>| ops.into_iter().for_each(|op| drop(apply(doc, op).unwrap()));
    let x = sat_modules::keymap::recorded(name).unwrap();
    let ops = sat_modules::library::play_recorded(&doc, t, x);
    all(&mut doc, ops);
    let p = Pattern { name: "one", tags: &["melody"], bars: 1, play: sat_modules::library::Play::Roll(&[]) };
    let length = Ticks((secs * 2.0 * PPQ as f64) as i64);
    let (clip, ops) = p.ops(&doc, t, length + Ticks(PPQ * 2), (0.0, 0.0)).unwrap();
    all(&mut doc, ops);
    let module = doc.modules.values().find(|m| m.kind == sat_modules::PIANO_ROLL).unwrap().id;
    let note =
        sat_doc::Note { start: Ticks::ZERO, len: length, pitch: key, velocity, chance: 1.0, expr: Default::default() };
    let to = length + Ticks(PPQ * 2);
    all(
        &mut doc,
        vec![
            Op::WritePattern { module, clip, notes: [note].into_iter().collect() },
            Op::AddPlacement { id: PlacementId::new(), clip, start: Ticks::ZERO, offset: Ticks::ZERO, length: to },
        ],
    );
    let (l, r) = sat_compile::render_range(&doc, &sounds(&doc), SR, Ticks::ZERO, to, false).unwrap();
    l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5).collect()
}

fn db(x: &[f32]) -> f32 {
    10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).max(1e-12).log10()
}

#[test]
fn recorded_instruments_play_by_strength_and_as_long_as_held() {
    let sec = SR as usize;
    let mut bad = Vec::new();
    std::thread::scope(|s| {
        let all: Vec<_> = sat_library::RECORDED
            .iter()
            .map(|r| {
                s.spawn(move || {
                    // (a glockenspiel has no lower notes)
                    let key = match r.name {
                        "glockenspiel" => 86,
                        "drum kit" => 38,
                        _ => 62,
                    };
                    let (soft, hard) = (held(r.name, key, 0.3, 1.0), held(r.name, key, 0.95, 1.0));
                    let texture = r.tags[0] == "texture";
                    let long =
                        ["strings", "brass", "winds", "texture"].contains(&r.tags[0]) && !r.tags.contains(&"short");
                    let (a, b) = (db(&soft[..sec]), db(&hard[..sec]));
                    let mut line = format!("{:16} soft {a:6.1} hard {b:6.1}", r.name);
                    let mut ok = b > a + if texture { 1.0 } else { 3.0 } && (-45.0..-8.0).contains(&b);
                    if long {
                        // far past the recording's end it is still there,
                        // about as loud, and without a jump
                        let x = held(r.name, 62, 0.8, 24.0);
                        let level: Vec<f32> = x[..24 * sec].chunks(sec / 2).skip(2).map(db).collect();
                        let (lo, hi) = level.iter().fold((0f32, -99f32), |(a, b), v| (a.min(*v), b.max(*v)));
                        let step =
                            |x: &[f32]| x.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0.0, f32::max);
                        let (first, all) = (step(&x[sec / 10..sec]), step(&x[sec..24 * sec]));
                        line += &format!(" held {lo:.1}..{hi:.1} roughest {first:.4} {all:.4}");
                        ok &= hi - lo < if texture { 14.0 } else { 9.0 } && all < first.max(0.002) * 3.0;
                        let end = db(&x[x.len() - sec / 10..]);
                        ok &= end < lo - 20.0;
                        line += &format!(" end {end:.1}");
                    }
                    (ok, line)
                })
            })
            .collect();
        for (r, t) in sat_library::RECORDED.iter().zip(all) {
            let (ok, line) = t.join().unwrap();
            eprintln!("{line}");
            if !ok {
                bad.push(r.name);
            }
        }
    });
    assert!(bad.is_empty(), "{bad:?}");
}
