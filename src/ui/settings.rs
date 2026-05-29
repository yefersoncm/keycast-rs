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
use crate::filter::FilterMode;
use crate::monitors::{self, Monitor};

/// How long after the last edit we wait before writing to disk. Debounces slider
/// drags so we don't rewrite `config.toml` dozens of times per second.
const SAVE_DEBOUNCE: Duration = Duration::from_millis(400);

/// Launch the settings window. Blocks until the window is closed.
pub fn run() -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("KeyCast — Ajustes")
            .with_inner_size([440.0, 640.0])
            .with_min_inner_size([380.0, 420.0]),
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
        }
    }

    fn position_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Posición");

        // Monitor picker. Empty id = automatic (primary).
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

        // Placement: free (drag) vs a 3x3 grid cell.
        let mut grid = self.config.overlay.grid_cell != 0;
        ui.horizontal(|ui| {
            ui.radio_value(&mut grid, false, "Libre (arrastrar)");
            ui.radio_value(&mut grid, true, "Cuadrícula 3×3");
        });
        if !grid {
            self.config.overlay.grid_cell = 0;
        } else {
            if self.config.overlay.grid_cell == 0 {
                self.config.overlay.grid_cell = 5; // default to center
            }
            grid_picker(ui, &mut self.config.overlay.grid_cell);
        }

        ui.add_space(2.0);
        if self.config.overlay.grid_cell == 0 {
            ui.label(
                egui::RichText::new(format!(
                    "Posición actual: ({}, {})",
                    self.config.overlay.x, self.config.overlay.y
                ))
                .weak(),
            );
            // Wiring this to the live overlay needs IPC; arrives in Hito 5c.
            ui.add_enabled(false, egui::Button::new("Editar posición en pantalla"))
                .on_disabled_hover_text("Llega en Hito 5c");
        }
    }

    fn appearance_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Apariencia");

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
                    ui.selectable_value(
                        &mut self.config.overlay.style,
                        (*id).to_string(),
                        *name,
                    );
                }
            });
        ui.label(egui::RichText::new("El estilo se aplicará en Hito 7").weak());

        ui.add(egui::Slider::new(&mut self.config.overlay.font_size, 12..=96).text("Tamaño (px)"));
        ui.add(
            egui::Slider::new(&mut self.config.overlay.duration_ms, 300..=5000)
                .text("Duración (ms)"),
        );
        ui.add(egui::Slider::new(&mut self.config.overlay.max_keys, 1..=20).text("Máx. teclas"));
    }

    fn labels_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Etiquetas");
        ui.horizontal(|ui| {
            ui.label("Modo:");
            ui.radio_value(&mut self.config.overlay.label_mode, LabelMode::Result, "result");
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
    }

    fn privacy_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Privacidad");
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
                egui::RichText::new("La lista de apps de Smart llega en Hito 6").weak(),
            );
        }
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
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.position_section(ui);
                ui.separator();
                self.appearance_section(ui);
                ui.separator();
                self.labels_section(ui);
                ui.separator();
                self.privacy_section(ui);
            });
        });

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&self.status).weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new("Cambios al instante · autoguardado").weak(),
                    );
                });
            });
        });

        self.autosave(ctx);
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
