//! PSM language: human-readable textual syntax for the Paged Stream Model.
//!
//! The projection is lossless: `parse(print(doc)) == doc`, and `print` is
//! canonical and deterministic. Field names match the JSON contract; tagged
//! box/run variants are written as forms named after their `type` value
//! (`text_block { ... }`, `text_run { ... }`), geometry uses constructor
//! calls (`rect(x, y, width, height)`, `point(x, y)`, `size(w, h)`,
//! `grid(char_pitch, line_pitch, chars_per_line, lines_per_page)`,
//! `range(start, end)`), and path commands use `M(x, y)`, `L(x, y)`,
//! `C(x1, y1, x2, y2, x3, y3)`, `Q(x1, y1, x2, y2)`, `Z()`.

use serde_json::{Map, Value as Json};

use crate::common::{Alignment, ContentRef};
use crate::diagnostics::{Diagnostic, DiagnosticSource, Severity};
use crate::error::Result;
use crate::layoutspec::Flow;
use crate::psm::{
    Anchor, AnchorKind, BoxItem, BreakKind, Fragment, LayoutDocument, Line, Page, PlacedAnnotation,
    Region, Run, Stream, StructChild, StructNamespace, StructNode, TextRun,
};

use super::syntax::{self, object_from_fields, required_field, word_or_quoted, Form, Value};
use super::{
    language_error, num_f64, num_i64, num_u32, orientation_word, path_command_value, point_value,
    range_value, rect_value, size_value, style_value, text_direction_word,
};

const ROOT_FIELDS: [&str; 7] = [
    "document",
    "pages",
    "streams",
    "anchors",
    "structure",
    "annotations",
    "diagnostics",
];

/// Parses the PSM language into a typed `LayoutDocument`.
pub fn parse(input: &str) -> Result<LayoutDocument> {
    let document = syntax::parse_document(input)?;
    if document.dialect != "psm" {
        return Err(language_error(format!(
            "expected `psm` dialect, got `{}`",
            document.dialect
        )));
    }
    let fields = object_from_fields(&document.fields, &ROOT_FIELDS, &form_to_json)?;
    let mut root = Map::new();
    root.insert(
        "schema".to_string(),
        Json::String("arrolio.psm".to_string()),
    );
    root.insert(
        "schema_version".to_string(),
        Json::String(document.version.clone()),
    );
    for key in ROOT_FIELDS {
        root.insert(key.to_string(), required_field(&fields, key)?);
    }
    serde_json::from_value(Json::Object(root))
        .map_err(|error| language_error(format!("invalid PSM model: {error}")))
}

/// Prints a `LayoutDocument` in the canonical PSM language.
pub fn print(document: &LayoutDocument) -> Result<String> {
    let info = &document.document;
    let mut document_fields = Vec::new();
    if let Some(id) = &info.id {
        document_fields.push(("id".to_string(), Value::Str(id.clone())));
    }
    document_fields.push(("title".to_string(), Value::Str(info.title.clone())));
    document_fields.push(("lang".to_string(), Value::Str(info.lang.clone())));
    document_fields.push((
        "direction".to_string(),
        word_or_quoted(direction_word(info.direction)),
    ));

    let fields = vec![
        ("document".to_string(), Value::Map(document_fields)),
        (
            "pages".to_string(),
            Value::List(
                document
                    .pages
                    .iter()
                    .map(page_value)
                    .collect::<Result<Vec<_>>>()?,
            ),
        ),
        (
            "streams".to_string(),
            Value::List(
                document
                    .streams
                    .iter()
                    .map(stream_value)
                    .collect::<Result<Vec<_>>>()?,
            ),
        ),
        (
            "anchors".to_string(),
            Value::List(
                document
                    .anchors
                    .iter()
                    .map(anchor_value)
                    .collect::<Result<Vec<_>>>()?,
            ),
        ),
        (
            "structure".to_string(),
            struct_node_value(&document.structure)?,
        ),
        (
            "annotations".to_string(),
            Value::List(
                document
                    .annotations
                    .iter()
                    .map(annotation_value)
                    .collect::<Result<Vec<_>>>()?,
            ),
        ),
        (
            "diagnostics".to_string(),
            Value::List(
                document
                    .diagnostics
                    .iter()
                    .map(diagnostic_value)
                    .collect::<Result<Vec<_>>>()?,
            ),
        ),
    ];
    let root = syntax::Document {
        dialect: "psm".to_string(),
        version: document.schema_version.clone(),
        fields,
    };
    Ok(syntax::print_document(&root))
}

fn form_to_json(form: &Form) -> Result<Json> {
    match form.name.as_str() {
        "page" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &[
                "id",
                "number",
                "page_master",
                "media_box",
                "crop_box",
                "bleed_box",
                "rotation",
                "regions",
                "character_grid",
            ],
            &form_to_json,
        )?)),
        "region" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &["name", "rect", "items"],
            &form_to_json,
        )?)),
        "text_block" => tagged(
            form,
            &[
                "id",
                "role",
                "rect",
                "lines",
                "style",
                "character_grid",
                "layer",
            ],
        ),
        "line" => tagged(form, &["id", "baseline", "size", "items", "align"]),
        "text_run" => tagged(
            form,
            &[
                "id",
                "font",
                "size",
                "text",
                "glyphs",
                "advances",
                "offsets",
                "direction",
                "orientation",
                "style",
                "decorations",
            ],
        ),
        "inline_box" => tagged(form, &["id", "rect", "children", "style"]),
        "path_run" => tagged(form, &["id", "rect", "path", "style"]),
        "image_run" => tagged(form, &["id", "rect", "image"]),
        "image" => tagged(form, &["id", "role", "rect", "image", "style"]),
        "path" => tagged(form, &["id", "role", "rect", "path", "style"]),
        "table" => tagged(form, &["id", "role", "rect", "rows", "style"]),
        "group" => tagged(form, &["id", "role", "rect", "children", "style"]),
        "row" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &["id", "cells"],
            &form_to_json,
        )?)),
        "cell" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &["id", "rect", "items", "colspan", "rowspan"],
            &form_to_json,
        )?)),
        "stream" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &["id", "flow", "source", "fragments"],
            &form_to_json,
        )?)),
        "fragment" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &[
                "id",
                "page",
                "region",
                "item_range",
                "break",
                "continuation",
            ],
            &form_to_json,
        )?)),
        "anchor" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &["id", "source", "page", "box", "glyph_range", "kind"],
            &form_to_json,
        )?)),
        "structure" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &[
                "id",
                "role",
                "namespace",
                "children",
                "alt",
                "actual_text",
                "lang",
            ],
            &form_to_json,
        )?)),
        "box_ref" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &["box"],
            &form_to_json,
        )?)),
        "annotation" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &[
                "annotation",
                "kind",
                "layer",
                "anchor",
                "base_range",
                "lane",
                "rect",
                "orientation",
                "continuation",
            ],
            &form_to_json,
        )?)),
        "diagnostic" => Ok(Json::Object(object_from_fields(
            &form.fields,
            &["code", "severity", "message", "source"],
            &form_to_json,
        )?)),
        other => Err(language_error(format!("unknown PSM form `{other}`"))),
    }
}

fn tagged(form: &Form, allowed: &[&str]) -> Result<Json> {
    let mut map = object_from_fields(&form.fields, allowed, &form_to_json)?;
    map.insert("type".to_string(), Json::String(form.name.clone()));
    Ok(Json::Object(map))
}

fn direction_word(direction: crate::common::Direction) -> &'static str {
    match direction {
        crate::common::Direction::Ltr => "ltr",
        crate::common::Direction::Rtl => "rtl",
    }
}

fn alignment_word(align: Alignment) -> &'static str {
    match align {
        Alignment::Left => "left",
        Alignment::Right => "right",
        Alignment::Center => "center",
        Alignment::Justify => "justify",
        Alignment::Start => "start",
        Alignment::End => "end",
        Alignment::Top => "top",
        Alignment::Bottom => "bottom",
    }
}

fn break_kind_word(break_kind: BreakKind) -> &'static str {
    match break_kind {
        BreakKind::Page => "page",
        BreakKind::Column => "column",
        BreakKind::Region => "region",
        BreakKind::None => "none",
    }
}

fn anchor_kind_word(kind: AnchorKind) -> &'static str {
    match kind {
        AnchorKind::Link => "link",
        AnchorKind::Ref => "ref",
        AnchorKind::Annotation => "annotation",
        AnchorKind::Structure => "structure",
    }
}

fn namespace_word(namespace: StructNamespace) -> &'static str {
    match namespace {
        StructNamespace::Ssn20 => "SSN_2_0",
        StructNamespace::Ssn17 => "SSN_1_7",
        StructNamespace::Mathml => "MATHML",
    }
}

fn severity_word(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

fn page_value(page: &Page) -> Result<Value> {
    let mut fields = Vec::new();
    if let Some(id) = &page.id {
        fields.push(("id".to_string(), Value::Str(id.clone())));
    }
    fields.push(("number".to_string(), num_u32(page.number)));
    fields.push((
        "page_master".to_string(),
        Value::Str(page.page_master.clone()),
    ));
    fields.push(("media_box".to_string(), rect_value(page.media_box)?));
    if let Some(rect) = page.crop_box {
        fields.push(("crop_box".to_string(), rect_value(rect)?));
    }
    if let Some(rect) = page.bleed_box {
        fields.push(("bleed_box".to_string(), rect_value(rect)?));
    }
    if let Some(rotation) = page.rotation {
        fields.push((
            "rotation".to_string(),
            Value::Num(serde_json::Number::from(rotation)),
        ));
    }
    fields.push((
        "regions".to_string(),
        Value::List(
            page.regions
                .iter()
                .map(region_value)
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    if let Some(grid) = &page.character_grid {
        fields.push(("character_grid".to_string(), grid_value(grid)?));
    }
    Ok(Value::Form(Form {
        name: "page".to_string(),
        fields,
    }))
}

fn grid_value(grid: &crate::common::CharacterGrid) -> Result<Value> {
    Ok(Value::Call(
        "grid".to_string(),
        vec![
            num_f64(grid.char_pitch)?,
            num_f64(grid.line_pitch)?,
            num_u32(grid.chars_per_line),
            num_u32(grid.lines_per_page),
        ],
    ))
}

fn region_value(region: &Region) -> Result<Value> {
    Ok(Value::Form(Form {
        name: "region".to_string(),
        fields: vec![
            ("name".to_string(), Value::Str(region.name.clone())),
            ("rect".to_string(), rect_value(region.rect)?),
            (
                "items".to_string(),
                Value::List(
                    region
                        .items
                        .iter()
                        .map(box_value)
                        .collect::<Result<Vec<_>>>()?,
                ),
            ),
        ],
    }))
}

fn box_value(item: &BoxItem) -> Result<Value> {
    match item {
        BoxItem::TextBlock(block) => text_block_value(block),
        BoxItem::Line(line) => line_value(line),
        BoxItem::TextRun(run) => text_run_value(run),
        BoxItem::InlineBox(inline) => inline_box_value(inline),
        BoxItem::PathRun(run) => path_run_value(run),
        BoxItem::ImageRun(run) => image_run_value(run),
        BoxItem::Image(image) => image_value(image),
        BoxItem::Path(path) => path_value(path),
        BoxItem::Table(table) => table_value(table),
        BoxItem::Group(group) => group_value(group),
    }
}

fn text_block_value(block: &crate::psm::TextBlock) -> Result<Value> {
    let mut fields = vec![("id".to_string(), Value::Str(block.id.clone()))];
    if let Some(role) = &block.role {
        fields.push(("role".to_string(), Value::Str(role.clone())));
    }
    fields.push(("rect".to_string(), rect_value(block.rect)?));
    fields.push((
        "lines".to_string(),
        Value::List(
            block
                .lines
                .iter()
                .map(line_value)
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    if let Some(style) = &block.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    if let Some(grid) = &block.character_grid {
        fields.push(("character_grid".to_string(), grid_value(grid)?));
    }
    if let Some(layer) = &block.layer {
        fields.push(("layer".to_string(), Value::Str(layer.clone())));
    }
    Ok(Value::Form(Form {
        name: "text_block".to_string(),
        fields,
    }))
}

fn line_value(line: &Line) -> Result<Value> {
    let mut fields = vec![
        ("id".to_string(), Value::Str(line.id.clone())),
        ("baseline".to_string(), point_value(&line.baseline)?),
        ("size".to_string(), size_value(line.size)?),
        (
            "items".to_string(),
            Value::List(
                line.items
                    .iter()
                    .map(run_value)
                    .collect::<Result<Vec<_>>>()?,
            ),
        ),
    ];
    if let Some(align) = line.align {
        fields.push(("align".to_string(), word_or_quoted(alignment_word(align))));
    }
    Ok(Value::Form(Form {
        name: "line".to_string(),
        fields,
    }))
}

fn run_value(run: &Run) -> Result<Value> {
    match run {
        Run::TextRun(text_run) => text_run_value(text_run),
        Run::InlineBox(inline) => inline_box_value(inline),
        Run::PathRun(path_run) => path_run_value(path_run),
        Run::ImageRun(image_run) => image_run_value(image_run),
    }
}

fn text_run_value(run: &TextRun) -> Result<Value> {
    let mut fields = vec![
        ("id".to_string(), Value::Str(run.id.clone())),
        ("font".to_string(), Value::Str(run.font.clone())),
        ("size".to_string(), num_f64(run.size)?),
    ];
    if let Some(text) = &run.text {
        fields.push(("text".to_string(), Value::Str(text.clone())));
    }
    if let Some(glyphs) = &run.glyphs {
        fields.push((
            "glyphs".to_string(),
            Value::List(glyphs.iter().map(|glyph| num_i64(*glyph)).collect()),
        ));
    }
    if let Some(advances) = &run.advances {
        fields.push((
            "advances".to_string(),
            Value::List(
                advances
                    .iter()
                    .map(|advance| num_f64(*advance))
                    .collect::<Result<Vec<_>>>()?,
            ),
        ));
    }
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
    if let Some(style) = &run.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    if let Some(decorations) = &run.decorations {
        fields.push((
            "decorations".to_string(),
            syntax::json_to_value(&serde_json::to_value(decorations)?),
        ));
    }
    Ok(Value::Form(Form {
        name: "text_run".to_string(),
        fields,
    }))
}

fn inline_box_value(inline: &crate::psm::InlineBox) -> Result<Value> {
    let mut fields = vec![
        ("id".to_string(), Value::Str(inline.id.clone())),
        ("rect".to_string(), rect_value(inline.rect)?),
    ];
    if let Some(children) = &inline.children {
        fields.push((
            "children".to_string(),
            Value::List(children.iter().map(box_value).collect::<Result<Vec<_>>>()?),
        ));
    }
    if let Some(style) = &inline.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    Ok(Value::Form(Form {
        name: "inline_box".to_string(),
        fields,
    }))
}

fn path_run_value(run: &crate::psm::PathRun) -> Result<Value> {
    let mut fields = vec![("id".to_string(), Value::Str(run.id.clone()))];
    if let Some(rect) = run.rect {
        fields.push(("rect".to_string(), rect_value(rect)?));
    }
    fields.push((
        "path".to_string(),
        Value::List(
            run.path
                .iter()
                .map(path_command_value)
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    if let Some(style) = &run.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    Ok(Value::Form(Form {
        name: "path_run".to_string(),
        fields,
    }))
}

fn image_ref_value(image: &crate::common::ImageRef) -> Result<Value> {
    let mut fields = vec![("resource".to_string(), Value::Str(image.resource.clone()))];
    if let Some(alt) = &image.alt {
        fields.push(("alt".to_string(), Value::Str(alt.clone())));
    }
    if let Some(width) = image.width {
        fields.push(("width".to_string(), num_f64(width)?));
    }
    if let Some(height) = image.height {
        fields.push(("height".to_string(), num_f64(height)?));
    }
    Ok(Value::Map(fields))
}

fn image_run_value(run: &crate::psm::ImageRun) -> Result<Value> {
    Ok(Value::Form(Form {
        name: "image_run".to_string(),
        fields: vec![
            ("id".to_string(), Value::Str(run.id.clone())),
            ("rect".to_string(), rect_value(run.rect)?),
            ("image".to_string(), image_ref_value(&run.image)?),
        ],
    }))
}

fn image_value(image: &crate::psm::Image) -> Result<Value> {
    let mut fields = vec![("id".to_string(), Value::Str(image.id.clone()))];
    if let Some(role) = &image.role {
        fields.push(("role".to_string(), Value::Str(role.clone())));
    }
    fields.push(("rect".to_string(), rect_value(image.rect)?));
    fields.push(("image".to_string(), image_ref_value(&image.image)?));
    if let Some(style) = &image.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    Ok(Value::Form(Form {
        name: "image".to_string(),
        fields,
    }))
}

fn path_value(path: &crate::psm::Path) -> Result<Value> {
    let mut fields = vec![("id".to_string(), Value::Str(path.id.clone()))];
    if let Some(role) = &path.role {
        fields.push(("role".to_string(), Value::Str(role.clone())));
    }
    if let Some(rect) = path.rect {
        fields.push(("rect".to_string(), rect_value(rect)?));
    }
    fields.push((
        "path".to_string(),
        Value::List(
            path.path
                .iter()
                .map(path_command_value)
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    if let Some(style) = &path.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    Ok(Value::Form(Form {
        name: "path".to_string(),
        fields,
    }))
}

fn table_value(table: &crate::psm::Table) -> Result<Value> {
    let mut fields = vec![("id".to_string(), Value::Str(table.id.clone()))];
    if let Some(role) = &table.role {
        fields.push(("role".to_string(), Value::Str(role.clone())));
    }
    fields.push(("rect".to_string(), rect_value(table.rect)?));
    fields.push((
        "rows".to_string(),
        Value::List(
            table
                .rows
                .iter()
                .map(row_value)
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    if let Some(style) = &table.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    Ok(Value::Form(Form {
        name: "table".to_string(),
        fields,
    }))
}

fn row_value(row: &crate::psm::TableRow) -> Result<Value> {
    Ok(Value::Form(Form {
        name: "row".to_string(),
        fields: vec![
            ("id".to_string(), Value::Str(row.id.clone())),
            (
                "cells".to_string(),
                Value::List(
                    row.cells
                        .iter()
                        .map(cell_value)
                        .collect::<Result<Vec<_>>>()?,
                ),
            ),
        ],
    }))
}

fn cell_value(cell: &crate::psm::TableCell) -> Result<Value> {
    let mut fields = vec![
        ("id".to_string(), Value::Str(cell.id.clone())),
        ("rect".to_string(), rect_value(cell.rect)?),
    ];
    if let Some(items) = &cell.items {
        fields.push((
            "items".to_string(),
            Value::List(items.iter().map(box_value).collect::<Result<Vec<_>>>()?),
        ));
    }
    if let Some(colspan) = cell.colspan {
        fields.push(("colspan".to_string(), num_u32(colspan)));
    }
    if let Some(rowspan) = cell.rowspan {
        fields.push(("rowspan".to_string(), num_u32(rowspan)));
    }
    Ok(Value::Form(Form {
        name: "cell".to_string(),
        fields,
    }))
}

fn group_value(group: &crate::psm::Group) -> Result<Value> {
    let mut fields = vec![("id".to_string(), Value::Str(group.id.clone()))];
    if let Some(role) = &group.role {
        fields.push(("role".to_string(), Value::Str(role.clone())));
    }
    fields.push(("rect".to_string(), rect_value(group.rect)?));
    fields.push((
        "children".to_string(),
        Value::List(
            group
                .children
                .iter()
                .map(box_value)
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    if let Some(style) = &group.style {
        fields.push(("style".to_string(), style_value(style)?));
    }
    Ok(Value::Form(Form {
        name: "group".to_string(),
        fields,
    }))
}

fn flow_value(flow: &Flow) -> Value {
    word_or_quoted(&flow.to_string())
}

fn content_ref_value(reference: &ContentRef) -> Value {
    match reference {
        ContentRef::Id(id) => Value::Str(id.clone()),
        ContentRef::Node { node, offset_range } => {
            let mut fields = Vec::new();
            if let Some(node) = node {
                fields.push(("node".to_string(), Value::Str(node.clone())));
            }
            if let Some(range) = offset_range {
                fields.push(("offset_range".to_string(), range_value(*range)));
            }
            Value::Map(fields)
        }
    }
}

fn stream_value(stream: &Stream) -> Result<Value> {
    let mut fields = vec![
        ("id".to_string(), Value::Str(stream.id.clone())),
        ("flow".to_string(), flow_value(&stream.flow)),
    ];
    if let Some(source) = &stream.source {
        fields.push(("source".to_string(), content_ref_value(source)));
    }
    fields.push((
        "fragments".to_string(),
        Value::List(
            stream
                .fragments
                .iter()
                .map(fragment_value)
                .collect::<Result<Vec<_>>>()?,
        ),
    ));
    Ok(Value::Form(Form {
        name: "stream".to_string(),
        fields,
    }))
}

fn fragment_value(fragment: &Fragment) -> Result<Value> {
    let mut fields = Vec::new();
    if let Some(id) = &fragment.id {
        fields.push(("id".to_string(), Value::Str(id.clone())));
    }
    fields.push(("page".to_string(), num_u32(fragment.page)));
    fields.push(("region".to_string(), Value::Str(fragment.region.clone())));
    fields.push(("item_range".to_string(), range_value(fragment.item_range)));
    fields.push((
        "break".to_string(),
        Value::Word(break_kind_word(fragment.break_kind).to_string()),
    ));
    if let Some(continuation) = fragment.continuation {
        fields.push(("continuation".to_string(), Value::Bool(continuation)));
    }
    Ok(Value::Form(Form {
        name: "fragment".to_string(),
        fields,
    }))
}

fn anchor_source_value(source: &crate::psm::AnchorSource) -> Value {
    Value::Map(vec![
        ("node".to_string(), Value::Str(source.node.clone())),
        ("offset_range".to_string(), range_value(source.offset_range)),
    ])
}

fn anchor_value(anchor: &Anchor) -> Result<Value> {
    let mut fields = Vec::new();
    if let Some(id) = &anchor.id {
        fields.push(("id".to_string(), Value::Str(id.clone())));
    }
    fields.push(("source".to_string(), anchor_source_value(&anchor.source)));
    fields.push(("page".to_string(), num_u32(anchor.page)));
    fields.push(("box".to_string(), Value::Str(anchor.box_id.clone())));
    if let Some(range) = anchor.glyph_range {
        fields.push(("glyph_range".to_string(), range_value(range)));
    }
    fields.push((
        "kind".to_string(),
        Value::Word(anchor_kind_word(anchor.kind).to_string()),
    ));
    Ok(Value::Form(Form {
        name: "anchor".to_string(),
        fields,
    }))
}

fn struct_node_value(node: &StructNode) -> Result<Value> {
    let mut fields = vec![
        ("id".to_string(), Value::Str(node.id.clone())),
        ("role".to_string(), Value::Str(node.role.clone())),
        (
            "namespace".to_string(),
            Value::Word(namespace_word(node.namespace).to_string()),
        ),
        (
            "children".to_string(),
            Value::List(
                node.children
                    .iter()
                    .map(|child| match child {
                        StructChild::Node(child) => struct_node_value(child),
                        StructChild::BoxRef(box_ref) => Ok(Value::Form(Form {
                            name: "box_ref".to_string(),
                            fields: vec![("box".to_string(), Value::Str(box_ref.box_id.clone()))],
                        })),
                    })
                    .collect::<Result<Vec<_>>>()?,
            ),
        ),
    ];
    if let Some(alt) = &node.alt {
        fields.push(("alt".to_string(), Value::Str(alt.clone())));
    }
    if let Some(actual_text) = &node.actual_text {
        fields.push(("actual_text".to_string(), Value::Str(actual_text.clone())));
    }
    if let Some(lang) = &node.lang {
        fields.push(("lang".to_string(), Value::Str(lang.clone())));
    }
    Ok(Value::Form(Form {
        name: "structure".to_string(),
        fields,
    }))
}

fn annotation_value(annotation: &PlacedAnnotation) -> Result<Value> {
    let mut fields = vec![
        (
            "annotation".to_string(),
            Value::Str(annotation.annotation.clone()),
        ),
        ("kind".to_string(), word_or_quoted(&annotation.kind)),
    ];
    if let Some(layer) = &annotation.layer {
        fields.push(("layer".to_string(), Value::Str(layer.clone())));
    }
    fields.push(("anchor".to_string(), Value::Str(annotation.anchor.clone())));
    if let Some(range) = annotation.base_range {
        fields.push(("base_range".to_string(), range_value(range)));
    }
    fields.push(("lane".to_string(), word_or_quoted(&annotation.lane)));
    fields.push(("rect".to_string(), rect_value(annotation.rect)?));
    if let Some(orientation) = annotation.orientation {
        fields.push((
            "orientation".to_string(),
            Value::Word(orientation_word(orientation).to_string()),
        ));
    }
    if let Some(continuation) = annotation.continuation {
        fields.push(("continuation".to_string(), Value::Bool(continuation)));
    }
    Ok(Value::Form(Form {
        name: "annotation".to_string(),
        fields,
    }))
}

fn diagnostic_value(diagnostic: &Diagnostic) -> Result<Value> {
    let mut fields = vec![
        ("code".to_string(), word_or_quoted(&diagnostic.code)),
        (
            "severity".to_string(),
            Value::Word(severity_word(diagnostic.severity).to_string()),
        ),
        (
            "message".to_string(),
            Value::Str(diagnostic.message.clone()),
        ),
    ];
    if let Some(source) = &diagnostic.source {
        fields.push(("source".to_string(), diagnostic_source_value(source)?));
    }
    Ok(Value::Form(Form {
        name: "diagnostic".to_string(),
        fields,
    }))
}

fn diagnostic_source_value(source: &DiagnosticSource) -> Result<Value> {
    match source {
        DiagnosticSource::Text(text) => Ok(Value::Str(text.clone())),
        DiagnosticSource::Structured(input) => {
            Ok(syntax::json_to_value(&serde_json::to_value(input)?))
        }
    }
}
