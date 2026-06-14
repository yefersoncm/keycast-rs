//! Build script — Windows-only resource embedding.
//!
//! Two jobs, both needed for a shippable .exe (Hito 8):
//!   1. Embed an icon, version info, and an application manifest into the binary
//!      via `winresource`. Without this the .exe has a generic icon and a blank
//!      Properties → Details pane — a classic "looks like malware" signal for a
//!      keyboard-hook app, and the overlay would lack the PerMonitorV2 manifest.
//!   2. Statically link the MSVC C runtime (VCRuntime) via `static_vcruntime`, so
//!      a freshly-installed Windows runs the .exe without the "Visual C++
//!      Redistributable". The UCRT stays dynamic (it ships with Win10/11), which
//!      keeps the binary smaller.
//!
//! Both crates are Windows-only build-dependencies, so the whole body is gated on
//! `cfg(windows)` and the build still works when checking on other platforms.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/keycast.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");

    #[cfg(windows)]
    embed_windows_resources();
}

#[cfg(windows)]
fn embed_windows_resources() {
    // Self-contained binary: static VCRuntime, dynamic UCRT.
    static_vcruntime::metabuild();

    let mut res = winresource::WindowsResource::new();
    res.set("ProductName", "KeyCast");
    res.set("FileDescription", "KeyCast — keystroke visualizer");
    res.set("CompanyName", "Yeferson Cordoba");
    res.set(
        "LegalCopyright",
        "MIT License — github.com/yefersoncm/keycast-rs",
    );
    res.set("OriginalFilename", "keycast.exe");
    // FileVersion / ProductVersion are derived from CARGO_PKG_VERSION automatically.

    let ico = std::path::Path::new("assets/keycast.ico");
    if ico.exists() {
        res.set_icon("assets/keycast.ico");
    } else {
        // Don't fail the build on a fresh tree that hasn't generated the icon yet.
        println!(
            "cargo:warning=assets/keycast.ico missing — building without an embedded icon. \
             Regenerate it with: cargo test ui::icon::tests::dump_ico -- --ignored --nocapture"
        );
    }

    let manifest = std::path::Path::new("assets/app.manifest");
    if manifest.exists() {
        res.set_manifest_file("assets/app.manifest");
    }

    if let Err(e) = res.compile() {
        // A missing rc.exe (no Windows SDK) shouldn't be a hard failure for a
        // plain `cargo build`; warn so the dev knows resources weren't embedded.
        println!("cargo:warning=winresource could not embed resources: {e}");
    }
}
