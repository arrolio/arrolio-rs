use arrolio::common::{Alignment, Direction, Length, LengthUnit, Rect, WritingMode};
use arrolio::engine::{layout_flowables, layout_flowables_with_context, Flowable};
use arrolio::flow_context::FlowContext;
use arrolio::flowables::{LineBreak, PageBreak, PageSequenceStart, TextFlowable, TextStyle};
use arrolio::layoutspec::{Flow, Margins, PageMaster, PageSize, PageSizeName, RegionSpec};
use arrolio::psm::{BoxItem, BreakKind, DocumentInfo, Page, Region, Run, Stream, TextBlock};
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

fn region_spec(name: &str, extent_mm: f64) -> RegionSpec {
    RegionSpec {
        name: name.to_string(),
        side: None,
        extent: Some(Length::WithUnit {
            value: extent_mm,
            unit: LengthUnit::Mm,
        }),
        margin: None,
        alignment: None,
    }
}

fn master_with_regions() -> PageMaster {
    let mut regions = BTreeMap::new();
    regions.insert("before".to_string(), region_spec("before", 18.0));
    regions.insert("after".to_string(), region_spec("after", 18.0));
    PageMaster {
        regions,
        ..master()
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

fn region<'a>(page: &'a Page, name: &str) -> Option<&'a Region> {
    page.regions.iter().find(|region| region.name == name)
}

fn stream<'a>(streams: &'a [Stream], flow: &Flow) -> Option<&'a Stream> {
    streams.iter().find(|stream| &stream.flow == flow)
}

fn canonical(rect: &Rect, page_height: f64) -> Rect {
    Rect {
        x: rect.x,
        y: page_height - (rect.y + rect.height),
        width: rect.width,
        height: rect.height,
    }
}

fn assert_rect_close(actual: &Rect, expected: &Rect) {
    assert!(
        (actual.x - expected.x).abs() < 1e-6,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.y - expected.y).abs() < 1e-6,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.width - expected.width).abs() < 1e-6,
        "{actual:?} != {expected:?}"
    );
    assert!(
        (actual.height - expected.height).abs() < 1e-6,
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn page_sequence_start_flowable_defaults_and_zero_height() {
    let sequence = PageSequenceStart::new("main");
    assert_eq!(sequence.role, "main");
    assert_eq!(sequence.header_template, None);
    assert_eq!(sequence.footer_template, None);
    assert_eq!(sequence.header_align, None);
    assert_eq!(sequence.footer_align, Alignment::Center);
    assert_eq!(sequence.initial_page_number, None);
    assert_eq!(sequence.title_template, None);

    assert_eq!(sequence.height(100.0), 0.0);
    let (boxes, consumed) = sequence.emit(0.0, 100.0, 100.0);
    assert!(boxes.is_empty());
    assert_eq!(consumed, 0.0);
    assert!(!sequence.splittable());
    assert!(!sequence.page_break_after());

    let configured = PageSequenceStart::new("preface")
        .with_header_template("H %d")
        .with_footer_template("F %d")
        .with_header_align(Alignment::Center)
        .with_footer_align(Alignment::Right)
        .with_initial_page_number(5)
        .with_title_template("Part 1");
    assert_eq!(configured.header_template.as_deref(), Some("H %d"));
    assert_eq!(configured.footer_template.as_deref(), Some("F %d"));
    assert_eq!(configured.header_align, Some(Alignment::Center));
    assert_eq!(configured.footer_align, Alignment::Right);
    assert_eq!(configured.initial_page_number, Some(5));
    assert_eq!(configured.title_template.as_deref(), Some("Part 1"));

    let flowable = Flowable::from(configured);
    assert_eq!(flowable.height(100.0), 0.0);
    assert!(!flowable.page_break_before());
    assert!(!flowable.page_break_after());
    assert!(!flowable.splittable());
    assert!(!flowable.keep_together());
    assert!(!flowable.keep_with_next());
}

#[test]
fn page_sequence_switches_role_and_opens_page_when_content_present() {
    let flowables = vec![
        text("Cover"),
        Flowable::from(PageSequenceStart::new("main")),
        text("Body"),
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
    assert_eq!(document.pages[0].number, 1);
    assert_eq!(document.pages[1].number, 2);
    assert_eq!(context.pages.len(), 2);
    assert_eq!(context.pages[0].role, "body");
    assert_eq!(context.pages[1].role, "main");

    match &document.pages[0].regions[0].items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Cover"),
        other => panic!("expected a text block, got {other:?}"),
    }
    match &document.pages[1].regions[0].items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Body"),
        other => panic!("expected a text block, got {other:?}"),
    }

    // A sequence starting on a fresh, empty page does not create a blank page.
    let flowables = vec![
        Flowable::from(PageSequenceStart::new("cover")),
        text("Title"),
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
    assert_eq!(document.pages.len(), 1);
    assert_eq!(context.pages[0].role, "cover");
    assert_eq!(document.pages[0].regions[0].items.len(), 1);

    // initial_page_number sets the first page number of the sequence
    // (XSL-FO semantics; required by the FOP Japanese page-number fixture).
    let sequence = PageSequenceStart::new("main").with_initial_page_number(7);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::from(sequence), text("A")],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    assert_eq!(document.pages[0].number, 7);
}

#[test]
fn header_and_footer_templates_substitute_page_numbers() {
    let sequence = PageSequenceStart::new("main")
        .with_header_template("Doc %d")
        .with_footer_template("Page %d of %d");
    let flowables = vec![
        Flowable::from(sequence),
        text("A"),
        Flowable::PageBreak(PageBreak::new()),
        text("B"),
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
    assert_eq!(context.pages[0].header_text.as_deref(), Some("Doc 1"));
    assert_eq!(context.pages[0].footer_text.as_deref(), Some("Page 1 of 1"));
    assert_eq!(context.pages[1].header_text.as_deref(), Some("Doc 2"));
    assert_eq!(context.pages[1].footer_text.as_deref(), Some("Page 2 of 2"));

    // The formatted text is also what lands in the PSM header/footer boxes.
    let header = region(&document.pages[1], "before").expect("header region");
    match &header.items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Doc 2"),
        other => panic!("expected a header text block, got {other:?}"),
    }
    let footer = region(&document.pages[1], "after").expect("footer region");
    match &footer.items[0] {
        BoxItem::TextBlock(block) => assert_eq!(text_content(block), "Page 2 of 2"),
        other => panic!("expected a footer text block, got {other:?}"),
    }
}

#[test]
fn header_alignment_parity_and_explicit_override() {
    // No explicit header_align: odd pages right, even pages left.
    let sequence = PageSequenceStart::new("main").with_header_template("H %d");
    let flowables = vec![
        Flowable::from(sequence),
        text("A"),
        Flowable::PageBreak(PageBreak::new()),
        text("B"),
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
    assert_eq!(context.pages[0].header_align, Alignment::Right);
    assert_eq!(context.pages[1].header_align, Alignment::Left);
    assert_eq!(context.pages[0].footer_align, Alignment::Center);
    assert_eq!(context.pages[1].footer_align, Alignment::Center);
    match &region(&document.pages[0], "before")
        .expect("page 1 header")
        .items[0]
    {
        BoxItem::TextBlock(block) => assert_eq!(block.lines[0].align, Some(Alignment::Right)),
        other => panic!("expected a header text block, got {other:?}"),
    }
    match &region(&document.pages[1], "before")
        .expect("page 2 header")
        .items[0]
    {
        BoxItem::TextBlock(block) => assert_eq!(block.lines[0].align, Some(Alignment::Left)),
        other => panic!("expected a header text block, got {other:?}"),
    }

    // Explicit alignments override the parity rule on every page.
    let sequence = PageSequenceStart::new("main")
        .with_header_template("H %d")
        .with_footer_template("F %d")
        .with_header_align(Alignment::Center)
        .with_footer_align(Alignment::Right);
    let flowables = vec![
        Flowable::from(sequence),
        text("A"),
        Flowable::PageBreak(PageBreak::new()),
        text("B"),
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
    for page in &context.pages {
        assert_eq!(page.header_align, Alignment::Center);
        assert_eq!(page.footer_align, Alignment::Right);
    }
    match &region(&document.pages[1], "after").expect("footer").items[0] {
        BoxItem::TextBlock(block) => assert_eq!(block.lines[0].align, Some(Alignment::Right)),
        other => panic!("expected a footer text block, got {other:?}"),
    }
}

#[test]
fn psm_emits_before_after_regions_and_running_streams() {
    let page_master = master_with_regions();
    let geometry = page_master.geometry("body");
    let page_height = geometry.media_box.height;
    let before_canonical = canonical(geometry.region("before").expect("before rect"), page_height);
    let after_canonical = canonical(geometry.region("after").expect("after rect"), page_height);

    let sequence = PageSequenceStart::new("main")
        .with_header_template("Header %d")
        .with_footer_template("Footer %d");
    let flowables = vec![
        Flowable::from(sequence),
        text("A"),
        Flowable::PageBreak(PageBreak::new()),
        text("B"),
    ];
    let document = layout_flowables(&page_master, "body", &flowables, document_info(), None);

    assert_eq!(document.pages.len(), 2);
    for (index, page) in document.pages.iter().enumerate() {
        let number = page.number;
        let header = region(page, "before").expect("before region");
        assert_rect_close(&header.rect, &before_canonical);
        assert_eq!(header.items.len(), 1);
        match &header.items[0] {
            BoxItem::TextBlock(block) => {
                assert_eq!(block.id, format!("pg{number}-header-b0"));
                assert_eq!(text_content(block), format!("Header {number}"));
                assert!((block.rect.x - before_canonical.x).abs() < 1e-6);
                assert!((block.rect.y - before_canonical.y).abs() < 1e-6);
            }
            other => panic!("expected a header text block, got {other:?}"),
        }

        let footer = region(page, "after").expect("after region");
        assert_rect_close(&footer.rect, &after_canonical);
        assert_eq!(footer.items.len(), 1);
        match &footer.items[0] {
            BoxItem::TextBlock(block) => {
                assert_eq!(block.id, format!("pg{number}-footer-b0"));
                assert_eq!(text_content(block), format!("Footer {number}"));
                let block_bottom = block.rect.y + block.rect.height;
                let region_bottom = after_canonical.y + after_canonical.height;
                assert!((block_bottom - region_bottom).abs() < 1e-6);
            }
            other => panic!("expected a footer text block, got {other:?}"),
        }
        // Body region stays first and unchanged.
        assert_eq!(page.regions[0].name, "body");
        let _ = index;
    }

    // Body stream unchanged, plus running header/footer streams.
    let body_stream = stream(&document.streams, &Flow::Body).expect("body stream");
    assert_eq!(body_stream.id, "stream-body");
    assert_eq!(body_stream.fragments.len(), 2);
    assert!(body_stream.fragments.iter().all(|f| f.region == "body"));

    let header_stream =
        stream(&document.streams, &Flow::Running("header".to_string())).expect("header stream");
    assert_eq!(header_stream.id, "stream-header");
    assert_eq!(header_stream.fragments.len(), 2);
    assert_eq!(header_stream.fragments[0].page, 1);
    assert_eq!(header_stream.fragments[0].region, "before");
    assert_eq!(header_stream.fragments[0].item_range, [0, 1]);
    assert_eq!(header_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(header_stream.fragments[1].page, 2);
    assert_eq!(header_stream.fragments[1].region, "before");
    assert_eq!(header_stream.fragments[1].break_kind, BreakKind::None);

    let footer_stream =
        stream(&document.streams, &Flow::Running("footer".to_string())).expect("footer stream");
    assert_eq!(footer_stream.id, "stream-footer");
    assert_eq!(footer_stream.fragments.len(), 2);
    assert_eq!(footer_stream.fragments[0].region, "after");
    assert_eq!(footer_stream.fragments[0].break_kind, BreakKind::Page);
    assert_eq!(footer_stream.fragments[1].region, "after");
    assert_eq!(footer_stream.fragments[1].break_kind, BreakKind::None);
}

#[test]
fn header_footer_regions_fall_back_to_page_margins() {
    // The plain master declares no before/after extents: the regions fall
    // back to the top and bottom margin bands.
    let page_master = master();
    let geometry = page_master.geometry("body");
    let page_height = geometry.media_box.height;
    let page_width = geometry.media_box.width;
    let inner_width = page_width - 72.0 - 72.0;

    let sequence = PageSequenceStart::new("main")
        .with_header_template("H")
        .with_footer_template("F");
    let document = layout_flowables(
        &page_master,
        "body",
        &[Flowable::from(sequence), text("A")],
        document_info(),
        None,
    );

    let header = region(&document.pages[0], "before").expect("before region");
    assert_rect_close(
        &header.rect,
        &Rect {
            x: 72.0,
            y: 0.0,
            width: inner_width,
            height: 72.0,
        },
    );
    let footer = region(&document.pages[0], "after").expect("after region");
    assert_rect_close(
        &footer.rect,
        &Rect {
            x: 72.0,
            y: page_height - 72.0,
            width: inner_width,
            height: 72.0,
        },
    );
}

#[test]
fn flow_context_carries_page_furniture() {
    let sequence = PageSequenceStart::new("frontmatter")
        .with_header_template("H %d")
        .with_footer_template("F")
        .with_footer_align(Alignment::Right)
        .with_title_template("Part 1");
    let flowables = vec![
        Flowable::from(sequence),
        text("A"),
        Flowable::PageBreak(PageBreak::new()),
        text("B"),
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
    assert_eq!(context.page_count, Some(2));
    assert_eq!(context.page_number, 2);
    assert_eq!(context.pages.len(), 2);

    let first = &context.pages[0];
    assert_eq!(first.number, 1);
    assert_eq!(first.role, "frontmatter");
    assert_eq!(first.header_text.as_deref(), Some("H 1"));
    assert_eq!(first.footer_text.as_deref(), Some("F"));
    assert_eq!(first.header_align, Alignment::Right);
    assert_eq!(first.footer_align, Alignment::Right);
    assert_eq!(first.title_text.as_deref(), Some("Part 1"));

    let second = &context.pages[1];
    assert_eq!(second.number, 2);
    assert_eq!(second.role, "frontmatter");
    assert_eq!(second.header_text.as_deref(), Some("H 2"));
    assert_eq!(second.footer_text.as_deref(), Some("F"));
    assert_eq!(second.header_align, Alignment::Left);
    assert_eq!(second.footer_align, Alignment::Right);
    assert_eq!(second.title_text.as_deref(), Some("Part 1"));
}

#[test]
fn no_sequence_emits_no_furniture() {
    let flowables = vec![text("A"), Flowable::PageBreak(PageBreak::new()), text("B")];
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
    for page in &document.pages {
        assert_eq!(page.regions.len(), 1);
        assert_eq!(page.regions[0].name, "body");
        assert!(region(page, "before").is_none());
        assert!(region(page, "after").is_none());
    }
    assert_eq!(document.streams.len(), 1);
    assert_eq!(document.streams[0].id, "stream-body");

    assert_eq!(context.pages.len(), 2);
    for (index, page) in context.pages.iter().enumerate() {
        assert_eq!(page.number, index as u32 + 1);
        assert_eq!(page.role, "body");
        assert_eq!(page.header_text, None);
        assert_eq!(page.footer_text, None);
        assert_eq!(page.footer_align, Alignment::Center);
        assert_eq!(page.title_text, None);
    }
    assert_eq!(context.pages[0].header_align, Alignment::Right);
    assert_eq!(context.pages[1].header_align, Alignment::Left);
}
