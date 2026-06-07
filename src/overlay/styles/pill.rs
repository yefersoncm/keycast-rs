//! Pill style: fully-rounded pill-shaped label.

use super::{KeycapShape, Style};

pub struct Pill;

impl Style for Pill {
    fn id(&self) -> &'static str {
        "pill"
    }

    fn display_name(&self) -> &'static str {
        "Pill"
    }

    /// Radius = half the keycap height, so the short ends are perfect semicircles.
    /// Borders and background match the keycap look.
    fn keycap(&self, _base_radius: f32, keycap_h: f32) -> KeycapShape {
        KeycapShape {
            radius: keycap_h / 2.0,
            lit_border_w: 2.0,
            resting_border_w: 1.5,
            bg_alpha_scale: 1.0,
        }
    }
}
