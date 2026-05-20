//! Drag-to-position mode for the overlay.
//!
//! Hito 4: when activated, the overlay drops WS_EX_TRANSPARENT temporarily,
//! draws a visible border around itself, and listens for mouse drag events
//! to update its position. Exit on Escape or click outside.

#![allow(dead_code)]
