//! Paged Stream Model (PSM): the layout model / IR between the engine and
//! every renderer. Fully positioned, deterministic, serializable.
//!
//! Canonical geometry: points (1/72 in), origin top-left of the media box,
//! x right, y down.

use serde::{Deserialize, Serialize};

use crate::common::{
    CharacterGrid, ContentRef, Direction, Id, ImageRef, IndexRange, PathCommand, Point, Rect, Size,
    Style,
};
use crate::diagnostics::Diagnostic;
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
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
