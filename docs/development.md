# Development

[← Back to the README](../README.md)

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
