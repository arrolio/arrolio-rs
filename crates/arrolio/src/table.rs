//! Table layout subsystem: occupancy grid (colspan/rowspan), split
//! policy, content-based auto layout, and the table flowable. Mirrors
//! Ruby `Arrolio::Table::{Grid, SplitPolicy, AutoLayout}` and
//! `Arrolio::Flowables::TableFlowable` plus the runtime `Content::Table`
//! model.

use std::cell::RefCell;
use std::collections::HashSet;

use crate::common::Alignment;
use crate::flowables::{margin_overlap, Flowable, PlacedBox, PlacedRect, TextFlowable, TextStyle};
use crate::fontmetrics::GlyphMeasurer;
use crate::textlayout::ParagraphRun;

/// Gap above the table footnote block (Ruby `FOOTNOTE_SPACING`).
pub const FOOTNOTE_SPACING: f64 = 10.0;
/// Minimum column width in points (Ruby `AutoLayout::MIN_COLUMN_WIDTH`).
pub const MIN_COLUMN_WIDTH: f64 = 20.0;
/// Left + right cell padding used by auto layout (Ruby `AutoLayout::CELL_PADDING`).
pub const CELL_PADDING: f64 = 8.0;

/// Vertical alignment of cell content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalAlign {
    Top,
    Middle,
    Bottom,
}

/// Runtime table footnote: a marker and its body paragraphs.
#[derive(Debug, Clone, PartialEq)]
pub struct TableFootnote {
    pub marker: String,
    pub body: Vec<String>,
}

impl TableFootnote {
    pub fn new(marker: impl Into<String>, body: Vec<String>) -> Self {
        Self {
            marker: marker.into(),
            body,
        }
    }

    pub fn from_text(marker: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(marker, vec![body.into()])
    }
}

/// One cell of a runtime table. Cell content is a list of paragraphs;
/// each paragraph contributes a run to the cell's text flowable. Rich
/// XSL-FO cells also carry compiled block flowables (nested lists,
/// tables, styled inline runs) which take precedence when present.
#[derive(Debug, Clone)]
pub struct TableCell {
    pub paragraphs: Vec<String>,
    /// Compiled block-level content for cells with mixed block/inline
    /// XSL-FO content. When non-empty, layout renders these flowables
    /// instead of the flattened `paragraphs`.
    pub blocks: Vec<Flowable>,
    pub colspan: usize,
    pub rowspan: usize,
    pub style_id: String,
    pub align: Option<Alignment>,
    pub valign: Option<VerticalAlign>,
    pub padding_left: f64,
    pub padding_right: f64,
    pub padding_top: f64,
    pub padding_bottom: f64,
    pub border_left: f64,
    pub border_right: f64,
    pub border_top: f64,
    pub border_bottom: f64,
}

impl PartialEq for TableCell {
    fn eq(&self, other: &Self) -> bool {
        self.paragraphs == other.paragraphs
            && self.colspan == other.colspan
            && self.rowspan == other.rowspan
            && self.style_id == other.style_id
            && self.align == other.align
            && self.valign == other.valign
            && self.padding_left == other.padding_left
            && self.padding_right == other.padding_right
            && self.padding_top == other.padding_top
            && self.padding_bottom == other.padding_bottom
            && self.border_left == other.border_left
            && self.border_right == other.border_right
            && self.border_top == other.border_top
            && self.border_bottom == other.border_bottom
            && format!("{:?}", self.blocks) == format!("{:?}", other.blocks)
    }
}

impl TableCell {
    pub fn new(paragraphs: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            paragraphs: paragraphs.into_iter().map(Into::into).collect(),
            blocks: Vec::new(),
            colspan: 1,
            rowspan: 1,
            style_id: "table_cell".to_string(),
            align: None,
            valign: None,
            padding_left: 0.0,
            padding_right: 0.0,
            padding_top: 0.0,
            padding_bottom: 0.0,
            border_left: 0.0,
            border_right: 0.0,
            border_top: 0.0,
            border_bottom: 0.0,
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::new([text])
    }

    pub fn empty() -> Self {
        Self::new(Vec::<String>::new())
    }

    pub fn with_colspan(mut self, colspan: usize) -> Self {
        self.colspan = colspan;
        self
    }

    pub fn with_rowspan(mut self, rowspan: usize) -> Self {
        self.rowspan = rowspan;
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_align(mut self, align: Alignment) -> Self {
        self.align = Some(align);
        self
    }

    pub fn with_valign(mut self, valign: VerticalAlign) -> Self {
        self.valign = Some(valign);
        self
    }

    /// Cell text: paragraphs joined by a single space (Ruby `Cell#text`).
    pub fn text_content(&self) -> String {
        self.paragraphs.join(" ")
    }
}

/// One row of a runtime table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
    pub min_height: f64,
}

impl TableRow {
    pub fn new(cells: impl IntoIterator<Item = TableCell>) -> Self {
        Self {
            cells: cells.into_iter().collect(),
            min_height: 0.0,
        }
    }

    pub fn with_min_height(mut self, min_height: f64) -> Self {
        self.min_height = min_height;
        self
    }
}

impl From<Vec<TableCell>> for TableRow {
    fn from(cells: Vec<TableCell>) -> Self {
        TableRow::new(cells)
    }
}

/// Runtime table mirroring Ruby `Content::Table`: header/body row
/// split, `column_widths`, `style_id`, `id`, `caption`, `footnotes`.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub header: Vec<TableRow>,
    pub body: Vec<TableRow>,
    pub column_widths: Option<Vec<f64>>,
    /// Relative column widths (e.g. XSL-FO `proportional-column-width(n)`
    /// weights) scaled to the available table width.
    pub column_weights: Option<Vec<f64>>,
    pub style_id: String,
    pub id: Option<String>,
    pub caption: Option<String>,
    pub footnotes: Vec<TableFootnote>,
}

impl Table {
    pub fn new(header: Vec<TableRow>, body: Vec<TableRow>) -> Self {
        Self {
            header,
            body,
            column_widths: None,
            column_weights: None,
            style_id: "table".to_string(),
            id: None,
            caption: None,
            footnotes: Vec::new(),
        }
    }

    pub fn with_column_widths(mut self, column_widths: Vec<f64>) -> Self {
        self.column_widths = Some(column_widths);
        self
    }

    pub fn with_column_weights(mut self, column_weights: Vec<f64>) -> Self {
        self.column_weights = Some(column_weights);
        self
    }

    pub fn with_style_id(mut self, style_id: impl Into<String>) -> Self {
        self.style_id = style_id.into();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    pub fn with_footnotes(mut self, footnotes: Vec<TableFootnote>) -> Self {
        self.footnotes = footnotes;
        self
    }

    /// Header rows followed by body rows.
    pub fn rows(&self) -> impl Iterator<Item = &TableRow> + '_ {
        self.header.iter().chain(self.body.iter())
    }

    pub fn row_count(&self) -> usize {
        self.header.len() + self.body.len()
    }

    pub fn row(&self, index: usize) -> Option<&TableRow> {
        self.rows().nth(index)
    }

    /// Colspan-aware column count (Ruby `Content::Table#column_count`).
    pub fn column_count(&self) -> usize {
        self.rows()
            .map(|row| row.cells.iter().map(|cell| cell.colspan).sum::<usize>())
            .max()
            .unwrap_or(0)
    }
}

/// One cell's position in the occupancy grid. `row_index` is the row
/// the cell starts in: a rowspan cell is placed and drawn only there,
/// with a height covering every spanned row.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub cell: TableCell,
    pub row_index: usize,
    pub column_index: usize,
    pub colspan: usize,
    pub rowspan: usize,
}

impl Placement {
    pub fn spans_multiple_rows(&self) -> bool {
        self.rowspan > 1
    }

    pub fn spans_multiple_columns(&self) -> bool {
        self.colspan > 1
    }
}

/// Occupancy grid over a [`Table`], honoring colspan and rowspan.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub placements: Vec<Placement>,
    pub row_count: usize,
    pub column_count: usize,
    by_row: Vec<Vec<usize>>,
}

impl Grid {
    pub fn build(table: &Table) -> Self {
        let rows: Vec<&TableRow> = table.rows().collect();
        let mut occupied: HashSet<(usize, usize)> = HashSet::new();
        let mut placements = Vec::new();
        for (row_index, row) in rows.iter().enumerate() {
            let mut column_index = 0usize;
            for cell in &row.cells {
                while occupied.contains(&(row_index, column_index)) {
                    column_index += 1;
                }
                let colspan = cell.colspan;
                let rowspan = cell.rowspan;
                placements.push(Placement {
                    cell: cell.clone(),
                    row_index,
                    column_index,
                    colspan,
                    rowspan,
                });
                for r in 0..rowspan {
                    for c in 0..colspan {
                        occupied.insert((row_index + r, column_index + c));
                    }
                }
                column_index += colspan;
            }
        }
        let column_count = occupied
            .iter()
            .map(|(_, column)| *column)
            .max()
            .map_or(1, |max| max + 1);
        let mut by_row = vec![Vec::new(); rows.len()];
        for (index, placement) in placements.iter().enumerate() {
            if let Some(slot) = by_row.get_mut(placement.row_index) {
                slot.push(index);
            }
        }
        Self {
            placements,
            row_count: rows.len(),
            column_count,
            by_row,
        }
    }

    pub fn placements_starting_in(&self, row_index: usize) -> Vec<&Placement> {
        self.by_row
            .get(row_index)
            .map(|indices| {
                indices
                    .iter()
                    .map(|&index| &self.placements[index])
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Rows welded together by rowspan cells, as ascending row indexes.
    /// Rows not covered by any span come back as single-element groups.
    pub fn atomic_row_groups(&self) -> Vec<Vec<usize>> {
        let welded = self.welded_rows();
        let mut groups = Vec::new();
        let mut group = Vec::new();
        for row_index in 0..self.row_count {
            group.push(row_index);
            if !welded.contains(&(row_index + 1)) {
                groups.push(std::mem::take(&mut group));
            }
        }
        if !group.is_empty() {
            groups.push(group);
        }
        groups
    }

    /// Row indexes covered by a rowspan starting in an earlier row.
    fn welded_rows(&self) -> HashSet<usize> {
        let mut covered = HashSet::new();
        for placement in &self.placements {
            if !placement.spans_multiple_rows() {
                continue;
            }
            for offset in 1..placement.rowspan {
                covered.insert(placement.row_index + offset);
            }
        }
        covered
    }
}

/// Result of a [`SplitPolicy`] decision.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitResult {
    pub head_groups: Vec<Vec<usize>>,
    pub tail_groups: Vec<Vec<usize>>,
}

impl SplitResult {
    pub fn whole_move(&self) -> bool {
        self.head_groups.is_empty()
    }
}

/// Pure table-split decision: which welded row groups fit the budget.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitPolicy {
    pub groups: Vec<Vec<usize>>,
    pub group_heights: Vec<f64>,
    pub budget: f64,
}

impl SplitPolicy {
    pub fn new(groups: Vec<Vec<usize>>, group_heights: Vec<f64>, budget: f64) -> Self {
        Self {
            groups,
            group_heights,
            budget,
        }
    }

    /// Packs groups in document order: once a group does not fit, every
    /// later group goes to the tail.
    pub fn call(&self) -> SplitResult {
        let mut head = Vec::new();
        let mut tail = Vec::new();
        let mut used = 0.0;
        let mut overflowing = false;
        for group in &self.groups {
            let height = self.group_height_for(group);
            overflowing = overflowing || used + height > self.budget;
            if overflowing {
                tail.push(group.clone());
            } else {
                head.push(group.clone());
                used += height;
            }
        }
        SplitResult {
            head_groups: head,
            tail_groups: tail,
        }
    }

    fn group_height_for(&self, group: &[usize]) -> f64 {
        let Some(&first) = group.first() else {
            return 0.0;
        };
        if first >= self.group_heights.len() {
            return 0.0;
        }
        let end = (first + group.len()).min(self.group_heights.len());
        self.group_heights[first..end].iter().sum()
    }
}

/// Computes column widths based on natural content widths.
#[derive(Debug, Clone)]
pub struct AutoLayout<'a> {
    table: &'a Table,
    available_width: f64,
    measurer: GlyphMeasurer,
    grid: Grid,
}

impl<'a> AutoLayout<'a> {
    pub fn new(table: &'a Table, available_width: f64) -> Self {
        let grid = Grid::build(table);
        Self {
            table,
            available_width,
            measurer: GlyphMeasurer::new("Times-Roman"),
            grid,
        }
    }

    pub fn with_grid(table: &'a Table, available_width: f64, grid: &Grid) -> Self {
        Self {
            table,
            available_width,
            measurer: GlyphMeasurer::new("Times-Roman"),
            grid: grid.clone(),
        }
    }

    pub fn with_measurer(mut self, measurer: GlyphMeasurer) -> Self {
        self.measurer = measurer;
        self
    }

    /// Returns one width per column, summing to `available_width`.
    pub fn compute(&self) -> Vec<f64> {
        let column_count = self.column_count();
        if column_count == 0 {
            return Vec::new();
        }
        if let Some(weights) = &self.table.column_weights {
            if weights.len() == column_count {
                let total: f64 = weights.iter().filter(|w| w.is_finite() && **w > 0.0).sum();
                if total > 0.0 {
                    return weights
                        .iter()
                        .map(|weight| {
                            let weight = if weight.is_finite() && *weight > 0.0 {
                                *weight
                            } else {
                                0.0
                            };
                            (weight / total * self.available_width).max(MIN_COLUMN_WIDTH)
                        })
                        .collect();
                }
            }
        }
        if let Some(widths) = &self.table.column_widths {
            if widths.len() == column_count
                && widths.iter().all(|width| width.is_finite() && *width > 0.0)
            {
                let total: f64 = widths.iter().sum();
                // Explicit column widths (fo:table-column column-width)
                // describe the physical grid; when the declared table is
                // narrower than the available area keep the physical widths
                // (FOP fixed table layout), and only scale down when the
                // grid overflows the available width.
                if total > 0.0 {
                    if total > self.available_width + 0.5 {
                        let ratio = self.available_width / total;
                        return widths
                            .iter()
                            .map(|width| (width * ratio).max(MIN_COLUMN_WIDTH))
                            .collect();
                    }
                    return widths.clone();
                }
            }
        }
        let natural = self.natural_widths();
        self.distribute(&natural)
    }

    fn column_count(&self) -> usize {
        self.table.column_count().max(self.grid.column_count)
    }

    fn natural_widths(&self) -> Vec<f64> {
        let column_count = self.column_count();
        let mut widths = vec![MIN_COLUMN_WIDTH; column_count];
        for placement in &self.grid.placements {
            let available_slots = column_count.saturating_sub(placement.column_index);
            let span = placement.colspan.max(1).min(available_slots);
            if span == 0 {
                continue;
            }
            let share = self.cell_natural_width(&placement.cell) / span as f64;
            for offset in 0..span {
                let index = placement.column_index + offset;
                if index >= widths.len() {
                    break;
                }
                widths[index] = widths[index].max(share);
            }
        }
        widths
    }

    fn cell_natural_width(&self, cell: &TableCell) -> f64 {
        let text = cell.text_content();
        let mut longest = "";
        let mut longest_length = 0usize;
        for token in text.split_whitespace() {
            let length = token.chars().count();
            if length > longest_length {
                longest_length = length;
                longest = token;
            }
        }
        self.measurer.width_of_string(longest, 10.0) + CELL_PADDING
    }

    fn distribute(&self, natural: &[f64]) -> Vec<f64> {
        let total_natural: f64 = natural.iter().sum();
        if total_natural >= self.available_width {
            self.scale_down(natural, total_natural)
        } else {
            self.distribute_extra(natural, total_natural)
        }
    }

    fn scale_down(&self, natural: &[f64], total_natural: f64) -> Vec<f64> {
        let ratio = self.available_width / total_natural;
        natural
            .iter()
            .map(|width| (width * ratio).max(MIN_COLUMN_WIDTH))
            .collect()
    }

    fn distribute_extra(&self, natural: &[f64], total_natural: f64) -> Vec<f64> {
        let extra = self.available_width - total_natural;
        natural
            .iter()
            .map(|width| {
                let share = if total_natural > 0.0 {
                    width / total_natural
                } else {
                    0.0
                };
                width + extra * share
            })
            .collect()
    }
}

fn round_to_one_decimal(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// Real table layout driven by [`Grid`]: colspan/rowspan aware cell
/// placement, row minimum heights, vertical alignment inside cells,
/// per-cell borders, header row repeat, continuation caption on split,
/// and table footnotes rendered below the last row.
#[derive(Debug, Clone)]
pub struct TableFlowable {
    pub table: Table,
    pub style: TextStyle,
    pub continued: bool,
    pub caption_text: Option<String>,
    pub caption_runs: Option<Vec<ParagraphRun>>,
    pub caption_style: Option<TextStyle>,
    pub min_row_height: f64,
    pub cell_padding: f64,
    /// Vertical cell padding (top plus bottom) used for row heights and
    /// vertical alignment. `None` keeps the legacy `2 * cell_padding`
    /// behaviour.
    pub cell_padding_top: Option<f64>,
    pub footnote_font_size: f64,
    pub grid: Grid,
    cached_widths: RefCell<Option<Vec<f64>>>,
    footnote_font_size_override: bool,
}

impl TableFlowable {
    /// Rebuilds the placement grid from `self.table` after the table's
    /// header/body cells have been mutated (measurer refresh, placeholder
    /// resolution, footnote-marker drain). `Grid` holds cloned cells, so
    /// mutations to `self.table` alone would not reach emission.
    pub fn rebuild_grid(&mut self) {
        self.grid = Grid::build(&self.table);
    }

    pub fn new(table: Table) -> Self {
        let style = TextStyle::default();
        let footnote_font_size = round_to_one_decimal(style.font_size * 0.9);
        let grid = Grid::build(&table);
        Self {
            table,
            style,
            continued: false,
            caption_text: None,
            caption_runs: None,
            caption_style: None,
            min_row_height: 0.0,
            cell_padding: 2.0,
            cell_padding_top: None,
            footnote_font_size,
            grid,
            cached_widths: RefCell::new(None),
            footnote_font_size_override: false,
        }
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        if !self.footnote_font_size_override {
            self.footnote_font_size = round_to_one_decimal(style.font_size * 0.9);
        }
        self.style = style;
        self
    }

    pub fn with_continued(mut self, continued: bool) -> Self {
        self.continued = continued;
        self
    }

    pub fn with_caption_text(mut self, caption_text: impl Into<String>) -> Self {
        self.caption_text = Some(caption_text.into());
        self
    }

    pub fn with_caption_runs(mut self, caption_runs: Vec<ParagraphRun>) -> Self {
        if self.caption_text.is_none() {
            self.caption_text = Some(
                caption_runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect::<String>(),
            );
        }
        self.caption_runs = Some(caption_runs);
        self
    }

    pub fn with_caption_style(mut self, caption_style: TextStyle) -> Self {
        self.caption_style = Some(caption_style);
        self
    }

    pub fn with_min_row_height(mut self, min_row_height: f64) -> Self {
        self.min_row_height = min_row_height;
        self
    }

    pub fn with_cell_padding(mut self, cell_padding: f64) -> Self {
        self.cell_padding = cell_padding;
        self
    }

    /// Sets the vertical cell padding (top plus bottom) independently of
    /// the horizontal `cell_padding`.
    pub fn with_cell_padding_top(mut self, cell_padding_top: f64) -> Self {
        self.cell_padding_top = Some(cell_padding_top);
        self
    }

    /// Vertical padding total used for row heights and cell alignment.
    pub fn vertical_padding(&self) -> f64 {
        self.cell_padding_top.unwrap_or(self.cell_padding * 2.0)
    }

    /// Padding above cell content inside its row.
    pub fn top_padding(&self) -> f64 {
        self.cell_padding_top.unwrap_or(self.cell_padding)
    }

    pub fn with_footnote_font_size(mut self, footnote_font_size: f64) -> Self {
        self.footnote_font_size = footnote_font_size;
        self.footnote_font_size_override = true;
        self
    }

    pub fn height(&self, width: f64) -> f64 {
        let cols = self.column_widths_for(width);
        self.caption_height(width)
            + self.row_heights(&cols).iter().sum::<f64>()
            + self.footnote_block_height(width)
    }

    /// What must stay on the same page as a preceding keep-with-next
    /// flowable: the caption, the (repeated) header rows, and the first
    /// welded body group.
    pub fn min_keep_height(&self, width: f64) -> f64 {
        let cols = self.column_widths_for(width);
        let heights = self.row_heights(&cols);
        let header_rows = self.table.header.len();
        let first_body_group = self
            .grid
            .atomic_row_groups()
            .into_iter()
            .find(|group| group.first().is_some_and(|&row| row >= header_rows));
        let keep_rows = match first_body_group {
            Some(group) => group.last().map_or(header_rows, |last| last + 1),
            None => header_rows,
        };
        let limit = keep_rows.min(heights.len());
        self.caption_height(width) + heights[..limit].iter().sum::<f64>()
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        let cols = self.column_widths_for(width);
        let heights = self.row_heights(&cols);
        let mut boxes = Vec::new();
        let mut consumed = 0.0;
        let mut cursor = y;

        if self.caption_text.is_some() {
            let caption_h = self.emit_caption(x, cursor, width, &mut boxes);
            cursor -= caption_h;
            consumed += caption_h;
        }

        let row_bottoms = self.row_bottom_positions(cursor, &heights);
        for placement in &self.grid.placements {
            let last_row = placement.row_index + placement.rowspan.saturating_sub(1);
            let cell_y = row_bottoms
                .get(last_row)
                .or_else(|| row_bottoms.last())
                .copied()
                .unwrap_or(cursor);
            let start = placement.row_index.min(heights.len());
            let end = (placement.row_index + placement.rowspan).min(heights.len());
            let cell_h: f64 = if start < end {
                heights[start..end].iter().sum()
            } else {
                0.0
            };
            let cell_w = self.column_span_width(&cols, placement);
            let prefix = placement.column_index.min(cols.len());
            let cell_x = x + cols[..prefix].iter().sum::<f64>();
            self.render_cell(
                &placement.cell,
                cell_x,
                cell_y,
                cell_w,
                cell_h,
                &mut boxes,
                self.header_row(placement.row_index),
            );
        }
        consumed += heights.iter().sum::<f64>();
        if let Some(last) = row_bottoms.last() {
            cursor = *last;
        }

        consumed += self.emit_footnotes(x, cursor, width, &mut boxes);
        (boxes, consumed)
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }

    pub fn split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<TableFlowable>, Option<TableFlowable>) {
        if self.height(width) <= remaining_height {
            (Some(self.clone()), None)
        } else {
            self.do_split(width, remaining_height)
        }
    }

    /// Splits at welded-group boundaries only. When the first group
    /// already exceeds the remaining space, no head is returned and the
    /// engine moves the whole table to the next page.
    pub fn do_split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<TableFlowable>, Option<TableFlowable>) {
        let cols = self.column_widths_for(width);
        let heights = self.row_heights(&cols);
        let header = &self.table.header;
        let body = &self.table.body;
        let header_count = header.len();

        let header_height: f64 = heights[..header_count.min(heights.len())].iter().sum();
        let budget = remaining_height - self.caption_height(width) - header_height;
        let result = SplitPolicy::new(self.body_row_groups(), heights, budget).call();

        let head_rows = collect_body_rows(body, header_count, &result.head_groups);
        let tail_rows = collect_body_rows(body, header_count, &result.tail_groups);

        if head_rows.is_empty() {
            return (None, Some(self.whole_table_copy()));
        }
        if tail_rows.is_empty() {
            return (
                Some(self.build_split(
                    header,
                    head_rows,
                    self.continued,
                    self.table.footnotes.clone(),
                )),
                None,
            );
        }
        (
            Some(self.build_split(header, head_rows, self.continued, Vec::new())),
            Some(self.build_split(header, tail_rows, true, self.table.footnotes.clone())),
        )
    }

    pub fn whole_table_copy(&self) -> TableFlowable {
        self.build_split(
            &self.table.header,
            self.table.body.clone(),
            self.continued,
            self.table.footnotes.clone(),
        )
    }

    pub fn build_split(
        &self,
        header: &[TableRow],
        body_rows: Vec<TableRow>,
        continued: bool,
        footnotes: Vec<TableFootnote>,
    ) -> TableFlowable {
        let table = Table {
            header: header.to_vec(),
            body: body_rows,
            column_widths: self.table.column_widths.clone(),
            column_weights: self.table.column_weights.clone(),
            style_id: self.table.style_id.clone(),
            id: self.table.id.clone(),
            caption: self.table.caption.clone(),
            footnotes,
        };
        let mut flowable = TableFlowable::new(table).with_style(self.style.clone());
        flowable.continued = continued;
        flowable.caption_text = self.caption_text.clone();
        flowable.caption_style = self.caption_style.clone();
        flowable.min_row_height = self.min_row_height;
        flowable.cell_padding = self.cell_padding;
        flowable.cell_padding_top = self.cell_padding_top;
        flowable.footnote_font_size = self.footnote_font_size;
        flowable.footnote_font_size_override = true;
        flowable
    }

    /// Body row groups in absolute row indexes, welded by rowspan and
    /// clipped to the body range.
    pub fn body_row_groups(&self) -> Vec<Vec<usize>> {
        let header_count = self.table.header.len();
        let total = self.table.row_count();
        if header_count >= total {
            return Vec::new();
        }
        self.grid
            .atomic_row_groups()
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .filter(|&row| row >= header_count)
                    .collect::<Vec<_>>()
            })
            .filter(|group| !group.is_empty())
            .collect()
    }

    pub fn header_row(&self, row_index: usize) -> bool {
        row_index < self.table.header.len()
    }

    pub fn column_widths_for(&self, width: f64) -> Vec<f64> {
        if self.grid.column_count == 0 {
            return Vec::new();
        }
        if let Some(widths) = self.cached_widths.borrow().as_ref() {
            return widths.clone();
        }
        let widths = AutoLayout::with_grid(&self.table, width, &self.grid).compute();
        *self.cached_widths.borrow_mut() = Some(widths.clone());
        widths
    }

    pub fn column_span_width(&self, cols: &[f64], placement: &Placement) -> f64 {
        let start = placement.column_index;
        if start <= cols.len() {
            let end = (start + placement.colspan).min(cols.len());
            cols[start..end].iter().sum()
        } else {
            50.0 * placement.colspan as f64
        }
    }

    pub fn inner_width(&self, cols: &[f64], placement: &Placement) -> f64 {
        let cell = &placement.cell;
        self.column_span_width(cols, placement)
            - (self.cell_padding * 2.0)
            - cell.padding_left
            - cell.padding_right
            - cell.border_left
            - cell.border_right
    }

    fn cell_vertical_extra(&self, cell: &TableCell) -> f64 {
        self.vertical_padding()
            + cell.padding_top
            + cell.padding_bottom
            + cell.border_top
            + cell.border_bottom
    }

    /// Row heights: single-row cells drive their row's height; a
    /// multi-row cell that does not fit in the spanned rows pushes the
    /// deficit into every spanned row equally.
    pub fn row_heights(&self, cols: &[f64]) -> Vec<f64> {
        let rows: Vec<&TableRow> = self.table.rows().collect();
        let mut heights: Vec<f64> = vec![0.0; rows.len()];
        for placement in &self.grid.placements {
            if placement.spans_multiple_rows() {
                continue;
            }
            if let Some(height) = heights.get_mut(placement.row_index) {
                let content = self.cell_content_height(
                    &placement.cell,
                    self.inner_width(cols, placement),
                    self.header_row(placement.row_index),
                ) + self.cell_vertical_extra(&placement.cell);
                *height = (*height).max(content);
            }
        }
        for (row_index, height) in heights.iter_mut().enumerate() {
            let row_min_height = rows.get(row_index).map_or(0.0, |row| row.min_height);
            let floor = self.min_row_height.max(row_min_height);
            *height = (*height).max(floor);
        }
        for placement in &self.grid.placements {
            if !placement.spans_multiple_rows() {
                continue;
            }
            let start = placement.row_index;
            let end = (start + placement.rowspan).min(heights.len());
            let spanned_sum: f64 = if start < end {
                heights[start..end].iter().sum()
            } else {
                0.0
            };
            let content = self.cell_content_height(
                &placement.cell,
                self.inner_width(cols, placement),
                self.header_row(start),
            ) + self.cell_vertical_extra(&placement.cell);
            let deficit = content - spanned_sum;
            if deficit > 0.0 {
                let share = deficit / placement.rowspan as f64;
                for offset in 0..placement.rowspan {
                    if let Some(slot) = heights.get_mut(start + offset) {
                        *slot += share;
                    }
                }
            }
        }
        heights
    }

    pub fn row_bottom_positions(&self, top: f64, heights: &[f64]) -> Vec<f64> {
        let mut bottoms = Vec::with_capacity(heights.len());
        let mut cursor = top;
        for height in heights {
            cursor -= height;
            bottoms.push(cursor);
        }
        bottoms
    }

    pub fn cell_content_height(&self, cell: &TableCell, width: f64, header: bool) -> f64 {
        if !cell.blocks.is_empty() {
            let blocks = self.cell_blocks(cell, header);
            return flowables_height(&blocks, width);
        }
        let style = self.cell_style(header);
        let runs = self.cell_paragraph_runs(cell, &style, header);
        if runs.is_empty() {
            return 0.0;
        }
        TextFlowable::new(runs, style).height(width)
    }

    /// Returns a cell's compiled blocks with table markers resolved for
    /// the current fragment. Header markers render empty on the first
    /// fragment and with their value on continuation fragments.
    fn cell_blocks(&self, cell: &TableCell, header: bool) -> Vec<Flowable> {
        if !header {
            return cell.blocks.clone();
        }
        cell.blocks
            .iter()
            .map(|flowable| self.resolve_flowable_table_markers(flowable, self.continued))
            .collect()
    }

    fn resolve_flowable_table_markers(&self, flowable: &Flowable, active: bool) -> Flowable {
        let resolve_text = |text: &str| self.resolve_table_markers_active(text, active);
        match flowable {
            Flowable::Text(text) => {
                let mut text = text.clone();
                for run in &mut text.runs {
                    run.text = resolve_text(&run.text);
                }
                Flowable::Text(text)
            }
            Flowable::Heading(heading) => {
                let mut heading = heading.clone();
                heading.title = resolve_text(&heading.title);
                if let Some(number) = &heading.number {
                    heading.number = Some(resolve_text(number));
                }
                Flowable::Heading(heading)
            }
            Flowable::Group(group) => {
                let mut group = group.clone();
                group.parts = group
                    .parts
                    .iter()
                    .map(|part| self.resolve_flowable_table_markers(part, active))
                    .collect();
                Flowable::Group(group)
            }
            Flowable::Figure(figure) => {
                let mut figure = figure.clone();
                figure.parts = figure
                    .parts
                    .iter()
                    .map(|part| self.resolve_flowable_table_markers(part, active))
                    .collect();
                Flowable::Figure(figure)
            }
            Flowable::List(list) => {
                let mut list = list.clone();
                for item in &mut list.items {
                    if let crate::flowables::ListMarker::Text(text) = &mut item.marker {
                        *text = resolve_text(text);
                    }
                    item.body = item
                        .body
                        .iter()
                        .map(|part| self.resolve_flowable_table_markers(part, active))
                        .collect();
                }
                Flowable::List(list)
            }
            Flowable::Table(table) => {
                let mut table = table.clone();
                table.caption_text = table.caption_text.map(|caption| resolve_text(&caption));
                for row in table
                    .table
                    .header
                    .iter_mut()
                    .chain(table.table.body.iter_mut())
                {
                    for cell in &mut row.cells {
                        for paragraph in &mut cell.paragraphs {
                            *paragraph = resolve_text(paragraph);
                        }
                        cell.blocks = cell
                            .blocks
                            .iter()
                            .map(|part| self.resolve_flowable_table_markers(part, active))
                            .collect();
                    }
                }
                table.rebuild_grid();
                Flowable::Table(table)
            }
            other => other.clone(),
        }
    }

    pub fn cell_paragraph_runs(
        &self,
        cell: &TableCell,
        style: &TextStyle,
        header: bool,
    ) -> Vec<ParagraphRun> {
        let mut runs = Vec::new();
        for paragraph in &cell.paragraphs {
            let paragraph = if header {
                self.resolve_table_markers(paragraph)
            } else {
                paragraph.clone()
            };
            if paragraph.trim().is_empty() {
                continue;
            }
            runs.push(styled_run(paragraph, style));
        }
        runs
    }

    /// Substitutes `{{table_marker:<class>:<value>}}` placeholders in table
    /// header cells. Table markers retrieved from the table header only
    /// appear on continuation fragments (FOP semantics); on the first
    /// fragment they render empty.
    fn resolve_table_markers(&self, text: &str) -> String {
        self.resolve_table_markers_active(text, self.continued)
    }

    fn resolve_table_markers_active(&self, text: &str, active: bool) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        const PREFIX: &str = "{{table_marker:";
        while let Some(start) = rest.find(PREFIX) {
            out.push_str(&rest[..start]);
            let after = &rest[start + PREFIX.len()..];
            let Some(end) = after.find("}}") else {
                out.push_str(&rest[start..]);
                return out;
            };
            let body = &after[..end];
            let mut parts = body.splitn(2, ':');
            let _class = parts.next().unwrap_or("");
            let value = parts.next().unwrap_or("");
            if active {
                out.push_str(value);
            }
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_cell(
        &self,
        cell: &TableCell,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        boxes: &mut Vec<PlacedBox>,
        header: bool,
    ) {
        let mut style = self.cell_style(header);
        if let Some(align) = cell.align {
            style.align = align;
        }
        let inner_w = width
            - (self.cell_padding * 2.0)
            - cell.padding_left
            - cell.padding_right
            - cell.border_left
            - cell.border_right;
        let content_x = x + self.cell_padding + cell.padding_left + cell.border_left;
        if !cell.blocks.is_empty() {
            let blocks = self.cell_blocks(cell, header);
            let content_h = flowables_height(&blocks, inner_w);
            let text_top = self.text_top_for(cell, y, height, content_h);
            let mut block_boxes = Vec::new();
            emit_flowable_blocks(&blocks, content_x, text_top, inner_w, &mut block_boxes);
            boxes.extend(block_boxes);
        } else {
            let runs = self.cell_paragraph_runs(cell, &style, header);
            if !runs.is_empty() {
                let flowable = TextFlowable::new(runs, style);
                let content_h = flowable.height(inner_w);
                let text_top = self.text_top_for(cell, y, height, content_h);
                let (block, _) = flowable.emit(content_x, text_top, inner_w);
                if let Some(block) = block {
                    boxes.push(PlacedBox::Text(block));
                }
            }
        }
        let stroke_width = if header { 0.7 } else { 0.5 };
        boxes.push(PlacedBox::Rect(PlacedRect {
            x,
            y,
            width,
            height,
            stroke_width,
            stroke_color: Some("black".to_string()),
            fill_color: None,
        }));
    }

    pub fn text_top_for(&self, cell: &TableCell, cell_y: f64, cell_h: f64, content_h: f64) -> f64 {
        let slack = (cell_h - content_h - self.vertical_padding()).max(0.0);
        let lift = match cell.valign {
            Some(VerticalAlign::Middle) => slack / 2.0,
            Some(VerticalAlign::Bottom) => slack,
            _ => 0.0,
        };
        cell_y + cell_h - self.top_padding() - cell.padding_top - cell.border_top - lift
    }

    pub fn footnote_block_height(&self, width: f64) -> f64 {
        if self.table.footnotes.is_empty() {
            return 0.0;
        }
        FOOTNOTE_SPACING
            + self
                .table
                .footnotes
                .iter()
                .map(|footnote| self.footnote_flowable(footnote).height(width))
                .sum::<f64>()
    }

    pub fn emit_footnotes(&self, x: f64, y: f64, width: f64, boxes: &mut Vec<PlacedBox>) -> f64 {
        if self.table.footnotes.is_empty() {
            return 0.0;
        }
        let mut cursor = y - FOOTNOTE_SPACING;
        let mut consumed = FOOTNOTE_SPACING;
        for footnote in &self.table.footnotes {
            let flowable = self.footnote_flowable(footnote);
            let (block, _) = flowable.emit(x, cursor, width);
            if let Some(block) = block {
                boxes.push(PlacedBox::Text(block));
            }
            let height = flowable.height(width);
            cursor -= height;
            consumed += height;
        }
        consumed
    }

    pub fn footnote_flowable(&self, footnote: &TableFootnote) -> TextFlowable {
        let style = TextStyle {
            font_size: self.footnote_font_size,
            align: Alignment::Left,
            margin_top: 0.0,
            margin_bottom: 2.0,
            ..self.style.clone()
        };
        let mut runs = vec![styled_run(format!("{} ", footnote.marker), &style)];
        for paragraph in &footnote.body {
            if paragraph.is_empty() {
                continue;
            }
            runs.push(styled_run(paragraph.clone(), &style));
        }
        TextFlowable::new(runs, style)
    }

    pub fn emit_caption(&self, x: f64, y: f64, width: f64, boxes: &mut Vec<PlacedBox>) -> f64 {
        let style = self.caption_style();
        let runs = if self.continued {
            vec![styled_run(
                format!("{} (continued)", self.short_caption_text()),
                &style,
            )]
        } else if let Some(runs) = &self.caption_runs {
            normalize_runs(runs.clone(), &style)
        } else {
            vec![styled_run(
                self.caption_text.clone().unwrap_or_default(),
                &style,
            )]
        };
        let flowable = TextFlowable::new(runs, style);
        let line_h = flowable.height(width);
        let (block, _) = flowable.emit(x, y, width);
        if let Some(block) = block {
            boxes.push(PlacedBox::Text(block));
        }
        line_h
    }

    pub fn caption_style(&self) -> TextStyle {
        self.caption_style.clone().unwrap_or_else(|| TextStyle {
            align: Alignment::Left,
            ..self.style.clone()
        })
    }

    pub fn caption_height(&self, width: f64) -> f64 {
        if self.caption_text.is_none() {
            return 0.0;
        }
        self.caption_flowable().height(width)
    }

    pub fn caption_flowable(&self) -> TextFlowable {
        let style = self.caption_style();
        let runs = match &self.caption_runs {
            Some(runs) => normalize_runs(runs.clone(), &style),
            None => vec![styled_run(
                self.caption_text.clone().unwrap_or_default(),
                &style,
            )],
        };
        TextFlowable::new(runs, style)
    }

    /// Caption text up to the dash separator (`"Table 9 — Title"` →
    /// `"Table 9"`). Matches Ruby `CAPTION_DASH = /[   ]—/`.
    pub fn short_caption_text(&self) -> String {
        let Some(text) = &self.caption_text else {
            return String::new();
        };
        match caption_dash_position(text) {
            Some(index) => text[..index].to_string(),
            None => text.clone(),
        }
    }

    /// Resolve a cell's effective style: header cells get the bold
    /// variant of the table style (`"{font} Bold"`).
    pub fn cell_style(&self, header: bool) -> TextStyle {
        let mut style = self.style.clone();
        if header {
            style.font_name = format!("{} Bold", style.font_name);
        }
        style
    }
}

fn flowables_height(blocks: &[Flowable], width: f64) -> f64 {
    let mut total = 0.0;
    let mut previous_space_after = 0.0;
    for (index, flowable) in blocks.iter().enumerate() {
        let overlap = if index == 0 {
            0.0
        } else {
            margin_overlap(previous_space_after, flowable.space_before())
        };
        total += flowable.height(width) - overlap;
        previous_space_after = flowable.space_after();
    }
    total
}

fn emit_flowable_blocks(
    blocks: &[Flowable],
    x: f64,
    y: f64,
    width: f64,
    boxes: &mut Vec<PlacedBox>,
) -> f64 {
    let mut cursor = y;
    let mut consumed = 0.0;
    let mut previous_space_after = 0.0;
    for (index, flowable) in blocks.iter().enumerate() {
        let overlap = if index == 0 {
            0.0
        } else {
            margin_overlap(previous_space_after, flowable.space_before())
        };
        let (part_boxes, _) = flowable.emit(x, cursor + overlap, width);
        boxes.extend(part_boxes);
        let step = flowable.height(width) - overlap;
        cursor -= step;
        consumed += step;
        previous_space_after = flowable.space_after();
    }
    consumed
}

fn styled_run(text: impl Into<String>, style: &TextStyle) -> ParagraphRun {
    let mut run = ParagraphRun::plain(text, style.font_size);
    run.font = Some(style.font_name.clone());
    run.font_fallbacks = style.font_fallbacks.clone();
    run.fill_color = style.fill_color.clone();
    run.underline = style.underline;
    run.overline = style.overline;
    run.emphasis_dot = style.emphasis_dot;
    run.wavy = style.wavy;
    run.side_line = style.side_line.clone();
    run.font_kerning = style.font_kerning;
    run.hyphenate = style.hyphenate;
    run.hyphenation_lang = style.hyphenation_lang.clone();
    run
}

fn normalize_runs(runs: Vec<ParagraphRun>, style: &TextStyle) -> Vec<ParagraphRun> {
    runs.into_iter()
        .map(|mut run| {
            if run.font.is_none() {
                run.font = Some(style.font_name.clone());
            }
            if run.font_fallbacks.is_empty() {
                run.font_fallbacks = style.font_fallbacks.clone();
            }
            if style.font_kerning {
                run.font_kerning = true;
            }
            run
        })
        .collect()
}

fn caption_dash_position(text: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for pair in chars.windows(2) {
        let (index, character) = pair[0];
        let next = pair[1].1;
        if matches!(character, '\u{00A0}' | '\u{2009}' | ' ') && next == '\u{2014}' {
            return Some(index);
        }
    }
    None
}

fn collect_body_rows(
    body: &[TableRow],
    header_count: usize,
    groups: &[Vec<usize>],
) -> Vec<TableRow> {
    let mut rows = Vec::new();
    for group in groups {
        let Some(&first) = group.first() else {
            continue;
        };
        let start = first.saturating_sub(header_count);
        let end = (start + group.len()).min(body.len());
        if start < end {
            rows.extend(body[start..end].iter().cloned());
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_dash_matches_ruby_character_class() {
        assert_eq!(caption_dash_position("Table 9 — Title"), Some(7));
        assert_eq!(
            caption_dash_position("Table 9\u{00A0}\u{2014} Title"),
            Some(7)
        );
        assert_eq!(
            caption_dash_position("Table 9\u{2009}\u{2014} Title"),
            Some(7)
        );
        assert_eq!(caption_dash_position("Table 9 - Title"), None);
    }
}
