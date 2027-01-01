//! Blocks in the module rows of the arrangement: selecting, drawing,
//! dragging and the keys for them.

use sat_doc::sat_time::Ticks;
use sat_doc::*;
use sat_ui::arrange::{ArrangeLayout, Hit};
use sat_ui::blockrow::{self, BlockAt, Edited};
use sat_ui::context::{self as ctx, Act};
use sat_ui::shell::MainView;
use vello::kurbo::Point;
use winit::keyboard::{Key, NamedKey};

use crate::{App, Target};

/// Hands on a block. Every move starts again from the song as it was.
#[derive(Debug, Clone)]
pub struct BlockDrag {
    what: What,
    press: Point,
    from: Document,
    moved: bool,
}

#[derive(Debug, Clone)]
enum What {
    /// A new block of a module, from a tick on.
    Draw(ModuleId, Ticks),
    /// The selected blocks, by the one held.
    Move { items: Vec<BlockAt>, held: BlockAt, copy: bool, add: bool },
    /// An edge of a block (the right one?).
    Trim(BlockAt, bool),
}

impl App {
    /// Nothing selected in the module rows.
    pub fn clear_blocks(&mut self) {
        self.arrange.blocks.clear();
        self.arrange.block_point = None;
    }

    /// A press in a module's row.
    pub fn press_blocks(&mut self, hit: Hit, double: bool) {
        self.arrange.selection.clear();
        self.arrange.time_sel = None;
        self.arrange.selected_section = None;
        self.track_focus = false;
        let add = self.mods.shift_key() || self.mods.control_key() || self.mods.super_key();
        let what = match hit {
            Hit::RowRemove(m) => {
                let ops = blockrow::toggle(self.history.doc(), m);
                self.clear_blocks();
                return self.edit("always on", ops);
            }
            Hit::Block(at) => {
                self.arrange.block_point = None;
                self.select_clip(at.clip);
                let i = self.arrange.blocks.iter().position(|b| b.same(&at));
                match i {
                    Some(i) if add => {
                        self.arrange.blocks.remove(i);
                        return;
                    }
                    Some(_) => {}
                    None => {
                        // blocks are dragged within one track
                        let track = self.row_track(at.module);
                        let other = self.arrange.blocks.first().is_some_and(|b| self.row_track(b.module) != track);
                        if !add || other {
                            self.arrange.blocks.clear();
                        }
                        self.arrange.blocks.push(at);
                    }
                }
                if double && !add {
                    return self.open_block(at.module);
                }
                What::Move { items: self.arrange.blocks.clone(), held: at, copy: self.mods.alt_key(), add }
            }
            Hit::BlockEdge { at, right } => {
                self.arrange.block_point = None;
                self.select_clip(at.clip);
                self.arrange.blocks = vec![at];
                What::Trim(at, right)
            }
            Hit::BlockRow(m, at) => {
                self.clear_blocks();
                let doc = self.history.doc();
                if double {
                    let Some((a, z)) = blockrow::gap_at(doc, m, at) else { return };
                    let e = blockrow::draw_ops(doc, doc, m, a, z);
                    return self.edit_blocks("draw block", e);
                }
                if let Some(t) = self.row_track(m) {
                    self.focus_track(t);
                }
                self.arrange.block_point = Some((m, self.snap_tick(at)));
                What::Draw(m, sat_ui::song::snap_floor(self.history.doc(), at.max(Ticks::ZERO), self.arrange.snap))
            }
            _ => return,
        };
        self.history.begin_gesture(match &what {
            What::Draw(..) => "draw block",
            What::Move { copy: true, .. } => "copy block",
            What::Move { .. } => "move block",
            What::Trim(..) => "trim block",
        });
        let from = self.history.doc().clone();
        self.block_drag = Some(BlockDrag { what, press: self.cursor, from, moved: false });
    }

    fn row_track(&self, m: ModuleId) -> Option<TrackId> {
        let doc = self.history.doc();
        doc.modules.get(&m).and_then(|m| doc.zones.get(&m.zone)).map(|z| z.track)
    }

    fn edit_blocks(&mut self, label: &str, (ops, made): Edited) {
        if !ops.is_empty() {
            self.edit(label, ops);
        }
        self.arrange.blocks = made;
    }

    /// Opens what a block's module is set with: its editor, or its card in
    /// the patch.
    fn open_block(&mut self, m: ModuleId) {
        let doc = self.history.doc();
        let clip = self.arrange.selected_clip;
        if clip.is_some_and(|c| sat_modules::editing_sources(doc, c).iter().any(|(x, _)| *x == m)) {
            self.show_source(m);
            return self.open_editor();
        }
        let zone = doc.modules.get(&m).and_then(|m| doc.zones.get(&m.zone)).map(|z| (z.track, z.kind));
        if let Some((t, kind)) = zone {
            self.open_grid(Some(t), kind);
            self.grid.selected = Some(m);
        }
    }

    /// The pointer moved with a block held.
    pub fn block_drag_to(&mut self) {
        let (Some(mut d), Some(l)) = (self.block_drag.clone(), self.layout.as_ref()) else { return };
        if !d.moved && (self.cursor - d.press).hypot() < 3.0 {
            return;
        }
        d.moved = true;
        let delta = l.tick_at(self.cursor.x).0 - l.tick_at(d.press.x).0;
        // alt leaves the grid (at the press it already chose a copy)
        let copying = matches!(d.what, What::Move { copy: true, .. });
        let snap = if self.mods.alt_key() && !copying { None } else { self.arrange.snap };
        let now = self.history.doc();
        let edited = match &d.what {
            What::Draw(m, a) => {
                let at = l.tick_at(self.cursor.x).max(Ticks::ZERO);
                let (lo, hi) = (at.min(*a), at.max(*a));
                let step = sat_ui::song::snap_len(now, lo, snap);
                let lo = sat_ui::song::snap_floor(now, lo, snap);
                let hi = sat_ui::song::snap_floor(now, hi, snap);
                let z = if at >= *a { hi + step } else { hi };
                Some(blockrow::draw_ops(&d.from, now, *m, lo, z.max(lo + step)))
            }
            What::Move { items, held, copy, .. } => held.span(&d.from).and_then(|(a, _)| {
                let to = sat_ui::song::snap_round(now, Ticks(a.0 + delta), snap);
                blockrow::move_ops(&d.from, now, items, to.0 - a.0, *copy)
            }),
            What::Trim(at, right) => blockrow::trim_ops(&d.from, now, at, *right, delta, snap),
        };
        if let Some(e) = edited {
            self.arrange.block_point = None;
            self.edit_blocks("block", e);
        }
        self.block_drag = Some(d);
    }

    /// The block was let go. A click in an empty stretch leaves the mark
    /// for a paste (and the playhead, when stopped).
    pub fn end_block_drag(&mut self) {
        let Some(d) = self.block_drag.take() else { return };
        self.history.end_gesture();
        if d.moved {
            return;
        }
        match d.what {
            What::Draw(..) => {
                if let Some((_, t)) = self.arrange.block_point.filter(|_| !self.playback.playing) {
                    self.playback.locate(t);
                }
            }
            What::Move { held, add: false, .. } => self.arrange.blocks = vec![held],
            _ => {}
        }
    }

    /// Keys for the selected blocks; whether `key` was one.
    pub fn block_key(&mut self, key: &Key) -> bool {
        if self.panel_focus || self.view != MainView::Arrange || self.block_drag.is_some() {
            return false;
        }
        let doc = self.history.doc().clone();
        self.arrange.blocks.retain(|b| b.block(&doc).is_some());
        let sel = self.arrange.blocks.clone();
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let ch = |c: &str| matches!(key, Key::Character(k) if ctrl && k.eq_ignore_ascii_case(c));
        let at = self.arrange.block_point.map(|(_, t)| t);
        if ch("v") && !self.block_clipboard.is_empty() && (at.is_some() || !sel.is_empty()) {
            let e = self.block_clipboard.paste(&doc, at.unwrap_or(self.playback.playhead()));
            self.arrange.block_point = None;
            self.edit_blocks("paste block", e);
            return true;
        }
        if matches!(key, Key::Named(NamedKey::Escape)) && (at.is_some() || !sel.is_empty()) {
            self.clear_blocks();
            return true;
        }
        if sel.is_empty() {
            return false;
        }
        let spans: Vec<(Ticks, Ticks)> = sel.iter().filter_map(|b| b.span(&doc)).collect();
        let first = spans.iter().map(|s| s.0).min().unwrap_or(Ticks::ZERO);
        let last = spans.iter().map(|s| s.1).max().unwrap_or(Ticks::ZERO);
        match key {
            Key::Named(NamedKey::Delete | NamedKey::Backspace) => {
                self.edit_blocks("delete block", (blockrow::remove_ops(&doc, &sel), Vec::new()));
            }
            _ if ch("c") => self.block_clipboard = blockrow::BlockClipboard::of(&doc, &sel),
            _ if ch("x") => {
                self.block_clipboard = blockrow::BlockClipboard::of(&doc, &sel);
                self.edit_blocks("cut block", (blockrow::remove_ops(&doc, &sel), Vec::new()));
            }
            _ if ch("d") && !self.mods.shift_key() => {
                if let Some(e) = blockrow::move_ops(&doc, &doc, &sel, (last - first).0, true) {
                    self.edit_blocks("duplicate block", e);
                }
            }
            _ if ch("e") => {
                let (ops, made) = blockrow::split_ops(&doc, &sel, self.playback.playhead());
                if !ops.is_empty() {
                    self.edit_blocks("split block", (ops, made));
                }
            }
            _ if ch("l") => {
                let range = LoopRange { start: first, end: last, enabled: true };
                self.edit("loop to selection", vec![Op::SetLoop { range }]);
            }
            Key::Named(k @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) if !self.mods.alt_key() => {
                let step = sat_ui::song::snap_len(&doc, first, self.arrange.snap).0;
                let d = if *k == NamedKey::ArrowLeft { -step } else { step };
                if let Some(e) = blockrow::move_ops(&doc, &doc, &sel, d, false) {
                    self.edit_blocks("nudge block", e);
                }
            }
            _ => return false,
        }
        true
    }

    /// The menu for a right-click in a module's row.
    pub fn block_menu(&mut self, hit: Hit, l: &ArrangeLayout) -> Option<(Vec<ctx::Row>, Target)> {
        let doc = self.history.doc().clone();
        let can = |on: bool, label: &str, hint: &'static str, act| {
            if on { ctx::item(label, hint, act) } else { ctx::off(label, hint) }
        };
        let paste = can(!self.block_clipboard.is_empty(), "paste", "ctrl v", Act::Paste);
        let close = |m| {
            let hint = if blockrow::can_close(&doc, m) { "" } else { "one of several" };
            can(blockrow::can_close(&doc, m), "always on, no row", hint, Act::Pick(1))
        };
        self.arrange.selection.clear();
        self.arrange.time_sel = None;
        Some(match hit {
            Hit::Block(at) | Hit::BlockEdge { at, .. } => {
                if !self.arrange.blocks.iter().any(|b| b.same(&at)) {
                    self.arrange.blocks = vec![at];
                }
                self.arrange.block_point = None;
                self.select_clip(at.clip);
                let rows = vec![
                    ctx::item("split at playhead", "ctrl e", Act::Split),
                    ctx::item("duplicate", "ctrl d", Act::Duplicate),
                    ctx::item("loop selection", "ctrl l", Act::LoopSelection),
                    ctx::Row::Line,
                    ctx::item("copy", "ctrl c", Act::Copy),
                    ctx::item("cut", "ctrl x", Act::Cut),
                    paste,
                    ctx::item("delete", "del", Act::Delete),
                    ctx::Row::Line,
                    close(at.module),
                ];
                (rows, Target::BlockRow(at.module, at.origin + at.start))
            }
            Hit::BlockRow(m, t) => {
                self.arrange.blocks.clear();
                self.arrange.block_point = Some((m, self.snap_tick(t)));
                let gap = blockrow::gap_at(&doc, m, t).is_some();
                let rows = vec![can(gap, "block here", "double-click", Act::Pick(0)), paste, ctx::Row::Line, close(m)];
                (rows, Target::BlockRow(m, t))
            }
            _ => {
                let sat_ui::arrange::RowKind::Module(m) = l.row_at(self.cursor.y)?.kind else { return None };
                (vec![close(m)], Target::BlockRow(m, Ticks::ZERO))
            }
        })
    }

    /// An act of [`Self::block_menu`] on the row of `m`: 0 fills the gap at
    /// `t`, 1 takes the row away.
    pub fn block_act(&mut self, n: u16, m: ModuleId, t: Ticks) {
        let doc = self.history.doc();
        if n == 1 {
            let ops = blockrow::toggle(doc, m);
            self.clear_blocks();
            return self.edit("always on", ops);
        }
        if let Some((a, z)) = blockrow::gap_at(doc, m, t) {
            let e = blockrow::draw_ops(doc, doc, m, a, z);
            self.edit_blocks("draw block", e);
        }
    }
}
