//! Shared visual identity for KeyCast.
//!
//! The tray icon and the settings window's title/taskbar icon are both
//! generated here so the user sees a single, consistent symbol everywhere.
//! Proportions are size-relative, so the same look scales from a 32px tray
//! glyph up to a 256px taskbar icon without re-tuning.

use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// Render the KeyCast icon as a `size`x`size` pixmap. Returns `None` if the
/// allocation fails (effectively only when `size == 0`).
///
/// Design: a dark rounded keycap body with a bold white "K" centered on it.
/// The letter is what makes the icon readable at taskbar size (16-24px);
/// without it the icon reads as a generic blue/dark square.
pub fn render(size: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(size, size)?;
    pm.fill(Color::TRANSPARENT);

    let s = size as f32;
    // Keycap body: inset ~9% all around, generous corner radius.
    fill_round_rect(
        &mut pm,
        0.094 * s,
        0.094 * s,
        s - 2.0 * 0.094 * s,
        s - 2.0 * 0.094 * s,
        0.219 * s,
        rgb(40, 42, 52),
    );
    // Thin accent strip across the top so a glance still reads as "key" and
    // we keep the KeyCast blue in the silhouette.
    fill_round_rect(
        &mut pm,
        0.220 * s,
        0.190 * s,
        s - 2.0 * 0.220 * s,
        0.075 * s,
        0.030 * s,
        rgb(96, 165, 250),
    );

    // Bold white "K" centered on the body. Stroke ends are rounded so the
    // shape survives subpixel scaling on small taskbar sizes.
    stroke_letter_k(&mut pm, s);

    Some(pm)
}

/// Draw the "K" with three rounded strokes (one vertical bar, two diagonals
/// meeting at its midpoint). Sized relative to the icon canvas.
fn stroke_letter_k(pm: &mut Pixmap, s: f32) {
    // Bounding box of the letter inside the keycap body.
    let left = 0.30 * s;
    let right = 0.72 * s;
    let top = 0.32 * s;
    let bottom = 0.78 * s;
    let mid_y = (top + bottom) * 0.5;
    let thickness = 0.13 * s;

    let mut paint = Paint::default();
    paint.set_color(rgb(245, 246, 250));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: thickness,
        line_cap: LineCap::Round,
        ..Default::default()
    };

    // Vertical bar.
    if let Some(p) = line_path(left, top, left, bottom) {
        pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
    }
    // Upper diagonal (apex to top-right).
    if let Some(p) = line_path(left, mid_y, right, top) {
        pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
    }
    // Lower diagonal (apex to bottom-right).
    if let Some(p) = line_path(left, mid_y, right, bottom) {
        pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
    }
}

fn line_path(x1: f32, y1: f32, x2: f32, y2: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    pb.finish()
}

/// Return the icon as a straight (non-premultiplied) RGBA8 buffer plus its
/// dimensions. Both eframe (`egui::IconData`) and tray-icon (`Icon::from_rgba`)
/// expect this layout.
pub fn rgba(size: u32) -> Option<(Vec<u8>, u32, u32)> {
    let pm = render(size)?;
    let rgba: Vec<u8> = pm
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Some((rgba, size, size))
}

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn fill_round_rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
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
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        pm.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dumps the icon at 32px (tray) and 256px (taskbar) into the temp dir so
    /// the design can be eyeballed without launching the app. Run with
    /// `cargo test ui::icon::tests::dump_icons -- --nocapture`.
    #[test]
    fn dump_icons() {
        for size in [32, 64, 128, 256] {
            let pm = render(size).expect("render");
            let path = std::env::temp_dir().join(format!("keycast_icon_{size}.png"));
            pm.save_png(&path).expect("save png");
            println!("wrote {}", path.display());
        }
    }

    /// Generates the multi-resolution `assets/keycast.ico` that `build.rs` embeds
    /// into keycast.exe, from the *same* vector icon used for the tray/taskbar so
    /// the Explorer/Task-Manager icon matches the in-app one. The .ico is committed
    /// so a fresh clone builds with the icon; this test only needs re-running when
    /// the icon design changes. Run explicitly:
    /// `cargo test ui::icon::tests::dump_ico -- --ignored --nocapture`
    #[test]
    #[ignore = "writes assets/keycast.ico into the repo; run on demand to regenerate"]
    fn dump_ico() {
        let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
        for size in [16u32, 24, 32, 48, 64, 128, 256] {
            let (data, w, h) = rgba(size).expect("render");
            let image = ico::IconImage::from_rgba_data(w, h, data);
            dir.add_entry(ico::IconDirEntry::encode(&image).expect("encode ico entry"));
        }
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/keycast.ico");
        std::fs::create_dir_all(out.parent().unwrap()).expect("create assets dir");
        let file = std::fs::File::create(&out).expect("create keycast.ico");
        dir.write(file).expect("write keycast.ico");
        println!("wrote {}", out.display());
    }
}
