//! System tray icon with a quick-access menu.
//!
//! Shows the KeyCast icon in the notification area with a right-click menu:
//!   - "Mostrar teclas" (check): toggles the runtime privacy pause.
//!   - "Salir": quits the app cleanly.
//!
//! The tray icon and its menu items hold `Rc`s, so they are not `Send`; they
//! must be created and used on the thread running the message loop — here, the
//! overlay's winit thread (the main thread). The overlay polls
//! [`tray_icon::menu::MenuEvent::receiver`] each turn and reacts via the ids
//! exposed here. Settings and "Editar posición" entries arrive in later
//! Hito-5 increments once they have something to do.

use anyhow::{Context, Result};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};
use tray_icon::menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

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
    /// Cached ids so a `MenuEvent` can be matched back to the item clicked.
    pub show_keys_id: MenuId,
    pub settings_id: MenuId,
    pub quit_id: MenuId,
}

impl Tray {
    /// Build the tray icon and context menu. `show_keys` sets the initial state
    /// of the "Mostrar teclas" checkbox (checked = keystrokes visible).
    pub fn build(show_keys: bool) -> Result<Self> {
        let menu = Menu::new();
        let show_keys_item = CheckMenuItem::new("Mostrar teclas", true, show_keys, None);
        let settings_item = MenuItem::new("Ajustes…", true, None);
        let quit_item = MenuItem::new("Salir", true, None);
        menu.append(&show_keys_item)
            .context("append 'Mostrar teclas' menu item")?;
        menu.append(&settings_item)
            .context("append 'Ajustes' menu item")?;
        menu.append(&PredefinedMenuItem::separator())
            .context("append menu separator")?;
        menu.append(&quit_item).context("append 'Salir' menu item")?;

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
            settings_id: settings_item.id().clone(),
            quit_id: quit_item.id().clone(),
            show_keys_item,
            _icon: tray,
        })
    }
}

/// Render a small two-tone keycap as the tray icon, on-brand with the overlay:
/// a dark rounded body with a blue accent face.
fn make_icon() -> Result<Icon> {
    let mut pm = Pixmap::new(ICON_SIZE, ICON_SIZE).context("allocate icon pixmap")?;
    pm.fill(Color::TRANSPARENT);

    let s = ICON_SIZE as f32;
    // Outer keycap body (the overlay's resting keycap color).
    fill_round_rect(&mut pm, 3.0, 3.0, s - 6.0, s - 6.0, 7.0, rgb(40, 42, 52));
    // Inner accent face (KeyCast blue), inset a touch more at the bottom so it
    // reads as a slightly raised key top.
    fill_round_rect(&mut pm, 7.0, 7.0, s - 14.0, s - 17.0, 4.0, rgb(96, 165, 250));

    // tray-icon expects straight (non-premultiplied) RGBA; tiny-skia stores
    // premultiplied, so demultiply each pixel before handing it over.
    let rgba: Vec<u8> = pm
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();

    Icon::from_rgba(rgba, ICON_SIZE, ICON_SIZE).context("convert pixmap to tray icon")
}

/// Opaque color from 8-bit RGB components.
fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

/// Fill an antialiased rounded rectangle into `pm`. A trimmed copy of the
/// overlay renderer's helper, kept local so the tray has no dependency on it.
fn fill_round_rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}
