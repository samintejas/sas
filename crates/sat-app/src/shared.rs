//! Setting the scale and groove modules: the keys and steps they draw, and
//! the groove menu. Whether a change is the module's own or the project's is
//! settled where every edit goes through (`App::edit`).

use sat_doc::*;
use sat_modules::groove;
use sat_ui::context::{self as ctx, Act, ContextMenu};
use sat_ui::display;
use sat_ui::face::{self, Control, Ctl, Graph};
use vello::kurbo::{Point, Rect};

use super::{App, Axis, HandleAxis, PatchDrag, Target};

fn set(module: ModuleId, key: &str, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module, param: key.into() }, value }
}

/// The written notes `clip` plays on `track`, for a groove to be taken from.
fn written(doc: &Document, clip: ClipId, track: TrackId) -> Option<(String, Vec<Note>)> {
    let c = doc.clips.get(&clip).filter(|c| c.track == track)?;
    let notes = sat_modules::clip_sources(doc, clip)
        .into_iter()
        .flat_map(|s| sat_modules::chain(doc, s))
        .filter(|m| doc.modules.get(m).is_some_and(|m| m.kind == sat_modules::PIANO_ROLL))
        .find_map(|m| doc.pattern(m, clip).filter(|p| !p.notes.is_empty()))?;
    Some((c.name.clone(), notes.notes.iter().copied().collect()))
}

impl App {
    /// A press on a scale's keys or a groove's steps; false on another
    /// display.
    pub fn press_shared_graph(&mut self, id: ModuleId, ctl: Ctl, rect: Rect, pt: Point, double: bool) -> bool {
        match ctl {
            Ctl::Graph(Graph::Keys) => {
                if let Some(root) = face::key_at(rect, pt) {
                    self.edit("scale root", vec![set(id, "root", root as f32)]);
                }
            }
            Ctl::Graph(Graph::Steps) => {
                let step = face::step_at(rect, pt);
                let (s, v) = groove::step_keys(step);
                self.history.begin_gesture("groove step");
                let name = groove::of(self.history.doc(), &self.history.doc().modules[&id]).name;
                if !name.ends_with(", edited") {
                    self.edit("groove step", vec![Op::SetModuleText { module: id, text: format!("{name}, edited") }]);
                }
                if double {
                    self.edit("groove step", vec![set(id, s, 0.0), set(id, v, 0.0)]);
                    self.history.end_gesture();
                } else {
                    self.drag_groove(id, step, rect, pt);
                    self.grid_drag = Some(PatchDrag::Groove { module: id, step, rect });
                }
            }
            _ => return false,
        }
        true
    }

    /// A press on a module's display: it takes hold of the nearest handle.
    pub fn press_display(&mut self, id: ModuleId, g: Control, pt: Point, double: bool) {
        let doc = self.history.doc();
        let (Some(m), Ctl::Graph(graph)) = (doc.modules.get(&id), g.ctl) else { return };
        let near = display::handles(doc, m, graph, g.rect)
            .into_iter()
            .min_by(|a, b| (a.at - pt).hypot().total_cmp(&(b.at - pt).hypot()));
        let Some(h) = near else { return };
        let target = |k: &str| ParamTarget::Module { module: id, param: k.into() };
        let Some(first) = h.x.or(h.y) else { return };
        self.grid.knob = Some((id, first));
        // mapping modes pick the control, a double click resets it
        if self.midi_map.is_some() || self.learn {
            return self.begin_drag(target(first), Axis::Vertical { travel: 1.0 }, false);
        }
        if double {
            let keys = [h.x, h.y].into_iter().flatten();
            let back = |k: &str| set(id, k, super::default_value(doc, &target(k)));
            // one a macro drives stays where the macro has it
            let ops = keys.filter(|k| sat_modules::macros::bound(doc, id, k).is_none()).map(back).collect();
            return self.edit("reset", ops);
        }
        let axis = |k: &'static str| {
            let target = match sat_modules::macros::bound(doc, id, k) {
                Some((index, _)) => ParamTarget::Macro { zone: m.zone, index },
                None => target(k),
            };
            let start = super::position_of(doc, &target);
            HandleAxis { target, start, travel: display::travel(graph, k, g.rect) }
        };
        let (x, y) = (h.x.map(axis), h.y.map(axis));
        self.history.begin_gesture("display");
        self.grid_drag = Some(PatchDrag::Handle { from: pt, x, y });
    }

    /// Moves a display's handle to `pt`.
    pub fn drag_display(&mut self, from: Point, x: Option<HandleAxis>, y: Option<HandleAxis>, pt: Point) {
        let fine = if self.mods.shift_key() { 0.25 } else { 1.0 };
        let d = (pt - from) * fine;
        let doc = self.history.doc();
        let to = |a: HandleAxis, by: f64| {
            let value = super::value_at(doc, &a.target, (a.start + by / a.travel.max(1.0)).clamp(0.0, 1.0));
            Op::SetValue { target: a.target, value }
        };
        let ops: Vec<Op> = x.map(|a| to(a, d.x)).into_iter().chain(y.map(|a| to(a, -d.y))).collect();
        self.edit("display", ops);
    }

    /// Puts step `step` of a groove under `pt`.
    pub fn drag_groove(&mut self, module: ModuleId, step: usize, rect: Rect, pt: Point) {
        let doc = self.history.doc();
        let Some(m) = doc.modules.get(&module) else { return };
        let (late, loud) = face::step_for(doc, m, rect, step, pt);
        let (s, v) = groove::step_keys(step);
        self.edit("groove step", vec![set(module, s, late), set(module, v, loud)]);
    }

    /// Opens the menu of grooves for module `id`.
    pub fn pick_groove(&mut self, id: ModuleId, at: Point) {
        let doc = self.history.doc();
        let Some(m) = doc.modules.get(&id) else { return };
        let now = groove::of(doc, m).name;
        let mut rows: Vec<ctx::Row> = groove::names()
            .enumerate()
            .map(|(i, n)| {
                let label = if n == now { format!("{n}  \u{2713}") } else { n.to_string() };
                ctx::item(label, "", Act::Pick(i as u16))
            })
            .collect();
        let track = doc.zones.get(&m.zone).map(|z| z.track);
        let clip = self.arrange.selected_clip.zip(track).and_then(|(c, t)| written(doc, c, t));
        if let Some((name, _)) = clip {
            rows.push(ctx::Row::Line);
            rows.push(ctx::item(format!("take it from {name}"), "", Act::Pick(groove::names().count() as u16)));
        }
        let window = self.shell.map_or(Rect::ZERO, |sl| Rect::new(0.0, 0.0, sl.topbar.x1, sl.status.y1));
        self.context = Some((ContextMenu::new(rows, at, window), Target::Groove(id)));
    }

    /// Row `n` of the groove menu: a ready-made groove, or the one the
    /// picked clip was played with.
    pub fn set_groove(&mut self, id: ModuleId, n: usize) {
        let doc = self.history.doc();
        let ready = groove::names().nth(n).and_then(groove::named);
        let taken = || {
            let track = doc.modules.get(&id).and_then(|m| doc.zones.get(&m.zone)).map(|z| z.track)?;
            let (name, notes) = written(doc, self.arrange.selected_clip?, track)?;
            groove::taken_from(&name, &notes)
        };
        if let Some(g) = ready.or_else(taken) {
            self.edit("groove", groove::set_ops(id, &g));
        }
    }
}
