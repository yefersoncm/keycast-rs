//! Settings UI and system tray icon.
//!
//! Implementation in Hito 5:
//!   - eframe/egui window for settings (monitor picker, style preview,
//!     filter mode dropdown, hotkey capture, etc.)
//!   - tray-icon crate for the system tray with right-click menu
//!   - "Edit position" button that puts the overlay in drag mode

#![allow(dead_code)]

pub mod position_editor;
pub mod tray;
