//! A small SVG subset for keycap faces traced from the keyboard photo.
//!
//! The top-row legends of the MX Keys Mini (Esc, F1–F12, Ins, Del) are drawn
//! from SVG files in `assets/keyboard/`, each covering one whole keycap in a
//! `0 0 130 100` view box. Only what those files use is supported:
//!
//! - elements `path`, `circle`, `ellipse`, `rect`, `line`, `polyline`,
//!   `polygon` and `text` (no groups, transforms, styles or gradients);
//! - path commands `M L H V C S Q T A Z`, absolute and relative;
//! - `fill` / `stroke` as `none`, `currentColor` (the theme's legend color) or
//!   `#rgb` / `#rrggbb`, plus `stroke-width`, `stroke-linecap`,
//!   `stroke-linejoin`, `fill-rule` and `opacity`;
//! - `text` with `x`, `y` (baseline), `font-size` and `text-anchor`, drawn
//!   with KeyCast's own font;
//! - on the root, `data-dx`: a horizontal offset for the whole face;
//! - an element with `id="led"`: its position is where an indicator LED glows;
//! - elements with `class="indicator"`: they glow green themselves while the
//!   key's indicator is on (the fn lock padlock on esc).

use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Point,
    RadialGradient, Rect, SpreadMode, Stroke, Transform,
};

use crate::keyboard::TextAlign;

/// How a shape or text is painted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SvgPaint {
    None,
    /// The legend color passed at draw time.
    Current,
    Rgb([u8; 3]),
}

#[derive(Debug, Clone)]
pub struct SvgShape {
    pub path: Path,
    pub fill: SvgPaint,
    pub stroke: SvgPaint,
    pub stroke_width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub even_odd: bool,
    pub opacity: f32,
    /// Marked `class="indicator"`: lit green by [`SvgIcon::draw_indicator_lit`].
    pub indicator: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SvgText {
    pub x: f32,
    /// Baseline.
    pub y: f32,
    pub size: f32,
    pub anchor: TextAlign,
    pub text: String,
    pub fill: SvgPaint,
    pub opacity: f32,
}

/// A parsed SVG face.
#[derive(Debug, Clone)]
pub struct SvgIcon {
    pub view_w: f32,
    pub view_h: f32,
    /// Horizontal offset applied to the whole face (root `data-dx`).
    pub dx: f32,
    pub shapes: Vec<SvgShape>,
    pub texts: Vec<SvgText>,
    /// Center and radius of the `id="led"` element, in view-box units.
    pub led: Option<(f32, f32, f32)>,
}

impl SvgIcon {
    /// Transform from view-box units into a `(x, y, w, h)` key rectangle:
    /// uniform scale by height, centered horizontally.
    pub fn transform_for(&self, rect: (f32, f32, f32, f32)) -> (f32, f32, f32) {
        let (x, y, w, h) = rect;
        let k = h / self.view_h;
        let ox = x + (w - self.view_w * k) * 0.5 + self.dx * k;
        (k, ox, y)
    }

    /// The LED's center and radius in pixels for `rect`, if the face has one.
    pub fn led_in(&self, rect: (f32, f32, f32, f32)) -> Option<(f32, f32, f32)> {
        let (k, ox, oy) = self.transform_for(rect);
        self.led
            .map(|(cx, cy, r)| (ox + cx * k, oy + cy * k, r * k))
    }

    /// Text pixel size for `size` view-box units on a key `key_h` px tall.
    /// The glyph pre-cache and [`Self::draw_shapes`]'s callers both use it, so
    /// they agree on the quantized size.
    pub fn text_px(&self, size: f32, key_h: f32) -> f32 {
        size * key_h / self.view_h
    }

    /// Fill and stroke every shape into `rect` with `color` for `currentColor`.
    pub fn draw_shapes(
        &self,
        pixmap: &mut Pixmap,
        rect: (f32, f32, f32, f32),
        color: [u8; 4],
        opacity: f32,
    ) {
        self.draw_shapes_where(pixmap, rect, color, opacity, |_| true);
    }

    /// [`Self::draw_shapes`] limited to the shapes `keep` accepts.
    pub fn draw_shapes_where(
        &self,
        pixmap: &mut Pixmap,
        rect: (f32, f32, f32, f32),
        color: [u8; 4],
        opacity: f32,
        keep: impl Fn(&SvgShape) -> bool,
    ) {
        let (k, ox, oy) = self.transform_for(rect);
        let ts = Transform::from_row(k, 0.0, 0.0, k, ox, oy);
        for shape in self.shapes.iter().filter(|s| keep(s)) {
            let alpha = opacity * shape.opacity;
            let fill = resolve(shape.fill, color, alpha);
            let stroke = resolve(shape.stroke, color, alpha);
            paint_shape(pixmap, shape, ts, k, fill, stroke);
        }
    }

    /// Light the shapes marked `class="indicator"` in `rect`, over the face
    /// [`Self::draw_shapes`] drew: a soft green glow behind them, then the
    /// shapes themselves in green, like the Caps Lock LED.
    pub fn draw_indicator_lit(&self, pixmap: &mut Pixmap, rect: (f32, f32, f32, f32)) {
        let lit: Vec<&SvgShape> = self.shapes.iter().filter(|s| s.indicator).collect();
        let Some((l, t, r, b)) = lit
            .iter()
            .map(|s| {
                let b = s.path.bounds();
                (b.left(), b.top(), b.right(), b.bottom())
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        else {
            return;
        };
        let (k, ox, oy) = self.transform_for(rect);
        let ts = Transform::from_row(k, 0.0, 0.0, k, ox, oy);
        let center = Point::from_xy(ox + (l + r) * 0.5 * k, oy + (t + b) * 0.5 * k);
        let radius = (r - l).max(b - t) * k * 0.95;
        let glow = |a: u8| Color::from_rgba8(60, 230, 110, a);
        if let (Some(shader), Some(disc)) = (
            RadialGradient::new(
                center,
                center,
                radius,
                vec![
                    GradientStop::new(0.0, glow(110)),
                    GradientStop::new(0.55, glow(45)),
                    GradientStop::new(1.0, glow(0)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            ),
            PathBuilder::from_circle(center.x, center.y, radius),
        ) {
            let paint = Paint {
                shader,
                anti_alias: true,
                ..Default::default()
            };
            pixmap.fill_path(
                &disc,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        let green = Color::from_rgba8(110, 255, 150, 255);
        for shape in lit {
            let fill = (shape.fill != SvgPaint::None).then_some(green);
            let stroke = (shape.stroke != SvgPaint::None).then_some(green);
            paint_shape(pixmap, shape, ts, k, fill, stroke);
        }
    }

    /// Each text with its pixel anchor `(x, baseline_y)`, pixel size, alignment
    /// and resolved color, for drawing with the glyph cache.
    pub fn texts_in(
        &self,
        rect: (f32, f32, f32, f32),
    ) -> impl Iterator<Item = (&SvgText, f32, f32, f32)> + '_ {
        let (k, ox, oy) = self.transform_for(rect);
        let key_h = rect.3;
        self.texts
            .iter()
            .map(move |t| (t, ox + t.x * k, oy + t.y * k, self.text_px(t.size, key_h)))
    }
}

/// Fill and stroke one shape (`ts` maps view-box units to pixels, `k` px per
/// unit) with the given colors, `None` meaning no paint.
fn paint_shape(
    pixmap: &mut Pixmap,
    shape: &SvgShape,
    ts: Transform,
    k: f32,
    fill: Option<Color>,
    stroke: Option<Color>,
) {
    if let Some(c) = fill {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(c);
        let rule = if shape.even_odd {
            FillRule::EvenOdd
        } else {
            FillRule::Winding
        };
        pixmap.fill_path(&shape.path, &paint, rule, ts, None);
    }
    if let Some(c) = stroke {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(c);
        // Never thinner than ~0.85 px on screen.
        let width = shape.stroke_width.max(0.85 / k);
        let stroke = Stroke {
            width,
            line_cap: shape.cap,
            line_join: shape.join,
            ..Default::default()
        };
        pixmap.stroke_path(&shape.path, &paint, &stroke, ts, None);
    }
}

/// The color to paint with, or `None` for no paint.
fn resolve(p: SvgPaint, current: [u8; 4], opacity: f32) -> Option<Color> {
    let (rgb, a) = match p {
        SvgPaint::None => return None,
        SvgPaint::Current => ([current[0], current[1], current[2]], current[3]),
        SvgPaint::Rgb(rgb) => (rgb, 255),
    };
    let alpha = (f32::from(a) / 255.0 * opacity).clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return None;
    }
    Some(Color::from_rgba8(
        rgb[0],
        rgb[1],
        rgb[2],
        (alpha * 255.0).round() as u8,
    ))
}

/// Resolved paint for text (the `SvgText::fill` plus opacity).
pub fn text_rgba(t: &SvgText, current: [u8; 4]) -> Option<[u8; 4]> {
    match t.fill {
        SvgPaint::None => None,
        SvgPaint::Current => Some([
            current[0],
            current[1],
            current[2],
            (f32::from(current[3]) * t.opacity).round() as u8,
        ]),
        SvgPaint::Rgb([r, g, b]) => Some([r, g, b, (255.0 * t.opacity).round() as u8]),
    }
}

// ── Parsing ────────────────────────────────────────────────────────────────

/// One XML start tag: name and attributes, plus the text up to its end tag
/// (only kept for `text`).
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>,
    content: Option<&'a str>,
}

impl<'a> Tag<'a> {
    fn get(&self, name: &str) -> Option<&'a str> {
        self.attrs.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    fn num(&self, name: &str) -> Result<f32, String> {
        match self.get(name) {
            None => Ok(0.0),
            Some(v) => v
                .trim()
                .parse()
                .map_err(|_| format!("<{}> {name}=\"{v}\" is not a number", self.name)),
        }
    }
}

fn tags(src: &str) -> Result<Vec<Tag<'_>>, String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        if let Some(r) = rest.strip_prefix("<!--") {
            let end = r.find("-->").ok_or("unclosed comment")?;
            rest = &r[end + 3..];
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") || rest.starts_with("</") {
            let end = rest.find('>').ok_or("unclosed tag")?;
            rest = &rest[end + 1..];
            continue;
        }
        let end = find_tag_end(rest).ok_or("unclosed tag")?;
        let inner = &rest[1..end];
        let self_closing = inner.ends_with('/');
        let inner = inner.trim_end_matches('/');
        let name_end = inner
            .find(|c: char| c.is_whitespace())
            .unwrap_or(inner.len());
        let name = &inner[..name_end];
        let attrs = parse_attrs(&inner[name_end..])?;
        rest = &rest[end + 1..];
        let mut content = None;
        if !self_closing && name == "text" {
            let close = rest.find("</text>").ok_or("unclosed <text>")?;
            content = Some(&rest[..close]);
            rest = &rest[close + 7..];
        }
        out.push(Tag {
            name,
            attrs,
            content,
        });
    }
    Ok(out)
}

/// Index of the `>` closing the tag that starts `s`, skipping quoted values.
fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn parse_attrs(mut s: &str) -> Result<Vec<(&str, &str)>, String> {
    let mut out = Vec::new();
    loop {
        s = s.trim_start();
        if s.is_empty() {
            return Ok(out);
        }
        let eq = s
            .find('=')
            .ok_or_else(|| format!("bad attribute near `{s}`"))?;
        let name = s[..eq].trim();
        let after = s[eq + 1..].trim_start();
        let q = after.chars().next().ok_or("missing attribute value")?;
        if q != '"' && q != '\'' {
            return Err(format!("unquoted value for {name}"));
        }
        let close = after[1..].find(q).ok_or("unclosed attribute value")?;
        out.push((name, &after[1..1 + close]));
        s = &after[close + 2..];
    }
}

fn parse_paint(v: Option<&str>, default: SvgPaint) -> Result<SvgPaint, String> {
    let Some(v) = v.map(str::trim) else {
        return Ok(default);
    };
    match v {
        "none" => Ok(SvgPaint::None),
        "currentColor" => Ok(SvgPaint::Current),
        hex if hex.starts_with('#') => {
            let h = &hex[1..];
            let digits: Vec<u8> = h
                .chars()
                .map(|c| c.to_digit(16).map(|d| d as u8))
                .collect::<Option<_>>()
                .ok_or_else(|| format!("bad color {hex}"))?;
            match digits.len() {
                3 => Ok(SvgPaint::Rgb([
                    digits[0] * 17,
                    digits[1] * 17,
                    digits[2] * 17,
                ])),
                6 => Ok(SvgPaint::Rgb([
                    digits[0] * 16 + digits[1],
                    digits[2] * 16 + digits[3],
                    digits[4] * 16 + digits[5],
                ])),
                _ => Err(format!("bad color {hex}")),
            }
        }
        "black" => Ok(SvgPaint::Rgb([0, 0, 0])),
        "white" => Ok(SvgPaint::Rgb([255, 255, 255])),
        other => Err(format!("unsupported color {other}")),
    }
}

fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Parse an SVG face. Errors name the first unsupported construct.
pub fn parse(src: &str) -> Result<SvgIcon, String> {
    let all = tags(src)?;
    let root = all
        .iter()
        .find(|t| t.name == "svg")
        .ok_or("no <svg> element")?;
    let vb: Vec<f32> = root
        .get("viewBox")
        .ok_or("missing viewBox")?
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<f32>().map_err(|_| "bad viewBox".to_string()))
        .collect::<Result<_, _>>()?;
    if vb.len() != 4 || vb[2] <= 0.0 || vb[3] <= 0.0 {
        return Err("bad viewBox".into());
    }
    let mut icon = SvgIcon {
        view_w: vb[2],
        view_h: vb[3],
        dx: root.num("data-dx")?,
        shapes: Vec::new(),
        texts: Vec::new(),
        led: None,
    };

    for tag in all.iter().filter(|t| t.name != "svg") {
        let opacity = match tag.get("opacity") {
            Some(_) => tag.num("opacity")?.clamp(0.0, 1.0),
            None => 1.0,
        };
        if tag.name == "text" {
            let anchor = match tag.get("text-anchor").unwrap_or("start") {
                "start" => TextAlign::Left,
                "middle" => TextAlign::Center,
                "end" => TextAlign::Right,
                other => return Err(format!("unsupported text-anchor {other}")),
            };
            icon.texts.push(SvgText {
                x: tag.num("x")?,
                y: tag.num("y")?,
                size: tag.num("font-size")?,
                anchor,
                text: decode_entities(tag.content.unwrap_or("").trim()),
                fill: parse_paint(tag.get("fill"), SvgPaint::Rgb([0, 0, 0]))?,
                opacity,
            });
            continue;
        }
        let path = match tag.name {
            "path" => parse_path(tag.get("d").ok_or("<path> without d")?)?,
            "circle" => PathBuilder::from_circle(tag.num("cx")?, tag.num("cy")?, tag.num("r")?)
                .ok_or("bad circle")?,
            "ellipse" => {
                let (cx, cy, rx, ry) = (
                    tag.num("cx")?,
                    tag.num("cy")?,
                    tag.num("rx")?,
                    tag.num("ry")?,
                );
                PathBuilder::from_oval(
                    Rect::from_xywh(cx - rx, cy - ry, 2.0 * rx, 2.0 * ry).ok_or("bad ellipse")?,
                )
                .ok_or("bad ellipse")?
            }
            "rect" => {
                let rx = tag.get("rx").map(|_| tag.num("rx")).transpose()?;
                let ry = tag.get("ry").map(|_| tag.num("ry")).transpose()?;
                rect_path(
                    tag.num("x")?,
                    tag.num("y")?,
                    tag.num("width")?,
                    tag.num("height")?,
                    rx.or(ry).unwrap_or(0.0),
                    ry.or(rx).unwrap_or(0.0),
                )
                .ok_or("bad rect")?
            }
            "line" => {
                let mut pb = PathBuilder::new();
                pb.move_to(tag.num("x1")?, tag.num("y1")?);
                pb.line_to(tag.num("x2")?, tag.num("y2")?);
                pb.finish().ok_or("bad line")?
            }
            "polyline" | "polygon" => {
                let nums = numbers(tag.get("points").unwrap_or(""))?;
                if nums.len() < 4 || nums.len() % 2 != 0 {
                    return Err(format!("bad <{}> points", tag.name));
                }
                let mut pb = PathBuilder::new();
                pb.move_to(nums[0], nums[1]);
                for p in nums[2..].chunks(2) {
                    pb.line_to(p[0], p[1]);
                }
                if tag.name == "polygon" {
                    pb.close();
                }
                pb.finish().ok_or("bad points")?
            }
            other => return Err(format!("unsupported element <{other}>")),
        };
        if tag.get("id") == Some("led") {
            let b = path.bounds();
            icon.led = Some((
                (b.left() + b.right()) * 0.5,
                (b.top() + b.bottom()) * 0.5,
                b.width().max(b.height()) * 0.5,
            ));
        }
        let cap = match tag.get("stroke-linecap").unwrap_or("butt") {
            "round" => LineCap::Round,
            "square" => LineCap::Square,
            _ => LineCap::Butt,
        };
        let join = match tag.get("stroke-linejoin").unwrap_or("miter") {
            "round" => LineJoin::Round,
            "bevel" => LineJoin::Bevel,
            _ => LineJoin::Miter,
        };
        let default_fill = if tag.name == "line" {
            SvgPaint::None
        } else {
            SvgPaint::Rgb([0, 0, 0])
        };
        icon.shapes.push(SvgShape {
            path,
            fill: parse_paint(tag.get("fill"), default_fill)?,
            stroke: parse_paint(tag.get("stroke"), SvgPaint::None)?,
            stroke_width: match tag.get("stroke-width") {
                Some(_) => tag.num("stroke-width")?,
                None => 1.0,
            },
            cap,
            join,
            even_odd: tag.get("fill-rule") == Some("evenodd"),
            opacity,
            indicator: tag.get("class") == Some("indicator"),
        });
    }
    Ok(icon)
}

fn rect_path(x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) -> Option<Path> {
    let rx = rx.clamp(0.0, w * 0.5);
    let ry = ry.clamp(0.0, h * 0.5);
    if rx <= 0.0 || ry <= 0.0 {
        return Some(PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?));
    }
    const K: f32 = 0.552_284_8;
    let (kx, ky) = (rx * K, ry * K);
    let mut pb = PathBuilder::new();
    pb.move_to(x + rx, y);
    pb.line_to(x + w - rx, y);
    pb.cubic_to(x + w - rx + kx, y, x + w, y + ry - ky, x + w, y + ry);
    pb.line_to(x + w, y + h - ry);
    pb.cubic_to(
        x + w,
        y + h - ry + ky,
        x + w - rx + kx,
        y + h,
        x + w - rx,
        y + h,
    );
    pb.line_to(x + rx, y + h);
    pb.cubic_to(x + rx - kx, y + h, x, y + h - ry + ky, x, y + h - ry);
    pb.line_to(x, y + ry);
    pb.cubic_to(x, y + ry - ky, x + rx - kx, y, x + rx, y);
    pb.close();
    pb.finish()
}

/// All numbers in a list such as `points` (spaces and/or commas).
fn numbers(s: &str) -> Result<Vec<f32>, String> {
    let mut sc = Scanner::new(s);
    let mut out = Vec::new();
    while sc.skip_separators() {
        out.push(sc.number()?);
    }
    Ok(out)
}

/// Tokenizer for path data.
struct Scanner<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Scanner<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            s: s.as_bytes(),
            i: 0,
        }
    }

    /// Skip whitespace and commas; whether anything is left.
    fn skip_separators(&mut self) -> bool {
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',')
        {
            self.i += 1;
        }
        self.i < self.s.len()
    }

    fn number(&mut self) -> Result<f32, String> {
        self.skip_separators();
        let start = self.i;
        let s = self.s;
        let mut i = self.i;
        if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
            i += 1;
        }
        let mut seen_dot = false;
        let mut digits = 0;
        while i < s.len() {
            match s[i] {
                b'0'..=b'9' => digits += 1,
                b'.' if !seen_dot => seen_dot = true,
                _ => break,
            }
            i += 1;
        }
        if digits > 0 && i < s.len() && (s[i] == b'e' || s[i] == b'E') {
            let mut j = i + 1;
            if j < s.len() && (s[j] == b'-' || s[j] == b'+') {
                j += 1;
            }
            if j < s.len() && s[j].is_ascii_digit() {
                i = j;
                while i < s.len() && s[i].is_ascii_digit() {
                    i += 1;
                }
            }
        }
        if digits == 0 {
            return Err(format!("expected a number at byte {start}"));
        }
        self.i = i;
        std::str::from_utf8(&s[start..i])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| format!("bad number at byte {start}"))
    }

    /// An arc flag: a single `0` or `1`, possibly not separated from what follows.
    fn flag(&mut self) -> Result<bool, String> {
        self.skip_separators();
        match self.s.get(self.i) {
            Some(b'0') => {
                self.i += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.i += 1;
                Ok(true)
            }
            _ => Err(format!("expected an arc flag at byte {}", self.i)),
        }
    }
}

/// Parse SVG path data into a tiny-skia [`Path`].
pub fn parse_path(d: &str) -> Result<Path, String> {
    let mut sc = Scanner::new(d);
    let mut pb = PathBuilder::new();
    let (mut cx, mut cy) = (0.0f32, 0.0f32); // current point
    let (mut sx, mut sy) = (0.0f32, 0.0f32); // subpath start
    let mut last_ctrl: Option<(f32, f32)> = None; // for S / T reflection
    let mut last_cmd = b' ';
    let mut cmd = b' ';

    while sc.skip_separators() {
        let c = sc.s[sc.i];
        if c.is_ascii_alphabetic() {
            cmd = c;
            sc.i += 1;
        } else if cmd == b' ' {
            return Err("path data must start with a command".into());
        } else if cmd.eq_ignore_ascii_case(&b'Z') {
            return Err("numbers after Z".into());
        }
        // After a moveto, extra coordinate pairs are implicit linetos.
        let rel = cmd.is_ascii_lowercase();
        let (bx, by) = if rel { (cx, cy) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'Z' => {
                pb.close();
                cx = sx;
                cy = sy;
                last_ctrl = None;
                last_cmd = b'Z';
                continue;
            }
            b'M' => {
                let x = bx + sc.number()?;
                let y = by + sc.number()?;
                pb.move_to(x, y);
                (cx, cy, sx, sy) = (x, y, x, y);
                last_ctrl = None;
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let x = bx + sc.number()?;
                let y = by + sc.number()?;
                pb.line_to(x, y);
                (cx, cy) = (x, y);
                last_ctrl = None;
            }
            b'H' => {
                let x = bx + sc.number()?;
                pb.line_to(x, cy);
                cx = x;
                last_ctrl = None;
            }
            b'V' => {
                let y = by + sc.number()?;
                pb.line_to(cx, y);
                cy = y;
                last_ctrl = None;
            }
            b'C' => {
                let (x1, y1) = (bx + sc.number()?, by + sc.number()?);
                let (x2, y2) = (bx + sc.number()?, by + sc.number()?);
                let (x, y) = (bx + sc.number()?, by + sc.number()?);
                pb.cubic_to(x1, y1, x2, y2, x, y);
                last_ctrl = Some((x2, y2));
                (cx, cy) = (x, y);
            }
            b'S' => {
                let (x1, y1) = match (last_ctrl, last_cmd.to_ascii_uppercase()) {
                    (Some((px, py)), b'C' | b'S') => (2.0 * cx - px, 2.0 * cy - py),
                    _ => (cx, cy),
                };
                let (x2, y2) = (bx + sc.number()?, by + sc.number()?);
                let (x, y) = (bx + sc.number()?, by + sc.number()?);
                pb.cubic_to(x1, y1, x2, y2, x, y);
                last_ctrl = Some((x2, y2));
                (cx, cy) = (x, y);
            }
            b'Q' => {
                let (x1, y1) = (bx + sc.number()?, by + sc.number()?);
                let (x, y) = (bx + sc.number()?, by + sc.number()?);
                pb.quad_to(x1, y1, x, y);
                last_ctrl = Some((x1, y1));
                (cx, cy) = (x, y);
            }
            b'T' => {
                let (x1, y1) = match (last_ctrl, last_cmd.to_ascii_uppercase()) {
                    (Some((px, py)), b'Q' | b'T') => (2.0 * cx - px, 2.0 * cy - py),
                    _ => (cx, cy),
                };
                let (x, y) = (bx + sc.number()?, by + sc.number()?);
                pb.quad_to(x1, y1, x, y);
                last_ctrl = Some((x1, y1));
                (cx, cy) = (x, y);
            }
            b'A' => {
                let rx = sc.number()?;
                let ry = sc.number()?;
                let rot = sc.number()?;
                let large = sc.flag()?;
                let sweep = sc.flag()?;
                let (x, y) = (bx + sc.number()?, by + sc.number()?);
                arc_to(&mut pb, (cx, cy), rx, ry, rot, large, sweep, (x, y));
                (cx, cy) = (x, y);
                last_ctrl = None;
            }
            other => return Err(format!("unsupported path command {}", other as char)),
        }
        // Implicit repetition: the command stays for the numbers that follow.
        last_cmd = cmd;
    }
    pb.finish().ok_or_else(|| "empty path".into())
}

/// Elliptical arc from `from` to `to` as cubic Béziers (SVG spec, F.6.5).
#[allow(clippy::too_many_arguments)]
fn arc_to(
    pb: &mut PathBuilder,
    from: (f32, f32),
    rx: f32,
    ry: f32,
    rotation_deg: f32,
    large: bool,
    sweep: bool,
    to: (f32, f32),
) {
    let (x1, y1) = from;
    let (x2, y2) = to;
    if (x1 - x2).abs() < 1e-6 && (y1 - y2).abs() < 1e-6 {
        return;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx < 1e-6 || ry < 1e-6 {
        pb.line_to(x2, y2);
        return;
    }
    let phi = rotation_deg.to_radians();
    let (sin, cos) = phi.sin_cos();
    let dx2 = (x1 - x2) * 0.5;
    let dy2 = (y1 - y2) * 0.5;
    let x1p = cos * dx2 + sin * dy2;
    let y1p = -sin * dx2 + cos * dy2;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let l = lambda.sqrt();
        rx *= l;
        ry *= l;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = if den > 0.0 {
        (num / den).max(0.0).sqrt()
    } else {
        0.0
    };
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let ccx = cos * cxp - sin * cyp + (x1 + x2) * 0.5;
    let ccy = sin * cxp + cos * cyp + (y1 + y2) * 0.5;

    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut dtheta = angle(ux, uy, vx, vy);
    let tau = std::f32::consts::TAU;
    if !sweep && dtheta > 0.0 {
        dtheta -= tau;
    } else if sweep && dtheta < 0.0 {
        dtheta += tau;
    }

    let segments = (dtheta.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let delta = dtheta / segments as f32;
    let t = 4.0 / 3.0 * (delta / 4.0).tan();
    let map = |x: f32, y: f32| {
        (
            ccx + rx * x * cos - ry * y * sin,
            ccy + rx * x * sin + ry * y * cos,
        )
    };
    let mut a = theta1;
    for _ in 0..segments {
        let b = a + delta;
        let (sa, ca) = a.sin_cos();
        let (sb, cb) = b.sin_cos();
        let c1 = map(ca - t * sa, sa + t * ca);
        let c2 = map(cb + t * sb, sb - t * cb);
        let p = map(cb, sb);
        pb.cubic_to(c1.0, c1.1, c2.0, c2.1, p.0, p.1);
        a = b;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_elements_paints_and_led() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 130 100" data-dx="-1.5">
  <!-- comment -->
  <circle id="led" cx="16.5" cy="18.7" r="4.6" fill="#1a1a1a"/>
  <rect x="10" y="10" width="20" height="10" rx="2" fill="none" stroke="currentColor" stroke-width="2.4"/>
  <line x1="0" y1="0" x2="10" y2="10" stroke="currentColor" stroke-linecap="round"/>
  <polygon points="1,1 5,1 3,4" fill="currentColor"/>
  <path d="M10 10 a5 5 0 1 1 10 0 L 20 20z" fill="currentColor" fill-rule="evenodd"/>
  <text x="113" y="85.5" font-size="16.5" text-anchor="end" fill="currentColor">F1</text>
</svg>"##;
        let icon = parse(src).expect("parses");
        assert_eq!((icon.view_w, icon.view_h, icon.dx), (130.0, 100.0, -1.5));
        assert_eq!(icon.shapes.len(), 5);
        assert_eq!(icon.texts.len(), 1);
        let t = &icon.texts[0];
        assert_eq!(
            (t.text.as_str(), t.anchor, t.size),
            ("F1", TextAlign::Right, 16.5)
        );
        let (cx, cy, r) = icon.led.expect("led");
        assert!((cx - 16.5).abs() < 0.01 && (cy - 18.7).abs() < 0.01 && (r - 4.6).abs() < 0.01);
        assert_eq!(icon.shapes[0].fill, SvgPaint::Rgb([0x1a, 0x1a, 0x1a]));
        assert_eq!(icon.shapes[1].fill, SvgPaint::None);
        assert_eq!(icon.shapes[1].stroke, SvgPaint::Current);
        assert_eq!(
            icon.shapes[2].fill,
            SvgPaint::None,
            "lines are never filled"
        );
        assert!(icon.shapes[4].even_odd);
    }

    #[test]
    fn path_numbers_without_separators() {
        // "-1-2" and ".5.5" are two numbers each; arc flags may be glued.
        let p = parse_path("M0 0l-1-2h.5.5v1e1a1 1 0 011 1z").expect("parses");
        let b = p.bounds();
        assert!(b.bottom() >= 8.0, "v1e1 moved down by 10: {b:?}");
    }

    #[test]
    fn arc_reaches_its_end_point() {
        let p = parse_path("M0 0 A10 10 0 0 1 20 0").expect("parses");
        let b = p.bounds();
        assert!((b.right() - 20.0).abs() < 0.01, "{b:?}");
        // Sweep 1 from (0,0) to (20,0) with r 10 is the upper half (y < 0).
        assert!((b.top() + 10.0).abs() < 0.05, "{b:?}");
    }

    #[test]
    fn rejects_unsupported_constructs() {
        assert!(parse(r#"<svg viewBox="0 0 10 10"><g/></svg>"#).is_err());
        assert!(parse(r#"<svg viewBox="0 0 10 10"><path d="M0 0 X1 1"/></svg>"#).is_err());
        assert!(parse(r#"<svg><path d="M0 0 L1 1"/></svg>"#).is_err());
        assert!(parse_path("M0 0 L1 1 Z 5 5").is_err(), "numbers after Z");
    }

    #[test]
    fn bundled_faces_parse() {
        for (name, src) in crate::overlay::keyboard_renderer::top_row_face_sources() {
            let icon = parse(src).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((icon.view_w, icon.view_h), (130.0, 100.0), "{name}");
            assert!(!icon.shapes.is_empty() || !icon.texts.is_empty(), "{name}");
            // Only esc has an indicator (its fn lock padlock), and no LED.
            let indicators = icon.shapes.iter().filter(|s| s.indicator).count();
            if *name == "esc" {
                assert_eq!(indicators, 2, "padlock shackle and body");
                assert!(icon.led.is_none());
            } else {
                assert_eq!(indicators, 0, "{name}");
            }
        }
    }
}
