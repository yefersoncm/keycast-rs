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

use anyhow::{Context, Result};
use crossbeam_channel::Sender;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::Instant;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::events::{HookEvent, Modifiers};

// The hook callback can't capture variables, so the sender lives in a static.
// OnceLock gives us thread-safe lazy initialization without needing unsafe.
static SENDER: OnceLock<Sender<HookEvent>> = OnceLock::new();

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
        let event = HookEvent {
            vk_code: kb_struct.vkCode,
            label: vk_to_label(kb_struct.vkCode),
            is_down,
            modifiers: read_modifier_state(),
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
        shift: is_down(VK_SHIFT as i32)
            || is_down(VK_LSHIFT as i32)
            || is_down(VK_RSHIFT as i32),
        alt: is_down(VK_MENU as i32)
            || is_down(VK_LMENU as i32)
            || is_down(VK_RMENU as i32),
        win: is_down(VK_LWIN as i32) || is_down(VK_RWIN as i32),
    }
}

/// Translate a Windows virtual-key code into a human-readable label.
///
/// Only covers the common cases for Hito 1. We'll expand this in Hito 7 when
/// styling work begins (e.g. distinguish numpad keys, render arrow glyphs, etc.).
fn vk_to_label(vk: u32) -> String {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    // Letters: A-Z map directly to VK codes 0x41..=0x5A
    if (0x41..=0x5A).contains(&vk) {
        return ((vk as u8) as char).to_string();
    }

    // Top-row numbers: 0-9 map to VK codes 0x30..=0x39
    if (0x30..=0x39).contains(&vk) {
        return ((vk as u8) as char).to_string();
    }

    // Function keys F1..F12
    if (VK_F1 as u32..=VK_F12 as u32).contains(&vk) {
        return format!("F{}", vk - VK_F1 as u32 + 1);
    }

    // Named special keys
    match vk as u16 {
        VK_SPACE => "Space".into(),
        VK_RETURN => "Enter".into(),
        VK_ESCAPE => "Esc".into(),
        VK_TAB => "Tab".into(),
        VK_BACK => "Backspace".into(),
        VK_DELETE => "Delete".into(),
        VK_INSERT => "Insert".into(),
        VK_HOME => "Home".into(),
        VK_END => "End".into(),
        VK_PRIOR => "PageUp".into(),
        VK_NEXT => "PageDown".into(),
        VK_UP => "↑".into(),
        VK_DOWN => "↓".into(),
        VK_LEFT => "←".into(),
        VK_RIGHT => "→".into(),
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => "Shift".into(),
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => "Ctrl".into(),
        VK_LMENU | VK_RMENU | VK_MENU => "Alt".into(),
        VK_LWIN | VK_RWIN => "Win".into(),
        VK_CAPITAL => "CapsLock".into(),
        _ => format!("VK_{:#X}", vk), // unknown keys: show hex code so we can identify them
    }
}
