//! Compiled CSS `bookmark-level` / `bookmark-label` declarations
//! (`generated.bookmarks`) drive the heading entries the PDF renderer turns
//! into the `/Outlines` tree.

use arrolio::common::{Alignment, Direction};
use arrolio::css::compile;
use arrolio::engine::{layout_flowables_with_context, Flowable};
use arrolio::flow_context::FlowContext;
use arrolio::flowables::{HeadingFlowable, TextFlowable, TextStyle};
use arrolio::psm::DocumentInfo;
use arrolio::render_pdf::{render_document, PdfPage};
use arrolio::textlayout::ParagraphRun;

fn style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        ..TextStyle::default()
    }
}

fn info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn heading(title: &str, level: u32, id: &str) -> Flowable {
    Flowable::Heading(
        HeadingFlowable::new(title, style())
            .with_level(level)
            .with_id(id),
    )
}

#[test]
fn css_bookmarks_override_level_suppress_and_label() {
    let compiled = compile(
        r#"
        h1 { bookmark-level: 2; bookmark-label: "Chapter"; }
        h2 { bookmark-level: none; }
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
        heading("Intro", 1, "intro"),
        heading("Details", 2, "details"),
        Flowable::Text(TextFlowable::new(
            vec![ParagraphRun::plain("Body text", 10.0)],
            style(),
        )),
    ];
    let mut context = FlowContext::new();
    let document = layout_flowables_with_context(
        master,
        "body",
        &flowables,
        info(),
        Some(&compiled.layout_spec),
        &mut context,
    );
    assert_eq!(context.heading_entries.len(), 1);
    let entry = &context.heading_entries[0];
    assert_eq!(entry.title, "Chapter");
    assert_eq!(entry.level, 2);
    assert_eq!(entry.number, None);
    assert_eq!(entry.id.as_deref(), Some("intro"));

    // The rendered PDF outline carries the overridden title.
    let presentation = arrolio::pps::lower_psm(&document);
    let pages: Vec<PdfPage<'_>> = presentation
        .iter()
        .zip(document.pages.iter())
        .map(|(presentation, page)| PdfPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect();
    let pdf = render_document(&pages, None, &context.heading_entries).expect("render PDF");
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/Outlines"), "PDF has an outline tree");
    assert!(
        text.contains("Chapter"),
        "outline title is the bookmark label"
    );
}

#[test]
fn css_bookmark_content_label_keeps_the_heading_text() {
    let compiled = compile(
        r#"
        h1 { bookmark-level: 3; bookmark-label: content(); }
        h3 { bookmark-level: 1; }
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
        heading("Introduction", 1, "intro"),
        heading("Deep", 3, "deep"),
    ];
    let mut context = FlowContext::new();
    let _document = layout_flowables_with_context(
        master,
        "body",
        &flowables,
        info(),
        Some(&compiled.layout_spec),
        &mut context,
    );
    assert_eq!(context.heading_entries.len(), 2);
    assert_eq!(context.heading_entries[0].title, "Introduction");
    assert_eq!(context.heading_entries[0].level, 3);
    assert_eq!(context.heading_entries[1].title, "Deep");
    assert_eq!(context.heading_entries[1].level, 1);
}

#[test]
fn headings_without_bookmark_specs_keep_their_recorded_levels() {
    let compiled = compile("p { font-size: 10pt; }");
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![heading("Intro", 1, "intro"), heading("Sub", 2, "sub")];
    let mut context = FlowContext::new();
    let _document = layout_flowables_with_context(
        master,
        "body",
        &flowables,
        info(),
        Some(&compiled.layout_spec),
        &mut context,
    );
    assert_eq!(context.heading_entries.len(), 2);
    assert_eq!(context.heading_entries[0].level, 1);
    assert_eq!(context.heading_entries[1].level, 2);
    assert_eq!(context.heading_entries[1].title, "Sub");
}
