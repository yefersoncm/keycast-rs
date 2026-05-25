//! Privacy filtering.
//!
//! Decides which keystrokes are shown on the overlay based on:
//!   1. The configured filter mode (All / Hotkeys / Smart)
//!   2. The current foreground application (blocklist)
//!   3. A runtime privacy toggle (instant on/off via hotkey)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::events::HookEvent;

/// Filter strictness level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilterMode {
    /// Show every keystroke. Most permissive — useful for tutorials.
    All,

    /// Only show keystrokes that include a modifier (Ctrl/Alt/Win/Shift)
    /// or that are non-character keys (F1-F12, Esc, Tab, arrows, etc.).
    /// Plain text typing is hidden — passwords stay private.
    Hotkeys,

    /// Hotkeys mode + foreground-app blocklist + (future) per-app rules.
    Smart,
}

impl Default for FilterMode {
    fn default() -> Self {
        FilterMode::All
    }
}

/// Filter that decides whether an event should reach the overlay.
pub struct Filter {
    mode: FilterMode,
    app_blocklist: Vec<String>,
    /// Runtime privacy switch, shared with the tray (and later a global hotkey).
    /// When set, no events pass — the overlay goes silent without restarting.
    paused: Arc<AtomicBool>,
}

impl Filter {
    pub fn new(mode: FilterMode, app_blocklist: Vec<String>, paused: Arc<AtomicBool>) -> Self {
        Self {
            mode,
            app_blocklist,
            paused,
        }
    }

    /// Decide whether the given event should be shown on the overlay.
    pub fn allows(&self, event: &HookEvent) -> bool {
        if self.paused.load(Ordering::Relaxed) {
            return false;
        }

        // TODO Hito 6: implement foreground-window check using GetForegroundWindow
        // For now app_blocklist is unused; once Smart mode lands we resolve
        // GetForegroundWindow -> module file name -> compare against blocklist
        let _ = &self.app_blocklist;

        match self.mode {
            FilterMode::All => true,
            FilterMode::Hotkeys => is_hotkey_worthy(event),
            FilterMode::Smart => is_hotkey_worthy(event), // app check added in Hito 6
        }
    }
}

/// Returns true if the event represents either a modifier-combo or a
/// non-character key (the kinds of keys we want visible in Hotkeys mode).
fn is_hotkey_worthy(event: &HookEvent) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    // Any combo with Ctrl/Alt/Win counts as a hotkey.
    // Shift alone doesn't (shift+letter is just capitalization, not a shortcut).
    if event.modifiers.ctrl || event.modifiers.alt || event.modifiers.win {
        return true;
    }

    // Function keys
    if (VK_F1 as u32..=VK_F24 as u32).contains(&event.vk_code) {
        return true;
    }

    // Navigation and editing keys that aren't text input
    let special_keys: &[u16] = &[
        VK_ESCAPE, VK_TAB, VK_RETURN, VK_BACK, VK_DELETE, VK_INSERT, VK_HOME, VK_END,
        VK_PRIOR, VK_NEXT, VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_PRINT, VK_SNAPSHOT,
        VK_SCROLL, VK_PAUSE, VK_CAPITAL, VK_NUMLOCK,
    ];

    special_keys.iter().any(|&k| k as u32 == event.vk_code)
}
