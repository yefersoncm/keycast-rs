// Hide console window on Windows in release builds.
// In debug builds we keep it visible so we can see println!/log output.
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use anyhow::Result;

mod app;
mod config;
mod events;
mod filter;
mod hook;
mod monitors;
mod overlay;
mod ui;

fn main() -> Result<()> {
    // Initialize logger: RUST_LOG=debug cargo run for verbose output
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info"),
    )
    .init();

    log::info!("KeyCast-rs starting (v{})", env!("CARGO_PKG_VERSION"));

    // Load configuration from %APPDATA%\KeyCast\config.toml (or defaults)
    let config = config::Config::load_or_default()?;
    log::debug!("Loaded config: {:?}", config);

    // Hand off to the app coordinator which sets up all threads and runs the UI event loop
    app::run(config)
}
