//! A track whose sound breaks is shut off without spoiling the others, and
//! no setting of any knob breaks one.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use sat_compile::{Compiled, Plugins, Stretches};
use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_engine::{Command, Engine, External, PlugEvent, Transport};
use sat_ui::fixture::{Demo, fixture};

const RATE: f64 = 48_000.0;
const BLOCK: usize = 256;

/// Passes sound through until its tenth block, then does something bad.
#[derive(Clone)]
struct Bad {
    how: u8,
    blocks: Arc<AtomicU32>,
}

impl External for Bad {
    fn process(&mut self, l: &mut [f32], _: &mut [f32], _: &[f32], _: &[PlugEvent], _: &Transport) {
        if self.blocks.fetch_add(1, Ordering::Relaxed) != 10 {
            return;
        }
        match self.how {
            0 => l[3] = f32::NAN,
            1 => l[3] = f32::INFINITY,
            2 => l.fill(1e9),
            _ => panic!("a bug in an effect"),
        }
    }
    fn boxed_clone(&self) -> Box<dyn External> {
        Box::new(self.clone())
    }
}

struct Host(Bad);

impl Plugins for Host {
    fn processor(&self, _: ModuleId) -> Option<Box<dyn External>> {
        Some(self.0.boxed_clone())
    }
}

fn compile(d: &Demo, p: &dyn Plugins) -> Compiled {
    sat_compile::compile_with_plugins(&d.doc, RATE, BLOCK, d.sounds.sounds(), p, &Stretches::new()).unwrap()
}

/// The peak of the next `n` blocks, all of which must be sound.
fn peak(e: &mut Engine, n: usize) -> f32 {
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let mut p = 0.0f32;
    for _ in 0..n {
        e.process(&mut l, &mut r);
        for x in l.iter().chain(&r) {
            assert!(x.is_finite());
            p = p.max(x.abs());
        }
    }
    p
}

#[test]
fn a_track_that_breaks_is_shut_off_alone_and_starts_again() {
    for workers in [0, 2] {
        for how in 0..4 {
            let mut d = fixture();
            let keys = d.doc.tracks.values().find(|t| t.name == "keys").unwrap().clone();
            let (m, mut ops) =
                sat_modules::fx::insert(&d.doc, *keys.fx_zones.front().unwrap(), sat_modules::fx::PLUGIN);
            ops.push(Op::SetModulePlugin { module: m, plugin: Some("bad".into()) });
            ops.into_iter().for_each(|op| drop(apply(&mut d.doc, op).unwrap()));
            let host = Host(Bad { how, blocks: Arc::default() });
            let c = compile(&d, &host);
            let (e, mut h) = sat_engine::engine(c.schedule.clone(), 8);
            let mut e = e.with_workers(workers, || true);
            h.send(Command::Locate(c.sample(Ticks::quarters(32)))).unwrap();
            h.send(Command::Play).unwrap();
            assert!(peak(&mut e, 80) < 4.0, "way {how}: only the bad track went");
            assert!(peak(&mut e, 200) > 0.01, "way {how}: the others play on");
            assert!(c.meter(keys.id).unwrap().rms().0 < 1e-3, "way {how}: it is silent");
            let shut = c.schedule.alarm().take().expect("it was noticed");
            assert_eq!(sat_compile::track_of(&d.doc, shut), Some(keys.id));
            assert!(c.schedule.alarm().take().is_none(), "once");
            // a new schedule starts it again
            let c = compile(&d, &host);
            h.send(Command::Swap(Box::new(c.schedule.clone()))).unwrap();
            peak(&mut e, 200);
            assert!(c.meter(keys.id).unwrap().rms().0 > 0.0, "way {how}: it is heard again");
            assert!(c.schedule.alarm().take().is_none());
        }
    }
}

/// splitmix64.
fn next(s: &mut u64) -> u64 {
    *s = s.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *s;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[test]
fn no_knob_setting_breaks_a_sound() {
    // every fx module in turn on a track, and every knob of the project
    // thrown from end to end while it plays
    let seeds = std::env::var("SAT_KNOBS").ok().and_then(|s| s.parse().ok()).unwrap_or(1u64);
    let mut bad = Vec::new();
    for seed in 0..seeds {
        for kind in sat_modules::fx::MODULES.iter().map(|(k, _)| *k).filter(|k| *k != sat_modules::fx::PLUGIN) {
            let mut d = fixture();
            let mut s = seed.wrapping_mul(7919);
            for t in d.doc.tracks.values().cloned().collect::<Vec<_>>() {
                let Some(z) = t.fx_zones.front() else { continue };
                let (_, ops) = sat_modules::fx::insert(&d.doc, *z, kind);
                ops.into_iter().for_each(|op| drop(apply(&mut d.doc, op)));
            }
            let c = compile(&d, &sat_compile::NoPlugins);
            let (mut e, mut h) = sat_engine::engine(c.schedule.clone(), 1024);
            h.send(Command::Locate(c.sample(Ticks::quarters(32)))).unwrap();
            h.send(Command::Play).unwrap();
            let knobs: Vec<(ModuleId, String, &sat_modules::ParamSpec)> = d
                .doc
                .modules
                .values()
                .flat_map(|m| sat_modules::params_of(&m.kind).iter().map(move |p| (m, p)))
                .map(|(m, p)| (m.id, m.kind.to_string(), p))
                .collect();
            let mut last = Vec::new();
            for _ in 0..60 {
                last.clear();
                for _ in 0..12 {
                    let (module, of, p) = &knobs[next(&mut s) as usize % knobs.len()];
                    let v = match next(&mut s) % 4 {
                        0 => p.min,
                        1 => p.max,
                        _ => p.min + (p.max - p.min) * (next(&mut s) % 1000) as f32 / 1000.0,
                    };
                    let target = ParamTarget::Module { module: *module, param: p.key.into() };
                    last.push(format!("{of}.{}={v}", p.key));
                    for cmd in c.param_commands(&target, v) {
                        let _ = h.send(cmd);
                    }
                }
                peak(&mut e, 3);
                if let Some(n) = c.schedule.alarm().take() {
                    let t = sat_compile::track_of(&d.doc, n).map(|t| d.doc.tracks[&t].name.clone());
                    bad.push(format!("{kind}, seed {seed}: {t:?} after {}", last.join(" ")));
                    break;
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
