# Changelog

All notable changes to KeyCast are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres
to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.0] - 2026-12-25

### Added

- **On-screen keyboard mode** (`display_mode = "keyboard"`): draws the Logitech
  MX Keys Mini and lights every key you hold, with a banner for the last
  combination. Switch from the tray, *Ajustes*, or `Ctrl+Alt+K`
  (`toggle_display_mode`). Drag it anywhere, resize it from its corner (0.5× to
  4×), or fold it to its top bar.
- **MX Keys Mini status** through the Logi Bolt receiver (HID++): battery,
  Easy-Switch channel, fn lock, Caps Lock, and the top-row keys that Logi
  Options+ handles. Legends for Windows, Mac, or as printed.
- **RGB lighting around the keys** in keyboard mode, for every layout
  (`keyboard_rgb = "off" | "static" | "breathing" | "wave" | "reactive"`, off by
  default), with `keyboard_rgb_color`, `keyboard_rgb_speed`, and
  `keyboard_rgb_brightness`. Chosen in *Settings → Apariencia* or the tray
  submenu *Luces RGB*. Animated effects redraw at about 30 fps; the reactive
  one only while a press is still lit.
- **Pressed-key style** in keyboard mode (`keyboard_highlight = "fill" |
  "legend"`): the accent keycap as before, or only the key's content glowing
  green, and of that only what the press produced (the lower, Shift or AltGr
  symbol; the Windows half of a double modifier; on the MX Keys Mini top row,
  the icon or the small `F1`–`F12` label). Chosen in *Settings → Apariencia* or the tray submenu
  *Al pulsar una tecla*.
- **Right-click on the keyboard** opens the same menu as the tray icon.
- **Last N keys above the keyboard** (`keyboard_max_keys`, default `1`): the
  combination banner can show a row of the latest keys and chords.
- **Generic on-screen keyboards** in keyboard mode: English US (ANSI,
  `generic-us`), Spanish Latin America (ISO, `generic-es-la`), and Spanish Spain
  (ISO, `generic-es`). Each is a TKL layout with legends in its language, the
  AltGr character printed on the keys that have one, and an L-shaped ISO Enter on
  the Spanish ones. They show no Logitech wordmark and no `fn` key, and their
  legends selector offers only Windows and Mac.
- **Numeric keypad** on the generic keyboards: it appears the first time a keypad
  digit, operator, or keypad Enter is pressed and is remembered
  (`keyboard_numpad_detected`). New `keyboard_numpad = "auto" | "show" | "hide"`
  setting in *Settings → Apariencia*.
- **Letter case** on the generic keyboards: letters are lowercase at rest and
  uppercase while Shift XOR Caps Lock is active, as typing would produce them.
- **Num Lock and Scroll Lock LEDs** (alongside Caps Lock) on the generic keyboards.
- **Automatic layout**: `keyboard_layout = "auto"` uses the MX Keys Mini drawing
  when an MX Keys Mini is found over HID++ (Logi Bolt receiver; Bluetooth is
  implemented but not yet tested; the detection is remembered across restarts
  and while the keyboard sleeps), otherwise the generic keyboard of the
  active Windows keyboard layout, following layout changes within about a second.
  The last choice is stored in `keyboard_auto_layout`.

### Changed

- `keyboard_layout` now defaults to `auto` (it was `compact-us`); every layout can
  still be fixed in *Settings → Apariencia → Distribución*.
- On the generic keyboards, character keys light by their physical position
  (scan code), so the right key lights whatever language Windows is typing in;
  numpad keys are told apart from the navigation keys and the keypad Enter from
  the main Enter.

### Fixed

- An invalid value in `config.toml` no longer resets every setting, and saving
  no longer overwrites a malformed file with defaults: only the bad setting
  takes its default (the original is kept as `config.invalid.toml`), and a file
  with a syntax error is left untouched.
- The on-screen keyboard no longer ends up partly off-screen when it grows
  (layout, keypad, mode or scale change); your saved position is kept.
- Pressing the keyboard to close its context menu now also drags it; before,
  moving it took a second press.
- High CPU use while typing: fading keys redrew nonstop instead of at ~60 fps.
- The extra `Ctrl` that Windows sends with AltGr (and the `Shift` it fakes
  around keypad keys) no longer lights a key in keyboard mode.
- **Privacy**: debug logs no longer contain the keys you press or your config's
  lists.
- The *Solo atajos* filter shows media, launcher, Fn, and brightness keys, and no
  longer shows characters typed with AltGr.
- Semi-transparent colors no longer get darker each time they are edited in
  *Ajustes*, and its folder buttons use the system's Explorer path.
- A crash report cut in the middle of an accented character no longer aborts
  the app.
- The installer asks to close KeyCast before updating, and uninstalling always
  removes the automatic start.

## [0.3.0] - 2026-06-14

### Added — special / multimedia key precision (Hito 10)

- **Microphone-mute** labeled as `Mic`. The key reaches Windows as the unassigned
  `VK 0xFF` and is identified by its scan code (independent of the Fn/FnLock mode).
- **Auto-repeat suppression** — a held key no longer floods the overlay; only the
  first press (and the release) is shown.
- **Brightness** changes shown as `Brillo X%` via the Windows brightness-change
  event. The brightness keys themselves are firmware-absorbed (invisible to any
  app); at 0 % / 100 % there is no change, so nothing is shown.
- **Power mode** changes shown as `Rendimiento: …` via the Windows
  effective-power-mode notification (e.g. ThinkPad Fn+F8).
- `examples/input_probe.rs` — a diagnostic that logs how each key is delivered
  (keyboard hook / Raw Input HID / WM_APPCOMMAND), to discover scan codes on other
  hardware.

### Notes

- Special-key behavior was characterised on a **Lenovo ThinkPad T14 Gen 6**; scan
  codes and which keys are catchable vary by manufacturer and model. Some Fn keys
  (handled purely by ACPI / the vendor hotkey driver, e.g. F10–F12 on this model)
  produce no signal any third-party app can observe.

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

[0.4.0]: https://github.com/yefersoncm/keycast-rs/releases/tag/v0.4.0
[0.3.0]: https://github.com/yefersoncm/keycast-rs/releases/tag/v0.3.0
[0.2.0]: https://github.com/yefersoncm/keycast-rs/releases/tag/v0.2.0
