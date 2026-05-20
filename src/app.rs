//! Application coordinator.
//!
//! Wires together the three main concerns of the app:
//!   1. The keyboard hook (runs in its own thread because Win32 requires it)
//!   2. The overlay window (runs on the main thread because winit/Windows require it)
//!   3. The settings UI and tray icon (also on the main thread, multiplexed with overlay)
//!
//! Communication between hook -> app uses crossbeam channels. The app applies
//! filters, builds render commands, and forwards them to the overlay.

use anyhow::Result;
use crossbeam_channel::unbounded;

use crate::config::Config;
use crate::events::{HookEvent, RenderCommand};

pub fn run(config: Config) -> Result<()> {
    log::info!("App coordinator starting");

    // Channel from hook thread -> main app logic
    let (hook_tx, hook_rx) = unbounded::<HookEvent>();

    // Channel from app logic -> overlay renderer
    let (render_tx, _render_rx) = unbounded::<RenderCommand>();

    // Spawn the keyboard hook on its own thread.
    // WH_KEYBOARD_LL requires a thread with a message pump, so the hook
    // module handles GetMessage() internally and never returns until we ask it to.
    let hook_handle = std::thread::Builder::new()
        .name("keycast-hook".into())
        .spawn(move || {
            if let Err(e) = crate::hook::run(hook_tx) {
                log::error!("Hook thread crashed: {:?}", e);
            }
        })?;

    log::info!("Hook thread spawned");

    // TODO Hito 3: spawn logic thread that:
    //   - reads from hook_rx
    //   - applies filters from config (privacy mode, app blocklist)
    //   - emits RenderCommands to render_tx
    //
    // TODO Hito 2: initialize overlay window on the main thread
    //   - winit EventLoop with WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST
    //   - reads from render_rx
    //   - draws keystrokes using tiny-skia + softbuffer
    //
    // TODO Hito 5: tray icon + settings UI

    // For now: drain hook events to stdout so we can verify the hook works at all (Hito 1)
    log::info!("Listening for keystrokes (Ctrl+C to exit)...");
    while let Ok(event) = hook_rx.recv() {
        log::info!("Key event: {:?}", event);
    }

    let _ = hook_handle.join();
    let _ = config; // suppress unused warning until we wire it in
    Ok(())
}
