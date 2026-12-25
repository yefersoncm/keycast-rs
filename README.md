# KeyCast-rs

**Show the keys you press, on any monitor, while you record or present.** A
free and open source keystroke visualizer for Windows, written in Rust.

<p align="center">
  <img src="docs/images/last-keys.png" width="760" alt="On-screen keyboard with ctrl and S glowing green and a row of the latest keys above it" /><br />
  <em>Keyboard mode: held keys glow green and the latest keys appear above.</em>
</p>

- **Two display modes**: a live on-screen keyboard, or loose keycaps that fade out.
- **Any keyboard**: generic English and Spanish layouts, plus a faithful Logitech
  MX Keys Mini.
- **Place it anywhere**: pixel-exact position across all your monitors.
- **Private**: hides itself in password managers and never sends your keystrokes
  anywhere.
- **Light to set up**: a single executable, no administrator rights, portable if
  you want.

[Install](#install) ·
[First steps](#first-steps) ·
[Display modes](#display-modes) ·
[Generic keyboards](#generic-keyboards) ·
[MX Keys Mini](#logitech-mx-keys-mini) ·
[Privacy](#privacy) ·
[Documentation](#documentation)

## Install

Download the latest version from
[Releases](https://github.com/yefersoncm/keycast-rs/releases/latest):

| File | Use it if |
|------|-----------|
| `keycast-<version>-setup.exe` | You want it installed, with a Start-menu shortcut and uninstaller. |
| `keycast-<version>-windows-x64.zip` | You prefer a portable copy: extract it and run `keycast.exe`. |

> **Keyboard mode is newer than the latest release.** Version 0.3.0 only has loose
> keycaps. To use the on-screen keyboards today, build from source:
>
> ```pwsh
> git clone https://github.com/yefersoncm/keycast-rs
> cd keycast-rs
> cargo build --release   # needs Rust and the MSVC toolchain
> .\target\release\keycast.exe
> ```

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

## First steps

1. Run KeyCast. Its icon appears in the system tray, and whatever you type shows
   up on screen.
2. Right-click the tray icon and choose **Teclas sueltas** (loose keycaps) or
   **Teclado** (on-screen keyboard).
3. Drag the overlay where you want it. The position is saved.
4. Open **Ajustes…** for everything else. Changes are saved and applied as you
   make them.

The interface is in Spanish. These shortcuts work from any app and can be changed
in *Ajustes → Atajos* (restart KeyCast afterwards):

| Shortcut | Action |
|----------|--------|
| `Ctrl+Alt+P` | Pause or resume |
| `Ctrl+Alt+K` | Switch between loose keycaps and the keyboard |
| `Ctrl+Alt+E` | Edit the position: drag from anywhere, `Esc` cancels |
| `Ctrl+Alt+C` | Clear the keys on screen |

To close KeyCast, choose **Salir** in the tray menu or click the keyboard's `X`.

## Display modes

### Loose keycaps

Each key or shortcut appears as a keycap and fades out after you release it. Seven
visual styles are available, and you can change the colors, size, and animation.

<p align="center">
  <img src="docs/images/keys-mode.png" width="480" alt="Loose keycaps showing h o l a and Ctrl+Shift+T" />
</p>

### On-screen keyboard

A drawing of your keyboard where every held key lights up at the same time. You
can choose:

- **How a pressed key looks** (*Al pulsar una tecla*, in *Ajustes → Apariencia* or
  the tray menu):

  | Tecla resaltada (default) | Contenido en verde |
  |:---:|:---:|
  | <img src="docs/images/keyboard-mode.png" width="400" alt="Pressed keys filled in blue" /> | <img src="docs/images/highlight-green.png" width="400" alt="Only the legends of the pressed keys glow green" /> |
  | The whole key lights in the theme's accent color. | Only what you typed glows green: `2`, or `@` with `Shift`. The space bar shows a short green bar. |

- **RGB lighting around the keys** (*Luces RGB*, off by default): a steady color
  (*Fijo*), a pulse (*Respiración*), a travelling rainbow (*Ola arcoíris*), or
  light that spreads from each key you press and fades (*Reactivo*). It works
  with either pressed-key style; color, speed, and brightness are in
  *Ajustes → Apariencia*.

  <p align="center">
    <img src="docs/images/rgb-wave.png" width="680" alt="MX Keys Mini with rainbow light around the keys, and only shift and the opening brace glowing green" /><br />
    <em>Rainbow wave with the green style: <code>Shift</code>+<code>[</code> lights only the <code>{</code>.</em>
  </p>

- **How many recent keys appear above it** (*Máx. teclas*, 1 to 20). The newest is
  on the right, and each one fades on its own. The oldest are left out if the row
  gets wider than the keyboard.
- **Its size**: drag the bottom-right corner, from 0.5× to 4×.

The bar at the top of the keyboard has the legend selector and the minimize and
close buttons. **Right-click it to open the same menu as the tray icon.** Dragging,
resizing, and the bar's buttons need `drag_enabled` (on by default); with it off,
clicks go through to the window behind.

## Generic keyboards

You don't need a particular keyboard: KeyCast can draw a standard Windows one in
three layouts.

**English (US)** — ANSI, `generic-us`

<p align="center">
  <img src="docs/images/generic-us.png" width="720" alt="Generic US English keyboard with the letter A glowing green" />
</p>

**Spanish (Latin America)** — ISO, `generic-es-la`, shown here with `Shift` held

<p align="center">
  <img src="docs/images/generic-es-la.png" width="720" alt="Generic Latin American Spanish keyboard with Shift held: capital letters, and Ñ glowing green" />
</p>

**Spanish (Spain)** — ISO, `generic-es`, shown here with the numeric keypad and `AltGr`+`2`

<p align="center">
  <img src="docs/images/generic-es.png" width="820" alt="Generic Spanish keyboard for Spain with numeric keypad; AltGr and the @ symbol glow green" />
</p>

### Differences between layouts

| | English (US) | Spanish (Latin America) | Spanish (Spain) |
|---|---|---|---|
| Enter key | One row, wide | L-shaped | L-shaped |
| Extra key next to left Shift | No | `<` `>` | `<` `>` |
| Right of `L` | `;` `:` | `Ñ` | `Ñ` |
| Right of `P` | `[` `{` | `´` `¨` | `` ` `` `^` |
| Next to Enter, home row | `'` `"` | `}` `]` | `ç` `Ç` |
| `@` | `Shift`+`2` | `AltGr`+`Q` | `AltGr`+`2` |
| Key names | `caps lock`, `pg up` | `Bloq Mayús`, `Re Pág` | `Bloq Mayús`, `Re Pág` |

All three have the function row, the navigation keys, and the arrows. On the
Spanish layouts, the character you get with `AltGr` is printed at the bottom right
of its key.

### Choosing a layout

Pick one in *Ajustes → Apariencia → Distribución*, or set `keyboard_layout` in
`config.toml`:

| Value | What it draws |
|-------|---------------|
| `auto` (default) | The MX Keys Mini if KeyCast finds one; otherwise the generic keyboard for the language Windows is using. |
| `generic-us` | English (US) |
| `generic-es-la` | Spanish (Latin America) |
| `generic-es` | Spanish (Spain) |
| `compact-us` | Logitech MX Keys Mini |

In automatic mode, Spanish (Spain) selects the Spain layout, any other Spanish
selects Latin America, and every other language selects US. If you change the
Windows layout, for example with `Win+Space`, the drawing follows within about a
second.

An MX Keys Mini is still considered present while its receiver is plugged in. If
you keep the receiver for a mouse but type on another keyboard, choose a generic
layout by hand.

### Numeric keypad

By default the keypad stays hidden until you press one of its digits, operators,
or its Enter. KeyCast then remembers that you have one. Change this in *Ajustes →
Apariencia → Teclado numérico*, or with `keyboard_numpad`:

| Value | Behavior |
|-------|----------|
| `auto` (default) | Appears the first time you use it, then stays. |
| `show` | Always visible, even if your keyboard has no keypad. |
| `hide` | Never visible. |

KeyCast tells the keypad apart from the navigation keys, even with Num Lock off,
and its Enter from the main one.

### How keys light up

- **By physical position.** The key you press is the one that lights, whatever
  language Windows is typing in. If the drawing doesn't match your keyboard, the
  position is right but the printed symbol may differ. The recent-keys row always
  shows the character that was typed.
- **Letters follow `Shift` and Caps Lock.** They are lowercase at rest and turn
  uppercase while either one is active, so the drawing shows what you would type.
- **Only the symbol you typed turns green** (with *Contenido en verde*): on the
  Spain layout, the `2` key lights `2`, `"` with `Shift`, or `@` with `AltGr`.
- **`AltGr` lights only `AltGr`.** The extra `Ctrl` that Windows sends with it is
  ignored.
- **Lock lights are real.** Caps Lock, Num Lock, and Scroll Lock follow their
  actual state.

### Windows or Mac legends

The two icons at the top left switch the modifier names. With the Mac legends,
`Ctrl` is shown as control, `Win` as command, and `Alt` / `AltGr` as option. The
generic keyboards have no `fn` key, because keyboards usually don't report it to
Windows. If a Logitech keyboard reports its battery, its icon appears here too.

### Size and position

Changing layout or showing the keypad changes the keyboard's width. Its top-left
corner stays where it was, so near the right edge of the screen you may need to
drag it left. If you placed it with the 3×3 grid, it stays centered in its cell.

## Logitech MX Keys Mini

KeyCast draws this keyboard as it is printed and reads its real state from the Logi
Bolt receiver:

- **Battery**: click the icon to see the percentage for 5 seconds.
- **Easy-Switch channel**: a green light on `F1`, `F2`, or `F3`.
- **`fn` lock**: the padlock on `esc` turns green while it is on.
- **Special keys**, such as dictation, emoji, and screenshot. With *Contenido en
  verde*, the top row lights the icon or the `F1`–`F12` label, whichever function
  you used.

Its letters stay uppercase, as printed on the real keyboard.

It works alongside Logi Options+ and doesn't need it. Bluetooth is implemented but
not tested yet. See the [MX Keys Mini guide](docs/mx-keys-mini.md) for the legends,
how `fn` is detected, and the limitations.

## Privacy

- KeyCast **never sends your keystrokes anywhere** and doesn't store them.
- It stays silent while 1Password, Bitwarden, KeePass, or KeePassXC is in front.
  You can add other apps, or words that appear in a window title.
- **Solo atajos** shows shortcuts but not ordinary typing. **Smart** lets you
  decide app by app.
- Anonymous usage data is optional and off by default. See
  [PRIVACY.md](PRIVACY.md).

Passwords typed anywhere else, such as in a browser, are shown like any other text.
Press `Ctrl+Alt+P` to pause before typing one.

## Documentation

| Document | Contents |
|----------|----------|
| [Configuration](docs/configuration.md) | Every `config.toml` setting, portable mode, key labels, and positioning |
| [MX Keys Mini](docs/mx-keys-mini.md) | Legends, battery, Easy-Switch, and the `fn` key |
| [Development](docs/development.md) | Architecture, building, and packaging a release |
| [Features and roadmap](docs/roadmap.md) | What is done, milestone by milestone |
| [Changelog](CHANGELOG.md) | Changes in each version |

## Why another one?

KeyCast-rs was born to record QA test videos on a multi-monitor setup, where the
existing options fell short: Carnac and KeyCastOW are no longer maintained, Keyviz
places its overlay on a 9-position grid, and KeyPress OSD reserves features for its
paid version.

## License

MIT — see [LICENSE](LICENSE).
