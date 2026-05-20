//! Keycap style: shaded box that looks like a physical key.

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
