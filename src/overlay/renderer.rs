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

use std::collections::HashMap;

use anyhow::{anyhow, Context, Result};
use fontdue::{Font, FontSettings, LineMetrics, Metrics};
use tiny_skia::{
    Color, FillRule, Paint, Path, PathBuilder, Pixmap, PremultipliedColorU8, Stroke, Transform,
};

use crate::config::Anchor;

// Layout constants (in pixels). Tuned for the default font size; good enough
// until per-style theming arrives in Hito 7. The animation timing and per-keycap
// opacity/rise live with the keycap state machine in the parent module.
const PAD_X: f32 = 14.0; // horizontal padding inside a keycap
const PAD_Y: f32 = 9.0; // vertical padding inside a keycap
const GAP: f32 = 10.0; // space between adjacent keycaps
const MARGIN: f32 = 16.0; // gap from the canvas edge
const RADIUS: f32 = 10.0; // keycap corner radius

// Drag handle geometry, relative to the canvas top-left. Public so the overlay
// can hit-test the cursor against it for polling-based dragging.
pub const HANDLE_X: f32 = MARGIN;
pub const HANDLE_Y: f32 = MARGIN;
pub const HANDLE_W: f32 = 34.0;
pub const HANDLE_H: f32 = 26.0;

/// A glyph rasterized at the renderer's fixed font size.
struct Glyph {
    metrics: Metrics,
    /// Coverage mask, `metrics.width * metrics.height` bytes, top row first.
    coverage: Vec<u8>,
}

pub struct Renderer {
    pixmap: Pixmap,
    font: Font,
    font_size: f32,
    line: LineMetrics,
    /// Per-char rasterization cache. Font size is fixed, so char is a good key.
    glyphs: HashMap<char, Glyph>,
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
        })
    }

    /// Draw the given keycaps (turned into [`DrawItem`]s by the overlay's state
    /// machine) and return the resulting canvas. Items with opacity 0 are skipped
    /// by the caller; we tolerate stragglers.
    pub fn render(&mut self, items: &[DrawItem], anchor: Anchor, show_handle: bool) -> &Pixmap {
        // Always start from a fully transparent canvas.
        self.pixmap.fill(Color::TRANSPARENT);

        if !items.is_empty() {
            // Make sure every glyph we need is cached.
            for item in items {
                for ch in item.text.chars() {
                    self.ensure_glyph(ch);
                }
            }

            // Measure and lay out.
            let widths: Vec<f32> = items.iter().map(|it| self.measure(&it.text)).collect();
            let text_height = self.line.ascent - self.line.descent;
            let keycap_h = text_height + 2.0 * PAD_Y;
            let canvas_w = self.pixmap.width() as f32;
            let canvas_h = self.pixmap.height() as f32;

            let total_w: f32 = widths.iter().map(|w| w + 2.0 * PAD_X).sum::<f32>()
                + GAP * (items.len() as f32 - 1.0);

            let mut x = horizontal_start(anchor, canvas_w, total_w);
            let row_y = vertical_start(anchor, canvas_h, keycap_h);

            // Draw. Borrow the canvas, glyph cache and metrics as disjoint fields
            // so the borrow checker lets us read glyphs while mutating pixels.
            let pixmap = &mut self.pixmap;
            let glyphs = &self.glyphs;
            let ascent = self.line.ascent;

            for (item, text_w) in items.iter().zip(widths.iter()) {
                let keycap_w = text_w + 2.0 * PAD_X;
                let top = row_y - item.rise;

                // A held key is drawn brighter with an accent border; a released
                // one uses the dim resting style.
                let (bg, border_color, border_w) = if item.lit {
                    (
                        Color::from_rgba8(40, 42, 52, scale_alpha(240, item.opacity)),
                        Color::from_rgba8(96, 165, 250, scale_alpha(235, item.opacity)),
                        2.0,
                    )
                } else {
                    (
                        Color::from_rgba8(24, 24, 27, scale_alpha(230, item.opacity)),
                        Color::from_rgba8(82, 82, 90, scale_alpha(160, item.opacity)),
                        1.5,
                    )
                };
                fill_round_rect(pixmap, x, top, keycap_w, keycap_h, RADIUS, bg);
                stroke_round_rect(pixmap, x, top, keycap_w, keycap_h, RADIUS, border_w, border_color);

                // Text, vertically centered on the baseline.
                let baseline = top + PAD_Y + ascent;
                let mut pen = x + PAD_X;
                for ch in item.text.chars() {
                    if let Some(g) = glyphs.get(&ch) {
                        let gx = (pen + g.metrics.xmin as f32).round() as i32;
                        let gy = (baseline - g.metrics.ymin as f32 - g.metrics.height as f32)
                            .round() as i32;
                        composite_mask(
                            pixmap,
                            &g.coverage,
                            g.metrics.width,
                            g.metrics.height,
                            gx,
                            gy,
                            (238, 238, 242),
                            item.opacity,
                        );
                        pen += g.metrics.advance_width;
                    }
                }

                x += keycap_w + GAP;
            }
        }

        // The drag handle is always shown while dragging is enabled, so there's a
        // grab target even when no keys are visible.
        if show_handle {
            draw_handle(&mut self.pixmap);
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

/// `base` alpha (0..=255) scaled by `opacity` (0..=1).
fn scale_alpha(base: u8, opacity: f32) -> u8 {
    (base as f32 * opacity).round().clamp(0.0, 255.0) as u8
}

fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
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

/// Draw the small drag handle (a chip with a 2x3 grip of dots) at the top-left
/// of the canvas. Its opaque pixels give the user something to grab to move the
/// overlay, even when no keys are visible. Drawn with shapes only (no font).
fn draw_handle(pixmap: &mut Pixmap) {
    let (x, y, w, h) = (HANDLE_X, HANDLE_Y, HANDLE_W, HANDLE_H);
    fill_round_rect(pixmap, x, y, w, h, 6.0, Color::from_rgba8(40, 42, 52, 180));
    stroke_round_rect(pixmap, x, y, w, h, 6.0, 1.5, Color::from_rgba8(96, 165, 250, 200));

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
                pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

fn fill_round_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
    let Some(path) = round_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn stroke_round_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    color: Color,
) {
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

/// Composite a coverage mask (one byte of alpha per pixel) onto the premultiplied
/// pixmap using source-over blending, tinted `color` and scaled by `opacity`.
fn composite_mask(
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

    /// Smoke test of the full draw path: renders a representative set of keycaps
    /// (held/lit, released, fading, arrow glyph, modifier combo), asserts that
    /// something was actually drawn, and dumps a PNG to the temp dir for visual
    /// inspection (path logged; run `cargo test -- --nocapture` to see it).
    #[test]
    fn render_sample() {
        let mut renderer = Renderer::new(960, 160, 32).expect("renderer");

        let items = vec![
            DrawItem { text: "Ctrl+Shift+S".into(), opacity: 1.0, rise: 0.0, lit: true },
            DrawItem { text: "a".into(), opacity: 1.0, rise: 0.0, lit: true },
            DrawItem { text: "F5".into(), opacity: 1.0, rise: 0.0, lit: false },
            DrawItem { text: "Win+\u{2192}".into(), opacity: 1.0, rise: 0.0, lit: false },
            // Deep into the fade-out: partial opacity and a visible upward drift.
            DrawItem { text: "Enter".into(), opacity: 0.45, rise: 4.5, lit: false },
        ];

        let pixmap = renderer.render(&items, Anchor::BottomLeft, false);

        // The canvas must contain visible pixels, otherwise nothing rendered.
        let opaque = pixmap.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(opaque > 0, "render produced a fully transparent frame");

        let path = std::env::temp_dir().join("keycast_render_sample.png");
        pixmap.save_png(&path).expect("save png");
        println!("wrote sample render to {}", path.display());
    }
}
