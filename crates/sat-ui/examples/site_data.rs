//! Writes what the website shows of the app: every module with its ports and
//! knobs, the ready-made settings, sounds and patterns as JSON, and a
//! picture of each module's card in light and dark.
//!
//! `cargo run --release -p sat-ui --example site_data -- <folder>`

use std::fmt::Write as _;
use std::path::Path;

use sat_doc::{ClipId, Document, History, ModuleId};
use sat_modules::PortKind;
use sat_modules::library::{PATTERNS, SETTINGS, SOUNDS};
use sat_modules::spec::Unit;
use sat_ui::arrange::ArrangeState;
use sat_ui::gfx::Gpu;
use sat_ui::paint::{Fonts, Painter, color};
use sat_ui::patch::{self, LiveMods, PatchView};
use vello::kurbo::{Affine, Point, Rect};

/// Pixels to each of the card's.
const SCALE: f64 = 2.0;

fn list<T: std::fmt::Debug>(items: impl IntoIterator<Item = T>) -> String {
    let all: Vec<String> = items.into_iter().map(|i| format!("{i:?}")).collect();
    format!("[{}]", all.join(","))
}

/// A module of `kind` the demo song plays, and a region of its track, for
/// those that show notes or a sound.
fn played(doc: &Document, kind: &str) -> Option<(ModuleId, ClipId)> {
    use sat_modules::{chords::CHORD_BUILDER, instrument as i, notefx::ARP};
    let fuller =
        [sat_modules::PIANO_ROLL, CHORD_BUILDER, ARP, i::SAMPLER, i::MULTI, sat_modules::TURING, sat_modules::EUCLID];
    if !fuller.contains(&kind) {
        return None;
    }
    // (a melody says more than a drum part)
    let of = |m: &&sat_doc::Module| doc.zones.get(&m.zone).map(|z| &doc.tracks[&z.track].name);
    let mut all: Vec<_> = doc.modules.values().filter(|m| m.kind == kind).collect();
    all.sort_by_key(|m| !of(m).is_some_and(|n| ["harp", "piano"].contains(&n.as_str())));
    all.into_iter().find_map(|m| {
        let track = doc.zones.get(&m.zone)?.track;
        let busy = |c: &&sat_doc::Clip| c.track == track && doc.placements.values().any(|p| p.clip == c.id);
        Some((m.id, doc.clips.values().filter(busy).min_by_key(|c| std::cmp::Reverse(c.length))?.id))
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args().nth(1).expect("a folder to write to");
    let out = Path::new(&out);
    std::fs::create_dir_all(out.join("modules"))?;
    let mut json = String::from("{\"folders\":[");
    let mut gpu = Gpu::headless()?;
    let mut fonts = Fonts::new();
    let demo = sat_ui::demo::demo();
    let zones = {
        let t = &demo.doc.tracks[&demo.doc.clips[&demo.selected].track];
        [t.source_zone.unwrap(), t.instrument_zone.unwrap(), t.fx_zones[0]]
    };
    for (i, (folder, kinds)) in sat_ui::browser::MODULES.iter().enumerate() {
        write!(json, "{}{{\"name\":{folder:?},\"modules\":[", if i > 0 { "," } else { "" })?;
        for (j, kind) in kinds.iter().enumerate() {
            let zone = match patch::module_zone(kind) {
                sat_doc::ZoneKind::Source => zones[0],
                sat_doc::ZoneKind::Instrument => zones[1],
                sat_doc::ZoneKind::Fx => zones[2],
            };
            let mut h = History::new(demo.doc.clone(), 4);
            let old: Vec<_> = zones
                .iter()
                .flat_map(|z| {
                    h.doc().modules_on(*z).map(|m| sat_doc::Op::RemoveModule { id: m.id }).collect::<Vec<_>>()
                })
                .collect();
            h.apply("clear", old)?;
            let (id, op) = sat_modules::add_module(h.doc(), zone, kind, (0.0, 0.0));
            h.apply("add", [op])?;
            let m = &h.doc().modules[&id];
            let (w, hh) = (patch::card_w(m), patch::card_h(h.doc(), m));
            // one the demo song plays shows more than an empty one
            let (doc, shown, clip) = match played(&demo.doc, kind) {
                Some((id, clip)) => {
                    let mut doc = demo.doc.clone();
                    if let Some(m) = doc.modules.get_mut(&id) {
                        m.name = sat_modules::label_of(kind).into();
                    }
                    (doc, id, Some(clip))
                }
                None => {
                    let long = demo.doc.audio.values().max_by_key(|a| a.frames).map(|a| a.id);
                    if *kind == sat_modules::instrument::GRANULAR {
                        h.apply("sound", [sat_doc::Op::SetModuleAudio { module: id, audio: long }])?;
                    }
                    (h.doc().clone(), id, None)
                }
            };
            for (look, name) in [(sat_theme::Look::CarbonLight, "light"), (sat_theme::Look::Carbon, "dark")] {
                let theme = sat_theme::Theme::of(look);
                let mut scene = vello::Scene::new();
                let mut p = Painter { scene: &mut scene, fonts: &mut fonts };
                // the card with its corner at the picture's
                let arrange = ArrangeState { selected_clip: clip, ..Default::default() };
                let room = Rect::new(0.0, 0.0, 9000.0, 6000.0);
                let (zone, away) = (doc.modules[&shown].zone, Point::new(-1.0, -1.0));
                let (sounds, view) = (&demo.sounds, PatchView::default());
                let (plugins, live) = (Default::default(), LiveMods::new());
                let l = patch::draw(&mut p, &theme, &doc, zone, &view, &arrange, sounds, &plugins, &live, away, room);
                let r = l.as_ref().and_then(|l| l.card(shown)).expect("a card").rect;
                let size = ((r.width() * SCALE).round() as u32, (r.height() * SCALE).round() as u32);
                let mut cut = vello::Scene::new();
                cut.append(&scene, Some(Affine::scale(SCALE) * Affine::translate(-r.origin().to_vec2())));
                let img = gpu.render_rgba(&cut, size.0, size.1, color(theme.c.bg_base))?;
                img.save_png(&out.join("modules").join(format!("{kind}-{name}.png")))?;
            }
            let m = &h.doc().modules[&id];
            let side = |input| {
                let ports = sat_modules::ports_shown(m).iter().filter(|p| p.input == input);
                list(ports.map(|p| format!("{}{}", if p.kind == PortKind::Audio { "~" } else { "" }, p.key)))
            };
            let zone = format!("{:?}", patch::color_zone(kind, patch::module_zone(kind))).to_lowercase();
            write!(
                json,
                "{}{{\"kind\":{kind:?},\"label\":{:?},\"zone\":{zone:?},\"w\":{w},\"h\":{hh},\"in\":{},\"out\":{},\"knobs\":[",
                if j > 0 { "," } else { "" },
                sat_modules::label_of(kind),
                side(true),
                side(false),
            )?;
            for (n, s) in sat_modules::params_shown(m).enumerate() {
                let (unit, choices) = match s.unit {
                    Unit::Choice(c) => ("Choice".to_string(), list(c)),
                    u => (format!("{u:?}"), "[]".into()),
                };
                let sep = if n > 0 { "," } else { "" };
                write!(
                    json,
                    "{sep}{{\"key\":{:?},\"label\":{:?},\"min\":{:?},\"max\":{:?},\"default\":{:?},\"unit\":{unit:?},\"choices\":{choices},\"read\":{}}}",
                    s.key,
                    s.label,
                    s.min,
                    s.max,
                    s.default,
                    list([s.min, s.max, s.default].map(|v| s.show(v))),
                )?;
            }
            write!(json, "],\"settings\":{}}}", list(SETTINGS.iter().filter(|s| s.kind == *kind).map(|s| s.name)))?;
        }
        json += "]}";
    }
    json += "],\"sounds\":[";
    for (i, s) in SOUNDS.iter().enumerate() {
        let sep = if i > 0 { "," } else { "" };
        let made = s.osc.iter().chain(s.fx).map(|(k, _)| sat_modules::label_of(k));
        write!(json, "{sep}{{\"name\":{:?},\"tags\":{},\"made\":{}}}", s.name, list(s.tags), list(made))?;
    }
    json += "],\"patterns\":[";
    for (i, p) in PATTERNS.iter().enumerate() {
        let sep = if i > 0 { "," } else { "" };
        let by = sat_modules::label_of(p.kind());
        write!(json, "{sep}{{\"name\":{:?},\"tags\":{},\"bars\":{},\"by\":{by:?}}}", p.name, list(p.tags), p.bars)?;
    }
    json += "]}\n";
    std::fs::write(out.join("modules.json"), json)?;
    Ok(())
}
