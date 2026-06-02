//! Privacy filtering.
//!
//! Decides which keystrokes are shown on the overlay based on:
//!   1. The configured filter mode (All / Hotkeys / Smart)
//!   2. The current foreground application (blocklist)
//!   3. The current foreground window title (substring blocklist)
//!   4. A runtime privacy toggle (instant on/off via hotkey)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};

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

    /// Currently behaves like [`FilterMode::Hotkeys`]; reserved for future
    /// per-app rules. The app/title blocklists are absolute privacy gates
    /// applied in *every* mode, so they are no longer tied to this mode.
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
    /// Lowercased executable names (e.g. "1password.exe") that silence the
    /// overlay while their process owns the foreground window, regardless of
    /// `mode`. The trailing ".exe" is optional.
    app_blocklist: Vec<String>,
    /// Lowercased copies of `FilterConfig::window_title_blocklist`, prepared
    /// once so the per-event substring check stays a single pass.
    window_title_blocklist: Vec<String>,
    /// Runtime privacy switch, shared with the tray (and later a global hotkey).
    /// When set, no events pass — the overlay goes silent without restarting.
    paused: Arc<AtomicBool>,
}

impl Filter {
    pub fn new(
        mode: FilterMode,
        app_blocklist: Vec<String>,
        window_title_blocklist: Vec<String>,
        paused: Arc<AtomicBool>,
    ) -> Self {
        Self {
            mode,
            app_blocklist: lowercase_filter(app_blocklist),
            window_title_blocklist: lowercase_filter(window_title_blocklist),
            paused,
        }
    }

    /// Replace the mode and blocklists in place. Used by the overlay thread to
    /// apply live edits from `config.toml` without recreating the filter — the
    /// `paused` Arc is preserved so the tray's toggle state isn't lost.
    pub fn rebuild(
        &mut self,
        mode: FilterMode,
        app_blocklist: Vec<String>,
        window_title_blocklist: Vec<String>,
    ) {
        self.mode = mode;
        self.app_blocklist = lowercase_filter(app_blocklist);
        self.window_title_blocklist = lowercase_filter(window_title_blocklist);
    }

    /// Decide whether the given event should be shown on the overlay.
    pub fn allows(&self, event: &HookEvent) -> bool {
        if self.paused.load(Ordering::Relaxed) {
            return false;
        }

        // Absolute privacy gates, applied in *every* mode: if the foreground
        // window matches the title blocklist (substring) or the app blocklist
        // (executable name), the overlay stays silent. We resolve the
        // foreground HWND once and reuse it for both checks.
        if !self.window_title_blocklist.is_empty() || !self.app_blocklist.is_empty() {
            let hwnd = foreground_window();
            if !hwnd.is_null() {
                if !self.window_title_blocklist.is_empty() {
                    if let Some(title) = window_title(hwnd) {
                        let lc = title.to_lowercase();
                        if self.window_title_blocklist.iter().any(|s| lc.contains(s)) {
                            return false;
                        }
                    }
                }
                if !self.app_blocklist.is_empty() {
                    if let Some(exe) = window_process_exe(hwnd) {
                        if app_matches(&self.app_blocklist, &exe.to_lowercase()) {
                            return false;
                        }
                    }
                }
            }
        }

        match self.mode {
            FilterMode::All => true,
            FilterMode::Hotkeys | FilterMode::Smart => is_hotkey_worthy(event),
        }
    }
}

/// Lowercase and drop empty entries from a substring blocklist so the per-event
/// scan is a single `contains` per pattern.
fn lowercase_filter(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Handle of the current foreground window, or null when there isn't one
/// (e.g. focus is on the desktop).
fn foreground_window() -> HWND {
    // SAFETY: always safe; returns null when there is no foreground window.
    unsafe { GetForegroundWindow() }
}

/// Title text of `hwnd`, or `None` if it has no title. Truncates to 512 UTF-16
/// code units, far more than any sane window title.
fn window_title(hwnd: HWND) -> Option<String> {
    // SAFETY: GetWindowTextW accepts any HWND and returns 0 for invalid handles,
    // leaving the buffer untouched.
    unsafe {
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// Executable file name of the process that owns `hwnd` (e.g. "1Password.exe"),
/// or `None` if it can't be resolved. Uses the limited-information query right
/// so it works against most processes from a non-elevated overlay.
fn window_process_exe(hwnd: HWND) -> Option<String> {
    // SAFETY: every call is null/return-checked, and the process handle is
    // always closed before we return.
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return None;
        }
        // QueryFullProcessImageNameW yields a full path; keep just the file name.
        Some(file_name(&String::from_utf16_lossy(&buf[..len as usize])))
    }
}

/// The file-name component of a Windows path (text after the last `\` or `/`).
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// True if `exe_lc` (a lowercased executable file name) matches any entry in
/// `blocklist_lc` (already lowercased). The trailing ".exe" is optional on
/// either side, so "1Password" and "1Password.exe" both match the process.
fn app_matches(blocklist_lc: &[String], exe_lc: &str) -> bool {
    fn base(s: &str) -> &str {
        s.strip_suffix(".exe").unwrap_or(s)
    }
    let target = base(exe_lc);
    blocklist_lc.iter().any(|entry| base(entry) == target)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_keeps_only_the_executable() {
        assert_eq!(
            file_name(r"C:\Program Files\1Password\1Password.exe"),
            "1Password.exe"
        );
        assert_eq!(file_name("/usr/bin/foo"), "foo");
        assert_eq!(file_name("bare.exe"), "bare.exe");
        assert_eq!(file_name(""), "");
    }

    #[test]
    fn app_matches_ignores_case_and_optional_exe() {
        // Blocklist is stored lowercased, exactly as `new`/`rebuild` prepare it.
        let list = lowercase_filter(vec!["1Password.exe".into(), "Bitwarden".into()]);

        assert!(app_matches(&list, "1password.exe")); // exact, different case
        assert!(app_matches(&list, "1password")); // entry has .exe, target doesn't
        assert!(app_matches(&list, "bitwarden.exe")); // entry omits .exe, target has it
        assert!(!app_matches(&list, "notepad.exe")); // not on the list
    }

    #[test]
    fn empty_entries_are_dropped_and_match_nothing() {
        let list = lowercase_filter(vec!["".into(), "Notepad.exe".into()]);
        assert_eq!(list.len(), 1);
        assert!(!app_matches(&[], "anything.exe"));
    }
}
