use std::collections::BTreeMap;

use arrolio::common::{Alignment, Direction, Length};
use arrolio::engine::layout_text;
use arrolio::flowables::{LineBreak, TextFlowable, TextStyle};
use arrolio::language::{parse_psm, print_psm};
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::metanorma::to_flowables;
use arrolio::pps::lower_psm;
use arrolio::psm::DocumentInfo;

const SAMPLE_XML: &str = r#"
<?xml version="1.0" encoding="UTF-8"?>
<metanorma xmlns="https://www.metanorma.org/ns/standoc" type="presentation">
  <title>Sample Document</title>
  <sections>
    <clause id="c1">
      <title>Scope</title>
      <p>This is <b>bold</b> and <i>italic</i> text.</p>
      <clause id="c1-1">
        <title>Nested clause</title>
        <p>Nested   paragraph
          with whitespace.</p>
        <ul>
          <li>First item</li>
          <li>Second <em>item</em></li>
        </ul>
      </clause>
    </clause>
    <clause id="c2">
      <title>Terms</title>
      <ol>
        <li>One</li>
        <li>Two</li>
      </ol>
    </clause>
    <clause id="c3">
      <fmt-title>Fallback heading</fmt-title>
      <p>Body paragraph.</p>
    </clause>
  </sections>
</metanorma>
"#;

fn base_style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 12.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        margin_top: 0.0,
        margin_bottom: 0.0,
        widows: 1,
        line_break: LineBreak::Greedy,
    }
}

fn master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(Length::Integer(72)),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: None,
    }
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Sample Document".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn flowable_text(flowable: &TextFlowable) -> String {
    flowable
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect::<Vec<_>>()
        .join("")
}

fn texts(flowables: &[TextFlowable]) -> Vec<String> {
    flowables.iter().map(flowable_text).collect()
}

#[test]
fn maps_title_headings_paragraphs_and_lists_in_order() {
    let build = to_flowables(SAMPLE_XML, &base_style()).expect("adapts");
    assert!(build.diagnostics.is_empty());

    let texts = texts(&build.flowables);
    assert_eq!(
        texts,
        vec![
            "Sample Document",
            "Scope",
            "This is bold and italic text.",
            "Nested clause",
            "Nested paragraph with whitespace.",
            "• First item",
            "• Second item",
            "Terms",
            "1. One",
            "2. Two",
            "Fallback heading",
            "Body paragraph.",
        ]
    );

    let flowables = &build.flowables;
    let title = &flowables[0];
    assert_eq!(title.style.font_name, "Times-Bold");
    assert_eq!(title.style.font_size, 18.0);

    let scope = &flowables[1];
    assert_eq!(scope.style.font_name, "Times-Bold");
    assert_eq!(scope.style.font_size, 14.0);
    assert_eq!(scope.anchor_id.as_deref(), Some("c1"));

    let paragraph = &flowables[2];
    assert_eq!(paragraph.style.font_name, "Times-Roman");
    assert_eq!(paragraph.style.font_size, 12.0);
    assert_eq!(paragraph.style.align, Alignment::Left);

    let nested = &flowables[3];
    assert_eq!(nested.style.font_name, "Times-Bold");
    assert!(nested.style.font_size < scope.style.font_size);
    assert!(nested.style.font_size > 12.0);
    assert_eq!(nested.anchor_id.as_deref(), Some("c1-1"));

    let nested_list = &flowables[5];
    assert_eq!(nested_list.style.font_name, "Times-Roman");
    assert_eq!(nested_list.style.font_size, 12.0);

    let fallback = &flowables[10];
    assert_eq!(fallback.style.font_name, "Times-Bold");
    assert_eq!(fallback.style.font_size, 14.0);
}

#[test]
fn descends_unknown_wrappers_and_decodes_xml_markup() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- comment before root -->
<mm:metanorma xmlns:mm="https://www.metanorma.org/ns/standoc">
  <mm:bibdata>
    <mm:title>Metadata title</mm:title>
  </mm:bibdata>
  <mm:sections>
    <mm:clause id="s1">
      <mm:title>R&amp;D</mm:title>
      <mm:p>Tom &amp; Jerry &lt;3 &#x2014; &#x3c;tag&gt;</mm:p>
      <mm:note><mm:p>Inside note</mm:p></mm:note>
      <mm:aside>Loose text</mm:aside>
      <mm:ul>
        <mm:li>Nested <mm:em>emphasis</mm:em></mm:li>
      </mm:ul>
    </mm:clause>
  </mm:sections>
</mm:metanorma>"#;

    let build = to_flowables(xml, &base_style()).expect("adapts");
    let texts = texts(&build.flowables);
    assert_eq!(
        texts,
        vec![
            "R&D",
            "Tom & Jerry <3 — <tag>",
            "Inside note",
            "Loose text",
            "• Nested emphasis",
        ]
    );
    assert!(!texts.iter().any(|text| text.contains("Metadata title")));
}

#[test]
fn rejects_xml_without_a_root_element() {
    assert!(to_flowables("not xml", &base_style()).is_err());
    assert!(to_flowables("", &base_style()).is_err());
}

#[test]
fn flowables_lay_out_to_psm_and_lower_to_pps() {
    let build = to_flowables(SAMPLE_XML, &base_style()).expect("adapts");
    let document = layout_text(&master(), "body", &build.flowables, document_info());
    assert!(!document.pages.is_empty());

    let printed = print_psm(&document).expect("prints PSM");
    let parsed = parse_psm(&printed).expect("parses PSM");
    assert_eq!(parsed, document);

    let pps = lower_psm(&document);
    assert_eq!(pps.len(), document.pages.len());
    assert!(!pps.is_empty());
}

#[test]
fn oiml_fixture_builds_flowables_and_pages_when_present() {
    let path =
        "/Users/mulgogi/src/mn/mn-samples-oiml/_site/documents/r060/1/document.presentation.xml";
    let Ok(xml) = std::fs::read_to_string(path) else {
        return;
    };
    let build = to_flowables(&xml, &base_style()).expect("adapts OIML fixture");
    assert!(!build.flowables.is_empty());
    let document = layout_text(&master(), "body", &build.flowables, document_info());
    assert!(!document.pages.is_empty());
}
