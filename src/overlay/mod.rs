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

pub mod keyboard_renderer;
pub mod renderer;
mod rgb;
pub mod styles;
mod svg_icon;
pub mod window;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Result};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::MenuEvent;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{CursorIcon, Window, WindowId, WindowLevel};

use windows_sys::Win32::Foundation::HWND;

use crate::config::{
    sanitize_keyboard_max_keys, sanitize_keyboard_rgb_brightness, sanitize_keyboard_rgb_speed,
    sanitize_keyboard_scale, Anchor, DisplayMode, FileState, HotkeysConfig, KeyHighlight,
    KeyLegends, OverlayConfig, RgbEffect,
};
use crate::events::{KeyId, LabelOptions, Modifiers, RenderCommand};
use crate::filter::Filter;
use crate::hotkeys;
use crate::monitors;
use crate::telemetry::Telemetry;
use crate::ui::tray::{self, Tray};

use keyboard_renderer::{ComboBanner, KeyboardMetrics, LitKey, LockLeds, Typed};
use renderer::{DrawItem, Renderer};
use rgb::{RgbFrame, Ripple, CYCLE_SECS};
use window::LayeredWindow;

/// Default canvas size in [`DisplayMode::Keys`]. The window is click-through
/// and transparent where empty, so an oversized canvas gives keycaps room to grow.
const KEYS_CANVAS_W: u32 = 960;
const KEYS_CANVAS_H: u32 = 160;

/// Release fade-out duration for illuminated keys in [`DisplayMode::Keyboard`].
const KEYBOARD_KEY_FADE: Duration = Duration::from_millis(120);

/// Frame interval of the RGB lighting effects (~30 fps); key fades keep
/// [`FRAME`].
const RGB_FRAME: Duration = Duration::from_millis(33);

/// How long a press stays lit with the reactive effect, at speed 1.
const RIPPLE_LIFE: Duration = Duration::from_millis(600);

/// Most presses the reactive effect lights at once (the oldest drop).
const MAX_RIPPLES: usize = 16;

/// Compute the overlay canvas dimensions `(width, height)` in pixels for `config`.
pub fn canvas_size_for(config: &OverlayConfig) -> (u32, u32) {
    match config.display_mode {
        DisplayMode::Keys => (KEYS_CANVAS_W, KEYS_CANVAS_H),
        DisplayMode::Keyboard => {
            let (layout, numpad) = keyboard_view(config);
            let metrics = KeyboardMetrics::new(
                layout,
                numpad,
                config.keyboard_scale,
                config.keyboard_show_combo,
            );
            (metrics.canvas_w, metrics.canvas_h)
        }
    }
}

#[cfg(test)]
thread_local! {
    /// What [`save_setting`] was asked to save in this test.
    static SAVES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Save one change of the overlay's (a tray choice, a drag, something it
/// learned) into `config.toml`, leaving the rest of the file as it is on disk.
/// An unreadable file is left alone. Tests never write the real config file.
fn save_setting(what: &str, apply: impl FnOnce(&mut OverlayConfig)) {
    #[cfg(test)]
    SAVES.with(|saves| saves.borrow_mut().push(what.to_string()));
    if cfg!(test) {
        return;
    }
    let saved = crate::config::Config::path()
        .and_then(|path| crate::config::Config::update_at(&path, |cfg| apply(&mut cfg.overlay)));
    match saved {
        Ok(()) => log::debug!("Saved {what}"),
        Err(e) => log::error!("Failed to save {what}: {e}"),
    }
}

/// The keyboard `config` draws and whether its numeric keypad shows.
fn keyboard_view(config: &OverlayConfig) -> (&'static crate::keyboard::KeyboardLayout, bool) {
    let layout = crate::keyboard::resolve_config(config);
    (layout, crate::keyboard::numpad_shown(config, layout))
}

/// A new press of the same key within this window of its release counts as a
/// repeated tap (bumps the "×N" counter) rather than a fresh keycap.
const TAP_WINDOW: Duration = Duration::from_millis(400);

/// Target frame interval while keycaps are animating (~60fps).
const FRAME: Duration = Duration::from_millis(16);

/// How often the tracked Caps Lock state is checked against Windows.
const CAPS_RESYNC_EVERY: Duration = Duration::from_secs(1);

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
/// Shared with the logic thread's auto-repeat filter (`src/app.rs`).
pub(crate) const MAX_HELD: Duration = Duration::from_secs(8);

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
    /// Normalized physical-key identity `(vk, scan)` used to match a release
    /// back to the keycap it ends (disambiguates `VK 0xFF` hardware keys).
    pub key_id: KeyId,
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

/// Active state of a single physical key in [`DisplayMode::Keyboard`].
struct KbKeyEntry {
    /// Index into the active [`crate::keyboard::KeyboardLayout::keys`].
    key_index: usize,
    /// When the key was pressed (drives the [`MAX_HELD`] auto-release safeguard).
    born: Instant,
    state: KeyState,
    /// How it was typed, kept until its fade ends.
    typed: Typed,
}

/// Add a press to a row of keycaps, keeping at most `max` (the oldest drop):
/// auto-repeat adds nothing, a rapid re-tap counts "×N" (`count_taps`) and a
/// chord in progress grows in place (`coalesce_modifiers`). Returns `true` if
/// the row changed.
fn push_keycap(
    keycaps: &mut VecDeque<Keycap>,
    config: &OverlayConfig,
    max: usize,
    key_id: KeyId,
    text: String,
    born: Instant,
    mods: Modifiers,
) -> bool {
    // Already held? It's auto-repeat — ignore.
    if keycaps
        .iter()
        .any(|k| k.key_id == key_id && matches!(k.state, KeyState::Held))
    {
        return false;
    }

    // Rapid re-tap: coalesce only with the *most recent* keycap, and only if
    // it's the same key. Pressing any other key makes it no longer the most
    // recent, so the counter naturally resets — taps must be consecutive.
    if config.count_taps {
        if let Some(k) = keycaps.back_mut() {
            if k.key_id == key_id {
                if let KeyState::Released { at } = k.state {
                    if born.saturating_duration_since(at) < TAP_WINDOW {
                        k.repeats += 1;
                        k.state = KeyState::Held;
                        k.born = born;
                        k.text = text; // refresh in case case/modifiers changed
                        k.had_modifiers = mods.any();
                        return true;
                    }
                }
            }
        }
    }

    // Modifier coalescing: if a chord is being built up (last keycap is
    // still held and was pressed with modifiers, or this press itself is
    // happening with modifiers held), absorb this press into that keycap
    // so the chord grows in place instead of stacking new keycaps.
    if config.coalesce_modifiers {
        if let Some(k) = keycaps.back_mut() {
            if matches!(k.state, KeyState::Held) && (k.had_modifiers || mods.any()) {
                k.key_id = key_id;
                k.text = text;
                k.born = born;
                k.repeats = 1;
                k.had_modifiers = mods.any();
                return true;
            }
        }
    }

    keycaps.push_back(Keycap {
        key_id,
        text,
        born,
        state: KeyState::Held,
        repeats: 1,
        had_modifiers: mods.any(),
    });
    trim_front(keycaps, max);
    true
}

/// Drop the oldest entries beyond `max`.
fn trim_front(keycaps: &mut VecDeque<Keycap>, max: usize) {
    while keycaps.len() > max {
        keycaps.pop_front();
    }
}

/// Release the held entry of `key_id` (all held `VK 0xFF` ones for a release
/// without scan code). Returns `true` if any changed.
fn release_keycap(keycaps: &mut VecDeque<Keycap>, key_id: KeyId, at: Instant) -> bool {
    if let Some(kc) = keycaps
        .iter_mut()
        .rev()
        .find(|k| k.key_id == key_id && matches!(k.state, KeyState::Held))
    {
        kc.state = KeyState::Released { at };
        true
    } else if key_id == (0xFF, 0) {
        let mut changed = false;
        for kc in keycaps
            .iter_mut()
            .filter(|k| k.key_id.0 == 0xFF && matches!(k.state, KeyState::Held))
        {
            kc.state = KeyState::Released { at };
            changed = true;
        }
        changed
    } else {
        false
    }
}

/// Auto-release the entries held longer than [`MAX_HELD`].
fn release_stuck(keycaps: &mut VecDeque<Keycap>, now: Instant) -> bool {
    let mut changed = false;
    for kc in keycaps.iter_mut() {
        if matches!(kc.state, KeyState::Held) && now.saturating_duration_since(kc.born) >= MAX_HELD
        {
            kc.state = KeyState::Released { at: now };
            changed = true;
        }
    }
    changed
}

/// Drop the entries whose dwell and fade-out are over.
fn drop_expired(
    keycaps: &mut VecDeque<Keycap>,
    now: Instant,
    duration: Duration,
    fade_out: Duration,
) -> bool {
    let before = keycaps.len();
    keycaps.retain(|kc| match release_effective(kc, duration) {
        Some(release) => now < release + fade_out,
        None => true,
    });
    keycaps.len() != before
}

/// Push an entry's timestamps `delta` later (time it spent frozen by a drag).
fn delay_keycap(kc: &mut Keycap, delta: Duration) {
    kc.born = kc.born.checked_add(delta).unwrap_or(kc.born);
    if let KeyState::Released { at } = &mut kc.state {
        *at = at.checked_add(delta).unwrap_or(*at);
    }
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
    telemetry: Telemetry,
) -> Result<()> {
    let mut app = OverlayApp::new(config, hotkey_config, paused, filter, label_opts, telemetry);
    event_loop.run_app(&mut app)?;
    Ok(())
}

struct OverlayApp {
    config: OverlayConfig,
    /// Active canvas dimensions in pixels (mode- and scale-dependent).
    canvas_w: u32,
    canvas_h: u32,
    /// Where the window is shown when growing made it stick out of its monitor
    /// (`None`: at `config.x/y`, the user's own position, which is what's saved).
    shifted: Option<(i32, i32)>,
    /// `x`/`y` as last read from or written to `config.toml`, to notice a
    /// position chosen there.
    saved_pos: (i32, i32),
    /// Applying a reloaded file that has invalid values: don't write it.
    repaired_reload: bool,
    /// Monitors to use instead of the real ones.
    #[cfg(test)]
    fake_monitors: Vec<monitors::Monitor>,
    /// Effective content anchor for the current frame: the configured anchor in
    /// free mode, or `Center` when positioned on a grid cell (keys centered).
    anchor: Anchor,
    window: Option<Window>,
    layered: Option<LayeredWindow>,
    renderer: Option<Renderer>,
    keycaps: VecDeque<Keycap>,
    /// Illuminated (held or fading) keys in [`DisplayMode::Keyboard`].
    kb_keys: HashMap<KeyId, KbKeyEntry>,
    /// Optional combination banner above the keyboard in [`DisplayMode::Keyboard`].
    /// Labels of the banner above the on-screen keyboard, oldest first, at
    /// most `keyboard_max_keys`. With one, it counts as held while any key of
    /// the keyboard is; with more, each entry follows its own key.
    kb_combo: VecDeque<Keycap>,
    /// Presses lit by the reactive RGB effect: `(key index, when)`.
    kb_ripples: Vec<(usize, Instant)>,
    /// Start of the clock the RGB effects run on.
    rgb_epoch: Instant,
    /// When the last keyboard frame was drawn (paces the RGB effects).
    last_rgb_frame: Instant,
    /// When the overlay was last redrawn (paces animations to [`FRAME`]).
    last_frame: Instant,
    /// Caps Lock toggle state, mirrored by the keyboard's Caps Lock LED.
    caps_on: bool,
    /// Num Lock and Scroll Lock toggle states, for the generic keyboards' LEDs.
    num_on: bool,
    scroll_on: bool,
    /// When the lock states were last resynced against Windows (and the
    /// automatic keyboard layout checked).
    last_caps_resync: Instant,
    /// MX Keys Mini detection last seen from the HID++ reader.
    mx_seen: Option<bool>,
    /// Keyboard battery shown on the top bar (`None` = unknown, not drawn).
    battery: Option<crate::battery::BatteryStatus>,
    /// Easy-Switch channel lit on F1-F3 (`None` = unknown).
    channel: Option<u8>,
    /// Keyboard fn lock as last read (`Some(true)`: F1–F12 send F-keys
    /// without fn), shown as the LED on esc.
    fn_lock: Option<bool>,
    /// Top-row columns the keyboard reported held over HID++, as last read.
    hid_held: u32,
    /// When to let go of esc and fn, lit for a moment when fn+esc toggled the
    /// fn lock (the keyboard reports the toggle, not the keys).
    fn_lock_flash_until: Option<Instant>,
    /// Whether the last presented frame was empty, so we present exactly one
    /// clearing frame when the overlay goes idle instead of redrawing forever.
    last_empty: bool,
    /// Drag-to-position state (only used when `config.drag_enabled`).
    dragging: bool,
    /// Resizing the keyboard from its bottom-right grip: `(start_scale,
    /// start_cursor_dx)` where `dx` is the cursor's distance from the left edge.
    resizing: Option<(f32, i32)>,
    /// Keyboard folded down to its top bar by the minimize button.
    kb_minimized: bool,
    /// The keyboard's close (X) button was clicked: exit like the tray's Quit.
    quit_requested: bool,
    /// Mouse cursor currently shown over the overlay.
    cursor_icon: CursorIcon,
    /// The mouse is over the resize corner (or resizing): its border glows.
    grip_hot: bool,
    /// Left-button state seen on the previous `poll_drag`, so a drag only starts
    /// on an up→down transition over the overlay (never steals one begun elsewhere).
    prev_left_down: bool,
    /// While in the future, the battery icon also shows its percentage.
    battery_percent_until: Option<Instant>,
    /// Cursor-to-overlay offset captured when a drag starts.
    drag_offset: (i32, i32),
    /// Shown position when the drag started, to detect whether it actually moved.
    drag_start: (i32, i32),
    /// The user's own position when the drag started.
    drag_own: (i32, i32),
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
    /// Shared telemetry sink. Updated on live config reload so disabling
    /// telemetry in Settings immediately stops recording without a restart.
    telemetry: Telemetry,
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
        telemetry: Telemetry,
    ) -> Self {
        let mut config = config;
        // Size the window for the keyboard "auto" stands for from the start.
        if config.keyboard_layout == crate::keyboard::AUTO_ID {
            let mx = crate::battery::mx_keys_mini()
                .unwrap_or(config.keyboard_auto_layout == crate::keyboard::mx_keys_mini().id);
            config.keyboard_auto_layout =
                crate::keyboard::auto_layout(mx, crate::hook::foreground_klid())
                    .id
                    .to_string();
        }
        let (canvas_w, canvas_h) = canvas_size_for(&config);
        // Keycaps mode's mostly empty window may well hang off the screen on
        // purpose: with no recorded size, take it as placed like this.
        if config.placed_size == [0, 0] && config.display_mode == DisplayMode::Keys {
            config.placed_size = [canvas_w, canvas_h];
        }
        Self {
            shifted: None,
            saved_pos: (config.x, config.y),
            repaired_reload: false,
            #[cfg(test)]
            fake_monitors: Vec::new(),
            anchor: config.anchor,
            config,
            canvas_w,
            canvas_h,
            window: None,
            layered: None,
            renderer: None,
            keycaps: VecDeque::new(),
            kb_keys: HashMap::new(),
            kb_combo: VecDeque::new(),
            kb_ripples: Vec::new(),
            rgb_epoch: Instant::now(),
            last_rgb_frame: Instant::now(),
            last_frame: Instant::now(),
            caps_on: false,
            num_on: false,
            scroll_on: false,
            last_caps_resync: Instant::now(),
            mx_seen: None,
            battery: None,
            channel: None,
            fn_lock: None,
            hid_held: 0,
            fn_lock_flash_until: None,
            last_empty: true,
            dragging: false,
            prev_left_down: false,
            battery_percent_until: None,
            drag_offset: (0, 0),
            drag_start: (0, 0),
            drag_own: (0, 0),
            drag_freeze_at: None,
            resizing: None,
            kb_minimized: false,
            quit_requested: false,
            cursor_icon: CursorIcon::Default,
            grip_hot: false,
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
            telemetry,
            edit_mode: false,
            edit_monitors: Vec::new(),
        }
    }

    /// Top-left corner of the window as shown on screen.
    fn pos(&self) -> (i32, i32) {
        self.shifted.unwrap_or((self.config.x, self.config.y))
    }

    fn monitors(&self) -> Result<Vec<monitors::Monitor>> {
        #[cfg(test)]
        if !self.fake_monitors.is_empty() {
            return Ok(self.fake_monitors.clone());
        }
        monitors::enumerate()
    }

    /// Recompute [`Self::shifted`] for the current size and own position. A
    /// window being dragged or resized stays under the mouse.
    fn fit_on_screen(&mut self, mons: &[monitors::Monitor]) {
        if self.dragging || self.resizing.is_some() {
            return;
        }
        let own = (self.config.x, self.config.y);
        let [w, h] = self.config.placed_size;
        let shown = if (1..=9).contains(&self.config.grid_cell) {
            own
        } else {
            monitors::fit_grown(mons, own, (self.canvas_w, self.canvas_h), (w, h))
        };
        self.shifted = (shown != own).then_some(shown);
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
        let mode_id = reg.toggle_display_mode;
        for id in hotkeys::Registered::drain_pressed() {
            if Some(id) == toggle_id {
                let now_paused = !self.paused.load(Ordering::Relaxed);
                self.paused.store(now_paused, Ordering::Relaxed);
                log::info!("Hotkey: privacy {}", if now_paused { "ON" } else { "OFF" });
                if let Some(tray) = &self.tray {
                    tray.show_keys_item.set_checked(!now_paused);
                }
                if now_paused {
                    self.clear_active_keys();
                }
                self.request_redraw();
            } else if Some(id) == clear_id {
                log::info!("Hotkey: clear overlay");
                self.clear_active_keys();
                self.request_redraw();
            } else if Some(id) == edit_id {
                log::info!("Hotkey: edit position");
                self.enter_edit_mode();
            } else if Some(id) == mode_id {
                let mode = match self.config.display_mode {
                    DisplayMode::Keys => DisplayMode::Keyboard,
                    DisplayMode::Keyboard => DisplayMode::Keys,
                };
                log::info!("Hotkey: display mode {mode:?}");
                self.set_display_mode(mode);
            }
        }
    }

    /// Switch what the overlay shows (loose keycaps or the keyboard), apply it
    /// at once and save it, keeping the tray's checks in step.
    fn set_display_mode(&mut self, mode: DisplayMode) {
        if self.config.display_mode != mode {
            let mut new = self.config.clone();
            new.display_mode = mode;
            self.apply_config(new);
            save_setting("the display mode", |o| o.display_mode = mode);
        }
        // Also after a click on the item already checked, which muda unchecked.
        if let Some(tray) = &self.tray {
            tray.set_display_mode(mode);
        }
    }

    /// Switch how the keyboard shows a pressed key (from the tray), redraw and
    /// save the choice, keeping the tray's checks in step.
    fn set_key_highlight(&mut self, highlight: KeyHighlight) {
        if self.config.keyboard_highlight != highlight {
            self.config.keyboard_highlight = highlight;
            self.last_empty = false;
            self.request_redraw();
            save_setting("the key highlight", |o| o.keyboard_highlight = highlight);
        }
        // Also after a click on the item already checked, which muda unchecked.
        if let Some(tray) = &self.tray {
            tray.set_key_highlight(highlight);
        }
    }

    /// Switch the lighting around the keys (from the tray), redraw and save
    /// the choice, keeping the tray's checks in step.
    fn set_rgb_effect(&mut self, effect: RgbEffect) {
        if self.config.keyboard_rgb != effect {
            self.config.keyboard_rgb = effect;
            self.kb_ripples.clear();
            self.last_empty = false;
            self.request_redraw();
            save_setting("the RGB effect", |o| o.keyboard_rgb = effect);
        }
        // Also after a click on the item already checked, which muda unchecked.
        if let Some(tray) = &self.tray {
            tray.set_rgb_effect(effect);
        }
    }

    /// Whether the lighting changes by itself right now, so frames are due.
    fn rgb_animating(&self) -> bool {
        self.config.display_mode == DisplayMode::Keyboard
            && !self.kb_minimized
            && !self.edit_mode
            && sanitize_keyboard_rgb_brightness(self.config.keyboard_rgb_brightness) >= 0.01
            && match self.config.keyboard_rgb {
                RgbEffect::Off | RgbEffect::Static => false,
                RgbEffect::Breathing | RgbEffect::Wave => true,
                RgbEffect::Reactive => !self.kb_ripples.is_empty(),
            }
    }

    /// How long a press stays lit with the reactive effect.
    fn ripple_life(&self) -> Duration {
        RIPPLE_LIFE.div_f32(sanitize_keyboard_rgb_speed(self.config.keyboard_rgb_speed))
    }

    /// The lighting of the frame drawn at `now`.
    fn rgb_frame(&self, now: Instant) -> RgbFrame {
        let speed = f64::from(sanitize_keyboard_rgb_speed(self.config.keyboard_rgb_speed));
        let cycles =
            now.saturating_duration_since(self.rgb_epoch).as_secs_f64() * speed / CYCLE_SECS;
        let life = self.ripple_life();
        RgbFrame {
            effect: self.config.keyboard_rgb,
            color: self.config.keyboard_rgb_color,
            // Folded down to the top bar there are no keys to light.
            brightness: if self.kb_minimized {
                0.0
            } else {
                sanitize_keyboard_rgb_brightness(self.config.keyboard_rgb_brightness)
            },
            phase: cycles.fract() as f32,
            ripples: self
                .kb_ripples
                .iter()
                .map(|&(key, at)| Ripple {
                    key,
                    progress: linear_progress(at, now, life),
                })
                .collect(),
        }
    }

    /// Light the surroundings of a pressed key (reactive effect).
    fn add_ripple(&mut self, key_index: usize, at: Instant) {
        if self.config.keyboard_rgb != RgbEffect::Reactive || self.kb_minimized {
            return;
        }
        self.kb_ripples.retain(|&(key, _)| key != key_index);
        if self.kb_ripples.len() >= MAX_RIPPLES {
            self.kb_ripples.remove(0);
        }
        self.kb_ripples.push((key_index, at));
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
        let (keys_mode_id, keyboard_mode_id) =
            (tray.keys_mode_id.clone(), tray.keyboard_mode_id.clone());
        let mut clicked = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            clicked.push(event.id);
        }

        for id in clicked {
            if id == quit_id {
                log::info!("Tray: Salir");
                event_loop.exit();
            } else if id == settings_id {
                // The settings window must be able to come to the front.
                tray::keep_focus_after_menu();
                self.open_settings();
            } else if id == edit_position_id {
                self.enter_edit_mode();
            } else if id == keys_mode_id {
                log::info!("Tray: Teclas sueltas");
                self.set_display_mode(DisplayMode::Keys);
            } else if id == keyboard_mode_id {
                log::info!("Tray: Teclado");
                self.set_display_mode(DisplayMode::Keyboard);
            } else if let Some(highlight) = self.tray.as_ref().and_then(|t| t.highlight_for(&id)) {
                log::info!("Tray: Al pulsar una tecla = {}", highlight.label());
                self.set_key_highlight(highlight);
            } else if let Some(effect) = self.tray.as_ref().and_then(|t| t.rgb_for(&id)) {
                log::info!("Tray: Luces RGB = {}", effect.label());
                self.set_rgb_effect(effect);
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
                    self.clear_active_keys();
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
    ///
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
                let (x, y) = monitors::grid_cell_position(
                    m,
                    self.config.grid_cell,
                    self.canvas_w,
                    self.canvas_h,
                );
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
                self.canvas_w,
                self.canvas_h,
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
        self.fit_on_screen(mons);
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

        let path = path.to_path_buf();
        self.reload_config(&path);
    }

    /// Apply the config file at `path`; while it is unreadable, keep the
    /// settings in use.
    fn reload_config(&mut self, path: &std::path::Path) {
        let (mut cfg, bad) = match crate::config::Config::load_from(path) {
            Ok(loaded) => match loaded.state {
                FileState::Valid => (loaded.config, Vec::new()),
                FileState::Repaired(bad) => (loaded.config, bad),
                FileState::Unreadable(_) => return,
            },
            Err(e) => {
                log::warn!("Live config reload failed: {e}");
                return;
            }
        };
        self.telemetry.update_from_config(&cfg.telemetry);
        self.apply_filter(&cfg.filter);

        // An invalid position doesn't send the window to the default one.
        let lost = |field: &str| bad.iter().any(|b| b == "overlay" || b == field);
        if lost("overlay.x") {
            cfg.overlay.x = self.saved_pos.0;
        }
        if lost("overlay.y") {
            cfg.overlay.y = self.saved_pos.1;
        }

        // A position chosen in Settings or in the file is the user's own, at
        // the size the window has with it.
        let pos = (cfg.overlay.x, cfg.overlay.y);
        let moved = pos != self.saved_pos;
        if moved {
            self.saved_pos = pos;
            let (w, h) = canvas_size_for(&cfg.overlay);
            cfg.overlay.placed_size = [w, h];
        }
        // Reloading a file with invalid values never writes it back.
        self.repaired_reload = !bad.is_empty();
        self.apply_config(cfg.overlay);
        let repaired = std::mem::take(&mut self.repaired_reload);
        if moved && !repaired {
            let placed = self.config.placed_size;
            save_setting("the placed size", |o| o.placed_size = placed);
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

    /// Adopt a new overlay config at runtime: recompute canvas dimensions,
    /// re-resolve placement, recreate the `LayeredWindow`/`Renderer` when the
    /// canvas size or font size changes, update click-through state, and push
    /// label/mode options to the logic thread's shared atomics.
    fn apply_config(&mut self, mut new: OverlayConfig) {
        log::info!("Applying live config change");
        let old_mode = self.config.display_mode;
        let old_view = keyboard_view(&self.config);
        let old_view = (old_view.0.id, old_view.1);
        let old_font = self.config.font_size;
        let old_highlight = self.config.keyboard_highlight;
        let old_rgb = self.config.keyboard_rgb;
        let old_click_through = self.effective_click_through();
        let old_size = (self.canvas_w, self.canvas_h);
        let old_place = (self.config.x, self.config.y, self.config.grid_cell);
        let old_shifted = self.shifted;

        if new.placed_size == [0, 0] {
            new.placed_size = self.config.placed_size;
        }
        self.config = new;
        let new_view = keyboard_view(&self.config);
        let (new_w, new_h) = canvas_size_for(&self.config);
        self.canvas_w = new_w;
        self.canvas_h = new_h;

        if self.config.display_mode != old_mode || (new_view.0.id, new_view.1) != old_view {
            self.clear_active_keys();
            self.last_empty = false;
        }
        // A mode chosen in Settings (or by editing the file) shows in the tray.
        if self.config.display_mode != old_mode {
            if let Some(tray) = &self.tray {
                tray.set_display_mode(self.config.display_mode);
            }
        }
        if self.config.keyboard_highlight != old_highlight {
            if let Some(tray) = &self.tray {
                tray.set_key_highlight(self.config.keyboard_highlight);
            }
        }
        if self.config.keyboard_rgb != old_rgb {
            self.kb_ripples.clear();
            if let Some(tray) = &self.tray {
                tray.set_rgb_effect(self.config.keyboard_rgb);
            }
        }
        if !self.config.keyboard_show_combo {
            self.kb_combo.clear();
        }
        trim_front(
            &mut self.kb_combo,
            sanitize_keyboard_max_keys(self.config.keyboard_max_keys),
        );

        // Push label and mode options to the logic thread (live; no restart).
        self.label_opts.set(
            self.config.label_mode,
            self.config.show_modifiers_alone,
            self.config.display_mode,
        );

        match self.monitors() {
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

        let size_changed = (self.canvas_w, self.canvas_h) != old_size;
        // Nothing about the placement changed: stay put (after a corner resize
        // the window is left as dropped).
        if !size_changed && (self.config.x, self.config.y, self.config.grid_cell) == old_place {
            self.shifted = old_shifted;
        }
        if size_changed {
            self.recreate_surfaces();
            self.last_empty = false;
        } else if self.config.font_size != old_font {
            match Renderer::new(self.canvas_w, self.canvas_h, self.config.font_size) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => log::error!(
                    "Failed to rebuild renderer for font size {}: {e}",
                    self.config.font_size
                ),
            }
        }

        let new_click_through = self.effective_click_through();
        if new_click_through != old_click_through {
            self.set_click_through(new_click_through);
        }

        // "auto" chosen in Settings: show the keyboard it stands for at once.
        self.refresh_auto_layout();
        self.request_redraw();
    }

    /// Launch the settings window as a separate process (`keycast --settings`),
    /// unless one is already open. Keeping it out-of-process avoids a second
    /// winit/eframe event loop inside the overlay process.
    fn open_settings(&mut self) {
        // If a previous window is still alive, don't open another.
        if let Some(child) = self.settings_child.as_mut() {
            match child.try_wait() {
                Ok(Some(_)) => {} // it exited; fall through to relaunch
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
            .with_inner_size(PhysicalSize::new(self.canvas_w, self.canvas_h))
            .with_position(PhysicalPosition::new(self.pos().0, self.pos().1))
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

        // SAFETY: hwnd belongs to the window we just created and own.
        unsafe { window::apply_overlay_styles(hwnd, self.effective_click_through()) };

        let layered =
            match unsafe { LayeredWindow::new(hwnd, self.canvas_w as i32, self.canvas_h as i32) } {
                Ok(l) => l,
                Err(e) => {
                    log::error!("Failed to set up layered window: {e}");
                    event_loop.exit();
                    return;
                }
            };

        let renderer = match Renderer::new(self.canvas_w, self.canvas_h, self.config.font_size) {
            Ok(r) => r,
            Err(e) => {
                log::error!("Failed to initialize renderer: {e}");
                event_loop.exit();
                return;
            }
        };

        log::info!(
            "Overlay ready at ({}, {}), {}x{} (mode={:?}, drag {})",
            self.pos().0,
            self.pos().1,
            self.canvas_w,
            self.canvas_h,
            self.config.display_mode,
            if self.config.drag_enabled {
                "enabled"
            } else {
                "disabled"
            }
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

    /// Clear all active key visuals in both modes (used on pause, clear hotkey,
    /// edit-position entry, and mode/layout switches).
    fn clear_active_keys(&mut self) {
        self.keycaps.clear();
        self.kb_keys.clear();
        self.kb_combo.clear();
        self.kb_ripples.clear();
    }

    /// Whether the overlay window should have `WS_EX_TRANSPARENT` enabled.
    /// In both modes the window catches the mouse while dragging is enabled
    /// (or while repositioning in `edit_mode`), and is click-through otherwise.
    fn effective_click_through(&self) -> bool {
        !(self.edit_mode || self.config.drag_enabled)
    }

    /// Handle a key press, returning `true` if visible state changed.
    fn press(
        &mut self,
        key_id: KeyId,
        phys: Option<KeyId>,
        text: String,
        born: Instant,
        mods: Modifiers,
    ) -> bool {
        if self.config.display_mode == DisplayMode::Keyboard {
            return self.press_keyboard(key_id, phys, text, born, mods);
        }

        push_keycap(
            &mut self.keycaps,
            &self.config,
            self.config.max_keys.max(1),
            key_id,
            text,
            born,
            mods,
        )
    }

    /// Handle a key press in [`DisplayMode::Keyboard`]. Illuminates the mapped
    /// physical key (if illuminable) and updates the optional combo banner.
    /// `phys` names the key by its scan code (see
    /// [`crate::keyboard::phys_id`]); generic keyboards light by it.
    fn press_keyboard(
        &mut self,
        key_id: KeyId,
        phys: Option<KeyId>,
        text: String,
        born: Instant,
        mods: Modifiers,
    ) -> bool {
        // The keyboard may have changed with this key (Win+Space, another
        // window's language), and a keypad key reveals the keypad.
        self.refresh_auto_layout();
        if !self.config.keyboard_numpad_detected
            && crate::keyboard::is_numpad_keystroke(key_id.0, phys)
            && keyboard_view(&self.config).0.has_numpad()
        {
            self.note_numpad_detected();
        }
        let (layout, numpad) = keyboard_view(&self.config);
        let mut changed = false;

        let key_index = layout
            .key_index_for_event(key_id, phys)
            .filter(|&i| numpad || !layout.is_numpad_key(i));
        if let Some(key_index) = key_index {
            if let Some(existing) = self.kb_keys.get(&key_id) {
                if matches!(existing.state, KeyState::Held) {
                    return false;
                }
            }
            let typed = self.typed(key_id, mods);
            self.kb_keys.insert(
                key_id,
                KbKeyEntry {
                    key_index,
                    born,
                    state: KeyState::Held,
                    typed,
                },
            );
            changed = true;
            self.add_ripple(key_index, born);
            // fn never reports itself: light it with a key only fn produces
            // (on the MX Keys Mini, the only keyboard drawn with fn).
            if layout.family == crate::keyboard::LayoutFamily::MxKeysMini
                && crate::keyboard::implies_fn(key_id, crate::battery::f_keys_standard())
            {
                if let Some(fn_index) = layout.key_index_for_code(crate::keyboard::FN_KEY) {
                    self.kb_keys.insert(
                        fn_companion(key_id),
                        KbKeyEntry {
                            key_index: fn_index,
                            born,
                            state: KeyState::Held,
                            typed,
                        },
                    );
                }
            }
        }

        if self.config.keyboard_show_combo
            && !text.is_empty()
            && (self.config.show_modifiers_alone || !crate::app::is_modifier_vk(key_id.0))
        {
            let max = sanitize_keyboard_max_keys(self.config.keyboard_max_keys);
            if max > 1 {
                changed |= push_keycap(
                    &mut self.kb_combo,
                    &self.config,
                    max,
                    key_id,
                    text,
                    born,
                    mods,
                );
            } else {
                // One entry: the latest press simply replaces it.
                let state = if self.any_kb_key_held() {
                    KeyState::Held
                } else {
                    KeyState::Released { at: born }
                };
                self.kb_combo.clear();
                self.kb_combo.push_back(Keycap {
                    key_id,
                    text,
                    born,
                    state,
                    repeats: 1,
                    had_modifiers: mods.any(),
                });
                changed = true;
            }
        }

        changed
    }

    /// How a key going down now is typed. AltGr is Ctrl+Alt with the right Alt
    /// itself held, as the hook tells it apart from a plain Ctrl+Alt.
    fn typed(&self, key_id: KeyId, mods: Modifiers) -> Typed {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let vk = key_id.0;
        Typed {
            shift: mods.shift,
            altgr: mods.ctrl && mods.alt && self.kb_key_held(VK_RMENU),
            caps: self.caps_on,
            plain: (u32::from(VK_F1)..=u32::from(VK_F12)).contains(&vk)
                || vk == u32::from(VK_INSERT)
                || vk == u32::from(VK_DELETE),
        }
    }

    fn kb_key_held(&self, vk: u16) -> bool {
        self.kb_keys
            .get(&(u32::from(vk), 0))
            .is_some_and(|e| matches!(e.state, KeyState::Held))
    }

    /// Whether the keyboard shows uppercase letters: Shift XOR Caps Lock. Read
    /// from the held keys, so a Shift cleared or auto-released never sticks.
    fn uppercase(&self) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let shift = [VK_LSHIFT, VK_RSHIFT, VK_SHIFT]
            .into_iter()
            .any(|vk| self.kb_key_held(vk));
        shift ^ self.caps_on
    }

    /// The keys to light at `now`. Where several presses light one key, the
    /// strongest (then newest) one says how it was typed.
    fn lit_keys(&self, now: Instant) -> Vec<LitKey> {
        let mut lit: Vec<(LitKey, Instant)> = Vec::with_capacity(self.kb_keys.len());
        for entry in self.kb_keys.values() {
            let intensity = match entry.state {
                KeyState::Held => 1.0,
                KeyState::Released { at } => 1.0 - linear_progress(at, now, KEYBOARD_KEY_FADE),
            };
            if intensity <= 0.0 {
                continue;
            }
            let new = LitKey {
                index: entry.key_index,
                intensity,
                typed: entry.typed,
            };
            match lit.iter_mut().find(|(l, _)| l.index == new.index) {
                Some(old) => {
                    if (intensity, entry.born) > (old.0.intensity, old.1) {
                        *old = (new, entry.born);
                    }
                }
                None => lit.push((new, entry.born)),
            }
        }
        lit.into_iter().map(|(l, _)| l).collect()
    }

    /// Handle a key release, returning `true` if a held key transitioned to released.
    /// An unmatched `KeyUp` (e.g. for a press rejected by the privacy filter)
    /// returns `false` without lighting anything or triggering a redraw.
    fn release(&mut self, key_id: KeyId, at: Instant) -> bool {
        if self.config.display_mode == DisplayMode::Keyboard {
            return self.release_keyboard(key_id, at);
        }

        release_keycap(&mut self.keycaps, key_id, at)
    }

    /// Handle a key release in [`DisplayMode::Keyboard`].
    fn release_keyboard(&mut self, key_id: KeyId, at: Instant) -> bool {
        let mut changed = false;
        if let Some(entry) = self.kb_keys.get_mut(&fn_companion(key_id)) {
            if matches!(entry.state, KeyState::Held) {
                entry.state = KeyState::Released { at };
                changed = true;
            }
        }
        if let Some(entry) = self.kb_keys.get_mut(&key_id) {
            if matches!(entry.state, KeyState::Held) {
                entry.state = KeyState::Released { at };
                changed = true;
            }
        } else if key_id == (0xFF, 0) {
            for (&(vk, _), entry) in self.kb_keys.iter_mut() {
                if vk == 0xFF && matches!(entry.state, KeyState::Held) {
                    entry.state = KeyState::Released { at };
                    changed = true;
                }
            }
        }

        if sanitize_keyboard_max_keys(self.config.keyboard_max_keys) > 1 {
            changed |= release_keycap(&mut self.kb_combo, key_id, at);
        } else if changed && !self.any_kb_key_held() {
            self.release_banner(at);
        }

        changed
    }

    fn any_kb_key_held(&self) -> bool {
        self.kb_keys
            .values()
            .any(|e| matches!(e.state, KeyState::Held))
    }

    /// Release every held entry of the banner.
    fn release_banner(&mut self, at: Instant) -> bool {
        let mut changed = false;
        for entry in self.kb_combo.iter_mut() {
            if matches!(entry.state, KeyState::Held) {
                entry.state = KeyState::Released { at };
                changed = true;
            }
        }
        changed
    }

    /// Auto-release stuck held keys (`MAX_HELD`), then drop finished fades.
    /// Returns `true` if any active state changed or expired so the caller can
    /// schedule one final clearing redraw when transitioning out of a fade.
    fn prune(&mut self, now: Instant) -> bool {
        let mut changed = false;

        // 1. Loose-keycaps mode state.
        changed |= release_stuck(&mut self.keycaps, now);
        if !self.config.keep_until_pushed {
            let duration = Duration::from_millis(self.config.duration_ms);
            let fade_out = Duration::from_millis(self.config.fade_out_ms as u64);
            changed |= drop_expired(&mut self.keycaps, now, duration, fade_out);
        }

        // 2. Keyboard mode state.
        for entry in self.kb_keys.values_mut() {
            if matches!(entry.state, KeyState::Held)
                && now.saturating_duration_since(entry.born) >= MAX_HELD
            {
                entry.state = KeyState::Released { at: now };
                changed = true;
            }
        }
        let before_kb = self.kb_keys.len();
        self.kb_keys.retain(|_, entry| match entry.state {
            KeyState::Held => true,
            KeyState::Released { at } => now < at + KEYBOARD_KEY_FADE,
        });
        if self.kb_keys.len() != before_kb {
            changed = true;
        }
        let life = self.ripple_life();
        let before_ripples = self.kb_ripples.len();
        self.kb_ripples.retain(|&(_, at)| now < at + life);
        changed |= self.kb_ripples.len() != before_ripples;

        if !self.config.keyboard_show_combo {
            changed |= !self.kb_combo.is_empty();
            self.kb_combo.clear();
        } else {
            // Always, or a stuck entry would keep scheduling a wake in the past.
            changed |= release_stuck(&mut self.kb_combo, now);
            if sanitize_keyboard_max_keys(self.config.keyboard_max_keys) == 1
                && !self.any_kb_key_held()
            {
                changed |= self.release_banner(now);
            }
            if !self.config.keep_until_pushed {
                let duration = Duration::from_millis(self.config.duration_ms);
                let fade_out = Duration::from_millis(self.config.fade_out_ms as u64);
                changed |= drop_expired(&mut self.kb_combo, now, duration, fade_out);
            }
        }

        changed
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
        self.last_frame = Instant::now();
        let now = self.effective_now();
        let _ = self.prune(now);
        let rgb = self.rgb_frame(now);
        let lit_keys = self.lit_keys(now);
        let uppercase = self.uppercase();
        let (x, y) = self.pos();

        let (Some(renderer), Some(layered)) = (self.renderer.as_mut(), self.layered.as_ref())
        else {
            return;
        };

        if self.config.display_mode == DisplayMode::Keyboard {
            let (layout, numpad) = keyboard_view(&self.config);
            renderer.rgb = rgb;
            renderer.uppercase = uppercase;
            self.last_rgb_frame = Instant::now();
            let locks = LockLeds {
                caps: self.caps_on,
                num: self.num_on,
                scroll: self.scroll_on,
            };
            if self.edit_mode {
                let plate =
                    edit_plate_text(x, y, self.canvas_w, self.canvas_h, &self.edit_monitors);
                let pixmap = renderer.render_keyboard(
                    layout,
                    numpad,
                    self.config.keyboard_scale,
                    self.config.keyboard_show_combo,
                    &self.config.theme,
                    &[],
                    LockLeds::default(),
                    self.config.keyboard_legends,
                    self.config.keyboard_highlight,
                    self.battery,
                    self.channel,
                    self.fn_lock == Some(true),
                    self.battery_percent_until
                        .is_some_and(|t| Instant::now() < t),
                    self.grip_hot,
                    &[],
                    Some(&plate),
                );
                // SAFETY: pixmap matches the layered window's dimensions.
                unsafe { layered.present(pixmap, x, y) };
                self.last_empty = false;
                return;
            }

            let banners = if self.config.keyboard_show_combo {
                banner_labels(&self.kb_combo, &self.config, now)
            } else {
                Vec::new()
            };
            let combo: Vec<ComboBanner> = banners
                .iter()
                .map(|(text, opacity)| ComboBanner {
                    text,
                    opacity: *opacity,
                })
                .collect();

            let _ = renderer.render_keyboard(
                layout,
                numpad,
                self.config.keyboard_scale,
                self.config.keyboard_show_combo,
                &self.config.theme,
                &lit_keys,
                locks,
                self.config.keyboard_legends,
                self.config.keyboard_highlight,
                self.battery,
                self.channel,
                self.fn_lock == Some(true),
                self.battery_percent_until
                    .is_some_and(|t| Instant::now() < t),
                self.grip_hot,
                &combo,
                None,
            );
            let pixmap = if self.kb_minimized {
                let m = KeyboardMetrics::new(
                    layout,
                    numpad,
                    self.config.keyboard_scale,
                    self.config.keyboard_show_combo,
                );
                renderer.clear_rows_from(m.chassis_y.round() as u32)
            } else {
                renderer.pixmap()
            };
            // SAFETY: pixmap matches the layered window's dimensions.
            unsafe { layered.present(pixmap, x, y) };
            self.last_empty = self.kb_keys.is_empty() && self.kb_combo.is_empty();
            return;
        }

        // Edit-position mode: draw a single centered instructional plate with
        // live coordinates instead of the normal keycaps.
        if self.edit_mode {
            let text = edit_plate_text(x, y, self.canvas_w, self.canvas_h, &self.edit_monitors);
            let style = (&self.config).into();
            let pixmap = renderer.render(
                &[DrawItem {
                    text,
                    opacity: 1.0,
                    rise: 0.0,
                    lit: true,
                }],
                Anchor::Center,
                false,
                &style,
            );
            // SAFETY: pixmap matches the layered window's dimensions.
            unsafe { layered.present(pixmap, x, y) };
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
        unsafe { layered.present(pixmap, x, y) };
        // Once the idle frame (handle, or transparent) is presented it persists,
        // so we can stop redrawing until the next event.
        self.last_empty = self.keycaps.is_empty();
    }

    /// Recreate the layered window surface and renderer after the canvas size
    /// changed, keeping the window's top-left at `(config.x, config.y)`.
    fn recreate_surfaces(&mut self) {
        if let Some(w) = &self.window {
            let _ = w.request_inner_size(PhysicalSize::new(self.canvas_w, self.canvas_h));
            let (x, y) = self.pos();
            w.set_outer_position(PhysicalPosition::new(x, y));
            match raw_hwnd(w) {
                Ok(hwnd) => {
                    self.layered = None;
                    match unsafe {
                        LayeredWindow::new(hwnd, self.canvas_w as i32, self.canvas_h as i32)
                    } {
                        Ok(l) => self.layered = Some(l),
                        Err(e) => log::error!(
                            "Failed to recreate layered window ({}x{}): {e}",
                            self.canvas_w,
                            self.canvas_h
                        ),
                    }
                }
                Err(e) => log::error!("Could not obtain HWND to resize overlay: {e}"),
            }
        }
        match Renderer::new(self.canvas_w, self.canvas_h, self.config.font_size) {
            Ok(r) => self.renderer = Some(r),
            Err(e) => log::error!(
                "Failed to recreate renderer ({}x{}): {e}",
                self.canvas_w,
                self.canvas_h
            ),
        }
    }

    /// Persist the current overlay position to disk after a drag. Switches to
    /// free positioning (clears the grid cell) and records the monitor it ended on.
    fn persist_position(&mut self) {
        if let Ok(mons) = self.monitors() {
            let cx = self.config.x + self.canvas_w as i32 / 2;
            let cy = self.config.y + self.canvas_h as i32 / 2;
            if let Some(m) = monitors::monitor_at(&mons, cx, cy)
                .or_else(|| monitors::monitor_at(&mons, self.config.x, self.config.y))
            {
                self.config.monitor_id = m.id.clone();
            }
        }
        self.config.grid_cell = 0;
        self.config.placed_size = [self.canvas_w, self.canvas_h];
        self.saved_pos = (self.config.x, self.config.y);

        let (x, y, placed) = (self.config.x, self.config.y, self.config.placed_size);
        let monitor_id = self.config.monitor_id.clone();
        log::info!("Saving overlay position ({x}, {y}) on {monitor_id}");
        save_setting("the position", |o| {
            o.x = x;
            o.y = y;
            o.placed_size = placed;
            o.grid_cell = 0;
            o.monitor_id = monitor_id;
        });
    }

    /// Drive dragging by polling the global mouse state. Called periodically while
    /// `drag_enabled` (see [`window::left_button_down`]). This avoids relying on
    /// winit mouse events, which a background topmost window doesn't get reliably.
    fn poll_drag(&mut self) {
        // SAFETY: both queries are always safe.
        let down = unsafe { window::left_button_down() };
        let (cx, cy) = unsafe { window::cursor_pos() };
        let prev_down = std::mem::replace(&mut self.prev_left_down, down);

        if let Some((start_scale, start_dx)) = self.resizing {
            if down {
                let dx = (cx - self.pos().0).max(1);
                let target = resize_scale(start_scale, start_dx, dx);
                if (target - self.config.keyboard_scale).abs() >= 0.005 {
                    self.set_keyboard_scale(target);
                }
            } else {
                self.resizing = None;
                log::debug!("resize end: scale={}", self.config.keyboard_scale);
                if (self.config.keyboard_scale - start_scale).abs() >= 0.005 {
                    self.finish_resize();
                }
                if self.edit_mode {
                    self.exit_edit_mode();
                }
            }
            return;
        }

        if !self.dragging {
            self.update_cursor(cx, cy);
        }

        if drag_should_start(prev_down, down, || {
            self.kb_hit(cx, cy) == Some(KbZone::Close)
        }) {
            self.quit_requested = true;
            return;
        }

        let mut picked = None;
        if drag_should_start(prev_down, down, || match self.kb_hit(cx, cy) {
            Some(KbZone::Legends(l)) => {
                picked = Some(l);
                true
            }
            _ => false,
        }) {
            if let Some(l) = picked {
                self.set_keyboard_legends(l);
            }
            return;
        }

        if drag_should_start(prev_down, down, || {
            self.kb_hit(cx, cy) == Some(KbZone::Minimize)
        }) {
            self.kb_minimized = !self.kb_minimized;
            log::debug!("keyboard minimized: {}", self.kb_minimized);
            self.last_empty = false;
            self.request_redraw();
            return;
        }

        if drag_should_start(prev_down, down, || {
            self.kb_hit(cx, cy) == Some(KbZone::Battery)
        }) {
            self.battery_percent_until = toggle_until(
                self.battery_percent_until,
                Instant::now(),
                BATTERY_PERCENT_SHOW,
            );
            self.last_empty = false;
            self.request_redraw();
            return;
        }

        if drag_should_start(prev_down, down, || self.on_resize_grip(cx, cy)) {
            let dx = (cx - self.pos().0).max(1);
            self.resizing = Some((sanitize_keyboard_scale(self.config.keyboard_scale), dx));
            log::debug!("resize start: cursor ({cx}, {cy})");
            return;
        }

        if self.dragging {
            if down {
                self.drag_to(cx, cy);
            } else {
                // Drag ended. Unfreeze and advance every keycap's clock by the
                // drag's duration so the fade-out continues from where it was
                // visually paused instead of jumping to fully-expired.
                if let Some(freeze) = self.drag_freeze_at.take() {
                    let delta = Instant::now().saturating_duration_since(freeze);
                    for kc in self.keycaps.iter_mut().chain(self.kb_combo.iter_mut()) {
                        delay_keycap(kc, delta);
                    }
                    for (_, at) in &mut self.kb_ripples {
                        *at = at.checked_add(delta).unwrap_or(*at);
                    }
                    for entry in self.kb_keys.values_mut() {
                        entry.born = entry.born.checked_add(delta).unwrap_or(entry.born);
                        if let KeyState::Released { at } = &mut entry.state {
                            *at = at.checked_add(delta).unwrap_or(*at);
                        }
                    }
                }
                self.end_drag();
                // One-shot edit mode: releasing the button (moved or not) exits.
                if self.edit_mode {
                    self.exit_edit_mode();
                }
            }
        } else if drag_should_start(prev_down, down, || self.can_start_drag(cx, cy)) {
            self.begin_drag(cx, cy);
        }
    }

    /// The context menu has just closed. If a left press closed it, that press
    /// must not reach the keyboard's buttons (close, minimize...), but it may
    /// drag the keyboard, so that moving it doesn't take a second try.
    fn after_context_menu(&mut self, left_down: bool, cx: i32, cy: i32) {
        self.prev_left_down = true;
        if left_down && self.kb_hit(cx, cy) == Some(KbZone::Body) {
            self.begin_drag(cx, cy);
        }
    }

    fn begin_drag(&mut self, cx: i32, cy: i32) {
        let (x, y) = self.pos();
        self.dragging = true;
        self.drag_offset = (cx - x, cy - y);
        self.drag_start = (x, y);
        self.drag_own = (self.config.x, self.config.y);
        // Freeze the fade-out timeline; effective_now() returns this until
        // the drag releases, so the handle's anchoring row stays on screen.
        self.drag_freeze_at = Some(Instant::now());
        log::debug!("drag start: cursor ({cx}, {cy})");
    }

    /// Follow the cursor. Until it moves, a shifted window keeps its own
    /// position, so a mere click changes nothing.
    fn drag_to(&mut self, cx: i32, cy: i32) {
        let to = (cx - self.drag_offset.0, cy - self.drag_offset.1);
        if to != self.pos() {
            (self.config.x, self.config.y) = to;
            self.shifted = None;
        }
        self.request_redraw();
    }

    /// Where it was dropped becomes the user's own position.
    fn end_drag(&mut self) {
        self.dragging = false;
        let moved = self.pos() != self.drag_start;
        log::debug!("drag end: moved={moved}");
        if moved {
            self.persist_position();
        } else {
            // No net movement: the own position and any shift stay.
            (self.config.x, self.config.y) = self.drag_own;
            self.shifted = (self.drag_start != self.drag_own).then_some(self.drag_start);
        }
    }

    /// Save the scale chosen with the grip. A window resized at its own
    /// position is now placed at this size; a shifted one stays shown where it
    /// is until its size next changes.
    fn finish_resize(&mut self) {
        if self.shifted.is_none() {
            self.config.placed_size = [self.canvas_w, self.canvas_h];
        }
        self.persist_keyboard_scale();
    }

    /// Whether a drag may start at `(cx, cy)`: in edit mode the whole overlay
    /// area is grabbable (so the user needn't find the small handle, which isn't
    /// even drawn when idle). Keyboard Mode has no handle, so with drag enabled
    /// the whole board is grabbable too; Keys Mode only accepts the handle.
    fn can_start_drag(&self, cx: i32, cy: i32) -> bool {
        if self.config.display_mode == DisplayMode::Keyboard
            && (self.edit_mode || self.config.drag_enabled)
        {
            // Only the visible body: the empty strip above it is see-through
            // and a press there belongs to the window underneath.
            return self.kb_hit(cx, cy).is_some();
        }
        if self.edit_mode {
            let (x, y) = self.pos();
            cx >= x && cx < x + self.canvas_w as i32 && cy >= y && cy < y + self.canvas_h as i32
        } else {
            self.cursor_on_handle(cx, cy)
        }
    }

    /// Whether `(cx, cy)` is on the keyboard's bottom-right resize grip.
    fn on_resize_grip(&self, cx: i32, cy: i32) -> bool {
        self.kb_hit(cx, cy) == Some(KbZone::Resize)
    }

    /// Which part of the keyboard is under the screen point `(cx, cy)`, or
    /// `None` when it is outside the visible body (or not in Keyboard Mode
    /// with drag or edit mode on). Folded, only the top bar is visible.
    fn kb_hit(&self, cx: i32, cy: i32) -> Option<KbZone> {
        let (x, y) = self.pos();
        self.kb_hit_canvas((cx - x) as f32, (cy - y) as f32)
    }

    /// Like [`Self::kb_hit`], but with a point in canvas coordinates (pixels
    /// relative to the window's top-left corner).
    fn kb_hit_canvas(&self, px: f32, py: f32) -> Option<KbZone> {
        if self.config.display_mode != DisplayMode::Keyboard
            || !(self.config.drag_enabled || self.edit_mode)
        {
            return None;
        }
        let (layout, numpad) = keyboard_view(&self.config);
        let m = KeyboardMetrics::new(
            layout,
            numpad,
            self.config.keyboard_scale,
            self.config.keyboard_show_combo,
        );
        let p = (px, py);
        let inside =
            |(x, y, w, h): (f32, f32, f32, f32)| p.0 >= x && p.0 < x + w && p.1 >= y && p.1 < y + h;
        if inside(m.close_rect()) {
            return Some(KbZone::Close);
        }
        if inside(m.minimize_rect()) {
            return Some(KbZone::Minimize);
        }
        for (opt, rect) in KeyLegends::ALL
            .into_iter()
            .zip(m.legend_option_rects())
            .take(m.legend_option_count())
        {
            if inside(rect) {
                return Some(KbZone::Legends(opt));
            }
        }
        if self.battery.is_some() {
            let pad = 3.0 * m.scale;
            let (bx, by, bw, bh) = m.battery_rect();
            if inside((bx - pad, by - pad, bw + 2.0 * pad, bh + 2.0 * pad)) {
                return Some(KbZone::Battery);
            }
        }
        if self.kb_minimized {
            let (x, y, w, _) = m.ridge_rect();
            return inside((x, y, w, m.top_ridge_h)).then_some(KbZone::Body);
        }
        if inside(m.resize_grip_rect()) {
            return Some(KbZone::Resize);
        }
        inside(m.body_rect()).then_some(KbZone::Body)
    }

    /// Whether this right-button event at the canvas point opens the context
    /// menu: on release anywhere on the visible keyboard, and not in the middle
    /// of a drag or resize. Those need the left button held (`left_down`): without it, a
    /// leftover drag state must not keep the menu from opening.
    fn opens_context_menu(&self, state: ElementState, left_down: bool, px: f32, py: f32) -> bool {
        let moving = left_down && (self.dragging || self.resizing.is_some());
        state == ElementState::Released && !moving && self.kb_hit_canvas(px, py).is_some()
    }

    /// Open the tray's menu at the cursor.
    fn show_context_menu(&self) {
        if let (Some(tray), Some(window)) = (&self.tray, &self.window) {
            match raw_hwnd(window) {
                Ok(hwnd) => tray.show_context_menu(hwnd),
                Err(e) => log::warn!("No window for the context menu: {e}"),
            }
        }
    }

    /// Show a cursor that tells what a press would do at `(cx, cy)`.
    fn update_cursor(&mut self, cx: i32, cy: i32) {
        let zone = self.kb_hit(cx, cy);
        self.apply_cursor(zone);
    }

    /// Show the cursor for a point in canvas coordinates (from `CursorMoved`).
    fn update_cursor_canvas(&mut self, px: f32, py: f32) {
        let zone = self.kb_hit_canvas(px, py);
        self.apply_cursor(zone);
    }

    fn apply_cursor(&mut self, zone: Option<KbZone>) {
        let icon = cursor_for_zone(zone, self.resizing.is_some());
        if icon != self.cursor_icon {
            self.cursor_icon = icon;
            if let Some(w) = &self.window {
                w.set_cursor(icon);
            }
        }
        self.set_grip_hot(zone == Some(KbZone::Resize) || self.resizing.is_some());
    }

    /// Light or dim the resize corner's glow, redrawing when it changes.
    fn set_grip_hot(&mut self, hot: bool) {
        if hot != self.grip_hot {
            self.grip_hot = hot;
            self.last_empty = false;
            self.request_redraw();
        }
    }

    /// Change the keyboard scale live, keeping the top-left corner in place.
    fn set_keyboard_scale(&mut self, scale: f32) {
        self.config.keyboard_scale = sanitize_keyboard_scale(scale);
        let (w, h) = canvas_size_for(&self.config);
        if (w, h) != (self.canvas_w, self.canvas_h) {
            self.canvas_w = w;
            self.canvas_h = h;
            self.recreate_surfaces();
        }
        self.last_empty = false;
        self.request_redraw();
    }

    /// Switch the keyboard's legends (Win | Mac | Real) and save the choice.
    fn set_keyboard_legends(&mut self, legends: KeyLegends) {
        if self.config.keyboard_legends == legends {
            return;
        }
        self.config.keyboard_legends = legends;
        self.last_empty = false;
        self.request_redraw();
        save_setting("the keyboard legends", |o| o.keyboard_legends = legends);
    }

    /// Save the keyboard scale chosen with the resize grip.
    fn persist_keyboard_scale(&mut self) {
        let (scale, placed) = (self.config.keyboard_scale, self.config.placed_size);
        save_setting("the keyboard scale", |o| {
            o.keyboard_scale = scale;
            o.placed_size = placed;
        });
    }

    /// The layout `"auto"` stands for right now (see
    /// [`crate::keyboard::auto_layout`]), or `None` when another layout is
    /// chosen. Until the HID++ reader knows whether an MX Keys Mini is there,
    /// the last answer stands.
    fn auto_layout_id(&self) -> Option<&'static str> {
        if self.config.keyboard_layout != crate::keyboard::AUTO_ID {
            return None;
        }
        let mx = crate::battery::mx_keys_mini().unwrap_or_else(|| {
            self.config.keyboard_auto_layout == crate::keyboard::mx_keys_mini().id
        });
        Some(crate::keyboard::auto_layout(mx, crate::hook::foreground_klid()).id)
    }

    /// Follow the keyboard `"auto"` stands for: redraw (and resize) when it
    /// changes, and save it so the next start shows it straight away.
    fn refresh_auto_layout(&mut self) {
        if self.config.display_mode != DisplayMode::Keyboard {
            return;
        }
        let Some(id) = self.auto_layout_id() else {
            return;
        };
        if self.config.keyboard_auto_layout == id {
            return;
        }
        log::info!("Automatic keyboard layout: {id}");
        self.config.keyboard_auto_layout = id.to_string();
        self.keyboard_shape_changed();
        if !self.repaired_reload {
            save_setting("the automatic keyboard layout", |o| {
                o.keyboard_auto_layout = id.to_string();
            });
        }
    }

    /// A numeric keypad key was pressed: from now on (with the keypad on
    /// "auto") the generic keyboard shows its keypad. Saved for next time.
    fn note_numpad_detected(&mut self) {
        log::info!("Numeric keypad detected");
        self.config.keyboard_numpad_detected = true;
        self.keyboard_shape_changed();
        save_setting("the numeric keypad detection", |o| {
            o.keyboard_numpad_detected = true;
        });
    }

    /// The keyboard drawn changed (another layout, keypad shown): forget lit
    /// keys and resize the window to it, keeping its top-left corner (or
    /// its place in the screen grid).
    fn keyboard_shape_changed(&mut self) {
        self.clear_active_keys();
        let (w, h) = canvas_size_for(&self.config);
        if (w, h) != (self.canvas_w, self.canvas_h) {
            self.canvas_w = w;
            self.canvas_h = h;
            // Stay centered in the grid cell, or inside the monitor (a window
            // under the mouse is left there).
            let held = self.dragging || self.resizing.is_some();
            if (1..=9).contains(&self.config.grid_cell) || !held {
                if let Ok(mons) = self.monitors() {
                    self.resolve_placement(&mons);
                }
            }
            self.recreate_surfaces();
        }
        self.last_empty = false;
        self.request_redraw();
    }

    /// Enter one-shot edit-position mode: cache the monitor layout for the live
    /// plate and make the window catch the mouse anywhere.
    fn enter_edit_mode(&mut self) {
        if self.edit_mode {
            return;
        }
        self.edit_mode = true;
        self.clear_active_keys(); // start the plate on a clean canvas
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
        self.set_click_through(self.effective_click_through());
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

    /// Decide whether the overlay is animating and when the event loop should
    /// next wake. Keycap animation math uses the drag-frozen clock when a drag
    /// is active, whereas wakeup deadlines always use `real_now` so a drag
    /// lasting longer than `FRAME` never schedules `WaitUntil` in the past.
    /// Follow what the keyboard reports over HID++: its fn lock (the padlock
    /// on esc; a toggle lights esc and fn for a moment and names the new mode
    /// in the banner) and the top-row keys
    /// Logi Options+ handles, which light like any other key.
    fn poll_keyboard_hidpp(&mut self) {
        use crate::keyboard::hidpp_key;
        let now = Instant::now();
        if self.fn_lock_flash_until.is_some_and(|t| now >= t) {
            self.fn_lock_flash_until = None;
            self.release_keyboard(hidpp_key(0), now);
            self.request_redraw();
        }
        let fn_lock = crate::battery::f_keys_standard();
        if fn_lock != self.fn_lock {
            // fn+esc toggled it (not the first reading): show the press and,
            // like Logi Options+, what the top row sends now.
            let mx =
                keyboard_view(&self.config).0.family == crate::keyboard::LayoutFamily::MxKeysMini;
            if self.fn_lock.is_some() && fn_lock.is_some() && !self.edit_mode && mx {
                let label = if fn_lock == Some(true) {
                    "F-Keys"
                } else {
                    "Media Keys"
                };
                log::debug!("fn lock toggled: {label}");
                let mods = Modifiers::default();
                self.press_keyboard(hidpp_key(0), None, label.to_string(), now, mods);
                self.fn_lock_flash_until = Some(now + FN_LOCK_FLASH);
            }
            self.fn_lock = fn_lock;
            self.last_empty = false;
            self.request_redraw();
        }
        let held = crate::battery::held_top_row();
        if held != self.hid_held {
            for col in 1..15u32 {
                let bit = 1 << col;
                match (self.hid_held & bit != 0, held & bit != 0) {
                    (false, true) if !self.edit_mode => {
                        let (key, text) = (hidpp_key(col), String::new());
                        self.press_keyboard(key, None, text, now, Modifiers::default());
                    }
                    (true, false) => {
                        self.release_keyboard(hidpp_key(col), now);
                    }
                    _ => {}
                }
            }
            self.hid_held = held;
            self.last_empty = false;
            self.request_redraw();
        }
    }

    fn compute_next_wake(&self, real_now: Instant) -> (bool, Instant) {
        let anim_now = self.drag_freeze_at.unwrap_or(real_now);
        let duration = Duration::from_millis(self.config.duration_ms);
        let fade_in = Duration::from_millis(self.config.fade_in_ms as u64);
        let fade_out = Duration::from_millis(self.config.fade_out_ms as u64);
        let mut animating = self.dragging;
        let mut next_wake: Option<Instant> = None;

        if self.config.display_mode == DisplayMode::Keyboard {
            for entry in self.kb_keys.values() {
                match entry.state {
                    KeyState::Held => {
                        next_wake = earliest(next_wake, entry.born + MAX_HELD);
                    }
                    KeyState::Released { at } => {
                        if anim_now < at + KEYBOARD_KEY_FADE {
                            animating = true;
                        }
                    }
                }
            }
            if self.config.keyboard_show_combo {
                for entry in &self.kb_combo {
                    match release_effective(entry, duration) {
                        None => next_wake = earliest(next_wake, entry.born + MAX_HELD),
                        Some(release) => {
                            if anim_now < release {
                                next_wake = earliest(next_wake, release);
                            } else if !self.config.keep_until_pushed
                                && anim_now < release + fade_out
                            {
                                animating = true;
                            }
                        }
                    }
                }
            }
        } else {
            for kc in &self.keycaps {
                if anim_now < kc.born + fade_in {
                    animating = true; // entrance fade-in
                }
                match release_effective(kc, duration) {
                    Some(release) => {
                        if anim_now < release {
                            next_wake = earliest(next_wake, release); // dwell -> fade
                        } else if !self.config.keep_until_pushed && anim_now < release + fade_out {
                            animating = true; // fading out
                        }
                    }
                    None => next_wake = earliest(next_wake, kc.born + MAX_HELD),
                }
            }
        }

        if animating {
            return (true, real_now + FRAME);
        }

        let poll_mouse = self.edit_mode || self.config.drag_enabled;
        if poll_mouse {
            next_wake = earliest(next_wake, real_now + POLL_IDLE);
        }
        // Wake periodically (even when fully idle) to re-check the monitor
        // layout and config.toml, so a disconnected monitor or a settings
        // edit is noticed without further input.
        next_wake = earliest(next_wake, self.last_monitor_check + MONITOR_POLL);
        next_wake = earliest(next_wake, self.last_config_check + CONFIG_POLL);
        if let Some(until) = self.battery_percent_until {
            next_wake = earliest(next_wake, until);
        }
        if let Some(until) = self.fn_lock_flash_until {
            next_wake = earliest(next_wake, until);
        }
        if self.rgb_animating() {
            let mut frame = self.last_rgb_frame + RGB_FRAME;
            if frame <= real_now {
                // Due now (`about_to_wait` draws it): wake for the next one.
                frame = real_now + RGB_FRAME;
            }
            next_wake = earliest(next_wake, frame);
        }
        (
            false,
            next_wake.expect("monitor/config polls always schedule a wake"),
        )
    }

    /// Whether `(cx, cy)` (virtual-desktop coords) falls on the drag handle.
    /// The handle is only visible while at least one keycap is on screen, so
    /// this returns `false` when the overlay is idle.
    fn cursor_on_handle(&self, cx: i32, cy: i32) -> bool {
        let Some((hx, hy, hw, hh)) = self.renderer.as_ref().and_then(|r| r.handle_rect()) else {
            return false;
        };
        let pad = 4;
        let (x, y) = self.pos();
        let abs_hx = x + hx as i32;
        let abs_hy = y + hy as i32;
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
            match Tray::build(
                showing,
                self.config.display_mode,
                self.config.keyboard_highlight,
                self.config.keyboard_rgb,
            ) {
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
            // winit re-applies the last `set_cursor` on every WM_SETCURSOR, so
            // update it right here instead of waiting for the poll.
            WindowEvent::CursorMoved { position, .. } => {
                self.update_cursor_canvas(position.x as f32, position.y as f32);
            }
            // A right click on the keyboard opens the tray menu.
            // (The window only receives it while it is not click-through.)
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                // SAFETY: always safe to call.
                let (cx, cy) = unsafe { window::cursor_pos() };
                // SAFETY: always safe to call.
                let left_down = unsafe { window::left_button_down() };
                let (x, y) = self.pos();
                let (px, py) = (cx - x, cy - y);
                let opens = self.opens_context_menu(state, left_down, px as f32, py as f32);
                log::debug!("right {state:?} at canvas ({px}, {py}): opens menu={opens}");
                if opens {
                    self.show_context_menu();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor_icon = CursorIcon::Default;
                if self.resizing.is_none() {
                    self.set_grip_hot(false);
                }
            }
            _ => {}
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, command: RenderCommand) {
        match command {
            RenderCommand::KeyDown {
                key_id,
                phys,
                text,
                timestamp,
                modifiers,
            } => {
                // While repositioning, swallow keystrokes so only the plate shows.
                if !self.edit_mode && self.press(key_id, phys, text, timestamp, modifiers) {
                    self.request_redraw();
                }
            }
            RenderCommand::KeyUp { key_id, timestamp } => {
                if !self.edit_mode && self.release(key_id, timestamp) {
                    self.request_redraw();
                }
            }
            // `about_to_wait` runs next and reads what changed.
            RenderCommand::Wake => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let pruned = self.prune(self.effective_now());

        // Keep the tracked Caps Lock state honest (it drives the LED and the
        // letter case of labels) by checking it against Windows every second.
        // The same for Num and Scroll Lock, and follow the keyboard "auto"
        // stands for when only the Windows language changed (no key typed).
        if self.last_caps_resync.elapsed() >= CAPS_RESYNC_EVERY {
            self.last_caps_resync = Instant::now();
            crate::hook::resync_locks();
            self.refresh_auto_layout();
        }

        // Mirror the Caps Lock LED. A toggle arrives with a key event, which
        // wakes the loop, and a resync lands within a poll, so checking here
        // is enough.
        // Keyboard battery: the reader thread starts with Keyboard Mode and
        // publishes changes; redraw when it moves.
        if self.config.display_mode == DisplayMode::Keyboard {
            crate::battery::ensure_started();
            let battery = crate::battery::current();
            let channel = crate::battery::current_channel();
            if battery != self.battery || channel != self.channel {
                self.battery = battery;
                self.channel = channel;
                self.last_empty = false;
                self.request_redraw();
            }
            // An MX Keys Mini found (or another keyboard) changes "auto".
            let mx = crate::battery::mx_keys_mini();
            if mx != self.mx_seen {
                self.mx_seen = mx;
                self.refresh_auto_layout();
            }
            self.poll_keyboard_hidpp();
        }

        if self.config.display_mode == DisplayMode::Keyboard {
            let caps = crate::hook::caps_lock_on();
            if caps != self.caps_on {
                log::debug!("caps lock led: {caps}");
                self.caps_on = caps;
                self.request_redraw();
            }
            let (num, scroll) = (crate::hook::num_lock_on(), crate::hook::scroll_lock_on());
            if (num, scroll) != (self.num_on, self.scroll_on) {
                self.num_on = num;
                self.scroll_on = scroll;
                self.request_redraw();
            }
        }

        // Hide the battery percentage once its time is up.
        if self
            .battery_percent_until
            .is_some_and(|t| Instant::now() >= t)
        {
            self.battery_percent_until = None;
            self.last_empty = false;
            self.request_redraw();
        }

        // React to tray menu clicks (Quit / pause toggle).
        self.poll_tray(event_loop);
        if let Some(Ok(hwnd)) = self.window.as_ref().map(raw_hwnd) {
            tray::restore_focus_after_menu(hwnd);
        }

        // React to global hotkeys (pause toggle / clear overlay).
        self.poll_hotkeys();

        // Notice monitors being (un)plugged and re-place the overlay if needed.
        self.poll_monitors();

        // Pick up settings-window edits to config.toml and apply them live.
        self.poll_config();

        // Drive dragging by polling the mouse (reliable regardless of focus).
        // Active when drag is enabled (any mode), and always in edit mode.
        let poll_mouse = self.edit_mode || self.config.drag_enabled;
        if tray::take_context_menu_closed() {
            // SAFETY: both queries are always safe.
            let (down, (cx, cy)) = unsafe { (window::left_button_down(), window::cursor_pos()) };
            self.after_context_menu(down, cx, cy);
        }
        if poll_mouse {
            self.poll_drag();
        } else {
            self.prev_left_down = false;
        }
        if self.quit_requested {
            log::info!("Keyboard: cerrar (X)");
            event_loop.exit();
            return;
        }
        // Escape leaves edit mode (when not mid-drag) without repositioning.
        if self.edit_mode && !self.dragging && unsafe { window::escape_down() } {
            self.exit_edit_mode();
        }

        // Schedule wakeups against the real clock (`Instant::now()`) while
        // keeping keycap animations on the drag-frozen clock, so a drag longer
        // than `FRAME` doesn't spin the event loop at 100% CPU.
        let real_now = Instant::now();
        let (animating, wake_at) = self.compute_next_wake(real_now);

        let is_idle = match self.config.display_mode {
            DisplayMode::Keys => self.keycaps.is_empty(),
            DisplayMode::Keyboard => self.kb_keys.is_empty() && self.kb_combo.is_empty(),
        };

        // Present a single final frame whenever a fade completes (`pruned`) or
        // the overlay transitions to idle, then stop redrawing completely.
        if !self.edit_mode && (pruned || (!animating && is_idle && !self.last_empty)) {
            self.request_redraw();
        }

        // While dragging, poll_drag already requested any needed redraw.
        let (frame_due, wake_at) = if animating && !self.dragging {
            pace_frame(real_now, self.last_frame, wake_at)
        } else {
            (false, wake_at)
        };
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake_at));
        let rgb_due = self.rgb_animating() && real_now >= self.last_rgb_frame + RGB_FRAME;
        if frame_due || rgb_due {
            self.request_redraw();
        }
    }
}

/// Whether an animation frame is due at `now`, and when to wake next. A redraw
/// makes the event loop run again at once, so asking for the next one before
/// [`FRAME`] has passed would redraw nonstop.
fn pace_frame(now: Instant, last_frame: Instant, wake_at: Instant) -> (bool, Instant) {
    let next = last_frame + FRAME;
    if now >= next {
        (true, wake_at)
    } else {
        (false, next)
    }
}

/// Rename the modifiers of a combination label (`"Ctrl+Alt+T"`) to the Mac
/// legends printed on the same physical keys: the key that sends Alt is
/// `command`, the one that sends Win is `option`. Other text is unchanged.
fn mac_combo_text(text: &str) -> String {
    const NAMES: [(&str, &str); 3] = [("Ctrl", "Control"), ("Alt", "Command"), ("Win", "Option")];
    let mut out = String::with_capacity(text.len() + 8);
    let mut rest = text;
    'prefixes: loop {
        for (from, to) in NAMES {
            if let Some(after) = rest.strip_prefix(from) {
                if after.is_empty() {
                    out.push_str(to);
                    return out;
                }
                if let Some(after) = after.strip_prefix('+') {
                    out.push_str(to);
                    out.push('+');
                    rest = after;
                    continue 'prefixes;
                }
            }
        }
        if let Some(after) = rest.strip_prefix("Shift+") {
            out.push_str("Shift+");
            rest = after;
            continue;
        }
        break;
    }
    out.push_str(rest);
    out
}

/// Interactive parts of the keyboard in [`DisplayMode::Keyboard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KbZone {
    /// Top bar or chassis: press to move.
    Body,
    /// Bottom-right grip: press to resize.
    Resize,
    /// Dash on the top bar: click to fold or unfold.
    Minimize,
    /// Option of the Win | Mac | Real selector: click to pick those legends.
    Legends(KeyLegends),
    /// X on the top bar: click to close KeyCast.
    Close,
    /// Battery icon on the top bar: click to show or hide its percentage.
    Battery,
}

/// Cursor that tells what a press on `zone` would do; a resize in progress
/// keeps the resize cursor wherever the pointer is.
fn cursor_for_zone(zone: Option<KbZone>, resizing: bool) -> CursorIcon {
    if resizing {
        return CursorIcon::NwseResize;
    }
    match zone {
        Some(KbZone::Resize) => CursorIcon::NwseResize,
        Some(KbZone::Minimize | KbZone::Legends(_) | KbZone::Close | KbZone::Battery) => {
            CursorIcon::Pointer
        }
        Some(KbZone::Body) => CursorIcon::Move,
        None => CursorIcon::Default,
    }
}

#[cfg(test)]
mod cursor_for_zone_tests {
    use super::*;

    #[test]
    fn zones_map_to_cursors() {
        assert_eq!(
            cursor_for_zone(Some(KbZone::Close), false),
            CursorIcon::Pointer
        );
        assert_eq!(
            cursor_for_zone(Some(KbZone::Battery), false),
            CursorIcon::Pointer
        );
        assert_eq!(cursor_for_zone(Some(KbZone::Body), false), CursorIcon::Move);
        assert_eq!(
            cursor_for_zone(Some(KbZone::Resize), false),
            CursorIcon::NwseResize
        );
        assert_eq!(cursor_for_zone(None, false), CursorIcon::Default);
        assert_eq!(cursor_for_zone(None, true), CursorIcon::NwseResize);
    }
}

/// How long a click on the battery keeps its percentage visible.
const BATTERY_PERCENT_SHOW: Duration = Duration::from_secs(5);

/// How long esc and fn stay lit when fn+esc toggles the fn lock.
const FN_LOCK_FLASH: Duration = Duration::from_millis(250);

/// Key under which the `fn` key is lit alongside `key_id` (see
/// [`crate::keyboard::implies_fn`]), released with it.
fn fn_companion(key_id: KeyId) -> KeyId {
    (key_id.0 | 0x8000_0000, key_id.1)
}

/// Toggle a timed display: if it is showing at `now`, hide it (`None`);
/// otherwise show it until `now + dur`.
fn toggle_until(current: Option<Instant>, now: Instant, dur: Duration) -> Option<Instant> {
    match current {
        Some(t) if now < t => None,
        _ => Some(now + dur),
    }
}

#[cfg(test)]
mod toggle_until_tests {
    use super::*;

    #[test]
    fn toggles_and_expires() {
        let now = Instant::now();
        let d = Duration::from_secs(5);
        let on = toggle_until(None, now, d);
        assert_eq!(on, Some(now + d));
        assert_eq!(toggle_until(on, now + Duration::from_secs(1), d), None);
        let later = now + Duration::from_secs(6);
        assert_eq!(toggle_until(on, later, d), Some(later + d));
    }
}

/// Scale that makes the keyboard follow the cursor while resizing: the
/// distance from the left edge grows in proportion to the scale. Rounded to
/// 0.01 and clamped to the allowed range.
fn resize_scale(start_scale: f32, start_dx: i32, dx: i32) -> f32 {
    let raw = start_scale * dx.max(1) as f32 / start_dx.max(1) as f32;
    sanitize_keyboard_scale((raw * 100.0).round() / 100.0)
}

/// A drag starts only on the left button's up→down transition while the cursor
/// is over a valid zone (`in_zone` is evaluated lazily, only on that edge).
fn drag_should_start(prev_down: bool, down: bool, in_zone: impl FnOnce() -> bool) -> bool {
    !prev_down && down && in_zone()
}

#[cfg(test)]
mod drag_transition_tests {
    use super::drag_should_start;

    #[test]
    fn mac_combo_text_renames_modifier_prefixes_only() {
        use super::mac_combo_text;
        assert_eq!(mac_combo_text("Ctrl+Shift+T"), "Control+Shift+T");
        assert_eq!(mac_combo_text("Alt+Tab"), "Command+Tab");
        assert_eq!(mac_combo_text("Win+Shift+S"), "Option+Shift+S");
        assert_eq!(mac_combo_text("Ctrl+Alt+Del"), "Control+Command+Del");
        assert_eq!(mac_combo_text("Ctrl++"), "Control++");
        assert_eq!(mac_combo_text("Alt"), "Command");
        assert_eq!(mac_combo_text("a"), "a");
        assert_eq!(mac_combo_text("Altitude"), "Altitude");
        assert_eq!(mac_combo_text("Shift+Ctrl+A"), "Shift+Control+A");
    }

    #[test]
    fn resize_scale_follows_cursor_and_clamps() {
        use super::resize_scale;
        assert!((resize_scale(1.0, 400, 600) - 1.5).abs() < 1e-6);
        assert!((resize_scale(1.0, 400, 200) - 0.5).abs() < 1e-6);
        assert!((resize_scale(1.0, 400, 1200) - 3.0).abs() < 1e-6);
        assert!((resize_scale(1.0, 400, 4000) - 4.0).abs() < 1e-6);
        assert!((resize_scale(1.0, 400, 10) - 0.5).abs() < 1e-6);
        assert!((resize_scale(1.2, 0, 0) - 1.2).abs() < 1e-6);
    }

    #[test]
    fn starts_only_on_press_edge_inside_zone() {
        assert!(drag_should_start(false, true, || true));
        assert!(!drag_should_start(true, true, || true)); // held from elsewhere
        assert!(!drag_should_start(false, true, || false)); // outside zone
        assert!(!drag_should_start(false, false, || true));
        assert!(!drag_should_start(true, false, || true));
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

/// Opacity of an entry of the banner above the on-screen keyboard.
fn kb_combo_opacity(
    entry: &Keycap,
    now: Instant,
    duration: Duration,
    fade_out: Duration,
    keep_until_pushed: bool,
) -> f32 {
    match release_effective(entry, duration) {
        Some(release) if now >= release && !keep_until_pushed => {
            1.0 - linear_progress(release, now, fade_out)
        }
        _ => 1.0,
    }
}

/// The visible banner entries as `(label, opacity)`, oldest first.
fn banner_labels(
    entries: &VecDeque<Keycap>,
    config: &OverlayConfig,
    now: Instant,
) -> Vec<(String, f32)> {
    let duration = Duration::from_millis(config.duration_ms);
    let fade_out = Duration::from_millis(config.fade_out_ms as u64);
    entries
        .iter()
        .filter_map(|entry| {
            let opacity =
                kb_combo_opacity(entry, now, duration, fade_out, config.keep_until_pushed);
            // In Mac legends the banner names modifiers as the Mac legends on
            // the same physical keys do.
            let mut text = if config.keyboard_legends == KeyLegends::Mac {
                mac_combo_text(&entry.text)
            } else {
                entry.text.clone()
            };
            if entry.repeats > 1 {
                text = format!("{text}  \u{00d7}{}", entry.repeats);
            }
            (opacity > 0.0).then_some((text, opacity))
        })
        .collect()
}

/// Text for the edit-position plate: the overlay's live top-left position plus
/// the short name of the monitor its center sits on (or an em-dash if unknown).
fn edit_plate_text(
    x: i32,
    y: i32,
    canvas_w: u32,
    canvas_h: u32,
    monitors: &[monitors::Monitor],
) -> String {
    let cx = x + canvas_w as i32 / 2;
    let cy = y + canvas_h as i32 / 2;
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

    const KEY_A: KeyId = (0x41, 0);
    const KEY_B: KeyId = (0x42, 0);
    const KEY_CTRL: KeyId = (0x11, 0);
    const KEY_S: KeyId = (0x41 + 18, 0);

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
            Arc::new(LabelOptions::new(
                crate::config::LabelMode::Result,
                false,
                DisplayMode::Keys,
            )),
            Telemetry::from_config(&crate::config::TelemetryConfig::default(), PathBuf::new()),
        )
    }

    /// An app in Keyboard Mode whose banner keeps `max` entries.
    fn banner_app(max: usize) -> OverlayApp {
        let mut app = app();
        app.config.display_mode = DisplayMode::Keyboard;
        app.config.keyboard_max_keys = max;
        // Maps keys by virtual key, so the test presses light them.
        app.config.keyboard_layout = "compact-us".into();
        app
    }

    fn texts(app: &OverlayApp, now: Instant) -> Vec<String> {
        banner_labels(&app.kb_combo, &app.config, now)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    fn tap(app: &mut OverlayApp, key: KeyId, text: &str, at: Instant) {
        app.press(key, None, text.into(), at, no_mods());
        app.release(key, at + Duration::from_millis(20));
    }

    #[test]
    fn keyboard_banner_of_one_keeps_only_the_latest_and_waits_for_all_keys() {
        let mut app = banner_app(1);
        let t = Instant::now();
        tap(&mut app, KEY_A, "a", t);
        tap(&mut app, KEY_A, "a", t + Duration::from_millis(100));
        assert_eq!(texts(&app, t + Duration::from_millis(130)), ["a"]);
        // Held while any key of the keyboard is.
        app.press((0x42, 0), None, "b".into(), t, no_mods());
        app.press((0x43, 0), None, "c".into(), t, no_mods());
        app.release((0x43, 0), t + Duration::from_millis(10));
        assert_eq!(texts(&app, t), ["c"]);
        assert!(matches!(app.kb_combo[0].state, KeyState::Held));
        app.release((0x42, 0), t + Duration::from_millis(20));
        assert!(matches!(app.kb_combo[0].state, KeyState::Released { .. }));
    }

    #[test]
    fn keyboard_banner_keeps_the_last_n_oldest_first_and_goes_idle() {
        let mut app = banner_app(3);
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        for (i, text) in ["a", "b", "c", "d"].into_iter().enumerate() {
            tap(&mut app, (0x41 + i as u32, 0), text, ms(100 * i as u64));
        }
        assert_eq!(texts(&app, ms(400)), ["b", "c", "d"]);

        // Each entry expires on its own clock: duration_ms 1500 + fade 350.
        assert!(app.prune(ms(100 + 1500 + 350 + 5)));
        assert_eq!(texts(&app, ms(1960)), ["c", "d"]);
        assert!(app.prune(ms(3000)));
        assert!(app.kb_combo.is_empty());
        let (animating, _) = app.compute_next_wake(ms(3000));
        assert!(!animating);
    }

    #[test]
    fn keyboard_banner_counts_taps_grows_chords_and_ignores_repeat() {
        let mut app = banner_app(5);
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        tap(&mut app, KEY_A, "a", t);
        tap(&mut app, KEY_A, "a", ms(100));
        assert_eq!(texts(&app, ms(150)), ["a  \u{00d7}2"]);
        // Past the tap window it is a new entry.
        tap(&mut app, KEY_A, "a", ms(100 + 20 + 500));
        assert_eq!(texts(&app, ms(650)).len(), 2);

        // Auto-repeat of a held key, mapped or not on the keyboard.
        for key in [(0x42, 0), (0xFF, 0x10)] {
            app.press(key, None, "held".into(), ms(700), no_mods());
            app.press(key, None, "held".into(), ms(730), no_mods());
        }
        assert_eq!(texts(&app, ms(740)).len(), 4);

        app.clear_active_keys();
        app.config.coalesce_modifiers = true;
        app.config.show_modifiers_alone = true;
        app.config.keyboard_legends = KeyLegends::Mac;
        let ctrl_key = (
            u32::from(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LCONTROL),
            0,
        );
        app.press(ctrl_key, None, "Ctrl".into(), t, ctrl());
        app.press((0x54, 0), None, "Ctrl+T".into(), ms(50), ctrl());
        assert_eq!(texts(&app, ms(60)), ["Control+T"]);
        // Its own key releases it, even with Ctrl still down.
        app.release((0x54, 0), ms(80));
        assert!(matches!(app.kb_combo[0].state, KeyState::Released { .. }));
    }

    #[test]
    fn press_that_closes_the_menu_can_drag_but_not_push_buttons() {
        let mut app = app();
        app.config.display_mode = DisplayMode::Keyboard;
        app.config.drag_enabled = true;
        let (layout, numpad) = keyboard_view(&app.config);
        let m = KeyboardMetrics::new(
            layout,
            numpad,
            app.config.keyboard_scale,
            app.config.keyboard_show_combo,
        );
        let (ox, oy) = (app.config.x, app.config.y);
        let at = |x: f32, y: f32| (ox + x as i32, oy + y as i32);
        let body = at(
            m.chassis_x + m.chassis_w * 0.5,
            m.chassis_y + m.chassis_h * 0.5,
        );
        let (x, y, w, h) = m.close_rect();
        let close = at(x + w * 0.5, y + h * 0.5);

        // Closed by Esc or by choosing an item: the button is up.
        app.after_context_menu(false, body.0, body.1);
        assert!(!app.dragging);
        app.after_context_menu(true, close.0, close.1);
        assert!(!app.dragging && !app.quit_requested && app.prev_left_down);
        app.after_context_menu(true, ox - 50, oy - 50);
        assert!(!app.dragging);
        app.after_context_menu(true, body.0, body.1);
        assert!(app.dragging && app.drag_freeze_at.is_some());
    }

    #[test]
    fn right_click_menu_opens_anywhere_on_the_visible_keyboard() {
        let mut app = app();
        app.config.display_mode = DisplayMode::Keyboard;
        let (layout, numpad) = keyboard_view(&app.config);
        let m = KeyboardMetrics::new(
            layout,
            numpad,
            app.config.keyboard_scale,
            app.config.keyboard_show_combo,
        );
        let center = |(x, y, w, h): (f32, f32, f32, f32)| (x + w * 0.5, y + h * 0.5);
        let (rx, ry, rw, _) = m.ridge_rect();
        let bar = (rx + rw * 0.5, ry + m.top_ridge_h * 0.5);
        let on_bar = [
            bar,
            center(m.close_rect()),
            center(m.minimize_rect()),
            center(m.legend_option_rects()[0]),
        ];
        let keys = (
            m.chassis_x + m.chassis_w * 0.5,
            m.chassis_y + m.chassis_h * 0.5,
        );
        let opens = |app: &OverlayApp, (x, y): (f32, f32)| {
            app.opens_context_menu(ElementState::Released, true, x, y)
        };

        for p in on_bar {
            assert!(opens(&app, p), "{p:?}");
            assert!(!app.opens_context_menu(ElementState::Pressed, false, p.0, p.1));
        }
        // Issue #3: the frame and the keys count too, not just the bar.
        assert!(opens(&app, keys));
        assert!(opens(&app, (bar.0, m.chassis_y + 1.0)));
        assert!(opens(&app, (m.chassis_x + 2.0, m.chassis_y + 2.0)));
        // Above the bar is see-through.
        assert!(!opens(&app, (bar.0, ry - 2.0)));

        // Folded to the top bar.
        app.kb_minimized = true;
        assert!(opens(&app, bar));
        assert!(!opens(&app, keys));
        app.kb_minimized = false;

        app.dragging = true;
        assert!(!opens(&app, bar));
        // The left button is up: the drag is over, whatever the state says.
        let p = bar;
        assert!(app.opens_context_menu(ElementState::Released, false, p.0, p.1));
        app.dragging = false;

        // Click-through (drag disabled) unless editing the position.
        app.config.drag_enabled = false;
        assert!(!opens(&app, bar));
        app.edit_mode = true;
        assert!(opens(&app, bar));
        app.edit_mode = false;
        app.config.drag_enabled = true;

        app.config.display_mode = DisplayMode::Keys;
        assert!(!opens(&app, bar));
    }

    #[test]
    fn drag_wake_uses_real_clock_not_frozen_clock() {
        let mut app = app();
        let drag_start = Instant::now();
        app.dragging = true;
        app.drag_freeze_at = Some(drag_start);

        // After 500ms of dragging, `drag_freeze_at + FRAME` is far in the past;
        // the next wake must be scheduled from `real_now` instead.
        let real_now = drag_start + Duration::from_millis(500);
        let (animating, wake_at) = app.compute_next_wake(real_now);
        assert!(animating);
        assert_eq!(wake_at, real_now + FRAME);
        assert!(wake_at > real_now);
    }

    /// A generic keyboard app; `key` presses one by virtual key.
    fn generic_app(layout: &str) -> OverlayApp {
        let mut app = banner_app(1);
        app.config.keyboard_layout = layout.into();
        app
    }

    fn hold(app: &mut OverlayApp, vk: u16, scan: u16, mods: Modifiers, at: Instant) {
        let phys = (scan != 0).then(|| crate::keyboard::sc(scan));
        app.press((u32::from(vk), 0), phys, String::new(), at, mods);
    }

    #[test]
    fn letters_are_uppercase_while_shift_xor_caps_and_never_stick() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let t = Instant::now();
        let up = |n| t + Duration::from_millis(n);
        for layout in ["generic-us", "generic-es-la", "generic-es"] {
            for (shift, scan) in [(VK_LSHIFT, 0x2A), (VK_RSHIFT, 0x36)] {
                let mut app = generic_app(layout);
                for caps in [false, true] {
                    app.caps_on = caps;
                    assert_eq!(app.uppercase(), caps, "{layout}");
                    hold(&mut app, shift, scan, no_mods(), t);
                    assert_eq!(app.uppercase(), !caps, "{layout}");
                    app.release((u32::from(shift), 0), up(10));
                    assert_eq!(app.uppercase(), caps, "{layout}");
                }
                app.caps_on = false;
                // A missed release, a cleared overlay.
                hold(&mut app, shift, scan, no_mods(), up(20));
                app.prune(up(20) + MAX_HELD);
                assert!(!app.uppercase());
                hold(&mut app, shift, scan, no_mods(), up(30) + MAX_HELD);
                app.clear_active_keys();
                assert!(!app.uppercase());
            }
        }
    }

    #[test]
    fn a_key_keeps_how_it_was_typed_until_its_fade_ends() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut app = generic_app("generic-es");
        let shift = Modifiers {
            shift: true,
            ..no_mods()
        };
        let ctrl_alt = Modifiers {
            ctrl: true,
            alt: true,
            ..no_mods()
        };
        let typed_of = |app: &OverlayApp, vk: u16| app.kb_keys[&(u32::from(vk), 0)].typed;

        hold(&mut app, VK_LSHIFT, 0x2A, no_mods(), t);
        hold(&mut app, b'2'.into(), 0x03, shift, t);
        app.release((u32::from(VK_LSHIFT), 0), ms(10));
        // Auto-repeat without Shift changes nothing.
        hold(&mut app, b'2'.into(), 0x03, no_mods(), ms(15));
        app.release((u32::from(b'2'), 0), ms(20));
        let two = app.kb_keys[&(u32::from(b'2'), 0)].key_index;
        let lit = app.lit_keys(ms(40));
        assert!(lit.iter().any(|l| l.index == two && l.typed.shift));

        // Ctrl+Alt is AltGr only with the right Alt itself held.
        hold(&mut app, b'E'.into(), 0x12, ctrl_alt, ms(50));
        assert!(!typed_of(&app, b'E'.into()).altgr);
        hold(&mut app, VK_RMENU, 0, ctrl_alt, ms(60));
        hold(&mut app, b'3'.into(), 0x04, ctrl_alt, ms(60));
        assert!(typed_of(&app, b'3'.into()).altgr);

        // The top row: the F-key itself or its special function.
        let mut app = banner_app(1);
        hold(&mut app, VK_F10, 0, no_mods(), t);
        assert!(typed_of(&app, VK_F10).plain);
        hold(&mut app, VK_MEDIA_PLAY_PAUSE, 0, no_mods(), ms(5));
        assert!(!typed_of(&app, VK_MEDIA_PLAY_PAUSE).plain);
        // Both light one key: the newest press wins.
        let play = app.kb_keys[&(u32::from(VK_F10), 0)].key_index;
        let lit = app.lit_keys(ms(10));
        assert!(!lit.iter().find(|l| l.index == play).unwrap().typed.plain);
    }

    fn no_mods() -> Modifiers {
        Modifiers::default()
    }

    fn ctrl() -> Modifiers {
        Modifiers {
            ctrl: true,
            ..Default::default()
        }
    }

    #[test]
    fn consecutive_taps_coalesce_into_counter() {
        let mut app = app();
        let t = Instant::now();
        app.press(KEY_A, None, "a".into(), t, no_mods());
        app.release(KEY_A, t);
        app.press(KEY_A, None, "a".into(), t, no_mods()); // same key again, within the tap window

        assert_eq!(app.keycaps.len(), 1);
        assert_eq!(app.keycaps.back().unwrap().repeats, 2);
    }

    #[test]
    fn a_different_key_resets_the_counter() {
        let mut app = app();
        let t = Instant::now();
        app.press(KEY_A, None, "a".into(), t, no_mods());
        app.release(KEY_A, t);
        app.press(KEY_B, None, "b".into(), t, no_mods()); // another key in between
        app.release(KEY_B, t);
        app.press(KEY_A, None, "a".into(), t, no_mods()); // back to A must NOT continue A's count

        let last = app.keycaps.back().unwrap();
        assert_eq!(last.key_id, KEY_A);
        assert_eq!(
            last.repeats, 1,
            "counter must reset once a different key is pressed"
        );
    }

    #[test]
    fn autorepeat_while_held_does_not_stack() {
        let mut app = app();
        let t = Instant::now();
        app.press(KEY_A, None, "a".into(), t, no_mods());
        app.press(KEY_A, None, "a".into(), t, no_mods()); // OS auto-repeat while still held

        assert_eq!(app.keycaps.len(), 1);
        assert_eq!(app.keycaps.back().unwrap().repeats, 1);
    }

    #[test]
    fn vk_ff_keys_with_different_scancodes_do_not_collide() {
        let mut app = app();
        let t = Instant::now();
        let fn_key = crate::events::key_id(0xFF, 0);
        let mic_key = crate::events::key_id(0xFF, 0x63);

        // Hold Fn and press Mic: both must appear as distinct keycaps.
        app.press(fn_key, None, "Fn".into(), t, no_mods());
        app.press(mic_key, None, "Mic".into(), t, no_mods());
        assert_eq!(app.keycaps.len(), 2);
        assert_eq!(app.keycaps[0].text, "Fn");
        assert_eq!(app.keycaps[1].text, "Mic");

        // Releasing Mic must only release Mic and leave Fn held.
        app.release(mic_key, t);
        assert!(matches!(app.keycaps[0].state, KeyState::Held));
        assert!(matches!(app.keycaps[1].state, KeyState::Released { .. }));

        // Releasing Fn then releases Fn.
        app.release(fn_key, t);
        assert!(matches!(app.keycaps[0].state, KeyState::Released { .. }));
    }

    #[test]
    fn vk_ff_release_with_zero_scan_falls_back_to_held_ff() {
        let mut app = app();
        let t = Instant::now();
        let mic_key = crate::events::key_id(0xFF, 0x63);

        app.press(mic_key, None, "Mic".into(), t, no_mods());
        // If a driver sends KeyUp (0xFF, 0) while only Mic is held, release Mic.
        app.release((0xFF, 0), t);
        assert!(matches!(app.keycaps[0].state, KeyState::Released { .. }));
    }

    #[test]
    fn coalesce_modifiers_replaces_chord_in_progress() {
        let mut app = app();
        app.config.coalesce_modifiers = true;
        let t = Instant::now();
        // Press Ctrl (shows as a held keycap because Modifiers state at the
        // time of the press contains ctrl).
        app.press(KEY_CTRL, None, "Ctrl".into(), t, ctrl());
        // Now press 'S' while Ctrl is still held. With coalesce on, the Ctrl
        // keycap should be replaced by "Ctrl+S" instead of a new keycap added.
        app.press(KEY_S, None, "Ctrl+S".into(), t, ctrl());
        assert_eq!(app.keycaps.len(), 1);
        assert_eq!(app.keycaps.back().unwrap().text, "Ctrl+S");
    }

    #[test]
    fn coalesce_modifiers_off_keeps_stacking() {
        let mut app = app();
        app.config.coalesce_modifiers = false;
        let t = Instant::now();
        app.press(KEY_CTRL, None, "Ctrl".into(), t, ctrl());
        app.press(KEY_S, None, "Ctrl+S".into(), t, ctrl());
        assert_eq!(app.keycaps.len(), 2, "default behavior must keep stacking");
    }

    /// A keyboard without keypad at `(x, y)` on a 3840x2160 monitor, placed
    /// at that size.
    fn placed_app(x: i32, y: i32) -> OverlayApp {
        let mut app = generic_app("generic-us");
        app.fake_monitors = vec![monitors::Monitor {
            id: r"\\.\DISPLAY1".into(),
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
            is_primary: true,
        }];
        app.config.keyboard_numpad = crate::config::NumpadMode::Hide;
        (app.canvas_w, app.canvas_h) = canvas_size_for(&app.config);
        (app.config.x, app.config.y) = (x, y);
        app.saved_pos = (x, y);
        app.config.placed_size = [app.canvas_w, app.canvas_h];
        app
    }

    fn with_numpad(app: &OverlayApp, shown: bool) -> OverlayConfig {
        let mut new = app.config.clone();
        new.keyboard_numpad = if shown {
            crate::config::NumpadMode::Show
        } else {
            crate::config::NumpadMode::Hide
        };
        new
    }

    #[test]
    fn a_grown_keyboard_is_shifted_into_view_and_returns_when_it_shrinks() {
        let x = 3840 - canvas_size_for(&placed_app(0, 0).config).0 as i32;
        let mut app = placed_app(x, 100);
        app.apply_config(with_numpad(&app, true));
        let shown = 3840 - app.canvas_w as i32;
        assert!(shown < x);
        assert_eq!(app.pos(), (shown, 100));
        assert_eq!((app.config.x, app.config.y), (x, 100), "own position kept");
        // Hit-testing follows what is shown.
        let m = app.canvas_w as i32 / 2;
        let y = 100 + app.canvas_h as i32 / 2;
        assert_eq!(
            app.kb_hit(shown + m, y),
            app.kb_hit_canvas(m as f32, (y - 100) as f32)
        );
        // Reapplying the same settings keeps it there.
        app.apply_config(app.config.clone());
        assert_eq!(app.pos(), (shown, 100));

        app.apply_config(with_numpad(&app, false));
        assert_eq!(app.pos(), (x, 100));
    }

    #[test]
    fn a_keyboard_left_partly_off_screen_stays_until_it_grows() {
        let mut app = placed_app(3500, 2000);
        let mons = app.monitors().unwrap();
        app.resolve_placement(&mons);
        app.apply_config(app.config.clone());
        assert_eq!(app.pos(), (3500, 2000));
        app.apply_config(with_numpad(&app, true));
        assert_eq!(app.pos(), (3840 - app.canvas_w as i32, 2000));
    }

    #[test]
    fn a_saved_position_that_no_longer_fits_is_shifted_at_start() {
        let mut app = placed_app(2900, 100);
        // Placed without the keypad, started with it.
        app.config = with_numpad(&app, true);
        (app.canvas_w, app.canvas_h) = canvas_size_for(&app.config);
        let mons = app.monitors().unwrap();
        app.resolve_placement(&mons);
        assert_eq!(app.pos(), (3840 - app.canvas_w as i32, 100));
        assert_eq!(app.config.x, 2900);
    }

    #[test]
    fn a_click_keeps_the_own_position_and_a_drag_replaces_it() {
        let mut app = placed_app(2900, 100);
        app.apply_config(with_numpad(&app, true));
        let (sx, sy) = app.pos();
        app.begin_drag(sx + 10, sy + 10);
        app.drag_to(sx + 10, sy + 10);
        app.end_drag();
        assert_eq!((app.config.x, app.pos()), (2900, (sx, sy)));

        app.begin_drag(sx + 10, sy + 10);
        app.drag_to(sx + 510, sy + 30);
        app.end_drag();
        assert_eq!(app.pos(), (sx + 500, sy + 20), "left as dropped");
        assert_eq!((app.config.x, app.config.y), app.pos());
        assert_eq!(app.saved_pos, app.pos());
        assert_eq!(app.config.placed_size, [app.canvas_w, app.canvas_h]);
    }

    #[test]
    fn a_drag_counts_by_its_net_movement() {
        let mut app = placed_app(2900, 100);
        app.apply_config(with_numpad(&app, true));
        let (sx, sy) = app.pos();
        let placed = app.config.placed_size;
        SAVES.with(|s| s.borrow_mut().clear());
        app.begin_drag(sx + 10, sy + 10);
        app.drag_to(sx + 14, sy + 12);
        app.drag_to(sx + 10, sy + 10);
        app.end_drag();
        assert_eq!(
            (app.config.x, app.config.y, app.pos()),
            (2900, 100, (sx, sy))
        );
        assert_eq!(app.config.placed_size, placed);
        SAVES.with(|s| assert!(s.borrow().is_empty()));

        // Dropped exactly on the old own position: still a move.
        app.begin_drag(sx + 10, sy + 10);
        app.drag_to(2910, 110);
        app.end_drag();
        assert_eq!((app.config.x, app.pos()), (2900, (2900, 100)));
        assert_eq!(app.config.placed_size, [app.canvas_w, app.canvas_h]);
        SAVES.with(|s| assert_eq!(*s.borrow(), ["the position"]));
    }

    #[test]
    fn a_reload_with_an_invalid_position_keeps_it_and_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("keycast_badpos_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let mut app = placed_app(640, 480);
        app.config.keyboard_layout = crate::keyboard::AUTO_ID.into();
        std::fs::write(
            &path,
            "[overlay]\nx = \"640\"\ny = false\ndisplay_mode = \"keyboard\"\n",
        )
        .unwrap();
        SAVES.with(|s| s.borrow_mut().clear());
        app.reload_config(&path);
        assert_eq!(
            (app.config.x, app.config.y, app.pos()),
            (640, 480, (640, 480))
        );
        SAVES.with(|s| assert!(s.borrow().is_empty(), "{:?}", s.borrow()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_corner_resize_never_shifts_the_keyboard() {
        let mut app = placed_app(2600, 100);
        app.resizing = Some((1.0, 100));
        app.set_keyboard_scale(2.0);
        assert_eq!(app.pos(), (2600, 100));
        app.resizing = None;
        app.finish_resize();
        app.apply_config(app.config.clone());
        assert_eq!(app.pos(), (2600, 100));
    }

    #[test]
    fn reload_keeps_settings_while_broken_and_takes_a_new_position_as_own() {
        let dir = std::env::temp_dir().join(format!("keycast_reload_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let mut app = placed_app(100, 100);
        app.config.font_size = 40;

        std::fs::write(&path, "[overlay]\nfont_size = = 1\n").unwrap();
        app.reload_config(&path);
        assert_eq!((app.config.font_size, app.config.x), (40, 100));

        let mut cfg = crate::config::Config {
            overlay: app.config.clone(),
            ..Default::default()
        };
        cfg.overlay.x = 3500;
        std::fs::write(&path, toml::to_string(&cfg).unwrap()).unwrap();
        app.reload_config(&path);
        // Typed partly off-screen on purpose: left there.
        assert_eq!(app.pos(), (3500, 100));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn grid_cells_are_not_shifted() {
        let mut app = placed_app(0, 0);
        app.config.grid_cell = 9;
        app.apply_config(with_numpad(&app, true));
        assert_eq!(
            app.pos(),
            (3840 - app.canvas_w as i32, 2160 - app.canvas_h as i32)
        );
        assert_eq!(app.shifted, None);
    }

    fn one_monitor() -> Vec<monitors::Monitor> {
        vec![monitors::Monitor {
            id: r"\\.\DISPLAY1".into(),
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
        let text = edit_plate_text(100, 100, KEYS_CANVAS_W, KEYS_CANVAS_H, &one_monitor());
        assert!(text.starts_with("(100, 100)"), "got {text:?}");
        assert!(text.contains("DISPLAY1"), "got {text:?}");
        assert!(text.ends_with("Esc"), "got {text:?}");
    }

    #[test]
    fn edit_plate_text_handles_no_monitor_match() {
        // Off every monitor: still produces coords + the instruction, no panic.
        let text = edit_plate_text(10_000, 10_000, KEYS_CANVAS_W, KEYS_CANVAS_H, &[]);
        assert!(text.starts_with("(10000, 10000)"), "got {text:?}");
        assert!(text.ends_with("Esc"), "got {text:?}");
    }

    #[test]
    fn canvas_size_depends_on_mode_scale_and_combo_strip() {
        let mut cfg = OverlayConfig::default();
        assert_eq!(cfg.display_mode, DisplayMode::Keys);
        assert_eq!(canvas_size_for(&cfg), (KEYS_CANVAS_W, KEYS_CANVAS_H));

        // Keys mode ignores keyboard scale/combo settings.
        cfg.keyboard_scale = 1.8;
        cfg.keyboard_show_combo = false;
        assert_eq!(canvas_size_for(&cfg), (KEYS_CANVAS_W, KEYS_CANVAS_H));

        // Keyboard mode scales monotonically and clamps out-of-range values.
        cfg.display_mode = DisplayMode::Keyboard;
        cfg.keyboard_show_combo = true;

        cfg.keyboard_scale = 0.5;
        let s05 = canvas_size_for(&cfg);
        cfg.keyboard_scale = 1.0;
        let s10 = canvas_size_for(&cfg);
        cfg.keyboard_scale = 2.0;
        let s20 = canvas_size_for(&cfg);

        assert!(s05.0 < s10.0 && s10.0 < s20.0);
        assert!(s05.1 < s10.1 && s10.1 < s20.1);

        cfg.keyboard_scale = 0.05;
        assert_eq!(
            canvas_size_for(&cfg),
            s05,
            "below-min scale must clamp to 0.5"
        );
        cfg.keyboard_scale = crate::config::KEYBOARD_SCALE_MAX;
        let smax = canvas_size_for(&cfg);
        assert!(s20.0 < smax.0 && s20.1 < smax.1);
        cfg.keyboard_scale = 9.0;
        assert_eq!(
            canvas_size_for(&cfg),
            smax,
            "above-max scale must clamp to KEYBOARD_SCALE_MAX"
        );
        cfg.keyboard_scale = f32::NAN;
        assert_eq!(
            canvas_size_for(&cfg),
            s10,
            "NaN scale must fall back to 1.0"
        );

        // Hiding the combo banner keeps width unchanged and shrinks height.
        cfg.keyboard_scale = 1.0;
        cfg.keyboard_show_combo = false;
        let s10_no_combo = canvas_size_for(&cfg);
        assert_eq!(s10_no_combo.0, s10.0);
        assert!(s10_no_combo.1 < s10.1);
    }

    #[test]
    fn keyboard_mode_illuminates_chords_fades_and_ignores_firmware_and_filtered_keys() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

        let mut app = app();
        app.config.display_mode = DisplayMode::Keyboard;
        app.config.keyboard_layout = "compact-us".into(); // the MX Keys Mini (fn, F1-F5)
        let t = Instant::now();

        let lctrl = crate::keyboard::vk(VK_LCONTROL);
        let lshift = crate::keyboard::vk(VK_LSHIFT);
        let key_t = crate::keyboard::vk(b'T' as u16);

        // fn never reaches the computer: the unassigned VK 0xFF placeholder
        // matches no key on the drawing.
        app.press((0xFF, 0), None, String::new(), t, no_mods());
        assert!(
            app.kb_keys.is_empty(),
            "the VK 0xFF placeholder must not illuminate"
        );

        // With fn lock on (F-Keys) F1..F5 send real F-keys, which light their
        // own keys. The fn lock is unknown here (no HID++ thread in tests), so
        // fn is not deduced from them: only the five F-keys are lit.
        for f in [VK_F1, VK_F2, VK_F3, VK_F4, VK_F5] {
            app.press(crate::keyboard::vk(f), None, String::new(), t, no_mods());
        }
        assert_eq!(app.kb_keys.len(), 5, "F1..F5 light their own keys only");
        app.clear_active_keys();
        assert!(app.kb_keys.is_empty());

        // Unmatched KeyUp (e.g. a press discarded by the privacy filter) is a no-op.
        assert!(!app.release(KEY_A, t));
        assert!(app.kb_keys.is_empty());

        // Press Ctrl + Shift + T simultaneously: all three keys stay lit, and
        // the combo banner reflects "Ctrl+Shift+T".
        assert!(app.press(lctrl, None, "Ctrl".into(), t, ctrl()));
        assert!(app.press(lshift, None, "Shift".into(), t, ctrl()));
        assert!(app.press(key_t, None, "Ctrl+Shift+T".into(), t, ctrl()));
        assert_eq!(app.kb_keys.len(), 3);
        assert_eq!(
            app.kb_combo.back().map(|c| c.text.as_str()),
            Some("Ctrl+Shift+T")
        );

        // Steadily held keys must not spin at 60 fps.
        let (animating_held, _) = app.compute_next_wake(t + Duration::from_millis(20));
        assert!(!animating_held, "steady hold must not animate at 60 fps");

        // Release T: animates during its ~120ms fade, then gets pruned while
        // Ctrl and Shift remain held.
        let t_rel = t + Duration::from_millis(100);
        assert!(app.release(key_t, t_rel));
        let (animating_fade, _) = app.compute_next_wake(t_rel + Duration::from_millis(50));
        assert!(
            animating_fade,
            "released key must animate during 120ms fade"
        );

        assert!(app.prune(t_rel + KEYBOARD_KEY_FADE + Duration::from_millis(5)));
        assert_eq!(app.kb_keys.len(), 2);
        assert!(!app.kb_keys.contains_key(&key_t));

        // Pause / clear immediately extinguishes all held keys and the combo banner.
        app.clear_active_keys();
        assert!(app.kb_keys.is_empty());
        assert!(app.kb_combo.is_empty());
        let (animating_idle, _) = app.compute_next_wake(t_rel + Duration::from_millis(300));
        assert!(!animating_idle, "idle keyboard must not wake at 60 fps");
    }

    #[test]
    fn generic_keyboard_lights_by_position_and_reveals_its_keypad() {
        use crate::keyboard::phys_id;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

        let mut app = app();
        app.config.display_mode = DisplayMode::Keyboard;
        app.config.keyboard_layout = "generic-es-la".into();
        let t = Instant::now();
        let lit = |app: &OverlayApp| -> Vec<&'static str> {
            let layout = crate::keyboard::resolve_config(&app.config);
            let mut v: Vec<_> = app
                .kb_keys
                .values()
                .map(|e| layout.keys[e.key_index].primary)
                .collect();
            v.sort_unstable();
            v
        };

        // The key right of L is Ñ, whatever VK Windows gives it.
        app.press(
            (u32::from(VK_OEM_1), 0),
            phys_id(0x27, false),
            "ñ".into(),
            t,
            no_mods(),
        );
        assert_eq!(lit(&app), ["Ñ"]);
        app.clear_active_keys();

        // The Ctrl Windows sends with AltGr lights nothing; AltGr itself does.
        let altgr_ctrl = phys_id(0x21D, false);
        app.press(
            crate::keyboard::vk(VK_LCONTROL),
            altgr_ctrl,
            String::new(),
            t,
            no_mods(),
        );
        app.press(
            crate::keyboard::vk(VK_RMENU),
            phys_id(0x38, true),
            String::new(),
            t,
            no_mods(),
        );
        assert_eq!(lit(&app), ["Alt Gr"]);
        app.clear_active_keys();

        // Home on the navigation cluster: no keypad yet.
        let (w0, _) = canvas_size_for(&app.config);
        app.press(
            crate::keyboard::vk(VK_HOME),
            phys_id(0x47, true),
            String::new(),
            t,
            no_mods(),
        );
        assert_eq!(lit(&app), ["Inicio"]);
        assert!(!app.config.keyboard_numpad_detected);
        app.clear_active_keys();

        // A keypad digit reveals the keypad (wider window) and lights there.
        app.press(
            crate::keyboard::vk(VK_NUMPAD7),
            phys_id(0x47, false),
            "7".into(),
            t,
            no_mods(),
        );
        assert!(app.config.keyboard_numpad_detected);
        assert!(canvas_size_for(&app.config).0 > w0);
        assert_eq!(lit(&app), ["7"]);
        app.clear_active_keys();

        // Keypad 7 with Num Lock off arrives as Home, without the E0 prefix.
        app.press(
            crate::keyboard::vk(VK_HOME),
            phys_id(0x47, false),
            String::new(),
            t,
            no_mods(),
        );
        assert_eq!(lit(&app), ["7"]);
        app.clear_active_keys();

        // Hidden keypad: its keys light nothing.
        app.config.keyboard_numpad = crate::config::NumpadMode::Hide;
        app.press(
            crate::keyboard::vk(VK_NUMPAD8),
            phys_id(0x48, false),
            "8".into(),
            t,
            no_mods(),
        );
        assert!(lit(&app).is_empty());
    }

    #[test]
    fn keyboard_mode_auto_releases_stuck_keys_after_max_held() {
        let mut app = app();
        app.config.display_mode = DisplayMode::Keyboard;
        app.config.keyboard_layout = "compact-us".into();
        let t = Instant::now();

        app.press(KEY_A, None, "a".into(), t, no_mods());
        assert!(matches!(app.kb_keys[&KEY_A].state, KeyState::Held));

        // At MAX_HELD the stuck key auto-transitions to Released.
        let at_max = t + MAX_HELD;
        assert!(app.prune(at_max));
        assert!(matches!(
            app.kb_keys[&KEY_A].state,
            KeyState::Released { .. }
        ));

        // After the 120ms release fade, the entry is pruned completely.
        assert!(app.prune(at_max + KEYBOARD_KEY_FADE + Duration::from_millis(1)));
        assert!(app.kb_keys.is_empty());
    }

    #[test]
    fn only_moving_rgb_effects_wake_for_frames_and_never_in_the_past() {
        let mut app = banner_app(1);
        app.config.drag_enabled = false;
        let now = Instant::now() + Duration::from_secs(1);
        app.last_monitor_check = now;
        app.last_config_check = now;
        for effect in RgbEffect::ALL {
            app.config.keyboard_rgb = effect;
            let moving = matches!(effect, RgbEffect::Breathing | RgbEffect::Wave);
            assert_eq!(app.rgb_animating(), moving, "{effect:?}");
            // Just drawn, and long overdue.
            for last in [now, now - Duration::from_secs(5)] {
                app.last_rgb_frame = last;
                let (animating, wake) = app.compute_next_wake(now);
                assert!(!animating, "{effect:?} must not run at the key fade rate");
                assert!(wake > now);
                assert_eq!(wake == now + RGB_FRAME, moving, "{effect:?}");
            }
        }
        app.config.keyboard_rgb = RgbEffect::Wave;
        app.config.keyboard_rgb_brightness = 0.0;
        assert!(!app.rgb_animating());
        app.config.keyboard_rgb_brightness = 0.7;
        app.kb_minimized = true;
        assert!(!app.rgb_animating());
        app.kb_minimized = false;
        app.config.display_mode = DisplayMode::Keys;
        assert!(!app.rgb_animating());
    }

    #[test]
    fn reactive_presses_light_until_they_expire_then_the_keyboard_is_idle() {
        let mut app = banner_app(1);
        app.config.keyboard_rgb = RgbEffect::Reactive;
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        tap(&mut app, KEY_A, "a", t);
        assert_eq!(app.kb_ripples.len(), 1);
        assert_eq!(
            app.kb_ripples[0].0,
            crate::keyboard::mx_keys_mini()
                .key_index_for_code(KEY_A)
                .unwrap()
        );
        app.prune(ms(400));
        assert!(app.rgb_animating());
        assert!(app.prune(ms(601)), "the last frame must be cleared");
        assert!(app.kb_ripples.is_empty() && !app.rgb_animating());

        // Twice as fast, half as long.
        app.config.keyboard_rgb_speed = 2.0;
        tap(&mut app, KEY_A, "a", ms(1000));
        app.prune(ms(1301));
        assert!(app.kb_ripples.is_empty());

        app.config.keyboard_rgb = RgbEffect::Wave;
        tap(&mut app, KEY_A, "a", ms(2000));
        assert!(app.kb_ripples.is_empty());
    }

    #[test]
    fn stuck_banner_never_schedules_a_wake_in_the_past() {
        let mut app = app();
        app.config.display_mode = DisplayMode::Keyboard;
        app.config.keyboard_layout = "compact-us".into();
        app.config.keyboard_show_combo = true;
        app.config.keyboard_max_keys = 1;
        let t = Instant::now();

        // A second key without banner text is still held when A's time is up.
        let key_b = crate::keyboard::vk(b'B' as u16);
        app.press(KEY_A, None, "a".into(), t, no_mods());
        app.press(
            key_b,
            None,
            String::new(),
            t + Duration::from_secs(5),
            no_mods(),
        );
        let now = t + MAX_HELD + Duration::from_millis(1);
        app.last_monitor_check = now;
        app.last_config_check = now;
        app.prune(now);
        assert!(app.any_kb_key_held());

        let settled = now + KEYBOARD_KEY_FADE;
        app.prune(settled);
        let (_, wake) = app.compute_next_wake(settled);
        assert!(wake > settled);
    }

    #[test]
    fn animation_frames_are_paced() {
        let last = Instant::now();
        let early = last + Duration::from_millis(3);
        assert_eq!(
            pace_frame(early, last, early + FRAME),
            (false, last + FRAME)
        );
        let due = last + FRAME;
        assert_eq!(pace_frame(due, last, due + FRAME), (true, due + FRAME));
    }
}
