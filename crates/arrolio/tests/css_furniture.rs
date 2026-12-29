//! CSS Paged Media margin boxes become engine page furniture: the compiled
//! `generated.extra["running_content"]` / `margin_box_styles` are emitted
//! as PSM regions named after the margin box, per page, with content
//! expressions evaluated.

use arrolio::common::{Alignment, Direction};
use arrolio::css::compile;
use arrolio::engine::{layout_flowables, Flowable};
use arrolio::flowables::{HeadingFlowable, PageBreak, TextFlowable, TextStyle};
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
