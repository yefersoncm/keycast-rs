// Hide console window on Windows in release builds.
// In debug builds we keep it visible so we can see println!/log output.
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use anyhow::Result;

mod app;
mod config;
mod events;
mod filter;
mod hook;
mod hotkeys;
mod monitors;
mod overlay;
mod ui;

fn main() -> Result<()> {
    // Initialize logger: RUST_LOG=debug cargo run for verbose output
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info"),
    )
    .init();

    // Settings window runs as a separate process (launched from the tray), so a
    // second eframe/winit event loop never shares the overlay process. Detect the
    // flag before any of the overlay/hook setup and hand off to the UI instead.
    if std::env::args().skip(1).any(|a| a == "--settings") {
        log::info!("Launching settings window (--settings)");
        return ui::settings::run();
    }

    log::info!("KeyCast-rs starting (v{})", env!("CARGO_PKG_VERSION"));

    // Load configuration from %APPDATA%\KeyCast\config.toml (or defaults)
    let mut config = config::Config::load_or_default()?;
    apply_cli_overrides(&mut config, std::env::args());
    log::debug!("Loaded config: {:?}", config);

    // Hand off to the app coordinator which sets up all threads and runs the UI event loop
    app::run(config)
}

/// Apply launch-flag overrides on top of the loaded config (session-only; not
/// persisted). Supported:
///   --1 .. --9      place the overlay on that 3x3 grid cell of the monitor
///   --free          free positioning (use saved x/y instead of a grid cell)
///   --dragDisabled  lock the overlay so it can't be dragged
///   --dragEnabled   allow dragging (the default)
fn apply_cli_overrides(config: &mut config::Config, args: impl Iterator<Item = String>) {
    for arg in args.skip(1) {
        match arg.trim_start_matches("--") {
            "dragDisabled" | "drag-disabled" => config.overlay.drag_enabled = false,
            "dragEnabled" | "drag-enabled" => config.overlay.drag_enabled = true,
            "free" => config.overlay.grid_cell = 0,
            n @ ("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
                config.overlay.grid_cell = n.parse().unwrap();
            }
            other => log::warn!("Ignoring unknown launch flag: --{other}"),
        }
    }
}
