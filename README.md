# KeyCast-rs

A keystroke visualizer for Windows, built in Rust. Born out of frustration with
existing tools that don't allow free-position overlay across multiple monitors
and lack proper privacy filtering for screen recordings.

## Status

🚧 **Early development.** Currently at Hito 1 (keyboard hook). See [Roadmap](#roadmap).

## Why another keystroke visualizer?

Existing options each fall short for the specific use case of recording QA test
videos on a multi-monitor setup:

- **Carnac** — abandoned since 2020, no per-pixel positioning
- **Keyviz** — only 9-position grid, can't drop overlay into an arbitrary screen region
- **KeyCastOW** — no precompiled binaries, last work in 2017
- **KeyPress OSD** — freemium with feature gates

KeyCast-rs aims to be: native, fast, free, open source, with **pixel-exact
positioning** across **any monitor** and **smart privacy filtering** (auto-hide
in password managers and terminals).

## Planned features

- ✅ System-wide low-level keyboard hook
- ⏳ Transparent click-through overlay window
- ⏳ Pixel-exact positioning, drag-to-position editor
- ⏳ Multi-monitor with proper virtual-coordinate handling
- ⏳ Privacy modes: All / Hotkeys-only / Smart (per-app blocklist)
- ⏳ Multiple visual styles (Minimal, Keycap, Pill)
- ⏳ Settings UI with live preview
- ⏳ System tray with quick toggles
- ⏳ Global hotkey to instantly pause/resume

## Architecture

Three threads coordinated by `crossbeam-channel`:

```
┌─────────────────┐    HookEvent     ┌─────────────────┐   RenderCommand   ┌─────────────────┐
│  Hook thread    │ ───────────────► │  Logic thread   │ ────────────────► │ Overlay thread  │
│ WH_KEYBOARD_LL  │                  │  Filter rules   │                   │  winit + skia   │
└─────────────────┘                  └─────────────────┘                   └─────────────────┘
        ▲                                     ▲                                     ▲
        │                                     │                                     │
        └─── Win32 message pump               │                                     │
                                              │                            ┌────────┴────────┐
                                              └────── UiCommand ─────────  │ Settings + tray │
                                                                           │  eframe + egui  │
                                                                           └─────────────────┘
```

See `src/` for module layout. Each subdirectory has a `mod.rs` documenting its
responsibility.

## Build

Requires Rust 1.75+ and the MSVC toolchain on Windows.

```pwsh
# Development build (console visible, debug logging)
cargo run

# Release build (no console window, optimized)
cargo build --release
# Binary will be at: target\release\keycast.exe
```

For verbose logs during development:

```pwsh
$env:RUST_LOG="debug"; cargo run
```

## Configuration

Configuration lives at `%APPDATA%\KeyCast\config.toml` and is auto-created on
first run. You can edit it by hand — KeyCast tolerates malformed files and
falls back to defaults rather than crashing.

## Roadmap

Each hito (milestone) leaves the project in a runnable state.

- [x] **Hito 1** — Project skeleton + keyboard hook printing to stdout
- [ ] **Hito 2** — Transparent click-through overlay window (no content yet)
- [ ] **Hito 3** — Hook → overlay wired up, last keystroke shown on screen
- [ ] **Hito 4** — Multi-monitor support + drag-to-position
- [ ] **Hito 5** — Settings UI (egui) + system tray icon
- [ ] **Hito 6** — Privacy filters: Hotkeys mode + per-app blocklist
- [ ] **Hito 7** — Style presets with live preview
- [ ] **Hito 8** — Polish: auto-start option, portable .exe distribution

## License

MIT — see [LICENSE](LICENSE).
