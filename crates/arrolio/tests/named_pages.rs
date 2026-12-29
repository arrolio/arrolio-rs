//! CSS named pages: `page: <name>` on a style selects the named page
//! master (`@page <name>` plus its pseudo masters). Flowables carrying a
//! named page switch masters when the name differs from the active page,
//! forcing a page break when the current page carries content; following
//! flowables stay on the named page until another named page is requested.

use arrolio::common::{Alignment, Direction, Rect};
use arrolio::css::compile;
use arrolio::engine::{layout_flowables, Flowable};
use arrolio::flowables::{HeadingFlowable, PageBreak, TextFlowable, TextStyle};
use arrolio::geometry::PageGeometry;
use arrolio::layoutspec::LayoutSpec;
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

fn text_on_page(content: &str, page: &str) -> Flowable {
    let style = TextStyle {
        page: Some(page.to_string()),
        ..text_style()
    };
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(content, 10.0)],
        style,
    ))
}

fn heading_on_page(title: &str, page: &str) -> Flowable {
    let style = TextStyle {
        page: Some(page.to_string()),
        page_break_before: true,
        ..text_style()
    };
    Flowable::Heading(HeadingFlowable::new(title, style))
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn canonical_body(geometry: &PageGeometry) -> Rect {
    let body = *geometry.body().expect("body region");
    let page_height = geometry.media_box.height;
    Rect {
        x: body.x,
        y: page_height - (body.y + body.height),
        width: body.width,
        height: body.height,
    }
}

fn approx_rect(left: Rect, right: Rect) -> bool {
    (left.x - right.x).abs() < 0.01
        && (left.y - right.y).abs() < 0.01
        && (left.width - right.width).abs() < 0.01
        && (left.height - right.height).abs() < 0.01
}

fn body_rect(page: &Page) -> Rect {
    page.regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region")
        .rect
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

fn master_geometry(spec: &LayoutSpec, name: &str) -> PageGeometry {
    spec.page_masters
        .get(name)
        .unwrap_or_else(|| panic!("page master `{name}`"))
        .geometry(name)
}

const NAMED_CSS: &str = r#"
@page {
    size: A4;
    margin: 20mm;
}
@page chapter {
    margin: 40mm;
}
@page appendix {
    margin: 60mm;
}
h1 { page: chapter; break-before: page; }
p.appendix { page: appendix; }
p.auto { page: auto; }
"#;

#[test]
fn css_named_page_records_style_and_builds_named_masters() {
    let compiled = compile(NAMED_CSS);
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    assert_eq!(
        styles
            .get("h1")
            .and_then(|style| style.extra.get("page"))
            .and_then(|value| value.as_str()),
        Some("chapter")
    );
    assert_eq!(
        styles
            .get("p.appendix")
            .and_then(|style| style.extra.get("page"))
            .and_then(|value| value.as_str()),
        Some("appendix")
    );
    // `page: auto` is the initial value: no named page.
    let auto = styles.get("p.auto").expect("p.auto style");
    assert!(auto.extra.get("page").is_none());
    assert!(!compiled.layout_spec.page_masters.contains_key("auto"));

    let base = master_geometry(&compiled.layout_spec, "body");
    let chapter = master_geometry(&compiled.layout_spec, "chapter");
    let appendix = master_geometry(&compiled.layout_spec, "appendix");
    let base_body = canonical_body(&base);
    let chapter_body = canonical_body(&chapter);
    let appendix_body = canonical_body(&appendix);
    assert!((chapter_body.x - 40.0 * 2.834_645_67).abs() < 0.01);
    assert!((appendix_body.x - 60.0 * 2.834_645_67).abs() < 0.01);
    assert!(chapter_body.width < base_body.width);
    assert!(appendix_body.width < chapter_body.width);
    assert!(compiled.layout_spec.page_masters.contains_key("chapter"));
    assert!(compiled.layout_spec.page_masters.contains_key("appendix"));
}

#[test]
fn named_page_switches_master_and_breaks_only_when_page_has_content() {
    let compiled = compile(NAMED_CSS);
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![
        text("Intro"),
        heading_on_page("Chapter One", "chapter"),
        Flowable::PageBreak(PageBreak::new()),
        text("Chapter continued"),
        text_on_page("Appendix", "appendix"),
    ];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    let masters: Vec<&str> = document
        .pages
        .iter()
        .map(|page| page.page_master.as_str())
        .collect();
    assert_eq!(masters, vec!["body", "chapter", "chapter", "appendix"]);
    let base_body = canonical_body(&master_geometry(&compiled.layout_spec, "body"));
    let chapter_body = canonical_body(&master_geometry(&compiled.layout_spec, "chapter"));
    let appendix_body = canonical_body(&master_geometry(&compiled.layout_spec, "appendix"));
    assert!(
        approx_rect(body_rect(&document.pages[0]), base_body),
        "page 1 uses the base master body rect"
    );
    assert!(
        approx_rect(body_rect(&document.pages[1]), chapter_body),
        "the chapter heading forces a break onto the chapter master"
    );
    assert!(
        approx_rect(body_rect(&document.pages[2]), chapter_body),
        "following pages stay on the chapter master"
    );
    assert!(
        approx_rect(body_rect(&document.pages[3]), appendix_body),
        "page: appendix forces a break onto the appendix master"
    );
}

#[test]
fn first_flowable_named_page_adopts_master_in_place() {
    let compiled = compile(NAMED_CSS);
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let style = TextStyle {
        page: Some("chapter".to_string()),
        ..text_style()
    };
    let flowables = vec![Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("Opening chapter", 10.0)],
        style,
    ))];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(document.pages.len(), 1, "no blank page before the chapter");
    assert_eq!(document.pages[0].page_master, "chapter");
    let chapter_body = canonical_body(&master_geometry(&compiled.layout_spec, "chapter"));
    assert!(approx_rect(body_rect(&document.pages[0]), chapter_body));
}

#[test]
fn named_page_pseudo_masters_apply_within_the_named_master() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
        }
        @page chapter {
            margin: 40mm;
        }
        @page chapter:left {
            margin: 50mm;
        }
        h1 { page: chapter; break-before: page; }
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
        text("Intro"),
        heading_on_page("Chapter One", "chapter"),
        Flowable::PageBreak(PageBreak::new()),
        text("Chapter continued"),
    ];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(document.pages.len(), 3);
    assert_eq!(document.pages[1].page_master, "chapter");
    assert_eq!(document.pages[2].page_master, "chapter");
    let chapter_body = canonical_body(&master_geometry(&compiled.layout_spec, "chapter"));
    let left_body = canonical_body(&master_geometry(&compiled.layout_spec, "chapter:left"));
    assert!((left_body.x - 50.0 * 2.834_645_67).abs() < 0.01);
    // Page 2 is even (`:left`): the chapter:left pseudo master wins.
    assert!(
        approx_rect(body_rect(&document.pages[1]), left_body),
        "page 2 uses chapter:left"
    );
    // Page 3 is odd (right): the named base master applies.
    assert!(
        approx_rect(body_rect(&document.pages[2]), chapter_body),
        "page 3 uses the chapter base master"
    );
}

#[test]
fn named_page_margin_boxes_come_from_the_named_master() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
            @top-center { content: "Base running"; }
        }
        @page chapter {
            margin: 40mm;
            @top-center { content: "Chapter running"; }
        }
        h1 { page: chapter; break-before: page; }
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
    let flowables = vec![text("Intro"), heading_on_page("Chapter One", "chapter")];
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
        Some("Base running")
    );
    assert_eq!(
        region_text(&document.pages[1], "top-center").as_deref(),
        Some("Chapter running")
    );
}

#[test]
fn unknown_named_page_records_a_diagnostic_and_uses_the_base_master() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
        }
        "#,
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![text("Intro"), text_on_page("Orphan", "missing")];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(document.pages.len(), 2);
    let diagnostic = document
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-ENGINE-006")
        .expect("unknown named page diagnostic");
    assert!(diagnostic.message.contains("missing"));
    assert_eq!(document.pages[1].page_master, "body");
    let base_body = canonical_body(&master_geometry(&compiled.layout_spec, "body"));
    assert!(approx_rect(body_rect(&document.pages[1]), base_body));
}
