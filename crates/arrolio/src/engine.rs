//! Paged layout engine: paginates flowables into pages and emits the
//! Paged Stream Model (PSM). Mirrors the Ruby `Engine::Paged` +
//! `Psm::Emitter` path.

use crate::common::{Alignment, ImageRef, Length, PathCommand, PathOp, Point, Rect, Size, Style};
use crate::flow_context::{FlowContext, HeadingEntry};
use crate::flowables::{
    margin_overlap, Footnote, FootnoteMarkerFlowable, FootnotePage, ImageFlowable, ListFlowable,
    ListMarker, NoteFlowable, NoteLabelMode, PlacedBox, PlacedRect, PlacedRotatedText,
    PlacedTextBlock, TableFlowable, TextFlowable, TextStyle, TocLineFlowable, BLOCK_LABEL_GAP,
};
use crate::fontmetrics::GlyphMeasurer;
use crate::layoutspec::{Flow, LaneKind, LayoutSpec, PageMaster};
use crate::psm::{
    Anchor, AnchorKind, AnchorSource, BoxItem, BoxRef, BreakKind, DocumentInfo, Fragment, Image,
    LayoutDocument, Line, Orientation, Page, Path, PlacedAnnotation, Region, Run, Stream,
    StructChild, StructNamespace, StructNode, TextBlock, TextDirection, TextRun,
};

pub use crate::flowables::Flowable;

enum PageItem {
    Text(TextBlock),
    Image(Image),
    Path(Path),
}

struct PageBuilder {
    number: u32,
    items: Vec<PageItem>,
    anchors: Vec<Anchor>,
    footnotes: Vec<Footnote>,
    cursor: f64,
    fresh: bool,
    previous_space_after: f64,
}

impl PageBuilder {
    fn new(number: u32, top: f64) -> Self {
        Self {
            number,
            items: Vec::new(),
            anchors: Vec::new(),
            footnotes: Vec::new(),
            cursor: top,
            fresh: true,
            previous_space_after: 0.0,
        }
    }

    fn remaining(&self, bottom: f64) -> f64 {
        self.cursor - bottom
    }
}

/// Lays out text flowables on `page_master_name`'s body region and returns
/// the PSM document.
pub fn layout_text(
    master: &PageMaster,
    page_master_name: &str,
    flowables: &[TextFlowable],
    document: DocumentInfo,
) -> LayoutDocument {
    let flowables: Vec<Flowable> = flowables.iter().cloned().map(Flowable::Text).collect();
    layout_flowables(master, page_master_name, &flowables, document, None)
}

/// Lays out a heterogeneous list of flowables on `page_master_name`'s body
/// region and returns the PSM document. `layout_spec` supplies optional
/// style and annotation-lane configuration for footnote layout.
pub fn layout_flowables(
    master: &PageMaster,
    page_master_name: &str,
    flowables: &[Flowable],
    document: DocumentInfo,
    layout_spec: Option<&LayoutSpec>,
) -> LayoutDocument {
    let mut context = FlowContext::new();
    layout_flowables_with_context(
        master,
        page_master_name,
        flowables,
        document,
        layout_spec,
        &mut context,
    )
}

/// Like [`layout_flowables`], but records heading entries, the final page
/// number and the page count into the caller-supplied [`FlowContext`].
pub fn layout_flowables_with_context(
    master: &PageMaster,
    page_master_name: &str,
    flowables: &[Flowable],
    document: DocumentInfo,
    layout_spec: Option<&LayoutSpec>,
    context: &mut FlowContext,
) -> LayoutDocument {
    let geometry = master.geometry(page_master_name);
    let body = *geometry.body().expect("body region");
    let page_width = geometry.media_box.width;
    let page_height = geometry.media_box.height;

    let mut state = PagedState::new(body, page_height);
    context.page_number = state.page_number;

    for (index, flowable) in flowables.iter().enumerate() {
        match flowable {
            Flowable::PageBreak(_) => {
                state.open_page();
                context.page_number = state.page_number;
                continue;
            }
            Flowable::FootnoteMarker(marker) => {
                if !state.current.footnotes.contains(&marker.footnote) {
                    state.current.footnotes.push(marker.footnote.clone());
                }
                continue;
            }
            _ => {}
        }

        if flowable.page_break_before() && !state.current.fresh {
            state.open_page();
        }
        state.whole_move_page(flowable);
        state.keep_with_next_page(flowable, &flowables[index + 1..]);
        context.page_number = state.page_number;

        if let Flowable::Heading(heading) = flowable {
            context.record_heading(HeadingEntry {
                number: heading.number.clone(),
                title: heading.title.clone(),
                level: heading.level,
                page_number: state.page_number,
                id: heading.id.clone(),
            });
        }

        state.place(flowable, false);
        context.page_number = state.page_number;
    }

    let page_number = state.page_number;
    let pages = state.into_pages();
    context.page_number = page_number;
    context.page_count = Some(pages.len() as u32);

    build_document(
        pages,
        page_master_name,
        body,
        page_width,
        page_height,
        document,
        layout_spec,
    )
}

/// Page-flow state for one layout pass: the current page builder, the
/// finished pages and the body geometry.
struct PagedState {
    pages: Vec<PageBuilder>,
    current: PageBuilder,
    page_number: u32,
    page_top: f64,
    body: Rect,
    page_height: f64,
}

impl PagedState {
    fn new(body: Rect, page_height: f64) -> Self {
        let page_top = body.y + body.height;
        Self {
            pages: Vec::new(),
            current: PageBuilder::new(1, page_top),
            page_number: 1,
            page_top,
            body,
            page_height,
        }
    }

    fn open_page(&mut self) {
        self.page_number += 1;
        let next = PageBuilder::new(self.page_number, self.page_top);
        let previous = std::mem::replace(&mut self.current, next);
        self.pages.push(previous);
    }

    fn into_pages(mut self) -> Vec<PageBuilder> {
        self.pages.push(self.current);
        self.pages
    }

    /// Keep-together: an atomic flowable taller than the page remainder
    /// (but not the whole page) moves intact to a fresh page.
    fn whole_move_page(&mut self, flowable: &Flowable) {
        if !flowable.keep_together() {
            return;
        }
        let natural = flowable.height(self.body.width);
        let remaining = self.current.remaining(self.body.y);
        if natural > remaining + 1e-9 && natural <= self.body.height + 1e-9 {
            self.open_page();
        }
    }

    /// Keep-with-next: the keep chain — consecutive keep-with-next
    /// flowables plus the next flowable's minimum height — moves to a
    /// fresh page when it would not fit the remainder. The chain stops
    /// at the first non-keep-with-next flowable.
    fn keep_with_next_page(&mut self, flowable: &Flowable, next_flowables: &[Flowable]) {
        if !flowable.keep_with_next() || next_flowables.is_empty() {
            return;
        }
        let width = self.body.width;
        let mut chain_h = flowable.height(width);
        let remaining = self.current.remaining(self.body.y);
        if chain_h > remaining + 1e-9 {
            return;
        }
        for next_flowable in next_flowables {
            chain_h += if next_flowable.keep_with_next() {
                next_flowable.height(width)
            } else {
                next_flowable.min_keep_height(width)
            };
            if chain_h > remaining + 1e-9 {
                self.open_page();
                return;
            }
            if !next_flowable.keep_with_next() {
                break;
            }
        }
    }

    /// Places `flowable` on the current page, splitting or moving it as
    /// needed. `moved_page` marks a retry on a fresh page after a split
    /// produced no head, so an oversized chunk overflows instead of
    /// looping.
    fn place(&mut self, flowable: &Flowable, moved_page: bool) {
        let width = self.body.width;
        let natural = flowable.height(width);
        let remaining = self.current.remaining(self.body.y);

        if natural <= remaining + 1e-9 {
            emit_into(&mut self.current, flowable, &self.body, self.page_height);
            return;
        }
        if !flowable.splittable() {
            if self.current.fresh {
                emit_into(&mut self.current, flowable, &self.body, self.page_height);
                return;
            }
            self.open_page();
            self.place(flowable, moved_page);
            return;
        }
        let (head, tail) = flowable.split(width, remaining);
        if let Some(head) = head {
            emit_into(&mut self.current, &head, &self.body, self.page_height);
            if let Some(tail) = tail {
                self.open_page();
                self.place(&tail, true);
            }
            return;
        }
        if moved_page || self.current.fresh {
            // Already on a fresh page and still no fitting head — draw
            // the flowable overflowing rather than looping.
            emit_into(&mut self.current, flowable, &self.body, self.page_height);
            return;
        }
        // The flowable's first chunk does not fit the remainder; retry
        // on a fresh page where it can split properly.
        self.open_page();
        self.place(flowable, true);
    }
}

fn emit_into(page: &mut PageBuilder, flowable: &Flowable, body: &Rect, page_height: f64) {
    let overlap = if page.fresh {
        0.0
    } else {
        margin_overlap(page.previous_space_after, flowable.space_before())
    };
    let y = page.cursor + overlap;
    let consumed = emit_at(page, flowable, body.x, y, body.width, page_height);
    page.cursor -= consumed - overlap;
    page.previous_space_after = flowable.space_after();
    page.fresh = false;
}

/// Emits a flowable at an explicit `(x, y, width)` position, pushing its PSM
/// items/anchors and returning the consumed height. Shared by the page loop
/// and composite flowables so child boxes render through the same path as
/// top-level ones.
fn emit_at(
    page: &mut PageBuilder,
    flowable: &Flowable,
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    match flowable {
        Flowable::Text(text) => emit_text(page, text, x, y, width, page_height),
        Flowable::Heading(heading) => emit_text(page, heading.text(), x, y, width, page_height),
        Flowable::Image(image) => emit_image(page, image, x, y, width, page_height),
        Flowable::Spacer(spacer) => spacer.emit(x, y, width).1,
        Flowable::PageBreak(page_break) => page_break.emit(x, y, width).1,
        Flowable::FootnoteMarker(marker) => marker.emit(x, y, width).1,
        Flowable::List(list) => emit_list(page, list, x, y, width, page_height),
        Flowable::Note(note) => emit_note(page, note, x, y, width, page_height),
        Flowable::Group(group) => emit_group(page, &group.parts, x, y, width, page_height),
        Flowable::Figure(figure) => emit_group(page, figure.parts(), x, y, width, page_height),
        Flowable::RotatedText(rotated) => emit_rotated(page, rotated, x, y, page_height),
        Flowable::PositionedBlock(block) => emit_positioned(page, block, x, y, page_height),
        Flowable::TwoColumnBlock(block) => emit_two_column(page, block, x, y, width, page_height),
        Flowable::Table(table) => emit_table(page, table, x, y, width, page_height),
        Flowable::TocLine(line) => emit_toc_line(page, line, x, y, width, page_height),
    }
}

fn emit_text(
    page: &mut PageBuilder,
    flowable: &TextFlowable,
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    let (block, consumed) = flowable.emit(x, y, width);
    if let Some(block) = block {
        emit_placed_text(page, &block, &flowable.style, page_height);
    }
    consumed
}

fn emit_placed_text(
    page: &mut PageBuilder,
    block: &PlacedTextBlock,
    style: &TextStyle,
    page_height: f64,
) {
    let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
    let (text_block, anchor) = to_psm_block(block, style, &box_id, page.number, page_height);
    page.items.push(PageItem::Text(text_block));
    if let Some(anchor) = anchor {
        page.anchors.push(anchor);
    }
}

fn emit_toc_line(
    page: &mut PageBuilder,
    line: &TocLineFlowable,
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    let (boxes, consumed) = line.emit(x, y, width);
    for box_ in boxes {
        if let PlacedBox::Text(block) = box_ {
            emit_placed_text(page, &block, &line.style, page_height);
        }
    }
    consumed
}

fn emit_image(
    page: &mut PageBuilder,
    image: &ImageFlowable,
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    let (boxes, consumed) = image.emit(x, y, width);
    for box_ in boxes {
        if let PlacedBox::Image(placed) = box_ {
            let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
            let rect = Rect {
                x: placed.x,
                y: page_height - (placed.y + placed.height),
                width: placed.width,
                height: placed.height,
            };
            page.items.push(PageItem::Image(Image {
                id: box_id,
                role: None,
                rect,
                image: ImageRef {
                    resource: placed.src,
                    alt: placed.alt,
                    width: None,
                    height: None,
                },
                style: None,
            }));
        }
    }
    consumed
}

fn emit_list(
    page: &mut PageBuilder,
    list: &ListFlowable,
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    let mut consumed = 0.0;
    let mut cursor = y;
    let marker_x = x + list.marker_indent;
    let body_x = x + list.marker_indent + list.marker_width + list.body_indent;
    let body_width = list.body_width(width);

    for (idx, item) in list.items.iter().enumerate() {
        match &item.marker {
            ListMarker::Default => {
                let marker = list.default_marker(idx);
                if !marker.is_empty() {
                    let marker_flowable = list.marker_flowable(marker);
                    emit_text(page, &marker_flowable, marker_x, cursor, width, page_height);
                }
            }
            ListMarker::Text(marker) => {
                if !marker.is_empty() {
                    let marker_flowable = list.marker_flowable(marker.clone());
                    emit_text(page, &marker_flowable, marker_x, cursor, width, page_height);
                }
            }
            ListMarker::Flowable(marker) => {
                emit_at(page, marker, marker_x, cursor, width, page_height);
            }
        }

        let mut item_h = 0.0;
        for flowable in &item.body {
            let fh = flowable.height(body_width);
            emit_at(page, flowable, body_x, cursor, body_width, page_height);
            cursor -= fh;
            item_h += fh;
        }
        if idx + 1 < list.items.len() && list.item_spacing > 0.0 {
            cursor -= list.item_spacing;
            item_h += list.item_spacing;
        }
        consumed += item_h;
    }
    consumed
}

fn emit_note(
    page: &mut PageBuilder,
    note: &NoteFlowable,
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    match note.label_mode {
        NoteLabelMode::Hanging => match note.hanging_list() {
            Some(list) => emit_list(page, list, x, y, width, page_height),
            None => 0.0,
        },
        NoteLabelMode::Block => {
            let mut consumed = 0.0;
            let mut cursor = y;
            if let Some(label) = note.block_label() {
                let label_h = emit_text(page, label, x, cursor, width, page_height);
                cursor -= label_h + BLOCK_LABEL_GAP;
                consumed += label_h + BLOCK_LABEL_GAP;
            }
            let indent = note.block_indent();
            for flowable in note.body() {
                let fh = emit_at(
                    page,
                    flowable,
                    x + indent,
                    cursor,
                    width - indent,
                    page_height,
                );
                cursor -= fh;
                consumed += fh;
            }
            consumed
        }
    }
}

fn emit_group(
    page: &mut PageBuilder,
    parts: &[Flowable],
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    let mut consumed = 0.0;
    let mut cursor = y;
    for part in parts {
        let part_h = part.height(width);
        emit_at(page, part, x, cursor, width, page_height);
        cursor -= part_h;
        consumed += part_h;
    }
    consumed
}

fn emit_positioned(
    page: &mut PageBuilder,
    block: &crate::flowables::PositionedBlock,
    x: f64,
    y: f64,
    page_height: f64,
) -> f64 {
    let page_top = y + y.abs();
    let block_y = page_top - block.top - block.height_value;
    let block_x = x + block.left;
    let mut cursor = block_y + block.height_value;
    for child in &block.children {
        let consumed = emit_at(page, child, block_x, cursor, block.width, page_height);
        cursor -= consumed;
    }
    0.0
}

fn emit_two_column(
    page: &mut PageBuilder,
    block: &crate::flowables::TwoColumnBlock,
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    let left_w = width * block.left_ratio;
    let right_w = width * (1.0 - block.left_ratio);
    let right_x = x + left_w;
    let mut left_cursor = y;
    for flowable in &block.left_flowables {
        let consumed = emit_at(page, flowable, x, left_cursor, left_w, page_height);
        left_cursor -= consumed;
    }
    let mut right_cursor = y;
    for flowable in &block.right_flowables {
        let consumed = emit_at(page, flowable, right_x, right_cursor, right_w, page_height);
        right_cursor -= consumed;
    }
    (y - left_cursor).max(y - right_cursor)
}

fn emit_table(
    page: &mut PageBuilder,
    table: &TableFlowable,
    x: f64,
    y: f64,
    width: f64,
    page_height: f64,
) -> f64 {
    let (boxes, consumed) = table.emit(x, y, width);
    for box_ in boxes {
        let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
        match box_ {
            PlacedBox::Text(block) => {
                let (text_block, anchor) =
                    to_psm_block(&block, &table.style, &box_id, page.number, page_height);
                page.items.push(PageItem::Text(text_block));
                if let Some(anchor) = anchor {
                    page.anchors.push(anchor);
                }
            }
            PlacedBox::Rect(rect) => {
                page.items.push(PageItem::Path(to_psm_rect_path(
                    &rect,
                    &box_id,
                    page_height,
                )));
            }
            PlacedBox::Image(_) | PlacedBox::RotatedText(_) => {}
        }
    }
    consumed
}

fn to_psm_rect_path(placed: &PlacedRect, box_id: &str, page_height: f64) -> Path {
    let rect = Rect {
        x: placed.x,
        y: page_height - (placed.y + placed.height),
        width: placed.width,
        height: placed.height,
    };
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.width;
    let y1 = rect.y + rect.height;
    let path = vec![
        PathCommand {
            op: PathOp::M,
            points: Some(vec![[x0, y0]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x1, y0]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x1, y1]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x0, y1]]),
        },
        PathCommand {
            op: PathOp::Z,
            points: None,
        },
    ];
    let mut extra = serde_json::Map::new();
    if let Some(color) = &placed.stroke_color {
        extra.insert(
            "stroke_color".to_string(),
            serde_json::Value::from(color.clone()),
        );
    }
    if let Some(color) = &placed.fill_color {
        extra.insert(
            "fill_color".to_string(),
            serde_json::Value::from(color.clone()),
        );
    }
    extra.insert(
        "stroke_width".to_string(),
        serde_json::Value::from(placed.stroke_width),
    );
    Path {
        id: box_id.to_string(),
        role: None,
        rect: Some(rect),
        path,
        style: Some(Style {
            extra,
            ..Style::default()
        }),
    }
}

fn emit_rotated(
    page: &mut PageBuilder,
    rotated: &crate::flowables::RotatedText,
    x: f64,
    y: f64,
    page_height: f64,
) -> f64 {
    let (boxes, consumed) = rotated.emit(x, y, 0.0);
    for box_ in boxes {
        if let PlacedBox::RotatedText(placed) = box_ {
            let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
            let block = to_psm_rotated_block(&placed, &box_id, page_height);
            page.items.push(PageItem::Text(block));
        }
    }
    consumed
}

fn to_psm_block(
    block: &PlacedTextBlock,
    style: &TextStyle,
    box_id: &str,
    page_number: u32,
    page_height: f64,
) -> (TextBlock, Option<Anchor>) {
    let top_y = page_height - (block.y + block.height);
    let measurer = GlyphMeasurer::new(&style.font_name);
    let ascender = measurer.ascender(style.font_size);
    let mut offset = 0.0;
    let mut lines = Vec::new();
    let mut text_length = 0usize;
    for (index, line) in block.lines.iter().enumerate() {
        let slot_height = block
            .line_heights
            .get(index)
            .copied()
            .unwrap_or(block.line_height);
        let drop = slot_height - block.line_height;
        let baseline_y = top_y + offset + ascender + drop;
        let indent = if index == 0 {
            0.0
        } else {
            block.hanging_indent
        };
        let line_x = block.x + indent + line.x_offset();
        offset += slot_height;
        let mut items = Vec::new();
        for (run_index, placed) in line.placed_runs.iter().enumerate() {
            let run = &placed.run;
            let font = run.font.clone().unwrap_or_else(|| style.font_name.clone());
            let size = run.font_size * run.font_size_scale;
            let run_measurer = GlyphMeasurer::new(&font);
            let text = run.text.clone();
            text_length += text.chars().count();
            let advances = text
                .chars()
                .map(|character| run_measurer.advance_width(character, size))
                .collect();
            items.push(Run::TextRun(TextRun {
                id: format!("{box_id}-l{index}-r{run_index}"),
                font,
                size,
                text: Some(text),
                glyphs: None,
                advances: Some(advances),
                offsets: None,
                direction: TextDirection::Ltr,
                orientation: Orientation::Upright,
                style: None,
                decorations: None,
            }));
        }
        lines.push(Line {
            id: format!("{box_id}-l{index}"),
            baseline: Point {
                x: line_x,
                y: baseline_y,
            },
            size: Size {
                width: line.width,
                height: slot_height,
            },
            items,
            align: Some(line.align),
        });
    }
    let rect = Rect {
        x: block.x,
        y: top_y,
        width: block.width,
        height: block.height,
    };
    let text_block = TextBlock {
        id: box_id.to_string(),
        role: None,
        rect,
        lines,
        style: None,
        character_grid: None,
    };
    let anchor = block.anchor_id.as_ref().map(|node| Anchor {
        id: Some(format!("anchor-{box_id}")),
        source: AnchorSource {
            node: node.clone(),
            offset_range: [0, text_length as u32],
        },
        page: page_number,
        box_id: box_id.to_string(),
        glyph_range: Some([0, text_length as u32]),
        kind: AnchorKind::Structure,
    });
    (text_block, anchor)
}

fn style_from_text_style(style: &TextStyle) -> Style {
    Style {
        font: Some(style.font_name.clone()),
        size: Some(Length::Float(style.font_size)),
        align: Some(style.align),
        ..Style::default()
    }
}

fn to_psm_rotated_block(placed: &PlacedRotatedText, box_id: &str, page_height: f64) -> TextBlock {
    let style = &placed.style;
    let measurer = GlyphMeasurer::new(&style.font_name);
    let ascender = measurer.ascender(style.font_size);
    let baseline_y = page_height - (placed.y + placed.line_height - ascender);
    let size = style.font_size;
    let advances = placed
        .text
        .chars()
        .map(|character| measurer.advance_width(character, size))
        .collect();
    let run = TextRun {
        id: format!("{box_id}-r0"),
        font: style.font_name.clone(),
        size,
        text: Some(placed.text.clone()),
        glyphs: None,
        advances: Some(advances),
        offsets: None,
        direction: TextDirection::Ltr,
        orientation: Orientation::Rotated,
        style: Some(style_from_text_style(style)),
        decorations: None,
    };
    let line = Line {
        id: format!("{box_id}-l0"),
        baseline: Point {
            x: placed.x,
            y: baseline_y,
        },
        size: Size {
            width: placed.width,
            height: placed.line_height,
        },
        items: vec![Run::TextRun(run)],
        align: Some(Alignment::Left),
    };
    let mut block_style = style_from_text_style(style);
    block_style.extra.insert(
        "rotation".to_string(),
        serde_json::Value::from(placed.angle),
    );
    let rect = Rect {
        x: placed.x,
        y: page_height - (placed.y + placed.height),
        width: placed.width,
        height: placed.height,
    };
    TextBlock {
        id: box_id.to_string(),
        role: None,
        rect,
        lines: vec![line],
        style: Some(block_style),
        character_grid: None,
    }
}

fn build_document(
    pages: Vec<PageBuilder>,
    page_master_name: &str,
    body: Rect,
    page_width: f64,
    page_height: f64,
    document: DocumentInfo,
    layout_spec: Option<&LayoutSpec>,
) -> LayoutDocument {
    let body_canonical = Rect {
        x: body.x,
        y: page_height - (body.y + body.height),
        width: body.width,
        height: body.height,
    };
    let footnote_style = FootnoteMarkerFlowable::footnote_style(layout_spec);
    let mut anchors = Vec::new();
    let mut annotations = Vec::new();
    let mut children = Vec::new();
    let mut psm_pages = Vec::new();
    let page_count = pages.len();
    let mut fragments = Vec::new();
    let mut footnote_fragments = Vec::new();
    for (index, builder) in pages.into_iter().enumerate() {
        let PageBuilder {
            number,
            items,
            anchors: page_anchors,
            footnotes,
            ..
        } = builder;
        let item_count = items.len() as u32;
        let mut body_items = Vec::with_capacity(items.len());
        for item in items {
            let (id, role, box_item) = match item {
                PageItem::Text(block) => {
                    let id = block.id.clone();
                    (id, Some("P"), BoxItem::TextBlock(block))
                }
                PageItem::Image(image) => {
                    let id = image.id.clone();
                    (id, Some("Figure"), BoxItem::Image(image))
                }
                PageItem::Path(path) => {
                    let id = path.id.clone();
                    (id, None, BoxItem::Path(path))
                }
            };
            if let Some(role) = role {
                children.push(StructChild::Node(StructNode {
                    id: format!("struct-{id}"),
                    role: role.to_string(),
                    namespace: StructNamespace::Ssn20,
                    children: vec![StructChild::BoxRef(BoxRef { box_id: id })],
                    alt: None,
                    actual_text: None,
                    lang: None,
                }));
            }
            body_items.push(box_item);
        }
        anchors.extend(page_anchors);
        let mut regions = vec![Region {
            name: "body".to_string(),
            rect: body_canonical,
            items: body_items,
        }];

        if !footnotes.is_empty() {
            let footnote_page = FootnotePage {
                footnotes,
                body: Some(body),
                page_width,
            };
            let blocks = FootnoteMarkerFlowable::laid_out(&footnote_page, layout_spec);
            let mut footnote_items = Vec::new();
            let mut all_boxes = Vec::new();
            let mut counter = 0usize;
            for (block_index, block) in blocks.iter().enumerate() {
                let mut ids = Vec::new();
                for box_ in &block.boxes {
                    let id = format!("pg{number}-footnote-b{counter}");
                    counter += 1;
                    let (text_block, _) =
                        to_psm_block(box_, &footnote_style, &id, number, page_height);
                    all_boxes.push(box_.clone());
                    ids.push(text_block.id.clone());
                    footnote_items.push(BoxItem::TextBlock(text_block));
                }
                if let Some(first_id) = ids.first() {
                    let text_length = block.footnote.body_text().chars().count() as u32;
                    let annotation_id = block
                        .footnote
                        .id
                        .clone()
                        .unwrap_or_else(|| format!("footnote-{number}-{}", block_index + 1));
                    let anchor_id = format!("anchor-fn-{number}-{}", block_index + 1);
                    anchors.push(Anchor {
                        id: Some(anchor_id.clone()),
                        source: AnchorSource {
                            node: annotation_id.clone(),
                            offset_range: [0, text_length],
                        },
                        page: number,
                        box_id: first_id.clone(),
                        glyph_range: Some([0, text_length]),
                        kind: AnchorKind::Annotation,
                    });
                    annotations.push(PlacedAnnotation {
                        annotation: annotation_id,
                        kind: "footnote".to_string(),
                        layer: None,
                        anchor: anchor_id,
                        base_range: None,
                        lane: footnote_lane(layout_spec),
                        rect: union_rect(&block.boxes, page_height),
                        orientation: Some(Orientation::Upright),
                        continuation: Some(false),
                    });
                }
            }
            for item in &footnote_items {
                if let BoxItem::TextBlock(block) = item {
                    children.push(StructChild::Node(StructNode {
                        id: format!("struct-{}", block.id),
                        role: "Note".to_string(),
                        namespace: StructNamespace::Ssn20,
                        children: vec![StructChild::BoxRef(BoxRef {
                            box_id: block.id.clone(),
                        })],
                        alt: None,
                        actual_text: None,
                        lang: None,
                    }));
                }
            }
            if !all_boxes.is_empty() {
                let footnote_count = footnote_items.len() as u32;
                regions.push(Region {
                    name: "footnote".to_string(),
                    rect: union_rect(&all_boxes, page_height),
                    items: footnote_items,
                });
                footnote_fragments.push(Fragment {
                    id: Some(format!("frag-footnote-{number}")),
                    page: number,
                    region: "footnote".to_string(),
                    item_range: [0, footnote_count],
                    break_kind: BreakKind::Page,
                });
            }
        }

        fragments.push(Fragment {
            id: Some(format!("frag-{number}")),
            page: number,
            region: "body".to_string(),
            item_range: [0, item_count],
            break_kind: if index + 1 == page_count {
                BreakKind::None
            } else {
                BreakKind::Page
            },
        });
        psm_pages.push(Page {
            id: Some(format!("pg{number}")),
            number,
            page_master: page_master_name.to_string(),
            media_box: Rect {
                x: 0.0,
                y: 0.0,
                width: page_width,
                height: page_height,
            },
            crop_box: None,
            bleed_box: None,
            rotation: None,
            regions,
            character_grid: None,
        });
    }
    if let Some(last) = footnote_fragments.last_mut() {
        last.break_kind = BreakKind::None;
    }
    let structure = StructNode {
        id: "struct-root".to_string(),
        role: "Document".to_string(),
        namespace: StructNamespace::Ssn20,
        children,
        alt: None,
        actual_text: None,
        lang: None,
    };
    let mut streams = vec![Stream {
        id: "stream-body".to_string(),
        flow: Flow::Body,
        source: None,
        fragments,
    }];
    if !footnote_fragments.is_empty() {
        streams.push(Stream {
            id: "stream-footnote".to_string(),
            flow: Flow::Footnote,
            source: None,
            fragments: footnote_fragments,
        });
    }
    LayoutDocument {
        schema: "arrolio.psm".to_string(),
        schema_version: "0.1.0".to_string(),
        document,
        pages: psm_pages,
        streams,
        anchors,
        structure,
        annotations,
        diagnostics: Vec::new(),
    }
}

fn union_rect(boxes: &[PlacedTextBlock], page_height: f64) -> Rect {
    let left = boxes.iter().map(|b| b.x).fold(f64::INFINITY, f64::min);
    let right = boxes
        .iter()
        .map(|b| b.x + b.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let bottom = boxes.iter().map(|b| b.y).fold(f64::INFINITY, f64::min);
    let top = boxes
        .iter()
        .map(|b| b.y + b.height)
        .fold(f64::NEG_INFINITY, f64::max);
    Rect {
        x: left,
        y: page_height - top,
        width: right - left,
        height: top - bottom,
    }
}

fn footnote_lane(layout_spec: Option<&LayoutSpec>) -> String {
    layout_spec
        .and_then(|spec| spec.annotation_lanes.as_ref())
        .and_then(|lanes| lanes.get("footnote"))
        .map(|lane| lane_name(lane.lane).to_string())
        .unwrap_or_else(|| "annotation".to_string())
}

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
