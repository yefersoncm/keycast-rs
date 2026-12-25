//! Power-mode (Windows performance slider) change observer.
//!
//! On a ThinkPad, Fn+F8 cycles the Windows power mode (Better Battery / Balanced /
//! Best Performance). The keypress itself is firmware-absorbed and invisible to any
//! hook, Raw Input, or HID listener — but the resulting power-mode change IS
//! observable via `PowerRegisterForEffectivePowerModeNotifications`. We surface the
//! change as a synthetic "Rendimiento: X" keycap through the normal pipeline. This
//! is best-effort and "shows the effect" (like brightness): it only appears when
//! the mode actually changes, and also fires if the mode is changed by other means.

use crossbeam_channel::Sender;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use crate::events::{HookEvent, Modifiers};

/// Sentinel VK for synthetic power-mode events (outside the real VK range).
pub const VK_POWER_MODE: u32 = 0xF000_0002;

/// The OS callback can't capture, so the sender lives in a static (like the hook).
static TX: OnceLock<Sender<HookEvent>> = OnceLock::new();
/// The API fires once at registration with the current mode; skip that one so we
/// only report actual changes, not the startup state.
static SEEN_FIRST: AtomicBool = AtomicBool::new(false);

/// Register for effective-power-mode change notifications and feed them into the
/// event pipeline. Detached / fire-and-forget; self-disables on failure.
pub fn register(tx: Sender<HookEvent>) {
    #[cfg(windows)]
    {
        if TX.set(tx).is_err() {
            return;
        }
        use windows_sys::Win32::System::Power::{
            PowerRegisterForEffectivePowerModeNotifications, EFFECTIVE_POWER_MODE_V2,
        };
        let mut handle: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: standard Win32 registration; `callback` is a 'static fn; the
        // registration handle is intentionally never unregistered (process lifetime).
        let status = unsafe {
            PowerRegisterForEffectivePowerModeNotifications(
                EFFECTIVE_POWER_MODE_V2,
                Some(callback),
                std::ptr::null(),
                &mut handle,
            )
        };
        if status == 0 {
            log::info!("Power-mode observer active (effective power mode)");
        } else {
            log::warn!("Power-mode observer disabled (PowerRegister... status {status})");
        }
    }
    #[cfg(not(windows))]
    let _ = tx;
}

#[cfg(windows)]
unsafe extern "system" fn callback(
    mode: windows_sys::Win32::System::Power::EFFECTIVE_POWER_MODE,
    _context: *const std::ffi::c_void,
) {
    // Swallow the initial callback (current mode at registration).
    if !SEEN_FIRST.swap(true, Ordering::Relaxed) {
        return;
    }
    let Some(tx) = TX.get() else { return };
    let label = format!("Rendimiento: {}", mode_label(mode));
    let now = Instant::now();
    // Synthetic tap (down then up) so it shows briefly and fades like a key.
    let make = |is_down| HookEvent {
        vk_code: VK_POWER_MODE,
        scan_code: 0,
        extended: false,
        result_label: label.clone(),
        combo_label: label.clone(),
        produces_text: false,
        is_down,
        modifiers: Modifiers::default(),
        timestamp: now,
    };
    let _ = tx.try_send(make(true));
    let _ = tx.try_send(make(false));
}

#[cfg(windows)]
#[allow(non_upper_case_globals)] // the EffectivePowerMode* names come from windows-sys
fn mode_label(mode: windows_sys::Win32::System::Power::EFFECTIVE_POWER_MODE) -> &'static str {
    use windows_sys::Win32::System::Power::*;
    match mode {
        EffectivePowerModeBatterySaver => "Ahorro",
        EffectivePowerModeBetterBattery => "Eficiencia",
        EffectivePowerModeBalanced => "Equilibrado",
        EffectivePowerModeHighPerformance => "Alto",
        EffectivePowerModeMaxPerformance => "Máximo",
        EffectivePowerModeGameMode => "Juego",
        EffectivePowerModeMixedReality => "MR",
        _ => "Cambiado",
    }
}
