//! Shaping a parametric eq on its card: its points, the row of its bands and
//! their menu.

use sat_doc::*;
use sat_modules::{fx, peq};
use sat_ui::context::{self as ctx, Act};
use sat_ui::eq::{self, Dot};
use sat_ui::face::{Control, Ctl, Graph};
use sat_ui::patch::PatchHit;
use sat_ui::visual;
use vello::kurbo::{Point, Rect};

use super::quick::QuickDrag;
use super::{App, Axis, HandleAxis, PatchDrag, Target};

/// What a drag in one direction turns.
type Held = Option<HandleAxis>;

/// The menu's rows that are no shape.
const TURN: u16 = 100;
const RESET: u16 = 101;

fn set(module: ModuleId, key: &str, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module, param: key.into() }, value }
}

impl App {
    /// The control of eq `id` at canvas point `pt`.
    fn eq_part(&self, id: ModuleId, pt: Point) -> Option<Control> {
        self.history.doc().modules.get(&id).filter(|m| m.kind == fx::PEQ)?;
        let own = |k: &&Control| {
            matches!(k.ctl, Ctl::Graph(Graph::Peq) | Ctl::Bands | Ctl::BandOn | Ctl::BandRemove) && k.rect.contains(pt)
        };
        self.grid_layout.as_ref()?.card(id)?.face.iter().find(own).copied()
    }

    /// The band of eq `id` its card shows.
    fn picked_band(&self, id: ModuleId) -> Option<usize> {
        eq::picked(self.history.doc().modules.get(&id)?, self.grid.band)
    }

    /// The point of eq `id` under `pt` of its curve in `rect`.
    fn dot(&self, id: ModuleId, rect: Rect, pt: Point) -> Option<Dot> {
        let doc = self.history.doc();
        eq::dot_at(&eq::dots(doc, doc.modules.get(&id)?, rect), pt, self.picked_band(id))
    }

    /// A press on the curve of a parametric eq or what is under it, `pt` on
    /// the canvas; false on another module.
    pub fn press_eq(&mut self, id: ModuleId, pt: Point, double: bool) -> bool {
        let Some(k) = self.eq_part(id, pt) else { return false };
        match k.ctl {
            Ctl::Graph(_) => match self.dot(id, k.rect, pt) {
                Some(d) => {
                    if let Some((x, y)) = self.press_dot(id, d, k.rect, double) {
                        self.grid_drag = Some(PatchDrag::Handle { from: pt, x, y });
                    }
                }
                None if double => self.add_band(id, visual::x_hz(k.rect, pt.x) as f32, eq::y_db(k.rect, pt.y) as f32),
                None => {}
            },
            Ctl::Bands => {
                let Some(m) = self.history.doc().modules.get(&id) else { return true };
                let (chips, add) = eq::chips(m, k.rect);
                if let Some((i, _)) = chips.iter().find(|(_, r)| r.contains(pt)) {
                    self.grid.band = Some((id, *i));
                } else if add.contains(pt) {
                    self.add_band(id, 1000.0, 0.0);
                }
            }
            _ => {
                if let Some((i, _)) = peq::parse(k.key) {
                    self.grid.band = Some((id, i));
                    self.band_act(if k.ctl == Ctl::BandOn { Act::Pick(TURN) } else { Act::Delete }, id, Ok(i));
                }
            }
        }
        true
    }

    /// A press on the curve of eq `id` over a spectrum of the panel, `pt` on
    /// the screen.
    pub fn press_curve(&mut self, id: ModuleId, rect: Rect, pt: Point, double: bool) {
        match self.dot(id, rect, pt) {
            Some(d) => {
                if let Some((x, y)) = self.press_dot(id, d, rect, double) {
                    self.quick_drag = Some(QuickDrag::Band { from: pt, x, y });
                }
            }
            None if double => self.add_band(id, visual::x_hz(rect, pt.x) as f32, eq::y_db(rect, pt.y) as f32),
            None => {}
        }
    }

    /// Takes hold of a point, which picks its band: across for the frequency,
    /// up for the gain or, with Alt, the q. Returns what a drag turns, if it
    /// starts one.
    fn press_dot(&mut self, id: ModuleId, d: Dot, rect: Rect, double: bool) -> Option<(Held, Held)> {
        self.grid.band = Some((id, d.band));
        let across = peq::key(d.band, peq::FREQ);
        let up = if self.mods.alt_key() { peq::key(d.band, peq::Q) } else { d.up };
        self.grid.knob = Some((id, d.up));
        let target = |k: &str| ParamTarget::Module { module: id, param: k.into() };
        // mapping modes pick the control, a double click resets it
        if self.midi_map.is_some() || self.learn {
            self.begin_drag(target(d.up), Axis::Vertical { travel: 1.0 }, false);
            return None;
        }
        if double {
            self.band_act(Act::Pick(RESET), id, Ok(d.band));
            return None;
        }
        let doc = self.history.doc();
        let axis = |k: &str| {
            let target = match sat_modules::macros::bound(doc, id, k) {
                Some((index, _)) => ParamTarget::Macro { zone: doc.modules[&id].zone, index },
                None => target(k),
            };
            let start = super::position_of(doc, &target);
            Some(HandleAxis { target, start, travel: eq::travel(k, rect) })
        };
        let (x, y) = (axis(across), axis(up));
        self.history.begin_gesture("eq band");
        Some((x, y))
    }

    /// Adds a bell there and picks it.
    fn add_band(&mut self, id: ModuleId, hz: f32, db: f32) {
        let Some(m) = self.history.doc().modules.get(&id) else { return };
        match peq::add(m, hz, db) {
            Some((i, ops)) => {
                self.edit("add eq band", ops);
                self.grid.band = Some((id, i));
            }
            None => self.say(format!("an eq has {} bands at most: add another eq behind it", peq::BANDS)),
        }
    }

    /// Removes the band picked on a curve in the panel; false if none was.
    pub fn remove_panel_band(&mut self) -> bool {
        let curves = self.quick_layout.iter().flat_map(|l| &l.cards).filter_map(|c| c.curve);
        let Some((id, i)) = self.grid.band.filter(|(id, _)| curves.clone().any(|(e, _)| e == *id)) else {
            return false;
        };
        let there = self.history.doc().modules.get(&id).is_some_and(|m| peq::has(m, i));
        self.band_act(Act::Delete, id, Ok(i));
        there
    }

    /// Removes the picked band of the selected eq; false if none was picked.
    pub fn remove_band(&mut self) -> bool {
        let doc = self.history.doc();
        let here = |(id, i): &(ModuleId, usize)| {
            self.grid.selected == Some(*id) && doc.modules.get(id).is_some_and(|m| m.kind == fx::PEQ && peq::has(m, *i))
        };
        let Some((id, i)) = self.grid.band.filter(here) else { return false };
        self.band_act(Act::Delete, id, Ok(i));
        true
    }

    /// The menu of the band right-clicked on an eq, which it picks, or of the
    /// place on its curve.
    pub(super) fn band_menu(&mut self, pt: Point) -> Option<(Vec<ctx::Row>, Target)> {
        let l = self.grid_layout.as_ref()?;
        let PatchHit::Graph(id) = l.hit(pt) else { return None };
        let at = l.to_world(pt);
        let k = self.eq_part(id, at)?;
        let m = self.history.doc().modules.get(&id)?;
        let band = match k.ctl {
            Ctl::Graph(_) => self.dot(id, k.rect, at).map(|d| d.band),
            Ctl::Bands => Some(eq::chips(m, k.rect).0.into_iter().find(|(_, r)| r.contains(at))?.0),
            _ => peq::parse(k.key).map(|(i, _)| i),
        };
        self.grid.selected = Some(id);
        self.band_rows(id, band, k.rect, at)
    }

    /// The same for the curve of eq `id` over a spectrum of the panel.
    pub(super) fn curve_menu(&mut self, id: ModuleId, rect: Rect, pt: Point) -> Option<(Vec<ctx::Row>, Target)> {
        self.band_rows(id, self.dot(id, rect, pt).map(|d| d.band), rect, pt)
    }

    /// The menu of `band` of eq `id`, which it picks, or of the place `at`
    /// on its curve in `rect`.
    fn band_rows(
        &mut self,
        id: ModuleId,
        band: Option<usize>,
        rect: Rect,
        at: Point,
    ) -> Option<(Vec<ctx::Row>, Target)> {
        let m = self.history.doc().modules.get(&id)?;
        let Some(i) = band else {
            let place = (visual::x_hz(rect, at.x) as f32, eq::y_db(rect, at.y) as f32);
            let rows = vec![ctx::item("add a band here", "double-click", Act::Pick(0))];
            return Some((rows, Target::Band(id, Err(place))));
        };
        let on = m.params.get(peq::key(i, peq::ON)).is_some_and(|v| *v >= peq::OFF_ON.1);
        let now = peq::shape(m, i);
        let mut rows: Vec<ctx::Row> = vec![ctx::Row::Heading(format!("band {}", i + 1))];
        rows.extend(peq::SHAPES.iter().enumerate().map(|(j, n)| {
            let label = if j == now { format!("{n}  \u{2713}") } else { n.to_string() };
            ctx::item(label, "", Act::Pick(j as u16))
        }));
        rows.push(ctx::Row::Line);
        rows.push(ctx::item(if on { "turn off" } else { "turn on" }, "", Act::Pick(TURN)));
        rows.push(ctx::item("reset", "double-click", Act::Pick(RESET)));
        rows.push(ctx::item("remove", "delete", Act::Delete));
        self.grid.band = Some((id, i));
        Some((rows, Target::Band(id, Ok(i))))
    }

    /// Does what that menu says.
    pub fn band_act(&mut self, act: Act, id: ModuleId, at: Result<usize, (f32, f32)>) {
        let i = match at {
            Ok(i) => i,
            Err((hz, db)) => return self.add_band(id, hz, db),
        };
        let doc = self.history.doc();
        let Some(m) = doc.modules.get(&id).filter(|m| peq::has(m, i)) else { return };
        let (off, on) = peq::OFF_ON;
        match act {
            Act::Pick(TURN) => {
                let key = peq::key(i, peq::ON);
                let is = m.params.get(key).is_some_and(|v| *v >= on);
                self.edit(if is { "eq band off" } else { "eq band on" }, vec![set(id, key, if is { off } else { on })]);
            }
            Act::Pick(RESET) => {
                // one a macro drives stays where the macro has it
                let q = peq::key(i, peq::Q);
                let back = [(peq::key(i, peq::GAIN), 0.0), (q, peq::first_q(peq::shape(m, i)))];
                let free = |k: &str| sat_modules::macros::bound(doc, id, k).is_none();
                let ops = back.into_iter().filter(|(k, _)| free(k)).map(|(k, v)| set(id, k, v)).collect();
                self.edit("reset eq band", ops);
            }
            Act::Pick(shape) => self.edit("eq band shape", vec![set(id, peq::key(i, peq::SHAPE), shape as f32)]),
            Act::Delete => {
                self.edit("remove eq band", peq::remove(doc, id, i));
                self.grid.band = None;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    fn app() -> (App, ModuleId) {
        let mut app = App::new(Document::new(1), Project::new(None, "eq".into(), 0), None, sat_disk::Pool::new());
        app.add_track_with(TrackKind::Track, None, |_, _| Vec::new());
        let zone =
            *app.history.doc().tracks.values().find(|t| t.kind == TrackKind::Track).unwrap().fx_zones.front().unwrap();
        let (id, ops) = fx::insert(app.history.doc(), zone, fx::PEQ);
        app.edit("eq", ops);
        app.show_grid(zone);
        app.lay_out(1800.0, 1100.0);
        (app, id)
    }

    /// Where on screen `hz` and `db` are on the curve of `id`.
    fn on(app: &App, id: ModuleId, hz: f64, db: f64) -> Point {
        let l = app.grid_layout.as_ref().unwrap();
        let r = l.card(id).unwrap().face.iter().find(|k| k.ctl == Ctl::Graph(Graph::Peq)).unwrap().rect;
        l.to_view(Point::new(visual::hz_x(r, hz), eq::db_y(r, db)))
    }

    fn drag(app: &mut App, from: Point, to: Point) {
        app.cursor = from;
        app.last_click = None;
        app.press();
        app.cursor = to;
        app.grid_drag_to();
        if let Some(d) = app.grid_drag.take() {
            app.end_grid_drag(d);
        }
        app.lay_out(1800.0, 1100.0);
    }

    fn get(app: &App, id: ModuleId, key: &str) -> f32 {
        app.history.doc().modules[&id].params[key]
    }

    #[test]
    fn points_are_dragged_added_turned_off_and_removed() {
        let (mut app, id) = app();
        let near = |a: f32, b: f32, by: f32| assert!((a - b).abs() < by, "{a} not {b}");
        // the bell at 400 Hz, down and to the left
        let (a, b) = (on(&app, id, 400.0, 0.0), on(&app, id, 120.0, -9.0));
        drag(&mut app, a, b);
        near(get(&app, id, "b3.freq"), 120.0, 2.0);
        near(get(&app, id, "b3.gain"), -9.0, 0.2);
        assert_eq!(app.grid.band, Some((id, 2)));
        assert!(app.grid_layout.as_ref().unwrap().is_knob(id, "b3.gain"), "its knobs show");
        // with Alt its width
        app.mods = winit::keyboard::ModifiersState::ALT;
        let c = Point::new(b.x, b.y - 30.0);
        drag(&mut app, b, c);
        app.mods = Default::default();
        assert!(get(&app, id, "b3.q") > 1.5);
        near(get(&app, id, "b3.gain"), -9.0, 0.2);
        app.undo(false);
        near(get(&app, id, "b3.q"), 1.0, 1e-6);
        // a double click on the curve adds one there
        app.cursor = on(&app, id, 900.0, 6.0);
        app.last_click = None;
        app.press();
        assert!(app.grid_drag.take().is_none(), "nothing to drag there");
        app.press();
        app.lay_out(1800.0, 1100.0);
        assert_eq!(app.grid.band, Some((id, 5)));
        near(get(&app, id, "b6.freq"), 900.0, 10.0);
        near(get(&app, id, "b6.gain"), 6.0, 0.2);
        // its menu: a notch, and off
        let (rows, target) = app.band_menu(app.cursor).unwrap();
        assert!(rows.len() > 8 && matches!(target, Target::Band(m, Ok(5)) if m == id));
        app.band_act(Act::Pick(5), id, Ok(5));
        app.band_act(Act::Pick(TURN), id, Ok(5));
        assert_eq!((get(&app, id, "b6.shape"), get(&app, id, "b6.on")), (5.0, 1.0));
        // delete takes the band, then the eq
        assert!(app.remove_band());
        assert!(!peq::has(&app.history.doc().modules[&id], 5));
        assert!(!app.remove_band());
        assert!(app.history.doc().modules.contains_key(&id));
    }
}
