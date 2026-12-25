//! Cached on-screen keyboard renderer for [`DisplayMode::Keyboard`].
//!
//! Renders the static graphite keyboard deck (top ridge, rounded chassis, all
//! resting keycaps, finger dishes, homing bars, dimmed firmware keys, and
//! legends/icons) **once** into a cached [`Pixmap`]. That base cache is only
//! invalidated when the layout, scale, theme, combo-strip reservation, or
//! canvas size changes.
//!
//! Each active frame simply `memcpy`s the cached base buffer and paints only
//! the currently lit/fading keys plus the optional combination banner above
//! the keyboard.

#![allow(clippy::too_many_arguments)]

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use fontdue::{Font, LineMetrics};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, Point, RadialGradient, SpreadMode, Stroke, Transform,
};

use crate::battery::BatteryStatus;
use crate::config::{sanitize_keyboard_scale, KeyHighlight, KeyLegends, ThemeConfig};
use crate::keyboard::{
    legend_face, ArrowDir, KeyDef, KeyIcon, KeyStyle, KeyboardLayout, LayoutFamily, LegendFace,
    ModSymbol, TextAlign, ISO_ENTER_NOTCH,
};

use super::renderer::{
    composite_mask, fill_round_rect, fill_round_rect_vgrad, rgba_with_opacity, round_rect_path,
    stroke_round_rect, Glyph,
};
use super::rgb::GlowMask;
use super::svg_icon::{self, SvgIcon, SvgPaint, SvgShape};

/// Active illumination state for one key in [`KeyboardLayout::keys`].
#[derive(Debug, Clone, Copy)]
pub struct LitKey {
    /// Index into `layout.keys`.
    pub index: usize,
    /// Highlight strength in `0.0..=1.0` (`1.0` while held, fading to `0.0` on release).
    pub intensity: f32,
    /// How the key was typed, fixed when it went down.
    pub typed: Typed,
}

/// What a key press produced: it selects which part of the legend lights
/// ([`KeyHighlight::Legend`]) and the letter case on generic keyboards.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Typed {
    pub shift: bool,
    /// The real AltGr, not just any Ctrl+Alt.
    pub altgr: bool,
    /// Caps Lock was on.
    pub caps: bool,
    /// The top-row key sent the key its small label names (F1-F12, Insert,
    /// Delete), not its special or media function.
    pub plain: bool,
}

impl Typed {
    /// Whether a letter typed this way comes out uppercase.
    pub fn upper(self) -> bool {
        self.shift ^ self.caps
    }
}

/// Parts of a key's legend, as bits of the set to draw. Everything that is not
/// one of the others (letter, lower symbol, word, icon, the Windows half of a
/// split legend).
const MAIN: u8 = 1;
/// The upper (Shift) symbol of a two-symbol key.
const UPPER: u8 = 2;
/// The AltGr symbol.
const ALTGR: u8 = 4;
/// The small label of an MX top-row key (`F1`, `ins`, `del`).
const SUB: u8 = 8;
/// The Mac half of a split legend and its divider line.
const OTHER: u8 = 16;
const ALL_PARTS: u8 = MAIN | UPPER | ALTGR | SUB | OTHER;

/// The text of an MX top-row face that names the plain key it sends. `del`
/// prints it as its main text, next to the icon of its special function.
fn sub_label(key: &KeyDef) -> Option<&'static str> {
    key.secondary
        .or((key.primary == "del").then_some(key.primary))
}

/// The one part of `key`'s legend that typing it as `typed` produced.
fn produced_part(family: LayoutFamily, key: &KeyDef, typed: Typed) -> u8 {
    if typed.altgr && key.alt_gr.is_some() {
        return ALTGR;
    }
    match key.style {
        KeyStyle::FnRow { .. }
            if family == LayoutFamily::MxKeysMini && typed.plain && sub_label(key).is_some() =>
        {
            SUB
        }
        KeyStyle::DualSymbol { .. } if !typed.altgr => match key.secondary {
            // A letter drawn as two symbols (`ç`/`Ç`) follows Caps Lock too.
            Some(upper) if is_letter(key.primary) && key.primary.to_uppercase() == upper => {
                if typed.upper() {
                    UPPER
                } else {
                    MAIN
                }
            }
            Some(_) if typed.shift => UPPER,
            _ => MAIN,
        },
        _ => MAIN,
    }
}

fn is_letter(text: &str) -> bool {
    !text.is_empty() && text.chars().all(char::is_alphabetic)
}

/// The text of a letter key: generic keyboards show the case typing would
/// produce, the MX Keys Mini its printed capitals.
fn letter_legend(family: LayoutFamily, key: &KeyDef, upper: bool) -> Cow<'static, str> {
    if family == LayoutFamily::Generic && !upper && is_letter(key.primary) {
        Cow::Owned(key.primary.to_lowercase())
    } else {
        Cow::Borrowed(key.primary)
    }
}

/// Which lock lights are on (drawn on the keys with a `led_dot`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LockLeds {
    pub caps: bool,
    pub num: bool,
    pub scroll: bool,
}

impl LockLeds {
    /// Whether the light on `key` (by its first code: Caps, Num or Scroll
    /// Lock) is on.
    fn lit_for(&self, key: &KeyDef) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_CAPITAL, VK_NUMLOCK, VK_SCROLL};
        match key.codes.first().map(|c| c.0) {
            Some(v) if v == u32::from(VK_CAPITAL) => self.caps,
            Some(v) if v == u32::from(VK_NUMLOCK) => self.num,
            Some(v) if v == u32::from(VK_SCROLL) => self.scroll,
            _ => false,
        }
    }
}

/// Optional banner shown above the keyboard with the latest key/chord label.
#[derive(Debug, Clone, Copy)]
pub struct ComboBanner<'a> {
    pub text: &'a str,
    pub opacity: f32,
}

/// Legend font sizes in px at scale 1.0.
const WORD_PX: f32 = 11.2;
/// Two-line word legends (`Re\nPág`) and the AltGr legend.
const WORD2_PX: f32 = 9.6;
const ALTGR_PX: f32 = 9.8;
const STACK_WORD_PX: f32 = 8.8;
const SPLIT_LEFT_PX: f32 = 9.4;
const SPLIT_RIGHT_PX: f32 = 8.0;

/// Battery icon units (its design's 76 x 20 view box) per px at scale 1.0.
const BATTERY_UNIT: f32 = 0.8;

/// Corner radius of the chassis, in px at scale 1.0.
pub(super) const CHASSIS_RADIUS: f32 = 18.0;

/// Width of each legends-selector option on the top bar, in px at scale 1.0.
const SELECTOR_OPT_W: f32 = 36.0;

/// Width of the minimize dash on the top bar, in px at scale 1.0.
const MIN_BTN_W: f32 = 12.0;
/// Distance from the top bar's right end to the center of the close (X) and
/// minimize buttons, in px at scale 1.0.
const CLOSE_CX_FROM_RIGHT: f32 = 16.0;
const MIN_CX_FROM_RIGHT: f32 = 40.0;
/// Width of each top-bar button's hit area, in px at scale 1.0.
const BTN_HIT_W: f32 = 22.0;

/// Pixel metrics for a keyboard layout at a given scale.
#[derive(Debug, Clone, Copy)]
pub struct KeyboardMetrics {
    /// Which keyboard is drawn (its top-bar chrome follows it).
    pub family: LayoutFamily,
    /// Whether the numeric keypad is drawn.
    pub numpad: bool,
    pub scale: f32,
    pub unit_px: f32,
    pub key_gap: f32,
    pub outer_pad: f32,
    pub combo_strip_h: f32,
    pub top_ridge_h: f32,
    pub chassis_x: f32,
    pub chassis_y: f32,
    pub chassis_w: f32,
    pub chassis_h: f32,
    pub matrix_x: f32,
    pub matrix_y: f32,
    pub canvas_w: u32,
    pub canvas_h: u32,
}

impl KeyboardMetrics {
    /// Compute pixel dimensions for `layout` at `raw_scale`, with its numeric
    /// keypad if it has one and `numpad` is set.
    pub fn new(layout: &KeyboardLayout, numpad: bool, raw_scale: f32, show_combo: bool) -> Self {
        let numpad = numpad && layout.has_numpad();
        let scale = sanitize_keyboard_scale(raw_scale);
        let unit_px = 50.0 * scale;
        let key_gap = 4.0 * scale;
        let bezel_pad = 11.0 * scale;
        // Tall enough to carry the centered wordmark, like the physical top bar.
        let top_ridge_h = 26.0 * scale;
        let outer_pad = 8.0 * scale;
        let combo_strip_h = if show_combo {
            (44.0 * scale).ceil()
        } else {
            0.0
        };

        let matrix_w = layout.matrix_width_u(numpad) * unit_px;
        let matrix_h = layout.height_u * unit_px;
        let chassis_w = matrix_w + 2.0 * bezel_pad;
        let chassis_h = matrix_h + 2.0 * bezel_pad;

        let canvas_w = (chassis_w + 2.0 * outer_pad).ceil().max(64.0) as u32;
        let canvas_h = (combo_strip_h + top_ridge_h + chassis_h + 2.0 * outer_pad)
            .ceil()
            .max(64.0) as u32;

        let chassis_x = outer_pad;
        let chassis_y = outer_pad + combo_strip_h + top_ridge_h;
        let matrix_x = chassis_x + bezel_pad;
        let matrix_y = chassis_y + bezel_pad;

        Self {
            family: layout.family,
            numpad,
            scale,
            unit_px,
            key_gap,
            outer_pad,
            combo_strip_h,
            top_ridge_h,
            chassis_x,
            chassis_y,
            chassis_w,
            chassis_h,
            matrix_x,
            matrix_y,
            canvas_w,
            canvas_h,
        }
    }

    /// `(x, y, w, h)` of the raised top bar that carries the logo; its lower
    /// part tucks under the chassis, so only `top_ridge_h` of it is visible.
    pub fn ridge_rect(&self) -> (f32, f32, f32, f32) {
        let inset = 22.0 * self.scale;
        let w = (self.chassis_w - 2.0 * inset).max(20.0);
        (
            self.chassis_x + inset,
            self.chassis_y - self.top_ridge_h,
            w,
            self.top_ridge_h + 8.0 * self.scale,
        )
    }

    /// `(x, y, w, h)` of the minimize button's hit area: the dash on the
    /// right of the top bar, padded so it is easy to click.
    pub fn minimize_rect(&self) -> (f32, f32, f32, f32) {
        self.top_button_rect(MIN_CX_FROM_RIGHT)
    }

    /// `(x, y, w, h)` of the close (X) button's hit area, at the right end of
    /// the top bar.
    pub fn close_rect(&self) -> (f32, f32, f32, f32) {
        self.top_button_rect(CLOSE_CX_FROM_RIGHT)
    }

    /// Hit area of a top-bar button centered `from_right` px (at scale 1.0)
    /// left of the bar's right end.
    fn top_button_rect(&self, from_right: f32) -> (f32, f32, f32, f32) {
        let (rx, ry, rw, _) = self.ridge_rect();
        let s = self.scale;
        let cx = rx + rw - from_right * s;
        let w = BTN_HIT_W * s;
        (cx - w * 0.5, ry, w, self.top_ridge_h)
    }

    /// How many options of the legends selector are offered (the first ones
    /// of [`KeyLegends::ALL`]): a generic keyboard has no "as printed"
    /// Logitech legends, so only Windows and Mac.
    pub fn legend_option_count(&self) -> usize {
        match self.family {
            LayoutFamily::MxKeysMini => 3,
            LayoutFamily::Generic => 2,
        }
    }

    /// The legends actually drawn for the `chosen` ones: a generic keyboard
    /// shows its "as printed" legends as the Windows ones.
    pub fn effective_legends(&self, chosen: KeyLegends) -> KeyLegends {
        match (self.family, chosen) {
            (LayoutFamily::Generic, KeyLegends::Real) => KeyLegends::Windows,
            _ => chosen,
        }
    }

    /// `(x, y, w, h)` of each option of the legends selector (in
    /// [`KeyLegends::ALL`] order), on the left of the top bar.
    pub fn legend_option_rects(&self) -> [(f32, f32, f32, f32); 3] {
        let (rx, ry, _, _) = self.ridge_rect();
        let s = self.scale;
        let h = (self.top_ridge_h - 8.0 * s).max(8.0);
        let y = ry + (self.top_ridge_h - h) * 0.5;
        let w = SELECTOR_OPT_W * s;
        let x0 = rx + 16.0 * s;
        [0.0, 1.0, 2.0].map(|i| (x0 + i * (w + 2.0 * s), y, w, h))
    }

    /// Center of the system icon (Windows, Apple or Logitech) shown on the
    /// right of the top bar, just left of the minimize button.
    pub fn os_icon_center(&self) -> (f32, f32) {
        let (mx, my, _, mh) = self.minimize_rect();
        (mx - 9.0 * self.scale, my + mh * 0.5)
    }

    /// `(x, y, w, h)` of the battery icon on the top bar (cell and tip),
    /// right-aligned 15 px (scaled) left of the system icon's center. The
    /// battery is drawn in 20-unit-tall design units of `BATTERY_UNIT * scale`
    /// px; this rect spans units 1-32.8 across and 3-17 down.
    pub fn battery_rect(&self) -> (f32, f32, f32, f32) {
        let s = self.scale;
        let u = BATTERY_UNIT * s;
        let (icx, icy) = self.os_icon_center();
        let x0 = icx - 15.0 * s - 32.8 * u;
        let y0 = icy - 10.0 * u;
        (x0 + u, y0 + 3.0 * u, 31.8 * u, 14.0 * u)
    }

    /// `(x, y, w, h)` of the visible body (top bar plus chassis): the opaque
    /// part of the canvas, where a press can start a drag.
    pub fn body_rect(&self) -> (f32, f32, f32, f32) {
        let (_, ry, _, _) = self.ridge_rect();
        (
            self.chassis_x,
            ry,
            self.chassis_w,
            self.chassis_y + self.chassis_h - ry,
        )
    }

    /// `(x, y, w, h)` of the bottom-right resize grip, in canvas pixels. It
    /// sits inside the chassis so its pixels are opaque and catch the mouse.
    pub fn resize_grip_rect(&self) -> (f32, f32, f32, f32) {
        let size = (22.0 * self.scale).max(14.0);
        let right = self.chassis_x + self.chassis_w;
        let bottom = self.chassis_y + self.chassis_h;
        (right - size, bottom - size, size, size)
    }

    /// Visual `(x, y, w, h)` rectangle of `key` in canvas pixels.
    pub(super) fn key_rect(&self, key: &KeyDef) -> (f32, f32, f32, f32) {
        let half = self.key_gap * 0.5;
        let x = self.matrix_x + key.x * self.unit_px + half;
        let y = self.matrix_y + key.y * self.unit_px + half;
        let w = (key.w * self.unit_px - self.key_gap).max(2.0);
        let h = (key.h * self.unit_px - self.key_gap).max(2.0);
        (x, y, w, h)
    }

    /// Where the legends of `key` go: the upper part of an ISO Enter, the
    /// whole key otherwise.
    fn legend_rect(&self, key: &KeyDef) -> (f32, f32, f32, f32) {
        let (x, y, w, h) = self.key_rect(key);
        match key.style {
            KeyStyle::IsoEnter => (
                x,
                y,
                w,
                (key.h * 0.5 * self.unit_px - self.key_gap).max(2.0),
            ),
            _ => (x, y, w, h),
        }
    }

    /// Outline of `key`, grown by `grow` px on every side and moved `dy` px
    /// down: a rounded rectangle, or the "L" of an ISO Enter.
    fn key_path(&self, key: &KeyDef, grow: f32, dy: f32) -> Option<Path> {
        let (x, y, w, h) = self.key_rect(key);
        let r = self.key_radius(key) + grow;
        let (x, y, w, h) = (x - grow, y - grow + dy, w + 2.0 * grow, h + 2.0 * grow);
        match key.style {
            KeyStyle::IsoEnter => {
                // Upper part over the whole width; the lower part starts
                // `ISO_ENTER_NOTCH` further right.
                let notch_x = x + ISO_ENTER_NOTCH * self.unit_px;
                let notch_y = y + key.h * 0.5 * self.unit_px - self.key_gap + 2.0 * grow;
                rounded_polygon(
                    &[
                        (x, y),
                        (x + w, y),
                        (x + w, y + h),
                        (notch_x, y + h),
                        (notch_x, notch_y),
                        (x, notch_y),
                    ],
                    r,
                )
            }
            _ => round_rect_path(x, y, w, h, r),
        }
    }

    pub(super) fn key_radius(&self, key: &KeyDef) -> f32 {
        match key.style {
            KeyStyle::Arrow { .. } => 5.0 * self.scale,
            KeyStyle::FnRow { .. } => 6.0 * self.scale,
            _ => 7.0 * self.scale,
        }
    }
}

/// Cache key determining when the pre-rendered resting keyboard must be rebuilt.
#[derive(Clone, PartialEq)]
pub(super) struct KeyboardCacheKey {
    pub canvas_w: u32,
    pub canvas_h: u32,
    pub layout_id: &'static str,
    pub numpad: bool,
    pub scale_bits: u32,
    pub theme: ThemeConfig,
    pub show_combo: bool,
    pub legends: KeyLegends,
    pub battery: Option<BatteryStatus>,
    pub channel: Option<u8>,
    pub fn_lock: bool,
    pub show_battery_percent: bool,
}

/// Cached resting keyboard [`Pixmap`] and its resolved metrics.
pub(super) struct KeyboardCache {
    pub key: KeyboardCacheKey,
    pub base: Pixmap,
    /// `base` with uppercase letters (generic keyboards); built on the first
    /// Shift or Caps Lock.
    pub upper_base: Option<Pixmap>,
    pub metrics: KeyboardMetrics,
    /// Where the RGB lighting shows; built on first use, `None` without it.
    pub glow: Option<GlowMask>,
}

/// Multi-size glyph cache keyed by `(tenths_of_px, char)` for keyboard legends
/// and the combination banner.
#[derive(Default)]
pub(super) struct ScaledGlyphCache {
    scale_bits: u32,
    lines: HashMap<u16, LineMetrics>,
    glyphs: HashMap<(u16, char), Glyph>,
}

impl ScaledGlyphCache {
    pub fn sync_scale(&mut self, scale: f32) {
        let bits = scale.to_bits();
        if self.scale_bits != bits {
            self.scale_bits = bits;
            self.lines.clear();
            self.glyphs.clear();
        }
    }

    fn quantize_size(px: f32) -> u16 {
        (px * 10.0).round().clamp(40.0, 2000.0) as u16
    }

    pub fn ensure_text(&mut self, font: &Font, size_px: f32, text: &str) -> u16 {
        let key = Self::quantize_size(size_px);
        let actual_px = key as f32 / 10.0;
        self.lines.entry(key).or_insert_with(|| {
            font.horizontal_line_metrics(actual_px)
                .unwrap_or(LineMetrics {
                    ascent: actual_px * 0.8,
                    descent: -actual_px * 0.2,
                    line_gap: 0.0,
                    new_line_size: actual_px,
                })
        });
        for ch in text.chars() {
            self.glyphs.entry((key, ch)).or_insert_with(|| {
                let (metrics, coverage) = font.rasterize(ch, actual_px);
                Glyph { metrics, coverage }
            });
        }
        key
    }

    pub fn measure(&self, size_key: u16, text: &str) -> f32 {
        text.chars()
            .map(|c| {
                self.glyphs
                    .get(&(size_key, c))
                    .map(|g| g.metrics.advance_width)
                    .unwrap_or(0.0)
            })
            .sum()
    }

    /// Like [`Self::draw_aligned`] but anchored on the text's baseline.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_at_baseline(
        &self,
        pixmap: &mut Pixmap,
        size_key: u16,
        text: &str,
        anchor_x: f32,
        baseline_y: f32,
        align: TextAlign,
        rgba: [u8; 4],
        opacity: f32,
    ) {
        let Some(line) = self.lines.get(&size_key) else {
            return;
        };
        let center_y = baseline_y - (line.ascent + line.descent) * 0.5;
        self.draw_aligned(
            pixmap, size_key, text, anchor_x, center_y, align, rgba, opacity,
        );
    }

    pub fn draw_aligned(
        &self,
        pixmap: &mut Pixmap,
        size_key: u16,
        text: &str,
        anchor_x: f32,
        center_y: f32,
        align: TextAlign,
        rgba: [u8; 4],
        opacity: f32,
    ) {
        if text.is_empty() || opacity <= 0.0 {
            return;
        }
        let Some(line) = self.lines.get(&size_key) else {
            return;
        };
        let total_w = self.measure(size_key, text);
        let mut pen = match align {
            TextAlign::Left => anchor_x,
            TextAlign::Center => anchor_x - total_w * 0.5,
            TextAlign::Right => anchor_x - total_w,
        };
        // `line.ascent > 0` and `line.descent <= 0`; optical center sits at
        // `baseline - (ascent + descent) / 2`.
        let baseline = center_y + (line.ascent + line.descent) * 0.5;
        let alpha = (rgba[3] as f32 / 255.0) * opacity;
        let rgb = (rgba[0], rgba[1], rgba[2]);

        for ch in text.chars() {
            if let Some(g) = self.glyphs.get(&(size_key, ch)) {
                let gx = (pen + g.metrics.xmin as f32).round() as i32;
                let gy =
                    (baseline - g.metrics.ymin as f32 - g.metrics.height as f32).round() as i32;
                composite_mask(
                    pixmap,
                    &g.coverage,
                    g.metrics.width,
                    g.metrics.height,
                    gx,
                    gy,
                    rgb,
                    alpha,
                );
                pen += g.metrics.advance_width;
            }
        }
    }
}

/// Pre-populate all glyph bitmaps needed to paint the resting or lit legends of `layout`.
pub(super) fn cache_layout_glyphs(
    glyphs: &mut ScaledGlyphCache,
    font: &Font,
    layout: &KeyboardLayout,
    metrics: &KeyboardMetrics,
    legends: KeyLegends,
) {
    let s = metrics.scale;
    let legends = metrics.effective_legends(legends);
    for key in layout.visible_keys(metrics.numpad) {
        if let Some(face) = top_row_face(metrics.family, key) {
            let key_h = metrics.key_rect(key).3;
            for t in &face.texts {
                glyphs.ensure_text(font, face.text_px(t.size, key_h), &t.text);
            }
        }
        if let Some(ag) = key.alt_gr {
            glyphs.ensure_text(font, ALTGR_PX * s, ag);
        }
        match legend_face(metrics.family, key, legends) {
            Some(LegendFace::Word(t)) => {
                glyphs.ensure_text(font, WORD_PX * s, t);
            }
            Some(LegendFace::Stacked { word, .. }) => {
                glyphs.ensure_text(font, STACK_WORD_PX * s, word);
            }
            Some(LegendFace::Split { left, right, .. }) => {
                glyphs.ensure_text(font, SPLIT_LEFT_PX * s, left);
                glyphs.ensure_text(font, SPLIT_RIGHT_PX * s, right);
            }
            Some(LegendFace::WinLogo) | None => {}
        }
        match key.style {
            KeyStyle::FnRow { icon } => {
                if let Some(KeyIcon::EasySwitch) = icon {
                    glyphs.ensure_text(font, 10.5 * s, key.primary);
                } else if icon.is_none() {
                    glyphs.ensure_text(font, 11.0 * s, key.primary);
                }
                if let Some(sec) = key.secondary {
                    glyphs.ensure_text(font, 8.2 * s, sec);
                }
            }
            KeyStyle::Alpha { .. } => {
                for upper in [false, true] {
                    let letter = letter_legend(metrics.family, key, upper);
                    glyphs.ensure_text(font, 15.0 * s, &letter);
                }
            }
            KeyStyle::DualSymbol { .. } => {
                glyphs.ensure_text(font, 12.0 * s, key.primary);
                if let Some(sec) = key.secondary {
                    glyphs.ensure_text(font, 11.5 * s, sec);
                }
            }
            KeyStyle::Word { .. } | KeyStyle::IsoEnter => {
                if key.primary.contains('\n') {
                    for line in key.primary.lines() {
                        glyphs.ensure_text(font, WORD2_PX * s, line);
                    }
                } else {
                    glyphs.ensure_text(font, 11.2 * s, key.primary);
                }
            }
            KeyStyle::Space | KeyStyle::Arrow { .. } => {}
        }
    }
    // Battery percentage text (shown when the battery icon is clicked).
    glyphs.ensure_text(font, 14.0 * BATTERY_UNIT * s, "0123456789%");
}

/// Which top-row indicators are on: the Easy-Switch channel LED (F1-F3) and
/// the fn lock padlock on esc.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct KeyIndicators {
    pub channel: Option<u8>,
    pub fn_lock: bool,
}

/// The resting keycap of `key` without its legend: body, finger dish, F/J
/// homing bar and lock-light dot. `shadow` adds the keywell drop shadow, left
/// out when repainting a cap that already has it around.
fn paint_resting_cap(
    pixmap: &mut Pixmap,
    metrics: &KeyboardMetrics,
    key: &KeyDef,
    theme: &ThemeConfig,
    shadow: bool,
) {
    let s = metrics.scale;
    let (x, y, w, h) = metrics.key_rect(key);

    // Blend a touch of `theme.resting_bg` into the graphite keycaps so custom
    // themes subtly tint the board while keeping the recognizable graphite look.
    let cap_top = mix_rgba([60, 62, 68, 255], theme.resting_bg, 0.18);
    let cap_bot = mix_rgba([48, 50, 55, 255], theme.resting_bg, 0.18);
    let cap_border = mix_rgba([30, 31, 35, 240], theme.resting_border, 0.15);

    let dim_top = [46, 48, 53, 235];
    let dim_bot = [40, 42, 46, 235];
    let dim_border = [34, 35, 39, 190];

    if let (Some(keywell), Some(cap)) = (
        metrics.key_path(key, 0.0, 0.9 * s),
        metrics.key_path(key, 0.0, 0.0),
    ) {
        if key.is_illuminable() {
            // Subtle keywell drop shadow.
            if shadow {
                fill_path(pixmap, &keywell, Color::from_rgba8(22, 23, 27, 175));
            }
            fill_path_vgrad(
                pixmap,
                &cap,
                y,
                y + h,
                rgba_with_opacity(cap_top, 1.0),
                rgba_with_opacity(cap_bot, 1.0),
            );
            stroke_path(
                pixmap,
                &cap,
                (1.1 * s).max(0.8),
                rgba_with_opacity(cap_border, 1.0),
            );
        } else {
            // Attenuated style for firmware-only keys (`fn`, `F1`–`F5`).
            fill_path_vgrad(
                pixmap,
                &cap,
                y,
                y + h,
                rgba_with_opacity(dim_top, 1.0),
                rgba_with_opacity(dim_bot, 1.0),
            );
            stroke_path(
                pixmap,
                &cap,
                (0.9 * s).max(0.7),
                rgba_with_opacity(dim_border, 1.0),
            );
        }
    }

    // Concave circular finger dish on 1u typing keys (the MX Keys Mini's
    // spherical keycaps; generic keycaps are flat).
    let has_dish = metrics.family == LayoutFamily::MxKeysMini
        && matches!(
            key.style,
            KeyStyle::Alpha { .. } | KeyStyle::DualSymbol { dish: true }
        );
    if has_dish {
        draw_finger_dish(pixmap, x + w * 0.5, y + h * 0.5, w.min(h) * 0.39, s);
    }

    // Tactile homing bar on F and J.
    if matches!(key.style, KeyStyle::Alpha { homing: true }) {
        let bar_w = 10.5 * s;
        let bar_h = (1.6 * s).max(1.0);
        fill_round_rect(
            pixmap,
            x + (w - bar_w) * 0.5,
            y + h - 7.5 * s,
            bar_w,
            bar_h,
            bar_h * 0.5,
            Color::from_rgba8(145, 150, 160, 175),
        );
    }

    // Caps Lock corner indicator dot.
    if matches!(key.style, KeyStyle::Word { led_dot: true, .. }) {
        fill_circle(
            pixmap,
            x + 6.5 * s,
            y + 6.5 * s,
            (1.6 * s).max(1.0),
            Color::from_rgba8(120, 125, 134, 155),
        );
    }
}

fn resting_legend_color(key: &KeyDef, theme: &ThemeConfig, legends: KeyLegends) -> [u8; 4] {
    // "As the keyboard looks" shows every legend at full strength.
    if key.is_illuminable() || legends == KeyLegends::Real {
        [theme.text[0], theme.text[1], theme.text[2], 232]
    } else {
        // Muted legend on never-illuminable keys (`fn`, `F1`–`F5`).
        [theme.text[0], theme.text[1], theme.text[2], 92]
    }
}

/// The Easy-Switch channel LED on F1-F3; the fn lock lights the padlock
/// printed on esc (the keyboard has no LED for it).
fn paint_key_indicator(
    pixmap: &mut Pixmap,
    metrics: &KeyboardMetrics,
    key: &KeyDef,
    indicators: KeyIndicators,
) {
    let Some(face) = top_row_face(metrics.family, key) else {
        return;
    };
    let rect = metrics.key_rect(key);
    let col = key.x.round() as u8;
    if col == 0 && indicators.fn_lock {
        face.draw_indicator_lit(pixmap, rect);
    } else if indicators.channel == Some(col) {
        if let Some((lx, ly, lr)) = face.led_in(rect) {
            paint_channel_led(pixmap, lx, ly, lr);
        }
    }
}

/// Build the cached base [`Pixmap`] containing the graphite chassis and all resting keys.
pub(super) fn build_base_pixmap(
    canvas_w: u32,
    canvas_h: u32,
    layout: &KeyboardLayout,
    metrics: &KeyboardMetrics,
    theme: &ThemeConfig,
    glyphs: &ScaledGlyphCache,
    legends: KeyLegends,
    battery: Option<BatteryStatus>,
    channel: Option<u8>,
    fn_lock: bool,
    show_battery_percent: bool,
    upper: bool,
) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(canvas_w, canvas_h)?;
    pixmap.fill(Color::TRANSPARENT);

    let s = metrics.scale;
    let legends = metrics.effective_legends(legends);

    // 1. Raised graphite top bar carrying the wordmark, matching the top profile.
    let (ridge_x, ridge_y, ridge_w, ridge_h) = metrics.ridge_rect();
    let ridge_r = 10.0 * s;
    fill_round_rect_vgrad(
        &mut pixmap,
        ridge_x,
        ridge_y,
        ridge_w,
        ridge_h,
        ridge_r,
        Color::from_rgba8(72, 74, 80, 246),
        Color::from_rgba8(58, 60, 66, 248),
    );
    stroke_round_rect(
        &mut pixmap,
        ridge_x,
        ridge_y,
        ridge_w,
        ridge_h,
        ridge_r,
        (1.0 * s).max(0.8),
        Color::from_rgba8(34, 35, 39, 210),
    );
    // Minimize button: a dash on the top-right of the bar.
    let pill_w = MIN_BTN_W * s;
    let pill_h = 3.2 * s;
    let pill_x = ridge_x + ridge_w - MIN_CX_FROM_RIGHT * s - pill_w * 0.5;
    let pill_y = ridge_y + (metrics.top_ridge_h - pill_h) * 0.5;
    fill_round_rect(
        &mut pixmap,
        pill_x,
        pill_y,
        pill_w,
        pill_h,
        pill_h * 0.5,
        Color::from_rgba8(150, 154, 162, 235),
    );
    // Close button: an X at the right end of the bar.
    {
        let cx = ridge_x + ridge_w - CLOSE_CX_FROM_RIGHT * s;
        let cy = ridge_y + metrics.top_ridge_h * 0.5;
        let half = 4.2 * s;
        let width = (1.6 * s).max(1.0);
        let color = Color::from_rgba8(150, 154, 162, 235);
        draw_line(
            &mut pixmap,
            cx - half,
            cy - half,
            cx + half,
            cy + half,
            width,
            color,
        );
        draw_line(
            &mut pixmap,
            cx - half,
            cy + half,
            cx + half,
            cy - half,
            width,
            color,
        );
    }
    // Logo, centered on the visible part of the top bar (as on the keyboard).
    if metrics.family == LayoutFamily::MxKeysMini {
        draw_logo(
            &mut pixmap,
            ridge_x + ridge_w * 0.5,
            ridge_y + metrics.top_ridge_h * 0.5,
            metrics.unit_px,
            Color::from_rgba8(178, 180, 186, 255),
        );
    }
    // Legends selector (Windows | Apple | Logitech icons) on the left of the top bar.
    draw_legends_selector(&mut pixmap, metrics, legends);
    // Icon of the selected legends on the right of the top bar.
    draw_os_icon(&mut pixmap, metrics, legends);
    // Keyboard battery, left of that icon.
    if let Some(b) = battery {
        draw_battery(&mut pixmap, metrics, glyphs, b, show_battery_percent);
    }

    // 2. Main anodized-graphite rounded chassis.
    let chassis_r = CHASSIS_RADIUS * s;
    // Soft outer shadow ring.
    fill_round_rect(
        &mut pixmap,
        metrics.chassis_x,
        metrics.chassis_y + 1.5 * s,
        metrics.chassis_w,
        metrics.chassis_h,
        chassis_r,
        Color::from_rgba8(14, 15, 18, 120),
    );
    fill_round_rect_vgrad(
        &mut pixmap,
        metrics.chassis_x,
        metrics.chassis_y,
        metrics.chassis_w,
        metrics.chassis_h,
        chassis_r,
        Color::from_rgba8(98, 101, 108, 246),
        Color::from_rgba8(76, 78, 85, 248),
    );
    // Inner top specular rim + dark outer contour.
    stroke_round_rect(
        &mut pixmap,
        metrics.chassis_x + 0.8 * s,
        metrics.chassis_y + 0.8 * s,
        (metrics.chassis_w - 1.6 * s).max(2.0),
        (metrics.chassis_h - 1.6 * s).max(2.0),
        (chassis_r - 0.8 * s).max(1.0),
        (1.0 * s).max(0.8),
        Color::from_rgba8(132, 136, 145, 95),
    );
    stroke_round_rect(
        &mut pixmap,
        metrics.chassis_x,
        metrics.chassis_y,
        metrics.chassis_w,
        metrics.chassis_h,
        chassis_r,
        (1.3 * s).max(1.0),
        Color::from_rgba8(28, 30, 34, 225),
    );

    // 3. Resting keycaps.
    for key in layout.visible_keys(metrics.numpad) {
        paint_resting_cap(&mut pixmap, metrics, key, theme, true);
        paint_key_legend(
            &mut pixmap,
            glyphs,
            metrics.family,
            key,
            legends,
            metrics.legend_rect(key),
            s,
            resting_legend_color(key, theme, legends),
            1.0,
            upper,
            ALL_PARTS,
        );
        paint_key_indicator(
            &mut pixmap,
            metrics,
            key,
            KeyIndicators { channel, fn_lock },
        );
    }

    Some(pixmap)
}

/// Show a single lit/fading key as `highlight` says.
pub(super) fn paint_lit_key(
    pixmap: &mut Pixmap,
    glyphs: &ScaledGlyphCache,
    metrics: &KeyboardMetrics,
    key: &KeyDef,
    theme: &ThemeConfig,
    legends: KeyLegends,
    highlight: KeyHighlight,
    indicators: KeyIndicators,
    typed: Typed,
    intensity: f32,
) {
    let intensity = intensity.clamp(0.0, 1.0);
    if intensity <= 0.0 || !key.is_illuminable() {
        return;
    }
    match highlight {
        KeyHighlight::Fill => paint_fill_key(
            pixmap, glyphs, metrics, key, theme, legends, typed, intensity,
        ),
        KeyHighlight::Legend => paint_legend_key(
            pixmap, glyphs, metrics, key, theme, legends, indicators, typed, intensity,
        ),
    }
}

/// [`KeyHighlight::Fill`]: the accent glow and a bright legend over the key.
fn paint_fill_key(
    pixmap: &mut Pixmap,
    glyphs: &ScaledGlyphCache,
    metrics: &KeyboardMetrics,
    key: &KeyDef,
    theme: &ThemeConfig,
    legends: KeyLegends,
    typed: Typed,
    intensity: f32,
) {
    let s = metrics.scale;
    let legends = metrics.effective_legends(legends);
    let (_, y, _, h) = metrics.key_rect(key);
    let (Some(halo), Some(cap)) = (
        metrics.key_path(key, 0.8 * s, 0.0),
        metrics.key_path(key, 0.0, 0.0),
    ) else {
        return;
    };

    // Accent fill blends `theme.lit_border` (the theme's primary accent) with
    // `theme.lit_bg` so held keys stand out vividly against the dark graphite deck.
    let accent = theme.lit_border;
    let fill_top = mix_rgba(lighten_rgb(accent, 0.16), theme.lit_bg, 0.25);
    let fill_bot = mix_rgba(accent, theme.lit_bg, 0.38);

    // Soft outer halo around the lit keycap.
    stroke_path(
        pixmap,
        &halo,
        (2.6 * s).max(1.6),
        rgba_with_opacity([accent[0], accent[1], accent[2], 105], intensity),
    );

    fill_path_vgrad(
        pixmap,
        &cap,
        y,
        y + h,
        rgba_with_opacity([fill_top[0], fill_top[1], fill_top[2], 228], intensity),
        rgba_with_opacity([fill_bot[0], fill_bot[1], fill_bot[2], 238], intensity),
    );

    let bright_border = lighten_rgb(accent, 0.28);
    stroke_path(
        pixmap,
        &cap,
        (1.7 * s).max(1.1),
        rgba_with_opacity(
            [bright_border[0], bright_border[1], bright_border[2], 250],
            intensity,
        ),
    );

    let legend_rgba = contrasting_legend(fill_top, theme.text);
    paint_key_legend(
        pixmap,
        glyphs,
        metrics.family,
        key,
        legends,
        metrics.legend_rect(key),
        s,
        legend_rgba,
        intensity,
        typed.upper(),
        ALL_PARTS,
    );
}

/// Green of a pressed key's content: the Caps Lock LED's core and halo.
const GREEN_CORE: (u8, u8, u8) = (110, 255, 150);
const GREEN_HALO: (u8, u8, u8) = (60, 230, 110);

/// [`KeyHighlight::Legend`]: paint the key with the produced part of its
/// legend fully lit over the resting image, then cross-fade the two by `intensity`, so the
/// release fade goes straight from green back to the resting legend. Only the
/// pixels around the key are touched.
fn paint_legend_key(
    pixmap: &mut Pixmap,
    glyphs: &ScaledGlyphCache,
    metrics: &KeyboardMetrics,
    key: &KeyDef,
    theme: &ThemeConfig,
    legends: KeyLegends,
    indicators: KeyIndicators,
    typed: Typed,
    intensity: f32,
) {
    let s = metrics.scale;
    let legends = metrics.effective_legends(legends);
    let (x, y, w, h) = metrics.key_rect(key);
    // Glow blur radius, and the margin around the key that it needs.
    let blur = ((2.0 * s).round() as usize).max(1);
    let margin = (2 * blur + 2) as f32;
    let (left, top) = ((x - margin).floor(), (y - margin).floor());
    let layer_w = (w + 2.0 * margin).ceil() as usize + 1;
    let layer_h = (h + 2.0 * margin).ceil() as usize + 1;
    let Some(mut layer) = Pixmap::new(layer_w as u32, layer_h as u32) else {
        return;
    };
    let (left_px, top_px) = (left as i32, top as i32);

    // What is under the key now, to fade from.
    let (canvas_w, canvas_h) = (pixmap.width() as i32, pixmap.height() as i32);
    let columns =
        left_px.clamp(0, canvas_w) as usize..(left_px + layer_w as i32).clamp(0, canvas_w) as usize;
    let rows =
        top_px.clamp(0, canvas_h) as usize..(top_px + layer_h as i32).clamp(0, canvas_h) as usize;
    let row_bytes = |row: usize| {
        let start = row * canvas_w as usize;
        (start + columns.start) * 4..(start + columns.end) * 4
    };
    let mut before = Vec::new();
    if intensity < 1.0 {
        for row in rows.clone() {
            before.extend_from_slice(&pixmap.data()[row_bytes(row)]);
        }
    }

    // 1. The keycap with only the parts of its legend that stay at rest: none
    // of the lit one underneath, so it gets no white fringe.
    let part = produced_part(metrics.family, key, typed);
    let resting = resting_legend_color(key, theme, legends);
    paint_resting_cap(pixmap, metrics, key, theme, false);
    // Parts of a top-row face that are not its legend stay as they are: the
    // LED's dark dot and the fn lock padlock (green only means "locked").
    let face = top_row_face(metrics.family, key);
    if let Some(face) = face {
        face.draw_shapes_where(pixmap, metrics.legend_rect(key), resting, 1.0, |shape| {
            !is_legend_shape(shape)
        });
    }

    // 2. The lit part alone, on a layer: only its coverage is used, so
    // whatever colors it is drawn with, it ends up green.
    let (lx, ly, lw, lh) = metrics.legend_rect(key);
    let local = (lx - left, ly - top, lw, lh);
    let ink = [255, 255, 255, 255];
    for (target, rect, rgba, parts) in [
        (&mut *pixmap, metrics.legend_rect(key), resting, !part),
        (&mut layer, local, ink, part),
    ] {
        if let Some(face) = face {
            if parts & MAIN != 0 {
                face.draw_shapes_where(target, rect, rgba, 1.0, is_legend_shape);
            }
            paint_face_texts(target, glyphs, face, key, rect, rgba, 1.0, parts);
        } else {
            paint_key_legend(
                target,
                glyphs,
                metrics.family,
                key,
                legends,
                rect,
                s,
                rgba,
                1.0,
                typed.upper(),
                parts,
            );
        }
    }
    // A blank key (the space bar) shows a short bar so the press is visible.
    if layer.pixels().iter().all(|p| p.alpha() == 0) {
        let bar_w = (26.0 * s).min(w * 0.6);
        let bar_h = (2.8 * s).max(2.0);
        fill_round_rect(
            &mut layer,
            x - left + (w - bar_w) * 0.5,
            y - top + (h - bar_h) * 0.5,
            bar_w,
            bar_h,
            bar_h * 0.5,
            Color::WHITE,
        );
    }
    // Coverage is strengthened so thin or dimmed strokes (`~`, `` ` ``) still
    // read as green.
    let mask: Vec<u8> = layer
        .pixels()
        .iter()
        .map(|p| (f32::from(p.alpha()) * 1.4).min(255.0) as u8)
        .collect();

    // A lone tiny mark (`` ` ``, `'`, `.`) is thickened to be seen.
    let mask = if (mask.iter().filter(|&&v| v > 128).count() as f32) < 12.0 * s * s {
        thicken(&mask, layer_w)
    } else {
        mask
    };

    // 3. Soft glow, then the content itself. Only the box around the content
    // is blurred, which is much smaller than a wide key.
    let Some((mask, box_x, box_y, box_w, box_h)) = crop_mask(&mask, layer_w, 2 * blur + 2) else {
        return;
    };
    let glow = glow_mask(&mask, box_w, box_h, blur);
    for (coverage, (r, g, b)) in [(&glow, GREEN_HALO), (&mask, GREEN_CORE)] {
        composite_mask(
            pixmap,
            coverage,
            box_w,
            box_h,
            left_px + box_x as i32,
            top_px + box_y as i32,
            (r, g, b),
            1.0,
        );
    }
    paint_key_indicator(pixmap, metrics, key, indicators);

    if intensity < 1.0 {
        let mut old = before.iter();
        for row in rows {
            for (new, &old) in pixmap.data_mut()[row_bytes(row)].iter_mut().zip(&mut old) {
                *new =
                    (f32::from(old) + (f32::from(*new) - f32::from(old)) * intensity).round() as u8;
            }
        }
    }
}

/// Whether a top-row face shape is part of the legend (drawn in the legend
/// color), not an indicator or a fixed-color detail.
fn is_legend_shape(shape: &SvgShape) -> bool {
    !shape.indicator && (shape.fill == SvgPaint::Current || shape.stroke == SvgPaint::Current)
}

/// A `w`-wide coverage mask grown by one pixel at partial strength.
fn thicken(mask: &[u8], w: usize) -> Vec<u8> {
    let h = mask.len() / w;
    (0..mask.len())
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let columns = x.saturating_sub(1)..(x + 2).min(w);
            let around = (y.saturating_sub(1)..(y + 2).min(h))
                .flat_map(|row| mask[row * w + columns.start..row * w + columns.end].iter())
                .max();
            let around = u16::from(around.copied().unwrap_or(0)) * 3 / 5;
            mask[i].max(around as u8)
        })
        .collect()
}

/// The part of a `w`-wide coverage mask that is not empty, grown by `pad`
/// pixels: `(coverage, x, y, width, height)`.
fn crop_mask(mask: &[u8], w: usize, pad: usize) -> Option<(Vec<u8>, usize, usize, usize, usize)> {
    let h = mask.len() / w;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, _) in mask.iter().enumerate().filter(|(_, &v)| v > 0) {
        (x0, y0) = (x0.min(i % w), y0.min(i / w));
        (x1, y1) = (x1.max(i % w + 1), y1.max(i / w + 1));
    }
    if x1 == 0 {
        return None;
    }
    let (x0, y0) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
    let (x1, y1) = ((x1 + pad).min(w), (y1 + pad).min(h));
    let cropped = (y0..y1)
        .flat_map(|y| mask[y * w + x0..y * w + x1].iter().copied())
        .collect();
    Some((cropped, x0, y0, x1 - x0, y1 - y0))
}

/// The glow around a coverage mask: the mask widened by one pixel (so that
/// dots and thin strokes glow too), then two box blurs of radius `r`,
/// strengthened.
fn glow_mask(mask: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    let mut a: Vec<u32> = (0..mask.len())
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let columns = x.saturating_sub(1)..(x + 2).min(w);
            let widest = (y.saturating_sub(1)..(y + 2).min(h))
                .flat_map(|row| mask[row * w + columns.start..row * w + columns.end].iter())
                .max();
            u32::from(widest.copied().unwrap_or(0)) << 8
        })
        .collect();
    let mut b = vec![0; a.len()];
    for _ in 0..2 {
        // Horizontal into `b`, then vertical back into `a`.
        for y in 0..h {
            box_blur_line(&a, &mut b, y * w, 1, w, r);
        }
        for x in 0..w {
            box_blur_line(&b, &mut a, x, w, h, r);
        }
    }
    a.iter()
        .map(|&v| (v as f32 / 256.0 * 1.15).min(130.0).round() as u8)
        .collect()
}

/// Box blur of the `len` values at `start`, `start + step`, ... (zero beyond
/// the ends), keeping a running sum.
fn box_blur_line(src: &[u32], dst: &mut [u32], start: usize, step: usize, len: usize, r: usize) {
    let at = |i: usize| src[start + i * step];
    let window = (2 * r + 1) as u32;
    let mut sum: u32 = (0..r.min(len)).map(at).sum();
    for i in 0..len {
        if i + r < len {
            sum += at(i + r);
        }
        if i > r {
            sum -= at(i - r - 1);
        }
        dst[start + i * step] = sum / window;
    }
}

/// Paint the latest combination banners in a row centered above the keyboard,
/// oldest on the left. Those that do not fit are left out, oldest first; the
/// newest is always shown.
pub(super) fn paint_combo_banners(
    pixmap: &mut Pixmap,
    glyphs: &mut ScaledGlyphCache,
    font: &Font,
    metrics: &KeyboardMetrics,
    theme: &ThemeConfig,
    banners: &[ComboBanner<'_>],
) {
    if metrics.combo_strip_h <= 0.0 {
        return;
    }

    let s = metrics.scale;
    let font_px = 18.5 * s;
    let pad_x = 16.0 * s;
    let pill_h = (33.0 * s).min(metrics.combo_strip_h - 4.0 * s).max(16.0);
    let max_w = (metrics.chassis_w - 8.0 * s).max(40.0);
    let gap = 6.0 * s;

    // `(banner, glyph size, pill width)`, newest first while they fit.
    let mut row = Vec::new();
    let mut row_w = 0.0;
    for banner in banners.iter().rev() {
        if banner.opacity <= 0.0 || banner.text.is_empty() {
            continue;
        }
        let size_key = glyphs.ensure_text(font, font_px, banner.text);
        let text_w = glyphs.measure(size_key, banner.text);
        let pill_w = (text_w + 2.0 * pad_x).clamp(52.0 * s, max_w);
        let grown = if row.is_empty() {
            pill_w
        } else {
            row_w + gap + pill_w
        };
        if !row.is_empty() && grown > max_w {
            break;
        }
        row_w = grown;
        row.push((banner, size_key, pill_w));
    }

    let mut pill_x = metrics.chassis_x + (metrics.chassis_w - row_w) * 0.5;
    let pill_y = metrics.outer_pad + (metrics.combo_strip_h - pill_h) * 0.5 - 1.0 * s;
    let pill_r = (9.0 * s).min(pill_h * 0.5);

    for &(banner, size_key, pill_w) in row.iter().rev() {
        let opacity = banner.opacity.clamp(0.0, 1.0);
        fill_round_rect(
            pixmap,
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            pill_r,
            rgba_with_opacity(theme.lit_bg, opacity),
        );
        stroke_round_rect(
            pixmap,
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            pill_r,
            (1.6 * s).max(1.0),
            rgba_with_opacity(theme.lit_border, opacity),
        );
        glyphs.draw_aligned(
            pixmap,
            size_key,
            banner.text,
            pill_x + pill_w * 0.5,
            pill_y + pill_h * 0.5,
            TextAlign::Center,
            theme.text,
            opacity,
        );
        pill_x += pill_w + gap;
    }
}

/// Paint the centered instructional coordinate badge over the keyboard while in
/// one-shot "edit position" mode (`Ctrl+Alt+E`).
pub(super) fn paint_edit_plate(
    pixmap: &mut Pixmap,
    glyphs: &mut ScaledGlyphCache,
    font: &Font,
    metrics: &KeyboardMetrics,
    theme: &ThemeConfig,
    text: &str,
) {
    let s = metrics.scale;
    // Scale font so the instructional plate always fits inside the keyboard width,
    // even when `keyboard_scale = 0.5`.
    let font_px = (17.0 * s).clamp(11.0, 24.0);
    let size_key = glyphs.ensure_text(font, font_px, text);
    let text_w = glyphs.measure(size_key, text);

    let pad_x = 18.0 * s.max(0.75);
    let plate_h = (38.0 * s.max(0.75)).max(26.0);
    let max_w = (metrics.chassis_w - 12.0).max(80.0);
    let plate_w = (text_w + 2.0 * pad_x).min(max_w);
    let plate_x = metrics.chassis_x + (metrics.chassis_w - plate_w) * 0.5;
    let plate_y = metrics.chassis_y + (metrics.chassis_h - plate_h) * 0.5;

    fill_round_rect(
        pixmap,
        plate_x,
        plate_y,
        plate_w,
        plate_h,
        10.0,
        Color::from_rgba8(20, 22, 28, 242),
    );
    stroke_round_rect(
        pixmap,
        plate_x,
        plate_y,
        plate_w,
        plate_h,
        10.0,
        2.0,
        rgba_with_opacity(theme.lit_border, 1.0),
    );
    glyphs.draw_aligned(
        pixmap,
        size_key,
        text,
        plate_x + plate_w * 0.5,
        plate_y + plate_h * 0.5,
        TextAlign::Center,
        theme.text,
        1.0,
    );
}

/// Draw a key's text legend(s) and/or vector icon inside `rect = (x, y, w, h)`.
fn paint_key_legend(
    pixmap: &mut Pixmap,
    glyphs: &ScaledGlyphCache,
    family: LayoutFamily,
    key: &KeyDef,
    legends: KeyLegends,
    rect: (f32, f32, f32, f32),
    s: f32,
    rgba: [u8; 4],
    opacity: f32,
    upper: bool,
    parts: u8,
) {
    let (x, y, w, h) = rect;
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let icon_color = rgba_with_opacity(rgba, opacity);

    // Top row: the faces traced from the keyboard photo.
    if let Some(face) = top_row_face(family, key) {
        if parts & MAIN != 0 {
            face.draw_shapes(pixmap, rect, rgba, opacity);
        }
        paint_face_texts(pixmap, glyphs, face, key, rect, rgba, opacity, parts);
        return;
    }

    // AltGr character at the bottom right (Latin American / Spanish keys).
    if let Some(ag) = key.alt_gr.filter(|_| parts & ALTGR != 0) {
        let k = ScaledGlyphCache::quantize_size(ALTGR_PX * s);
        let ag_rgba = [rgba[0], rgba[1], rgba[2], (rgba[3] as f32 * 0.8) as u8];
        glyphs.draw_aligned(
            pixmap,
            k,
            ag,
            x + w - 6.0 * s,
            y + h * 0.72,
            TextAlign::Right,
            ag_rgba,
            opacity,
        );
    }
    // With an AltGr legend the other two move left to make room for it.
    let sym_cx = if key.alt_gr.is_some() && matches!(key.style, KeyStyle::DualSymbol { .. }) {
        x + w * 0.34
    } else {
        cx
    };

    // Legends that depend on the selected Win / Mac / Real option.
    let face = legend_face(family, key, legends);
    // Single-legend faces are all main; only a split one has another part.
    if parts & MAIN == 0
        && !matches!(key.style, KeyStyle::DualSymbol { .. })
        && !matches!(face, Some(LegendFace::Split { .. }))
    {
        return;
    }
    match face {
        Some(LegendFace::WinLogo) => {
            draw_win_logo(pixmap, cx, cy, 11.0 * s, icon_color);
            return;
        }
        Some(LegendFace::Stacked { sym, word }) => {
            draw_mod_symbol(pixmap, sym, cx, y + h * 0.36, 8.0 * s, s, icon_color);
            let k = ScaledGlyphCache::quantize_size(STACK_WORD_PX * s);
            glyphs.draw_aligned(
                pixmap,
                k,
                word,
                cx,
                y + h * 0.68,
                TextAlign::Center,
                rgba,
                opacity,
            );
            return;
        }
        Some(LegendFace::Split { sym, left, right }) => {
            if parts & OTHER != 0 {
                let split_x = x + w * 0.54;
                let line = rgba_with_opacity([rgba[0], rgba[1], rgba[2], rgba[3] / 2], opacity);
                draw_line(
                    pixmap,
                    split_x,
                    y + h * 0.24,
                    split_x,
                    y + h * 0.76,
                    (0.9 * s).max(0.8),
                    line,
                );
                let lcx = x + w * 0.28;
                draw_mod_symbol(pixmap, sym, lcx, y + h * 0.34, 7.0 * s, s, icon_color);
                let kl = ScaledGlyphCache::quantize_size(SPLIT_LEFT_PX * s);
                glyphs.draw_aligned(
                    pixmap,
                    kl,
                    left,
                    lcx,
                    y + h * 0.66,
                    TextAlign::Center,
                    rgba,
                    opacity,
                );
            }
            if parts & MAIN != 0 {
                let kr = ScaledGlyphCache::quantize_size(SPLIT_RIGHT_PX * s);
                glyphs.draw_aligned(
                    pixmap,
                    kr,
                    right,
                    x + w * 0.77,
                    y + h * 0.66,
                    TextAlign::Center,
                    rgba,
                    opacity,
                );
            }
            return;
        }
        Some(LegendFace::Word(_)) | None => {}
    }
    let primary = match face {
        Some(LegendFace::Word(t)) => t,
        _ => key.primary,
    };

    match key.style {
        KeyStyle::FnRow { icon } => {
            if let Some(ic) = icon {
                let icon_cy = if key.secondary.is_some() {
                    y + h * 0.43
                } else {
                    cy
                };
                draw_fn_icon(
                    pixmap,
                    glyphs,
                    ic,
                    key.primary,
                    (cx, icon_cy),
                    s,
                    rgba,
                    opacity,
                );
            } else {
                let k = ScaledGlyphCache::quantize_size(11.0 * s);
                glyphs.draw_aligned(
                    pixmap,
                    k,
                    key.primary,
                    cx,
                    cy,
                    TextAlign::Center,
                    rgba,
                    opacity,
                );
            }
            if let Some(sec) = key.secondary {
                let sub_rgba = [rgba[0], rgba[1], rgba[2], (rgba[3] as f32 * 0.78) as u8];
                let k = ScaledGlyphCache::quantize_size(8.2 * s);
                glyphs.draw_aligned(
                    pixmap,
                    k,
                    sec,
                    x + w - 4.0 * s,
                    y + h - 6.0 * s,
                    TextAlign::Right,
                    sub_rgba,
                    opacity,
                );
            }
        }
        KeyStyle::Alpha { .. } => {
            let k = ScaledGlyphCache::quantize_size(15.0 * s);
            // Placed by the line's metrics, so every letter shares a baseline.
            glyphs.draw_aligned(
                pixmap,
                k,
                &letter_legend(family, key, upper),
                cx,
                cy,
                TextAlign::Center,
                rgba,
                opacity,
            );
        }
        KeyStyle::DualSymbol { .. } => {
            if let Some(sec) = key.secondary {
                if parts & UPPER != 0 {
                    let sec_rgba = [rgba[0], rgba[1], rgba[2], (rgba[3] as f32 * 0.86) as u8];
                    let k_top = ScaledGlyphCache::quantize_size(11.5 * s);
                    glyphs.draw_aligned(
                        pixmap,
                        k_top,
                        sec,
                        sym_cx,
                        y + h * 0.31,
                        TextAlign::Center,
                        sec_rgba,
                        opacity,
                    );
                }
                if parts & MAIN != 0 {
                    let k_bot = ScaledGlyphCache::quantize_size(12.0 * s);
                    glyphs.draw_aligned(
                        pixmap,
                        k_bot,
                        key.primary,
                        sym_cx,
                        y + h * 0.69,
                        TextAlign::Center,
                        rgba,
                        opacity,
                    );
                }
            } else if parts & MAIN != 0 {
                let k = ScaledGlyphCache::quantize_size(12.0 * s);
                glyphs.draw_aligned(
                    pixmap,
                    k,
                    key.primary,
                    cx,
                    cy,
                    TextAlign::Center,
                    rgba,
                    opacity,
                );
            }
        }
        KeyStyle::Word { .. } | KeyStyle::IsoEnter if primary.contains('\n') => {
            // Two short centered lines (`Re` / `Pág`).
            let k = ScaledGlyphCache::quantize_size(WORD2_PX * s);
            let step = WORD2_PX * s * 1.15;
            let lines: Vec<&str> = primary.lines().collect();
            let top = cy - step * (lines.len() as f32 - 1.0) * 0.5;
            for (i, line) in lines.iter().enumerate() {
                glyphs.draw_aligned(
                    pixmap,
                    k,
                    line,
                    cx,
                    top + step * i as f32,
                    TextAlign::Center,
                    rgba,
                    opacity,
                );
            }
        }
        KeyStyle::IsoEnter => {
            let k = ScaledGlyphCache::quantize_size(WORD_PX * s);
            glyphs.draw_aligned(pixmap, k, primary, cx, cy, TextAlign::Center, rgba, opacity);
        }
        KeyStyle::Word { align, .. } => {
            let k = ScaledGlyphCache::quantize_size(WORD_PX * s);
            let pad = 9.0 * s;
            let anchor_x = match align {
                TextAlign::Left => x + pad,
                TextAlign::Center => cx,
                TextAlign::Right => x + w - pad,
            };
            // Bottom-ish alignment on wide side modifiers (`tab`, `caps lock`, `shift`, `enter`),
            // optical center on bottom-row modifiers and `backspace`.
            let text_y = match align {
                TextAlign::Center => cy,
                TextAlign::Left | TextAlign::Right => y + h * 0.56,
            };
            glyphs.draw_aligned(pixmap, k, primary, anchor_x, text_y, align, rgba, opacity);
        }
        KeyStyle::Space => {}
        KeyStyle::Arrow { dir } => {
            draw_arrow_triangle(pixmap, cx, cy, 3.8 * s, dir, icon_color);
        }
    }
}

/// The `<text>` legends of a top-row face that belong to `parts`.
fn paint_face_texts(
    pixmap: &mut Pixmap,
    glyphs: &ScaledGlyphCache,
    face: &SvgIcon,
    key: &KeyDef,
    rect: (f32, f32, f32, f32),
    rgba: [u8; 4],
    opacity: f32,
    parts: u8,
) {
    for (t, tx, ty, px) in face.texts_in(rect) {
        let part = if sub_label(key) == Some(t.text.trim()) {
            SUB
        } else {
            MAIN
        };
        if parts & part == 0 {
            continue;
        }
        if let Some(color) = svg_icon::text_rgba(t, rgba) {
            let k = ScaledGlyphCache::quantize_size(px);
            glyphs.draw_at_baseline(pixmap, k, &t.text, tx, ty, t.anchor, color, opacity);
        }
    }
}

/// Subtle concave spherical dish painted on `1u` typing keys.
fn draw_finger_dish(pixmap: &mut Pixmap, cx: f32, cy: f32, radius: f32, s: f32) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, radius);
    let Some(path) = pb.finish() else {
        return;
    };

    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(cx, cy - radius),
        Point::from_xy(cx, cy + radius),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(38, 40, 45, 130)),
            GradientStop::new(1.0, Color::from_rgba8(68, 71, 78, 95)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = shader;
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    let mut rim = Paint {
        anti_alias: true,
        ..Default::default()
    };
    rim.set_color(Color::from_rgba8(74, 77, 85, 60));
    let stroke = Stroke {
        width: (0.8 * s).max(0.6),
        ..Default::default()
    };
    pixmap.stroke_path(&path, &rim, &stroke, Transform::identity(), None);
}

/// Draw crisp vector icons for the top function/media row (`F1`–`F12`, `ins`).
fn draw_fn_icon(
    pixmap: &mut Pixmap,
    glyphs: &ScaledGlyphCache,
    icon: KeyIcon,
    primary: &str,
    center: (f32, f32),
    s: f32,
    rgba: [u8; 4],
    opacity: f32,
) {
    let (cx, cy) = center;
    let color = rgba_with_opacity(rgba, opacity);
    let sw = (1.25 * s).max(0.85);

    match icon {
        KeyIcon::EasySwitch => {
            let k = ScaledGlyphCache::quantize_size(10.5 * s);
            glyphs.draw_aligned(
                pixmap,
                k,
                primary,
                cx - 5.5 * s,
                cy,
                TextAlign::Center,
                rgba,
                opacity,
            );
            // Small monitor + secondary device outline.
            stroke_round_rect(
                pixmap,
                cx - 1.2 * s,
                cy - 3.6 * s,
                7.6 * s,
                5.4 * s,
                1.0 * s,
                sw * 0.85,
                color,
            );
            draw_line(
                pixmap,
                cx + 1.0 * s,
                cy + 3.0 * s,
                cx + 4.2 * s,
                cy + 3.0 * s,
                sw * 0.85,
                color,
            );
        }
        KeyIcon::BacklightDown => {
            draw_line(
                pixmap,
                cx - 4.5 * s,
                cy + 2.4 * s,
                cx + 4.5 * s,
                cy + 2.4 * s,
                sw,
                color,
            );
            for dx in [-2.8_f32, 0.0, 2.8] {
                fill_circle(
                    pixmap,
                    cx + dx * s,
                    cy - 0.8 * s,
                    (0.85 * s).max(0.6),
                    color,
                );
            }
        }
        KeyIcon::BacklightUp => {
            draw_line(
                pixmap,
                cx - 4.8 * s,
                cy + 2.6 * s,
                cx + 4.8 * s,
                cy + 2.6 * s,
                sw,
                color,
            );
            let rays: &[(f32, f32, f32, f32)] = &[
                (-4.0, 0.6, -5.2, -1.2),
                (-2.0, -0.2, -2.6, -2.5),
                (0.0, -0.5, 0.0, -3.0),
                (2.0, -0.2, 2.6, -2.5),
                (4.0, 0.6, 5.2, -1.2),
            ];
            for &(x0, y0, x1, y1) in rays {
                draw_line(
                    pixmap,
                    cx + x0 * s,
                    cy + y0 * s,
                    cx + x1 * s,
                    cy + y1 * s,
                    sw * 0.85,
                    color,
                );
            }
        }
        KeyIcon::Dictation => {
            fill_circle(pixmap, cx - 2.0 * s, cy - 1.2 * s, 2.1 * s, color);
            draw_arc_right(
                pixmap,
                cx + 1.2 * s,
                cy - 0.2 * s,
                2.4 * s,
                sw * 0.85,
                color,
            );
            draw_arc_right(
                pixmap,
                cx + 1.8 * s,
                cy - 0.2 * s,
                4.4 * s,
                sw * 0.85,
                color,
            );
        }
        KeyIcon::Emoji => {
            stroke_circle(pixmap, cx, cy, 4.5 * s, sw * 0.9, color);
            fill_circle(
                pixmap,
                cx - 1.6 * s,
                cy - 1.1 * s,
                (0.8 * s).max(0.55),
                color,
            );
            fill_circle(
                pixmap,
                cx + 1.6 * s,
                cy - 1.1 * s,
                (0.8 * s).max(0.55),
                color,
            );
            draw_smile(pixmap, cx, cy + 0.5 * s, 2.2 * s, sw * 0.85, color);
        }
        KeyIcon::Capture => {
            stroke_round_rect(
                pixmap,
                cx - 4.6 * s,
                cy - 3.6 * s,
                9.2 * s,
                7.2 * s,
                1.4 * s,
                sw * 0.9,
                color,
            );
            fill_circle(pixmap, cx, cy, 1.5 * s, color);
        }
        KeyIcon::MicMute => {
            fill_round_rect(
                pixmap,
                cx - 2.6 * s,
                cy - 4.2 * s,
                3.2 * s,
                5.4 * s,
                1.6 * s,
                color,
            );
            draw_line(
                pixmap,
                cx - 1.0 * s,
                cy + 1.6 * s,
                cx - 1.0 * s,
                cy + 3.6 * s,
                sw * 0.9,
                color,
            );
            draw_line(
                pixmap,
                cx - 2.6 * s,
                cy + 3.6 * s,
                cx + 0.6 * s,
                cy + 3.6 * s,
                sw * 0.85,
                color,
            );
            draw_cross(
                pixmap,
                cx + 3.4 * s,
                cy - 1.6 * s,
                1.7 * s,
                sw * 0.85,
                color,
            );
        }
        KeyIcon::PlayPause => {
            draw_arrow_triangle(pixmap, cx - 2.4 * s, cy, 3.3 * s, ArrowDir::Right, color);
            draw_line(
                pixmap,
                cx + 2.0 * s,
                cy - 3.0 * s,
                cx + 2.0 * s,
                cy + 3.0 * s,
                sw,
                color,
            );
            draw_line(
                pixmap,
                cx + 4.3 * s,
                cy - 3.0 * s,
                cx + 4.3 * s,
                cy + 3.0 * s,
                sw,
                color,
            );
        }
        KeyIcon::VolumeMute => {
            draw_speaker_cone(pixmap, cx - 2.2 * s, cy, s, color);
            draw_cross(pixmap, cx + 3.0 * s, cy, 1.9 * s, sw * 0.9, color);
        }
        KeyIcon::VolumeDown => {
            draw_speaker_cone(pixmap, cx - 1.6 * s, cy, s, color);
            draw_arc_right(pixmap, cx + 0.8 * s, cy, 2.6 * s, sw * 0.9, color);
        }
        KeyIcon::VolumeUp => {
            draw_speaker_cone(pixmap, cx - 2.2 * s, cy, s, color);
            draw_arc_right(pixmap, cx + 0.2 * s, cy, 2.4 * s, sw * 0.85, color);
            draw_arc_right(pixmap, cx + 0.8 * s, cy, 4.4 * s, sw * 0.85, color);
        }
    }
}

fn fill_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r.max(0.4));
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn stroke_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, width: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r.max(0.5));
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        let stroke = Stroke {
            width,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn draw_line(pixmap: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn draw_cross(pixmap: &mut Pixmap, cx: f32, cy: f32, half: f32, width: f32, color: Color) {
    draw_line(
        pixmap,
        cx - half,
        cy - half,
        cx + half,
        cy + half,
        width,
        color,
    );
    draw_line(
        pixmap,
        cx - half,
        cy + half,
        cx + half,
        cy - half,
        width,
        color,
    );
}

fn draw_arc_right(pixmap: &mut Pixmap, x: f32, cy: f32, r: f32, width: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(x, cy - r * 0.75);
    pb.quad_to(x + r * 0.85, cy, x, cy + r * 0.75);
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn draw_smile(pixmap: &mut Pixmap, cx: f32, cy: f32, half_w: f32, width: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - half_w, cy);
    pb.quad_to(cx, cy + half_w * 0.95, cx + half_w, cy);
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn draw_speaker_cone(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 2.6 * s, cy - 1.4 * s);
    pb.line_to(cx - 0.8 * s, cy - 1.4 * s);
    pb.line_to(cx + 1.5 * s, cy - 3.3 * s);
    pb.line_to(cx + 1.5 * s, cy + 3.3 * s);
    pb.line_to(cx - 0.8 * s, cy + 1.4 * s);
    pb.line_to(cx - 2.6 * s, cy + 1.4 * s);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn draw_arrow_triangle(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    half: f32,
    dir: ArrowDir,
    color: Color,
) {
    let (p0, p1, p2) = match dir {
        ArrowDir::Left => (
            (cx - half, cy),
            (cx + half * 0.78, cy - half * 0.88),
            (cx + half * 0.78, cy + half * 0.88),
        ),
        ArrowDir::Right => (
            (cx + half, cy),
            (cx - half * 0.78, cy - half * 0.88),
            (cx - half * 0.78, cy + half * 0.88),
        ),
        ArrowDir::Up => (
            (cx, cy - half * 0.85),
            (cx - half, cy + half * 0.75),
            (cx + half, cy + half * 0.75),
        ),
        ArrowDir::Down => (
            (cx, cy + half * 0.85),
            (cx - half, cy - half * 0.75),
            (cx + half, cy - half * 0.75),
        ),
    };
    let mut pb = PathBuilder::new();
    pb.move_to(p0.0, p0.1);
    pb.line_to(p1.0, p1.1);
    pb.line_to(p2.0, p2.1);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn mix_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]), a[3]]
}

fn lighten_rgb(rgba: [u8; 4], t: f32) -> [u8; 4] {
    mix_rgba(rgba, [255, 255, 255, rgba[3]], t)
}

/// Choose a high-contrast legend color for a lit keycap fill.
fn contrasting_legend(bg: [u8; 4], themed_text: [u8; 4]) -> [u8; 4] {
    let lum = (0.299 * bg[0] as f32 + 0.587 * bg[1] as f32 + 0.114 * bg[2] as f32) / 255.0;
    if lum > 0.68 {
        [18, 20, 26, 255]
    } else {
        let bright = lighten_rgb(themed_text, 0.35);
        [bright[0], bright[1], bright[2], 255]
    }
}

/// Draw the "logi" logo centered at (`cx`, `cy`). Geometry is measured from the
/// physical keyboard's top bar in logo units (the full logo is 108 x 73 units,
/// stroke 9 units); one key unit (`unit_px`) spans about 197 logo units.
fn draw_logo(pixmap: &mut Pixmap, cx: f32, cy: f32, unit_px: f32, color: Color) {
    const W: f32 = 108.0;
    const H: f32 = 73.0;
    const STROKE: f32 = 9.0;
    let k = unit_px / 197.0;
    let ox = cx - W * k * 0.5;
    let oy = cy - H * k * 0.5;
    let px = |x: f32| ox + x * k;
    let py = |y: f32| oy + y * k;

    // "l": vertical bar.
    fill_round_rect(pixmap, px(0.0), py(1.0), STROKE * k, 50.0 * k, 0.0, color);
    // "o": ring.
    stroke_circle(pixmap, px(32.5), py(34.0), 14.25 * k, STROKE * k, color);
    // "g": ring plus a detached lower half-ring as the descender.
    stroke_circle(pixmap, px(73.5), py(34.5), 15.0 * k, STROKE * k, color);
    stroke_lower_half_ring(pixmap, px(73.5), py(54.0), 15.0 * k, STROKE * k, color);
    // "i": stem and round dot.
    fill_round_rect(pixmap, px(97.0), py(15.0), STROKE * k, 36.0 * k, 0.0, color);
    fill_circle(pixmap, px(102.0), py(5.5), 5.5 * k, color);
}

/// Stroke the lower half of a circle (from 3 o'clock through 6 to 9 o'clock)
/// with butt caps.
fn stroke_lower_half_ring(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, width: f32, color: Color) {
    // Quarter-circle cubic approximation constant.
    const C: f32 = 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(cx + r, cy);
    pb.cubic_to(cx + r, cy + r * C, cx + r * C, cy + r, cx, cy + r);
    pb.cubic_to(cx - r * C, cy + r, cx - r, cy + r * C, cx - r, cy);
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        let stroke = Stroke {
            width,
            line_cap: LineCap::Butt,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

/// Light the lock LEDs (the corner dot on keys with `led_dot`: Caps, Num or
/// Scroll Lock) that are on, in green with a soft glow, as on the physical
/// keyboard.
pub(super) fn paint_lock_leds(
    pixmap: &mut Pixmap,
    metrics: &KeyboardMetrics,
    layout: &KeyboardLayout,
    locks: LockLeds,
) {
    let s = metrics.scale;
    for key in layout.visible_keys(metrics.numpad) {
        if !matches!(key.style, KeyStyle::Word { led_dot: true, .. }) || !locks.lit_for(key) {
            continue;
        }
        let (x, y, _, _) = metrics.key_rect(key);
        let (cx, cy) = (x + 6.5 * s, y + 6.5 * s);
        fill_green_led(pixmap, cx, cy, (1.6 * s).max(1.0));
    }
}

/// A closed polygon through `points` with every corner (convex or concave)
/// rounded by up to `r`.
fn rounded_polygon(points: &[(f32, f32)], r: f32) -> Option<Path> {
    let n = points.len();
    if n < 3 {
        return None;
    }
    // Where the rounding of corner `i` starts (on the edge from the previous
    // point) and ends (on the edge to the next one).
    let towards = |from: (f32, f32), to: (f32, f32)| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let len = (dx * dx + dy * dy).sqrt();
        let d = r.min(len * 0.5);
        if len > 0.0 {
            (from.0 + dx / len * d, from.1 + dy / len * d)
        } else {
            from
        }
    };
    let mut pb = PathBuilder::new();
    for i in 0..n {
        let p = points[i];
        let prev = points[(i + n - 1) % n];
        let next = points[(i + 1) % n];
        let a = towards(p, prev);
        let b = towards(p, next);
        if i == 0 {
            pb.move_to(a.0, a.1);
        } else {
            pb.line_to(a.0, a.1);
        }
        pb.quad_to(p.0, p.1, b.0, b.1);
    }
    pb.close();
    pb.finish()
}

fn fill_path(pixmap: &mut Pixmap, path: &Path, color: Color) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Fill `path` with a vertical gradient from `top` (at `y0`) to `bottom` (at `y1`).
fn fill_path_vgrad(pixmap: &mut Pixmap, path: &Path, y0: f32, y1: f32, top: Color, bottom: Color) {
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    let x = path.bounds().left();
    match LinearGradient::new(
        Point::from_xy(x, y0),
        Point::from_xy(x, y1),
        vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        Some(shader) => paint.shader = shader,
        None => paint.set_color(top),
    }
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn stroke_path(pixmap: &mut Pixmap, path: &Path, width: f32, color: Color) {
    if width <= 0.0 {
        return;
    }
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        ..Default::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

/// A lit indicator LED over a dot of radius `r`: green core with a soft halo.
/// Caps Lock and the Easy-Switch channel LEDs share it.
fn fill_green_led(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    fill_circle(pixmap, cx, cy, r * 3.0, Color::from_rgba8(60, 230, 110, 45));
    fill_circle(
        pixmap,
        cx,
        cy,
        r * 1.9,
        Color::from_rgba8(60, 230, 110, 100),
    );
    fill_circle(
        pixmap,
        cx,
        cy,
        r * 1.15,
        Color::from_rgba8(110, 255, 150, 255),
    );
}

/// Show that the keyboard can be resized from its bottom-right corner: while
/// the mouse is over the grip (or resizing), the chassis border there glows
/// softly, fading away from the corner. Nothing is drawn at rest, so the
/// keyboard looks like the real one.
pub(super) fn paint_resize_glow(pixmap: &mut Pixmap, metrics: &KeyboardMetrics) {
    let s = metrics.scale;
    let r = CHASSIS_RADIUS * s;
    let right = metrics.chassis_x + metrics.chassis_w;
    let bottom = metrics.chassis_y + metrics.chassis_h;
    // How far up the right edge and along the bottom edge the glow runs.
    let reach = r + 22.0 * s;
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(right, bottom - reach);
    pb.line_to(right, bottom - r);
    pb.cubic_to(
        right,
        bottom - r + k,
        right - r + k,
        bottom,
        right - r,
        bottom,
    );
    pb.line_to(right - reach, bottom);
    let Some(path) = pb.finish() else {
        return;
    };
    let corner = Point::from_xy(right - r * 0.3, bottom - r * 0.3);
    let light = |a: u8| Color::from_rgba8(225, 230, 240, a);
    // A wide faint halo, a softer band and a bright core line.
    for (width, alpha) in [(7.0 * s, 40u8), (3.5 * s, 80), (1.6 * s, 210)] {
        let Some(shader) = RadialGradient::new(
            corner,
            corner,
            reach,
            vec![
                GradientStop::new(0.0, light(alpha)),
                GradientStop::new(0.6, light(alpha / 2)),
                GradientStop::new(1.0, light(0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            continue;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        let stroke = Stroke {
            width: width.max(1.0),
            line_cap: LineCap::Round,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

/// Draw a modifier symbol (`⌃`, `⌥`, `⌘`) centered at (`cx`, `cy`), `size`
/// pixels across.
fn draw_mod_symbol(
    pixmap: &mut Pixmap,
    sym: ModSymbol,
    cx: f32,
    cy: f32,
    size: f32,
    s: f32,
    color: Color,
) {
    let width = (1.0 * s).max(0.9);
    let half = size * 0.5;
    match sym {
        ModSymbol::Control => {
            draw_line(
                pixmap,
                cx - half,
                cy + half * 0.4,
                cx,
                cy - half * 0.5,
                width,
                color,
            );
            draw_line(
                pixmap,
                cx,
                cy - half * 0.5,
                cx + half,
                cy + half * 0.4,
                width,
                color,
            );
        }
        ModSymbol::Option => {
            let top = cy - half * 0.55;
            let bot = cy + half * 0.55;
            draw_line(pixmap, cx - half, top, cx - half * 0.3, top, width, color);
            draw_line(
                pixmap,
                cx - half * 0.3,
                top,
                cx + half * 0.35,
                bot,
                width,
                color,
            );
            draw_line(pixmap, cx + half * 0.35, bot, cx + half, bot, width, color);
            draw_line(pixmap, cx + half * 0.15, top, cx + half, top, width, color);
        }
        ModSymbol::Command => {
            // Square in the middle with a loop on each corner.
            let a = size * 0.22;
            let r = size * 0.2;
            stroke_round_rect(pixmap, cx - a, cy - a, a * 2.0, a * 2.0, 0.0, width, color);
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                stroke_circle(
                    pixmap,
                    cx + dx * (a + r * 0.7),
                    cy + dy * (a + r * 0.7),
                    r,
                    width,
                    color,
                );
            }
        }
    }
}

/// Draw the four-pane Windows logo centered at (`cx`, `cy`), `size` pixels across.
fn draw_win_logo(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Color) {
    let gap = size * 0.08;
    let pane = (size - gap) * 0.5;
    let x0 = cx - size * 0.5;
    let y0 = cy - size * 0.5;
    for (i, j) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        fill_round_rect(
            pixmap,
            x0 + i * (pane + gap),
            y0 + j * (pane + gap),
            pane,
            pane,
            0.0,
            color,
        );
    }
}

/// Draw the legends selector on the top bar: one icon per option (Windows
/// logo, Apple logo, Logitech G), with `selected` highlighted.
fn draw_legends_selector(pixmap: &mut Pixmap, metrics: &KeyboardMetrics, selected: KeyLegends) {
    let s = metrics.scale;
    let count = metrics.legend_option_count();
    let rects = metrics.legend_option_rects();
    let (fx, fy, _, fh) = rects[0];
    let (lx, _, lw, _) = rects[count - 1];
    // Recessed track behind the three options.
    fill_round_rect(
        pixmap,
        fx - 2.0 * s,
        fy - 1.5 * s,
        lx + lw - fx + 4.0 * s,
        fh + 3.0 * s,
        (fh + 3.0 * s) * 0.5,
        Color::from_rgba8(44, 46, 51, 235),
    );
    for (opt, (x, y, w, h)) in KeyLegends::ALL.into_iter().zip(rects).take(count) {
        let color = if opt == selected {
            fill_round_rect(
                pixmap,
                x,
                y,
                w,
                h,
                h * 0.5,
                Color::from_rgba8(104, 108, 116, 250),
            );
            Color::from_rgba8(238, 240, 244, 255)
        } else {
            Color::from_rgba8(150, 154, 162, 235)
        };
        let (cx, cy) = (x + w * 0.5, y + h * 0.5);
        match opt {
            KeyLegends::Windows => draw_win_logo(pixmap, cx, cy, h * 0.58, color),
            KeyLegends::Mac => draw_apple_logo(pixmap, cx, cy, h * 0.72, color),
            KeyLegends::Real => draw_logi_g(pixmap, cx, cy, h * 0.66, color),
        }
    }
}

/// Draw the icon matching `legends` on the right of the top bar: the Windows
/// logo, the Apple logo, or the Logitech G.
fn draw_os_icon(pixmap: &mut Pixmap, metrics: &KeyboardMetrics, legends: KeyLegends) {
    let s = metrics.scale;
    let (cx, cy) = metrics.os_icon_center();
    let size = 13.0 * s;
    let color = Color::from_rgba8(178, 180, 186, 255);
    match legends {
        KeyLegends::Windows => draw_win_logo(pixmap, cx, cy, size * 0.92, color),
        KeyLegends::Mac => draw_apple_logo(pixmap, cx, cy, size, color),
        KeyLegends::Real => draw_logi_g(pixmap, cx, cy, size * 0.95, color),
    }
}

/// Draw an apple silhouette (body with a bite on the right, and a leaf),
/// `size` pixels tall, centered at (`cx`, `cy`).
fn draw_apple_logo(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Color) {
    // Shape in a box 1.0 wide and 1.1 tall; (0.5, 0.55) is its center.
    let k = size / 1.1;
    let p = |x: f32, y: f32| (cx + (x - 0.5) * k, cy + (y - 0.55) * k);

    let mut pb = PathBuilder::new();
    let (x, y) = p(0.5, 0.30);
    pb.move_to(x, y);
    let curve = |pb: &mut PathBuilder, c1: (f32, f32), c2: (f32, f32), to: (f32, f32)| {
        let (a, b) = p(c1.0, c1.1);
        let (c, d) = p(c2.0, c2.1);
        let (e, f) = p(to.0, to.1);
        pb.cubic_to(a, b, c, d, e, f);
    };
    // Right shoulder, then the bite, bottom right lobe, bottom dip, left side.
    curve(&mut pb, (0.58, 0.24), (0.76, 0.20), (0.88, 0.38));
    curve(&mut pb, (0.74, 0.46), (0.74, 0.74), (0.94, 0.80));
    curve(&mut pb, (0.89, 0.96), (0.79, 1.10), (0.68, 1.10));
    curve(&mut pb, (0.60, 1.10), (0.57, 1.05), (0.50, 1.05));
    curve(&mut pb, (0.43, 1.05), (0.40, 1.10), (0.32, 1.10));
    curve(&mut pb, (0.17, 1.10), (0.05, 0.86), (0.05, 0.62));
    curve(&mut pb, (0.05, 0.38), (0.20, 0.25), (0.35, 0.25));
    curve(&mut pb, (0.42, 0.25), (0.46, 0.30), (0.50, 0.30));
    pb.close();
    // Leaf.
    let (x, y) = p(0.50, 0.22);
    pb.move_to(x, y);
    curve(&mut pb, (0.50, 0.11), (0.59, 0.02), (0.70, 0.00));
    curve(&mut pb, (0.71, 0.12), (0.62, 0.21), (0.50, 0.22));
    pb.close();

    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// Draw the Logitech G: a thick ring open at the upper right, with a bar
/// from the center out to where the ring ends. `size` is the outer diameter.
fn draw_logi_g(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Color) {
    let width = size * 0.2;
    let r = (size - width) * 0.5;
    // Ring from 45 degrees (upper right) all the way round to 0 degrees (right
    // middle), counter-clockwise as seen on screen.
    const STEPS: usize = 48;
    let start = std::f32::consts::FRAC_PI_4;
    let sweep = 2.0 * std::f32::consts::PI - start;
    let mut pb = PathBuilder::new();
    for i in 0..=STEPS {
        let a = start + sweep * i as f32 / STEPS as f32;
        let (x, y) = (cx + r * a.cos(), cy - r * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    // Bar from the center to the ring's outer edge.
    pb.move_to(cx, cy);
    pb.line_to(cx + r + width * 0.5, cy);
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        let stroke = Stroke {
            width,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

/// Draw the keyboard battery left of the system icon: a thin outlined cell
/// filled to the charge (green, red at 20 % or less unless charging) and a
/// gray bolt while charging. The fill shows the level; with `show_percent`
/// the number ("100%") is also drawn, right-aligned to the left of the icon
/// (which does not move). Geometry in the design's 20-unit-tall view box
/// (the cell and tip span 0-32.8).
fn draw_battery(
    pixmap: &mut Pixmap,
    metrics: &KeyboardMetrics,
    glyphs: &ScaledGlyphCache,
    b: BatteryStatus,
    show_percent: bool,
) {
    let s = metrics.scale;
    let u = BATTERY_UNIT * s;
    // Design origin from the battery's rect (see `battery_rect`).
    let (bx, by, _, _) = metrics.battery_rect();
    let (x0, y0) = (bx - u, by - 3.0 * u);
    let ts = Transform::from_row(u, 0.0, 0.0, u, x0, y0);
    let gray = Color::from_rgba8(178, 180, 186, 140);

    // 1. Outline and 2. terminal.
    stroke_round_rect(
        pixmap,
        x0 + u,
        y0 + 3.0 * u,
        28.0 * u,
        14.0 * u,
        4.0 * u,
        1.4 * u,
        gray,
    );
    fill_svg_path(
        pixmap,
        "M30.6 7.6 V12.4 C32 12 32.8 11.2 32.8 10 C32.8 8.8 32 8 30.6 7.6 Z",
        ts,
        gray,
    );

    if show_percent {
        let key = ScaledGlyphCache::quantize_size(14.0 * u);
        glyphs.draw_aligned(
            pixmap,
            key,
            &format!("{}%", b.percent.min(100)),
            bx - 5.0 * u,
            by + 7.0 * u,
            TextAlign::Right,
            [178, 180, 186, 255],
            1.0,
        );
    }

    // 3. Level.
    let pct = f32::from(b.percent.min(100));
    let fill_w = 23.4 * pct / 100.0;
    if fill_w > 0.05 {
        let level = if b.charging || b.percent > 20 {
            Color::from_rgba8(0x4c, 0xc3, 0x6b, 255)
        } else {
            Color::from_rgba8(0xe5, 0x58, 0x4f, 255)
        };
        fill_round_rect(
            pixmap,
            x0 + 3.3 * u,
            y0 + 5.3 * u,
            fill_w * u,
            9.4 * u,
            (1.7f32).min(fill_w * 0.5) * u,
            level,
        );
    }

    // 4. Charging bolt: the outline's gray, edged with the bar's color.
    if b.charging {
        const BOLT: &str = "M16.2 5.2 L11.6 10.6 H14.4 L13.4 14.8 L18 9.4 H15.2 Z";
        if let Ok(path) = svg_icon::parse_path(BOLT) {
            let mut paint = Paint {
                anti_alias: true,
                ..Default::default()
            };
            paint.set_color(Color::from_rgba8(62, 64, 70, 255));
            let stroke = Stroke {
                width: 1.8,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, ts, None);
            // The gray the outline shows over the bar (its translucent
            // gray blended on the bar), solid so the green doesn't tint it.
            paint.set_color(Color::from_rgba8(127, 129, 135, 255));
            pixmap.fill_path(&path, &paint, FillRule::Winding, ts, None);
        }
    }
}

/// Fill SVG path data `d` with `color` through `ts`.
fn fill_svg_path(pixmap: &mut Pixmap, d: &str, ts: Transform, color: Color) {
    if let Ok(path) = svg_icon::parse_path(d) {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color);
        pixmap.fill_path(&path, &paint, FillRule::Winding, ts, None);
    }
}

/// Light the Easy-Switch LED at `(cx, cy)` (radius `r`), green like Caps Lock.
fn paint_channel_led(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    fill_green_led(pixmap, cx, cy, r.max(1.0));
}

/// SVG faces of the top row (Esc, F1-F12, Ins, Del) traced from the MX Keys
/// Mini photo, in key order.
const TOP_ROW_FACES: [(&str, &str); 15] = [
    (
        "esc",
        include_str!("../../assets/keyboard/mx-keys-mini/esc.svg"),
    ),
    (
        "f1",
        include_str!("../../assets/keyboard/mx-keys-mini/f1.svg"),
    ),
    (
        "f2",
        include_str!("../../assets/keyboard/mx-keys-mini/f2.svg"),
    ),
    (
        "f3",
        include_str!("../../assets/keyboard/mx-keys-mini/f3.svg"),
    ),
    (
        "f4",
        include_str!("../../assets/keyboard/mx-keys-mini/f4.svg"),
    ),
    (
        "f5",
        include_str!("../../assets/keyboard/mx-keys-mini/f5.svg"),
    ),
    (
        "f6",
        include_str!("../../assets/keyboard/mx-keys-mini/f6.svg"),
    ),
    (
        "f7",
        include_str!("../../assets/keyboard/mx-keys-mini/f7.svg"),
    ),
    (
        "f8",
        include_str!("../../assets/keyboard/mx-keys-mini/f8.svg"),
    ),
    (
        "f9",
        include_str!("../../assets/keyboard/mx-keys-mini/f9.svg"),
    ),
    (
        "f10",
        include_str!("../../assets/keyboard/mx-keys-mini/f10.svg"),
    ),
    (
        "f11",
        include_str!("../../assets/keyboard/mx-keys-mini/f11.svg"),
    ),
    (
        "f12",
        include_str!("../../assets/keyboard/mx-keys-mini/f12.svg"),
    ),
    (
        "ins",
        include_str!("../../assets/keyboard/mx-keys-mini/ins.svg"),
    ),
    (
        "del",
        include_str!("../../assets/keyboard/mx-keys-mini/del.svg"),
    ),
];

/// The bundled top-row SVG sources, `(name, svg)`.
#[cfg(test)]
pub(super) fn top_row_face_sources() -> &'static [(&'static str, &'static str)] {
    &TOP_ROW_FACES
}

/// Parsed top-row faces (parsed once; a face that fails to parse is logged
/// and falls back to the drawn legend).
fn top_row_faces() -> &'static [Option<SvgIcon>] {
    static FACES: OnceLock<Vec<Option<SvgIcon>>> = OnceLock::new();
    FACES.get_or_init(|| {
        TOP_ROW_FACES
            .iter()
            .map(|(name, src)| match svg_icon::parse(src) {
                Ok(icon) => Some(icon),
                Err(e) => {
                    log::warn!("Keycap face {name}: {e}");
                    None
                }
            })
            .collect()
    })
}

/// The traced face for `key` if it is on the MX Keys Mini's top (function) row.
fn top_row_face(family: LayoutFamily, key: &KeyDef) -> Option<&'static SvgIcon> {
    if family != LayoutFamily::MxKeysMini
        || !matches!(key.style, KeyStyle::FnRow { .. })
        || key.x < 0.0
    {
        return None;
    }
    top_row_faces().get(key.x.round() as usize)?.as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key of `layout` whose main legend is `primary` (the first one).
    fn key_of(layout: &KeyboardLayout, primary: &str) -> usize {
        layout
            .keys
            .iter()
            .position(|k| k.primary == primary)
            .unwrap_or_else(|| panic!("{} has no {primary}", layout.id))
    }

    #[test]
    fn only_the_produced_part_of_a_legend_lights() {
        use crate::keyboard::{generic, mx_keys_mini};
        let base = Typed::default();
        let shift = Typed {
            shift: true,
            ..base
        };
        let altgr = Typed {
            altgr: true,
            ..base
        };
        let shift_altgr = Typed {
            shift: true,
            ..altgr
        };
        let caps = Typed { caps: true, ..base };
        let caps_shift = Typed {
            shift: true,
            ..caps
        };
        let plain = Typed {
            plain: true,
            ..base
        };
        let mx = mx_keys_mini();
        let (es, es_la, us) = (&generic::ES, &generic::ES_LA, &generic::US);
        for (layout, primary, typed, part) in [
            // Two symbols: Shift picks the upper one, Caps Lock does not.
            (us, "2", base, MAIN),
            (us, "2", shift, UPPER),
            (us, "2", caps, MAIN),
            (us, "2", altgr, MAIN),
            (mx, "2", shift, UPPER),
            (mx, "`", caps, MAIN),
            // Three levels.
            (es, "2", altgr, ALTGR),
            (es, "2", shift_altgr, ALTGR),
            (es, "2", shift, UPPER),
            (es_la, "'", altgr, ALTGR),
            (es, "5", altgr, MAIN),
            (es, "5", shift_altgr, MAIN),
            // Letters with an AltGr symbol.
            (es, "E", base, MAIN),
            (es, "E", shift, MAIN),
            (es, "E", altgr, ALTGR),
            (es_la, "Q", altgr, ALTGR),
            (es, "W", altgr, MAIN),
            // A letter drawn as two symbols follows Shift XOR Caps Lock.
            (es, "ç", base, MAIN),
            (es, "ç", shift, UPPER),
            (es, "ç", caps, UPPER),
            (es, "ç", caps_shift, MAIN),
            (es, "ç", altgr, ALTGR),
            // MX top row: the small label or the icon, by what was sent.
            (mx, "1", base, MAIN),
            (mx, "play", plain, SUB),
            (mx, "play", base, MAIN),
            (mx, "vol+", plain, SUB),
            (mx, "del", plain, SUB),
            (mx, "del", base, MAIN),
            (mx, "esc", plain, MAIN),
            // Keys with one legend.
            (es, "Intro", shift, MAIN),
            (mx, "start", shift, MAIN),
        ] {
            // The MX top row repeats 1-3 (Easy-Switch): those mean the number row.
            let key = layout
                .keys
                .iter()
                .find(|k| {
                    k.primary == primary
                        && !(k.secondary == Some("F1") && primary == "1"
                            || k.secondary == Some("F2") && primary == "2")
                })
                .unwrap_or_else(|| panic!("{} has no {primary}", layout.id));
            assert_eq!(
                produced_part(layout.family, key, typed),
                part,
                "{} {primary} {typed:?}",
                layout.id
            );
        }
        // The Easy-Switch F1 key.
        let f1 = &mx.keys[1];
        assert_eq!(sub_label(f1), Some("F1"));
        assert_eq!(produced_part(mx.family, f1, plain), SUB);
        assert_eq!(produced_part(mx.family, f1, base), MAIN);
        // Every face with a small label prints it as a text of its own.
        for key in mx.keys {
            if let (Some(label), Some(face)) = (sub_label(key), top_row_face(mx.family, key)) {
                assert!(face.texts.iter().any(|t| t.text.trim() == label), "{label}");
            }
        }
    }

    #[test]
    fn letters_take_the_typed_case_only_on_generic_keyboards() {
        use crate::keyboard::{generic, mx_keys_mini};
        for layout in [&generic::US, &generic::ES_LA, &generic::ES] {
            for (primary, lower) in [("A", "a"), ("Q", "q"), ("Ñ", "ñ")] {
                let Some(key) = layout.keys.iter().find(|k| k.primary == primary) else {
                    assert_eq!(layout.id, "generic-us");
                    continue;
                };
                assert_eq!(letter_legend(layout.family, key, false), lower);
                assert_eq!(letter_legend(layout.family, key, true), primary);
            }
            let seven = &layout.keys[key_of(layout, "7")];
            assert_eq!(letter_legend(layout.family, seven, false), "7");
        }
        let mx = mx_keys_mini();
        let a = &mx.keys[key_of(mx, "A")];
        assert_eq!(letter_legend(mx.family, a, false), "A");
    }
}
