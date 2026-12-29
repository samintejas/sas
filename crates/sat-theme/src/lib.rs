//! The Dots design tokens as Rust values.
//!
//! Everything here is generated at build time from `assets/dots/tokens.json`,
//! the same file the design prototype uses, so the app and the prototype
//! share one source of truth.

#![warn(missing_docs)]

/// An sRGB colour with straight alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgba {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha.
    pub a: u8,
}

impl Rgba {
    /// A colour from components.
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Rgba {
        Rgba { r, g, b, a }
    }

    /// An opaque colour from `0xRRGGBB`.
    pub const fn hex(v: u32) -> Rgba {
        Rgba::new((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
    }

    /// The same colour with alpha scaled by `k` (0–1).
    pub fn alpha(self, k: f32) -> Rgba {
        Rgba { a: (self.a as f32 * k.clamp(0.0, 1.0)).round() as u8, ..self }
    }

    /// `k` of this colour over `base` (like CSS `color-mix(in srgb, self k, base)`), opaque.
    pub fn mix(self, base: Rgba, k: f32) -> Rgba {
        let k = k.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f32 * k + b as f32 * (1.0 - k)).round() as u8;
        Rgba::new(m(self.r, base.r), m(self.g, base.g), m(self.b, base.b), 255)
    }
}

include!(concat!(env!("OUT_DIR"), "/tokens.rs"));

/// A named look: the themes offered in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    /// White and grey panels, a black accent, vivid tracks.
    #[default]
    CarbonLight,
    /// Black panels, a white accent, vivid tracks.
    Carbon,
    /// Charcoal panels, an off-white accent, calmer tracks.
    Graphite,
    /// The Dots dark theme: near black with pink.
    Dark,
}

impl Look {
    /// Every look, in the order the settings list them.
    pub const ALL: [Look; 4] = [Look::CarbonLight, Look::Carbon, Look::Graphite, Look::Dark];

    /// Its name, also how the settings file stores it.
    pub fn label(self) -> &'static str {
        match self {
            Look::CarbonLight => "carbon light",
            Look::Carbon => "carbon",
            Look::Graphite => "graphite",
            Look::Dark => "dark",
        }
    }

    /// The look called `name`.
    pub fn named(name: &str) -> Option<Look> {
        Look::ALL.into_iter().find(|l| l.label() == name)
    }
}

/// The app's theme: a palette, the track colours and the colours of what
/// flows through a patch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// Colour tokens.
    pub c: Palette,
    /// Track colours, indexed by a track's colour number (wrapping).
    pub tracks: [Rgba; 8],
    /// Dark ink on light panels.
    pub light: bool,
    /// Notes: note modules, their cables, the notes in the editors.
    pub source: Rgba,
    /// Instrument modules and audio cables.
    pub instrument: Rgba,
    /// Effect modules.
    pub fx: Rgba,
    /// Modulation cables and rings.
    pub modulation: Rgba,
    /// Ink on a solid track colour, in every theme.
    pub on_color: Rgba,
}

/// What a look sets by hand; every other token follows from these.
struct Base {
    light: bool,
    bg: u32,
    panel: u32,
    well: u32,
    line: u32,
    line2: u32,
    ink: u32,
    dim: u32,
    faint: u32,
    accent: u32,
    on_accent: u32,
    instrument: u32,
    modulation: u32,
    play: u32,
    record: u32,
    source: u32,
    warning: u32,
    fx: u32,
    /// Lightness and strength (oklch) every track colour takes.
    tracks: (f64, f64),
}

const CARBON_LIGHT: Base = Base {
    light: true,
    bg: 0xebebec,
    panel: 0xf7f7f8,
    well: 0xffffff,
    line: 0xd3d3d6,
    line2: 0xc4c4c8,
    ink: 0x121213,
    dim: 0x47474b,
    faint: 0x67676c,
    accent: 0x111112,
    on_accent: 0xffffff,
    instrument: 0x1b6fd0,
    modulation: 0x6d47dc,
    play: 0x12843c,
    record: 0xd92d16,
    source: 0xcf8a00,
    warning: 0x8a5a00,
    fx: 0x0f7d4d,
    tracks: (0.7, 0.14),
};

const CARBON: Base = Base {
    light: false,
    bg: 0x0b0b0c,
    panel: 0x161617,
    well: 0x101011,
    line: 0x242426,
    line2: 0x404043,
    ink: 0xededee,
    dim: 0xa8a8ab,
    faint: 0x8b8b8f,
    accent: 0xffffff,
    on_accent: 0x0b0b0c,
    instrument: 0x4f9dff,
    modulation: 0xa48bff,
    play: 0x4fd97f,
    record: 0xff5a45,
    source: 0xffc24a,
    warning: 0xffc24a,
    fx: 0x4fd09a,
    tracks: (0.72, 0.15),
};

const GRAPHITE: Base = Base {
    light: false,
    bg: 0x141416,
    panel: 0x1d1d20,
    well: 0x19191b,
    line: 0x28282c,
    line2: 0x3b3b41,
    ink: 0xd8d8dc,
    dim: 0xa0a0a7,
    faint: 0x85858c,
    accent: 0xe4e2dd,
    on_accent: 0x141416,
    instrument: 0x6a9fe0,
    modulation: 0xa596e6,
    play: 0x6cc78c,
    record: 0xe8695a,
    source: 0xdcb466,
    warning: 0xdcb466,
    fx: 0x66b896,
    tracks: (0.69, 0.105),
};

impl Theme {
    /// The way back to the arrangement: shown only while something has
    /// left the timeline for the launcher.
    pub fn back(&self) -> Rgba {
        Rgba::hex(if self.light { 0xb04a00 } else { 0xf0913a })
    }

    /// The theme of a look.
    pub fn of(look: Look) -> Theme {
        match look {
            Look::CarbonLight => Theme::build(&CARBON_LIGHT),
            Look::Carbon => Theme::build(&CARBON),
            Look::Graphite => Theme::build(&GRAPHITE),
            Look::Dark => Theme::dark(),
        }
    }

    /// The Dots dark theme.
    pub const fn dark() -> Theme {
        Theme {
            c: DARK,
            tracks: track_colors(&DARK),
            light: false,
            source: Rgba::hex(0xf0b14a),
            instrument: Rgba::hex(0x3b8bd2),
            fx: Rgba::hex(0x4fbf86),
            modulation: Rgba::hex(0x8a78f0),
            on_color: Rgba::hex(0x0b0b0b),
        }
    }

    fn build(b: &Base) -> Theme {
        let h = Rgba::hex;
        let (bg, panel, ink, accent) = (h(b.bg), h(b.panel), h(b.ink), h(b.accent));
        // black or white over whatever is there
        let over =
            |k: f32| if b.light { Rgba::new(0, 0, 0, 255).alpha(k) } else { Rgba::new(255, 255, 255, 255).alpha(k) };
        let float = if b.light { h(b.well) } else { ink.mix(panel, 0.05) };
        let c = Palette {
            neutral_3: h(b.line),
            bg_well: h(b.well),
            bg_field: h(b.well),
            bg_base: bg,
            bg_surface: panel,
            bg_raised: ink.mix(panel, 0.07),
            bg_overlay: float,
            bg_inset: bg,
            bg_hover: over(0.06),
            bg_press: over(0.1),
            bg_fill: over(0.08),
            bg_control: over(0.065),
            border_subtle: h(b.line).mix(panel, 0.7),
            border_default: h(b.line),
            border_strong: h(b.line2),
            border_focus: ink,
            text_subtle: h(b.faint),
            text_secondary: h(b.dim),
            text_primary: h(b.dim).mix(ink, 0.6),
            text_strong: ink,
            text_max: ink,
            text_disabled: h(b.faint).mix(panel, 0.7),
            accent_primary: accent,
            accent_primary_subtle: accent.alpha(0.12),
            accent_primary_border: accent.alpha(0.55),
            on_accent_primary: h(b.on_accent),
            accent_danger: h(b.record),
            on_accent_danger: h(b.on_accent),
            accent_warning: h(b.warning),
            accent_success: h(b.play),
            accent_info: h(b.instrument),
            ..if b.light { LIGHT } else { DARK }
        };
        Theme {
            c,
            tracks: track_colors(&DARK).map(|t| oklch(t, b.tracks.0, b.tracks.1)),
            light: b.light,
            source: h(b.source),
            instrument: h(b.instrument),
            fx: h(b.fx),
            modulation: h(b.modulation),
            on_color: Rgba::hex(0x101214),
        }
    }

    /// The colour for track colour number `n`.
    pub fn track(&self, n: u8) -> Rgba {
        self.tracks[n as usize % self.tracks.len()]
    }

    /// A faint wash of `a` (0-255) over what is there: white in the dark
    /// themes, black in the light ones. Grid lines, stripes, lit rows.
    pub fn tint(&self, a: u8) -> Rgba {
        if self.light { Rgba::new(0, 0, 0, a) } else { Rgba::new(255, 255, 255, a) }
    }

    /// A shadow of strength `a` (0-255) over what is there, much weaker in
    /// the light themes.
    pub fn shade(&self, a: u8) -> Rgba {
        Rgba::new(0, 0, 0, if self.light { a / 4 } else { a })
    }

    /// A solid grey between the ground (0) and the ink (255).
    pub fn grey(&self, v: u8) -> Rgba {
        self.c.text_max.mix(self.c.bg_base, ((v as f32 - 10.0) / 226.0).clamp(0.0, 1.0))
    }
}

/// `c` at lightness `l` and at most strength `chroma` (oklch), keeping its
/// hue; the strength drops until the colour exists in sRGB.
fn oklch(c: Rgba, l: f64, chroma: f64) -> Rgba {
    let lin = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (lin(c.r), lin(c.g), lin(c.b));
    let x = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let y = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let z = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let a = 1.9779984951 * x - 2.428592205 * y + 0.4505937099 * z;
    let o = 0.0259040371 * x + 0.7827717662 * y - 0.808675766 * z;
    let own = a.hypot(o).max(1e-9);
    let mut k = chroma.min(own * 1.15);
    loop {
        let (a, o) = (a / own * k, o / own * k);
        let p = (l + 0.3963377774 * a + 0.2158037573 * o).powi(3);
        let q = (l - 0.1055613458 * a - 0.0638541728 * o).powi(3);
        let s = (l - 0.0894841775 * a - 1.291485548 * o).powi(3);
        let rgb = [
            4.0767416621 * p - 3.3077115913 * q + 0.2309699292 * s,
            -1.2684380046 * p + 2.6097574011 * q - 0.3413193965 * s,
            -0.0041960863 * p - 0.7034186147 * q + 1.707614701 * s,
        ];
        if k <= 0.0 || rgb.iter().all(|v| (-0.001..=1.001).contains(v)) {
            let e = |v: f64| {
                let v = v.clamp(0.0, 1.0);
                let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                (v * 255.0).round() as u8
            };
            return Rgba::new(e(rgb[0]), e(rgb[1]), e(rgb[2]), 255);
        }
        k = (k - 0.005).max(0.0);
    }
}

const fn track_colors(p: &Palette) -> [Rgba; 8] {
    // the six categorical colours, then the two extra hues the prototype uses
    [p.cat_1, p.cat_2, p.cat_3, p.cat_4, p.cat_5, p.cat_6, Rgba::hex(0xe07a3a), Rgba::hex(0xb36ad6)]
}

/// Font family for labels.
pub const FONT_SANS: &str = "Geist";
/// Font family for numbers and the dense DAW surface.
pub const FONT_MONO: &str = "Geist Mono";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_resolve() {
        assert_eq!(DARK.bg_base, Rgba::hex(0x080808));
        assert_eq!(DARK.accent_primary, Rgba::hex(0xf0a0dc));
        // references like {neutral-8} resolve
        assert_eq!(DARK.text_secondary, DARK.neutral_8);
        assert_eq!(DARK.border_subtle.a, 18);
        assert_eq!(space::SPACE_8, 8.0);
        assert_eq!(radius::RADIUS_MD, 5.0);
        assert_eq!(font_size::FONT_SIZE_XS, 12.0);
        assert_eq!(Theme::dark().track(0), DARK.cat_1);
    }

    fn contrast(a: Rgba, b: Rgba) -> f64 {
        let lum = |c: Rgba| {
            let f = |v: u8| {
                let v = v as f64 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_look_reads() {
        assert_eq!(Look::default(), Look::CarbonLight);
        for look in Look::ALL {
            assert_eq!(Look::named(look.label()), Some(look));
            let t = Theme::of(look);
            for bg in [t.c.bg_base, t.c.bg_surface] {
                assert!(contrast(t.c.text_max, bg) > 9.0, "{look:?} text");
                assert!(contrast(t.c.text_secondary, bg) > 4.5, "{look:?} secondary");
                assert!(contrast(t.c.accent_primary, bg) > 4.5, "{look:?} accent");
                assert!(contrast(t.c.accent_warning, bg) > 4.5, "{look:?} warning");
            }
            // clip names sit on the solid track colour
            for n in 0..8 {
                assert!(contrast(t.on_color, t.track(n)) > 4.0, "{look:?} track {n}");
            }
        }
    }

    #[test]
    fn toned_tracks_keep_their_hue() {
        // violet stays violet: blue strongest, green weakest
        let v = Theme::of(Look::Graphite).track(0);
        assert!(v.b > v.r && v.r > v.g, "{v:?}");
        // and no two tracks come out the same
        let t = Theme::of(Look::CarbonLight).tracks;
        for (i, a) in t.iter().enumerate() {
            assert!(t[i + 1..].iter().all(|b| a != b));
        }
    }
}
