//! The inspector's launch section: how the selected clip answers to the
//! clip launcher (its mode, how long launches wait, legato) and what plays
//! after it (its follow action).
//!
//! Layout is pure geometry ([`LaunchSection`]) so the app can hit-test
//! presses and tests can check it without a GPU.

use sat_doc::*;
use sat_theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::icons::{self, Icon};
use crate::macros::FOLDED_H;
use crate::paint::{Align, Painter, TextStyle};

/// Height of a line of controls, and of the controls in it.
const LINE_H: f64 = 30.0;
const CTL_H: f64 = 22.0;
/// Width of the captions left of the controls.
const LABEL_W: f64 = 46.0;

/// The section's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchSection {
    /// The clip it is about.
    pub clip: ClipId,
    /// Its card.
    pub rect: Rect,
    /// Its controls; none while folded.
    pub controls: Option<Controls>,
}

/// The controls of the open section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Controls {
    /// Trigger, gate, toggle, repeat.
    pub modes: [Rect; 4],
    /// The quantization dropdown.
    pub quant: Rect,
    /// The legato switch.
    pub legato: Rect,
    /// The follow action's switch.
    pub follow: Rect,
    /// The follow action's own controls, when it is on.
    pub then: Option<Then>,
}

/// A follow action's controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Then {
    /// Fewer loops or bars.
    pub less: Rect,
    /// How many.
    pub count: Rect,
    /// More loops or bars.
    pub more: Rect,
    /// Counted in loops of the clip, or in bars.
    pub units: [Rect; 2],
    /// The two actions' dropdowns.
    pub actions: [Rect; 2],
    /// How likely the first is: drag sideways.
    pub chance: Rect,
}

/// What a point is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LaunchHit {
    /// A launch mode.
    Mode(LaunchMode),
    /// The quantization dropdown.
    Quant,
    /// The legato switch.
    Legato,
    /// The follow action's switch.
    Follow,
    /// The loops or bars before it, one fewer or more.
    Count(i32),
    /// Counted in bars (or loops).
    Bars(bool),
    /// The first (0) or second action's dropdown.
    Action(usize),
    /// The chance bar.
    Chance,
}

/// The section's height for `clip`.
pub fn height(doc: &Document, clip: ClipId, folded: bool) -> f64 {
    let follow = doc.clips.get(&clip).is_some_and(|c| c.launch.follow.is_some());
    let lines = if follow { 6.0 } else { 3.0 };
    if folded { FOLDED_H } else { FOLDED_H + lines * LINE_H + 8.0 }
}

/// Lays the section out across `x0..x1` from `y0`.
pub fn layout(doc: &Document, clip: ClipId, folded: bool, x0: f64, x1: f64, y0: f64) -> LaunchSection {
    let rect = Rect::new(x0, y0, x1, y0 + height(doc, clip, folded));
    if folded {
        return LaunchSection { clip, rect, controls: None };
    }
    let (ix0, ix1) = (x0 + 12.0, x1 - 12.0);
    let line = |i: usize| y0 + FOLDED_H + i as f64 * LINE_H;
    let at = |i: usize, a: f64, b: f64| Rect::new(a, line(i), b, line(i) + CTL_H);
    // `n` equal parts of `a..b` with small gaps
    let part = |i: usize, a: f64, b: f64, k: usize, n: usize| {
        let w = (b - a + 2.0) / n as f64;
        at(i, a + k as f64 * w, a + (k + 1) as f64 * w - 2.0)
    };
    let legato = at(1, ix1 - 62.0, ix1);
    let cx = ix0 + LABEL_W;
    let then = doc.clips.get(&clip).and_then(|c| c.launch.follow).map(|_| Then {
        less: at(3, cx, cx + 22.0),
        count: at(3, cx + 22.0, cx + 50.0),
        more: at(3, cx + 50.0, cx + 72.0),
        units: [part(3, cx + 80.0, ix1, 0, 2), part(3, cx + 80.0, ix1, 1, 2)],
        actions: [part(4, ix0, ix1, 0, 2), part(4, ix0, ix1, 1, 2)],
        chance: Rect::new(ix0 + 38.0, line(5) + 7.0, ix1 - 38.0, line(5) + 15.0),
    });
    let controls = Controls {
        modes: std::array::from_fn(|k| part(0, ix0, ix1, k, 4)),
        quant: at(1, cx, legato.x0 - 8.0),
        legato,
        follow: at(2, ix0, ix1),
        then,
    };
    LaunchSection { clip, rect, controls: Some(controls) }
}

impl LaunchSection {
    /// What `pt` is on, if anything.
    pub fn hit(&self, pt: Point) -> Option<LaunchHit> {
        let c = self.controls.as_ref()?;
        if let Some(k) = c.modes.iter().position(|r| r.contains(pt)) {
            return Some(LaunchHit::Mode(LaunchMode::ALL[k]));
        }
        let mut spots = vec![(c.quant, LaunchHit::Quant), (c.legato, LaunchHit::Legato), (c.follow, LaunchHit::Follow)];
        if let Some(t) = &c.then {
            spots.extend([
                (t.less, LaunchHit::Count(-1)),
                (t.more, LaunchHit::Count(1)),
                (t.units[0], LaunchHit::Bars(false)),
                (t.units[1], LaunchHit::Bars(true)),
                (t.actions[0], LaunchHit::Action(0)),
                (t.actions[1], LaunchHit::Action(1)),
                (t.chance.inflate(6.0, 7.0), LaunchHit::Chance),
            ]);
        }
        spots.into_iter().find(|(r, _)| r.contains(pt)).map(|(_, h)| h)
    }
}

/// The first action's chance with the pointer at `x` on its bar.
pub fn chance_at(bar: Rect, x: f64) -> f32 {
    (((x - bar.x0) / bar.width()).clamp(0.0, 1.0) * 100.0).round() as f32 / 100.0
}

/// What an action is called: a jump by its scene.
pub fn action_name(doc: &Document, a: FollowAction) -> String {
    match a {
        FollowAction::Scene(s) => {
            let name = doc.scenes.iter().find(|x| x.id == s).map_or("scene", |x| x.name.as_str());
            format!("\u{2192} {name}")
        }
        a => a.label().to_string(),
    }
}

/// The actions to choose from: the plain ones, then a jump to each scene.
pub fn actions(doc: &Document) -> Vec<FollowAction> {
    FollowAction::ALL.into_iter().chain(doc.scenes.iter().map(|s| FollowAction::Scene(s.id))).collect()
}

/// A clip's launch settings in a few words, for the folded heading.
fn summary(doc: &Document, l: &ClipLaunch) -> String {
    let mut s = l.mode.label().to_string();
    if let Some(f) = l.follow {
        s += &format!(" \u{b7} {}", action_name(doc, if f.chance > 0.0 { f.a } else { f.b }));
    }
    s
}

/// One choice of a row: filled when it is the one.
fn choice(p: &mut Painter<'_>, th: &Theme, r: Rect, label: &str, on: bool) {
    let c = &th.c;
    p.rrect(r, 3.0, if on { c.accent_primary.alpha(0.3) } else { c.bg_field });
    let st = TextStyle::mono(10.5, if on { c.text_max } else { c.text_secondary });
    p.text(r.center().x, r.center().y, label, &st, Align::Center);
}

/// A button that opens a list.
fn dropdown(p: &mut Painter<'_>, th: &Theme, r: Rect, text: &str, strong: bool) {
    let c = &th.c;
    let cy = r.center().y;
    p.rrect(r, 3.0, c.bg_control);
    let st = TextStyle::mono(10.5, if strong { c.text_strong } else { c.text_secondary });
    p.text_fit(r.x0 + 7.0, cy, text, &st, r.width() - 24.0);
    icons::draw(p, Icon::ChevronDown, Rect::new(r.x1 - 13.0, cy - 4.0, r.x1 - 5.0, cy + 4.0), c.text_secondary);
}

/// Draws the section.
pub fn draw(p: &mut Painter<'_>, th: &Theme, doc: &Document, s: &LaunchSection) {
    let Some(clip) = doc.clips.get(&s.clip) else { return };
    let (c, l) = (&th.c, &clip.launch);
    p.rect(s.rect, c.bg_base);
    p.rect_stroke_px(s.rect, c.border_subtle);
    let hy = s.rect.y0 + 22.0;
    crate::macros::disclosure(p, Point::new(s.rect.x0 + 16.0, hy), s.controls.is_none(), th.track(clip.color.0));
    let w = p.text(s.rect.x0 + 28.0, hy, "launch", &TextStyle::mono(12.0, c.text_max).medium(), Align::Left);
    let x = s.rect.x0 + 36.0 + w;
    let what = if s.controls.is_none() { summary(doc, l) } else { clip.name.clone() };
    p.text_fit(x, hy, &what, &TextStyle::mono(11.0, c.text_secondary), s.rect.x1 - 12.0 - x);
    let Some(k) = &s.controls else { return };
    let label = TextStyle::mono(10.5, c.text_secondary);
    let x0 = s.rect.x0 + 12.0;
    for (r, m) in k.modes.iter().zip(LaunchMode::ALL) {
        choice(p, th, *r, m.label(), l.mode == m);
    }
    p.text(x0, k.quant.center().y, "waits", &label, Align::Left);
    // dim while it is the project's
    dropdown(p, th, k.quant, l.quant.unwrap_or(doc.launch_quant).label(), l.quant.is_some());
    choice(p, th, k.legato, "legato", l.legato);
    // the follow action's switch, and what it does
    let on = l.follow.is_some();
    let fy = k.follow.center().y;
    p.rrect(k.follow, 3.0, if on { c.accent_primary.alpha(0.3) } else { c.bg_field });
    let ink = if on { c.text_max } else { c.text_secondary };
    icons::draw(p, Icon::Follow, Rect::new(k.follow.x0 + 7.0, fy - 6.0, k.follow.x0 + 19.0, fy + 6.0), ink);
    p.text(k.follow.x0 + 26.0, fy, "follow action", &TextStyle::mono(10.5, ink), Align::Left);
    p.text(k.follow.x1 - 8.0, fy, if on { "on" } else { "off" }, &TextStyle::mono(10.5, ink), Align::Right);
    let (Some(f), Some(t)) = (l.follow, &k.then) else { return };
    p.text(x0, t.count.center().y, "after", &label, Align::Left);
    for (r, sign) in [(t.less, "\u{2212}"), (t.more, "+")] {
        p.rrect(r, 3.0, c.bg_control);
        p.text(r.center().x, r.center().y, sign, &TextStyle::mono(12.0, c.text_strong), Align::Center);
    }
    let n = f.after.count().to_string();
    p.text(t.count.center().x, t.count.center().y, &n, &TextStyle::mono(12.0, c.text_max), Align::Center);
    let bars = matches!(f.after, FollowAfter::Bars(_));
    choice(p, th, t.units[0], if f.after.count() == 1 { "loop" } else { "loops" }, !bars);
    choice(p, th, t.units[1], if f.after.count() == 1 { "bar" } else { "bars" }, bars);
    // an action that never comes up is dim
    let odds = [f.chance, 1.0 - f.chance];
    for ((r, a), odd) in t.actions.iter().zip([f.a, f.b]).zip(odds) {
        dropdown(p, th, *r, &action_name(doc, a), odd > 0.0);
    }
    let b = t.chance;
    let at = b.x0 + f.chance as f64 * b.width();
    p.rrect(b, 2.0, c.bg_field);
    p.rrect(Rect::new(b.x0, b.y0, at, b.y1), 2.0, c.accent_primary.alpha(0.6));
    p.rrect(Rect::new(at - 2.0, b.y0 - 3.0, at + 2.0, b.y1 + 3.0), 1.5, c.text_strong);
    for (x, odd, al) in [(b.x0 - 8.0, odds[0], Align::Right), (b.x1 + 8.0, odds[1], Align::Left)] {
        let ink = if odd > 0.0 { c.text_strong } else { c.text_secondary };
        p.text(x, b.center().y, &format!("{:.0}%", odd * 100.0), &TextStyle::mono(10.5, ink), al);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_follow_action_brings_its_controls() {
        let demo = crate::demo::demo();
        let (mut doc, clip) = (demo.doc, demo.selected);
        let s = layout(&doc, clip, true, 0.0, 280.0, 50.0);
        assert_eq!((s.rect.height(), s.hit(Point::new(20.0, 60.0))), (FOLDED_H, None));
        let s = layout(&doc, clip, false, 0.0, 280.0, 50.0);
        let k = s.controls.unwrap();
        assert!(k.then.is_none());
        assert_eq!(s.hit(k.modes[2].center()), Some(LaunchHit::Mode(LaunchMode::Toggle)));
        assert_eq!(s.hit(k.quant.center()), Some(LaunchHit::Quant));
        assert_eq!(s.hit(k.legato.center()), Some(LaunchHit::Legato));
        assert_eq!(s.hit(k.follow.center()), Some(LaunchHit::Follow));
        let launch = ClipLaunch { follow: Some(Follow::default()), ..Default::default() };
        apply(&mut doc, Op::SetClipLaunch { clip, launch }).unwrap();
        let s = layout(&doc, clip, false, 0.0, 280.0, 50.0);
        let t = s.controls.unwrap().then.unwrap();
        for (r, h) in [
            (t.less, LaunchHit::Count(-1)),
            (t.more, LaunchHit::Count(1)),
            (t.units[1], LaunchHit::Bars(true)),
            (t.actions[1], LaunchHit::Action(1)),
            (t.chance, LaunchHit::Chance),
        ] {
            assert_eq!(s.hit(r.center()), Some(h));
            assert!(r.x0 >= 12.0 && r.x1 <= 268.0 && r.y1 <= s.rect.y1, "{h:?} inside the card");
        }
        assert_eq!((chance_at(t.chance, 0.0), chance_at(t.chance, t.chance.center().x)), (0.0, 0.5));
    }

    #[test]
    fn a_jump_is_called_by_its_scene() {
        let doc = crate::demo::demo().doc;
        let all = actions(&doc);
        assert_eq!(all.len(), 9 + doc.scenes.len());
        assert!(action_name(&doc, all[9]).ends_with(&doc.scenes[0].name));
        assert_eq!(action_name(&doc, FollowAction::Next), "next");
    }
}
