//! Lighting around the keys of the on-screen keyboard ([`RgbEffect`]).
//!
//! The light comes from under the keycaps: it shows in the gaps between them
//! and fades softly over the chassis, never on a keycap. Where it can show,
//! and how strongly, only depends on the layout and the scale, so it is
//! computed once ([`GlowMask`], cached with the resting keyboard); each frame
//! only tints those pixels.
//!
//! Tinting blends a pixel towards the light color scaled by the pixel's own
//! alpha, so the premultiplied frame stays valid, its alpha never changes and
//! nothing shows outside what was already drawn.

use tiny_skia::Pixmap;

use crate::config::RgbEffect;
use crate::keyboard::{KeyStyle, KeyboardLayout, ISO_ENTER_NOTCH};

use super::keyboard_renderer::{KeyboardMetrics, CHASSIS_RADIUS};

/// How far the light spreads from a keycap's edge, in px at scale 1.0.
const SPREAD: f32 = 9.0;
/// Half the keycap border, which stays unlit, in px at scale 1.0.
const CAP_EDGE: f32 = 0.55;
/// Width of the chassis contour, which stays unlit, in px at scale 1.0.
const CHASSIS_EDGE: f32 = 1.6;

/// Seconds of one breathing pulse, and of one wave crossing, at speed 1.
pub const CYCLE_SECS: f64 = 4.0;
/// Lowest level of the breathing pulse.
const BREATH_FLOOR: f32 = 0.12;

/// One key press of the reactive effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ripple {
    /// Index into the layout's visible keys.
    pub key: usize,
    /// How far along its life it is, `0.0..1.0`.
    pub progress: f32,
}

/// What the lighting looks like in one frame.
#[derive(Debug, Clone, Default)]
pub struct RgbFrame {
    pub effect: RgbEffect,
    pub color: [u8; 3],
    /// `0.0..=1.0`.
    pub brightness: f32,
    /// Position within the [`CYCLE_SECS`] cycle, `0.0..1.0`.
    pub phase: f32,
    /// Live presses (reactive effect).
    pub ripples: Vec<Ripple>,
}

impl RgbFrame {
    /// Whether this frame lights anything.
    pub fn visible(&self) -> bool {
        let lit = self.effect != RgbEffect::Reactive || !self.ripples.is_empty();
        self.effect != RgbEffect::Off && level_256(self.brightness) > 0 && lit
    }
}

/// `level` in `0.0..=1.0` as a fixed-point factor `0..=256`.
fn level_256(level: f32) -> u32 {
    (level.clamp(0.0, 1.0) * 256.0).round() as u32
}

/// Where the light shows, and how strongly (`0..=255`), over the chassis.
pub(super) struct GlowMask {
    /// Top-left corner of the masked area, in canvas pixels.
    x: usize,
    y: usize,
    width: usize,
    /// `width` strengths per row.
    strength: Vec<u8>,
    /// Lit runs `(start, end)` within the rows, so unlit pixels (the keycaps)
    /// are skipped; row `i` has `spans[rows[i]..rows[i + 1]]`.
    spans: Vec<(u32, u32)>,
    rows: Vec<usize>,
}

impl GlowMask {
    pub fn build(layout: &KeyboardLayout, metrics: &KeyboardMetrics) -> Self {
        let s = metrics.scale;
        let x = metrics.chassis_x.floor().max(0.0) as usize;
        let y = metrics.chassis_y.floor().max(0.0) as usize;
        let right = (metrics.chassis_x + metrics.chassis_w).ceil() as usize;
        let bottom = (metrics.chassis_y + metrics.chassis_h).ceil() as usize;
        let width = right.min(metrics.canvas_w as usize) - x;
        let height = bottom.min(metrics.canvas_h as usize) - y;

        // Distance from each pixel to the nearest keycap, up to `reach`.
        let reach = (SPREAD + CAP_EDGE) * s + 1.0;
        let mut distance = vec![reach; width * height];
        for key in layout.visible_keys(metrics.numpad) {
            let (kx, ky, kw, kh) = metrics.key_rect(key);
            let r = metrics.key_radius(key);
            // An ISO Enter is the union of its upper and lower parts.
            let parts = match key.style {
                KeyStyle::IsoEnter => {
                    let notch = ISO_ENTER_NOTCH * metrics.unit_px;
                    let upper_h = key.h * 0.5 * metrics.unit_px - metrics.key_gap;
                    [(kx, ky, kw, upper_h), (kx + notch, ky, kw - notch, kh)]
                }
                _ => [(kx, ky, kw, kh); 2],
            };
            let span = |from: f32, len: f32, origin: usize, max: usize| {
                let a = (from - reach - origin as f32).floor().max(0.0) as usize;
                let b = (from + len + reach - origin as f32).ceil().max(0.0) as usize;
                a.min(max)..b.min(max)
            };
            for (i, part) in parts.into_iter().enumerate() {
                if i == 1 && key.style != KeyStyle::IsoEnter {
                    break;
                }
                for row in span(part.1, part.3, y, height) {
                    let py = (y + row) as f32 + 0.5;
                    for col in span(part.0, part.2, x, width) {
                        let px = (x + col) as f32 + 0.5;
                        let d = &mut distance[row * width + col];
                        *d = d.min(round_rect_distance(px, py, part, r));
                    }
                }
            }
        }

        let edge = CHASSIS_EDGE * s;
        let inner = (
            metrics.chassis_x + edge,
            metrics.chassis_y + edge,
            metrics.chassis_w - 2.0 * edge,
            metrics.chassis_h - 2.0 * edge,
        );
        let inner_r = (CHASSIS_RADIUS * s - edge).max(1.0);
        let mut strength = vec![0; width * height];
        let mut spans = Vec::new();
        let mut rows = Vec::with_capacity(height + 1);
        rows.push(0);
        for row in 0..height {
            let py = (y + row) as f32 + 0.5;
            let mut start = None;
            for col in 0..width {
                let i = row * width + col;
                let e = distance[i] - CAP_EDGE * s;
                let coverage = (e + 0.5).clamp(0.0, 1.0);
                let falloff = (1.0 - e.max(0.0) / (SPREAD * s)).max(0.0);
                let mut t = coverage * falloff * falloff.sqrt();
                if t > 0.0 {
                    let px = (x + col) as f32 + 0.5;
                    t *= (0.5 - round_rect_distance(px, py, inner, inner_r)).clamp(0.0, 1.0);
                }
                strength[i] = (t * 255.0).round() as u8;
                match (strength[i] > 0, start) {
                    (true, None) => start = Some(col),
                    (false, Some(from)) => {
                        spans.push((from as u32, col as u32));
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(from) = start {
                spans.push((from as u32, width as u32));
            }
            rows.push(spans.len());
        }

        Self {
            x,
            y,
            width,
            strength,
            spans,
            rows,
        }
    }

    /// Call `paint(x, y, strength, pixels)` for every lit run of rows
    /// `rows` within the columns `columns` (mask coordinates): `x`, `y` are
    /// the run's first pixel, `pixels` its RGBA bytes.
    fn for_runs(
        &self,
        pixmap: &mut Pixmap,
        columns: (usize, usize),
        rows: (usize, usize),
        mut paint: impl FnMut(usize, usize, &[u8], &mut [u8]),
    ) {
        let canvas_w = pixmap.width() as usize;
        let data = pixmap.data_mut();
        let height = self.rows.len() - 1;
        for row in rows.0..rows.1.min(height) {
            for &(start, end) in &self.spans[self.rows[row]..self.rows[row + 1]] {
                let start = (start as usize).max(columns.0);
                let end = (end as usize).min(columns.1);
                if start >= end {
                    continue;
                }
                let strength = &self.strength[row * self.width + start..row * self.width + end];
                let at = ((self.y + row) * canvas_w + self.x + start) * 4;
                let Some(pixels) = data.get_mut(at..at + (end - start) * 4) else {
                    continue;
                };
                paint(start, row, strength, pixels);
            }
        }
    }

    /// Light everything with one color per column, slanted by half a column
    /// per row: the pixel at `(col, row)` takes `colors[col + row / 2]`.
    fn tint_all(&self, pixmap: &mut Pixmap, level: u32, colors: impl Fn(usize) -> [u8; 3]) {
        let height = self.rows.len() - 1;
        let line: Vec<[u8; 3]> = (0..self.width + height / 2 + 1).map(colors).collect();
        self.for_runs(
            pixmap,
            (0, self.width),
            (0, height),
            |col, row, strength, pixels| {
                let colors = &line[col + row / 2..];
                for ((px, &t), &color) in pixels
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(strength)
                    .zip(colors)
                {
                    tint(px, color, (u32::from(t) * level) >> 8);
                }
            },
        );
    }
}

/// Signed distance from `(px, py)` to the rounded rectangle `(x, y, w, h)`
/// with corner radius `r` (negative inside).
fn round_rect_distance(px: f32, py: f32, (x, y, w, h): (f32, f32, f32, f32), r: f32) -> f32 {
    let r = r.min(w * 0.5).min(h * 0.5);
    let qx = (px - (x + w * 0.5)).abs() - (w * 0.5 - r);
    let qy = (py - (y + h * 0.5)).abs() - (h * 0.5 - r);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    outside + qx.max(qy).min(0.0) - r
}

/// `v / 255`, rounded, for `v` up to 255 * 255.
fn div_255(v: u32) -> u32 {
    let v = v + 128;
    (v + (v >> 8)) >> 8
}

/// Blend the premultiplied pixel `px` towards `color` by `t / 255`, keeping
/// its alpha.
#[inline]
fn tint(px: &mut [u8], color: [u8; 3], t: u32) {
    let alpha = u32::from(px[3]);
    for (channel, light) in px[..3].iter_mut().zip(color) {
        let target = div_255(u32::from(light) * alpha);
        *channel = div_255(u32::from(*channel) * (255 - t) + target * t) as u8;
    }
}

/// Paint the lighting of `frame` over the resting keyboard.
pub(super) fn paint(
    pixmap: &mut Pixmap,
    mask: &GlowMask,
    layout: &KeyboardLayout,
    metrics: &KeyboardMetrics,
    frame: &RgbFrame,
) {
    if !frame.visible() {
        return;
    }
    match frame.effect {
        RgbEffect::Off => {}
        RgbEffect::Static => paint_static(pixmap, mask, frame),
        RgbEffect::Breathing => paint_breathing(pixmap, mask, frame),
        RgbEffect::Wave => paint_wave(pixmap, mask, frame),
        RgbEffect::Reactive => paint_reactive(pixmap, mask, layout, metrics, frame),
    }
}

fn paint_static(pixmap: &mut Pixmap, mask: &GlowMask, frame: &RgbFrame) {
    mask.tint_all(pixmap, level_256(frame.brightness), |_| frame.color);
}

fn paint_breathing(pixmap: &mut Pixmap, mask: &GlowMask, frame: &RgbFrame) {
    let pulse = 0.5 - 0.5 * (frame.phase * std::f32::consts::TAU).cos();
    let level = frame.brightness * (BREATH_FLOOR + (1.0 - BREATH_FLOOR) * pulse);
    mask.tint_all(pixmap, level_256(level), |_| frame.color);
}

/// One whole rainbow across the board, travelling to the right.
fn paint_wave(pixmap: &mut Pixmap, mask: &GlowMask, frame: &RgbFrame) {
    let length = mask.width.max(1) as f32;
    mask.tint_all(pixmap, level_256(frame.brightness), |i| {
        hue_rgb(i as f32 / length - frame.phase)
    });
}

/// Each press lights the surroundings of its key; the lit area grows to the
/// neighbors while it fades.
fn paint_reactive(
    pixmap: &mut Pixmap,
    mask: &GlowMask,
    layout: &KeyboardLayout,
    metrics: &KeyboardMetrics,
    frame: &RgbFrame,
) {
    let keys = layout.visible_keys(metrics.numpad);
    let unit = metrics.unit_px;
    for ripple in &frame.ripples {
        let Some(key) = keys.get(ripple.key) else {
            continue;
        };
        let age = ripple.progress.clamp(0.0, 1.0);
        let left = 1.0 - age;
        // A short flash reads dimmer than a steady light: push it up.
        let level = level_256(frame.brightness.max(0.0).sqrt() * left);
        if level == 0 {
            continue;
        }
        // Eases out: fast at first.
        let radius = unit * (1.15 + 1.75 * (1.0 - left * left));
        let (x, y, w, h) = metrics.key_rect(key);
        // The light starts from the whole key, not just its center, so wide
        // keys (the space bar) light end to end.
        let (cx, cy) = (x + w * 0.5 - mask.x as f32, y + h * 0.5 - mask.y as f32);
        let half_w = ((w - unit) * 0.5).max(0.0);
        let half_h = ((h - unit) * 0.5).max(0.0);
        let bound = |v: f32| v.max(0.0) as usize;
        let columns = (
            bound(cx - half_w - radius),
            bound((cx + half_w + radius).ceil()),
        );
        let rows = (
            bound(cy - half_h - radius),
            bound((cy + half_h + radius).ceil()),
        );
        let inv_r2 = 1.0 / (radius * radius);
        mask.for_runs(pixmap, columns, rows, |col, row, strength, pixels| {
            let dy = ((row as f32 + 0.5 - cy).abs() - half_h).max(0.0);
            for (i, (px, &t)) in pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(strength)
                .enumerate()
            {
                let dx = (((col + i) as f32 + 0.5 - cx).abs() - half_w).max(0.0);
                let near = 1.0 - (dx * dx + dy * dy) * inv_r2;
                if near > 0.0 {
                    // Full strength over the inner part, soft towards the rim.
                    let k = ((near * 1.8).min(1.0) * level as f32) as u32;
                    tint(px, frame.color, (u32::from(t) * k) >> 8);
                }
            }
        });
    }
}

/// The fully saturated color of `hue` (in turns, any value).
fn hue_rgb(hue: f32) -> [u8; 3] {
    let h = hue.rem_euclid(1.0) * 6.0;
    let channel = |offset: f32| {
        let k = (offset + h) % 6.0;
        let v = 1.0 - k.min(4.0 - k).clamp(0.0, 1.0);
        (v * 255.0).round() as u8
    };
    [channel(5.0), channel(3.0), channel(1.0)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{KeyHighlight, KeyLegends, ThemeConfig};
    use crate::overlay::keyboard_renderer::LockLeds;
    use crate::overlay::renderer::Renderer;

    fn frame(effect: RgbEffect) -> RgbFrame {
        RgbFrame {
            effect,
            color: [176, 72, 255],
            brightness: 1.0,
            phase: 0.5,
            ripples: Vec::new(),
        }
    }

    /// A resting keyboard drawn with `rgb`.
    fn render(renderer: &mut Renderer, l: &'static KeyboardLayout, m: &KeyboardMetrics) -> Pixmap {
        renderer
            .render_keyboard(
                l,
                m.numpad,
                m.scale,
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
                &[],
                None,
            )
            .clone()
    }

    fn setup(
        l: &'static KeyboardLayout,
        numpad: bool,
        scale: f32,
    ) -> (Renderer, KeyboardMetrics, Pixmap) {
        let m = KeyboardMetrics::new(l, numpad, scale, true);
        let mut renderer = Renderer::new(m.canvas_w, m.canvas_h, 32).expect("renderer");
        let off = render(&mut renderer, l, &m);
        (renderer, m, off)
    }

    fn with(
        renderer: &mut Renderer,
        l: &'static KeyboardLayout,
        m: &KeyboardMetrics,
        rgb: RgbFrame,
    ) -> Pixmap {
        renderer.rgb = rgb;
        render(renderer, l, m)
    }

    /// `(x, y)` of every pixel that differs.
    fn changed(a: &Pixmap, b: &Pixmap) -> Vec<(usize, usize)> {
        let w = a.width() as usize;
        a.pixels()
            .iter()
            .zip(b.pixels())
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| (i % w, i / w))
            .collect()
    }

    #[test]
    fn light_stays_around_the_keys_and_inside_the_chassis_on_every_layout() {
        for &l in crate::keyboard::available() {
            for numpad in [false, true] {
                for scale in [0.5, 1.0, 4.0] {
                    let (mut renderer, m, off) = setup(l, numpad, scale);
                    let on = with(&mut renderer, l, &m, frame(RgbEffect::Static));
                    let lit = changed(&off, &on);
                    assert!(!lit.is_empty(), "{} {scale}", l.id);
                    for (a, b) in off.pixels().iter().zip(on.pixels()) {
                        assert_eq!(a.alpha(), b.alpha());
                        assert!(b.red().max(b.green()).max(b.blue()) <= b.alpha());
                    }
                    for &(x, y) in &lit {
                        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                        assert!(x > m.chassis_x && x < m.chassis_x + m.chassis_w);
                        assert!(y > m.chassis_y && y < m.chassis_y + m.chassis_h);
                    }
                    // Keycaps stay as they are, up to their borders.
                    for key in l.visible_keys(m.numpad) {
                        let (kx, ky, kw, mut kh) = m.key_rect(key);
                        if key.style == KeyStyle::IsoEnter {
                            kh = key.h * 0.5 * m.unit_px - m.key_gap;
                        }
                        let inset = 2.0 * scale + 1.0;
                        assert!(
                            !lit.iter().any(|&(x, y)| {
                                let (x, y) = (x as f32, y as f32);
                                x > kx + inset
                                    && x < kx + kw - inset - 1.0
                                    && y > ky + inset
                                    && y < ky + kh - inset - 1.0
                            }),
                            "{} {scale}: light on a keycap",
                            l.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn off_and_zero_brightness_leave_the_keyboard_as_it_is() {
        let l = crate::keyboard::mx_keys_mini();
        let (mut renderer, m, off) = setup(l, false, 1.0);
        let dark = RgbFrame {
            brightness: 0.0,
            ..frame(RgbEffect::Wave)
        };
        for rgb in [
            frame(RgbEffect::Static),
            frame(RgbEffect::Off),
            dark,
            frame(RgbEffect::Reactive),
        ] {
            let lit = rgb.visible();
            assert_eq!(with(&mut renderer, l, &m, rgb) != off, lit);
        }
    }

    #[test]
    fn wave_and_breathing_change_with_time_and_static_does_not() {
        let l = crate::keyboard::mx_keys_mini();
        let (mut renderer, m, _) = setup(l, false, 1.0);
        for (effect, moves) in [
            (RgbEffect::Static, false),
            (RgbEffect::Breathing, true),
            (RgbEffect::Wave, true),
        ] {
            let mut at = |phase| {
                let rgb = RgbFrame {
                    phase,
                    ..frame(effect)
                };
                with(&mut renderer, l, &m, rgb)
            };
            assert_eq!(at(0.1) != at(0.4), moves, "{effect:?}");
        }
    }

    #[test]
    fn reactive_light_starts_at_the_pressed_key_and_spreads() {
        let l = crate::keyboard::mx_keys_mini();
        let (mut renderer, m, off) = setup(l, false, 1.0);
        let index = l
            .key_index_for_code(crate::keyboard::vk(u16::from(b'G')))
            .unwrap();
        let (x, y, w, h) = m.key_rect(&l.visible_keys(false)[index]);
        let (cx, cy) = (x + w * 0.5, y + h * 0.5);
        let mut reach = |progress| {
            let mut rgb = frame(RgbEffect::Reactive);
            rgb.ripples.push(Ripple {
                key: index,
                progress,
            });
            let lit = changed(&off, &with(&mut renderer, l, &m, rgb));
            lit.iter()
                .map(|&(x, y)| (x as f32 - cx).hypot(y as f32 - cy))
                .fold(0.0, f32::max)
        };
        let (start, later) = (reach(0.0), reach(0.5));
        assert!(start > 0.0 && start <= 1.2 * m.unit_px, "{start}");
        assert!(later > start + 0.5 * m.unit_px, "{later}");
        assert_eq!(reach(1.0), 0.0);
    }
}
