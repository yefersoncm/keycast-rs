// Hide console window on Windows in release builds.
// In debug builds we keep it visible so we can see println!/log output.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use anyhow::Result;

mod app;
mod autostart;
mod battery;
mod brightness;
mod config;
mod events;
mod filter;
mod hook;
mod hotkeys;
mod keyboard;
mod monitors;
mod overlay;
mod power_mode;
mod single_instance;
mod telemetry;
mod ui;

fn main() -> Result<()> {
    // Initialize logger: RUST_LOG=debug cargo run for verbose output
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // Settings window runs as a separate process (launched from the tray), so a
    // second eframe/winit event loop never shares the overlay process. Detect the
    // flag before any of the overlay/hook setup and hand off to the UI instead.
    if std::env::args().skip(1).any(|a| a == "--settings") {
        log::info!("Launching settings window (--settings)");
        return ui::settings::run();
    }

    // Only one overlay process per session: a second launch (e.g. start-with-Windows
    // plus a manual run) would stack a second keyboard hook and a second overlay.
    // The `--settings` subprocess handled above never reaches this, so it's exempt.
    let _single_instance = match single_instance::try_acquire() {
        Some(guard) => guard,
        None => {
            log::info!("Another KeyCast instance is already running; exiting this one.");
            return Ok(());
        }
    };

    log::info!("KeyCast-rs starting (v{})", env!("CARGO_PKG_VERSION"));

    // Load configuration from %APPDATA%\KeyCast\config.toml (or defaults)
    let mut config = config::Config::load_or_default()?;
    apply_cli_overrides(&mut config, std::env::args());
    log::debug!(
        "Loaded config: filter_mode={:?} app_blocklist={} title_blocklist={} app_rules={}",
        config.filter.mode,
        config.filter.app_blocklist.len(),
        config.filter.window_title_blocklist.len(),
        config.filter.app_rules.len(),
    );

    // Optional, privacy-first telemetry. The sink is a hard no-op unless the
    // user has explicitly opted in (off by default). We still install the panic
    // hook so a crash is recorded *if* telemetry is active — never otherwise.
    let telemetry = telemetry::Telemetry::from_config(
        &config.telemetry,
        telemetry::log_path().unwrap_or_default(),
    );
    telemetry::install_panic_hook(telemetry.clone());
    let started = std::time::Instant::now();
    if telemetry.is_active() {
        telemetry.prune_old_entries(config.telemetry.retention_days);
        log::info!("Telemetry is enabled (anonymous, local). See PRIVACY.md.");
        let monitors = monitors::enumerate().map(|m| m.len()).unwrap_or(0);
        telemetry.record(telemetry::Event::AppStarted {
            os: telemetry::os(),
            arch: telemetry::arch(),
            lang: telemetry::lang(),
            monitors: telemetry::count_bucket(monitors),
        });
        telemetry.record(telemetry::Event::snapshot(&config));
    }

    // Hand off to the app coordinator which sets up all threads and runs the UI event loop
    let result = app::run(config, telemetry.clone());

    if telemetry.is_active() {
        telemetry.record(telemetry::Event::SessionEnded {
            duration: telemetry::duration_bucket(started.elapsed().as_secs()),
        });
    }
    result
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
