//! Transparent click-through overlay window that renders keystrokes.
//!
//! Runs on the main thread (winit/Windows require the event loop there). The
//! window is created by winit, then we bolt on the layered/click-through
//! extended styles (see [`window`]) and present frames with per-pixel alpha via
//! `UpdateLayeredWindow` rather than winit's normal surface.
//!
//! Keystrokes arrive as [`RenderCommand`]s through the winit `EventLoopProxy`
//! (the logic thread fills it). A press becomes a [`Keycap`] shown in a *held*
//! state — lit and not fading — until the matching release arrives, after which
//! it fades out. We animate at ~60fps while anything is fading, sleep until the
//! next state transition while keys are merely held, and idle when empty.

pub mod renderer;
pub mod styles;
pub mod window;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Result};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::MenuEvent;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowId, WindowLevel};

use windows_sys::Win32::Foundation::HWND;

use crate::config::{Anchor, HotkeysConfig, OverlayConfig};
use crate::events::{LabelOptions, Modifiers, RenderCommand};
use crate::filter::Filter;
use crate::hotkeys;
use crate::monitors;
use crate::ui::tray::Tray;

use renderer::{DrawItem, Renderer};
use window::LayeredWindow;

/// Canvas size. The window is fully click-through and transparent where empty,
/// so an oversized canvas costs nothing and gives keycaps room to grow.
const CANVAS_W: u32 = 960;
const CANVAS_H: u32 = 160;

/// A new press of the same key within this window of its release counts as a
/// repeated tap (bumps the "×N" counter) rather than a fresh keycap.
const TAP_WINDOW: Duration = Duration::from_millis(400);

/// Target frame interval while keycaps are animating (~60fps).
const FRAME: Duration = Duration::from_millis(16);

/// While drag is enabled but idle, poll the mouse this often to notice the start
/// of a drag (cheap; only happens when `drag_enabled`).
const POLL_IDLE: Duration = Duration::from_millis(40);

/// How often (at most) to re-check the monitor layout for hot-plug/unplug
/// changes, so the overlay can move off a monitor that's been disconnected.
const MONITOR_POLL: Duration = Duration::from_millis(1500);

/// How often (at most) to check `config.toml`'s mtime, so edits saved by the
/// settings window apply live without a restart.
const CONFIG_POLL: Duration = Duration::from_millis(400);

// Entrance fade-in, release fade-out, and the upward drift during fade-out are
// all configurable now — see OverlayConfig::fade_in_ms / fade_out_ms / rise_px.

/// Safety net: if a key-up is somehow missed (e.g. focus stolen by the secure
/// desktop), auto-release a key held longer than this so it can't stick forever.
const MAX_HELD: Duration = Duration::from_secs(8);

/// Whether a keycap's physical key is currently held or has been released.
#[derive(Clone, Copy)]
pub enum KeyState {
    /// Key is down; the keycap stays lit and does not fade.
    Held,
    /// Key was released at this instant; the keycap fades out (after the minimum
    /// dwell — see [`release_effective`]).
    Released { at: Instant },
}

/// A single visible keystroke.
pub struct Keycap {
    /// Virtual-key code, used to match a release back to the keycap it ends.
    pub vk: u32,
    pub text: String,
    /// When the key was pressed (drives the entrance fade-in and minimum dwell).
    pub born: Instant,
    pub state: KeyState,
    /// Number of rapid taps coalesced into this keycap (shown as "×N" when > 1).
    pub repeats: u32,
    /// Whether any modifier was held when this keycap was first pressed. Used
    /// by the `coalesce_modifiers` option to detect chord-in-progress keycaps
    /// that should be replaced rather than stacked.
    pub had_modifiers: bool,
}

/// Create the overlay and run the winit event loop. Blocks until the loop exits.
///
/// `event_loop` is built by the caller (on the main thread) so it can hand the
/// `EventLoopProxy` to the logic thread before we take over. `paused` is the
/// shared privacy switch the tray's "Mostrar teclas" toggle flips.
pub fn run(
    event_loop: EventLoop<RenderCommand>,
    config: OverlayConfig,
    hotkey_config: HotkeysConfig,
    paused: Arc<AtomicBool>,
    filter: Arc<RwLock<Filter>>,
    label_opts: Arc<LabelOptions>,
) -> Result<()> {
    let mut app = OverlayApp::new(config, hotkey_config, paused, filter, label_opts);
    event_loop.run_app(&mut app)?;
    Ok(())
}

struct OverlayApp {
    config: OverlayConfig,
    /// Effective content anchor for the current frame: the configured anchor in
    /// free mode, or `Center` when positioned on a grid cell (keys centered).
    anchor: Anchor,
    window: Option<Window>,
    layered: Option<LayeredWindow>,
    renderer: Option<Renderer>,
    keycaps: VecDeque<Keycap>,
    /// Whether the last presented frame was empty, so we present exactly one
    /// clearing frame when the overlay goes idle instead of redrawing forever.
    last_empty: bool,
    /// Drag-to-position state (only used when `config.drag_enabled`).
    dragging: bool,
    /// Cursor-to-overlay offset captured when a drag starts.
    drag_offset: (i32, i32),
    /// Overlay position when the drag started, to detect whether it actually moved.
    drag_start: (i32, i32),
    /// Instant captured when the drag started. While `Some`, the fade-out math
    /// reads this as `now` so the row (and therefore the handle anchored to it)
    /// can't disappear mid-drag. Cleared on release; we then shift every
    /// keycap's timestamps forward by the drag's duration so the fade picks up
    /// where it visually paused instead of jumping to fully expired.
    drag_freeze_at: Option<Instant>,
    /// Shared privacy switch; the tray toggles it and the logic thread reads it.
    paused: Arc<AtomicBool>,
    /// System tray icon and menu. Created on `resumed` (must be on this thread);
    /// `None` if creation failed (the overlay still runs without it).
    tray: Option<Tray>,
    /// The settings window child process, if one is open. Tracked so the tray's
    /// "Ajustes…" doesn't spawn a second window while one is already up.
    settings_child: Option<std::process::Child>,
    /// Fingerprint of the monitor layout when last resolved, to detect hot-plug
    /// or resolution changes and re-place the overlay onto a connected monitor.
    monitor_sig: String,
    /// Last time the monitor layout was checked (throttles `poll_monitors`).
    last_monitor_check: Instant,
    /// Path to `config.toml` and its last-seen mtime, for live-reloading edits
    /// saved by the settings window. `config_path` is `None` if unresolved.
    config_path: Option<PathBuf>,
    config_mtime: Option<SystemTime>,
    /// Last time `config.toml`'s mtime was checked (throttles `poll_config`).
    last_config_check: Instant,
    /// Configured global shortcuts (parsed strings). Registered on `resumed`.
    hotkey_config: HotkeysConfig,
    /// Live hotkey manager + the ids the overlay reacts to. Kept alive so the
    /// OS registration sticks around for the app's lifetime.
    hotkeys: Option<hotkeys::Registered>,
    /// Shared filter (read by the logic thread). The overlay rebuilds it from
    /// the new config whenever `apply_config` runs, so privacy edits in the
    /// settings window take effect immediately without a restart.
    filter: Arc<RwLock<Filter>>,
    /// Shared label options (read by the logic thread). `apply_config` updates
    /// them so `label_mode` / `show_modifiers_alone` edits apply live, like the
    /// filter.
    label_opts: Arc<LabelOptions>,
    /// One-shot "edit position" mode: while true the overlay draws an
    /// instructional plate, grabs the mouse anywhere, and the next completed
    /// drag (or Esc) repositions it and turns the mode back off.
    edit_mode: bool,
    /// Monitor layout cached when edit mode starts, so the live plate can name
    /// the monitor under the overlay without enumerating every frame.
    edit_monitors: Vec<monitors::Monitor>,
}

impl OverlayApp {
    fn new(
        config: OverlayConfig,
        hotkey_config: HotkeysConfig,
        paused: Arc<AtomicBool>,
        filter: Arc<RwLock<Filter>>,
        label_opts: Arc<LabelOptions>,
    ) -> Self {
        Self {
            anchor: config.anchor,
            config,
            window: None,
            layered: None,
            renderer: None,
            keycaps: VecDeque::new(),
            last_empty: true,
            dragging: false,
            drag_offset: (0, 0),
            drag_start: (0, 0),
            drag_freeze_at: None,
            paused,
            tray: None,
            settings_child: None,
            monitor_sig: String::new(),
            last_monitor_check: Instant::now(),
            config_path: crate::config::Config::path().ok(),
            config_mtime: None,
            last_config_check: Instant::now(),
            hotkey_config,
            hotkeys: None,
            filter,
            label_opts,
            edit_mode: false,
            edit_monitors: Vec::new(),
        }
    }

    /// Drain pressed global-hotkey events and act on them. Mirrors `poll_tray`:
    /// the hotkey events sit on a static channel, we just check it each turn.
    fn poll_hotkeys(&mut self) {
        let Some(reg) = self.hotkeys.as_ref() else {
            return;
        };
        let toggle_id = reg.toggle_privacy;
        let clear_id = reg.clear_overlay;
        let edit_id = reg.edit_position;
        for id in hotkeys::Registered::drain_pressed() {
            if Some(id) == toggle_id {
                let now_paused = !self.paused.load(Ordering::Relaxed);
                self.paused.store(now_paused, Ordering::Relaxed);
                log::info!("Hotkey: privacy {}", if now_paused { "ON" } else { "OFF" });
                if let Some(tray) = &self.tray {
                    tray.show_keys_item.set_checked(!now_paused);
                }
                if now_paused {
                    self.keycaps.clear();
                }
                self.request_redraw();
            } else if Some(id) == clear_id {
                log::info!("Hotkey: clear overlay");
                self.keycaps.clear();
                self.request_redraw();
            } else if Some(id) == edit_id {
                log::info!("Hotkey: edit position");
                self.enter_edit_mode();
            }
        }
    }

    /// Drain tray menu clicks and act on them. Polled each loop turn; clicks
    /// arrive as messages on this thread, so the winit pump wakes us to handle
    /// them here alongside the drag polling.
    fn poll_tray(&mut self, event_loop: &ActiveEventLoop) {
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        // Drain pending events into owned ids first, so we don't hold a borrow of
        // `self.tray` across the handlers (which mutate `self`).
        let (quit_id, settings_id, show_keys_id, edit_position_id) = (
            tray.quit_id.clone(),
            tray.settings_id.clone(),
            tray.show_keys_id.clone(),
            tray.edit_position_id.clone(),
        );
        let mut clicked = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            clicked.push(event.id);
        }

        for id in clicked {
            if id == quit_id {
                log::info!("Tray: Salir");
                event_loop.exit();
            } else if id == settings_id {
                self.open_settings();
            } else if id == edit_position_id {
                self.enter_edit_mode();
            } else if id == show_keys_id {
                // muda already flipped the checkmark, so this is the new state:
                // checked = showing keys, hence paused = !checked.
                let showing = self
                    .tray
                    .as_ref()
                    .is_some_and(|t| t.show_keys_item.is_checked());
                self.paused.store(!showing, Ordering::Relaxed);
                log::info!("Tray: Mostrar teclas = {showing}");
                if !showing {
                    // Pausing: drop anything currently on screen immediately.
                    self.keycaps.clear();
                    self.request_redraw();
                }
            }
        }
    }

    /// Resolve the overlay's position against the currently connected monitors,
    /// updating `config.x/y`, `monitor_id` and `anchor`:
    ///   - Grid mode: snap to the chosen 3x3 cell of the target monitor, or the
    ///     primary if the saved monitor is gone, with the keycaps centered.
    ///   - Free mode: keep the saved spot, but rescue it onto a connected monitor
    ///     if it's now off-screen.
    /// Only mutates in-memory state — moves triggered by a monitor being
    /// unplugged are not persisted, so the saved preference returns when the
    /// monitor (and a restart) does.
    fn resolve_placement(&mut self, mons: &[monitors::Monitor]) {
        if mons.is_empty() {
            return;
        }
        if (1..=9).contains(&self.config.grid_cell) {
            let target = mons
                .iter()
                .find(|m| m.id == self.config.monitor_id)
                .or_else(|| mons.iter().find(|m| m.is_primary))
                .or_else(|| mons.first());
            if let Some(m) = target {
                let (x, y) =
                    monitors::grid_cell_position(m, self.config.grid_cell, CANVAS_W, CANVAS_H);
                self.config.x = x;
                self.config.y = y;
                self.config.monitor_id = m.id.clone();
                // Anchor the keys toward the cell's corner/edge so they sit in the
                // chosen region rather than the middle of the (oversized) canvas.
                self.anchor = grid_cell_anchor(self.config.grid_cell);
                log::info!(
                    "Grid cell {} ({:?}) on {}: overlay at ({}, {})",
                    self.config.grid_cell,
                    self.anchor,
                    m.id,
                    x,
                    y
                );
            }
        } else {
            let (nx, ny, id) = monitors::place(
                mons,
                self.config.x,
                self.config.y,
                CANVAS_W,
                CANVAS_H,
                &self.config.monitor_id,
            );
            if (nx, ny) != (self.config.x, self.config.y) {
                log::info!(
                    "Position ({}, {}) is off-screen; moved to ({}, {}) on {}",
                    self.config.x,
                    self.config.y,
                    nx,
                    ny,
                    id
                );
            }
            self.config.x = nx;
            self.config.y = ny;
            self.config.monitor_id = id;
            self.anchor = self.config.anchor;
        }
    }

    /// Re-check the monitor layout (throttled) and, if it changed — a monitor
    /// (un)plugged or a resolution change — re-resolve the overlay's placement so
    /// it never strands itself on a monitor that's gone. Windows posts
    /// WM_DISPLAYCHANGE on such changes, which wakes the event loop; the throttle
    /// keeps the (cheap) enumeration off the per-frame animation path.
    fn poll_monitors(&mut self) {
        if self.last_monitor_check.elapsed() < MONITOR_POLL {
            return;
        }
        self.last_monitor_check = Instant::now();

        let Ok(mons) = monitors::enumerate() else {
            return;
        };
        let sig = monitor_signature(&mons);
        if sig == self.monitor_sig {
            return;
        }
        log::info!("Monitor layout changed; re-resolving overlay placement");
        self.monitor_sig = sig;
        self.resolve_placement(&mons);
        self.request_redraw();
    }

    /// Check `config.toml`'s mtime (throttled) and, if it changed, reload and
    /// apply the overlay settings live — so edits from the settings window take
    /// effect without a restart. Cheap stat per check; the full parse only runs
    /// when the file actually changed.
    fn poll_config(&mut self) {
        if self.last_config_check.elapsed() < CONFIG_POLL {
            return;
        }
        self.last_config_check = Instant::now();

        let Some(path) = self.config_path.as_deref() else {
            return;
        };
        let mtime = file_mtime(path);
        if mtime == self.config_mtime {
            return;
        }
        self.config_mtime = mtime;

        match crate::config::Config::load_or_default() {
            Ok(cfg) => {
                self.apply_filter(&cfg.filter);
                self.apply_config(cfg.overlay);
            }
            Err(e) => log::warn!("Live config reload failed: {e}"),
        }
    }

    /// Rebuild the shared filter from the new config (mode + blocklists) so
    /// the logic thread immediately starts applying the updated privacy rules.
    fn apply_filter(&self, new: &crate::config::FilterConfig) {
        match self.filter.write() {
            Ok(mut f) => f.rebuild(
                new.mode,
                new.app_blocklist.clone(),
                new.window_title_blocklist.clone(),
                new.app_rules.clone(),
                new.smart_default,
            ),
            Err(e) => log::warn!("Filter lock poisoned, skipping live reload: {e}"),
        }
    }

    /// Adopt a new overlay config at runtime: re-resolve placement, rebuild the
    /// renderer if the font size changed, re-apply the click-through style if
    /// dragging was toggled, and push label options to the shared atomics so the
    /// logic thread picks them up live. The privacy filter is reloaded separately
    /// via `apply_filter`.
    fn apply_config(&mut self, new: OverlayConfig) {
        log::info!("Applying live config change");
        let old_font = self.config.font_size;
        let old_drag = self.config.drag_enabled;

        self.config = new;

        // Push label options to the logic thread (live; no restart).
        self.label_opts
            .set(self.config.label_mode, self.config.show_modifiers_alone);

        match monitors::enumerate() {
            Ok(mons) => {
                self.monitor_sig = monitor_signature(&mons);
                self.resolve_placement(&mons);
            }
            // No monitor info: at least keep the anchor consistent with the mode.
            Err(_) => {
                self.anchor = if (1..=9).contains(&self.config.grid_cell) {
                    grid_cell_anchor(self.config.grid_cell)
                } else {
                    self.config.anchor
                };
            }
        }

        if self.config.font_size != old_font {
            match Renderer::new(CANVAS_W, CANVAS_H, self.config.font_size) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => log::error!(
                    "Failed to rebuild renderer for font size {}: {e}",
                    self.config.font_size
                ),
            }
        }

        if self.config.drag_enabled != old_drag {
            // Edit mode forces click-through off; don't fight it on a live edit.
            self.set_click_through(!self.config.drag_enabled && !self.edit_mode);
        }

        self.request_redraw();
    }

    /// Launch the settings window as a separate process (`keycast --settings`),
    /// unless one is already open. Keeping it out-of-process avoids a second
    /// winit/eframe event loop inside the overlay process.
    fn open_settings(&mut self) {
        // If a previous window is still alive, don't open another.
        if let Some(child) = self.settings_child.as_mut() {
            match child.try_wait() {
                Ok(Some(_)) => {}                       // it exited; fall through to relaunch
                Ok(None) => {
                    log::info!("Settings window already open");
                    return;
                }
                Err(e) => log::warn!("Could not poll settings process: {e}"),
            }
        }

        match std::env::current_exe() {
            Ok(exe) => match std::process::Command::new(exe).arg("--settings").spawn() {
                Ok(child) => {
                    log::info!("Opened settings window (pid {})", child.id());
                    self.settings_child = Some(child);
                }
                Err(e) => log::error!("Failed to launch settings window: {e}"),
            },
            Err(e) => log::error!("Could not resolve current exe path: {e}"),
        }
    }

    /// Create the window and its render/present resources. On failure we log and
    /// ask the event loop to exit, since the overlay is the whole point.
    fn create(&mut self, event_loop: &ActiveEventLoop) {
        // Resolve the start position against the monitors actually connected.
        match monitors::enumerate() {
            Ok(mons) => {
                for m in &mons {
                    log::info!(
                        "Monitor {} {}x{} @ ({}, {}){}",
                        m.id,
                        m.width,
                        m.height,
                        m.x,
                        m.y,
                        if m.is_primary { " [primary]" } else { "" }
                    );
                }
                self.monitor_sig = monitor_signature(&mons);
                self.resolve_placement(&mons);
            }
            Err(e) => log::warn!("Monitor enumeration failed: {e}; using saved position as-is"),
        }

        let attributes = Window::default_attributes()
            .with_title("KeyCast Overlay")
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(false) // we manage layering ourselves, not via DWM
            .with_inner_size(PhysicalSize::new(CANVAS_W, CANVAS_H))
            .with_position(PhysicalPosition::new(self.config.x, self.config.y))
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_skip_taskbar(true);

        let window = match event_loop.create_window(attributes) {
            Ok(w) => w,
            Err(e) => {
                log::error!("Failed to create overlay window: {e}");
                event_loop.exit();
                return;
            }
        };

        let hwnd = match raw_hwnd(&window) {
            Ok(h) => h,
            Err(e) => {
                log::error!("Could not obtain HWND for overlay: {e}");
                event_loop.exit();
                return;
            }
        };

        // SAFETY: hwnd belongs to the window we just created and own. When drag
        // is enabled the window must NOT be click-through, so it can catch the
        // mouse on the handle/keycaps.
        unsafe { window::apply_overlay_styles(hwnd, !self.config.drag_enabled) };

        let layered = match unsafe { LayeredWindow::new(hwnd, CANVAS_W as i32, CANVAS_H as i32) } {
            Ok(l) => l,
            Err(e) => {
                log::error!("Failed to set up layered window: {e}");
                event_loop.exit();
                return;
            }
        };

        let renderer = match Renderer::new(CANVAS_W, CANVAS_H, self.config.font_size) {
            Ok(r) => r,
            Err(e) => {
                log::error!("Failed to initialize renderer: {e}");
                event_loop.exit();
                return;
            }
        };

        log::info!(
            "Overlay ready at ({}, {}), {}x{} (drag {})",
            self.config.x,
            self.config.y,
            CANVAS_W,
            CANVAS_H,
            if self.config.drag_enabled { "enabled" } else { "disabled" }
        );

        self.window = Some(window);
        self.layered = Some(layered);
        self.renderer = Some(renderer);

        // Record the config file's mtime now so live-reload only fires on later
        // edits, not on this initial state.
        self.config_mtime = self.config_path.as_deref().and_then(file_mtime);

        // Present the initial frame — transparent, or the drag handle if dragging
        // is enabled.
        self.redraw();
    }

    /// Handle a key press. Auto-repeat (a key already held generates repeated
    /// key-downs) is ignored. When `count_taps` is on, a quick re-tap of a
    /// just-released key bumps its counter instead of stacking a new keycap.
    /// When `coalesce_modifiers` is on and the previous keycap is a still-held
    /// chord-in-progress, the new press replaces it in place so a chord like
    /// Ctrl→Shift→S shows as one growing keycap instead of three stacked.
    fn press(&mut self, vk: u32, text: String, born: Instant, mods: Modifiers) {
        // Already held? It's auto-repeat — ignore.
        if self
            .keycaps
            .iter()
            .any(|k| k.vk == vk && matches!(k.state, KeyState::Held))
        {
            return;
        }

        // Rapid re-tap: coalesce only with the *most recent* keycap, and only if
        // it's the same key. Pressing any other key makes it no longer the most
        // recent, so the counter naturally resets — taps must be consecutive.
        if self.config.count_taps {
            if let Some(k) = self.keycaps.back_mut() {
                if k.vk == vk {
                    if let KeyState::Released { at } = k.state {
                        if born.saturating_duration_since(at) < TAP_WINDOW {
                            k.repeats += 1;
                            k.state = KeyState::Held;
                            k.born = born;
                            k.text = text; // refresh in case case/modifiers changed
                            k.had_modifiers = mods.any();
                            return;
                        }
                    }
                }
            }
        }

        // Modifier coalescing: if a chord is being built up (last keycap is
        // still held and was pressed with modifiers, or this press itself is
        // happening with modifiers held), absorb this press into that keycap
        // so the chord grows in place instead of stacking new keycaps.
        if self.config.coalesce_modifiers {
            if let Some(k) = self.keycaps.back_mut() {
                if matches!(k.state, KeyState::Held) && (k.had_modifiers || mods.any()) {
                    k.vk = vk;
                    k.text = text;
                    k.born = born;
                    k.repeats = 1;
                    k.had_modifiers = mods.any();
                    return;
                }
            }
        }

        self.keycaps.push_back(Keycap {
            vk,
            text,
            born,
            state: KeyState::Held,
            repeats: 1,
            had_modifiers: mods.any(),
        });
        let max = self.config.max_keys.max(1);
        while self.keycaps.len() > max {
            self.keycaps.pop_front();
        }
    }

    /// Handle a key release: transition the most recent still-held keycap for
    /// this key into its released (fading) state.
    fn release(&mut self, vk: u32, at: Instant) {
        if let Some(kc) = self
            .keycaps
            .iter_mut()
            .rev()
            .find(|k| k.vk == vk && matches!(k.state, KeyState::Held))
        {
            kc.state = KeyState::Released { at };
        }
    }

    /// Auto-release stuck held keys, then drop keycaps whose fade-out is complete.
    /// When `keep_until_pushed` is on, released keycaps are never dropped here —
    /// they stay until `max_keys` shoves them off the left side.
    fn prune(&mut self, now: Instant) {
        for kc in self.keycaps.iter_mut() {
            if matches!(kc.state, KeyState::Held)
                && now.saturating_duration_since(kc.born) >= MAX_HELD
            {
                kc.state = KeyState::Released { at: now };
            }
        }
        if self.config.keep_until_pushed {
            return;
        }
        let duration = Duration::from_millis(self.config.duration_ms);
        let fade_out = Duration::from_millis(self.config.fade_out_ms as u64);
        self.keycaps
            .retain(|kc| match release_effective(kc, duration) {
                Some(release) => now < release + fade_out,
                None => true, // still held
            });
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// `Instant::now()` normally, or the frozen instant captured at drag-start
    /// while a drag is in progress. Used everywhere fade-out math reads "now",
    /// so the row of keycaps doesn't expire while the user is moving it.
    fn effective_now(&self) -> Instant {
        self.drag_freeze_at.unwrap_or_else(Instant::now)
    }

    /// Render the current frame and present it.
    fn redraw(&mut self) {
        let now = self.effective_now();
        self.prune(now);

        let (Some(renderer), Some(layered)) = (self.renderer.as_mut(), self.layered.as_ref())
        else {
            return;
        };

        // Edit-position mode: draw a single centered instructional plate with
        // live coordinates instead of the normal keycaps.
        if self.edit_mode {
            let text = edit_plate_text(self.config.x, self.config.y, &self.edit_monitors);
            let style = (&self.config).into();
            let pixmap = renderer.render(
                &[DrawItem { text, opacity: 1.0, rise: 0.0, lit: true }],
                Anchor::Center,
                false,
                &style,
            );
            // SAFETY: pixmap matches the layered window's dimensions.
            unsafe { layered.present(pixmap, self.config.x, self.config.y) };
            self.last_empty = false;
            return;
        }

        let duration = Duration::from_millis(self.config.duration_ms);
        let timing = FadeTiming {
            fade_in: Duration::from_millis(self.config.fade_in_ms as u64),
            fade_out: Duration::from_millis(self.config.fade_out_ms as u64),
            rise_px: self.config.rise_px,
            keep_until_pushed: self.config.keep_until_pushed,
        };
        let items: Vec<DrawItem> = self
            .keycaps
            .iter()
            .map(|kc| {
                let v = keycap_visual(kc, now, duration, &timing);
                let text = if kc.repeats > 1 {
                    format!("{}  \u{00d7}{}", kc.text, kc.repeats)
                } else {
                    kc.text.clone()
                };
                DrawItem {
                    text,
                    opacity: v.opacity,
                    rise: v.rise,
                    lit: v.lit,
                }
            })
            .filter(|d| d.opacity > 0.0)
            .collect();

        let style = (&self.config).into();
        let pixmap = renderer.render(&items, self.anchor, self.config.drag_enabled, &style);
        // SAFETY: pixmap matches the layered window's dimensions.
        unsafe { layered.present(pixmap, self.config.x, self.config.y) };
        // Once the idle frame (handle, or transparent) is presented it persists,
        // so we can stop redrawing until the next event.
        self.last_empty = self.keycaps.is_empty();
    }

    /// Persist the current overlay position to disk after a drag. Switches to
    /// free positioning (clears the grid cell) and records the monitor it ended on.
    fn persist_position(&mut self) {
        if let Ok(mons) = monitors::enumerate() {
            let cx = self.config.x + CANVAS_W as i32 / 2;
            let cy = self.config.y + CANVAS_H as i32 / 2;
            if let Some(m) = monitors::monitor_at(&mons, cx, cy)
                .or_else(|| monitors::monitor_at(&mons, self.config.x, self.config.y))
            {
                self.config.monitor_id = m.id.clone();
            }
        }
        self.config.grid_cell = 0;

        match crate::config::Config::load_or_default() {
            Ok(mut cfg) => {
                cfg.overlay.x = self.config.x;
                cfg.overlay.y = self.config.y;
                cfg.overlay.grid_cell = 0;
                cfg.overlay.monitor_id = self.config.monitor_id.clone();
                match cfg.save() {
                    Ok(()) => log::info!(
                        "Saved overlay position ({}, {}) on {}",
                        self.config.x,
                        self.config.y,
                        self.config.monitor_id
                    ),
                    Err(e) => log::error!("Failed to save position: {e}"),
                }
            }
            Err(e) => log::error!("Failed to load config to save position: {e}"),
        }
    }

    /// Drive dragging by polling the global mouse state. Called periodically while
    /// `drag_enabled` (see [`window::left_button_down`]). This avoids relying on
    /// winit mouse events, which a background topmost window doesn't get reliably.
    fn poll_drag(&mut self) {
        // SAFETY: both queries are always safe.
        let down = unsafe { window::left_button_down() };
        let (cx, cy) = unsafe { window::cursor_pos() };

        if self.dragging {
            if down {
                self.config.x = cx - self.drag_offset.0;
                self.config.y = cy - self.drag_offset.1;
                self.request_redraw();
            } else {
                // Drag ended. Unfreeze and advance every keycap's clock by the
                // drag's duration so the fade-out continues from where it was
                // visually paused instead of jumping to fully-expired.
                if let Some(freeze) = self.drag_freeze_at.take() {
                    let delta = Instant::now().saturating_duration_since(freeze);
                    for kc in self.keycaps.iter_mut() {
                        kc.born = kc.born.checked_add(delta).unwrap_or(kc.born);
                        if let KeyState::Released { at } = &mut kc.state {
                            *at = at.checked_add(delta).unwrap_or(*at);
                        }
                    }
                }
                self.dragging = false;
                let moved = (self.config.x, self.config.y) != self.drag_start;
                log::debug!("drag end: moved={moved}");
                if moved {
                    self.persist_position();
                }
                // One-shot edit mode: releasing the button (moved or not) exits.
                if self.edit_mode {
                    self.exit_edit_mode();
                }
            }
        } else if down && self.can_start_drag(cx, cy) {
            self.dragging = true;
            self.drag_offset = (cx - self.config.x, cy - self.config.y);
            self.drag_start = (self.config.x, self.config.y);
            // Freeze the fade-out timeline; effective_now() returns this until
            // the drag releases, so the handle's anchoring row stays on screen.
            self.drag_freeze_at = Some(Instant::now());
            log::debug!("drag start: cursor ({cx}, {cy})");
        }
    }

    /// Whether a drag may start at `(cx, cy)`: in edit mode the whole overlay
    /// area is grabbable (so the user needn't find the small handle, which isn't
    /// even drawn when idle); otherwise only the handle is.
    fn can_start_drag(&self, cx: i32, cy: i32) -> bool {
        if self.edit_mode {
            cx >= self.config.x
                && cx < self.config.x + CANVAS_W as i32
                && cy >= self.config.y
                && cy < self.config.y + CANVAS_H as i32
        } else {
            self.cursor_on_handle(cx, cy)
        }
    }

    /// Enter one-shot edit-position mode: cache the monitor layout for the live
    /// plate and make the window catch the mouse anywhere.
    fn enter_edit_mode(&mut self) {
        if self.edit_mode {
            return;
        }
        self.edit_mode = true;
        self.keycaps.clear(); // start the plate on a clean canvas
        self.edit_monitors = monitors::enumerate().unwrap_or_default();
        self.set_click_through(false);
        log::info!("Edit position mode: ON");
        self.request_redraw();
    }

    /// Leave edit-position mode and restore the normal click-through state.
    fn exit_edit_mode(&mut self) {
        if !self.edit_mode {
            return;
        }
        self.edit_mode = false;
        self.edit_monitors.clear();
        self.set_click_through(!self.config.drag_enabled);
        log::info!("Edit position mode: OFF");
        self.request_redraw();
    }

    /// Apply (or clear) the click-through extended style on the live window.
    fn set_click_through(&self, click_through: bool) {
        if let Some(w) = &self.window {
            if let Ok(hwnd) = raw_hwnd(w) {
                // SAFETY: hwnd belongs to our window; toggling the style is safe.
                unsafe { window::apply_overlay_styles(hwnd, click_through) };
            }
        }
    }

    /// Whether `(cx, cy)` (virtual-desktop coords) falls on the drag handle.
    /// The handle is only visible while at least one keycap is on screen, so
    /// this returns `false` when the overlay is idle.
    fn cursor_on_handle(&self, cx: i32, cy: i32) -> bool {
        let Some((hx, hy, hw, hh)) = self.renderer.as_ref().and_then(|r| r.handle_rect()) else {
            return false;
        };
        let pad = 4;
        let abs_hx = self.config.x + hx as i32;
        let abs_hy = self.config.y + hy as i32;
        cx >= abs_hx - pad
            && cx <= abs_hx + hw as i32 + pad
            && cy >= abs_hy - pad
            && cy <= abs_hy + hh as i32 + pad
    }
}

impl ApplicationHandler<RenderCommand> for OverlayApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Idle until a key arrives; the scheduler in `about_to_wait` takes over
        // once there's something to animate.
        event_loop.set_control_flow(ControlFlow::Wait);
        if self.window.is_none() {
            self.create(event_loop);
        }
        // Create the tray here: tray-icon requires a running message loop on the
        // creating thread, which we now have. A failure isn't fatal — the overlay
        // works without a tray (just no clean Quit / pause toggle).
        if self.tray.is_none() {
            let showing = !self.paused.load(Ordering::Relaxed);
            match Tray::build(showing) {
                Ok(t) => self.tray = Some(t),
                Err(e) => log::error!("Tray icon unavailable: {e:?}"),
            }
        }
        if self.hotkeys.is_none() {
            match hotkeys::Registered::build(&self.hotkey_config) {
                Ok(r) => self.hotkeys = Some(r),
                Err(e) => log::warn!("Global hotkeys disabled: {e:?}"),
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        // Mouse-driven dragging is handled by polling in `about_to_wait` (see
        // `poll_drag`) rather than winit events, because a topmost no-activate
        // window doesn't receive mouse events reliably while in the background.
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.redraw(),
            _ => {}
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, command: RenderCommand) {
        match command {
            RenderCommand::KeyDown {
                vk_code,
                text,
                timestamp,
                modifiers,
            } => {
                // While repositioning, swallow keystrokes so only the plate shows.
                if !self.edit_mode {
                    self.press(vk_code, text, timestamp, modifiers);
                    self.request_redraw();
                }
            }
            RenderCommand::KeyUp { vk_code, timestamp } => {
                if !self.edit_mode {
                    self.release(vk_code, timestamp);
                    self.request_redraw();
                }
            }
            RenderCommand::Clear => {
                self.keycaps.clear();
                self.request_redraw();
            }
            RenderCommand::Reposition { x, y, .. } => {
                // present() reads config.x/y every frame, so updating them here
                // is enough to move the overlay. (Monitor mapping lands in Hito 4.)
                self.config.x = x;
                self.config.y = y;
                self.request_redraw();
            }
            RenderCommand::Shutdown => event_loop.exit(),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = self.effective_now();
        self.prune(now);

        // React to tray menu clicks (Quit / pause toggle).
        self.poll_tray(event_loop);

        // React to global hotkeys (pause toggle / clear overlay).
        self.poll_hotkeys();

        // Notice monitors being (un)plugged and re-place the overlay if needed.
        self.poll_monitors();

        // Pick up settings-window edits to config.toml and apply them live.
        self.poll_config();

        // Drive dragging by polling the mouse (reliable regardless of focus).
        // Active when drag is enabled, and always in edit mode (grab anywhere).
        if self.config.drag_enabled || self.edit_mode {
            self.poll_drag();
        }
        // Escape leaves edit mode (when not mid-drag) without repositioning.
        if self.edit_mode && !self.dragging && unsafe { window::escape_down() } {
            self.exit_edit_mode();
        }

        // A drag or any fading keycap needs ~60fps ticks; otherwise we wake only
        // at the next state transition (dwell→fade / held safety timeout), plus a
        // slow poll while drag is enabled so a click can start a drag.
        let duration = Duration::from_millis(self.config.duration_ms);
        let fade_in = Duration::from_millis(self.config.fade_in_ms as u64);
        let fade_out = Duration::from_millis(self.config.fade_out_ms as u64);
        let mut animating = self.dragging;
        let mut next_wake: Option<Instant> = None;
        for kc in &self.keycaps {
            if now < kc.born + fade_in {
                animating = true; // entrance fade-in
            }
            match release_effective(kc, duration) {
                Some(release) => {
                    if now < release {
                        next_wake = earliest(next_wake, release); // dwell -> fade
                    } else if !self.config.keep_until_pushed && now < release + fade_out {
                        animating = true; // fading out
                    }
                }
                None => next_wake = earliest(next_wake, kc.born + MAX_HELD),
            }
        }

        // Present the idle frame (handle, or transparent) once when nothing moves.
        // Skipped in edit mode, which manages its own (static) plate redraws.
        if !animating && self.keycaps.is_empty() && !self.last_empty && !self.edit_mode {
            self.request_redraw();
        }

        if animating {
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + FRAME));
            // While dragging, poll_drag already requested any needed redraw.
            if !self.dragging {
                self.request_redraw();
            }
        } else {
            if self.config.drag_enabled || self.edit_mode {
                next_wake = earliest(next_wake, now + POLL_IDLE);
            }
            // Wake periodically (even when fully idle) to re-check the monitor
            // layout and config.toml, so a disconnected monitor or a settings
            // edit is noticed without further input.
            next_wake = earliest(next_wake, self.last_monitor_check + MONITOR_POLL);
            next_wake = earliest(next_wake, self.last_config_check + CONFIG_POLL);
            match next_wake {
                Some(t) => event_loop.set_control_flow(ControlFlow::WaitUntil(t)),
                None => event_loop.set_control_flow(ControlFlow::Wait),
            }
        }
    }
}

/// A keycap's computed visual state for one frame.
struct Visual {
    opacity: f32,
    rise: f32,
    /// True while the key is held — drawn in the brighter "active" style.
    lit: bool,
}

/// Animation timing pulled from `OverlayConfig` once per frame and threaded
/// into `keycap_visual` so it stays a pure function.
struct FadeTiming {
    fade_in: Duration,
    fade_out: Duration,
    rise_px: f32,
    /// When true, released keycaps don't fade — they hold full opacity until
    /// the `max_keys` cap shoves them off the left.
    keep_until_pushed: bool,
}

/// When a released keycap should *start* fading: not before it has been visible
/// for the configured minimum dwell (`duration`), so quick taps stay readable
/// while long holds linger until release. `None` while the key is still held.
fn release_effective(kc: &Keycap, duration: Duration) -> Option<Instant> {
    match kc.state {
        KeyState::Released { at } => Some(at.max(kc.born + duration)),
        KeyState::Held => None,
    }
}

/// Linear progress (0..=1) of an elapsed window — saturates to 1.0 if the
/// window length is zero so a `fade_*_ms = 0` config means "instant".
fn linear_progress(start: Instant, now: Instant, window: Duration) -> f32 {
    if window.is_zero() {
        return 1.0;
    }
    (ms_since(start, now) / window.as_millis() as f32).clamp(0.0, 1.0)
}

/// Compute a keycap's opacity, upward drift, and lit (held) state for `now`.
fn keycap_visual(kc: &Keycap, now: Instant, duration: Duration, t: &FadeTiming) -> Visual {
    let fade_in = linear_progress(kc.born, now, t.fade_in);
    match release_effective(kc, duration) {
        None => Visual {
            opacity: fade_in,
            rise: 0.0,
            lit: true,
        },
        Some(release) => {
            if now < release {
                // Released but still within the minimum dwell: solid, not lit.
                Visual {
                    opacity: fade_in,
                    rise: 0.0,
                    lit: false,
                }
            } else if t.keep_until_pushed {
                // Persistent mode: never fade out. Stays solid until max_keys
                // pushes it off the row.
                Visual {
                    opacity: fade_in,
                    rise: 0.0,
                    lit: false,
                }
            } else {
                let fade_out = 1.0 - linear_progress(release, now, t.fade_out);
                Visual {
                    opacity: fade_in.min(fade_out),
                    rise: (1.0 - fade_out) * t.rise_px,
                    lit: false,
                }
            }
        }
    }
}

/// Milliseconds elapsed from `earlier` to `now` (0 if `now` precedes it).
fn ms_since(earlier: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(earlier).as_secs_f32() * 1000.0
}

/// The content anchor for a 3x3 grid cell (1..=9): cell 1 pins the keys to the
/// top-left, 5 centers them, 9 to the bottom-right — matching the canvas band
/// chosen by [`monitors::grid_cell_position`].
fn grid_cell_anchor(cell: u8) -> Anchor {
    use Anchor::*;
    match cell.clamp(1, 9) {
        1 => TopLeft,
        2 => TopCenter,
        3 => TopRight,
        4 => CenterLeft,
        5 => Center,
        6 => CenterRight,
        7 => BottomLeft,
        8 => BottomCenter,
        _ => BottomRight,
    }
}

/// `\\.\DISPLAY1` -> `DISPLAY1`; anything without a backslash is returned as-is.
fn short_monitor_name(id: &str) -> String {
    id.rsplit('\\').next().unwrap_or(id).to_string()
}

/// Text for the edit-position plate: the overlay's live top-left position plus
/// the short name of the monitor its center sits on (or an em-dash if unknown).
fn edit_plate_text(x: i32, y: i32, monitors: &[monitors::Monitor]) -> String {
    let cx = x + CANVAS_W as i32 / 2;
    let cy = y + CANVAS_H as i32 / 2;
    let mon = monitors::monitor_at(monitors, cx, cy)
        .map(|m| short_monitor_name(&m.id))
        .unwrap_or_else(|| "\u{2014}".to_string());
    format!("({x}, {y}) \u{00b7} {mon} \u{2014} arrastra \u{00b7} Esc")
}

/// Last-modified time of a file, or `None` if it can't be read.
fn file_mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// A stable fingerprint of the monitor layout (ids + geometry + which is
/// primary), so a change — plug, unplug, resolution, or primary swap — is
/// detected by a simple string comparison.
fn monitor_signature(mons: &[monitors::Monitor]) -> String {
    let mut parts: Vec<String> = mons
        .iter()
        .map(|m| {
            format!(
                "{}@{},{}:{}x{}{}",
                m.id,
                m.x,
                m.y,
                m.width,
                m.height,
                if m.is_primary { "*" } else { "" }
            )
        })
        .collect();
    parts.sort();
    parts.join("|")
}

/// The earlier of an optional instant and a candidate.
fn earliest(current: Option<Instant>, candidate: Instant) -> Option<Instant> {
    Some(match current {
        Some(c) => c.min(candidate),
        None => candidate,
    })
}

/// Extract the Win32 `HWND` from a winit window via raw-window-handle.
fn raw_hwnd(window: &Window) -> Result<HWND> {
    match window.window_handle()?.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get() as HWND),
        other => bail!("unexpected window handle variant: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OverlayConfig;

    const VK_A: u32 = 0x41;
    const VK_B: u32 = 0x42;

    // Default config has count_taps = true and max_keys = 8.
    fn app() -> OverlayApp {
        let paused = Arc::new(AtomicBool::new(false));
        let filter = Arc::new(RwLock::new(Filter::new(
            crate::filter::FilterMode::All,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            crate::filter::SmartAction::Hotkeys,
            paused.clone(),
        )));
        OverlayApp::new(
            OverlayConfig::default(),
            HotkeysConfig::default(),
            paused,
            filter,
            Arc::new(LabelOptions::new(crate::config::LabelMode::Result, false)),
        )
    }

    fn no_mods() -> Modifiers {
        Modifiers::default()
    }

    fn ctrl() -> Modifiers {
        Modifiers { ctrl: true, ..Default::default() }
    }

    #[test]
    fn consecutive_taps_coalesce_into_counter() {
        let mut app = app();
        let t = Instant::now();
        app.press(VK_A, "a".into(), t, no_mods());
        app.release(VK_A, t);
        app.press(VK_A, "a".into(), t, no_mods()); // same key again, within the tap window

        assert_eq!(app.keycaps.len(), 1);
        assert_eq!(app.keycaps.back().unwrap().repeats, 2);
    }

    #[test]
    fn a_different_key_resets_the_counter() {
        let mut app = app();
        let t = Instant::now();
        app.press(VK_A, "a".into(), t, no_mods());
        app.release(VK_A, t);
        app.press(VK_B, "b".into(), t, no_mods()); // another key in between
        app.release(VK_B, t);
        app.press(VK_A, "a".into(), t, no_mods()); // back to A must NOT continue A's count

        let last = app.keycaps.back().unwrap();
        assert_eq!(last.vk, VK_A);
        assert_eq!(
            last.repeats, 1,
            "counter must reset once a different key is pressed"
        );
    }

    #[test]
    fn autorepeat_while_held_does_not_stack() {
        let mut app = app();
        let t = Instant::now();
        app.press(VK_A, "a".into(), t, no_mods());
        app.press(VK_A, "a".into(), t, no_mods()); // OS auto-repeat while still held

        assert_eq!(app.keycaps.len(), 1);
        assert_eq!(app.keycaps.back().unwrap().repeats, 1);
    }

    #[test]
    fn coalesce_modifiers_replaces_chord_in_progress() {
        let mut app = app();
        app.config.coalesce_modifiers = true;
        let t = Instant::now();
        // Press Ctrl (shows as a held keycap because Modifiers state at the
        // time of the press contains ctrl).
        app.press(0x11, "Ctrl".into(), t, ctrl());
        // Now press 'S' while Ctrl is still held. With coalesce on, the Ctrl
        // keycap should be replaced by "Ctrl+S" instead of a new keycap added.
        app.press(VK_A + 18, "Ctrl+S".into(), t, ctrl()); // 0x41 + 18 = 'S'
        assert_eq!(app.keycaps.len(), 1);
        assert_eq!(app.keycaps.back().unwrap().text, "Ctrl+S");
    }

    #[test]
    fn coalesce_modifiers_off_keeps_stacking() {
        let mut app = app();
        app.config.coalesce_modifiers = false;
        let t = Instant::now();
        app.press(0x11, "Ctrl".into(), t, ctrl());
        app.press(VK_A + 18, "Ctrl+S".into(), t, ctrl());
        assert_eq!(app.keycaps.len(), 2, "default behavior must keep stacking");
    }

    fn one_monitor() -> Vec<monitors::Monitor> {
        vec![monitors::Monitor {
            id: r"\\.\DISPLAY1".into(),
            name: "m".into(),
            x: 0,
            y: 0,
            width: 3440,
            height: 1440,
            is_primary: true,
        }]
    }

    #[test]
    fn short_monitor_name_strips_device_prefix() {
        assert_eq!(short_monitor_name(r"\\.\DISPLAY1"), "DISPLAY1");
        assert_eq!(short_monitor_name("DISPLAY2"), "DISPLAY2");
    }

    #[test]
    fn edit_plate_text_names_the_monitor_under_the_overlay() {
        let text = edit_plate_text(100, 100, &one_monitor());
        assert!(text.starts_with("(100, 100)"), "got {text:?}");
        assert!(text.contains("DISPLAY1"), "got {text:?}");
        assert!(text.ends_with("Esc"), "got {text:?}");
    }

    #[test]
    fn edit_plate_text_handles_no_monitor_match() {
        // Off every monitor: still produces coords + the instruction, no panic.
        let text = edit_plate_text(10_000, 10_000, &[]);
        assert!(text.starts_with("(10000, 10000)"), "got {text:?}");
        assert!(text.ends_with("Esc"), "got {text:?}");
    }
}
