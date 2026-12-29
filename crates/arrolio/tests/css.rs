use arrolio::common::{
    Alignment, BreakValue, DecorationKind, FontStyle, FontWeight, Length, Style,
    TextCombineUpright, TextOrientation, WritingMode,
};
use arrolio::css::{compile, CssCompile};
use arrolio::layoutspec::{
    Flow, Generated, Margins, PageMaster, PageSize, PageSizeName, RegionSide, Selector,
    StreamTarget,
};
use serde_json::Value;
use std::str::FromStr;

#[path = "common/schema.rs"]
mod schema;

fn style<'a>(compiled: &'a CssCompile, key: &str) -> &'a Style {
    compiled
        .layout_spec
        .styles
        .as_ref()
        .expect("styles")
        .get(key)
        .unwrap_or_else(|| panic!("style {key} missing"))
}

fn generated(compiled: &CssCompile) -> &Generated {
    compiled.layout_spec.generated.as_ref().expect("generated")
}

fn body_master(compiled: &CssCompile) -> &PageMaster {
    compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body page master")
}

fn has_stream(compiled: &CssCompile, flow: Flow) -> bool {
    compiled
        .layout_spec
        .streams
        .as_ref()
        .is_some_and(|streams| streams.iter().any(|stream| stream.flow == flow))
}

fn diagnostics_codes(compiled: &CssCompile) -> Vec<&str> {
    compiled
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

#[test]
fn compiles_page_rules_and_style_rules() {
    let css = r#"
        @page { size: A4; margin: 20mm; margin-top: 30mm; }
        @page cover { size: 148mm 210mm; }
        p { font-family: "Times-Roman"; font-size: 10pt; color: #222222; text-align: justify; }
    "#;
    let compiled = compile(css);
    assert!(compiled.diagnostics.is_empty());
    let body = body_master(&compiled);
    assert_eq!(body.size, PageSize::Named(PageSizeName::A4));
    let cover = compiled.layout_spec.page_masters.get("cover").unwrap();
    match &cover.size {
        PageSize::Custom(size) => {
            assert!((size.width - 148.0 * 2.83464567).abs() < 0.01);
            assert!((size.height - 210.0 * 2.83464567).abs() < 0.01);
        }
        other => panic!("expected custom size, got {other:?}"),
    }
    let style = style(&compiled, "p");
    assert_eq!(style.font.as_deref(), Some("Times-Roman"));
    assert_eq!(style.size, Some(Length::Float(10.0)));
    assert_eq!(style.align, Some(Alignment::Justify));
    let rules = compiled.layout_spec.rules.as_ref().expect("rules");
    assert!(rules
        .iter()
        .any(|rule| rule.selector.to_string() == "paragraph"));
}

#[test]
fn reports_typed_diagnostics_for_unsupported_constructs() {
    let css = r#"
        @keyframes spin { from { opacity: 0; } }
        @page { @sidebar { content: "T"; } }
        a:hover { color: red; }
        div { background: red; }
    "#;
    let compiled = compile(css);
    assert_eq!(
        diagnostics_codes(&compiled),
        vec!["ARO-CSS-002", "ARO-CSS-002", "ARO-CSS-003", "ARO-CSS-001"]
    );
}

#[test]
fn selectors_cascade_specificity_important_and_inheritance() {
    let css = r#"
        body { font-family: "Serif"; color: #111; writing-mode: vertical-rl; }
        p { font-size: 10pt; color: #222; }
        p.note { font-style: italic; }
        .note { color: #333; }
        #lead { color: #444; }
        p.important { color: #555 !important; }
        p.important { color: #666; }
        div { color: #777; }
        div span { text-align: center; }
    "#;
    let compiled = compile(css);
    assert_eq!(style(&compiled, "body").font.as_deref(), Some("Serif"));
    assert_eq!(style(&compiled, "body").color.as_deref(), Some("#111"));
    assert_eq!(style(&compiled, "p").color.as_deref(), Some("#222"));
    assert_eq!(style(&compiled, "p.note").color.as_deref(), Some("#333"));
    assert_eq!(
        style(&compiled, "p.note").font_style,
        Some(FontStyle::Italic)
    );
    assert_eq!(
        style(&compiled, "p.note").font.as_deref(),
        Some("Serif"),
        "font-family inherits from body"
    );
    assert_eq!(
        style(&compiled, "p.note").writing_mode,
        Some(WritingMode::TbRl),
        "writing-mode inherits from body"
    );
    assert_eq!(style(&compiled, "#lead").color.as_deref(), Some("#444"));
    assert_eq!(
        style(&compiled, "p.important").color.as_deref(),
        Some("#555"),
        "!important beats later higher-specificity declaration"
    );
    let descendant = style(&compiled, "div span");
    assert_eq!(descendant.color.as_deref(), Some("#777"));
    assert_eq!(descendant.align, Some(Alignment::Center));
    assert_eq!(descendant.writing_mode, Some(WritingMode::TbRl));
    assert!(compiled
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "ARO-CSS-003"
            && diagnostic.message.contains("div span")));
    // Content-role rules are emitted for mappable selectors only.
    let rules = compiled.layout_spec.rules.as_ref().expect("rules");
    let selectors: Vec<String> = rules.iter().map(|rule| rule.selector.to_string()).collect();
    assert!(selectors.contains(&"paragraph".to_string()));
    assert!(selectors.contains(&"note".to_string()));
    assert!(selectors.contains(&"lead".to_string()));
    assert!(!selectors
        .iter()
        .any(|selector| selector.contains("div span")));
}

#[test]
fn selector_forms_and_lists() {
    let css = r#"
        p, h1 { font-weight: bold; }
        .note { font-style: italic; }
        #lead { text-align: center; }
        div > p { font-size: 12pt; }
        div p { color: #010101; }
        * { color: #000000; }
    "#;
    let compiled = compile(css);
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    for key in ["p", "h1", ".note", "#lead", "div > p", "div p", "*"] {
        assert!(styles.contains_key(key), "missing style {key}");
    }
    assert_eq!(
        style(&compiled, "p").font_weight,
        Some(FontWeight::Name("bold".to_string()))
    );
    assert_eq!(
        style(&compiled, "h1").font_weight,
        Some(FontWeight::Name("bold".to_string()))
    );
    assert_eq!(
        style(&compiled, ".note").font_style,
        Some(FontStyle::Italic)
    );
    assert_eq!(style(&compiled, "#lead").align, Some(Alignment::Center));
    let child = style(&compiled, "div > p");
    assert_eq!(child.size, Some(Length::Float(12.0)));
    assert_eq!(child.color.as_deref(), Some("#010101"));
    // The child-combinator rule does not match the descendant selector target.
    assert_eq!(style(&compiled, "div p").size, None);
    assert_eq!(style(&compiled, "div p").color.as_deref(), Some("#010101"));
    // Universal declarations cascade into every target at lowest specificity.
    assert_eq!(style(&compiled, ".note").color.as_deref(), Some("#000000"));
    assert!(diagnostics_codes(&compiled)
        .iter()
        .all(|code| *code == "ARO-CSS-003"));
    assert_eq!(diagnostics_codes(&compiled).len(), 3);
}

#[test]
fn page_selectors_named_pages_and_margin_boxes() {
    let css = r#"
        @page {
            size: A4;
            margin: 20mm;
            @top-center { content: "Title"; }
            @bottom-right { content: counter(page) " of " counter(pages); }
            @footnote { height: 30pt; }
        }
        @page :first { margin: 0; @top-center { content: string(title); } }
        @page chapter:left { size: A5 landscape; column-count: 2; column-gap: 10pt; }
        h1 {
            page: chapter;
            string-set: section content();
            bookmark-level: 1;
            bookmark-label: content();
        }
    "#;
    let compiled = compile(css);
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let masters = &compiled.layout_spec.page_masters;
    for key in ["body", "body:first", "chapter", "chapter:left"] {
        assert!(masters.contains_key(key), "missing page master {key}");
    }
    let body = body_master(&compiled);
    assert_eq!(body.size, PageSize::Named(PageSizeName::A4));
    let left_margin = match &body.margins {
        Margins::Edges(edges) => edges.left.clone().and_then(|v| v.as_pt()),
        Margins::Single(length) => length.as_pt(),
    };
    assert!((left_margin.unwrap() - 20.0 * 2.83464567).abs() < 0.01);
    let top_center = body.regions.get("top-center").expect("top-center region");
    assert_eq!(top_center.side, Some(RegionSide::Before));
    assert_eq!(top_center.alignment, Some(Alignment::Center));
    let bottom_right = body
        .regions
        .get("bottom-right")
        .expect("bottom-right region");
    assert_eq!(bottom_right.side, Some(RegionSide::After));
    assert_eq!(bottom_right.alignment, Some(Alignment::Right));
    let footnote = body.regions.get("footnote").expect("footnote region");
    assert_eq!(footnote.side, Some(RegionSide::Footnote));
    assert_eq!(footnote.extent, Some(Length::Float(30.0)));
    let first = masters.get("body:first").expect("body:first");
    assert_eq!(first.size, PageSize::Named(PageSizeName::A4));
    let first_top = match &first.margins {
        Margins::Edges(edges) => edges.top.clone().and_then(|v| v.as_pt()),
        Margins::Single(length) => length.as_pt(),
    };
    assert_eq!(first_top, Some(0.0));
    assert_eq!(
        first.regions.get("top-center").unwrap().alignment,
        Some(Alignment::Center)
    );
    let chapter_left = masters.get("chapter:left").expect("chapter:left");
    match &chapter_left.size {
        PageSize::Custom(size) => {
            assert!((size.width - 595.276).abs() < 0.01);
            assert!((size.height - 419.528).abs() < 0.01);
        }
        other => panic!("expected landscape A5 custom size, got {other:?}"),
    }
    let columns = chapter_left.columns.as_ref().expect("chapter:left columns");
    assert_eq!(columns.count, 2);
    assert_eq!(columns.gap, Some(Length::Float(10.0)));
    // Named page referenced by `page: chapter` exists with inherited margins.
    assert!(masters.contains_key("chapter"));
    // Running content for the base page and the :first page selector.
    let extra = &generated(&compiled).extra;
    let running = extra
        .get("running_content")
        .and_then(Value::as_object)
        .expect("running_content");
    assert_eq!(
        running["body"]["top-center"]["parts"][0]["value"],
        Value::String("Title".to_string())
    );
    assert_eq!(
        running["body:first"]["top-center"]["parts"][0],
        serde_json::json!({"kind": "string", "name": "title"})
    );
    let bottom_parts = &running["body"]["bottom-right"]["parts"];
    assert_eq!(bottom_parts.as_array().unwrap().len(), 3);
    assert_eq!(bottom_parts[0]["kind"], "counter");
    assert_eq!(bottom_parts[0]["name"], "page");
    assert_eq!(bottom_parts[2]["name"], "pages");
    // Generated counters from counter(page)/counter(pages).
    let generated = generated(&compiled);
    let counters = generated.counters.as_ref().expect("counters");
    assert!(counters.iter().any(|counter| counter.name == "page"));
    assert!(counters.iter().any(|counter| counter.name == "pages"));
    let string_sets = generated.string_set.as_ref().expect("string_set");
    assert_eq!(string_sets.len(), 1);
    assert_eq!(string_sets[0].name, "section");
    assert_eq!(string_sets[0].selector.to_string(), "h1");
    assert_eq!(string_sets[0].value, None);
    let bookmarks = generated.bookmarks.as_ref().expect("bookmarks");
    assert_eq!(bookmarks.len(), 1);
    assert_eq!(bookmarks[0].selector.to_string(), "h1");
    assert_eq!(bookmarks[0].level, Some(1));
    assert_eq!(bookmarks[0].label.as_deref(), Some("content()"));
    assert!(has_stream(&compiled, Flow::Footnote));
    assert_eq!(
        style(&compiled, "h1").extra.get("page"),
        Some(&Value::String("chapter".to_string()))
    );
}

#[test]
fn generated_content_counters_targets_and_leader() {
    let css = r#"
        @page {
            @bottom-center { content: leader(dotted) counter(page); }
            @top-right { content: target-counter(attr(href), page, lower-roman); }
        }
        h1 {
            string-set: chapter "Chapter";
            counter-reset: section 2;
            counter-increment: section;
            bookmark-level: 2;
        }
        a { content: target-counter(attr(href), page); float: footnote; }
    "#;
    let compiled = compile(css);
    let generated = generated(&compiled);
    let counters = generated.counters.as_ref().expect("counters");
    let section = counters
        .iter()
        .find(|counter| counter.name == "section")
        .expect("section counter");
    assert_eq!(section.initial, Some(2));
    assert!(counters.iter().any(|counter| counter.name == "page"));
    let increments = generated
        .extra
        .get("counter_increments")
        .and_then(Value::as_array)
        .expect("counter_increments");
    assert_eq!(increments[0]["name"], "section");
    assert_eq!(increments[0]["increment"], 1);
    let strings = generated.string_set.as_ref().expect("string_set");
    assert_eq!(strings[0].name, "chapter");
    assert_eq!(strings[0].value.as_deref(), Some("Chapter"));
    let targets = generated.targets.as_ref().expect("targets");
    assert_eq!(targets.len(), 2);
    let margin_target = targets
        .iter()
        .find(|target| target.name == "top-right")
        .expect("margin target");
    assert_eq!(margin_target.selector.to_string(), "body");
    assert_eq!(
        margin_target.extra.get("attribute"),
        Some(&Value::String("href".to_string()))
    );
    assert_eq!(
        margin_target.extra.get("counter"),
        Some(&Value::String("page".to_string()))
    );
    assert_eq!(
        margin_target.extra.get("format"),
        Some(&Value::String("lower-roman".to_string()))
    );
    let link_target = targets
        .iter()
        .find(|target| target.name == "link")
        .expect("link target");
    assert_eq!(link_target.selector.to_string(), "link");
    assert_eq!(
        link_target.extra.get("attribute"),
        Some(&Value::String("href".to_string()))
    );
    let bookmarks = generated.bookmarks.as_ref().expect("bookmarks");
    assert_eq!(bookmarks[0].selector, Selector::from_str("h1").unwrap());
    assert_eq!(bookmarks[0].level, Some(2));
    let running = generated
        .extra
        .get("running_content")
        .and_then(Value::as_object)
        .expect("running_content");
    let parts = running["body"]["bottom-center"]["parts"]
        .as_array()
        .expect("parts");
    assert_eq!(
        parts[0],
        serde_json::json!({"kind": "leader", "value": "dotted"})
    );
    assert_eq!(parts[1]["kind"], "counter");
    assert_eq!(parts[1]["name"], "page");
    assert!(has_stream(&compiled, Flow::Footnote));
    let footnote_region = body_master(&compiled)
        .regions
        .get("footnote")
        .expect("footnote region");
    assert_eq!(footnote_region.side, Some(RegionSide::Footnote));
    assert_eq!(
        style(&compiled, "a").extra.get("float"),
        Some(&Value::String("footnote".to_string()))
    );
}

#[test]
fn text_properties_logical_properties_and_writing_mode() {
    let css = r#"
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
        }
        h2 { line-height: 18pt; }
    "#;
    let compiled = compile(css);
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let paragraph = style(&compiled, "p");
    assert_eq!(paragraph.font.as_deref(), Some("Times New Roman"));
    assert_eq!(paragraph.size, Some(Length::Float(11.0)));
    assert_eq!(paragraph.leading, Some(Length::Float(16.5)));
    assert_eq!(paragraph.color.as_deref(), Some("#111111"));
    assert_eq!(paragraph.background_color.as_deref(), Some("#eeeeee"));
    assert_eq!(paragraph.font_weight, Some(FontWeight::Number(700.0)));
    assert_eq!(paragraph.font_style, Some(FontStyle::Italic));
    assert_eq!(paragraph.align, Some(Alignment::Left));
    assert_eq!(paragraph.decoration, Some(DecorationKind::Underline));
    assert_eq!(
        paragraph.indent,
        Some(arrolio::common::Indent::Length(Length::Float(12.0)))
    );
    let space = paragraph.space.as_ref().expect("space");
    assert_eq!(space.before, Some(Length::Float(7.0)));
    assert_eq!(space.after, Some(Length::Float(4.0)));
    let breaks = paragraph.breaks.as_ref().expect("breaks");
    assert_eq!(breaks.before, Some(BreakValue::Page));
    assert_eq!(breaks.after, Some(BreakValue::Avoid));
    assert_eq!(breaks.inside, Some(BreakValue::Avoid));
    let keep = paragraph.keep.as_ref().expect("keep");
    assert_eq!(keep.with_next, Some(true));
    assert_eq!(keep.together, Some(true));
    assert_eq!(keep.widows, Some(2));
    assert_eq!(keep.orphans, Some(3));
    assert_eq!(paragraph.writing_mode, Some(WritingMode::TbRl));
    assert_eq!(paragraph.text_orientation, Some(TextOrientation::Upright));
    assert_eq!(
        paragraph.text_combine_upright,
        Some(TextCombineUpright::All)
    );
    let extra = &paragraph.extra;
    assert_eq!(
        extra.get("text_transform"),
        Some(&Value::String("uppercase".to_string()))
    );
    assert_eq!(
        extra.get("letter_spacing").and_then(Value::as_f64),
        Some(0.5)
    );
    assert_eq!(extra.get("word_spacing").and_then(Value::as_f64), Some(2.0));
    assert_eq!(extra.get("margin_left").and_then(Value::as_f64), Some(10.0));
    assert!(!extra.contains_key("text_orientation"));
    assert!(!extra.contains_key("text_combine_upright"));
    assert_eq!(
        extra.get("inline_size").and_then(Value::as_f64),
        Some(100.0)
    );
    assert_eq!(extra.get("block_size").and_then(Value::as_f64), Some(200.0));
    assert_eq!(
        extra.get("inset_inline_start").and_then(Value::as_f64),
        Some(5.0)
    );
    assert!(!extra.contains_key("margin_right"));
    assert_eq!(style(&compiled, "h2").leading, Some(Length::Float(18.0)));
}

#[test]
fn root_columns_page_floats_and_footnotes() {
    let css = r#"
        body { column-count: 2; column-gap: 18pt; }
        figure { float: top; }
        p { float: footnote; }
    "#;
    let compiled = compile(css);
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let columns = body_master(&compiled)
        .columns
        .as_ref()
        .expect("root columns");
    assert_eq!(columns.count, 2);
    assert_eq!(columns.gap, Some(Length::Float(18.0)));
    assert_eq!(
        style(&compiled, "figure").extra.get("float"),
        Some(&Value::String("top".to_string()))
    );
    assert!(has_stream(&compiled, Flow::Float));
    assert_eq!(
        style(&compiled, "p").extra.get("float"),
        Some(&Value::String("footnote".to_string()))
    );
    assert!(has_stream(&compiled, Flow::Footnote));
    let streams = compiled.layout_spec.streams.as_ref().expect("streams");
    assert!(streams.iter().any(|stream| stream.flow == Flow::Float
        && stream.target == StreamTarget::Name("body".to_string())));
    let footnote = body_master(&compiled)
        .regions
        .get("footnote")
        .expect("footnote region");
    assert_eq!(footnote.side, Some(RegionSide::Footnote));
}

#[test]
fn at_rules_media_supports_and_font_face() {
    let css = r#"
        @font-face {
            font-family: "Custom";
            src: url("custom.woff2");
            font-weight: 700;
        }
        @media print { p { color: #111111; } }
        @media screen { p { color: red; } }
        @supports (display: block) { h1 { font-size: 14pt; } }
        @keyframes spin { from { opacity: 0; } }
    "#;
    let compiled = compile(css);
    let faces = generated(&compiled)
        .extra
        .get("font_faces")
        .and_then(Value::as_array)
        .expect("font_faces");
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0]["family"], "Custom");
    assert_eq!(faces[0]["src"], "url(\"custom.woff2\")");
    assert_eq!(faces[0]["weight"], "700");
    assert_eq!(style(&compiled, "p").color.as_deref(), Some("#111111"));
    assert_eq!(style(&compiled, "h1").size, Some(Length::Float(14.0)));
    assert_eq!(
        diagnostics_codes(&compiled),
        vec!["ARO-CSS-002", "ARO-CSS-002"]
    );
}

#[test]
fn compiled_layout_spec_validates_against_schema() {
    let css = r#"
        @font-face { font-family: "Custom"; src: url("custom.woff2"); }
        @page {
            size: A4;
            margin: 20mm;
            bleed: 3mm;
            marks: crop cross;
            @top-center { content: "Title" string(title); font-size: 9pt; }
            @bottom-right { content: counter(page) " / " counter(pages); }
            @footnote { height: 30pt; }
        }
        @page :first { margin: 0; }
        @page chapter:left { size: A5 landscape; }
        body { column-count: 2; column-gap: 18pt; font-family: "Serif"; color: #111111; }
        h1 {
            string-set: title content();
            bookmark-level: 1;
            bookmark-label: content();
            counter-reset: section 0;
            page: chapter;
        }
        p { font-size: 11pt; line-height: 1.4; text-indent: 12pt; margin-top: 6pt; }
        a { content: target-counter(attr(href), page); }
        figure { float: top; }
        p.footnote { float: footnote; }
        @media print { p { color: #222222; } }
    "#;
    let compiled = compile(css);
    let value = serde_json::to_value(&compiled.layout_spec).expect("serializes");
    schema::validate("layoutspec", &value).expect("valid layout spec");
    let marks = generated(&compiled)
        .extra
        .get("page_marks")
        .and_then(Value::as_object)
        .expect("page_marks");
    assert_eq!(marks["body"], serde_json::json!(["crop", "cross"]));
    let bleed = body_master(&compiled).bleed.as_ref().expect("bleed");
    match bleed {
        Margins::Single(length) => {
            assert!((length.as_pt().unwrap() - 3.0 * 2.83464567).abs() < 0.01);
        }
        other => panic!("expected single bleed, got {other:?}"),
    }
}

#[test]
fn text_orientation_and_combine_upright_compile_to_typed_style_fields() {
    let compiled = compile(
        r#"
        p {
            writing-mode: vertical-rl;
            text-orientation: sideways-right;
            text-combine-upright: digits 2;
        }
        h2 { text-combine-upright: all; }
        h3 { text-orientation: mixed; text-combine-upright: none; }
    "#,
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let paragraph = style(&compiled, "p");
    assert_eq!(paragraph.writing_mode, Some(WritingMode::TbRl));
    assert_eq!(paragraph.text_orientation, Some(TextOrientation::Sideways));
    assert_eq!(
        paragraph.text_combine_upright,
        Some(TextCombineUpright::Digits(2))
    );
    assert_eq!(
        style(&compiled, "h2").text_combine_upright,
        Some(TextCombineUpright::All)
    );
    let h3 = style(&compiled, "h3");
    assert_eq!(h3.text_orientation, Some(TextOrientation::Mixed));
    assert_eq!(h3.text_combine_upright, None);
}

#[test]
fn page_counters_resolve_pages_and_counter_increment() {
    use arrolio::flow_context::HeadingEntry;
    use arrolio::resolver::{resolve_page_counters, resolve_page_counters_with_headings};

    let css = r#"
        @page {
            @bottom-right { content: counter(page) " of " counter(pages); }
        }
        h1 { counter-reset: section 0; counter-increment: section; }
    "#;
    let compiled = compile(css);
    let generated = generated(&compiled);
    let headings = vec![
        HeadingEntry::new("One", 1, 1),
        HeadingEntry::new("Two", 1, 2),
        HeadingEntry::new("Three", 1, 3),
    ];
    let pages = resolve_page_counters_with_headings(Some(generated), &headings, 3);
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0]["page"], "1");
    assert_eq!(pages[0]["pages"], "3");
    assert_eq!(pages[0]["section"], "1");
    assert_eq!(pages[1]["page"], "2");
    assert_eq!(pages[1]["pages"], "3");
    assert_eq!(pages[1]["section"], "2");
    assert_eq!(pages[2]["page"], "3");
    assert_eq!(pages[2]["pages"], "3");
    assert_eq!(pages[2]["section"], "3");

    let without_headings = resolve_page_counters(Some(generated), 3);
    assert_eq!(without_headings[0]["pages"], "3");
    assert_eq!(without_headings[0]["section"], "0");

    let styled = compile(
        r#"
        @page { @bottom-center { content: counter(section, lower-roman); } }
        h1 { counter-increment: section; }
    "#,
    );
    let styled_pages = resolve_page_counters_with_headings(
        styled.layout_spec.generated.as_ref(),
        &[
            HeadingEntry::new("One", 1, 1),
            HeadingEntry::new("Two", 1, 2),
        ],
        2,
    );
    assert_eq!(styled_pages[0]["section"], "i");
    assert_eq!(styled_pages[1]["section"], "ii");
}
