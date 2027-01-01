//! Setting the scale and groove modules: the keys and steps they draw, and
//! the card where a scale or groove is picked and edited. A module's keys and
//! steps change its own setting; one it shares is changed on that card.

use sat_doc::*;
use sat_modules::groove;
use sat_modules::shared::{self, Place, Sort, Uses};
use sat_ui::arrange::Rename;
use sat_ui::context::{self as ctx, Act};
use sat_ui::display;
use sat_ui::face::{self, Control, Ctl, Graph};
use sat_ui::pop::Pop;
use sat_ui::setting::{self, SettingHit};
use sat_ui::shell;
use vello::kurbo::{Point, Rect};

use super::{App, Axis, HandleAxis, PatchDrag, Target};

fn set(module: ModuleId, key: &str, value: f32) -> Op {
    Op::SetValue { target: ParamTarget::Module { module, param: key.into() }, value }
}

/// The written notes `clip` plays, for a groove to be taken from.
fn written(doc: &Document, clip: ClipId) -> Option<(String, Vec<Note>)> {
    let c = doc.clips.get(&clip)?;
    let notes = sat_modules::clip_sources(doc, clip)
        .into_iter()
        .flat_map(|s| sat_modules::chain(doc, s))
        .filter(|m| doc.modules.get(m).is_some_and(|m| m.kind == sat_modules::PIANO_ROLL))
        .find_map(|m| doc.pattern(m, clip).filter(|p| !p.notes.is_empty()))?;
    Some((c.name.clone(), notes.notes.iter().copied().collect()))
}

impl App {
    /// A press on a scale's keys or a groove's steps, `at` in the window;
    /// false on another display.
    pub fn press_shared_graph(
        &mut self,
        id: ModuleId,
        ctl: Ctl,
        rect: Rect,
        pt: Point,
        at: Point,
        double: bool,
    ) -> bool {
        match ctl {
            Ctl::Graph(Graph::Keys | Graph::Steps) if !self.has_own(id) => {
                self.open_pop(Pop::Setting(Place::Module(id)), at);
            }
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

    /// Does module `id` have its own scale or groove?
    fn has_own(&self, id: ModuleId) -> bool {
        let doc = self.history.doc();
        doc.modules.get(&id).and_then(|m| shared::uses(doc, m)) == Some(Uses::Custom)
    }

    /// A press on a groove module's groove: the list of them for its own,
    /// the card for one it shares.
    pub fn press_preset(&mut self, id: ModuleId, at: Point) {
        if self.has_own(id) {
            self.pick_groove(Place::Module(id), at)
        } else {
            self.open_pop(Pop::Setting(Place::Module(id)), at)
        }
    }

    /// Opens the menu of grooves for `place`.
    pub fn pick_groove(&mut self, place: Place, at: Point) {
        let doc = self.history.doc();
        let Some(now) = place.groove(doc).map(|g| g.name) else { return };
        let mut rows = picks(groove::names(), |_, n| n == now);
        if let Some((name, _)) = self.arrange.selected_clip.and_then(|c| written(doc, c)) {
            rows.push(ctx::Row::Line);
            rows.push(ctx::item(format!("take it from {name}"), "", Act::Pick(groove::names().count() as u16)));
        }
        self.open_list(rows, at, Target::Groove(place));
    }

    /// Row `n` of the groove menu: a ready-made groove, or the one the
    /// picked clip was played with.
    pub fn set_groove(&mut self, place: Place, n: usize) {
        let doc = self.history.doc();
        let ready = groove::names().nth(n).and_then(groove::named);
        let taken = || {
            let (name, notes) = written(doc, self.arrange.selected_clip?)?;
            groove::taken_from(&name, &notes)
        };
        if let Some(g) = ready.or_else(taken) {
            self.edit("groove", place.put_groove(doc, g));
        }
    }

    /// `pt` is on the button that opened the card of `place`, so that a
    /// press there only closes it.
    pub fn on_setting_button(&self, place: Place, pt: Point) -> bool {
        match place {
            Place::Shared(sort, _) => self.shell.is_some_and(|sl| {
                shell::song_settings(sl.topbar, self.history.doc()).iter().any(|(s, r)| *s == sort && r.contains(pt))
            }),
            Place::Module(id) => self.roll_geom.as_ref().is_some_and(|g| g.module == Some(id) && g.scale.contains(pt)),
        }
    }

    /// A press on the card of `place`.
    pub fn press_setting(&mut self, place: Place, hit: SettingHit, pt: Point, double: bool) {
        // a press ends typing a name
        self.commit_rename();
        let doc = self.history.doc();
        let Some((sort, uses)) = place.at(doc) else { return };
        match hit {
            SettingHit::Pick(Uses::Named(n)) if double => self.start_rename(Rename::Setting(sort, n)),
            SettingHit::Pick(u) if u == uses => {}
            SettingHit::Pick(u) => match place {
                Place::Module(id) => {
                    let Some(key) = shared::uses_key(&doc.modules[&id].kind) else { return };
                    self.edit(&format!("use {}", shared::name_of(doc, sort, u)), vec![set(id, key, u.value())]);
                }
                Place::Shared(..) => self.turn_card(Place::Shared(sort, u)),
            },
            SettingHit::Remove(n) => {
                self.edit("remove setting", shared::remove(doc, sort, n));
                if place == Place::Shared(sort, Uses::Named(n)) {
                    self.turn_card(Place::Shared(sort, Uses::Song));
                }
            }
            SettingHit::Add => {
                let new = match place {
                    Place::Module(id) => shared::save(doc, &doc.modules[&id]),
                    Place::Shared(..) => shared::add(doc, sort, uses).map(|(n, op)| (n, vec![op])),
                };
                let Some((n, ops)) = new else { return };
                self.edit("save setting", ops);
                if matches!(place, Place::Shared(..)) {
                    self.turn_card(Place::Shared(sort, Uses::Named(n)));
                }
                self.start_rename(Rename::Setting(sort, n));
            }
            SettingHit::Key(root) => {
                if let Some(key) = place.key(doc) {
                    self.edit("scale root", place.put_key(doc, Key { root, ..key }));
                }
            }
            SettingHit::Step(i) => {
                let Some(r) = self.pop_layout.as_ref().and_then(|l| l.setting.as_ref()).map(|s| s.graph) else {
                    return;
                };
                if double {
                    if let Some(g) = place.groove(doc) {
                        self.edit("groove step", place.put_groove(doc, setting::step_moved(&g, r, i, pt, true)));
                    }
                    return;
                }
                self.history.begin_gesture("groove step");
                self.groove_drag = Some((place, i, r));
                self.drag_setting_step();
            }
            SettingHit::Root | SettingHit::Name => {
                let Some(l) = self.pop_layout.as_ref().and_then(|l| l.setting.as_ref()) else { return };
                let r = if hit == SettingHit::Root { l.root.unwrap_or(l.name) } else { l.name };
                let at = Point::new(r.x0, r.y1 + 2.0);
                if sort == Sort::Groove {
                    return self.pick_groove(place, at);
                }
                let Some(key) = place.key(doc) else { return };
                if hit == SettingHit::Root {
                    let rows = picks(shared::ROOTS.iter().copied(), |i, _| i == key.root as usize);
                    self.open_list(rows, at, Target::ScaleRoot(place));
                } else {
                    // a chord builder has scales of seven notes only
                    let chords = matches!(place, Place::Module(id) if uses == Uses::Custom
                        && doc.modules[&id].kind == sat_modules::chords::CHORD_BUILDER);
                    let rows = shared::NAMES.iter().enumerate();
                    let rows = rows.filter(|(i, _)| !chords || sat_modules::chords::SCALES.iter().any(|s| s.1 == *i));
                    let rows = rows.map(|(i, n)| pick(i, n, i == key.scale as usize)).collect();
                    self.open_list(rows, at, Target::ScaleName(place));
                }
            }
        }
    }

    /// The open card shows `place` instead, where it is.
    fn turn_card(&mut self, place: Place) {
        if let Some(p) = &mut self.pop {
            p.what = Pop::Setting(place);
        }
    }

    /// Moves the groove step held on a card under the pointer.
    pub fn drag_setting_step(&mut self) {
        let Some((place, i, r)) = self.groove_drag else { return };
        let doc = self.history.doc();
        let Some(g) = place.groove(doc) else { return };
        let new = setting::step_moved(&g, r, i, self.cursor, false);
        if new != g {
            self.edit("groove step", place.put_groove(doc, new));
        }
    }
}

/// Row `i` of a menu, ticked when it is the one in use.
fn pick(i: usize, name: &str, on: bool) -> ctx::Row {
    let label = if on { format!("{name}  \u{2713}") } else { name.to_string() };
    ctx::item(label, "", Act::Pick(i as u16))
}

fn picks<'a>(names: impl Iterator<Item = &'a str>, on: impl Fn(usize, &str) -> bool) -> Vec<ctx::Row> {
    names.enumerate().map(|(i, n)| pick(i, n, on(i, n))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_roll_picks_the_songs_scale_and_saves_one_under_a_name() {
        let d = sat_ui::demo::demo();
        let drawn = d.doc.clips.values().find(|c| c.name == "first line").unwrap().id;
        let project = crate::project::Project::new(None, "setting test".into(), 0);
        let mut app = App::new(d.doc, project, Some(drawn), d.sounds);
        let song = Key { root: 9, scale: 2 };
        app.edit("song scale", vec![Op::SetKey { key: song }]);
        let (_, roll, notes, _) = app.roll_target().unwrap();
        assert_eq!(app.clip_key(), shared::CHROMATIC);
        let place = Place::Module(roll);
        app.open_pop(Pop::Setting(place), Point::ZERO);
        app.press_setting(place, SettingHit::Pick(Uses::Song), Point::ZERO, false);
        assert_eq!(app.clip_key(), song);
        // saved under a name, typed on the card
        app.press_setting(place, SettingHit::Add, Point::ZERO, false);
        let Some((Rename::Setting(Sort::Scale, n), text)) = &mut app.arrange.renaming else { panic!("no name typed") };
        let n = *n;
        *text = "chorus".into();
        // a key there changes the named one, not the song's
        app.press_setting(place, SettingHit::Key(4), Point::ZERO, false);
        assert_eq!(app.history.doc().scales[&n].name, "chorus");
        assert_eq!((app.clip_key().root, app.history.doc().key), (4, song));
        // the song's card removes it: the roll keeps the scale as its own
        let top = Place::Shared(Sort::Scale, Uses::Named(n));
        app.open_pop(Pop::Setting(top), Point::ZERO);
        app.press_setting(top, SettingHit::Remove(n), Point::ZERO, false);
        assert_eq!(app.pop.unwrap().what, Pop::Setting(Place::Shared(Sort::Scale, Uses::Song)));
        let doc = app.history.doc();
        assert_eq!(shared::uses(doc, &doc.modules[&roll]), Some(Uses::Custom));
        assert_eq!(app.clip_key().root, 4);
        assert_eq!(app.roll_target().unwrap().2, notes, "written notes stay");
    }

    #[test]
    fn in_key_draws_on_the_scale_and_turns_one_on_when_there_is_none() {
        let d = sat_ui::demo::demo();
        let drawn = d.doc.clips.values().find(|c| c.name == "first line").unwrap().id;
        let project = crate::project::Project::new(None, "in key test".into(), 0);
        let mut app = App::new(d.doc, project, Some(drawn), d.sounds);
        app.edit("song scale", vec![Op::SetKey { key: Key { root: 9, scale: 2 } }]);
        app.open_editor();
        app.lay_out(1600.0, 1000.0);
        let press = |app: &mut App, pt: Point| {
            app.cursor = pt;
            app.last_click = None;
            app.press();
            app.released();
            app.lay_out(1600.0, 1000.0);
        };
        let button = app.roll_geom.as_ref().unwrap().in_key.center();
        press(&mut app, button);
        assert!(app.roll.in_key);
        assert_eq!(app.clip_key(), Key { root: 9, scale: 2 }, "with no scale it takes the song's");
        // every note drawn is in the scale, whatever row is clicked
        let l = app.roll_geom.as_ref().unwrap().layout.clone();
        let before = app.roll_target().unwrap().2;
        for p in l.lo..l.lo + 12 {
            let mut now = app.roll_target().unwrap().2;
            let free = (0..400).map(|i| Point::new(l.grid.x0 + 3.0 + i as f64 * 3.0, l.y_of(p) + l.row_h() / 2.0));
            let g = app.roll_geom.clone().unwrap();
            let hits = |pt: &Point| matches!(g.hit(&now, *pt), sat_ui::piano_roll::RollHit::Grid { .. });
            let pt = free.into_iter().find(hits).expect("an empty place");
            press(&mut app, pt);
            now = app.roll_target().unwrap().2;
            let new: Vec<_> = now.iter().filter(|n| !before.contains(n)).collect();
            assert!(!new.is_empty());
            assert!(new.iter().all(|n| sat_ui::piano_roll::in_key(n.pitch, app.clip_key())), "{p}");
        }
    }
}
