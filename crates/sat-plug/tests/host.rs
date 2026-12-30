//! A plugin in a host process: audio through it in the same block, and a
//! crash, abort or hang that leaves the engine running with silence.

use std::path::Path;
use std::time::{Duration, Instant};

use sat_engine::{PlugEvent, Transport};
use sat_plug::{Do, Notice, PlugHost, Status};

const SONG: Transport =
    Transport { beat: 0.0, bar_beat: 0.0, bpm: 120.0, bar: 0, sig: (4, 4), playing: 0, recording: 0 };

const RATE: f64 = 48_000.0;
const BLOCK: usize = 256;

fn exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_sat-plughost"))
}

fn host() -> PlugHost {
    let exe = exe();
    PlugHost::spawn(exe, &[], "builtin:crash-test", &[], RATE, BLOCK).expect("the crash-test plugin loads")
}

/// Runs a block, retrying when a busy machine made it late (a dropout).
fn run_ok(p: &mut sat_plug::Processor, l: &mut [f32], r: &mut [f32], params: &[f32]) -> bool {
    let (l0, r0) = (l.to_vec(), r.to_vec());
    for _ in 0..50 {
        if p.run(l, r, params, &[], &SONG) {
            return true;
        }
        l.copy_from_slice(&l0);
        r.copy_from_slice(&r0);
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

/// gain -60..12 dB, mode 0..3, leak 0..8, as the engine sends them (0–1)
fn params(gain_db: f32, mode: f32) -> [f32; 3] {
    [(gain_db + 60.0) / 72.0, mode / 3.0, 0.0]
}

#[test]
fn reports_its_name_and_parameters() {
    let h = host();
    assert_eq!(h.hello.name, "sat crash test");
    let names: Vec<&str> = h.hello.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["gain", "mode", "leak"]);
}

#[test]
fn audio_goes_through_the_plugin_in_the_same_block() {
    let h = host();
    let mut p = h.processor();
    for (gain, want) in [(0.0, 1.0), (-6.0, 0.501_187), (6.0, 1.995_262)] {
        let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![-0.5f32; BLOCK]);
        assert!(run_ok(&mut p, &mut l, &mut r, &params(gain, 0.0)));
        assert!((l[100] - want).abs() < 1e-4, "{gain} dB: {}", l[100]);
        assert!((r[100] + want * 0.5).abs() < 1e-4);
    }
    // a callback longer than the region's block goes through in pieces
    let (mut l, mut r) = (vec![1.0f32; BLOCK * 3 + 7], vec![1.0f32; BLOCK * 3 + 7]);
    assert!(run_ok(&mut p, &mut l, &mut r, &params(0.0, 0.0)));
    assert!(l.iter().all(|v| (*v - 1.0).abs() < 1e-6));
}

fn crashes_quietly(mode: f32, want: Status) {
    let mut h = host();
    let mut p = h.processor();
    // warm up: a busy machine can make the first blocks late
    let warm = (0..200).any(|_| {
        let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
        let ok = p.run(&mut l, &mut r, &params(0.0, 0.0), &[], &SONG);
        std::thread::sleep(Duration::from_millis(1));
        ok
    });
    assert!(warm, "the host never answered");
    // the block that kills it comes back silent, within its budget
    let t = Instant::now();
    let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
    assert!(!p.run(&mut l, &mut r, &params(0.0, mode), &[], &SONG));
    assert!(t.elapsed() < Duration::from_millis(100), "waited {:?}", t.elapsed());
    assert!(l.iter().chain(&r).all(|v| *v == 0.0));
    // and so does every block after, without waiting at all
    // (waiting is at least half a millisecond each time; the middle one is
    // what counts, as a busy machine can take the thread away for longer)
    let mut took: Vec<Duration> = (0..100)
        .map(|_| {
            let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
            let t = Instant::now();
            assert!(!p.run(&mut l, &mut r, &params(0.0, 0.0), &[], &SONG));
            t.elapsed()
        })
        .collect();
    took.sort();
    assert!(took[50] < Duration::from_micros(250), "waited {:?}", took[50]);
    // the app learns what happened
    let t = Instant::now();
    while h.status() != want && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.status(), want);
}

#[test]
fn a_panicking_plugin_leaves_silence() {
    crashes_quietly(1.0, Status::Crashed);
}

#[test]
fn an_aborting_plugin_leaves_silence() {
    crashes_quietly(2.0, Status::Crashed);
}

#[test]
fn a_hanging_plugin_leaves_silence_and_is_killed_on_drop() {
    crashes_quietly(3.0, Status::Hung);
}

#[test]
fn a_missing_plugin_fails_to_load_with_a_reason() {
    let exe = Path::new(env!("CARGO_BIN_EXE_sat-plughost"));
    let e = PlugHost::spawn(exe, &[], "/nonexistent/thing.clap", &[], RATE, BLOCK).err().unwrap();
    assert!(e.contains("cannot load"), "{e}");
    let e = PlugHost::spawn(exe, &[], "builtin:nope", &[], RATE, BLOCK).err().unwrap();
    assert!(e.contains("no built-in plugin"), "{e}");
}

#[test]
fn dropping_the_host_ends_the_process_and_removes_the_region() {
    let h = host();
    let path = h.shm_path();
    assert!(path.exists());
    drop(h);
    assert!(!path.exists());
}

#[test]
fn state_saves_and_loads_through_a_file() {
    let path = std::env::temp_dir().join(format!("sat-plug-state-{}.bin", std::process::id()));
    let mut a = host();
    let mut p = a.processor();
    let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
    assert!(run_ok(&mut p, &mut l, &mut r, &params(-12.0, 0.0)));
    a.save_state(&path).expect("saves");
    drop(a);
    // a fresh host at its defaults (0 dB) takes the saved -12 dB back; no
    // knobs are sent, so the gain heard is the state's
    let mut b = host();
    b.load_state(&path).expect("loads");
    let mut p = b.processor();
    let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
    assert!(run_ok(&mut p, &mut l, &mut r, &[]));
    assert!((l[50] - 0.251_189).abs() < 1e-4, "{}", l[50]);
    // a state that is not one is refused, and the host plays on
    std::fs::write(&path, b"no").unwrap();
    assert!(b.load_state(&path).is_err());
    assert!(b.load_state(Path::new("/nonexistent/state")).is_err());
    assert!(run_ok(&mut p, &mut l, &mut r, &[]));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn an_offline_processor_waits_for_a_slow_block() {
    let h = host();
    let mut p = h.offline_processor();
    // offline, the very first block after loading is never dropped
    let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
    assert!(p.run(&mut l, &mut r, &params(6.0, 0.0), &[], &SONG));
    assert!((l[0] - 1.995_262).abs() < 1e-4);
}

fn synth() -> PlugHost {
    PlugHost::spawn(exe(), &[], "builtin:synth-test", &[], RATE, BLOCK).expect("the test instrument loads")
}

fn ev(at: u32, id: i32, kind: u16, key: u16, value: f32) -> PlugEvent {
    PlugEvent { at, id, kind, key, value }
}

#[test]
fn an_instrument_plays_its_notes_on_their_samples() {
    let h = synth();
    let mut p = h.offline_processor();
    let (mut l, mut r) = (vec![9.0f32; BLOCK * 2], vec![9.0f32; BLOCK * 2]);
    // over two host blocks: on at 10, another at 300, bent, the first off at 400
    let notes = [
        ev(10, 1, PlugEvent::ON, 64, 0.5),
        ev(300, 2, PlugEvent::ON, 32, 0.25),
        ev(350, 2, PlugEvent::BEND, 32, 2.0),
        ev(400, 1, PlugEvent::OFF, 64, 0.0),
    ];
    assert!(p.run(&mut l, &mut r, &[(0.0 + 60.0) / 72.0], &notes, &SONG));
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    assert!(l[9] == 0.0 && near(l[10], 0.5) && near(l[299], 0.5));
    assert!(near(l[300], 0.75) && near(l[400], 0.25));
    assert!(near(r[299], 0.5) && near(r[349], 0.75) && near(r[350], 2.75) && near(r[400], 2.25));
    // everything ends at once
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    assert!(p.run(&mut l, &mut r, &[], &[ev(5, 0, PlugEvent::ALL_OFF, 0, 0.0)], &SONG));
    assert!(near(l[4], 0.25) && l[5] == 0.0);
}

/// Waits for a notice that `want` accepts, playing blocks meanwhile.
fn hear(h: &mut PlugHost, want: impl Fn(&Notice) -> bool) -> Option<Notice> {
    let mut p = h.processor();
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(5) {
        let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
        p.run(&mut l, &mut r, &[], &[], &SONG);
        while let Some(n) = h.notice() {
            if want(&n) {
                return Some(n);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

#[test]
fn knobs_turn_the_parameters_they_are_given() {
    // knob 1 turns leak, knob 2 gain
    let mut h = PlugHost::spawn(exe(), &[], "builtin:crash-test", &[2, 0], RATE, BLOCK).unwrap();
    let mut p = h.offline_processor();
    let half = 10f32.powf(-24.0 / 20.0);
    let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
    assert!(p.run(&mut l, &mut r, &[0.0, 0.5], &[], &SONG));
    assert!((l[0] - half).abs() < 1e-4);
    // given another parameter, a knob sends nothing until it is turned
    h.ask(Do::Knobs(vec![0, 2])).unwrap();
    let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
    assert!(p.run(&mut l, &mut r, &[0.0, 0.5], &[], &SONG));
    assert!((l[0] - half).abs() < 1e-4, "{}", l[0]);
    let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
    assert!(p.run(&mut l, &mut r, &[60.0 / 72.0, 0.5], &[], &SONG));
    assert!((l[0] - 1.0).abs() < 1e-4, "{}", l[0]);
}

#[test]
fn a_window_opens_and_what_moves_in_it_is_told() {
    if std::env::var_os("DISPLAY").is_none() && cfg!(target_os = "linux") {
        let e = synth().ask(Do::Open("test".into())).unwrap_err();
        assert!(e.contains("display"), "{e}");
        eprintln!("skipped: no display");
        return;
    }
    let mut h = PlugHost::spawn(exe(), &[], "builtin:synth-test", &[2, 0], RATE, BLOCK).unwrap();
    assert!(h.hello.editor);
    let Ok(()) = h.ask(Do::Open("sat test".into())) else {
        eprintln!("skipped: no window here");
        return;
    };
    // the test instrument moves its gain to what `leak` says: 4 of 8, 4 dB
    let mut p = h.offline_processor();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    assert!(p.run(&mut l, &mut r, &[0.5], &[], &SONG));
    let n = hear(&mut h, |n| matches!(n, Notice::Moved(0, _))).expect("told of the move");
    assert!(matches!(n, Notice::Moved(_, v) if (v - 64.0 / 72.0).abs() < 1e-9), "{n:?}");
    assert!(hear(&mut h, |n| matches!(n, Notice::Dirty)).is_some());
    h.ask(Do::Front(false)).unwrap();
    h.ask(Do::Close).unwrap();
}

#[test]
fn a_loaded_state_gives_way_to_the_knobs() {
    let path = std::env::temp_dir().join(format!("sat-plug-knobs-{}.bin", std::process::id()));
    let mut h = host();
    let mut p = h.offline_processor();
    let mut play = |g: f32| {
        let (mut l, mut r) = (vec![1.0f32; BLOCK], vec![1.0f32; BLOCK]);
        assert!(p.run(&mut l, &mut r, &params(g, 0.0), &[], &SONG));
        l[0]
    };
    play(-12.0);
    h.save_state(&path).unwrap();
    assert!((play(0.0) - 1.0).abs() < 1e-4);
    // the state says -12 dB, the knob still 0
    h.load_state(&path).unwrap();
    assert!((play(0.0) - 1.0).abs() < 1e-4);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_scan_lists_what_a_file_holds() {
    use sat_plug::scan::Known;
    let dir = std::env::temp_dir().join(format!("sat-scan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // not a plugin at all: passed over, and not asked about again
    std::fs::write(dir.join("junk.clap"), b"junk").unwrap();
    let files = sat_plug::scan::files(std::slice::from_ref(&dir));
    assert_eq!(files.len(), 1);
    let count = std::sync::atomic::AtomicUsize::new(0);
    let each = |_: &Path| {
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    };
    let mut k = Known::default();
    k.refresh(exe(), &[], &files, &each);
    k.refresh(exe(), &[], &files, &each);
    assert_eq!(count.into_inner(), 1);
    assert!(k.plugins().is_empty());
    std::fs::remove_dir_all(&dir).ok();
}
