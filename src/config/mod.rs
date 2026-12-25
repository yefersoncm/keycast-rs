//! Configuration management.
//!
//! Configuration lives at `%APPDATA%\KeyCast\config.toml`. The file is
//! auto-created with defaults on first run. We use TOML because it's
//! comment-friendly (so users can edit it by hand) and serde-supported.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod schema;
pub use schema::*;

/// Marker file that, when present next to the executable, switches KeyCast into
/// **portable mode**: `config.toml` and the telemetry log live beside the .exe
/// instead of in `%APPDATA%`, so the app can travel with its settings (e.g. on a
/// USB stick). The file's contents are ignored — its mere presence is the flag.
pub const PORTABLE_MARKER: &str = "keycast.portable";

/// Directory containing the running executable, if it can be resolved.
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Resolve the data directory from the (optional) executable directory and the
/// (optional) roaming-config directory. A portable marker beside the exe wins;
/// otherwise we use `%APPDATA%\KeyCast`. Pure so the branch logic is testable.
fn resolve_dir(exe_dir: Option<PathBuf>, roaming: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(d) = exe_dir {
        if d.join(PORTABLE_MARKER).exists() {
            return Ok(d);
        }
    }
    let mut path = roaming.context("Could not determine config directory (no %APPDATA%?)")?;
    path.push("KeyCast");
    Ok(path)
}

/// Top-level configuration structure persisted to disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)] // missing fields fall back to Default::default()
#[derive(Default)]
pub struct Config {
    pub overlay: OverlayConfig,
    pub filter: FilterConfig,
    pub hotkeys: HotkeysConfig,
    pub telemetry: TelemetryConfig,
}

impl Config {
    /// The KeyCast data directory. Holds `config.toml` and, when telemetry is
    /// opted into, the local event log. Normally `%APPDATA%\KeyCast`; in
    /// [portable mode](PORTABLE_MARKER) it's the executable's own directory.
    pub fn dir() -> Result<PathBuf> {
        resolve_dir(exe_dir(), dirs::config_dir())
    }

    /// Whether KeyCast is running in portable mode (a [`PORTABLE_MARKER`] file
    /// sits next to the executable). Surfaced in the settings window so the user
    /// can see where their config lives.
    pub fn is_portable() -> bool {
        exe_dir()
            .map(|d| d.join(PORTABLE_MARKER).exists())
            .unwrap_or(false)
    }

    /// Path to the config file (`config.toml`) inside [`Config::dir`].
    pub fn path() -> Result<PathBuf> {
        let mut path = Self::dir()?;
        path.push("config.toml");
        Ok(path)
    }

    /// Load config from disk. If the file doesn't exist or is malformed,
    /// returns defaults and writes them to disk so the user can edit them.
    pub fn load_or_default() -> Result<Self> {
        let path = Self::path()?;

        if !path.exists() {
            log::info!("No config found at {}, creating defaults", path.display());
            let cfg = Self::default();
            cfg.save()?;
            return Ok(cfg);
        }

        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read {}", path.display()))?;

        match toml::from_str::<Self>(&text) {
            Ok(cfg) => {
                log::debug!("Config loaded from {}", path.display());
                Ok(cfg)
            }
            Err(e) => {
                // Don't crash on a malformed config — fall back to defaults but warn loudly.
                // The user's broken file stays on disk so they can fix it.
                log::warn!(
                    "Config at {} is malformed: {}. Using defaults.",
                    path.display(),
                    e
                );
                Ok(Self::default())
            }
        }
    }

    /// Serialize and write the config to disk, creating parent directories as needed.
    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create {}", parent.display()))?;
        }

        let text = toml::to_string_pretty(self).context("Failed to serialize config to TOML")?;

        std::fs::write(&path, text)
            .with_context(|| format!("Failed to write {}", path.display()))?;

        log::debug!("Config saved to {}", path.display());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique temp directory for one test, removed on drop.
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let mut p = std::env::temp_dir();
            p.push(format!("keycast_test_{}_{}", tag, std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn portable_marker_beside_exe_wins() {
        let exe = TempDir::new("portable_exe");
        std::fs::write(exe.0.join(PORTABLE_MARKER), b"").unwrap();
        let roaming = TempDir::new("portable_roaming");

        let dir = resolve_dir(Some(exe.0.clone()), Some(roaming.0.clone())).unwrap();
        assert_eq!(dir, exe.0, "marker present → data dir is the exe dir");
    }

    #[test]
    fn without_marker_uses_roaming_keycast() {
        let exe = TempDir::new("plain_exe"); // no marker file
        let roaming = TempDir::new("plain_roaming");

        let dir = resolve_dir(Some(exe.0.clone()), Some(roaming.0.clone())).unwrap();
        assert_eq!(dir, roaming.0.join("KeyCast"));
    }

    #[test]
    fn no_roaming_and_no_marker_is_an_error() {
        let exe = TempDir::new("noroaming_exe"); // no marker
        assert!(resolve_dir(Some(exe.0.clone()), None).is_err());
    }

    #[test]
    fn legacy_config_without_keyboard_fields_deserializes_with_defaults() {
        let legacy_toml = r#"
[overlay]
x = 320
y = 480
style = "mechanical"
duration_ms = 2000
font_size = 36
label_mode = "combination"
show_modifiers_alone = true

[filter]
mode = "hotkeys"
"#;
        let cfg: Config = toml::from_str(legacy_toml).expect("legacy config must parse");
        assert_eq!(cfg.overlay.x, 320);
        assert_eq!(cfg.overlay.y, 480);
        assert_eq!(cfg.overlay.style, "mechanical");
        assert_eq!(cfg.overlay.font_size, 36);
        assert_eq!(cfg.overlay.display_mode, DisplayMode::Keys);
        assert_eq!(
            cfg.overlay.keyboard_layout,
            crate::keyboard::DEFAULT_LAYOUT_ID
        );
        assert_eq!(cfg.overlay.keyboard_numpad, NumpadMode::Auto);
        assert_eq!(cfg.overlay.keyboard_highlight, KeyHighlight::Fill);
        assert_eq!(cfg.overlay.keyboard_max_keys, 1);
        assert!(!cfg.overlay.keyboard_numpad_detected);
        assert!((cfg.overlay.keyboard_scale - 1.0).abs() < f32::EPSILON);
        assert!(cfg.overlay.keyboard_show_combo);
    }

    #[test]
    fn keyboard_mode_config_round_trips_through_toml() {
        let mut cfg = Config::default();
        cfg.overlay.display_mode = DisplayMode::Keyboard;
        cfg.overlay.keyboard_layout = "compact-us".into();
        cfg.overlay.keyboard_scale = 1.25;
        cfg.overlay.keyboard_show_combo = false;

        let serialized = toml::to_string_pretty(&cfg).expect("serialize config");
        assert!(serialized.contains("display_mode = \"keyboard\""));
        let parsed: Config = toml::from_str(&serialized).expect("re-parse config");
        assert_eq!(parsed.overlay.display_mode, DisplayMode::Keyboard);
        assert_eq!(parsed.overlay.keyboard_layout, "compact-us");
        assert!((parsed.overlay.keyboard_scale - 1.25).abs() < f32::EPSILON);
        assert!(!parsed.overlay.keyboard_show_combo);
    }

    #[test]
    fn keyboard_scale_is_saved_with_two_decimals() {
        let mut cfg = Config::default();
        cfg.overlay.keyboard_scale = 1.53;
        cfg.overlay.keyboard_legends = KeyLegends::Mac;
        let serialized = toml::to_string_pretty(&cfg).expect("serialize config");
        assert!(
            serialized.contains("keyboard_scale = 1.53\n"),
            "{serialized}"
        );
        assert!(serialized.contains("keyboard_legends = \"mac\""));
        let parsed: Config = toml::from_str(&serialized).expect("re-parse config");
        assert!((parsed.overlay.keyboard_scale - 1.53).abs() < 1e-6);
        assert_eq!(parsed.overlay.keyboard_legends, KeyLegends::Mac);
    }

    #[test]
    fn keyboard_rgb_defaults_to_off_round_trips_and_sanitizes() {
        let old: Config = toml::from_str("[overlay]\nkeyboard_legends = \"mac\"\n").unwrap();
        assert_eq!(old.overlay.keyboard_rgb, RgbEffect::Off);
        assert_eq!(old.overlay.keyboard_rgb_color, [176, 72, 255]);
        assert_eq!(old.overlay.keyboard_rgb_speed, 1.0);
        assert_eq!(old.overlay.keyboard_rgb_brightness, DEFAULT_RGB_BRIGHTNESS);
        for (value, text) in
            RgbEffect::ALL
                .into_iter()
                .zip(["off", "static", "breathing", "wave", "reactive"])
        {
            let mut cfg = Config::default();
            cfg.overlay.keyboard_rgb = value;
            cfg.overlay.keyboard_rgb_color = [1, 2, 3];
            cfg.overlay.keyboard_rgb_speed = 2.35;
            cfg.overlay.keyboard_rgb_brightness = 0.45;
            let serialized = toml::to_string(&cfg).unwrap();
            assert!(serialized.contains(&format!("keyboard_rgb = \"{text}\"")));
            assert!(serialized.contains("keyboard_rgb_speed = 2.35\n"));
            assert!(serialized.contains("keyboard_rgb_brightness = 0.45\n"));
            let parsed: Config = toml::from_str(&serialized).unwrap();
            assert_eq!(parsed.overlay.keyboard_rgb, value);
            assert_eq!(parsed.overlay.keyboard_rgb_color, [1, 2, 3]);
            assert!((parsed.overlay.keyboard_rgb_speed - 2.35).abs() < 1e-6);
        }
        assert_eq!(sanitize_keyboard_rgb_speed(0.0), 0.25);
        assert_eq!(sanitize_keyboard_rgb_speed(99.0), 4.0);
        assert_eq!(sanitize_keyboard_rgb_speed(f32::NAN), 1.0);
        assert_eq!(sanitize_keyboard_rgb_brightness(-1.0), 0.0);
        assert_eq!(sanitize_keyboard_rgb_brightness(7.0), 1.0);
        assert_eq!(
            sanitize_keyboard_rgb_brightness(f32::INFINITY),
            DEFAULT_RGB_BRIGHTNESS
        );
    }

    #[test]
    fn keyboard_highlight_defaults_to_fill_and_round_trips() {
        let old: Config = toml::from_str("[overlay]\nkeyboard_legends = \"mac\"\n").unwrap();
        assert_eq!(old.overlay.keyboard_highlight, KeyHighlight::Fill);
        for (value, text) in [
            (KeyHighlight::Fill, "fill"),
            (KeyHighlight::Legend, "legend"),
        ] {
            let mut cfg = Config::default();
            cfg.overlay.keyboard_highlight = value;
            let serialized = toml::to_string(&cfg).unwrap();
            assert!(serialized.contains(&format!("keyboard_highlight = \"{text}\"")));
            let parsed: Config = toml::from_str(&serialized).unwrap();
            assert_eq!(parsed.overlay.keyboard_highlight, value);
        }
    }
}
