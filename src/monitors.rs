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

/// Enumerate all monitors currently attached to the system, in virtual-desktop
/// coordinates.
pub fn enumerate() -> Result<Vec<Monitor>> {
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };
    // Not exported by windows-sys 0.59; it's the documented flag value 0x1.
    const MONITORINFOF_PRIMARY: u32 = 0x1;

    // The OS calls this once per monitor. It can't capture, so the output Vec is
    // passed through `lparam` as a raw pointer.
    unsafe extern "system" fn collect(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _clip: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let monitors = &mut *(lparam as *mut Vec<Monitor>);

        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // GetMonitorInfoW fills szDevice too because cbSize says it's the EX struct.
        if GetMonitorInfoW(hmonitor, &mut info as *mut _ as *mut MONITORINFO) != 0 {
            let r = info.monitorInfo.rcMonitor;
            let len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let device = String::from_utf16_lossy(&info.szDevice[..len]);
            let width = (r.right - r.left).max(0) as u32;
            let height = (r.bottom - r.top).max(0) as u32;
            monitors.push(Monitor {
                name: format!("{device} ({width}x{height})"),
                id: device,
                x: r.left,
                y: r.top,
                width,
                height,
                is_primary: (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
            });
        }
        1 // TRUE — keep enumerating
    }

    let mut monitors: Vec<Monitor> = Vec::new();
    // SAFETY: null hdc/clip enumerates the whole virtual desktop; the callback
    // only touches the Vec we point `lparam` at, which outlives the call.
    let ok = unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            &mut monitors as *mut Vec<Monitor> as LPARAM,
        )
    };
    if ok == 0 {
        anyhow::bail!("EnumDisplayMonitors failed");
    }
    if monitors.is_empty() {
        anyhow::bail!("no monitors enumerated");
    }
    Ok(monitors)
}

/// Find which monitor contains the given virtual-desktop point.
pub fn monitor_at(monitors: &[Monitor], x: i32, y: i32) -> Option<&Monitor> {
    monitors.iter().find(|m| m.contains(x, y))
}

/// Top-left position for a `w`x`h` overlay placed in `cell` (1..=9) of
/// `monitor`'s 3x3 grid — cell 1 is top-left, 5 is the center, 9 is
/// bottom-right.
///
/// The canvas is pinned to the cell's row/column *band* of the monitor (left /
/// center / right horizontally, top / center / bottom vertically), so it always
/// stays within the monitor even though it's wider than a single cell. The
/// caller pairs this with the matching content anchor (e.g. cell 1 -> top-left)
/// so the keycaps sit in the corresponding corner/edge rather than drifting to
/// the middle. This keeps every cell visible regardless of monitor size.
pub fn grid_cell_position(monitor: &Monitor, cell: u8, w: u32, h: u32) -> (i32, i32) {
    let idx = (cell.clamp(1, 9) - 1) as i32;
    let (row, col) = (idx / 3, idx % 3);
    let (w, h) = (w as i32, h as i32);
    let (mw, mh) = (monitor.width as i32, monitor.height as i32);
    let x = match col {
        0 => monitor.x,                    // left band
        1 => monitor.x + (mw - w) / 2,     // horizontally centered
        _ => monitor.x + mw - w,           // right band
    };
    let y = match row {
        0 => monitor.y,                    // top band
        1 => monitor.y + (mh - h) / 2,     // vertically centered
        _ => monitor.y + mh - h,           // bottom band
    };
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(id: &str, x: i32, y: i32, w: u32, h: u32, primary: bool) -> Monitor {
        Monitor {
            id: id.into(),
            name: id.into(),
            x,
            y,
            width: w,
            height: h,
            is_primary: primary,
        }
    }

    // Primary at the origin, a second monitor to its left (negative X).
    fn dual() -> Vec<Monitor> {
        vec![
            mon("P", 0, 0, 1920, 1200, true),
            mon("L", -1920, 0, 1920, 1080, false),
        ]
    }

    #[test]
    fn place_keeps_on_screen_positions() {
        let mons = dual();
        assert_eq!(place(&mons, 100, 100, 960, 160, ""), (100, 100, "P".into()));
        let (x, y, id) = place(&mons, -1800, 50, 960, 160, "");
        assert_eq!((x, y, id.as_str()), (-1800, 50, "L"));
    }

    #[test]
    fn place_relocates_off_screen_to_primary() {
        let mons = dual();
        let (x, y, id) = place(&mons, 99_999, 99_999, 960, 160, "");
        assert_eq!(id, "P");
        assert!(x >= 0 && y >= 0, "should land on primary, got ({x}, {y})");
    }

    #[test]
    fn place_prefers_named_monitor_when_off_screen() {
        let mons = dual();
        let (x, _y, id) = place(&mons, 99_999, 99_999, 960, 160, "L");
        assert_eq!(id, "L");
        assert!(x < 0, "should land on the left monitor, got x={x}");
    }

    // Center of the canvas = top-left + (w/2, h/2). Check the chosen cells.
    fn canvas_center(pos: (i32, i32), w: u32, h: u32) -> (i32, i32) {
        (pos.0 + w as i32 / 2, pos.1 + h as i32 / 2)
    }

    #[test]
    fn grid_cell_5_centers_the_canvas() {
        // Cell 5 with a centered anchor puts the canvas — and thus the keys — at
        // the monitor's center.
        let m = mon("P", 0, 0, 1920, 1200, true);
        let pos = grid_cell_position(&m, 5, 960, 160);
        assert_eq!(canvas_center(pos, 960, 160), (960, 600));
    }

    #[test]
    fn grid_corners_pin_the_canvas_within_the_monitor() {
        // Monitor offset to verify virtual-desktop coordinates are respected.
        let m = mon("P", 100, 200, 1920, 1200, true);
        // cell 1 = top-left: canvas pinned to the monitor's top-left corner.
        assert_eq!(grid_cell_position(&m, 1, 960, 160), (100, 200));
        // cell 9 = bottom-right: canvas pinned to the bottom-right corner.
        assert_eq!(
            grid_cell_position(&m, 9, 960, 160),
            (100 + 1920 - 960, 200 + 1200 - 160)
        );
        // cell 3 = top-right: pinned right, at the top.
        assert_eq!(grid_cell_position(&m, 3, 960, 160), (100 + 1920 - 960, 200));
    }

    #[test]
    fn grid_canvas_stays_within_a_narrow_monitor() {
        // Even on a monitor narrower than the canvas, the pinned bands keep the
        // canvas's left/top edge on the monitor for the corner cells.
        let m = mon("P", 0, 0, 1280, 720, true);
        let (x1, y1) = grid_cell_position(&m, 1, 960, 160);
        assert_eq!((x1, y1), (0, 0));
        let (x9, _) = grid_cell_position(&m, 9, 960, 160);
        assert_eq!(x9, 1280 - 960); // right band, still >= 0 here
    }
}

/// Pick a sensible on-screen position for an overlay of `w`x`h`.
///
/// If `(x, y)` already sits on a connected monitor it's kept as-is (and we report
/// which monitor that is). Otherwise — e.g. the saved monitor was unplugged — the
/// overlay is moved onto `preferred_id` if it's still connected, else the primary
/// monitor, near its top-left. Returns `(x, y, monitor_id)`.
pub fn place(
    monitors: &[Monitor],
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    preferred_id: &str,
) -> (i32, i32, String) {
    if let Some(m) = monitor_at(monitors, x, y) {
        return (x, y, m.id.clone());
    }

    let target = monitors
        .iter()
        .find(|m| m.id == preferred_id)
        .or_else(|| monitors.iter().find(|m| m.is_primary))
        .or_else(|| monitors.first());

    match target {
        Some(m) => {
            // Inset a little; clamp so the top-left corner stays on the monitor
            // even if the overlay is wider/taller than it.
            let nx = (m.x + 80).min(m.x + (m.width as i32 - w as i32).max(0));
            let ny = (m.y + 80).min(m.y + (m.height as i32 - h as i32).max(0));
            (nx, ny, m.id.clone())
        }
        None => (x, y, preferred_id.to_string()),
    }
}
