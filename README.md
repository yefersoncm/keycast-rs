# KeyCast-rs

A keystroke visualizer for Windows, built in Rust. Born out of frustration with
existing tools that don't allow free-position overlay across multiple monitors
and lack proper privacy filtering for screen recordings.

<p align="center">
  <img src="docs/images/keyboard-mode.png" width="720" alt="KeyCast-rs on-screen keyboard showing Ctrl+Shift+T held" /><br />
  <em>On-screen keyboard mode showing <code>Ctrl+Shift+T</code> held, with the combo banner above.</em>
</p>

## Status

🚧 **Active development.** Hitos 1–10 complete (through polish, distribution, CI /
release automation, and special-key precision), plus a full **on-screen keyboard
mode** with simultaneous held-key lighting and selectable legends. It draws the
Logitech MX Keys Mini (with live Logitech HID++ 2.0 integration: battery,
Easy-Switch channel, fn lock, and diverted top-row keys) or, for any other
keyboard, a generic Windows keyboard (English US, Spanish Latin America, or
Spanish Spain), chosen automatically by default. A system-wide keyboard
hook feeds a transparent, click-through overlay that shows the keys you press as
either fading keycaps or a live on-screen keyboard, positionable anywhere across
multiple monitors, with seven visual styles, Smart per-app privacy, optional
start-with-Windows, and a portable mode.
The tray icon offers a privacy pause, one-click switching between loose keycaps
and the on-screen keyboard, clean quit, and Ajustes…, and the egui settings
window autosaves to `config.toml` with **live-apply** for nearly every setting
— colors, geometry, animation, fade durations, modifier coalescing,
persistent-keys mode, position/grid/monitor, font size, drag toggle, and the
privacy blocklists. Global hotkeys instantly pause/resume (`Ctrl+Alt+P`), clear
the overlay (`Ctrl+Alt+C`), edit position (`Ctrl+Alt+E`), and switch display
modes (`Ctrl+Alt+K`). The overlay also relocates itself if its monitor gets
unplugged. Labels are layout-aware (correct symbols, case, and AltGr on non-US
keyboards), include media keys (Vol±, Mute, Play/Pause, etc.) and keys reflect
their physical press/release state. See [Roadmap](#roadmap).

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

## Display modes

KeyCast-rs supports two display modes:

- **Loose keycaps** ("Teclas sueltas", `display_mode = "keys"`): the classic
  fading keycaps that appear as you type and drift away on release.

<p align="center">
  <img src="docs/images/keys-mode.png" width="480" alt="Loose keycaps mode showing h o l a and Ctrl+Shift+T" /><br />
  <em>Loose keycaps mode: individual keystrokes followed by <code>Ctrl+Shift+T</code>.</em>
</p>

- **On-screen keyboard** ("Teclado", `display_mode = "keyboard"`): a drawing of
  a keyboard where every held key lights up at the same time, with a banner
  above it showing the last key or chord (e.g. `Ctrl+Shift+T`). Released keys
  fade out in ~120 ms. By default (`keyboard_layout = "auto"`) it draws a
  faithful Logitech **MX Keys Mini** (US English, compact 75% layout,
  `compact-us`) when KeyCast finds one, and otherwise a **generic Windows
  keyboard** (English US, Spanish Latin America, or Spanish Spain). See
  [Keyboard mode](#keyboard-mode).

<p align="center">
  <img src="docs/images/keyboard-mode.png" width="680" alt="On-screen keyboard mode with Ctrl, Shift and T lit" /><br />
  <em>On-screen keyboard mode with <code>ctrl</code>, <code>shift</code>, and <code>T</code> illuminated simultaneously.</em>
</p>

You can switch between the two modes at any time — the tray checkmarks stay in
sync whichever way the mode was changed:

- **Tray menu** (right-click the KeyCast icon): choose between **Teclas
  sueltas** and **Teclado** (exactly one is checked). Picking one applies it
  immediately and saves it to `config.toml`.
- **Global hotkey**: `toggle_display_mode` (default `Ctrl+Alt+K`) toggles
  between modes and saves the choice. Editable in *Ajustes → Atajos* (field
  **Teclas sueltas / Teclado**; hotkey changes require a restart, like the other
  hotkeys).
- **Settings window**: selectable in *Ajustes → Apariencia* (**Mostrar: Teclas
  sueltas / Teclado**).

<p align="center">
  <img src="docs/images/tray-menu.png" width="210" alt="KeyCast system tray menu" /><br />
  <em>System tray menu with quick toggles for visibility and display mode.</em>
</p>

### Keyboard mode

Keyboard mode can draw two kinds of keyboard, selected with `keyboard_layout`
(*Settings → Apariencia → Distribución*):

| `keyboard_layout` | Drawing |
|-------------------|---------|
| `auto` (default) | The MX Keys Mini drawing if KeyCast finds an MX Keys Mini, otherwise the generic keyboard that matches your active Windows keyboard layout (see below). |
| `generic-us` | Generic English US (ANSI) keyboard. |
| `generic-es-la` | Generic Spanish Latin America (ISO) keyboard. |
| `generic-es` | Generic Spanish Spain (ISO) keyboard. |
| `compact-us` | Compact 75% US drawing of the Logitech MX Keys Mini. |

The settings window labels these options "Automático (…)", "Inglés (EE. UU.)",
"Español (Latinoamérica)", "Español (España)", and "Compacto 75% US (tipo MX Keys
Mini)". Any layout can be fixed there instead of using the automatic choice.

#### Generic keyboards

The three generic layouts are tenkeyless (TKL) keyboards: an F-row, the Print
Screen / Scroll Lock / Pause keys, the Insert / Home / PgUp / Delete / End / PgDn
cluster, and the arrows. Legends are in the language of the layout (for example
`Bloq Mayús`, `Re Pág`, and `Alt Gr` on the Spanish ones), the AltGr character is
printed at the bottom right of the keys that have one (`@`, `€`, `¬`, …), and the
Spanish layouts have the L-shaped ISO Enter.

- **Keys light by physical position** (scan code), so the right key lights
  whatever language Windows is typing in. Numpad keys are told apart from the
  navigation keys (with Num Lock off), and the keypad Enter from the main Enter.
  The extra `Ctrl` that Windows sends with AltGr lights nothing.
- **Numeric keypad**: it appears on the right the first time a keypad digit,
  operator, or keypad Enter is pressed, and KeyCast remembers it
  (`keyboard_numpad_detected`). In *Settings → Apariencia* you can set it to
  **Auto**, **Show**, or **Hide** (`keyboard_numpad = "auto" | "show" | "hide"`).
- **LEDs**: Caps Lock, Num Lock, and Scroll Lock LEDs follow the real lock state.
- **Legends**: generic keyboards show no Logitech wordmark and no `fn` key, and
  the legends selector on the top bar offers only **Windows** and **Mac** (the
  "as printed" option is the Windows one). With Mac legends, `Ctrl` reads as
  control, `Win` as command, and `Alt` / `AltGr` as option. The battery icon
  still appears if a Logitech keyboard reports one.
- **Size changes**: when the keyboard changes size (the keypad is shown, or
  another layout is chosen) it keeps its top-left corner, or stays centered in
  its screen-grid cell.

#### How a pressed key is shown

Choose it under *Settings → Apariencia → Al pulsar una tecla* or in the tray
menu's **Al pulsar una tecla** submenu (`keyboard_highlight`); it applies to
every layout.

- **Tecla resaltada** (`fill`, default): the whole keycap lights in the theme's
  accent color.
- **Contenido en verde** (`legend`): the keycap keeps its resting look and only
  its letters, symbols, or icons glow green, like the Caps Lock LED. A key with
  no legend (the space bar) shows a short green bar.

Right-clicking the keyboard's top bar (also when minimized) opens the same menu
as the tray icon (while the keyboard can be dragged, i.e. `drag_enabled` or edit
mode; otherwise clicks pass through it).

#### Automatic layout choice

With `keyboard_layout = "auto"`, KeyCast uses the **MX Keys Mini** drawing when it
finds an MX Keys Mini over HID++ (Logi Bolt receiver; Bluetooth is implemented
but not yet tested). The detection is remembered across restarts and survives the
keyboard going to sleep. If you stop using the MX Keys Mini while its receiver
stays plugged in (for a mouse, say), pick a generic layout in Settings.

Otherwise it picks the generic keyboard of the active Windows keyboard layout of
the foreground window: Spanish (Spain) layouts → Spain; any other Spanish layout →
Latin America; everything else → US. It follows Windows layout changes (for
example `Win+Space`) within about a second. The last automatic choice is stored in
`keyboard_auto_layout` (written by KeyCast; you don't need to edit it).

### Keyboard mode: Logitech MX Keys Mini

The sections below describe the MX Keys Mini drawing: its top bar, HID++ features,
and the `fn` key. Moving, resizing, minimizing, and closing also apply to the
generic keyboards.

#### Top bar and legends

The raised top bar mirrors the physical keyboard: the `logi` wordmark sits in
the middle, three icons on the left switch the key legends, and the battery, a
minimize button, and a close (`X`) button sit on the right. Every clickable icon
shows a hand pointer on hover.

Three legend sets are available (`keyboard_legends`):

- **`real`** (default, labelled **Logitech** in the UI with a `G` icon): drawn
  as printed on the physical keycaps, showing both Mac and Windows legends.
- **`windows`**: `ctrl`, Windows logo, and `alt`.
- **`mac`**: `control`, `option`, `command`, `delete`, and `return`.

<table>
  <tr>
    <td align="center">
      <img src="docs/images/legends-logitech.png" width="240" alt="Logitech dual legends as printed" /><br />
      <em>Logitech (as printed)</em>
    </td>
    <td align="center">
      <img src="docs/images/legends-windows.png" width="240" alt="Windows legends" /><br />
      <em>Windows</em>
    </td>
    <td align="center">
      <img src="docs/images/legends-mac.png" width="240" alt="Mac legends" /><br />
      <em>Mac</em>
    </td>
  </tr>
</table>

The entire top row (`esc`, `F1`–`F12`, `ins`, `del`) is rendered from vector
(SVG) icons traced from the real keyboard (`assets/keyboard/mx-keys-mini/*.svg`).

#### Lit keys, combo banner, and Caps Lock LED

Every held key illuminates at the same time and fades out in ~120 ms once
released. When `keyboard_show_combo` is enabled, a banner above the keyboard
shows the latest key or chord (e.g. `Ctrl+Shift+T`), or the last `keyboard_max_keys` of them. The `caps lock` key carries
a green LED dot kept in sync with the real Caps Lock state.

#### Battery and Easy-Switch channel

Battery charge and the active Easy-Switch channel are read directly from the
keyboard over Logitech **HID++ 2.0**, through the Logi Bolt receiver (a direct
Bluetooth connection is implemented too, but not yet tested). The battery icon is drawn without a number by default —
**click it to show the percentage for 5 seconds** (click again to hide it). The
active Easy-Switch channel (`1`, `2`, or `3`) lights a green LED on
`F1`/`F2`/`F3`, matching the physical keyboard. KeyCast talks to the keyboard
itself, so it does not rely on Logi Options+ and runs alongside it, and it tells
the keyboard apart from a Logitech mouse paired to the same receiver.

<p align="center">
  <img src="docs/images/battery-percent.png" width="240" alt="Top-right bar showing 95% next to the battery icon, minimize and close" /><br />
  <em>Clicking the battery icon reveals the charge percentage for 5 seconds.</em>
</p>

#### `fn` key and `fn` lock

The MX Keys Mini never reports the `fn` key itself to the computer (checked over
HID++: its control has no divert or report capability), so KeyCast **deduces**
`fn` from keys that only `fn` can produce:

- `fn` + arrows send `Home`, `End`, `PgUp`, and `PgDn` (for example, pressing
  `End` lights `fn` + `→` with the banner `End`).
- `Insert` lights `fn`.
- `F1`–`F12` vs. media/special functions are interpreted according to the
  keyboard's **fn lock** state, read over HID++ (feature `0x40A3`).
- Top-row keys diverted by Logi Options+ (dictation, emoji, screenshot, mic
  mute, media) are read as HID++ events.
- **Limitation**: pressing `fn` alone shows nothing.

When **fn lock** is on (`F1`–`F12` act as standard F-keys), the padlock printed
on the `esc` key glows green. Toggling it with `fn`+`esc` on the keyboard shows
the banner `F-Keys` or `Media Keys`, just like Logi Options+ does.

<p align="center">
  <img src="docs/images/fn-arrow.png" width="620" alt="End pressed lighting fn and right arrow with banner End" /><br />
  <em>Pressing <code>fn</code>+<code>→</code> (<code>End</code>) lights both <code>fn</code> and <code>→</code>.</em>
</p>

<table>
  <tr>
    <td align="center">
      <img src="docs/images/fn-lock.png" width="560" alt="fn lock just turned on: green padlock on esc and banner F-Keys" /><br />
      <em>Right after <code>fn</code>+<code>esc</code>: the banner says <code>F-Keys</code> and the padlock on <code>esc</code> glows green.</em>
    </td>
    <td align="center">
      <img src="docs/images/fn-lock-esc.png" width="182" alt="Close-up of the esc key with its padlock glowing green" /><br />
      <em>Close-up: the padlock stays green while fn lock is on.</em>
    </td>
  </tr>
</table>

#### Move and resize

Drag the keyboard anywhere across monitors. To resize it, drag the bottom-right
corner from `0.5×` to `4×` (`keyboard_scale`, saved to `config.toml` with two
decimals). The corner shows a soft glowing border only while the mouse is over
it or while resizing.

<p align="center">
  <img src="docs/images/resize-glow.png" width="220" alt="Bottom-right corner showing the resize hover glow" /><br />
  <em>The bottom-right resize corner glows softly on hover.</em>
</p>

#### Minimize and close

Clicking the **minimize** dash on the top right folds the keyboard down to its
top bar (click again to unfold). Clicking **`X`** quits KeyCast cleanly, the
same as **Salir** in the tray menu.

## Planned features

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

Keyboard mode builds on four modules: `src/keyboard/` (layouts, key IDs, and
`fn` deduction), `src/overlay/keyboard_renderer.rs` (draws the cached keyboard
deck, lit keys, and top bar), `src/overlay/svg_icon.rs` (tiny SVG interpreter
for the top-row faces), and `src/battery.rs` (background HID++ 2.0 thread for
battery, Easy-Switch channel, `fn` lock, and diverted top-row keys).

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
Get-FileHash -Algorithm SHA256 keycast-0.3.0-windows-x64.zip
# compare the hash with the contents of keycast-0.3.0-windows-x64.zip.sha256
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
| `display_mode` | `keys` | `keys` renders traditional loose keycaps; `keyboard` renders a full live on-screen keyboard that highlights held keys simultaneously (with a ~120 ms release fade). |
| `keyboard_layout` | `auto` | On-screen keyboard layout when `display_mode = "keyboard"`: `auto` (MX Keys Mini drawing if one is detected, otherwise the generic keyboard of the active Windows layout), `generic-us`, `generic-es-la`, `generic-es`, or `compact-us` (compact 75% US layout of the Logitech MX Keys Mini). |
| `keyboard_numpad` | `auto` | Numeric keypad on the generic keyboards: `auto` (appears on first keypad use), `show`, or `hide`. |
| `keyboard_numpad_detected` | `false` | Set by KeyCast once a keypad key has been pressed, so `auto` keeps showing the keypad. |
| `keyboard_auto_layout` | `""` | Last layout picked by `auto`; written by KeyCast, not meant to be edited. |
| `keyboard_scale` | `1.0` | Scale factor (`0.5`–`4.0`, saved with two decimals) for the on-screen keyboard canvas; also changed by resizing from the bottom-right corner. |
| `keyboard_show_combo` | `true` | Show the latest key/chord label (e.g. `Ctrl+Shift+T`) in a banner above the on-screen keyboard. |
| `keyboard_max_keys` | `1` | How many of the latest keys/chords that banner shows (`1`–`20`), oldest on the left, each fading on its own; those that do not fit the keyboard's width are left out. With more than one, `count_taps` and `coalesce_modifiers` apply as in `keys` mode. |
| `keyboard_legends` | `real` | `real` (as printed: Mac + Windows), `windows`, or `mac`; also chosen with the icons at the top left of the keyboard. Generic keyboards offer only Windows and Mac (`real` shows the Windows legends). |
| `keyboard_highlight` | `fill` | How a pressed key is shown: `fill` (the keycap lights in the theme accent) or `legend` (only its letters, symbols, or icons glow green, like the Caps Lock LED). Also in *Settings → Apariencia* and the tray menu. |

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
| `toggle_display_mode` | `Ctrl+Alt+K` | Switches between loose keycaps and the on-screen keyboard, and saves the choice. Stays in sync with the tray's *Teclas sueltas* / *Teclado* items. |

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

## License

MIT — see [LICENSE](LICENSE).
