//! Transparent click-through window: extended styles + per-pixel-alpha present.
//!
//! Two responsibilities live here, both Win32-specific:
//!
//!   1. `apply_overlay_styles` — after winit creates the window we add the
//!      extended styles winit doesn't expose:
//!        - WS_EX_LAYERED     allows per-pixel alpha via UpdateLayeredWindow
//!        - WS_EX_TRANSPARENT clicks pass straight through to whatever's behind
//!        - WS_EX_TOPMOST     always on top
//!        - WS_EX_TOOLWINDOW  hidden from Alt+Tab and the taskbar
//!        - WS_EX_NOACTIVATE  never steals focus
//!
//!   2. `LayeredWindow` — owns a 32bpp top-down DIB section and presents a
//!      tiny-skia `Pixmap` to the screen with `UpdateLayeredWindow`.
//!
//! The non-obvious part: softbuffer's `present()` does a normal BitBlt, which
//! ignores alpha — fine for opaque windows, useless for a transparent overlay.
//! For true per-pixel alpha the system has to *composite* our bitmap, which is
//! exactly what UpdateLayeredWindow + an AC_SRC_ALPHA BLENDFUNCTION does. The
//! bitmap must be premultiplied BGRA; tiny-skia gives us premultiplied RGBA, so
//! presenting is just a channel swap (R<->B) into the DIB bits.

use anyhow::{bail, Result};
use tiny_skia::Pixmap;

use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, GWL_EXSTYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_SHOWNOACTIVATE, ULW_ALPHA, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

/// Add the extended styles that turn a normal winit window into a transparent,
/// always-on-top overlay, then show it without taking focus.
///
/// `click_through` adds `WS_EX_TRANSPARENT` so clicks pass straight through;
/// pass `false` to let the window receive mouse input on its opaque pixels (so
/// the overlay can be dragged).
///
/// SAFETY: `hwnd` must be a valid window handle owned by this process (it comes
/// straight from the winit window we just created).
pub unsafe fn apply_overlay_styles(hwnd: HWND, click_through: bool) {
    let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let mut extended =
        current | WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    if click_through {
        extended |= WS_EX_TRANSPARENT;
    } else {
        extended &= !WS_EX_TRANSPARENT;
    }
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, extended as isize);

    // SWP_FRAMECHANGED makes the new ex-style take effect; pin to the top of the
    // z-order while we're here. We don't move or resize (UpdateLayeredWindow does that).
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
    );

    // SW_SHOWNOACTIVATE: visible but never grabs the foreground. The window stays
    // invisible until the first UpdateLayeredWindow anyway.
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
}

/// Current cursor position in virtual-desktop (physical) coordinates — the same
/// space `UpdateLayeredWindow` positions in, so it's reliable for dragging.
///
/// SAFETY: always safe to call.
pub unsafe fn cursor_pos() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    (p.x, p.y)
}

/// Whether the primary (left) mouse button is currently held, read from the
/// global async key state. Works regardless of which window has focus, so we can
/// drive the drag by polling instead of relying on winit delivering mouse events
/// to a background, no-activate, topmost window (which it doesn't do reliably).
///
/// SAFETY: always safe to call.
pub unsafe fn left_button_down() -> bool {
    (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0
}

/// Whether the Escape key is currently held, read from the global async key
/// state — lets us leave edit-position mode without relying on winit key events
/// (a no-activate background window doesn't receive them reliably).
///
/// SAFETY: always safe to call.
pub unsafe fn escape_down() -> bool {
    (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0
}

/// Owns the GDI resources used to blit a premultiplied-alpha bitmap to a layered
/// window. Created once per window; reused for every frame.
pub struct LayeredWindow {
    hwnd: HWND,
    /// Memory DC holding the DIB section.
    mem_dc: HDC,
    /// The 32bpp top-down DIB section we draw into.
    bitmap: HBITMAP,
    /// The object that was selected into `mem_dc` before our bitmap (restored on drop).
    old_obj: HGDIOBJ,
    /// Raw pointer to the DIB's pixel bits (BGRA, top-down). Owned by `bitmap`.
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl LayeredWindow {
    /// Allocate a `width`x`height` premultiplied-BGRA DIB section bound to `hwnd`.
    ///
    /// SAFETY: `hwnd` must be a valid, layered (WS_EX_LAYERED) window owned by
    /// this process. Call `apply_overlay_styles` first.
    pub unsafe fn new(hwnd: HWND, width: i32, height: i32) -> Result<Self> {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            bail!("GetDC(NULL) failed");
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        if mem_dc.is_null() {
            bail!("CreateCompatibleDC failed");
        }

        // Negative height => top-down DIB, so row 0 is the top. That matches
        // tiny-skia's pixel order, so we don't have to flip vertically.
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB as u32;

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            mem_dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(mem_dc);
            bail!("CreateDIBSection failed");
        }

        let old_obj = SelectObject(mem_dc, bitmap as HGDIOBJ);

        Ok(Self {
            hwnd,
            mem_dc,
            bitmap,
            old_obj,
            bits: bits as *mut u8,
            width,
            height,
        })
    }

    /// Present a tiny-skia pixmap at virtual-desktop position `(x, y)`.
    ///
    /// The pixmap must be the same size as this window. tiny-skia stores
    /// premultiplied RGBA; the DIB wants premultiplied BGRA, so we swap R and B
    /// while copying. `UpdateLayeredWindow` then composites it with per-pixel alpha.
    ///
    /// SAFETY: `pixmap` dimensions must equal `self.width`/`self.height`.
    pub unsafe fn present(&self, pixmap: &Pixmap, x: i32, y: i32) {
        debug_assert_eq!(pixmap.width() as i32, self.width);
        debug_assert_eq!(pixmap.height() as i32, self.height);

        let src = pixmap.data();
        let pixel_count = (self.width * self.height) as usize;
        let dst = std::slice::from_raw_parts_mut(self.bits, pixel_count * 4);

        for i in 0..pixel_count {
            let o = i * 4;
            dst[o] = src[o + 2]; // B
            dst[o + 1] = src[o + 1]; // G
            dst[o + 2] = src[o]; // R
            dst[o + 3] = src[o + 3]; // A
        }

        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,    // use the bitmap's own per-pixel alpha
            AlphaFormat: AC_SRC_ALPHA as u8, // bitmap is premultiplied
        };
        let dst_pos = POINT { x, y };
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let src_pos = POINT { x: 0, y: 0 };

        let ok = UpdateLayeredWindow(
            self.hwnd,
            std::ptr::null_mut(), // hdcDst: NULL => default screen DC
            &dst_pos,
            &size,
            self.mem_dc,
            &src_pos,
            0, // crKey: unused with ULW_ALPHA
            &blend,
            ULW_ALPHA,
        );
        if ok == 0 {
            log::warn!("UpdateLayeredWindow failed");
        }
    }
}

impl Drop for LayeredWindow {
    fn drop(&mut self) {
        // SAFETY: these handles were created in `new` and never handed out.
        unsafe {
            SelectObject(self.mem_dc, self.old_obj);
            DeleteObject(self.bitmap as HGDIOBJ);
            DeleteDC(self.mem_dc);
        }
    }
}
