//! Transparent click-through overlay window that renders keystrokes.
//!
//! Implementation comes in Hito 2:
//!   - winit Window with WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST
//!   - softbuffer for pixel buffer access
//!   - tiny-skia for drawing antialiased shapes and text
//!
//! For now this is a stub so the rest of the codebase compiles.

#![allow(dead_code)]

pub mod renderer;
pub mod styles;
pub mod window;

use anyhow::Result;

use crate::config::OverlayConfig;

/// Create and run the overlay window.
///
/// Blocks the calling thread (must be the main thread on Windows).
pub fn run(_config: OverlayConfig) -> Result<()> {
    // TODO Hito 2
    Ok(())
}
