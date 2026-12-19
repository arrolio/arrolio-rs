//! Annotation lane placement (design 09, issues arrolio/design#9 and #27).
//!
//! This pass places content-level [`Annotation`]s into the annotation lanes
//! of a laid-out PSM [`LayoutDocument`]:
//!
//! 1. **Resolve the target** — map the content [`Target`] to a PSM
//!    [`Anchor`] (char ranges, node refs, verse ranges, text quotes and
//!    marker references described below).
//! 2. **Resolve the lane** — `LayoutSpec.annotation_lanes[kind]` wins, then
//!    the built-in [`LaneRegistry`] suggested lane for the annotation kind,
//!    then the `annotation` body-stream lane.
//! 3. **Compute lane geometry** — a deterministic rect per [`LaneKind`]
//!    derived from the anchor box's rect and the base span (default
//!    `size_ratio` 0.5, default `gap` 2pt).
//! 4. **Resolve collisions** — annotations on the same page and lane are
//!    stacked (default), shifted, overlapped or dropped per the lane's
//!    `collision` policy.
//!
//! Unresolved targets are never silently ignored: they produce typed
//! diagnostics in the loss ledger:
//!
//! * `ARO-CONTENT-001` (warning) — no anchor matches the target;
//! * `ARO-CONTENT-003` (error) — the target range lies outside the anchor's
//!   source range;
//! * `ARO-CONTENT-005` (warning) — a text-quote target matches more than
//!   once;
//! * `ARO-PSM-002` (error) — the resolved anchor names a missing box id.
//!
//! # Target resolution rules (content → PSM anchor)
//!
//! * `CharRange { node, start, end }` — the anchor whose `source.node` is
//!   `node` (preferring one whose `source.offset_range` covers the range).
//!   `base_range` is `[start, end]`.
//! * `NodeRef { target }` — `title` tries the content section ids in
//!   document order, then the content `meta.id`, then `"title"`; `full`
//!   tries the content `meta.id`, the PSM document id, `"full"` and
//!   `"document"`. `base_range` is the anchor's `glyph_range` (or source
//!   range).
//! * `VerseRange { line, char, end, whole }` — tries anchor nodes `v-{line}`,
//!   `verse-{line}` and `line-{line}`. A whole range uses the anchor range;
//!   otherwise `[char, end]` (defaulting to the anchor range bounds).
//! * `TextQuote { quote, verse_hint }` — searches the hinted verse anchor
//!   first, then all anchor box texts; `base_range` is the quote's
//!   character offsets in the block text.
//! * `Marker { marker_id }` — tries anchor nodes `marker-{id}`,
//!   `marker:{id}`, `{id}` and `{marker_id}`; the anchor range is the base
//!   range.
//!
//! # Lane geometry (canonical PSM geometry: points, origin top-left, y down)
//!
//! Let `base` be the base span rect, `gap` the lane gap, `h = font_size ×
//! size_ratio`, and `block` the anchor's text block rect.
//!
//! * `over` — above the base: `x = base.x`, `y = base.y - gap - h`, width
//!   `base.width`, height `h`.
//! * `under` — below the base: `y = base.y + base.height + gap`, height `h`.
//! * `inline_after` — immediately after the base: `x = base.x + base.width
//!   + gap`, same line height and width as the base.
//! * `margin` — in the page margin (right margin preferred, else left) at
//!   the base's `y`, width = margin extent minus the gap, height `h`;
//!   collisions stack vertically.
//! * `marks` — the base rect itself (per-glyph marks).
//! * `interlinear` — below the base line: same geometry as `under`.
//! * `marker` — a small `h × h` marker at the start of the base:
//!   `x = base.x`, `y = base.y - gap - h`.
//! * `side-line` — a thin line (`1pt` high) spanning the base below it:
//!   `y = base.y + base.height + gap`, width `base.width`.
//! * `annotation` — the page region named `annotation` (or `footnote`) when
//!   present, at its top edge with the region width; otherwise below the
//!   anchor's text block (`y = block.y + block.height + gap`).
//!
//! `LaneOrientation::Rotated` maps to [`Orientation::Rotated`]; `Auto` and
//! `Upright` map to [`Orientation::Upright`]. Every placed annotation sets
//! `continuation: Some(false)`.
//!
//! # Vertical writing
//!
//! When the anchor's text block is a vertical writing block (`tb_rl` /
//! `tb_lr`), PSM lines are columns: the base span maps character offsets
//! downward along the column (`ttb`) instead of across a line, and the lane
//! geometry is transposed — `over`/`marker` sit to the right of the column,
//! `under`/`interlinear`/`side-line` to the left, and `inline_after` below
//! the base along the column. `margin`, `marks` and the `annotation` body
//! stream keep their page-level behaviour.
//!
//! # Lane rendering (design 13 pass 3)
//!
//! [`render_annotations`] turns each placed annotation into PSM text blocks
//! inside the lane rect:
//!
//! * `marker` — the numbered marker glyph (`{N}`; the target's marker id when
//!   present, otherwise the annotation's 1-based ordinal among the resolvable
//!   marker-lane annotations in content order) at the start of the base span:
//!   small glyphs above the range start in horizontal writing, to the right
//!   of the column in vertical writing.
//! * `inline_after` — in vertical writing the annotation text is split into
//!   two sub-columns inside the lane rect (each half the lane width): the
//!   first `ann-{id}-c1` column on the right and the second `ann-{id}-c2`
//!   column on the left for `tb_rl`, filling each sub-column up to the
//!   character count that fits the lane height. Short annotations and
//!   horizontal writing keep one `ann-{id}` block.
//! * `marks` — one small mark glyph per base character beside each glyph
//!   (above/below in horizontal writing per the annotation `params.side`,
//!   right of the glyph in vertical writing), from the annotation
//!   `params.mark` (default `○`), falling back to a single block in the lane
//!   rect when the base range has no per-glyph geometry.
//! * `annotation` — the annotation body stream: bodies flow to the page's
//!   `annotation` (or `footnote`) region when present, stacked by the lane's
//!   collision policy; rendered blocks are appended to that region.
//!
//! # Collision policy
//!
//! Collisions are resolved among annotations placed by this pass on the
//! same page and lane (the [`PlacedAnnotation`] record carries no page, so
//! the page is tracked internally). The default policy when a lane omits
//! `collision` is [`Collision::Stack`].
//!
//! * `Stack` — shift the rect down past the lowest colliding rect by `gap`.
//! * `Shift` — shift the rect right past the rightmost colliding rect by
//!   `gap`.
//! * `Overlap` — leave the rect as computed.
//! * `Drop` — omit the later colliding annotation (an explicit lane policy).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::common::{
    Alignment, IndexRange, Length, Point, Rect, Size, Style, TextOrientation, WritingMode,
};
use crate::content::{
    annotation_plain_text, inlines_plain_text, Annotation, Block, Content, NodeRefTarget, Payload,
    Target,
};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};
use crate::flowables::LineBreak;
use crate::fontmetrics::GlyphMeasurer;
use crate::geometry::length_to_pt;
use crate::layoutspec::{Collision, LaneKind, LaneOrientation, LaneSpec, LayoutSpec};
use crate::psm::{
    Anchor, BoxItem, LayoutDocument, Line, LineKind, Orientation, Page, PlacedAnnotation, Run,
    TextBlock, TextDirection, TextRun,
};
use crate::registry::LaneRegistry;
use crate::textlayout::vertical::{
    layout_vertical_with, orientation_for_character, vertical_advance, VerticalLayout,
    VerticalLayoutOptions,
};
use crate::textlayout::{self, ParagraphRun, RunDirection};

/// Default annotation size as a fraction of the anchor's font size.
const DEFAULT_SIZE_RATIO: f64 = 0.5;
/// Default lane gap in points (between the base span and the lane rect, and
/// between stacked rects).
const DEFAULT_GAP: f64 = 2.0;
/// Font size used when the anchor box carries no measurable run/style size.
const DEFAULT_FONT_SIZE: f64 = 10.0;
/// Height of the `side-line` line in points.
const SIDE_LINE_THICKNESS: f64 = 1.0;
/// Font name used when neither the layout spec nor the anchor block names one.
const DEFAULT_FONT_NAME: &str = "Helvetica";
/// Style name consulted in `LayoutSpec.styles` for annotation text.
const ANNOTATION_STYLE_NAME: &str = "annotation";
/// Role carried by rendered annotation text blocks (the
/// [`crate::registry::BoxRoleRegistry`] maps it to the PDF `Note` structure
/// type).
const ANNOTATION_ROLE: &str = "annotation";
/// Default per-glyph mark emitted by the `marks` lane when neither
/// `params["mark"]` nor a short annotation text supplies one.
const DEFAULT_MARK_GLYPH: &str = "○";
/// Longest annotation text (in characters) used verbatim as a `marks` lane
/// glyph.
const MARKS_MAX_TEXT_CHARS: usize = 2;

/// Deterministic PSM [`TextBlock`] id for the annotation `annotation_id`.
pub fn annotation_text_block_id(annotation_id: &str) -> String {
    format!("ann-{annotation_id}")
}

/// Deterministic PSM [`TextBlock`] id for column `column` (1-based) of a
/// vertically split `inline_after` annotation (`ann-{id}-c1`,
/// `ann-{id}-c2`).
pub fn annotation_column_text_block_id(annotation_id: &str, column: u32) -> String {
    format!("{}-c{column}", annotation_text_block_id(annotation_id))
}

/// Places every annotation of `content` into the lanes of `document`.
///
/// Existing placed annotations (for example the footnotes emitted by the
/// engine) are left untouched; new [`PlacedAnnotation`]s are appended in
/// content annotation order. The emitted diagnostics are returned and also
/// appended to `document.diagnostics` so the PSM loss ledger records them.
///
/// See the module documentation for target resolution, lane geometry and
/// collision rules.
pub fn place_annotations(
    document: &mut LayoutDocument,
    content: &Content,
    layout_spec: &LayoutSpec,
) -> Vec<Diagnostic> {
    let Some(annotations) = content.annotations.as_deref() else {
        return Vec::new();
    };
    let mut state = PlacementState::default();
    for annotation in annotations {
        place_one(document, content, layout_spec, annotation, &mut state);
    }
    document.annotations.append(&mut state.placed);
    document
        .diagnostics
        .extend(state.diagnostics.iter().cloned());
    state.diagnostics
}

/// Renders the text of every placed annotation as PSM [`TextBlock`]s.
///
/// This is a separate pass invoked after [`place_annotations`]: it leaves the
/// placed geometry ([`PlacedAnnotation`]) untouched and appends the rendered
/// text blocks per placed annotation to the item list of the region on the
/// annotation anchor's page that holds the anchor box (`append_region_item`),
/// or to the page's `annotation` (or `footnote`) region for the `annotation`
/// body stream. Existing blocks (including already-rendered annotation
/// blocks) are left untouched, so calling the pass twice is idempotent.
///
/// Each block:
///
/// * carries the placed annotation's `rect`, its `layer` (when non-empty) and
///   the deterministic id `ann-{annotation_id}` (see
///   [`annotation_text_block_id`]) with role `"annotation"`;
/// * sizes its text from the anchor block's font size times the annotation
///   lane's `size_ratio` (from [`LayoutSpec::annotation_lanes`], default
///   `0.5`); the lane `gap` is already baked into the placed rect;
/// * lays out horizontally (`Ltr`, wrap within the rect width) for horizontal
///   writing and page-level lanes (`margin`, `marks`, `side-line`,
///   `annotation`), and vertically (`Ttb`, UAX #50 orientation segmentation
///   via `textlayout::vertical`, wrap within the rect height) for column
///   lanes (`over`, `under`, `interlinear`, `inline_after`, `marker`) whose
///   anchor block is a vertical writing block;
/// * uses the real `GlyphMeasurer` advances so the PPS lowering and the PDF
///   renderer draw real glyphs.
///
/// Lane-specific presentation (design 13 pass 3):
///
/// * `marker` (or a kind whose registry lane is `marker`) renders the marker
///   number as a small layout glyph at the start of the base span: the
///   target's marker id (`Target::Marker` or a CHAM `CharRange.marker_id`)
///   when present, otherwise the annotation's 1-based ordinal among the
///   resolvable marker-lane annotations in content order.
/// * vertical `inline_after` annotations that do not fit one sub-column are
///   split across two vertical sub-columns, `ann-{id}-c1` (right) and
///   `ann-{id}-c2` (left) for `tb_rl`, each half the lane width; horizontal
///   writing and short annotations keep one `ann-{id}` block.
/// * `marks` annotations emit one small mark glyph per base character beside
///   each glyph (above/below in horizontal writing per `params.side`, right
///   of the glyph in vertical writing), from `params.mark` or short
///   annotation text (default `○`), falling back to a single block when the
///   base range has no per-glyph geometry.
///
/// Text is extracted with [`crate::content::annotation_plain_text`] (`value`
/// first, then `payload`; image payloads have no text). Annotations that
/// cannot be rendered are reported with typed diagnostics (returned and also
/// appended to `document.diagnostics`):
///
/// * `ARO-CONTENT-023` (warning) — no renderable text in the content
///   annotation;
/// * `ARO-PSM-004` (error) — the placed annotation's anchor/page cannot be
///   resolved, or its rect is not usable geometry.
pub fn render_annotations(
    document: &mut LayoutDocument,
    content: &Content,
    layout_spec: Option<&LayoutSpec>,
) -> Vec<Diagnostic> {
    let content_annotations: BTreeMap<&str, &Annotation> = content
        .annotations
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|annotation| (annotation.id.as_str(), annotation))
        .collect();
    let placed = document.annotations.clone();
    let marker_ordinals = marker_ordinals(&placed, content);
    let mut diagnostics = Vec::new();
    let mut pending: Vec<(u32, String, String, BoxItem)> = Vec::new();
    for placed_annotation in &placed {
        let block_id = annotation_text_block_id(&placed_annotation.annotation);
        if annotation_already_rendered(document, placed_annotation) {
            continue;
        }
        let Some(annotation) = content_annotations
            .get(placed_annotation.annotation.as_str())
            .copied()
        else {
            diagnostics.push(annotation_no_text_diagnostic(
                placed_annotation,
                "content annotation not found",
            ));
            continue;
        };
        let Some(anchor) = document
            .anchors
            .iter()
            .find(|anchor| anchor_matches(anchor, &placed_annotation.anchor))
        else {
            diagnostics.push(annotation_unresolved_diagnostic(
                placed_annotation,
                "anchor not found",
                None,
            ));
            continue;
        };
        let page_number = anchor.page;
        let Some(page) = document
            .pages
            .iter()
            .find(|page| page.number == page_number)
        else {
            diagnostics.push(annotation_unresolved_diagnostic(
                placed_annotation,
                "page not found",
                Some(page_number),
            ));
            continue;
        };
        if page.regions.is_empty() {
            diagnostics.push(annotation_unresolved_diagnostic(
                placed_annotation,
                "page has no regions",
                Some(page_number),
            ));
            continue;
        }
        let location = find_box(document, &anchor.box_id);
        let anchor_block = location.as_ref().and_then(|location| location.text_block);
        let lane_spec = layout_spec
            .and_then(|spec| spec.annotation_lanes.as_ref())
            .and_then(|lanes| lanes.get(&annotation.kind));
        let text = annotation_plain_text(annotation);

        if annotation_uses_marker_lane(placed_annotation, annotation) {
            let ordinal = marker_ordinals
                .get(annotation.id.as_str())
                .copied()
                .unwrap_or(1);
            let number = marker_number(annotation, ordinal);
            let Some(block) = build_annotation_text_block(
                placed_annotation,
                &number,
                anchor_block,
                lane_spec,
                layout_spec,
                &block_id,
            ) else {
                diagnostics.push(annotation_unresolved_diagnostic(
                    placed_annotation,
                    "placed rect is not usable geometry",
                    Some(page_number),
                ));
                continue;
            };
            pending.push((
                page_number,
                anchor.box_id.clone(),
                placed_annotation.lane.clone(),
                BoxItem::TextBlock(block),
            ));
            continue;
        }

        if annotation_uses_marks_lane(placed_annotation, annotation) {
            let mark = marks_glyph(annotation, text.as_deref());
            let base_range = placed_annotation
                .base_range
                .or(anchor.glyph_range)
                .or(Some(anchor.source.offset_range));
            let glyph_rects = anchor_block.and_then(|block| {
                let rect = location.as_ref()?.rect;
                base_glyph_rects(block, rect, base_range)
            });
            let block = match glyph_rects {
                Some(rects) if !rects.is_empty() => build_marks_text_block(
                    placed_annotation,
                    annotation,
                    &mark,
                    anchor_block,
                    &rects,
                    lane_spec,
                    layout_spec,
                    &block_id,
                ),
                _ => {
                    let fallback = text.as_deref().unwrap_or(&mark);
                    build_annotation_text_block(
                        placed_annotation,
                        fallback,
                        anchor_block,
                        lane_spec,
                        layout_spec,
                        &block_id,
                    )
                }
            };
            let Some(block) = block else {
                diagnostics.push(annotation_unresolved_diagnostic(
                    placed_annotation,
                    "placed rect is not usable geometry",
                    Some(page_number),
                ));
                continue;
            };
            pending.push((
                page_number,
                anchor.box_id.clone(),
                placed_annotation.lane.clone(),
                BoxItem::TextBlock(block),
            ));
            continue;
        }

        let Some(text) = text else {
            diagnostics.push(annotation_no_text_diagnostic(
                placed_annotation,
                "no renderable text (value or payload)",
            ));
            continue;
        };

        if placed_annotation.lane == "inline_after" {
            if let Some(blocks) = split_inline_after_columns(
                placed_annotation,
                &text,
                anchor_block,
                lane_spec,
                layout_spec,
            ) {
                for block in blocks {
                    pending.push((
                        page_number,
                        anchor.box_id.clone(),
                        placed_annotation.lane.clone(),
                        BoxItem::TextBlock(block),
                    ));
                }
                continue;
            }
        }

        let Some(block) = build_annotation_text_block(
            placed_annotation,
            &text,
            anchor_block,
            lane_spec,
            layout_spec,
            &block_id,
        ) else {
            diagnostics.push(annotation_unresolved_diagnostic(
                placed_annotation,
                "placed rect is not usable geometry",
                Some(page_number),
            ));
            continue;
        };
        pending.push((
            page_number,
            anchor.box_id.clone(),
            placed_annotation.lane.clone(),
            BoxItem::TextBlock(block),
        ));
    }
    for (page_number, anchor_box, lane, item) in pending {
        append_rendered_annotation_item(document, page_number, &anchor_box, &lane, item);
    }
    document.diagnostics.extend(diagnostics.iter().cloned());
    diagnostics
}

fn annotation_already_rendered(document: &LayoutDocument, placed: &PlacedAnnotation) -> bool {
    if find_box(document, &annotation_text_block_id(&placed.annotation)).is_some() {
        return true;
    }
    [1u32, 2].iter().any(|column| {
        find_box(
            document,
            &annotation_column_text_block_id(&placed.annotation, *column),
        )
        .is_some()
    })
}

fn annotation_uses_marker_lane(placed: &PlacedAnnotation, annotation: &Annotation) -> bool {
    placed.lane == "marker"
        || LaneRegistry::builtin().for_annotation_kind(&annotation.kind) == Some(LaneKind::Marker)
}

fn annotation_uses_marks_lane(placed: &PlacedAnnotation, annotation: &Annotation) -> bool {
    placed.lane == "marks"
        || LaneRegistry::builtin().for_annotation_kind(&annotation.kind) == Some(LaneKind::Marks)
}

/// Deterministic 1-based ordinals of the resolvable marker-lane annotations
/// in content order.
fn marker_ordinals(placed: &[PlacedAnnotation], content: &Content) -> BTreeMap<String, u32> {
    let mut ordinals = BTreeMap::new();
    let mut next = 0u32;
    for annotation in content.annotations.as_deref().unwrap_or(&[]) {
        let Some(placed_annotation) = placed
            .iter()
            .find(|placed| placed.annotation == annotation.id)
        else {
            continue;
        };
        if !annotation_uses_marker_lane(placed_annotation, annotation) {
            continue;
        }
        next = next.saturating_add(1);
        ordinals.insert(annotation.id.clone(), next);
    }
    ordinals
}

/// Marker number for a marker-lane annotation: the explicit marker id from
/// the target when present (`Target::Marker` or a CHAM `CharRange` marker
/// reference), otherwise the content-order ordinal.
fn marker_number(annotation: &Annotation, ordinal: u32) -> String {
    match &annotation.target {
        Target::Marker { marker_id } => marker_id.to_string(),
        Target::CharRange {
            marker_id: Some(marker_id),
            ..
        } => marker_id.to_string(),
        _ => ordinal.to_string(),
    }
}

fn short_mark_text(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty() && trimmed.chars().count() <= MARKS_MAX_TEXT_CHARS)
        .then(|| trimmed.to_string())
}

fn marks_glyph(annotation: &Annotation, text: Option<&str>) -> String {
    if let Some(mark) = annotation
        .params
        .as_ref()
        .and_then(|params| params.get("mark"))
        .map(|mark| mark.trim())
        .filter(|mark| !mark.is_empty())
    {
        return mark.to_string();
    }
    if let Some(short) = text.and_then(short_mark_text) {
        return short;
    }
    if let Some(payload) = &annotation.payload {
        let payload_text = match payload {
            Payload::Text(text) => text.clone(),
            Payload::Inlines(inlines) => inlines_plain_text(inlines),
            Payload::Image(_) => String::new(),
        };
        if let Some(short) = short_mark_text(&payload_text) {
            return short;
        }
    }
    DEFAULT_MARK_GLYPH.to_string()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MarksSide {
    Above,
    Below,
}

fn marks_side(annotation: &Annotation) -> MarksSide {
    let side = annotation
        .params
        .as_ref()
        .and_then(|params| {
            params
                .get("side")
                .or_else(|| params.get("mark_side"))
                .or_else(|| params.get("position"))
        })
        .map(|side| side.trim().to_ascii_lowercase());
    match side.as_deref() {
        Some("below" | "bottom" | "under" | "b" | "下") => MarksSide::Below,
        _ => MarksSide::Above,
    }
}

/// Appends `item` to the page's `annotation` (or `footnote`) region for
/// `annotation` lane bodies, otherwise to the region holding the anchor box.
fn append_rendered_annotation_item(
    document: &mut LayoutDocument,
    page_number: u32,
    anchor_box_id: &str,
    lane: &str,
    item: BoxItem,
) {
    if lane == "annotation" {
        if let Some(page) = document
            .pages
            .iter_mut()
            .find(|page| page.number == page_number)
        {
            let index = page
                .regions
                .iter()
                .position(|region| region.name == "annotation")
                .or_else(|| {
                    page.regions
                        .iter()
                        .position(|region| region.name == "footnote")
                });
            if let Some(index) = index {
                page.regions[index].items.push(item);
                return;
            }
        }
    }
    let _ = document.append_region_item(page_number, anchor_box_id, item);
}

fn anchor_matches(anchor: &Anchor, target: &str) -> bool {
    anchor.id.as_deref() == Some(target) || anchor_id(anchor) == target
}

fn annotation_extra(placed: &PlacedAnnotation) -> serde_json::Map<String, Value> {
    let mut extra = serde_json::Map::new();
    extra.insert(
        "annotation".to_string(),
        Value::String(placed.annotation.clone()),
    );
    extra.insert("kind".to_string(), Value::String(placed.kind.clone()));
    extra
}

fn annotation_no_text_diagnostic(placed: &PlacedAnnotation, reason: &str) -> Diagnostic {
    let mut extra = annotation_extra(placed);
    extra.insert("reason".to_string(), Value::String(reason.to_string()));
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(DiagnosticStage::Content),
        extra,
        ..DiagnosticSourceObject::default()
    });
    Diagnostic::new(
        "ARO-CONTENT-023",
        Severity::Warning,
        format!(
            "annotation `{}`: no renderable text (value or payload)",
            placed.annotation
        ),
    )
    .expect("ARO-CONTENT-023 is registered")
    .with_source(source)
}

fn annotation_unresolved_diagnostic(
    placed: &PlacedAnnotation,
    reason: &str,
    page: Option<u32>,
) -> Diagnostic {
    let mut extra = annotation_extra(placed);
    extra.insert("anchor".to_string(), Value::String(placed.anchor.clone()));
    extra.insert("reason".to_string(), Value::String(reason.to_string()));
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(DiagnosticStage::Psm),
        page,
        extra,
        ..DiagnosticSourceObject::default()
    });
    Diagnostic::new(
        "ARO-PSM-004",
        Severity::Error,
        format!(
            "annotation `{}`: cannot render annotation text: {reason} (anchor `{}`)",
            placed.annotation, placed.anchor
        ),
    )
    .expect("ARO-PSM-004 is registered")
    .with_source(source)
}

fn annotation_font_name(
    layout_spec: Option<&LayoutSpec>,
    anchor_block: Option<&TextBlock>,
) -> String {
    if let Some(font) = layout_spec
        .and_then(|spec| spec.styles.as_ref())
        .and_then(|styles| styles.get(ANNOTATION_STYLE_NAME))
        .and_then(|style| style.font.as_deref())
        .map(str::trim)
        .filter(|font| !font.is_empty())
    {
        return font.to_string();
    }
    anchor_block
        .and_then(block_font_name)
        .unwrap_or_else(|| DEFAULT_FONT_NAME.to_string())
}

fn block_font_name(block: &TextBlock) -> Option<String> {
    let from_run = block
        .lines
        .iter()
        .flat_map(|line| &line.items)
        .find_map(|run| match run {
            Run::TextRun(run) if !run.font.is_empty() => Some(run.font.clone()),
            _ => None,
        });
    from_run.or_else(|| {
        block
            .style
            .as_ref()
            .and_then(|style| style.font.clone())
            .filter(|font| !font.is_empty())
    })
}

/// Column lanes follow the anchor's vertical writing mode; page-level lanes
/// (`margin`, `marks`, `side-line`, `annotation`) keep horizontal text.
fn annotation_is_vertical(anchor_block: Option<&TextBlock>, lane: &str) -> bool {
    let block_vertical = anchor_block.is_some_and(block_is_vertical);
    block_vertical
        && matches!(
            lane,
            "over" | "under" | "interlinear" | "inline_after" | "marker"
        )
}

fn usable_rect(rect: Rect) -> Option<Rect> {
    (rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width.is_finite()
        && rect.height.is_finite()
        && rect.width > 0.0
        && rect.height > 0.0)
        .then_some(rect)
}

fn build_annotation_text_block(
    placed: &PlacedAnnotation,
    text: &str,
    anchor_block: Option<&TextBlock>,
    lane_spec: Option<&LaneSpec>,
    layout_spec: Option<&LayoutSpec>,
    block_id: &str,
) -> Option<TextBlock> {
    build_annotation_text_block_in_rect(
        placed,
        text,
        placed.rect,
        anchor_block,
        lane_spec,
        layout_spec,
        block_id,
    )
}

fn build_annotation_text_block_in_rect(
    placed: &PlacedAnnotation,
    text: &str,
    rect: Rect,
    anchor_block: Option<&TextBlock>,
    lane_spec: Option<&LaneSpec>,
    layout_spec: Option<&LayoutSpec>,
    block_id: &str,
) -> Option<TextBlock> {
    let rect = usable_rect(rect)?;
    let base_font_size = anchor_block
        .map(block_font_size)
        .unwrap_or(DEFAULT_FONT_SIZE);
    let size_ratio = lane_spec
        .and_then(|spec| spec.size_ratio)
        .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
        .unwrap_or(DEFAULT_SIZE_RATIO);
    let font_size = (base_font_size * size_ratio).max(0.1);
    let font_name = annotation_font_name(layout_spec, anchor_block);
    let measurer = GlyphMeasurer::new(&font_name);
    let mut run = ParagraphRun::plain(text, font_size);
    run.font = Some(font_name.clone());
    let runs = [run];
    let vertical = annotation_is_vertical(anchor_block, &placed.lane);
    let (lines, writing_mode) = if vertical {
        let layout = layout_vertical_with(
            &runs,
            &measurer,
            WritingMode::TbRl,
            rect.height,
            font_size,
            Alignment::Left,
            LineBreak::Greedy,
            VerticalLayoutOptions::default(),
        );
        (
            vertical_lines(&layout, &rect, &font_name, block_id),
            WritingMode::TbRl,
        )
    } else {
        (
            horizontal_lines(
                &runs,
                &measurer,
                &rect,
                &font_name,
                font_size,
                placed.orientation,
                block_id,
            ),
            WritingMode::LrTb,
        )
    };
    let mut style = Style {
        font: Some(font_name),
        size: Some(Length::Float(font_size)),
        align: Some(Alignment::Left),
        writing_mode: Some(writing_mode),
        ..Style::default()
    };
    if vertical {
        style.text_orientation = Some(TextOrientation::Mixed);
    }
    Some(TextBlock {
        id: block_id.to_string(),
        role: Some(ANNOTATION_ROLE.to_string()),
        rect,
        lines,
        style: Some(style),
        character_grid: None,
        layer: placed.layer.clone().filter(|layer| !layer.is_empty()),
    })
}

/// Splits a vertical `inline_after` annotation into two sub-columns inside
/// its lane rect (design 13 pass 3.2).
///
/// Returns `None` when the anchor block is not vertical or the text fits in
/// a single sub-column (the caller then renders one block). For `tb_rl`
/// writing the first column (`ann-{id}-c1`) is the right half of the lane
/// rect and the second (`ann-{id}-c2`) the left half; the first column takes
/// the maximum character count that fits the lane height and the remainder
/// continues in the second column.
fn split_inline_after_columns(
    placed: &PlacedAnnotation,
    text: &str,
    anchor_block: Option<&TextBlock>,
    lane_spec: Option<&LaneSpec>,
    layout_spec: Option<&LayoutSpec>,
) -> Option<Vec<TextBlock>> {
    let anchor_block = anchor_block.filter(|block| block_is_vertical(block))?;
    let rect = usable_rect(placed.rect)?;
    let base_font_size = block_font_size(anchor_block);
    let size_ratio = lane_spec
        .and_then(|spec| spec.size_ratio)
        .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
        .unwrap_or(DEFAULT_SIZE_RATIO);
    let font_size = (base_font_size * size_ratio).max(0.1);
    let font_name = annotation_font_name(layout_spec, Some(anchor_block));
    let measurer = GlyphMeasurer::new(&font_name);
    let max_chars = max_chars_fitting_column(&measurer, text, font_size, rect.height);
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return None;
    }
    let split = max_chars.max(1);
    let first: String = chars[..split].iter().collect();
    let second: String = chars[split..].iter().collect();
    if second.is_empty() {
        return None;
    }
    let half_width = rect.width / 2.0;
    let first_rect = Rect {
        x: rect.x + half_width,
        y: rect.y,
        width: half_width,
        height: rect.height,
    };
    let second_rect = Rect {
        x: rect.x,
        y: rect.y,
        width: half_width,
        height: rect.height,
    };
    let first_id = annotation_column_text_block_id(&placed.annotation, 1);
    let second_id = annotation_column_text_block_id(&placed.annotation, 2);
    let first_block = build_annotation_text_block_in_rect(
        placed,
        &first,
        first_rect,
        Some(anchor_block),
        lane_spec,
        layout_spec,
        &first_id,
    )?;
    let second_block = build_annotation_text_block_in_rect(
        placed,
        &second,
        second_rect,
        Some(anchor_block),
        lane_spec,
        layout_spec,
        &second_id,
    )?;
    Some(vec![first_block, second_block])
}

/// Maximum number of characters of `text` that fit a vertical sub-column of
/// `height` points at `font_size`.
fn max_chars_fitting_column(
    measurer: &GlyphMeasurer,
    text: &str,
    font_size: f64,
    height: f64,
) -> usize {
    if !height.is_finite() || height <= 0.0 {
        return 0;
    }
    let mut total = 0.0;
    let mut count = 0usize;
    for character in text.chars() {
        let orientation = orientation_for_character(character, TextOrientation::Mixed);
        let advance = vertical_advance(measurer, character, font_size, orientation);
        let advance = if advance.is_finite() && advance > 0.0 {
            advance
        } else {
            font_size
        };
        if count > 0 && total + advance > height + 1e-9 {
            break;
        }
        total += advance;
        count += 1;
    }
    count
}

/// Builds the `marks` lane text block: one small mark glyph beside each base
/// glyph (design 13 pass 3.3 / 2.2-2.3).
#[allow(clippy::too_many_arguments)]
fn build_marks_text_block(
    placed: &PlacedAnnotation,
    annotation: &Annotation,
    mark: &str,
    anchor_block: Option<&TextBlock>,
    glyph_rects: &[Rect],
    lane_spec: Option<&LaneSpec>,
    layout_spec: Option<&LayoutSpec>,
    block_id: &str,
) -> Option<TextBlock> {
    let rect = usable_rect(placed.rect)?;
    let base_font_size = anchor_block
        .map(block_font_size)
        .unwrap_or(DEFAULT_FONT_SIZE);
    let size_ratio = lane_spec
        .and_then(|spec| spec.size_ratio)
        .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
        .unwrap_or(DEFAULT_SIZE_RATIO);
    let font_size = (base_font_size * size_ratio).max(0.1);
    let font_name = annotation_font_name(layout_spec, anchor_block);
    let measurer = GlyphMeasurer::new(&font_name);
    let vertical = anchor_block.is_some_and(block_is_vertical);
    let side = marks_side(annotation);
    let ascender = measurer.ascender(font_size);
    let mut lines = Vec::with_capacity(glyph_rects.len());
    for (index, glyph) in glyph_rects.iter().enumerate() {
        let (baseline, advances, extent) = if vertical {
            let advances: Vec<f64> = mark
                .chars()
                .map(|character| {
                    let advance =
                        vertical_advance(&measurer, character, font_size, Orientation::Upright);
                    if advance.is_finite() && advance > 0.0 {
                        advance
                    } else {
                        font_size
                    }
                })
                .collect();
            let extent: f64 = advances.iter().sum();
            let x = glyph.x + glyph.width;
            let y = glyph.y + (glyph.height - extent).max(0.0) / 2.0;
            (Point { x, y }, advances, extent)
        } else {
            let advances: Vec<f64> = mark
                .chars()
                .map(|character| {
                    let advance = measurer.advance_width(character, font_size);
                    if advance.is_finite() && advance > 0.0 {
                        advance
                    } else {
                        font_size * 0.5
                    }
                })
                .collect();
            let extent: f64 = advances.iter().sum();
            let x = glyph.x + (glyph.width - extent).max(0.0) / 2.0;
            let top = match side {
                MarksSide::Above => glyph.y - font_size,
                MarksSide::Below => glyph.y + glyph.height,
            };
            (
                Point {
                    x,
                    y: top + ascender,
                },
                advances,
                extent,
            )
        };
        let run = Run::TextRun(TextRun {
            id: format!("{block_id}-l{index}-r0"),
            font: font_name.clone(),
            size: font_size,
            text: Some(mark.to_string()),
            glyphs: None,
            advances: Some(advances),
            offsets: None,
            direction: if vertical {
                TextDirection::Ttb
            } else {
                TextDirection::Ltr
            },
            orientation: Orientation::Upright,
            style: Some(run_style(&font_name, font_size)),
            decorations: None,
        });
        lines.push(Line {
            kind: LineKind::Line,
            id: format!("{block_id}-l{index}"),
            baseline,
            size: Size {
                width: if vertical { font_size } else { extent },
                height: if vertical { extent } else { font_size },
            },
            items: vec![run],
            align: Some(Alignment::Left),
        });
    }
    let mut style = Style {
        font: Some(font_name),
        size: Some(Length::Float(font_size)),
        align: Some(Alignment::Left),
        writing_mode: Some(if vertical {
            WritingMode::TbRl
        } else {
            WritingMode::LrTb
        }),
        ..Style::default()
    };
    if vertical {
        style.text_orientation = Some(TextOrientation::Mixed);
    }
    Some(TextBlock {
        id: block_id.to_string(),
        role: Some(ANNOTATION_ROLE.to_string()),
        rect,
        lines,
        style: Some(style),
        character_grid: None,
        layer: placed.layer.clone().filter(|layer| !layer.is_empty()),
    })
}

fn run_style(font: &str, size: f64) -> Style {
    Style {
        font: Some(font.to_string()),
        size: Some(Length::Float(size)),
        align: Some(Alignment::Left),
        ..Style::default()
    }
}

fn horizontal_lines(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    rect: &Rect,
    font_name: &str,
    font_size: f64,
    orientation: Option<Orientation>,
    block_id: &str,
) -> Vec<Line> {
    let laid = textlayout::greedy_layout(runs, measurer, rect.width, Alignment::Left);
    let ascender = measurer.ascender(font_size);
    let orientation = orientation.unwrap_or(Orientation::Upright);
    laid.iter()
        .enumerate()
        .map(|(line_index, line)| {
            let baseline = Point {
                x: rect.x + line.x_offset(),
                y: rect.y + ascender + line_index as f64 * font_size,
            };
            let mut items = Vec::new();
            for (run_index, placed_run) in line.placed_runs.iter().enumerate() {
                let run = &placed_run.run;
                if run.text.is_empty() {
                    continue;
                }
                let font = run.font.clone().unwrap_or_else(|| font_name.to_string());
                let size = run.font_size * run.font_size_scale;
                let run_measurer = GlyphMeasurer::new(&font);
                let advances: Vec<f64> = run
                    .text
                    .chars()
                    .map(|character| run_measurer.advance_width(character, size))
                    .collect();
                let offsets = (placed_run.x_offset != 0.0).then(|| {
                    vec![Point {
                        x: placed_run.x_offset,
                        y: 0.0,
                    }]
                });
                let direction = match run.direction.unwrap_or(RunDirection::Ltr) {
                    RunDirection::Ltr => TextDirection::Ltr,
                    RunDirection::Rtl => TextDirection::Rtl,
                };
                items.push(Run::TextRun(TextRun {
                    id: format!("{block_id}-l{line_index}-r{run_index}"),
                    font: font.clone(),
                    size,
                    text: Some(run.text.clone()),
                    glyphs: None,
                    advances: Some(advances),
                    offsets,
                    direction,
                    orientation,
                    style: Some(run_style(&font, size)),
                    decorations: None,
                }));
            }
            Line {
                kind: LineKind::Line,
                id: format!("{block_id}-l{line_index}"),
                baseline,
                size: Size {
                    width: line.width,
                    height: font_size,
                },
                items,
                align: Some(line.align),
            }
        })
        .collect()
}

fn vertical_lines(
    layout: &VerticalLayout,
    rect: &Rect,
    font_name: &str,
    block_id: &str,
) -> Vec<Line> {
    layout
        .columns
        .iter()
        .enumerate()
        .map(|(column_index, column)| {
            let column_x = rect.x + column.x;
            let inline_offset = column.line.x_offset();
            let mut items = Vec::new();
            for (run_index, placed_run) in column.line.placed_runs.iter().enumerate() {
                let run = &placed_run.run;
                if run.text.is_empty() {
                    continue;
                }
                let font = run.font.clone().unwrap_or_else(|| font_name.to_string());
                let size = run.font_size * run.font_size_scale;
                let run_measurer = GlyphMeasurer::new(&font);
                let orientation = run.vertical_orientation.unwrap_or(Orientation::Upright);
                let chars: Vec<char> = run.text.chars().collect();
                let tcy_share = if run.tate_chu_yoko && !chars.is_empty() {
                    Some(crate::textlayout::vertical::tcy_cell_advance(size) / chars.len() as f64)
                } else {
                    None
                };
                let advances: Vec<f64> = chars
                    .iter()
                    .map(|character| match tcy_share {
                        Some(share) => share,
                        None => vertical_advance(&run_measurer, *character, size, orientation),
                    })
                    .collect();
                let run_advance: f64 = advances.iter().sum();
                let offsets = match orientation {
                    Orientation::Rotated => {
                        let offset_x = run_measurer.ascender(size);
                        let offset_y = inline_offset + placed_run.x_offset + run_advance;
                        (offset_x != 0.0 || offset_y != 0.0).then(|| {
                            vec![Point {
                                x: offset_x,
                                y: offset_y,
                            }]
                        })
                    }
                    Orientation::Upright => {
                        let offset_y = inline_offset + placed_run.x_offset;
                        (offset_y != 0.0).then(|| {
                            vec![Point {
                                x: 0.0,
                                y: offset_y,
                            }]
                        })
                    }
                };
                items.push(Run::TextRun(TextRun {
                    id: format!("{block_id}-c{column_index}-r{run_index}"),
                    font: font.clone(),
                    size,
                    text: Some(run.text.clone()),
                    glyphs: None,
                    advances: Some(advances),
                    offsets,
                    direction: TextDirection::Ttb,
                    orientation,
                    style: Some(run_style(&font, size)),
                    decorations: None,
                }));
            }
            Line {
                kind: LineKind::Line,
                id: format!("{block_id}-l{column_index}"),
                baseline: Point {
                    x: column_x,
                    y: rect.y,
                },
                size: Size {
                    width: column.width,
                    height: layout.height,
                },
                items,
                align: Some(column.line.align),
            }
        })
        .collect()
}

#[derive(Default)]
struct PlacementState {
    placed: Vec<PlacedAnnotation>,
    occupied: Vec<Occupant>,
    diagnostics: Vec<Diagnostic>,
}

/// An annotation already placed by this pass, tracked for collision checks.
struct Occupant {
    page: u32,
    lane: &'static str,
    rect: Rect,
}

struct ResolvedTarget<'a> {
    anchor: &'a Anchor,
    base_range: Option<IndexRange>,
}

/// The laid-out box an anchor points at, with its page for page-level lanes.
struct BoxLocation<'a> {
    page: &'a Page,
    rect: Rect,
    text_block: Option<&'a TextBlock>,
}

fn place_one(
    document: &LayoutDocument,
    content: &Content,
    layout_spec: &LayoutSpec,
    annotation: &Annotation,
    state: &mut PlacementState,
) {
    let Some(resolved) = resolve_target(document, content, annotation, state) else {
        return;
    };
    let anchor = resolved.anchor;
    let anchor_id = anchor_id(anchor);
    let Some(location) = find_box(document, &anchor.box_id) else {
        state.push_missing_box(annotation, &anchor_id, anchor);
        return;
    };
    let spec = layout_spec
        .annotation_lanes
        .as_ref()
        .and_then(|lanes| lanes.get(&annotation.kind));
    let lane = resolve_lane(annotation, spec);
    let lane_name = lane_name(lane);
    let font_size = location
        .text_block
        .map(block_font_size)
        .unwrap_or(DEFAULT_FONT_SIZE);
    let size_ratio = spec
        .and_then(|lane_spec| lane_spec.size_ratio)
        .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
        .unwrap_or(DEFAULT_SIZE_RATIO);
    let height = (font_size * size_ratio).max(0.0);
    let gap = spec
        .and_then(|lane_spec| lane_spec.gap.as_ref())
        .and_then(length_to_pt)
        .filter(|gap| gap.is_finite() && *gap >= 0.0)
        .unwrap_or(DEFAULT_GAP);
    let vertical = location.text_block.is_some_and(block_is_vertical);
    let base = base_rect(
        location.text_block,
        location.rect,
        resolved.base_range,
        anchor.source.offset_range,
    );
    let rect = lane_rect(
        lane,
        location.page,
        location.rect,
        base,
        gap,
        height,
        vertical,
    );
    let collision = spec
        .and_then(|lane_spec| lane_spec.collision)
        .unwrap_or(Collision::Stack);
    let Some(rect) = avoid_collisions(
        rect,
        collision,
        gap,
        location.page.number,
        lane_name,
        &state.occupied,
    ) else {
        return;
    };
    state.occupied.push(Occupant {
        page: location.page.number,
        lane: lane_name,
        rect,
    });
    state.placed.push(PlacedAnnotation {
        annotation: annotation.id.clone(),
        kind: annotation.kind.clone(),
        layer: annotation.layer.clone(),
        anchor: anchor_id,
        base_range: resolved.base_range,
        lane: lane_name.to_string(),
        rect,
        orientation: Some(resolve_orientation(spec, lane)),
        continuation: Some(false),
    });
}

fn anchor_id(anchor: &Anchor) -> String {
    anchor.id.clone().unwrap_or_else(|| {
        if anchor.source.node.is_empty() {
            format!("anchor-{}", anchor.box_id)
        } else {
            format!("anchor-{}", anchor.source.node)
        }
    })
}

fn resolve_lane(annotation: &Annotation, spec: Option<&LaneSpec>) -> LaneKind {
    if let Some(lane_spec) = spec {
        return lane_spec.lane;
    }
    LaneRegistry::builtin()
        .for_annotation_kind(&annotation.kind)
        .unwrap_or(LaneKind::Annotation)
}

/// Canonical lane name for a [`LaneKind`] (matches [`LaneRegistry`] names).
fn lane_name(lane: LaneKind) -> &'static str {
    match lane {
        LaneKind::Over => "over",
        LaneKind::Under => "under",
        LaneKind::InlineAfter => "inline_after",
        LaneKind::Margin => "margin",
        LaneKind::Marks => "marks",
        LaneKind::Interlinear => "interlinear",
        LaneKind::Marker => "marker",
        LaneKind::SideLine => "side-line",
        LaneKind::Annotation => "annotation",
    }
}

fn resolve_orientation(spec: Option<&LaneSpec>, lane: LaneKind) -> Orientation {
    let requested = spec
        .and_then(|lane_spec| lane_spec.orientation)
        .or_else(|| {
            LaneRegistry::builtin()
                .spec(lane_name(lane))
                .map(|lane_spec| lane_spec.default_orientation)
        })
        .unwrap_or(LaneOrientation::Auto);
    match requested {
        LaneOrientation::Rotated => Orientation::Rotated,
        LaneOrientation::Upright | LaneOrientation::Auto => Orientation::Upright,
    }
}

// ---------------------------------------------------------------------------
// Target resolution
// ---------------------------------------------------------------------------

fn resolve_target<'a>(
    document: &'a LayoutDocument,
    content: &Content,
    annotation: &Annotation,
    state: &mut PlacementState,
) -> Option<ResolvedTarget<'a>> {
    match &annotation.target {
        Target::CharRange {
            node, start, end, ..
        } => {
            let Some(anchor) = find_anchor_covering(document, node, *start, *end) else {
                state.push_unresolved(
                    annotation,
                    format!(
                        "annotation `{}`: no anchor for node `{node}`",
                        annotation.id
                    ),
                );
                return None;
            };
            let source = anchor.source.offset_range;
            if start > end || *start < source[0] || *end > source[1] {
                state.push_range_out_of_bounds(annotation, node, *start, *end, source);
                return None;
            }
            Some(ResolvedTarget {
                anchor,
                base_range: Some([*start, *end]),
            })
        }
        Target::NodeRef { target } => {
            let candidates = node_ref_candidates(document, content, *target);
            let anchor = candidates
                .iter()
                .find_map(|node| find_anchor_by_node(document, node));
            match anchor {
                Some(anchor) => Some(ResolvedTarget {
                    anchor,
                    base_range: anchor.glyph_range.or(Some(anchor.source.offset_range)),
                }),
                None => {
                    let label = match target {
                        NodeRefTarget::Title => "title",
                        NodeRefTarget::Full => "full",
                    };
                    state.push_unresolved(
                        annotation,
                        format!(
                            "annotation `{}`: node reference `@{label}` has no anchor",
                            annotation.id
                        ),
                    );
                    None
                }
            }
        }
        Target::VerseRange {
            line,
            char,
            end,
            whole,
        } => {
            let Some(anchor) = verse_node_candidates(*line)
                .iter()
                .find_map(|node| find_anchor_by_node(document, node))
            else {
                state.push_unresolved(
                    annotation,
                    format!(
                        "annotation `{}`: no anchor for verse line {line}",
                        annotation.id
                    ),
                );
                return None;
            };
            let source = anchor.source.offset_range;
            let base_range = if *whole == Some(true) || char.is_none() {
                anchor.glyph_range.or(Some(source))
            } else {
                let start = char.unwrap_or(0);
                let finish = end.unwrap_or(source[1]);
                if start > finish || start < source[0] || finish > source[1] {
                    state.push_range_out_of_bounds(
                        annotation,
                        &format!("v-{line}"),
                        start,
                        finish,
                        source,
                    );
                    return None;
                }
                Some([start, finish])
            };
            Some(ResolvedTarget { anchor, base_range })
        }
        Target::TextQuote { quote, verse_hint } => {
            resolve_text_quote(document, annotation, quote, *verse_hint, state)
        }
        Target::Marker { marker_id } => {
            let candidates = [
                format!("marker-{marker_id}"),
                format!("marker:{marker_id}"),
                format!("{{{marker_id}}}"),
                marker_id.to_string(),
            ];
            let anchor = candidates
                .iter()
                .find_map(|node| find_anchor_by_node(document, node));
            match anchor {
                Some(anchor) => Some(ResolvedTarget {
                    anchor,
                    base_range: anchor.glyph_range.or(Some(anchor.source.offset_range)),
                }),
                None => {
                    state.push_unresolved(
                        annotation,
                        format!(
                            "annotation `{}`: marker {{{marker_id}}} has no anchor",
                            annotation.id
                        ),
                    );
                    None
                }
            }
        }
    }
}

fn resolve_text_quote<'a>(
    document: &'a LayoutDocument,
    annotation: &Annotation,
    quote: &str,
    verse_hint: Option<u32>,
    state: &mut PlacementState,
) -> Option<ResolvedTarget<'a>> {
    let quote_len = char_len(quote);
    if let Some(line) = verse_hint {
        for node in verse_node_candidates(line) {
            let Some(anchor) = find_anchor_by_node(document, &node) else {
                continue;
            };
            let Some(block) = find_text_block(document, &anchor.box_id) else {
                continue;
            };
            if let Some(start) = find_quote_offset(&block_text(block), quote) {
                return Some(ResolvedTarget {
                    anchor,
                    base_range: Some([start, start + quote_len]),
                });
            }
        }
    }
    let mut seen_boxes: BTreeSet<&str> = BTreeSet::new();
    let mut first: Option<(&'a Anchor, u32)> = None;
    let mut matches = 0usize;
    for anchor in &document.anchors {
        if !seen_boxes.insert(anchor.box_id.as_str()) {
            continue;
        }
        let Some(block) = find_text_block(document, &anchor.box_id) else {
            continue;
        };
        let text = block_text(block);
        let count = count_quote_matches(&text, quote);
        if count == 0 {
            continue;
        }
        matches += count;
        if first.is_none() {
            if let Some(start) = find_quote_offset(&text, quote) {
                first = Some((anchor, start));
            }
        }
    }
    match first {
        Some((anchor, start)) => {
            if matches > 1 {
                state.push_ambiguous_quote(annotation, quote, matches);
            }
            Some(ResolvedTarget {
                anchor,
                base_range: Some([start, start + quote_len]),
            })
        }
        None => {
            state.push_unresolved(
                annotation,
                format!(
                    "annotation `{}`: text quote `{quote}` was not found in any anchor box",
                    annotation.id
                ),
            );
            None
        }
    }
}

fn find_anchor_by_node<'a>(document: &'a LayoutDocument, node: &str) -> Option<&'a Anchor> {
    document
        .anchors
        .iter()
        .find(|anchor| anchor.source.node == node)
}

fn find_anchor_covering<'a>(
    document: &'a LayoutDocument,
    node: &str,
    start: u32,
    end: u32,
) -> Option<&'a Anchor> {
    let mut fallback = None;
    for anchor in &document.anchors {
        if anchor.source.node != node {
            continue;
        }
        let range = anchor.source.offset_range;
        if start >= range[0] && end <= range[1] {
            return Some(anchor);
        }
        if fallback.is_none() {
            fallback = Some(anchor);
        }
    }
    fallback
}

fn verse_node_candidates(line: u32) -> [String; 3] {
    [
        format!("v-{line}"),
        format!("verse-{line}"),
        format!("line-{line}"),
    ]
}

fn node_ref_candidates(
    document: &LayoutDocument,
    content: &Content,
    target: NodeRefTarget,
) -> Vec<String> {
    let mut candidates = Vec::new();
    match target {
        NodeRefTarget::Title => {
            candidates.extend(section_ids(content));
            if let Some(id) = &content.meta.id {
                candidates.push(id.clone());
            }
            candidates.push("title".to_string());
        }
        NodeRefTarget::Full => {
            if let Some(id) = &content.meta.id {
                candidates.push(id.clone());
            }
            if let Some(id) = &document.document.id {
                candidates.push(id.clone());
            }
            candidates.push("full".to_string());
            candidates.push("document".to_string());
        }
    }
    candidates
}

/// Section ids of the content body in document order (the `@title` anchor
/// candidates).
fn section_ids(content: &Content) -> Vec<String> {
    let mut ids = Vec::new();
    collect_section_ids(&content.body, &mut ids);
    ids
}

fn collect_section_ids(blocks: &[Block], ids: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Section(section) => {
                ids.push(section.id.clone());
                collect_section_ids(&section.blocks, ids);
            }
            Block::List(list) => {
                for item in &list.items {
                    if let Some(blocks) = &item.blocks {
                        collect_section_ids(blocks, ids);
                    }
                }
            }
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        if let Some(blocks) = &cell.blocks {
                            collect_section_ids(blocks, ids);
                        }
                    }
                }
            }
            Block::Note(note) => collect_section_ids(&note.blocks, ids),
            Block::Example(example) => collect_section_ids(&example.blocks, ids),
            Block::Definition(definition) => collect_section_ids(&definition.blocks, ids),
            Block::Stanza(stanza) => collect_section_ids(&stanza.blocks, ids),
            Block::Part(part) => {
                if let Some(blocks) = &part.blocks {
                    collect_section_ids(blocks, ids);
                }
            }
            Block::Para(_)
            | Block::Figure(_)
            | Block::Formula(_)
            | Block::VerseLine(_)
            | Block::TextBlock(_)
            | Block::Construct(_) => {}
        }
    }
}

fn char_len(text: &str) -> u32 {
    u32::try_from(text.chars().count()).unwrap_or(u32::MAX)
}

fn find_quote_offset(text: &str, quote: &str) -> Option<u32> {
    if quote.is_empty() {
        return None;
    }
    let byte_index = text.find(quote)?;
    Some(char_len(&text[..byte_index]))
}

fn count_quote_matches(text: &str, quote: &str) -> usize {
    if quote.is_empty() {
        return 0;
    }
    text.match_indices(quote).count()
}

// ---------------------------------------------------------------------------
// Box lookup and base span geometry
// ---------------------------------------------------------------------------

fn find_box<'a>(document: &'a LayoutDocument, box_id: &str) -> Option<BoxLocation<'a>> {
    for page in &document.pages {
        for region in &page.regions {
            for item in &region.items {
                if let Some(location) = find_box_in_item(item, page, box_id) {
                    return Some(location);
                }
            }
        }
    }
    None
}

fn find_text_block<'a>(document: &'a LayoutDocument, box_id: &str) -> Option<&'a TextBlock> {
    find_box(document, box_id).and_then(|location| location.text_block)
}

fn find_box_in_item<'a>(
    item: &'a BoxItem,
    page: &'a Page,
    box_id: &str,
) -> Option<BoxLocation<'a>> {
    match item {
        BoxItem::TextBlock(block) => {
            if block.id == box_id {
                return Some(BoxLocation {
                    page,
                    rect: block.rect,
                    text_block: Some(block),
                });
            }
            block.lines.iter().find_map(|line| {
                line.items
                    .iter()
                    .find_map(|run| find_box_in_run(run, page, box_id))
            })
        }
        BoxItem::Line(line) => {
            if line.id == box_id {
                return Some(BoxLocation {
                    page,
                    rect: line_rect(line),
                    text_block: None,
                });
            }
            line.items
                .iter()
                .find_map(|run| find_box_in_run(run, page, box_id))
        }
        BoxItem::TextRun(_) => None,
        BoxItem::InlineBox(inline) => {
            if inline.id == box_id {
                return Some(BoxLocation {
                    page,
                    rect: inline.rect,
                    text_block: None,
                });
            }
            inline
                .children
                .iter()
                .flatten()
                .find_map(|child| find_box_in_item(child, page, box_id))
        }
        BoxItem::PathRun(run) => {
            if run.id == box_id {
                run.rect.map(|rect| BoxLocation {
                    page,
                    rect,
                    text_block: None,
                })
            } else {
                None
            }
        }
        BoxItem::ImageRun(run) => (run.id == box_id).then_some(BoxLocation {
            page,
            rect: run.rect,
            text_block: None,
        }),
        BoxItem::Image(image) => (image.id == box_id).then_some(BoxLocation {
            page,
            rect: image.rect,
            text_block: None,
        }),
        BoxItem::Path(path) => {
            if path.id == box_id {
                path.rect.map(|rect| BoxLocation {
                    page,
                    rect,
                    text_block: None,
                })
            } else {
                None
            }
        }
        BoxItem::Table(table) => {
            if table.id == box_id {
                return Some(BoxLocation {
                    page,
                    rect: table.rect,
                    text_block: None,
                });
            }
            for row in &table.rows {
                for cell in &row.cells {
                    if cell.id == box_id {
                        return Some(BoxLocation {
                            page,
                            rect: cell.rect,
                            text_block: None,
                        });
                    }
                    if let Some(items) = &cell.items {
                        for child in items {
                            if let Some(found) = find_box_in_item(child, page, box_id) {
                                return Some(found);
                            }
                        }
                    }
                }
            }
            None
        }
        BoxItem::Group(group) => {
            if group.id == box_id {
                return Some(BoxLocation {
                    page,
                    rect: group.rect,
                    text_block: None,
                });
            }
            group
                .children
                .iter()
                .find_map(|child| find_box_in_item(child, page, box_id))
        }
    }
}

fn find_box_in_run<'a>(run: &'a Run, page: &'a Page, box_id: &str) -> Option<BoxLocation<'a>> {
    match run {
        Run::InlineBox(inline) => {
            if inline.id == box_id {
                return Some(BoxLocation {
                    page,
                    rect: inline.rect,
                    text_block: None,
                });
            }
            inline
                .children
                .iter()
                .flatten()
                .find_map(|child| find_box_in_item(child, page, box_id))
        }
        Run::PathRun(run) => {
            if run.id == box_id {
                run.rect.map(|rect| BoxLocation {
                    page,
                    rect,
                    text_block: None,
                })
            } else {
                None
            }
        }
        Run::ImageRun(run) => (run.id == box_id).then_some(BoxLocation {
            page,
            rect: run.rect,
            text_block: None,
        }),
        Run::TextRun(_) => None,
    }
}

fn line_rect(line: &Line) -> Rect {
    Rect {
        x: line.baseline.x,
        y: line.baseline.y - line.size.height,
        width: line.size.width,
        height: line.size.height,
    }
}

fn block_font_size(block: &TextBlock) -> f64 {
    let from_run = block.lines.iter().find_map(|line| {
        line.items.iter().find_map(|run| match run {
            Run::TextRun(run) if run.size.is_finite() && run.size > 0.0 => Some(run.size),
            _ => None,
        })
    });
    if let Some(size) = from_run {
        return size;
    }
    let from_style = block
        .style
        .as_ref()
        .and_then(|style| style.size.as_ref())
        .and_then(length_to_pt)
        .filter(|size| size.is_finite() && *size > 0.0);
    from_style.unwrap_or(DEFAULT_FONT_SIZE)
}

fn run_char_count(run: &Run) -> u32 {
    match run {
        Run::TextRun(run) => run
            .text
            .as_ref()
            .map(|text| char_len(text))
            .or_else(|| {
                run.glyphs
                    .as_ref()
                    .map(|glyphs| u32::try_from(glyphs.len()).unwrap_or(u32::MAX))
            })
            .unwrap_or(0),
        Run::InlineBox(_) | Run::PathRun(_) | Run::ImageRun(_) => 0,
    }
}

fn line_char_count(line: &Line) -> u32 {
    line.items
        .iter()
        .map(run_char_count)
        .fold(0u32, u32::saturating_add)
}

fn block_text(block: &TextBlock) -> String {
    let mut text = String::new();
    for line in &block.lines {
        for run in &line.items {
            if let Run::TextRun(run) = run {
                if let Some(content) = &run.text {
                    text.push_str(content);
                }
            }
        }
    }
    text
}

/// Rect of the base span `base_range` inside the anchor's text block.
///
/// The span is mapped proportionally across the characters of the laid-out
/// lines; a full-block span (or a block without line text metrics) yields
/// the whole block rect.
fn base_rect(
    text_block: Option<&TextBlock>,
    block_rect: Rect,
    base_range: Option<IndexRange>,
    anchor_offset_range: IndexRange,
) -> Rect {
    let Some(range) = base_range else {
        return block_rect;
    };
    let Some(block) = text_block else {
        return block_rect;
    };
    let total: u32 = block
        .lines
        .iter()
        .map(line_char_count)
        .fold(0u32, u32::saturating_add);
    let start = range[0];
    let end = range[1];
    if total == 0 || end <= start {
        return block_rect;
    }
    if block_is_vertical(block) {
        if let Some(rect) = vertical_base_rect(block, range) {
            return rect;
        }
    }
    if start == 0 && end >= total {
        return block_rect;
    }
    let fallback_height = if block.lines.is_empty() {
        block_rect.height
    } else {
        block_rect.height / block.lines.len() as f64
    };
    let mut rects = Vec::new();
    let mut offset = 0u32;
    let mut cursor_y = block_rect.y;
    for line in &block.lines {
        let count = line_char_count(line);
        let line_height = if line.size.height.is_finite() && line.size.height > 0.0 {
            line.size.height
        } else {
            fallback_height
        };
        let line_width = if line.size.width.is_finite() && line.size.width > 0.0 {
            line.size.width
        } else {
            block_rect.width
        };
        if count > 0 && end > offset && start < offset.saturating_add(count) {
            let line_end = offset.saturating_add(count);
            let local_start = start.max(offset) - offset;
            let local_end = end.min(line_end).saturating_sub(offset);
            let denominator = f64::from(count);
            let x0 = line.baseline.x + line_width * (f64::from(local_start) / denominator);
            let x1 = line.baseline.x + line_width * (f64::from(local_end) / denominator);
            rects.push(Rect {
                x: x0,
                y: cursor_y,
                width: (x1 - x0).max(0.0),
                height: line_height,
            });
        }
        offset = offset.saturating_add(count);
        cursor_y += line_height;
    }
    if rects.is_empty() {
        // The range falls outside the measured line text; fall back to a
        // proportional slice of the block width.
        let span = anchor_offset_range[1].max(end).max(1);
        let x0 = block_rect.x + block_rect.width * f64::from(start) / f64::from(span);
        let x1 = block_rect.x + block_rect.width * f64::from(end.min(span)) / f64::from(span);
        return Rect {
            x: x0,
            y: block_rect.y,
            width: (x1 - x0).max(0.0),
            height: block_rect.height,
        };
    }
    union_rects(&rects)
}

/// Whether the laid-out text block is set in a vertical writing mode
/// (`tb_rl` / `tb_lr`); vertical PSM lines are columns.
fn block_is_vertical(block: &TextBlock) -> bool {
    block
        .style
        .as_ref()
        .and_then(|style| style.writing_mode)
        .is_some_and(WritingMode::vertical)
}

/// Base span rect of `range` inside a vertical-writing text block.
///
/// Vertical PSM lines are columns: a column's baseline sits at its top edge
/// (canonical y-down coordinates), character offsets advance downward
/// (`ttb`), and a run's uniform offset carries its absolute displacement
/// from the column baseline (for example a vertical punctuation shift or a
/// rotated run anchored at the bottom of its inline span). Per-character
/// rects are unioned in logical reading order.
fn vertical_base_rect(block: &TextBlock, range: IndexRange) -> Option<Rect> {
    vertical_glyph_rects(block, range).map(|rects| union_rects(&rects))
}

/// Per-character base glyph rects for `range` inside a vertical-writing
/// text block, in logical reading order (`ttb` down each column).
fn vertical_glyph_rects(block: &TextBlock, range: IndexRange) -> Option<Vec<Rect>> {
    let start = range[0];
    let end = range[1];
    if end <= start {
        return None;
    }
    let mut rects = Vec::new();
    let mut offset = 0u32;
    for line in &block.lines {
        let count = line_char_count(line);
        if count == 0 {
            continue;
        }
        let line_start = offset;
        let line_end = offset.saturating_add(count);
        offset = line_end;
        let overlaps = end > line_start && start < line_end;
        let column_width = if line.size.width.is_finite() && line.size.width > 0.0 {
            line.size.width
        } else {
            block.rect.width
        };
        let mut cursor_y = line.baseline.y;
        let mut char_index = 0u32;
        for run in &line.items {
            let Run::TextRun(run) = run else {
                continue;
            };
            let char_count = run
                .text
                .as_ref()
                .map(|text| char_len(text))
                .or_else(|| {
                    run.glyphs
                        .as_ref()
                        .map(|glyphs| u32::try_from(glyphs.len()).unwrap_or(u32::MAX))
                })
                .unwrap_or(0);
            if char_count == 0 {
                continue;
            }
            let advance_fallback = if run.size.is_finite() && run.size > 0.0 {
                run.size
            } else {
                column_width
            };
            let advances: Vec<f64> = match run.advances.as_ref() {
                Some(advances)
                    if advances.len() == char_count as usize
                        && advances.iter().all(|advance| advance.is_finite()) =>
                {
                    advances.clone()
                }
                _ => vec![advance_fallback; char_count as usize],
            };
            let uniform_offset = run.offsets.as_ref().and_then(|offsets| {
                let first = *offsets.first()?;
                offsets
                    .iter()
                    .all(|point| point.x == first.x && point.y == first.y)
                    .then_some(first)
            });
            match (run.orientation, uniform_offset) {
                (Orientation::Upright, Some(point)) => {
                    cursor_y = line.baseline.y + point.y;
                }
                (Orientation::Rotated, Some(point)) => {
                    let span: f64 = advances.iter().sum();
                    cursor_y = line.baseline.y + point.y - span;
                }
                _ => {}
            }
            // The base span is the glyph's em cell, centred in the column's
            // line slot (the leading sits on both sides of the column).
            let cell_width = if run.size.is_finite() && run.size > 0.0 && run.size < column_width {
                run.size
            } else {
                column_width
            };
            let cell_x = line.baseline.x + (column_width - cell_width) / 2.0;
            for (index, advance) in advances.iter().enumerate() {
                let global = line_start + char_index + index as u32;
                let advance = if advance.is_finite() {
                    advance.max(0.0)
                } else {
                    advance_fallback
                };
                if overlaps && global >= start && global < end {
                    rects.push(Rect {
                        x: cell_x,
                        y: cursor_y,
                        width: cell_width,
                        height: advance,
                    });
                }
                cursor_y += advance;
            }
            char_index += char_count;
        }
    }
    (!rects.is_empty()).then_some(rects)
}

/// Per-character base glyph rects for `base_range` inside the anchor's text
/// block, used by the `marks` lane. Returns `None` when the block carries no
/// per-glyph geometry for the range (the caller then falls back to one block
/// in the placed rect).
fn base_glyph_rects(
    text_block: &TextBlock,
    block_rect: Rect,
    base_range: Option<IndexRange>,
) -> Option<Vec<Rect>> {
    let range = base_range?;
    if range[1] <= range[0] {
        return None;
    }
    if block_is_vertical(text_block) {
        return vertical_glyph_rects(text_block, range);
    }
    horizontal_glyph_rects(text_block, block_rect, range)
}

/// Per-character base glyph rects for `range` inside a horizontal text
/// block: characters are distributed proportionally across the laid-out
/// line widths (matching [`base_rect`]).
fn horizontal_glyph_rects(
    block: &TextBlock,
    block_rect: Rect,
    range: IndexRange,
) -> Option<Vec<Rect>> {
    let start = range[0];
    let end = range[1];
    if end <= start {
        return None;
    }
    let total: u32 = block
        .lines
        .iter()
        .map(line_char_count)
        .fold(0u32, u32::saturating_add);
    if total == 0 {
        return None;
    }
    let fallback_height = if block.lines.is_empty() {
        block_rect.height
    } else {
        block_rect.height / block.lines.len() as f64
    };
    let mut rects = Vec::new();
    let mut offset = 0u32;
    let mut cursor_y = block_rect.y;
    for line in &block.lines {
        let count = line_char_count(line);
        let line_height = if line.size.height.is_finite() && line.size.height > 0.0 {
            line.size.height
        } else {
            fallback_height
        };
        let line_width = if line.size.width.is_finite() && line.size.width > 0.0 {
            line.size.width
        } else {
            block_rect.width
        };
        if count > 0 && end > offset && start < offset.saturating_add(count) {
            let line_end = offset.saturating_add(count);
            let local_start = start.max(offset) - offset;
            let local_end = end.min(line_end).saturating_sub(offset);
            let denominator = f64::from(count);
            for local in local_start..local_end {
                let x0 = line.baseline.x + line_width * (f64::from(local) / denominator);
                let x1 = line.baseline.x + line_width * (f64::from(local + 1) / denominator);
                rects.push(Rect {
                    x: x0,
                    y: cursor_y,
                    width: (x1 - x0).max(0.0),
                    height: line_height,
                });
            }
        }
        offset = offset.saturating_add(count);
        cursor_y += line_height;
    }
    (!rects.is_empty()).then_some(rects)
}

fn union_rects(rects: &[Rect]) -> Rect {
    let x0 = rects
        .iter()
        .map(|rect| rect.x)
        .fold(f64::INFINITY, f64::min);
    let y0 = rects
        .iter()
        .map(|rect| rect.y)
        .fold(f64::INFINITY, f64::min);
    let x1 = rects
        .iter()
        .map(|rect| rect.x + rect.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let y1 = rects
        .iter()
        .map(|rect| rect.y + rect.height)
        .fold(f64::NEG_INFINITY, f64::max);
    Rect {
        x: x0,
        y: y0,
        width: (x1 - x0).max(0.0),
        height: (y1 - y0).max(0.0),
    }
}

// ---------------------------------------------------------------------------
// Lane geometry
// ---------------------------------------------------------------------------

fn region_rect(page: &Page, name: &str) -> Option<Rect> {
    page.regions
        .iter()
        .find(|region| region.name == name)
        .map(|region| region.rect)
}

fn lane_rect(
    lane: LaneKind,
    page: &Page,
    block_rect: Rect,
    base: Rect,
    gap: f64,
    height: f64,
    vertical: bool,
) -> Rect {
    if vertical {
        return vertical_lane_rect(lane, page, block_rect, base, gap, height);
    }
    match lane {
        LaneKind::Over => Rect {
            x: base.x,
            y: base.y - gap - height,
            width: base.width,
            height,
        },
        LaneKind::Under => Rect {
            x: base.x,
            y: base.y + base.height + gap,
            width: base.width,
            height,
        },
        LaneKind::InlineAfter => Rect {
            x: base.x + base.width + gap,
            y: base.y,
            width: base.width,
            height: base.height,
        },
        LaneKind::Margin => margin_rect(page, base, gap, height),
        LaneKind::Marks => base,
        LaneKind::Interlinear => Rect {
            x: base.x,
            y: base.y + base.height + gap,
            width: base.width,
            height,
        },
        LaneKind::Marker => Rect {
            x: base.x,
            y: base.y - gap - height,
            width: height,
            height,
        },
        LaneKind::SideLine => Rect {
            x: base.x,
            y: base.y + base.height + gap,
            width: base.width,
            height: SIDE_LINE_THICKNESS,
        },
        LaneKind::Annotation => annotation_rect(page, block_rect, gap, height),
    }
}

/// Lane geometry in vertical writing: the inline axis runs downward inside
/// a column and the block axis runs right-to-left (`tb_rl`).
///
/// `height` is the lane thickness (`font_size × size_ratio`). Ruby
/// (`over`) sits beside the base on the right of the column; `under` and
/// `interlinear` sit on the left; `inline_after` continues below the base
/// along the column; `marker` is a small box at the base start on the
/// right; `side-line` is a thin rule along the left of the base. `marks`
/// and the `annotation` body stream are unchanged from horizontal writing.
fn vertical_lane_rect(
    lane: LaneKind,
    page: &Page,
    block_rect: Rect,
    base: Rect,
    gap: f64,
    height: f64,
) -> Rect {
    match lane {
        LaneKind::Over => Rect {
            x: base.x + base.width + gap,
            y: base.y,
            width: height,
            height: base.height,
        },
        LaneKind::Under | LaneKind::Interlinear => Rect {
            x: base.x - gap - height,
            y: base.y,
            width: height,
            height: base.height,
        },
        LaneKind::InlineAfter => Rect {
            x: base.x,
            y: base.y + base.height + gap,
            width: base.width,
            height: base.height,
        },
        LaneKind::Margin => margin_rect(page, base, gap, height),
        LaneKind::Marks => base,
        LaneKind::Marker => Rect {
            x: base.x + base.width + gap,
            y: base.y,
            width: height,
            height,
        },
        LaneKind::SideLine => Rect {
            x: base.x - gap - SIDE_LINE_THICKNESS,
            y: base.y,
            width: SIDE_LINE_THICKNESS,
            height: base.height,
        },
        LaneKind::Annotation => annotation_rect(page, block_rect, gap, height),
    }
}

/// Places the annotation in the page margin, preferring the right margin
/// (the wider margin wins ties) and falling back to the left margin.
fn margin_rect(page: &Page, base: Rect, gap: f64, height: f64) -> Rect {
    let media = page.media_box;
    let (x, width) = match region_rect(page, "body") {
        Some(body) => {
            let right_margin = media.x + media.width - (body.x + body.width);
            let left_margin = body.x - media.x;
            if right_margin >= left_margin && right_margin > 0.0 {
                let x = body.x + body.width + gap;
                (x, (right_margin - gap).max(height))
            } else if left_margin > 0.0 {
                let x = media.x + gap;
                (x, (left_margin - gap).max(height))
            } else {
                (media.x + media.width - height - gap, height)
            }
        }
        None => (media.x + media.width - height - gap, height),
    };
    Rect {
        x,
        y: base.y,
        width,
        height,
    }
}

/// Places the annotation body in the page's `annotation` (or `footnote`)
/// region when one exists, otherwise below the anchor's text block.
fn annotation_rect(page: &Page, block_rect: Rect, gap: f64, height: f64) -> Rect {
    if let Some(region) = region_rect(page, "annotation").or_else(|| region_rect(page, "footnote"))
    {
        return Rect {
            x: region.x,
            y: region.y,
            width: region.width,
            height,
        };
    }
    Rect {
        x: block_rect.x,
        y: block_rect.y + block_rect.height + gap,
        width: block_rect.width,
        height,
    }
}

// ---------------------------------------------------------------------------
// Collision policy
// ---------------------------------------------------------------------------

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

fn avoid_collisions(
    mut rect: Rect,
    policy: Collision,
    gap: f64,
    page: u32,
    lane: &'static str,
    occupied: &[Occupant],
) -> Option<Rect> {
    let blockers = |rect: &Rect| -> Vec<&Occupant> {
        occupied
            .iter()
            .filter(|occupant| {
                occupant.page == page && occupant.lane == lane && overlaps(&occupant.rect, rect)
            })
            .collect()
    };
    match policy {
        Collision::Overlap => Some(rect),
        Collision::Drop => blockers(&rect).is_empty().then_some(rect),
        Collision::Stack => {
            for _ in 0..=occupied.len() {
                let colliding = blockers(&rect);
                if colliding.is_empty() {
                    return Some(rect);
                }
                let bottom = colliding
                    .iter()
                    .map(|occupant| occupant.rect.y + occupant.rect.height)
                    .fold(f64::NEG_INFINITY, f64::max);
                let next_y = bottom + gap;
                if !next_y.is_finite() || next_y <= rect.y {
                    break;
                }
                rect.y = next_y;
            }
            Some(rect)
        }
        Collision::Shift => {
            for _ in 0..=occupied.len() {
                let colliding = blockers(&rect);
                if colliding.is_empty() {
                    return Some(rect);
                }
                let right = colliding
                    .iter()
                    .map(|occupant| occupant.rect.x + occupant.rect.width)
                    .fold(f64::NEG_INFINITY, f64::max);
                let next_x = right + gap;
                if !next_x.is_finite() || next_x <= rect.x {
                    break;
                }
                rect.x = next_x;
            }
            Some(rect)
        }
    }
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

impl PlacementState {
    fn push_structured(
        &mut self,
        code: &str,
        severity: Severity,
        message: String,
        stage: DiagnosticStage,
        page: Option<u32>,
        extra: serde_json::Map<String, Value>,
    ) {
        let source = DiagnosticSource::Structured(DiagnosticSourceObject {
            stage: Some(stage),
            page,
            extra,
            ..DiagnosticSourceObject::default()
        });
        if let Ok(diagnostic) = Diagnostic::new(code, severity, message) {
            self.diagnostics.push(diagnostic.with_source(source));
        }
    }

    fn annotation_extra(annotation: &Annotation) -> serde_json::Map<String, Value> {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "annotation".to_string(),
            Value::String(annotation.id.clone()),
        );
        extra.insert("kind".to_string(), Value::String(annotation.kind.clone()));
        extra
    }

    fn push_unresolved(&mut self, annotation: &Annotation, message: String) {
        self.push_structured(
            "ARO-CONTENT-001",
            Severity::Warning,
            message,
            DiagnosticStage::Content,
            None,
            Self::annotation_extra(annotation),
        );
    }

    fn push_range_out_of_bounds(
        &mut self,
        annotation: &Annotation,
        node: &str,
        start: u32,
        end: u32,
        source: IndexRange,
    ) {
        let mut extra = Self::annotation_extra(annotation);
        extra.insert("node".to_string(), Value::String(node.to_string()));
        extra.insert(
            "range".to_string(),
            Value::String(format!("[{start}, {end})")),
        );
        extra.insert(
            "source_range".to_string(),
            Value::String(format!("[{}, {})", source[0], source[1])),
        );
        self.push_structured(
            "ARO-CONTENT-003",
            Severity::Error,
            format!(
                "annotation `{}`: range [{start}, {end}) lies outside `{node}` source range [{}, {})",
                annotation.id, source[0], source[1]
            ),
            DiagnosticStage::Content,
            None,
            extra,
        );
    }

    fn push_ambiguous_quote(&mut self, annotation: &Annotation, quote: &str, matches: usize) {
        let mut extra = Self::annotation_extra(annotation);
        extra.insert("quote".to_string(), Value::String(quote.to_string()));
        extra.insert("matches".to_string(), Value::from(matches));
        self.push_structured(
            "ARO-CONTENT-005",
            Severity::Warning,
            format!(
                "annotation `{}`: text quote `{quote}` matches {matches} locations; using the first",
                annotation.id
            ),
            DiagnosticStage::Content,
            None,
            extra,
        );
    }

    fn push_missing_box(&mut self, annotation: &Annotation, anchor_id: &str, anchor: &Anchor) {
        let mut extra = Self::annotation_extra(annotation);
        extra.insert("anchor".to_string(), Value::String(anchor_id.to_string()));
        extra.insert("box".to_string(), Value::String(anchor.box_id.clone()));
        self.push_structured(
            "ARO-PSM-002",
            Severity::Error,
            format!(
                "annotation `{}`: anchor `{anchor_id}` references missing box id `{}`",
                annotation.id, anchor.box_id
            ),
            DiagnosticStage::Psm,
            Some(anchor.page),
            extra,
        );
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn lane_names_match_the_lane_registry() {
        for (name, spec) in LaneRegistry::builtin().lanes() {
            let Some(kind) = spec.kind else {
                continue;
            };
            assert_eq!(lane_name(kind), name);
        }
    }

    #[test]
    fn overlaps_detects_intersections_but_not_touching_edges() {
        let a = rect(0.0, 0.0, 10.0, 10.0);
        assert!(overlaps(&a, &rect(5.0, 5.0, 10.0, 10.0)));
        assert!(!overlaps(&a, &rect(10.0, 0.0, 10.0, 10.0)));
        assert!(!overlaps(&a, &rect(0.0, 20.0, 10.0, 10.0)));
    }

    #[test]
    fn stack_policy_moves_rects_below_blockers() {
        let occupied = vec![Occupant {
            page: 1,
            lane: "margin",
            rect: rect(10.0, 20.0, 30.0, 5.0),
        }];
        let placed = avoid_collisions(
            rect(10.0, 20.0, 30.0, 5.0),
            Collision::Stack,
            2.0,
            1,
            "margin",
            &occupied,
        )
        .expect("stacked rect");
        assert_eq!(placed, rect(10.0, 27.0, 30.0, 5.0));
    }

    #[test]
    fn drop_policy_skips_colliding_rects_and_shift_moves_right() {
        let occupied = vec![Occupant {
            page: 1,
            lane: "over",
            rect: rect(0.0, 0.0, 10.0, 5.0),
        }];
        assert!(avoid_collisions(
            rect(0.0, 0.0, 10.0, 5.0),
            Collision::Drop,
            2.0,
            1,
            "over",
            &occupied
        )
        .is_none());
        let shifted = avoid_collisions(
            rect(0.0, 0.0, 10.0, 5.0),
            Collision::Shift,
            2.0,
            1,
            "over",
            &occupied,
        )
        .expect("shifted rect");
        assert_eq!(shifted, rect(12.0, 0.0, 10.0, 5.0));
        let kept = avoid_collisions(
            rect(0.0, 0.0, 10.0, 5.0),
            Collision::Overlap,
            2.0,
            1,
            "over",
            &occupied,
        )
        .expect("overlapping rect");
        assert_eq!(kept, rect(0.0, 0.0, 10.0, 5.0));
    }
}
