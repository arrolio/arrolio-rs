use arrolio::common::{Alignment, Direction, WritingMode};
use arrolio::engine::{layout_flowables, Flowable};
use arrolio::flowables::{
    FigureFlowable, GroupFlowable, ImageFlowable, LineBreak, ListFlowable, ListItem, ListKind,
    NoteFlowable, NoteLabelMode, PlacedBox, PositionedBlock, RotatedText, Spacer, TextFlowable,
    TextStyle, TwoColumnBlock, BLOCK_LABEL_GAP,
};
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::psm::{
    BoxItem, DocumentInfo, Orientation, Run, StructChild, TextBlock, TextDirection,
};
use arrolio::textlayout::ParagraphRun;
use std::collections::BTreeMap;

fn master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(arrolio::common::Length::Integer(72)),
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

fn text_flowable(content: &str) -> TextFlowable {
    TextFlowable::new(vec![ParagraphRun::plain(content, 10.0)], style())
}

fn text(content: &str) -> Flowable {
    Flowable::Text(text_flowable(content))
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn body() -> arrolio::common::Rect {
    *master().geometry("body").body().expect("body region")
}

fn page_height() -> f64 {
    master().geometry("body").media_box.height
}

fn body_top() -> f64 {
    page_height() - (body().y + body().height)
}

fn line_height() -> f64 {
    GlyphMeasurer::new("Times-Roman").line_height(10.0, 1.2)
}

fn text_block(item: &BoxItem) -> &TextBlock {
    match item {
        BoxItem::TextBlock(block) => block,
        other => panic!("expected a text block, got {other:?}"),
    }
}

fn text_content(block: &TextBlock) -> String {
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
fn list_emits_markers_body_flowables_and_anchor() {
    let list = ListFlowable::new(vec![
        ListItem::default_marker(vec![text_flowable("First").with_anchor_id("list-first")]),
        ListItem::new("2.", vec![text_flowable("Second")]),
    ])
    .with_style(style());

    let geometry = master().geometry("body");
    let body = *geometry.body().expect("body region");
    assert_eq!(list.default_marker(0), "\u{25A0}");
    assert_eq!(list.body_width(body.width), body.width - 24.0);
    assert!((list.height(body.width) - 2.0 * line_height()).abs() < 1e-9);
    assert!((list.min_keep_height(body.width) - line_height()).abs() < 1e-9);

    let ordered = ListFlowable::ordered(vec![
        ListItem::default_marker(vec![text_flowable("a")]),
        ListItem::default_marker(vec![text_flowable("b")]),
    ]);
    assert_eq!(ordered.kind, ListKind::Ordered);
    assert_eq!(ordered.default_marker(0), "1.");
    assert_eq!(ordered.default_marker(1), "2.");

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::List(list)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 4);

    let marker_x = body.x;
    let body_x = body.x + 18.0 + 6.0;
    let first_marker = text_block(&items[0]);
    assert_eq!(text_content(first_marker), "\u{25A0}");
    assert!((first_marker.rect.x - marker_x).abs() < 1e-9);
    let measurer = GlyphMeasurer::new("Times-Roman");
    let marker_offset = measurer.ascender(10.0) - measurer.ascender(6.0);
    assert!((first_marker.rect.y - (body_top() + marker_offset)).abs() < 1e-9);
    match &first_marker.lines[0].items[0] {
        Run::TextRun(run) => {
            assert!((run.size - 6.0).abs() < 1e-9);
            assert_eq!(run.font, "Times-Roman");
        }
        other => panic!("expected a text run, got {other:?}"),
    }

    let first_body = text_block(&items[1]);
    assert_eq!(text_content(first_body), "First");
    assert!((first_body.rect.x - body_x).abs() < 1e-9);
    assert!((first_body.rect.y - body_top()).abs() < 1e-9);

    let second_marker = text_block(&items[2]);
    assert_eq!(text_content(second_marker), "2.");
    assert!((second_marker.rect.x - marker_x).abs() < 1e-9);
    assert!((second_marker.rect.y - (body_top() + line_height() + marker_offset)).abs() < 1e-9);

    let second_body = text_block(&items[3]);
    assert_eq!(text_content(second_body), "Second");
    assert!((second_body.rect.x - body_x).abs() < 1e-9);

    let anchor = document
        .anchors
        .iter()
        .find(|anchor| anchor.source.node == "list-first")
        .expect("list body anchor");
    assert_eq!(anchor.page, 1);
    assert_eq!(anchor.box_id, "pg1-body-b1");
    assert_eq!(anchor.glyph_range, Some([0, 5]));
}

#[test]
fn list_splits_across_pages_by_whole_items() {
    let item = |label: &str| {
        ListItem::default_marker(vec![Flowable::Spacer(Spacer::new(400.0)), text(label)])
    };
    let list = ListFlowable::new(vec![item("first"), item("second")]).with_style(style());
    let body = *master().geometry("body").body().expect("body region");
    let item_h = 400.0 + line_height();
    assert!((list.height(body.width) - 2.0 * item_h).abs() < 1e-9);
    assert!(item_h <= body.height);
    assert!(2.0 * item_h > body.height);

    let (head, tail) = list.split(body.width, body.height);
    assert_eq!(head.expect("head").items.len(), 1);
    assert_eq!(tail.expect("tail").items.len(), 1);

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::List(list)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    assert_eq!(document.pages[0].regions[0].items.len(), 2);
    assert_eq!(document.pages[1].regions[0].items.len(), 2);
    assert_eq!(
        text_content(text_block(&document.pages[0].regions[0].items[1])),
        "first"
    );
    assert_eq!(
        text_content(text_block(&document.pages[1].regions[0].items[1])),
        "second"
    );
}

#[test]
fn note_hanging_uses_label_marker_and_moves_whole_to_next_page() {
    let note = NoteFlowable::new("Note", vec![text_flowable("Body")], style());
    assert_eq!(note.label_mode, NoteLabelMode::Hanging);
    assert!(note.splittable());
    let body = *master().geometry("body").body().expect("body region");
    let note_h = note.height(body.width);
    assert!((note_h - line_height()).abs() < 1e-9);

    let (head, tail) = note.split(body.width, note_h - 1.0);
    assert!(head.is_none());
    assert!(tail.is_some());
    let (head, tail) = note.split(body.width, note_h + 1.0);
    assert!(head.is_some());
    assert!(tail.is_none());

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Note(note.clone())],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 2);
    let label = text_block(&items[0]);
    assert_eq!(text_content(label), "Note ");
    assert!((label.rect.x - body.x).abs() < 1e-6);
    let body_block = text_block(&items[1]);
    assert_eq!(text_content(body_block), "Body");
    assert!((body_block.rect.x - (body.x + 22.0 + 6.0)).abs() < 1e-6);
    assert!((body_block.rect.y - body_top()).abs() < 1e-6);

    // The note does not fit the page remainder: it moves intact to page 2.
    let spacer = Spacer::new(body.height - note_h / 2.0);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Spacer(spacer), Flowable::Note(note)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    assert!(document.pages[0].regions[0].items.is_empty());
    assert_eq!(document.pages[1].regions[0].items.len(), 2);
    assert_eq!(
        text_content(text_block(&document.pages[1].regions[0].items[0])),
        "Note "
    );
    assert_eq!(
        text_content(text_block(&document.pages[1].regions[0].items[1])),
        "Body"
    );
}

#[test]
fn note_splits_across_pages_at_body_boundary() {
    let note = NoteFlowable::new(
        "Note",
        vec![text_flowable("First body"), text_flowable("Second body")],
        style(),
    );
    let body = *master().geometry("body").body().expect("body region");
    let line_h = line_height();
    let spacer = Spacer::new(body.height - line_h - 0.5);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Spacer(spacer), Flowable::Note(note)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    let first_page = &document.pages[0].regions[0].items;
    assert!(first_page
        .iter()
        .any(|item| matches!(item, BoxItem::TextBlock(block)
            if text_content(block).contains("First body"))));
    assert!(!first_page
        .iter()
        .any(|item| matches!(item, BoxItem::TextBlock(block)
            if text_content(block).contains("Second body"))));
    let second_page = &document.pages[1].regions[0].items;
    assert!(second_page
        .iter()
        .any(|item| matches!(item, BoxItem::TextBlock(block)
            if text_content(block).contains("Second body"))));
}

#[test]
fn text_split_returns_no_head_when_no_line_fits() {
    let flowable = text_flowable("Body");
    let body = *master().geometry("body").body().expect("body region");
    let (head, tail) = flowable.do_split(body.width, line_height() - 0.5);
    assert!(head.is_none());
    assert!(tail.is_some());
}

#[test]
fn list_split_keeps_item_spacing_between_head_and_tail() {
    let list = ListFlowable::new(vec![
        ListItem::default_marker(vec![text_flowable("first")]),
        ListItem::default_marker(vec![text_flowable("second")]),
    ])
    .with_style(style())
    .with_marker_width(0.0)
    .with_body_indent(0.0)
    .with_item_spacing(4.0);
    let body = *master().geometry("body").body().expect("body region");
    let (head, tail) = list.split(body.width, line_height() + 1.0);
    let head = head.expect("head list");
    let tail = tail.expect("tail list");
    assert_eq!(head.items.len(), 1);
    assert_eq!(tail.items.len(), 1);
    assert!((head.space_after() - 4.0).abs() < 1e-9);
    assert_eq!(tail.space_before(), 0.0);
}

#[test]
fn centered_image_flowable_offsets_within_available_width() {
    let mut centered = style();
    centered.align = Alignment::Center;
    let image = ImageFlowable::new("figure.png", 100.0, 50.0)
        .with_display_width(100.0)
        .with_style(centered);
    let body = *master().geometry("body").body().expect("body region");
    let (boxes, consumed) = image.emit(body.x, 700.0, body.width);
    assert!((consumed - 50.0).abs() < 1e-9);
    match &boxes[0] {
        PlacedBox::Image(placed) => {
            assert!((placed.x - (body.x + (body.width - 100.0) / 2.0)).abs() < 1e-9);
        }
        other => panic!("expected image box, got {other:?}"),
    }
}

#[test]
fn note_flowable_margins_are_part_of_flow_height() {
    let mut spaced = style();
    spaced.margin_bottom = 8.0;
    let note = NoteFlowable::new("Note", vec![text_flowable("Body")], spaced);
    let body = *master().geometry("body").body().expect("body region");
    let inner_h = text_flowable("Body").height(body.width - 22.0 - 6.0);
    assert!((note.height(body.width) - (inner_h + 8.0)).abs() < 1e-9);
    let (_, consumed) = note.emit(body.x, 700.0, body.width);
    assert!((consumed - (inner_h + 8.0)).abs() < 1e-9);

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Note(note), text("After")],
        document_info(),
        None,
    );
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 3);
    let body_block = text_block(&items[1]);
    let after = text_block(&items[2]);
    assert!(
        (after.rect.y - (body_block.rect.y + body_block.rect.height + 8.0)).abs() < 1e-9,
        "note margin_bottom must leave an 8pt gap before the next flowable: after y {} body y {} h {}",
        after.rect.y,
        body_block.rect.y,
        body_block.rect.height
    );
}

#[test]
fn note_block_emits_label_line_then_indented_body() {
    let note = NoteFlowable::new("Example", vec![text_flowable("Body")], style())
        .with_label_mode(NoteLabelMode::Block)
        .with_body_indent(35.4);
    assert_eq!(note.label_mode, NoteLabelMode::Block);
    let body = *master().geometry("body").body().expect("body region");
    let label_h = text_flowable("Example:").height(body.width);
    let body_h = text_flowable("Body").height(body.width - 35.4);
    let expected_h = label_h + BLOCK_LABEL_GAP + body_h;
    assert!((note.height(body.width) - expected_h).abs() < 1e-9);

    let (boxes, consumed) = note.emit(body.x, 700.0, body.width);
    assert_eq!(boxes.len(), 2);
    assert!((consumed - expected_h).abs() < 1e-9);

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Note(note)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 2);
    let label = text_block(&items[0]);
    assert_eq!(text_content(label), "Example:");
    assert!((label.rect.x - body.x).abs() < 1e-9);
    assert!((label.rect.y - body_top()).abs() < 1e-9);
    let body_block = text_block(&items[1]);
    assert_eq!(text_content(body_block), "Body");
    assert!((body_block.rect.x - (body.x + 35.4)).abs() < 1e-9);
    assert!((body_block.rect.y - (body_top() + label_h + BLOCK_LABEL_GAP)).abs() < 1e-9);
}

#[test]
fn figure_moves_whole_to_next_page_when_it_does_not_fit() {
    let image = ImageFlowable::new("fig.png", 100.0, 50.0).with_display_width(100.0);
    let caption = text_flowable("Figure caption");
    let figure = FigureFlowable::new(image, caption);
    match figure.image() {
        Flowable::Image(_) => {}
        other => panic!("expected an image part, got {other:?}"),
    }
    match figure.caption() {
        Flowable::Text(_) => {}
        other => panic!("expected a caption part, got {other:?}"),
    }
    let body = *master().geometry("body").body().expect("body region");
    let figure_h = figure.height(body.width);
    assert!((figure_h - (50.0 + line_height())).abs() < 1e-9);

    // Remaining height fits the image but not the caption; keep-together
    // moves the whole figure to the next page.
    let remaining = 55.0;
    assert!(remaining > 50.0);
    assert!(remaining < figure_h);
    let spacer = Spacer::new(body.height - remaining);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Spacer(spacer), Flowable::Figure(figure)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    assert!(document.pages[0].regions[0].items.is_empty());
    let items = &document.pages[1].regions[0].items;
    assert_eq!(items.len(), 2);
    match &items[0] {
        BoxItem::Image(image) => {
            assert!((image.rect.x - body.x).abs() < 1e-9);
            assert!((image.rect.y - body_top()).abs() < 1e-9);
            assert!((image.rect.width - 100.0).abs() < 1e-9);
            assert!((image.rect.height - 50.0).abs() < 1e-9);
        }
        other => panic!("expected an image box, got {other:?}"),
    }
    let caption_block = text_block(&items[1]);
    assert_eq!(text_content(caption_block), "Figure caption");
    assert!((caption_block.rect.x - body.x).abs() < 1e-9);
    assert!((caption_block.rect.y - (body_top() + 50.0)).abs() < 1e-9);
}

#[test]
fn group_splits_at_child_boundaries() {
    let group = GroupFlowable::new(vec![
        Flowable::Spacer(Spacer::new(100.0)),
        Flowable::Spacer(Spacer::new(100.0)),
        Flowable::Spacer(Spacer::new(100.0)),
    ]);
    assert!(group.splittable());
    assert_eq!(group.height(300.0), 300.0);

    let (head, tail) = group.do_split(300.0, 150.0);
    assert_eq!(head.expect("head").parts.len(), 1);
    assert_eq!(tail.expect("tail").parts.len(), 2);

    // With no child fitting the remainder, the whole group moves to a
    // fresh page rather than overflowing.
    let (head, tail) = group.do_split(300.0, 1.0);
    assert!(head.is_none());
    assert_eq!(tail.expect("tail").parts.len(), 3);

    // A group taller than a full page splits at child boundaries.
    let large_style = TextStyle {
        font_size: 60.0,
        ..style()
    };
    let parts: Vec<Flowable> = (0..12)
        .map(|index| {
            Flowable::Text(TextFlowable::new(
                vec![ParagraphRun::plain(format!("P{index}"), 60.0)],
                large_style.clone(),
            ))
        })
        .collect();
    let group = GroupFlowable::new(parts);
    let body = *master().geometry("body").body().expect("body region");
    assert!(group.height(body.width) > body.height);

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Group(group)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    let page1_count = document.pages[0].regions[0].items.len();
    let page2_count = document.pages[1].regions[0].items.len();
    assert!(page1_count > 0 && page2_count > 0);
    assert_eq!(page1_count + page2_count, 12);
}

#[test]
fn rotated_text_emits_rotated_psm_block() {
    let text_w = GlyphMeasurer::new("Times-Roman").width_of_string("Vertical", 10.0);
    let line_h = line_height();
    let rotated = RotatedText::new("Vertical", style()).with_angle(270.0);
    assert_eq!(RotatedText::new("x", style()).angle, 90.0);
    assert!((rotated.height(200.0) - line_h).abs() < 1e-9);

    let (boxes, consumed) = rotated.emit(10.0, 100.0, 200.0);
    assert_eq!(consumed, 0.0);
    assert_eq!(boxes.len(), 1);
    match &boxes[0] {
        PlacedBox::RotatedText(placed) => {
            assert_eq!(placed.text, "Vertical");
            assert_eq!(placed.angle, 270.0);
            assert_eq!(placed.x, 10.0);
            assert!((placed.y - (100.0 - line_h)).abs() < 1e-9);
            assert!((placed.width - text_w).abs() < 1e-9);
            assert!((placed.height - line_h).abs() < 1e-9);
        }
        other => panic!("expected a rotated text box, got {other:?}"),
    }

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::RotatedText(rotated)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let geometry = master().geometry("body");
    let body = *geometry.body().expect("body region");
    let page_height = geometry.media_box.height;
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 1);
    let block = text_block(&items[0]);
    assert_eq!(block.id, "pg1-body-b0");
    assert!((block.rect.x - body.x).abs() < 1e-9);
    assert!((block.rect.y - body_top()).abs() < 1e-9);
    assert!((block.rect.width - text_w).abs() < 1e-9);
    assert!((block.rect.height - line_h).abs() < 1e-9);

    let block_style = block.style.as_ref().expect("rotated text style");
    assert_eq!(
        block_style.extra.get("rotation").and_then(|v| v.as_f64()),
        Some(270.0)
    );
    assert_eq!(block_style.font.as_deref(), Some("Times-Roman"));
    assert_eq!(block_style.align, Some(Alignment::Left));

    assert_eq!(block.lines.len(), 1);
    let line = &block.lines[0];
    assert_eq!(line.align, Some(Alignment::Left));
    let ascender = GlyphMeasurer::new("Times-Roman").ascender(10.0);
    let flow_top = body.y + body.height;
    let placed_y = flow_top - line_h;
    let expected_baseline = page_height - (placed_y + line_h - ascender);
    assert!((line.baseline.x - body.x).abs() < 1e-9);
    assert!((line.baseline.y - expected_baseline).abs() < 1e-9);
    assert!((line.baseline.y - (body_top() + ascender)).abs() < 1e-9);
    assert!((line.size.width - text_w).abs() < 1e-9);
    assert!((line.size.height - line_h).abs() < 1e-9);

    assert_eq!(line.items.len(), 1);
    match &line.items[0] {
        Run::TextRun(run) => {
            assert_eq!(run.orientation, Orientation::Rotated);
            assert_eq!(run.direction, TextDirection::Ltr);
            assert_eq!(run.font, "Times-Roman");
            assert_eq!(run.size, 10.0);
            assert_eq!(run.text.as_deref(), Some("Vertical"));
            let advances = run.advances.as_ref().expect("advances");
            let expected: Vec<f64> = "Vertical"
                .chars()
                .map(|character| GlyphMeasurer::new("Times-Roman").advance_width(character, 10.0))
                .collect();
            assert_eq!(advances.len(), expected.len());
            for (actual, expected) in advances.iter().zip(expected.iter()) {
                assert!((actual - expected).abs() < 1e-9);
            }
        }
        other => panic!("expected a text run, got {other:?}"),
    }
    assert!(document
        .structure
        .children
        .iter()
        .any(|child| matches!(child, StructChild::Node(node) if node.role == "P")));
}

#[test]
fn positioned_block_emits_children_at_absolute_coordinates_and_consumes_zero_flow() {
    let block = PositionedBlock::new(
        vec![text_flowable("Cover"), text_flowable("Second")],
        100.0,
        50.0,
        200.0,
        50.0,
    );
    assert_eq!(block.top, 100.0);
    assert_eq!(block.left, 50.0);
    assert_eq!(block.width, 200.0);
    assert_eq!(block.height_value, 50.0);
    assert_eq!(block.height_value(), 50.0);
    assert_eq!(block.children.len(), 2);
    assert_eq!(block.height(451.0), 0.0);

    let line_h = line_height();
    let (boxes, consumed) = block.emit(0.0, 700.0, 451.0);
    assert_eq!(consumed, 0.0);
    assert_eq!(boxes.len(), 2);
    // Ruby page-top approximation: page_top = y + |y|; block_y = page_top - top - height.
    let page_top = 700.0 + 700.0f64.abs();
    let block_y = page_top - 100.0 - 50.0;
    match &boxes[0] {
        PlacedBox::Text(placed) => {
            assert_eq!(placed.x, 50.0);
            assert!((placed.y - (block_y + 50.0 - line_h)).abs() < 1e-9);
        }
        other => panic!("expected a text box, got {other:?}"),
    }
    match &boxes[1] {
        PlacedBox::Text(placed) => {
            assert_eq!(placed.x, 50.0);
            assert!((placed.y - (block_y + 50.0 - 2.0 * line_h)).abs() < 1e-9);
        }
        other => panic!("expected a text box, got {other:?}"),
    }

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::PositionedBlock(block), text("After")],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let geometry = master().geometry("body");
    let body = *geometry.body().expect("body region");
    let page_height = geometry.media_box.height;
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 3);

    let block_y = page_height - 100.0 - 50.0;
    let first = text_block(&items[0]);
    assert_eq!(text_content(first), "Cover");
    assert!((first.rect.x - (body.x + 50.0)).abs() < 1e-9);
    assert!((first.rect.y - (page_height - (block_y + 50.0))).abs() < 1e-9);

    let second = text_block(&items[1]);
    assert_eq!(text_content(second), "Second");
    assert!((second.rect.x - (body.x + 50.0)).abs() < 1e-9);
    assert!((second.rect.y - (page_height - (block_y + 50.0 - line_h))).abs() < 1e-9);

    // The block consumes zero flow height: the following text starts at the
    // top of the body region.
    let after = text_block(&items[2]);
    assert_eq!(text_content(after), "After");
    assert!((after.rect.x - body.x).abs() < 1e-9);
    assert!((after.rect.y - body_top()).abs() < 1e-9);
}

#[test]
fn positioned_block_records_a_float_stream_fragment() {
    let block = PositionedBlock::new(
        vec![text_flowable("Cover"), text_flowable("Second")],
        100.0,
        50.0,
        200.0,
        50.0,
    );
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::PositionedBlock(block), text("After")],
        document_info(),
        None,
    );

    let float_stream = document
        .streams
        .iter()
        .find(|stream| stream.flow == arrolio::layoutspec::Flow::Float)
        .expect("float stream");
    assert_eq!(float_stream.id, "stream-float");
    assert_eq!(float_stream.fragments.len(), 1);
    assert_eq!(
        float_stream.fragments[0].id.as_deref(),
        Some("frag-float-1-1")
    );
    assert_eq!(float_stream.fragments[0].page, 1);
    assert_eq!(float_stream.fragments[0].region, "body");
    assert_eq!(float_stream.fragments[0].item_range, [0, 2]);
    assert_eq!(
        float_stream.fragments[0].break_kind,
        arrolio::psm::BreakKind::None
    );
    assert_eq!(float_stream.fragments[0].continuation, None);
}

#[test]
fn two_column_block_places_columns_side_by_side() {
    let line_h = line_height();
    let block = TwoColumnBlock::new(
        vec![text_flowable("Left one"), text_flowable("Left two")],
        vec![text_flowable("Right")],
    )
    .with_left_ratio(0.5);
    let body = *master().geometry("body").body().expect("body region");
    let height = block.height(body.width);
    assert!((height - 2.0 * line_h).abs() < 1e-9);

    let (boxes, consumed) = block.emit(body.x, 700.0, body.width);
    assert_eq!(boxes.len(), 3);
    assert!((consumed - height).abs() < 1e-9);

    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::TwoColumnBlock(block)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 3);

    let left_one = text_block(&items[0]);
    let left_two = text_block(&items[1]);
    let right = text_block(&items[2]);
    assert_eq!(text_content(left_one), "Left one");
    assert_eq!(text_content(left_two), "Left two");
    assert_eq!(text_content(right), "Right");

    let left_w = body.width * 0.5;
    assert!((left_one.rect.x - body.x).abs() < 1e-9);
    assert!((left_two.rect.x - body.x).abs() < 1e-9);
    assert!((right.rect.x - (body.x + left_w)).abs() < 1e-9);
    assert!((left_one.rect.y - body_top()).abs() < 1e-9);
    assert!((left_two.rect.y - (body_top() + line_h)).abs() < 1e-9);
    assert!((right.rect.y - body_top()).abs() < 1e-9);

    // Non-default left ratio shifts the right column.
    let ratio_block = TwoColumnBlock::new(vec![text_flowable("L")], vec![text_flowable("R")])
        .with_left_ratio(0.6);
    let (ratio_boxes, _) = ratio_block.emit(body.x, 700.0, body.width);
    assert_eq!(ratio_boxes.len(), 2);
    match &ratio_boxes[1] {
        PlacedBox::Text(placed) => {
            assert!((placed.x - (body.x + body.width * 0.6)).abs() < 1e-9);
        }
        other => panic!("expected a text box, got {other:?}"),
    }
}
