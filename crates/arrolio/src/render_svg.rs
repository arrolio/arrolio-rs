//! PPS → SVG renderer (first Rust slice): one `PagePresentation` becomes an
//! SVG document in canonical top-left points; draw ops, glyph text runs,
//! run decorations (underline/overline/side-line/emphasis-dot/wavy mapped
//! through the run's text-space frame), marked content groups, layer
//! groups and annotation links are emitted in op order.

use crate::common::{Point, Style};
use crate::pps::{
    decoration_side_above, effective_decorations, layer_display_name, text_matrix_frame,
    AnnotationOpKind, AnnotationTarget, DrawBody, GlyphRun, Op, PagePresentation, ShapeKind,
};
use crate::psm::{Orientation, TextDirection};

pub fn render_svg(page: &PagePresentation, width: f64, height: f64) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n"
    ));
    let mut open_groups = 0usize;
    let mut open_layers = 0usize;
    let mut annotation_closers: Vec<&'static str> = Vec::new();
    for op in &page.ops {
        match op {
            Op::Draw { body } => out.push_str(&draw_body(body, page)),
            Op::GlyphText { run } => out.push_str(&glyph_text(run, page)),
            Op::BeginMarkedContent {
                tag,
                mcid,
                struct_id,
            } => {
                out.push_str(&format!(
                    "  <g data-tag=\"{}\" data-mcid=\"{mcid}\" data-struct-id=\"{}\">\n",
                    escape(tag),
                    escape(struct_id)
                ));
                open_groups += 1;
            }
            Op::EndMarkedContent => {
                if open_groups > 0 {
                    out.push_str("  </g>\n");
                    open_groups -= 1;
                }
            }
            Op::BeginAnnotation {
                kind, id, target, ..
            } => {
                let id_attr = id
                    .as_ref()
                    .map(|value| format!(" id=\"{}\"", escape(value)))
                    .unwrap_or_default();
                match kind {
                    AnnotationOpKind::Note => {
                        let annotation_attr = id
                            .as_ref()
                            .map(|value| format!(" data-annotation=\"{}\"", escape(value)))
                            .unwrap_or_default();
                        out.push_str(&format!(
                            "  <g data-kind=\"note\"{annotation_attr}{id_attr}>\n"
                        ));
                        annotation_closers.push("</g>\n");
                    }
                    _ => {
                        let href = match (kind, target) {
                            (AnnotationOpKind::Link, Some(AnnotationTarget::Text(text))) => {
                                text.clone()
                            }
                            (_, Some(AnnotationTarget::Structured(map))) => map
                                .get("href")
                                .and_then(|value| value.as_str())
                                .unwrap_or("")
                                .to_string(),
                            _ => String::new(),
                        };
                        out.push_str(&format!(
                            "  <a href=\"{}\" data-kind=\"{:?}\"{}>\n",
                            escape(&href),
                            kind,
                            id_attr
                        ));
                        annotation_closers.push("</a>\n");
                    }
                }
            }
            Op::EndAnnotation { .. } => {
                if let Some(closer) = annotation_closers.pop() {
                    out.push_str("  ");
                    out.push_str(closer);
                }
            }
            Op::BeginLayer { layer, name } => {
                let layer_name = layer_display_name(&page.resources, layer, name.as_deref());
                out.push_str(&format!(
                    "  <g data-layer=\"{}\" data-layer-name=\"{}\">\n",
                    escape(layer),
                    escape(&layer_name)
                ));
                open_layers += 1;
            }
            Op::EndLayer { .. } => {
                if open_layers > 0 {
                    out.push_str("  </g>\n");
                    open_layers -= 1;
                }
            }
        }
    }
    for _ in 0..open_groups {
        out.push_str("  </g>\n");
    }
    for _ in 0..open_layers {
        out.push_str("  </g>\n");
    }
    for closer in annotation_closers.into_iter().rev() {
        out.push_str("  ");
        out.push_str(closer);
    }
    out.push_str("</svg>\n");
    out
}

fn draw_body(body: &DrawBody, page: &PagePresentation) -> String {
    match body {
        DrawBody::Shape(shape) => {
            let rect = shape.rect;
            let attrs = style_attrs(shape.style.as_ref());
            match shape.shape {
                ShapeKind::Rect => format!(
                    "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{attrs}/>\n",
                    rect.x, rect.y, rect.width, rect.height
                ),
                ShapeKind::Ellipse => format!(
                    "  <ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"{attrs}/>\n",
                    rect.x + rect.width / 2.0,
                    rect.y + rect.height / 2.0,
                    rect.width / 2.0,
                    rect.height / 2.0
                ),
                ShapeKind::Polygon => format!(
                    "  <polygon points=\"{},{} {},{} {},{} {},{}\"{attrs}/>\n",
                    rect.x,
                    rect.y,
                    rect.x + rect.width,
                    rect.y,
                    rect.x + rect.width,
                    rect.y + rect.height,
                    rect.x,
                    rect.y + rect.height
                ),
                ShapeKind::Line => format!(
                    "  <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"{attrs}/>\n",
                    rect.x,
                    rect.y,
                    rect.x + rect.width,
                    rect.y + rect.height
                ),
            }
        }
        DrawBody::Path(path) => {
            let d: Vec<String> = path
                .path
                .iter()
                .map(|command| {
                    let mut part = op_letter(command.op).to_string();
                    if let Some(points) = &command.points {
                        for pair in points {
                            part.push_str(&format!(" {} {}", pair[0], pair[1]));
                        }
                    }
                    part
                })
                .collect();
            format!(
                "  <path d=\"{}\"{}/>\n",
                escape(&d.join(" ")),
                style_attrs(path.style.as_ref())
            )
        }
        DrawBody::Image(image) => {
            let href = page
                .resources
                .images
                .as_ref()
                .and_then(|images| images.get(&image.image))
                .map(|resource| resource.image_ref.clone())
                .unwrap_or_default();
            format!(
                "  <image href=\"{}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/>\n",
                escape(&href),
                image.rect.x,
                image.rect.y,
                image.rect.width,
                image.rect.height
            )
        }
    }
}

fn glyph_text(run: &GlyphRun, page: &PagePresentation) -> String {
    let text = run.text.clone().unwrap_or_default();
    let font_name = page
        .resources
        .fonts
        .as_ref()
        .and_then(|fonts| fonts.get(&run.font))
        .map(|font| font.name.clone())
        .unwrap_or_else(|| run.font.clone());
    let size = run.size.unwrap_or(12.0);
    let mut out = String::new();
    if is_horizontal(run) {
        let offsets = run
            .offsets
            .as_deref()
            .filter(|offsets| offsets.iter().any(|point| point.x != 0.0 || point.y != 0.0));
        if let Some(offsets) = offsets {
            let rtl = run.direction == TextDirection::Rtl;
            let glyph_chars: Vec<char> = if rtl {
                text.chars().rev().collect()
            } else {
                text.chars().collect()
            };
            if offsets.len() == 1 {
                // Canonical SVG coordinates are PSM top-left (x right, y down),
                // so offsets add directly.
                let visual: String = glyph_chars.iter().collect();
                out.push_str(&format!(
                    "  <text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\">{}</text>\n",
                    number(run.baseline.x + offsets[0].x),
                    number(run.baseline.y + offsets[0].y),
                    escape(&font_name),
                    number(size),
                    escape(&visual)
                ));
            } else if offsets.len() == glyph_chars.len() && !glyph_chars.is_empty() {
                let reversed_advances: Vec<f64>;
                let advances: &[f64] = if rtl {
                    reversed_advances = run.advances.iter().rev().copied().collect();
                    &reversed_advances
                } else {
                    &run.advances
                };
                let visual_offsets: Vec<Point> = if rtl {
                    offsets.iter().rev().copied().collect()
                } else {
                    offsets.to_vec()
                };
                let frame = SvgFrame::new(run);
                let mut cursor = 0.0;
                for (index, character) in glyph_chars.iter().enumerate() {
                    let (base_x, base_y) = frame.point(cursor, 0.0);
                    out.push_str(&format!(
                        "  <text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\">{}</text>\n",
                        number(base_x + visual_offsets[index].x),
                        number(base_y + visual_offsets[index].y),
                        escape(&font_name),
                        number(size),
                        escape(&character.to_string())
                    ));
                    cursor += advances
                        .get(index)
                        .copied()
                        .filter(|value| value.is_finite())
                        .unwrap_or(size * 0.5);
                }
            } else {
                out.push_str(&format!(
                    "  <text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\">{}</text>\n",
                    run.baseline.x,
                    run.baseline.y,
                    escape(&font_name),
                    size,
                    escape(&text)
                ));
            }
        } else {
            out.push_str(&format!(
                "  <text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\">{}</text>\n",
                run.baseline.x,
                run.baseline.y,
                escape(&font_name),
                size,
                escape(&text)
            ));
        }
    } else {
        out.push_str(&transformed_glyph_text(run, &text, &font_name, size));
    }
    out.push_str(&glyph_decorations(run));
    out
}

/// Whether `run` is drawn with the identity text frame (upright `ltr`/`rtl`
/// runs). Rotated runs and `ttb` runs need a rotated SVG transform.
fn is_horizontal(run: &GlyphRun) -> bool {
    run.orientation != Orientation::Rotated && run.direction != TextDirection::Ttb
}

/// SVG rotation angle (degrees, clockwise in the y-down SVG canvas) for a
/// non-horizontal run.
///
/// [`text_matrix_frame`] gives the run's PDF text-space basis `(a, b, c, d)`:
/// local `+x` (the advance direction) maps to PDF `(a, b)`. Flipping the
/// y-axis for SVG maps it to SVG `(a, -b)`, so for an SVG text rotation
/// `rotate(theta)` — whose local `+x` maps to `(cos theta, sin theta)` —
/// `cos theta = a` and `sin theta = -b`: `+90` for upright `ttb` columns
/// (glyphs advance down the page) and `-90` for rotated runs (glyphs advance
/// up the column from its bottom anchor), matching the PDF renderer.
fn svg_rotation_angle(orientation: Orientation, direction: TextDirection) -> f64 {
    match (orientation, direction) {
        (Orientation::Rotated, _) => -90.0,
        (Orientation::Upright, TextDirection::Ttb) => 90.0,
        _ => 0.0,
    }
}

/// Emits a non-horizontal run (`ttb` upright/rotated or `Orientation::Rotated`)
/// as one SVG `<text>` element carrying a `translate(...) rotate(...)`
/// transform. When `advances` matches the character count, the element's
/// `x`/`y` glyph-position lists place every glyph along the run's local
/// advance axis (with per-glyph offsets converted from canonical SVG axes
/// into the rotated text frame); otherwise the whole run is placed at the
/// baseline. Mirrors the PDF renderer's per-glyph `Tm` placement.
fn transformed_glyph_text(run: &GlyphRun, text: &str, font_name: &str, size: f64) -> String {
    let angle = svg_rotation_angle(run.orientation, run.direction);
    let rtl = run.direction == TextDirection::Rtl;
    let glyph_chars: Vec<char> = if rtl {
        text.chars().rev().collect()
    } else {
        text.chars().collect()
    };
    let reversed_advances: Vec<f64>;
    let advances: &[f64] = if rtl {
        reversed_advances = run.advances.iter().rev().copied().collect();
        &reversed_advances
    } else {
        &run.advances
    };
    let positioned = glyph_chars.len() > 1
        && advances.len() == glyph_chars.len()
        && advances.iter().all(|value| value.is_finite());
    let visual_offsets: Option<Vec<Point>> = match run.offsets.as_deref() {
        Some(offsets) if offsets.iter().any(|point| point.x != 0.0 || point.y != 0.0) => {
            if rtl {
                Some(offsets.iter().rev().copied().collect())
            } else {
                Some(offsets.to_vec())
            }
        }
        _ => None,
    };
    let mut per_glyph_offsets: Option<Vec<Point>> = None;
    let mut uniform_offset = Point { x: 0.0, y: 0.0 };
    if let Some(offsets) = visual_offsets {
        if offsets.len() == 1 {
            uniform_offset = offsets[0];
        } else if offsets.len() == glyph_chars.len() {
            if positioned {
                per_glyph_offsets = Some(offsets);
            } else if offsets.iter().all(|point| *point == offsets[0]) {
                uniform_offset = offsets[0];
            }
        }
    }
    let visual: String = glyph_chars.iter().collect();
    let mut attributes = format!(
        "transform=\"translate({} {}) rotate({})\"",
        number(run.baseline.x + uniform_offset.x),
        number(run.baseline.y + uniform_offset.y),
        number(angle),
    );
    if positioned {
        // In the rotated text frame local `+x` is the advance axis and the
        // frame's `(a, b)` is the rotation's `(cos, sin)`; the inverse
        // rotation maps a canonical SVG offset into local text space.
        let frame = SvgFrame::new(run);
        let mut xs = Vec::with_capacity(glyph_chars.len());
        let mut ys = Vec::with_capacity(glyph_chars.len());
        let mut cursor = 0.0;
        for (index, _) in glyph_chars.iter().enumerate() {
            if index > 0 {
                cursor += advances[index - 1];
            }
            let offset = per_glyph_offsets
                .as_ref()
                .map(|offsets| offsets[index])
                .unwrap_or(Point { x: 0.0, y: 0.0 });
            let local_x = cursor + frame.a * offset.x + frame.b * offset.y;
            let local_y = -frame.b * offset.x + frame.a * offset.y;
            xs.push(number(local_x));
            ys.push(number(local_y));
        }
        attributes.push_str(&format!(" x=\"{}\"", xs.join(" ")));
        if ys.iter().any(|value| value != "0") {
            attributes.push_str(&format!(" y=\"{}\"", ys.join(" ")));
        }
    }
    format!(
        "  <text {attributes} font-family=\"{}\" font-size=\"{}\">{}</text>\n",
        escape(font_name),
        number(size),
        escape(&visual)
    )
}

/// Maps a run's text-space frame into the SVG canvas (canonical top-left,
/// y down): local `+x` advances along the run's direction and local `+y`
/// is the glyph-up side. The PDF basis flips `b` and `d` because SVG y
/// runs downward.
#[derive(Debug, Clone, Copy)]
struct SvgFrame {
    origin_x: f64,
    origin_y: f64,
    a: f64,
    b: f64,
    c: f64,
    d: f64,
}

impl SvgFrame {
    fn new(run: &GlyphRun) -> Self {
        let (a, b, c, d) = text_matrix_frame(run.orientation, run.direction);
        Self {
            origin_x: run.baseline.x,
            origin_y: run.baseline.y,
            a,
            b: -b,
            c,
            d: -d,
        }
    }

    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.origin_x + self.a * x + self.c * y,
            self.origin_y + self.b * x + self.d * y,
        )
    }
}

/// Emits SVG decoration elements for `run` after its `<text>` element,
/// using the same local text-space geometry as the PDF renderer.
fn glyph_decorations(run: &GlyphRun) -> String {
    let decorations = effective_decorations(run);
    if decorations.is_empty() {
        return String::new();
    }
    let Some(text) = run.text.as_deref() else {
        return String::new();
    };
    let char_count = text.chars().count();
    let reversed_advances: Vec<f64>;
    let source_advances: &[f64] = if run.direction == TextDirection::Rtl {
        reversed_advances = run.advances.iter().rev().copied().collect();
        &reversed_advances
    } else {
        &run.advances
    };
    let advances = (char_count > 0
        && source_advances.len() == char_count
        && source_advances.iter().all(|advance| advance.is_finite()))
    .then_some(source_advances);
    let size = run
        .size
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(12.0);
    let width = match advances {
        Some(advances) => advances.iter().sum(),
        None => char_count as f64 * size * 0.5,
    };
    if !width.is_finite() || width <= 0.0 {
        return String::new();
    }
    let weight = (size * 0.05).max(0.5);
    let frame = SvgFrame::new(run);
    let mut out = String::new();
    for decoration in &decorations {
        match decoration.kind {
            crate::psm::RunDecorationKind::Underline => {
                push_svg_rule(&mut out, &frame, width, -size * 0.18, weight);
            }
            crate::psm::RunDecorationKind::Overline => {
                push_svg_rule(&mut out, &frame, width, size * 0.80, weight);
            }
            crate::psm::RunDecorationKind::SideLine => {
                let y = if decoration_side_above(decoration.side) {
                    size * 0.80
                } else {
                    -size * 0.18
                };
                push_svg_rule(&mut out, &frame, width, y, weight);
            }
            crate::psm::RunDecorationKind::EmphasisDot => {
                let y = if decoration_side_above(decoration.side) {
                    size * 0.32
                } else {
                    -size * 0.32
                };
                push_svg_emphasis_dots(&mut out, &frame, y, size, char_count, advances);
            }
            crate::psm::RunDecorationKind::Wavy => {
                push_svg_wavy(&mut out, &frame, width, -size * 0.18, size, weight);
            }
        }
    }
    out
}

fn push_svg_rule(out: &mut String, frame: &SvgFrame, width: f64, local_y: f64, weight: f64) {
    let (x1, y1) = frame.point(0.0, local_y);
    let (x2, y2) = frame.point(width, local_y);
    out.push_str(&format!(
        "  <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#000000\" stroke-width=\"{}\"/>\n",
        number(x1),
        number(y1),
        number(x2),
        number(y2),
        number(weight)
    ));
}

fn push_svg_emphasis_dots(
    out: &mut String,
    frame: &SvgFrame,
    centre_y: f64,
    size: f64,
    char_count: usize,
    advances: Option<&[f64]>,
) {
    if char_count == 0 {
        return;
    }
    let radius = (size * 0.06).max(0.5);
    let mut cursor = 0.0;
    for index in 0..char_count {
        let advance = advances
            .and_then(|advances| advances.get(index).copied())
            .unwrap_or(size * 0.5);
        let (cx, cy) = frame.point(cursor + advance / 2.0, centre_y);
        out.push_str(&format!(
            "  <circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"#000000\"/>\n",
            number(cx),
            number(cy),
            number(radius)
        ));
        cursor += advance;
    }
}

fn push_svg_wavy(
    out: &mut String,
    frame: &SvgFrame,
    width: f64,
    local_y: f64,
    size: f64,
    weight: f64,
) {
    let amplitude = size * 0.06;
    let wavelength = size * 0.5;
    let step = (wavelength / 8.0).max(0.25);
    let segments = (width / step).ceil().max(1.0) as usize;
    let mut points = Vec::with_capacity(segments + 1);
    for index in 0..=segments {
        let position = width * index as f64 / segments as f64;
        let wave_y =
            local_y + amplitude * (2.0 * std::f64::consts::PI * position / wavelength).sin();
        let (x, y) = frame.point(position, wave_y);
        points.push(format!("{},{}", number(x), number(y)));
    }
    out.push_str(&format!(
        "  <polyline points=\"{}\" fill=\"none\" stroke=\"#000000\" stroke-width=\"{}\"/>\n",
        points.join(" "),
        number(weight)
    ));
}

/// Formats a coordinate compactly with the same six-decimal rounding as the
/// PDF renderer.
fn number(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let mut text = format!("{value:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" || text.is_empty() {
        "0".to_string()
    } else {
        text
    }
}

fn op_letter(op: crate::common::PathOp) -> &'static str {
    match op {
        crate::common::PathOp::M => "M",
        crate::common::PathOp::L => "L",
        crate::common::PathOp::C => "C",
        crate::common::PathOp::Q => "Q",
        crate::common::PathOp::Z => "Z",
    }
}

fn style_attrs(style: Option<&Style>) -> String {
    let Some(style) = style else {
        return String::new();
    };
    let mut attrs = String::new();
    let extra_string = |key: &str| -> Option<String> {
        style
            .extra
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::to_string)
    };
    let fill = extra_string("fill_color").or_else(|| style.color.clone());
    let stroke = extra_string("stroke_color");
    match (&fill, &stroke) {
        (Some(fill), _) => attrs.push_str(&format!(" fill=\"{}\"", escape(fill))),
        (None, Some(_)) => attrs.push_str(" fill=\"none\""),
        (None, None) => {}
    }
    if let Some(stroke) = stroke {
        attrs.push_str(&format!(" stroke=\"{}\"", escape(&stroke)));
    }
    if let Some(width) = style
        .extra
        .get("stroke_width")
        .and_then(|value| value.as_f64())
    {
        attrs.push_str(&format!(" stroke-width=\"{width}\""));
    }
    attrs
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}
