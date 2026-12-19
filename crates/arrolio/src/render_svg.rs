//! PPS → SVG renderer (first Rust slice): one `PagePresentation` becomes an
//! SVG document in canonical top-left points; draw ops, glyph text runs,
//! marked content groups, layer groups and annotation links are emitted in
//! op order.

use crate::common::Style;
use crate::pps::{
    layer_display_name, AnnotationOpKind, AnnotationTarget, DrawBody, GlyphRun, Op,
    PagePresentation, ShapeKind,
};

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
    format!(
        "  <text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\">{}</text>\n",
        run.baseline.x,
        run.baseline.y,
        escape(&font_name),
        size,
        escape(&text)
    )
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
    if let Some(fill) = extra_string("fill_color").or_else(|| style.color.clone()) {
        attrs.push_str(&format!(" fill=\"{}\"", escape(&fill)));
    }
    if let Some(stroke) = extra_string("stroke_color") {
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
