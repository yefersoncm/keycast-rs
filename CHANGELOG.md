# Changelog

All notable changes to KeyCast are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres
to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-06-13

First packaged release. A system-wide keyboard hook drives a transparent,
click-through overlay that shows the keys you press as fading keycaps,
positionable anywhere across multiple monitors, with privacy filtering for screen
recordings.

### Added

- **Capture & overlay** — system-wide low-level keyboard hook (`WH_KEYBOARD_LL`)
  feeding a transparent, click-through, always-on-top overlay (winit + tiny-skia,
  per-pixel alpha via `UpdateLayeredWindow`).
- **Labels** — layout-aware (real symbols, upper/lowercase, AltGr) via
  `ToUnicodeEx`; press/release "held" state; rapid-tap `×N` coalescing; friendly
  media / volume / browser / app-launcher key names.
- **Positioning** — pixel-exact free drag-to-place plus a 3×3 grid of presets per
  monitor; multi-monitor virtual-coordinate handling with off-screen recovery;
  hot-plug aware (relocates if its monitor is unplugged).
- **Tray & settings** — system tray (pause, clean quit, settings, edit-position)
  and an egui settings window (a separate `--settings` process) with autosave and
  live-apply for nearly every setting.
- **Customization** — theme colors, keycap geometry, animation timings, modifier
  coalescing, persistent-keys mode, and seven visual styles (Minimal, Keycap,
  Pill, Elevated, Mechanical, Outline, Solid).
- **Global hotkeys** — pause/resume (`Ctrl+Alt+P`), clear (`Ctrl+Alt+C`), and
  one-shot edit-position (`Ctrl+Alt+E`).
- **Privacy** — per-app (executable) and window-title blocklists (absolute gates
  active in every mode), plus a "Smart" per-app mode (show-all vs hotkeys-only)
  with a configurable default.
- **Telemetry** — optional, privacy-first, **off by default**; anonymous and
  local-first; never records keystrokes, window titles, or app names. See
  [PRIVACY.md](PRIVACY.md).
- **Start with Windows** — per-user `Run` registry key, toggled in *Settings →
  General*.
- **Portable mode** — a `keycast.portable` marker next to the executable keeps
  `config.toml` and the telemetry log beside the .exe instead of `%APPDATA%`.
- **Self-contained binary** — the release `.exe` embeds an icon, version info, and
  an application manifest (Per-Monitor-V2 DPI, `asInvoker`); the MSVC VCRuntime is
  linked statically, so it runs without the Visual C++ Redistributable.
- **Single-instance guard** — a second launch exits cleanly instead of stacking a
  second keyboard hook and overlay.
- **Packaging** — `dist.ps1` builds a versioned, portable release zip with a
  SHA-256 checksum.

[0.2.0]: https://github.com/yefersoncm/keycast-rs/releases/tag/v0.2.0
