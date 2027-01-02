//! What the quick-tweak panel does: its cards' knobs, titles and switches,
//! the notes typed in it, and its menus.

use sat_modules::{compare, fx};
use sat_ui::quick::{self, CardId, MacroRef, QuickHit, Typing};

use super::*;

/// A drag that starts in the panel (its knobs drag like any other).
#[derive(Debug, Clone)]
pub(super) enum QuickDrag {
    /// A card by its title, from where.
    Card(CardId, Point),
    /// A card by its right edge: where that was taken hold of, and how wide
    /// the card was.
    Width(CardId, f64, f64),
    /// The handle that scrolls: where it was taken hold of, and how far
    /// the cards were scrolled.
    Scroll(f64, f64),
    /// An end of a macro's range over one knob.
    Range { mac: MacroRef, bind: usize, hi: bool, bar: (f64, f64) },
    /// A point of an eq's curve over a spectrum: from where, and what it
    /// turns across and up.
    Band { from: Point, x: Option<HandleAxis>, y: Option<HandleAxis> },
}

/// What the + adds, in the order of its menu.
const ADDS: [&str; 6] = [fx::SCOPE, fx::SPECTRUM, fx::HISTORY, fx::STEREO, fx::TUNER, fx::NOTES];

impl App {
    pub(super) fn press_quick(&mut self, pt: Point, double: bool) {
        let Some(l) = self.quick_layout.clone() else { return };
        let Some(t) = l.track else { return };
        let hit = l.hit(pt);
        if !matches!((hit, &self.quick.typing), (QuickHit::Notes(m), Some(x)) if x.module == m) {
            self.end_typing();
        }
        if !matches!(hit, QuickHit::Curve(..)) {
            self.grid.band = None;
        }
        match hit {
            QuickHit::Curve(eq, rect) => self.press_curve(eq, rect, pt, double),
            QuickHit::Eq(m) => self.press_eq_switch(m),
            QuickHit::Fold(id) => self.fold_card(t, id),
            QuickHit::Edge(id) if double => {
                // as wide as suits it again
                let mut sizes = self.history.doc().tracks[&t].panel_sizes.clone();
                if sizes.remove(&id).is_some() {
                    self.edit("size card", vec![Op::SetPanelSizes { track: t, sizes }]);
                }
            }
            QuickHit::Edge(id) => {
                let Some(c) = l.cards.iter().find(|c| c.id == id) else { return };
                self.history.begin_gesture("size card");
                self.quick_drag = Some(QuickDrag::Width(id, pt.x, c.rect.width()));
            }
            QuickHit::Bar => self.quick_drag = Some(QuickDrag::Scroll(pt.x, self.quick.scroll)),
            QuickHit::Title(id) => self.quick_drag = Some(QuickDrag::Card(id, pt)),
            QuickHit::Large(id) => {
                let now = (t, id);
                self.quick.large = (self.quick.large != Some(now)).then_some(now);
            }
            QuickHit::Look(m, part) => {
                let bars = self.quick_layout.iter().flat_map(|l| &l.cards).filter(|c| c.id == Some(m));
                let at = bars.flat_map(|c| &c.look).flat_map(|b| &b.parts).find(|(p, _)| *p == part).map(|(_, r)| *r);
                self.press_look(Some(m), part, at.unwrap_or_default());
            }
            QuickHit::More(m) => {
                let doc = self.history.doc();
                let rows: Vec<ctx::Row> = compare::others(doc, m)
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| ctx::item(doc.tracks[&t].name.clone(), "", Act::Pick(i as u16)))
                    .collect();
                if rows.is_empty() {
                    return self.say("every track is in there already".into());
                }
                self.open_menu(rows, Target::QuickMore(m), pt);
            }
            QuickHit::Input(m, slot) => {
                let now = self.history.doc().modules.get(&m).and_then(compare::focus);
                let front = if now == Some(slot) { -1.0 } else { slot as f32 };
                self.set_compare(m, "signal in front", compare::FOCUS, front);
            }
            QuickHit::Faders(m) => {
                let on = self.history.doc().modules.get(&m).is_some_and(compare::at_faders);
                self.set_compare(m, "levels shown", compare::FADER, if on { 0.0 } else { 1.0 });
            }
            QuickHit::Unpin(m) => self.take_out(m),
            QuickHit::Power(m) => self.toggle_bypass(m),
            QuickHit::Knob(m) => {
                let target = ParamTarget::Macro { zone: m.zone, index: m.index };
                if self.learn && self.midi_map.is_none() {
                    self.clear_macro(m);
                } else {
                    self.begin_drag(target, Axis::Vertical { travel: KNOB_TRAVEL }, double);
                }
            }
            QuickHit::Learn => {
                self.learn = !self.learn;
                // the knobs to click are in the patch
                if self.learn && !matches!(self.view, MainView::Grid(_)) {
                    self.toggle_patch();
                }
            }
            QuickHit::Range(mac, bind, _) => {
                let Some(b) = l.cards.iter().flat_map(|c| &c.ranges).find(|b| b.mac == mac && b.bind == bind) else {
                    return;
                };
                let bar = (b.bar.x0, b.bar.width());
                let Some((lo, hi)) = self.range_of(mac, bind) else { return };
                // the nearer end, or past both the one that can move there
                let at = ((pt.x - bar.0) / bar.1) as f32;
                let (near, far) = ((at - lo).abs(), (at - hi).abs());
                let hi = if near == far { at > hi } else { far < near };
                self.history.begin_gesture("macro range");
                self.quick_drag = Some(QuickDrag::Range { mac, bind, hi, bar });
                self.quick_drag_to();
            }
            QuickHit::Notes(m) => {
                let Some(body) = l.cards.iter().find(|c| c.id == Some(m)).map(|c| c.body) else { return };
                let (text, was) = match self.quick.typing.take() {
                    Some(x) => (x.text, Some(x.at)),
                    None => (self.history.doc().modules.get(&m).map_or_else(String::new, |m| m.text.clone()), None),
                };
                let at = quick::caret_at(&mut self.fonts, &self.theme, &text, was, body, pt);
                self.quick.typing = Some(Typing { module: m, text, at });
            }
            QuickHit::Add => {
                let rows = ADDS
                    .iter()
                    .enumerate()
                    .map(|(i, k)| ctx::item(sat_modules::label_of(k), "", Act::Pick(i as u16)))
                    .collect();
                self.open_menu(rows, Target::QuickAdd(t), pt);
            }
            QuickHit::Card(_) | QuickHit::Nothing => {}
        }
    }

    fn set_compare(&mut self, module: ModuleId, what: &str, param: &str, value: f32) {
        let target = ParamTarget::Module { module, param: param.into() };
        self.edit(what, vec![Op::SetValue { target, value }]);
    }

    /// Shows or hides the curve of the eq that shapes spectrum `m`'s sound,
    /// and adds one where there is none.
    fn press_eq_switch(&mut self, m: ModuleId) {
        let doc = self.history.doc();
        let Some(on) = doc.modules.get(&m).map(compare::shows_eq) else { return };
        if compare::eq(doc, m).is_some() {
            return self.set_compare(m, "eq curve", compare::EQ, if on { 0.0 } else { 1.0 });
        }
        let Some((_, mut ops)) = compare::add_eq(doc, m) else {
            return self.say("no one track's sound to put an eq on here".into());
        };
        let target = ParamTarget::Module { module: m, param: compare::EQ.into() };
        ops.push(Op::SetValue { target, value: 1.0 });
        self.edit("add eq", ops);
    }

    /// Shows the `i`th of the other tracks in `m`'s picture too.
    fn compare_with(&mut self, m: ModuleId, i: usize) {
        let doc = self.history.doc();
        let Some(t) = compare::others(doc, m).get(i).copied() else { return };
        match compare::add(doc, m, t) {
            Some(ops) => self.edit("compare with a track", ops),
            None => self.say("no free input or bus for it".into()),
        }
    }

    fn fold_card(&mut self, t: TrackId, id: CardId) {
        let Some(tr) = self.history.doc().tracks.get(&t) else { return };
        let mut sizes = tr.panel_sizes.clone();
        let mut s = sizes.get(&id).copied().unwrap_or_default();
        s.folded = !s.folded;
        sizes.insert(id, s);
        self.quick.large = None;
        self.edit(if s.folded { "fold card" } else { "unfold card" }, vec![Op::SetPanelSizes { track: t, sizes }]);
    }

    /// Card `id` dragged to `w` wide: too narrow, it folds.
    fn size_card(&mut self, id: CardId, w: f64) {
        let Some(l) = &self.quick_layout else { return };
        let Some((t, tr)) = l.track.and_then(|t| Some((t, self.history.doc().tracks.get(&t)?))) else { return };
        let mut sizes = tr.panel_sizes.clone();
        // the others keep the width they have, or they would move the edge
        for c in l.cards.iter().filter(|c| c.id != id) {
            let s = sizes.entry(c.id).or_default();
            if !s.folded && s.width.is_none() {
                s.width = Some(c.rect.width() as f32);
            }
        }
        let s = sizes.entry(id).or_default();
        s.folded = w < quick::FOLD_BELOW;
        if !s.folded {
            s.width = Some(w.clamp(quick::MIN_W, quick::MAX_W) as f32);
        }
        if sizes != tr.panel_sizes {
            self.edit("size card", vec![Op::SetPanelSizes { track: t, sizes }]);
        }
    }

    /// Switches a module off, or on again.
    pub(super) fn toggle_bypass(&mut self, id: ModuleId) {
        let on = self.history.doc().modules.get(&id).is_some_and(fx::bypassed);
        let target = ParamTarget::Module { module: id, param: fx::BYPASS.into() };
        self.edit(
            if on { "enable" } else { "bypass" },
            vec![Op::SetValue { target, value: if on { 0.0 } else { 1.0 } }],
        );
    }

    fn clear_macro(&mut self, m: MacroRef) {
        self.edit("clear macro", vec![Op::SetMacroSlot { grid: m.zone, index: m.index, slot: None }]);
    }

    fn range_of(&self, m: MacroRef, bind: usize) -> Option<(f32, f32)> {
        let b = self.history.doc().zones.get(&m.zone)?.slots.get(&m.index)?.binds.get(bind)?;
        Some((b.lo, b.hi))
    }

    /// The pointer moved with something of the panel held.
    pub(super) fn quick_drag_to(&mut self) {
        match self.quick_drag.clone() {
            Some(QuickDrag::Band { from, x, y }) => self.drag_display(from, x, y, self.cursor),
            Some(QuickDrag::Card(id, from)) => {
                if (self.cursor - from).hypot() > 4.0 && self.quick.large.is_none() {
                    self.quick.drag = Some((id, self.cursor.x));
                }
            }
            Some(QuickDrag::Width(id, from, w)) => {
                if self.cursor.x != from {
                    self.size_card(id, w + self.cursor.x - from);
                }
            }
            Some(QuickDrag::Scroll(from, was)) => {
                let Some((l, b)) = self.quick_layout.as_ref().and_then(|l| Some((l, l.bar?))) else { return };
                let room = (l.add.x0 - l.body.x0 - b.width()).max(1.0);
                self.quick.scroll = (was + (self.cursor.x - from) * l.max_scroll / room).clamp(0.0, l.max_scroll);
            }
            Some(QuickDrag::Range { mac, bind, hi, bar }) => {
                let at = ((self.cursor.x - bar.0) / bar.1).clamp(0.0, 1.0) as f32;
                let doc = self.history.doc();
                let Some(mut slot) = doc.zones.get(&mac.zone).and_then(|z| z.slots.get(&mac.index)).cloned() else {
                    return;
                };
                let Some(b) = slot.binds.get_mut(bind) else { return };
                let end = if hi { &mut b.hi } else { &mut b.lo };
                if *end != at {
                    *end = at;
                    let op = Op::SetMacroSlot { grid: mac.zone, index: mac.index, slot: Some(slot) };
                    self.edit("macro range", vec![op]);
                }
            }
            None => {}
        }
    }

    /// Lets go of what was held.
    pub(super) fn end_quick_drag(&mut self) {
        match self.quick_drag.take() {
            Some(QuickDrag::Range { .. } | QuickDrag::Width(..) | QuickDrag::Band { .. }) => self.history.end_gesture(),
            Some(QuickDrag::Scroll(..)) => {}
            Some(QuickDrag::Card(pressed, _)) => {
                let Some((id, x)) = self.quick.drag.take() else {
                    // a click on a folded card opens it
                    let t = self.quick_layout.as_ref().and_then(|l| l.track);
                    let sizes = t.and_then(|t| Some((t, &self.history.doc().tracks.get(&t)?.panel_sizes)));
                    if let Some((t, s)) = sizes
                        && s.get(&pressed).is_some_and(|s| s.folded)
                    {
                        self.fold_card(t, pressed);
                    }
                    return;
                };
                if let Some(l) = &self.quick_layout
                    && let (Some(track), Some(order)) = (l.track, l.moved(id, x))
                {
                    self.edit("move card", vec![Op::SetPanel { track, order: order.into_iter().collect() }]);
                }
            }
            None => {}
        }
    }

    /// Adds a module of the + menu to `track`, at the end of its chain.
    pub(super) fn add_card(&mut self, track: TrackId, i: usize) {
        let doc = self.history.doc();
        let Some(kind) = ADDS.get(i) else { return };
        let Some(zone) = doc.tracks.get(&track).and_then(|t| t.fx_zones.front().copied()) else { return };
        let (id, ops) = fx::insert(doc, zone, kind);
        self.edit("add to the panel", ops);
        // it stands last: scroll it into view
        self.quick.scroll = f64::MAX;
        if *kind == fx::NOTES {
            self.quick.typing = Some(Typing { module: id, text: String::new(), at: 0 });
        }
    }

    /// The pointer is on the edge a card is sized by.
    pub(super) fn on_card_edge(&self) -> bool {
        self.panel == PanelView::Quick
            && self.palette.is_none()
            && self.quick_drag.is_none()
            && self.quick_layout.as_ref().is_some_and(|l| matches!(l.hit(self.cursor), QuickHit::Edge(_)))
    }

    /// The menu of what was right-clicked in the panel.
    pub(super) fn quick_menu(&mut self, pt: Point) -> Option<(Vec<ctx::Row>, Target)> {
        let l = self.quick_layout.as_ref().filter(|_| self.panel == PanelView::Quick)?;
        let t = l.track?;
        match l.hit(pt) {
            QuickHit::Knob(m) => Some((vec![ctx::item("clear macro", "", Act::Delete)], Target::QuickMacro(m))),
            QuickHit::Curve(eq, rect) => self.curve_menu(eq, rect, pt),
            QuickHit::Input(m, slot) => Some((vec![ctx::item("remove", "", Act::Delete)], Target::QuickInput(m, slot))),
            QuickHit::Title(id) | QuickHit::Card(id) => {
                let folded = self.history.doc().tracks.get(&t)?.panel_sizes.get(&id).is_some_and(|s| s.folded);
                let mut rows = vec![ctx::item(if folded { "unfold" } else { "fold" }, "", Act::ToggleGroup)];
                if id.is_some() {
                    rows.push(ctx::item("remove", "", Act::Delete));
                }
                Some((rows, Target::QuickCard(t, id)))
            }
            _ => None,
        }
    }

    /// A choice from [`App::quick_menu`].
    pub(super) fn quick_act(&mut self, act: Act, target: &Target) {
        match (act, target) {
            (Act::Pick(i), Target::QuickAdd(t)) => self.add_card(*t, i as usize),
            (Act::Pick(i), Target::QuickMore(m)) => self.compare_with(*m, i as usize),
            (Act::Delete, Target::QuickInput(m, slot)) => {
                self.edit("remove from the picture", compare::remove(self.history.doc(), *m, *slot));
            }
            (Act::Delete, Target::QuickMacro(m)) => self.clear_macro(*m),
            (Act::Delete, Target::QuickCard(_, Some(m))) => self.take_out(*m),
            (Act::ToggleGroup, Target::QuickCard(t, id)) => self.fold_card(*t, *id),
            _ => {}
        }
    }

    /// Removes a module that audio goes through and joins its ends up.
    fn take_out(&mut self, id: ModuleId) {
        let ops = fx::take_out(self.history.doc(), id);
        self.edit("remove from the panel", ops);
    }

    /// Keeps what was typed.
    pub(super) fn end_typing(&mut self) {
        let Some(x) = self.quick.typing.take() else { return };
        if self.history.doc().modules.get(&x.module).is_some_and(|m| m.text != x.text) {
            self.edit("write notes", vec![Op::SetModuleText { module: x.module, text: x.text }]);
        }
    }

    /// Keys while notes are typed.
    pub(super) fn typing_key(&mut self, key: &Key) -> bool {
        let Some(x) = self.quick.typing.as_mut() else { return false };
        let command = self.mods.control_key() || self.mods.super_key();
        match key {
            Key::Named(NamedKey::Escape) => self.end_typing(),
            Key::Named(NamedKey::Enter) => x.insert("\n"),
            Key::Named(NamedKey::Space) => x.insert(" "),
            Key::Named(NamedKey::Backspace) => x.delete(true),
            Key::Named(NamedKey::Delete) => x.delete(false),
            Key::Named(NamedKey::ArrowLeft) => x.step(false),
            Key::Named(NamedKey::ArrowRight) => x.step(true),
            Key::Named(NamedKey::Home) => x.at = x.text[..x.at].rfind('\n').map_or(0, |i| i + 1),
            Key::Named(NamedKey::End) => x.at = x.text[x.at..].find('\n').map_or(x.text.len(), |i| x.at + i),
            Key::Named(k @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) => {
                let card = self.quick_layout.as_ref().and_then(|l| l.cards.iter().find(|c| c.id == Some(x.module)));
                if let Some(body) = card.map(|c| c.body) {
                    let down = *k == NamedKey::ArrowDown;
                    x.at = quick::caret_line(&mut self.fonts, &self.theme, &x.text, x.at, body, down);
                }
            }
            // saving, undoing and the like still work, on what was typed
            Key::Character(_) if command => {
                self.end_typing();
                return false;
            }
            Key::Character(c) => x.insert(c),
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_ui::quick::QuickLayout;
    use vello::kurbo::Rect;

    fn lay(app: &mut App) -> QuickLayout {
        let l = QuickLayout::new(
            app.history.doc(),
            app.arrange.selected_track,
            &app.quick,
            Rect::new(0.0, 500.0, 900.0, 800.0),
        );
        app.quick_layout = Some(l.clone());
        l
    }

    #[test]
    fn cards_are_sized_folded_and_scrolled_with_the_mouse() {
        let d = sat_ui::demo::demo();
        let project = crate::project::Project::new(None, "cards".into(), 0);
        let mut app = App::new(d.doc, project, Some(d.selected), d.sounds);
        let t = app.arrange.selected_track.unwrap();
        app.add_card(t, 0);
        app.add_card(t, 1);
        app.add_card(t, 0);
        app.quick.scroll = 0.0;
        let was = lay(&mut app);
        let (id, r) = (was.cards[0].id, was.cards[0].rect);
        let drag = |app: &mut App, from: Point, to: &[f64]| {
            app.cursor = from;
            app.press_quick(from, false);
            for x in to {
                app.cursor = Point::new(*x, from.y);
                app.quick_drag_to();
                lay(app);
            }
            app.end_quick_drag();
            lay(app)
        };
        // wider by its edge, and the others keep their width
        let edge = Point::new(r.x1, r.y0 + 60.0);
        let l = drag(&mut app, edge, &[r.x1 + 20.0, r.x1 + 100.0]);
        assert_eq!(l.cards[0].rect.width(), r.width() + 100.0);
        assert_eq!(l.cards[1].rect.width(), was.cards[1].rect.width());
        // one undo takes the whole drag back
        app.history.undo();
        assert_eq!(lay(&mut app), was);
        // dragged very narrow it folds, and a click opens it
        let l = drag(&mut app, edge, &[r.x1 - 60.0, r.x0 + 30.0]);
        assert_eq!(l.cards[0].rect.width(), quick::FOLDED_W);
        let l = drag(&mut app, l.cards[0].rect.center(), &[]);
        assert!(l.cards[0].rect.width() >= quick::MIN_W && l.cards[0].id == id);
        // its arrow folds it too
        let l = drag(&mut app, l.cards[0].fold.unwrap().center(), &[]);
        assert_eq!(l.cards[0].rect.width(), quick::FOLDED_W);
        // the handle scrolls to the end
        let l = drag(&mut app, l.bar.unwrap().center(), &[5000.0]);
        assert!(app.quick.scroll > 0.0 && app.quick.scroll == l.max_scroll);
        assert_eq!(l.cards.last().unwrap().rect.x1.round(), l.add.x0.round());
    }

    #[test]
    fn another_track_goes_into_a_spectrum_and_out_again() {
        // (see the next one)
        let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(compare_and_back).unwrap();
        thread.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
    }

    fn compare_and_back() {
        let d = sat_ui::demo::demo();
        let project = crate::project::Project::new(None, "compare".into(), 0);
        let mut app = App::new(d.doc, project, Some(d.selected), d.sounds);
        app.playback.output = None;
        let t = app.arrange.selected_track.unwrap();
        app.add_card(t, 1);
        app.quick.scroll = 0.0;
        let spectrum = |app: &mut App| {
            let card = lay(app).cards.into_iter().find(|c| c.more.is_some()).unwrap();
            (card.id.unwrap(), card)
        };
        let (m, card) = spectrum(&mut app);
        assert!(card.names.is_none());
        assert_eq!(lay(&mut app).hit(card.more.unwrap().center()), QuickHit::More(m));
        let was = app.history.doc().modules.len();
        let other = compare::others(app.history.doc(), m)[0];
        app.quick_act(Act::Pick(0), &Target::QuickMore(m));
        let names = spectrum(&mut app).1.names.unwrap();
        assert_eq!(names.inputs[1].0.track, Some(other));
        // its name brings it to the front, and again lets it go
        let front = |app: &App| compare::focus(&app.history.doc().modules[&m]);
        for want in [Some(1), None] {
            app.press_quick(names.inputs[1].1.center(), false);
            assert_eq!(front(&app), want);
        }
        app.press_quick(names.faders.unwrap().center(), false);
        assert!(!compare::at_faders(&app.history.doc().modules[&m]));
        // taken out, its send and receive go too
        let (rows, target) = app.quick_menu(names.inputs[1].1.center()).unwrap();
        assert_eq!(rows.len(), 1);
        app.quick_act(Act::Delete, &target);
        assert!(spectrum(&mut app).1.names.is_none());
        assert_eq!(app.history.doc().modules.len(), was);
    }

    #[test]
    fn an_eq_is_shaped_over_the_spectrum() {
        // (see the next one)
        let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(shape_eq).unwrap();
        thread.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
    }

    fn shape_eq() {
        use sat_modules::peq;
        use sat_ui::{eq, visual};
        let d = sat_ui::demo::demo();
        let project = crate::project::Project::new(None, "eq".into(), 0);
        let mut app = App::new(d.doc, project, Some(d.selected), d.sounds);
        app.playback.output = None;
        let t = app.arrange.selected_track.unwrap();
        let zone = app.history.doc().tracks[&t].fx_zones[0];
        let was: Vec<_> = app.history.doc().modules_on(zone).filter(|m| m.kind == fx::PEQ).map(|m| m.id).collect();
        assert!(was.is_empty(), "the demo has an eq there now: pick another clip");
        app.add_card(t, 1);
        app.quick.scroll = 0.0;
        let card = |app: &mut App| lay(app).cards.into_iter().find(|c| c.eq.is_some()).unwrap();
        // its button adds one, then hides it and shows it again
        let c = card(&mut app);
        assert!(c.curve.is_none());
        for shows in [true, false, true] {
            app.press_quick(c.eq.unwrap().center(), false);
            assert_eq!(card(&mut app).curve.is_some(), shows);
        }
        let (id, r) = card(&mut app).curve.unwrap();
        let on = |hz: f64, db: f64| Point::new(visual::hz_x(r, hz), eq::db_y(r, db));
        let get = |app: &App, k: &str| app.history.doc().modules[&id].params[k];
        // a point is dragged there, and one undo takes it back
        let (from, to) = (on(400.0, 0.0), on(120.0, -9.0));
        app.cursor = from;
        app.press_quick(from, false);
        for at in [from.midpoint(to), to] {
            app.cursor = at;
            app.quick_drag_to();
        }
        app.end_quick_drag();
        assert!((get(&app, "b3.freq") - 120.0).abs() < 2.0 && (get(&app, "b3.gain") + 9.0).abs() < 0.2);
        app.undo(false);
        assert_eq!((get(&app, "b3.freq"), get(&app, "b3.gain")), (400.0, 0.0));
        // a double click adds a band and Delete takes it, and nothing else
        app.press_quick(on(900.0, 6.0), true);
        assert!((get(&app, "b6.gain") - 6.0).abs() < 0.2);
        assert!(app.quick_menu(on(900.0, 6.0)).unwrap().0.len() > 8);
        let clips = app.history.doc().clips.len();
        app.panel = PanelView::Quick;
        app.panel_focus = true;
        app.press_key(ModifiersState::empty(), Key::Named(NamedKey::Delete));
        assert!(!peq::has(&app.history.doc().modules[&id], 5));
        assert!(app.grid.band.is_none() && app.history.doc().clips.len() == clips);
    }

    #[test]
    fn a_scope_is_pinned_to_the_panel_and_taken_off() {
        // taking a module away needs more stack in a debug build than a test's thread has
        let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(pin_and_unpin).unwrap();
        thread.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
    }

    fn pin_and_unpin() {
        let d = sat_ui::demo::demo();
        let project = crate::project::Project::new(None, "scopes".into(), 0);
        let mut app = App::new(d.doc, project, Some(d.selected), d.sounds);
        app.playback.output = None;
        app.open_patch();
        app.lay_out(1400.0, 900.0);
        let track = app.arrange.selected_track.unwrap();
        let zone = app.history.doc().tracks[&track].instrument_zone.unwrap();
        let vco = app.history.doc().modules_on(zone).find(|m| m.kind == "vco").unwrap().id;
        let port = PortRef::new(vco, "out");
        let key = sat_modules::signals::port_key(&port);
        // the engine looks at nothing until a module is clicked
        assert!(app.playback.probes.get(key).is_none());
        app.grid.selected = Some(vco);
        app.lay_out(1400.0, 900.0);
        assert!(app.playback.probes.get(key).is_some());
        // its pin puts it in the panel, where it stays when the module is let go
        app.panel = PanelView::Mixer;
        let pin = app.grid_layout.as_ref().unwrap().tiles.iter().find(|t| t.port == port).unwrap().pin.center();
        app.cursor = pin;
        app.press_grid(pin, false);
        assert!(app.panel == PanelView::Quick && app.grid.selected == Some(vco));
        app.grid.selected = None;
        app.lay_out(1400.0, 900.0);
        assert!(app.playback.probes.get(key).is_some());
        // its settings are its own, and undone like any edit
        use sat_ui::signals::Part;
        let part = |app: &App, part: Part| {
            let mut all = app.quick_layout.iter().flat_map(|l| &l.cards).flat_map(|c| &c.look).flat_map(|b| &b.parts);
            all.find(|(p, _)| *p == part).unwrap().1.center()
        };
        let look = |app: &App| {
            let pin = sat_modules::signals::pinned(app.history.doc(), &port).unwrap();
            Look::of(&app.history.doc().modules[&pin])
        };
        app.press_quick(part(&app, Part::View), false);
        let Some((_, target)) = app.context.take() else { panic!("a list opens") };
        app.run_act(ctx::Act::Pick(1), target);
        assert_eq!((look(&app).view, app.grid.look.view), (1, 0));
        // frozen, its picture stays; it lets go when it is out of sight
        app.press_quick(part(&app, Part::Freeze), false);
        app.lay_out(1400.0, 900.0);
        assert_eq!(app.frozen, [key]);
        // its card's pin takes it off again, and the engine stops looking
        let l = app.quick_layout.clone().unwrap();
        let at = l.cards.iter().find_map(|c| c.unpin).unwrap().center();
        app.press_quick(at, false);
        app.cursor = Point::new(0.0, 0.0);
        app.lay_out(1400.0, 900.0);
        assert!(sat_modules::signals::pinned(app.history.doc(), &port).is_none());
        assert!(app.playback.probes.get(key).is_none() && app.frozen.is_empty());
    }
}
