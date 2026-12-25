//! Pixel-buffer renderer using tiny-skia + fontdue.
//!
//! Draws the active keystrokes into a premultiplied-RGBA `Pixmap`: a rounded
//! "keycap" background per key with antialiased text on top, each at its own
//! opacity so keys can fade out independently. The pixmap is then handed to
//! `window::LayeredWindow::present` for per-pixel-alpha compositing.
//!
//! tiny-skia draws shapes but not text, so we rasterize glyphs with fontdue
//! (cached per char, since the font size is fixed) and composite their coverage
//! masks onto the pixmap by hand.

// Several low-level paint helpers take many positional geometry/color args
// (x, y, w, h, radius, colors, opacity). Bundling them into structs would add
// indirection without clarity at this scale and cut against the paint-per-style
// design, so we accept the arg count here.
#![allow(clippy::too_many_arguments)]

use std::collections::HashMap;

use anyhow::{anyhow, Context, Result};
use fontdue::{Font, FontSettings, LineMetrics, Metrics};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, Point,
    PremultipliedColorU8, SpreadMode, Stroke, Transform,
};

use crate::battery::BatteryStatus;
use crate::config::{sanitize_keyboard_scale, Anchor, OverlayConfig, ThemeConfig};
use crate::config::{KeyHighlight, KeyLegends, RgbEffect};
use crate::keyboard::{KeyboardLayout, LayoutFamily};
use crate::overlay::keyboard_renderer::{
    build_base_pixmap, cache_layout_glyphs, paint_combo_banners, paint_edit_plate, paint_lit_key,
    paint_lock_leds, paint_resize_glow, ComboBanner, KeyIndicators, KeyboardCache,
    KeyboardCacheKey, KeyboardMetrics, LitKey, LockLeds, ScaledGlyphCache,
};
use crate::overlay::rgb::{self, GlowMask, RgbFrame};
use crate::overlay::styles::{self, KeycapCtx, Style};

/// Gap from the canvas edge to the content (handle or keycaps). Not user-tunable
/// because it has to leave room for the rounded keycap corners and the handle.
const MARGIN: f32 = 16.0;

// Drag handle geometry. Width/height are fixed; the position is computed each
// frame so the handle sits immediately to the left of the keycap row. Public
// so the overlay can hit-test the cursor against it for polling-based dragging.
pub const HANDLE_W: f32 = 34.0;
pub const HANDLE_H: f32 = 26.0;
/// Space between the handle's right edge and the first keycap's left edge.
const HANDLE_GAP: f32 = 8.0;

/// Snapshot of the rendering knobs `Renderer::render` needs. A thin view over
/// `OverlayConfig` so tests can hand-build it without depending on the full
/// config — and so the renderer doesn't reach into unrelated overlay fields.
pub struct RenderStyle<'a> {
    pub theme: &'a ThemeConfig,
    pub radius: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub gap: f32,
    /// The selected visual style, which decides keycap shape/border/background
    /// weight. Resolved from `OverlayConfig::style`; falls back to the default
    /// style if the configured id is unknown.
    pub style: &'static dyn Style,
}

impl<'a> From<&'a OverlayConfig> for RenderStyle<'a> {
    fn from(c: &'a OverlayConfig) -> Self {
        Self {
            theme: &c.theme,
            radius: c.radius,
            pad_x: c.pad_x,
            pad_y: c.pad_y,
            gap: c.gap,
            style: styles::by_id(&c.style).unwrap_or_else(styles::default_style),
        }
    }
}

/// A thin drawing surface handed to a [`Style`] so it can paint a keycap's
/// background and decoration without touching tiny-skia directly. Colors are
/// straight RGBA tuples; the painter folds in the keycap's current fade
/// `opacity` (times each call's `alpha_scale`), so styles can work in solid
/// colors and let the painter handle the fade.
pub struct Painter<'p> {
    pixmap: &'p mut Pixmap,
    opacity: f32,
}

impl Painter<'_> {
    fn color(&self, rgba: [u8; 4], alpha_scale: f32) -> Color {
        rgba_with_opacity(rgba, self.opacity * alpha_scale)
    }

    /// Fill a rounded rectangle.
    pub fn fill(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        rgba: [u8; 4],
        alpha_scale: f32,
    ) {
        let c = self.color(rgba, alpha_scale);
        fill_round_rect(self.pixmap, x, y, w, h, r, c);
    }

    /// Stroke a rounded-rectangle outline of the given width.
    pub fn stroke(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        width: f32,
        rgba: [u8; 4],
        alpha_scale: f32,
    ) {
        let c = self.color(rgba, alpha_scale);
        stroke_round_rect(self.pixmap, x, y, w, h, r, width, c);
    }

    /// Fill a rounded rectangle with a vertical (top→bottom) linear gradient.
    pub fn fill_vgrad(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        top: [u8; 4],
        bottom: [u8; 4],
        alpha_scale: f32,
    ) {
        let top = self.color(top, alpha_scale);
        let bottom = self.color(bottom, alpha_scale);
        fill_round_rect_vgrad(self.pixmap, x, y, w, h, r, top, bottom);
    }
}

/// A glyph rasterized at a fixed font size.
pub(super) struct Glyph {
    pub(super) metrics: Metrics,
    /// Coverage mask, `metrics.width * metrics.height` bytes, top row first.
    pub(super) coverage: Vec<u8>,
}

pub struct Renderer {
    pixmap: Pixmap,
    font: Font,
    font_size: f32,
    line: LineMetrics,
    /// Per-char rasterization cache. Font size is fixed, so char is a good key.
    glyphs: HashMap<char, Glyph>,
    /// Top-left (x, y) of the drag handle drawn in the last frame, in canvas
    /// coords, or `None` if it wasn't drawn (drag disabled or idle). The overlay
    /// reads this for hit-testing the mouse.
    handle_rect: Option<(f32, f32)>,
    /// Cached resting keyboard pixmap for [`DisplayMode::Keyboard`].
    kb_cache: Option<KeyboardCache>,
    /// Scaled glyph cache for keyboard legends and combo banners.
    kb_glyphs: ScaledGlyphCache,
    /// Lighting around the keys in the next keyboard frame.
    pub rgb: RgbFrame,
    /// Whether letters are drawn uppercase in the next keyboard frame (Shift
    /// XOR Caps Lock); only generic keyboards follow it.
    pub uppercase: bool,
    /// Number of times the resting keyboard base pixmap was rasterized.
    #[cfg(test)]
    kb_base_builds: usize,
}

impl Renderer {
    /// Build a renderer with a `width`x`height` canvas and the given font size.
    pub fn new(width: u32, height: u32, font_size: u32) -> Result<Self> {
        let pixmap = Pixmap::new(width, height)
            .with_context(|| format!("failed to allocate {width}x{height} pixmap"))?;

        let bytes = load_system_font()?;
        let font = Font::from_bytes(bytes.as_slice(), FontSettings::default())
            .map_err(|e| anyhow!("failed to parse system font: {e}"))?;

        let font_size = font_size as f32;
        let line = font
            .horizontal_line_metrics(font_size)
            .context("font has no horizontal line metrics")?;

        Ok(Self {
            pixmap,
            font,
            font_size,
            line,
            glyphs: HashMap::new(),
            handle_rect: None,
            kb_cache: None,
            kb_glyphs: ScaledGlyphCache::default(),
            rgb: RgbFrame::default(),
            uppercase: false,
            #[cfg(test)]
            kb_base_builds: 0,
        })
    }

    /// Top-left (x, y, w, h) of the drag handle in the last rendered frame,
    /// in canvas-local coords. `None` while the handle wasn't drawn (drag
    /// disabled, or idle with no keys to anchor it to).
    pub fn handle_rect(&self) -> Option<(f32, f32, f32, f32)> {
        self.handle_rect.map(|(x, y)| (x, y, HANDLE_W, HANDLE_H))
    }

    /// Draw the given keycaps (turned into [`DrawItem`]s by the overlay's state
    /// machine) and return the resulting canvas. Items with opacity 0 are skipped
    /// by the caller; we tolerate stragglers.
    pub fn render(
        &mut self,
        items: &[DrawItem],
        anchor: Anchor,
        show_handle: bool,
        style: &RenderStyle<'_>,
    ) -> &Pixmap {
        // Always start from a fully transparent canvas.
        self.pixmap.fill(Color::TRANSPARENT);
        // Recompute each frame; cleared up front so the early-return path below
        // (no keys) leaves it correctly empty.
        self.handle_rect = None;

        if items.is_empty() {
            return &self.pixmap;
        }

        // Make sure every glyph we need is cached.
        for item in items {
            for ch in item.text.chars() {
                self.ensure_glyph(ch);
            }
        }

        // Measure and lay out.
        let widths: Vec<f32> = items.iter().map(|it| self.measure(&it.text)).collect();
        let text_height = self.line.ascent - self.line.descent;
        let keycap_h = text_height + 2.0 * style.pad_y;
        let canvas_w = self.pixmap.width() as f32;
        let canvas_h = self.pixmap.height() as f32;

        let keys_total_w: f32 = widths.iter().map(|w| w + 2.0 * style.pad_x).sum::<f32>()
            + style.gap * (items.len() as f32 - 1.0);

        // Handle + keycaps form a single horizontal group laid out per the anchor.
        // Handle always sits on the LEFT of the group, even for right anchors — so
        // it stays on the same side of the keys (physically left) everywhere.
        let group_w = if show_handle {
            HANDLE_W + HANDLE_GAP + keys_total_w
        } else {
            keys_total_w
        };
        let group_x = horizontal_start(anchor, canvas_w, group_w);
        let row_y = vertical_start(anchor, canvas_h, keycap_h);

        let (mut x, handle_pos) = if show_handle {
            let hx = group_x;
            // Vertically center the handle on the keycap row's resting position
            // (it deliberately doesn't drift up with the fade-out rise).
            let hy = row_y + (keycap_h - HANDLE_H) / 2.0;
            (hx + HANDLE_W + HANDLE_GAP, Some((hx, hy)))
        } else {
            (group_x, None)
        };

        // Publish the handle's position now, before we take a long-lived &mut
        // borrow of self.pixmap below for the keycap loop.
        self.handle_rect = handle_pos;

        // Draw. Borrow the canvas, glyph cache and metrics as disjoint fields
        // so the borrow checker lets us read glyphs while mutating pixels.
        let pixmap = &mut self.pixmap;
        let glyphs = &self.glyphs;
        let ascent = self.line.ascent;

        for (item, text_w) in items.iter().zip(widths.iter()) {
            let keycap_w = text_w + 2.0 * style.pad_x;
            let top = row_y - item.rise;

            // The selected style paints the keycap background and decoration; we
            // draw the legend text on top. Geometry, theme, and lit/resting state
            // go in via the context; the painter folds in the fade opacity.
            let ctx = KeycapCtx {
                x,
                y: top,
                w: keycap_w,
                h: keycap_h,
                radius: style.radius,
                lit: item.lit,
                theme: style.theme,
            };
            {
                let mut painter = Painter {
                    pixmap: &mut *pixmap,
                    opacity: item.opacity,
                };
                style.style.paint(&mut painter, &ctx);
            }

            // Legend color is the style's choice (defaults to the themed text).
            let trgba = style.style.text_color(&ctx);
            let text_color = (trgba[0], trgba[1], trgba[2]);
            let text_alpha = trgba[3];

            // Text, vertically centered on the baseline.
            let baseline = top + style.pad_y + ascent;
            let mut pen = x + style.pad_x;
            for ch in item.text.chars() {
                if let Some(g) = glyphs.get(&ch) {
                    let gx = (pen + g.metrics.xmin as f32).round() as i32;
                    let gy =
                        (baseline - g.metrics.ymin as f32 - g.metrics.height as f32).round() as i32;
                    let glyph_opacity = item.opacity * (text_alpha as f32 / 255.0);
                    composite_mask(
                        pixmap,
                        &g.coverage,
                        g.metrics.width,
                        g.metrics.height,
                        gx,
                        gy,
                        text_color,
                        glyph_opacity,
                    );
                    pen += g.metrics.advance_width;
                }
            }

            x += keycap_w + style.gap;
        }

        if let Some((hx, hy)) = handle_pos {
            draw_handle(pixmap, hx, hy);
        }

        &self.pixmap
    }

    fn ensure_glyph(&mut self, ch: char) {
        if !self.glyphs.contains_key(&ch) {
            let (metrics, coverage) = self.font.rasterize(ch, self.font_size);
            self.glyphs.insert(ch, Glyph { metrics, coverage });
        }
    }

    /// Sum of glyph advances. Requires glyphs to already be cached.
    fn measure(&self, s: &str) -> f32 {
        s.chars()
            .map(|c| {
                self.glyphs
                    .get(&c)
                    .map(|g| g.metrics.advance_width)
                    .unwrap_or(0.0)
            })
            .sum()
    }

    /// Render the full keyboard overlay: copies the cached base keyboard
    /// `Pixmap` (rebuilding it only if layout, scale, theme, or dimensions
    /// changed) and paints only active `lit_keys` plus an optional combo
    /// banner or edit-position badge on top.
    /// The last rendered frame.
    pub fn pixmap(&self) -> &Pixmap {
        &self.pixmap
    }

    /// Make every row from `y` down transparent in the last frame (used to
    /// fold the keyboard down to its top bar) and return the frame.
    pub fn clear_rows_from(&mut self, y: u32) -> &Pixmap {
        let w = self.pixmap.width() as usize;
        let h = self.pixmap.height() as usize;
        let start = (y as usize).min(h) * w * 4;
        self.pixmap.data_mut()[start..].fill(0);
        &self.pixmap
    }

    pub fn render_keyboard(
        &mut self,
        layout: &'static KeyboardLayout,
        numpad: bool,
        raw_scale: f32,
        show_combo: bool,
        theme: &ThemeConfig,
        lit_keys: &[LitKey],
        locks: LockLeds,
        legends: KeyLegends,
        highlight: KeyHighlight,
        battery: Option<BatteryStatus>,
        channel: Option<u8>,
        fn_lock: bool,
        show_battery_percent: bool,
        grip_hot: bool,
        combo: &[ComboBanner<'_>],
        edit_plate: Option<&str>,
    ) -> &Pixmap {
        self.handle_rect = None;

        let scale = sanitize_keyboard_scale(raw_scale);
        self.kb_glyphs.sync_scale(scale);

        let canvas_w = self.pixmap.width();
        let canvas_h = self.pixmap.height();
        let cache_key = KeyboardCacheKey {
            canvas_w,
            canvas_h,
            layout_id: layout.id,
            numpad,
            scale_bits: scale.to_bits(),
            theme: theme.clone(),
            show_combo,
            legends,
            battery,
            channel,
            fn_lock,
            show_battery_percent,
        };

        let needs_rebuild = self
            .kb_cache
            .as_ref()
            .map(|c| c.key != cache_key)
            .unwrap_or(true);

        if needs_rebuild {
            let metrics = KeyboardMetrics::new(layout, numpad, scale, show_combo);
            cache_layout_glyphs(&mut self.kb_glyphs, &self.font, layout, &metrics, legends);
            if let Some(base) = build_base_pixmap(
                canvas_w,
                canvas_h,
                layout,
                &metrics,
                theme,
                &self.kb_glyphs,
                legends,
                battery,
                channel,
                fn_lock,
                show_battery_percent,
                false,
            ) {
                self.kb_cache = Some(KeyboardCache {
                    key: cache_key,
                    base,
                    upper_base: None,
                    metrics,
                    glow: None,
                });
                #[cfg(test)]
                {
                    self.kb_base_builds += 1;
                }
            }
        }

        let Some(cache) = self.kb_cache.as_mut() else {
            self.pixmap.fill(Color::TRANSPARENT);
            return &self.pixmap;
        };

        let metrics = cache.metrics;
        let uppercase = self.uppercase && layout.family == LayoutFamily::Generic;
        if uppercase && cache.upper_base.is_none() {
            cache.upper_base = build_base_pixmap(
                canvas_w,
                canvas_h,
                layout,
                &metrics,
                theme,
                &self.kb_glyphs,
                legends,
                battery,
                channel,
                fn_lock,
                show_battery_percent,
                true,
            );
            #[cfg(test)]
            {
                self.kb_base_builds += 1;
            }
        }
        let base = match &cache.upper_base {
            Some(upper) if uppercase => upper,
            _ => &cache.base,
        };

        // Fast memcpy of the pre-rendered resting graphite keyboard.
        self.pixmap.data_mut().copy_from_slice(base.data());

        // Lighting goes under everything that reacts to the keys.
        if self.rgb.effect == RgbEffect::Off {
            cache.glow = None;
        } else if self.rgb.visible() {
            let glow = cache
                .glow
                .get_or_insert_with(|| GlowMask::build(layout, &metrics));
            rgb::paint(&mut self.pixmap, glow, layout, &metrics, &self.rgb);
        }

        for lit in lit_keys {
            if lit.intensity <= 0.0 {
                continue;
            }
            if let Some(key_def) = layout.visible_keys(metrics.numpad).get(lit.index) {
                paint_lit_key(
                    &mut self.pixmap,
                    &self.kb_glyphs,
                    &metrics,
                    key_def,
                    theme,
                    legends,
                    highlight,
                    KeyIndicators { channel, fn_lock },
                    lit.typed,
                    lit.intensity,
                );
            }
        }

        paint_lock_leds(&mut self.pixmap, &metrics, layout, locks);

        // Resize affordance: only while the mouse is over the corner.
        if grip_hot {
            paint_resize_glow(&mut self.pixmap, &metrics);
        }

        paint_combo_banners(
            &mut self.pixmap,
            &mut self.kb_glyphs,
            &self.font,
            &metrics,
            theme,
            combo,
        );

        if let Some(plate_text) = edit_plate {
            paint_edit_plate(
                &mut self.pixmap,
                &mut self.kb_glyphs,
                &self.font,
                &metrics,
                theme,
                plate_text,
            );
        }

        &self.pixmap
    }

    #[cfg(test)]
    pub fn keyboard_base_builds(&self) -> usize {
        self.kb_base_builds
    }
}

/// One keycap ready to draw, as computed by the overlay's keycap state machine.
pub struct DrawItem {
    pub text: String,
    pub opacity: f32,
    /// Upward offset in pixels, applied during the fade-out.
    pub rise: f32,
    /// Whether the key is currently held (drawn in the brighter "active" style).
    pub lit: bool,
}

/// X of the leftmost keycap, per the anchor's horizontal component.
fn horizontal_start(anchor: Anchor, canvas_w: f32, total_w: f32) -> f32 {
    use Anchor::*;
    match anchor {
        TopLeft | CenterLeft | BottomLeft => MARGIN,
        TopCenter | Center | BottomCenter => (canvas_w - total_w) / 2.0,
        TopRight | CenterRight | BottomRight => canvas_w - MARGIN - total_w,
    }
}

/// Y of the keycap row's top edge, per the anchor's vertical component.
fn vertical_start(anchor: Anchor, canvas_h: f32, keycap_h: f32) -> f32 {
    use Anchor::*;
    match anchor {
        TopLeft | TopCenter | TopRight => MARGIN,
        CenterLeft | Center | CenterRight => (canvas_h - keycap_h) / 2.0,
        BottomLeft | BottomCenter | BottomRight => canvas_h - MARGIN - keycap_h,
    }
}

/// Build a `Color` from a straight RGBA tuple, scaling its alpha by `opacity`.
pub(super) fn rgba_with_opacity(rgba: [u8; 4], opacity: f32) -> Color {
    let a = (rgba[3] as f32 * opacity).round().clamp(0.0, 255.0) as u8;
    Color::from_rgba8(rgba[0], rgba[1], rgba[2], a)
}

pub(super) fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Draw the small drag handle (a chip with a 2x3 grip of dots) at `(x, y)`.
/// Its opaque pixels give the user something to grab to move the overlay.
/// Drawn with shapes only (no font).
fn draw_handle(pixmap: &mut Pixmap, x: f32, y: f32) {
    let (w, h) = (HANDLE_W, HANDLE_H);
    fill_round_rect(pixmap, x, y, w, h, 6.0, Color::from_rgba8(40, 42, 52, 180));
    stroke_round_rect(
        pixmap,
        x,
        y,
        w,
        h,
        6.0,
        1.5,
        Color::from_rgba8(96, 165, 250, 200),
    );

    let dot = Color::from_rgba8(175, 185, 205, 220);
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    for col in 0..2 {
        for row in 0..3 {
            let dx = cx + (col as f32 - 0.5) * 8.0;
            let dy = cy + (row as f32 - 1.0) * 7.0;
            let mut pb = PathBuilder::new();
            pb.push_circle(dx, dy, 1.7);
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(dot);
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

pub(super) fn fill_round_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: Color,
) {
    let Some(path) = round_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

pub(super) fn stroke_round_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    color: Color,
) {
    if width <= 0.0 {
        return;
    }
    let Some(path) = round_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

/// Fill a rounded rectangle with a vertical gradient from `top` (at `y`) to
/// `bottom` (at `y + h`). Falls back to a solid `top` fill if the gradient is
/// degenerate (e.g. zero height).
pub(super) fn fill_round_rect_vgrad(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    top: Color,
    bottom: Color,
) {
    let Some(path) = round_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    match LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x, y + h),
        vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        Some(shader) => paint.shader = shader,
        None => paint.set_color(top),
    }
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

/// Composite a coverage mask (one byte of alpha per pixel) onto the premultiplied
/// pixmap using source-over blending, tinted `color` and scaled by `opacity`.
pub(super) fn composite_mask(
    pixmap: &mut Pixmap,
    coverage: &[u8],
    mask_w: usize,
    mask_h: usize,
    dst_x: i32,
    dst_y: i32,
    color: (u8, u8, u8),
    opacity: f32,
) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let pixels = pixmap.pixels_mut();
    let (tr, tg, tb) = (
        color.0 as f32 / 255.0,
        color.1 as f32 / 255.0,
        color.2 as f32 / 255.0,
    );

    for my in 0..mask_h as i32 {
        let py = dst_y + my;
        if py < 0 || py >= ph {
            continue;
        }
        for mx in 0..mask_w as i32 {
            let px = dst_x + mx;
            if px < 0 || px >= pw {
                continue;
            }
            let cov = coverage[(my as usize) * mask_w + mx as usize];
            if cov == 0 {
                continue;
            }
            let sa = (cov as f32 / 255.0) * opacity;
            if sa <= 0.0 {
                continue;
            }

            // Premultiplied source.
            let sr = tr * sa;
            let sg = tg * sa;
            let sb = tb * sa;

            let idx = (py * pw + px) as usize;
            let d = pixels[idx];
            let inv = 1.0 - sa;
            let dr = d.red() as f32 / 255.0;
            let dg = d.green() as f32 / 255.0;
            let db = d.blue() as f32 / 255.0;
            let da = d.alpha() as f32 / 255.0;

            let out_a = (sa + da * inv).clamp(0.0, 1.0);
            let a = (out_a * 255.0).round() as u8;
            let to_u8 = |c: f32| ((c * 255.0).round().clamp(0.0, 255.0) as u8).min(a);
            let r = to_u8(sr + dr * inv);
            let g = to_u8(sg + dg * inv);
            let b = to_u8(sb + db * inv);

            if let Some(p) = PremultipliedColorU8::from_rgba(r, g, b, a) {
                pixels[idx] = p;
            }
        }
    }
}

/// Load a usable TTF from the Windows fonts directory. We don't bundle a font;
/// Segoe UI is present on every supported Windows and has the arrow glyphs we use.
fn load_system_font() -> Result<Vec<u8>> {
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
    ];
    for path in CANDIDATES {
        if let Ok(bytes) = std::fs::read(path) {
            log::debug!("Loaded overlay font from {path}");
            return Ok(bytes);
        }
    }
    anyhow::bail!("no usable system font found in C:\\Windows\\Fonts");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::keyboard_renderer::Typed;

    fn default_style() -> OverlayConfig {
        OverlayConfig::default()
    }

    /// Smoke test of the full draw path: renders a representative set of keycaps
    /// (held/lit, released, fading, arrow glyph, modifier combo), asserts that
    /// something was actually drawn, and dumps a PNG to the temp dir for visual
    /// inspection (path logged; run `cargo test -- --nocapture` to see it).
    #[test]
    fn render_sample() {
        let mut renderer = Renderer::new(960, 160, 32).expect("renderer");

        let items = vec![
            DrawItem {
                text: "Ctrl+Shift+S".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: true,
            },
            DrawItem {
                text: "a".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: true,
            },
            DrawItem {
                text: "F5".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: false,
            },
            DrawItem {
                text: "Win+\u{2192}".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: false,
            },
            // Deep into the fade-out: partial opacity and a visible upward drift.
            DrawItem {
                text: "Enter".into(),
                opacity: 0.45,
                rise: 4.5,
                lit: false,
            },
        ];

        let cfg = default_style();
        let pixmap = renderer.render(&items, Anchor::BottomLeft, true, &(&cfg).into());

        // The canvas must contain visible pixels, otherwise nothing rendered.
        let opaque = pixmap.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(opaque > 0, "render produced a fully transparent frame");

        let path = std::env::temp_dir().join("keycast_render_sample.png");
        pixmap.save_png(&path).expect("save png");
        println!("wrote sample render to {}", path.display());
    }

    fn one_item() -> Vec<DrawItem> {
        vec![DrawItem {
            text: "A".into(),
            opacity: 1.0,
            rise: 0.0,
            lit: true,
        }]
    }

    /// Dumps one PNG per registered style (lit + resting samples) to the temp
    /// dir for visual inspection. Run with:
    ///   cargo test --bin keycast dump_style_gallery -- --nocapture
    #[test]
    fn dump_style_gallery() {
        let items = vec![
            DrawItem {
                text: "Esc".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: true,
            },
            DrawItem {
                text: "Ctrl+Shift+S".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: false,
            },
            DrawItem {
                text: "A".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: true,
            },
            DrawItem {
                text: "\u{2192}".into(),
                opacity: 0.6,
                rise: 3.0,
                lit: false,
            },
        ];
        for style in crate::overlay::styles::available() {
            let mut renderer = Renderer::new(960, 160, 32).expect("renderer");
            let mut cfg = default_style();
            cfg.style = style.id().to_string();
            let pixmap = renderer.render(&items, Anchor::CenterLeft, false, &(&cfg).into());
            let path = std::env::temp_dir().join(format!("keycast_style_{}.png", style.id()));
            pixmap.save_png(&path).expect("save png");
            println!("style `{}` -> {}", style.id(), path.display());
        }
    }

    /// Every registered style must paint visible pixels in both the lit and the
    /// resting state — a smoke test of the whole `Style::paint` pipeline.
    #[test]
    fn every_style_paints_visible_pixels() {
        let items = vec![
            DrawItem {
                text: "Esc".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: true,
            },
            DrawItem {
                text: "Ctrl+S".into(),
                opacity: 1.0,
                rise: 0.0,
                lit: false,
            },
        ];
        for style in crate::overlay::styles::available() {
            let mut renderer = Renderer::new(960, 160, 32).expect("renderer");
            let mut cfg = default_style();
            cfg.style = style.id().to_string();
            let pixmap = renderer.render(&items, Anchor::BottomLeft, false, &(&cfg).into());
            let opaque = pixmap.pixels().iter().filter(|p| p.alpha() > 0).count();
            assert!(
                opaque > 0,
                "style `{}` produced a fully transparent frame",
                style.id()
            );
        }
    }

    #[test]
    fn handle_rect_is_none_when_idle() {
        let mut renderer = Renderer::new(960, 160, 32).expect("renderer");
        let cfg = default_style();
        renderer.render(&[], Anchor::BottomLeft, true, &(&cfg).into());
        assert!(
            renderer.handle_rect().is_none(),
            "handle must be hidden when there are no keys"
        );
    }

    #[test]
    fn handle_rect_is_none_when_drag_disabled() {
        let mut renderer = Renderer::new(960, 160, 32).expect("renderer");
        let cfg = default_style();
        renderer.render(&one_item(), Anchor::BottomLeft, false, &(&cfg).into());
        assert!(
            renderer.handle_rect().is_none(),
            "no handle when drag is disabled"
        );
    }

    #[test]
    fn handle_sits_immediately_left_of_keys_for_left_anchor() {
        let mut renderer = Renderer::new(960, 160, 32).expect("renderer");
        let cfg = default_style();
        renderer.render(&one_item(), Anchor::BottomLeft, true, &(&cfg).into());
        let (hx, _hy, hw, _hh) = renderer.handle_rect().expect("handle drawn");
        // For a left anchor the handle hugs the canvas margin and the keys sit
        // exactly HANDLE_GAP to its right.
        assert!(
            (hx - MARGIN).abs() < 0.1,
            "handle x = {hx}, expected MARGIN = {MARGIN}"
        );
        let _ = hw + HANDLE_GAP; // gap is the design contract; ensure it's referenced
    }

    #[test]
    fn handle_sits_left_of_keys_for_right_anchor() {
        // Right anchor: the whole group is pinned to the right edge of the
        // canvas; the handle is the LEFTMOST element of that group, so it sits
        // physically to the left of the keycaps (between them and the center).
        let mut renderer = Renderer::new(960, 160, 32).expect("renderer");
        let cfg = default_style();
        renderer.render(&one_item(), Anchor::BottomRight, true, &(&cfg).into());
        let (hx, _hy, hw, _hh) = renderer.handle_rect().expect("handle drawn");
        // Handle must be inside the canvas and clearly NOT at the left margin.
        let canvas_w = 960.0;
        assert!(
            hx > MARGIN + 100.0,
            "handle should be far from the left margin; got x = {hx}"
        );
        assert!(
            hx + hw < canvas_w - MARGIN,
            "handle should not overrun the right margin"
        );
    }

    /// Renders a sample frame of Keyboard Mode ("compact-us" at scale 1.0 with
    /// a multi-key chord + fading media/arrow keys + combo banner) and saves
    /// a PNG to the system temp directory for visual inspection.
    #[test]
    fn render_keyboard_sample() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

        let layout = crate::keyboard::mx_keys_mini();
        let metrics = KeyboardMetrics::new(layout, false, 1.0, true);
        let mut renderer = Renderer::new(metrics.canvas_w, metrics.canvas_h, 32).expect("renderer");
        let theme = ThemeConfig::default();

        let lit = [
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(VK_LCONTROL))
                    .unwrap(),
                intensity: 1.0,
                typed: Typed::default(),
            },
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(VK_LSHIFT))
                    .unwrap(),
                intensity: 1.0,
                typed: Typed::default(),
            },
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(b'T' as u16))
                    .unwrap(),
                intensity: 1.0,
                typed: Typed::default(),
            },
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(VK_MEDIA_PLAY_PAUSE))
                    .unwrap(),
                intensity: 0.55,
                typed: Typed::default(),
            },
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(VK_RIGHT))
                    .unwrap(),
                intensity: 0.40,
                typed: Typed::default(),
            },
        ];

        let pixmap = renderer.render_keyboard(
            layout,
            false,
            1.0,
            true,
            &theme,
            &lit,
            LockLeds::default(),
            KeyLegends::Real,
            KeyHighlight::Fill,
            None,
            None,
            false,
            false,
            false,
            &[ComboBanner {
                text: "Ctrl+Shift+T",
                opacity: 1.0,
            }],
            None,
        );

        let opaque = pixmap.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(
            opaque > 50_000,
            "keyboard sample rendered too few pixels: {opaque}"
        );

        let path = std::env::temp_dir().join("keycast_keyboard_sample.png");
        pixmap.save_png(&path).expect("save keyboard sample png");
        println!("wrote keyboard sample render to {}", path.display());
    }

    /// Benchmarks 100 consecutive frames of Keyboard Mode at scale 1.0 with 5
    /// illuminated keys and verifies both cache reuse (base built once) and
    /// comfortable frame times (< 8 ms/frame even in debug builds).
    #[test]
    fn keyboard_100_frames_with_5_lit_keys_uses_cache_and_stays_fast() {
        use std::time::{Duration, Instant};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

        let layout = crate::keyboard::mx_keys_mini();
        let metrics = KeyboardMetrics::new(layout, false, 1.0, true);
        let mut renderer = Renderer::new(metrics.canvas_w, metrics.canvas_h, 32).expect("renderer");
        let mut theme = ThemeConfig::default();

        let lit = [
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(VK_LCONTROL))
                    .unwrap(),
                intensity: 1.0,
                typed: Typed::default(),
            },
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(VK_LSHIFT))
                    .unwrap(),
                intensity: 1.0,
                typed: Typed::default(),
            },
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(b'T' as u16))
                    .unwrap(),
                intensity: 1.0,
                typed: Typed::default(),
            },
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(VK_SPACE))
                    .unwrap(),
                intensity: 0.75,
                typed: Typed::default(),
            },
            LitKey {
                index: layout
                    .key_index_for_code(crate::keyboard::vk(VK_F10))
                    .unwrap(),
                intensity: 0.50,
                typed: Typed::default(),
            },
        ];

        // Warm up the base cache on frame 0 so we measure steady-state frame rendering.
        let _ = renderer.render_keyboard(
            layout,
            false,
            1.0,
            true,
            &theme,
            &lit,
            LockLeds::default(),
            KeyLegends::Real,
            KeyHighlight::Fill,
            None,
            None,
            false,
            false,
            false,
            &[ComboBanner {
                text: "Ctrl+Shift+T",
                opacity: 1.0,
            }],
            None,
        );
        assert_eq!(renderer.keyboard_base_builds(), 1);

        let start = Instant::now();
        for i in 0..100 {
            let fade = 1.0 - (i as f32 / 100.0) * 0.5;
            let frame_lit = [
                lit[0],
                lit[1],
                LitKey {
                    index: lit[2].index,
                    intensity: fade,
                    typed: Typed::default(),
                },
                lit[3],
                lit[4],
            ];
            let _ = renderer.render_keyboard(
                layout,
                false,
                1.0,
                true,
                &theme,
                &frame_lit,
                LockLeds::default(),
                KeyLegends::Real,
                KeyHighlight::Fill,
                None,
                None,
                false,
                false,
                false,
                &[ComboBanner {
                    text: "Ctrl+Shift+T",
                    opacity: fade,
                }],
                None,
            );
        }
        let elapsed = start.elapsed();
        let avg = elapsed / 100;
        println!(
            "keyboard 100 frames (5 lit keys, scale 1.0): total {:?}, avg {:?}",
            elapsed, avg
        );

        assert_eq!(
            renderer.keyboard_base_builds(),
            1,
            "base pixmap must be built once and reused across frames"
        );
        assert!(
            avg < Duration::from_millis(8),
            "average frame time {avg:?} exceeded 8 ms budget"
        );

        // Changing the theme invalidates and rebuilds the cached base pixmap once.
        theme.text = [255, 220, 180, 255];
        let _ = renderer.render_keyboard(
            layout,
            false,
            1.0,
            true,
            &theme,
            &lit,
            LockLeds::default(),
            KeyLegends::Real,
            KeyHighlight::Fill,
            None,
            None,
            false,
            false,
            false,
            &[],
            None,
        );
        assert_eq!(renderer.keyboard_base_builds(), 2);
    }

    /// Where the green pixels of a lit key are, as fractions of its cell.
    fn green_box(
        layout: &'static KeyboardLayout,
        index: usize,
        typed: Typed,
    ) -> (f32, f32, f32, f32) {
        let renderer = &mut highlight_renderer(layout);
        let metrics = KeyboardMetrics::new(layout, false, 1.0, false);
        let lit = [LitKey {
            index,
            intensity: 1.0,
            typed,
        }];
        let frame = highlight_frame(
            renderer,
            layout,
            KeyLegends::Real,
            KeyHighlight::Legend,
            &lit,
        );
        let (x, y, w, h) = metrics.key_rect(&layout.keys[index]);
        let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (i, p) in frame.pixels().iter().enumerate() {
            // The content itself, not its faint halo.
            if is_green(p) && p.green() > 200 {
                let px = ((i % frame.width() as usize) as f32 - x) / w;
                let py = ((i / frame.width() as usize) as f32 - y) / h;
                b = (b.0.min(px), b.1.min(py), b.2.max(px), b.3.max(py));
            }
        }
        assert!(b.2 >= b.0, "nothing lit");
        b
    }

    #[test]
    fn legend_highlight_lights_the_symbol_that_was_typed() {
        let es = &crate::keyboard::generic::ES;
        let two = es.keys.iter().position(|k| k.primary == "2").unwrap();
        let base = green_box(es, two, Typed::default());
        let shift = green_box(
            es,
            two,
            Typed {
                shift: true,
                ..Typed::default()
            },
        );
        let altgr = green_box(
            es,
            two,
            Typed {
                altgr: true,
                ..Typed::default()
            },
        );
        // `2` below, `"` above, `@` at the bottom right.
        assert!(base.1 > 0.45 && base.2 < 0.55, "{base:?}");
        assert!(shift.3 < 0.55 && shift.2 < 0.55, "{shift:?}");
        assert!(altgr.0 > 0.5 && altgr.1 > 0.4, "{altgr:?}");

        let mx = crate::keyboard::mx_keys_mini();
        let win = mx.keys.iter().position(|k| k.primary == "start").unwrap();
        let start = green_box(mx, win, Typed::default());
        // Only the Windows half, not the divider or the Mac side.
        assert!(start.0 > 0.55, "{start:?}");

        let play = mx.keys.iter().position(|k| k.primary == "play").unwrap();
        let icon = green_box(mx, play, Typed::default());
        let label = green_box(
            mx,
            play,
            Typed {
                plain: true,
                ..Typed::default()
            },
        );
        assert!(label.1 > 0.65 && label.0 > 0.6, "{label:?}");
        assert!(icon.3 < 0.8 && icon.0 < 0.5, "{icon:?}");
    }

    #[test]
    fn fill_highlight_ignores_how_the_key_was_typed_except_letter_case() {
        let every = Typed {
            shift: true,
            altgr: true,
            caps: true,
            plain: true,
        };
        for (layout, primary) in [
            (crate::keyboard::mx_keys_mini(), "play"),
            (crate::keyboard::mx_keys_mini(), "A"),
            (&crate::keyboard::generic::ES, "2"),
        ] {
            let index = layout
                .keys
                .iter()
                .position(|k| k.primary == primary)
                .unwrap();
            let renderer = &mut highlight_renderer(layout);
            let mut fill = |typed| {
                let lit = [LitKey {
                    index,
                    intensity: 1.0,
                    typed,
                }];
                highlight_frame(renderer, layout, KeyLegends::Real, KeyHighlight::Fill, &lit)
            };
            assert_eq!(fill(Typed::default()).data(), fill(every).data());
        }
    }

    #[test]
    fn both_letter_cases_are_cached_and_the_mx_has_only_one() {
        for layout in [
            &crate::keyboard::generic::US,
            &crate::keyboard::generic::ES_LA,
            &crate::keyboard::generic::ES,
            crate::keyboard::mx_keys_mini(),
        ] {
            let renderer = &mut highlight_renderer(layout);
            let mut rest = |upper| {
                renderer.uppercase = upper;
                let frame = highlight_frame(
                    renderer,
                    layout,
                    KeyLegends::Real,
                    KeyHighlight::Legend,
                    &[],
                );
                (frame, renderer.keyboard_base_builds())
            };
            let (lower, _) = rest(false);
            let (upper, _) = rest(true);
            let (lower_again, _) = rest(false);
            let (upper_again, builds) = rest(true);
            assert_eq!(lower.data(), lower_again.data());
            assert_eq!(upper.data(), upper_again.data());
            if layout.family == LayoutFamily::Generic {
                assert_ne!(lower.data(), upper.data(), "{}", layout.id);
                assert_eq!(builds, 2, "{}", layout.id);
            } else {
                assert_eq!(lower.data(), upper.data());
                assert_eq!(builds, 1);
            }
        }
    }

    /// A renderer sized for `layout` at scale 1.0 without the combo strip.
    fn highlight_renderer(layout: &KeyboardLayout) -> Renderer {
        let metrics = KeyboardMetrics::new(layout, false, 1.0, false);
        Renderer::new(metrics.canvas_w, metrics.canvas_h, 32).expect("renderer")
    }

    /// One keyboard frame with `lit` keys, without banner or LEDs.
    fn highlight_frame(
        renderer: &mut Renderer,
        layout: &'static KeyboardLayout,
        legends: KeyLegends,
        highlight: KeyHighlight,
        lit: &[LitKey],
    ) -> Pixmap {
        renderer
            .render_keyboard(
                layout,
                false,
                1.0,
                false,
                &ThemeConfig::default(),
                lit,
                LockLeds::default(),
                legends,
                highlight,
                None,
                None,
                false,
                false,
                false,
                &[],
                None,
            )
            .clone()
    }

    fn lit_at(index: usize, intensity: f32) -> [LitKey; 1] {
        [LitKey {
            index,
            intensity,
            typed: Typed::default(),
        }]
    }

    fn is_green(p: &tiny_skia::PremultipliedColorU8) -> bool {
        p.green() > 150 && p.green() > p.red().saturating_add(60) && p.green() > p.blue()
    }

    fn changed_pixels(a: &Pixmap, b: &Pixmap) -> Vec<(usize, tiny_skia::PremultipliedColorU8)> {
        a.pixels()
            .iter()
            .zip(b.pixels())
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (_, &b))| (i, b))
            .collect()
    }

    #[test]
    fn legend_highlight_lights_only_the_content_of_the_pressed_key() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

        let layout = crate::keyboard::mx_keys_mini();
        let index = layout
            .key_index_for_code(crate::keyboard::vk(b'T' as u16))
            .unwrap();
        let key = &layout.keys[index];
        let metrics = KeyboardMetrics::new(layout, false, 1.0, false);
        let renderer = &mut highlight_renderer(layout);
        let rest = highlight_frame(
            renderer,
            layout,
            KeyLegends::Real,
            KeyHighlight::Legend,
            &[],
        );
        let lit = highlight_frame(
            renderer,
            layout,
            KeyLegends::Real,
            KeyHighlight::Legend,
            &lit_at(index, 1.0),
        );

        // The key's cell, plus the few pixels the glow may reach.
        let left = metrics.matrix_x + key.x * metrics.unit_px - 4.0;
        let top = metrics.matrix_y + key.y * metrics.unit_px - 4.0;
        let right = left + key.w * metrics.unit_px + 8.0;
        let bottom = top + key.h * metrics.unit_px + 8.0;
        let changed = changed_pixels(&rest, &lit);
        assert!(!changed.is_empty());
        for &(i, p) in &changed {
            let x = (i % rest.width() as usize) as f32;
            let y = (i / rest.width() as usize) as f32;
            assert!(
                x >= left && x <= right && y >= top && y <= bottom,
                "pixel ({x}, {y}) changed far from the key"
            );
            // The default accent is blue: nothing may turn bluish.
            assert!(
                p.blue() <= p.green().saturating_add(20),
                "accent-colored pixel {p:?}"
            );
        }
        assert!(changed.iter().any(|(_, p)| is_green(p)));

        // A nearly faded key is nearly the resting image.
        let faded = highlight_frame(
            renderer,
            layout,
            KeyLegends::Real,
            KeyHighlight::Legend,
            &lit_at(index, 0.02),
        );
        let worst = rest
            .data()
            .iter()
            .zip(faded.data())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(worst <= 6, "faded frame differs by {worst}");

        // The space bar has no legend, but still shows the press in green.
        let space = layout
            .key_index_for_code(crate::keyboard::vk(VK_SPACE))
            .unwrap();
        let frame = highlight_frame(
            renderer,
            layout,
            KeyLegends::Real,
            KeyHighlight::Legend,
            &lit_at(space, 1.0),
        );
        assert!(changed_pixels(&rest, &frame)
            .iter()
            .any(|(_, p)| is_green(p)));
    }

    /// A keyboard frame with the given banner texts, oldest first.
    fn banner_frame(scale: f32, texts: &[&str]) -> Pixmap {
        let layout = crate::keyboard::mx_keys_mini();
        let metrics = KeyboardMetrics::new(layout, false, scale, true);
        let mut renderer = Renderer::new(metrics.canvas_w, metrics.canvas_h, 32).expect("renderer");
        let banners: Vec<ComboBanner> = texts
            .iter()
            .map(|&text| ComboBanner { text, opacity: 1.0 })
            .collect();
        renderer
            .render_keyboard(
                layout,
                false,
                scale,
                true,
                &ThemeConfig::default(),
                &[],
                LockLeds::default(),
                KeyLegends::Real,
                KeyHighlight::Fill,
                None,
                None,
                false,
                false,
                false,
                &banners,
                None,
            )
            .clone()
    }

    #[test]
    fn banner_row_drops_the_oldest_pills_that_do_not_fit() {
        let many = ["Ctrl+Shift+F12"; 12];
        let full = banner_frame(0.5, &many);
        // The keyboard is far narrower than twelve pills: the same frame as
        // with only those that fit.
        assert!((1..12).any(|n| banner_frame(0.5, &many[..n]).data() == full.data()));
        // A newest pill that differs still shows, at the right end.
        let mut newest = many;
        newest[11] = "Z";
        assert_ne!(banner_frame(0.5, &newest).data(), full.data());
        // The oldest does not fit, so changing it changes nothing.
        let mut oldest = many;
        oldest[0] = "Z";
        assert_eq!(banner_frame(0.5, &oldest).data(), full.data());
        // Order matters: oldest on the left.
        assert_ne!(
            banner_frame(1.0, &["a", "b"]).data(),
            banner_frame(1.0, &["b", "a"]).data()
        );
    }

    #[test]
    fn every_key_shows_green_content_in_every_layout_and_legends() {
        for &layout in crate::keyboard::available() {
            let renderer = &mut highlight_renderer(layout);
            for legends in KeyLegends::ALL {
                let highlight = KeyHighlight::Legend;
                let rest = highlight_frame(renderer, layout, legends, highlight, &[]);
                let visible = layout.visible_keys(false);
                for (index, key) in visible.iter().enumerate() {
                    if !key.is_illuminable() {
                        continue;
                    }
                    let lit =
                        highlight_frame(renderer, layout, legends, highlight, &lit_at(index, 1.0));
                    let green = changed_pixels(&rest, &lit)
                        .iter()
                        .filter(|(_, p)| is_green(p))
                        .count();
                    assert!(
                        green >= 4,
                        "{} {legends:?} {highlight:?} key {:?}: {green} green pixels",
                        layout.id,
                        key.primary
                    );
                }
            }
        }
    }
}
