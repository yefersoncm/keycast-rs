//! Inter-thread message types.
//!
//! Keeping these in a single module makes the data flow easy to audit:
//! - HookEvent: hook thread -> app logic
//! - RenderCommand: app logic -> overlay thread
//! - UiCommand: settings UI -> app logic (e.g. reload config, toggle privacy)

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::config::LabelMode;

/// Raw event emitted by the keyboard hook.
///
/// We capture both the virtual-key code and the human-readable name so the
/// renderer doesn't need to know about Windows-specific VK_* codes.
#[derive(Debug, Clone)]
pub struct HookEvent {
    /// Windows virtual-key code (VK_*). Useful for filtering by key category.
    pub vk_code: u32,

    /// Label in "result" mode: the character the keys produced, with Shift/AltGr
    /// absorbed (e.g. `~`, `A`, `!`); plain shortcuts stay as combos (`Ctrl+C`).
    pub result_label: String,

    /// Label in "combination" mode: the physical keys with modifier prefixes
    /// (e.g. `AltGr++`, `Shift+1`, `Ctrl+C`). The overlay picks per config.
    pub combo_label: String,

    /// True if this is a key-down event, false for key-up.
    /// (Most overlays only render key-down, but we forward both for flexibility.)
    pub is_down: bool,

    /// Modifier state at the moment of the event.
    pub modifiers: Modifiers,

    /// Timestamp for animation duration calculations.
    pub timestamp: Instant,
}

/// Modifier-key state snapshot.
///
/// We snapshot this at hook time rather than relying on async GetKeyState calls
/// to avoid race conditions between the keystroke and the read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

impl Modifiers {
    pub fn any(&self) -> bool {
        self.ctrl || self.shift || self.alt || self.win
    }
}

/// Commands sent from app logic to the overlay renderer.
#[derive(Debug, Clone)]
pub enum RenderCommand {
    /// A key was pressed. The overlay shows it in a "held" state until the
    /// matching `KeyUp` arrives. `vk_code` identifies the physical key so the
    /// release can be matched even if the modifier state changed in between.
    /// `modifiers` carries the state at press time so the overlay can decide
    /// whether to coalesce this press with a chord-in-progress.
    KeyDown {
        vk_code: u32,
        text: String,
        timestamp: Instant,
        modifiers: Modifiers,
    },

    /// A key was released. The overlay transitions the matching held key to its
    /// "released" state and begins fading it out.
    KeyUp {
        vk_code: u32,
        timestamp: Instant,
    },

    /// Clear all visible labels immediately (e.g. user pressed the toggle hotkey).
    Clear,

    /// Reposition the overlay window. Used by the "Edit position" drag mode.
    Reposition { x: i32, y: i32, monitor_id: usize },

    /// Shut down the overlay (e.g. app quitting).
    Shutdown,
}

/// Commands the settings UI sends to app logic.
#[derive(Debug, Clone)]
pub enum UiCommand {
    /// User changed configuration; reload from disk.
    ReloadConfig,

    /// Toggle the privacy mode on/off (also bound to a global hotkey).
    TogglePrivacy,

    /// Enter "edit position" mode where the user drags the overlay to reposition.
    EnterPositionEdit,

    /// Exit position edit mode and persist the new position.
    ExitPositionEdit,
}

/// Label-composition options shared between the overlay thread (which reloads
/// them from `config.toml`) and the logic thread (which reads them on every
/// keystroke). Backed by atomics so the per-event read path takes no lock —
/// mirroring how `paused` is shared between the same two threads, so live edits
/// from the settings window apply without a restart.
pub struct LabelOptions {
    /// `true` = [`LabelMode::Combination`], `false` = [`LabelMode::Result`].
    combination: AtomicBool,
    /// Whether a lone modifier keypress surfaces as its own keycap.
    show_modifiers_alone: AtomicBool,
}

impl LabelOptions {
    pub fn new(label_mode: LabelMode, show_modifiers_alone: bool) -> Self {
        Self {
            combination: AtomicBool::new(matches!(label_mode, LabelMode::Combination)),
            show_modifiers_alone: AtomicBool::new(show_modifiers_alone),
        }
    }

    /// Overwrite both fields. Called by the overlay thread on a live config
    /// reload; the logic thread sees the change on its next keystroke.
    pub fn set(&self, label_mode: LabelMode, show_modifiers_alone: bool) {
        self.combination
            .store(matches!(label_mode, LabelMode::Combination), Ordering::Relaxed);
        self.show_modifiers_alone
            .store(show_modifiers_alone, Ordering::Relaxed);
    }

    pub fn label_mode(&self) -> LabelMode {
        if self.combination.load(Ordering::Relaxed) {
            LabelMode::Combination
        } else {
            LabelMode::Result
        }
    }

    pub fn show_modifiers_alone(&self) -> bool {
        self.show_modifiers_alone.load(Ordering::Relaxed)
    }
}
