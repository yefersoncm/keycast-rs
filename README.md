# KeyCast-rs

A keystroke visualizer for Windows, built in Rust. Born out of frustration with
existing tools that don't allow free-position overlay across multiple monitors
and lack proper privacy filtering for screen recordings.

## Status

🚧 **Active development.** Hitos 1–10 complete (through polish, distribution, CI /
release automation, and special-key precision). A system-wide keyboard hook feeds a transparent, click-through overlay
that shows the keys you press as fading keycaps, positionable anywhere across
multiple monitors, with seven visual styles, Smart per-app privacy, optional
start-with-Windows, and a portable mode.
The tray icon offers a privacy pause + clean quit + Ajustes…, and the egui
settings window autosaves to `config.toml` with **live-apply** for nearly
every setting — colors, geometry, animation, fade durations, modifier
coalescing, persistent-keys mode, position/grid/monitor, font size, drag
toggle, and the privacy blocklists. Global hotkeys instantly pause/resume
(`Ctrl+Alt+P`) and clear the overlay (`Ctrl+Alt+C`). The overlay also
relocates itself if its monitor gets unplugged. Labels are layout-aware
(correct symbols, case, and AltGr on non-US keyboards), include media keys
(Vol±, Mute, Play/Pause, etc.) and keys reflect their physical
press/release state. See [Roadmap](#roadmap).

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
- ✅ System tray with quick toggles (pause keystrokes, clean quit, open settings)
- ✅ Settings window (egui, macOS-style sidebar layout) with autosave + live-apply
- ✅ Hot-plug aware: relocates if its monitor is disconnected at runtime
- ✅ Customization: colors (theme), keycap geometry (radius/padding/gap),
  animation timings (fade in/out, rise), modifier coalescing, persistent keys
- ✅ Global hotkeys: pause/resume + clear overlay (configurable)
- ✅ Media keys: friendly labels for Vol±, Mute, Play/Pause, Next/Prev,
  browser navigation, app launchers
- ✅ Privacy: per-app (executable) and window-title blocklists — absolute gates
  that silence the overlay in any mode, live-reloaded from the settings window
- ✅ Privacy "Smart" mode: per-app rules (show-all vs hotkeys-only per executable) with a configurable default
- ✅ Multiple visual styles (Minimal, Keycap, Pill, Elevated, Mechanical, Outline, Solid), live-applied to the overlay
- ✅ "Edit position" mode: one-shot drag from anywhere (Ctrl+Alt+E or tray) with a live-coordinates plate
- ✅ Optional privacy-first telemetry (off by default, anonymous, local-first; never keystrokes/titles/app names — see [PRIVACY.md](PRIVACY.md))
- ✅ Single-instance: a second launch bows out cleanly instead of stacking a duplicate keyboard hook and overlay

## Architecture

Three threads coordinated by `crossbeam-channel`:

```
┌─────────────────┐    HookEvent     ┌─────────────────┐   RenderCommand   ┌─────────────────┐
│  Hook thread    │ ───────────────► │  Logic thread   │ ────────────────► │ Overlay thread  │
│ WH_KEYBOARD_LL  │                  │  Filter rules   │                   │  winit + skia   │
└─────────────────┘                  └─────────────────┘                   └─────────────────┘
        ▲                                                                          ▲
        │                                                                          │
        └─── Win32 message pump                                          ┌─────────┴───────┐
                                                                         │ Settings + tray │
   The settings window is a separate `--settings` process; it shares     │  eframe + egui  │
   state with the overlay through `config.toml` (no in-process channel).  └─────────────────┘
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

### The release binary

`cargo build --release` produces a self-contained `target\release\keycast.exe`:

- **Embedded icon + version info** — the executable carries the KeyCast icon and
  fills in *Properties → Details* (product name, version, company), generated at
  build time by `build.rs` from the same vector icon used for the tray.
- **Application manifest** — declares Per-Monitor-V2 DPI awareness (crisp overlay
  on scaled / multi-monitor setups) and `asInvoker` (no administrator rights and
  no UAC prompt — a low-level keyboard hook does not need elevation).
- **No VC++ Redistributable required** — the MSVC C runtime (VCRuntime) is linked
  statically, so the binary runs on a clean Windows install. The UCRT stays
  dynamic (it ships with Windows 10/11).

These resources come from `build.rs` (Windows-only, via the `winresource` and
`static_vcruntime` build dependencies). After changing the icon design, regenerate
the embedded `assets\keycast.ico` with
`cargo test ui::icon::tests::dump_ico -- --ignored --nocapture`.

### Packaging a release

`dist.ps1` produces a versioned, portable distribution zip:

```pwsh
pwsh -File dist.ps1             # build + package the portable zip
pwsh -File dist.ps1 -NoBuild    # package the existing target\release\keycast.exe
pwsh -File dist.ps1 -Installer  # also build the Inno Setup installer (.exe)
```

It builds the release binary, stages it with the docs (`README.md`, `PRIVACY.md`,
`LICENSE`, `CHANGELOG.md`) plus a `keycast.portable` marker, and writes
`target\dist\keycast-<version>-windows-x64.zip` together with a
`...zip.sha256` checksum. The package is **portable by default** — `config.toml`
and the (opt-in) telemetry log live next to the .exe; delete the `keycast.portable`
marker after extracting to switch to `%APPDATA%\KeyCast` instead.

**Installer** — `-Installer` (or building `installer\keycast.iss` directly with the
[Inno Setup](https://jrsoftware.org/isinfo.php) compiler `iscc`) produces
`keycast-<version>-setup.exe`: a **per-user** install (no admin / no UAC) into
`%LocalAppData%\Programs\KeyCast` with a Start-menu shortcut, an optional desktop
icon, an optional "start with Windows" task, and a clean uninstaller. The portable
zip and the installer are both produced; the zip stays the no-install option.

### First run on Windows

KeyCast is a small, unsigned, open-source binary, so the first time you run it
Windows may warn you:

- **SmartScreen** ("Windows protected your PC", *unknown publisher*) — click
  **More info → Run anyway**. The warning appears because the file hasn't built up
  download reputation yet, not because anything is wrong.
- **Antivirus** — KeyCast installs a global keyboard hook (that is *how* it sees
  the keys you press in order to draw them), the same Windows API that keyloggers
  use, so heuristic scanners may flag it. KeyCast is open source and **never sends
  your keystrokes anywhere** — see [PRIVACY.md](PRIVACY.md). It runs without
  administrator rights (`asInvoker`).

Verify your download matches the published checksum before running:

```pwsh
Get-FileHash -Algorithm SHA256 keycast-0.2.0-windows-x64.zip
# compare the hash with the contents of keycast-0.2.0-windows-x64.zip.sha256
```

## Configuration

Configuration lives at `%APPDATA%\KeyCast\config.toml` and is auto-created on
first run. You can edit it by hand or via the settings window (tray icon →
**Ajustes…**), which autosaves to the same file. KeyCast tolerates malformed
files and falls back to defaults rather than crashing. Nearly every overlay
setting — position/grid/monitor, font size, duration, max keys, drag toggle,
**colors, geometry, animation timings, modifier coalescing, persistent-keys
mode, the privacy blocklists (app + window-title), and `label_mode` /
`show_modifiers_alone`** — applies live without a restart. Only the hotkey
strings need a restart to re-register.

### Start with Windows

Toggle **Iniciar KeyCast al iniciar sesión** in *Settings → General*. It writes a
value under `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`
(no admin rights needed); the entry shows up in **Task Manager → Startup apps**,
where it can also be disabled. The registry is the source of truth, so the
toggle reflects the real state even if you remove the entry elsewhere.

### Portable mode

Drop an empty file named **`keycast.portable`** next to `keycast.exe`. KeyCast
then keeps `config.toml` and the (opt-in) telemetry log **beside the executable**
instead of in `%APPDATA%`, so the app and its settings can travel together (e.g.
on a USB stick). Remove the marker to return to `%APPDATA%\KeyCast`. The current
location is shown in *Settings → General*.

### Overlay behavior — `[overlay]`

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
| `coalesce_modifiers` | `false` | When true, a press into a chord-in-progress replaces the existing keycap instead of stacking (Ctrl → Shift → S shows as one growing chip). |
| `keep_until_pushed` | `false` | When true, keycaps never fade — they stay until `max_keys` pushes them off. Pair with `max_keys = 1` for a "last key only" demo mode. |

### Geometry & animation — `[overlay]` (cont.)

| Field | Default | Meaning |
|-------|---------|---------|
| `radius` | `10.0` | Keycap corner radius (pixels). |
| `pad_x`, `pad_y` | `14.0`, `9.0` | Horizontal / vertical padding inside a keycap. |
| `gap` | `10.0` | Space between adjacent keycaps. |
| `fade_in_ms` | `80` | Entrance fade-in duration. `0` = appear instantly. |
| `fade_out_ms` | `350` | Release fade-out duration. `0` = disappear instantly. |
| `rise_px` | `8.0` | How far a keycap drifts upward during its fade-out. |

### Colors — `[overlay.theme]`

Each entry is a straight (non-premultiplied) RGBA tuple. Defaults match the
stock KeyCast dark theme; the **Restablecer** button in *Apariencia → Colores*
reverts to these values.

| Field | Default | Meaning |
|-------|---------|---------|
| `lit_bg` | `[40, 42, 52, 240]` | Background of a held / lit keycap. |
| `lit_border` | `[96, 165, 250, 235]` | Border of a held / lit keycap. |
| `resting_bg` | `[24, 24, 27, 230]` | Background of a released (fading) keycap. |
| `resting_border` | `[82, 82, 90, 160]` | Border of a released (fading) keycap. |
| `text` | `[238, 238, 242, 255]` | Text color (alpha is multiplied by the keycap's current opacity). |

### Privacy — `[filter]`

| Field | Default | Meaning |
|-------|---------|---------|
| `mode` | `all` | `all` shows every keystroke; `hotkeys` shows only modifier-combos and non-character keys; `smart` applies per-app rules (`app_rules`) with `smart_default` as the fallback. The blocklists below apply in **every** mode. |
| `app_blocklist` | `["1Password.exe", "Bitwarden.exe", "KeePass.exe", "KeePassXC.exe"]` | Foreground-process executable names (the `.exe` is optional, case-insensitive); the overlay is silent while one of these apps is in front, in **any** mode. **Live-reloaded** from the settings window. |
| `window_title_blocklist` | `[]` | Case-insensitive substrings; the overlay is silent while the foreground window's title contains any of them. Useful for credential dialogs that aren't tied to a specific .exe. **Live-reloaded** when you edit it in the settings window. |
| `app_rules` | `[]` | Smart-mode per-app rules. Each is `{ app = "code.exe", action = "show" \| "hotkeys" }`: while that executable owns the foreground it shows everything (`show`) or only hotkeys (`hotkeys`), overriding `smart_default`. The `.exe` is optional and case is ignored; first match wins. Only used when `mode = smart`. **Live-reloaded.** |
| `smart_default` | `hotkeys` | Smart-mode fallback for apps without a matching rule. `hotkeys` keeps plain typing private unless an app opts into `show`; set to `show` to flip the model (show everywhere except apps you restrict). |

### Global hotkeys — `[hotkeys]`

Format: `Ctrl/Alt/Shift/Win + <key>` (e.g. `Ctrl+Alt+P`, `Win+F10`). Empty
string disables the binding. **Requires restart** to re-register.

| Field | Default | Meaning |
|-------|---------|---------|
| `toggle_privacy` | `Ctrl+Alt+P` | Pauses/resumes the overlay. Stays in sync with the tray's *Mostrar teclas* checkbox. |
| `clear_overlay` | `Ctrl+Alt+C` | Clears any keycaps currently on screen. |
| `edit_position` | `Ctrl+Alt+E` | Enters one-shot "Edit position" mode: drag the overlay from anywhere, then it persists and exits (Esc cancels). |

### Telemetry — `[telemetry]`

**Off by default.** Optional, anonymous, local-first usage/error data to improve
the app. It **never** records your keystrokes, window titles, or app names — see
[PRIVACY.md](PRIVACY.md) for the full data model and guarantees. Toggle it (and
reset/delete your data) from **Settings → Privacidad**.

| Field | Default | Meaning |
|-------|---------|---------|
| `enabled` | `false` | Master opt-in. While false, telemetry is a hard no-op. |
| `transmit` | `false` | Allow batched sending to `endpoint` (only when `enabled`). Empty `endpoint` = local only. |
| `install_id` | `""` | Anonymous random UUID, resettable; not derived from hardware. Set when you opt in. |
| `consent_version` | `0` | The consent revision you accepted; recording stops if the data set widens until you re-accept. |
| `retention_days` | `30` | Days to keep the local log before trimming (`0` = forever). |
| `endpoint` | `""` | Destination for opt-in transmission. Empty = never transmit. |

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
  `PgUp`). Some laptop "hardware-feature" keys reach Windows as the unassigned
  code `0xFF`, distinguishable only by scan code; KeyCast maps the ones it knows
  (e.g. mic-mute → `Mic`) and falls back to `Fn` otherwise.
- **Media / volume / browser keys** — `Mute`, `Vol+`/`Vol−`, `Play/Pause`,
  `Next`/`Prev`, `Web ←`/`Web →`, `Refresh`, `Mail`, `Sleep`, etc.
- **Laptop hardware-feature keys (Fn row)** — vendor- and model-specific, and
  many are handled by the laptop firmware before Windows sees them. What KeyCast
  can show depends on how each key is delivered:
    - Keys that emit a virtual key or a known scan code (mic-mute, volume, media,
      PrtSc) are shown directly.
    - **Brightness** keys are firmware-absorbed (no keypress reaches any app), so
      KeyCast reflects the *result* via Windows' brightness-change event
      (`Brillo X%`); at 0 % / 100 % there is no change, so there is nothing to show.
    - The **power-mode** key (e.g. ThinkPad Fn+F8) is shown by its effect via the
      Windows effective-power-mode change (`Rendimiento: …`).
    - Some Fn combos handled purely by ACPI / the vendor hotkey driver produce
      **no signal at all** — no virtual key, scan code, HID report, or WMI event —
      and **cannot be shown by any third-party app**.

  > **Tested on a Lenovo ThinkPad T14 Gen 6.** Which keys are catchable, and their
  > scan codes, vary by manufacturer and model. To see what your hardware emits
  > for an unlabeled key, run `cargo run --example input_probe` and press it; new
  > scan-code mappings go in `src/hook/windows.rs`.
- **Chord coalescing** — with `coalesce_modifiers = true`, building up a chord
  (Ctrl → Shift → S) replaces the existing keycap instead of stacking new
  ones, so the audience sees one keycap that grows in place.

### Positioning

The overlay can sit anywhere across your monitors (virtual-desktop coordinates;
an off-screen saved position is rescued onto a connected monitor at startup).
Two complementary ways to place it:

- **3×3 grid presets** — set `grid_cell` (`1` = top-left … `5` = center … `9` =
  bottom-right). The canvas is pinned to the matching band of the monitor
  (left/center/right × top/middle/bottom) and the keys are anchored toward that
  corner/edge, so every cell stays visible regardless of monitor size. The
  position recomputes if the monitor changes or is unplugged.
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
  [PRIVACY.md](PRIVACY.md).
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
    gated on secrets so it stays off until provisioned (see [SIGNING.md](SIGNING.md))
  - [x] winget manifests prepared ([`winget/`](winget/), [WINGET.md](WINGET.md)) —
    submission deferred until the repo / a release is public
- [x] **Hito 10** — Special / multimedia key precision (characterised on a Lenovo
  ThinkPad T14 Gen 6 — see [the key-labeling notes](#how-keys-are-labeled)):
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

## License

MIT — see [LICENSE](LICENSE).
