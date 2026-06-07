//! Minimal style: plain text on a semi-transparent rounded background, no border.

use super::{KeycapShape, Style};

pub struct Minimal;

impl Style for Minimal {
    fn id(&self) -> &'static str {
        "minimal"
    }

    fn display_name(&self) -> &'static str {
        "Minimal"
    }

    /// No border and a lighter background so the text is the focus.
    fn keycap(&self, base_radius: f32, _keycap_h: f32) -> KeycapShape {
        KeycapShape {
            radius: base_radius,
            lit_border_w: 0.0,
            resting_border_w: 0.0,
            bg_alpha_scale: 0.55,
        }
    }
}
