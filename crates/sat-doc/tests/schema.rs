//! Old project files keep loading after the schema changes.

use im::OrdMap;
use sat_doc::*;
use serde_json::Value;

/// A project with one track, a module and a cable on its source zone, and
/// a macro mapped to a MIDI controller.
fn project() -> Document {
    let mut h = History::new(Document::new(3), 100);
    let (track, op) = Op::add_track("lead", None, 0);
    h.apply("add track", [op]).unwrap();
    let src = h.doc().tracks[&track].source_zone.unwrap();
    let (a, b) = (ModuleId::new(), ModuleId::new());
    let module = |id, kind: &str| Op::AddModule {
        id,
        grid: src,
        kind: kind.into(),
        name: kind.into(),
        params: OrdMap::new(),
        pos: (0.0, 0.0),
    };
    h.apply(
        "build",
        [
            module(a, "euclid"),
            module(b, "transpose"),
            Op::Connect {
                id: CableId::new(),
                from: PortRef::new(a, "notes"),
                to: Endpoint::Port(PortRef::new(b, "notes")),
            },
            Op::MapMidi { cc: MidiCc { channel: 0, cc: 21 }, target: Some(ParamTarget::Macro { zone: src, index: 2 }) },
        ],
    )
    .unwrap();
    h.doc().clone()
}

/// `doc` as a schema 1 build wrote it: zones were called grids.
fn as_schema_1(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (new, old) in [
                ("zones", "grids"),
                ("zone", "grid"),
                ("source_zone", "source_grid"),
                ("instrument_zone", "instrument_grid"),
                ("fx_zones", "fx_grids"),
            ] {
                if let Some(x) = map.remove(new) {
                    map.insert(old.to_string(), x);
                }
            }
            map.values_mut().for_each(as_schema_1);
        }
        Value::Array(a) => a.iter_mut().for_each(as_schema_1),
        _ => {}
    }
}

#[test]
fn a_schema_1_project_with_grids_loads_as_zones() {
    let doc = project();
    let mut v = serde_json::to_value(&doc).unwrap();
    as_schema_1(&mut v);
    let text = serde_json::to_string(&v).unwrap();
    assert!(text.contains("\"grids\"") && text.contains("\"source_grid\"") && !text.contains("\"zone"));
    let env = serde_json::json!({ "format": "signals-project", "schema": 1, "doc": v });
    let bytes = zstd::encode_all(&serde_json::to_vec(&env).unwrap()[..], 3).unwrap();
    let mut back = file::from_bytes(&bytes).unwrap();
    // left for sat-modules, which knows who shared the scale and groove
    assert!(std::mem::take(&mut back.old_sharing));
    // and which instruments used to be heard without a cable
    assert!(std::mem::take(&mut back.old_outs));
    assert_eq!(back, doc);
}

#[test]
fn projects_are_written_with_zone_names() {
    let text = serde_json::to_string(&project()).unwrap();
    assert!(text.contains("\"zones\"") && text.contains("\"source_zone\""));
    assert!(!text.contains("grid"), "{text}");
}

#[test]
fn places_on_knobs_that_go_further_keep_their_values() {
    let mut h = History::new(Document::new(3), 100);
    let (track, op) = Op::add_track("lead", None, 0);
    h.apply("add track", [op]).unwrap();
    let g = h.doc().tracks[&track].instrument_zone.unwrap();
    let (a, b) = (ModuleId::new(), ModuleId::new());
    let module = |id, kind: &str| Op::AddModule {
        id,
        grid: g,
        kind: kind.into(),
        name: kind.into(),
        params: OrdMap::new(),
        pos: (0.0, 0.0),
    };
    h.apply("build", [module(a, "note_in"), module(b, "vco")]).unwrap();
    let mut doc = h.doc().clone();
    // 16 voices and 16 of unison, at the top of a macro
    let bind = |module| MacroBind { module, param: "voices".into(), lo: 0.0, hi: 1.0 };
    let slot = MacroSlot { name: "m".into(), binds: [bind(a), bind(b)].into_iter().collect() };
    doc.zones.get_mut(&g).unwrap().slots.insert(0, slot);
    let point = |value| Breakpoint { tick: sat_time::Ticks(0), value, curve: Curve::Linear };
    for module in [a, b] {
        let target = ParamTarget::Module { module, param: "voices".into() };
        let id = LaneId::new();
        doc.lanes.insert(id, Lane { id, target, points: [point(1.0)].into_iter().collect() });
    }
    let env = serde_json::json!({ "format": "signals-project", "schema": 4, "doc": doc });
    let bytes = zstd::encode_all(&serde_json::to_vec(&env).unwrap()[..], 3).unwrap();
    let back = file::from_bytes(&bytes).unwrap();
    let now = 15.0 / 127.0;
    let binds: Vec<f32> = back.zones[&g].slots[&0].binds.iter().map(|b| b.hi).collect();
    assert!((binds[0] - now).abs() < 1e-6 && binds[1] == 1.0, "{binds:?}");
    let mut seen = 0;
    for l in back.lanes.values() {
        let ParamTarget::Module { module, .. } = l.target else { continue };
        assert!((l.points[0].value - if module == a { now } else { 1.0 }).abs() < 1e-6);
        seen += 1;
    }
    assert_eq!(seen, 2);
}
