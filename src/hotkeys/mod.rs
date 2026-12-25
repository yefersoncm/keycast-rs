//! Global keyboard shortcuts handling.
//!
//! Registers system-wide hotkeys via the `global-hotkey` crate, then polls the
//! global event channel each loop turn to react. We hand back the registered
//! manager (kept alive for the app's lifetime) plus the hotkey ids so the
//! overlay can match an incoming event to the action it should trigger.

use anyhow::{Context, Result};
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::config::HotkeysConfig;

/// The registered hotkeys plus the action ids the overlay reacts to. The
/// manager is held only to keep the OS registration alive — drop it and the
/// shortcuts go away.
pub struct Registered {
    _manager: GlobalHotKeyManager,
    pub toggle_privacy: Option<u32>,
    pub clear_overlay: Option<u32>,
    pub edit_position: Option<u32>,
    pub toggle_display_mode: Option<u32>,
}

impl Registered {
    /// Register the configured shortcuts. Each binding can fail independently
    /// (already-taken combos, parse errors); a failure logs a warning and the
    /// other bindings still come up so the user gets partial functionality.
    pub fn build(cfg: &HotkeysConfig) -> Result<Self> {
        let manager = GlobalHotKeyManager::new().context("create global hotkey manager")?;
        let toggle_privacy = register_one(&manager, "toggle_privacy", &cfg.toggle_privacy);
        let clear_overlay = register_one(&manager, "clear_overlay", &cfg.clear_overlay);
        let edit_position = register_one(&manager, "edit_position", &cfg.edit_position);
        let toggle_display_mode =
            register_one(&manager, "toggle_display_mode", &cfg.toggle_display_mode);
        Ok(Self {
            _manager: manager,
            toggle_privacy,
            clear_overlay,
            edit_position,
            toggle_display_mode,
        })
    }

    /// Drain any pressed-state hotkey events into a `Vec<u32>` of ids the caller
    /// can match against `toggle_privacy` / `clear_overlay`. Released-state
    /// events are dropped — we trigger once per press.
    pub fn drain_pressed() -> Vec<u32> {
        let mut out = Vec::new();
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if matches!(ev.state(), HotKeyState::Pressed) {
                out.push(ev.id());
            }
        }
        out
    }
}

/// Try to register one shortcut. Returns its id on success, or `None` (with a
/// warning) on parse / OS registration failure.
fn register_one(manager: &GlobalHotKeyManager, name: &str, spec: &str) -> Option<u32> {
    let spec = spec.trim();
    if spec.is_empty() {
        log::info!("Hotkey '{name}' disabled (empty)");
        return None;
    }
    let normalized = normalize(spec);
    let hk: HotKey = match normalized.parse() {
        Ok(h) => h,
        Err(e) => {
            log::warn!("Hotkey '{name}' = {spec:?} failed to parse: {e}");
            return None;
        }
    };
    match manager.register(hk) {
        Ok(()) => {
            log::info!("Registered hotkey '{name}' = {spec}");
            Some(hk.id())
        }
        Err(e) => {
            log::warn!("Hotkey '{name}' = {spec:?} failed to register: {e}");
            None
        }
    }
}

/// Map our shortcut spelling to the one `global-hotkey` understands. The crate
/// uses "Super" for the Win key; we accept "Win" in the config because that's
/// what Windows users expect to type. All other tokens pass through unchanged
/// (the parser is case-insensitive for modifier names anyway).
fn normalize(spec: &str) -> String {
    spec.split('+')
        .map(|tok| {
            let t = tok.trim();
            if t.eq_ignore_ascii_case("Win") {
                "Super".to_string()
            } else {
                t.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_maps_win_to_super() {
        assert_eq!(normalize("Win+F10"), "Super+F10");
        assert_eq!(normalize("Ctrl+Alt+P"), "Ctrl+Alt+P");
        assert_eq!(normalize("win+shift+a"), "Super+shift+a");
    }

    #[test]
    fn normalize_preserves_non_win_tokens() {
        assert_eq!(normalize("Shift+ArrowUp"), "Shift+ArrowUp");
    }
}
