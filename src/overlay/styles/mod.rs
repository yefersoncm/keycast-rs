//! Visual style trait and registry.
//!
//! Each style implements `Style` and decides how a single keystroke keycap is
//! shaped — its corner radius, border weight, and background opacity. The actual
//! pixel pushing stays in the renderer; a style only returns a [`KeycapShape`]
//! describing the look. Adding a new style is implementing the trait and adding
//! a static instance to `available()`.

mod keycap;
mod minimal;
mod pill;

/// Per-keycap drawing parameters produced by a [`Style`]. The renderer reads
/// these instead of hardcoding the keycap look, so switching styles only swaps
/// the numbers — colors still come from the user's theme.
pub struct KeycapShape {
    /// Corner radius in pixels.
    pub radius: f32,
    /// Border width for a held / lit keycap (`0.0` = no border).
    pub lit_border_w: f32,
    /// Border width for a released / resting keycap (`0.0` = no border).
    pub resting_border_w: f32,
    /// Multiplier applied to the background's alpha (`1.0` = as themed). Lets a
    /// style read lighter without touching the user's palette.
    pub bg_alpha_scale: f32,
}

/// A visual style for rendering keystroke labels.
///
/// Implementations decide shape, border, and background weight. The default
/// `keycap` method gives the stock "physical key" look; styles that want a
/// different shape override it.
pub trait Style: Send + Sync {
    /// Unique identifier persisted in config (e.g. "keycap").
    fn id(&self) -> &'static str;

    /// Human-friendly name shown in the settings UI.
    fn display_name(&self) -> &'static str;

    /// Drawing parameters for one keycap of height `keycap_h`, given the user's
    /// configured corner radius. The default is the stock keycap: configured
    /// radius, a 2px lit / 1.5px resting border, full background opacity.
    fn keycap(&self, base_radius: f32, _keycap_h: f32) -> KeycapShape {
        KeycapShape {
            radius: base_radius,
            lit_border_w: 2.0,
            resting_border_w: 1.5,
            bg_alpha_scale: 1.0,
        }
    }
}

// Zero-sized unit structs, so a single shared instance of each is enough and we
// can hand out `&'static dyn Style` without allocating.
static MINIMAL: minimal::Minimal = minimal::Minimal;
static KEYCAP: keycap::Keycap = keycap::Keycap;
static PILL: pill::Pill = pill::Pill;

/// All built-in styles, in display order.
pub fn available() -> Vec<&'static dyn Style> {
    vec![&MINIMAL, &KEYCAP, &PILL]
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

    const H: f32 = 50.0;
    const R: f32 = 10.0;

    #[test]
    fn keycap_uses_configured_radius_and_a_border() {
        let s = by_id("keycap").unwrap().keycap(R, H);
        assert_eq!(s.radius, R, "keycap keeps the configured radius");
        assert!(s.lit_border_w > 0.0 && s.resting_border_w > 0.0, "keycap has a border");
        assert_eq!(s.bg_alpha_scale, 1.0, "keycap keeps the themed background");
    }

    #[test]
    fn pill_radius_is_half_the_height() {
        let s = by_id("pill").unwrap().keycap(R, H);
        assert_eq!(s.radius, H / 2.0, "pill ends are semicircles");
    }

    #[test]
    fn minimal_drops_the_border_and_lightens_the_background() {
        let s = by_id("minimal").unwrap().keycap(R, H);
        assert_eq!(s.lit_border_w, 0.0, "minimal has no lit border");
        assert_eq!(s.resting_border_w, 0.0, "minimal has no resting border");
        assert!(s.bg_alpha_scale < 1.0, "minimal reads lighter than the themed background");
    }

    #[test]
    fn unknown_id_is_none_but_default_resolves() {
        assert!(by_id("does-not-exist").is_none());
        assert_eq!(default_style().id(), "keycap");
    }
}
