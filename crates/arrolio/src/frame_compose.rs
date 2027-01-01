//! Frame/story composition core (DesignCraft `crates/compose` frame port).
//!
//! Clean-room reimplementation informed by DesignCraft's frame chain, anchored
//! wrap, notes, table splitting and framegrid composition rules (MIT OR
//! Apache-2.0; see `docs/designcraft-attribution.md`). Operates on the typed
//! [`crate::frame_document`] model:
//!
//! * threaded text-frame chain resolution (`frame_chain`, `compose_frame_chain`)
//!   with explicit overset reporting;
//! * anchored text wrap fixed point (`MIN_WRAP_PASSES = 4`,
//!   `MAX_WRAP_PASSES = 64`, `WRAP_EPSILON = 0.01`) with typed non-convergence
//!   failure;
//! * footnotes placed per column or spanning columns, with overset notes;
//! * table splitting with repeated header/footer rows and span validation;
//! * vertical justification (top/center/bottom/justify).

use std::collections::{BTreeMap, BTreeSet};

use crate::common::Rect;
use crate::error::{ModelError, Result};
use crate::frame_document::{
    FrameDocument, PageItem, Table, TableRowType, TextWrap, VerticalJustification, WrapMode,
};

/// Minimum wrap passes before convergence is accepted.
pub const MIN_WRAP_PASSES: usize = 4;
/// Maximum anchored-wrap passes before typed failure.
pub const MAX_WRAP_PASSES: usize = 64;
/// Wrap fixed-point settle epsilon in points.
pub const WRAP_EPSILON: f64 = 0.01;

// ---------------------------------------------------------------------------
// Threaded frame chains
// ---------------------------------------------------------------------------

/// Geometry of one text frame in a story's thread chain.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSpec {
    pub id: String,
    pub story_id: String,
    pub bounds: Rect,
    pub width: f64,
    pub height: f64,
    pub columns: u32,
    pub inset: [f64; 4],
    pub previous_frame: Option<String>,
    pub next_frame: Option<String>,
    pub vertical_justification: VerticalJustification,
    pub text_wrap: TextWrap,
}

/// One line to place through a frame chain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StoryLine {
    pub height: f64,
}

/// Placement of a contiguous line range in a frame column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinePlacement {
    pub frame_index: usize,
    pub column: usize,
    pub line_start: usize,
    pub line_end: usize,
    pub used_height: f64,
}

/// Result of composing a story through a frame chain.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameComposition {
    pub placements: Vec<LinePlacement>,
    pub overset_lines: usize,
    pub overset: bool,
}

fn collect_story_frames(
    item: &PageItem,
    story_id: &str,
    specs: &mut BTreeMap<String, FrameSpec>,
    order: &mut Vec<String>,
) -> Result<()> {
    match item {
        PageItem::TextFrame {
            id,
            story_id: frame_story,
            bounds,
            previous_frame,
            next_frame,
            columns,
            inset,
            vertical_justification,
            text_wrap,
            ..
        } => {
            if frame_story.as_deref() != Some(story_id) {
                return Ok(());
            }
            let inset = inset.unwrap_or([0.0; 4]);
            if inset.iter().any(|value| !value.is_finite() || *value < 0.0) {
                return Err(ModelError::Validation(format!(
                    "text frame `{id}` has invalid inset"
                )));
            }
            // Inset order is [top, right, bottom, left].
            let width = bounds.width - inset[1] - inset[3];
            let height = bounds.height - inset[0] - inset[2];
            if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                return Err(ModelError::Validation(format!(
                    "text frame `{id}` has no usable area after insets"
                )));
            }
            let columns = columns.unwrap_or(1).max(1);
            specs.insert(
                id.clone(),
                FrameSpec {
                    id: id.clone(),
                    story_id: story_id.to_string(),
                    bounds: *bounds,
                    width,
                    height,
                    columns,
                    inset,
                    previous_frame: previous_frame.clone(),
                    next_frame: next_frame.clone(),
                    vertical_justification: *vertical_justification,
                    text_wrap: text_wrap.clone(),
                },
            );
            order.push(id.clone());
            Ok(())
        }
        PageItem::Group { children, .. } => {
            for child in children {
                collect_story_frames(child, story_id, specs, order)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Resolves the threaded [`FrameSpec`] chain for `story_id` from the document
/// model, following `previous_frame`/`next_frame` links in reading order.
pub fn frame_chain(document: &FrameDocument, story_id: &str) -> Result<Vec<FrameSpec>> {
    document.validate()?;
    let mut specs: BTreeMap<String, FrameSpec> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for spread in &document.spreads {
        for item in &spread.items {
            collect_story_frames(item, story_id, &mut specs, &mut order)?;
        }
    }
    for parent in &document.parent_spreads {
        for item in &parent.items {
            collect_story_frames(item, story_id, &mut specs, &mut order)?;
        }
    }
    if specs.is_empty() {
        return Err(ModelError::Validation(format!(
            "story `{story_id}` has no text frames"
        )));
    }
    let starts: Vec<&String> = order
        .iter()
        .filter(|id| {
            specs
                .get(*id)
                .and_then(|spec| spec.previous_frame.as_deref())
                .is_none_or(|previous| !specs.contains_key(previous))
        })
        .collect();
    if starts.len() != 1 {
        return Err(ModelError::Validation(format!(
            "story `{story_id}` frame chain has {} start frames (expected 1)",
            starts.len()
        )));
    }
    let mut chain = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cursor = Some(starts[0].clone());
    while let Some(id) = cursor {
        if !seen.insert(id.clone()) {
            return Err(ModelError::Validation(format!(
                "story `{story_id}` frame chain has a cycle at `{id}`"
            )));
        }
        let spec = specs.get(&id).ok_or_else(|| {
            ModelError::Validation(format!(
                "story `{story_id}` references unknown frame `{id}`"
            ))
        })?;
        chain.push(spec.clone());
        cursor = match &spec.next_frame {
            Some(next) if specs.contains_key(next) => Some(next.clone()),
            Some(next) if next == "n" => None,
            Some(next) => {
                return Err(ModelError::Validation(format!(
                    "story `{story_id}` has unknown next frame `{next}`"
                )))
            }
            None => None,
        };
    }
    if chain.len() != specs.len() {
        return Err(ModelError::Validation(format!(
            "story `{story_id}` has frames outside the threaded chain"
        )));
    }
    Ok(chain)
}

/// Composes lines through the frame chain's columns, reporting lines that do
/// not fit any column as overset (never silently dropped).
pub fn compose_frame_chain(frames: &[FrameSpec], lines: &[StoryLine]) -> Result<FrameComposition> {
    if frames.is_empty() {
        return Err(ModelError::Validation(
            "frame composition requires at least one frame".to_string(),
        ));
    }
    for frame in frames {
        if !frame.width.is_finite()
            || !frame.height.is_finite()
            || frame.width <= 0.0
            || frame.height <= 0.0
            || frame.columns == 0
        {
            return Err(ModelError::Validation(format!(
                "frame `{}` has invalid geometry or columns",
                frame.id
            )));
        }
    }
    if lines
        .iter()
        .any(|line| !line.height.is_finite() || line.height < 0.0)
    {
        return Err(ModelError::Validation(
            "story lines must have finite non-negative heights".to_string(),
        ));
    }
    let mut placements = Vec::new();
    let mut line_index = 0usize;
    let mut overset_lines = 0usize;
    for (frame_index, frame) in frames.iter().enumerate() {
        let column_height = frame.height / frame.columns as f64;
        for column in 0..frame.columns as usize {
            if line_index >= lines.len() {
                break;
            }
            let start_index = line_index;
            let mut used = 0.0;
            let mut placed_count = 0usize;
            while line_index < lines.len() {
                let height = lines[line_index].height;
                if height > column_height + 1e-9 {
                    // A line taller than this column (and any smaller column)
                    // is reported as overset rather than dropped.
                    overset_lines += 1;
                    line_index += 1;
                    continue;
                }
                if used + height > column_height + 1e-9 {
                    break;
                }
                used += height;
                line_index += 1;
                placed_count += 1;
            }
            if placed_count > 0 {
                placements.push(LinePlacement {
                    frame_index,
                    column,
                    line_start: start_index,
                    line_end: line_index,
                    used_height: used,
                });
            }
        }
    }
    overset_lines += lines.len().saturating_sub(line_index);
    Ok(FrameComposition {
        placements,
        overset_lines,
        overset: overset_lines > 0,
    })
}

// ---------------------------------------------------------------------------
// Anchored text wrap fixed point
// ---------------------------------------------------------------------------

/// One anchored object obstacle for text wrap.
#[derive(Debug, Clone, PartialEq)]
pub struct WrapObstacle {
    pub rect: Rect,
    pub wrap: TextWrap,
}

/// Fixed-point result of anchored text wrap.
#[derive(Debug, Clone, PartialEq)]
pub struct WrapLayout {
    pub line_widths: Vec<f64>,
    pub line_heights: Vec<f64>,
    pub line_tops: Vec<f64>,
    pub passes: usize,
    pub converged: bool,
}

fn wrap_obstacle_rect(rect: &Rect, wrap: &TextWrap) -> Rect {
    // TextWrap offsets order: [top, right, bottom, left].
    Rect {
        x: rect.x - wrap.offsets[3],
        y: rect.y - wrap.offsets[0],
        width: rect.width + wrap.offsets[3] + wrap.offsets[1],
        height: rect.height + wrap.offsets[0] + wrap.offsets[2],
    }
}

fn available_width(measure: f64, top: f64, bottom: f64, obstacles: &[WrapObstacle]) -> f64 {
    let mut blocked = 0.0f64;
    for obstacle in obstacles {
        if obstacle.wrap.mode == WrapMode::None {
            continue;
        }
        let wrapped = wrap_obstacle_rect(&obstacle.rect, &obstacle.wrap);
        if wrapped.y + wrapped.height <= top + 1e-9 || wrapped.y >= bottom - 1e-9 {
            continue;
        }
        let left = wrapped.x.max(0.0);
        let right = (wrapped.x + wrapped.width).min(measure);
        if right > left {
            blocked += right - left;
        }
    }
    (measure - blocked).max(0.0)
}

/// Resolves anchored text wrap to a fixed point. `line_height(width)` returns
/// the height of a line set to `width`; line widths and heights are iterated
/// until both settle within [`WRAP_EPSILON`] (after at least
/// [`MIN_WRAP_PASSES`]) or typed failure is returned after
/// [`MAX_WRAP_PASSES`].
pub fn resolve_anchored_wrap(
    measure: f64,
    obstacles: &[WrapObstacle],
    max_lines: usize,
    line_height: impl Fn(f64) -> f64,
) -> Result<WrapLayout> {
    if !measure.is_finite() || measure <= 0.0 || max_lines == 0 {
        return Err(ModelError::Validation(
            "anchored wrap requires a positive measure and line limit".to_string(),
        ));
    }
    for obstacle in obstacles {
        if [
            obstacle.rect.x,
            obstacle.rect.y,
            obstacle.rect.width,
            obstacle.rect.height,
        ]
        .iter()
        .any(|value| !value.is_finite())
            || obstacle.rect.width < 0.0
            || obstacle.rect.height < 0.0
            || obstacle
                .wrap
                .offsets
                .iter()
                .any(|offset| !offset.is_finite())
        {
            return Err(ModelError::Validation(
                "wrap obstacles need finite non-negative geometry".to_string(),
            ));
        }
    }
    let mut widths = vec![measure; max_lines];
    let mut heights = vec![line_height(measure); max_lines];
    if heights
        .iter()
        .any(|height| !height.is_finite() || *height <= 0.0)
    {
        return Err(ModelError::Validation(
            "line height must be positive finite".to_string(),
        ));
    }
    for pass in 1..=MAX_WRAP_PASSES {
        let mut tops = Vec::with_capacity(max_lines);
        let mut cursor = 0.0;
        for height in &heights {
            tops.push(cursor);
            cursor += height;
        }
        let mut new_widths = Vec::with_capacity(max_lines);
        let mut max_delta = 0.0f64;
        for index in 0..max_lines {
            let width = available_width(
                measure,
                tops[index],
                tops[index] + heights[index],
                obstacles,
            );
            max_delta = max_delta.max((width - widths[index]).abs());
            new_widths.push(width);
        }
        let new_heights: Vec<f64> = new_widths.iter().map(|width| line_height(*width)).collect();
        if new_heights
            .iter()
            .any(|height| !height.is_finite() || *height <= 0.0)
        {
            return Err(ModelError::Validation(
                "line height must be positive finite".to_string(),
            ));
        }
        for (old, new) in heights.iter().zip(new_heights.iter()) {
            max_delta = max_delta.max((new - old).abs());
        }
        let converged = max_delta <= WRAP_EPSILON;
        widths = new_widths;
        heights = new_heights;
        if pass >= MIN_WRAP_PASSES && converged {
            let mut tops = Vec::with_capacity(max_lines);
            let mut cursor = 0.0;
            for height in &heights {
                tops.push(cursor);
                cursor += height;
            }
            return Ok(WrapLayout {
                line_widths: widths,
                line_heights: heights,
                line_tops: tops,
                passes: pass,
                converged: true,
            });
        }
        if pass == MAX_WRAP_PASSES {
            break;
        }
    }
    Err(ModelError::Validation(format!(
        "anchored text wrap did not converge within {MAX_WRAP_PASSES} passes"
    )))
}

// ---------------------------------------------------------------------------
// Notes (per column and spanning)
// ---------------------------------------------------------------------------

/// Where a footnote was placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotePlacementKind {
    Column { frame_index: usize, column: usize },
    Span { frame_index: usize },
}

/// One placed footnote.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NotePlacement {
    pub note_index: usize,
    pub kind: NotePlacementKind,
    pub y: f64,
    pub height: f64,
}

/// Result of note placement, including overset notes.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteComposition {
    pub placements: Vec<NotePlacement>,
    pub overset: Vec<usize>,
}

/// Places notes into frame columns bottom-up order: a note fits into the
/// current column, otherwise moves to the next column/frame; a note taller
/// than one column but within a frame's columns spans a fresh frame.
pub fn place_notes(
    note_heights: &[f64],
    column_height: f64,
    columns: u32,
    frames: usize,
) -> Result<NoteComposition> {
    if !column_height.is_finite() || column_height <= 0.0 || columns == 0 || frames == 0 {
        return Err(ModelError::Validation(
            "note placement requires positive column height, columns and frames".to_string(),
        ));
    }
    if note_heights
        .iter()
        .any(|height| !height.is_finite() || *height < 0.0)
    {
        return Err(ModelError::Validation(
            "note heights must be finite and non-negative".to_string(),
        ));
    }
    let columns = columns as usize;
    let mut placements = Vec::new();
    let mut overset = Vec::new();
    let mut frame_index = 0usize;
    let mut column = 0usize;
    let mut cursor_y = 0.0f64;
    let advance_column = |frame_index: &mut usize, column: &mut usize, cursor_y: &mut f64| {
        *column += 1;
        *cursor_y = 0.0;
        if *column >= columns {
            *column = 0;
            *frame_index += 1;
        }
    };
    for (note_index, height) in note_heights.iter().copied().enumerate() {
        if height <= column_height + 1e-9 {
            if cursor_y + height > column_height + 1e-9 {
                advance_column(&mut frame_index, &mut column, &mut cursor_y);
            }
            if frame_index >= frames {
                overset.push(note_index);
                continue;
            }
            placements.push(NotePlacement {
                note_index,
                kind: NotePlacementKind::Column {
                    frame_index,
                    column,
                },
                y: cursor_y,
                height,
            });
            cursor_y += height;
        } else if height <= column_height * columns as f64 + 1e-9 {
            // Spanning note: needs a fresh frame.
            if cursor_y != 0.0 || column != 0 {
                frame_index += 1;
                column = 0;
                cursor_y = 0.0;
            }
            if frame_index >= frames {
                overset.push(note_index);
                continue;
            }
            placements.push(NotePlacement {
                note_index,
                kind: NotePlacementKind::Span { frame_index },
                y: 0.0,
                height,
            });
            // The spanning note claims the frame's bottom area.
            frame_index += 1;
            column = 0;
            cursor_y = 0.0;
        } else {
            overset.push(note_index);
        }
    }
    Ok(NoteComposition {
        placements,
        overset,
    })
}

// ---------------------------------------------------------------------------
// Table splitting and spans
// ---------------------------------------------------------------------------

/// One table fragment placed on a frame sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct TableFragment {
    pub fragment_index: usize,
    pub header_rows: Vec<usize>,
    pub body_rows: Vec<usize>,
    pub footer_rows: Vec<usize>,
    pub height: f64,
}

/// Validates a table's spans against `column_widths.len()` and returns the
/// occupancy grid (`rows x columns`; `true` where a cell occupies the grid).
pub fn validate_table_spans(table: &Table) -> Result<Vec<Vec<bool>>> {
    let columns = table.column_widths.len();
    if columns == 0 {
        return Err(ModelError::Validation(format!(
            "table `{}` has no columns",
            table.id
        )));
    }
    if table
        .column_widths
        .iter()
        .any(|width| !width.is_finite() || *width <= 0.0)
    {
        return Err(ModelError::Validation(format!(
            "table `{}` column widths must be positive finite",
            table.id
        )));
    }
    let rows = table.rows.len();
    let mut occupancy = vec![vec![false; columns]; rows];
    for (row_index, row) in table.rows.iter().enumerate() {
        let mut column = 0usize;
        for cell in &row.cells {
            while column < columns && occupancy[row_index][column] {
                column += 1;
            }
            let row_span = cell.row_span.max(1) as usize;
            let column_span = cell.column_span.max(1) as usize;
            if column + column_span > columns {
                return Err(ModelError::Validation(format!(
                    "table `{}` row {row_index} cell exceeds {columns} columns",
                    table.id
                )));
            }
            if row_index + row_span > rows {
                return Err(ModelError::Validation(format!(
                    "table `{}` row {row_index} cell spans past the table",
                    table.id
                )));
            }
            for (r, occupied_row) in occupancy
                .iter_mut()
                .enumerate()
                .skip(row_index)
                .take(row_span)
            {
                for (c, occupied) in occupied_row
                    .iter_mut()
                    .enumerate()
                    .skip(column)
                    .take(column_span)
                {
                    if *occupied {
                        return Err(ModelError::Validation(format!(
                            "table `{}` has overlapping cells at row {r}, column {c}",
                            table.id
                        )));
                    }
                    *occupied = true;
                }
            }
            column += column_span;
        }
    }
    Ok(occupancy)
}

/// Splits a table's body rows across available frame/page heights, repeating
/// header and footer rows on every fragment. Returns a typed error when a row
/// or the header/footer overhead cannot fit the available frames.
pub fn split_table(
    table: &Table,
    row_heights: &[f64],
    available_heights: &[f64],
) -> Result<Vec<TableFragment>> {
    if row_heights.len() != table.rows.len() {
        return Err(ModelError::Validation(format!(
            "table `{}` has {} rows but {} row heights",
            table.id,
            table.rows.len(),
            row_heights.len()
        )));
    }
    if available_heights.is_empty()
        || row_heights
            .iter()
            .any(|height| !height.is_finite() || *height < 0.0)
        || available_heights
            .iter()
            .any(|height| !height.is_finite() || *height <= 0.0)
    {
        return Err(ModelError::Validation(
            "table split requires finite positive frame heights".to_string(),
        ));
    }
    validate_table_spans(table)?;
    let mut headers = Vec::new();
    let mut bodies = Vec::new();
    let mut footers = Vec::new();
    for (index, row) in table.rows.iter().enumerate() {
        match row.row_type {
            TableRowType::Header => headers.push(index),
            TableRowType::Body => bodies.push(index),
            TableRowType::Footer => footers.push(index),
        }
    }
    let header_height: f64 = headers.iter().map(|index| row_heights[*index]).sum();
    let footer_height: f64 = footers.iter().map(|index| row_heights[*index]).sum();
    let overhead = header_height + footer_height;
    if available_heights
        .iter()
        .any(|height| *height + 1e-9 < overhead)
    {
        return Err(ModelError::Validation(format!(
            "table `{}` header/footer rows do not fit the available height",
            table.id
        )));
    }
    let mut fragments: Vec<TableFragment> = Vec::new();
    let mut fragment_index = 0usize;
    let mut current_body: Vec<usize> = Vec::new();
    let mut current_height = overhead;
    for row_index in bodies {
        let row_height = row_heights[row_index];
        if row_height + overhead > available_heights[fragment_index] + 1e-9 {
            return Err(ModelError::Validation(format!(
                "table `{}` row {row_index} does not fit available height",
                table.id
            )));
        }
        if current_height + row_height > available_heights[fragment_index] + 1e-9
            && !current_body.is_empty()
        {
            fragments.push(TableFragment {
                fragment_index,
                header_rows: headers.clone(),
                body_rows: std::mem::take(&mut current_body),
                footer_rows: footers.clone(),
                height: current_height,
            });
            fragment_index += 1;
            if fragment_index >= available_heights.len() {
                return Err(ModelError::Validation(format!(
                    "table `{}` does not fit the available frames",
                    table.id
                )));
            }
            current_height = overhead;
        }
        current_body.push(row_index);
        current_height += row_height;
    }
    if !current_body.is_empty() || fragments.is_empty() {
        if current_height > available_heights[fragment_index] + 1e-9 {
            return Err(ModelError::Validation(format!(
                "table `{}` does not fit the available frames",
                table.id
            )));
        }
        fragments.push(TableFragment {
            fragment_index,
            header_rows: headers,
            body_rows: current_body,
            footer_rows: footers,
            height: current_height,
        });
    }
    Ok(fragments)
}

// ---------------------------------------------------------------------------
// Vertical justification
// ---------------------------------------------------------------------------

/// Vertical placement of frame content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VerticalLayout {
    pub start_offset: f64,
    pub extra_gap: f64,
    pub justified: bool,
}

/// Computes top offset and inter-line gap for vertical justification.
pub fn vertical_justify(
    justification: VerticalJustification,
    content_height: f64,
    frame_height: f64,
    line_count: usize,
) -> Result<VerticalLayout> {
    if !content_height.is_finite()
        || !frame_height.is_finite()
        || content_height < 0.0
        || frame_height <= 0.0
    {
        return Err(ModelError::Validation(
            "vertical justification requires finite non-negative heights".to_string(),
        ));
    }
    if content_height > frame_height + 1e-9 {
        return Err(ModelError::Validation(format!(
            "content height {content_height} overflows the frame height {frame_height}"
        )));
    }
    let slack = (frame_height - content_height).max(0.0);
    Ok(match justification {
        VerticalJustification::Top => VerticalLayout {
            start_offset: 0.0,
            extra_gap: 0.0,
            justified: false,
        },
        VerticalJustification::Center => VerticalLayout {
            start_offset: slack / 2.0,
            extra_gap: 0.0,
            justified: false,
        },
        VerticalJustification::Bottom => VerticalLayout {
            start_offset: slack,
            extra_gap: 0.0,
            justified: false,
        },
        VerticalJustification::Justify => {
            if line_count > 1 && slack > 0.0 {
                VerticalLayout {
                    start_offset: 0.0,
                    extra_gap: slack / (line_count - 1) as f64,
                    justified: true,
                }
            } else {
                VerticalLayout {
                    start_offset: 0.0,
                    extra_gap: 0.0,
                    justified: false,
                }
            }
        }
    })
}
