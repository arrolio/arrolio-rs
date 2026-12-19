//! PPS → PDF renderer: one `PagePresentation` becomes a single-page PDF
//! (page size `width` x `height` points) in canonical top-left points mapped
//! into PDF user space (y flipped around the page height).
//!
//! Built on the `claricle-pdf` crate's COS model and serializer. The
//! published 0.1.0 crate ships the document model, serializer and parser;
//! the file envelope (classic xref table + trailer) is assembled here from
//! the crate's [`claricle_pdf::serialize_indirect`] output because 0.1.0's
//! `to_bytes` counts the subsection without the free object 0 row.
//!
//! Rendered:
//! * shape draws — rect, ellipse (four cubic Béziers), polygon and line —
//!   with fill/stroke colours resolved from `Style` (`fill_color`,
//!   `stroke_color`, `color`, `stroke_width`) through `resources.colours`
//!   and `#rgb`/`#rrggbb` values.
//! * path draws — `M`/`L`/`C`/`Q`/`Z`; quadratic curves become cubics.
//! * glyph text runs — text drawn at `baseline` with `size` in the font
//!   named by the resource, mapped to a standard-14 Type1 base font
//!   (Times, Helvetica, Courier with bold/italic variants; unknown names
//!   fall back to Helvetica). Per-glyph `Tm` positioning is used when
//!   `advances` matches the character count; otherwise one `Tj` at the
//!   baseline. Rotated runs and vertical (`ttb`) direction use 90° text
//!   matrices.
//! * marked content — `/Tag <</MCID n>> BDC` … `EMC` (balanced; no
//!   structure tree is built).
//! * link annotations — `BeginAnnotation` with a `rect` and a text/`href`
//!   target become `/Subtype /Link` annotations on the page.
//!
//! Skipped without failing the render: image draws (no raster XObject
//! embedding in this slice), glyph-id-only runs without `text`, per-glyph
//! offsets, and non-link annotations.

use std::collections::BTreeMap;

use claricle_pdf::model::{Document, Object, Value};

use crate::common::{PathOp, Style};
use crate::error::{ModelError, Result};
use crate::pps::{
    AnnotationOpKind, AnnotationTarget, DrawBody, GlyphRun, Op, PagePresentation, PathDraw,
    ShapeDraw, ShapeKind,
};
use crate::psm::{Orientation, TextDirection};

/// Render a `PagePresentation` as a one-page PDF of `width` x `height`
/// points.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when the page size is not a finite
/// positive number, and [`ModelError::Pdf`] when the claricle serializer
/// fails.
pub fn render_pdf(page: &PagePresentation, width: f64, height: f64) -> Result<Vec<u8>> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(ModelError::Validation(format!(
            "invalid PDF page size {width} x {height}"
        )));
    }
    let mut renderer = Renderer::new(page, width, height);
    renderer.render();
    renderer.into_pdf()
}

struct LinkAnnotation {
    rect: [f64; 4],
    uri: Vec<u8>,
}

struct PaintSpec {
    fill: Option<[u8; 3]>,
    stroke: Option<[u8; 3]>,
    stroke_width: f64,
}

struct Renderer<'a> {
    page: &'a PagePresentation,
    page_size: (f64, f64),
    height: f64,
    content: Vec<u8>,
    /// Base font name -> PDF resource name ("F1", ...).
    font_index: BTreeMap<String, String>,
    /// (PDF resource name, base font name) in registration order.
    fonts: Vec<(String, String)>,
    annotations: Vec<LinkAnnotation>,
}

impl<'a> Renderer<'a> {
    fn new(page: &'a PagePresentation, width: f64, height: f64) -> Self {
        Renderer {
            page,
            page_size: (width, height),
            height,
            content: Vec::new(),
            font_index: BTreeMap::new(),
            fonts: Vec::new(),
            annotations: Vec::new(),
        }
    }

    fn render(&mut self) {
        let mut open_marked = 0usize;
        for op in &self.page.ops {
            match op {
                Op::Draw { body } => self.draw(body),
                Op::GlyphText { run } => self.glyph_text(run),
                Op::BeginMarkedContent { tag, mcid, .. } => {
                    let name = sanitize_name(tag);
                    self.content
                        .extend(format!("/{name} << /MCID {mcid} >> BDC\n").as_bytes());
                    open_marked += 1;
                }
                Op::EndMarkedContent => {
                    if open_marked > 0 {
                        self.content.extend_from_slice(b"EMC\n");
                        open_marked -= 1;
                    }
                }
                Op::BeginAnnotation {
                    kind, rect, target, ..
                } => self.begin_annotation(*kind, *rect, target),
                Op::EndAnnotation { .. } => {}
            }
        }
        for _ in 0..open_marked {
            self.content.extend_from_slice(b"EMC\n");
        }
    }

    fn pdf_point(&self, x: f64, y: f64) -> (f64, f64) {
        (x, self.height - y)
    }

    fn draw(&mut self, body: &DrawBody) {
        match body {
            DrawBody::Shape(shape) => self.draw_shape(shape),
            DrawBody::Path(path) => self.draw_path(path),
            // Image draws are skipped: this slice does not embed raster
            // XObjects.
            DrawBody::Image(_) => {}
        }
    }

    fn draw_shape(&mut self, shape: &ShapeDraw) {
        let style = shape.style.as_ref();
        match shape.shape {
            ShapeKind::Line => {
                let rect = shape.rect;
                let (x0, y0) = self.pdf_point(rect.x, rect.y);
                let (x1, y1) = self.pdf_point(rect.x + rect.width, rect.y + rect.height);
                self.content.extend(
                    format!(
                        "{} {} m {} {} l\n",
                        fmt_number(x0),
                        fmt_number(y0),
                        fmt_number(x1),
                        fmt_number(y1)
                    )
                    .as_bytes(),
                );
                let op = self.emit_paint(style, true);
                self.content.extend(format!("{op}\n").as_bytes());
            }
            ShapeKind::Rect => {
                let rect = normalize_rect(shape.rect);
                let (px, py) = self.pdf_point(rect.x, rect.y + rect.height);
                self.content.extend(
                    format!(
                        "{} {} {} {} re\n",
                        fmt_number(px),
                        fmt_number(py),
                        fmt_number(rect.width),
                        fmt_number(rect.height)
                    )
                    .as_bytes(),
                );
                let op = self.emit_paint(style, false);
                self.content.extend(format!("{op}\n").as_bytes());
            }
            ShapeKind::Ellipse => {
                let rect = shape.rect;
                let cx = rect.x + rect.width / 2.0;
                let cy = rect.y + rect.height / 2.0;
                let rx = (rect.width / 2.0).abs();
                let ry = (rect.height / 2.0).abs();
                self.ellipse_path(cx, cy, rx, ry);
                let op = self.emit_paint(style, false);
                self.content.extend(format!("{op}\n").as_bytes());
            }
            ShapeKind::Polygon => {
                let rect = normalize_rect(shape.rect);
                let corners = [
                    (rect.x, rect.y),
                    (rect.x + rect.width, rect.y),
                    (rect.x + rect.width, rect.y + rect.height),
                    (rect.x, rect.y + rect.height),
                ];
                for (index, (x, y)) in corners.iter().enumerate() {
                    let (px, py) = self.pdf_point(*x, *y);
                    let operator = if index == 0 { "m" } else { "l" };
                    self.content.extend(
                        format!("{} {} {operator}\n", fmt_number(px), fmt_number(py)).as_bytes(),
                    );
                }
                self.content.extend_from_slice(b"h\n");
                let op = self.emit_paint(style, false);
                self.content.extend(format!("{op}\n").as_bytes());
            }
        }
    }

    fn ellipse_path(&mut self, cx: f64, cy: f64, rx: f64, ry: f64) {
        let k = 0.552_284_749_830_793_6;
        let (start_x, start_y) = self.pdf_point(cx + rx, cy);
        self.content
            .extend(format!("{} {} m\n", fmt_number(start_x), fmt_number(start_y)).as_bytes());
        let curves = [
            [
                (cx + rx, cy + k * ry),
                (cx + k * rx, cy + ry),
                (cx, cy + ry),
            ],
            [
                (cx - k * rx, cy + ry),
                (cx - rx, cy + k * ry),
                (cx - rx, cy),
            ],
            [
                (cx - rx, cy - k * ry),
                (cx - k * rx, cy - ry),
                (cx, cy - ry),
            ],
            [
                (cx + k * rx, cy - ry),
                (cx + rx, cy - k * ry),
                (cx + rx, cy),
            ],
        ];
        for curve in curves {
            let mut values = Vec::with_capacity(6);
            for (x, y) in curve {
                let (px, py) = self.pdf_point(x, y);
                values.push(fmt_number(px));
                values.push(fmt_number(py));
            }
            self.content
                .extend(format!("{} c\n", values.join(" ")).as_bytes());
        }
        self.content.extend_from_slice(b"h\n");
    }

    fn draw_path(&mut self, path: &PathDraw) {
        if path.path.is_empty() {
            return;
        }
        let mut current: Option<[f64; 2]> = None;
        for command in &path.path {
            let points = command.points.as_deref().unwrap_or(&[]);
            match command.op {
                PathOp::M => {
                    if let Some(point) = points.first() {
                        let (x, y) = self.pdf_point(point[0], point[1]);
                        self.content
                            .extend(format!("{} {} m\n", fmt_number(x), fmt_number(y)).as_bytes());
                        current = Some(*point);
                    }
                }
                PathOp::L => {
                    if let Some(point) = points.first() {
                        let (x, y) = self.pdf_point(point[0], point[1]);
                        self.content
                            .extend(format!("{} {} l\n", fmt_number(x), fmt_number(y)).as_bytes());
                        current = Some(*point);
                    }
                }
                PathOp::C => {
                    if points.len() >= 3 {
                        let mut values = Vec::with_capacity(6);
                        for point in &points[..3] {
                            let (x, y) = self.pdf_point(point[0], point[1]);
                            values.push(fmt_number(x));
                            values.push(fmt_number(y));
                        }
                        self.content
                            .extend(format!("{} c\n", values.join(" ")).as_bytes());
                        current = Some(points[2]);
                    }
                }
                PathOp::Q => {
                    if points.len() >= 2 {
                        let control = points[0];
                        let end = points[1];
                        let start = current.unwrap_or(control);
                        let first = [
                            start[0] + 2.0 / 3.0 * (control[0] - start[0]),
                            start[1] + 2.0 / 3.0 * (control[1] - start[1]),
                        ];
                        let second = [
                            end[0] + 2.0 / 3.0 * (control[0] - end[0]),
                            end[1] + 2.0 / 3.0 * (control[1] - end[1]),
                        ];
                        let mut values = Vec::with_capacity(6);
                        for point in [first, second, end] {
                            let (x, y) = self.pdf_point(point[0], point[1]);
                            values.push(fmt_number(x));
                            values.push(fmt_number(y));
                        }
                        self.content
                            .extend(format!("{} c\n", values.join(" ")).as_bytes());
                        current = Some(end);
                    }
                }
                PathOp::Z => self.content.extend_from_slice(b"h\n"),
            }
        }
        let op = self.emit_paint(path.style.as_ref(), false);
        self.content.extend(format!("{op}\n").as_bytes());
    }

    fn resolve_paint(&self, style: Option<&Style>, line: bool) -> PaintSpec {
        let fill_attr = fill_attr(style);
        let stroke_attr = style.and_then(|style| {
            style
                .extra
                .get("stroke_color")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        });
        let stroke_width = style
            .and_then(|style| {
                style
                    .extra
                    .get("stroke_width")
                    .and_then(|value| value.as_f64())
            })
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(1.0);
        let fill_color = fill_attr
            .as_deref()
            .and_then(|text| self.resolve_colour(text));
        let stroke_color = stroke_attr
            .as_deref()
            .and_then(|text| self.resolve_colour(text));
        if line {
            PaintSpec {
                fill: None,
                stroke: Some(stroke_color.or(fill_color).unwrap_or([0, 0, 0])),
                stroke_width,
            }
        } else if fill_color.is_none() && stroke_color.is_none() {
            PaintSpec {
                fill: Some([0, 0, 0]),
                stroke: None,
                stroke_width,
            }
        } else {
            PaintSpec {
                fill: fill_color,
                stroke: stroke_color,
                stroke_width,
            }
        }
    }

    fn emit_paint(&mut self, style: Option<&Style>, line: bool) -> &'static str {
        let paint = self.resolve_paint(style, line);
        if let Some(color) = paint.fill {
            self.content.extend(
                format!(
                    "{} {} {} rg\n",
                    unit(color[0]),
                    unit(color[1]),
                    unit(color[2])
                )
                .as_bytes(),
            );
        }
        if let Some(color) = paint.stroke {
            self.content.extend(
                format!(
                    "{} {} {} RG\n{} w\n",
                    unit(color[0]),
                    unit(color[1]),
                    unit(color[2]),
                    fmt_number(paint.stroke_width)
                )
                .as_bytes(),
            );
        }
        match (paint.fill.is_some(), paint.stroke.is_some()) {
            (true, true) => "B",
            (true, false) => "f",
            (false, true) => "S",
            (false, false) => "n",
        }
    }

    fn glyph_text(&mut self, run: &GlyphRun) {
        let Some(text) = run.text.as_deref() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let font_name = self.font_name(&run.font);
        let base = standard_base_font(&font_name);
        let resource = self.register_font(base);
        let size = run
            .size
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(12.0);
        let color = self.text_colour(run.style.as_ref());
        let (a, b, c, d) = text_matrix_frame(run.orientation, run.direction);
        let (origin_x, origin_y) = self.pdf_point(run.baseline.x, run.baseline.y);

        self.content.extend_from_slice(b"BT\n");
        self.content
            .extend(format!("/{resource} {} Tf\n", fmt_number(size)).as_bytes());
        self.content.extend(
            format!(
                "{} {} {} rg\n",
                unit(color[0]),
                unit(color[1]),
                unit(color[2])
            )
            .as_bytes(),
        );

        let chars: Vec<char> = text.chars().collect();
        let positioned = chars.len() > 1
            && run.advances.len() == chars.len()
            && run.advances.iter().all(|value| value.is_finite());
        if positioned {
            let mut offset = 0.0;
            for (index, character) in chars.iter().enumerate() {
                if index > 0 {
                    offset += run.advances[index - 1];
                }
                let tx = origin_x + a * offset;
                let ty = origin_y + b * offset;
                self.content.extend(
                    format!(
                        "{} {} {} {} {} {} Tm\n",
                        fmt_number(a),
                        fmt_number(b),
                        fmt_number(c),
                        fmt_number(d),
                        fmt_number(tx),
                        fmt_number(ty)
                    )
                    .as_bytes(),
                );
                let mut character_bytes = [0u8; 4];
                push_text(
                    &mut self.content,
                    character.encode_utf8(&mut character_bytes),
                );
                self.content.extend_from_slice(b" Tj\n");
            }
        } else {
            self.content.extend(
                format!(
                    "{} {} {} {} {} {} Tm\n",
                    fmt_number(a),
                    fmt_number(b),
                    fmt_number(c),
                    fmt_number(d),
                    fmt_number(origin_x),
                    fmt_number(origin_y)
                )
                .as_bytes(),
            );
            push_text(&mut self.content, text);
            self.content.extend_from_slice(b" Tj\n");
        }
        self.content.extend_from_slice(b"ET\n");
    }

    fn font_name(&self, key: &str) -> String {
        if let Some(name) = self
            .page
            .resources
            .fonts
            .as_ref()
            .and_then(|fonts| fonts.get(key))
            .map(|font| font.name.clone())
            .filter(|name| !name.is_empty())
        {
            return name;
        }
        if key.is_empty() {
            "Helvetica".to_string()
        } else {
            key.to_string()
        }
    }

    fn register_font(&mut self, base: &str) -> String {
        if let Some(resource) = self.font_index.get(base) {
            return resource.clone();
        }
        let resource = format!("F{}", self.fonts.len() + 1);
        self.font_index.insert(base.to_string(), resource.clone());
        self.fonts.push((resource.clone(), base.to_string()));
        resource
    }

    fn text_colour(&self, style: Option<&Style>) -> [u8; 3] {
        fill_attr(style)
            .as_deref()
            .and_then(|text| self.resolve_colour(text))
            .unwrap_or([0, 0, 0])
    }

    fn resolve_colour(&self, text: &str) -> Option<[u8; 3]> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(hex) = self
            .page
            .resources
            .colours
            .as_ref()
            .and_then(|colours| colours.get(trimmed))
        {
            if let Some(colour) = parse_hex_colour(hex) {
                return Some(colour);
            }
        }
        if let Some(colour) = parse_hex_colour(trimmed) {
            return Some(colour);
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "black" => Some([0, 0, 0]),
            "white" => Some([255, 255, 255]),
            "red" => Some([255, 0, 0]),
            "green" => Some([0, 128, 0]),
            "blue" => Some([0, 0, 255]),
            "gray" | "grey" => Some([128, 128, 128]),
            _ => None,
        }
    }

    fn begin_annotation(
        &mut self,
        kind: AnnotationOpKind,
        rect: Option<crate::common::Rect>,
        target: &Option<AnnotationTarget>,
    ) {
        if kind != AnnotationOpKind::Link {
            return;
        }
        let Some(rect) = rect else {
            return;
        };
        let Some(href) = annotation_href(target) else {
            return;
        };
        if href.is_empty() {
            return;
        }
        let (x1, y1) = self.pdf_point(rect.x, rect.y);
        let (x2, y2) = self.pdf_point(rect.x + rect.width, rect.y + rect.height);
        self.annotations.push(LinkAnnotation {
            rect: [x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)],
            uri: href.into_bytes(),
        });
    }

    fn into_pdf(self) -> Result<Vec<u8>> {
        let name = |text: &str| Value::name(text.as_bytes().to_vec());
        let real = |value: f64| Value::Real(value);
        let mut objects: Vec<Object> = Vec::new();

        let mut next_oid: i64 = 5;
        let mut font_entries: Vec<(Value, Value)> = Vec::new();
        for (resource, base) in &self.fonts {
            let oid = next_oid;
            next_oid += 1;
            objects.push(Object::indirect(
                Value::Dictionary(vec![
                    (name("Type"), name("Font")),
                    (name("Subtype"), name("Type1")),
                    (name("BaseFont"), name(base)),
                    (name("Encoding"), name("WinAnsiEncoding")),
                ]),
                oid,
                0,
            ));
            font_entries.push((
                Value::name(resource.as_bytes().to_vec()),
                Value::Reference { oid, gen: 0 },
            ));
        }

        let mut annotation_entries: Vec<Value> = Vec::new();
        for annotation in &self.annotations {
            let oid = next_oid;
            next_oid += 1;
            let [x1, y1, x2, y2] = annotation.rect;
            objects.push(Object::indirect(
                Value::Dictionary(vec![
                    (name("Type"), name("Annot")),
                    (name("Subtype"), name("Link")),
                    (
                        name("Rect"),
                        Value::Array(vec![real(x1), real(y1), real(x2), real(y2)]),
                    ),
                    (
                        name("Border"),
                        Value::Array(vec![
                            Value::Integer(0),
                            Value::Integer(0),
                            Value::Integer(0),
                        ]),
                    ),
                    (
                        name("A"),
                        Value::Dictionary(vec![
                            (name("S"), name("URI")),
                            (name("URI"), Value::LiteralString(annotation.uri.clone())),
                        ]),
                    ),
                ]),
                oid,
                0,
            ));
            annotation_entries.push(Value::Reference { oid, gen: 0 });
        }

        let mut resource_entries: Vec<(Value, Value)> = Vec::new();
        if !font_entries.is_empty() {
            resource_entries.push((name("Font"), Value::Dictionary(font_entries)));
        }

        let mut page_entries = vec![
            (name("Type"), name("Page")),
            (name("Parent"), Value::Reference { oid: 2, gen: 0 }),
            (
                name("MediaBox"),
                Value::Array(vec![
                    Value::Integer(0),
                    Value::Integer(0),
                    real(self.page_size.0),
                    real(self.page_size.1),
                ]),
            ),
            (name("Resources"), Value::Dictionary(resource_entries)),
            (name("Contents"), Value::Reference { oid: 4, gen: 0 }),
        ];
        if !annotation_entries.is_empty() {
            page_entries.push((name("Annots"), Value::Array(annotation_entries)));
        }

        objects.push(Object::indirect(
            Value::Dictionary(vec![
                (name("Type"), name("Catalog")),
                (name("Pages"), Value::Reference { oid: 2, gen: 0 }),
            ]),
            1,
            0,
        ));
        objects.push(Object::indirect(
            Value::Dictionary(vec![
                (name("Type"), name("Pages")),
                (
                    name("Kids"),
                    Value::Array(vec![Value::Reference { oid: 3, gen: 0 }]),
                ),
                (name("Count"), Value::Integer(1)),
            ]),
            2,
            0,
        ));
        objects.push(Object::indirect(Value::Dictionary(page_entries), 3, 0));
        objects.push(Object::indirect(
            Value::Stream {
                dict: Vec::new(),
                bytes: self.content,
            },
            4,
            0,
        ));

        let mut document = Document {
            version: Some("2.0".to_string()),
            ..Document::default()
        };
        for object in objects {
            document.insert(object);
        }
        document.trailer = Some(Value::Dictionary(vec![
            (name("Root"), Value::Reference { oid: 1, gen: 0 }),
            (name("Size"), Value::Integer(next_oid)),
        ]));
        assemble(&document)
    }
}

/// Serialize `document` as a PDF with a classic cross-reference table: header,
/// indirect objects in object-number order, `xref`, `trailer`, `startxref` and
/// `%%EOF`.
fn assemble(document: &Document) -> Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-2.0\n");
    out.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");

    let mut oids: Vec<i64> = document
        .objects
        .keys()
        .copied()
        .filter(|oid| *oid > 0)
        .collect();
    oids.sort_unstable();

    let mut offsets: BTreeMap<i64, (usize, i64)> = BTreeMap::new();
    for oid in &oids {
        let Some(object) = document.objects.get(oid) else {
            continue;
        };
        offsets.insert(*oid, (out.len(), object.gen));
        out.extend_from_slice(&claricle_pdf::serialize_indirect(object));
    }

    let xref_offset = out.len();
    let size = oids.last().copied().unwrap_or(0) + 1;
    out.extend_from_slice(b"xref\n");
    out.extend_from_slice(format!("0 {size}\n").as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for oid in 1..size {
        match offsets.get(&oid) {
            Some((offset, generation)) => {
                out.extend_from_slice(format!("{offset:010} {generation:05} n \n").as_bytes());
            }
            None => out.extend_from_slice(b"0000000000 65535 f \n"),
        }
    }

    let mut trailer_entries: Vec<(Value, Value)> = Vec::new();
    if let Some(Value::Dictionary(entries)) = &document.trailer {
        for (key, value) in entries {
            if matches!(key, Value::Name(name) if name == b"Size") {
                continue;
            }
            trailer_entries.push((key.clone(), value.clone()));
        }
    }
    trailer_entries.push((Value::name(b"Size"), Value::Integer(size)));
    let trailer_bytes = claricle_pdf::serialize(&Value::Dictionary(trailer_entries))?;
    out.extend_from_slice(b"trailer\n");
    out.extend_from_slice(&trailer_bytes);
    out.extend_from_slice(format!("\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes());
    Ok(out)
}

fn fill_attr(style: Option<&Style>) -> Option<String> {
    style.and_then(|style| {
        style
            .extra
            .get("fill_color")
            .and_then(|value| value.as_str())
            .map(str::to_string)
            .or_else(|| style.color.clone())
    })
}

fn normalize_rect(rect: crate::common::Rect) -> crate::common::Rect {
    let (x, width) = if rect.width < 0.0 {
        (rect.x + rect.width, -rect.width)
    } else {
        (rect.x, rect.width)
    };
    let (y, height) = if rect.height < 0.0 {
        (rect.y + rect.height, -rect.height)
    } else {
        (rect.y, rect.height)
    };
    crate::common::Rect {
        x,
        y,
        width,
        height,
    }
}

fn annotation_href(target: &Option<AnnotationTarget>) -> Option<String> {
    match target.as_ref()? {
        AnnotationTarget::Text(text) => Some(text.clone()),
        AnnotationTarget::Structured(map) => map
            .get("href")
            .or_else(|| map.get("url"))
            .or_else(|| map.get("uri"))
            .and_then(|value| value.as_str())
            .map(str::to_string),
    }
}

/// Map a resource font name to a PDF standard-14 Type1 base font name.
fn standard_base_font(name: &str) -> &'static str {
    let lower = name.trim().to_ascii_lowercase().replace('_', "-");
    if lower.is_empty() {
        return "Helvetica";
    }
    if lower.contains("symbol") {
        return "Symbol";
    }
    if lower.contains("zapf") || lower.contains("dingbat") {
        return "ZapfDingbats";
    }
    let family = if lower.contains("courier") || lower.contains("mono") {
        "Courier"
    } else if lower.contains("times")
        || (lower.contains("serif") && !lower.contains("sans"))
        || lower.contains("roman")
    {
        "Times"
    } else {
        "Helvetica"
    };
    let bold = lower.contains("bold") || lower.contains("demi") || lower.contains("black");
    let italic = lower.contains("italic") || lower.contains("oblique");
    match (family, bold, italic) {
        ("Times", true, true) => "Times-BoldItalic",
        ("Times", true, false) => "Times-Bold",
        ("Times", false, true) => "Times-Italic",
        ("Times", false, false) => "Times-Roman",
        ("Courier", true, true) => "Courier-BoldOblique",
        ("Courier", true, false) => "Courier-Bold",
        ("Courier", false, true) => "Courier-Oblique",
        ("Courier", false, false) => "Courier",
        (_, true, true) => "Helvetica-BoldOblique",
        (_, true, false) => "Helvetica-Bold",
        (_, false, true) => "Helvetica-Oblique",
        _ => "Helvetica",
    }
}

fn text_matrix_frame(orientation: Orientation, direction: TextDirection) -> (f64, f64, f64, f64) {
    match (orientation, direction) {
        (Orientation::Rotated, _) => (0.0, 1.0, -1.0, 0.0),
        (Orientation::Upright, TextDirection::Ttb) => (0.0, -1.0, 1.0, 0.0),
        _ => (1.0, 0.0, 0.0, 1.0),
    }
}

fn sanitize_name(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '+') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "Span".to_string()
    } else {
        cleaned
    }
}

fn parse_hex_colour(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim().trim_start_matches('#');
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some([r, g, b])
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some([r, g, b])
        }
        _ => None,
    }
}

fn push_text(out: &mut Vec<u8>, text: &str) {
    out.push(b'(');
    for character in text.chars() {
        let byte = winansi_byte(character);
        match byte {
            b'\\' | b'(' | b')' => {
                out.push(b'\\');
                out.push(byte);
            }
            other => out.push(other),
        }
    }
    out.push(b')');
}

fn winansi_byte(character: char) -> u8 {
    match character {
        '\n' | '\r' | '\t' => b' ',
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201C}' => 0x93,
        '\u{201D}' => 0x94,
        '\u{2026}' => 0x85,
        '\u{20AC}' => 0x80,
        other => {
            let code = other as u32;
            if (0x20..=0x7E).contains(&code) || (0xA0..=0xFF).contains(&code) {
                code as u8
            } else {
                b'?'
            }
        }
    }
}

fn unit(channel: u8) -> String {
    fmt_number(f64::from(channel) / 255.0)
}

fn fmt_number(value: f64) -> String {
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
