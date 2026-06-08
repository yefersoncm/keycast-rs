//! Keycap style: shaded box that looks like a physical key.
//!
//! Uses the default [`Style::paint`] (the stock themed box with a border), so
//! it needs no override.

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
