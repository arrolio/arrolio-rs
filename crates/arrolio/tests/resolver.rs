use std::collections::BTreeMap;
use std::path::PathBuf;

use arrolio::common::{Direction, Length};
use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;
use arrolio::diagnostics::{DiagnosticSource, DiagnosticStage, Severity};
use arrolio::engine::{layout_flowables, layout_flowables_with_context};
use arrolio::flow_context::{FlowContext, HeadingEntry};
use arrolio::flowables::{
    Flowable, HeadingFlowable, PageBreak, PageSequenceStart, TextFlowable, TextStyle,
};
use arrolio::layoutspec::{
    CounterSpec, Generated, LayoutSpec, Margins, PageMaster, PageSize, PageSizeName, RegionSpec,
    Selector, StringSetSpec, TargetSpec,
};
use arrolio::psm::{BoxItem, DocumentInfo, LayoutDocument, Run, TextBlock};
use arrolio::resolver::{resolve_layout, ResolutionState, DEFAULT_MAX_PASSES};
use arrolio::textlayout::ParagraphRun;

fn sample_flavor_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flavors/sample")
}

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

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Resolver test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn paragraph(text: &str) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(text, 12.0)],
        TextStyle::default(),
    ))
}

fn anchored_paragraph(text: &str, anchor_id: &str) -> Flowable {
    Flowable::Text(
        TextFlowable::new(vec![ParagraphRun::plain(text, 12.0)], TextStyle::default())
            .with_anchor_id(anchor_id),
    )
}

fn block_text(block: &TextBlock) -> String {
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

fn page_texts(document: &LayoutDocument, page_number: u32) -> Vec<String> {
    let Some(page) = document
        .pages
        .iter()
        .find(|page| page.number == page_number)
    else {
        return Vec::new();
    };
    page.regions
        .iter()
        .filter(|region| region.name == "body")
        .flat_map(|region| region.items.iter())
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(block_text(block)),
            _ => None,
        })
        .collect()
}

fn preface_texts(document: &LayoutDocument, context: &FlowContext) -> Vec<String> {
    let preface_pages: Vec<u32> = context
        .pages
        .iter()
        .filter(|page| page.role == "preface")
        .map(|page| page.number)
        .collect();
    let mut texts = Vec::new();
    for page_number in preface_pages {
        texts.extend(page_texts(document, page_number));
    }
    texts
}

fn xml_with_sections(count: usize) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Resolver test</title>
    <docidentifier>TEST 1</docidentifier>
  </bibdata>
  <preface>
    <clause id="pref1">
      <fmt-title depth="1"><semx element="title">Foreword</semx></fmt-title>
      <p>Preface body.</p>
    </clause>
  </preface>
  <sections>
"#,
    );
    for index in 1..=count {
        xml.push_str(&format!(
            r#"    <clause id="c{index}">
      <fmt-title depth="1">
        <semx element="autonum">{index}</semx><tab/>
        <semx element="title">Section {index}</semx>
      </fmt-title>
      <p>Body of section {index}.</p>
    </clause>
"#
        ));
    }
    xml.push_str("  </sections>\n</doc>\n");
    xml
}

#[test]
fn resolver_converges_when_toc_page_numbers_shift_pagination() {
    let pipeline = ConfigDrivenPipeline::new(sample_flavor_dir()).expect("pipeline loads");
    assert_eq!(pipeline.max_passes, DEFAULT_MAX_PASSES);
    let xml = xml_with_sections(55);
    let outcome = pipeline
        .layout_with_resolution(&xml, &Metadata::new())
        .expect("layout resolves");

    assert!(outcome.convergence.converged, "resolver converged");
    assert!(outcome.is_stable());
    assert!(outcome.convergence.passes >= 2);
    assert_eq!(
        outcome.convergence.page_counts.len(),
        outcome.convergence.passes as usize
    );
    let first = outcome.convergence.page_counts.first().copied();
    let last = outcome.convergence.page_counts.last().copied();
    assert_ne!(first, last, "ToC lines must shift pagination");
    assert!(
        outcome
            .document
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code != "ARO-ENGINE-004"),
        "no non-convergence diagnostic: {:?}",
        outcome.document.diagnostics
    );

    let entries = &outcome.context.heading_entries;
    let target = entries
        .iter()
        .find(|entry| entry.title == "Section 55")
        .expect("section 55 heading recorded");
    assert_eq!(
        outcome.target_page("c55"),
        Some(target.page_number),
        "target page map tracks the shifted heading"
    );

    // The ToC line displayed for the heading carries its final page number.
    let texts = preface_texts(&outcome.document, &outcome.context);
    let index = texts
        .iter()
        .position(|text| text == &target.title)
        .unwrap_or_else(|| panic!("ToC title {:?} not found in {texts:?}", target.title));
    let number = target.number.as_deref().unwrap_or("");
    assert_eq!(
        texts.get(index.wrapping_sub(1)).map(String::as_str),
        Some(number),
        "ToC label precedes the heading title"
    );
    assert_eq!(
        texts.get(index + 1).map(String::as_str),
        Some(target.page_number.to_string().as_str()),
        "ToC page number matches the final heading page"
    );

    // Running the resolver again yields an identical document and record.
    let second = pipeline
        .layout_with_resolution(&xml, &Metadata::new())
        .expect("second layout resolves");
    assert_eq!(second.document, outcome.document);
    assert_eq!(second.convergence, outcome.convergence);
    assert_eq!(second.state, outcome.state);
}

#[test]
fn resolver_reports_aro_engine_004_when_passes_do_not_converge() {
    let base = layout_flowables(
        &master(),
        "body",
        &[paragraph("stable body")],
        document_info(),
        None,
    );
    let outcome = resolve_layout(4, ResolutionState::default(), |_state, pass| {
        let mut context = FlowContext::new();
        context.page_count = Some(1);
        context.heading_entries.push(HeadingEntry::new(
            "Oscillating",
            1,
            if pass % 2 == 1 { 1 } else { 2 },
        ));
        Ok((base.clone(), context))
    })
    .expect("resolver returns a document even without convergence");

    assert!(!outcome.convergence.converged);
    assert_eq!(outcome.convergence.passes, 4);
    assert_eq!(outcome.convergence.max_passes, 4);
    assert_eq!(outcome.convergence.page_counts, vec![1, 1, 1, 1]);
    let diagnostic = outcome
        .document
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-ENGINE-004")
        .expect("ARO-ENGINE-004 appended");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(diagnostic.message.contains("did not converge"));
    match &diagnostic.source {
        Some(DiagnosticSource::Structured(source)) => {
            assert_eq!(source.stage, Some(DiagnosticStage::Engine));
            assert_eq!(source.extra.get("passes").and_then(|v| v.as_u64()), Some(4));
            assert_eq!(
                source.extra.get("max_passes").and_then(|v| v.as_u64()),
                Some(4)
            );
        }
        other => panic!("expected structured diagnostic source, got {other:?}"),
    }
}

#[test]
fn resolver_requires_two_passes_for_a_stable_state() {
    let base = layout_flowables(
        &master(),
        "body",
        &[paragraph("stable body")],
        document_info(),
        None,
    );
    let outcome = resolve_layout(1, ResolutionState::default(), |_state, _pass| {
        let mut context = FlowContext::new();
        context.page_count = Some(1);
        context
            .heading_entries
            .push(HeadingEntry::new("Stable", 1, 1));
        Ok((base.clone(), context))
    })
    .expect("resolver returns document");
    assert!(!outcome.convergence.converged);
    assert_eq!(outcome.convergence.passes, 1);
    assert!(outcome
        .document
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "ARO-ENGINE-004"));
}

#[test]
fn resolver_target_page_numbers_feed_the_next_pass() {
    let heading = HeadingFlowable::new("Chapter", TextStyle::default())
        .with_level(1)
        .with_number("1")
        .with_id("chap-1");
    let outcome = resolve_layout(
        DEFAULT_MAX_PASSES,
        ResolutionState::default(),
        |state, _pass| {
            let mut flowables = vec![
                Flowable::Heading(heading.clone()),
                Flowable::PageBreak(PageBreak::new()),
                anchored_paragraph("marker body", "marker-id"),
            ];
            if let Some(page) = state.target_page("marker-id") {
                flowables.push(paragraph(&format!("See page {page}")));
            }
            let mut context = FlowContext::new();
            let document = layout_flowables_with_context(
                &master(),
                "body",
                &flowables,
                document_info(),
                None,
                &mut context,
            );
            Ok((document, context))
        },
    )
    .expect("resolver converges");

    assert!(outcome.convergence.converged);
    assert_eq!(outcome.convergence.passes, 2);
    assert_eq!(outcome.target_page("marker-id"), Some(2));
    assert_eq!(outcome.target_page("chap-1"), Some(1));
    let page_two = page_texts(&outcome.document, 2);
    assert!(
        page_two.iter().any(|text| text == "See page 2"),
        "{page_two:?}"
    );
}

fn generated_layout_spec() -> LayoutSpec {
    let mut regions = BTreeMap::new();
    regions.insert(
        "before".to_string(),
        RegionSpec {
            name: "before".to_string(),
            side: None,
            extent: Some(Length::Float(24.0)),
            margin: None,
            alignment: None,
        },
    );
    regions.insert(
        "after".to_string(),
        RegionSpec {
            name: "after".to_string(),
            side: None,
            extent: Some(Length::Float(24.0)),
            margin: None,
            alignment: None,
        },
    );
    let page_master = PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(Length::Integer(72)),
        bleed: None,
        regions,
        columns: None,
        character_grid: None,
        furniture: None,
    };
    let mut page_masters = BTreeMap::new();
    page_masters.insert("body".to_string(), page_master);
    LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters,
        styles: None,
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: Some(Generated {
            counters: Some(vec![CounterSpec {
                name: "page".to_string(),
                style: Some("lower-roman".to_string()),
                initial: None,
            }]),
            string_set: Some(vec![StringSetSpec {
                name: "section-title".to_string(),
                selector: "heading".parse::<Selector>().expect("selector parses"),
                value: None,
            }]),
            targets: Some(vec![TargetSpec {
                name: "first-section".to_string(),
                selector: "heading".parse::<Selector>().expect("selector parses"),
                extra: Default::default(),
            }]),
            bookmarks: None,
            index: None,
            extra: Default::default(),
        }),
        layers: None,
        hierarchy: None,
        publication: None,
    }
}

#[test]
fn string_set_and_counters_resolve_into_page_furniture() {
    let spec = generated_layout_spec();
    let flowables = vec![
        Flowable::PageSequence(
            PageSequenceStart::new("body")
                .with_header_template("string(section-title)")
                .with_footer_template("counter(page)")
                .with_footer_align(arrolio::common::Alignment::Center),
        ),
        Flowable::Heading(
            HeadingFlowable::new("Introduction", TextStyle::default())
                .with_level(1)
                .with_number("1")
                .with_id("sec-1"),
        ),
        Flowable::PageBreak(PageBreak::new()),
        paragraph("body one"),
        Flowable::PageBreak(PageBreak::new()),
        Flowable::Heading(
            HeadingFlowable::new("Scope", TextStyle::default())
                .with_level(2)
                .with_number("1.1")
                .with_id("sec-2"),
        ),
        Flowable::PageBreak(PageBreak::new()),
        paragraph("body two"),
    ];
    let mut context = FlowContext::new();
    let document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        Some(&spec),
        &mut context,
    );
    assert_eq!(document.pages.len(), 4);
    assert_eq!(context.pages.len(), 4);

    let string_on = |index: usize| context.pages[index].strings.get("section-title").cloned();
    assert_eq!(string_on(0).as_deref(), Some("1 Introduction"));
    assert_eq!(string_on(1).as_deref(), Some("1 Introduction"));
    assert_eq!(string_on(2).as_deref(), Some("1.1 Scope"));
    assert_eq!(string_on(3).as_deref(), Some("1.1 Scope"));
    assert_eq!(
        context.pages[0].header_text.as_deref(),
        Some("1 Introduction")
    );
    assert_eq!(context.pages[2].header_text.as_deref(), Some("1.1 Scope"));
    assert_eq!(context.pages[0].footer_text.as_deref(), Some("i"));
    assert_eq!(context.pages[3].footer_text.as_deref(), Some("iv"));

    let counter = |index: usize| context.pages[index].counters.get("page").cloned();
    assert_eq!(counter(0).as_deref(), Some("i"));
    assert_eq!(counter(1).as_deref(), Some("ii"));
    assert_eq!(counter(2).as_deref(), Some("iii"));
    assert_eq!(counter(3).as_deref(), Some("iv"));

    assert_eq!(context.target_page("sec-1"), Some(1));
    assert_eq!(context.target_page("sec-2"), Some(3));
    assert_eq!(context.target_page("first-section"), Some(1));
}

#[test]
fn flavor_layout_spec_loader_reads_generated_section() {
    let spec = arrolio::layout_spec::Loader::load_yaml(
        "page_templates:\n  body:\n    page_size: A4\n\
         styles:\n  body:\n    font_name: Helvetica\n\
         generated:\n  string_set:\n    - name: section-title\n      selector: heading\n\
         \x20 counters:\n    - name: page\n      style: decimal\n",
    )
    .expect("layout spec loads");
    let generated = spec.generated.expect("generated parsed");
    let string_set = generated.string_set.expect("string_set parsed");
    assert_eq!(string_set.len(), 1);
    assert_eq!(string_set[0].name, "section-title");
    assert_eq!(string_set[0].selector.to_string(), "heading");
    let counters = generated.counters.expect("counters parsed");
    assert_eq!(counters[0].name, "page");
}

#[test]
fn resolver_outcome_keeps_empty_diagnostics_for_a_plain_document() {
    let outcome = resolve_layout(
        DEFAULT_MAX_PASSES,
        ResolutionState::default(),
        |_state, _pass| {
            let mut context = FlowContext::new();
            let document = layout_flowables_with_context(
                &master(),
                "body",
                &[paragraph("plain body")],
                document_info(),
                None,
                &mut context,
            );
            Ok((document, context))
        },
    )
    .expect("plain document resolves");
    assert!(outcome.convergence.converged);
    assert_eq!(outcome.convergence.passes, 2);
    assert!(outcome.document.diagnostics.is_empty());
}
