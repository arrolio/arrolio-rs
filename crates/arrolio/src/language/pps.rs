//! PPS language: human-readable textual syntax for the Page Presentation
//! Stream.
//!
//! The projection is lossless: `parse(print(page)) == page`, and `print` is
//! canonical and deterministic. Operations are forms named after their
//! semantic kind: `draw_shape`, `draw_path`, `draw_image`, `glyph_text`,
//! `begin_marked_content`, `end_marked_content`, `begin_annotation`,
//! `end_annotation`, `begin_layer`, `end_layer`.

use serde_json::{Map, Value as Json};

use crate::error::Result;
use crate::pps::{
    AnnotationOpKind, AnnotationTarget, DrawBody, FontResource, GlyphRun, ImageFormat,
    ImageResource, LayerResource, Op, PagePresentation, PageRef, Resources, ShapeKind,
};

use super::syntax::{self, object_from_fields, Form, Value};
use super::{
    language_error, num_f64, num_i64, num_u32, orientation_word, path_command_value, point_value,
    rect_value, style_value, text_direction_word,
};

/// Parses the PPS language into a typed `PagePresentation`.
pub fn parse(input: &str) -> Result<PagePresentation> {
    let document = syntax::parse_document(input)?;
    if document.dialect != "pps" {
        return Err(language_error(format!(
            "expected `pps` dialect, got `{}`",
            document.dialect
        )));
    }
    let mut page = None;
    let mut character_grid = None;
    let mut ops = None;
    let mut resources = None;
    for (key, value) in &document.fields {
        match key.as_str() {
            "page" => page = Some(syntax::value_to_json(value, &form_to_json)?),
            "character_grid" => character_grid = Some(syntax::value_to_json(value, &form_to_json)?),
            "ops" => ops = Some(ops_to_json(value)?),
            "resources" => resources = Some(syntax::value_to_json(value, &form_to_json)?),
            other => {
                return Err(language_error(format!("unknown field `{other}`")));
            }
        }
    }
    let mut root = Map::new();
    root.insert(
        "schema".to_string(),
        Json::String("arrolio.pps".to_string()),
    );
    root.insert(
        "schema_version".to_string(),
        Json::String(document.version.clone()),
    );
    root.insert(
        "page".to_string(),
        page.ok_or_else(|| language_error("missing required field `page`"))?,
    );
    if let Some(character_grid) = character_grid {
        root.insert("character_grid".to_string(), character_grid);
    }
    root.insert(
        "ops".to_string(),
        ops.ok_or_else(|| language_error("missing required field `ops`"))?,
    );
    root.insert(
        "resources".to_string(),
        resources.ok_or_else(|| language_error("missing required field `resources`"))?,
    );
    let map = Map::from_iter(root);
    serde_json::from_value(Json::Object(map))
        .map_err(|error| language_error(format!("invalid PPS model: {error}")))
}

/// Prints a `PagePresentation` in the canonical PPS language.
pub fn print(presentation: &PagePresentation) -> Result<String> {
    let mut fields = vec![("page".to_string(), page_ref_value(&presentation.page))];
    if let Some(grid) = &presentation.character_grid {
        fields.push((
            "character_grid".to_string(),
            syntax::json_to_value(&serde_json::to_value(grid)?),
        ));
    }
    fields.push((
        "ops".to_string(),
        Value::List(
            presentation
                .ops
                .iter()
                .map(op_value)
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    fields.push((
        "resources".to_string(),
        resources_value(&presentation.resources)?,
    ));
    let root = syntax::Document {
        dialect: "pps".to_string(),
        version: presentation.schema_version.clone(),
        fields,
    };
    Ok(syntax::print_document(&root))
}

fn ops_to_json(value: &Value) -> Result<Json> {
    match value {
        Value::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(match item {
                    Value::Form(form) => form_to_json(form)?,
                    Value::Word(word) => empty_form_to_json(word)?,
                    _ => return Err(language_error("ops must contain op forms".to_string())),
                });
            }
            Ok(Json::Array(out))
        }
        _ => Err(language_error(
            "`ops` must be a list of op forms".to_string(),
        )),
    }
}

fn empty_form_to_json(word: &str) -> Result<Json> {
    match word {
        "end_marked_content" => Ok(op_object("end_marked_content", Map::new())),
        "end_annotation" => Ok(op_object("end_annotation", Map::new())),
        "end_layer" => Ok(op_object("end_layer", Map::new())),
        other => Err(language_error(format!("unknown PPS op `{other}`"))),
    }
}

fn op_object(op: &str, fields: serde_json::Map<String, Json>) -> Json {
    let mut map = Map::new();
    map.insert("op".to_string(), Json::String(op.to_string()));
    map.extend(fields);
    Json::Object(map)
}

fn form_to_json(form: &Form) -> Result<Json> {
    match form.name.as_str() {
        "draw_shape" => draw_op("shape", &form.fields, &["shape", "rect", "style"]),
        "draw_path" => draw_op("path", &form.fields, &["path", "style"]),
        "draw_image" => draw_op("image", &form.fields, &["image", "rect"]),
        "glyph_text" => {
            let run = object_from_fields(
                &form.fields,
                &[
                    "font",
                    "id",
                    "anchors",
                    "variation_selectors",
                    "glyphs",
                    "text",
                    "advances",
                    "offsets",
                    "direction",
                    "orientation",
                    "baseline",
                    "size",
                    "style",
                    "decorations",
                ],
                &form_to_json,
            )?;
            let mut map = Map::new();
            map.insert("op".to_string(), Json::String("glyph_text".to_string()));
            map.insert("run".to_string(), Json::Object(run));
            Ok(Json::Object(map))
        }
        "begin_marked_content" => {
            let fields =
                object_from_fields(&form.fields, &["tag", "mcid", "struct_id"], &form_to_json)?;
            Ok(op_object("begin_marked_content", fields))
        }
        "end_marked_content" => {
            let fields = object_from_fields(&form.fields, &[], &form_to_json)?;
            Ok(op_object("end_marked_content", fields))
        }
        "begin_annotation" => {
            let fields = object_from_fields(
                &form.fields,
                &["kind", "id", "rect", "struct_parent", "target"],
                &form_to_json,
            )?;
            Ok(op_object("begin_annotation", fields))
        }
        "end_annotation" => {
            let fields = object_from_fields(&form.fields, &["id"], &form_to_json)?;
            Ok(op_object("end_annotation", fields))
        }
        "begin_layer" => {
            let fields = object_from_fields(&form.fields, &["layer", "name"], &form_to_json)?;
            Ok(op_object("begin_layer", fields))
        }
        "end_layer" => {
            let fields = object_from_fields(&form.fields, &["layer"], &form_to_json)?;
            Ok(op_object("end_layer", fields))
        }
        other => Err(language_error(format!("unknown PPS form `{other}`"))),
    }
}

fn draw_op(kind: &str, fields: &[(String, Value)], allowed: &[&str]) -> Result<Json> {
    let mut body = object_from_fields(fields, allowed, &form_to_json)?;
    body.insert("kind".to_string(), Json::String(kind.to_string()));
    let mut map = Map::new();
    map.insert("op".to_string(), Json::String("draw".to_string()));
    map.insert("body".to_string(), Json::Object(body));
    Ok(Json::Object(map))
}

fn page_ref_value(page: &PageRef) -> Value {
    let mut fields = vec![("number".to_string(), num_u32(page.number))];
    if let Some(page_master) = &page.page_master {
        fields.push(("page_master".to_string(), Value::Str(page_master.clone())));
    }
    Value::Map(fields)
}

fn resources_value(resources: &Resources) -> Result<Value> {
    let mut fields = Vec::new();
    if let Some(fonts) = &resources.fonts {
        let entries = fonts
            .iter()
            .map(|(key, font)| Ok((key.clone(), font_resource_value(font)?)))
            .collect::<Result<Vec<_>>>()?;
        fields.push(("fonts".to_string(), Value::Map(entries)));
    }
    if let Some(images) = &resources.images {
        let entries = images
            .iter()
            .map(|(key, image)| Ok((key.clone(), image_resource_value(image))))
            .collect::<Result<Vec<_>>>()?;
        fields.push(("images".to_string(), Value::Map(entries)));
    }
    if let Some(colours) = &resources.colours {
        let entries = colours
            .iter()
            .map(|(key, colour)| (key.clone(), Value::Str(colour.clone())))
            .collect();
        fields.push(("colours".to_string(), Value::Map(entries)));
    }
    if let Some(layers) = &resources.layers {
        let entries = layers
            .iter()
            .map(|(key, layer)| (key.clone(), layer_resource_value(layer)))
            .collect();
        fields.push(("layers".to_string(), Value::Map(entries)));
    }
    Ok(Value::Map(fields))
}

fn layer_resource_value(layer: &LayerResource) -> Value {
    let mut fields = Vec::new();
    if let Some(name) = &layer.name {
        fields.push(("name".to_string(), Value::Str(name.clone())));
    }
    if let Some(default_visible) = layer.default_visible {
        fields.push(("default_visible".to_string(), Value::Bool(default_visible)));
    }
    Value::Map(fields)
}

fn font_resource_value(font: &FontResource) -> Result<Value> {
    let mut fields = vec![("name".to_string(), Value::Str(font.name.clone()))];
    if let Some(program) = &font.program {
        fields.push(("program".to_string(), Value::Str(program.clone())));
    }
    if let Some(cid) = &font.cid {
        fields.push(("cid".to_string(), Value::Str(cid.clone())));
    }
    if let Some(widths) = &font.widths {
        fields.push((
            "widths".to_string(),
            Value::List(
                widths
                    .iter()
                    .map(|width| num_f64(*width))
                    .collect::<Result<Vec<_>>>()?,
            ),
        ));
    }
    if let Some(to_unicode) = &font.to_unicode {
        fields.push(("to_unicode".to_string(), Value::Str(to_unicode.clone())));
    }
    if let Some(subset) = font.subset {
        fields.push(("subset".to_string(), Value::Bool(subset)));
    }
    if let Some(embedded) = font.embedded {
        fields.push(("embedded".to_string(), Value::Bool(embedded)));
    }
    if let Some(vertical_metrics) = &font.vertical_metrics {
        fields.push((
            "vertical_metrics".to_string(),
            syntax::json_to_value(&serde_json::to_value(vertical_metrics)?),
        ));
    }
    Ok(Value::Map(fields))
}

fn image_format_word(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Jpeg2000 => "jpeg2000",
        ImageFormat::Svg => "svg",
    }
}

fn image_resource_value(image: &ImageResource) -> Value {
    let mut fields = vec![
        (
            "format".to_string(),
            Value::Word(image_format_word(image.format).to_string()),
        ),
        ("ref".to_string(), Value::Str(image.image_ref.clone())),
    ];
    if let Some(width) = image.width {
        fields.push(("width".to_string(), num_u32(width)));
    }
    if let Some(height) = image.height {
        fields.push(("height".to_string(), num_u32(height)));
    }
    Value::Map(fields)
}

fn shape_word(shape: ShapeKind) -> &'static str {
    match shape {
        ShapeKind::Rect => "rect",
        ShapeKind::Ellipse => "ellipse",
        ShapeKind::Polygon => "polygon",
        ShapeKind::Line => "line",
    }
}

fn annotation_kind_word(kind: AnnotationOpKind) -> &'static str {
    match kind {
        AnnotationOpKind::Link => "link",
        AnnotationOpKind::Field => "field",
        AnnotationOpKind::Note => "note",
    }
}

fn target_value(target: &AnnotationTarget) -> Value {
    match target {
        AnnotationTarget::Text(text) => Value::Str(text.clone()),
        AnnotationTarget::Structured(map) => syntax::json_to_value(&Json::Object(map.clone())),
    }
}

fn op_value(op: &Op) -> Result<Value> {
    match op {
        Op::Draw { body } => draw_value(body),
        Op::GlyphText { run } => Ok(Value::Form(Form {
            name: "glyph_text".to_string(),
            fields: glyph_run_fields(run)?,
        })),
        Op::BeginMarkedContent {
            tag,
            mcid,
            struct_id,
        } => Ok(Value::Form(Form {
            name: "begin_marked_content".to_string(),
            fields: vec![
                ("tag".to_string(), Value::Str(tag.clone())),
                ("mcid".to_string(), num_u32(*mcid)),
                ("struct_id".to_string(), Value::Str(struct_id.clone())),
            ],
        })),
        Op::EndMarkedContent => Ok(Value::Form(Form {
            name: "end_marked_content".to_string(),
            fields: Vec::new(),
        })),
        Op::BeginAnnotation {
            kind,
            id,
            rect,
            struct_parent,
            target,
        } => {
            let mut fields = vec![(
                "kind".to_string(),
                Value::Word(annotation_kind_word(*kind).to_string()),
            )];
            if let Some(id) = id {
                fields.push(("id".to_string(), Value::Str(id.clone())));
            }
            if let Some(rect) = rect {
                fields.push(("rect".to_string(), rect_value(*rect)?));
            }
            if let Some(struct_parent) = struct_parent {
                fields.push(("struct_parent".to_string(), num_u32(*struct_parent)));
            }
            if let Some(target) = target {
                fields.push(("target".to_string(), target_value(target)));
            }
            Ok(Value::Form(Form {
                name: "begin_annotation".to_string(),
                fields,
            }))
        }
        Op::EndAnnotation { id } => {
            let mut fields = Vec::new();
            if let Some(id) = id {
                fields.push(("id".to_string(), Value::Str(id.clone())));
            }
            Ok(Value::Form(Form {
                name: "end_annotation".to_string(),
                fields,
            }))
        }
        Op::BeginLayer { layer, name } => {
            let mut fields = vec![("layer".to_string(), Value::Str(layer.clone()))];
            if let Some(name) = name {
                fields.push(("name".to_string(), Value::Str(name.clone())));
            }
            Ok(Value::Form(Form {
                name: "begin_layer".to_string(),
                fields,
            }))
        }
        Op::EndLayer { layer } => {
            let mut fields = Vec::new();
            if let Some(layer) = layer {
                fields.push(("layer".to_string(), Value::Str(layer.clone())));
            }
            Ok(Value::Form(Form {
                name: "end_layer".to_string(),
                fields,
            }))
        }
    }
}

fn draw_value(body: &DrawBody) -> Result<Value> {
    match body {
        DrawBody::Shape(shape) => {
            let mut fields = vec![
                (
                    "shape".to_string(),
                    Value::Word(shape_word(shape.shape).to_string()),
                ),
                ("rect".to_string(), rect_value(shape.rect)?),
            ];
            if let Some(style) = &shape.style {
                fields.push(("style".to_string(), style_value(style)?));
            }
            Ok(Value::Form(Form {
                name: "draw_shape".to_string(),
                fields,
            }))
        }
        DrawBody::Path(path) => {
            let mut fields = vec![(
                "path".to_string(),
                Value::List(
                    path.path
                        .iter()
                        .map(path_command_value)
                        .collect::<Result<Vec<_>>>()?,
                ),
            )];
            if let Some(style) = &path.style {
                fields.push(("style".to_string(), style_value(style)?));
            }
            Ok(Value::Form(Form {
                name: "draw_path".to_string(),
                fields,
            }))
        }
        DrawBody::Image(image) => Ok(Value::Form(Form {
            name: "draw_image".to_string(),
            fields: vec![
                ("image".to_string(), Value::Str(image.image.clone())),
                ("rect".to_string(), rect_value(image.rect)?),
            ],
        })),
    }
}

fn glyph_run_fields(run: &GlyphRun) -> Result<Vec<(String, Value)>> {
    let mut fields = vec![("font".to_string(), Value::Str(run.font.clone()))];
    if let Some(id) = &run.id {
        fields.push(("id".to_string(), Value::Str(id.clone())));
    }
    if let Some(anchors) = &run.anchors {
        fields.push((
            "anchors".to_string(),
            Value::List(anchors.iter().map(|id| Value::Str(id.clone())).collect()),
        ));
    }
    if let Some(selectors) = &run.variation_selectors {
        fields.push((
            "variation_selectors".to_string(),
            Value::List(
                selectors
                    .iter()
                    .map(|selector| num_i64(i64::from(*selector)))
                    .collect(),
            ),
        ));
    }
    if let Some(glyphs) = &run.glyphs {
        fields.push((
            "glyphs".to_string(),
            Value::List(glyphs.iter().map(|glyph| num_i64(*glyph)).collect()),
        ));
    }
    if let Some(text) = &run.text {
        fields.push(("text".to_string(), Value::Str(text.clone())));
    }
    fields.push((
        "advances".to_string(),
        Value::List(
            run.advances
                .iter()
                .map(|advance| num_f64(*advance))
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    if let Some(offsets) = &run.offsets {
        fields.push((
            "offsets".to_string(),
            Value::List(
                offsets
                    .iter()
                    .map(point_value)
                    .collect::<Result<Vec<_>>>()?,
            ),
        ));
    }
    fields.push((
        "direction".to_string(),
        Value::Word(text_direction_word(run.direction).to_string()),
    ));
    fields.push((
        "orientation".to_string(),
        Value::Word(orientation_word(run.orientation).to_string()),
    ));
    fields.push(("baseline".to_string(), point_value(&run.baseline)?));
    if let Some(size) = run.size {
        fields.push(("size".to_string(), num_f64(size)?));
    }
    if let Some(style) = &run.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    if let Some(decorations) = &run.decorations {
        fields.push((
            "decorations".to_string(),
            syntax::json_to_value(&serde_json::to_value(decorations)?),
        ));
    }
    Ok(fields)
}
