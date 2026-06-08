//! Pill style: fully-rounded pill-shaped label.

use super::{box_colors, KeycapCtx, Style};
use crate::overlay::renderer::Painter;

pub struct Pill;

impl Style for Pill {
    fn id(&self) -> &'static str {
        "pill"
    }

    fn display_name(&self) -> &'static str {
        "Pill"
    }

    /// Same themed box as Keycap, but the radius is half the height so the short
    /// ends are perfect semicircles.
    fn paint(&self, p: &mut Painter, ctx: &KeycapCtx) {
        let r = ctx.h / 2.0;
        let (bg, border, bw) = box_colors(ctx);
        p.fill(ctx.x, ctx.y, ctx.w, ctx.h, r, bg, 1.0);
        p.stroke(ctx.x, ctx.y, ctx.w, ctx.h, r, bw, border, 1.0);
    }
}
