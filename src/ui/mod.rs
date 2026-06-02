//! Settings UI and system tray icon.
//!
//! Hito 5 lands this in increments:
//!   - 5a (done): [`tray`] — system tray icon + right-click menu (privacy
//!     pause, clean Quit).
//!   - 5b: eframe/egui settings window (separate process, see `--settings`).
//!   - 5c: live config reload + global hotkeys; "Editar posición" wiring.

pub mod icon;
pub mod position_editor;
pub mod settings;
pub mod tray;
