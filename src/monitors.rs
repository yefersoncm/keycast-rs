//! Monitor enumeration and virtual-coordinate-space helpers.
//!
//! On multi-monitor Windows, the screen is a "virtual desktop" — a single
//! coordinate space that spans all displays. Positive X usually goes right and
//! positive Y down, but the primary monitor's top-left is (0, 0), so other
//! monitors can have negative coordinates (a monitor to the left of primary
//! starts at e.g. x=-3440).
//!
//! Our overlay needs to know:
//!   1. Which monitors exist (so the UI can list them)
//!   2. Each monitor's bounds in virtual coordinates
//!   3. Which monitor a given (x, y) falls in (for the drag-to-position feature)

use anyhow::Result;

/// Information about a single monitor.
#[derive(Debug, Clone)]
pub struct Monitor {
    /// Stable identifier we use in config so positions survive across runs.
    /// Currently we use the device name (e.g. "\\.\DISPLAY1"); if that turns
    /// out to change between sessions, we'll switch to EDID hash.
    pub id: String,

    /// Human-friendly name for the UI (e.g. "Generic PnP Monitor (3440x1440)").
    pub name: String,

    /// Top-left corner in virtual desktop coordinates.
    pub x: i32,
    pub y: i32,

    /// Dimensions in pixels.
    pub width: u32,
    pub height: u32,

    /// True if this is the user's primary display.
    pub is_primary: bool,
}

impl Monitor {
    /// Returns true if the given point falls within this monitor's bounds.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x
            && x < self.x + self.width as i32
            && y >= self.y
            && y < self.y + self.height as i32
    }
}

/// Enumerate all monitors currently attached to the system.
///
/// Will be implemented in Hito 4 using EnumDisplayMonitors + GetMonitorInfoW.
pub fn enumerate() -> Result<Vec<Monitor>> {
    // TODO Hito 4: implement using windows_sys::Win32::Graphics::Gdi::EnumDisplayMonitors
    // For now return a placeholder so the rest of the code compiles
    Ok(vec![Monitor {
        id: "\\\\.\\DISPLAY1".into(),
        name: "Primary (placeholder)".into(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        is_primary: true,
    }])
}

/// Find which monitor contains the given virtual-desktop point.
pub fn monitor_at(monitors: &[Monitor], x: i32, y: i32) -> Option<&Monitor> {
    monitors.iter().find(|m| m.contains(x, y))
}
