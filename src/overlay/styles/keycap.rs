//! Keycap style: shaded box that looks like a physical key.
//!
//! Uses the default [`Style::keycap`] shape (configured radius, 2px/1.5px
//! border, full background opacity), so it needs no override.

use super::Style;

pub struct Keycap;

impl Style for Keycap {
    fn id(&self) -> &'static str {
        "keycap"
    }

    fn display_name(&self) -> &'static str {
        "Keycap"
    }
}
