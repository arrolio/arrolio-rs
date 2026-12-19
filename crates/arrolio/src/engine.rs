//! Paged layout engine: paginates text flowables into pages and emits the
//! Paged Stream Model (PSM). Mirrors the Ruby `Engine::Paged` +
//! `Psm::Emitter` path for the text-flowable subset.

use crate::common::{Point, Rect, Size};
use crate::flowables::{margin_overlap, PlacedTextBlock, TextFlowable};
use crate::fontmetrics::GlyphMeasurer;
use crate::layoutspec::PageMaster;
use crate::psm::{
    Anchor, AnchorKind, AnchorSource, BoxItem, BoxRef, BreakKind, DocumentInfo, Fragment,
    LayoutDocument, Line, Orientation, Page, Region, Run, Stream, StructChild, StructNamespace,
    StructNode, TextBlock, TextDirection, TextRun,
};

struct PageBuilder {
    number: u32,
    blocks: Vec<TextBlock>,
    anchors: Vec<Anchor>,
    cursor: f64,
    fresh: bool,
    previous_space_after: f64,
}

impl PageBuilder {
    fn new(number: u32, top: f64) -> Self {
        Self {
            number,
            blocks: Vec::new(),
            anchors: Vec::new(),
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
    let geometry = master.geometry(page_master_name);
    let body = *geometry.body().expect("body region");
    let page_width = geometry.media_box.width;
    let page_height = geometry.media_box.height;

    let mut pages: Vec<PageBuilder> = Vec::new();
    let mut page_number = 1u32;
    let mut current = PageBuilder::new(page_number, body.y + body.height);

    for flowable in flowables {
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
    )
}

fn emit_into(page: &mut PageBuilder, flowable: &TextFlowable, body: &Rect, page_height: f64) {
    let overlap = if page.fresh {
        0.0
    } else {
        margin_overlap(page.previous_space_after, flowable.space_before())
    };
    let y = page.cursor + overlap;
    let (block, consumed) = flowable.emit(body.x, y, body.width);
    if let Some(block) = block {
        let box_id = format!("pg{}-body-b{}", page.number, page.blocks.len());
        let (text_block, anchor) =
            to_psm_block(&block, flowable, &box_id, page.number, page_height);
        page.blocks.push(text_block);
        if let Some(anchor) = anchor {
            page.anchors.push(anchor);
        }
    }
    page.cursor -= consumed - overlap;
    page.previous_space_after = flowable.space_after();
    page.fresh = false;
}

fn to_psm_block(
    block: &PlacedTextBlock,
    flowable: &TextFlowable,
    box_id: &str,
    page_number: u32,
    page_height: f64,
) -> (TextBlock, Option<Anchor>) {
    let top_y = page_height - (block.y + block.height);
    let measurer = GlyphMeasurer::new(&flowable.style.font_name);
    let ascender = measurer.ascender(flowable.style.font_size);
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
            let font = run
                .font
                .clone()
                .unwrap_or_else(|| flowable.style.font_name.clone());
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
) -> LayoutDocument {
    let body_canonical = Rect {
        x: body.x,
        y: page_height - (body.y + body.height),
        width: body.width,
        height: body.height,
    };
    let mut anchors = Vec::new();
    let mut children = Vec::new();
    let mut psm_pages = Vec::new();
    let page_count = pages.len();
    let mut fragments = Vec::new();
    for (index, builder) in pages.into_iter().enumerate() {
        let item_count = builder.blocks.len() as u32;
        for block in &builder.blocks {
            children.push(StructChild::Node(StructNode {
                id: format!("struct-{}", block.id),
                role: "P".to_string(),
                namespace: StructNamespace::Ssn20,
                children: vec![StructChild::BoxRef(BoxRef {
                    box_id: block.id.clone(),
                })],
                alt: None,
                actual_text: None,
                lang: None,
            }));
        }
        anchors.extend(builder.anchors);
        fragments.push(Fragment {
            id: Some(format!("frag-{}", builder.number)),
            page: builder.number,
            region: "body".to_string(),
            item_range: [0, item_count],
            break_kind: if index + 1 == page_count {
                BreakKind::None
            } else {
                BreakKind::Page
            },
        });
        psm_pages.push(Page {
            id: Some(format!("pg{}", builder.number)),
            number: builder.number,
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
            regions: vec![Region {
                name: "body".to_string(),
                rect: body_canonical,
                items: builder.blocks.into_iter().map(BoxItem::TextBlock).collect(),
            }],
            character_grid: None,
        });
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
    let streams = vec![Stream {
        id: "stream-body".to_string(),
        flow: crate::layoutspec::Flow::Body,
        source: None,
        fragments,
    }];
    LayoutDocument {
        schema: "arrolio.psm".to_string(),
        schema_version: "0.1.0".to_string(),
        document,
        pages: psm_pages,
        streams,
        anchors,
        structure,
        annotations: Vec::new(),
        diagnostics: Vec::new(),
    }
}
