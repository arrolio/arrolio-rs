use arrolio::common::{Alignment, Direction, Length, WritingMode};
use arrolio::engine::layout_text;
use arrolio::engine::{layout_flowables, Flowable};
use arrolio::flowables::{
    Footnote, FootnoteMarkerFlowable, HeadingFlowable, ImageFlowable, LineBreak, PageBreak, Spacer,
    TextFlowable, TextStyle,
};
use arrolio::layoutspec::{LayoutSpec, Margins, PageMaster, PageSize, PageSizeName};
use arrolio::psm::{AnchorKind, BoxItem, BreakKind, DocumentInfo, Orientation, Run, StructChild};
use arrolio::textlayout::ParagraphRun;
use std::collections::BTreeMap;

fn master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(Length::Integer(72)),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: None,
        furniture: None,
    }
}

fn style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_fallbacks: Vec::new(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        margin_right: 0.0,
        text_indent: 0.0,
        fill_color: None,
        underline: false,
        overline: false,
        emphasis_dot: false,
        wavy: false,
        side_line: None,
        line_pitch: None,
        widows: 1,
        keep_together: false,
        keep_with_next: false,
        page_break_before: false,
        page_break_after: false,
        page: None,
        running: None,
        line_break: LineBreak::Greedy,
        writing_mode: WritingMode::LrTb,
        text_orientation: Default::default(),
        combine_upright: None,
        text_autospace: false,
        font_kerning: false,
        hyphenate: false,
        hyphenation_lang: None,
    }
}

fn text(content: &str) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(content, 10.0)],
        style(),
    ))
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn text_content(block: &arrolio::psm::TextBlock) -> String {
    block
        .lines
        .iter()
        .flat_map(|line| line.items.iter())
        .filter_map(|run| match run {
            Run::TextRun(run) => run.text.as_deref(),
            _ => None,
        })
        .collect()
}

#[test]
fn page_break_opens_a_new_page() {
    let flowables = vec![text("A"), Flowable::PageBreak(PageBreak::new()), text("B")];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);

    assert_eq!(document.pages.len(), 2);
    assert_eq!(document.pages[0].number, 1);
    assert_eq!(document.pages[1].number, 2);
    assert_eq!(document.pages[0].regions[0].items.len(), 1);
    assert_eq!(document.pages[1].regions[0].items.len(), 1);
    let fragments = &document.streams[0].fragments;
    assert_eq!(fragments[0].break_kind, BreakKind::Page);
    assert_eq!(fragments[0].continuation, None);
    assert_eq!(fragments[1].break_kind, BreakKind::None);
    assert_eq!(fragments[1].continuation, None);
    match &document.pages[1].regions[0].items[0] {
        BoxItem::TextBlock(block) => {
            assert_eq!(block.id, "pg2-body-b0");
            assert_eq!(text_content(block), "B");
        }
        other => panic!("expected a text block, got {other:?}"),
    }
}

#[test]
fn spacer_splits_across_a_page_boundary() {
    let flowables = vec![text("A"), Flowable::Spacer(Spacer::new(800.0)), text("B")];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);

    assert_eq!(document.pages.len(), 2);
    assert_eq!(document.pages[0].regions[0].items.len(), 1);
    assert_eq!(document.pages[1].regions[0].items.len(), 1);
    match &document.pages[1].regions[0].items[0] {
        BoxItem::TextBlock(block) => assert_eq!(block.id, "pg2-body-b0"),
        other => panic!("expected a text block, got {other:?}"),
    }

    let (head, tail) = Spacer::new(30.0).split(100.0, 10.0);
    assert_eq!(head.expect("head").amount, 10.0);
    assert_eq!(tail.expect("tail").amount, 20.0);
    assert!(Spacer::new(5.0).splittable());
}

#[test]
fn image_flowable_places_an_image_box_with_scaled_rect() {
    let image = ImageFlowable::new("assets/fig.png", 100.0, 50.0).with_display_width(100.0);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Image(image)],
        document_info(),
        None,
    );

    assert_eq!(document.pages.len(), 1);
    let region = &document.pages[0].regions[0];
    assert_eq!(region.items.len(), 1);
    match &region.items[0] {
        BoxItem::Image(image) => {
            assert_eq!(image.id, "pg1-body-b0");
            assert_eq!(image.image.resource, "assets/fig.png");
            assert!((image.rect.x - 72.0).abs() < 1e-9);
            assert!((image.rect.y - 72.0).abs() < 1e-9);
            assert!((image.rect.width - 100.0).abs() < 1e-9);
            assert!((image.rect.height - 50.0).abs() < 1e-9);
        }
        other => panic!("expected an image box, got {other:?}"),
    }
    assert!(document
        .structure
        .children
        .iter()
        .any(|child| { matches!(child, StructChild::Node(node) if node.role == "Figure") }));

    // Without a narrower display width, scale to the available width.
    let scaled = ImageFlowable::new("wide.png", 200.0, 100.0);
    assert_eq!(scaled.actual_width(451.0), 451.0);
    assert!((scaled.height(451.0) - 225.5).abs() < 1e-9);

    // Zero natural width: height 0 and no box emitted.
    let empty = ImageFlowable::new("empty.png", 0.0, 50.0);
    assert_eq!(empty.height(100.0), 0.0);
    assert!(empty.emit(0.0, 100.0, 100.0).0.is_empty());
}

#[test]
fn heading_emits_an_anchor() {
    let heading = HeadingFlowable::new("Scope", style())
        .with_level(2)
        .with_number("1.2")
        .with_id("sec-scope");
    assert_eq!(heading.full_text(), "1.2 Scope");

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Heading(heading)],
        document_info(),
        None,
    );

    assert_eq!(document.anchors.len(), 1);
    let anchor = &document.anchors[0];
    assert_eq!(anchor.kind, AnchorKind::Structure);
    assert_eq!(anchor.source.node, "sec-scope");
    assert_eq!(anchor.source.offset_range, [0, 9]);
    assert_eq!(anchor.glyph_range, Some([0, 9]));
    assert_eq!(anchor.page, 1);
    assert_eq!(anchor.box_id, "pg1-body-b0");

    match &document.pages[0].regions[0].items[0] {
        BoxItem::TextBlock(block) => {
            assert_eq!(text_content(block), "1.2 Scope");
        }
        other => panic!("expected a text block, got {other:?}"),
    }
}

#[test]
fn footnote_marker_emits_footnote_region_annotation_anchor_and_note() {
    let footnote = Footnote::new("1", vec!["Footnote body text.".to_string()]).with_id("fn1");
    let marker = FootnoteMarkerFlowable::new(footnote.clone());
    assert!(marker.height(200.0) > 0.0);
    let (boxes, consumed) = marker.emit(0.0, 100.0, 200.0);
    assert!(boxes.is_empty());
    assert_eq!(consumed, marker.height(200.0));

    let flowables = vec![
        text("Body text"),
        Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(footnote)),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);

    assert_eq!(document.pages.len(), 1);
    let page = &document.pages[0];
    assert_eq!(page.regions.len(), 2);
    assert_eq!(page.regions[0].name, "body");
    assert_eq!(page.regions[1].name, "footnote");

    let footnote_region = &page.regions[1];
    assert_eq!(footnote_region.items.len(), 1);
    let block = match &footnote_region.items[0] {
        BoxItem::TextBlock(block) => block,
        other => panic!("expected a footnote text block, got {other:?}"),
    };
    assert_eq!(block.id, "pg1-footnote-b0");
    let content = text_content(block);
    assert!(content.starts_with("1) "));
    assert!(content.contains("Footnote body text."));

    assert!((footnote_region.rect.x - 72.0).abs() < 1e-9);
    assert!(footnote_region.rect.y > 600.0);
    assert!(footnote_region.rect.height > 0.0);

    assert_eq!(document.annotations.len(), 1);
    let annotation = &document.annotations[0];
    assert_eq!(annotation.annotation, "fn1");
    assert_eq!(annotation.kind, "footnote");
    assert_eq!(annotation.anchor, "anchor-fn-1-1");
    assert_eq!(annotation.lane, "annotation");
    assert_eq!(annotation.orientation, Some(Orientation::Upright));
    assert_eq!(annotation.continuation, Some(false));

    let anchor = document
        .anchors
        .iter()
        .find(|anchor| anchor.id.as_deref() == Some("anchor-fn-1-1"))
        .expect("footnote anchor");
    let text_length = "Footnote body text.".chars().count() as u32;
    assert_eq!(anchor.kind, AnchorKind::Annotation);
    assert_eq!(anchor.source.node, "fn1");
    assert_eq!(anchor.source.offset_range, [0, text_length]);
    assert_eq!(anchor.glyph_range, Some([0, text_length]));
    assert_eq!(anchor.page, 1);
    assert_eq!(anchor.box_id, "pg1-footnote-b0");

    let note = document
        .structure
        .children
        .iter()
        .find_map(|child| match child {
            StructChild::Node(node) if node.role == "Note" => Some(node),
            _ => None,
        })
        .expect("Note structure node");
    assert_eq!(note.id, "struct-pg1-footnote-b0");
    assert!(matches!(
        &note.children[0],
        StructChild::BoxRef(reference) if reference.box_id == "pg1-footnote-b0"
    ));

    assert_eq!(document.streams.len(), 3);
    let footnote_stream = &document.streams[1];
    assert_eq!(footnote_stream.id, "stream-footnote");
    assert_eq!(footnote_stream.flow, arrolio::layoutspec::Flow::Footnote);
    assert_eq!(footnote_stream.fragments.len(), 1);
    assert_eq!(footnote_stream.fragments[0].page, 1);
    assert_eq!(footnote_stream.fragments[0].region, "footnote");
    assert_eq!(footnote_stream.fragments[0].item_range, [0, 1]);
    assert_eq!(footnote_stream.fragments[0].break_kind, BreakKind::None);

    let annotation_stream = &document.streams[2];
    assert_eq!(annotation_stream.id, "stream-annotation");
    assert_eq!(
        annotation_stream.flow,
        arrolio::layoutspec::Flow::Annotation
    );
    assert_eq!(annotation_stream.fragments.len(), 1);
    assert_eq!(
        annotation_stream.fragments[0].id.as_deref(),
        Some("frag-annotation-1-1")
    );
    assert_eq!(annotation_stream.fragments[0].page, 1);
    assert_eq!(annotation_stream.fragments[0].region, "footnote");
    assert_eq!(annotation_stream.fragments[0].item_range, [0, 1]);
    assert_eq!(annotation_stream.fragments[0].break_kind, BreakKind::None);
    assert_eq!(annotation_stream.fragments[0].continuation, None);
}

#[test]
fn annotation_stream_fragments_follow_their_anchor_across_pages() {
    let flowables = vec![
        text("Body one"),
        Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(
            Footnote::new("1", vec!["First note.".to_string()]).with_id("fn1"),
        )),
        Flowable::PageBreak(PageBreak::new()),
        text("Body two"),
        Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(
            Footnote::new("2", vec!["Second note.".to_string()]).with_id("fn2"),
        )),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);

    assert_eq!(document.pages.len(), 2);
    assert_eq!(document.annotations.len(), 2);
    for (index, page_number) in [1u32, 2u32].into_iter().enumerate() {
        let annotation = &document.annotations[index];
        assert_eq!(annotation.annotation, format!("fn{}", index + 1));
        let anchor = document
            .anchors
            .iter()
            .find(|anchor| anchor.id.as_deref() == Some(annotation.anchor.as_str()))
            .expect("annotation anchor");
        assert_eq!(anchor.page, page_number);
        assert!(anchor
            .box_id
            .starts_with(&format!("pg{page_number}-footnote-b")));
        let page = document
            .pages
            .iter()
            .find(|page| page.number == page_number)
            .expect("page");
        let region = page
            .regions
            .iter()
            .find(|region| region.name == "footnote")
            .expect("footnote region");
        assert!(region
            .items
            .iter()
            .any(|item| matches!(item, BoxItem::TextBlock(block) if block.id == anchor.box_id)));
    }

    let body_stream = &document.streams[0];
    assert_eq!(body_stream.fragments.len(), 2);
    assert_eq!(body_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(body_stream.fragments[1].break_kind, BreakKind::None);
    assert!(body_stream
        .fragments
        .iter()
        .all(|f| f.continuation.is_none()));

    let footnote_stream = document
        .streams
        .iter()
        .find(|stream| stream.flow == arrolio::layoutspec::Flow::Footnote)
        .expect("footnote stream");
    assert_eq!(footnote_stream.fragments.len(), 2);
    assert_eq!(footnote_stream.fragments[0].page, 1);
    assert_eq!(footnote_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(footnote_stream.fragments[1].page, 2);
    assert_eq!(footnote_stream.fragments[1].break_kind, BreakKind::None);

    let annotation_stream = document
        .streams
        .iter()
        .find(|stream| stream.flow == arrolio::layoutspec::Flow::Annotation)
        .expect("annotation stream");
    assert_eq!(annotation_stream.id, "stream-annotation");
    assert_eq!(annotation_stream.fragments.len(), 2);
    assert_eq!(
        annotation_stream.fragments[0].id.as_deref(),
        Some("frag-annotation-1-1")
    );
    assert_eq!(annotation_stream.fragments[0].page, 1);
    assert_eq!(annotation_stream.fragments[0].region, "footnote");
    assert_eq!(annotation_stream.fragments[0].item_range, [0, 1]);
    assert_eq!(annotation_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(annotation_stream.fragments[0].continuation, None);
    assert_eq!(
        annotation_stream.fragments[1].id.as_deref(),
        Some("frag-annotation-2-1")
    );
    assert_eq!(annotation_stream.fragments[1].page, 2);
    assert_eq!(annotation_stream.fragments[1].region, "footnote");
    assert_eq!(annotation_stream.fragments[1].item_range, [0, 1]);
    assert_eq!(annotation_stream.fragments[1].break_kind, BreakKind::None);
}

#[test]
fn multiple_annotations_on_one_page_get_distinct_region_fragments() {
    let flowables = vec![
        text("Body"),
        Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(
            Footnote::new("1", vec!["First note.".to_string()]).with_id("fn1"),
        )),
        Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(
            Footnote::new("2", vec!["Second note.".to_string()]).with_id("fn2"),
        )),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);

    assert_eq!(document.annotations.len(), 2);
    let annotation_stream = document
        .streams
        .iter()
        .find(|stream| stream.flow == arrolio::layoutspec::Flow::Annotation)
        .expect("annotation stream");
    assert_eq!(annotation_stream.fragments.len(), 2);
    assert_eq!(
        annotation_stream.fragments[0].id.as_deref(),
        Some("frag-annotation-1-1")
    );
    assert_eq!(annotation_stream.fragments[0].page, 1);
    assert_eq!(annotation_stream.fragments[0].region, "footnote");
    assert_eq!(annotation_stream.fragments[0].item_range, [0, 1]);
    // The next fragment continues in the same page region: no break.
    assert_eq!(annotation_stream.fragments[0].break_kind, BreakKind::None);
    assert_eq!(
        annotation_stream.fragments[1].id.as_deref(),
        Some("frag-annotation-1-2")
    );
    assert_eq!(annotation_stream.fragments[1].page, 1);
    assert_eq!(annotation_stream.fragments[1].region, "footnote");
    assert_eq!(annotation_stream.fragments[1].item_range, [1, 2]);
    assert_eq!(annotation_stream.fragments[1].break_kind, BreakKind::None);
}

#[test]
fn footnote_policy_uses_layout_spec_style_and_lane() {
    let spec: LayoutSpec = serde_json::from_value(serde_json::json!({
        "schema": "arrolio.layoutspec",
        "schema_version": "0.1.0",
        "page_masters": {
            "body": { "size": "A4", "margins": 72, "regions": {} }
        },
        "styles": {
            "footnote": { "font": "Times-Roman", "size": 8.0 }
        },
        "annotation_lanes": {
            "footnote": { "lane": "margin", "collision": "stack" }
        }
    }))
    .expect("layout spec parses");

    let resolved = FootnoteMarkerFlowable::footnote_style(Some(&spec));
    assert_eq!(resolved.font_name, "Times-Roman");
    assert_eq!(resolved.font_size, 8.0);
    assert_eq!(FootnoteMarkerFlowable::footnote_style(None).font_size, 9.0);
    assert!((FootnoteMarkerFlowable::margin_bottom(None) - 26.5 * 2.83464567).abs() < 1e-9);

    let footnote = Footnote::from_text("a", "Note body.");
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(
            footnote,
        ))],
        document_info(),
        Some(&spec),
    );
    assert_eq!(document.annotations[0].lane, "margin");
    match &document.pages[0].regions[1].items[0] {
        BoxItem::TextBlock(block) => match &block.lines[0].items[0] {
            Run::TextRun(run) => assert_eq!(run.size, 8.0),
            other => panic!("expected a text run, got {other:?}"),
        },
        other => panic!("expected a footnote text block, got {other:?}"),
    }
}

#[test]
fn layout_text_still_matches_text_only_layout() {
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("Hello", 10.0)], style());
    let via_text = layout_text(
        &master(),
        "body",
        std::slice::from_ref(&flowable),
        document_info(),
    );
    let via_mixed = layout_flowables(
        &master(),
        "body",
        &[Flowable::Text(flowable)],
        document_info(),
        None,
    );
    assert_eq!(via_text, via_mixed);
}
