//! Transparent click-through window setup.
//!
//! Hito 2 will implement:
//!   1. Create a winit Window with `with_decorations(false)`, `with_transparent(true)`
//!   2. After creation, retrieve the HWND and call SetWindowLongPtrW to add:
//!      - WS_EX_LAYERED  (allows transparency)
//!      - WS_EX_TRANSPARENT  (clicks pass through)
//!      - WS_EX_TOPMOST  (always on top)
//!      - WS_EX_TOOLWINDOW  (hides from Alt+Tab and taskbar)
//!   3. Call SetLayeredWindowAttributes with the chosen alpha
//!
//! The non-obvious part: winit's `transparent(true)` alone isn't enough on
//! Windows — we need WS_EX_TRANSPARENT specifically for click-through, which
//! winit doesn't expose. We get the raw HWND from RawWindowHandle and modify
//! the style flags directly with windows-sys.

#![allow(dead_code)]
