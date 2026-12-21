//! CSS Paged Media coverage matrix (design 07 / 11): the evaluator covers
//! the Vivliostyle feature list — @page geometry and page selectors,
//! margin boxes and running content, counters, target-counter, leader,
//! bookmarks, footnotes, page floats, root multicolumn, logical properties,
//! vertical writing, ruby, emphasis, @font-face, @supports and @media print
//! — and reports unsupported constructs as typed diagnostics.

use arrolio::css::{compile, CssCompile};
use arrolio::layoutspec::{Flow, PageSizeName, RegionSide};
use serde_json::Value;

fn style<'a>(compiled: &'a CssCompile, key: &str) -> &'a arrolio::common::Style {
    compiled
        .layout_spec
        .styles
        .as_ref()
        .expect("styles")
        .get(key)
        .unwrap_or_else(|| panic!("style {key} missing"))
}

fn generated(compiled: &CssCompile) -> &arrolio::layoutspec::Generated {
    compiled.layout_spec.generated.as_ref().expect("generated")
}

const FEATURE_CSS: &str = r#"
@page {
    size: A4;
    margin: 20mm;
    bleed: 3mm;
    marks: crop cross;
    @top-center { content: "Title"; }
    @bottom-right { content: counter(page) " of " counter(pages); }
    @bottom-center { content: leader(dotted) counter(page); }
    @top-right { content: target-counter(attr(href), page, lower-roman); }
    @footnote { height: 30pt; }
}
@page :first { margin: 0; @top-center { content: string(title); } }
@page :left { margin-left: 25mm; }
@page :right { margin-right: 25mm; }
@page :nth(2) { margin-top: 15mm; }
@page chapter:left { size: A5 landscape; column-count: 2; column-gap: 10pt; }
@font-face { font-family: "Custom"; src: url("custom.woff2"); font-weight: 700; }
@media print { p { color: #111111; } }
@supports (display: block) { h1 { font-size: 14pt; } }
h1 {
    page: chapter;
    string-set: title content();
    bookmark-level: 1;
    bookmark-label: content();
    counter-reset: section 2;
    counter-increment: section;
}
p {
    font-family: "Times New Roman", serif;
    font-size: 11pt;
    line-height: 1.5;
    color: #111111;
    background-color: #eeeeee;
    font-weight: 700;
    font-style: italic;
    text-align: start;
    text-decoration: underline;
    text-indent: 12pt;
    margin-top: 6pt;
    margin-bottom: 4pt;
    margin-left: 8pt;
    margin-inline-start: 10pt;
    margin-block-start: 7pt;
    break-before: page;
    page-break-after: avoid;
    break-inside: avoid;
    keep-with-next: always;
    keep-together: always;
    widows: 2;
    orphans: 3;
    text-transform: uppercase;
    letter-spacing: 0.5pt;
    word-spacing: 2pt;
    writing-mode: vertical-rl;
    text-orientation: upright;
    text-combine-upright: all;
    inline-size: 100pt;
    block-size: 200pt;
    inset-inline-start: 5pt;
    ruby-position: over;
    ruby-align: start;
    text-emphasis: dot;
    text-emphasis-position: over right;
}
body { column-count: 2; column-gap: 18pt; }
figure { float: top; }
p.footnote { float: footnote; }
a { content: target-counter(attr(href), page); }
"#;

#[test]
fn css_paged_media_covers_vivliostyle_feature_list() {
    let compiled = compile(FEATURE_CSS);
    assert!(
        compiled.diagnostics.is_empty(),
        "expected zero diagnostics on the Vivliostyle feature list, got {:?}",
        compiled
            .diagnostics
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
            .collect::<Vec<_>>()
    );

    // @page geometry, page selectors and named pages.
    let masters = &compiled.layout_spec.page_masters;
    for key in [
        "body",
        "body:first",
        "body:left",
        "body:right",
        "body:nth(2)",
        "chapter:left",
    ] {
        assert!(masters.contains_key(key), "missing page master {key}");
    }
    assert_eq!(
        masters["body"].size,
        arrolio::layoutspec::PageSize::Named(PageSizeName::A4)
    );
    assert!(masters["body"].bleed.is_some());
    assert_eq!(
        masters["body"]
            .columns
            .as_ref()
            .map(|columns| columns.count),
        Some(2)
    );
    let footnote = masters["body"]
        .regions
        .get("footnote")
        .expect("footnote region");
    assert_eq!(footnote.side, Some(RegionSide::Footnote));

    // Margin boxes / running content / counters / targets / bookmarks.
    let generated = generated(&compiled);
    let extra = &generated.extra;
    let running = extra
        .get("running_content")
        .and_then(Value::as_object)
        .expect("running_content");
    assert!(running["body"]["top-center"].is_object());
    assert!(running["body"]["bottom-right"].is_object());
    assert!(running["body"]["bottom-center"].is_object());
    assert!(running["body:first"]["top-center"].is_object());
    let counters = generated.counters.as_ref().expect("counters");
    assert!(counters.iter().any(|counter| counter.name == "page"));
    assert!(counters.iter().any(|counter| counter.name == "pages"));
    assert!(counters.iter().any(|counter| counter.name == "section"));
    assert!(generated
        .string_set
        .as_ref()
        .is_some_and(|set| !set.is_empty()));
    assert!(generated
        .bookmarks
        .as_ref()
        .is_some_and(|bookmarks| bookmarks.len() == 1));
    assert!(generated
        .targets
        .as_ref()
        .is_some_and(|targets| !targets.is_empty()));
    assert!(extra
        .get("font_faces")
        .and_then(Value::as_array)
        .is_some_and(|faces| faces.len() == 1));

    // Streams: footnote and multicolumn/float support.
    let streams = compiled.layout_spec.streams.as_ref().expect("streams");
    assert!(streams.iter().any(|stream| stream.flow == Flow::Footnote));
    assert_eq!(
        style(&compiled, "p")
            .extra
            .get("float")
            .and_then(Value::as_str),
        None,
        "p is not floated; p.footnote is"
    );
    assert_eq!(
        style(&compiled, "p.footnote")
            .extra
            .get("float")
            .and_then(Value::as_str),
        Some("footnote")
    );
    assert_eq!(
        style(&compiled, "figure")
            .extra
            .get("float")
            .and_then(Value::as_str),
        Some("top")
    );

    // Logical properties, vertical writing, ruby and emphasis.
    let paragraph = style(&compiled, "p");
    assert_eq!(
        paragraph.writing_mode,
        Some(arrolio::common::WritingMode::TbRl)
    );
    assert_eq!(
        paragraph.text_orientation,
        Some(arrolio::common::TextOrientation::Upright)
    );
    assert_eq!(
        paragraph.text_combine_upright,
        Some(arrolio::common::TextCombineUpright::All)
    );
    for key in [
        "margin_left",
        "inline_size",
        "block_size",
        "inset_inline_start",
        "ruby_position",
        "ruby_align",
        "text_emphasis",
        "text_emphasis_position",
    ] {
        assert!(
            paragraph.extra.contains_key(key),
            "missing p style extra {key}"
        );
    }
}

#[test]
fn css_unsupported_constructs_are_typed_diagnostics_not_silent_drops() {
    let compiled = compile(
        r#"
        @keyframes spin { from { opacity: 0; } }
        @page { @sidebar { content: "T"; } }
        a:hover { color: red; }
        div { background: red; }
        @media screen { p { color: red; } }
        "#,
    );
    let codes: Vec<&str> = compiled
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(
        codes,
        vec![
            "ARO-CSS-002",
            "ARO-CSS-002",
            "ARO-CSS-003",
            "ARO-CSS-001",
            "ARO-CSS-002"
        ]
    );
}
