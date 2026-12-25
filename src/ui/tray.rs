//! System tray icon with a quick-access menu.
//!
//! Shows the KeyCast icon in the notification area with a right-click menu:
//!   - "Mostrar teclas" (check): toggles the runtime privacy pause.
//!   - "Teclas sueltas" / "Teclado" (one checked): what the overlay shows.
//!   - "Editar posición" and "Ajustes…".
//!   - "Salir": quits the app cleanly.
//!
//! The tray icon and its menu items hold `Rc`s, so they are not `Send`; they
//! must be created and used on the thread running the message loop — here, the
//! overlay's winit thread (the main thread). The overlay polls
//! [`tray_icon::menu::MenuEvent::receiver`] each turn and reacts via the ids
//! exposed here, including "Editar posición", which enters the overlay's
//! drag-to-reposition mode.

use anyhow::{anyhow, Context, Result};
use tray_icon::menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::config::DisplayMode;
use crate::ui::icon;

/// Side length of the generated tray icon, in pixels.
const ICON_SIZE: u32 = 32;

/// The live tray icon plus the handles the overlay needs to react to its menu.
pub struct Tray {
    /// Kept alive so the icon stays in the notification area; on drop the icon
    /// is removed (avoids the "ghost icon until you hover" Windows annoyance).
    _icon: TrayIcon,
    /// The "Mostrar teclas" checkbox. muda flips its checkmark on click, so after
    /// a menu event its `is_checked()` is the new, authoritative state.
    pub show_keys_item: CheckMenuItem,
    /// The display-mode pair, kept so exactly one is checked (muda flips a
    /// clicked item's check itself, so the overlay re-syncs both afterwards).
    keys_mode_item: CheckMenuItem,
    keyboard_mode_item: CheckMenuItem,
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
    /// which display mode is checked.
    pub fn build(show_keys: bool, mode: DisplayMode) -> Result<Self> {
        let menu = Menu::new();
        let show_keys_item = CheckMenuItem::new("Mostrar teclas", true, show_keys, None);
        let keys_mode_item =
            CheckMenuItem::new("Teclas sueltas", true, mode == DisplayMode::Keys, None);
        let keyboard_mode_item =
            CheckMenuItem::new("Teclado", true, mode == DisplayMode::Keyboard, None);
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
            .with_menu(Box::new(menu))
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
            _icon: tray,
        })
    }

    /// Check the item of `mode` and uncheck the other.
    pub fn set_display_mode(&self, mode: DisplayMode) {
        self.keys_mode_item.set_checked(mode == DisplayMode::Keys);
        self.keyboard_mode_item
            .set_checked(mode == DisplayMode::Keyboard);
    }
}

/// Build the tray's `Icon` from the shared KeyCast glyph.
fn make_icon() -> Result<Icon> {
    let (rgba, w, h) = icon::rgba(ICON_SIZE).ok_or_else(|| anyhow!("render icon pixmap"))?;
    Icon::from_rgba(rgba, w, h).context("convert pixmap to tray icon")
}
