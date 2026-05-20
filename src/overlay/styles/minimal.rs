//! Minimal style: plain text on a semi-transparent rounded background.

use super::Style;

pub struct Minimal;

impl Style for Minimal {
    fn id(&self) -> &'static str {
        "minimal"
    }

    fn display_name(&self) -> &'static str {
        "Minimal"
    }
}
