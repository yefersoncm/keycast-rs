//! Mechanical style: a realistic physical keycap with a pressed/raised state.
//!
//! Grounded in Keyviz's "Mechanical" keycap design and how a real key looks
//! from slightly above: a darker body (the key's skirt) with a lighter, top-lit
//! inset face carrying the legend, and a visible body "lip" along the bottom
//! that gives the key its height. While resting the face sits high with a tall
//! front lip (raised); while held (`lit`) the face slides down and the lip
//! shrinks, so the key looks pushed in — the "tecla con el contenido
//! presionado" look the overlay is after.

use super::{darken, lighten, KeycapCtx, Style};
use crate::overlay::renderer::Painter;

pub struct Mechanical;

impl Style for Mechanical {
    fn id(&self) -> &'static str {
        "mechanical"
    }

    fn display_name(&self) -> &'static str {
        "Mechanical"
    }

    fn paint(&self, p: &mut Painter, ctx: &KeycapCtx) {
        let face = if ctx.lit {
            ctx.theme.lit_bg
        } else {
            ctx.theme.resting_bg
        };

        // Body / skirt: a clearly darker slab filling the whole cell.
        let body = darken(face, 0.55);
        p.fill(ctx.x, ctx.y, ctx.w, ctx.h, ctx.radius, body, 1.0);

        // Top face. Inset on the sides; the top drops by `press` when held and a
        // `lip` of body is left along the bottom (the front edge of the key).
        let side = 3.0;
        let top_in = 3.0;
        let press = if ctx.lit { 2.5 } else { 0.0 };
        let lip = if ctx.lit { 4.0 } else { 7.0 };
        let fx = ctx.x + side;
        let fw = ctx.w - 2.0 * side;
        let fy = ctx.y + top_in + press;
        let face_bottom = ctx.y + ctx.h - lip;
        let fh = (face_bottom - fy).max(2.0);
        let fr = (ctx.radius - side).max(2.0);

        // Top-lit gradient: a raised key catches more light up top than a
        // pressed one, which reads flatter.
        let g_top = lighten(face, if ctx.lit { 0.08 } else { 0.28 });
        let g_bottom = if ctx.lit { face } else { lighten(face, 0.08) };
        p.fill_vgrad(fx, fy, fw, fh, fr, g_top, g_bottom, 1.0);

        // Accent rim on the face while the key is held.
        if ctx.lit {
            p.stroke(fx, fy, fw, fh, fr, 1.5, ctx.theme.lit_border, 1.0);
        }
    }
}
