//! Windows implementation of the keyboard hook.
//!
//! Uses SetWindowsHookExW(WH_KEYBOARD_LL, ...) to install a system-wide
//! low-level keyboard hook. The callback runs in the context of the thread
//! that installed it, which is why this whole thing must own a thread and
//! pump messages with GetMessageW().
//!
//! Important Win32 detail: if this thread doesn't process messages within
//! ~300ms, Windows silently unhooks us as a self-defense measure. The message
//! loop here is what keeps us alive.

use anyhow::Result;
use crossbeam_channel::Sender;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, ToUnicodeEx, VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK,
    KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

use crate::events::{HookEvent, Modifiers};

// The hook callback can't capture variables, so the sender lives in a static.
// OnceLock gives us thread-safe lazy initialization without needing unsafe.
static SENDER: OnceLock<Sender<HookEvent>> = OnceLock::new();

// Win32 thread id of the hook thread, captured once the message loop owns it.
// Lets another thread (e.g. the tray's Quit) post WM_QUIT to unblock GetMessageW
// so the hook uninstalls and the thread exits cleanly. 0 = not yet running.
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);

/// Ask the hook thread to stop: posts WM_QUIT to its message queue, ending the
/// `GetMessageW` loop so it unhooks and returns. Safe to call before the thread
/// has started (no-op) or more than once.
pub fn request_stop() {
    let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
    if tid != 0 {
        // SAFETY: PostThreadMessageW accepts any thread id; a stale/invalid id
        // just returns FALSE without side effects.
        unsafe {
            PostThreadMessageW(tid, WM_QUIT, 0, 0);
        }
    }
}

/// Install the low-level keyboard hook and run the message loop.
///
/// This blocks until WM_QUIT is received or the hook fails.
pub fn run(tx: Sender<HookEvent>) -> Result<()> {
    SENDER
        .set(tx)
        .map_err(|_| anyhow::anyhow!("Hook sender already initialized"))?;

    log::debug!("Installing WH_KEYBOARD_LL hook");

    // SAFETY: SetWindowsHookExW with WH_KEYBOARD_LL accepts null hmod for global hooks
    // in the current process. The callback is a 'static fn so it lives forever.
    let hook: HHOOK = unsafe {
        SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(low_level_keyboard_proc),
            std::ptr::null_mut(),
            0, // dwThreadId=0 means install for all threads in the current desktop
        )
    };

    if hook.is_null() {
        anyhow::bail!("SetWindowsHookExW failed (are you running with the right permissions?)");
    }

    log::info!("Keyboard hook installed (handle={:p})", hook);

    // Record our thread id so `request_stop` can post WM_QUIT here on shutdown.
    // SAFETY: GetCurrentThreadId is always safe.
    HOOK_THREAD_ID.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);

    // Message pump. Without this, Windows uninstalls our hook after a timeout.
    // SAFETY: standard Win32 message loop, MSG is zeroed before each call.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnhookWindowsHookEx(hook);
    }

    log::info!("Hook message loop exited");
    Ok(())
}

/// The low-level keyboard hook callback.
///
/// Runs in the hook thread's context every time *any* key is pressed system-wide.
/// Must return as fast as possible — if we take >300ms, Windows kills the hook.
///
/// SAFETY: invoked by the OS with a valid `KBDLLHOOKSTRUCT` pointer in `lparam`
/// whenever `ncode >= 0`. We must always call CallNextHookEx to let other apps
/// (like AutoHotkey, accessibility tools) see the event.
unsafe extern "system" fn low_level_keyboard_proc(
    ncode: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Per MSDN: "If nCode is less than zero, the hook procedure must pass the
    // message to the CallNextHookEx function without further processing"
    if ncode < 0 {
        return CallNextHookEx(std::ptr::null_mut(), ncode, wparam, lparam);
    }

    // Reinterpret lparam as a pointer to KBDLLHOOKSTRUCT (Windows guarantees this layout)
    let kb_struct = &*(lparam as *const KBDLLHOOKSTRUCT);

    let is_down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    let is_up = matches!(wparam as u32, WM_KEYUP | WM_SYSKEYUP);

    if is_down || is_up {
        let modifiers = read_modifier_state();
        // CapsLock toggle state (low bit) and whether the AltGr (right Alt) key is
        // down. Read once and threaded through so the label logic stays a pure,
        // testable function of its inputs.
        let caps_on = (GetKeyState(VK_CAPITAL as i32) & 0x0001) != 0;
        let altgr = (GetKeyState(VK_RMENU as i32) as u16 & 0x8000) != 0;
        let vk = kb_struct.vkCode;
        let scan = kb_struct.scanCode;
        let event = HookEvent {
            vk_code: vk,
            scan_code: scan,
            result_label: vk_to_label(vk, scan, modifiers, caps_on),
            combo_label: combo_label(vk, scan, modifiers, caps_on, altgr),
            is_down,
            modifiers,
            timestamp: Instant::now(),
        };

        // Non-blocking send: if the receiver is full or gone, we drop the event.
        // Blocking here would stall the hook and Windows would kill us.
        if let Some(tx) = SENDER.get() {
            let _ = tx.try_send(event);
        }
    }

    // Always pass the event along the hook chain so we don't break other apps
    CallNextHookEx(std::ptr::null_mut(), ncode, wparam, lparam)
}

/// Read the current modifier-key state.
///
/// GetKeyState() returns a SHORT where the high bit indicates if the key is down.
/// We check both left and right variants because some apps differentiate.
unsafe fn read_modifier_state() -> Modifiers {
    fn is_down(vk: i32) -> bool {
        // SAFETY: GetKeyState is safe to call with any valid VK code
        unsafe { (GetKeyState(vk) as u16 & 0x8000) != 0 }
    }

    Modifiers {
        ctrl: is_down(VK_CONTROL as i32)
            || is_down(VK_LCONTROL as i32)
            || is_down(VK_RCONTROL as i32),
        shift: is_down(VK_SHIFT as i32) || is_down(VK_LSHIFT as i32) || is_down(VK_RSHIFT as i32),
        alt: is_down(VK_MENU as i32) || is_down(VK_LMENU as i32) || is_down(VK_RMENU as i32),
        win: is_down(VK_LWIN as i32) || is_down(VK_RWIN as i32),
    }
}

/// Build the full human-readable label for a key event, including any modifier
/// prefixes (e.g. "Ctrl+C", "Win+→", "Shift+Tab").
///
/// The label is composed entirely here, where we have the full OS context (vk,
/// scan code, layout, modifier state):
///   - Lone modifiers and named non-text keys (Enter, F5, arrows, …) use a fixed
///     name, with chord prefixes when other modifiers are held.
///   - Text-producing keys are resolved to the *character they actually produce*
///     on the active layout and modifier state via `ToUnicodeEx`. This gives the
///     right case (a/A, ñ/Ñ per Shift+CapsLock), the right symbol (`{`, `!`), and
///     handles AltGr — on a Spanish layout AltGr (= Ctrl+Alt) over the `+` key
///     yields `~`, which we show as `~` rather than "Ctrl+Alt++".
///   - When a text key is part of a real shortcut (Ctrl/Alt/Win, where no
///     character is produced) we show the base key plus the modifier prefixes.
fn vk_to_label(vk: u32, scan: u32, mods: Modifiers, caps_on: bool) -> String {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    // Lone modifier keys: bare name. (The logic thread skips these, but keep it
    // correct so we never produce nonsense like "Ctrl+Ctrl".)
    match vk as u16 {
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => return "Shift".into(),
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => return "Ctrl".into(),
        VK_LMENU | VK_RMENU | VK_MENU => return "Alt".into(),
        VK_LWIN | VK_RWIN => return "Win".into(),
        _ => {}
    }

    // Function keys F1..F24 (with chord prefixes).
    if (VK_F1 as u32..=VK_F24 as u32).contains(&vk) {
        return with_prefixes(&format!("F{}", vk - VK_F1 as u32 + 1), mods);
    }

    // Other named non-text keys take priority over character translation (so Tab
    // stays "Tab", not a literal tab character).
    if let Some(name) = named_key(vk as u16, scan) {
        return with_prefixes(name, mods);
    }

    // Text-producing keys. Win is never part of a produced character, and a lone
    // Alt (without Ctrl) is a menu/accelerator chord — in both cases we go
    // straight to the chord form. Otherwise ask the OS what character the key
    // produces under the current modifier state; if it yields one, the modifiers
    // were consumed into it (plain typing, Shift, CapsLock, or AltGr) and we show
    // just the character.
    let force_chord = mods.win || (mods.alt && !mods.ctrl);
    if !force_chord {
        // SAFETY: valid vk/scan from a key event; the 0x4 flag keeps it read-only.
        if let Some(ch) = unsafe { produced_char(vk, scan, mods, caps_on) } {
            return ch;
        }
    }

    // Shortcut on a text key (e.g. Ctrl+[): show the base key + modifier prefixes.
    with_prefixes(&base_key_label(vk, scan, mods, caps_on), mods)
}

/// The base key character with letter-case applied (CapsLock XOR Shift), so combos
/// like "Win+F" honor CapsLock. Symbols keep their unshifted form (Shift shows as
/// a prefix instead of turning "[" into "{"). Shared by both label modes.
fn base_key_label(vk: u32, scan: u32, mods: Modifiers, caps_on: bool) -> String {
    let base = unsafe { base_char(vk, scan) }.unwrap_or_else(|| format!("VK_{:#X}", vk));
    if !base.is_empty() && base.chars().all(char::is_alphabetic) {
        if caps_on ^ mods.shift {
            base.to_uppercase()
        } else {
            base
        }
    } else {
        base
    }
}

/// Build the "combination" label: always show the physical keys with modifier
/// prefixes, with no Shift/AltGr absorption. AltGr renders as a single "AltGr+".
fn combo_label(vk: u32, scan: u32, mods: Modifiers, caps_on: bool, altgr: bool) -> String {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    // Lone modifiers: bare name (AltGr distinguished from a plain right Alt).
    match vk as u16 {
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => return "Shift".into(),
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => return "Ctrl".into(),
        VK_LMENU | VK_RMENU | VK_MENU => return if altgr { "AltGr".into() } else { "Alt".into() },
        VK_LWIN | VK_RWIN => return "Win".into(),
        _ => {}
    }

    let core = if (VK_F1 as u32..=VK_F24 as u32).contains(&vk) {
        format!("F{}", vk - VK_F1 as u32 + 1)
    } else if let Some(name) = named_key(vk as u16, scan) {
        name.to_string()
    } else {
        base_key_label(vk, scan, mods, caps_on)
    };
    with_mods(&core, mods, altgr)
}

/// Like [`with_prefixes`], but renders AltGr (Ctrl+Alt) as a single "AltGr+".
fn with_mods(core: &str, mods: Modifiers, altgr: bool) -> String {
    let mut s = String::new();
    if mods.win {
        s.push_str("Win+");
    }
    if altgr {
        s.push_str("AltGr+");
    } else {
        if mods.ctrl {
            s.push_str("Ctrl+");
        }
        if mods.alt {
            s.push_str("Alt+");
        }
    }
    if mods.shift {
        s.push_str("Shift+");
    }
    s.push_str(core);
    s
}

/// Fixed display name for a named non-text key, or `None` if it isn't one.
///
/// Note on hardware keys we *can't* see here: WH_KEYBOARD_LL only surfaces
/// virtual-key events. Many laptops route brightness, mic-mute, fan curves,
/// fingerprint, and similar "hardware feature" keys directly through HID
/// Consumer-page reports that bypass the keyboard input pipeline entirely.
/// Those need a separate Raw Input listener (`WM_INPUT`) to be observed.
fn named_key(vk: u16, scan: u32) -> Option<&'static str> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    Some(match vk {
        VK_SPACE => "Space",
        VK_RETURN => "Enter",
        VK_ESCAPE => "Esc",
        VK_TAB => "Tab",
        VK_BACK => "Backspace",
        VK_DELETE => "Delete",
        VK_INSERT => "Insert",
        VK_HOME => "Home",
        VK_END => "End",
        VK_PRIOR => "PageUp",
        VK_NEXT => "PageDown",
        VK_UP => "↑",
        VK_DOWN => "↓",
        VK_LEFT => "←",
        VK_RIGHT => "→",
        VK_CAPITAL => "CapsLock",
        VK_NUMLOCK => "NumLock",
        VK_SCROLL => "ScrollLock",
        VK_SNAPSHOT => "PrtSc",
        VK_PAUSE => "Pause",
        VK_APPS => "Menu",
        VK_SLEEP => "Sleep",

        // Volume / media transport keys (sent by most external keyboards and
        // many laptops' Fn-row when the OEM maps them to standard VKs).
        VK_VOLUME_MUTE => "Mute",
        VK_VOLUME_DOWN => "Vol−",
        VK_VOLUME_UP => "Vol+",
        VK_MEDIA_PLAY_PAUSE => "Play/Pause",
        VK_MEDIA_STOP => "Stop",
        VK_MEDIA_NEXT_TRACK => "Next",
        VK_MEDIA_PREV_TRACK => "Prev",

        // Browser navigation keys (rare on modern keyboards but valid VKs).
        VK_BROWSER_BACK => "Web ←",
        VK_BROWSER_FORWARD => "Web →",
        VK_BROWSER_REFRESH => "Refresh",
        VK_BROWSER_STOP => "Stop",
        VK_BROWSER_SEARCH => "Search",
        VK_BROWSER_FAVORITES => "Favs",
        VK_BROWSER_HOME => "Web Home",

        // App-launch keys (Mail/Calculator on multimedia keyboards).
        VK_LAUNCH_MAIL => "Mail",
        VK_LAUNCH_MEDIA_SELECT => "Media",
        VK_LAUNCH_APP1 => "App1",
        VK_LAUNCH_APP2 => "App2",

        // 0xFF isn't a real assigned VK — Windows uses it as a placeholder. Many
        // laptop "hardware feature" keys (and the Fn key itself) surface here,
        // distinguishable only by scan code: map the ones we know, else "Fn".
        // (Injected events can also use 0xFF, a rare false match.)
        0xFF => fn_scancode_label(scan).unwrap_or("Fn"),
        _ => return None,
    })
}

/// Friendly label for a "hardware feature" key that reaches the hook as the
/// unassigned VK 0xFF, keyed by its scan code. These vary by laptop vendor/model;
/// the ones here are confirmed on a Lenovo ThinkPad T14 Gen 6. To discover the
/// scan code of an unlabeled special key on other hardware, run
/// `cargo run --example input_probe` and press it.
fn fn_scancode_label(scan: u32) -> Option<&'static str> {
    Some(match scan {
        0x63 => "Mic", // microphone mute (Fn+F4 on ThinkPad)
        _ => return None,
    })
}

/// Prepend the held modifiers to `core` in a consistent order (Win, Ctrl, Alt,
/// Shift), e.g. "Ctrl+Shift+Tab".
fn with_prefixes(core: &str, mods: Modifiers) -> String {
    let mut s = String::new();
    if mods.win {
        s.push_str("Win+");
    }
    if mods.ctrl {
        s.push_str("Ctrl+");
    }
    if mods.alt {
        s.push_str("Alt+");
    }
    if mods.shift {
        s.push_str("Shift+");
    }
    s.push_str(core);
    s
}

/// The character the key produces under the current modifier state (Shift, Ctrl,
/// Alt for AltGr, and CapsLock). `None` for keys that don't yield a printable
/// character (e.g. Ctrl+C, which translates to a control code).
///
/// SAFETY: valid vk/scan from a keyboard event.
unsafe fn produced_char(vk: u32, scan: u32, mods: Modifiers, caps_on: bool) -> Option<String> {
    translate(vk, scan, mods.shift, mods.ctrl, mods.alt, caps_on)
}

/// The unmodified (base) character for the key — what's printed on the keycap.
///
/// SAFETY: valid vk/scan from a keyboard event.
unsafe fn base_char(vk: u32, scan: u32) -> Option<String> {
    translate(vk, scan, false, false, false, false)
}

/// Run `ToUnicodeEx` for `vk`/`scan` under an explicit modifier state on the
/// foreground window's keyboard layout. Returns a printable string or `None`.
///
/// SAFETY: valid vk/scan from a keyboard event.
unsafe fn translate(
    vk: u32,
    scan: u32,
    shift: bool,
    ctrl: bool,
    alt: bool,
    caps: bool,
) -> Option<String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_CAPITAL, VK_CONTROL, VK_MENU, VK_SHIFT,
    };

    // Use the foreground window's layout so per-app layouts resolve correctly.
    let hwnd = GetForegroundWindow();
    let thread_id = if hwnd.is_null() {
        0
    } else {
        GetWindowThreadProcessId(hwnd, std::ptr::null_mut())
    };
    let hkl = GetKeyboardLayout(thread_id);

    let mut key_state = [0u8; 256];
    if shift {
        key_state[VK_SHIFT as usize] = 0x80; // high bit = key down
    }
    if ctrl {
        key_state[VK_CONTROL as usize] = 0x80;
    }
    if alt {
        key_state[VK_MENU as usize] = 0x80; // Ctrl+Alt together = AltGr level
    }
    if caps {
        key_state[VK_CAPITAL as usize] = 0x01; // low bit = toggled on
    }

    let mut buf = [0u16; 8];
    // wFlags bit 2 (0x4): translate without modifying keyboard state. Critical so
    // we don't consume the foreground app's dead keys (e.g. Spanish accents).
    // Available since Windows 10 1607; we target Windows 11.
    let n = ToUnicodeEx(
        vk,
        scan,
        key_state.as_ptr(),
        buf.as_mut_ptr(),
        buf.len() as i32,
        0x4,
        hkl,
    );

    if n > 0 {
        let s = String::from_utf16_lossy(&buf[..n as usize]);
        if !s.is_empty() && s.chars().all(|c| !c.is_control()) {
            return Some(s);
        }
        return None;
    }
    if n == -1 {
        // Dead key (e.g. accent): buf[0] holds the diacritic. Show it as-is.
        if let Some(c) = char::from_u32(buf[0] as u32) {
            if !c.is_control() {
                return Some(c.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::MapVirtualKeyW;

    #[test]
    fn named_keys_have_fixed_labels() {
        let m = Modifiers::default();
        assert_eq!(vk_to_label(0x0D, 0, m, false), "Enter"); // VK_RETURN
        assert_eq!(vk_to_label(0x74, 0, m, false), "F5"); // VK_F5
        assert_eq!(vk_to_label(0x25, 0, m, false), "←"); // VK_LEFT
        assert_eq!(vk_to_label(0x1B, 0, m, false), "Esc"); // VK_ESCAPE
    }

    #[test]
    fn letter_case_follows_shift_and_caps() {
        let scan = unsafe { MapVirtualKeyW(0x41, 0) }; // 'A'
        let plain = Modifiers::default();
        let shifted = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(vk_to_label(0x41, scan, plain, false), "a"); // no caps, no shift
        assert_eq!(vk_to_label(0x41, scan, plain, true), "A"); // CapsLock on
        assert_eq!(vk_to_label(0x41, scan, shifted, false), "A"); // Shift
    }

    #[test]
    fn chord_letter_honors_caps_and_shift() {
        // Regression: Win+F must honor CapsLock/Shift in the chord path.
        let scan = unsafe { MapVirtualKeyW(0x46, 0) }; // 'F'
        let win = Modifiers {
            win: true,
            ..Default::default()
        };
        assert_eq!(vk_to_label(0x46, scan, win, true), "Win+F"); // CapsLock on
        assert_eq!(vk_to_label(0x46, scan, win, false), "Win+f"); // CapsLock off
    }

    #[test]
    fn ctrl_letter_is_a_chord() {
        let m = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let scan = unsafe { MapVirtualKeyW(0x41, 0) };
        let label = vk_to_label(0x41, scan, m, false);
        assert!(
            label.starts_with("Ctrl+"),
            "expected a chord, got: {label:?}"
        );
    }

    #[test]
    fn digit_resolves_to_character_not_hex() {
        let m = Modifiers::default();
        let scan = unsafe { MapVirtualKeyW(0x31, 0) }; // '1'
        let label = vk_to_label(0x31, scan, m, false);
        assert!(
            !label.starts_with("VK_"),
            "digit fell back to hex: {label:?}"
        );
    }

    #[test]
    fn fn_key_is_labeled() {
        let m = Modifiers::default();
        // Unknown scan code under the 0xFF placeholder falls back to "Fn".
        assert_eq!(vk_to_label(0xFF, 0, m, false), "Fn");
        assert_eq!(combo_label(0xFF, 0, m, false, false), "Fn");
        // A known hardware-feature scan code is named (mic mute = 0x63 on ThinkPad).
        assert_eq!(vk_to_label(0xFF, 0x63, m, false), "Mic");
        assert_eq!(combo_label(0xFF, 0x63, m, false, false), "Mic");
    }

    #[test]
    fn media_keys_have_friendly_labels() {
        let m = Modifiers::default();
        assert_eq!(vk_to_label(0xAD, 0, m, false), "Mute"); // VK_VOLUME_MUTE
        assert_eq!(vk_to_label(0xAE, 0, m, false), "Vol−"); // VK_VOLUME_DOWN
        assert_eq!(vk_to_label(0xAF, 0, m, false), "Vol+"); // VK_VOLUME_UP
        assert_eq!(vk_to_label(0xB3, 0, m, false), "Play/Pause"); // VK_MEDIA_PLAY_PAUSE
        assert_eq!(vk_to_label(0xB0, 0, m, false), "Next"); // VK_MEDIA_NEXT_TRACK
        assert_eq!(vk_to_label(0xB1, 0, m, false), "Prev"); // VK_MEDIA_PREV_TRACK
    }

    #[test]
    fn combination_mode_keeps_modifiers_visible() {
        // Shift+1 in combination mode shows the keys, not the produced symbol.
        let scan = unsafe { MapVirtualKeyW(0x31, 0) }; // '1'
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        let label = combo_label(0x31, scan, shift, false, false);
        assert!(label.starts_with("Shift+"), "got {label:?}");
    }

    #[test]
    fn combination_mode_renders_altgr() {
        // AltGr shows as a single "AltGr+", not "Ctrl+Alt+".
        let scan = unsafe { MapVirtualKeyW(0x31, 0) };
        let m = Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        let label = combo_label(0x31, scan, m, false, true);
        assert!(label.starts_with("AltGr+"), "got {label:?}");
        assert!(
            !label.contains("Ctrl"),
            "AltGr must not show Ctrl: {label:?}"
        );
    }
}
