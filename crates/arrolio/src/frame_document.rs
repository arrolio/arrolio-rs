//! Headless frame/story document model (wave-2 dual layout mode).
//!
//! Clean-room port informed by the document-model layout of DesignCraft's
//! headless `crates/doc` crate (MIT OR Apache-2.0; see
//! `docs/designcraft-attribution.md`). Editor/UI-only concerns (undo,
//! selection, edit commands, clipboard) are intentionally excluded.
//!
//! The model is a typed serde value with canonical JSON serialization,
//! referential and geometric validation, style inheritance (`BasedOn`)
//! resolution, threaded text-frame chains, parent spread overrides, notes,
//! tables, frame grids, page labels/sections, variables, cross-references
//! and structure roles. [`FrameDocument::layout_story`] flows a story through
//! the existing Arrolio engine to produce PSM/PPS as the shared output path.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::canonical::canonical_json;
use crate::common::{
    Alignment, BoxEdges, Direction, Length, Point, Rect, Size, Style as CommonStyle,
};
use crate::engine::layout_flowables;
use crate::error::{ModelError, Result};
use crate::flowables::{Flowable, TextFlowable, TextStyle};
use crate::layoutspec::{Margins, PageMaster, PageSize};
use crate::pps::{lower_psm, PagePresentation};
use crate::psm::{DocumentInfo, LayoutDocument};

/// Schema identifier of a frame document.
pub const FRAME_DOCUMENT_SCHEMA: &str = "arrolio.frame_document";
/// Schema version emitted and accepted by this model.
pub const FRAME_DOCUMENT_VERSION: &str = "0.1.0";

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// 2-D affine transform `[a, b, c, d, tx, ty]` (x' = a x + c y + tx,
/// y' = b x + d y + ty).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Affine(pub [f64; 6]);

impl Default for Affine {
    fn default() -> Self {
        Self::identity()
    }
}

impl Affine {
    /// Identity transform.
    pub const fn identity() -> Self {
        Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
    }

    /// Translation transform.
    pub const fn translate(tx: f64, ty: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, tx, ty])
    }

    /// Scale transform.
    pub const fn scale(sx: f64, sy: f64) -> Self {
        Self([sx, 0.0, 0.0, sy, 0.0, 0.0])
    }

    /// Applies the transform to a point.
    pub fn apply(&self, point: Point) -> Point {
        let [a, b, c, d, tx, ty] = self.0;
        Point {
            x: a * point.x + c * point.y + tx,
            y: b * point.x + d * point.y + ty,
        }
    }

    /// Composition `self * other` (apply `other` first).
    pub fn then(&self, other: &Affine) -> Affine {
        let [a1, b1, c1, d1, tx1, ty1] = self.0;
        let [a2, b2, c2, d2, tx2, ty2] = other.0;
        Affine([
            a2 * a1 + c2 * b1,
            b2 * a1 + d2 * b1,
            a2 * c1 + c2 * d1,
            b2 * c1 + d2 * d1,
            a2 * tx1 + c2 * ty1 + tx2,
            b2 * tx1 + d2 * ty1 + ty2,
        ])
    }

    fn validate(&self, label: &str) -> Result<()> {
        if self.0.iter().all(|value| value.is_finite()) {
            Ok(())
        } else {
            Err(ModelError::Validation(format!(
                "{label} transform contains a non-finite value"
            )))
        }
    }
}

/// Path segment in page coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PathSegment {
    MoveTo { to: Point },
    LineTo { to: Point },
    CurveTo { c1: Point, c2: Point, to: Point },
    Close,
}

/// Vector path geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PathGeometry {
    pub segments: Vec<PathSegment>,
}

impl PathGeometry {
    fn validate(&self, label: &str) -> Result<()> {
        for segment in &self.segments {
            let points: Vec<Point> = match segment {
                PathSegment::MoveTo { to } | PathSegment::LineTo { to } => vec![*to],
                PathSegment::CurveTo { c1, c2, to } => vec![*c1, *c2, *to],
                PathSegment::Close => Vec::new(),
            };
            for point in points {
                if !point.x.is_finite() || !point.y.is_finite() {
                    return Err(ModelError::Validation(format!(
                        "{label} path contains a non-finite point"
                    )));
                }
            }
        }
        Ok(())
    }
}

fn validate_rect(rect: &Rect, label: &str) -> Result<()> {
    if [rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|value| value.is_finite())
        && rect.width >= 0.0
        && rect.height >= 0.0
    {
        Ok(())
    } else {
        Err(ModelError::Validation(format!(
            "{label} rectangle must have finite non-negative geometry"
        )))
    }
}

// ---------------------------------------------------------------------------
// Document metadata, preferences, layers, conditions, colours
// ---------------------------------------------------------------------------

/// Document metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DocumentMetadata {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

/// Document-level preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentPreferences {
    pub page_width: f64,
    pub page_height: f64,
    pub facing_pages: bool,
    #[serde(default)]
    pub pages_per_spread: u32,
}

impl Default for DocumentPreferences {
    fn default() -> Self {
        Self {
            page_width: 595.276,
            page_height: 841.89,
            facing_pages: false,
            pages_per_spread: 1,
        }
    }
}

/// Visibility/print layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "default_true")]
    pub printable: bool,
    #[serde(default)]
    pub conditions: Vec<String>,
}

/// Conditional visibility/print rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Condition {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_true")]
    pub printable: bool,
}

fn default_true() -> bool {
    true
}

/// Colour value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "space", rename_all = "snake_case")]
pub enum Color {
    None,
    Rgb { r: f64, g: f64, b: f64 },
    Cmyk { c: f64, m: f64, y: f64, k: f64 },
    Lab { l: f64, a: f64, b: f64 },
    Gray { value: f64 },
}

/// Named swatch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Swatch {
    pub id: String,
    pub name: String,
    pub color: Color,
}

/// One gradient stop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub position: f64,
    pub color_id: String,
    #[serde(default = "default_opacity")]
    pub opacity: f64,
}

fn default_opacity() -> f64 {
    1.0
}

/// Linear or radial gradient over swatches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gradient {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: GradientKind,
    pub stops: Vec<GradientStop>,
}

/// Gradient kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientKind {
    #[default]
    Linear,
    Radial,
}

// ---------------------------------------------------------------------------
// Styles
// ---------------------------------------------------------------------------

/// Leading specification.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Leading {
    Auto,
    Fixed(f64),
}

/// Paragraph alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
    LeftJustify,
    RightJustify,
    CenterJustify,
}

/// Tab alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabAlign {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

/// One tab stop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabStop {
    pub position: f64,
    #[serde(default)]
    pub align: TabAlign,
    #[serde(default)]
    pub leader: Option<String>,
}

/// A simple list configuration on a paragraph style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListSpec {
    pub kind: String,
    #[serde(default)]
    pub level: u32,
    #[serde(default)]
    pub marker_character: Option<String>,
}

/// Paragraph style (may inherit through `based_on`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ParagraphStyle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub based_on: Option<String>,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub font_style: Option<String>,
    #[serde(default)]
    pub point_size: Option<f64>,
    #[serde(default)]
    pub leading: Option<Leading>,
    #[serde(default)]
    pub justification: Option<TextAlign>,
    #[serde(default)]
    pub left_indent: Option<f64>,
    #[serde(default)]
    pub right_indent: Option<f64>,
    #[serde(default)]
    pub first_line_indent: Option<f64>,
    #[serde(default)]
    pub space_before: Option<f64>,
    #[serde(default)]
    pub space_after: Option<f64>,
    #[serde(default)]
    pub hyphenate: Option<bool>,
    #[serde(default)]
    pub keep_with_next: Option<bool>,
    #[serde(default)]
    pub keep_all_lines_together: Option<bool>,
    #[serde(default)]
    pub align_to_baseline: Option<bool>,
    #[serde(default)]
    pub fill_color: Option<String>,
    #[serde(default)]
    pub tab_stops: Vec<TabStop>,
    #[serde(default)]
    pub list: Option<ListSpec>,
}

/// Character style (may inherit through `based_on`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CharacterStyle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub based_on: Option<String>,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub font_style: Option<String>,
    #[serde(default)]
    pub point_size: Option<f64>,
    #[serde(default)]
    pub fill_color: Option<String>,
    #[serde(default)]
    pub underline: Option<bool>,
    #[serde(default)]
    pub strike_thru: Option<bool>,
    #[serde(default)]
    pub tracking: Option<f64>,
    #[serde(default)]
    pub baseline_shift: Option<f64>,
    #[serde(default)]
    pub no_break: Option<bool>,
}

/// Stroke alignment within an object boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeAlignment {
    #[default]
    Center,
    Inside,
    Outside,
}

/// Object-level style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ObjectStyle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub based_on: Option<String>,
    #[serde(default)]
    pub fill_color: Option<String>,
    #[serde(default)]
    pub stroke_color: Option<String>,
    #[serde(default)]
    pub stroke_weight: Option<f64>,
    #[serde(default)]
    pub stroke_alignment: Option<StrokeAlignment>,
    #[serde(default)]
    pub opacity: Option<f64>,
}

/// Table-level style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TableStyle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub based_on: Option<String>,
    #[serde(default)]
    pub header_cell_style: Option<String>,
    #[serde(default)]
    pub body_cell_style: Option<String>,
    #[serde(default)]
    pub footer_cell_style: Option<String>,
    #[serde(default)]
    pub border_stroke_color: Option<String>,
    #[serde(default)]
    pub border_stroke_weight: Option<f64>,
}

/// Vertical justification in a table cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerticalJustification {
    #[default]
    Top,
    Center,
    Bottom,
    Justify,
}

/// Table cell style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CellStyle {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub based_on: Option<String>,
    #[serde(default)]
    pub fill_color: Option<String>,
    #[serde(default)]
    pub vertical_justification: Option<VerticalJustification>,
    #[serde(default)]
    pub insets: Option<[f64; 4]>,
}

/// Resolved paragraph style after applying the `based_on` chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedParagraphStyle {
    pub font_family: String,
    pub font_style: Option<String>,
    pub point_size: f64,
    pub leading: Leading,
    pub justification: TextAlign,
    pub left_indent: f64,
    pub right_indent: f64,
    pub first_line_indent: f64,
    pub space_before: f64,
    pub space_after: f64,
    pub hyphenate: bool,
    pub keep_with_next: bool,
    pub keep_all_lines_together: bool,
    pub align_to_baseline: bool,
    pub fill_color: Option<String>,
    pub tab_stops: Vec<TabStop>,
    pub list: Option<ListSpec>,
}

// ---------------------------------------------------------------------------
// Spreads, pages, page items, parent spreads
// ---------------------------------------------------------------------------

/// Page margins and columns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageMargins {
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
    #[serde(default = "default_columns")]
    pub columns: u32,
    #[serde(default = "default_gutter")]
    pub column_gutter: f64,
}

fn default_columns() -> u32 {
    1
}

fn default_gutter() -> f64 {
    12.0
}

impl Default for PageMargins {
    fn default() -> Self {
        Self {
            top: 36.0,
            bottom: 36.0,
            left: 36.0,
            right: 36.0,
            columns: 1,
            column_gutter: 12.0,
        }
    }
}

/// A page in a spread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: String,
    pub name: String,
    pub bounds: Rect,
    #[serde(default)]
    pub margins: PageMargins,
    #[serde(default)]
    pub master_page: Option<String>,
}

/// How text wraps around an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrapMode {
    #[default]
    None,
    BoundingBox,
    Contour,
}

/// Side(s) text wraps away from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrapSide {
    #[default]
    BothSides,
    LeftSide,
    RightSide,
    SideAwayFromSpine,
    LargestArea,
}

/// Text wrap settings for a frame/object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TextWrap {
    #[serde(default)]
    pub mode: WrapMode,
    #[serde(default)]
    pub side: WrapSide,
    #[serde(default)]
    pub offsets: [f64; 4],
    #[serde(default)]
    pub invert: bool,
}

/// Frame grid (baseline and character grid).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameGrid {
    pub baseline_start: f64,
    pub baseline_division: f64,
    #[serde(default)]
    pub baseline_grid_shown: bool,
    #[serde(default)]
    pub character_grid_size: Option<f64>,
    #[serde(default)]
    pub character_grid_shown: bool,
}

/// Text frame or graphic item placed on a spread page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PageItem {
    TextFrame {
        id: String,
        story_id: Option<String>,
        bounds: Rect,
        #[serde(default)]
        transform: Affine,
        #[serde(default)]
        previous_frame: Option<String>,
        #[serde(default)]
        next_frame: Option<String>,
        #[serde(default)]
        columns: Option<u32>,
        #[serde(default)]
        inset: Option<[f64; 4]>,
        #[serde(default)]
        vertical_justification: VerticalJustification,
        #[serde(default)]
        first_baseline_offset: f64,
        #[serde(default)]
        text_wrap: TextWrap,
        #[serde(default)]
        frame_grid: Option<FrameGrid>,
        #[serde(default)]
        fill_color: Option<String>,
        #[serde(default)]
        stroke_color: Option<String>,
        #[serde(default)]
        layer_id: Option<String>,
        #[serde(default)]
        conditions: Vec<String>,
    },
    Shape {
        id: String,
        bounds: Rect,
        #[serde(default)]
        transform: Affine,
        #[serde(default)]
        path: PathGeometry,
        #[serde(default)]
        fill_color: Option<String>,
        #[serde(default)]
        stroke_color: Option<String>,
        #[serde(default)]
        stroke_weight: f64,
        #[serde(default)]
        text_wrap: TextWrap,
        #[serde(default)]
        layer_id: Option<String>,
        #[serde(default)]
        conditions: Vec<String>,
    },
    GraphicLine {
        id: String,
        start: Point,
        end: Point,
        #[serde(default)]
        transform: Affine,
        #[serde(default)]
        stroke_color: Option<String>,
        #[serde(default)]
        stroke_weight: f64,
        #[serde(default)]
        layer_id: Option<String>,
        #[serde(default)]
        conditions: Vec<String>,
    },
    Image {
        id: String,
        bounds: Rect,
        #[serde(default)]
        transform: Affine,
        asset_uri: String,
        #[serde(default)]
        alt: Option<String>,
        #[serde(default)]
        text_wrap: TextWrap,
        #[serde(default)]
        layer_id: Option<String>,
        #[serde(default)]
        conditions: Vec<String>,
    },
    Group {
        id: String,
        #[serde(default)]
        transform: Affine,
        children: Vec<PageItem>,
        #[serde(default)]
        layer_id: Option<String>,
        #[serde(default)]
        conditions: Vec<String>,
    },
}

impl PageItem {
    /// Stable item id.
    pub fn id(&self) -> &str {
        match self {
            PageItem::TextFrame { id, .. }
            | PageItem::Shape { id, .. }
            | PageItem::GraphicLine { id, .. }
            | PageItem::Image { id, .. }
            | PageItem::Group { id, .. } => id,
        }
    }

    /// Layer referenced by this item.
    pub fn layer_id(&self) -> Option<&str> {
        match self {
            PageItem::TextFrame { layer_id, .. }
            | PageItem::Shape { layer_id, .. }
            | PageItem::GraphicLine { layer_id, .. }
            | PageItem::Image { layer_id, .. }
            | PageItem::Group { layer_id, .. } => layer_id.as_deref(),
        }
    }

    /// Conditions referenced by this item.
    pub fn conditions(&self) -> &[String] {
        match self {
            PageItem::TextFrame { conditions, .. }
            | PageItem::Shape { conditions, .. }
            | PageItem::GraphicLine { conditions, .. }
            | PageItem::Image { conditions, .. }
            | PageItem::Group { conditions, .. } => conditions,
        }
    }
}

/// Parent (master) spread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ParentSpread {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub pages: Vec<Page>,
    #[serde(default)]
    pub items: Vec<PageItem>,
}

/// Override of a parent-spread page by a spread page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParentPageOverride {
    pub parent_page_id: String,
    pub page_id: String,
}

/// Parent spread reference on a spread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpreadParentRef {
    pub parent_spread_id: String,
    #[serde(default)]
    pub page_overrides: Vec<ParentPageOverride>,
}

/// A spread containing pages and page items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Spread {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub pages: Vec<Page>,
    #[serde(default)]
    pub items: Vec<PageItem>,
    #[serde(default)]
    pub parent: Option<SpreadParentRef>,
}

// ---------------------------------------------------------------------------
// Stories, notes, anchors, tables
// ---------------------------------------------------------------------------

/// Reference to a note from a story inline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteRef {
    pub note_id: String,
}

/// Inline content inside a paragraph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Inline {
    Text {
        text: String,
        #[serde(default)]
        style_id: Option<String>,
    },
    Break,
    Tab,
    NoteRef(NoteRef),
    AnchoredItemRef {
        anchored_id: String,
    },
    Hyperlink {
        href: String,
        #[serde(default)]
        children: Vec<Inline>,
    },
    Table(Table),
}

/// A paragraph in a story.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Paragraph {
    #[serde(default)]
    pub style_id: Option<String>,
    #[serde(default)]
    pub inlines: Vec<Inline>,
}

/// Kind of note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    #[default]
    Footnote,
    Endnote,
}

/// Footnote/endnote definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    #[serde(default)]
    pub kind: NoteKind,
    #[serde(default)]
    pub marker: Option<String>,
    #[serde(default)]
    pub paragraphs: Vec<Paragraph>,
}

/// Row type for table cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableRowType {
    Header,
    #[default]
    Body,
    Footer,
}

/// Table cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TableCell {
    #[serde(default)]
    pub row_span: u32,
    #[serde(default)]
    pub column_span: u32,
    #[serde(default)]
    pub style_id: Option<String>,
    #[serde(default)]
    pub paragraphs: Vec<Paragraph>,
    #[serde(default)]
    pub fill_color: Option<String>,
}

/// Table row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TableRow {
    #[serde(default)]
    pub row_type: TableRowType,
    #[serde(default)]
    pub min_height: Option<f64>,
    #[serde(default)]
    pub cells: Vec<TableCell>,
}

/// Story-embedded table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Table {
    pub id: String,
    #[serde(default)]
    pub style_id: Option<String>,
    #[serde(default)]
    pub column_widths: Vec<f64>,
    #[serde(default)]
    pub rows: Vec<TableRow>,
}

/// Anchored (attached to text) page item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnchoredItem {
    pub id: String,
    #[serde(default)]
    pub inline_position: bool,
    pub item: Box<PageItem>,
}

/// Story: an ordered sequence of paragraphs plus notes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Story {
    pub id: String,
    #[serde(default)]
    pub paragraphs: Vec<Paragraph>,
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub anchored_items: Vec<AnchoredItem>,
}

// ---------------------------------------------------------------------------
// Sections, labels, variables, references, structure
// ---------------------------------------------------------------------------

/// Page-number style for labels/sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageNumberStyle {
    #[default]
    Arabic,
    UpperRoman,
    LowerRoman,
    UpperLetter,
    LowerLetter,
}

/// Page label ranges derived from sections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageLabel {
    pub section_id: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
    #[serde(default)]
    pub style: PageNumberStyle,
    pub start: u32,
}

/// Document section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Section {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub page_start: Option<String>,
    #[serde(default)]
    pub page_ids: Vec<String>,
    #[serde(default)]
    pub page_number_start: Option<u32>,
    #[serde(default)]
    pub page_number_style: PageNumberStyle,
    #[serde(default)]
    pub marker: Option<String>,
    #[serde(default)]
    pub continue_numbering: bool,
}

/// Variable kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariableKind {
    #[default]
    Text,
    Number,
    RunningHeader,
}

/// Document variable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: VariableKind,
    #[serde(default)]
    pub value: String,
}

/// Cross-reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrossReference {
    pub id: String,
    pub name: String,
    pub source: String,
    pub target: String,
    #[serde(default)]
    pub format: Option<String>,
}

/// Hyperlink.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hyperlink {
    pub id: String,
    pub name: String,
    pub source: String,
    pub destination: String,
}

/// Bookmark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: String,
    pub name: String,
    pub destination: String,
    #[serde(default)]
    pub level: u32,
}

/// Structure role mapping (PDF 2.0 tagged structure over frame content).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructureRole {
    pub id: String,
    pub role: String,
    pub target: String,
    #[serde(default)]
    pub alt: Option<String>,
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

/// Headless frame/story document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameDocument {
    pub schema: String,
    pub schema_version: String,
    #[serde(default)]
    pub metadata: DocumentMetadata,
    #[serde(default)]
    pub preferences: DocumentPreferences,
    #[serde(default)]
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub conditions: Vec<Condition>,
    #[serde(default)]
    pub swatches: Vec<Swatch>,
    #[serde(default)]
    pub gradients: Vec<Gradient>,
    #[serde(default)]
    pub paragraph_styles: Vec<ParagraphStyle>,
    #[serde(default)]
    pub character_styles: Vec<CharacterStyle>,
    #[serde(default)]
    pub object_styles: Vec<ObjectStyle>,
    #[serde(default)]
    pub table_styles: Vec<TableStyle>,
    #[serde(default)]
    pub cell_styles: Vec<CellStyle>,
    #[serde(default)]
    pub parent_spreads: Vec<ParentSpread>,
    #[serde(default)]
    pub spreads: Vec<Spread>,
    #[serde(default)]
    pub stories: Vec<Story>,
    #[serde(default)]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub variables: Vec<Variable>,
    #[serde(default)]
    pub cross_references: Vec<CrossReference>,
    #[serde(default)]
    pub hyperlinks: Vec<Hyperlink>,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
    #[serde(default)]
    pub structure_roles: Vec<StructureRole>,
}

impl Default for FrameDocument {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameDocument {
    /// Creates an empty document with the current schema envelope.
    pub fn new() -> Self {
        Self {
            schema: FRAME_DOCUMENT_SCHEMA.to_string(),
            schema_version: FRAME_DOCUMENT_VERSION.to_string(),
            metadata: DocumentMetadata::default(),
            preferences: DocumentPreferences::default(),
            layers: Vec::new(),
            conditions: Vec::new(),
            swatches: Vec::new(),
            gradients: Vec::new(),
            paragraph_styles: Vec::new(),
            character_styles: Vec::new(),
            object_styles: Vec::new(),
            table_styles: Vec::new(),
            cell_styles: Vec::new(),
            parent_spreads: Vec::new(),
            spreads: Vec::new(),
            stories: Vec::new(),
            sections: Vec::new(),
            variables: Vec::new(),
            cross_references: Vec::new(),
            hyperlinks: Vec::new(),
            bookmarks: Vec::new(),
            structure_roles: Vec::new(),
        }
    }

    /// Canonical pretty-printed JSON artifact.
    pub fn to_canonical_json(&self) -> Result<String> {
        let mut text = canonical_json(self)?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        Ok(text)
    }

    /// Parses and validates a JSON frame document.
    pub fn from_json(text: &str) -> Result<Self> {
        let document: Self = serde_json::from_str(text)?;
        document.validate()?;
        Ok(document)
    }

    /// Resolves a paragraph style's `based_on` chain into concrete values.
    pub fn resolve_paragraph_style(&self, id: &str) -> Result<ResolvedParagraphStyle> {
        let by_id: BTreeMap<&str, &ParagraphStyle> = self
            .paragraph_styles
            .iter()
            .map(|style| (style.id.as_str(), style))
            .collect();
        let mut chain: Vec<&ParagraphStyle> = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let style = by_id.get(current).copied().ok_or_else(|| {
                ModelError::Validation(format!("unknown paragraph style `{current}`"))
            })?;
            if !seen.insert(style.id.as_str()) {
                return Err(ModelError::Validation(format!(
                    "paragraph style inheritance cycle at `{current}`"
                )));
            }
            chain.push(style);
            cursor = style.based_on.as_deref();
        }
        chain.reverse();
        let mut resolved = ResolvedParagraphStyle {
            font_family: "Times-Roman".to_string(),
            font_style: None,
            point_size: 11.0,
            leading: Leading::Auto,
            justification: TextAlign::Left,
            left_indent: 0.0,
            right_indent: 0.0,
            first_line_indent: 0.0,
            space_before: 0.0,
            space_after: 0.0,
            hyphenate: false,
            keep_with_next: false,
            keep_all_lines_together: false,
            align_to_baseline: false,
            fill_color: None,
            tab_stops: Vec::new(),
            list: None,
        };
        for style in chain {
            if let Some(value) = &style.font_family {
                resolved.font_family = value.clone();
            }
            if let Some(value) = &style.font_style {
                resolved.font_style = Some(value.clone());
            }
            if let Some(value) = style.point_size {
                resolved.point_size = value;
            }
            if let Some(value) = style.leading {
                resolved.leading = value;
            }
            if let Some(value) = style.justification {
                resolved.justification = value;
            }
            if let Some(value) = style.left_indent {
                resolved.left_indent = value;
            }
            if let Some(value) = style.right_indent {
                resolved.right_indent = value;
            }
            if let Some(value) = style.first_line_indent {
                resolved.first_line_indent = value;
            }
            if let Some(value) = style.space_before {
                resolved.space_before = value;
            }
            if let Some(value) = style.space_after {
                resolved.space_after = value;
            }
            if let Some(value) = style.hyphenate {
                resolved.hyphenate = value;
            }
            if let Some(value) = style.keep_with_next {
                resolved.keep_with_next = value;
            }
            if let Some(value) = style.keep_all_lines_together {
                resolved.keep_all_lines_together = value;
            }
            if let Some(value) = style.align_to_baseline {
                resolved.align_to_baseline = value;
            }
            if let Some(value) = &style.fill_color {
                resolved.fill_color = Some(value.clone());
            }
            if !style.tab_stops.is_empty() {
                resolved.tab_stops = style.tab_stops.clone();
            }
            if style.list.is_some() {
                resolved.list = style.list.clone();
            }
        }
        Ok(resolved)
    }

    /// Resolves a character style chain; unknown ids return the default.
    pub fn resolve_character_style(&self, id: &str) -> Result<CharacterStyle> {
        let by_id: BTreeMap<&str, &CharacterStyle> = self
            .character_styles
            .iter()
            .map(|style| (style.id.as_str(), style))
            .collect();
        let mut chain: Vec<&CharacterStyle> = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let style = by_id.get(current).copied().ok_or_else(|| {
                ModelError::Validation(format!("unknown character style `{current}`"))
            })?;
            if !seen.insert(style.id.as_str()) {
                return Err(ModelError::Validation(format!(
                    "character style inheritance cycle at `{current}`"
                )));
            }
            chain.push(style);
            cursor = style.based_on.as_deref();
        }
        chain.reverse();
        let mut resolved = CharacterStyle::default();
        for style in chain {
            if let Some(value) = &style.font_family {
                resolved.font_family = Some(value.clone());
            }
            if let Some(value) = &style.font_style {
                resolved.font_style = Some(value.clone());
            }
            if let Some(value) = style.point_size {
                resolved.point_size = Some(value);
            }
            if let Some(value) = &style.fill_color {
                resolved.fill_color = Some(value.clone());
            }
            if let Some(value) = style.underline {
                resolved.underline = Some(value);
            }
            if let Some(value) = style.strike_thru {
                resolved.strike_thru = Some(value);
            }
            if let Some(value) = style.tracking {
                resolved.tracking = Some(value);
            }
            if let Some(value) = style.baseline_shift {
                resolved.baseline_shift = Some(value);
            }
            if let Some(value) = style.no_break {
                resolved.no_break = Some(value);
            }
        }
        Ok(resolved)
    }

    /// Validates schema, unique ids, references and geometry.
    pub fn validate(&self) -> Result<()> {
        if self.schema != FRAME_DOCUMENT_SCHEMA {
            return Err(ModelError::Validation(format!(
                "expected schema `{FRAME_DOCUMENT_SCHEMA}`, found `{}`",
                self.schema
            )));
        }
        if self.schema_version != FRAME_DOCUMENT_VERSION {
            return Err(ModelError::UnsupportedSchemaVersion {
                found: self.schema_version.clone(),
                supported: FRAME_DOCUMENT_VERSION.to_string(),
            });
        }
        if !self.preferences.page_width.is_finite()
            || !self.preferences.page_height.is_finite()
            || self.preferences.page_width <= 0.0
            || self.preferences.page_height <= 0.0
        {
            return Err(ModelError::Validation(
                "document page dimensions must be positive finite numbers".to_string(),
            ));
        }
        if self.preferences.pages_per_spread == 0 {
            return Err(ModelError::Validation(
                "pages_per_spread must be at least 1".to_string(),
            ));
        }
        let mut ids = BTreeSet::new();
        let mut unique = |id: &str, label: &str| -> Result<()> {
            if id.trim().is_empty() {
                return Err(ModelError::Validation(format!("{label} id is empty")));
            }
            if !ids.insert(id.to_string()) {
                return Err(ModelError::Validation(format!(
                    "duplicate object id `{id}` ({label})"
                )));
            }
            Ok(())
        };
        self.validate_styles(&mut unique)?;
        let mut layers = BTreeSet::new();
        for layer in &self.layers {
            unique(&layer.id, "layer")?;
            layers.insert(layer.id.as_str());
        }
        let mut conditions = BTreeSet::new();
        for condition in &self.conditions {
            unique(&condition.id, "condition")?;
            conditions.insert(condition.id.as_str());
        }
        for layer in &self.layers {
            for condition in &layer.conditions {
                if !conditions.contains(condition.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "layer `{}` references unknown condition `{condition}`",
                        layer.id
                    )));
                }
            }
        }
        let mut swatches = BTreeSet::new();
        for swatch in &self.swatches {
            unique(&swatch.id, "swatch")?;
            swatches.insert(swatch.id.as_str());
            validate_color(&swatch.color, &swatch.id)?;
        }
        for gradient in &self.gradients {
            unique(&gradient.id, "gradient")?;
            if gradient.stops.len() < 2 {
                return Err(ModelError::Validation(format!(
                    "gradient `{}` needs at least two stops",
                    gradient.id
                )));
            }
            for stop in &gradient.stops {
                if !(0.0..=1.0).contains(&stop.position) || !stop.position.is_finite() {
                    return Err(ModelError::Validation(format!(
                        "gradient `{}` stop position out of range",
                        gradient.id
                    )));
                }
                if !(0.0..=1.0).contains(&stop.opacity) || !stop.opacity.is_finite() {
                    return Err(ModelError::Validation(format!(
                        "gradient `{}` stop opacity out of range",
                        gradient.id
                    )));
                }
                if !swatches.contains(stop.color_id.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "gradient `{}` references unknown swatch `{}`",
                        gradient.id, stop.color_id
                    )));
                }
            }
        }
        self.validate_style_refs(&swatches)?;
        let mut parent_pages: BTreeMap<&str, &str> = BTreeMap::new();
        let mut parent_spreads = BTreeSet::new();
        for parent in &self.parent_spreads {
            unique(&parent.id, "parent spread")?;
            parent_spreads.insert(parent.id.as_str());
            if parent.pages.is_empty() {
                return Err(ModelError::Validation(format!(
                    "parent spread `{}` has no pages",
                    parent.id
                )));
            }
            for page in &parent.pages {
                unique(&page.id, "parent page")?;
                validate_page(page)?;
                parent_pages.insert(page.id.as_str(), parent.id.as_str());
            }
            let mut item_ids = BTreeSet::new();
            for item in &parent.items {
                self.validate_page_item(
                    item,
                    &mut unique,
                    &mut item_ids,
                    &layers,
                    &conditions,
                    &swatches,
                )?;
            }
        }
        let mut page_ids = BTreeSet::new();
        for spread in &self.spreads {
            unique(&spread.id, "spread")?;
            if spread.pages.is_empty() {
                return Err(ModelError::Validation(format!(
                    "spread `{}` has no pages",
                    spread.id
                )));
            }
            for page in &spread.pages {
                unique(&page.id, "page")?;
                page_ids.insert(page.id.as_str());
                validate_page(page)?;
            }
            if let Some(parent) = &spread.parent {
                if !parent_spreads.contains(parent.parent_spread_id.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "spread `{}` references unknown parent spread `{}`",
                        spread.id, parent.parent_spread_id
                    )));
                }
                for page_override in &parent.page_overrides {
                    if !parent_pages.contains_key(page_override.parent_page_id.as_str())
                        || !spread
                            .pages
                            .iter()
                            .any(|page| page.id == page_override.page_id)
                    {
                        return Err(ModelError::Validation(format!(
                            "spread `{}` has an unresolved parent page override",
                            spread.id
                        )));
                    }
                }
            }
        }
        let mut story_ids = BTreeSet::new();
        let mut note_ids = BTreeSet::new();
        for story in &self.stories {
            unique(&story.id, "story")?;
            story_ids.insert(story.id.as_str());
            for note in &story.notes {
                unique(&note.id, "note")?;
                note_ids.insert(note.id.as_str());
            }
        }
        let mut anchored_ids = BTreeSet::new();
        for story in &self.stories {
            for anchored in &story.anchored_items {
                unique(&anchored.id, "anchored item")?;
                anchored_ids.insert(anchored.id.as_str());
            }
        }
        let mut frame_ids: BTreeMap<&str, (Option<&str>, Option<&str>, Option<&str>)> =
            BTreeMap::new();
        let mut table_ids = BTreeSet::new();
        for spread in &self.spreads {
            let mut item_ids = BTreeSet::new();
            for item in &spread.items {
                self.validate_page_item(
                    item,
                    &mut unique,
                    &mut item_ids,
                    &layers,
                    &conditions,
                    &swatches,
                )?;
                self.collect_frame_refs(item, &mut frame_ids)?;
            }
        }
        for parent in &self.parent_spreads {
            for item in &parent.items {
                self.collect_frame_refs(item, &mut frame_ids)?;
            }
        }
        for (frame_id, (story_id, previous, next)) in &frame_ids {
            if let Some(story) = story_id {
                if !story_ids.contains(*story) {
                    return Err(ModelError::Validation(format!(
                        "frame `{frame_id}` references unknown story `{story}`"
                    )));
                }
            }
            if let Some(previous_id) = previous {
                let Some((_, _, back_next)) = frame_ids.get(previous_id) else {
                    return Err(ModelError::Validation(format!(
                        "frame `{frame_id}` references unknown previous frame `{previous_id}`"
                    )));
                };
                if *back_next != Some(*frame_id) {
                    return Err(ModelError::Validation(format!(
                        "frame `{frame_id}` previous frame `{previous_id}` does not link back"
                    )));
                }
            }
            if let Some(next_id) = next {
                let Some((_, next_previous, _)) = frame_ids.get(next_id) else {
                    return Err(ModelError::Validation(format!(
                        "frame `{frame_id}` references unknown next frame `{next_id}`"
                    )));
                };
                if *next_previous != Some(*frame_id) {
                    return Err(ModelError::Validation(format!(
                        "frame `{frame_id}` next frame `{next_id}` does not link back"
                    )));
                }
            }
        }
        let mut visited = BTreeSet::new();
        let mut visiting = BTreeSet::new();
        for frame_id in frame_ids.keys() {
            check_frame_cycle(frame_id, &frame_ids, &mut visiting, &mut visited)?;
        }
        for story in &self.stories {
            let mut inline_refs = Vec::new();
            for paragraph in &story.paragraphs {
                self.collect_inline_refs(paragraph, &mut inline_refs, &mut table_ids)?;
            }
            for note in &story.notes {
                for paragraph in &note.paragraphs {
                    self.collect_inline_refs(paragraph, &mut inline_refs, &mut table_ids)?;
                }
            }
            for (kind, reference) in inline_refs {
                let exists = match kind {
                    "note" => note_ids.contains(reference.as_str()),
                    "anchored" => anchored_ids.contains(reference.as_str()),
                    "style" => self
                        .character_styles
                        .iter()
                        .any(|style| style.id == reference),
                    _ => false,
                };
                if !exists {
                    return Err(ModelError::Validation(format!(
                        "story `{}` references unknown {kind} `{reference}`",
                        story.id
                    )));
                }
            }
            for id in story
                .paragraphs
                .iter()
                .filter_map(|p| p.style_id.as_deref())
            {
                if !self.paragraph_styles.iter().any(|style| style.id == id) {
                    return Err(ModelError::Validation(format!(
                        "story `{}` references unknown paragraph style `{id}`",
                        story.id
                    )));
                }
            }
        }
        for section in &self.sections {
            unique(&section.id, "section")?;
            if let Some(start) = &section.page_start {
                if !page_ids.contains(start.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "section `{}` references unknown page `{start}`",
                        section.id
                    )));
                }
            }
            for page_id in &section.page_ids {
                if !page_ids.contains(page_id.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "section `{}` references unknown page `{page_id}`",
                        section.id
                    )));
                }
            }
        }
        for variable in &self.variables {
            unique(&variable.id, "variable")?;
        }
        for reference in &self.cross_references {
            unique(&reference.id, "cross reference")?;
            if reference.source.trim().is_empty() || reference.target.trim().is_empty() {
                return Err(ModelError::Validation(format!(
                    "cross reference `{}` requires source and target",
                    reference.id
                )));
            }
        }
        for hyperlink in &self.hyperlinks {
            unique(&hyperlink.id, "hyperlink")?;
        }
        for bookmark in &self.bookmarks {
            unique(&bookmark.id, "bookmark")?;
        }
        for role in &self.structure_roles {
            unique(&role.id, "structure role")?;
            if role.role.trim().is_empty() {
                return Err(ModelError::Validation(format!(
                    "structure role `{}` has an empty role",
                    role.id
                )));
            }
        }
        Ok(())
    }

    fn validate_styles(&self, unique: &mut impl FnMut(&str, &str) -> Result<()>) -> Result<()> {
        let mut paragraph_ids = BTreeSet::new();
        for style in &self.paragraph_styles {
            unique(&style.id, "paragraph style")?;
            paragraph_ids.insert(style.id.as_str());
            if let Some(size) = style.point_size {
                if !size.is_finite() || size <= 0.0 {
                    return Err(ModelError::Validation(format!(
                        "paragraph style `{}` point size must be positive",
                        style.id
                    )));
                }
            }
            if let Some(Leading::Fixed(value)) = style.leading {
                if !value.is_finite() || value <= 0.0 {
                    return Err(ModelError::Validation(format!(
                        "paragraph style `{}` leading must be positive",
                        style.id
                    )));
                }
            }
        }
        let paragraph_parents: BTreeMap<&str, Option<&str>> = self
            .paragraph_styles
            .iter()
            .map(|style| (style.id.as_str(), style.based_on.as_deref()))
            .collect();
        for style in &self.paragraph_styles {
            if let Some(parent) = &style.based_on {
                if !paragraph_ids.contains(parent.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "paragraph style `{}` based on unknown style `{parent}`",
                        style.id
                    )));
                }
            }
            ensure_acyclic_style("paragraph", &style.id, &paragraph_parents)?;
        }
        let mut character_ids = BTreeSet::new();
        for style in &self.character_styles {
            unique(&style.id, "character style")?;
            character_ids.insert(style.id.as_str());
        }
        let character_parents: BTreeMap<&str, Option<&str>> = self
            .character_styles
            .iter()
            .map(|style| (style.id.as_str(), style.based_on.as_deref()))
            .collect();
        for style in &self.character_styles {
            if let Some(parent) = &style.based_on {
                if !character_ids.contains(parent.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "character style `{}` based on unknown style `{parent}`",
                        style.id
                    )));
                }
            }
            ensure_acyclic_style("character", &style.id, &character_parents)?;
        }
        let mut object_ids = BTreeSet::new();
        for style in &self.object_styles {
            unique(&style.id, "object style")?;
            object_ids.insert(style.id.as_str());
        }
        let object_parents: BTreeMap<&str, Option<&str>> = self
            .object_styles
            .iter()
            .map(|style| (style.id.as_str(), style.based_on.as_deref()))
            .collect();
        for style in &self.object_styles {
            if let Some(parent) = &style.based_on {
                if !object_ids.contains(parent.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "object style `{}` based on unknown style `{parent}`",
                        style.id
                    )));
                }
            }
            ensure_acyclic_style("object", &style.id, &object_parents)?;
        }
        let mut table_ids = BTreeSet::new();
        for style in &self.table_styles {
            unique(&style.id, "table style")?;
            table_ids.insert(style.id.as_str());
        }
        let table_parents: BTreeMap<&str, Option<&str>> = self
            .table_styles
            .iter()
            .map(|style| (style.id.as_str(), style.based_on.as_deref()))
            .collect();
        for style in &self.table_styles {
            if let Some(parent) = &style.based_on {
                if !table_ids.contains(parent.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "table style `{}` based on unknown style `{parent}`",
                        style.id
                    )));
                }
            }
            ensure_acyclic_style("table", &style.id, &table_parents)?;
        }
        let mut cell_ids = BTreeSet::new();
        for style in &self.cell_styles {
            unique(&style.id, "cell style")?;
            cell_ids.insert(style.id.as_str());
        }
        let cell_parents: BTreeMap<&str, Option<&str>> = self
            .cell_styles
            .iter()
            .map(|style| (style.id.as_str(), style.based_on.as_deref()))
            .collect();
        for style in &self.cell_styles {
            if let Some(parent) = &style.based_on {
                if !cell_ids.contains(parent.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "cell style `{}` based on unknown style `{parent}`",
                        style.id
                    )));
                }
            }
            ensure_acyclic_style("cell", &style.id, &cell_parents)?;
        }
        Ok(())
    }

    fn validate_style_refs(&self, swatches: &BTreeSet<&str>) -> Result<()> {
        let check_color = |id: &str, color: &Option<String>, label: &str| -> Result<()> {
            if let Some(color) = color {
                if !swatches.contains(color.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "{label} `{id}` references unknown swatch `{color}`"
                    )));
                }
            }
            Ok(())
        };
        for style in &self.paragraph_styles {
            check_color(&style.id, &style.fill_color, "paragraph style")?;
        }
        for style in &self.character_styles {
            check_color(&style.id, &style.fill_color, "character style")?;
        }
        for style in &self.object_styles {
            check_color(&style.id, &style.fill_color, "object style")?;
            check_color(&style.id, &style.stroke_color, "object style")?;
            if let Some(weight) = style.stroke_weight {
                if !weight.is_finite() || weight < 0.0 {
                    return Err(ModelError::Validation(format!(
                        "object style `{}` stroke weight must be non-negative",
                        style.id
                    )));
                }
            }
            if let Some(opacity) = style.opacity {
                if !(0.0..=1.0).contains(&opacity) || !opacity.is_finite() {
                    return Err(ModelError::Validation(format!(
                        "object style `{}` opacity out of range",
                        style.id
                    )));
                }
            }
        }
        for style in &self.table_styles {
            for (field, reference) in [
                ("header cell style", &style.header_cell_style),
                ("body cell style", &style.body_cell_style),
                ("footer cell style", &style.footer_cell_style),
            ] {
                if let Some(reference) = reference {
                    if !self.cell_styles.iter().any(|cell| cell.id == *reference) {
                        return Err(ModelError::Validation(format!(
                            "table style `{}` references unknown {field} `{reference}`",
                            style.id
                        )));
                    }
                }
            }
            check_color(&style.id, &style.border_stroke_color, "table style")?;
        }
        for style in &self.cell_styles {
            check_color(&style.id, &style.fill_color, "cell style")?;
            if let Some(insets) = style.insets {
                if insets
                    .iter()
                    .any(|inset| !inset.is_finite() || *inset < 0.0)
                {
                    return Err(ModelError::Validation(format!(
                        "cell style `{}` insets must be non-negative",
                        style.id
                    )));
                }
            }
        }
        Ok(())
    }

    fn validate_page_item(
        &self,
        item: &PageItem,
        unique: &mut impl FnMut(&str, &str) -> Result<()>,
        seen_items: &mut BTreeSet<String>,
        layers: &BTreeSet<&str>,
        conditions: &BTreeSet<&str>,
        swatches: &BTreeSet<&str>,
    ) -> Result<()> {
        let id = item.id().to_string();
        if !seen_items.insert(id.clone()) {
            return Err(ModelError::Validation(format!(
                "duplicate page item id `{id}`"
            )));
        }
        unique(&id, "page item")?;
        if let Some(layer) = item.layer_id() {
            if !layers.contains(layer) {
                return Err(ModelError::Validation(format!(
                    "page item `{id}` references unknown layer `{layer}`"
                )));
            }
        }
        for condition in item.conditions() {
            if !conditions.contains(condition.as_str()) {
                return Err(ModelError::Validation(format!(
                    "page item `{id}` references unknown condition `{condition}`"
                )));
            }
        }
        let check_fill = |color: &Option<String>| -> Result<()> {
            if let Some(color) = color {
                if !swatches.contains(color.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "page item `{id}` references unknown swatch `{color}`"
                    )));
                }
            }
            Ok(())
        };
        match item {
            PageItem::TextFrame {
                bounds,
                transform,
                columns,
                text_wrap,
                frame_grid,
                fill_color,
                stroke_color,
                first_baseline_offset,
                ..
            } => {
                validate_rect(bounds, &id)?;
                transform.validate(&id)?;
                if let Some(columns) = columns {
                    if *columns == 0 {
                        return Err(ModelError::Validation(format!(
                            "text frame `{id}` must have at least one column"
                        )));
                    }
                }
                if !first_baseline_offset.is_finite() || *first_baseline_offset < 0.0 {
                    return Err(ModelError::Validation(format!(
                        "text frame `{id}` first baseline offset must be non-negative"
                    )));
                }
                check_wrap(text_wrap, &id)?;
                if let Some(grid) = frame_grid {
                    if grid.baseline_division <= 0.0 || !grid.baseline_division.is_finite() {
                        return Err(ModelError::Validation(format!(
                            "text frame `{id}` baseline division must be positive"
                        )));
                    }
                    if let Some(size) = grid.character_grid_size {
                        if size <= 0.0 || !size.is_finite() {
                            return Err(ModelError::Validation(format!(
                                "text frame `{id}` character grid size must be positive"
                            )));
                        }
                    }
                }
                check_fill(fill_color)?;
                check_fill(stroke_color)?;
            }
            PageItem::Shape {
                bounds,
                transform,
                path,
                fill_color,
                stroke_color,
                stroke_weight,
                text_wrap,
                ..
            } => {
                validate_rect(bounds, &id)?;
                transform.validate(&id)?;
                path.validate(&id)?;
                check_wrap(text_wrap, &id)?;
                check_fill(fill_color)?;
                check_fill(stroke_color)?;
                if *stroke_weight < 0.0 || !stroke_weight.is_finite() {
                    return Err(ModelError::Validation(format!(
                        "shape `{id}` stroke weight must be non-negative"
                    )));
                }
            }
            PageItem::GraphicLine {
                start,
                end,
                transform,
                stroke_weight,
                stroke_color,
                ..
            } => {
                if ![start.x, start.y, end.x, end.y]
                    .iter()
                    .all(|value| value.is_finite())
                {
                    return Err(ModelError::Validation(format!(
                        "graphic line `{id}` endpoints must be finite"
                    )));
                }
                transform.validate(&id)?;
                check_fill(stroke_color)?;
                if *stroke_weight < 0.0 || !stroke_weight.is_finite() {
                    return Err(ModelError::Validation(format!(
                        "graphic line `{id}` stroke weight must be non-negative"
                    )));
                }
            }
            PageItem::Image {
                bounds,
                transform,
                asset_uri,
                text_wrap,
                ..
            } => {
                validate_rect(bounds, &id)?;
                transform.validate(&id)?;
                if asset_uri.trim().is_empty() {
                    return Err(ModelError::Validation(format!(
                        "image `{id}` has an empty asset URI"
                    )));
                }
                check_wrap(text_wrap, &id)?;
            }
            PageItem::Group {
                transform,
                children,
                ..
            } => {
                transform.validate(&id)?;
                for child in children {
                    self.validate_page_item(
                        child, unique, seen_items, layers, conditions, swatches,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn collect_frame_refs<'a>(
        &self,
        item: &'a PageItem,
        frames: &mut BTreeMap<&'a str, (Option<&'a str>, Option<&'a str>, Option<&'a str>)>,
    ) -> Result<()> {
        match item {
            PageItem::TextFrame {
                id,
                story_id,
                previous_frame,
                next_frame,
                ..
            } => {
                if frames.contains_key(id.as_str()) {
                    return Err(ModelError::Validation(format!(
                        "duplicate text frame id `{id}`"
                    )));
                }
                frames.insert(
                    id.as_str(),
                    (
                        story_id.as_deref(),
                        previous_frame.as_deref(),
                        next_frame.as_deref(),
                    ),
                );
            }
            PageItem::Group { children, .. } => {
                for child in children {
                    self.collect_frame_refs(child, frames)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn collect_inline_refs(
        &self,
        paragraph: &Paragraph,
        refs: &mut Vec<(&'static str, String)>,
        tables: &mut BTreeSet<String>,
    ) -> Result<()> {
        for inline in &paragraph.inlines {
            self.collect_inline(inline, refs, tables)?;
        }
        Ok(())
    }

    fn collect_inline(
        &self,
        inline: &Inline,
        refs: &mut Vec<(&'static str, String)>,
        tables: &mut BTreeSet<String>,
    ) -> Result<()> {
        match inline {
            Inline::Text { style_id, .. } => {
                if let Some(style_id) = style_id {
                    refs.push(("style", style_id.clone()));
                }
            }
            Inline::NoteRef(reference) => refs.push(("note", reference.note_id.clone())),
            Inline::AnchoredItemRef { anchored_id } => {
                refs.push(("anchored", anchored_id.clone()));
            }
            Inline::Hyperlink { children, href } => {
                if href.trim().is_empty() {
                    return Err(ModelError::Validation(
                        "hyperlink inline has an empty href".to_string(),
                    ));
                }
                for child in children {
                    self.collect_inline(child, refs, tables)?;
                }
            }
            Inline::Table(table) => {
                if !tables.insert(table.id.clone()) {
                    return Err(ModelError::Validation(format!(
                        "duplicate table id `{}`",
                        table.id
                    )));
                }
                if table
                    .column_widths
                    .iter()
                    .any(|width| !width.is_finite() || *width <= 0.0)
                {
                    return Err(ModelError::Validation(format!(
                        "table `{}` column widths must be positive",
                        table.id
                    )));
                }
                for row in &table.rows {
                    if let Some(height) = row.min_height {
                        if !height.is_finite() || height < 0.0 {
                            return Err(ModelError::Validation(format!(
                                "table `{}` row height must be non-negative",
                                table.id
                            )));
                        }
                    }
                    for cell in &row.cells {
                        for paragraph in &cell.paragraphs {
                            self.collect_inline_refs(paragraph, refs, tables)?;
                        }
                    }
                }
            }
            Inline::Break | Inline::Tab => {}
        }
        Ok(())
    }

    /// Flows one story through the existing Arrolio engine and lowers the
    /// result to PPS, using the first spread page's geometry (or document
    /// preferences when no spread exists). This is the shared output path
    /// for the dual-mode model; frame-chain placement is layered on top by
    /// the frame composition module.
    pub fn layout_story(&self, story_id: &str) -> Result<(LayoutDocument, Vec<PagePresentation>)> {
        self.validate()?;
        let story = self
            .stories
            .iter()
            .find(|story| story.id == story_id)
            .ok_or_else(|| ModelError::Validation(format!("unknown story `{story_id}`")))?;
        let (width, height, margins) = self.page_geometry();
        let master = PageMaster {
            size: PageSize::Custom(Size { width, height }),
            margins: Margins::Edges(BoxEdges {
                top: Some(Length::Float(margins.top)),
                right: Some(Length::Float(margins.right)),
                bottom: Some(Length::Float(margins.bottom)),
                left: Some(Length::Float(margins.left)),
                start: None,
                end: None,
            }),
            bleed: None,
            regions: BTreeMap::new(),
            columns: Some(crate::layoutspec::Columns {
                count: margins.columns,
                gap: Some(Length::Float(margins.column_gutter)),
                width: None,
                rule: None,
            }),
            character_grid: None,
            furniture: None,
        };
        let mut flowables = Vec::new();
        for paragraph in &story.paragraphs {
            let style = self.paragraph_text_style(paragraph.style_id.as_deref())?;
            let mut runs = Vec::new();
            for inline in &paragraph.inlines {
                match inline {
                    Inline::Text { text, style_id } => {
                        let mut run_style = style.clone();
                        if let Some(style_id) = style_id {
                            let character = self.resolve_character_style(style_id)?;
                            if let Some(family) = &character.font_family {
                                run_style.font_name = family.clone();
                            }
                            if let Some(size) = character.point_size {
                                run_style.font_size = size;
                            }
                            if let Some(underline) = character.underline {
                                run_style.underline = underline;
                            }
                            if let Some(color) = &character.fill_color {
                                run_style.fill_color = Some(color.clone());
                            }
                        }
                        let mut run = run_style.run(text.clone());
                        run.font = Some(run_style.font_name.clone());
                        runs.push(run);
                    }
                    Inline::Break => {
                        if let Some(last) = runs.last_mut() {
                            last.text.push('\n');
                        } else {
                            let mut run = style.run("\n");
                            run.font = Some(style.font_name.clone());
                            runs.push(run);
                        }
                    }
                    Inline::Tab => {
                        if let Some(last) = runs.last_mut() {
                            last.text.push('\t');
                        }
                    }
                    Inline::NoteRef(_)
                    | Inline::AnchoredItemRef { .. }
                    | Inline::Hyperlink { .. }
                    | Inline::Table(_) => {
                        // Richer inline constructs are lowered by the frame
                        // composition/table modules; keep the text flow.
                    }
                }
            }
            if runs.is_empty() {
                let mut run = style.run("");
                run.font = Some(style.font_name.clone());
                runs.push(run);
            }
            flowables.push(Flowable::Text(TextFlowable::new(runs, style)));
        }
        let info = DocumentInfo {
            id: None,
            title: self
                .metadata
                .title
                .clone()
                .unwrap_or_else(|| "Frame document".to_string()),
            lang: self
                .metadata
                .language
                .clone()
                .unwrap_or_else(|| "en".to_string()),
            direction: Direction::Ltr,
        };
        let psm = layout_flowables(&master, "body", &flowables, info, None);
        let pps = lower_psm(&psm);
        Ok((psm, pps))
    }

    fn page_geometry(&self) -> (f64, f64, PageMargins) {
        for spread in &self.spreads {
            if let Some(page) = spread.pages.first() {
                return (page.bounds.width, page.bounds.height, page.margins.clone());
            }
        }
        (
            self.preferences.page_width,
            self.preferences.page_height,
            PageMargins::default(),
        )
    }

    fn paragraph_text_style(&self, style_id: Option<&str>) -> Result<TextStyle> {
        let resolved = match style_id {
            Some(id) => self.resolve_paragraph_style(id)?,
            None => self.resolve_paragraph_style(
                self.paragraph_styles
                    .first()
                    .map(|style| style.id.as_str())
                    .unwrap_or(""),
            )?,
        };
        let mut style = TextStyle {
            font_name: resolved.font_family.clone(),
            font_size: resolved.point_size,
            line_spacing: match resolved.leading {
                Leading::Auto => 1.2,
                Leading::Fixed(value) => (value / resolved.point_size).max(0.1),
            },
            align: match resolved.justification {
                TextAlign::Left | TextAlign::LeftJustify => Alignment::Left,
                TextAlign::Center | TextAlign::CenterJustify => Alignment::Center,
                TextAlign::Right | TextAlign::RightJustify => Alignment::Right,
                TextAlign::Justify => Alignment::Justify,
            },
            margin_top: resolved.space_before,
            margin_bottom: resolved.space_after,
            margin_left: resolved.left_indent,
            keep_together: resolved.keep_all_lines_together,
            keep_with_next: resolved.keep_with_next,
            hyphenate: resolved.hyphenate,
            ..TextStyle::default()
        };
        if let Some(color) = &resolved.fill_color {
            style.fill_color = Some(color.clone());
        }
        Ok(style)
    }

    /// Converts the document's style sheet into a canonical LayoutSpec style
    /// map (for sharing styles with the flow engine).
    pub fn common_styles(&self) -> Result<BTreeMap<String, CommonStyle>> {
        let mut styles = BTreeMap::new();
        for paragraph in &self.paragraph_styles {
            let resolved = self.resolve_paragraph_style(&paragraph.id)?;
            let mut style = CommonStyle {
                font: Some(resolved.font_family.clone()),
                size: Some(Length::Float(resolved.point_size)),
                align: Some(match resolved.justification {
                    TextAlign::Left | TextAlign::LeftJustify => Alignment::Left,
                    TextAlign::Center | TextAlign::CenterJustify => Alignment::Center,
                    TextAlign::Right | TextAlign::RightJustify => Alignment::Right,
                    TextAlign::Justify => Alignment::Justify,
                }),
                color: resolved.fill_color.clone(),
                ..CommonStyle::default()
            };
            if let Leading::Fixed(value) = resolved.leading {
                style.leading = Some(Length::Float(value));
            }
            styles.insert(paragraph.id.clone(), style);
        }
        Ok(styles)
    }
}

fn validate_page(page: &Page) -> Result<()> {
    validate_rect(&page.bounds, &page.id)?;
    let m = &page.margins;
    if [m.top, m.bottom, m.left, m.right, m.column_gutter]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
        || m.columns == 0
    {
        return Err(ModelError::Validation(format!(
            "page `{}` has invalid margins or columns",
            page.id
        )));
    }
    Ok(())
}

fn check_wrap(wrap: &TextWrap, label: &str) -> Result<()> {
    if wrap.offsets.iter().any(|offset| !offset.is_finite()) {
        return Err(ModelError::Validation(format!(
            "{label} text wrap offsets must be finite"
        )));
    }
    Ok(())
}

fn validate_color(color: &Color, id: &str) -> Result<()> {
    let ok = match color {
        Color::None => true,
        Color::Rgb { r, g, b } => [*r, *g, *b]
            .iter()
            .all(|v| v.is_finite() && (0.0..=1.0).contains(v)),
        Color::Cmyk { c, m, y, k } => [*c, *m, *y, *k]
            .iter()
            .all(|v| v.is_finite() && (0.0..=1.0).contains(v)),
        Color::Lab { l, a, b } => l.is_finite() && a.is_finite() && b.is_finite(),
        Color::Gray { value } => value.is_finite() && (0.0..=1.0).contains(value),
    };
    if ok {
        Ok(())
    } else {
        Err(ModelError::Validation(format!(
            "swatch `{id}` colour values out of range or non-finite"
        )))
    }
}

fn ensure_acyclic_style<'a>(
    kind: &str,
    id: &'a str,
    map: &BTreeMap<&'a str, Option<&'a str>>,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        if !seen.insert(current) {
            return Err(ModelError::Validation(format!(
                "{kind} style inheritance cycle at `{current}`"
            )));
        }
        cursor = map.get(current).copied().flatten();
    }
    Ok(())
}

fn check_frame_cycle<'a>(
    frame_id: &'a str,
    frames: &BTreeMap<&'a str, (Option<&'a str>, Option<&'a str>, Option<&'a str>)>,
    visiting: &mut BTreeSet<&'a str>,
    visited: &mut BTreeSet<&'a str>,
) -> Result<()> {
    if visited.contains(frame_id) {
        return Ok(());
    }
    if !visiting.insert(frame_id) {
        return Err(ModelError::Validation(format!(
            "text frame thread cycle at `{frame_id}`"
        )));
    }
    if let Some((_, _, next)) = frames.get(frame_id) {
        if let Some(next_id) = next {
            check_frame_cycle(*next_id, frames, visiting, visited)?;
        }
    }
    visiting.remove(frame_id);
    visited.insert(frame_id);
    Ok(())
}
