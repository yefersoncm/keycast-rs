//! Minimal style: plain text on a semi-transparent rounded background, no border.

use super::{box_colors, KeycapCtx, Style};
use crate::overlay::renderer::Painter;

pub struct Minimal;

impl Style for Minimal {
    fn id(&self) -> &'static str {
        "minimal"
    }

    fn display_name(&self) -> &'static str {
        "Minimal"
    }

    /// A single lighter fill, no border, so the text is the focus.
    fn paint(&self, p: &mut Painter, ctx: &KeycapCtx) {
        let (bg, _border, _bw) = box_colors(ctx);
        p.fill(ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, bg, 0.55);
    }
}
