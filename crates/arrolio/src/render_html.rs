//! PPS → fixed-layout HTML renderer (first Rust slice): one
//! `PagePresentation` becomes an absolutely positioned HTML page fragment in
//! canonical top-left points.

use crate::common::PathOp;
use crate::pps::{
    AnnotationOpKind, AnnotationTarget, DrawBody, GlyphRun, Op, PagePresentation, ShapeKind,
};

pub fn render_html(page: &PagePresentation, width: f64, height: f64) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "<div class=\"arrolio-page\" data-page=\"{}\" style=\"position:relative;width:{width}pt;height:{height}pt;overflow:hidden\">\n",
        page.page.number
    ));
    let mut open = 0usize;
    for op in &page.ops {
        match op {
            Op::Draw { body } => out.push_str(&draw_body(body, page, width, height)),
            Op::GlyphText { run } => out.push_str(&glyph_text(run, page)),
            Op::BeginMarkedContent {
                tag,
                mcid,
                struct_id,
            } => {
                out.push_str(&format!(
                    "<div data-tag=\"{}\" data-mcid=\"{mcid}\" data-struct-id=\"{}\">\n",
                    escape(tag),
                    escape(struct_id)
                ));
                open += 1;
            }
            Op::EndMarkedContent => {
                if open > 0 {
                    out.push_str("</div>\n");
                    open -= 1;
                }
            }
            Op::BeginAnnotation {
                kind, id, target, ..
            } => {
                let href = match (kind, target) {
                    (AnnotationOpKind::Link, Some(AnnotationTarget::Text(text))) => text.clone(),
                    (_, Some(AnnotationTarget::Structured(map))) => map
                        .get("href")
                        .and_then(|value| value.as_str())
                        .unwrap_or("")
                        .to_string(),
                    _ => String::new(),
                };
                let id_attr = id
                    .as_ref()
                    .map(|value| format!(" id=\"{}\"", escape(value)))
                    .unwrap_or_default();
                out.push_str(&format!("<a href=\"{}\"{id_attr}>\n", escape(&href)));
                open += 1;
            }
            Op::EndAnnotation { .. } => {
                if open > 0 {
                    out.push_str("</a>\n");
                    open -= 1;
                }
            }
        }
    }
    out.push_str("</div>\n");
    out
}

fn draw_body(body: &DrawBody, page: &PagePresentation, width: f64, height: f64) -> String {
    match body {
        DrawBody::Shape(shape) => {
            let rect = shape.rect;
            let background = shape
                .style
                .as_ref()
                .and_then(|style| {
                    style
                        .extra
                        .get("fill_color")
                        .and_then(|value| value.as_str())
                        .map(str::to_string)
                        .or_else(|| style.color.clone())
                })
                .unwrap_or_else(|| "transparent".to_string());
            let extra = match shape.shape {
                ShapeKind::Ellipse => "border-radius:50%;",
                ShapeKind::Line => "height:0;border-top:1px solid black;",
                _ => "",
            };
            format!(
                "<div style=\"position:absolute;left:{}pt;top:{}pt;width:{}pt;height:{}pt;background:{};{}\"></div>\n",
                rect.x, rect.y, rect.width, rect.height, escape(&background), extra
            )
        }
        DrawBody::Path(path) => {
            let d: Vec<String> = path
                .path
                .iter()
                .map(|command| {
                    let mut part = match command.op {
                        PathOp::M => "M",
                        PathOp::L => "L",
                        PathOp::C => "C",
                        PathOp::Q => "Q",
                        PathOp::Z => "Z",
                    }
                    .to_string();
                    if let Some(points) = &command.points {
                        for pair in points {
                            part.push_str(&format!(" {} {}", pair[0], pair[1]));
                        }
                    }
                    part
                })
                .collect();
            format!(
                "<svg style=\"position:absolute;left:0;top:0\" width=\"{width}\" height=\"{height}\"><path d=\"{}\" stroke=\"black\" fill=\"none\"/></svg>\n",
                escape(&d.join(" "))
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
                "<img src=\"{}\" style=\"position:absolute;left:{}pt;top:{}pt;width:{}pt;height:{}pt\"/>\n",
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
    let top = run.baseline.y - size * 0.8;
    format!(
        "<span style=\"position:absolute;left:{}pt;top:{}pt;font-family:'{}';font-size:{}pt;white-space:pre\">{}</span>\n",
        run.baseline.x,
        top,
        escape(&font_name),
        size,
        escape(&text)
    )
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}
