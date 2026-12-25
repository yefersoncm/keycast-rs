//! Inter-thread message types.
//!
//! Keeping these in a single module makes the data flow easy to audit:
//! - HookEvent: hook thread -> app logic
//! - RenderCommand: app logic -> overlay thread
//!
//! (The settings UI runs as a separate process and shares state through
//! `config.toml`, so there is no in-process command channel for it.)

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::config::{DisplayMode, LabelMode};

/// Raw event emitted by the keyboard hook.
///
/// We capture both the virtual-key code and the human-readable name so the
/// renderer doesn't need to know about Windows-specific VK_* codes.
#[derive(Debug, Clone)]
pub struct HookEvent {
    /// Windows virtual-key code (VK_*). Useful for filtering by key category.
    pub vk_code: u32,

    /// Hardware scan code. The discriminator for keys that share the unassigned
    /// `VK 0xFF` placeholder (laptop hardware-feature keys like mic-mute).
    pub scan_code: u32,

    /// Whether the scan code is an extended (`E0`-prefixed) one: tells the
    /// navigation keys from their keypad twins and the keypad Enter from the
    /// main one (`LLKHF_EXTENDED`).
    pub extended: bool,

    /// Label in "result" mode: the character the keys produced, with Shift/AltGr
    /// absorbed (e.g. `~`, `A`, `!`); plain shortcuts stay as combos (`Ctrl+C`).
    pub result_label: String,

    /// Label in "combination" mode: the physical keys with modifier prefixes
    /// (e.g. `AltGr++`, `Shift+1`, `Ctrl+C`). The overlay picks per config.
    pub combo_label: String,

    /// True if the keystroke produced a printable text character under the
    /// active keyboard layout and modifier state (including Shift, CapsLock,
    /// and AltGr, which Windows reports as Ctrl+Alt). Used by the privacy
    /// filter so AltGr text symbols like `@` or `#` stay hidden in Hotkeys mode.
    pub produces_text: bool,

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

/// Normalized physical-key identity used to match `KeyDown` and `KeyUp` across
/// auto-repeat filtering and overlay keycaps.
///
/// Only the unassigned `VK 0xFF` placeholder uses the scan code (with the break
/// bit `0x80` masked off) to distinguish hardware-feature keys such as `Fn`
/// `(0xFF, 0)` and `Mic` `(0xFF, 0x63)`. All regular VKs normalize the scan
/// code to `0` so synthetic or driver-altered `KeyUp` scan codes still match
/// their `KeyDown`.
pub type KeyId = (u32, u32);

/// Compute the normalized [`KeyId`] for a `(vk, scan)` pair.
pub fn key_id(vk: u32, scan: u32) -> KeyId {
    if vk == 0xFF {
        (vk, scan & 0xFF7F)
    } else {
        (vk, 0)
    }
}

/// Commands sent from app logic to the overlay renderer.
#[derive(Debug, Clone)]
pub enum RenderCommand {
    /// A key was pressed. The overlay shows it in a "held" state until the
    /// matching `KeyUp` arrives. `key_id` identifies the physical key so the
    /// release can be matched even if the modifier state changed in between
    /// (and keeps `VK 0xFF` hardware keys distinct by scan code).
    /// `modifiers` carries the state at press time so the overlay can decide
    /// whether to coalesce this press with a chord-in-progress.
    /// `phys` names the key by its scan code (see
    /// [`crate::keyboard::phys_id`]), for the on-screen keyboard.
    KeyDown {
        key_id: KeyId,
        phys: Option<KeyId>,
        text: String,
        timestamp: Instant,
        modifiers: Modifiers,
    },

    /// A key was released. The overlay transitions the matching held key to its
    /// "released" state and begins fading it out.
    KeyUp { key_id: KeyId, timestamp: Instant },

    /// Shared state outside the keyboard hook changed (the keyboard's
    /// battery, Easy-Switch channel, fn lock or HID++-reported keys): the
    /// overlay wakes up to read it.
    Wake,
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
    /// `true` when the overlay is in [`DisplayMode::Keyboard`], which always
    /// needs modifier press/release events so physical modifier keys light up.
    keyboard_mode: AtomicBool,
}

impl LabelOptions {
    pub fn new(
        label_mode: LabelMode,
        show_modifiers_alone: bool,
        display_mode: DisplayMode,
    ) -> Self {
        Self {
            combination: AtomicBool::new(matches!(label_mode, LabelMode::Combination)),
            show_modifiers_alone: AtomicBool::new(show_modifiers_alone),
            keyboard_mode: AtomicBool::new(matches!(display_mode, DisplayMode::Keyboard)),
        }
    }

    /// Overwrite all fields. Called by the overlay thread on a live config
    /// reload; the logic thread sees the change on its next keystroke.
    pub fn set(
        &self,
        label_mode: LabelMode,
        show_modifiers_alone: bool,
        display_mode: DisplayMode,
    ) {
        self.combination.store(
            matches!(label_mode, LabelMode::Combination),
            Ordering::Relaxed,
        );
        self.show_modifiers_alone
            .store(show_modifiers_alone, Ordering::Relaxed);
        self.keyboard_mode.store(
            matches!(display_mode, DisplayMode::Keyboard),
            Ordering::Relaxed,
        );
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

    pub fn is_keyboard_mode(&self) -> bool {
        self.keyboard_mode.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_id_normalizes_regular_vks_and_masks_ff_break_bit() {
        assert_eq!(key_id(0x41, 0x1E), (0x41, 0));
        assert_eq!(key_id(0x41, 0), (0x41, 0));
        assert_eq!(key_id(0x41, 0x9E), (0x41, 0));

        assert_eq!(key_id(0xFF, 0), (0xFF, 0));
        assert_eq!(key_id(0xFF, 0x63), (0xFF, 0x63));
        assert_eq!(key_id(0xFF, 0x63 | 0x80), (0xFF, 0x63));
        assert_eq!(key_id(0xFF, 0x80), (0xFF, 0));
    }
}
