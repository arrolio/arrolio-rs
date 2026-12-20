//! Ruby-flavor LayoutSpec loader model mirroring `Arrolio::LayoutSpec` and
//! `Arrolio::LayoutSpec::Loader`: page templates, style registry, flows,
//! annotation lanes, layers and auxiliary renderer configuration.
//!
//! The v0 schema model lives in [`crate::layoutspec`]; this module mirrors
//! the Ruby flavor `layout_spec.yml` projection (`default_page_template`,
//! `page_templates`, `styles`, `flows`, `font_paths`, `header_footer`,
//! `cover_logo`, `font_manifest`, `annotation_lanes`, `layers`).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::common::{CharacterGrid, HierarchySchema};
use crate::error::{ModelError, Result};
use crate::geometry::page_size_pt;
use crate::layoutspec::{ClassicalFurniture, Columns, Generated, PageSize, PageSizeName};
use crate::style::{ruby_to_f, ruby_to_i, Definition, Registry};

pub const MM_TO_PT: f64 = 2.83464567;
pub const CM_TO_PT: f64 = 28.3464567;
pub const IN_TO_PT: f64 = 72.0;
pub const PT_TO_PT: f64 = 1.0;
pub const PX_TO_PT: f64 = 0.75;

/// Parses a layout length: bare numbers are points; strings accept
/// `mm`, `cm`, `in`, `pt`, `px` suffixes or bare digits.
pub fn parse_length(value: &Value) -> Result<f64> {
    match value {
        Value::Number(number) => number
            .as_f64()
            .ok_or_else(|| ModelError::Validation(format!("cannot parse length {number}"))),
        Value::String(text) => {
            for (suffix, factor) in [
                ("mm", MM_TO_PT),
                ("cm", CM_TO_PT),
                ("in", IN_TO_PT),
                ("px", PX_TO_PT),
                ("pt", PT_TO_PT),
            ] {
                if let Some(prefix) = text.strip_suffix(suffix) {
                    if is_digits_dots(prefix) {
                        return Ok(ruby_to_f(prefix) * factor);
                    }
                }
            }
            if is_digits_dots(text) {
                return Ok(ruby_to_f(text));
            }
            Err(ModelError::Validation(format!(
                "cannot parse length {text:?}"
            )))
        }
        other => Err(ModelError::Validation(format!(
            "cannot parse length {}",
            inspect_value(other)
        ))),
    }
}

fn is_digits_dots(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn inspect_value(value: &Value) -> String {
    match value {
        Value::String(text) => format!("{text:?}"),
        Value::Null => "nil".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        other => other.to_string(),
    }
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn value_to_f64(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or(0.0),
        Value::String(text) => ruby_to_f(text),
        Value::Bool(true) => 1.0,
        Value::Bool(false) => 0.0,
        _ => 0.0,
    }
}

fn value_to_i64(value: &Value) -> i64 {
    match value {
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                integer
            } else {
                number.as_f64().unwrap_or(0.0) as i64
            }
        }
        Value::String(text) => ruby_to_i(text),
        _ => 0,
    }
}

fn opt_string(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Null) | None => None,
        Some(value) => Some(value_to_string(value)),
    }
}

/// Resolved page margins in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Margins {
    pub const fn new(top: f64, right: f64, bottom: f64, left: f64) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    pub fn uniform(value: f64) -> Self {
        Self::new(value, value, value, value)
    }
}

impl Default for Margins {
    fn default() -> Self {
        Self::uniform(72.0)
    }
}

/// Region extents (header/footer/side strips) in points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RegionExtents {
    pub before: f64,
    pub after: f64,
    pub start: f64,
    pub end: f64,
}

/// A named rectangle within a page template.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Region {
    pub fn new(name: impl Into<String>, x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            name: name.into(),
            x,
            y,
            width,
            height,
        }
    }

    pub fn area(&self) -> f64 {
        self.width * self.height
    }
}

/// Page geometry template mirroring Ruby `LayoutSpec::PageTemplate`.
/// Coordinates use PDF user space: origin bottom-left, y grows upward.
#[derive(Debug, Clone, PartialEq)]
pub struct PageTemplate {
    pub name: String,
    pub page_size: (f64, f64),
    pub margins: Margins,
    pub region_extents: RegionExtents,
    pub regions: BTreeMap<String, Region>,
    pub character_grid: Option<CharacterGrid>,
    /// Column layout for the template (`columns` in the flavor
    /// `layout_spec.yml`), e.g. the column count driving 界行 rules.
    pub columns: Option<Columns>,
    /// Classical Chinese page furniture (古籍版式): 版框 frame, 界行
    /// column rules, 版心 leaf center, 魚尾 fish tails, 書眉 running head
    /// and 牌記 colophon.
    pub furniture: Option<ClassicalFurniture>,
}

impl PageTemplate {
    pub const LETTER: (f64, f64) = (612.0, 792.0);
    pub const A4: (f64, f64) = (595.276, 841.89);

    pub fn new(name: impl Into<String>) -> Self {
        Self::from_parts(
            name,
            Self::LETTER,
            Margins::default(),
            RegionExtents::default(),
            None,
        )
    }

    pub fn from_parts(
        name: impl Into<String>,
        page_size: (f64, f64),
        margins: Margins,
        region_extents: RegionExtents,
        character_grid: Option<CharacterGrid>,
    ) -> Self {
        let mut template = PageTemplate {
            name: name.into(),
            page_size,
            margins,
            region_extents,
            regions: BTreeMap::new(),
            character_grid,
            columns: None,
            furniture: None,
        };
        template.rebuild_regions();
        template
    }

    pub fn with_page_size(mut self, page_size: (f64, f64)) -> Self {
        self.page_size = page_size;
        self.rebuild_regions();
        self
    }

    pub fn with_margins(mut self, margins: Margins) -> Self {
        self.margins = margins;
        self.rebuild_regions();
        self
    }

    pub fn with_region_extents(mut self, region_extents: RegionExtents) -> Self {
        self.region_extents = region_extents;
        self.rebuild_regions();
        self
    }

    pub fn with_character_grid(mut self, character_grid: Option<CharacterGrid>) -> Self {
        self.character_grid = character_grid;
        self
    }

    /// Sets the template's column layout.
    pub fn with_columns(mut self, columns: Option<Columns>) -> Self {
        self.columns = columns;
        self
    }

    /// Sets the template's classical page furniture.
    pub fn with_furniture(mut self, furniture: Option<ClassicalFurniture>) -> Self {
        self.furniture = furniture;
        self
    }

    fn rebuild_regions(&mut self) {
        let (page_width, page_height) = self.page_size;
        let margins = self.margins;
        let extents = self.region_extents;
        let inner_width = page_width - margins.left - margins.right;
        let inner_height = page_height - margins.top - margins.bottom;
        let mut regions = BTreeMap::new();
        regions.insert(
            "body".to_string(),
            Region::new(
                "body",
                margins.left,
                margins.bottom,
                inner_width,
                inner_height,
            ),
        );
        regions.insert(
            "before".to_string(),
            Region::new(
                "before",
                margins.left,
                page_height - margins.top,
                inner_width,
                extents.before,
            ),
        );
        regions.insert(
            "after".to_string(),
            Region::new(
                "after",
                margins.left,
                margins.bottom - extents.after,
                inner_width,
                extents.after,
            ),
        );
        regions.insert(
            "start".to_string(),
            Region::new(
                "start",
                margins.left,
                margins.bottom + extents.after,
                extents.start,
                inner_height,
            ),
        );
        regions.insert(
            "end".to_string(),
            Region::new(
                "end",
                page_width - margins.right - extents.end,
                margins.bottom + extents.after,
                extents.end,
                inner_height,
            ),
        );
        self.regions = regions;
    }

    pub fn body_region(&self) -> &Region {
        self.regions
            .get("body")
            .expect("body region is always present")
    }

    pub fn region(&self, name: &str) -> Option<&Region> {
        self.regions.get(name)
    }

    pub fn width(&self) -> f64 {
        self.page_size.0
    }

    pub fn height(&self) -> f64 {
        self.page_size.1
    }
}

/// Selects a page template by page parity (odd/even) or a single default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageTemplateSelector {
    pub default_template: String,
    pub odd_template: Option<String>,
    pub even_template: Option<String>,
}

impl PageTemplateSelector {
    pub fn new(default_template: impl Into<String>) -> Self {
        Self {
            default_template: default_template.into(),
            odd_template: None,
            even_template: None,
        }
    }

    pub fn with_odd_template(mut self, name: impl Into<String>) -> Self {
        self.odd_template = Some(name.into());
        self
    }

    pub fn with_even_template(mut self, name: impl Into<String>) -> Self {
        self.even_template = Some(name.into());
        self
    }

    /// Returns the template name for the given 1-based page number.
    pub fn name_for(&self, page_number: u32) -> &str {
        if self.odd_template.is_none() && self.even_template.is_none() {
            return &self.default_template;
        }
        if page_number % 2 == 1 {
            self.odd_template
                .as_deref()
                .unwrap_or(&self.default_template)
        } else {
            self.even_template
                .as_deref()
                .unwrap_or(&self.default_template)
        }
    }

    pub fn alternating(&self) -> bool {
        !(self.odd_template.is_none() && self.even_template.is_none())
    }
}

/// A base length with an independent scale factor (`resolved =
/// base_value * scale_factor`).
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleLength {
    pub base_value: f64,
    pub scale_factor: f64,
}

impl ScaleLength {
    pub fn new(base_value: f64) -> Self {
        Self {
            base_value,
            scale_factor: 1.0,
        }
    }

    pub fn from_parts(base_value: f64, scale_factor: f64) -> Self {
        Self {
            base_value,
            scale_factor,
        }
    }

    pub fn resolved(&self) -> f64 {
        self.base_value * self.scale_factor
    }

    pub fn with_scale(&self, factor: f64) -> Self {
        Self::from_parts(self.base_value, factor)
    }
}

/// An annotation placement track. Data only: adding a kind is a LayoutSpec
/// entry, never an engine edit.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LaneSpec {
    pub lane: Option<String>,
    pub size_ratio: Option<f64>,
    /// Parsed gap in points.
    pub gap: Option<f64>,
    pub orientation: Option<String>,
    pub collision: Option<String>,
    pub allow_break: Option<bool>,
}

impl LaneSpec {
    pub const LANES: [&'static str; 9] = [
        "over",
        "under",
        "inline_after",
        "margin",
        "marks",
        "interlinear",
        "marker",
        "side-line",
        "annotation",
    ];
}

/// A visibility layer for annotations (maps to a PDF OCG layer).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layer {
    pub id: Option<String>,
    pub name: Option<String>,
    pub default: Option<bool>,
    pub conditions: Vec<String>,
}

/// Declares a named content flow into a region.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Flow {
    pub name: Option<String>,
    pub region: Option<String>,
    pub source: Option<String>,
    pub default_style_id: Option<String>,
}

/// The Ruby `Arrolio::LayoutSpec` flavor configuration model.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutSpec {
    pub page_templates: BTreeMap<String, PageTemplate>,
    pub default_page_template: String,
    pub styles: Registry,
    pub flows: BTreeMap<String, Flow>,
    pub font_paths: BTreeMap<String, String>,
    pub header_footer_config: BTreeMap<String, Value>,
    pub cover_logo_config: BTreeMap<String, Value>,
    pub font_manifest_config: BTreeMap<String, Value>,
    pub annotation_lanes: BTreeMap<String, LaneSpec>,
    pub layers: Vec<Layer>,
    /// Optional generated-content declarations (`generated` in the flavor
    /// `layout_spec.yml`, or the schema-side [`Generated`] model).
    pub generated: Option<Generated>,
    /// Optional configurable text hierarchy (`hierarchy` in the flavor
    /// `layout_spec.yml`): drives section heading numbering and TOC display.
    pub hierarchy: Option<HierarchySchema>,
}

impl LayoutSpec {
    pub fn new(
        page_templates: BTreeMap<String, PageTemplate>,
        default_page_template: impl Into<String>,
        styles: Registry,
        flows: BTreeMap<String, Flow>,
    ) -> Result<Self> {
        let default_page_template = default_page_template.into();
        if !page_templates.contains_key(&default_page_template) {
            return Err(ModelError::Validation(format!(
                "Default page template \"{default_page_template}\" is not in page_templates"
            )));
        }
        Ok(Self {
            page_templates,
            default_page_template,
            styles,
            flows,
            font_paths: BTreeMap::new(),
            header_footer_config: BTreeMap::new(),
            cover_logo_config: BTreeMap::new(),
            font_manifest_config: BTreeMap::new(),
            annotation_lanes: BTreeMap::new(),
            layers: Vec::new(),
            generated: None,
            hierarchy: None,
        })
    }

    pub fn with_font_paths(mut self, font_paths: BTreeMap<String, String>) -> Self {
        self.font_paths = font_paths;
        self
    }

    pub fn with_header_footer_config(mut self, config: BTreeMap<String, Value>) -> Self {
        self.header_footer_config = config;
        self
    }

    pub fn with_cover_logo_config(mut self, config: BTreeMap<String, Value>) -> Self {
        self.cover_logo_config = config;
        self
    }

    pub fn with_font_manifest_config(mut self, config: BTreeMap<String, Value>) -> Self {
        self.font_manifest_config = config;
        self
    }

    pub fn with_annotation_lanes(mut self, lanes: BTreeMap<String, LaneSpec>) -> Self {
        self.annotation_lanes = lanes;
        self
    }

    pub fn with_layers(mut self, layers: Vec<Layer>) -> Self {
        self.layers = layers;
        self
    }

    pub fn with_generated(mut self, generated: Option<Generated>) -> Self {
        self.generated = generated;
        self
    }

    /// Sets the configurable text hierarchy schema (`layout_spec.yml`
    /// `hierarchy`).
    pub fn with_hierarchy(mut self, hierarchy: Option<HierarchySchema>) -> Self {
        self.hierarchy = hierarchy;
        self
    }

    /// Resolves a named page template, or the default when `name` is
    /// `None`.
    pub fn page_template(&self, name: Option<&str>) -> Result<&PageTemplate> {
        let key = name.unwrap_or(&self.default_page_template);
        self.page_templates.get(key).ok_or_else(|| {
            let available: Vec<&String> = self.page_templates.keys().collect();
            ModelError::Validation(format!(
                "Unknown page template {key:?}; have: {available:?}"
            ))
        })
    }

    pub fn resolve_style(&self, name: &str) -> Definition {
        self.styles.resolve(name)
    }

    pub fn resolve_style_with_fallback(&self, name: &str, fallback: Definition) -> Definition {
        self.styles.resolve_with_fallback(name, fallback)
    }

    pub fn flow(&self, name: &str) -> Option<&Flow> {
        self.flows.get(name)
    }

    pub fn lane_for(&self, kind: &str) -> Option<&LaneSpec> {
        self.annotation_lanes.get(kind)
    }
}

/// Ruby `Arrolio::LayoutSpec::Loader`.
pub struct Loader;

impl Loader {
    /// Loads a layout spec from a file path (when one exists) or a YAML
    /// document string.
    pub fn load(source: &str) -> Result<LayoutSpec> {
        let value = Self::read_yaml(source)?;
        Self::build_from_hash(&value)
    }

    /// Loads a layout spec from YAML text without checking the filesystem.
    pub fn load_yaml(yaml: &str) -> Result<LayoutSpec> {
        let value = parse_yaml(yaml)?;
        Self::build_from_hash(&normalize_root(value))
    }

    /// Reads a YAML file or parses a YAML string; non-mapping documents
    /// become an empty mapping.
    pub fn read_yaml(source: &str) -> Result<Value> {
        if Path::new(source).exists() {
            let text = std::fs::read_to_string(source).map_err(|error| {
                ModelError::Validation(format!("could not read layout spec {source}: {error}"))
            })?;
            Ok(normalize_root(parse_yaml(&text)?))
        } else {
            Ok(normalize_root(parse_yaml(source)?))
        }
    }

    pub fn build_from_hash(hash: &Value) -> Result<LayoutSpec> {
        let page_templates = build_templates(hash.get("page_templates"))?;
        let default_page_template = match hash.get("default_page_template") {
            Some(value) if !value.is_null() => value_to_string(value),
            _ => page_templates.keys().next().cloned().ok_or_else(|| {
                ModelError::Validation("no page templates in layout spec".to_string())
            })?,
        };
        let styles = crate::style::Loader::load_value(hash.get("styles").unwrap_or(&Value::Null));
        let flows = build_flows(hash.get("flows"));
        let font_paths = build_font_paths(hash.get("font_paths"));
        let header_footer = build_config(hash.get("header_footer"));
        let cover_logo = build_config(hash.get("cover_logo"));
        let font_manifest = build_config(hash.get("font_manifest"));
        let annotation_lanes =
            build_annotation_lanes(hash.get("annotation_lanes").unwrap_or(&Value::Null))?;
        let layers = build_layers(hash.get("layers"));
        let generated = build_generated(hash.get("generated"))?;
        let hierarchy = build_hierarchy(hash.get("hierarchy"))?;

        let mut spec = LayoutSpec::new(page_templates, default_page_template, styles, flows)?;
        spec = spec
            .with_font_paths(font_paths)
            .with_header_footer_config(header_footer)
            .with_cover_logo_config(cover_logo)
            .with_font_manifest_config(font_manifest)
            .with_annotation_lanes(annotation_lanes)
            .with_layers(layers)
            .with_generated(generated)
            .with_hierarchy(hierarchy);
        Ok(spec)
    }
}

fn build_hierarchy(value: Option<&Value>) -> Result<Option<HierarchySchema>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let schema = match value {
        Value::Array(items) => {
            let levels = items
                .iter()
                .map(|item| match item {
                    Value::String(name) => serde_json::json!({ "name": name }),
                    other => other.clone(),
                })
                .collect::<Vec<_>>();
            serde_json::from_value::<HierarchySchema>(serde_json::json!({ "levels": levels }))
        }
        other => serde_json::from_value::<HierarchySchema>(other.clone()),
    }
    .map_err(|error| {
        ModelError::Validation(format!("invalid layout spec hierarchy section: {error}"))
    })?;
    if schema
        .levels
        .iter()
        .any(|level| level.name.trim().is_empty())
    {
        return Err(ModelError::Validation(
            "layout spec hierarchy level name must not be empty".to_string(),
        ));
    }
    Ok(Some(schema))
}

fn build_generated(value: Option<&Value>) -> Result<Option<Generated>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value::<Generated>(value.clone())
            .map(Some)
            .map_err(|error| {
                ModelError::Validation(format!("invalid layout spec generated section: {error}"))
            }),
    }
}

fn parse_yaml(source: &str) -> Result<Value> {
    crate::style::parse_yaml(source)
}

fn normalize_root(value: Value) -> Value {
    if value.is_object() {
        value
    } else {
        Value::Object(Map::new())
    }
}

fn build_templates(value: Option<&Value>) -> Result<BTreeMap<String, PageTemplate>> {
    let mut templates = BTreeMap::new();
    let Some(Value::Object(map)) = value else {
        return Ok(templates);
    };
    for (name, attrs) in map {
        templates.insert(name.clone(), build_template(name, attrs.as_object())?);
    }
    Ok(templates)
}

fn build_template(name: &str, attrs: Option<&Map<String, Value>>) -> Result<PageTemplate> {
    let get = |key: &str| attrs.and_then(|map| map.get(key));
    let page_size = resolve_page_size(get("page_size"));
    let margins = build_margins(attrs)?;
    let region_extents = build_region_extents(get("region_extents"))?;
    let character_grid = build_character_grid(get("character_grid"))?;
    let columns = build_columns(get("columns"))?;
    let furniture = build_furniture(get("furniture"))?;
    Ok(
        PageTemplate::from_parts(name, page_size, margins, region_extents, character_grid)
            .with_columns(columns)
            .with_furniture(furniture),
    )
}

fn build_columns(value: Option<&Value>) -> Result<Option<Columns>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|error| {
                ModelError::Validation(format!("invalid page template columns: {error}"))
            }),
    }
}

fn build_furniture(value: Option<&Value>) -> Result<Option<ClassicalFurniture>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|error| {
                ModelError::Validation(format!("invalid page template furniture: {error}"))
            }),
    }
}

fn named_page_size(name: &str) -> Option<(f64, f64)> {
    let named = match name.to_ascii_uppercase().as_str() {
        "A3" => PageSizeName::A3,
        "A4" => PageSizeName::A4,
        "A5" => PageSizeName::A5,
        "A6" => PageSizeName::A6,
        "LETTER" => PageSizeName::Letter,
        "LEGAL" => PageSizeName::Legal,
        "TABLOID" => PageSizeName::Tabloid,
        _ => return None,
    };
    Some(page_size_pt(&PageSize::Named(named)))
}

fn resolve_page_size(value: Option<&Value>) -> (f64, f64) {
    match value {
        Some(Value::String(name)) => named_page_size(name).unwrap_or(PageTemplate::LETTER),
        Some(Value::Array(items)) => {
            let width = items.first().map(value_to_f64).unwrap_or(0.0);
            let height = items.get(1).map(value_to_f64).unwrap_or(0.0);
            (width, height)
        }
        _ => PageTemplate::LETTER,
    }
}

fn build_margins(attrs: Option<&Map<String, Value>>) -> Result<Margins> {
    let Some(margins) = attrs.and_then(|map| map.get("margins")) else {
        // Ruby `Loader.build_margins` falls back to `PageTemplate::LETTER.first`.
        return Ok(Margins::uniform(PageTemplate::LETTER.0));
    };
    if margins.is_null() {
        return Ok(Margins::uniform(PageTemplate::LETTER.0));
    }
    match margins {
        Value::Number(_) | Value::String(_) => Ok(Margins::uniform(parse_length(margins)?)),
        Value::Object(map) => {
            let mut parsed: BTreeMap<String, f64> = BTreeMap::new();
            for (key, value) in map {
                parsed.insert(key.clone(), parse_length(value)?);
            }
            let all = parsed.get("all").copied();
            Ok(Margins {
                top: parsed.get("top").copied().or(all).unwrap_or(72.0),
                right: parsed.get("right").copied().or(all).unwrap_or(72.0),
                bottom: parsed.get("bottom").copied().or(all).unwrap_or(72.0),
                left: parsed.get("left").copied().or(all).unwrap_or(72.0),
            })
        }
        _ => Err(ModelError::Validation(
            "margins must be number/string/hash".to_string(),
        )),
    }
}

fn build_region_extents(value: Option<&Value>) -> Result<RegionExtents> {
    let mut extents = RegionExtents::default();
    let Some(Value::Object(map)) = value else {
        return Ok(extents);
    };
    for (key, raw) in map {
        let parsed = parse_length(raw)?;
        match key.as_str() {
            "before" => extents.before = parsed,
            "after" => extents.after = parsed,
            "start" => extents.start = parsed,
            "end" => extents.end = parsed,
            _ => {}
        }
    }
    Ok(extents)
}

fn build_character_grid(value: Option<&Value>) -> Result<Option<CharacterGrid>> {
    let Some(Value::Object(map)) = value else {
        return Ok(None);
    };
    let required = |key: &str| -> Result<&Value> {
        map.get(key)
            .ok_or_else(|| ModelError::Validation(format!("character_grid is missing {key}")))
    };
    let char_pitch = parse_length(required("char_pitch")?)?;
    let line_pitch = parse_length(required("line_pitch")?)?;
    let chars_per_line = value_to_i64(required("chars_per_line")?);
    let lines_per_page = value_to_i64(required("lines_per_page")?);
    Ok(Some(CharacterGrid {
        char_pitch,
        line_pitch,
        chars_per_line: u32::try_from(chars_per_line).unwrap_or(0),
        lines_per_page: u32::try_from(lines_per_page).unwrap_or(0),
    }))
}

fn build_flows(value: Option<&Value>) -> BTreeMap<String, Flow> {
    let mut flows = BTreeMap::new();
    let Some(Value::Object(map)) = value else {
        return flows;
    };
    for (key, raw) in map {
        let flow = match raw.as_object() {
            Some(attrs) => Flow {
                name: opt_string(attrs.get("name")),
                region: opt_string(attrs.get("region")),
                source: opt_string(attrs.get("source")),
                default_style_id: opt_string(attrs.get("default_style_id")),
            },
            None => Flow {
                name: None,
                region: opt_string(Some(raw)),
                source: None,
                default_style_id: None,
            },
        };
        flows.insert(key.clone(), flow);
    }
    flows
}

fn build_font_paths(value: Option<&Value>) -> BTreeMap<String, String> {
    match value {
        Some(Value::Object(map)) => map
            .iter()
            .map(|(key, value)| (key.clone(), value_to_string(value)))
            .collect(),
        _ => BTreeMap::new(),
    }
}

fn build_config(value: Option<&Value>) -> BTreeMap<String, Value> {
    match value {
        Some(Value::Object(map)) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => BTreeMap::new(),
    }
}

fn build_annotation_lanes(value: &Value) -> Result<BTreeMap<String, LaneSpec>> {
    let mut lanes = BTreeMap::new();
    let Some(entries) = value.as_object() else {
        return Ok(lanes);
    };
    let empty = Map::new();
    for (kind, raw) in entries {
        let attrs = raw.as_object().unwrap_or(&empty);
        let lane = opt_string(attrs.get("lane"));
        let size_ratio = attrs
            .get("size_ratio")
            .filter(|value| !value.is_null())
            .map(value_to_f64);
        let gap = match attrs.get("gap") {
            Some(value) if !value.is_null() && !matches!(value, Value::Bool(false)) => {
                Some(parse_length(value)?)
            }
            _ => None,
        };
        let orientation = opt_string(attrs.get("orientation"));
        let collision = opt_string(attrs.get("collision"));
        let allow_break = attrs.get("allow_break").and_then(Value::as_bool);
        lanes.insert(
            kind.clone(),
            LaneSpec {
                lane,
                size_ratio,
                gap,
                orientation,
                collision,
                allow_break,
            },
        );
    }
    Ok(lanes)
}

fn build_layers(value: Option<&Value>) -> Vec<Layer> {
    let mut layers = Vec::new();
    let items: Vec<&Value> = match value {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(other) => vec![other],
    };
    let empty = Map::new();
    for item in items {
        let attrs = item.as_object().unwrap_or(&empty);
        let id = opt_string(attrs.get("id"));
        let name = opt_string(attrs.get("name"));
        let default = attrs.get("default").and_then(Value::as_bool);
        let conditions = match attrs.get("conditions") {
            Some(Value::Array(items)) => items.iter().map(value_to_string).collect(),
            Some(Value::Null) | None => Vec::new(),
            Some(other) => vec![value_to_string(other)],
        };
        layers.push(Layer {
            id,
            name,
            default,
            conditions,
        });
    }
    layers
}
