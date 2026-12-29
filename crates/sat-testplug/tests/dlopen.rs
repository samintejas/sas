//! The test plugins loaded from their library by a real host process, the
//! way any plugin is.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sat_engine::{PlugEvent, Transport};
use sat_plug::{Do, PlugHost};

/// The library and the host, if they are built: they are in the build's
/// output folder, which this test is somewhere in.
fn built() -> Option<(PathBuf, PathBuf)> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX, EXE_SUFFIX};
    let exe = std::env::current_exe().expect("test path");
    let found = exe.ancestors().skip(1).find_map(|d| {
        let lib = d.join(format!("{DLL_PREFIX}sat_testplug{DLL_SUFFIX}"));
        let host = d.join(format!("sat-plughost{EXE_SUFFIX}"));
        (lib.exists() && host.exists()).then_some((lib, host))
    });
    if found.is_none() {
        eprintln!("skipped: build the workspace first");
    }
    found
}

/// The library as an installed VST3 plugin, in a folder of the test's own.
struct Bundle(PathBuf);

impl Bundle {
    fn new(lib: &Path, name: &str) -> Bundle {
        let dir = std::env::temp_dir().join(format!("sat-vst3-{}-{name}", std::process::id()));
        let arch = std::env::consts::ARCH;
        let (inner, file) = if cfg!(target_os = "macos") {
            ("Contents/MacOS".into(), "sat test")
        } else if cfg!(windows) {
            (format!("Contents/{arch}-win"), "sat test.vst3")
        } else {
            (format!("Contents/{arch}-linux"), "sat test.so")
        };
        let inner = dir.join("sat test.vst3").join(inner);
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::copy(lib, inner.join(file)).unwrap();
        Bundle(dir)
    }
}

impl Drop for Bundle {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Plays blocks until the plugin's level is `want`, with `events` in the
/// first; returns the last level heard.
fn level(p: &mut sat_plug::Processor, knobs: &[f32], events: &[PlugEvent], want: f32) -> f32 {
    let mut heard = f32::NAN;
    let mut events = events;
    for _ in 0..200 {
        let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
        if p.run(&mut l, &mut r, knobs, events, &Transport::default()) {
            assert_eq!(l[10], r[10]);
            heard = l[10];
        }
        events = &[];
        if (heard - want).abs() < 1e-4 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    heard
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn a_vst3_instrument_plays_and_keeps_its_state() {
    let Some((lib, host)) = built() else { return };
    let b = Bundle::new(&lib, "play");
    let mut known = sat_plug::scan::Known::default();
    let files = sat_plug::scan::files(std::slice::from_ref(&b.0));
    known.refresh(&host, &[], &files, &|_| {});
    let all = known.plugins();
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].found.instrument && !all[0].found.effect);
    assert_eq!((all[0].found.name.as_str(), all[0].found.vendor.as_str()), ("sat vst3 test", "sat"));

    let mut h = PlugHost::spawn(&host, &[], &all[0].spec, &[], 48_000.0, 256).expect("loads");
    let names: Vec<&str> = h.hello.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["gain", "link"]);
    assert!(h.hello.params.iter().all(|p| p.shown));
    let mut p = h.processor();
    let note = |kind, value| PlugEvent { at: 0, id: 3, kind, key: 60, value };
    // a block can be late and its notes lost with it, on a busy machine
    let on = [note(PlugEvent::ON, 0.8)];
    assert!((0..5).any(|_| near(level(&mut p, &[0.5, 0.0], &[note(PlugEvent::ALL_OFF, 0.0), on[0]], 0.4), 0.4)));
    // two semitones up is twice as loud, and as before again
    assert!(near(level(&mut p, &[0.5, 0.0], &[note(PlugEvent::BEND, 2.0)], 0.8), 0.8));
    assert!(near(level(&mut p, &[0.5, 0.0], &[note(PlugEvent::BEND, 0.0)], 0.4), 0.4));
    let saved = b.0.join("state");
    let path = saved.to_string_lossy().into_owned();
    h.ask(Do::Save(path.clone())).expect("saves");
    // its controller turns gain down, as a window would, and it is heard
    let turned = level(&mut p, &[0.5, 1.0], &[], 0.2);
    assert!(near(turned, 0.2), "{turned}");
    // and the state brings it back
    h.ask(Do::Load(path)).expect("loads its state");
    let back = level(&mut p, &[0.5, 1.0], &[], 0.4);
    assert!(near(back, 0.4), "{back}");
    let off = level(&mut p, &[0.5, 1.0], &[note(PlugEvent::OFF, 0.0)], 0.0);
    assert!(near(off, 0.0), "{off}");
    // it has no window, and says so
    let e = h.ask(Do::Open("test".into())).unwrap_err();
    assert!(e.contains("no window") || e.contains("display"), "{e}");
}

#[test]
fn what_is_no_vst3_plugin_is_refused() {
    let Some((_, host)) = built() else { return };
    let dir = std::env::temp_dir().join(format!("sat-vst3-{}-bad.vst3", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let e = PlugHost::spawn(&host, &[], &dir.to_string_lossy(), &[], 48_000.0, 256).err();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(e.as_ref().is_some_and(|e| e.contains("cannot load")), "{e:?}");
}

#[test]
fn loads_through_dlopen_and_runs() {
    let Some((lib, host)) = built() else { return };
    let h = PlugHost::spawn(&host, &[], lib.to_str().expect("utf-8 path"), &[], 48_000.0, 256).expect("loads");
    assert_eq!(h.hello.name, "sat crash test");
    let mut p = h.processor();
    // half way along gain's -60..12 dB is -24 dB
    let want = 10f32.powf(-24.0 / 20.0);
    let ok = (0..50).any(|_| {
        let (mut l, mut r) = (vec![1.0f32; 256], vec![1.0f32; 256]);
        let ok = p.run(&mut l, &mut r, &[0.5, 0.0, 0.0], &[], &sat_engine::Transport::default())
            && (l[10] - want).abs() < 1e-4;
        std::thread::sleep(std::time::Duration::from_millis(2));
        ok
    });
    assert!(ok, "audio did not come back through the plugin");
}

#[test]
fn a_scan_of_the_library_finds_all_its_plugins() {
    let Some((lib, host)) = built() else { return };
    let mut known = sat_plug::scan::Known::default();
    known.refresh(&host, &[], std::slice::from_ref(&lib), &|_| {});
    let all = known.plugins();
    let names: Vec<&str> = all.iter().map(|p| p.found.name.as_str()).collect();
    assert_eq!(names, ["sat crash test", "sat late test", "sat synth test"]);
    assert!(all[2].found.instrument && !all[2].found.effect && all[0].found.effect);
    // each loads by the name it was listed under
    let h = PlugHost::spawn(&host, &[], &all[2].spec, &[], 48_000.0, 256).expect("loads");
    assert_eq!(h.hello.name, "sat synth test");
}
