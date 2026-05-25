# KeyCast-rs

A keystroke visualizer for Windows, built in Rust. Born out of frustration with
existing tools that don't allow free-position overlay across multiple monitors
and lack proper privacy filtering for screen recordings.

## Status

🚧 **Early development.** Hitos 1–4 complete: a system-wide keyboard hook feeds a
transparent, click-through overlay that shows the keys you press as fading
keycaps, positionable anywhere across multiple monitors. A system-tray icon
provides a privacy pause and a clean quit (Hito 5, in progress). Beyond the base
milestones, labels are layout-aware (correct symbols, case, and AltGr on non-US
keyboards) and keys reflect their physical press/release state. See
[Roadmap](#roadmap).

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
- ✅ Transparent click-through overlay window (per-pixel alpha, always on top)
- ✅ Keystrokes shown as keycaps that fade out
- ✅ Layout-aware labels: real symbols, upper/lowercase, and AltGr (e.g. `~`, `{`, `ñ`)
- ✅ Press/release state — a held key stays lit until released, then fades
- ✅ Configurable behavior: result vs. combination labels, lone-modifier display,
  rapid-tap counter (`×N`), and max keys shown
- ✅ Pixel-exact positioning: drag-to-position + a 3×3 grid of presets per monitor
- ✅ Multi-monitor with virtual-coordinate handling (off-screen positions recovered)
- ✅ System tray with quick toggles (pause keystrokes, clean quit)
- ⏳ Privacy modes: All / Hotkeys-only / Smart (per-app blocklist)
- ⏳ Multiple visual styles (Minimal, Keycap, Pill)
- ⏳ Settings UI with live preview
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
falls back to defaults rather than crashing. (A settings UI lands in Hito 5; for
now the file is the source of truth, so edit it and restart.)

Key options under `[overlay]`:

| Field | Default | Meaning |
|-------|---------|---------|
| `x`, `y` | `100`, `100` | Overlay position in virtual-desktop coordinates. |
| `anchor` | `BottomLeft` | Where the keycap row sits inside the overlay. |
| `duration_ms` | `1500` | Minimum dwell: a tap stays this long before fading; a held key stays until released. |
| `font_size` | `32` | Keycap text size in pixels. |
| `label_mode` | `result` | `result` shows the produced character (`~`, `A`, `!`); `combination` shows the physical keys (`AltGr++`, `Shift+1`). |
| `show_modifiers_alone` | `false` | Show Shift/Ctrl/Alt/Win/AltGr as their own keycap when pressed alone. |
| `count_taps` | `true` | Coalesce consecutive rapid taps of the same key into `×N`. |
| `max_keys` | `8` | Max keycaps shown at once. Set to `1` to show only the last key/combo. |
| `grid_cell` | `0` | `1`–`9` snaps the overlay to a 3×3 grid cell of the monitor (keys centered in the cell); `0` = free positioning via `x`/`y`. |
| `drag_enabled` | `true` | Allow dragging the overlay to a custom spot (a grab handle is shown). Disable to lock it. |

### How keys are labeled

Labels are resolved against your **active keyboard layout** (via `ToUnicodeEx`),
so they show the character a key actually produces — correct symbols, upper- and
lowercase (following Shift + CapsLock), and AltGr levels on non-US layouts. For
example, on a Spanish layout you'll see `~`, `{`, and `ñ` rather than raw key
codes. The translation is read-only, so it never swallows the foreground app's
dead keys (e.g. accents).

- **`label_mode`** chooses whether a modifier that *produces* a character is
  folded into it (`result`: `AltGr++` → `~`, `Shift+1` → `!`) or shown as the
  physical combination (`combination`: `AltGr++`, `Shift+1`). Plain shortcuts
  like `Ctrl+C` look the same either way. AltGr is rendered as `AltGr+…`, not
  `Ctrl+Alt+…`.
- **Press vs. release** — a key is drawn lit while held and only begins fading
  once released, so the overlay reflects what's physically down. Auto-repeat is
  ignored; rapid consecutive taps of the same key collapse into `×N`.
- **Special keys** — non-character keys get readable names (`Enter`, `↑`, `F5`,
  `PgUp`). The `Fn` key (which Windows reports as the unassigned code `0xFF`) is
  labeled `Fn` instead of a raw hex code.

### Positioning

The overlay can sit anywhere across your monitors (virtual-desktop coordinates;
an off-screen saved position is rescued onto a connected monitor at startup).
Two complementary ways to place it:

- **3×3 grid presets** — each monitor is divided into 9 cells; set `grid_cell`
  (`1` = top-left … `5` = center … `9` = bottom-right) and the keys are centered
  in that cell. The position re-centers automatically if the resolution changes.
- **Free drag** — when `drag_enabled`, a small grab handle appears; drag it to
  place the overlay anywhere. The position is saved and switches to free mode.

For quick experiments these can be set as **launch flags** (session-only,
override the config):

```pwsh
cargo run -- --5            # snap to grid cell 5 (center)
cargo run -- --free         # free positioning (use saved x/y)
cargo run -- --dragDisabled # lock position (no handle, fully click-through)
```

## Roadmap

Each hito (milestone) leaves the project in a runnable state.

- [x] **Hito 1** — Project skeleton + keyboard hook printing to stdout
- [x] **Hito 2** — Transparent click-through overlay window (winit + tiny-skia,
  presented with per-pixel alpha via `UpdateLayeredWindow`)
- [x] **Hito 3** — Hook → overlay wired up, keystrokes shown on screen as fading
  keycaps. Includes refinements beyond the original scope: layout-aware labels
  (`ToUnicodeEx`), press/release "held" state, and the configurable behavior
  flags listed under [Configuration](#configuration).
- [x] **Hito 4** — Multi-monitor support (real enumeration + off-screen recovery),
  drag-to-position via a grab handle, and a 3×3 grid of preset positions per
  monitor. Configurable via `grid_cell`/`drag_enabled` or launch flags
  (`--1`..`--9`, `--free`, `--dragDisabled`).
- [ ] **Hito 5** — Settings UI (egui) + system tray icon. *In progress:* the
  tray icon landed — right-click for a "Mostrar teclas" privacy pause and a clean
  **Salir** (uninstalls the hook and joins the worker threads). Next: the egui
  settings window, run as a separate `--settings` process that edits
  `config.toml` and is applied live.
- [ ] **Hito 6** — Privacy filters: Hotkeys mode + per-app blocklist
- [ ] **Hito 7** — Style presets with live preview
- [ ] **Hito 8** — Polish: auto-start option, portable .exe distribution

## License

MIT — see [LICENSE](LICENSE).
