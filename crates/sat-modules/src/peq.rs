//! The parametric eq's bands. Band `i` (from 0) has parameters `b1.freq`
//! and so on, and is there while its `on` is not "none", so bands come and
//! go without moving the others' automation and modulation.

use std::sync::OnceLock;

use sat_doc::{Document, MacroSlot, Module, ModuleId, Op, ParamTarget};
pub use sat_dsp::peq::SHAPES;
use sat_dsp::peq::{self as dsp, FLAT, PARTS, SLOPES};

use crate::spec::{ParamSpec, Unit, p};

/// Most bands an eq has: what the engine has numbers for.
pub const BANDS: usize = 40;
/// The engine's number of the first band's first parameter, after an effect's
/// own; each band has [`PARTS`].
pub const FIRST: usize = 10;

/// A band's parameter: whether it is there, and on.
pub const ON: &str = "on";
/// What it does, one of [`SHAPES`].
pub const SHAPE: &str = "shape";
/// Where, in Hz.
pub const FREQ: &str = "freq";
/// How much, in dB.
pub const GAIN: &str = "gain";
/// How narrow.
pub const Q: &str = "q";
/// How steep a cut is.
pub const SLOPE: &str = "slope";
/// The values of [`ON`] for a band that is there, off and on.
pub const OFF_ON: (f32, f32) = (1.0, 2.0);
/// Most gain of a band, either way, in dB.
pub const GAIN_MAX: f32 = 18.0;

const fn part(key: &'static str, min: f32, max: f32, default: f32, unit: Unit) -> ParamSpec {
    p(key, key, min, max, default, unit)
}

/// A band's parameters, in engine order.
pub const BAND: [ParamSpec; PARTS] = [
    part(ON, 0.0, 2.0, 0.0, Unit::Choice(&["none", "off", "on"])),
    part(SHAPE, 0.0, SHAPES.len() as f32 - 1.0, 0.0, Unit::Choice(SHAPES)),
    part(FREQ, 20.0, 20_000.0, 1000.0, Unit::Hz),
    part(GAIN, -GAIN_MAX, GAIN_MAX, 0.0, Unit::Db),
    part(Q, 0.1, 18.0, 1.0, Unit::Quality),
    part(SLOPE, 0.0, SLOPES.len() as f32 - 1.0, 1.0, Unit::Choice(SLOPES)),
];

/// The parameters of all bands: keys `b1.on`, labels `1 on`.
fn all() -> &'static [ParamSpec] {
    static ALL: OnceLock<Vec<ParamSpec>> = OnceLock::new();
    ALL.get_or_init(|| {
        let named = |i: usize, s: &ParamSpec| ParamSpec {
            key: format!("b{}.{}", i + 1, s.key).leak(),
            label: format!("{} {}", i + 1, s.label).leak(),
            ..*s
        };
        (0..BANDS).flat_map(|i| BAND.iter().map(move |s| named(i, s))).collect()
    })
}

/// The band parameter `key` is of (0-based), and which of [`BAND`].
fn place(key: &str) -> Option<(usize, usize)> {
    let (n, part) = key.strip_prefix('b')?.split_once('.')?;
    let i = n.parse::<usize>().ok()?.checked_sub(1).filter(|i| *i < BANDS)?;
    Some((i, BAND.iter().position(|s| s.key == part)?))
}

/// The band `key` is a parameter of (0-based), and which parameter.
pub fn parse(key: &str) -> Option<(usize, &'static str)> {
    place(key).map(|(i, j)| (i, BAND[j].key))
}

/// The key of parameter `part` of band `i`.
pub fn key(i: usize, part: &str) -> &'static str {
    let j = BAND.iter().position(|s| s.key == part).unwrap_or(0);
    all()[i.min(BANDS - 1) * PARTS + j].key
}

/// The spec of a band's parameter.
pub fn spec(key: &str) -> Option<&'static ParamSpec> {
    place(key).map(|(i, j)| &all()[i * PARTS + j])
}

/// The engine's number of a band's parameter.
pub fn index(key: &str) -> Option<u8> {
    place(key).map(|(i, j)| (FIRST + i * PARTS + j) as u8)
}

/// The key the engine's number `index` is.
pub fn key_at(index: u8) -> Option<&'static str> {
    all().get((index as usize).checked_sub(FIRST)?).map(|s| s.key)
}

/// Is band `i` of `m` there?
pub fn has(m: &Module, i: usize) -> bool {
    i < BANDS && m.params.get(key(i, ON)).is_some_and(|v| *v >= 0.5)
}

/// The bands `m` has, by number.
pub fn bands(m: &Module) -> impl Iterator<Item = usize> + '_ {
    (0..BANDS).filter(|i| has(m, *i))
}

/// The parameters of the bands `m` has.
pub fn params(m: &Module) -> impl Iterator<Item = &'static ParamSpec> {
    bands(m).flat_map(|i| &all()[i * PARTS + 1..(i + 1) * PARTS])
}

/// Those that do something.
pub fn shown(m: &Module) -> impl Iterator<Item = &'static ParamSpec> {
    params(m).filter(|s| {
        let Some((i, part)) = parse(s.key) else { return false };
        match part {
            GAIN => dsp::has_gain(shape(m, i)),
            SLOPE => dsp::has_slope(shape(m, i)),
            _ => true,
        }
    })
}

/// What band `i` does, one of [`SHAPES`].
pub fn shape(m: &Module, i: usize) -> usize {
    BAND[1].clamp(m.params.get(key(i, SHAPE)).copied().unwrap_or(0.0)) as usize
}

/// Every band's parameters as the engine takes them, `value` giving those
/// that are set.
pub fn values(value: impl Fn(&str) -> Option<f32>) -> Vec<f32> {
    all().iter().map(|s| s.clamp(value(s.key).unwrap_or(s.default))).collect()
}

/// The q a new band of `shape` has.
pub fn first_q(shape: usize) -> f32 {
    match shape {
        dsp::BELL => 1.0,
        dsp::NOTCH => 4.0,
        _ => FLAT,
    }
}

/// What makes band `i` a `shape` at `hz` and `db`.
fn set(i: usize, shape: usize, hz: f32, db: f32) -> [(&'static str, f32); PARTS] {
    let q = first_q(shape);
    let v = [OFF_ON.1, shape as f32, hz, db, q, BAND[5].default];
    std::array::from_fn(|j| (key(i, BAND[j].key), BAND[j].clamp(v[j])))
}

/// The bands of a new eq: a low cut that is off, and a shelf, two bells and a
/// shelf that are flat.
pub fn start() -> impl Iterator<Item = (&'static str, f32)> {
    let places = [
        (dsp::LOW_CUT, 30.0),
        (dsp::LOW_SHELF, 100.0),
        (dsp::BELL, 400.0),
        (dsp::BELL, 2500.0),
        (dsp::HIGH_SHELF, 8000.0),
    ];
    places.into_iter().enumerate().flat_map(|(i, (shape, hz))| {
        let mut v = set(i, shape, hz, 0.0);
        if shape == dsp::LOW_CUT {
            v[0].1 = OFF_ON.0;
        }
        v
    })
}

/// Ops that add a bell at `hz` and `db` to `m`, and its number; `None` when
/// every number is taken.
pub fn add(m: &Module, hz: f32, db: f32) -> Option<(usize, Vec<Op>)> {
    let i = (0..BANDS).find(|i| !has(m, *i))?;
    let op = |(key, value): (&str, f32)| Op::SetValue {
        target: ParamTarget::Module { module: m.id, param: key.into() },
        value,
    };
    Some((i, set(i, dsp::BELL, hz, db).into_iter().map(op).collect()))
}

/// Ops that remove band `i`, with what moves it.
pub fn remove(doc: &Document, module: ModuleId, i: usize) -> Vec<Op> {
    let own = |k: &str| place(k).is_some_and(|(j, _)| j == i);
    let hit = |t: &ParamTarget| matches!(t, ParamTarget::Module { module: m, param } if *m == module && own(param));
    let mut ops: Vec<Op> = Vec::new();
    ops.extend(
        doc.mod_routes
            .values()
            .filter(|r| r.module == module && own(&r.param))
            .map(|r| Op::SetModRoute { id: r.id, route: None }),
    );
    ops.extend(doc.lanes.values().filter(|l| hit(&l.target)).map(|l| Op::RemoveLane { id: l.id }));
    ops.extend(doc.midi_map.iter().filter(|(_, t)| hit(t)).map(|(cc, _)| Op::MapMidi { cc: *cc, target: None }));
    for c in doc.clips.values() {
        for t in c.envelopes.keys().filter(|t| hit(t)) {
            ops.push(Op::SetClipEnvelope { clip: c.id, target: t.clone(), points: Default::default() });
        }
    }
    if let Some(z) = doc.modules.get(&module).and_then(|m| doc.zones.get(&m.zone)) {
        for (index, s) in z.slots.iter() {
            let binds: im::Vector<_> =
                s.binds.iter().filter(|b| b.module != module || !own(&b.param)).cloned().collect();
            if binds.len() < s.binds.len() {
                let slot = (!binds.is_empty()).then(|| MacroSlot { name: s.name.clone(), binds });
                ops.push(Op::SetMacroSlot { grid: z.id, index: *index, slot });
            }
        }
    }
    ops.push(Op::SetValue { target: ParamTarget::Module { module, param: key(i, ON).into() }, value: 0.0 });
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx;
    use sat_doc::{ModRoute, ModRouteId, PortRef, apply};

    #[test]
    fn keys_and_engine_numbers_agree() {
        for i in [0, 7, BANDS - 1] {
            for s in &BAND {
                let k = key(i, s.key);
                assert_eq!(parse(k), Some((i, s.key)));
                assert_eq!(key_at(index(k).unwrap()), Some(k));
            }
        }
        assert_eq!((key(0, FREQ), spec("b3.gain").unwrap().label), ("b1.freq", "3 gain"));
        for k in ["b0.freq", "b41.freq", "b1.x", "freq", "b.q"] {
            assert_eq!(spec(k), None, "{k}");
        }
        assert!(FIRST + BANDS * PARTS <= u8::MAX as usize + 1);
        assert_eq!(FIRST, fx::BYPASS_INDEX as usize + 1);
    }

    #[test]
    fn a_band_goes_with_what_moves_it() {
        let mut doc = Document::new(1);
        let (t, op) = Op::add_track("t", None, 0);
        apply(&mut doc, op).unwrap();
        let grid = doc.tracks[&t].fx_zones[0];
        let (eq, op) = crate::add_module(&doc, grid, fx::PEQ, (0.0, 0.0));
        apply(&mut doc, op).unwrap();
        let (lfo, op) = crate::add_module(&doc, grid, fx::FX_LFO, (0.0, 0.0));
        apply(&mut doc, op).unwrap();
        assert_eq!(bands(&doc.modules[&eq]).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
        let (i, ops) = add(&doc.modules[&eq], 700.0, 3.0).unwrap();
        assert_eq!(i, 5);
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        for band in [2, 5] {
            let id = ModRouteId::new();
            let r = ModRoute::new(id, grid, PortRef::new(lfo, "out"), eq, key(band, GAIN), 0.5);
            apply(&mut doc, Op::SetModRoute { id, route: Some(r) }).unwrap();
        }
        let (_, ops) = crate::macros::learn(&doc, eq, key(2, FREQ)).unwrap();
        for op in ops {
            apply(&mut doc, op).unwrap();
        }
        for op in remove(&doc, eq, 2) {
            apply(&mut doc, op).unwrap();
        }
        let m = &doc.modules[&eq];
        assert_eq!(bands(m).collect::<Vec<_>>(), [0, 1, 3, 4, 5]);
        assert_eq!(doc.mod_routes.len(), 1, "the other band's stays");
        assert!(crate::macros::bound(&doc, eq, key(2, FREQ)).is_none());
        // the next one takes its number
        assert_eq!(add(m, 700.0, 3.0).unwrap().0, 2);
        // a cut has a slope and no gain
        let keys: Vec<_> = crate::params_shown(m).map(|s| s.key).collect();
        assert!(keys.contains(&"b1.slope") && !keys.contains(&"b1.gain"));
        assert!(keys.contains(&"b2.gain") && !keys.contains(&"b2.slope") && !keys.contains(&"b3.freq"));
        assert!(keys.contains(&"level"));
    }
}
