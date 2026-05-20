//! Pill style: compact pill-shaped label.

use super::Style;

pub struct Pill;

impl Style for Pill {
    fn id(&self) -> &'static str {
        "pill"
    }

    fn display_name(&self) -> &'static str {
        "Pill"
    }
}
