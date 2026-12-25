//! Application coordinator.
//!
//! Wires together the three threads from the README:
//!   1. Hook thread — installs WH_KEYBOARD_LL, emits `HookEvent`s.
//!   2. Logic thread — filters events and composes display labels, forwarding
//!      `RenderCommand`s into the overlay via the winit proxy.
//!   3. Overlay (main) — runs the winit event loop and draws the keycaps.
//!
//! The winit `EventLoop` must be built and run on the main thread, and its
//! `EventLoopProxy` is how the logic thread injects keystrokes into the loop —
//! so the proxy plays the role of the README's "RenderCommand channel".

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use anyhow::Result;
use crossbeam_channel::{select, unbounded, Receiver};
use winit::event_loop::{EventLoop, EventLoopProxy};

use crate::config::{Config, LabelMode};
use crate::events::{key_id, HookEvent, KeyId, LabelOptions, Modifiers, RenderCommand};
use crate::filter::Filter;
use crate::overlay::MAX_HELD;
use crate::telemetry::Telemetry;

pub fn run(config: Config, telemetry: Telemetry) -> Result<()> {
    log::info!("App coordinator starting");

    // Channel: hook thread -> logic thread.
    let (hook_tx, hook_rx) = unbounded::<HookEvent>();

    // Channel: main thread -> logic thread, to stop it on shutdown. The hook's
    // Sender lives in a 'static, so closing the hook never drops `hook_tx`;
    // without this signal the logic thread would block on `recv` forever.
    let (shutdown_tx, shutdown_rx) = unbounded::<()>();

    // Runtime privacy switch, shared by the logic thread's filter and the tray's
    // "Mostrar teclas" toggle (and later a global hotkey).
    let paused = Arc::new(AtomicBool::new(false));

    // Spawn the keyboard hook on its own thread. WH_KEYBOARD_LL requires a
    // thread with a message pump, which the hook module owns internally.
    let hook_handle = std::thread::Builder::new()
        .name("keycast-hook".into())
        .spawn({
            let hook_tx = hook_tx.clone();
            move || {
                if let Err(e) = crate::hook::run(hook_tx) {
                    log::error!("Hook thread crashed: {:?}", e);
                }
            }
        })?;
    log::info!("Hook thread spawned");

    // Brightness keys bypass the keyboard hook (firmware-handled), so observe the
    // WMI brightness-change event and feed it into the same pipeline. Detached;
    // self-disables if WMI is unavailable.
    crate::brightness::spawn(hook_tx.clone());
    log::info!("Brightness observer spawned");

    // Fn+F8 (power mode) is likewise firmware-absorbed; observe the resulting
    // effective-power-mode change instead. Self-disables on failure.
    crate::power_mode::register(hook_tx);
    log::info!("Power-mode observer registered");

    // Build the event loop on the main thread; its proxy is how other threads
    // feed render commands into the overlay.
    let event_loop = EventLoop::<RenderCommand>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    // The keyboard's HID++ reader wakes the overlay when what it reports
    // changes (fn lock, keys Logi Options+ handles), so it shows up at once.
    {
        let waker = std::sync::Mutex::new(proxy.clone());
        crate::battery::set_waker(move || {
            if let Ok(p) = waker.lock() {
                let _ = p.send_event(RenderCommand::Wake);
            }
        });
    }

    // Debug aid (set KEYCAST_SELFTEST=1): feed a few keycaps straight into the
    // overlay via the proxy, bypassing the keyboard hook. Lets us verify the
    // live on-screen present path independently of input capture.
    if std::env::var_os("KEYCAST_SELFTEST").is_some() {
        let test_proxy = proxy.clone();
        std::thread::spawn(move || {
            use std::time::{Duration, Instant};
            std::thread::sleep(Duration::from_millis(800));
            // Press each key, hold it briefly (visible "held" state), then release
            // it (fade-out) — exercising the full press/release path.
            for (vk_code, label) in [(0x41, "a"), (0x53, "Ctrl+S"), (0x1B, "Esc"), (0x26, "↑")] {
                let id = key_id(vk_code, 0);
                let _ = test_proxy.send_event(RenderCommand::KeyDown {
                    key_id: id,
                    phys: None,
                    text: label.to_string(),
                    timestamp: Instant::now(),
                    modifiers: Modifiers::default(),
                });
                std::thread::sleep(Duration::from_millis(450));
                let _ = test_proxy.send_event(RenderCommand::KeyUp {
                    key_id: id,
                    timestamp: Instant::now(),
                });
                std::thread::sleep(Duration::from_millis(150));
            }
        });
    }

    // Spawn the logic thread: applies privacy filters and turns raw key events
    // into display labels, then forwards them to the overlay. The filter is
    // shared with the overlay thread so settings edits can be applied live.
    let filter = Arc::new(RwLock::new(Filter::new(
        config.filter.mode,
        config.filter.app_blocklist.clone(),
        config.filter.window_title_blocklist.clone(),
        config.filter.app_rules.clone(),
        config.filter.smart_default,
        paused.clone(),
    )));
    // Label-composition options shared with the overlay thread so edits from the
    // settings window apply live (atomics, mirroring `paused`).
    let label_opts = Arc::new(LabelOptions::new(
        config.overlay.label_mode,
        config.overlay.show_modifiers_alone,
        config.overlay.display_mode,
    ));
    let logic_filter = filter.clone();
    let logic_labels = label_opts.clone();
    let logic_handle = std::thread::Builder::new()
        .name("keycast-logic".into())
        .spawn(move || logic_loop(hook_rx, shutdown_rx, logic_filter, proxy, logic_labels))?;
    log::info!("Logic thread spawned");

    // Run the overlay on the main thread. Blocks until the event loop exits
    // (tray Quit or the window closing).
    log::info!("Starting overlay event loop");
    crate::overlay::run(
        event_loop,
        config.overlay,
        config.hotkeys,
        paused.clone(),
        filter,
        label_opts,
        telemetry,
    )?;

    // Clean shutdown: stop the hook thread (posts WM_QUIT so it unhooks) and the
    // logic thread (via the shutdown channel), then join both.
    log::info!("Overlay exited; shutting down worker threads");
    crate::hook::request_stop();
    let _ = shutdown_tx.send(());
    let _ = logic_handle.join();
    let _ = hook_handle.join();
    log::info!("KeyCast shut down cleanly");
    Ok(())
}

/// The logic thread: read hook events, filter them, pick the configured label,
/// and forward press/release commands to the overlay. Exits on the shutdown
/// signal, a closed hook channel, or a closed overlay loop.
fn logic_loop(
    hook_rx: Receiver<HookEvent>,
    shutdown_rx: Receiver<()>,
    filter: Arc<RwLock<Filter>>,
    proxy: EventLoopProxy<RenderCommand>,
    labels: Arc<LabelOptions>,
) {
    // Tracks which keys are physically held (keyed by normalized `KeyId` with
    // press timestamp), to drop OS auto-repeat while recovering from missed
    // KeyUps (see `is_autorepeat`).
    let mut down_keys: HashMap<KeyId, Instant> = HashMap::new();
    loop {
        select! {
            recv(shutdown_rx) -> _ => break,
            recv(hook_rx) -> msg => {
                let event = match msg {
                    Ok(e) => e,
                    Err(_) => break, // hook channel closed
                };
                log::trace!("hook event down={}", event.is_down);
                // A held key fires WM_KEYDOWN repeatedly at the typematic rate;
                // forward only the first down (and the eventual up) so the overlay
                // shows one steady keycap instead of a flickering flood.
                if is_autorepeat(
                    &mut down_keys,
                    event.vk_code,
                    event.scan_code,
                    event.is_down,
                    event.timestamp,
                ) {
                    log::trace!("  dropped (auto-repeat)");
                    continue;
                }
                let command = {
                    // Hold the read lock only for the filter decision, not the
                    // proxy send below — keeps the write side (live reload)
                    // from blocking on a stalled overlay channel.
                    let f = match filter.read() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(), // recover from a poisoned lock
                    };
                    // Label options are read per event (cheap relaxed atomic
                    // loads) so settings-window edits apply without a restart.
                    // In Keyboard Mode, modifier keys must always reach the
                    // overlay so physical L/R Shift/Ctrl/Alt/Win keys light up.
                    let forward_modifiers =
                        labels.show_modifiers_alone() || labels.is_keyboard_mode();
                    to_command(event, &f, labels.label_mode(), forward_modifiers)
                };
                if let Some(command) = command {
                    if proxy.send_event(command).is_err() {
                        break; // overlay event loop is gone
                    }
                }
            }
        }
    }
    log::debug!("Logic thread exiting");
}

/// Turn a raw hook event into the overlay command it should produce, or `None`
/// if it should be dropped (lone modifier the user opted out of, or a press the
/// privacy filter rejects). Releases are always forwarded so the overlay can let
/// go of a held key; an unmatched release is harmless.
fn to_command(
    mut event: HookEvent,
    filter: &Filter,
    label_mode: LabelMode,
    show_modifiers_alone: bool,
) -> Option<RenderCommand> {
    // Lone modifiers normally surface only as a prefix on the next key; show
    // them as their own keycap only when the user opted in.
    if is_modifier_vk(event.vk_code) && !show_modifiers_alone {
        return None;
    }

    let id = key_id(event.vk_code, event.scan_code);
    let phys = crate::keyboard::phys_id(event.scan_code, event.extended);

    if event.is_down {
        if !filter.allows(&event) {
            return None;
        }
        let text = match label_mode {
            LabelMode::Result => std::mem::take(&mut event.result_label),
            LabelMode::Combination => std::mem::take(&mut event.combo_label),
        };
        log::trace!("key down -> overlay");
        Some(RenderCommand::KeyDown {
            key_id: id,
            phys,
            text,
            timestamp: event.timestamp,
            modifiers: event.modifiers,
        })
    } else {
        Some(RenderCommand::KeyUp {
            key_id: id,
            timestamp: event.timestamp,
        })
    }
}

/// Track per-key normalized [`KeyId`] down/up state and report whether a
/// key-down is an OS auto-repeat — a down for a key already held with no
/// intervening up — which should be dropped. A key-up always returns false and
/// clears the held state.
///
/// Only the unassigned `VK 0xFF` placeholder incorporates the scan code (with
/// the break bit `0x80` masked off) so hardware-feature keys don't collide,
/// while regular VKs ignore scan-code mismatches on `KeyUp` (e.g. `SendInput`
/// or drivers reporting `wScan = 0` or `scan | 0x80`). On each non-repeat
/// `KeyDown`, entries older than [`MAX_HELD`] are pruned so orphaned presses
/// (lost to Win+L, Ctrl+Alt+Del, UAC, or elevated windows) cannot stick or
/// accumulate. A `KeyUp` of `0xFF` with masked scan `0` clears all `0xFF`
/// entries as a safety net for drivers that drop the scan code on release.
fn is_autorepeat(
    down_keys: &mut HashMap<KeyId, Instant>,
    vk: u32,
    scan: u32,
    is_down: bool,
    now: Instant,
) -> bool {
    let key = key_id(vk, scan);
    if is_down {
        if let Some(&pressed_at) = down_keys.get(&key) {
            if now.saturating_duration_since(pressed_at) <= MAX_HELD {
                return true;
            }
        }
        down_keys.retain(|_, &mut t| now.saturating_duration_since(t) <= MAX_HELD);
        down_keys.insert(key, now);
        false
    } else {
        if vk == 0xFF && (scan & 0xFF7F) == 0 {
            down_keys.retain(|&(k_vk, _), _| k_vk != 0xFF);
        } else {
            down_keys.remove(&key);
        }
        false
    }
}

/// True if `vk` is itself a modifier key (Ctrl/Shift/Alt/Win, any side).
pub(crate) fn is_modifier_vk(vk: u32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    const MODS: &[u16] = &[
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ];
    MODS.iter().any(|&m| m as u32 == vk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn autorepeat_dropped_until_release() {
        let mut down = HashMap::new();
        let t = Instant::now();
        assert!(!is_autorepeat(&mut down, 0x41, 0x1E, true, t)); // first down -> keep
        assert!(is_autorepeat(
            &mut down,
            0x41,
            0x1E,
            true,
            t + Duration::from_millis(50)
        )); // held repeat -> drop
        assert!(is_autorepeat(
            &mut down,
            0x41,
            0x1E,
            true,
            t + Duration::from_millis(100)
        )); // held repeat -> drop
        assert!(!is_autorepeat(
            &mut down,
            0x41,
            0x1E,
            false,
            t + Duration::from_millis(150)
        )); // up -> keep, clears state
        assert!(!is_autorepeat(
            &mut down,
            0x41,
            0x1E,
            true,
            t + Duration::from_millis(200)
        )); // fresh press -> keep
    }

    #[test]
    fn autorepeat_is_per_key() {
        let mut down = HashMap::new();
        let t = Instant::now();
        assert!(!is_autorepeat(&mut down, 0x41, 0x1E, true, t)); // A down
        assert!(!is_autorepeat(&mut down, 0x42, 0x30, true, t)); // B down (different key) -> keep
        assert!(is_autorepeat(
            &mut down,
            0x41,
            0x1E,
            true,
            t + Duration::from_millis(30)
        )); // A still held -> drop
    }

    #[test]
    fn stuck_key_without_keyup_expires_after_max_held() {
        let mut down = HashMap::new();
        let t = Instant::now();
        assert!(!is_autorepeat(&mut down, 0x4C, 0x26, true, t)); // e.g. 'L' in Win+L
                                                                 // Exactly at MAX_HELD is still treated as auto-repeat.
        assert!(is_autorepeat(&mut down, 0x4C, 0x26, true, t + MAX_HELD));
        // Past MAX_HELD with no KeyUp -> treated as a fresh press.
        let fresh = t + MAX_HELD + Duration::from_millis(1);
        assert!(!is_autorepeat(&mut down, 0x4C, 0x26, true, fresh));
        // Immediate repeat of that fresh press is dropped again.
        assert!(is_autorepeat(
            &mut down,
            0x4C,
            0x26,
            true,
            fresh + Duration::from_millis(50)
        ));
    }

    #[test]
    fn same_vk_different_scancode_do_not_collide() {
        let mut down = HashMap::new();
        let t = Instant::now();
        // Hardware-feature keys under unassigned VK 0xFF are distinguished by scan_code.
        assert!(!is_autorepeat(&mut down, 0xFF, 0x63, true, t));
        assert!(!is_autorepeat(&mut down, 0xFF, 0x64, true, t));
        assert!(is_autorepeat(
            &mut down,
            0xFF,
            0x63,
            true,
            t + Duration::from_millis(20)
        ));
        assert!(!is_autorepeat(
            &mut down,
            0xFF,
            0x64,
            false,
            t + Duration::from_millis(40)
        ));
        // Releasing (0xFF, 0x64) must not clear (0xFF, 0x63).
        assert!(is_autorepeat(
            &mut down,
            0xFF,
            0x63,
            true,
            t + Duration::from_millis(60)
        ));
    }

    #[test]
    fn keyup_with_different_scancode_releases_regular_vk() {
        let mut down = HashMap::new();
        let t = Instant::now();

        assert!(!is_autorepeat(&mut down, 0x41, 0x1E, true, t));
        // Synthetic KeyUp with scan = 0 (SendInput / AHK / IME) still releases A.
        assert!(!is_autorepeat(
            &mut down,
            0x41,
            0,
            false,
            t + Duration::from_millis(20)
        ));
        assert!(!is_autorepeat(
            &mut down,
            0x41,
            0x1E,
            true,
            t + Duration::from_millis(40)
        ));
        // Driver KeyUp with break bit (scan | 0x80) also releases A.
        assert!(!is_autorepeat(
            &mut down,
            0x41,
            0x1E | 0x80,
            false,
            t + Duration::from_millis(60)
        ));
        assert!(!is_autorepeat(
            &mut down,
            0x41,
            0x1E,
            true,
            t + Duration::from_millis(80)
        ));
    }

    #[test]
    fn vk_ff_masks_break_bit_and_zero_scan_clears_all_ff() {
        let mut down = HashMap::new();
        let t = Instant::now();

        // Break bit 0x80 on KeyUp still matches the KeyDown scan code.
        assert!(!is_autorepeat(&mut down, 0xFF, 0x63, true, t));
        assert!(!is_autorepeat(
            &mut down,
            0xFF,
            0x63 | 0x80,
            false,
            t + Duration::from_millis(20)
        ));
        assert!(!is_autorepeat(
            &mut down,
            0xFF,
            0x63,
            true,
            t + Duration::from_millis(40)
        ));

        // Hold both Fn (0xFF, 0) and Mic (0xFF, 0x63), plus a regular key.
        assert!(!is_autorepeat(
            &mut down,
            0xFF,
            0,
            true,
            t + Duration::from_millis(50)
        ));
        assert!(!is_autorepeat(
            &mut down,
            0x41,
            0x1E,
            true,
            t + Duration::from_millis(50)
        ));

        // KeyUp of 0xFF with masked scan 0 clears all 0xFF entries, leaving regular keys intact.
        assert!(!is_autorepeat(
            &mut down,
            0xFF,
            0,
            false,
            t + Duration::from_millis(70)
        ));
        assert!(!down.contains_key(&key_id(0xFF, 0)));
        assert!(!down.contains_key(&key_id(0xFF, 0x63)));
        assert!(down.contains_key(&key_id(0x41, 0x1E)));
    }

    #[test]
    fn expired_orphan_entries_are_pruned_on_keydown() {
        let mut down = HashMap::new();
        let t = Instant::now();

        assert!(!is_autorepeat(&mut down, 0x41, 0x1E, true, t)); // orphan press (no KeyUp)
        let later = t + MAX_HELD + Duration::from_millis(1);
        assert!(!is_autorepeat(&mut down, 0x42, 0x30, true, later));

        assert_eq!(down.len(), 1);
        assert!(!down.contains_key(&key_id(0x41, 0x1E)));
        assert!(down.contains_key(&key_id(0x42, 0x30)));
    }

    #[test]
    fn to_command_propagates_normalized_key_id() {
        let filter = Filter::new(
            crate::filter::FilterMode::All,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            crate::filter::SmartAction::Hotkeys,
            Arc::new(AtomicBool::new(false)),
        );
        let now = Instant::now();

        let mic_down = HookEvent {
            vk_code: 0xFF,
            scan_code: 0x63,
            extended: false,
            result_label: "Mic".into(),
            combo_label: "Mic".into(),
            produces_text: false,
            is_down: true,
            modifiers: Modifiers::default(),
            timestamp: now,
        };
        match to_command(mic_down, &filter, LabelMode::Result, false) {
            Some(RenderCommand::KeyDown { key_id, text, .. }) => {
                assert_eq!(key_id, (0xFF, 0x63));
                assert_eq!(text, "Mic");
            }
            other => panic!("expected KeyDown, got {other:?}"),
        }

        let a_up = HookEvent {
            vk_code: 0x41,
            scan_code: 0x1E,
            extended: false,
            result_label: String::new(),
            combo_label: String::new(),
            produces_text: false,
            is_down: false,
            modifiers: Modifiers::default(),
            timestamp: now,
        };
        match to_command(a_up, &filter, LabelMode::Result, false) {
            Some(RenderCommand::KeyUp { key_id, .. }) => assert_eq!(key_id, (0x41, 0)),
            other => panic!("expected KeyUp, got {other:?}"),
        }
    }
}
