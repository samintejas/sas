//! The test plugins loaded from their library by a real host process, the
//! way any plugin is.

use std::path::PathBuf;

use sat_plug::PlugHost;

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
