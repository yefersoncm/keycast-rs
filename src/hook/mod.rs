//! Keyboard hook abstraction.
//!
//! Currently only the Windows implementation exists. The module is structured
//! this way so we can add macOS/Linux later if the project ever goes
//! cross-platform without touching the rest of the codebase.

use anyhow::Result;
use crossbeam_channel::Sender;

use crate::events::HookEvent;

#[cfg(target_os = "windows")]
mod windows;

/// Run the keyboard hook on the current thread, forwarding events to `tx`.
///
/// This function blocks until the message loop exits (typically when the app
/// shuts down). It must be called from a dedicated thread.
pub fn run(tx: Sender<HookEvent>) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        windows::run(tx)
    }

    #[cfg(not(target_os = "windows"))]
    {
        anyhow::bail!("KeyCast-rs currently only supports Windows");
    }
}

/// Caps Lock toggle state as tracked by the hook (false if not running).
pub fn caps_lock_on() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::caps_lock_on()
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Num Lock toggle state as tracked by the hook (false if not running).
pub fn num_lock_on() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::num_lock_on()
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Scroll Lock toggle state as tracked by the hook (false if not running).
pub fn scroll_lock_on() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::scroll_lock_on()
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Correct the tracked Caps, Num and Scroll Lock states against Windows
/// (non-blocking). Call periodically; see the Windows implementation for why
/// it is needed.
pub fn resync_locks() {
    #[cfg(target_os = "windows")]
    {
        windows::resync_locks();
    }
}

/// Windows keyboard layout id of the foreground window (`0x0409` US,
/// `0x080A` Latin American, `0x040A` Spanish…); `0x0409` if unknown.
pub fn foreground_klid() -> u16 {
    #[cfg(target_os = "windows")]
    {
        windows::foreground_klid()
    }

    #[cfg(not(target_os = "windows"))]
    {
        0x0409
    }
}

/// Ask the running hook thread to stop and uninstall the hook. Used for a clean
/// shutdown (e.g. the tray's Quit). No-op if the hook isn't running.
pub fn request_stop() {
    #[cfg(target_os = "windows")]
    {
        windows::request_stop();
    }
}
