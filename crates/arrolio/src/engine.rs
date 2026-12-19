//! Paged layout engine: paginates flowables into pages and emits the
//! Paged Stream Model (PSM). Mirrors the Ruby `Engine::Paged` +
//! `Psm::Emitter` path.

use crate::common::{ImageRef, Point, Rect, Size};
use crate::flowables::{
    margin_overlap, Footnote, FootnoteMarkerFlowable, FootnotePage, PlacedBox, PlacedTextBlock,
    TextFlowable, TextStyle,
};
use crate::fontmetrics::GlyphMeasurer;
use crate::layoutspec::{Flow, LaneKind, LayoutSpec, PageMaster};
use crate::psm::{
    Anchor, AnchorKind, AnchorSource, BoxItem, BoxRef, BreakKind, DocumentInfo, Fragment, Image,
    LayoutDocument, Line, Orientation, Page, PlacedAnnotation, Region, Run, Stream, StructChild,
    StructNamespace, StructNode, TextBlock, TextDirection, TextRun,
};

pub use crate::flowables::Flowable;

enum PageItem {
    Text(TextBlock),
    Image(Image),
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
    let geometry = master.geometry(page_master_name);
    let body = *geometry.body().expect("body region");
    let page_width = geometry.media_box.width;
    let page_height = geometry.media_box.height;

    let mut pages: Vec<PageBuilder> = Vec::new();
    let mut page_number = 1u32;
    let mut current = PageBuilder::new(page_number, body.y + body.height);

    for flowable in flowables {
        match flowable {
            Flowable::PageBreak(_) => {
                pages.push(std::mem::replace(&mut current, {
                    page_number += 1;
                    PageBuilder::new(page_number, body.y + body.height)
                }));
                continue;
            }
            Flowable::FootnoteMarker(marker) => {
                if !current.footnotes.contains(&marker.footnote) {
                    current.footnotes.push(marker.footnote.clone());
                }
                continue;
            }
            _ => {}
        }
        let mut pending = Some(flowable.clone());
        while let Some(fl) = pending.take() {
            let width = body.width;
            let natural = fl.height(width);
            let remaining = current.remaining(body.y);
            if natural <= remaining + 1e-9 || (current.fresh && !fl.splittable()) {
                emit_into(&mut current, &fl, &body, page_height);
                continue;
            }
            if fl.splittable() {
                let (head, tail) = fl.split(width, remaining);
                if let Some(head) = head {
                    emit_into(&mut current, &head, &body, page_height);
                }
                if let Some(tail) = tail {
                    pages.push(std::mem::replace(&mut current, {
                        page_number += 1;
                        PageBuilder::new(page_number, body.y + body.height)
                    }));
                    pending = Some(tail);
                }
            } else {
                pages.push(std::mem::replace(&mut current, {
                    page_number += 1;
                    PageBuilder::new(page_number, body.y + body.height)
                }));
                pending = Some(fl);
            }
        }
    }
    pages.push(current);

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

fn emit_into(page: &mut PageBuilder, flowable: &Flowable, body: &Rect, page_height: f64) {
    let overlap = if page.fresh {
        0.0
    } else {
        margin_overlap(page.previous_space_after, flowable.space_before())
    };
    let y = page.cursor + overlap;
    let consumed = match flowable {
        Flowable::Text(text) => emit_text(page, text, body, y, page_height),
        Flowable::Heading(heading) => emit_text(page, heading.text(), body, y, page_height),
        Flowable::Image(image) => {
            let (boxes, consumed) = image.emit(body.x, y, body.width);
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
        Flowable::Spacer(spacer) => spacer.emit(body.x, y, body.width).1,
        Flowable::PageBreak(page_break) => page_break.emit(body.x, y, body.width).1,
        Flowable::FootnoteMarker(marker) => marker.emit(body.x, y, body.width).1,
    };
    page.cursor -= consumed - overlap;
    page.previous_space_after = flowable.space_after();
    page.fresh = false;
}

fn emit_text(
    page: &mut PageBuilder,
    flowable: &TextFlowable,
    body: &Rect,
    y: f64,
    page_height: f64,
) -> f64 {
    let (block, consumed) = flowable.emit(body.x, y, body.width);
    if let Some(block) = block {
        let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
        let (text_block, anchor) =
            to_psm_block(&block, &flowable.style, &box_id, page.number, page_height);
        page.items.push(PageItem::Text(text_block));
        if let Some(anchor) = anchor {
            page.anchors.push(anchor);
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
                    (id, "P", BoxItem::TextBlock(block))
                }
                PageItem::Image(image) => {
                    let id = image.id.clone();
                    (id, "Figure", BoxItem::Image(image))
                }
            };
            children.push(StructChild::Node(StructNode {
                id: format!("struct-{id}"),
                role: role.to_string(),
                namespace: StructNamespace::Ssn20,
                children: vec![StructChild::BoxRef(BoxRef { box_id: id })],
                alt: None,
                actual_text: None,
                lang: None,
            }));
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
