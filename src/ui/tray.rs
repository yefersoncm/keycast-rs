//! System tray icon with a quick-access menu.
//!
//! Shows the KeyCast icon in the notification area with a right-click menu:
//!   - "Mostrar teclas" (check): toggles the runtime privacy pause.
//!   - "Teclas sueltas" / "Teclado" (one checked): what the overlay shows.
//!   - "Al pulsar una tecla" (submenu, one checked): how the keyboard shows a
//!     pressed key.
//!   - "Luces RGB" (submenu, one checked): the lighting around the keys.
//!   - "Editar posición" and "Ajustes…".
//!   - "Salir": quits the app cleanly.
//!
//! Right-clicking the on-screen keyboard's top bar opens this same menu there
//! (see [`Tray::show_context_menu`]).
//!
//! The tray icon and its menu items hold `Rc`s, so they are not `Send`; they
//! must be created and used on the thread running the message loop — here, the
//! overlay's winit thread (the main thread). The overlay polls
//! [`tray_icon::menu::MenuEvent::receiver`] each turn and reacts via the ids
//! exposed here, including "Editar posición", which enters the overlay's
//! drag-to-reposition mode.

use std::cell::{Cell, RefCell};

use anyhow::{anyhow, Context, Result};
use tray_icon::menu::{
    CheckMenuItem, ContextMenu, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, PostMessageW, SetForegroundWindow, WM_APP,
};

use crate::config::{DisplayMode, KeyHighlight, RgbEffect};
use crate::ui::icon;

/// Side length of the generated tray icon, in pixels.
const ICON_SIZE: u32 = 32;

/// The live tray icon plus the handles the overlay needs to react to its menu.
pub struct Tray {
    /// Kept alive so the icon stays in the notification area; on drop the icon
    /// is removed (avoids the "ghost icon until you hover" Windows annoyance).
    _icon: TrayIcon,
    /// The menu itself, also shown over the on-screen keyboard.
    menu: Menu,
    /// The "Mostrar teclas" checkbox. muda flips its checkmark on click, so after
    /// a menu event its `is_checked()` is the new, authoritative state.
    pub show_keys_item: CheckMenuItem,
    /// The display-mode pair, kept so exactly one is checked (muda flips a
    /// clicked item's check itself, so the overlay re-syncs both afterwards).
    keys_mode_item: CheckMenuItem,
    keyboard_mode_item: CheckMenuItem,
    /// One item per [`KeyHighlight`] style, in [`KeyHighlight::ALL`] order.
    highlight_items: CheckGroup<KeyHighlight>,
    /// One item per [`RgbEffect`], in [`RgbEffect::ALL`] order.
    rgb_items: CheckGroup<RgbEffect>,
    /// Cached ids so a `MenuEvent` can be matched back to the item clicked.
    pub show_keys_id: MenuId,
    pub keys_mode_id: MenuId,
    pub keyboard_mode_id: MenuId,
    pub edit_position_id: MenuId,
    pub settings_id: MenuId,
    pub quit_id: MenuId,
}

impl Tray {
    /// Build the tray icon and context menu. `show_keys` sets the initial state
    /// of the "Mostrar teclas" checkbox (checked = keystrokes visible), `mode`
    /// which display mode is checked, `highlight` which pressed-key style and
    /// `rgb` which lighting effect.
    pub fn build(
        show_keys: bool,
        mode: DisplayMode,
        highlight: KeyHighlight,
        rgb: RgbEffect,
    ) -> Result<Self> {
        let menu = Menu::new();
        let show_keys_item = CheckMenuItem::new("Mostrar teclas", true, show_keys, None);
        let keys_mode_item =
            CheckMenuItem::new("Teclas sueltas", true, mode == DisplayMode::Keys, None);
        let keyboard_mode_item =
            CheckMenuItem::new("Teclado", true, mode == DisplayMode::Keyboard, None);
        let highlight_items = CheckGroup::new(&KeyHighlight::ALL, highlight, KeyHighlight::label);
        let highlight_menu = highlight_items.submenu("Al pulsar una tecla")?;
        let rgb_items = CheckGroup::new(&RgbEffect::ALL, rgb, RgbEffect::label);
        let rgb_menu = rgb_items.submenu("Luces RGB")?;
        let edit_position_item = MenuItem::new("Editar posición", true, None);
        let settings_item = MenuItem::new("Ajustes…", true, None);
        let quit_item = MenuItem::new("Salir", true, None);
        menu.append(&show_keys_item)
            .context("append 'Mostrar teclas' menu item")?;
        menu.append(&PredefinedMenuItem::separator())
            .context("append menu separator")?;
        menu.append(&keys_mode_item)
            .context("append 'Teclas sueltas' menu item")?;
        menu.append(&keyboard_mode_item)
            .context("append 'Teclado' menu item")?;
        menu.append(&highlight_menu)
            .context("append 'Al pulsar una tecla' submenu")?;
        menu.append(&rgb_menu)
            .context("append 'Luces RGB' submenu")?;
        menu.append(&PredefinedMenuItem::separator())
            .context("append menu separator")?;
        menu.append(&edit_position_item)
            .context("append 'Editar posición' menu item")?;
        menu.append(&settings_item)
            .context("append 'Ajustes' menu item")?;
        menu.append(&PredefinedMenuItem::separator())
            .context("append menu separator")?;
        menu.append(&quit_item)
            .context("append 'Salir' menu item")?;

        let icon = make_icon().context("build tray icon image")?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_tooltip("KeyCast")
            .with_icon(icon)
            .build()
            .context("create tray icon")?;

        log::info!("Tray icon created");
        Ok(Self {
            show_keys_id: show_keys_item.id().clone(),
            keys_mode_id: keys_mode_item.id().clone(),
            keyboard_mode_id: keyboard_mode_item.id().clone(),
            edit_position_id: edit_position_item.id().clone(),
            settings_id: settings_item.id().clone(),
            quit_id: quit_item.id().clone(),
            show_keys_item,
            keys_mode_item,
            keyboard_mode_item,
            highlight_items,
            rgb_items,
            _icon: tray,
            menu,
        })
    }

    /// Check the item of `mode` and uncheck the other.
    pub fn set_display_mode(&self, mode: DisplayMode) {
        self.keys_mode_item.set_checked(mode == DisplayMode::Keys);
        self.keyboard_mode_item
            .set_checked(mode == DisplayMode::Keyboard);
    }

    /// Open the tray menu at the mouse cursor, for a right click on the
    /// overlay window `hwnd`. Returns at once: the menu (which is modal) is
    /// shown from the window's message handling, outside winit's event
    /// handler, so that keystrokes and redraws keep being handled while it is
    /// open. Its clicks arrive as the same [`tray_icon::menu::MenuEvent`]s.
    pub fn show_context_menu(&self, hwnd: HWND) {
        // Clones share the items (and the native menu).
        CONTEXT_MENU.with(|m| *m.borrow_mut() = Some(self.menu.clone()));
        // SAFETY: `hwnd` is our own window, used from its own thread; setting
        // the same subclass again only updates it.
        unsafe {
            if SetWindowSubclass(hwnd, Some(context_menu_proc), SUBCLASS_ID, 0) != 0 {
                PostMessageW(hwnd, WM_SHOW_MENU, 0, 0);
            } else {
                log::warn!("Could not hook the overlay window for its context menu");
            }
        }
    }

    /// The pressed-key style whose menu item is `id`.
    pub fn highlight_for(&self, id: &MenuId) -> Option<KeyHighlight> {
        self.highlight_items.value_for(id)
    }

    /// Check the item of `highlight` and uncheck the others.
    pub fn set_key_highlight(&self, highlight: KeyHighlight) {
        self.highlight_items.check(highlight);
    }

    /// The lighting effect whose menu item is `id`.
    pub fn rgb_for(&self, id: &MenuId) -> Option<RgbEffect> {
        self.rgb_items.value_for(id)
    }

    /// Check the item of `effect` and uncheck the others.
    pub fn set_rgb_effect(&self, effect: RgbEffect) {
        self.rgb_items.check(effect);
    }
}

/// Check items of which exactly one is checked, one per value.
struct CheckGroup<T>(Vec<(T, CheckMenuItem)>);

impl<T: Copy + PartialEq> CheckGroup<T> {
    fn new(all: &[T], current: T, label: fn(T) -> &'static str) -> Self {
        Self(
            all.iter()
                .map(|&value| {
                    let item = CheckMenuItem::new(label(value), true, value == current, None);
                    (value, item)
                })
                .collect(),
        )
    }

    fn submenu(&self, title: &str) -> Result<Submenu> {
        let menu = Submenu::new(title, true);
        for (_, item) in &self.0 {
            menu.append(item)
                .with_context(|| format!("append '{title}' menu item"))?;
        }
        Ok(menu)
    }

    fn value_for(&self, id: &MenuId) -> Option<T> {
        self.0
            .iter()
            .find(|(_, item)| item.id() == id)
            .map(|(value, _)| *value)
    }

    fn check(&self, value: T) {
        for (v, item) in &self.0 {
            item.set_checked(*v == value);
        }
    }
}

const SUBCLASS_ID: usize = 0x4B43;
const WM_SHOW_MENU: u32 = WM_APP + 0x10;
/// Posted after the menu closes, so it arrives after the clicked item's event.
const WM_MENU_DONE: u32 = WM_APP + 0x11;

// Everything here runs on the thread that owns the overlay window.
thread_local! {
    static CONTEXT_MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
    static JUST_CLOSED: Cell<bool> = const { Cell::new(false) };
    /// The window that had the focus before the menu took it.
    static PREVIOUS_FOCUS: Cell<isize> = const { Cell::new(0) };
    static DONE: Cell<bool> = const { Cell::new(false) };
}

/// Whether the context menu has closed since the last call.
pub fn take_context_menu_closed() -> bool {
    JUST_CLOSED.take()
}

/// Leave the focus where it is after the menu (for an item that opens a window).
pub fn keep_focus_after_menu() {
    PREVIOUS_FOCUS.set(0);
}

/// Give the focus back to the window that had it before the context menu, if
/// the overlay window `hwnd` still holds it (a click outside the menu has
/// already focused another one).
pub fn restore_focus_after_menu(hwnd: HWND) {
    if !DONE.take() {
        return;
    }
    let previous = PREVIOUS_FOCUS.take() as HWND;
    // SAFETY: both calls accept any window handle, stale ones included.
    unsafe {
        if !previous.is_null() && previous != hwnd && GetForegroundWindow() == hwnd {
            SetForegroundWindow(previous);
        }
    }
}

unsafe extern "system" fn context_menu_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        // Not while already open: showing it borrows the menu mutably.
        WM_SHOW_MENU if !MENU_OPEN.get() => {
            if let Some(menu) = CONTEXT_MENU.with(|m| m.borrow().clone()) {
                MENU_OPEN.set(true);
                PREVIOUS_FOCUS.set(GetForegroundWindow() as isize);
                // Takes the focus (so that Esc or an outside click closes it)
                // and returns once the menu is closed.
                menu.show_context_menu_for_hwnd(hwnd as isize, None);
                MENU_OPEN.set(false);
                JUST_CLOSED.set(true);
                PostMessageW(hwnd, WM_MENU_DONE, 0, 0);
            }
            0
        }
        WM_MENU_DONE => {
            DONE.set(true);
            0
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

/// Build the tray's `Icon` from the shared KeyCast glyph.
fn make_icon() -> Result<Icon> {
    let (rgba, w, h) = icon::rgba(ICON_SIZE).ok_or_else(|| anyhow!("render icon pixmap"))?;
    Icon::from_rgba(rgba, w, h).context("convert pixmap to tray icon")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_items_cover_every_effect_and_check_exactly_one() {
        let group = CheckGroup::new(&RgbEffect::ALL, RgbEffect::Off, RgbEffect::label);
        let labels: Vec<_> = group.0.iter().map(|(_, i)| i.text()).collect();
        assert_eq!(
            labels,
            ["Apagado", "Fijo", "Respiración", "Ola arcoíris", "Reactivo"]
        );
        // muda only keeps the check state of items that are in a menu.
        let _menu = group.submenu("Luces RGB").unwrap();
        for effect in RgbEffect::ALL {
            group.check(effect);
            for (value, item) in &group.0 {
                assert_eq!(item.is_checked(), *value == effect);
                assert_eq!(group.value_for(item.id()), Some(*value));
            }
        }
    }
}
