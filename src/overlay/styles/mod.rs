//! Visual style trait and registry.
//!
//! Each style implements [`Style::paint`], composing a keycap's background and
//! decoration from the shared [`Painter`] primitives (fill / stroke / vertical
//! gradient). The renderer draws the legend text on top afterwards, so a style
//! never touches glyphs — it only decides the look behind them and, optionally,
//! the text color. Adding a new style is implementing the trait in its own file
//! and registering a static instance in `available()`.

mod elevated;
mod keycap;
mod mechanical;
mod minimal;
mod outline;
mod pill;
mod solid;

use crate::config::ThemeConfig;
use crate::overlay::renderer::Painter;

/// Everything a [`Style`] needs to paint one keycap: where it goes, how big it
/// is, whether the key is currently held (`lit`), and the user's color theme.
/// The fade `opacity` is folded in by the [`Painter`], so styles work in solid
/// colors and let the painter scale alpha.
pub struct KeycapCtx<'a> {
    /// Top-left corner of the keycap rect, in canvas coordinates.
    pub x: f32,
    pub y: f32,
    /// Keycap size in pixels.
    pub w: f32,
    pub h: f32,
    /// User-configured corner radius. Styles may use a different radius (e.g.
    /// Pill uses `h / 2`), but most honor this.
    pub radius: f32,
    /// True while the key is held — drawn brighter / pressed.
    pub lit: bool,
    /// The user's color palette.
    pub theme: &'a ThemeConfig,
}

/// A visual style for rendering keystroke keycaps.
pub trait Style: Send + Sync {
    /// Unique identifier persisted in config (e.g. "keycap").
    fn id(&self) -> &'static str;

    /// Human-friendly name shown in the settings UI.
    fn display_name(&self) -> &'static str;

    /// Paint the keycap background and decoration. The default is the stock
    /// keycap look (themed box with a border); styles override to differ.
    fn paint(&self, p: &mut Painter, ctx: &KeycapCtx) {
        default_keycap(p, ctx);
    }

    /// Legend text color (straight RGBA). Defaults to the themed text color;
    /// styles with a bright fill (e.g. Solid) override for contrast.
    fn text_color(&self, ctx: &KeycapCtx) -> [u8; 4] {
        ctx.theme.text
    }
}

/// The stock keycap look: a themed box with a brighter fill + accent border
/// while lit, dim while resting. Shared as the trait default and by the Keycap
/// style, and a handy building block for styles that want a box underneath.
pub fn default_keycap(p: &mut Painter, ctx: &KeycapCtx) {
    let (bg, border, border_w) = box_colors(ctx);
    p.fill(ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, bg, 1.0);
    p.stroke(
        ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, border_w, border, 1.0,
    );
}

/// (background, border, border width) for the current lit/resting state.
fn box_colors(ctx: &KeycapCtx) -> ([u8; 4], [u8; 4], f32) {
    if ctx.lit {
        (ctx.theme.lit_bg, ctx.theme.lit_border, 2.0)
    } else {
        (ctx.theme.resting_bg, ctx.theme.resting_border, 1.5)
    }
}

/// Mix a color toward white by `t` (0 = unchanged, 1 = white). Alpha preserved.
fn lighten(rgba: [u8; 4], t: f32) -> [u8; 4] {
    let f = |c: u8| {
        (c as f32 + (255.0 - c as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [f(rgba[0]), f(rgba[1]), f(rgba[2]), rgba[3]]
}

/// Scale a color toward black by `t` (0 = unchanged, 1 = black). Alpha preserved.
fn darken(rgba: [u8; 4], t: f32) -> [u8; 4] {
    let f = |c: u8| (c as f32 * (1.0 - t)).round().clamp(0.0, 255.0) as u8;
    [f(rgba[0]), f(rgba[1]), f(rgba[2]), rgba[3]]
}

/// Perceived brightness in 0..=1 (ignores alpha). Used to pick contrasting text.
fn luminance(rgba: [u8; 4]) -> f32 {
    (0.299 * rgba[0] as f32 + 0.587 * rgba[1] as f32 + 0.114 * rgba[2] as f32) / 255.0
}

/// Black or near-white text, whichever contrasts better with `bg`.
fn contrasting_text(bg: [u8; 4]) -> [u8; 4] {
    if luminance(bg) > 0.6 {
        [20, 20, 24, 255]
    } else {
        [245, 245, 250, 255]
    }
}

// Zero-sized unit structs, so a single shared instance of each is enough and we
// can hand out `&'static dyn Style` without allocating.
static MINIMAL: minimal::Minimal = minimal::Minimal;
static KEYCAP: keycap::Keycap = keycap::Keycap;
static PILL: pill::Pill = pill::Pill;
static ELEVATED: elevated::Elevated = elevated::Elevated;
static MECHANICAL: mechanical::Mechanical = mechanical::Mechanical;
static OUTLINE: outline::Outline = outline::Outline;
static SOLID: solid::Solid = solid::Solid;

/// All built-in styles, in display order.
pub fn available() -> Vec<&'static dyn Style> {
    vec![
        &MINIMAL,
        &KEYCAP,
        &PILL,
        &ELEVATED,
        &MECHANICAL,
        &OUTLINE,
        &SOLID,
    ]
}

/// Look up a style by ID. Returns None if the ID is unknown.
pub fn by_id(id: &str) -> Option<&'static dyn Style> {
    available().into_iter().find(|s| s.id() == id)
}

/// Fallback style used when the config names an unknown id (e.g. a typo or a
/// style removed across versions).
pub fn default_style() -> &'static dyn Style {
    &KEYCAP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_unique_ids_and_a_default() {
        let styles = available();
        assert!(
            styles.len() >= 7,
            "expected the new styles to be registered"
        );
        let mut ids: Vec<&str> = styles.iter().map(|s| s.id()).collect();
        ids.sort_unstable();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "style ids must be unique");
    }

    #[test]
    fn unknown_id_is_none_but_default_resolves() {
        assert!(by_id("does-not-exist").is_none());
        assert_eq!(default_style().id(), "keycap");
    }

    #[test]
    fn solid_picks_contrasting_text() {
        // Dark fill → light text; light fill → dark text.
        assert!(luminance(contrasting_text([10, 10, 10, 255])) > 0.6);
        assert!(luminance(contrasting_text([240, 240, 240, 255])) < 0.6);
    }

    #[test]
    fn lighten_and_darken_move_in_opposite_directions() {
        let base = [100, 100, 100, 255];
        assert!(luminance(lighten(base, 0.5)) > luminance(base));
        assert!(luminance(darken(base, 0.5)) < luminance(base));
        // Alpha is preserved.
        assert_eq!(lighten([1, 2, 3, 42], 0.3)[3], 42);
    }
}
