# Logitech MX Keys Mini

[← Back to the README](../README.md)

The sections below describe the MX Keys Mini drawing: its top bar, HID++ features,
and the `fn` key. Moving, resizing, minimizing, and closing also apply to the
generic keyboards.

## Top bar and legends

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
      <img src="images/legends-logitech.png" width="240" alt="Logitech dual legends as printed" /><br />
      <em>Logitech (as printed)</em>
    </td>
    <td align="center">
      <img src="images/legends-windows.png" width="240" alt="Windows legends" /><br />
      <em>Windows</em>
    </td>
    <td align="center">
      <img src="images/legends-mac.png" width="240" alt="Mac legends" /><br />
      <em>Mac</em>
    </td>
  </tr>
</table>

The entire top row (`esc`, `F1`–`F12`, `ins`, `del`) is rendered from vector
(SVG) icons traced from the real keyboard (`assets/keyboard/mx-keys-mini/*.svg`).

## Lit keys, combo banner, and Caps Lock LED

Every held key illuminates at the same time and fades out in ~120 ms once
released. When `keyboard_show_combo` is enabled, a banner above the keyboard
shows the latest key or chord (e.g. `Ctrl+Shift+T`), or the last
`keyboard_max_keys` of them. The `caps lock` key carries a green LED dot kept in sync with the real Caps Lock state.

## Battery and Easy-Switch channel

Battery charge and the active Easy-Switch channel are read directly from the
keyboard over Logitech **HID++ 2.0**, through the Logi Bolt receiver (a direct
Bluetooth connection is implemented too, but not yet tested). The battery icon is drawn without a number by default —
**click it to show the percentage for 5 seconds** (click again to hide it). The
active Easy-Switch channel (`1`, `2`, or `3`) lights a green LED on
`F1`/`F2`/`F3`, matching the physical keyboard. KeyCast talks to the keyboard
itself, so it does not rely on Logi Options+ and runs alongside it, and it tells
the keyboard apart from a Logitech mouse paired to the same receiver.

<p align="center">
  <img src="images/battery-percent.png" width="240" alt="Top-right bar showing 95% next to the battery icon, minimize and close" /><br />
  <em>Clicking the battery icon reveals the charge percentage for 5 seconds.</em>
</p>

## `fn` key and `fn` lock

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
  <img src="images/fn-arrow.png" width="620" alt="End pressed lighting fn and right arrow with banner End" /><br />
  <em>Pressing <code>fn</code>+<code>→</code> (<code>End</code>) lights both <code>fn</code> and <code>→</code>.</em>
</p>

<table>
  <tr>
    <td align="center">
      <img src="images/fn-lock.png" width="560" alt="fn lock just turned on: green padlock on esc and banner F-Keys" /><br />
      <em>Right after <code>fn</code>+<code>esc</code>: the banner says <code>F-Keys</code> and the padlock on <code>esc</code> glows green.</em>
    </td>
    <td align="center">
      <img src="images/fn-lock-esc.png" width="182" alt="Close-up of the esc key with its padlock glowing green" /><br />
      <em>Close-up: the padlock stays green while fn lock is on.</em>
    </td>
  </tr>
</table>

## Move and resize

Drag the keyboard anywhere across monitors. To resize it, drag the bottom-right
corner from `0.5×` to `4×` (`keyboard_scale`, saved to `config.toml` with two
decimals). The corner shows a soft glowing border only while the mouse is over
it or while resizing.

<p align="center">
  <img src="images/resize-glow.png" width="220" alt="Bottom-right corner showing the resize hover glow" /><br />
  <em>The bottom-right resize corner glows softly on hover.</em>
</p>

## Minimize and close

Clicking the **minimize** dash on the top right folds the keyboard down to its
top bar (click again to unfold). Clicking **`X`** quits KeyCast cleanly, the
same as **Salir** in the tray menu.
