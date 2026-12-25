//! Battery level of a Logitech keyboard, read over HID++ 2.0.
//!
//! Keyboards paired to a Logi Bolt or Unifying receiver (and Logitech
//! Bluetooth keyboards) expose Logitech's HID++ protocol on a vendor-defined
//! HID collection. Windows doesn't surface their battery itself, so a
//! background thread asks the keyboard directly, the same way Logi Options+
//! does:
//!
//! 1. Open every Logitech long-report HID++ collection present: usage page
//!    `0xFF00` usage `0x02` on Bolt/Unifying receivers, `0xFF43`/`0x0202` on
//!    keyboards connected over Bluetooth. The first one with a keyboard wins.
//! 2. Find the keyboard among the receiver's paired devices (feature `0x0005`
//!    device type 0 = keyboard) and a battery feature: Unified Battery
//!    (`0x1004`) or Battery Level Status (`0x1000`).
//! 3. Ask for the status every [`POLL`], and in between listen for the
//!    battery events the keyboard sends by itself (plugging in the cable shows
//!    up at once).
//!
//! The same connection reports the keyboard's Easy-Switch channel (feature
//! `0x1814` Change Host), shown as the F1–F3 LEDs; its fn lock (feature
//! `0x40A3`, toggled with fn+esc), which tells what the top row sends with and
//! without fn; and the top-row keys Logi Options+ handles itself (feature
//! `0x1B04` diverted buttons), which never reach the keyboard hook. The fn key
//! itself reports nothing to anyone: the overlay deduces it from these.
//!
//! The result lives in atomics that the overlay reads; [`current`] returns
//! `None` until a keyboard answered. Every handle sees its own copy of the
//! input reports and requests carry our own software id, so this coexists with
//! Logi Options+.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Battery state of the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryStatus {
    /// Charge, 0–100.
    pub percent: u8,
    /// On external power (charging, or full while plugged in).
    pub charging: bool,
}

// Packed state: bit 31 = valid, bit 8 = charging, low byte = percent.
static STATE: AtomicU32 = AtomicU32::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);
/// Easy-Switch channel (1–3) the keyboard uses for this computer; 0 = unknown.
static CHANNEL: AtomicU8 = AtomicU8::new(0);
/// Fn lock: 0 = unknown, 1 = F1–F12 send F-keys without fn (lock on),
/// 2 = they send their special functions (lock off, the factory default).
static FN_LOCK: AtomicU8 = AtomicU8::new(0);
/// Top-row keys (bit = column, 0 = esc) the keyboard reports held through
/// HID++ diverted-button events.
static HELD_TOP_ROW: AtomicU32 = AtomicU32::new(0);
/// Whether the keyboard found is an MX Keys Mini: 0 = not known yet,
/// 1 = it is, 2 = it isn't (another keyboard answered, or none for a while).
static MX_KEYS_MINI: AtomicU8 = AtomicU8::new(0);
/// Called when something the overlay shows changed, so it redraws at once.
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Register what to call when the battery, channel, fn lock or held top-row
/// keys change (first call wins).
pub fn set_waker(wake: impl Fn() + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(wake));
}

fn wake() {
    if let Some(w) = WAKER.get() {
        w();
    }
}

/// Whether F1–F12 send their standard F-keys without fn (fn lock on), or
/// `None` while unknown.
pub fn f_keys_standard() -> Option<bool> {
    match FN_LOCK.load(Ordering::Relaxed) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// Top-row keys (bit = column, 0 = esc) the keyboard reports held over HID++:
/// the ones Logi Options+ diverts to itself, which Windows never sees.
pub fn held_top_row() -> u32 {
    HELD_TOP_ROW.load(Ordering::Relaxed)
}

fn publish_fn_lock(standard: Option<bool>) {
    let new = match standard {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    if FN_LOCK.swap(new, Ordering::Relaxed) != new {
        log::debug!("Keyboard fn lock: F1-F12 standard {standard:?}");
        wake();
    }
}

/// Whether the Logitech keyboard found over HID++ is an MX Keys Mini:
/// `Some(true)` it is, `Some(false)` another keyboard answered or no
/// receiver / Bluetooth keyboard has been present for [`ABSENT_AFTER`],
/// `None` not known yet. Unchanged while the keyboard sleeps.
pub fn mx_keys_mini() -> Option<bool> {
    match MX_KEYS_MINI.load(Ordering::Relaxed) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

fn publish_mx_keys_mini(found: Option<bool>) {
    let new = match found {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    if MX_KEYS_MINI.swap(new, Ordering::Relaxed) != new {
        log::info!("MX Keys Mini over HID++: {found:?}");
        wake();
    }
}

/// Whether a HID++ device name (feature `0x0005`) is an MX Keys Mini, the
/// Mac edition included.
fn is_mx_keys_mini(name: &str) -> bool {
    name.to_ascii_lowercase().contains("mx keys mini")
}

fn publish_held_top_row(mask: u32) {
    if HELD_TOP_ROW.swap(mask, Ordering::Relaxed) != mask {
        wake();
    }
}

/// From a Fn Inversion (`0x40A3`) answer or event, `[host, state, default,
/// ..]`: whether F1–F12 send standard F-keys (state 0) rather than their
/// special functions (state 1).
fn parse_fn_inversion(params: &[u8]) -> Option<bool> {
    params.get(1).map(|&s| s & 1 == 0)
}

/// Top-row column (0 = esc) of a reprogrammable control on the MX Keys Mini.
fn top_row_column(cid: u16) -> Option<u32> {
    Some(match cid {
        0x00D1 => 1, // Easy-Switch 1-3
        0x00D2 => 2,
        0x00D3 => 3,
        0x00E2 => 4, // backlight down / up
        0x00E3 => 5,
        0x0103 => 6,  // dictation
        0x0108 => 7,  // emoji
        0x010A => 8,  // screen capture
        0x011C => 9,  // microphone mute
        0x00E5 => 10, // play / pause
        0x00E7 => 11, // mute
        0x00E8 => 12, // volume down
        0x00E9 => 13, // volume up
        0x0117 => 14, // delete
        _ => return None,
    })
}

/// Columns held, from a diverted-buttons event: up to four control ids,
/// big-endian and zero-padded (all zeros = everything released).
fn diverted_columns(params: &[u8]) -> u32 {
    params
        .as_chunks::<2>()
        .0
        .iter()
        .take(4)
        .filter_map(|&id| top_row_column(u16::from_be_bytes(id)))
        .fold(0, |mask, col| mask | 1 << col)
}

/// A notification (software id 0) from `device`: `(feature index, event,
/// params)`.
fn notification(report: &[u8], device: u8) -> Option<(u8, u8, &[u8])> {
    (report.len() >= 7 && report[0] == 0x11 && report[1] == device && report[3] & 0x0F == 0)
        .then(|| (report[2], report[3] >> 4, &report[4..]))
}

const VALID: u32 = 1 << 31;
const CHARGING: u32 = 1 << 8;

/// How often the status is requested; battery events arrive in between.
const POLL: Duration = Duration::from_secs(3);
/// How long to wait before looking for a receiver/keyboard again.
const RETRY: Duration = Duration::from_secs(3);
/// Unanswered polls in a row before looking for the keyboard again (~30 s).
const MAX_FAILURES: u32 = 10;
/// Without any answer for this long, the battery is hidden.
const FORGET_AFTER: Duration = Duration::from_secs(600);
/// With no Logitech receiver or Bluetooth keyboard present this long, there
/// is no MX Keys Mini.
const ABSENT_AFTER: Duration = Duration::from_secs(20);
/// Time allowed for one request's answer.
const REPLY_TIMEOUT: Duration = Duration::from_millis(600);
/// Time allowed for the keyboard itself: waking from sleep takes a while.
const KEYBOARD_TIMEOUT: Duration = Duration::from_millis(2000);

/// Our HID++ software id (1–15), echoed back in answers; Options+ uses others.
const SW_ID: u8 = 0x0A;

/// HID++ feature ids.
const FEAT_ROOT_INDEX: u8 = 0x00;
const FEAT_DEVICE_TYPE_NAME: u16 = 0x0005;
const FEAT_UNIFIED_BATTERY: u16 = 0x1004;
const FEAT_BATTERY_STATUS: u16 = 0x1000;
const FEAT_CHANGE_HOST: u16 = 0x1814;
const FEAT_REPROG_CONTROLS: u16 = 0x1B04;
const FEAT_FN_INVERSION: u16 = 0x40A3;

/// Device type reported by feature `0x0005` for keyboards.
const DEVICE_TYPE_KEYBOARD: u8 = 0;

/// Latest battery status, or `None` if no keyboard has answered yet.
pub fn current() -> Option<BatteryStatus> {
    unpack(STATE.load(Ordering::Relaxed))
}

/// Easy-Switch channel (1-based) the keyboard is on for this computer, or
/// `None` while unknown or the keyboard isn't answering.
pub fn current_channel() -> Option<u8> {
    match CHANNEL.load(Ordering::Relaxed) {
        0 => None,
        c => Some(c),
    }
}

fn publish_channel(channel: Option<u8>) {
    let new = channel.unwrap_or(0);
    if CHANNEL.swap(new, Ordering::Relaxed) != new {
        log::debug!("Keyboard Easy-Switch channel: {channel:?}");
        wake();
    }
}

/// Channel (1-based) from a Change Host `getHostInfo` answer:
/// `[host_count, current_host (0-based), ...]`.
fn parse_host_info(params: &[u8]) -> Option<u8> {
    let (&count, &current) = (params.first()?, params.get(1)?);
    (current < count).then_some(current + 1)
}

/// Start the background reader once (no-op on later calls).
pub fn ensure_started() {
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let spawned = std::thread::Builder::new()
            .name("battery".into())
            .spawn(windows::run);
        if let Err(e) = spawned {
            log::warn!("Could not start the battery reader: {e}");
            STARTED.store(false, Ordering::Release);
        }
    }
}

fn pack(status: Option<BatteryStatus>) -> u32 {
    match status {
        Some(s) => VALID | if s.charging { CHARGING } else { 0 } | u32::from(s.percent.min(100)),
        None => 0,
    }
}

fn unpack(v: u32) -> Option<BatteryStatus> {
    (v & VALID != 0).then_some(BatteryStatus {
        percent: (v & 0xFF) as u8,
        charging: v & CHARGING != 0,
    })
}

fn publish(status: Option<BatteryStatus>) {
    let new = pack(status);
    if STATE.swap(new, Ordering::Relaxed) != new {
        log::debug!("Keyboard battery: {status:?}");
        wake();
    }
}

/// Which battery feature a keyboard has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BatteryFeature {
    Unified,
    LevelStatus,
}

/// Parse the payload of Unified Battery `getStatus` (or its event):
/// `[state_of_charge, level_bits, charging_status, external_power]`.
fn parse_unified(params: &[u8]) -> Option<BatteryStatus> {
    let (&soc, &level, &charging) = (params.first()?, params.get(1)?, params.get(2)?);
    // Devices without a precise reading report 0 % and a coarse level.
    let percent = if soc == 0 && level != 0 {
        if level & 0x08 != 0 {
            100
        } else if level & 0x04 != 0 {
            60
        } else if level & 0x02 != 0 {
            20
        } else {
            5
        }
    } else {
        soc.min(100)
    };
    // 1 = charging, 2 = charging slowly, 3 = full (still plugged in).
    Some(BatteryStatus {
        percent,
        charging: matches!(charging, 1..=3),
    })
}

/// Parse the payload of Battery Level Status `getBatteryLevelStatus` (or its
/// event): `[level, next_level, status]`.
fn parse_level_status(params: &[u8]) -> Option<BatteryStatus> {
    let (&level, &status) = (params.first()?, params.get(2)?);
    // 1 = recharging, 2 = almost full, 3 = full, 4 = slow recharge.
    Some(BatteryStatus {
        percent: level.min(100),
        charging: matches!(status, 1..=4),
    })
}

fn parse(feature: BatteryFeature, params: &[u8]) -> Option<BatteryStatus> {
    match feature {
        BatteryFeature::Unified => parse_unified(params),
        BatteryFeature::LevelStatus => parse_level_status(params),
    }
}

/// Function that reads the status for each battery feature.
fn status_function(feature: BatteryFeature) -> u8 {
    match feature {
        BatteryFeature::Unified => 1,
        BatteryFeature::LevelStatus => 0,
    }
}

/// Build a 20-byte HID++ long request.
fn request(device: u8, feature_index: u8, function: u8, params: &[u8]) -> [u8; 20] {
    let mut r = [0u8; 20];
    r[0] = 0x11;
    r[1] = device;
    r[2] = feature_index;
    r[3] = (function << 4) | SW_ID;
    for (dst, src) in r[4..].iter_mut().zip(params) {
        *dst = *src;
    }
    r
}

/// What an incoming long report means for a pending request.
#[derive(Debug, PartialEq, Eq)]
enum Reply<'a> {
    /// The answer, with its parameters.
    Answer(&'a [u8]),
    /// The device rejected the request (HID++ 2.0 error).
    Error,
    /// Unrelated report.
    Other,
}

fn classify<'a>(report: &'a [u8], sent: &[u8; 20]) -> Reply<'a> {
    if report.len() < 7 || report[0] != 0x11 || report[1] != sent[1] {
        return Reply::Other;
    }
    if report[2] == sent[2] && report[3] == sent[3] {
        return Reply::Answer(&report[4..]);
    }
    if report[2] == 0xFF && report[3] == sent[2] && report[4] == sent[3] {
        return Reply::Error;
    }
    Reply::Other
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
        SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    };
    use windows_sys::Win32::Devices::HumanInterfaceDevice::{
        HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData,
        HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, GENERIC_READ,
        GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Threading::CreateEventW;
    use windows_sys::Win32::System::IO::{
        CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
    };

    const LOGITECH_VID: u16 = 0x046D;

    /// An open HID++ long-report collection.
    struct Hidpp {
        handle: HANDLE,
        event: HANDLE,
        /// Device indexes to try: 1–6 behind a receiver, 0xFF for Bluetooth.
        indexes: &'static [u8],
        /// Reports read while waiting for an answer, kept for the event loop
        /// (a key event must not be lost to a battery poll).
        backlog: RefCell<VecDeque<Vec<u8>>>,
    }

    impl Drop for Hidpp {
        fn drop(&mut self) {
            // SAFETY: both handles were opened by us and are closed once.
            unsafe {
                CancelIoEx(self.handle, std::ptr::null());
                CloseHandle(self.handle);
                CloseHandle(self.event);
            }
        }
    }

    impl Hidpp {
        /// Send `req` and wait up to `timeout` for its answer.
        fn call_within(&self, req: &[u8; 20], timeout: Duration) -> Option<Vec<u8>> {
            self.write(req)?;
            let started = Instant::now();
            let deadline = started + timeout;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return None;
                }
                let report = self.read(left).ok()??;
                match classify(&report, req) {
                    Reply::Answer(p) => {
                        let took = started.elapsed();
                        if took > REPLY_TIMEOUT {
                            log::debug!("HID++ device {} answered after {took:?}", req[1]);
                        }
                        return Some(p.to_vec());
                    }
                    Reply::Error => return None,
                    Reply::Other => {
                        let mut backlog = self.backlog.borrow_mut();
                        if backlog.len() >= 64 {
                            backlog.pop_front();
                        }
                        backlog.push_back(report);
                    }
                }
            }
        }

        /// Index of `feature` on `device`, if it has it.
        fn feature_index_within(&self, device: u8, feature: u16, timeout: Duration) -> Option<u8> {
            let [hi, lo] = feature.to_be_bytes();
            let answer =
                self.call_within(&request(device, FEAT_ROOT_INDEX, 0, &[hi, lo]), timeout)?;
            answer.first().copied().filter(|&i| i != 0)
        }

        /// The next input report: first the ones [`Hidpp::call_within`] set
        /// aside, then whatever arrives within `timeout`.
        fn next_report(&self, timeout: Duration) -> Result<Option<Vec<u8>>, ()> {
            if let Some(report) = self.backlog.borrow_mut().pop_front() {
                return Ok(Some(report));
            }
            self.read(timeout)
        }

        fn write(&self, data: &[u8; 20]) -> Option<()> {
            // SAFETY: `ov` and `data` outlive the operation, which completes
            // (or is cancelled and drained) before returning.
            unsafe {
                let mut ov: OVERLAPPED = std::mem::zeroed();
                ov.hEvent = self.event;
                let mut n = 0u32;
                if WriteFile(self.handle, data.as_ptr(), 20, &mut n, &mut ov) == 0
                    && GetLastError() != ERROR_IO_PENDING
                {
                    return None;
                }
                if GetOverlappedResultEx(self.handle, &ov, &mut n, 1000, 0) == 0 {
                    CancelIoEx(self.handle, &ov);
                    GetOverlappedResult(self.handle, &ov, &mut n, 1);
                    return None;
                }
                Some(())
            }
        }

        /// Read one input report, waiting at most `timeout`: `Ok(None)` when
        /// nothing arrived in time, `Err` when the device is gone.
        fn read(&self, timeout: Duration) -> Result<Option<Vec<u8>>, ()> {
            let mut buf = [0u8; 64];
            // SAFETY: as in `write`.
            unsafe {
                let mut ov: OVERLAPPED = std::mem::zeroed();
                ov.hEvent = self.event;
                let mut n = 0u32;
                if ReadFile(
                    self.handle,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &mut n,
                    &mut ov,
                ) == 0
                    && GetLastError() != ERROR_IO_PENDING
                {
                    return Err(());
                }
                // At least 1 ms: with 0 Windows reports ERROR_IO_INCOMPLETE.
                let ms = timeout.as_millis().clamp(1, u128::from(u32::MAX)) as u32;
                if GetOverlappedResultEx(self.handle, &ov, &mut n, ms, 0) == 0 {
                    let err = GetLastError();
                    let timed_out = err == WAIT_TIMEOUT || err == ERROR_IO_INCOMPLETE;
                    CancelIoEx(self.handle, &ov);
                    // A report that completed just before the cancel is kept.
                    if GetOverlappedResult(self.handle, &ov, &mut n, 1) != 0 && n > 0 {
                        return Ok(Some(buf[..n as usize].to_vec()));
                    }
                    return if timed_out { Ok(None) } else { Err(()) };
                }
                Ok(Some(buf[..n as usize].to_vec()))
            }
        }
    }

    /// Open every Logitech HID++ long-report collection present (receivers
    /// and Bluetooth devices alike).
    fn open_hidpp() -> Vec<Hidpp> {
        // SAFETY: standard SetupDi enumeration; every buffer is sized from
        // the API's own answer and the device-info list is destroyed.
        unsafe {
            let mut guid: GUID = std::mem::zeroed();
            HidD_GetHidGuid(&mut guid);
            let set = SetupDiGetClassDevsW(
                &guid,
                std::ptr::null(),
                std::ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            );
            if set == -1 {
                return Vec::new();
            }
            let mut found = Vec::new();
            let mut i = 0;
            loop {
                let mut iface: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
                iface.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
                if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &guid, i, &mut iface) == 0 {
                    break;
                }
                i += 1;
                let mut needed = 0u32;
                SetupDiGetDeviceInterfaceDetailW(
                    set,
                    &iface,
                    std::ptr::null_mut(),
                    0,
                    &mut needed,
                    std::ptr::null_mut(),
                );
                if needed == 0 {
                    continue;
                }
                // u64 storage keeps the detail struct aligned.
                let mut storage = vec![0u64; (needed as usize).div_ceil(8)];
                let detail = storage.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(
                    set,
                    &iface,
                    detail,
                    needed,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ) == 0
                {
                    continue;
                }
                let path = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
                if let Some(h) = try_open(path) {
                    found.push(h);
                }
            }
            SetupDiDestroyDeviceInfoList(set);
            found
        }
    }

    /// Open `path` if it is a Logitech HID++ long-report collection.
    ///
    /// SAFETY: `path` must be a NUL-terminated device path.
    unsafe fn try_open(path: *const u16) -> Option<Hidpp> {
        let handle = CreateFileW(
            path,
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let close = |h| {
            CloseHandle(h);
            None
        };
        let mut attrs: HIDD_ATTRIBUTES = std::mem::zeroed();
        attrs.Size = std::mem::size_of::<HIDD_ATTRIBUTES>() as u32;
        if HidD_GetAttributes(handle, &mut attrs) == 0 || attrs.VendorID != LOGITECH_VID {
            return close(handle);
        }
        let mut pre = 0;
        if HidD_GetPreparsedData(handle, &mut pre) == 0 {
            return close(handle);
        }
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        let ok = HidP_GetCaps(pre, &mut caps) == HIDP_STATUS_SUCCESS;
        HidD_FreePreparsedData(pre);
        if !ok || caps.OutputReportByteLength != 20 {
            return close(handle);
        }
        let indexes: &'static [u8] = match (caps.UsagePage, caps.Usage) {
            (0xFF00, 0x0002) => &[1, 2, 3, 4, 5, 6],
            (0xFF43, 0x0202) => &[0xFF],
            _ => return close(handle),
        };
        let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if event.is_null() {
            return close(handle);
        }
        Some(Hidpp {
            handle,
            event,
            indexes,
            backlog: RefCell::new(VecDeque::new()),
        })
    }

    /// The keyboard behind `dev`: its index, battery feature index and kind.
    ///
    /// A device counts only once it confirms it is a keyboard (feature
    /// `0x0005`): a mouse on the same receiver, or a keyboard that didn't
    /// answer in time, is skipped rather than guessed.
    fn find_keyboard(dev: &Hidpp, known: Option<u8>) -> Option<Keyboard> {
        // The index the keyboard had last time goes first. Then every other
        // slot is asked at once with the patient timeout (a keyboard waking
        // up answers late; empty slots never do), and only the ones that
        // answered are looked at closer.
        if let Some(k) = known.filter(|k| dev.indexes.contains(k)) {
            if let Probe::Keyboard(kb) = probe(dev, k, KEYBOARD_TIMEOUT) {
                return Some(kb);
            }
        }
        let others: Vec<u8> = dev
            .indexes
            .iter()
            .copied()
            .filter(|&i| Some(i) != known)
            .collect();
        answering(dev, &others, KEYBOARD_TIMEOUT)
            .into_iter()
            .find_map(|index| match probe(dev, index, KEYBOARD_TIMEOUT) {
                Probe::Keyboard(k) => Some(k),
                _ => None,
            })
    }

    enum Probe {
        Keyboard(Keyboard),
        /// Answered, but isn't a keyboard with a battery (e.g. the mouse).
        Other,
        /// No answer in time: empty slot, or a device asleep.
        Silent,
    }

    /// Of `slots`, the device indexes that answer a feature lookup within
    /// `timeout` (all asked at once).
    fn answering(dev: &Hidpp, slots: &[u8], timeout: Duration) -> Vec<u8> {
        let [hi, lo] = FEAT_DEVICE_TYPE_NAME.to_be_bytes();
        let reqs: Vec<[u8; 20]> = slots
            .iter()
            .map(|&i| request(i, FEAT_ROOT_INDEX, 0, &[hi, lo]))
            .filter(|r| dev.write(r).is_some())
            .collect();
        let deadline = Instant::now() + timeout;
        let mut answered = Vec::new();
        while answered.len() < reqs.len() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match dev.read(left) {
                Ok(Some(report)) => {
                    for r in &reqs {
                        if matches!(classify(&report, r), Reply::Answer(_))
                            && !answered.contains(&r[1])
                        {
                            answered.push(r[1]);
                        }
                    }
                }
                Ok(None) | Err(()) => break,
            }
        }
        answered
    }

    fn probe(dev: &Hidpp, index: u8, timeout: Duration) -> Probe {
        let Some(tn) = dev.feature_index_within(index, FEAT_DEVICE_TYPE_NAME, timeout) else {
            return Probe::Silent;
        };
        let kind = dev
            .call_within(&request(index, tn, 2, &[]), timeout)
            .and_then(|k| k.first().copied());
        log::debug!("HID++ device {index}: type {kind:?} (0 = keyboard)");
        if kind != Some(DEVICE_TYPE_KEYBOARD) {
            return Probe::Other;
        }
        let name = device_name(dev, index, tn, timeout);
        log::debug!("HID++ device {index}: name {name:?}");
        let battery =
            if let Some(b) = dev.feature_index_within(index, FEAT_UNIFIED_BATTERY, timeout) {
                (b, BatteryFeature::Unified)
            } else if let Some(b) = dev.feature_index_within(index, FEAT_BATTERY_STATUS, timeout) {
                (b, BatteryFeature::LevelStatus)
            } else {
                return Probe::Other;
            };
        Probe::Keyboard(Keyboard {
            index,
            battery: battery.0,
            feature: battery.1,
            change_host: dev.feature_index_within(index, FEAT_CHANGE_HOST, timeout),
            reprog: dev.feature_index_within(index, FEAT_REPROG_CONTROLS, timeout),
            fn_inversion: dev.feature_index_within(index, FEAT_FN_INVERSION, timeout),
            mx_keys_mini: name.as_deref().is_some_and(is_mx_keys_mini),
        })
    }

    /// The marketing name (`"MX Keys Mini"`) through feature `0x0005` at
    /// index `tn`: its length (function 0), then up to 16 characters per
    /// `getDeviceName(offset)` (function 1).
    fn device_name(dev: &Hidpp, index: u8, tn: u8, timeout: Duration) -> Option<String> {
        let len = usize::from(
            *dev.call_within(&request(index, tn, 0, &[]), timeout)?
                .first()?,
        );
        let mut name = Vec::with_capacity(len);
        while name.len() < len.min(64) {
            let part = dev.call_within(&request(index, tn, 1, &[name.len() as u8]), timeout)?;
            let take = (len - name.len()).min(part.len());
            if take == 0 {
                break;
            }
            name.extend_from_slice(&part[..take]);
        }
        Some(
            String::from_utf8_lossy(&name)
                .trim_end_matches('\0')
                .to_owned(),
        )
    }

    /// The keyboard found behind a receiver or over Bluetooth.
    struct Keyboard {
        /// Whether its name says it is an MX Keys Mini.
        mx_keys_mini: bool,
        /// HID++ device index.
        index: u8,
        /// Feature index of the battery feature, and which one it is.
        battery: u8,
        feature: BatteryFeature,
        /// Feature index of Change Host (Easy-Switch), if present.
        change_host: Option<u8>,
        /// Feature index of Reprogrammable Controls, whose diverted-button
        /// events report the top-row keys Logi Options+ handles.
        reprog: Option<u8>,
        /// Feature index of Fn Inversion (the fn lock), if present.
        fn_inversion: Option<u8>,
    }

    impl Keyboard {
        /// Ask which Easy-Switch channel this computer is on.
        fn channel(&self, dev: &Hidpp) -> Option<u8> {
            let ch = self.change_host?;
            dev.call_within(&request(self.index, ch, 0, &[]), KEYBOARD_TIMEOUT)
                .and_then(|p| parse_host_info(&p))
        }

        /// Ask whether F1–F12 send standard F-keys (fn lock on). The host is
        /// named explicitly when known (some firmware mishandles "current").
        fn f_keys_standard(&self, dev: &Hidpp, channel: Option<u8>) -> Option<bool> {
            let fi = self.fn_inversion?;
            let host = channel.map_or(0xFF, |c| c - 1);
            dev.call_within(&request(self.index, fi, 0, &[host]), KEYBOARD_TIMEOUT)
                .and_then(|p| parse_fn_inversion(&p))
        }
    }

    pub(super) fn run() {
        // Last time the keyboard answered; the battery stays on screen through
        // short silences (sleep, a busy receiver) and is hidden only after
        // [`FORGET_AFTER`] without any answer.
        let mut last_seen: Option<Instant> = None;
        // HID++ index the keyboard had, tried first on the next search.
        let mut known: Option<u8> = None;
        // Since when no Logitech receiver or Bluetooth keyboard is present at
        // all (for "no MX Keys Mini"); `None` while one is.
        let mut no_hidpp_since: Option<Instant> = None;
        loop {
            // Try each receiver / Bluetooth collection until one has a keyboard.
            let devices = open_hidpp();
            if devices.is_empty() {
                let since = *no_hidpp_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= ABSENT_AFTER {
                    publish_mx_keys_mini(Some(false));
                }
            } else {
                no_hidpp_since = None;
            }
            let found = devices
                .into_iter()
                .find_map(|dev| find_keyboard(&dev, known).map(|k| (dev, k)));
            let Some((dev, kb)) = found else {
                // Asleep or away: keep showing the last state for a while.
                // Whether it is an MX Keys Mini stays as it was: an asleep
                // keyboard and a missing one look the same from here.
                if last_seen.is_some_and(|t| t.elapsed() >= FORGET_AFTER) {
                    publish(None);
                    publish_channel(None);
                    publish_fn_lock(None);
                    last_seen = None;
                }
                std::thread::sleep(RETRY);
                continue;
            };
            let (index, batt, feature) = (kb.index, kb.battery, kb.feature);
            known = Some(index);
            publish_mx_keys_mini(Some(kb.mx_keys_mini));
            log::info!(
                "Keyboard battery: HID++ device {index}, feature {feature:?}, \
                 Easy-Switch {}",
                kb.change_host.is_some()
            );
            // Poll, then listen for events until the next poll. Keep asking the
            // same keyboard through short silences; look again (it may have
            // moved to Bluetooth or another receiver) after a longer one, or
            // at once if the device disappeared.
            let mut failures = 0;
            let mut channel = None;
            let mut fn_lock = None;
            'connected: while failures < MAX_FAILURES {
                let req = request(index, batt, status_function(feature), &[]);
                match dev
                    .call_within(&req, KEYBOARD_TIMEOUT)
                    .and_then(|p| parse(feature, &p))
                {
                    Some(status) => {
                        failures = 0;
                        last_seen = Some(Instant::now());
                        publish(Some(status));
                        // The channel only changes if the keyboard is
                        // re-paired; ask once per connection.
                        if channel.is_none() {
                            channel = kb.channel(&dev);
                        }
                        publish_channel(channel);
                        if fn_lock.is_none() {
                            fn_lock = kb.f_keys_standard(&dev, channel);
                            if fn_lock.is_some() {
                                publish_fn_lock(fn_lock);
                            }
                        }
                    }
                    None => {
                        failures += 1;
                        // Usually asleep (it answers again on the next key
                        // press): keep the battery and the channel LED.
                        log::debug!("Keyboard battery: no answer ({failures}/{MAX_FAILURES})");
                    }
                }
                let next = Instant::now() + POLL;
                loop {
                    let left = next.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    match dev.next_report(left) {
                        Ok(Some(report)) => {
                            let Some((feat, event, p)) = notification(&report, index) else {
                                continue;
                            };
                            log::trace!(
                                "HID++ event: feature index {feat}, event {event}, {:02X?}",
                                &p[..p.len().min(8)]
                            );
                            if feat == batt {
                                if let Some(status) = parse(feature, p) {
                                    failures = 0;
                                    last_seen = Some(Instant::now());
                                    publish(Some(status));
                                }
                            } else if Some(feat) == kb.reprog && event == 0 {
                                // A key event: the keyboard is awake.
                                failures = 0;
                                last_seen = Some(Instant::now());
                                publish_held_top_row(diverted_columns(p));
                            } else if Some(feat) == kb.fn_inversion && event == 0 {
                                if let Some(standard) = parse_fn_inversion(p) {
                                    fn_lock = Some(standard);
                                    publish_fn_lock(fn_lock);
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(()) => {
                            // Receiver unplugged or Bluetooth link dropped.
                            log::debug!("Keyboard battery: HID++ device gone");
                            publish_channel(None);
                            publish_held_top_row(0);
                            break 'connected;
                        }
                    }
                }
            }
            drop(dev);
            // Silent or gone: nothing is reported held any more.
            publish_held_top_row(0);
            if last_seen.is_some_and(|t| t.elapsed() >= FORGET_AFTER) {
                publish(None);
                publish_channel(None);
                publish_fn_lock(None);
                last_seen = None;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_round_trips() {
        assert_eq!(unpack(pack(None)), None);
        for s in [
            BatteryStatus {
                percent: 0,
                charging: false,
            },
            BatteryStatus {
                percent: 85,
                charging: true,
            },
            BatteryStatus {
                percent: 100,
                charging: false,
            },
        ] {
            assert_eq!(unpack(pack(Some(s))), Some(s));
        }
    }

    #[test]
    fn unified_status_parses_charge_and_charging() {
        assert_eq!(
            parse_unified(&[85, 0x04, 0, 0]),
            Some(BatteryStatus {
                percent: 85,
                charging: false
            })
        );
        assert_eq!(
            parse_unified(&[40, 0x04, 1, 1]),
            Some(BatteryStatus {
                percent: 40,
                charging: true
            })
        );
        // Full while still plugged in shows the bolt.
        assert_eq!(
            parse_unified(&[100, 0x08, 3, 1]).map(|s| s.charging),
            Some(true)
        );
        // Error status: not charging.
        assert_eq!(
            parse_unified(&[50, 0x04, 4, 0]).map(|s| s.charging),
            Some(false)
        );
        // No precise reading: coarse level.
        assert_eq!(parse_unified(&[0, 0x02, 0, 0]).map(|s| s.percent), Some(20));
        assert_eq!(parse_unified(&[1]), None);
    }

    #[test]
    fn host_info_gives_one_based_channel() {
        assert_eq!(parse_host_info(&[3, 0, 0]), Some(1));
        assert_eq!(parse_host_info(&[3, 2, 0]), Some(3));
        assert_eq!(parse_host_info(&[3, 3, 0]), None, "out of range");
        assert_eq!(parse_host_info(&[3]), None);
    }

    #[test]
    fn level_status_parses_charge_and_charging() {
        assert_eq!(
            parse_level_status(&[70, 50, 0]),
            Some(BatteryStatus {
                percent: 70,
                charging: false
            })
        );
        assert_eq!(
            parse_level_status(&[70, 50, 1]).map(|s| s.charging),
            Some(true)
        );
        assert_eq!(
            parse_level_status(&[70, 50, 5]).map(|s| s.charging),
            Some(false)
        );
    }

    #[test]
    fn replies_are_matched_to_their_request() {
        let req = request(2, 0x08, 1, &[]);
        assert_eq!(req[0..4], [0x11, 2, 0x08, 0x1A]);
        let mut answer = [0u8; 20];
        answer[..7].copy_from_slice(&[0x11, 2, 0x08, 0x1A, 77, 4, 0]);
        assert_eq!(classify(&answer, &req), Reply::Answer(&answer[4..]));
        let mut error = [0u8; 20];
        error[..6].copy_from_slice(&[0x11, 2, 0xFF, 0x08, 0x1A, 0x05]);
        assert_eq!(classify(&error, &req), Reply::Error);
        let mut other = answer;
        other[1] = 3;
        assert_eq!(classify(&other, &req), Reply::Other);

        let mut event = [0u8; 20];
        event[..7].copy_from_slice(&[0x11, 2, 0x08, 0x00, 60, 4, 1]);
        assert_eq!(notification(&event, 2), Some((0x08, 0, &event[4..])));
        assert_eq!(notification(&event, 3), None, "another device");
        assert_eq!(notification(&answer, 2), None, "our own answer");
    }

    #[test]
    fn fn_lock_state_from_answer_and_event() {
        // Answer to getFnInversion and the event fn+esc sends, as read from
        // an MX Keys Mini: [host, state, default, ..].
        assert_eq!(parse_fn_inversion(&[0, 0, 1, 1]), Some(true));
        assert_eq!(parse_fn_inversion(&[0, 1, 1, 1]), Some(false));
        assert_eq!(parse_fn_inversion(&[0]), None);
    }

    #[test]
    fn diverted_buttons_map_to_top_row_columns() {
        // Play/pause (F10) held, as an MX Keys Mini reports it.
        assert_eq!(diverted_columns(&[0x00, 0xE5, 0, 0, 0, 0, 0, 0]), 1 << 10);
        // Emoji (F7) and volume up held together; unknown ids are ignored.
        let both = [0x01, 0x08, 0x00, 0xE9, 0x12, 0x34, 0, 0];
        assert_eq!(diverted_columns(&both), 1 << 7 | 1 << 13);
        // All released.
        assert_eq!(diverted_columns(&[0; 16]), 0);
    }
}
