//! Configuration management.
//!
//! Configuration lives at `%APPDATA%\KeyCast\config.toml`. The file is
//! auto-created with defaults on first run. We use TOML because it's
//! comment-friendly (so users can edit it by hand) and serde-supported.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use toml::Value;

use crate::filter::FilterMode;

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

    /// Load config for start-up. A missing file is created with defaults; see
    /// [`Config::load_from`] for invalid files.
    pub fn load_or_default() -> Result<Self> {
        Ok(Self::load_from(&Self::path()?)?.config)
    }

    /// Load `path`, creating it with defaults if it doesn't exist.
    ///
    /// An invalid value costs only that setting ([`FileState::Repaired`]). A
    /// file that isn't TOML at all gives defaults ([`FileState::Unreadable`])
    /// and is left alone: [`Config::save_to`] refuses to overwrite it.
    pub fn load_from(path: &Path) -> Result<Loaded> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                log::info!("No config found at {}, creating defaults", path.display());
                let config = Self::default();
                config.save_to(path)?;
                return Ok(Loaded {
                    config,
                    state: FileState::Valid,
                });
            }
            // Not UTF-8: as unusable as a syntax error.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                log::warn!(
                    "Config at {} is not text: {e}. Using defaults.",
                    path.display()
                );
                return Ok(Loaded {
                    config: Self::default(),
                    state: FileState::Unreadable(e.to_string()),
                });
            }
            Err(e) => return Err(e).with_context(|| format!("Failed to read {}", path.display())),
        };

        let loaded = Self::parse(&text);
        match &loaded.state {
            FileState::Valid => log::debug!("Config loaded from {}", path.display()),
            FileState::Repaired(fields) => log::warn!(
                "Config at {}: invalid value in {}; using the default there",
                path.display(),
                fields.join(", ")
            ),
            FileState::Unreadable(e) => log::warn!(
                "Config at {} is malformed: {e}. Using defaults; the file is left as it is.",
                path.display()
            ),
        }
        Ok(loaded)
    }

    /// Parse the text of a config file, keeping every setting that can be read.
    pub fn parse(text: &str) -> Loaded {
        let table = match toml::from_str::<toml::Table>(text) {
            Ok(table) => table,
            Err(e) => {
                return Loaded {
                    config: Self::default(),
                    state: FileState::Unreadable(e.to_string()),
                }
            }
        };
        if let Ok(config) = Value::Table(table.clone()).try_into::<Self>() {
            return Loaded {
                config,
                state: FileState::Valid,
            };
        }
        let mut bad = Vec::new();
        let readable: toml::Table = table
            .into_iter()
            .filter_map(|(key, value)| {
                let value = readable_part(&mut vec![key.clone()], value, &mut bad)?;
                Some((key, value))
            })
            .collect();
        match Value::Table(readable).try_into::<Self>() {
            Ok(mut config) => {
                // The default mode shows everything; when the chosen one can't
                // be read, show the least.
                if bad
                    .iter()
                    .any(|name| name == "filter.mode" || name == "filter")
                {
                    config.filter.mode = FilterMode::Hotkeys;
                }
                Loaded {
                    config,
                    state: FileState::Repaired(bad),
                }
            }
            Err(e) => Loaded {
                config: Self::default(),
                state: FileState::Unreadable(e.to_string()),
            },
        }
    }

    /// Change the config file at `path`: load it, `apply` the change, save it.
    /// Fails, writing nothing, when the file is unreadable.
    pub fn update_at(path: &Path, apply: impl FnOnce(&mut Self)) -> Result<()> {
        let mut config = Self::load_from(path)?.config;
        apply(&mut config);
        config.save_to(path)
    }

    /// Serialize and write the config to `path`, creating parent directories as
    /// needed. A file that isn't valid TOML is never overwritten; one with
    /// invalid values is first copied to `config.invalid.toml`.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        protect_existing(path)?;

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create {}", parent.display()))?;
        }

        let text = toml::to_string_pretty(self).context("Failed to serialize config to TOML")?;

        std::fs::write(path, text)
            .with_context(|| format!("Failed to write {}", path.display()))?;

        log::debug!("Config saved to {}", path.display());
        Ok(())
    }
}

/// A loaded config and how much of its file could be read.
#[derive(Debug)]
pub struct Loaded {
    pub config: Config,
    pub state: FileState,
}

/// How much of a config file could be read.
#[derive(Debug, PartialEq, Eq)]
pub enum FileState {
    Valid,
    /// These settings were invalid; everything else was kept.
    Repaired(Vec<String>),
    /// Not TOML: the config holds defaults and the file must not be overwritten.
    Unreadable(String),
}

/// Whether `value`, alone at `path` in an otherwise empty file, can be read.
fn fits(path: &[String], value: &Value) -> bool {
    let nested = path.iter().rev().fold(value.clone(), |inner, key| {
        Value::Table(std::iter::once((key.clone(), inner)).collect())
    });
    nested.try_into::<Config>().is_ok()
}

/// What can be read of the setting at `path`, adding to `bad` what can't.
/// The privacy lists keep every readable entry, so that one bad entry never
/// empties them; with none readable, the default list applies.
fn readable_part(path: &mut Vec<String>, value: Value, bad: &mut Vec<String>) -> Option<Value> {
    if fits(path, &value) {
        return Some(value);
    }
    let name = path.join(".");
    let list = matches!(
        name.as_str(),
        "filter.app_blocklist" | "filter.window_title_blocklist" | "filter.app_rules"
    );
    match value {
        Value::Table(table) => {
            let kept: toml::Table = table
                .into_iter()
                .filter_map(|(key, value)| {
                    path.push(key.clone());
                    let value = readable_part(path, value, bad);
                    path.pop();
                    Some((key, value?))
                })
                .collect();
            let kept = Value::Table(kept);
            if fits(path, &kept) {
                return Some(kept);
            }
        }
        Value::Array(items) if list => {
            bad.push(name);
            let kept: Vec<Value> = items
                .into_iter()
                .filter_map(|mut item| {
                    if fits(path, &Value::Array(vec![item.clone()])) {
                        return Some(item);
                    }
                    // A rule with a bad action keeps its app, with the default.
                    item.as_table_mut()?.remove("action");
                    fits(path, &Value::Array(vec![item.clone()])).then_some(item)
                })
                .collect();
            return (!kept.is_empty()).then_some(Value::Array(kept));
        }
        // `app_blocklist = "x.exe"`: block it besides the default list.
        Value::String(entry) if list => {
            let defaults = Value::try_from(Config::default()).ok()?;
            let mut entries = defaults.get("filter")?.get(&path[1])?.as_array()?.clone();
            entries.push(Value::String(entry));
            bad.push(name);
            let entries = Value::Array(entries);
            return fits(path, &entries).then_some(entries);
        }
        _ => {}
    }
    bad.push(name);
    None
}

/// Guard the file about to be overwritten: refuse if it isn't TOML, keep a copy
/// if it has values that would be lost.
fn protect_existing(path: &Path) -> Result<()> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("Failed to read {}", path.display())),
    };
    match std::str::from_utf8(&bytes).map(|text| Config::parse(text).state) {
        Ok(FileState::Valid) => Ok(()),
        Ok(FileState::Repaired(_)) => back_up(path, &bytes),
        _ => anyhow::bail!("{} is not valid TOML; not overwriting it", path.display()),
    }
}

/// Copy `bytes` to `config.invalid.toml` beside `path` (`config.invalid.2.toml`
/// and so on if that holds something else).
fn back_up(path: &Path, bytes: &[u8]) -> Result<()> {
    for n in 1..1000 {
        let suffix = if n == 1 {
            "invalid.toml".to_string()
        } else {
            format!("invalid.{n}.toml")
        };
        let copy = path.with_extension(suffix);
        match std::fs::read(&copy) {
            Ok(existing) if existing == bytes => return Ok(()),
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::write(&copy, bytes)
                    .with_context(|| format!("Failed to write {}", copy.display()))?;
                log::warn!("Kept a copy of the invalid config at {}", copy.display());
                return Ok(());
            }
            Err(e) => return Err(e).with_context(|| format!("Failed to read {}", copy.display())),
        }
    }
    anyhow::bail!("too many invalid config copies beside {}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::{FilterMode, SmartAction};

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

    fn file(dir: &TempDir, text: &str) -> PathBuf {
        let path = dir.0.join("config.toml");
        std::fs::write(&path, text).unwrap();
        path
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn one_bad_value_costs_only_that_value_and_keeps_a_copy() {
        let dir = TempDir::new("bad_value");
        let text = "[overlay]\nx = 640\nkeyboard_highlight = \"both\"\nduration_ms = \"long\"\n\
                    keyboard_legends = \"mac\"\n[overlay.theme]\nlit_bg = 3\ntext = [1, 2, 3, 4]\n\
                    [hotkeys]\nclear_overlay = \"F9\"\n";
        let path = file(&dir, text);
        let loaded = Config::load_from(&path).unwrap();
        let FileState::Repaired(mut bad) = loaded.state else {
            panic!("{:?}", loaded.state);
        };
        bad.sort();
        assert_eq!(
            bad,
            [
                "overlay.duration_ms",
                "overlay.keyboard_highlight",
                "overlay.theme.lit_bg"
            ]
        );
        let cfg = loaded.config;
        assert_eq!(cfg.overlay.x, 640);
        assert_eq!(cfg.overlay.keyboard_legends, KeyLegends::Mac);
        assert_eq!(cfg.overlay.keyboard_highlight, KeyHighlight::Fill);
        assert_eq!(cfg.overlay.duration_ms, 1500);
        assert_eq!(cfg.overlay.theme.text, [1, 2, 3, 4]);
        assert_eq!(cfg.overlay.theme.lit_bg, ThemeConfig::default().lit_bg);
        assert_eq!(cfg.hotkeys.clear_overlay, "F9");
        assert_eq!(read(&path), text, "loading never writes");

        Config::update_at(&path, |c| c.overlay.y = 7).unwrap();
        let copy = dir.0.join("config.invalid.toml");
        assert_eq!(read(&copy), text);
        let saved = Config::load_from(&path).unwrap();
        assert_eq!(saved.state, FileState::Valid);
        assert_eq!((saved.config.overlay.x, saved.config.overlay.y), (640, 7));

        // The same bad file again reuses the copy; another one gets its own.
        std::fs::write(&path, text).unwrap();
        Config::update_at(&path, |_| {}).unwrap();
        assert!(!dir.0.join("config.invalid.2.toml").exists());
        let other = "[overlay]\nx = \"left\"\n";
        std::fs::write(&path, other).unwrap();
        Config::update_at(&path, |_| {}).unwrap();
        assert_eq!(read(&copy), text);
        assert_eq!(read(&dir.0.join("config.invalid.2.toml")), other);
    }

    #[test]
    fn syntax_errors_are_never_overwritten() {
        let dir = TempDir::new("syntax");
        let broken = "[overlay]\nx = 640\ny = = 2\n";
        let path = file(&dir, broken);
        let loaded = Config::load_from(&path).unwrap();
        assert!(matches!(loaded.state, FileState::Unreadable(_)));
        assert_eq!(loaded.config.overlay.x, 100);
        assert!(Config::update_at(&path, |c| c.overlay.x = 1).is_err());
        assert!(Config::default().save_to(&path).is_err());
        assert_eq!(read(&path), broken);

        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(Config::default().save_to(&path).is_err());
    }

    #[test]
    fn missing_file_is_created_with_defaults() {
        let dir = TempDir::new("missing");
        let path = dir.0.join("sub").join("config.toml");
        assert_eq!(Config::load_from(&path).unwrap().state, FileState::Valid);
        assert_eq!(Config::parse(&read(&path)).state, FileState::Valid);
    }

    #[test]
    fn bad_privacy_values_never_weaken_what_is_readable() {
        let cfg = Config::parse(
            "[filter]\nmode = \"smart\"\napp_blocklist = [\"secret.exe\", 5]\n\
             window_title_blocklist = [\"Password\", false]\nsmart_default = \"loud\"\n\
             app_rules = [{ app = \"a.exe\", action = \"loud\" }, { app = 3 }, \
             { app = \"b.exe\", action = \"show\" }]\n",
        )
        .config;
        assert_eq!(cfg.filter.mode, FilterMode::Smart);
        assert_eq!(cfg.filter.app_blocklist, ["secret.exe"]);
        assert_eq!(cfg.filter.window_title_blocklist, ["Password"]);
        assert_eq!(cfg.filter.smart_default, SmartAction::Hotkeys);
        let rules: Vec<_> = cfg
            .filter
            .app_rules
            .iter()
            .map(|r| (r.app.as_str(), r.action))
            .collect();
        assert_eq!(
            rules,
            [
                ("a.exe", SmartAction::Hotkeys),
                ("b.exe", SmartAction::Show)
            ]
        );

        let defaults = FilterConfig::default().app_blocklist;
        for unreadable in ["app_blocklist = 5", "app_blocklist = [1, 2]"] {
            let cfg = Config::parse(&format!("[filter]\nmode = \"hotkeys\"\n{unreadable}\n"));
            assert_eq!(cfg.config.filter.app_blocklist, defaults, "{unreadable}");
            assert_eq!(cfg.config.filter.mode, FilterMode::Hotkeys);
        }
        let cfg = Config::parse("[filter]\napp_blocklist = \"secret.exe\"\n").config;
        assert_eq!(cfg.filter.app_blocklist.len(), defaults.len() + 1);
        assert!(cfg.filter.app_blocklist.contains(&"secret.exe".to_string()));

        let cfg = Config::parse("filter = 3\n[overlay]\nx = 9\n").config;
        assert_eq!(cfg.filter.app_blocklist, defaults);
        assert_eq!(cfg.overlay.x, 9);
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

    #[test]
    fn unreadable_filter_mode_shows_the_least() {
        for text in ["[filter]\nmode = \"hotkey\"\n", "filter = \"smart\"\n"] {
            let loaded = Config::parse(text);
            assert!(matches!(loaded.state, FileState::Repaired(_)), "{text}");
            assert_eq!(loaded.config.filter.mode, FilterMode::Hotkeys, "{text}");
            assert!(!loaded.config.filter.app_blocklist.is_empty());
        }
        assert_eq!(Config::parse("").config.filter.mode, FilterMode::All);
    }
}
