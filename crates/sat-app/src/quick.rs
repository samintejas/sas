//! What the quick-tweak panel does: its cards' knobs, titles and switches,
//! the notes typed in it, and its menus.

use sat_modules::fx;
use sat_ui::quick::{self, CardId, MacroRef, QuickHit, Typing};

use super::*;

/// A drag that starts in the panel (its knobs drag like any other).
#[derive(Debug, Clone, Copy)]
pub(super) enum QuickDrag {
    /// A card by its title, from where.
    Card(CardId, Point),
    /// An end of a macro's range over one knob.
    Range { mac: MacroRef, bind: usize, hi: bool, bar: (f64, f64) },
}

/// What the + adds, in the order of its menu.
const ADDS: [&str; 4] = [fx::SCOPE, fx::SPECTRUM, fx::HISTORY, fx::NOTES];

impl App {
    pub(super) fn press_quick(&mut self, pt: Point, double: bool) {
        let Some(l) = self.quick_layout.clone() else { return };
        let Some(t) = l.track else { return };
        let hit = l.hit(pt);
        if !matches!((hit, &self.quick.typing), (QuickHit::Notes(m), Some(x)) if x.module == m) {
            self.end_typing();
        }
        match hit {
            QuickHit::Title(id) if double => {
                self.quick.large = None;
                self.fold_card(t, id);
            }
            QuickHit::Title(id) => self.quick_drag = Some(QuickDrag::Card(id, pt)),
            QuickHit::Large(id) => {
                let now = (t, id);
                self.quick.large = (self.quick.large != Some(now)).then_some(now);
            }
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

    fn fold_card(&mut self, t: TrackId, id: CardId) {
        if !self.quick.folded.remove(&(t, id)) {
            self.quick.folded.insert((t, id));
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
        match self.quick_drag {
            Some(QuickDrag::Card(id, from)) => {
                if (self.cursor - from).hypot() > 4.0 && self.quick.large.is_none() {
                    self.quick.drag = Some((id, self.cursor.x));
                }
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
            Some(QuickDrag::Range { .. }) => self.history.end_gesture(),
            Some(QuickDrag::Card(..)) => {
                let Some((id, x)) = self.quick.drag.take() else { return };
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

    /// The menu of what was right-clicked in the panel.
    pub(super) fn quick_menu(&self, pt: Point) -> Option<(Vec<ctx::Row>, Target)> {
        let l = self.quick_layout.as_ref().filter(|_| self.panel == PanelView::Quick)?;
        let t = l.track?;
        match l.hit(pt) {
            QuickHit::Knob(m) => Some((vec![ctx::item("clear macro", "", Act::Delete)], Target::QuickMacro(m))),
            QuickHit::Title(id) | QuickHit::Card(id) => {
                let folded = self.quick.folded.contains(&(t, id));
                let mut rows =
                    vec![ctx::item(if folded { "unfold" } else { "fold" }, "double-click", Act::ToggleGroup)];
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
