//! Paged Stream Model (PSM): the layout model / IR between the engine and
//! every renderer. Fully positioned, deterministic, serializable.
//!
//! Canonical geometry: points (1/72 in), origin top-left of the media box,
//! x right, y down.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::{
    CharacterGrid, ContentRef, Direction, Id, ImageRef, IndexRange, PathCommand, Point, Rect, Size,
    Style,
};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, DiagnosticsDocument,
    Severity,
};
use crate::envelope::{SchemaEnvelope, PSM_SCHEMA};
use crate::error::Result;
use crate::layoutspec::Flow;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutDocument {
    pub schema: String,
    pub schema_version: String,
    pub document: DocumentInfo,
    pub pages: Vec<Page>,
    pub streams: Vec<Stream>,
    pub anchors: Vec<Anchor>,
    pub structure: StructNode,
    pub annotations: Vec<PlacedAnnotation>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
    pub title: String,
    pub lang: String,
    pub direction: Direction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
    pub number: u32,
    pub page_master: String,
    pub media_box: Rect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_box: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bleed_box: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<u16>,
    pub regions: Vec<Region>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_grid: Option<CharacterGrid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub name: String,
    pub rect: Rect,
    pub items: Vec<BoxItem>,
}

/// Kernel box union: TextBlock | Line | TextRun | InlineBox | PathRun |
/// ImageRun | Image | Path | Table | Group. `role` names an open construct
/// registry entry where present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BoxItem {
    TextBlock(TextBlock),
    Line(Line),
    TextRun(TextRun),
    InlineBox(InlineBox),
    PathRun(PathRun),
    ImageRun(ImageRun),
    Image(Image),
    Path(Path),
    Table(Table),
    Group(Group),
}

/// Run union: TextRun | InlineBox | PathRun | ImageRun.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Run {
    TextRun(TextRun),
    InlineBox(InlineBox),
    PathRun(PathRun),
    ImageRun(ImageRun),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextBlock {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub rect: Rect,
    pub lines: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_grid: Option<CharacterGrid>,
    /// Optional content layer (visibility set) the block belongs to; the PPS
    /// lowering wraps its ops in a matching `BeginLayer`/`EndLayer` span.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
}

/// Type tag for a PSM [`Line`]: always `"line"` in canonical JSON.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineKind {
    #[default]
    #[serde(rename = "line")]
    Line,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    #[serde(rename = "type", default)]
    pub kind: LineKind,
    pub id: Id,
    pub baseline: Point,
    pub size: Size,
    pub items: Vec<Run>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<crate::common::Alignment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextDirection {
    Ltr,
    Rtl,
    Ttb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    Upright,
    Rotated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextRun {
    pub id: Id,
    pub font: String,
    pub size: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glyphs: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advances: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offsets: Option<Vec<Point>>,
    pub direction: TextDirection,
    pub orientation: Orientation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decorations: Option<Vec<RunDecoration>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InlineBox {
    pub id: Id,
    pub rect: Rect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<BoxItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathRun {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    pub path: Vec<PathCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageRun {
    pub id: Id,
    pub rect: Rect,
    pub image: ImageRef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub rect: Rect,
    pub image: ImageRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Path {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    pub path: Vec<PathCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub rect: Rect,
    pub rows: Vec<TableRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableRow {
    pub id: Id,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableCell {
    pub id: Id,
    pub rect: Rect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<BoxItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colspan: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rowspan: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub rect: Rect,
    pub children: Vec<BoxItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stream {
    pub id: Id,
    pub flow: Flow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ContentRef>,
    pub fragments: Vec<Fragment>,
}

/// How a [`Fragment`] ends: `Page`, `Column` or `Region` when the next
/// fragment of the same stream starts on a new page, column or region; `None`
/// when the fragment is the last in its stream or the next fragment continues
/// in the same region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BreakKind {
    Page,
    Column,
    Region,
    None,
}

/// The join between the stream axis and the page axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fragment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
    pub page: u32,
    pub region: String,
    pub item_range: IndexRange,
    #[serde(rename = "break")]
    pub break_kind: BreakKind,
    /// `true` when this fragment resumes a flowable that was split across
    /// the page boundary (the continuation lands here rather than a fresh
    /// flow starting). Absent when the fragment starts fresh content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnchorSource {
    pub node: Id,
    pub offset_range: IndexRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnchorKind {
    Link,
    Ref,
    Annotation,
    Structure,
}

/// Content range ↔ box/line/glyph range. Offsets are zero-based over
/// marker-stripped text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
    pub source: AnchorSource,
    pub page: u32,
    #[serde(rename = "box")]
    pub box_id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glyph_range: Option<IndexRange>,
    pub kind: AnchorKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StructNamespace {
    #[serde(rename = "SSN_2_0")]
    Ssn20,
    #[serde(rename = "SSN_1_7")]
    Ssn17,
    #[serde(rename = "MATHML")]
    Mathml,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StructChild {
    Node(StructNode),
    BoxRef(BoxRef),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoxRef {
    #[serde(rename = "box")]
    pub box_id: Id,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructNode {
    pub id: Id,
    pub role: String,
    pub namespace: StructNamespace,
    pub children: Vec<StructChild>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedAnnotation {
    pub annotation: Id,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Id>,
    pub anchor: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_range: Option<IndexRange>,
    pub lane: String,
    pub rect: Rect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<Orientation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunDecorationKind {
    Underline,
    Overline,
    SideLine,
    EmphasisDot,
    Wavy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecorationSide {
    Left,
    Right,
    Top,
    Bottom,
    Under,
    Over,
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunDecoration {
    pub kind: RunDecorationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<DecorationSide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

impl RunDecoration {
    pub fn new(kind: RunDecorationKind) -> Self {
        Self {
            kind,
            side: None,
            style: None,
        }
    }
}

impl LayoutDocument {
    /// Validate `schema`/`schema_version` against the PSM schema id and the
    /// supported version range.
    pub fn validate_envelope(&self) -> Result<()> {
        <Self as SchemaEnvelope>::validate_envelope(self)
    }

    /// The `diagnostics.json` artifact for this document's loss ledger.
    pub fn diagnostics_document(&self) -> DiagnosticsDocument {
        DiagnosticsDocument::from_diagnostics(self.diagnostics.clone())
    }

    /// Validate PSM invariants: anchors and structure references must name
    /// existing boxes, and every laid-out box must carry resolved geometry.
    pub fn validate_psm(&self) -> Vec<Diagnostic> {
        validate_psm(self)
    }

    /// Appends `item` to the item list of the region on page `page_number`
    /// that holds `anchor_box_id` (searched recursively); when no region holds
    /// that box the page's `body` region is used, then its first region.
    ///
    /// Returns `false` when no page with `page_number` exists or that page has
    /// no regions (nothing is appended).
    pub fn append_region_item(
        &mut self,
        page_number: u32,
        anchor_box_id: &str,
        item: BoxItem,
    ) -> bool {
        let Some(page) = self
            .pages
            .iter_mut()
            .find(|page| page.number == page_number)
        else {
            return false;
        };
        if page.regions.is_empty() {
            return false;
        }
        let index = page
            .regions
            .iter()
            .position(|region| {
                region
                    .items
                    .iter()
                    .any(|existing| item_contains_box(existing, anchor_box_id))
            })
            .or_else(|| page.regions.iter().position(|region| region.name == "body"))
            .unwrap_or(0);
        page.regions[index].items.push(item);
        true
    }
}

fn item_contains_box(item: &BoxItem, box_id: &str) -> bool {
    let mut ids = BTreeSet::new();
    collect_box_ids(item, &mut ids);
    ids.contains(box_id)
}

impl SchemaEnvelope for LayoutDocument {
    const EXPECTED_SCHEMA: &'static str = PSM_SCHEMA;

    fn schema(&self) -> &str {
        &self.schema
    }

    fn schema_version(&self) -> &str {
        &self.schema_version
    }
}

/// Validate a PSM document, returning typed diagnostics for every violation:
///
/// * `ARO-PSM-002` — an anchor's `box` or a structure `BoxRef` names a box id
///   that does not exist in any page region.
/// * `ARO-PSM-001` — a laid-out box carries non-finite (unresolved) geometry.
///
/// A valid document returns an empty list. PSM has no unresolved length type
/// (all geometry is `f64`), so `ARO-PSM-001` fires only when a coordinate,
/// advance or offset is not a finite number.
pub fn validate_psm(document: &LayoutDocument) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut box_ids: BTreeSet<&str> = BTreeSet::new();
    for page in &document.pages {
        for region in &page.regions {
            for item in &region.items {
                collect_box_ids(item, &mut box_ids);
            }
        }
    }
    for anchor in &document.anchors {
        if !box_ids.contains(anchor.box_id.as_str()) {
            let mut extra = serde_json::Map::new();
            extra.insert("box".to_string(), Value::String(anchor.box_id.clone()));
            if let Some(id) = &anchor.id {
                extra.insert("anchor".to_string(), Value::String(id.clone()));
            }
            push_psm_diagnostic(
                &mut diagnostics,
                "ARO-PSM-002",
                format!("anchor references missing box id `{}`", anchor.box_id),
                Some(anchor.page),
                extra,
            );
        }
    }
    check_structure(&document.structure, &box_ids, &mut diagnostics);
    for page in &document.pages {
        for region in &page.regions {
            for item in &region.items {
                check_item_geometry(item, page.number, &mut diagnostics);
            }
        }
    }
    diagnostics
}

fn push_psm_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    code: &str,
    message: String,
    page: Option<u32>,
    extra: serde_json::Map<String, Value>,
) {
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(DiagnosticStage::Psm),
        page,
        extra,
        ..DiagnosticSourceObject::default()
    });
    if let Ok(diagnostic) = Diagnostic::new(code, Severity::Error, message) {
        diagnostics.push(diagnostic.with_source(source));
    }
}

pub(crate) fn collect_box_ids<'a>(item: &'a BoxItem, ids: &mut BTreeSet<&'a str>) {
    match item {
        BoxItem::TextBlock(block) => {
            ids.insert(&block.id);
            for line in &block.lines {
                ids.insert(&line.id);
                for run in &line.items {
                    collect_run_ids(run, ids);
                }
            }
        }
        BoxItem::Line(line) => {
            ids.insert(&line.id);
            for run in &line.items {
                collect_run_ids(run, ids);
            }
        }
        BoxItem::TextRun(run) => {
            ids.insert(&run.id);
        }
        BoxItem::InlineBox(inline) => {
            ids.insert(&inline.id);
            if let Some(children) = &inline.children {
                for child in children {
                    collect_box_ids(child, ids);
                }
            }
        }
        BoxItem::PathRun(run) => {
            ids.insert(&run.id);
        }
        BoxItem::ImageRun(run) => {
            ids.insert(&run.id);
        }
        BoxItem::Image(image) => {
            ids.insert(&image.id);
        }
        BoxItem::Path(path) => {
            ids.insert(&path.id);
        }
        BoxItem::Table(table) => {
            ids.insert(&table.id);
            for row in &table.rows {
                ids.insert(&row.id);
                for cell in &row.cells {
                    ids.insert(&cell.id);
                    if let Some(items) = &cell.items {
                        for child in items {
                            collect_box_ids(child, ids);
                        }
                    }
                }
            }
        }
        BoxItem::Group(group) => {
            ids.insert(&group.id);
            for child in &group.children {
                collect_box_ids(child, ids);
            }
        }
    }
}

fn collect_run_ids<'a>(run: &'a Run, ids: &mut BTreeSet<&'a str>) {
    match run {
        Run::TextRun(run) => {
            ids.insert(&run.id);
        }
        Run::InlineBox(inline) => {
            ids.insert(&inline.id);
            if let Some(children) = &inline.children {
                for child in children {
                    collect_box_ids(child, ids);
                }
            }
        }
        Run::PathRun(run) => {
            ids.insert(&run.id);
        }
        Run::ImageRun(run) => {
            ids.insert(&run.id);
        }
    }
}

fn check_structure(node: &StructNode, box_ids: &BTreeSet<&str>, diagnostics: &mut Vec<Diagnostic>) {
    for child in &node.children {
        match child {
            StructChild::Node(child_node) => check_structure(child_node, box_ids, diagnostics),
            StructChild::BoxRef(box_ref) => {
                if !box_ids.contains(box_ref.box_id.as_str()) {
                    let mut extra = serde_json::Map::new();
                    extra.insert("box".to_string(), Value::String(box_ref.box_id.clone()));
                    extra.insert("node".to_string(), Value::String(node.id.clone()));
                    push_psm_diagnostic(
                        diagnostics,
                        "ARO-PSM-002",
                        format!(
                            "structure node `{}` references missing box id `{}`",
                            node.id, box_ref.box_id
                        ),
                        None,
                        extra,
                    );
                }
            }
        }
    }
}

fn check_item_geometry(item: &BoxItem, page: u32, diagnostics: &mut Vec<Diagnostic>) {
    match item {
        BoxItem::TextBlock(block) => {
            if !rect_finite(&block.rect) {
                push_unresolved_box(diagnostics, &block.id, page);
            }
            for line in &block.lines {
                check_line_geometry(line, page, diagnostics);
            }
        }
        BoxItem::Line(line) => check_line_geometry(line, page, diagnostics),
        BoxItem::TextRun(run) => check_text_run_geometry(run, page, diagnostics),
        BoxItem::InlineBox(inline) => check_inline_box_geometry(inline, page, diagnostics),
        BoxItem::PathRun(run) => check_path_run_geometry(run, page, diagnostics),
        BoxItem::ImageRun(run) => {
            if !rect_finite(&run.rect) {
                push_unresolved_box(diagnostics, &run.id, page);
            }
        }
        BoxItem::Image(image) => {
            if !rect_finite(&image.rect) {
                push_unresolved_box(diagnostics, &image.id, page);
            }
        }
        BoxItem::Path(path) => {
            if path.rect.is_some_and(|rect| !rect_finite(&rect)) {
                push_unresolved_box(diagnostics, &path.id, page);
            }
        }
        BoxItem::Table(table) => {
            if !rect_finite(&table.rect) {
                push_unresolved_box(diagnostics, &table.id, page);
            }
            for row in &table.rows {
                for cell in &row.cells {
                    if !rect_finite(&cell.rect) {
                        push_unresolved_box(diagnostics, &cell.id, page);
                    }
                    if let Some(items) = &cell.items {
                        for child in items {
                            check_item_geometry(child, page, diagnostics);
                        }
                    }
                }
            }
        }
        BoxItem::Group(group) => {
            if !rect_finite(&group.rect) {
                push_unresolved_box(diagnostics, &group.id, page);
            }
            for child in &group.children {
                check_item_geometry(child, page, diagnostics);
            }
        }
    }
}

fn check_line_geometry(line: &Line, page: u32, diagnostics: &mut Vec<Diagnostic>) {
    if !point_finite(&line.baseline) || !size_finite(&line.size) {
        push_unresolved_box(diagnostics, &line.id, page);
    }
    for run in &line.items {
        match run {
            Run::TextRun(run) => check_text_run_geometry(run, page, diagnostics),
            Run::InlineBox(inline) => check_inline_box_geometry(inline, page, diagnostics),
            Run::PathRun(run) => check_path_run_geometry(run, page, diagnostics),
            Run::ImageRun(run) => {
                if !rect_finite(&run.rect) {
                    push_unresolved_box(diagnostics, &run.id, page);
                }
            }
        }
    }
}

fn check_inline_box_geometry(inline: &InlineBox, page: u32, diagnostics: &mut Vec<Diagnostic>) {
    if !rect_finite(&inline.rect) {
        push_unresolved_box(diagnostics, &inline.id, page);
    }
    if let Some(children) = &inline.children {
        for child in children {
            check_item_geometry(child, page, diagnostics);
        }
    }
}

fn check_path_run_geometry(run: &PathRun, page: u32, diagnostics: &mut Vec<Diagnostic>) {
    if run.rect.is_some_and(|rect| !rect_finite(&rect)) {
        push_unresolved_box(diagnostics, &run.id, page);
    }
}

fn check_text_run_geometry(run: &TextRun, page: u32, diagnostics: &mut Vec<Diagnostic>) {
    let advances_ok = run
        .advances
        .as_ref()
        .is_none_or(|values| values.iter().all(|value| value.is_finite()));
    let offsets_ok = run
        .offsets
        .as_ref()
        .is_none_or(|values| values.iter().all(point_finite));
    if !advances_ok || !offsets_ok {
        push_unresolved_box(diagnostics, &run.id, page);
    }
}

fn push_unresolved_box(diagnostics: &mut Vec<Diagnostic>, box_id: &str, page: u32) {
    let mut extra = serde_json::Map::new();
    extra.insert("box".to_string(), Value::String(box_id.to_string()));
    push_psm_diagnostic(
        diagnostics,
        "ARO-PSM-001",
        format!("unresolved geometry in laid-out box `{box_id}`: non-finite coordinate"),
        Some(page),
        extra,
    );
}

fn rect_finite(rect: &Rect) -> bool {
    [rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|value| value.is_finite())
}

fn point_finite(point: &Point) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

fn size_finite(size: &Size) -> bool {
    size.width.is_finite() && size.height.is_finite()
}
