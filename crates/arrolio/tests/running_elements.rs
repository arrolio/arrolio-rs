//! CSS running elements: `position: running(<name>)` lifts a flowable out
//! of the body flow and registers its text on the page; margin-box
//! `content: element(<name>)` evaluates to the first/last registered text
//! on or before that page, like `string()`.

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

fn running_heading(title: &str, running: &str) -> Flowable {
    let style = TextStyle {
        running: Some(running.to_string()),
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

fn body_text(page: &Page) -> String {
    region_text(page, "body").unwrap_or_default()
}

const RUNNING_CSS: &str = r#"
@page {
    size: A4;
    margin: 20mm;
    @top-center { content: element(header); }
}
h1 { position: running(header); }
"#;

#[test]
fn css_position_running_records_style_and_element_compiles_to_a_part() {
    let compiled = compile(RUNNING_CSS);
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    assert_eq!(
        styles
            .get("h1")
            .and_then(|style| style.extra.get("running"))
            .and_then(|value| value.as_str()),
        Some("header")
    );
    let generated = compiled
        .layout_spec
        .generated
        .as_ref()
        .expect("generated extras");
    let parts = generated.extra["running_content"]["body"]["top-center"]["parts"]
        .as_array()
        .expect("top-center parts");
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["kind"], "element");
    assert_eq!(parts[0]["name"], "header");
}

#[test]
fn running_heading_is_lifted_from_body_and_shown_in_the_margin_box() {
    let compiled = compile(RUNNING_CSS);
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![
        running_heading("Chapter One", "header"),
        text("Body text"),
        Flowable::PageBreak(PageBreak::new()),
        text("Second page"),
    ];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(document.pages.len(), 2);
    let page_one = &document.pages[0];
    assert!(
        !body_text(page_one).contains("Chapter One"),
        "the running heading is lifted out of the body flow"
    );
    assert!(body_text(page_one).contains("Body text"));
    assert_eq!(
        region_text(page_one, "top-center").as_deref(),
        Some("Chapter One")
    );
    // The next page keeps the last registered value.
    assert_eq!(
        region_text(&document.pages[1], "top-center").as_deref(),
        Some("Chapter One")
    );
    assert!(document
        .diagnostics
        .iter()
        .all(|d| d.code != "ARO-ENGINE-007"));
}

#[test]
fn running_element_updates_on_a_later_page() {
    let compiled = compile(RUNNING_CSS);
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![
        running_heading("Chapter One", "header"),
        text("Body text"),
        Flowable::PageBreak(PageBreak::new()),
        running_heading("Chapter Two", "header"),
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
        Some("Chapter One")
    );
    assert_eq!(
        region_text(&document.pages[1], "top-center").as_deref(),
        Some("Chapter Two")
    );
}

#[test]
fn element_policy_selects_first_or_last_registration_on_the_page() {
    let flowables = vec![
        running_heading("First Heading", "header"),
        running_heading("Second Heading", "header"),
        text("Body text"),
    ];
    for (argument, expected) in [
        ("header", "First Heading"),
        ("header, first", "First Heading"),
        ("header, last", "Second Heading"),
    ] {
        let source = format!(
            r#"
            @page {{
                size: A4;
                margin: 20mm;
                @top-center {{ content: element({argument}); }}
            }}
            h1 {{ position: running(header); }}
            "#
        );
        let compiled = compile(&source);
        assert!(
            compiled.diagnostics.is_empty(),
            "unexpected diagnostics for {argument}: {:?}",
            compiled.diagnostics
        );
        let master = compiled
            .layout_spec
            .page_masters
            .get("body")
            .expect("body master");
        let document = layout_flowables(
            master,
            "body",
            &flowables,
            document_info(),
            Some(&compiled.layout_spec),
        );
        assert_eq!(
            region_text(&document.pages[0], "top-center").as_deref(),
            Some(expected),
            "element({argument})"
        );
    }
}

#[test]
fn unknown_running_element_reference_records_a_css_diagnostic() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
            @top-center { content: element(missing); }
        }
        "#,
    );
    let diagnostic = compiled
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-CSS-004")
        .expect("ARO-CSS-004 diagnostic");
    assert!(diagnostic.message.contains("missing"));
}

#[test]
fn unknown_running_element_at_layout_records_an_engine_diagnostic() {
    let compiled = compile(RUNNING_CSS);
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let flowables = vec![text("Body text")];
    let document = layout_flowables(
        master,
        "body",
        &flowables,
        document_info(),
        Some(&compiled.layout_spec),
    );
    let diagnostic = document
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-ENGINE-007")
        .expect("ARO-ENGINE-007 diagnostic");
    assert!(diagnostic.message.contains("header"));
    assert!(region_text(&document.pages[0], "top-center").is_none());
}

#[test]
fn malformed_running_position_and_element_values_record_css_diagnostics() {
    let compiled = compile(
        r#"
        h1 { position: running(); }
        h2 { position: running(123); }
        h3 { position: fixed; }
        @page { @top-center { content: element(123); } }
        "#,
    );
    let messages: Vec<&str> = compiled
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "ARO-CSS-001")
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("position=running()")),
        "missing malformed running() diagnostic: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("position=running(123)")),
        "missing non-identifier running() diagnostic: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("position=fixed")),
        "missing unsupported position diagnostic: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("element(123)")),
        "missing malformed element() diagnostic: {messages:?}"
    );
}
