//! Configuration schema: typed structs for each section of the config file.

use serde::{Deserialize, Serialize};

use crate::filter::FilterMode;

/// Overlay appearance and positioning.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    /// Monitor ID (e.g. "\\\\.\\DISPLAY2") where the overlay should appear.
    /// If the monitor is disconnected at startup, we fall back to primary.
    pub monitor_id: String,

    /// Position of the overlay anchor point in virtual desktop coordinates.
    /// (x, y) is the top-left corner of the overlay window.
    pub x: i32,
    pub y: i32,

    /// Anchor alignment within the overlay window.
    /// Affects how content grows as labels are added (e.g. BottomLeft = grows up).
    pub anchor: Anchor,

    /// Style preset name (must match a registered style).
    pub style: String,

    /// How long each keystroke label stays visible, in milliseconds. Also the
    /// minimum dwell: a quick tap stays this long before fading; a held key stays
    /// until released.
    pub duration_ms: u64,

    /// Font size in pixels.
    pub font_size: u32,

    /// Whether to show the produced character ("result") or the physical key
    /// combination ("combination"). See [`LabelMode`].
    pub label_mode: LabelMode,

    /// Show modifier keys (Shift/Ctrl/Alt/Win) as their own keycap when pressed
    /// alone. When false they appear only as a prefix on the next key.
    pub show_modifiers_alone: bool,

    /// Coalesce rapid repeated taps of the same key into a "×N" counter instead
    /// of separate keycaps.
    pub count_taps: bool,

    /// Maximum number of keycaps shown at once. Set to 1 to show only the last
    /// key/combination pressed.
    pub max_keys: usize,

    /// Predefined position on a 3x3 grid of the target monitor: `1` = top-left …
    /// `5` = center … `9` = bottom-right. `0` = free (use `x`/`y`). When set, the
    /// keycaps are centered in that grid cell.
    pub grid_cell: u8,

    /// Whether the overlay can be dragged to a custom position. Disable (e.g. via
    /// the `--dragDisabled` launch flag) to lock it and avoid accidental moves.
    pub drag_enabled: bool,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            monitor_id: String::new(), // empty = use primary
            x: 100,
            y: 100,
            anchor: Anchor::BottomLeft,
            style: "keycap".into(),
            duration_ms: 1500,
            font_size: 32,
            label_mode: LabelMode::Result,
            show_modifiers_alone: false,
            count_taps: true,
            max_keys: 8,
            grid_cell: 0,
            drag_enabled: true,
        }
    }
}

/// How a key is labeled on the overlay.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LabelMode {
    /// Show the character the keys produced, with Shift/AltGr absorbed into it:
    /// `~`, `A`, `!`. Plain shortcuts (Ctrl/Win) still show as combinations.
    Result,
    /// Always show the physical keys pressed with modifier prefixes: `AltGr++`,
    /// `Shift+1`, `Ctrl+C`.
    Combination,
}

/// How content is anchored inside the overlay window.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Privacy filtering rules.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterConfig {
    /// Which filter mode is active.
    pub mode: FilterMode,

    /// Application executable names (without path, e.g. "WindowsTerminal.exe")
    /// where the overlay should be completely silent regardless of mode.
    /// Resolved against GetForegroundWindow at event time.
    pub app_blocklist: Vec<String>,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            mode: FilterMode::All,
            // Sensible defaults: hide overlay in apps where users typically type sensitive data
            app_blocklist: vec![
                "1Password.exe".into(),
                "Bitwarden.exe".into(),
                "KeePass.exe".into(),
                "KeePassXC.exe".into(),
            ],
        }
    }
}

/// Global keyboard shortcuts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeysConfig {
    /// Shortcut to toggle privacy mode (clear overlay + suppress new events).
    /// Format: "Ctrl+Alt+P", "Win+F10", etc.
    pub toggle_privacy: String,

    /// Shortcut to enter position-edit mode.
    pub edit_position: String,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            toggle_privacy: "Ctrl+Alt+P".into(),
            edit_position: "Ctrl+Alt+E".into(),
        }
    }
}
