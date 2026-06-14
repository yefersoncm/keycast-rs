//! Diagnostic input probe for special / multimedia keys (Hito 10 recon).
//!
//! Logs three input sources side by side so we can see, on THIS exact machine,
//! how each key is delivered:
//!
//! - HOOK: what a `WH_KEYBOARD_LL` low-level keyboard hook sees (VK codes) — the
//!   path KeyCast uses today.
//! - RAWINPUT: HID Consumer (page 0x0C) / System Control (page 0x01) / keyboard
//!   raw input, received in the BACKGROUND via `RIDEV_INPUTSINK` — the path
//!   brightness / mic-mute keys would use IF they emit HID at all.
//! - APPCMD: `WM_APPCOMMAND` (best-effort; a background window rarely gets it).
//!
//! Run it, then press, one at a time pausing between each: Fn+F4 (mic mute),
//! brightness up/down, volume up/down/mute, play/pause, next/prev track. Whatever
//! logs — or does NOT — tells us what is catchable on your ThinkPad.
//!
//!   cargo run --example input_probe
//!
//! Output goes to the console AND to %TEMP%\keycast_probe.log. Press Ctrl+C (or
//! close the window) to stop.

use std::ffi::c_void;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows_sys::Win32::Foundation::{GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, RegisterRawInputDevices, HRAWINPUT, RAWINPUT,
    RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK, RIDI_DEVICEINFO, RID_DEVICE_INFO, RID_INPUT,
    RIM_TYPEHID, RIM_TYPEKEYBOARD,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
    SetWindowsHookExW, TranslateMessage, HWND_MESSAGE, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL,
    WM_APPCOMMAND, WM_INPUT, WM_KEYDOWN, WM_SYSKEYDOWN, WNDCLASSW,
};

static LOG: OnceLock<Mutex<std::fs::File>> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();

fn log_line(source: &str, msg: &str) {
    let t = START.get().map(|i| i.elapsed().as_millis()).unwrap_or(0);
    let line = format!("[{t:>8}ms] {source:<8} {msg}");
    println!("{line}");
    if let Some(m) = LOG.get() {
        if let Ok(mut f) = m.lock() {
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Friendly name for the interesting virtual-key codes (media/volume/browser/etc.).
fn vk_name(vk: u32) -> String {
    let name = match vk {
        0xAD => "VK_VOLUME_MUTE",
        0xAE => "VK_VOLUME_DOWN",
        0xAF => "VK_VOLUME_UP",
        0xB0 => "VK_MEDIA_NEXT_TRACK",
        0xB1 => "VK_MEDIA_PREV_TRACK",
        0xB2 => "VK_MEDIA_STOP",
        0xB3 => "VK_MEDIA_PLAY_PAUSE",
        0xB4 => "VK_LAUNCH_MAIL",
        0xB5 => "VK_LAUNCH_MEDIA_SELECT",
        0xB6 => "VK_LAUNCH_APP1",
        0xB7 => "VK_LAUNCH_APP2",
        0xA6 => "VK_BROWSER_BACK",
        0xA7 => "VK_BROWSER_FORWARD",
        0xA8 => "VK_BROWSER_REFRESH",
        0xA9 => "VK_BROWSER_STOP",
        0xAA => "VK_BROWSER_SEARCH",
        0xAB => "VK_BROWSER_FAVORITES",
        0xAC => "VK_BROWSER_HOME",
        0xFF => "0xFF (Fn / unassigned placeholder)",
        _ => "",
    };
    if name.is_empty() {
        format!("VK 0x{vk:02X}")
    } else {
        format!("{name} (0x{vk:02X})")
    }
}

/// Friendly name for a WM_APPCOMMAND command id.
fn appcommand_name(cmd: u32) -> String {
    let name = match cmd {
        8 => "VOLUME_MUTE",
        9 => "VOLUME_DOWN",
        10 => "VOLUME_UP",
        11 => "MEDIA_NEXTTRACK",
        12 => "MEDIA_PREVIOUSTRACK",
        13 => "MEDIA_STOP",
        14 => "MEDIA_PLAY_PAUSE",
        24 => "MICROPHONE_VOLUME_MUTE",
        25 => "MICROPHONE_VOLUME_DOWN",
        26 => "MICROPHONE_VOLUME_UP",
        44 => "MIC_ON_OFF_TOGGLE",
        _ => "",
    };
    if name.is_empty() {
        format!("APPCOMMAND {cmd}")
    } else {
        format!("APPCOMMAND_{name} ({cmd})")
    }
}

/// Best-effort label for a HID usage on the Consumer (0x0C) or System Control
/// (0x01) pages — the special/media keys we care about.
fn hid_usage_name(page: u16, usage: u16) -> Option<&'static str> {
    match (page, usage) {
        (0x0C, 0x006F) => Some("Brightness Increment"),
        (0x0C, 0x0070) => Some("Brightness Decrement"),
        (0x0C, 0x00E2) => Some("Mute"),
        (0x0C, 0x00E9) => Some("Volume Up"),
        (0x0C, 0x00EA) => Some("Volume Down"),
        (0x0C, 0x00CD) => Some("Play/Pause"),
        (0x0C, 0x00B0) => Some("Play"),
        (0x0C, 0x00B1) => Some("Pause"),
        (0x0C, 0x00B5) => Some("Next Track"),
        (0x0C, 0x00B6) => Some("Prev Track"),
        (0x0C, 0x00B7) => Some("Stop"),
        (0x0C, 0x00D5) => Some("Start/Stop Microphone Capture"),
        (0x01, 0x00A9) => Some("System Microphone Mute"),
        _ => None,
    }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN) {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        let injected = (kb.flags & 0x10) != 0; // LLKHF_INJECTED
        log_line(
            "HOOK",
            &format!(
                "down {} scan=0x{:02X}{}",
                vk_name(kb.vkCode),
                kb.scanCode,
                if injected { " [injected]" } else { "" }
            ),
        );
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Read the top-level usage page/usage of the device that sent a raw-input report.
unsafe fn device_collection(hdevice: HANDLE) -> Option<(u16, u16)> {
    let mut info: RID_DEVICE_INFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<RID_DEVICE_INFO>() as u32;
    let mut size = info.cbSize;
    let r = GetRawInputDeviceInfoW(
        hdevice,
        RIDI_DEVICEINFO,
        &mut info as *mut _ as *mut c_void,
        &mut size,
    );
    if r == u32::MAX || r == 0 {
        return None;
    }
    let hid = info.Anonymous.hid;
    Some((hid.usUsagePage, hid.usUsage))
}

unsafe fn handle_raw_input(lparam: LPARAM) {
    let hri = lparam as HRAWINPUT;
    // Size the buffer.
    let mut size: u32 = 0;
    GetRawInputData(
        hri,
        RID_INPUT,
        std::ptr::null_mut(),
        &mut size,
        std::mem::size_of::<RAWINPUTHEADER>() as u32,
    );
    if size == 0 {
        return;
    }
    let mut buf = vec![0u8; size as usize];
    let got = GetRawInputData(
        hri,
        RID_INPUT,
        buf.as_mut_ptr() as *mut c_void,
        &mut size,
        std::mem::size_of::<RAWINPUTHEADER>() as u32,
    );
    if got == u32::MAX || got == 0 {
        return;
    }
    let ri = &*(buf.as_ptr() as *const RAWINPUT);

    if ri.header.dwType == RIM_TYPEHID {
        let hid = &ri.data.hid;
        let total = (hid.dwSizeHid as usize) * (hid.dwCount as usize);
        let bytes = std::slice::from_raw_parts(hid.bRawData.as_ptr(), total);
        let hex: String = bytes.iter().map(|b| format!("{b:02X} ")).collect();
        let coll = device_collection(ri.header.hDevice);
        let coll_str = coll
            .map(|(p, u)| format!("collection page=0x{p:02X} usage=0x{u:02X}"))
            .unwrap_or_else(|| "collection ?".into());

        // Try to name a usage we recognise from the raw bytes (consumer/system
        // reports usually carry the 16-bit usage straight in the report body).
        let mut decoded = String::new();
        if let Some((page, _)) = coll {
            for w in bytes.windows(2) {
                let usage = u16::from_le_bytes([w[0], w[1]]);
                if let Some(name) = hid_usage_name(page, usage) {
                    decoded = format!(" -> {name} (page 0x{page:02X} usage 0x{usage:04X})");
                    break;
                }
            }
        }
        log_line(
            "RAWINPUT",
            &format!(
                "HID {coll_str} sizeHid={} bytes=[ {hex}]{decoded}",
                hid.dwSizeHid
            ),
        );
    } else if ri.header.dwType == RIM_TYPEKEYBOARD {
        let kb = &ri.data.keyboard;
        // Only log key-down-ish messages to cut noise (Message: WM_KEYDOWN/SYSKEYDOWN).
        if kb.Message == WM_KEYDOWN || kb.Message == WM_SYSKEYDOWN {
            log_line(
                "RAWINPUT",
                &format!(
                    "KBD {} make=0x{:02X} flags=0x{:04X}",
                    vk_name(kb.VKey as u32),
                    kb.MakeCode,
                    kb.Flags
                ),
            );
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_INPUT => {
            handle_raw_input(lparam);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_APPCOMMAND => {
            // GET_APPCOMMAND_LPARAM: high word, low 12 bits.
            let cmd = ((lparam >> 16) as u32) & 0x0FFF;
            log_line("APPCMD", &appcommand_name(cmd));
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    START.set(Instant::now()).ok();
    let log_path = std::env::temp_dir().join("keycast_probe.log");
    if let Ok(f) = std::fs::File::create(&log_path) {
        LOG.set(Mutex::new(f)).ok();
    }
    log_line("INFO", "KeyCast input probe started.");
    log_line("INFO", &format!("Log file: {}", log_path.display()));
    log_line(
        "INFO",
        "Press, one at a time with a pause: Fn+F4 (mic), brightness up/down, volume up/down/mute, play/pause, next/prev.",
    );

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());

        // Message-only window to receive WM_INPUT.
        let class_name = to_wide("KeyCastProbeWindow");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = hinstance;
        wc.lpszClassName = class_name.as_ptr();
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            to_wide("probe").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            log_line(
                "ERROR",
                &format!("CreateWindowExW failed (err {})", GetLastError()),
            );
            return;
        }

        // Register the HID collections that carry media / brightness / mic keys.
        // RIDEV_INPUTSINK => receive even though we are never the foreground window.
        let devices = [
            // Consumer Control (volume, media, brightness, mic-capture usages).
            RAWINPUTDEVICE {
                usUsagePage: 0x0C,
                usUsage: 0x01,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
            // System Control (modern System Microphone Mute = usage 0xA9 lives here).
            RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x80,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
            // Keyboard (to also see HID-level keyboard raw input for comparison).
            RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x06,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
        ];
        let ok = RegisterRawInputDevices(
            devices.as_ptr(),
            devices.len() as u32,
            std::mem::size_of::<RAWINPUTDEVICE>() as u32,
        );
        if ok == 0 {
            log_line(
                "ERROR",
                &format!("RegisterRawInputDevices failed (err {})", GetLastError()),
            );
        } else {
            log_line(
                "INFO",
                "Raw Input registered (Consumer 0x0C, System 0x01/0x80, Keyboard 0x01/0x06).",
            );
        }

        // Low-level keyboard hook, so we can compare what the VK path sees.
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), hinstance, 0);
        if hook.is_null() {
            log_line(
                "ERROR",
                &format!("SetWindowsHookExW failed (err {})", GetLastError()),
            );
        } else {
            log_line(
                "INFO",
                "WH_KEYBOARD_LL hook installed. Ready — start pressing keys.",
            );
        }

        // Message loop (drives both WM_INPUT dispatch and the LL hook callback).
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
