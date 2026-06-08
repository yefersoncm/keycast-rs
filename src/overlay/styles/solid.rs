//! Solid style: a bold, flat block of the accent color, no border.
//!
//! Grounded in flat-design visualizers (Carnac, Keystro's solid chips). The
//! keycap is a single opaque accent fill; the legend flips to a dark or light
//! tone so it stays readable on top.

use super::{contrasting_text, KeycapCtx, Style};
use crate::overlay::renderer::Painter;

pub struct Solid;

impl Style for Solid {
    fn id(&self) -> &'static str {
        "solid"
    }

    fn display_name(&self) -> &'static str {
        "Solid"
    }

    fn paint(&self, p: &mut Painter, ctx: &KeycapCtx) {
        let fill = self.fill_rgba(ctx);
        p.fill(ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, fill, 1.0);
    }

    fn text_color(&self, ctx: &KeycapCtx) -> [u8; 4] {
        contrasting_text(self.fill_rgba(ctx))
    }
}

impl Solid {
    /// Opaque accent fill: the themed border (accent) color, forced fully opaque
    /// so the block reads solid. Brighter while held.
    fn fill_rgba(&self, ctx: &KeycapCtx) -> [u8; 4] {
        let accent = if ctx.lit {
            ctx.theme.lit_border
        } else {
            ctx.theme.resting_border
        };
        [accent[0], accent[1], accent[2], 255]
    }
}
