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
#[derive(Default)]
pub enum FilterMode {
    /// Show every keystroke. Most permissive — useful for tutorials.
    #[default]
    All,

    /// Only show keystrokes that include a modifier (Ctrl/Alt/Win/Shift)
    /// or that are non-character keys (F1-F12, Esc, Tab, arrows, etc.).
    /// Plain text typing is hidden — passwords stay private.
    Hotkeys,

    /// Per-app rules decide loudness: while a listed app owns the foreground its
    /// rule applies (show all / hotkeys only); every other app falls back to
    /// `smart_default`. The app/title blocklists are absolute gates applied in
    /// *every* mode, so "hide entirely" is handled there, not by a rule.
    Smart,
}

/// Per-app loudness in [`FilterMode::Smart`]. Hiding entirely is handled by the
/// absolute app/title blocklists, so it isn't an action here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum SmartAction {
    /// Show every keystroke (like [`FilterMode::All`]) while this app is active.
    Show,
    /// Show only hotkey-worthy keys (like [`FilterMode::Hotkeys`]) for this app.
    #[default]
    Hotkeys,
}

/// A Smart-mode rule: while `app` owns the foreground, apply `action`. `app` is
/// an executable file name (the `.exe` is optional and case is ignored), matched
/// exactly like an app-blocklist entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppRule {
    pub app: String,
    #[serde(default)]
    pub action: SmartAction,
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
    /// Smart-mode per-app rules as `(lowercased exe, action)`; first match wins.
    app_rules: Vec<(String, SmartAction)>,
    /// Smart-mode fallback when no rule matches the foreground app.
    smart_default: SmartAction,
    /// Runtime privacy switch, shared with the tray (and later a global hotkey).
    /// When set, no events pass — the overlay goes silent without restarting.
    paused: Arc<AtomicBool>,
}

impl Filter {
    pub fn new(
        mode: FilterMode,
        app_blocklist: Vec<String>,
        window_title_blocklist: Vec<String>,
        app_rules: Vec<AppRule>,
        smart_default: SmartAction,
        paused: Arc<AtomicBool>,
    ) -> Self {
        Self {
            mode,
            app_blocklist: lowercase_filter(app_blocklist),
            window_title_blocklist: lowercase_filter(window_title_blocklist),
            app_rules: lowercase_rules(app_rules),
            smart_default,
            paused,
        }
    }

    /// Replace the mode, blocklists, and Smart rules in place. Used by the
    /// overlay thread to apply live edits from `config.toml` without recreating
    /// the filter — the `paused` Arc is preserved so the tray's toggle state
    /// isn't lost.
    pub fn rebuild(
        &mut self,
        mode: FilterMode,
        app_blocklist: Vec<String>,
        window_title_blocklist: Vec<String>,
        app_rules: Vec<AppRule>,
        smart_default: SmartAction,
    ) {
        self.mode = mode;
        self.app_blocklist = lowercase_filter(app_blocklist);
        self.window_title_blocklist = lowercase_filter(window_title_blocklist);
        self.app_rules = lowercase_rules(app_rules);
        self.smart_default = smart_default;
    }

    /// Decide whether the given event should be shown on the overlay.
    pub fn allows(&self, event: &HookEvent) -> bool {
        if self.paused.load(Ordering::Relaxed) {
            return false;
        }

        // We need the foreground app for the absolute gates AND for Smart rules,
        // so resolve the HWND once and reuse it. The executable is only queried
        // when something actually needs it (it costs an OpenProcess).
        let smart = self.mode == FilterMode::Smart;
        let need_exe = !self.app_blocklist.is_empty() || smart;
        let mut exe_lc: Option<String> = None;

        if !self.window_title_blocklist.is_empty() || need_exe {
            let hwnd = foreground_window();
            if !hwnd.is_null() {
                // Absolute title gate (every mode).
                if !self.window_title_blocklist.is_empty() {
                    if let Some(title) = window_title(hwnd) {
                        let lc = title.to_lowercase();
                        if self.window_title_blocklist.iter().any(|s| lc.contains(s)) {
                            return false;
                        }
                    }
                }
                if need_exe {
                    exe_lc = window_process_exe(hwnd).map(|e| e.to_lowercase());
                    // Absolute app gate (every mode).
                    if !self.app_blocklist.is_empty() {
                        if let Some(ref exe) = exe_lc {
                            if app_matches(&self.app_blocklist, exe) {
                                return false;
                            }
                        }
                    }
                }
            }
        }

        match self.mode {
            FilterMode::All => true,
            FilterMode::Hotkeys => is_hotkey_worthy(event),
            FilterMode::Smart => match self.smart_action(exe_lc.as_deref()) {
                SmartAction::Show => true,
                SmartAction::Hotkeys => is_hotkey_worthy(event),
            },
        }
    }

    /// Resolve the Smart action for the foreground app: the first rule whose
    /// executable matches, or `smart_default` when none do (or the app is
    /// unknown).
    fn smart_action(&self, exe_lc: Option<&str>) -> SmartAction {
        if let Some(exe) = exe_lc {
            for (app_lc, action) in &self.app_rules {
                if app_eq(app_lc, exe) {
                    return *action;
                }
            }
        }
        self.smart_default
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

/// Lowercase each rule's executable and drop rules with an empty app, so the
/// per-event Smart lookup is a straight comparison.
fn lowercase_rules(rules: Vec<AppRule>) -> Vec<(String, SmartAction)> {
    rules
        .into_iter()
        .map(|r| (r.app.to_lowercase(), r.action))
        .filter(|(app, _)| !app.is_empty())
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

/// An executable name with its optional trailing ".exe" stripped, for matching.
fn base(s: &str) -> &str {
    s.strip_suffix(".exe").unwrap_or(s)
}

/// True if two lowercased executable names refer to the same program, ignoring
/// an optional trailing ".exe" on either side ("1Password" == "1Password.exe").
fn app_eq(a_lc: &str, b_lc: &str) -> bool {
    base(a_lc) == base(b_lc)
}

/// True if `exe_lc` (a lowercased executable file name) matches any entry in
/// `blocklist_lc` (already lowercased).
fn app_matches(blocklist_lc: &[String], exe_lc: &str) -> bool {
    blocklist_lc.iter().any(|entry| app_eq(entry, exe_lc))
}

/// Returns true if the event represents either a modifier-combo or a
/// non-character key (the kinds of keys we want visible in Hotkeys mode).
fn is_hotkey_worthy(event: &HookEvent) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    // A keystroke that produces a printable text character (plain typing,
    // Shift+key, or AltGr+key which Windows reports as Ctrl+Alt) is text input,
    // not a shortcut — keep it hidden in Hotkeys mode so password symbols like
    // `@` or `#` never leak. Win combos are never text input.
    if event.produces_text && !event.modifiers.win {
        return false;
    }

    // Any combo with Ctrl/Alt/Win counts as a hotkey.
    // Shift alone doesn't (shift+letter is just capitalization, not a shortcut).
    if event.modifiers.ctrl || event.modifiers.alt || event.modifiers.win {
        return true;
    }

    // Synthetic observer events (brightness / power-mode) never carry modifiers
    // or produce text; keep them visible in Hotkeys mode.
    if event.vk_code == crate::brightness::VK_BRIGHTNESS
        || event.vk_code == crate::power_mode::VK_POWER_MODE
    {
        return true;
    }

    // Hardware-feature placeholder VK (Fn, Mic mute, etc.).
    if event.vk_code == 0xFF {
        return true;
    }

    // Function keys
    if (VK_F1 as u32..=VK_F24 as u32).contains(&event.vk_code) {
        return true;
    }

    // Navigation, editing, media, browser, and launcher keys that aren't text input
    let special_keys: &[u16] = &[
        VK_ESCAPE,
        VK_TAB,
        VK_RETURN,
        VK_BACK,
        VK_DELETE,
        VK_INSERT,
        VK_HOME,
        VK_END,
        VK_PRIOR,
        VK_NEXT,
        VK_UP,
        VK_DOWN,
        VK_LEFT,
        VK_RIGHT,
        VK_PRINT,
        VK_SNAPSHOT,
        VK_SCROLL,
        VK_PAUSE,
        VK_CAPITAL,
        VK_NUMLOCK,
        VK_VOLUME_MUTE,
        VK_VOLUME_DOWN,
        VK_VOLUME_UP,
        VK_MEDIA_PLAY_PAUSE,
        VK_MEDIA_STOP,
        VK_MEDIA_NEXT_TRACK,
        VK_MEDIA_PREV_TRACK,
        VK_BROWSER_BACK,
        VK_BROWSER_FORWARD,
        VK_BROWSER_REFRESH,
        VK_BROWSER_STOP,
        VK_BROWSER_SEARCH,
        VK_BROWSER_FAVORITES,
        VK_BROWSER_HOME,
        VK_LAUNCH_MAIL,
        VK_LAUNCH_MEDIA_SELECT,
        VK_LAUNCH_APP1,
        VK_LAUNCH_APP2,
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

    fn smart_filter(rules: Vec<AppRule>, default: SmartAction) -> Filter {
        Filter::new(
            FilterMode::Smart,
            Vec::new(),
            Vec::new(),
            rules,
            default,
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn smart_rule_matches_app_ignoring_case_and_exe() {
        let f = smart_filter(
            vec![AppRule {
                app: "Code.exe".into(),
                action: SmartAction::Show,
            }],
            SmartAction::Hotkeys,
        );
        // Matched app → its action, regardless of case or the optional ".exe".
        assert_eq!(f.smart_action(Some("code.exe")), SmartAction::Show);
        assert_eq!(f.smart_action(Some("code")), SmartAction::Show);
    }

    #[test]
    fn smart_falls_back_to_default_when_unmatched_or_unknown() {
        let f = smart_filter(
            vec![AppRule {
                app: "code.exe".into(),
                action: SmartAction::Show,
            }],
            SmartAction::Hotkeys,
        );
        assert_eq!(f.smart_action(Some("notepad.exe")), SmartAction::Hotkeys);
        // No foreground exe resolved → default.
        assert_eq!(f.smart_action(None), SmartAction::Hotkeys);
    }

    #[test]
    fn smart_first_matching_rule_wins_and_empties_are_dropped() {
        let f = smart_filter(
            vec![
                AppRule {
                    app: "".into(),
                    action: SmartAction::Show,
                }, // dropped
                AppRule {
                    app: "game.exe".into(),
                    action: SmartAction::Show,
                },
                AppRule {
                    app: "game.exe".into(),
                    action: SmartAction::Hotkeys,
                },
            ],
            SmartAction::Hotkeys,
        );
        assert_eq!(f.app_rules.len(), 2, "empty-app rule must be dropped");
        assert_eq!(f.smart_action(Some("game.exe")), SmartAction::Show);
    }

    fn key_event(vk_code: u32) -> HookEvent {
        HookEvent {
            vk_code,
            scan_code: 0,
            extended: false,
            result_label: String::new(),
            combo_label: String::new(),
            produces_text: false,
            is_down: true,
            modifiers: crate::events::Modifiers::default(),
            timestamp: std::time::Instant::now(),
        }
    }

    #[test]
    fn altgr_text_character_is_hidden_in_hotkeys_mode() {
        // On Spanish/Latin layouts, AltGr+2 produces '@' while Windows reports
        // both Ctrl and Alt as held. Because it produces text (and Win is not
        // held), Hotkeys mode must treat it as text input, not a shortcut.
        let mut altgr_at = key_event(0x32); // '2'
        altgr_at.result_label = "@".into();
        altgr_at.produces_text = true;
        altgr_at.modifiers = crate::events::Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        assert!(
            !is_hotkey_worthy(&altgr_at),
            "AltGr text symbol must stay hidden in Hotkeys mode"
        );
    }

    #[test]
    fn real_shortcuts_and_named_keys_stay_visible_in_hotkeys_mode() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

        // Ctrl+C does not produce printable text -> visible.
        let mut ctrl_c = key_event(0x43);
        ctrl_c.result_label = "Ctrl+c".into();
        ctrl_c.produces_text = false;
        ctrl_c.modifiers.ctrl = true;
        assert!(is_hotkey_worthy(&ctrl_c));

        // Ctrl+Alt+Delete (named key) -> visible.
        let mut ctrl_alt_del = key_event(VK_DELETE as u32);
        ctrl_alt_del.result_label = "Ctrl+Alt+Delete".into();
        ctrl_alt_del.produces_text = false;
        ctrl_alt_del.modifiers.ctrl = true;
        ctrl_alt_del.modifiers.alt = true;
        assert!(is_hotkey_worthy(&ctrl_alt_del));

        // Ctrl+Alt+P that produces no text -> still a shortcut -> visible.
        let mut ctrl_alt_p = key_event(0x50);
        ctrl_alt_p.result_label = "Ctrl+Alt+p".into();
        ctrl_alt_p.produces_text = false;
        ctrl_alt_p.modifiers.ctrl = true;
        ctrl_alt_p.modifiers.alt = true;
        assert!(is_hotkey_worthy(&ctrl_alt_p));

        // Plain named keys (Esc, F5) -> visible.
        assert!(is_hotkey_worthy(&key_event(VK_ESCAPE as u32)));
        assert!(is_hotkey_worthy(&key_event(VK_F5 as u32)));
    }

    #[test]
    fn hotkey_worthy_includes_media_browser_launch_fn_and_synthetic_keys() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

        let allowed = [
            VK_VOLUME_MUTE as u32,
            VK_VOLUME_DOWN as u32,
            VK_VOLUME_UP as u32,
            VK_MEDIA_PLAY_PAUSE as u32,
            VK_MEDIA_STOP as u32,
            VK_MEDIA_NEXT_TRACK as u32,
            VK_MEDIA_PREV_TRACK as u32,
            VK_BROWSER_BACK as u32,
            VK_BROWSER_FORWARD as u32,
            VK_BROWSER_REFRESH as u32,
            VK_BROWSER_STOP as u32,
            VK_BROWSER_SEARCH as u32,
            VK_BROWSER_FAVORITES as u32,
            VK_BROWSER_HOME as u32,
            VK_LAUNCH_MAIL as u32,
            VK_LAUNCH_MEDIA_SELECT as u32,
            VK_LAUNCH_APP1 as u32,
            VK_LAUNCH_APP2 as u32,
            0xFF,
            crate::brightness::VK_BRIGHTNESS,
            crate::power_mode::VK_POWER_MODE,
        ];
        for vk in allowed {
            assert!(
                is_hotkey_worthy(&key_event(vk)),
                "vk {vk:#X} should be allowed in Hotkeys mode"
            );
        }

        // Plain letter without modifiers must remain hidden.
        assert!(!is_hotkey_worthy(&key_event(0x41)));
    }
}
