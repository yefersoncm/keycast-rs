//! Outline style: just an accent border and the text — almost no fill.
//!
//! Grounded in KeyCastr's lightweight "Svelte" visualizer and the ghost/outline
//! button pattern. A faint fill is kept so the legend stays legible over busy
//! screen content, but the keycap reads as an outline.

use super::{box_colors, KeycapCtx, Style};
use crate::overlay::renderer::Painter;

pub struct Outline;

impl Style for Outline {
    fn id(&self) -> &'static str {
        "outline"
    }

    fn display_name(&self) -> &'static str {
        "Outline"
    }

    fn paint(&self, p: &mut Painter, ctx: &KeycapCtx) {
        let (bg, border, border_w) = box_colors(ctx);
        // Just enough fill for contrast behind the text.
        p.fill(ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, bg, 0.18);
        p.stroke(
            ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, border_w, border, 1.0,
        );
    }
}
