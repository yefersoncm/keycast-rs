//! Settings window (egui), run as a separate process via the `--settings` flag.
//!
//! Running it out-of-process keeps a second winit/eframe event loop out of the
//! overlay process (two event loops in one process is fragile on Windows). The
//! two processes share state through `config.toml`: this window edits and
//! autosaves it; the overlay process watches the file and applies changes live
//! (the watch lands in Hito 5c).
//!
//! Layout: a single scrollable column of sections with **autosave** — edits are
//! written back to `config.toml` shortly after they settle, with no Save button.

use std::time::{Duration, Instant};

use anyhow::Result;

use crate::config::{Anchor, Config, LabelMode};
use crate::filter::{AppRule, FilterMode, SmartAction};
use crate::monitors::{self, Monitor};

/// How long after the last edit we wait before writing to disk. Debounces slider
/// drags so we don't rewrite `config.toml` dozens of times per second.
const SAVE_DEBOUNCE: Duration = Duration::from_millis(400);

/// Launch the settings window. Blocks until the window is closed.
pub fn run() -> Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("KeyCast — Ajustes")
        .with_inner_size([720.0, 560.0])
        .with_min_inner_size([560.0, 460.0]);
    // Match the tray's KeyCast glyph on the taskbar and title bar so both
    // surfaces look like the same app. Rendered larger (256px) for the
    // taskbar; Windows downscales as needed.
    if let Some((rgba, width, height)) = crate::ui::icon::rgba(256) {
        viewport = viewport.with_icon(egui::IconData {
            rgba,
            width,
            height,
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        // We persist our own config.toml; don't let eframe stash window state.
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        "KeyCast Settings",
        options,
        Box::new(|_cc| Ok(Box::new(SettingsApp::new()))),
    )
    .map_err(|e| anyhow::anyhow!("settings UI error: {e}"))
}

/// One row in the sidebar; also the routing key for which panel to render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Position,
    Appearance,
    Labels,
    Privacy,
    Hotkeys,
}

impl Section {
    const ALL: &'static [Section] = &[
        Section::General,
        Section::Position,
        Section::Appearance,
        Section::Labels,
        Section::Privacy,
        Section::Hotkeys,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Position => "Posición",
            Section::Appearance => "Apariencia",
            Section::Labels => "Etiquetas",
            Section::Privacy => "Privacidad",
            Section::Hotkeys => "Atajos",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Section::General => "Arranque y comportamiento general",
            Section::Position => "Dónde aparece el overlay",
            Section::Appearance => "Colores, geometría y animación",
            Section::Labels => "Cómo se rotulan las teclas",
            Section::Privacy => "Cuándo silenciar el overlay",
            Section::Hotkeys => "Atajos globales del sistema",
        }
    }
}

struct SettingsApp {
    config: Config,
    /// Monitors connected when the window opened, for the monitor picker.
    monitors: Vec<Monitor>,
    /// Styles available to choose from: (id, display name).
    styles: Vec<(&'static str, &'static str)>,
    /// Serialized form of the last state we observed, to detect edits.
    last_serialized: String,
    /// True while there are unsaved edits waiting out the debounce window.
    dirty: bool,
    /// When the most recent edit happened (drives the debounce).
    last_edit: Instant,
    /// Short status line shown at the bottom (last save time or error).
    status: String,
    /// Which sidebar entry is currently selected.
    section: Section,
    /// Cached "start with Windows" state. Lives in the registry (not config),
    /// so we read it once and update on toggle rather than probe every frame.
    autostart: bool,
    /// Last autostart error to surface in the General panel, if any.
    autostart_error: Option<String>,
}

impl SettingsApp {
    fn new() -> Self {
        let config = Config::load_or_default().unwrap_or_default();
        let monitors = monitors::enumerate().unwrap_or_default();
        let styles = crate::overlay::styles::available()
            .iter()
            .map(|s| (s.id(), s.display_name()))
            .collect();
        let last_serialized = toml::to_string_pretty(&config).unwrap_or_default();
        Self {
            config,
            monitors,
            styles,
            last_serialized,
            dirty: false,
            last_edit: Instant::now(),
            status: "Sin cambios".into(),
            section: Section::General,
            autostart: crate::autostart::is_enabled(),
            autostart_error: None,
        }
    }

    /// General panel: start-at-login and other app-wide behavior. The autostart
    /// toggle is backed by the Windows registry, not `config.toml`, so it isn't
    /// part of the autosave flow — we write it immediately on change.
    fn general_section(&mut self, ui: &mut egui::Ui) {
        let mut on = self.autostart;
        if ui
            .checkbox(&mut on, "Iniciar KeyCast al iniciar sesión en Windows")
            .changed()
        {
            match crate::autostart::set(on) {
                Ok(()) => {
                    self.autostart = on;
                    self.autostart_error = None;
                }
                Err(e) => self.autostart_error = Some(e.to_string()),
            }
        }
        ui.label(
            egui::RichText::new(
                "Registra KeyCast en el inicio de Windows (HKCU\\…\\Run). Sin permisos de \
                 administrador; aparece en Administrador de tareas → Inicio.",
            )
            .weak(),
        );
        if let Some(err) = &self.autostart_error {
            ui.label(
                egui::RichText::new(format!("No se pudo cambiar el inicio automático: {err}"))
                    .color(egui::Color32::from_rgb(220, 100, 100)),
            );
        }

        ui.add_space(14.0);
        ui.separator();
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Configuración").strong());

        let portable = Config::is_portable();
        let where_txt = if portable {
            "Modo portable: la configuración se guarda junto al ejecutable."
        } else {
            "La configuración se guarda en %APPDATA%\\KeyCast."
        };
        ui.label(egui::RichText::new(where_txt).weak());
        if let Ok(dir) = Config::dir() {
            ui.horizontal(|ui| {
                if ui
                    .button("Abrir carpeta de configuración")
                    .on_hover_text(dir.display().to_string())
                    .clicked()
                {
                    let _ = std::process::Command::new(explorer_path())
                        .arg(&dir)
                        .spawn();
                }
            });
        }
        if !portable {
            ui.label(
                egui::RichText::new(format!(
                    "Para activar el modo portable, crea un archivo vacío «{}» junto a keycast.exe.",
                    crate::config::PORTABLE_MARKER
                ))
                .weak(),
            );
        }
    }

    fn labels_section(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Modo:");
            ui.radio_value(
                &mut self.config.overlay.label_mode,
                LabelMode::Result,
                "result",
            );
            ui.radio_value(
                &mut self.config.overlay.label_mode,
                LabelMode::Combination,
                "combination",
            );
        });
        ui.checkbox(
            &mut self.config.overlay.show_modifiers_alone,
            "Mostrar modificadores solos",
        );
        ui.checkbox(
            &mut self.config.overlay.count_taps,
            "Contar toques repetidos (×N)",
        );
        ui.checkbox(
            &mut self.config.overlay.coalesce_modifiers,
            "Combinar modificadores en una sola tecla (Ctrl→Shift→S → un keycap)",
        );
    }

    fn privacy_section(&mut self, ui: &mut egui::Ui) {
        egui::ComboBox::from_label("Filtro")
            .selected_text(filter_label(self.config.filter.mode))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.config.filter.mode, FilterMode::All, "Todo");
                ui.selectable_value(
                    &mut self.config.filter.mode,
                    FilterMode::Hotkeys,
                    "Solo atajos",
                );
                ui.selectable_value(&mut self.config.filter.mode, FilterMode::Smart, "Smart");
            });
        if self.config.filter.mode == FilterMode::Smart {
            ui.label(
                egui::RichText::new(
                    "Reglas por aplicación: define en qué apps se muestra todo y en cuáles solo atajos. \
                     Las demás usan el comportamiento por defecto.",
                )
                .weak(),
            );
            ui.horizontal(|ui| {
                ui.label("Por defecto (otras apps):");
                egui::ComboBox::from_id_source("smart_default")
                    .selected_text(smart_action_label(self.config.filter.smart_default))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.config.filter.smart_default,
                            SmartAction::Show,
                            "Mostrar todo",
                        );
                        ui.selectable_value(
                            &mut self.config.filter.smart_default,
                            SmartAction::Hotkeys,
                            "Solo atajos",
                        );
                    });
            });
            app_rules_editor(ui, &mut self.config.filter.app_rules, "ej. code.exe");
        }
        ui.label(
            egui::RichText::new(
                "Los bloqueos de abajo silencian el overlay en cualquier modo y se aplican sin reiniciar.",
            )
            .weak(),
        );

        ui.add_space(8.0);
        ui.label(egui::RichText::new("Ocultar overlay en estas aplicaciones:").strong());
        ui.label(
            egui::RichText::new(
                "Nombre del ejecutable, sin distinción de mayúsculas; el «.exe» es opcional.",
            )
            .weak(),
        );
        string_list_editor(
            ui,
            &mut self.config.filter.app_blocklist,
            "ej. 1Password.exe",
        );

        ui.add_space(8.0);
        ui.label(egui::RichText::new("Ocultar overlay en ventanas cuyo título contenga:").strong());
        ui.label(egui::RichText::new("Subcadena del título, sin distinción de mayúsculas.").weak());
        string_list_editor(
            ui,
            &mut self.config.filter.window_title_blocklist,
            "ej. Password",
        );

        ui.add_space(14.0);
        ui.separator();
        self.telemetry_group(ui);
    }

    /// Opt-in, privacy-first telemetry controls. Everything is off by default.
    /// Changes apply on the next launch (telemetry is initialized at startup).
    fn telemetry_group(&mut self, ui: &mut egui::Ui) {
        let t = &mut self.config.telemetry;

        ui.label(egui::RichText::new("Mejorar KeyCast (opcional)").strong());
        ui.label(
            egui::RichText::new(
                "Datos anónimos de uso y errores para mejorar el programa. NUNCA se registran \
                 las teclas que pulsas, los títulos de ventana ni los nombres de tus apps. \
                 Desactivado por defecto. Detalles en PRIVACY.md.",
            )
            .weak(),
        );

        let mut enabled = t.enabled;
        if ui
            .checkbox(&mut enabled, "Compartir datos de uso anónimos")
            .changed()
        {
            t.enabled = enabled;
            if enabled {
                // Opting in: ensure an anonymous id and record the accepted consent.
                if t.install_id.is_empty() {
                    t.install_id = crate::telemetry::new_install_id();
                }
                t.consent_version = crate::telemetry::CONSENT_VERSION;
            }
        }

        ui.add_enabled_ui(t.enabled, |ui| {
            ui.checkbox(
                &mut t.transmit,
                "Enviar informes (si hay un servidor configurado; si no, solo local)",
            );
        });

        ui.horizontal(|ui| {
            if ui
                .button("Ver datos recolectados")
                .on_hover_text("Abre la carpeta con el registro local (telemetry.jsonl)")
                .clicked()
            {
                open_data_folder();
            }
            if ui
                .button("Borrar datos")
                .on_hover_text("Elimina el registro local")
                .clicked()
            {
                delete_telemetry_log();
            }
            if ui
                .button("Restablecer ID")
                .on_hover_text("Genera un nuevo identificador anónimo")
                .clicked()
            {
                t.install_id = crate::telemetry::new_install_id();
            }
        });

        if !t.install_id.is_empty() {
            let short: String = t.install_id.chars().take(8).collect();
            ui.label(
                egui::RichText::new(format!("ID anónimo: {short}…  ·  se aplica al reiniciar"))
                    .weak(),
            );
        }
    }

    fn hotkeys_section(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(
                "Formato: Ctrl/Alt/Shift/Win + tecla (ej. \"Ctrl+Alt+P\", \"Win+F10\"). \
                 Vacío = sin atajo. Cambios requieren reiniciar.",
            )
            .weak(),
        );
        ui.horizontal(|ui| {
            ui.label("Pausar / reanudar:");
            ui.text_edit_singleline(&mut self.config.hotkeys.toggle_privacy);
        });
        ui.horizontal(|ui| {
            ui.label("Borrar overlay:");
            ui.text_edit_singleline(&mut self.config.hotkeys.clear_overlay);
        });
    }

    /// Detect edits and autosave after the debounce window.
    fn autosave(&mut self, ctx: &egui::Context) {
        let current = toml::to_string_pretty(&self.config).unwrap_or_default();
        if current != self.last_serialized {
            self.last_serialized = current;
            self.dirty = true;
            self.last_edit = Instant::now();
            self.status = "Editando…".into();
        }
        if self.dirty {
            if self.last_edit.elapsed() >= SAVE_DEBOUNCE {
                match self.config.save() {
                    Ok(()) => self.status = "Guardado ✓".into(),
                    Err(e) => self.status = format!("Error al guardar: {e}"),
                }
                self.dirty = false;
            } else {
                // Wake again so the save fires even without further interaction.
                ctx.request_repaint_after(SAVE_DEBOUNCE);
            }
        }
    }
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(180.0)
            .show(ctx, |ui| {
                self.sidebar(ui);
            });

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&self.status).weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new("Cambios al instante · autoguardado").weak());
                });
            });
            ui.add_space(2.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            // Section header
            ui.add_space(8.0);
            ui.heading(self.section.label());
            ui.label(egui::RichText::new(self.section.subtitle()).weak());
            ui.add_space(12.0);

            // Section body, wrapped in a Frame so it reads as a self-contained
            // card with breathing room around the controls.
            egui::Frame::group(ui.style())
                .inner_margin(egui::Margin::same(16.0))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| match self.section {
                            Section::General => self.general_section(ui),
                            Section::Position => self.position_panel(ui),
                            Section::Appearance => self.appearance_panel(ui),
                            Section::Labels => self.labels_section(ui),
                            Section::Privacy => self.privacy_section(ui),
                            Section::Hotkeys => self.hotkeys_section(ui),
                        });
                });
        });

        self.autosave(ctx);
    }
}

impl SettingsApp {
    /// Render the left-hand section list. Each row is a full-width selectable
    /// label so click targets are big and the active row is obvious.
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            ui.heading("KeyCast");
            ui.label(egui::RichText::new("Ajustes").weak());
        });
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        for &s in Section::ALL {
            let selected = self.section == s;
            let label = egui::RichText::new(format!("  {}", s.label())).size(14.0);
            let resp = ui.add_sized(
                [ui.available_width(), 28.0],
                egui::SelectableLabel::new(selected, label),
            );
            if resp.clicked() {
                self.section = s;
            }
        }
    }

    /// Position panel: identical inputs to `position_section`, just rewrapped
    /// so the heading/separator come from the panel header instead.
    fn position_panel(&mut self, ui: &mut egui::Ui) {
        let current = if self.config.overlay.monitor_id.is_empty() {
            "Automático (primario)".to_string()
        } else {
            monitor_label(&self.monitors, &self.config.overlay.monitor_id)
        };
        egui::ComboBox::from_label("Monitor")
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut self.config.overlay.monitor_id,
                    String::new(),
                    "Automático (primario)",
                );
                for m in &self.monitors {
                    ui.selectable_value(
                        &mut self.config.overlay.monitor_id,
                        m.id.clone(),
                        monitor_text(m),
                    );
                }
            });

        let mut grid = self.config.overlay.grid_cell != 0;
        ui.horizontal(|ui| {
            ui.radio_value(&mut grid, false, "Libre (arrastrar)");
            ui.radio_value(&mut grid, true, "Cuadrícula 3×3");
        });
        if !grid {
            self.config.overlay.grid_cell = 0;
        } else {
            if self.config.overlay.grid_cell == 0 {
                self.config.overlay.grid_cell = 5;
            }
            grid_picker(ui, &mut self.config.overlay.grid_cell);
        }

        ui.add_space(4.0);
        if self.config.overlay.grid_cell == 0 {
            ui.label(
                egui::RichText::new(format!(
                    "Posición actual: ({}, {})",
                    self.config.overlay.x, self.config.overlay.y
                ))
                .weak(),
            );
            ui.label(
                egui::RichText::new(
                    "Para reposicionar: Ctrl+Alt+E o «Editar posición» en la bandeja.",
                )
                .weak(),
            );
        }
    }

    /// Appearance panel: style + sizing + animation + theme — same controls as
    /// `appearance_section`, grouped under stronger labels for the sidebar layout.
    fn appearance_panel(&mut self, ui: &mut egui::Ui) {
        let current_style = self
            .styles
            .iter()
            .find(|(id, _)| *id == self.config.overlay.style)
            .map(|(_, name)| *name)
            .unwrap_or("keycap");
        egui::ComboBox::from_label("Estilo")
            .selected_text(current_style)
            .show_ui(ui, |ui| {
                for (id, name) in &self.styles {
                    ui.selectable_value(&mut self.config.overlay.style, (*id).to_string(), *name);
                }
            });

        ui.add(egui::Slider::new(&mut self.config.overlay.font_size, 12..=96).text("Tamaño (px)"));
        ui.add(
            egui::Slider::new(&mut self.config.overlay.duration_ms, 300..=5000)
                .text("Duración (ms)"),
        );
        ui.add(egui::Slider::new(&mut self.config.overlay.max_keys, 1..=20).text("Máx. teclas"));

        ui.add_space(10.0);
        ui.label(egui::RichText::new("Geometría del keycap").strong());
        ui.add(egui::Slider::new(&mut self.config.overlay.radius, 0.0..=24.0).text("Radio (px)"));
        ui.add(
            egui::Slider::new(&mut self.config.overlay.pad_x, 4.0..=32.0).text("Padding X (px)"),
        );
        ui.add(
            egui::Slider::new(&mut self.config.overlay.pad_y, 2.0..=24.0).text("Padding Y (px)"),
        );
        ui.add(egui::Slider::new(&mut self.config.overlay.gap, 0.0..=24.0).text("Separación (px)"));

        ui.add_space(10.0);
        ui.label(egui::RichText::new("Animación").strong());
        ui.add(
            egui::Slider::new(&mut self.config.overlay.fade_in_ms, 0..=600)
                .text("Fade in (ms, 0 = instantáneo)"),
        );
        ui.add(
            egui::Slider::new(&mut self.config.overlay.fade_out_ms, 0..=1500)
                .text("Fade out (ms, 0 = instantáneo)"),
        );
        ui.add(
            egui::Slider::new(&mut self.config.overlay.rise_px, 0.0..=40.0)
                .text("Subida al desvanecerse (px)"),
        );
        ui.checkbox(
            &mut self.config.overlay.keep_until_pushed,
            "Mantener teclas hasta que sean empujadas (sin fade-out)",
        );

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Colores").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Restablecer")
                    .on_hover_text("Volver a la paleta KeyCast por defecto")
                    .clicked()
                {
                    self.config.overlay.theme = crate::config::ThemeConfig::default();
                }
            });
        });
        theme_color(ui, "Fondo activo", &mut self.config.overlay.theme.lit_bg);
        theme_color(
            ui,
            "Borde activo",
            &mut self.config.overlay.theme.lit_border,
        );
        theme_color(
            ui,
            "Fondo en reposo",
            &mut self.config.overlay.theme.resting_bg,
        );
        theme_color(
            ui,
            "Borde en reposo",
            &mut self.config.overlay.theme.resting_border,
        );
        theme_color(ui, "Texto", &mut self.config.overlay.theme.text);
    }
}

/// Short label for a monitor id, e.g. `DISPLAY3 — 3440×1440 (primario)`. If the
/// saved monitor isn't currently connected, it's flagged as such.
fn monitor_label(monitors: &[Monitor], id: &str) -> String {
    monitors
        .iter()
        .find(|m| m.id == id)
        .map(monitor_text)
        .unwrap_or_else(|| format!("{} (desconectado)", short_id(id)))
}

fn monitor_text(m: &Monitor) -> String {
    format!(
        "{} — {}×{}{}",
        short_id(&m.id),
        m.width,
        m.height,
        if m.is_primary { " (primario)" } else { "" }
    )
}

/// Trim the `\\.\` device-path prefix for display.
fn short_id(id: &str) -> String {
    id.trim_start_matches(r"\\.\").to_string()
}

fn filter_label(mode: FilterMode) -> &'static str {
    match mode {
        FilterMode::All => "Todo",
        FilterMode::Hotkeys => "Solo atajos",
        FilterMode::Smart => "Smart",
    }
}

/// Color picker bound to a `[u8; 4]` straight RGBA tuple in the config.
fn theme_color(ui: &mut egui::Ui, label: &str, rgba: &mut [u8; 4]) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.color_edit_button_srgba_unmultiplied(rgba);
    });
}

/// A minimal editor for a `Vec<String>`: lists each entry with a remove button,
/// and a single-line input + "Agregar" at the bottom. Empty entries are not
/// stored. Self-contained so it can be reused for other blocklists later.
fn string_list_editor(ui: &mut egui::Ui, list: &mut Vec<String>, hint: &str) {
    // Persist the draft across frames via egui's per-id state.
    let draft_id = ui.make_persistent_id(("string_list_draft", hint));
    let mut draft: String = ui
        .ctx()
        .data_mut(|d| d.get_temp::<String>(draft_id).unwrap_or_default());

    let mut remove: Option<usize> = None;
    for (i, item) in list.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.text_edit_singleline(item);
            // Trash-can icon. egui ships NotoEmoji with its default fonts so
            // 🗑 renders out of the box. Frame-less + muted so it doesn't
            // dominate the row.
            let btn = egui::Button::new(
                egui::RichText::new("\u{1F5D1}") // 🗑 Wastebasket
                    .size(15.0)
                    .color(egui::Color32::from_gray(170)),
            )
            .frame(false)
            .min_size(egui::vec2(24.0, 22.0));
            if ui.add(btn).on_hover_text("Eliminar").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        list.remove(i);
    }

    ui.horizontal(|ui| {
        let resp = ui.add(egui::TextEdit::singleline(&mut draft).hint_text(hint));
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let add_click = ui.button("Agregar").clicked();
        if (enter || add_click) && !draft.trim().is_empty() {
            list.push(draft.trim().to_string());
            draft.clear();
        }
    });

    ui.ctx().data_mut(|d| d.insert_temp(draft_id, draft));
}

/// Full path to Windows Explorer (`%SystemRoot%\explorer.exe`), resolved via
/// `GetSystemWindowsDirectoryW` instead of the user-mutable `WINDIR` env var,
/// falling back to `C:\Windows` if the call fails.
fn explorer_path() -> std::path::PathBuf {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a writable UTF-16 buffer of length `buf.len()`.
    let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let windir = if len > 0 && len < buf.len() {
        std::ffi::OsString::from_wide(&buf[..len])
    } else {
        std::ffi::OsString::from(r"C:\Windows")
    };
    std::path::PathBuf::from(windir).join("explorer.exe")
}

/// Reveal the telemetry data folder in Explorer so the user can inspect or copy
/// the local `telemetry.jsonl`. Best-effort; silently ignored if it can't open.
fn open_data_folder() {
    if let Some(path) = crate::telemetry::log_path() {
        if let Some(dir) = path.parent() {
            let _ = std::process::Command::new(explorer_path()).arg(dir).spawn();
        }
    }
}

/// Delete the local telemetry log. Best-effort; missing file is fine.
fn delete_telemetry_log() {
    if let Some(path) = crate::telemetry::log_path() {
        let _ = std::fs::remove_file(path);
    }
}

/// Spanish label for a Smart per-app action.
fn smart_action_label(a: SmartAction) -> &'static str {
    match a {
        SmartAction::Show => "Mostrar todo",
        SmartAction::Hotkeys => "Solo atajos",
    }
}

/// Editor for Smart-mode per-app rules: each row is an executable + its action
/// (show all / hotkeys only) + a delete button, with an add row at the bottom.
/// New rules default to "show all" since the common case is whitelisting apps
/// where everything should be visible on top of a hotkeys-only default.
fn app_rules_editor(ui: &mut egui::Ui, rules: &mut Vec<AppRule>, hint: &str) {
    let draft_id = ui.make_persistent_id(("app_rules_draft", hint));
    let mut draft: String = ui
        .ctx()
        .data_mut(|d| d.get_temp::<String>(draft_id).unwrap_or_default());

    let mut remove: Option<usize> = None;
    for (i, rule) in rules.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut rule.app).desired_width(180.0));
            egui::ComboBox::from_id_source(("app_rule_action", i))
                .selected_text(smart_action_label(rule.action))
                .width(120.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut rule.action, SmartAction::Show, "Mostrar todo");
                    ui.selectable_value(&mut rule.action, SmartAction::Hotkeys, "Solo atajos");
                });
            let btn = egui::Button::new(
                egui::RichText::new("\u{1F5D1}") // 🗑 Wastebasket
                    .size(15.0)
                    .color(egui::Color32::from_gray(170)),
            )
            .frame(false)
            .min_size(egui::vec2(24.0, 22.0));
            if ui.add(btn).on_hover_text("Eliminar").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        rules.remove(i);
    }

    ui.horizontal(|ui| {
        let resp = ui.add(egui::TextEdit::singleline(&mut draft).hint_text(hint));
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let add_click = ui.button("Agregar").clicked();
        if (enter || add_click) && !draft.trim().is_empty() {
            rules.push(AppRule {
                app: draft.trim().to_string(),
                action: SmartAction::Show,
            });
            draft.clear();
        }
    });

    ui.ctx().data_mut(|d| d.insert_temp(draft_id, draft));
}

/// A 3×3 grid of buttons mapping to cells 1 (top-left) … 9 (bottom-right).
fn grid_picker(ui: &mut egui::Ui, cell: &mut u8) {
    let _ = Anchor::Center; // grid mode centers content; anchor is overridden at runtime
    ui.vertical(|ui| {
        for row in 0..3u8 {
            ui.horizontal(|ui| {
                for col in 0..3u8 {
                    let n = row * 3 + col + 1;
                    let selected = *cell == n;
                    if ui
                        .add(egui::SelectableLabel::new(selected, format!("  {n}  ")))
                        .clicked()
                    {
                        *cell = n;
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_path_is_absolute_and_ends_with_explorer() {
        let p = explorer_path();
        assert!(p.is_absolute(), "{p:?}");
        assert_eq!(p.file_name().and_then(|n| n.to_str()), Some("explorer.exe"));
    }
}
