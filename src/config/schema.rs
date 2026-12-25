//! Configuration schema: typed structs for each section of the config file.

use serde::{Deserialize, Serialize};

use crate::filter::{AppRule, FilterMode, SmartAction};
use crate::keyboard::DEFAULT_LAYOUT_ID;

/// Minimum allowed scale factor for Keyboard Mode.
pub const KEYBOARD_SCALE_MIN: f32 = 0.5;

/// Maximum allowed scale factor for Keyboard Mode.
pub const KEYBOARD_SCALE_MAX: f32 = 4.0;

/// Write an `f32` rounded to two decimals, so `config.toml` stays readable.
fn serialize_two_decimals<S: serde::Serializer>(value: &f32, ser: S) -> Result<S::Ok, S::Error> {
    let rounded = (f64::from(*value) * 100.0).round() / 100.0;
    // Formatting through the shortest `f64` text drops the f32 noise.
    let clean: f64 = format!("{rounded:.2}").parse().unwrap_or(rounded);
    ser.serialize_f64(clean)
}

/// Range of `keyboard_rgb_speed`.
pub const KEYBOARD_RGB_SPEED_MIN: f32 = 0.25;
pub const KEYBOARD_RGB_SPEED_MAX: f32 = 4.0;

/// Clamp `keyboard_rgb_speed` from `config.toml` into `0.25..=4.0`.
pub fn sanitize_keyboard_rgb_speed(speed: f32) -> f32 {
    if speed.is_finite() {
        speed.clamp(KEYBOARD_RGB_SPEED_MIN, KEYBOARD_RGB_SPEED_MAX)
    } else {
        1.0
    }
}

/// Clamp `keyboard_rgb_brightness` from `config.toml` into `0.0..=1.0`.
pub fn sanitize_keyboard_rgb_brightness(brightness: f32) -> f32 {
    if brightness.is_finite() {
        brightness.clamp(0.0, 1.0)
    } else {
        DEFAULT_RGB_BRIGHTNESS
    }
}

/// Default `keyboard_rgb_brightness`.
pub const DEFAULT_RGB_BRIGHTNESS: f32 = 0.7;

/// Most combinations the banner above the on-screen keyboard can show.
pub const KEYBOARD_MAX_KEYS_MAX: usize = 20;

/// Clamp `keyboard_max_keys` from `config.toml` into `1..=20`.
pub fn sanitize_keyboard_max_keys(count: usize) -> usize {
    count.clamp(1, KEYBOARD_MAX_KEYS_MAX)
}

/// Clamp an arbitrary scale value from `config.toml` into a safe, finite range.
pub fn sanitize_keyboard_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(KEYBOARD_SCALE_MIN, KEYBOARD_SCALE_MAX)
    } else {
        1.0
    }
}

/// What the overlay renders on screen.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DisplayMode {
    /// Traditional floating keycaps for recently pressed keys.
    #[default]
    Keys,
    /// Full on-screen keyboard that highlights held keys in real time.
    Keyboard,
}

/// Which legends the on-screen keyboard shows. A display choice only: it does
/// not depend on the operating system KeyCast runs on.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum KeyLegends {
    /// Windows names: `ctrl`, Windows logo, `alt`.
    Windows,
    /// macOS names and symbols: `control`, `option`, `command`, `delete`, `return`.
    Mac,
    /// As printed on the physical keyboard, with both Mac and Windows legends.
    #[default]
    Real,
}

impl KeyLegends {
    /// All options, in the order shown on the keyboard's selector.
    pub const ALL: [KeyLegends; 3] = [KeyLegends::Windows, KeyLegends::Mac, KeyLegends::Real];
}

/// How the on-screen keyboard shows that a key is pressed.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum KeyHighlight {
    /// The whole keycap lights in the theme's accent color.
    #[default]
    Fill,
    /// Only the key's content (letters, symbols, icons) glows green, like the
    /// Caps Lock LED; the keycap keeps its resting look.
    Legend,
}

impl KeyHighlight {
    /// All styles, in the order Settings and the tray menu offer them.
    pub const ALL: [KeyHighlight; 2] = [KeyHighlight::Fill, KeyHighlight::Legend];

    /// Name shown in Settings and in the tray menu.
    pub fn label(self) -> &'static str {
        match self {
            // "Resaltada", not "azul": the color is the theme's accent.
            KeyHighlight::Fill => "Tecla resaltada",
            KeyHighlight::Legend => "Contenido en verde",
        }
    }
}

/// Lighting around the keys of the on-screen keyboard, as on a backlit
/// keyboard. Independent from [`KeyHighlight`].
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RgbEffect {
    /// No lighting.
    #[default]
    Off,
    /// One steady color.
    Static,
    /// That color pulsing.
    Breathing,
    /// Rainbow hues travelling across the board.
    Wave,
    /// Dark until a key is pressed: its surroundings light in the chosen
    /// color, spread to the neighbors and fade.
    Reactive,
}

impl RgbEffect {
    /// All effects, in the order Settings and the tray menu offer them.
    pub const ALL: [RgbEffect; 5] = [
        RgbEffect::Off,
        RgbEffect::Static,
        RgbEffect::Breathing,
        RgbEffect::Wave,
        RgbEffect::Reactive,
    ];

    /// Name shown in Settings and in the tray menu.
    pub fn label(self) -> &'static str {
        match self {
            RgbEffect::Off => "Apagado",
            RgbEffect::Static => "Fijo",
            RgbEffect::Breathing => "Respiración",
            RgbEffect::Wave => "Ola arcoíris",
            RgbEffect::Reactive => "Reactivo",
        }
    }

    /// Whether it is drawn in `keyboard_rgb_color`.
    pub fn uses_color(self) -> bool {
        matches!(
            self,
            RgbEffect::Static | RgbEffect::Breathing | RgbEffect::Reactive
        )
    }

    /// Whether it changes over time, so `keyboard_rgb_speed` matters.
    pub fn is_animated(self) -> bool {
        matches!(
            self,
            RgbEffect::Breathing | RgbEffect::Wave | RgbEffect::Reactive
        )
    }
}

/// Whether a generic on-screen keyboard shows its numeric keypad.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NumpadMode {
    /// Shown once a numeric keypad key has been pressed (remembered in
    /// `keyboard_numpad_detected`).
    #[default]
    Auto,
    /// Always shown.
    Show,
    /// Never shown.
    Hide,
}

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

    /// Window size `[width, height]` when `x`/`y` were last chosen (written by
    /// KeyCast; `[0, 0]` = unknown). A window that has since grown is shown
    /// shifted to fit its monitor, without changing `x`/`y`.
    pub placed_size: [u32; 2],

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

    /// Colors used by the renderer for keycaps and text.
    pub theme: ThemeConfig,

    /// Keycap corner radius in pixels.
    pub radius: f32,

    /// Horizontal padding inside a keycap, in pixels.
    pub pad_x: f32,

    /// Vertical padding inside a keycap, in pixels.
    pub pad_y: f32,

    /// Space between adjacent keycaps, in pixels.
    pub gap: f32,

    /// Entrance fade-in duration in milliseconds (0 = appear instantly).
    pub fade_in_ms: u32,

    /// Release fade-out duration in milliseconds (0 = disappear instantly).
    pub fade_out_ms: u32,

    /// How far a keycap drifts upward over its fade-out, in pixels (0 = no rise).
    pub rise_px: f32,

    /// When true, pressing a modifier or text key while another modifier/chord
    /// keycap is still held replaces the existing keycap instead of stacking a
    /// new one. Useful for chord-heavy demos so "Ctrl+Shift+S" appears as one
    /// keycap growing in place rather than three stacked.
    pub coalesce_modifiers: bool,

    /// When true, keycaps never fade out — they stay visible until pushed off
    /// the right edge by newer presses (limited by `max_keys`). Pair with
    /// `max_keys = 1` for a "last key only" demo mode.
    pub keep_until_pushed: bool,

    /// Whether to render loose keycaps (`"keys"`) or a full live keyboard
    /// (`"keyboard"`). Defaults to `"keys"` to preserve existing behavior.
    pub display_mode: DisplayMode,

    /// Keyboard layout identifier used when `display_mode = "keyboard"`:
    /// `"auto"` (the MX Keys Mini when one is found over HID++, otherwise the
    /// generic keyboard of the active Windows layout), `"generic-us"`,
    /// `"generic-es-la"`, `"generic-es"` or `"compact-us"` (MX Keys Mini).
    pub keyboard_layout: String,

    /// The layout `"auto"` last resolved to, kept so the keyboard keeps its
    /// shape at start-up until the keyboard is detected again. Written by
    /// KeyCast; empty until the first resolution.
    pub keyboard_auto_layout: String,

    /// Numeric keypad of the generic keyboards: `"auto"` (shown once one has
    /// been used), `"show"` or `"hide"`.
    pub keyboard_numpad: NumpadMode,

    /// Whether a numeric keypad key has been pressed (written by KeyCast; with
    /// `keyboard_numpad = "auto"` the keypad is shown from then on).
    pub keyboard_numpad_detected: bool,

    /// Scale multiplier (`0.5`–`4.0`) applied to the on-screen keyboard.
    /// Saved with two decimals (`1.53`, not `1.5299999713897705`).
    #[serde(serialize_with = "serialize_two_decimals")]
    pub keyboard_scale: f32,

    /// Show the latest key/chord label (e.g. `"Ctrl+Shift+T"`) in a banner
    /// above the on-screen keyboard.
    pub keyboard_show_combo: bool,

    /// How many of the latest key/chord labels the banner above the on-screen
    /// keyboard shows (`1`–`20`), like `max_keys` in `"keys"` mode.
    pub keyboard_max_keys: usize,

    /// Legends drawn on the on-screen keyboard: `"windows"`, `"mac"` or
    /// `"real"` (as printed on the physical keyboard).
    pub keyboard_legends: KeyLegends,

    /// How a pressed key is shown on the on-screen keyboard: `"fill"` (accent
    /// keycap) or `"legend"` (green content only).
    pub keyboard_highlight: KeyHighlight,

    /// Lighting around the keys of the on-screen keyboard: `"off"`,
    /// `"static"`, `"breathing"`, `"wave"` or `"reactive"`.
    pub keyboard_rgb: RgbEffect,

    /// Color (RGB) of the `static`, `breathing` and `reactive` lighting.
    pub keyboard_rgb_color: [u8; 3],

    /// Speed multiplier (`0.25`–`4.0`) of the animated lighting effects.
    #[serde(serialize_with = "serialize_two_decimals")]
    pub keyboard_rgb_speed: f32,

    /// Brightness (`0.0`–`1.0`) of the lighting.
    #[serde(serialize_with = "serialize_two_decimals")]
    pub keyboard_rgb_brightness: f32,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            monitor_id: String::new(), // empty = use primary
            x: 100,
            y: 100,
            placed_size: [0, 0],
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
            theme: ThemeConfig::default(),
            radius: 10.0,
            pad_x: 14.0,
            pad_y: 9.0,
            gap: 10.0,
            fade_in_ms: 80,
            fade_out_ms: 350,
            rise_px: 8.0,
            coalesce_modifiers: false,
            keep_until_pushed: false,
            display_mode: DisplayMode::Keys,
            keyboard_layout: DEFAULT_LAYOUT_ID.into(),
            keyboard_auto_layout: String::new(),
            keyboard_numpad: NumpadMode::Auto,
            keyboard_numpad_detected: false,
            keyboard_scale: 1.0,
            keyboard_show_combo: true,
            keyboard_max_keys: 1,
            keyboard_legends: KeyLegends::Real,
            keyboard_highlight: KeyHighlight::Fill,
            keyboard_rgb: RgbEffect::Off,
            // Violet: unlike the blue fill and the green legend.
            keyboard_rgb_color: [176, 72, 255],
            keyboard_rgb_speed: 1.0,
            keyboard_rgb_brightness: DEFAULT_RGB_BRIGHTNESS,
        }
    }
}

/// Color palette used by the renderer. Each entry is a straight (non-premultiplied)
/// RGBA tuple. Defaults match KeyCast's stock dark theme.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ThemeConfig {
    /// Background of a held / lit keycap.
    pub lit_bg: [u8; 4],
    /// Border of a held / lit keycap.
    pub lit_border: [u8; 4],
    /// Background of a released (fading) keycap.
    pub resting_bg: [u8; 4],
    /// Border of a released (fading) keycap.
    pub resting_border: [u8; 4],
    /// Text color (RGBA; alpha is multiplied by the keycap's current opacity).
    pub text: [u8; 4],
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            lit_bg: [40, 42, 52, 240],
            lit_border: [96, 165, 250, 235],
            resting_bg: [24, 24, 27, 230],
            resting_border: [82, 82, 90, 160],
            text: [238, 238, 242, 255],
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

    /// Case-insensitive substrings matched against the foreground window's
    /// title. Any match silences the overlay while that window is in front —
    /// e.g. add "Sign in" or "Password" to hide typing in modal credential
    /// dialogs regardless of which app owns them.
    pub window_title_blocklist: Vec<String>,

    /// Smart-mode per-app rules. While a listed executable owns the foreground,
    /// its action (show all / hotkeys only) overrides `smart_default`. Only used
    /// when `mode` is [`FilterMode::Smart`].
    pub app_rules: Vec<AppRule>,

    /// Smart-mode fallback action for apps without a matching rule. Defaults to
    /// hotkeys-only so plain typing stays private unless an app opts into "show
    /// all" via a rule.
    pub smart_default: SmartAction,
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
            window_title_blocklist: Vec::new(),
            app_rules: Vec::new(),
            smart_default: SmartAction::Hotkeys,
        }
    }
}

/// Global keyboard shortcuts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct HotkeysConfig {
    /// Shortcut to toggle privacy mode (clear overlay + suppress new events).
    /// Format: "Ctrl+Alt+P", "Win+F10", etc. Empty string disables the binding.
    pub toggle_privacy: String,

    /// Shortcut to enter position-edit mode.
    pub edit_position: String,

    /// Shortcut that clears every keycap currently on screen, without changing
    /// the pause state. Useful to wipe a stuck "Ctrl held" indicator. Empty
    /// string disables the binding.
    pub clear_overlay: String,

    /// Shortcut that switches what the overlay shows: loose keycaps
    /// ("Teclas sueltas") or the on-screen keyboard ("Teclado"), and saves
    /// the choice. Empty string disables the binding.
    pub toggle_display_mode: String,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            toggle_privacy: "Ctrl+Alt+P".into(),
            edit_position: "Ctrl+Alt+E".into(),
            clear_overlay: "Ctrl+Alt+C".into(),
            toggle_display_mode: "Ctrl+Alt+K".into(),
        }
    }
}

/// Optional, privacy-first usage telemetry. Everything here is **off by
/// default**: nothing is recorded or transmitted unless the user explicitly
/// opts in. See `src/telemetry` and `PRIVACY.md` for the data model and the
/// guarantees (no keystrokes, no app/window names, no PII).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TelemetryConfig {
    /// Master opt-in. While false the telemetry sink is a hard no-op.
    pub enabled: bool,

    /// Allow batched transmission to `endpoint`. Only honored when `enabled` is
    /// also true — transmission is a second opt-in on top of local logging.
    pub transmit: bool,

    /// Anonymous, random per-install id (UUIDv4). **Not** derived from hardware;
    /// the user can reset it from settings. Empty until the user opts in.
    pub install_id: String,

    /// Which consent version the user accepted. Recording only happens when this
    /// equals the build's `telemetry::CONSENT_VERSION`, so widening the data set
    /// in a future version forces a fresh consent.
    pub consent_version: u32,

    /// Days to keep the local event log before it is trimmed. 0 = keep forever.
    pub retention_days: u32,

    /// Destination URL for opt-in transmission. Empty = never transmit (the log
    /// stays purely local).
    pub endpoint: String,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            transmit: false,
            install_id: String::new(),
            consent_version: 0,
            retention_days: 30,
            endpoint: String::new(),
        }
    }
}
