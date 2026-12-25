# Features and roadmap

[← Back to the README](../README.md)

## Features

- ✅ System-wide low-level keyboard hook
- ✅ Transparent click-through overlay window (per-pixel alpha, always on top)
- ✅ Keystrokes shown as keycaps that fade out
- ✅ On-screen keyboard mode: faithful Logitech MX Keys Mini layout with
  simultaneous held-key lighting, combo banner, SVG top-row icons, selectable
  legends, Caps Lock LED, drag/resize/minimize, and close
- ✅ Generic on-screen keyboards (English US, Spanish Latin America, Spanish Spain)
  with physical-position lighting, an on-demand numeric keypad, Caps / Num /
  Scroll Lock LEDs, and an automatic layout choice (MX Keys Mini detected over
  HID++, otherwise the active Windows keyboard layout)
- ✅ Keyboard battery percentage (on click) and Easy-Switch channel LEDs read
  directly over Logitech HID++ 2.0
- ✅ `fn` key deduction, `fn` lock indicator + banner, and HID++ diverted
  top-row keys
- ✅ Instant display-mode switching from the system tray (`Teclas sueltas` /
  `Teclado`) and global hotkey (`Ctrl+Alt+K`)
- ✅ Layout-aware labels: real symbols, upper/lowercase, and AltGr (e.g. `~`, `{`, `ñ`)
- ✅ Press/release state — a held key stays lit until released, then fades
- ✅ Configurable behavior: result vs. combination labels, lone-modifier display,
  rapid-tap counter (`×N`), and max keys shown
- ✅ Pixel-exact positioning: drag-to-position + a 3×3 grid of presets per monitor
- ✅ Multi-monitor with virtual-coordinate handling (off-screen positions recovered)
- ✅ System tray with quick toggles (pause keystrokes, display mode, clean quit, open settings)
- ✅ Settings window (egui, macOS-style sidebar layout) with autosave + live-apply
- ✅ Hot-plug aware: relocates if its monitor is disconnected at runtime
- ✅ Customization: colors (theme), keycap geometry (radius/padding/gap),
  animation timings (fade in/out, rise), modifier coalescing, persistent keys
- ✅ Global hotkeys: pause/resume + clear overlay + edit position + display mode (configurable)
- ✅ Media keys: friendly labels for Vol±, Mute, Play/Pause, Next/Prev,
  browser navigation, app launchers
- ✅ Privacy: per-app (executable) and window-title blocklists — absolute gates
  that silence the overlay in any mode, live-reloaded from the settings window
- ✅ Privacy "Smart" mode: per-app rules (show-all vs hotkeys-only per executable) with a configurable default
- ✅ Multiple visual styles (Minimal, Keycap, Pill, Elevated, Mechanical, Outline, Solid), live-applied to the overlay
- ✅ "Edit position" mode: one-shot drag from anywhere (Ctrl+Alt+E or tray) with a live-coordinates plate
- ✅ Optional privacy-first telemetry (off by default, anonymous, local-first; never keystrokes/titles/app names — see [PRIVACY.md](../PRIVACY.md))
- ✅ Single-instance: a second launch bows out cleanly instead of stacking a duplicate keyboard hook and overlay

## Roadmap

Each hito (milestone) leaves the project in a runnable state.

- [x] **Hito 1** — Project skeleton + keyboard hook printing to stdout
- [x] **Hito 2** — Transparent click-through overlay window (winit + tiny-skia,
  presented with per-pixel alpha via `UpdateLayeredWindow`)
- [x] **Hito 3** — Hook → overlay wired up, keystrokes shown on screen as fading
  keycaps. Includes refinements beyond the original scope: layout-aware labels
  (`ToUnicodeEx`), press/release "held" state, and the configurable behavior
  flags listed under [Configuration](configuration.md).
- [x] **Hito 4** — Multi-monitor support (real enumeration + off-screen recovery),
  drag-to-position via a grab handle, and a 3×3 grid of preset positions per
  monitor. Configurable via `grid_cell`/`drag_enabled` or launch flags
  (`--1`..`--9`, `--free`, `--dragDisabled`).
- [x] **Hito 5** — Settings UI (egui) + system tray icon. Tray icon (privacy
  pause + clean Salir + Ajustes… + Editar posición), a sidebar-layout settings
  window (separate `--settings` process, autosave to `config.toml`) with
  live-apply for every setting — colors, geometry, animation, fade timings,
  modifier coalescing, persistent keys, position/grid/monitor, font size, drag
  toggle, blocklists, **and now `label_mode` / `show_modifiers_alone`**. Global
  hotkeys for pause/resume, clear, and **edit-position** (`Ctrl+Alt+E`): a
  one-shot drag-from-anywhere mode with a live-coordinates plate. Hot-plug aware.
- [x] **Hito 6** — Privacy: per-app executable blocklist (foreground process →
  `.exe`), an absolute gate active in every mode and live-reloaded.
- [x] **Hito 7** — Style presets that render live on the overlay: Minimal,
  Keycap, Pill, Elevated, Mechanical, Outline, and Solid, selectable from the
  settings window (paint-per-style pipeline).
- [x] **Privacy "Smart" mode** — per-app rules (show-all vs. hotkeys-only per
  executable) with a configurable default, on top of the absolute blocklists.
- [x] **Telemetry (opt-in, privacy-first)** — off by default, anonymous, and
  local-first; never records keystrokes, window titles, or app names. See
  [PRIVACY.md](../PRIVACY.md).
- [x] **Hito 8** — Polish & distribution:
  - [x] Start with Windows (per-user `Run` registry key, toggle in *General*)
  - [x] Portable mode (config + telemetry beside the .exe via a
    `keycast.portable` marker)
  - [x] Dead-code cleanup (no build warnings) and docs refresh
  - [x] Self-contained release binary — embedded icon + version info + app
    manifest (Per-Monitor-V2 DPI, `asInvoker`), MSVC VCRuntime linked statically
    (runs without the VC++ Redistributable)
  - [x] Single-instance guard — a second launch (e.g. start-with-Windows *and* a
    manual run) exits cleanly instead of stacking a second keyboard hook and
    overlay (the `--settings` window is exempt)
  - [x] Packaged release — `dist.ps1` builds a versioned, portable zip
    (`keycast-<version>-windows-x64.zip`) with the .exe, README, PRIVACY,
    CHANGELOG, and a SHA-256 checksum
- [x] **Hito 9** — Distribution automation:
  - [x] CI (`.github/workflows/ci.yml`) — `cargo fmt --check`, `clippy -D warnings`,
    and tests on every push / PR (Windows runner)
  - [x] Tag-driven release (`.github/workflows/release.yml`) — on `git push` of a
    `vX.Y.Z` tag: build, test, package the portable zip **and** the installer,
    compute SHA-256 checksums, and publish a GitHub Release
  - [x] Installer — Inno Setup (`installer/keycast.iss`), per-user, with shortcuts,
    an optional start-with-Windows task, and a clean uninstaller
  - [x] Code-signing ready — Azure Trusted Signing wired into the release workflow,
    gated on secrets so it stays off until provisioned (see [SIGNING.md](../SIGNING.md))
  - [x] winget manifests prepared ([`winget/`](../winget/), [WINGET.md](../WINGET.md)) —
    submission deferred until the repo / a release is public
- [x] **Hito 10** — Special / multimedia key precision (characterised on a Lenovo
  ThinkPad T14 Gen 6 — see [the key-labeling notes](configuration.md#how-keys-are-labeled)):
  - [x] Microphone-mute labeled `Mic` (by scan code under the `VK 0xFF` placeholder)
  - [x] Auto-repeat suppression (a held key no longer floods the overlay)
  - [x] Brightness shown as `Brillo X%` via the Windows brightness-change event
    (the keys are firmware-absorbed; reflected by effect)
  - [x] Power mode shown as `Rendimiento: …` via the effective-power-mode event
    (e.g. Fn+F8)
  - [x] `examples/input_probe.rs` diagnostic for discovering key delivery / scan
    codes on other hardware
  - Raw Input (HID) for external keyboards was evaluated and **declined**: media /
    volume keys already arrive as virtual keys on essentially all keyboards, so a
    HID listener would mostly double-count them
- [x] **On-screen keyboard mode** — Logitech MX Keys Mini compact 75% US layout:
  - [x] Simultaneous held-key lighting (~120 ms release fade), combo banner, SVG
    top-row icons, and live Caps Lock LED
  - [x] Top-bar legend switcher (`real` as printed, `windows`, `mac`), minimize
    to top bar, and close (`X`)
  - [x] Mode switching via tray menu (*Teclas sueltas* / *Teclado*), global
    hotkey (`Ctrl+Alt+K`), and Settings — all kept in sync
  - [x] Logitech HID++ 2.0 integration (Logi Bolt receiver; direct Bluetooth
    implemented but untested):
    battery level (percentage on click for 5 s), Easy-Switch channel LEDs on
    `F1`–`F3`, `fn` lock padlock + `F-Keys` / `Media Keys` banner, and diverted
    top-row keys
  - [x] `fn` key deduction from `fn`+arrows, `Insert`, and `fn` lock state
  - [x] Free drag across monitors and bottom-right corner resize (`0.5×`–`4×`)
    with hover glow
  - [x] Generic keyboards — English US, Spanish Latin America, and Spanish Spain
    TKL layouts lit by scan code, numeric keypad on first use
    (`keyboard_numpad`), Caps / Num / Scroll Lock LEDs, and `keyboard_layout =
    "auto"` (MX Keys Mini detected over HID++, otherwise the active Windows
    layout)
