# Configuration

[← Back to the README](../README.md)

Configuration lives at `%APPDATA%\KeyCast\config.toml` and is auto-created on
first run. You can edit it by hand or via the settings window (tray icon →
**Ajustes…**), which autosaves to the same file. An invalid value only resets
that setting (KeyCast logs a warning and, before its next save, copies your file
to `config.invalid.toml`); with a TOML syntax error KeyCast starts with defaults
(or keeps the settings in use, if running) and never overwrites the file. Nearly every overlay
setting — position/grid/monitor, font size, duration, max keys, drag toggle,
**colors, geometry, animation timings, modifier coalescing, persistent-keys
mode, the privacy blocklists (app + window-title), and `label_mode` /
`show_modifiers_alone`** — applies live without a restart. Only the hotkey
strings need a restart to re-register.

## Start with Windows

Toggle **Iniciar KeyCast al iniciar sesión** in *Settings → General*. It writes a
value under `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`
(no admin rights needed); the entry shows up in **Task Manager → Startup apps**,
where it can also be disabled. The registry is the source of truth, so the
toggle reflects the real state even if you remove the entry elsewhere.

## Portable mode

Drop an empty file named **`keycast.portable`** next to `keycast.exe`. KeyCast
then keeps `config.toml` and the (opt-in) telemetry log **beside the executable**
instead of in `%APPDATA%`, so the app and its settings can travel together (e.g.
on a USB stick). Remove the marker to return to `%APPDATA%\KeyCast`. The current
location is shown in *Settings → General*.

## Overlay behavior — `[overlay]`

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
| `keyboard_layout` | `auto` | On-screen keyboard layout when `display_mode = "keyboard"`: `auto` (MX Keys Mini drawing if one is detected, otherwise the generic keyboard of the active Windows layout), `generic-us`, `generic-es-la`, `generic-es`, or `compact-us` (compact 75% US layout of the Logitech MX Keys Mini). The generic keyboards show lowercase letters, uppercase while Shift XOR Caps Lock is active; the MX drawing keeps its printed capitals. |
| `keyboard_numpad` | `auto` | Numeric keypad on the generic keyboards: `auto` (appears on first keypad use), `show`, or `hide`. |
| `keyboard_numpad_detected` | `false` | Set by KeyCast once a keypad key has been pressed, so `auto` keeps showing the keypad. |
| `keyboard_auto_layout` | `""` | Last layout picked by `auto`; written by KeyCast, not meant to be edited. |
| `placed_size` | `[0, 0]` | Keyboard size when `x`/`y` were last chosen; written by KeyCast, so a grown keyboard can be shown inside the screen without changing your position. |
| `keyboard_scale` | `1.0` | Scale factor (`0.5`–`4.0`, saved with two decimals) for the on-screen keyboard canvas; also changed by resizing from the bottom-right corner. |
| `keyboard_show_combo` | `true` | Show the latest key/chord label (e.g. `Ctrl+Shift+T`) in a banner above the on-screen keyboard. |
| `keyboard_max_keys` | `1` | How many of the latest keys/chords that banner shows (`1`–`20`), oldest on the left, each fading on its own; those that do not fit the keyboard's width are left out. With more than one, `count_taps` and `coalesce_modifiers` apply as in `keys` mode. |
| `keyboard_legends` | `real` | `real` (as printed: Mac + Windows), `windows`, or `mac`; also chosen with the icons at the top left of the keyboard. Generic keyboards offer only Windows and Mac (`real` shows the Windows legends). |
| `keyboard_highlight` | `fill` | How a pressed key is shown: `fill` (the keycap lights in the theme accent) or `legend` (only what the press produced glows green, like the Caps Lock LED: the letter; the lower symbol, the upper one with Shift, or the AltGr one; `ç`/`Ç` by Shift and Caps Lock; the Windows half of the MX double modifiers; on the MX top row, the icon for the special function or the small `F1`–`F12`/`ins`/`del` label for the key itself). The symbol is fixed when the key goes down. Also in *Settings → Apariencia* and the tray menu. |
| `keyboard_rgb` | `off` | Lighting around the keys of the on-screen keyboard: `off`, `static`, `breathing`, `wave` (travelling rainbow), or `reactive` (dark until a key is pressed; its surroundings light up, spread to the neighbors, and fade). Also in *Settings → Apariencia* and the tray menu. |
| `keyboard_rgb_color` | `[176, 72, 255]` | RGB color of `static`, `breathing`, and `reactive`. |
| `keyboard_rgb_speed` | `1.0` | Speed (`0.25`–`4.0`) of `breathing`, `wave`, and `reactive`; at `1.0` a pulse or wave takes 4 s and a press stays lit 0.6 s. |
| `keyboard_rgb_brightness` | `0.7` | Brightness (`0.0`–`1.0`) of the lighting. |

## Geometry & animation — `[overlay]` (cont.)

| Field | Default | Meaning |
|-------|---------|---------|
| `radius` | `10.0` | Keycap corner radius (pixels). |
| `pad_x`, `pad_y` | `14.0`, `9.0` | Horizontal / vertical padding inside a keycap. |
| `gap` | `10.0` | Space between adjacent keycaps. |
| `fade_in_ms` | `80` | Entrance fade-in duration. `0` = appear instantly. |
| `fade_out_ms` | `350` | Release fade-out duration. `0` = disappear instantly. |
| `rise_px` | `8.0` | How far a keycap drifts upward during its fade-out. |

## Colors — `[overlay.theme]`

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

## Privacy — `[filter]`

| Field | Default | Meaning |
|-------|---------|---------|
| `mode` | `all` | `all` shows every keystroke; `hotkeys` shows only modifier-combos and non-character keys; `smart` applies per-app rules (`app_rules`) with `smart_default` as the fallback. The blocklists below apply in **every** mode. |
| `app_blocklist` | `["1Password.exe", "Bitwarden.exe", "KeePass.exe", "KeePassXC.exe"]` | Foreground-process executable names (the `.exe` is optional, case-insensitive); the overlay is silent while one of these apps is in front, in **any** mode. **Live-reloaded** from the settings window. |
| `window_title_blocklist` | `[]` | Case-insensitive substrings; the overlay is silent while the foreground window's title contains any of them. Useful for credential dialogs that aren't tied to a specific .exe. **Live-reloaded** when you edit it in the settings window. |
| `app_rules` | `[]` | Smart-mode per-app rules. Each is `{ app = "code.exe", action = "show" \| "hotkeys" }`: while that executable owns the foreground it shows everything (`show`) or only hotkeys (`hotkeys`), overriding `smart_default`. The `.exe` is optional and case is ignored; first match wins. Only used when `mode = smart`. **Live-reloaded.** |
| `smart_default` | `hotkeys` | Smart-mode fallback for apps without a matching rule. `hotkeys` keeps plain typing private unless an app opts into `show`; set to `show` to flip the model (show everywhere except apps you restrict). |

## Global hotkeys — `[hotkeys]`

Format: `Ctrl/Alt/Shift/Win + <key>` (e.g. `Ctrl+Alt+P`, `Win+F10`). Empty
string disables the binding. **Requires restart** to re-register.

| Field | Default | Meaning |
|-------|---------|---------|
| `toggle_privacy` | `Ctrl+Alt+P` | Pauses/resumes the overlay. Stays in sync with the tray's *Mostrar teclas* checkbox. |
| `clear_overlay` | `Ctrl+Alt+C` | Clears any keycaps currently on screen. |
| `edit_position` | `Ctrl+Alt+E` | Enters one-shot "Edit position" mode: drag the overlay from anywhere, then it persists and exits (Esc cancels). |
| `toggle_display_mode` | `Ctrl+Alt+K` | Switches between loose keycaps and the on-screen keyboard, and saves the choice. Stays in sync with the tray's *Teclas sueltas* / *Teclado* items. |

## Telemetry — `[telemetry]`

**Off by default.** Optional, anonymous, local-first usage/error data to improve
the app. It **never** records your keystrokes, window titles, or app names — see
[PRIVACY.md](../PRIVACY.md) for the full data model and guarantees. Toggle it (and
reset/delete your data) from **Settings → Privacidad**.

| Field | Default | Meaning |
|-------|---------|---------|
| `enabled` | `false` | Master opt-in. While false, telemetry is a hard no-op. |
| `transmit` | `false` | Allow batched sending to `endpoint` (only when `enabled`). Empty `endpoint` = local only. |
| `install_id` | `""` | Anonymous random UUID, resettable; not derived from hardware. Set when you opt in. |
| `consent_version` | `0` | The consent revision you accepted; recording stops if the data set widens until you re-accept. |
| `retention_days` | `30` | Days to keep the local log before trimming (`0` = forever). |
| `endpoint` | `""` | Destination for opt-in transmission. Empty = never transmit. |

## How keys are labeled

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

## Positioning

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
