use arrolio::common::{Alignment, Length, WritingMode};
use arrolio::engine::layout_text;
use arrolio::flowables::{LineBreak, TextFlowable, TextStyle};
use arrolio::language::{parse_psm, print_psm};
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::lower_psm;
use arrolio::psm::DocumentInfo;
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
        align: Alignment::Justify,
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
        direction: arrolio::common::Direction::Ltr,
    }
}

#[test]
fn lays_out_a_paragraph_on_one_page_and_emits_psm() {
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("Hello world", 10.0)], style())
        .with_anchor_id("sec-1");
    let document = layout_text(&master(), "body", &[flowable], document_info());
    assert_eq!(document.pages.len(), 1);
    let page = &document.pages[0];
    assert_eq!(page.number, 1);
    assert_eq!(page.regions[0].name, "body");
    assert_eq!(page.regions[0].items.len(), 1);
    assert_eq!(document.anchors.len(), 1);
    assert_eq!(document.anchors[0].source.node, "sec-1");
    assert_eq!(document.streams[0].fragments.len(), 1);

    let text = print_psm(&document).expect("prints");
    let parsed = parse_psm(&text).expect("parses");
    assert_eq!(parsed, document);
    let pps = lower_psm(&document);
    assert_eq!(pps.len(), 1);
}

#[test]
fn paginates_long_text_and_respects_page_breaks() {
    let long = TextFlowable::new(
        vec![ParagraphRun::plain("word ".repeat(2000), 10.0)],
        style(),
    );
    let document = layout_text(&master(), "body", &[long], document_info());
    assert!(document.pages.len() > 1);
    let total_boxes: usize = document
        .pages
        .iter()
        .map(|page| page.regions[0].items.len())
        .sum();
    assert!(total_boxes >= document.pages.len());
    let fragments = &document.streams[0].fragments;
    assert_eq!(
        fragments.first().unwrap().break_kind,
        arrolio::psm::BreakKind::Page
    );
    assert_eq!(fragments.first().unwrap().continuation, None);
    assert_eq!(
        fragments.last().unwrap().break_kind,
        arrolio::psm::BreakKind::None
    );
    assert!(fragments.len() > 1);
    assert!(fragments
        .iter()
        .skip(1)
        .all(|f| f.continuation == Some(true)));
}

#[test]
fn explicit_page_break_starts_fresh_content_without_continuation() {
    let first = TextFlowable::new(vec![ParagraphRun::plain("Page one", 10.0)], style());
    let mut second_style = style();
    second_style.page_break_before = true;
    let second = TextFlowable::new(vec![ParagraphRun::plain("Page two", 10.0)], second_style);
    let document = layout_text(&master(), "body", &[first, second], document_info());

    assert_eq!(document.pages.len(), 2);
    let fragments = &document.streams[0].fragments;
    assert_eq!(fragments.len(), 2);
    assert_eq!(fragments[0].break_kind, arrolio::psm::BreakKind::Page);
    assert_eq!(fragments[0].continuation, None);
    assert_eq!(fragments[1].break_kind, arrolio::psm::BreakKind::None);
    assert_eq!(fragments[1].continuation, None);
}
