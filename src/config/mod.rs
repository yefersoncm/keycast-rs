//! Configuration management.
//!
//! Configuration lives at `%APPDATA%\KeyCast\config.toml`. The file is
//! auto-created with defaults on first run. We use TOML because it's
//! comment-friendly (so users can edit it by hand) and serde-supported.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod schema;
pub use schema::*;

/// Top-level configuration structure persisted to disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)] // missing fields fall back to Default::default()
pub struct Config {
    pub overlay: OverlayConfig,
    pub filter: FilterConfig,
    pub hotkeys: HotkeysConfig,
    pub telemetry: TelemetryConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            overlay: OverlayConfig::default(),
            filter: FilterConfig::default(),
            hotkeys: HotkeysConfig::default(),
            telemetry: TelemetryConfig::default(),
        }
    }
}

impl Config {
    /// The KeyCast data directory: %APPDATA%\KeyCast. Holds `config.toml` and,
    /// when telemetry is opted into, the local event log.
    pub fn dir() -> Result<PathBuf> {
        let mut path = dirs::config_dir()
            .context("Could not determine config directory (no %APPDATA%?)")?;
        path.push("KeyCast");
        Ok(path)
    }

    /// Path to the config file: %APPDATA%\KeyCast\config.toml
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
                log::warn!("Config at {} is malformed: {}. Using defaults.", path.display(), e);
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

        let text = toml::to_string_pretty(self)
            .context("Failed to serialize config to TOML")?;

        std::fs::write(&path, text)
            .with_context(|| format!("Failed to write {}", path.display()))?;

        log::debug!("Config saved to {}", path.display());
        Ok(())
    }
}
