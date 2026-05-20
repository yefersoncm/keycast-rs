//! Visual style trait and registry.
//!
//! Each style implements `Style` and decides how to draw a single keystroke
//! label. Adding a new style is just implementing the trait and registering it
//! in `available()`.

#![allow(dead_code)]

mod keycap;
mod minimal;
mod pill;

/// A visual style for rendering keystroke labels.
///
/// Implementations decide colors, shapes, fonts, and padding. The actual
/// drawing happens in Hito 7 once we have the renderer wired up.
pub trait Style: Send + Sync {
    /// Unique identifier persisted in config (e.g. "keycap").
    fn id(&self) -> &'static str;

    /// Human-friendly name shown in the settings UI.
    fn display_name(&self) -> &'static str;

    // TODO Hito 7: add the actual drawing methods, e.g.
    //   fn draw(&self, canvas: &mut Canvas, label: &str, opacity: f32);
}

/// All built-in styles, in display order.
pub fn available() -> Vec<Box<dyn Style>> {
    vec![
        Box::new(minimal::Minimal),
        Box::new(keycap::Keycap),
        Box::new(pill::Pill),
    ]
}

/// Look up a style by ID. Returns None if the ID is unknown.
pub fn by_id(id: &str) -> Option<Box<dyn Style>> {
    available().into_iter().find(|s| s.id() == id)
}
