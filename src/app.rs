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

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use anyhow::Result;
use crossbeam_channel::{select, unbounded, Receiver};
use winit::event_loop::{EventLoop, EventLoopProxy};

use crate::config::{Config, LabelMode};
use crate::events::{HookEvent, LabelOptions, Modifiers, RenderCommand};
use crate::filter::Filter;

pub fn run(config: Config) -> Result<()> {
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
                let _ = test_proxy.send_event(RenderCommand::KeyDown {
                    vk_code,
                    text: label.to_string(),
                    timestamp: Instant::now(),
                    modifiers: Modifiers::default(),
                });
                std::thread::sleep(Duration::from_millis(450));
                let _ = test_proxy.send_event(RenderCommand::KeyUp {
                    vk_code,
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
    // Tracks which keys are physically held, to drop OS auto-repeat (see
    // `is_autorepeat`). Cleared keys never accumulate (every down has an up).
    let mut down_keys: HashSet<u32> = HashSet::new();
    loop {
        select! {
            recv(shutdown_rx) -> _ => break,
            recv(hook_rx) -> msg => {
                let event = match msg {
                    Ok(e) => e,
                    Err(_) => break, // hook channel closed
                };
                log::debug!(
                    "event vk={:#04X} scan={:#04X} down={} label={:?}",
                    event.vk_code, event.scan_code, event.is_down, event.result_label
                );
                // A held key fires WM_KEYDOWN repeatedly at the typematic rate;
                // forward only the first down (and the eventual up) so the overlay
                // shows one steady keycap instead of a flickering flood.
                if is_autorepeat(&mut down_keys, event.vk_code, event.is_down) {
                    log::debug!("  dropped (auto-repeat) vk={:#04X}", event.vk_code);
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
                    to_command(event, &f, labels.label_mode(), labels.show_modifiers_alone())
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

    let text = match label_mode {
        LabelMode::Result => std::mem::take(&mut event.result_label),
        LabelMode::Combination => std::mem::take(&mut event.combo_label),
    };

    if event.is_down {
        if !filter.allows(&event) {
            return None;
        }
        log::debug!("key down -> overlay: {:?}", text);
        Some(RenderCommand::KeyDown {
            vk_code: event.vk_code,
            text,
            timestamp: event.timestamp,
            modifiers: event.modifiers,
        })
    } else {
        Some(RenderCommand::KeyUp {
            vk_code: event.vk_code,
            timestamp: event.timestamp,
        })
    }
}

/// Track per-key down/up state and report whether a key-down is an OS auto-repeat
/// — a down for a key already held with no intervening up — which should be
/// dropped. A key-up always returns false and clears the held state.
fn is_autorepeat(down_keys: &mut HashSet<u32>, vk: u32, is_down: bool) -> bool {
    if is_down {
        // `insert` returns false if the key was already present → auto-repeat.
        !down_keys.insert(vk)
    } else {
        down_keys.remove(&vk);
        false
    }
}

/// True if `vk` is itself a modifier key (Ctrl/Shift/Alt/Win, any side).
fn is_modifier_vk(vk: u32) -> bool {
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

    #[test]
    fn autorepeat_dropped_until_release() {
        let mut down = HashSet::new();
        assert!(!is_autorepeat(&mut down, 0x41, true)); // first down -> keep
        assert!(is_autorepeat(&mut down, 0x41, true)); // held repeat -> drop
        assert!(is_autorepeat(&mut down, 0x41, true)); // held repeat -> drop
        assert!(!is_autorepeat(&mut down, 0x41, false)); // up -> keep, clears state
        assert!(!is_autorepeat(&mut down, 0x41, true)); // fresh press -> keep
    }

    #[test]
    fn autorepeat_is_per_key() {
        let mut down = HashSet::new();
        assert!(!is_autorepeat(&mut down, 0x41, true)); // A down
        assert!(!is_autorepeat(&mut down, 0x42, true)); // B down (different key) -> keep
        assert!(is_autorepeat(&mut down, 0x41, true)); // A still held -> drop
    }
}
