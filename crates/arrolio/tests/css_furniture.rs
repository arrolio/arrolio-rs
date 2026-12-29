//! CSS Paged Media margin boxes become engine page furniture: the compiled
//! `generated.extra["running_content"]` / `margin_box_styles` are emitted
//! as PSM regions named after the margin box, per page, with content
//! expressions evaluated.

use arrolio::common::{Alignment, Direction};
use arrolio::css::compile;
use arrolio::engine::{layout_flowables, Flowable};
use arrolio::flowables::{HeadingFlowable, PageBreak, PageSequenceStart, TextFlowable, TextStyle};
use arrolio::psm::{BoxItem, DocumentInfo, Page, Run};
use arrolio::textlayout::ParagraphRun;

fn text_style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        ..TextStyle::default()
    }
}

fn text(content: &str) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(content, 10.0)],
        text_style(),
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

fn region_text(page: &Page, name: &str) -> Option<String> {
    let region = page.regions.iter().find(|region| region.name == name)?;
    let mut text = String::new();
    for item in &region.items {
        if let BoxItem::TextBlock(block) = item {
            for line in &block.lines {
                for run in &line.items {
                    if let Run::TextRun(run) = run {
                        if let Some(value) = &run.text {
                            text.push_str(value);
                        }
                    }
                }
            }
        }
    }
    Some(text)
}

#[test]
fn css_margin_boxes_become_page_furniture_with_counters_and_first_override() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
            @top-center { content: "Report"; }
            @bottom-right { content: counter(page) " of " counter(pages); }
        }
        @page :first {
            @top-center { content: "Cover"; }
        }
        "#,
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![
        text("Page one"),
        Flowable::PageBreak(PageBreak::new()),
        text("Page two"),
        Flowable::PageBreak(PageBreak::new()),
        text("Page three"),
    ];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(document.pages.len(), 3);
    assert_eq!(
        region_text(&document.pages[0], "top-center").as_deref(),
        Some("Cover")
    );
    assert_eq!(
        region_text(&document.pages[0], "bottom-right").as_deref(),
        Some("1 of 3")
    );
    assert_eq!(
        region_text(&document.pages[1], "top-center").as_deref(),
        Some("Report")
    );
    assert_eq!(
        region_text(&document.pages[1], "bottom-right").as_deref(),
        Some("2 of 3")
    );
    assert_eq!(
        region_text(&document.pages[2], "top-center").as_deref(),
        Some("Report")
    );
    assert_eq!(
        region_text(&document.pages[2], "bottom-right").as_deref(),
        Some("3 of 3")
    );

    // The margin-box regions lower into PPS ops and reach the renderer.
    let presentation = arrolio::pps::lower_psm(&document);
    assert_eq!(presentation.len(), 3);
    let media = document.pages[0].media_box;
    let svg = arrolio::render_svg::render_svg(&presentation[0], media.width, media.height);
    assert!(
        svg.contains("Cover"),
        "margin box text reaches the SVG page"
    );
    assert!(svg.contains("1 of 3"));
}

#[test]
fn css_margin_boxes_resolve_page_strings_and_styles() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 25mm;
            @top-center { content: string(chapter); font-size: 14pt; color: #336699; }
            @bottom-left { content: counter(section); font-family: "Courier"; }
        }
        h1 {
            string-set: chapter content();
            counter-reset: section 0;
            counter-increment: section;
        }
        "#,
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![
        Flowable::Heading(
            HeadingFlowable::new("Intro", text_style())
                .with_level(1)
                .with_id("intro"),
        ),
        text("Body text"),
        Flowable::PageBreak(PageBreak::new()),
        Flowable::Heading(
            HeadingFlowable::new("Methods", text_style())
                .with_level(1)
                .with_id("methods"),
        ),
        text("More text"),
    ];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(document.pages.len(), 2);
    assert_eq!(
        region_text(&document.pages[0], "top-center").as_deref(),
        Some("Intro")
    );
    assert_eq!(
        region_text(&document.pages[1], "top-center").as_deref(),
        Some("Methods")
    );
    assert_eq!(
        region_text(&document.pages[0], "bottom-left").as_deref(),
        Some("1")
    );
    assert_eq!(
        region_text(&document.pages[1], "bottom-left").as_deref(),
        Some("2")
    );

    let top_center = document.pages[0]
        .regions
        .iter()
        .find(|region| region.name == "top-center")
        .expect("top-center region");
    let BoxItem::TextBlock(block) = &top_center.items[0] else {
        panic!("expected a text block");
    };
    let Run::TextRun(run) = &block.lines[0].items[0] else {
        panic!("expected a text run");
    };
    assert_eq!(run.size, 14.0);
    let style = run.style.as_ref().expect("run style");
    assert_eq!(style.color.as_deref(), Some("#336699"));

    let bottom_left = document.pages[0]
        .regions
        .iter()
        .find(|region| region.name == "bottom-left")
        .expect("bottom-left region");
    let BoxItem::TextBlock(block) = &bottom_left.items[0] else {
        panic!("expected a text block");
    };
    let Run::TextRun(run) = &block.lines[0].items[0] else {
        panic!("expected a text run");
    };
    assert_eq!(run.font, "Courier");
}

#[test]
fn css_margin_box_regions_use_the_page_margin_geometry() {
    let compiled = compile(
        r#"
        @page { size: A4; margin: 20mm; @top-center { content: "Header"; } }
        "#,
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let document = layout_flowables(
        master,
        "body",
        &[text("Body")],
        document_info(),
        Some(&compiled.layout_spec),
    );
    let page = &document.pages[0];
    let region = page
        .regions
        .iter()
        .find(|region| region.name == "top-center")
        .expect("top-center region");
    let margin = 20.0 * 2.83464567;
    let page_width = page.media_box.width;
    // Canonical PSM coordinates: top-left origin, y down. The top margin
    // band spans the body width and the top margin height.
    assert!((region.rect.x - margin).abs() < 0.01, "{:?}", region.rect);
    assert!((region.rect.y - 0.0).abs() < 0.01, "{:?}", region.rect);
    assert!(
        (region.rect.width - (page_width - 2.0 * margin)).abs() < 0.01,
        "{:?}",
        region.rect
    );
    assert!(
        (region.rect.height - margin).abs() < 0.01,
        "{:?}",
        region.rect
    );
    // The header text sits inside the margin band, not on the body page.
    let BoxItem::TextBlock(block) = &region.items[0] else {
        panic!("expected a text block");
    };
    assert!(block.rect.y >= -0.01);
    assert!(block.rect.y + block.rect.height <= margin + 0.01);
}

#[test]
fn css_page_selector_masters_switch_geometry_per_page() {
    let compiled = compile(
        r#"
        @page { size: A4; margin: 20mm; }
        @page :first { size: A5; margin: 0; }
        @page :left { margin-left: 30mm; }
        "#,
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![
        text("Page one"),
        Flowable::PageBreak(PageBreak::new()),
        text("Page two"),
        Flowable::PageBreak(PageBreak::new()),
        text("Page three"),
    ];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(document.pages.len(), 3);
    let margin = 20.0 * 2.83464567;
    let left_override = 30.0 * 2.83464567;

    // Page 1 uses the `:first` master: an A5 page with zero margins.
    let first = &document.pages[0];
    assert!((first.media_box.width - 148.0 * 2.83464567).abs() < 0.01);
    assert!((first.media_box.height - 210.0 * 2.83464567).abs() < 0.01);
    let first_body = first
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    assert!(
        (first_body.rect.x - 0.0).abs() < 0.01,
        "{:?}",
        first_body.rect
    );
    assert!(
        (first_body.rect.y - 0.0).abs() < 0.01,
        "{:?}",
        first_body.rect
    );
    assert!(
        (first_body.rect.width - first.media_box.width).abs() < 0.01,
        "{:?}",
        first_body.rect
    );
    assert!(
        (first_body.rect.height - first.media_box.height).abs() < 0.01,
        "{:?}",
        first_body.rect
    );

    // Page 2 is a left page: margin-left 30mm replaces the base 20mm.
    let second = &document.pages[1];
    assert!((second.media_box.width - 595.276).abs() < 0.01);
    let second_body = second
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    assert!(
        (second_body.rect.x - left_override).abs() < 0.01,
        "{:?}",
        second_body.rect
    );
    assert!(
        (second_body.rect.width - (second.media_box.width - left_override - margin)).abs() < 0.01,
        "{:?}",
        second_body.rect
    );
    assert!(
        (second_body.rect.y - margin).abs() < 0.01,
        "{:?}",
        second_body.rect
    );

    // Page 3 is a right page: the base master's margins.
    let third = &document.pages[2];
    let third_body = third
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    assert!(
        (third_body.rect.x - margin).abs() < 0.01,
        "{:?}",
        third_body.rect
    );
    assert!(
        (third_body.rect.width - (third.media_box.width - 2.0 * margin)).abs() < 0.01,
        "{:?}",
        third_body.rect
    );
}

#[test]
fn css_blank_page_pseudo_class_matches_content_less_pages() {
    use std::str::FromStr;

    use arrolio::layoutspec::{PagePseudo, Selector};

    // Selector parse/print round-trip.
    let selector = Selector::from_str("body:blank").expect("blank selector parses");
    assert_eq!(selector.to_string(), "body:blank");
    assert_eq!(selector.items[0].pseudos, vec![PagePseudo::Blank]);

    let compiled = compile(
        r#"
        @page { size: A4; margin: 20mm; @top-center { content: "Body"; } }
        @page :blank {
            margin: 30mm;
            @top-center { content: "This page is intentionally blank"; }
        }
        "#,
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    assert!(compiled.layout_spec.page_masters.contains_key("body:blank"));
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![
        Flowable::from(PageSequenceStart::new("main").with_force_page_count("end-on-even")),
        text("Page one"),
        Flowable::from(PageSequenceStart::new("next")),
        text("After the blank page"),
    ];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(
        document.pages.len(),
        3,
        "force-page-count inserts a blank page"
    );
    assert_eq!(
        region_text(&document.pages[0], "top-center").as_deref(),
        Some("Body")
    );
    assert_eq!(
        region_text(&document.pages[1], "top-center").as_deref(),
        Some("This page is intentionally blank")
    );
    assert_eq!(
        region_text(&document.pages[2], "top-center").as_deref(),
        Some("Body")
    );

    // The `:blank` master's margins apply to the blank page only.
    let margin = 20.0 * 2.83464567;
    let blank_margin = 30.0 * 2.83464567;
    let content_body = document.pages[0]
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    assert!(
        (content_body.rect.x - margin).abs() < 0.01,
        "{:?}",
        content_body.rect
    );
    let blank_body = document.pages[1]
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    assert!(
        (blank_body.rect.x - blank_margin).abs() < 0.01,
        "{:?}",
        blank_body.rect
    );
}
