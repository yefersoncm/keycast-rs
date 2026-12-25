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
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, ToUnicodeEx, VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_NUMLOCK, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL,
    VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_EXTENDED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::events::{HookEvent, Modifiers};

// The hook callback can't capture variables, so the sender lives in a static.
// OnceLock gives us thread-safe lazy initialization without needing unsafe.
static SENDER: OnceLock<Sender<HookEvent>> = OnceLock::new();

// Win32 thread id of the hook thread, captured once the message loop owns it.
// Lets another thread (e.g. the tray's Quit) post WM_QUIT to unblock GetMessageW
// so the hook uninstalls and the thread exits cleanly. 0 = not yet running.
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);

/// A lock key's toggle state (Caps, Num or Scroll Lock), tracked from the key
/// events the hook sees. A thread that never reads keyboard messages (the
/// overlay) gets a stale answer from `GetKeyState`, so the overlay reads this
/// instead.
struct LockKey {
    vk: u16,
    on: AtomicBool,
    /// Whether the key is physically held, so auto-repeat doesn't toggle again.
    held: AtomicBool,
    /// When the hook last saw an event of this key (ms since `clock_ms`
    /// started), so a resync right after a toggle can't revert it before
    /// Windows has applied it.
    last_event_ms: AtomicU64,
}

impl LockKey {
    const fn new(vk: u16) -> Self {
        Self {
            vk,
            on: AtomicBool::new(false),
            held: AtomicBool::new(false),
            last_event_ms: AtomicU64::new(0),
        }
    }

    fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// The live state from Windows. Only meaningful on a thread that hasn't
    /// read keyboard messages (see [`resync_locks`]).
    fn live(&self) -> bool {
        // SAFETY: GetKeyState is always safe to call.
        (unsafe { GetKeyState(i32::from(self.vk)) } & 0x0001) != 0
    }

    /// Update the tracked state for one key event.
    fn track(&self, vk: u32, is_down: bool) {
        if vk != u32::from(self.vk) {
            return;
        }
        self.last_event_ms
            .store(clock_ms().max(1), Ordering::Relaxed);
        if is_down {
            if !self.held.swap(true, Ordering::Relaxed) {
                self.on.fetch_xor(true, Ordering::Relaxed);
            }
        } else {
            self.held.store(false, Ordering::Relaxed);
        }
    }

    /// Adopt `live` unless the key was used too recently or is held.
    fn resync(&self, live: bool, name: &str) {
        let quiet = clock_ms().saturating_sub(self.last_event_ms.load(Ordering::Relaxed))
            > LOCK_RESYNC_QUIET_MS;
        if quiet
            && !self.held.load(Ordering::Relaxed)
            && self.on.swap(live, Ordering::Relaxed) != live
        {
            log::debug!("{name} state resynced to {live}");
        }
    }
}

static CAPS: LockKey = LockKey::new(VK_CAPITAL);
static NUM: LockKey = LockKey::new(VK_NUMLOCK);
static SCROLL: LockKey = LockKey::new(VK_SCROLL);

// Whether a resync thread is running, so they never pile up.
static LOCK_RESYNC_RUNNING: AtomicBool = AtomicBool::new(false);

/// Quiet period after a lock key event during which a resync is skipped.
const LOCK_RESYNC_QUIET_MS: u64 = 600;

/// Monotonic milliseconds since the first call.
fn clock_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Current Caps Lock toggle state as seen by the hook.
pub fn caps_lock_on() -> bool {
    CAPS.is_on()
}

/// Current Num Lock toggle state as seen by the hook.
pub fn num_lock_on() -> bool {
    NUM.is_on()
}

/// Current Scroll Lock toggle state as seen by the hook.
pub fn scroll_lock_on() -> bool {
    SCROLL.is_on()
}

/// Correct the tracked lock states (Caps, Num and Scroll Lock) against
/// Windows.
///
/// Tracking from hook events alone drifts when an event never reaches the
/// hook: keys typed into an elevated window (UIPI), on the secure desktop
/// (lock screen, UAC, Ctrl+Alt+Del), or a toggle made by software. The
/// overlay and hook threads can't ask Windows directly, because `GetKeyState`
/// there answers from their own stale input state. A short-lived thread
/// without a message queue does read the live state, so this runs the query
/// on one. Non-blocking; at most one resync runs at a time.
pub fn resync_locks() {
    if LOCK_RESYNC_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("lock-resync".into())
        .spawn(|| {
            for (lock, name) in [
                (&CAPS, "Caps Lock"),
                (&NUM, "Num Lock"),
                (&SCROLL, "Scroll Lock"),
            ] {
                lock.resync(lock.live(), name);
            }
            LOCK_RESYNC_RUNNING.store(false, Ordering::Release);
        });
    if spawned.is_err() {
        LOCK_RESYNC_RUNNING.store(false, Ordering::Release);
    }
}

/// Windows keyboard layout id (`0x0409` US, `0x080A` Latin American,
/// `0x040A` Spanish…) of the foreground window, which is the layout the
/// user is typing with.
pub fn foreground_klid() -> u16 {
    // SAFETY: plain queries; a null window gives thread 0, whose layout is
    // the calling thread's.
    let hkl = unsafe {
        let hwnd = GetForegroundWindow();
        let tid = if hwnd.is_null() {
            0
        } else {
            GetWindowThreadProcessId(hwnd, std::ptr::null_mut())
        };
        GetKeyboardLayout(tid)
    } as usize as u32;
    klid_of_hkl(hkl)
}

/// Layout id of a keyboard layout handle: its high word, or for the layouts
/// whose handle carries a device id instead (`0xF0nn`, e.g. US-International)
/// the layout that registry entry names, falling back to the language.
fn klid_of_hkl(hkl: u32) -> u16 {
    let (hi, lo) = ((hkl >> 16) as u16, hkl as u16);
    if hi & 0xF000 != 0xF000 {
        return hi;
    }
    static CACHE: std::sync::Mutex<Vec<(u16, u16)>> = std::sync::Mutex::new(Vec::new());
    let id = hi & 0x0FFF;
    if let Ok(cache) = CACHE.lock() {
        if let Some(&(_, klid)) = cache.iter().find(|(k, _)| *k == id) {
            return klid;
        }
    }
    let klid = registry_klid_for_layout_id(id).unwrap_or(lo);
    if let Ok(mut cache) = CACHE.lock() {
        cache.push((id, klid));
    }
    klid
}

/// The low word of the registered layout (`HKLM\...\Keyboard Layouts\0002040A`)
/// whose `Layout Id` value is `id`.
fn registry_klid_for_layout_id(id: u16) -> Option<u16> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, RRF_RT_REG_SZ,
    };
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let path = wide(r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts");
    let value = wide("Layout Id");
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: valid NUL-terminated strings and out-pointers; the key is
    // closed below.
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) } != 0 {
        return None;
    }
    let mut found = None;
    for i in 0.. {
        let mut name = [0u16; 16];
        let mut name_len = name.len() as u32;
        // SAFETY: `name` holds `name_len` u16s.
        let rc = unsafe {
            RegEnumKeyExW(
                key,
                i,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            break;
        }
        let mut data = [0u16; 8];
        let mut data_len = std::mem::size_of_val(&data) as u32;
        // SAFETY: `name` is NUL-terminated by RegEnumKeyExW; `data` holds
        // `data_len` bytes.
        let rc = unsafe {
            RegGetValueW(
                key,
                name.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut data_len,
            )
        };
        if rc != 0 {
            continue;
        }
        let text = String::from_utf16_lossy(&data[..(data_len as usize / 2).min(data.len())]);
        if u16::from_str_radix(text.trim_end_matches('\0'), 16).ok() == Some(id) {
            let klid = String::from_utf16_lossy(&name[..name_len as usize]);
            found = u32::from_str_radix(&klid, 16).ok().map(|k| k as u16);
            break;
        }
    }
    // SAFETY: opened above.
    unsafe { RegCloseKey(key) };
    found
}

/// Update the tracked lock states for one key event.
fn track_locks(vk: u32, is_down: bool) {
    CAPS.track(vk, is_down);
    NUM.track(vk, is_down);
    SCROLL.track(vk, is_down);
}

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

    // Seed the tracked lock states. This thread hasn't read any keyboard
    // message yet, so GetKeyState reflects the current system state here.
    for lock in [&CAPS, &NUM, &SCROLL] {
        lock.on.store(lock.live(), Ordering::Relaxed);
    }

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
        let vk = kb_struct.vkCode;
        let scan = kb_struct.scanCode;
        // CapsLock toggle state (low bit) and whether the AltGr (right Alt) key is
        // down. Only needed on KeyDown — KeyUp never builds labels or calls ToUnicodeEx.
        let (caps_on, altgr) = if is_down {
            (
                // Tracked state: GetKeyState on this thread can be stale.
                CAPS.is_on(),
                (GetKeyState(VK_RMENU as i32) as u16 & 0x8000) != 0,
            )
        } else {
            (false, false)
        };
        let extended = kb_struct.flags & LLKHF_EXTENDED != 0;
        let mut event = build_hook_event(vk, scan, is_down, modifiers, caps_on, altgr);
        event.extended = extended;
        track_locks(vk, is_down);

        // Non-blocking send: if the receiver is full or gone, we drop the event.
        // Blocking here would stall the hook and Windows would kill us.
        if let Some(tx) = SENDER.get() {
            let _ = tx.try_send(event);
        }
    }

    // Always pass the event along the hook chain so we don't break other apps
    CallNextHookEx(std::ptr::null_mut(), ncode, wparam, lparam)
}

/// Build a [`HookEvent`] from raw hook fields. On `KeyUp`, skip `ToUnicodeEx`
/// and label composition — release events are only used downstream to clear
/// held keys.
fn build_hook_event(
    vk: u32,
    scan: u32,
    is_down: bool,
    modifiers: Modifiers,
    caps_on: bool,
    altgr: bool,
) -> HookEvent {
    let (result_label, combo_label, produces_text) = if is_down {
        let (result_label, produces_text) = resolve_result_label(vk, scan, modifiers, caps_on);
        let combo = combo_label(vk, scan, modifiers, caps_on, altgr);
        (result_label, combo, produces_text)
    } else {
        (String::new(), String::new(), false)
    };
    HookEvent {
        vk_code: vk,
        scan_code: scan,
        extended: false,
        result_label,
        combo_label,
        produces_text,
        is_down,
        modifiers,
        timestamp: Instant::now(),
    }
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
/// prefixes (e.g. "Ctrl+C", "Win+→", "Shift+Tab"), and report whether the key
/// produced a printable text character (`produces_text`).
///
/// The label is composed entirely here, where we have the full OS context (vk,
/// scan code, layout, modifier state):
///   - Lone modifiers and named non-text keys (Enter, F5, arrows, …) use a fixed
///     name, with chord prefixes when other modifiers are held (`produces_text = false`).
///   - Text-producing keys are resolved to the *character they actually produce*
///     on the active layout and modifier state via `ToUnicodeEx`. This gives the
///     right case (a/A, ñ/Ñ per Shift+CapsLock), the right symbol (`{`, `!`), and
///     handles AltGr — on a Spanish layout AltGr (= Ctrl+Alt) over the `+` key
///     yields `~`, which we show as `~` rather than "Ctrl+Alt++" (`produces_text = true`).
///   - When a text key is part of a real shortcut (Ctrl/Alt/Win, where no
///     character is produced) we show the base key plus the modifier prefixes
///     (`produces_text = false`).
fn resolve_result_label(vk: u32, scan: u32, mods: Modifiers, caps_on: bool) -> (String, bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    // Lone modifier keys: bare name. (The logic thread skips these, but keep it
    // correct so we never produce nonsense like "Ctrl+Ctrl".)
    match vk as u16 {
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => return ("Shift".into(), false),
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => return ("Ctrl".into(), false),
        VK_LMENU | VK_RMENU | VK_MENU => return ("Alt".into(), false),
        VK_LWIN | VK_RWIN => return ("Win".into(), false),
        _ => {}
    }

    // Function keys F1..F24 (with chord prefixes).
    if (VK_F1 as u32..=VK_F24 as u32).contains(&vk) {
        return (
            with_prefixes(&format!("F{}", vk - VK_F1 as u32 + 1), mods),
            false,
        );
    }

    // Other named non-text keys take priority over character translation (so Tab
    // stays "Tab", not a literal tab character).
    if let Some(name) = named_key(vk as u16, scan) {
        return (with_prefixes(name, mods), false);
    }

    // Text-producing keys. Win, lone Ctrl (without Alt), and lone Alt (without
    // Ctrl) are always shortcuts — never text or AltGr — so go straight to the
    // chord form without invoking ToUnicodeEx. Ctrl+Alt (AltGr) is still
    // translated so layouts that emit characters like `@` or `~` report
    // `produces_text = true`.
    let force_chord = mods.win || (mods.ctrl ^ mods.alt);
    if !force_chord {
        // SAFETY: valid vk/scan from a key event; the 0x4 flag keeps it read-only.
        if let Some(ch) = unsafe { produced_char(vk, scan, mods, caps_on) } {
            return (ch, true);
        }
    }

    // Shortcut on a text key (e.g. Ctrl+[): show the base key + modifier prefixes.
    (
        with_prefixes(&base_key_label(vk, scan, mods, caps_on), mods),
        false,
    )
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
mod caps_tests {
    use super::*;

    #[test]
    fn locks_toggle_once_per_press_ignoring_autorepeat() {
        for lock in [&CAPS, &NUM, &SCROLL] {
            lock.on.store(false, Ordering::Relaxed);
            lock.held.store(false, Ordering::Relaxed);
        }
        let caps = VK_CAPITAL as u32;
        track_locks(caps, true);
        track_locks(caps, true); // auto-repeat
        assert!(caps_lock_on());
        track_locks(caps, false);
        track_locks(0x41, true); // other keys don't toggle
        assert!(caps_lock_on());
        track_locks(caps, true);
        track_locks(caps, false);
        assert!(!caps_lock_on());

        // Num and Scroll Lock toggle on their own keys only.
        track_locks(VK_NUMLOCK as u32, true);
        track_locks(VK_NUMLOCK as u32, false);
        assert!(num_lock_on() && !scroll_lock_on() && !caps_lock_on());
        track_locks(VK_SCROLL as u32, true);
        track_locks(VK_SCROLL as u32, false);
        assert!(num_lock_on() && scroll_lock_on());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::MapVirtualKeyW;

    fn vk_to_label(vk: u32, scan: u32, mods: Modifiers, caps_on: bool) -> String {
        resolve_result_label(vk, scan, mods, caps_on).0
    }

    #[test]
    fn produces_text_distinguishes_typing_from_shortcuts_and_named_keys() {
        let scan_a = unsafe { MapVirtualKeyW(0x41, 0) };
        let plain = Modifiers::default();
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let ctrl_alt = Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };

        assert!(resolve_result_label(0x41, scan_a, plain, false).1);
        assert!(!resolve_result_label(0x41, scan_a, ctrl, false).1);
        assert!(!resolve_result_label(0x2E, 0, ctrl_alt, false).1); // Ctrl+Alt+Delete
        assert!(!resolve_result_label(0x0D, 0, plain, false).1); // Enter

        // Lone Ctrl (with or without Shift), lone Alt, and Win always force the
        // chord path and never report `produces_text = true`.
        let ctrl_shift = Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let win = Modifiers {
            win: true,
            ..Default::default()
        };
        let scan_1 = unsafe { MapVirtualKeyW(0x31, 0) };
        let (cs_label, cs_text) = resolve_result_label(0x31, scan_1, ctrl_shift, false);
        assert!(!cs_text);
        assert!(cs_label.starts_with("Ctrl+Shift+"), "got {cs_label:?}");

        let (alt_label, alt_text) = resolve_result_label(0x41, scan_a, alt, false);
        assert!(!alt_text);
        assert!(alt_label.starts_with("Alt+"), "got {alt_label:?}");

        let (win_label, win_text) = resolve_result_label(0x41, scan_a, win, false);
        assert!(!win_text);
        assert!(win_label.starts_with("Win+"), "got {win_label:?}");
    }

    #[test]
    fn keyup_skips_labels_and_produces_text() {
        let scan_a = unsafe { MapVirtualKeyW(0x41, 0) };
        let plain = Modifiers::default();

        let down = build_hook_event(0x41, scan_a, true, plain, false, false);
        assert!(down.is_down);
        assert!(!down.result_label.is_empty());
        assert!(!down.combo_label.is_empty());
        assert!(down.produces_text);

        let up = build_hook_event(0x41, scan_a, false, plain, false, false);
        assert!(!up.is_down);
        assert_eq!(up.vk_code, 0x41);
        assert_eq!(up.scan_code, scan_a);
        assert!(up.result_label.is_empty());
        assert!(up.combo_label.is_empty());
        assert!(!up.produces_text);
    }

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
