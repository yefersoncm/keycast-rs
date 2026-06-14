//! Elevated style: a raised keycap with a drop shadow and a top-lit face.
//!
//! Grounded in Keyviz's "Elevated" keycap design — the key reads as floating
//! slightly off the surface. A dark rounded shadow sits just below the face,
//! and the face itself is a subtle top→bottom gradient (lighter at the top, as
//! if lit from above) over the themed background, finished with the accent
//! border.

use super::{box_colors, lighten, KeycapCtx, Style};
use crate::overlay::renderer::Painter;

pub struct Elevated;

impl Style for Elevated {
    fn id(&self) -> &'static str {
        "elevated"
    }

    fn display_name(&self) -> &'static str {
        "Elevated"
    }

    fn paint(&self, p: &mut Painter, ctx: &KeycapCtx) {
        let (bg, border, border_w) = box_colors(ctx);

        // Soft drop shadow: same footprint, nudged down a few pixels.
        p.fill(
            ctx.x,
            ctx.y + 3.0,
            ctx.w,
            ctx.h,
            ctx.radius,
            [0, 0, 0, 140],
            0.55,
        );

        // Face: top-lit vertical gradient over the themed background.
        let top = lighten(bg, 0.20);
        p.fill_vgrad(ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, top, bg, 1.0);
        p.stroke(
            ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, border_w, border, 1.0,
        );
    }
}
