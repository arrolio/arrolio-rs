//! LayoutSpec language ("loom"): human-readable textual syntax for the
//! layout language.
//!
//! The projection is lossless: `parse(print(spec)) == spec`, and `print` is
//! canonical and deterministic. Field names match the JSON contract; bare
//! words project to JSON strings, and the shared geometry constructors
//! (`size(width, height)`, `grid(char_pitch, line_pitch, chars_per_line,
//! lines_per_page)`, `rect(...)`, `point(...)`, `range(...)`, path commands)
//! are accepted wherever their JSON shape fits. Unknown fields in closed
//! model shapes and unknown forms/constructors are typed diagnostics.

use serde_json::{Map, Value as Json};

use crate::envelope::LAYOUTSPEC_SCHEMA;
use crate::error::{ModelError, Result};
use crate::layoutspec::LayoutSpec;

use super::language_error;
use super::syntax::{self, object_from_fields, required_field, Form, Value};

/// Top-level LayoutSpec fields in canonical printing order.
const ROOT_FIELDS: [&str; 9] = [
    "page_masters",
    "styles",
    "rules",
    "streams",
    "annotation_lanes",
    "generated",
    "layers",
    "hierarchy",
    "publication",
];

const PAGE_MASTER_FIELDS: [&str; 7] = [
    "size",
    "margins",
    "bleed",
    "regions",
    "columns",
    "character_grid",
    "furniture",
];
const PAGE_SIZE_FIELDS: [&str; 2] = ["width", "height"];
const BOX_EDGES_FIELDS: [&str; 6] = ["top", "right", "bottom", "left", "start", "end"];
const LENGTH_FIELDS: [&str; 2] = ["value", "unit"];
const REGION_FIELDS: [&str; 5] = ["name", "side", "extent", "margin", "alignment"];
const COLUMNS_FIELDS: [&str; 4] = ["count", "gap", "width", "rule"];
const COLUMN_RULE_FIELDS: [&str; 3] = ["width", "color", "style"];
const CHARACTER_GRID_FIELDS: [&str; 4] = [
    "char_pitch",
    "line_pitch",
    "chars_per_line",
    "lines_per_page",
];
const FURNITURE_FIELDS: [&str; 7] = [
    "writing_mode",
    "frame",
    "column_rules",
    "fish_tail",
    "leaf_center",
    "running_head",
    "colophon",
];
const FRAME_FIELDS: [&str; 5] = ["inset", "stroke_width", "double", "gap", "color"];
const COLUMN_RULES_FIELDS: [&str; 5] = ["enabled", "count", "width", "inset", "color"];
const FISH_TAIL_FIELDS: [&str; 3] = ["position", "size", "filled"];
const LEAF_CENTER_FIELDS: [&str; 4] = ["width", "side", "text", "size"];
const RUNNING_HEAD_FIELDS: [&str; 4] = ["text", "volume", "size", "align"];
const COLOPHON_FIELDS: [&str; 4] = ["corner", "rect", "text", "size"];
const STYLE_SPACE_FIELDS: [&str; 2] = ["before", "after"];
const STYLE_BREAKS_FIELDS: [&str; 3] = ["before", "after", "inside"];
const STYLE_KEEP_FIELDS: [&str; 6] = [
    "with_next",
    "together",
    "first",
    "last",
    "widows",
    "orphans",
];
const RULE_FIELDS: [&str; 2] = ["selector", "style"];
const STREAM_FIELDS: [&str; 2] = ["flow", "target"];
const LANE_FIELDS: [&str; 6] = [
    "lane",
    "size_ratio",
    "gap",
    "orientation",
    "collision",
    "allow_break",
];
const COUNTER_FIELDS: [&str; 3] = ["name", "style", "initial"];
const STRING_SET_FIELDS: [&str; 3] = ["name", "selector", "value"];
const BOOKMARK_FIELDS: [&str; 3] = ["selector", "level", "label"];
const LAYER_FIELDS: [&str; 4] = ["id", "name", "default", "conditions"];
const HIERARCHY_FIELDS: [&str; 1] = ["levels"];
const HIERARCHY_LEVEL_FIELDS: [&str; 8] = [
    "name",
    "label",
    "numbering",
    "prefix",
    "suffix",
    "toc",
    "page_template",
    "style",
];

/// Parses the LayoutSpec language into a typed `LayoutSpec`.
pub fn parse(input: &str) -> Result<LayoutSpec> {
    let document = syntax::parse_document(input).map_err(|error| match error {
        ModelError::Language {
            line,
            column,
            message,
        } => ModelError::Language {
            line,
            column,
            message: format!("layoutspec: {message}"),
        },
        other => other,
    })?;
    if document.dialect != "layoutspec" {
        return Err(language_error(format!(
            "expected `layoutspec` dialect, got `{}`",
            document.dialect
        )));
    }
    let fields = object_from_fields(&document.fields, &ROOT_FIELDS, &reject_form)?;
    let mut root = Map::new();
    root.insert(
        "schema".to_string(),
        Json::String(LAYOUTSPEC_SCHEMA.to_string()),
    );
    root.insert(
        "schema_version".to_string(),
        Json::String(document.version.clone()),
    );
    root.insert(
        "page_masters".to_string(),
        required_field(&fields, "page_masters")?,
    );
    for key in ROOT_FIELDS {
        if key == "page_masters" {
            continue;
        }
        if let Some(value) = fields.get(key) {
            root.insert(key.to_string(), value.clone());
        }
    }
    let json = Json::Object(root);
    validate_document(&json)?;
    serde_json::from_value(json)
        .map_err(|error| language_error(format!("invalid layoutspec model: {error}")))
}

/// Prints a `LayoutSpec` in the canonical LayoutSpec language.
pub fn print(spec: &LayoutSpec) -> Result<String> {
    let json = serde_json::to_value(spec)?;
    let object = json
        .as_object()
        .ok_or_else(|| language_error("LayoutSpec does not serialize to an object"))?;
    let mut fields = Vec::new();
    for key in ROOT_FIELDS {
        if let Some(value) = object.get(key) {
            fields.push((key.to_string(), print_value(value)?));
        }
    }
    let root = syntax::Document {
        dialect: "layoutspec".to_string(),
        version: spec.schema_version.clone(),
        fields,
    };
    Ok(syntax::print_document(&root))
}

fn reject_form(form: &Form) -> Result<Json> {
    Err(language_error(format!(
        "unknown LayoutSpec form `{}`",
        form.name
    )))
}

/// Converts a JSON value to the generic syntax tree, spelling recognized
/// constructor shapes (`size`, `grid`) as calls and sorting object keys so
/// printing is canonical regardless of map insertion order.
fn print_value(json: &Json) -> Result<Value> {
    match json {
        Json::Object(map) => {
            if let Some(call) = constructor_call(map) {
                return Ok(call);
            }
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut fields = Vec::with_capacity(keys.len());
            for key in keys {
                if let Some(value) = map.get(key) {
                    fields.push((key.clone(), print_value(value)?));
                }
            }
            Ok(Value::Map(fields))
        }
        Json::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(print_value(item)?);
            }
            Ok(Value::List(out))
        }
        other => Ok(syntax::json_to_value(other)),
    }
}

fn constructor_call(map: &Map<String, Json>) -> Option<Value> {
    if map.len() == CHARACTER_GRID_FIELDS.len()
        && map
            .keys()
            .all(|key| CHARACTER_GRID_FIELDS.contains(&key.as_str()))
    {
        return numeric_call(
            "grid",
            [
                map.get("char_pitch")?,
                map.get("line_pitch")?,
                map.get("chars_per_line")?,
                map.get("lines_per_page")?,
            ],
        );
    }
    if map.len() == PAGE_SIZE_FIELDS.len()
        && map.contains_key("width")
        && map.contains_key("height")
    {
        return numeric_call("size", [map.get("width")?, map.get("height")?]);
    }
    None
}

fn numeric_call<const N: usize>(name: &str, args: [&Json; N]) -> Option<Value> {
    let mut numbers = Vec::with_capacity(N);
    for arg in args {
        numbers.push(Value::Num(arg.as_number()?.clone()));
    }
    Some(Value::Call(name.to_string(), numbers))
}

fn check_fields(value: &Json, allowed: &[&str], what: &str) -> Result<()> {
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(language_error(format!("unknown {what} field `{key}`")));
        }
    }
    Ok(())
}

/// Rejects unknown fields in the closed LayoutSpec shapes. Open shapes
/// (`styles` values, `generated`, `targets` items, `publication`, arbitrary
/// maps) keep unknown content, which the model preserves in its `extra` maps.
fn validate_document(root: &Json) -> Result<()> {
    let Some(map) = root.as_object() else {
        return Ok(());
    };
    if let Some(value) = map.get("page_masters") {
        validate_page_masters(value)?;
    }
    if let Some(styles) = map.get("styles").and_then(Json::as_object) {
        for style in styles.values() {
            validate_style(style)?;
        }
    }
    if let Some(rules) = map.get("rules").and_then(Json::as_array) {
        for rule in rules {
            check_fields(rule, &RULE_FIELDS, "rule")?;
            if let Some(style) = rule.get("style") {
                validate_style(style)?;
            }
        }
    }
    if let Some(streams) = map.get("streams").and_then(Json::as_array) {
        for stream in streams {
            check_fields(stream, &STREAM_FIELDS, "stream")?;
        }
    }
    if let Some(lanes) = map.get("annotation_lanes").and_then(Json::as_object) {
        for lane in lanes.values() {
            check_fields(lane, &LANE_FIELDS, "lane")?;
            if let Some(gap) = lane.get("gap") {
                validate_length(gap)?;
            }
        }
    }
    if let Some(value) = map.get("generated") {
        validate_generated(value)?;
    }
    if let Some(layers) = map.get("layers").and_then(Json::as_array) {
        for layer in layers {
            check_fields(layer, &LAYER_FIELDS, "layer")?;
        }
    }
    if let Some(hierarchy) = map.get("hierarchy") {
        check_fields(hierarchy, &HIERARCHY_FIELDS, "hierarchy")?;
        if let Some(levels) = hierarchy.get("levels").and_then(Json::as_array) {
            for level in levels {
                check_fields(level, &HIERARCHY_LEVEL_FIELDS, "hierarchy level")?;
            }
        }
    }
    Ok(())
}

fn validate_page_masters(value: &Json) -> Result<()> {
    let Some(masters) = value.as_object() else {
        return Ok(());
    };
    for master in masters.values() {
        check_fields(master, &PAGE_MASTER_FIELDS, "page master")?;
        let Some(map) = master.as_object() else {
            continue;
        };
        if let Some(size) = map.get("size") {
            if size.is_object() {
                check_fields(size, &PAGE_SIZE_FIELDS, "page size")?;
            }
        }
        for key in ["margins", "bleed"] {
            if let Some(margins) = map.get(key) {
                validate_margins(margins)?;
            }
        }
        if let Some(regions) = map.get("regions").and_then(Json::as_object) {
            for region in regions.values() {
                check_fields(region, &REGION_FIELDS, "region")?;
                for key in ["extent", "margin"] {
                    if let Some(length) = region.get(key) {
                        validate_length(length)?;
                    }
                }
            }
        }
        if let Some(columns) = map.get("columns") {
            check_fields(columns, &COLUMNS_FIELDS, "columns")?;
            if let Some(columns) = columns.as_object() {
                for key in ["gap", "width"] {
                    if let Some(length) = columns.get(key) {
                        validate_length(length)?;
                    }
                }
                if let Some(rule) = columns.get("rule") {
                    check_fields(rule, &COLUMN_RULE_FIELDS, "column rule")?;
                    if let Some(width) = rule.get("width") {
                        validate_length(width)?;
                    }
                }
            }
        }
        if let Some(grid) = map.get("character_grid") {
            check_fields(grid, &CHARACTER_GRID_FIELDS, "character grid")?;
        }
        if let Some(furniture) = map.get("furniture") {
            validate_furniture(furniture)?;
        }
    }
    Ok(())
}

fn validate_furniture(value: &Json) -> Result<()> {
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    check_fields(value, &FURNITURE_FIELDS, "furniture")?;
    if let Some(frame) = map.get("frame") {
        check_fields(frame, &FRAME_FIELDS, "frame")?;
        if let Some(inset) = frame.get("inset") {
            validate_length(inset)?;
        }
    }
    if let Some(rules) = map.get("column_rules") {
        check_fields(rules, &COLUMN_RULES_FIELDS, "column rules")?;
        if let Some(inset) = rules.get("inset") {
            validate_length(inset)?;
        }
    }
    if let Some(fish) = map.get("fish_tail") {
        check_fields(fish, &FISH_TAIL_FIELDS, "fish tail")?;
    }
    if let Some(leaf) = map.get("leaf_center") {
        check_fields(leaf, &LEAF_CENTER_FIELDS, "leaf center")?;
    }
    if let Some(head) = map.get("running_head") {
        check_fields(head, &RUNNING_HEAD_FIELDS, "running head")?;
    }
    if let Some(colophon) = map.get("colophon") {
        check_fields(colophon, &COLOPHON_FIELDS, "colophon")?;
    }
    Ok(())
}

fn validate_margins(value: &Json) -> Result<()> {
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    if map.contains_key("value") || map.contains_key("unit") {
        check_fields(value, &LENGTH_FIELDS, "length")?;
    } else {
        check_fields(value, &BOX_EDGES_FIELDS, "margins")?;
        for edge in map.values() {
            validate_length(edge)?;
        }
    }
    Ok(())
}

fn validate_length(value: &Json) -> Result<()> {
    if let Some(map) = value.as_object() {
        if map.contains_key("value") || map.contains_key("unit") {
            check_fields(value, &LENGTH_FIELDS, "length")?;
        }
    }
    Ok(())
}

fn validate_style(value: &Json) -> Result<()> {
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    for key in ["size", "leading"] {
        if let Some(length) = map.get(key) {
            validate_length(length)?;
        }
    }
    if let Some(indent) = map.get("indent") {
        if let Some(indent_map) = indent.as_object() {
            if indent_map.contains_key("value") || indent_map.contains_key("unit") {
                check_fields(indent, &LENGTH_FIELDS, "length")?;
            }
        }
    }
    if let Some(space) = map.get("space") {
        check_fields(space, &STYLE_SPACE_FIELDS, "style space")?;
        if let Some(space) = space.as_object() {
            for length in space.values() {
                validate_length(length)?;
            }
        }
    }
    if let Some(breaks) = map.get("breaks") {
        check_fields(breaks, &STYLE_BREAKS_FIELDS, "style breaks")?;
    }
    if let Some(keep) = map.get("keep") {
        check_fields(keep, &STYLE_KEEP_FIELDS, "style keep")?;
    }
    Ok(())
}

fn validate_generated(value: &Json) -> Result<()> {
    let Some(map) = value.as_object() else {
        return Ok(());
    };
    for key in ["counters", "string_set", "bookmarks"] {
        let Some(items) = map.get(key).and_then(Json::as_array) else {
            continue;
        };
        let allowed: &[&str] = match key {
            "counters" => &COUNTER_FIELDS,
            "string_set" => &STRING_SET_FIELDS,
            _ => &BOOKMARK_FIELDS,
        };
        for item in items {
            check_fields(item, allowed, key)?;
        }
    }
    Ok(())
}
