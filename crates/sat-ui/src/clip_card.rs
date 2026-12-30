//! The card a clip shows while it is dragged.

use sat_doc::sat_time::PPQ;
use sat_doc::*;
use sat_theme::Theme;
use vello::kurbo::Rect;

use crate::paint::{Align, Painter, TextStyle};

/// Its width.
pub const CARD_W: f64 = 132.0;
/// Its height.
pub const CARD_H: f64 = 46.0;

/// Draws the card of `clip` at `r`.
pub fn draw_card(p: &mut Painter<'_>, th: &Theme, doc: &Document, clip: ClipId, r: Rect) {
    let c = &th.c;
    let Some(cl) = doc.clips.get(&clip) else { return };
    let col = th.track(cl.color.0);
    p.rrect(r, 1.0, col.mix(th.c.bg_surface, 0.16));
    p.clip(r, |p| {
        p.rect(Rect::new(r.x0, r.y0, r.x1, r.y0 + 16.0), col);
        p.text_fit(r.x0 + 6.0, r.y0 + 8.0, &cl.name, &TextStyle::sans(11.0, th.on_color).medium(), r.width() - 28.0);
        if sat_modules::live::clip_is_live(doc, clip) {
            crate::session::live_badge(p, th, r.x1 - 4.0, r.y0 + 8.0, true);
        }
        // a thumbnail of its notes, or its takes
        let body = Rect::new(r.x0 + 4.0, r.y0 + 19.0, r.x1 - 4.0, r.y1 - 13.0);
        if let Some(a) = &cl.audio {
            let label = format!("audio · {} take{}", a.takes.len(), if a.takes.len() == 1 { "" } else { "s" });
            p.text(body.x0 + 2.0, body.center().y, &label, &TextStyle::mono(10.0, col), Align::Left);
        } else if !sat_modules::clip_sources(doc, clip).is_empty() {
            let notes = sat_modules::clip_notes(doc, clip);
            if !notes.is_empty() {
                let (lo, hi) = notes.iter().fold((127u8, 0u8), |(a, b), n| (a.min(n.pitch), b.max(n.pitch)));
                let span = (hi - lo).max(6) as f64;
                let len = cl.length.0.max(1) as f64;
                for n in &notes {
                    let x0 = body.x0 + body.width() * n.start.0 as f64 / len;
                    let x1 = (body.x0 + body.width() * (n.start.0 + n.len.0) as f64 / len).max(x0 + 1.5);
                    let y = body.y1 - 2.0 - (n.pitch - lo) as f64 / span * (body.height() - 2.0);
                    p.rect(Rect::new(x0, y, x1.min(body.x1), y + 2.0), col.alpha(0.9));
                }
            }
        } else {
            p.text(body.x0 + 2.0, body.center().y, "not wired", &TextStyle::mono(10.0, c.text_secondary), Align::Left);
        }
        // (a tenth of a bar will do)
        let bars = (cl.length.0 as f64 / (PPQ * 4) as f64 * 10.0).round() / 10.0;
        p.text(r.x1 - 6.0, r.y1 - 7.0, &format!("{bars}b"), &TextStyle::mono(9.5, c.text_secondary), Align::Right);
    });
    p.rrect_stroke(r.inset(-0.5), 1.0, 1.0, col.alpha(0.6));
    p.rrect_stroke(r.inset(1.0), 5.0, 2.0, c.accent_primary);
}
