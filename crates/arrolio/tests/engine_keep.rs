use arrolio::common::{Alignment, Direction, Length, WritingMode};
use arrolio::cross_reference::{CrossReferenceRegistry, Entry as CrossReferenceEntry};
use arrolio::engine::{layout_flowables, layout_flowables_with_context, Flowable};
use arrolio::flow_context::{FlowContext, HeadingEntry};
use arrolio::flowables::{
    FigureFlowable, HeadingFlowable, ImageFlowable, LineBreak, ListFlowable, ListItem, PageBreak,
    PlacedBox, Spacer, TextFlowable, TextStyle, TocLineFlowable,
};
use arrolio::fontmetrics::GlyphMeasurer;
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::psm::{BoxItem, DocumentInfo, Run, TextBlock};
use arrolio::textlayout::ParagraphRun;
use arrolio::toc_builder;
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

fn line_height() -> f64 {
    GlyphMeasurer::new("Times-Roman").line_height(10.0, 1.2)
}

fn text_flowable_with(content: &str, style: TextStyle) -> TextFlowable {
    TextFlowable::new(vec![ParagraphRun::plain(content, style.font_size)], style)
}

fn text(content: &str) -> Flowable {
    Flowable::Text(text_flowable_with(content, style()))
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

fn placed_text(block: &arrolio::flowables::PlacedTextBlock) -> String {
    block
        .lines
        .iter()
        .flat_map(|line| line.placed_runs.iter())
        .map(|placed| placed.run.text.as_str())
        .collect()
}

#[test]
fn flowable_keep_rules_and_min_keep_height() {
    let line_h = line_height();
    let marked_style = TextStyle {
        margin_top: 5.0,
        widows: 2,
        keep_together: true,
        keep_with_next: true,
        page_break_before: true,
        page_break_after: true,
        page: None,
        running: None,
        ..style()
    };
    let text_flowable = Flowable::Text(text_flowable_with("one two three", marked_style));
    assert!(text_flowable.keep_together());
    assert!(text_flowable.keep_with_next());
    assert!(text_flowable.page_break_before());
    assert!(text_flowable.page_break_after());
    assert!((text_flowable.min_keep_height(200.0) - (5.0 + 2.0 * line_h)).abs() < 1e-9);

    let break_flowable = Flowable::PageBreak(PageBreak::new());
    assert!(break_flowable.page_break_after());
    assert!(!break_flowable.page_break_before());
    assert!(!break_flowable.keep_together());
    assert!(!break_flowable.keep_with_next());
    assert!(!break_flowable.splittable());

    let heading_style = TextStyle {
        margin_top: 2.0,
        ..style()
    };
    let heading = Flowable::Heading(HeadingFlowable::new("Scope", heading_style));
    assert!((heading.min_keep_height(200.0) - (2.0 + line_h)).abs() < 1e-9);
    assert!(!heading.keep_together());
    assert!(!heading.keep_with_next());

    let list = ListFlowable::new(vec![ListItem::new(
        "1.",
        vec![text_flowable_with("First", style())],
    )])
    .with_style(style());
    let list_flowable = Flowable::List(list.clone());
    assert!(
        (list_flowable.min_keep_height(body().width) - list.min_keep_height(body().width)).abs()
            < 1e-9
    );

    let toc = Flowable::TocLine(TocLineFlowable::new("Entry", 1, style()));
    assert!((toc.min_keep_height(body().width) - toc.height(body().width)).abs() < 1e-9);
    assert!(!toc.splittable());
    assert!(!toc.keep_together());
    assert!(!toc.keep_with_next());
    assert!(!toc.page_break_before());
    assert!(!toc.page_break_after());

    let image = Flowable::Image(ImageFlowable::new("a.png", 100.0, 50.0));
    assert!(!image.page_break_before());
    assert!(!image.page_break_after());
    assert!(!image.keep_together());
    assert!(!image.keep_with_next());
    assert!((image.min_keep_height(100.0) - image.height(100.0)).abs() < 1e-9);

    let spacer = Flowable::Spacer(Spacer::new(12.0));
    assert_eq!(spacer.min_keep_height(100.0), 12.0);
}

#[test]
fn keep_with_next_chain_moves_heading_and_figure_to_next_page() {
    let heading_style = TextStyle {
        keep_with_next: true,
        ..style()
    };
    let heading = HeadingFlowable::new("Introduction", heading_style)
        .with_level(1)
        .with_number("1")
        .with_id("sec-intro");
    let image = ImageFlowable::new("fig.png", 100.0, 50.0).with_display_width(100.0);
    let caption = text_flowable_with("Figure caption", style());
    let figure = FigureFlowable::new(image, caption);
    let remaining = 30.0;
    let spacer = Spacer::new(body().height - remaining);
    let flowables = vec![
        Flowable::Spacer(spacer),
        Flowable::Heading(heading),
        Flowable::Figure(figure),
    ];
    let mut context = FlowContext::new();
    let document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        None,
        &mut context,
    );

    assert_eq!(document.pages.len(), 2);
    assert!(document.pages[0].regions[0].items.is_empty());
    let items = &document.pages[1].regions[0].items;
    assert_eq!(items.len(), 3);
    match &items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "1 Introduction"),
        other => panic!("expected a heading text block, got {other:?}"),
    }
    assert!(matches!(items[1], BoxItem::Image(_)));
    match &items[2] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Figure caption"),
        other => panic!("expected a caption text block, got {other:?}"),
    }

    assert_eq!(context.heading_entries.len(), 1);
    let entry = &context.heading_entries[0];
    assert_eq!(entry.number.as_deref(), Some("1"));
    assert_eq!(entry.title, "Introduction");
    assert_eq!(entry.level, 1);
    assert_eq!(entry.page_number, 2);
    assert_eq!(entry.id.as_deref(), Some("sec-intro"));
    assert_eq!(context.total_pages(), Some(2));
    assert_eq!(context.page_number, 2);
}

#[test]
fn keep_with_next_chain_follows_consecutive_keep_and_stops_at_next_block() {
    let keep_style = TextStyle {
        keep_with_next: true,
        ..style()
    };
    let line_h = line_height();
    let remaining = 2.5 * line_h;
    let spacer = Spacer::new(body().height - remaining);

    // Two consecutive keep-with-next headings plus a paragraph whose
    // min_keep_height overflows the remainder: the whole chain moves.
    let flowables = vec![
        Flowable::Spacer(spacer.clone()),
        Flowable::Heading(HeadingFlowable::new("One", keep_style.clone())),
        Flowable::Heading(HeadingFlowable::new("Two", keep_style.clone())),
        text("Body"),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);
    assert_eq!(document.pages.len(), 2);
    assert!(document.pages[0].regions[0].items.is_empty());
    assert_eq!(document.pages[1].regions[0].items.len(), 3);

    // The chain stops at the first non-keep-with-next flowable: a later
    // oversized flowable does not pull the kept pair forward.
    let flowables = vec![
        Flowable::Spacer(spacer),
        Flowable::Heading(HeadingFlowable::new("Lead", keep_style)),
        text("Body"),
        Flowable::Spacer(Spacer::new(300.0)),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);
    assert_eq!(document.pages.len(), 2);
    let page1 = &document.pages[0].regions[0].items;
    assert_eq!(page1.len(), 2);
    match &page1[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Lead"),
        other => panic!("expected a heading text block, got {other:?}"),
    }
    match &page1[1] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Body"),
        other => panic!("expected a body text block, got {other:?}"),
    }
}

#[test]
fn keep_with_next_stays_when_the_chain_fits() {
    let keep_style = TextStyle {
        keep_with_next: true,
        ..style()
    };
    let flowables = vec![
        Flowable::Heading(HeadingFlowable::new("Intro", keep_style)),
        text("Following paragraph"),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);
    assert_eq!(document.pages.len(), 1);
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 2);
    match &items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Intro"),
        other => panic!("expected a heading text block, got {other:?}"),
    }
    match &items[1] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Following paragraph"),
        other => panic!("expected a body text block, got {other:?}"),
    }
}

#[test]
fn page_break_before_opens_a_new_page() {
    let break_style = TextStyle {
        page_break_before: true,
        ..style()
    };
    let flowables = vec![
        text("A"),
        Flowable::Text(text_flowable_with("B", break_style.clone())),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);
    assert_eq!(document.pages.len(), 2);
    assert_eq!(document.pages[0].regions[0].items.len(), 1);
    match &document.pages[0].regions[0].items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "A"),
        other => panic!("expected a text block, got {other:?}"),
    }
    assert_eq!(document.pages[1].regions[0].items.len(), 1);
    match &document.pages[1].regions[0].items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "B"),
        other => panic!("expected a text block, got {other:?}"),
    }

    // A page break before the first flowable does not create a blank page.
    let flowables = vec![Flowable::Text(text_flowable_with("Only", break_style))];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);
    assert_eq!(document.pages.len(), 1);
    assert_eq!(document.pages[0].regions[0].items.len(), 1);
}

#[test]
fn heading_entries_are_recorded_in_flow_context() {
    let heading1 = HeadingFlowable::new("Scope", style())
        .with_level(1)
        .with_number("1")
        .with_id("sec-scope");
    let heading2 = HeadingFlowable::new("Terms", style()).with_level(2);
    let flowables = vec![
        Flowable::Heading(heading1),
        Flowable::PageBreak(PageBreak::new()),
        Flowable::Heading(heading2),
    ];
    let mut context = FlowContext::new();
    let document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        None,
        &mut context,
    );

    assert_eq!(document.pages.len(), 2);
    assert_eq!(context.heading_entries.len(), 2);
    let first = &context.heading_entries[0];
    assert_eq!(first.number.as_deref(), Some("1"));
    assert_eq!(first.title, "Scope");
    assert_eq!(first.level, 1);
    assert_eq!(first.page_number, 1);
    assert_eq!(first.id.as_deref(), Some("sec-scope"));

    let second = &context.heading_entries[1];
    assert_eq!(second.number, None);
    assert_eq!(second.title, "Terms");
    assert_eq!(second.level, 2);
    assert_eq!(second.page_number, 2);
    assert_eq!(second.id, None);

    assert_eq!(context.total_pages(), Some(2));
    assert_eq!(context.page_number, 2);
}

#[test]
fn flow_context_tracks_citations_and_headings() {
    let mut context = FlowContext::new();
    assert_eq!(context.page_number, 1);
    assert_eq!(context.total_pages(), None);
    assert_eq!(context.citation_for("sec-1"), None);

    context.record_citation("sec-1", 5);
    context.record_citation("sec-1", 9);
    assert_eq!(context.citation_for("sec-1"), Some(5));
    assert_eq!(context.citation_for("missing"), None);

    context.page_count = Some(12);
    assert_eq!(context.total_pages(), Some(12));

    let entry = HeadingEntry::new("Intro", 1, 2)
        .with_number("1")
        .with_id("sec-intro");
    assert_eq!(entry.number.as_deref(), Some("1"));
    assert_eq!(entry.id.as_deref(), Some("sec-intro"));
    context.record_heading(entry);
    assert_eq!(context.heading_entries.len(), 1);
    assert_eq!(context.heading_entries[0].title, "Intro");
    assert_eq!(context.heading_entries[0].page_number, 2);
}

#[test]
fn cross_reference_registry_records_and_resolves() {
    let mut registry = CrossReferenceRegistry::new();
    assert!(registry.is_empty());
    assert_eq!(registry.len(), 0);
    assert_eq!(registry.page_number_for("missing"), None);
    assert_eq!(registry.entry_for("missing"), None);

    registry.record(CrossReferenceEntry {
        id: Some("sec-1".to_string()),
        number: Some("1".to_string()),
        title: "Intro".to_string(),
        level: 1,
        page_number: 5,
    });
    registry.record(CrossReferenceEntry {
        id: None,
        number: Some("2".to_string()),
        title: "Scope".to_string(),
        level: 1,
        page_number: 6,
    });
    registry.record(CrossReferenceEntry {
        id: Some("sec-2-1".to_string()),
        number: Some("2.1".to_string()),
        title: "Sub".to_string(),
        level: 2,
        page_number: 6,
    });
    registry.record(CrossReferenceEntry {
        id: Some("sec-3".to_string()),
        number: Some("3".to_string()),
        title: "Terms".to_string(),
        level: 1,
        page_number: 9,
    });

    assert_eq!(registry.len(), 4);
    assert!(!registry.is_empty());
    assert_eq!(registry.page_number_for("sec-3"), Some(9));
    assert_eq!(registry.page_number_for("nonexistent"), None);
    let entry = registry.entry_for("sec-2-1").expect("recorded entry");
    assert_eq!(entry.title, "Sub");
    assert_eq!(entry.level, 2);
    assert_eq!(entry.page_number, 6);

    let all = registry.toc_entries(None);
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].title, "Intro");
    let filtered = registry.toc_entries(Some(1));
    assert_eq!(filtered.len(), 3);
    assert!(filtered.iter().all(|entry| entry.level <= 1));
    assert_eq!(registry.entries().len(), 4);
}

#[test]
fn toc_line_emits_title_page_number_and_dot_leader() {
    let toc_style = TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 11.0,
        ..style()
    };
    let measurer = GlyphMeasurer::new("Times-Roman");
    let line_height = measurer.line_height(11.0, 1.2);
    let line = TocLineFlowable::new("Foreword", 4, toc_style.clone());
    assert_eq!(line.title, "Foreword");
    assert_eq!(line.page_number, 4);
    assert_eq!(line.level, 1);
    assert!((line.height(451.0) - line_height).abs() < 1e-9);

    let width = 451.0;
    let (boxes, consumed) = line.emit(0.0, 700.0, width);
    assert!((consumed - line_height).abs() < 1e-9);
    assert_eq!(boxes.len(), 3);

    let title_w = measurer.width_of_string("Foreword", 11.0);
    let page_w = measurer.width_of_string("4", 11.0);
    let page_x = width - page_w;
    let leader_w = page_x - (title_w + TocLineFlowable::LEADER_GAP);
    let dot_w = measurer.width_of_string(".", 11.0);
    let dot_count = (leader_w / dot_w).floor() as usize;
    assert!(dot_count > 0);

    let PlacedBox::Text(title_box) = &boxes[0] else {
        panic!("expected a title text box");
    };
    assert_eq!(placed_text(title_box), "Foreword");
    assert!((title_box.x - 0.0).abs() < 1e-9);
    assert!((title_box.width - title_w).abs() < 1e-9);

    let PlacedBox::Text(number_box) = &boxes[1] else {
        panic!("expected a page-number text box");
    };
    assert_eq!(placed_text(number_box), "4");
    assert!((number_box.x - page_x).abs() < 1e-9);
    assert!((number_box.x + number_box.width - width).abs() < 1e-9);

    let PlacedBox::Text(leader_box) = &boxes[2] else {
        panic!("expected a leader text box");
    };
    assert_eq!(placed_text(leader_box), ".".repeat(dot_count));
    assert!((leader_box.x - (title_w + TocLineFlowable::LEADER_GAP)).abs() < 1e-9);
    assert!((leader_box.width - leader_w).abs() < 1e-9);

    // margin_left indents the title and the right edge of the line.
    let indented = TocLineFlowable::new(
        "Nested",
        10,
        TextStyle {
            margin_left: 12.0,
            ..toc_style.clone()
        },
    )
    .with_level(2);
    assert_eq!(indented.level, 2);
    let (boxes, _) = indented.emit(0.0, 700.0, 451.0);
    assert_eq!(boxes.len(), 3);
    let PlacedBox::Text(title_box) = &boxes[0] else {
        panic!("expected a title text box");
    };
    assert_eq!(placed_text(title_box), "Nested");
    assert!((title_box.x - 12.0).abs() < 1e-9);
    let PlacedBox::Text(number_box) = &boxes[1] else {
        panic!("expected a page-number text box");
    };
    assert!((number_box.x + number_box.width - 451.0).abs() < 1e-9);

    // A long title leaves no room for a leader: title + page number only.
    let long = TocLineFlowable::new(
        "A very long section title that takes up most of the line width",
        99,
        toc_style,
    );
    let (boxes, _) = long.emit(0.0, 700.0, 200.0);
    assert_eq!(boxes.len(), 2);
}

#[test]
fn toc_line_emits_label_in_its_own_column() {
    let toc_style = TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 11.0,
        ..style()
    };
    let measurer = GlyphMeasurer::new("Times-Roman");
    let line = TocLineFlowable::new("Introduction", 5, toc_style.clone())
        .with_label("1")
        .with_label_column(34.0);
    let (boxes, _) = line.emit(0.0, 700.0, 451.0);
    assert_eq!(boxes.len(), 4);
    let PlacedBox::Text(label_box) = &boxes[0] else {
        panic!("expected a label text box");
    };
    assert_eq!(placed_text(label_box), "1");
    assert!((label_box.x - 0.0).abs() < 1e-9);
    let PlacedBox::Text(title_box) = &boxes[1] else {
        panic!("expected a title text box");
    };
    assert_eq!(placed_text(title_box), "Introduction");
    assert!((title_box.x - 34.0).abs() < 1e-9);

    let fallback = TocLineFlowable::new("Introduction", 5, toc_style).with_label("1");
    let (boxes, _) = fallback.emit(0.0, 700.0, 451.0);
    let PlacedBox::Text(label_box) = &boxes[0] else {
        panic!("expected a label text box");
    };
    let PlacedBox::Text(title_box) = &boxes[1] else {
        panic!("expected a title text box");
    };
    let expected = label_box.width + TocLineFlowable::LEADER_GAP;
    assert!((title_box.x - expected).abs() < 1e-9);
    assert!(measurer.width_of_string("Introduction", 11.0) > 0.0);
}

#[test]
fn engine_emits_toc_line_as_text_blocks() {
    let toc_style = TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 11.0,
        ..style()
    };
    let line = TocLineFlowable::new("Foreword", 4, toc_style).with_level(1);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::TocLine(line)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 3);
    let texts: Vec<String> = items
        .iter()
        .map(|item| match item {
            BoxItem::TextBlock(block) => text_content(block),
            other => panic!("expected a text block, got {other:?}"),
        })
        .collect();
    assert_eq!(texts[0], "Foreword");
    assert_eq!(texts[1], "4");
    assert!(!texts[2].is_empty());
    assert!(texts[2].chars().all(|character| character == '.'));
    match &items[0] {
        BoxItem::TextBlock(block) => assert_eq!(block.id, "pg1-body-b0"),
        _ => unreachable!(),
    }
    match &items[2] {
        BoxItem::TextBlock(block) => assert_eq!(block.id, "pg1-body-b2"),
        _ => unreachable!(),
    }
}

#[test]
fn toc_builder_selects_entry_and_sub_styles() {
    let empty: BTreeMap<String, String> = BTreeMap::new();
    assert_eq!(toc_builder::style_id_for(1, &empty), "toc_entry");
    assert_eq!(toc_builder::style_id_for(2, &empty), "toc_entry_sub");
    assert_eq!(toc_builder::style_id_for(3, &empty), "toc_entry_sub");

    let mut overrides = BTreeMap::new();
    overrides.insert("entry".to_string(), "custom".to_string());
    overrides.insert("sub".to_string(), "custom_sub".to_string());
    assert_eq!(toc_builder::style_id_for(1, &overrides), "custom");
    assert_eq!(toc_builder::style_id_for(2, &overrides), "custom_sub");

    let entries = vec![
        HeadingEntry::new("Terminology", 1, 7).with_number("3"),
        HeadingEntry::new("Foreword", 1, 4),
        HeadingEntry::new("Nested", 2, 9).with_number("5.1"),
    ];
    let mut resolved = BTreeMap::new();
    resolved.insert(
        "toc_entry".to_string(),
        TextStyle {
            font_size: 11.0,
            ..style()
        },
    );
    resolved.insert(
        "toc_entry_sub".to_string(),
        TextStyle {
            font_size: 9.0,
            ..style()
        },
    );
    let lines = toc_builder::build_flowables(&entries, &empty, |style_id| {
        resolved.get(style_id).cloned().unwrap_or_default()
    });
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].title, "Terminology");
    assert_eq!(lines[0].label.as_deref(), Some("3"));
    assert_eq!(lines[0].page_number, 7);
    assert_eq!(lines[0].level, 1);
    assert_eq!(lines[0].style.font_size, 11.0);
    assert_eq!(lines[1].title, "Foreword");
    assert_eq!(lines[1].label, None);
    assert_eq!(lines[1].page_number, 4);
    assert_eq!(lines[2].title, "Nested");
    assert_eq!(lines[2].label.as_deref(), Some("5.1"));
    assert_eq!(lines[2].page_number, 9);
    assert_eq!(lines[2].level, 2);
    assert_eq!(lines[2].style.font_size, 9.0);

    let custom_lines = toc_builder::build_flowables(&entries, &overrides, |style_id| TextStyle {
        font_size: if style_id == "custom_sub" { 8.0 } else { 10.0 },
        ..style()
    });
    assert_eq!(custom_lines[0].style.font_size, 10.0);
    assert_eq!(custom_lines[2].style.font_size, 8.0);
}

#[test]
fn engine_lays_out_heading_and_following_flowable_with_context() {
    let heading = HeadingFlowable::new("Introduction", style())
        .with_level(1)
        .with_number("1")
        .with_id("sec-intro");
    let flowables = vec![Flowable::Heading(heading), text("Body paragraph")];
    let mut context = FlowContext::new();
    let document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        None,
        &mut context,
    );

    assert_eq!(document.pages.len(), 1);
    let items = &document.pages[0].regions[0].items;
    assert_eq!(items.len(), 2);
    match &items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "1 Introduction"),
        other => panic!("expected a heading text block, got {other:?}"),
    }
    match &items[1] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Body paragraph"),
        other => panic!("expected a body text block, got {other:?}"),
    }
    let anchor = document
        .anchors
        .iter()
        .find(|anchor| anchor.source.node == "sec-intro")
        .expect("heading anchor");
    assert_eq!(anchor.page, 1);
    assert_eq!(context.heading_entries.len(), 1);
    assert_eq!(context.heading_entries[0].title, "Introduction");
    assert_eq!(context.heading_entries[0].number.as_deref(), Some("1"));
    assert_eq!(context.heading_entries[0].page_number, 1);
    assert_eq!(context.heading_entries[0].id.as_deref(), Some("sec-intro"));
}
