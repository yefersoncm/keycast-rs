//! Screen-brightness change observer.
//!
//! Laptop brightness keys (Fn+brightness) are applied by the embedded
//! controller / GPU firmware and never reach the keyboard hook — confirmed on a
//! ThinkPad T14 Gen 6, where pressing them produces no VK, no HID report, and no
//! WM_APPCOMMAND. So we can't see the *keypress*. Instead we subscribe to the WMI
//! `WmiMonitorBrightnessEvent` (root\WMI), which fires with the new level whenever
//! the internal panel's brightness changes — whether by the keys or the system
//! slider — and surface it as a synthetic "Brillo X%" keycap through the normal
//! event pipeline (so pause, privacy filters, and label options all still apply).

use crossbeam_channel::Sender;
use serde::Deserialize;
use std::time::Instant;

use crate::events::{HookEvent, Modifiers};

/// Sentinel virtual-key for synthetic brightness events. Outside the real VK
/// range (0..=0xFF) so it never collides with a physical key, while still letting
/// the overlay match each KeyDown to its KeyUp.
pub const VK_BRIGHTNESS: u32 = 0xF000_0001;

/// The WMI event class we listen on. The struct name is the WMI class name; field
/// names map from PascalCase. `Brightness` is the new level (0–100).
#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
#[allow(non_snake_case)]
struct WmiMonitorBrightnessEvent {
    #[allow(dead_code)]
    Active: bool,
    Brightness: u8,
}

/// Spawn the brightness observer on its own thread. It feeds synthetic
/// [`HookEvent`]s into the same channel as the keyboard hook. Any failure (no WMI,
/// COM error, unsupported hardware) is logged and simply disables the feature —
/// the rest of the app is unaffected. The thread is detached; it ends when the
/// process exits.
pub fn spawn(tx: Sender<HookEvent>) {
    let _ = std::thread::Builder::new()
        .name("keycast-brightness".into())
        .spawn(move || {
            if let Err(e) = run(tx) {
                log::warn!("Brightness observer disabled: {e:#}");
            }
        });
}

fn run(tx: Sender<HookEvent>) -> anyhow::Result<()> {
    use wmi::{COMLibrary, WMIConnection};

    // COM must be initialized on this thread and kept alive for the connection's
    // lifetime (the loop below never returns while events flow).
    let com = COMLibrary::new()?;
    let wmi = WMIConnection::with_namespace_path("root\\WMI", com)?;
    log::info!("Brightness observer active (WmiMonitorBrightnessEvent)");

    // Blocking notification stream: yields one item per brightness change.
    let iter = wmi.notification::<WmiMonitorBrightnessEvent>()?;
    for event in iter {
        let level = match event {
            Ok(e) => e.Brightness,
            Err(e) => {
                log::debug!("brightness notification error: {e}");
                continue;
            }
        };
        let label = format!("Brillo {level}%");
        let now = Instant::now();
        // Synthetic tap: a KeyDown then KeyUp with the same sentinel vk, so the
        // overlay shows the keycap and lets it fade like a normal tap.
        let make = |is_down| HookEvent {
            vk_code: VK_BRIGHTNESS,
            scan_code: 0,
            extended: false,
            result_label: label.clone(),
            combo_label: label.clone(),
            produces_text: false,
            is_down,
            modifiers: Modifiers::default(),
            timestamp: now,
        };
        if tx.try_send(make(true)).is_err() {
            break; // logic thread gone — stop observing
        }
        let _ = tx.try_send(make(false));
    }
    Ok(())
}
