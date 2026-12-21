use std::path::PathBuf;

use serde_json::{json, Value};

use arrolio::content_model::{
    BaselineShift, Document, InlineRun, Node, Paragraph, Section, Table, TermEntry,
};
use arrolio::error::ModelError;
use arrolio::generic_adapter::GenericAdapter;

fn fixture_path(flavor: &str, file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors")
        .join(flavor)
        .join(file)
}

fn meta_str<'a>(document: &'a Document, key: &str) -> Option<&'a str> {
    document.metadata.get(key).and_then(Value::as_str)
}

fn joined(runs: &[InlineRun]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

fn find_paragraph(section: &Section) -> &Paragraph {
    section
        .children
        .iter()
        .find_map(|node| match node {
            Node::Paragraph(paragraph) => Some(paragraph),
            _ => None,
        })
        .expect("section has a paragraph")
}

fn base_rules() -> Value {
    json!({
        "metadata": { "root": "bibdata", "fields": { "docidentifier": "docidentifier" } },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "p": { "content_type": "paragraph" },
            "table": { "content_type": "table" },
            "figure": { "content_type": "figure" },
            "ul": { "content_type": "list", "kind": "bullet" },
            "note": { "content_type": "note" }
        },
        "inline_styles": { "strong": "strong", "em": "em" },
        "block_level_elements": ["note", "table", "figure", "clause"],
        "skip_metadata_elements": ["asciimath", "image"],
        "skip_elements": ["title", "fmt-title", "fmt-xref-label"],
        "tab_replacements": { "biblio-tag": " " }
    })
}

#[test]
fn converts_a_minimal_document() {
    let adapter = GenericAdapter::from_value(base_rules()).expect("adapter");
    let xml = r#"
        <root>
          <bibdata><docidentifier>SYN-001</docidentifier></bibdata>
          <sections>
            <clause id="c1">
              <fmt-title depth="1"><semx element="autonum">1</semx><tab/><semx element="title">Intro</semx></fmt-title>
              <p>Hello world</p>
            </clause>
          </sections>
        </root>
    "#;
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(meta_str(&document, "docidentifier"), Some("SYN-001"));
    assert_eq!(document.sections.len(), 1);
    let section = &document.sections[0];
    assert_eq!(section.title.as_deref(), Some("Intro"));
    assert_eq!(section.number.as_deref(), Some("1"));
    assert_eq!(section.level, 1);
    assert_eq!(section.id.as_deref(), Some("c1"));
    assert_eq!(find_paragraph(section).text(), "Hello world");
}

#[test]
fn collects_inline_runs_from_paragraphs() {
    let adapter = GenericAdapter::from_value(base_rules()).expect("adapter");
    let document = adapter
        .convert("<root><sections><clause><p>Test</p></clause></sections></root>")
        .expect("converts");
    let paragraph = find_paragraph(&document.sections[0]);
    assert_eq!(paragraph.inline_runs.len(), 1);
    assert_eq!(paragraph.inline_runs[0].text, "Test");
    assert_eq!(paragraph.inline_runs[0].style_id, "inline");
    assert_eq!(
        paragraph.inline_runs[0].baseline_shift,
        BaselineShift::Normal
    );
    assert_eq!(paragraph.inline_runs[0].font_size_scale, 1.0);
    assert_eq!(paragraph.style_id, "body");
}

#[test]
fn skips_block_level_elements_during_inline_collection() {
    let adapter = GenericAdapter::from_value(base_rules()).expect("adapter");
    let xml = "<root><sections><clause><p>before<note><p>hidden</p></note>after</p></clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let section = &document.sections[0];
    let paragraph = find_paragraph(section);
    assert!(paragraph.text().contains("before"));
    assert!(paragraph.text().contains("after"));
    assert!(!paragraph.text().contains("hidden"));
    // The embedded note is lifted out as a sibling block.
    let note = section
        .children
        .iter()
        .find_map(|node| match node {
            Node::Note(note) => Some(note),
            _ => None,
        })
        .expect("embedded note extracted");
    assert_eq!(note.body_text(), "hidden");
}

#[test]
fn loads_the_sample_adapter_rules_yaml() {
    let path = fixture_path("sample", "adapter_rules.yml");
    let adapter = GenericAdapter::from_path(&path).expect("rules load");
    assert!(adapter.rules().is_object());
    assert!(adapter.rules()["element_mapping"].is_object());
}

#[test]
fn loads_yaml_text_and_attaches_a_layout_spec() {
    let adapter = GenericAdapter::from_yaml(
        "metadata:\n  root: bibdata\n  fields: {}\nsections:\n  container: sections\n",
    )
    .expect("yaml adapter");
    assert!(adapter.layout_spec().is_none());

    let layout_path = fixture_path("sample", "layout_spec.yml");
    let layout_spec = arrolio::layout_spec::Loader::load(layout_path.to_str().expect("utf8 path"))
        .expect("layout spec loads");
    let adapter = adapter.with_layout_spec(layout_spec);
    assert!(adapter.layout_spec().is_some());
}

#[test]
fn heading_number_includes_the_autonum_delimiter() {
    let rules = json!({
        "selectors": { "heading": "fmt-title" },
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": { "clause": { "content_type": "section" } },
        "sections": { "container": "sections" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = r#"
        <root>
          <sections>
            <clause>
              <fmt-title depth="2">
                <span class="fmt-caption-label">
                  <semx element="autonum">2</semx>
                  <span class="fmt-autonum-delim">.</span>
                  <semx element="autonum">1</semx>
                </span>
                <semx element="title">Scope</semx>
              </fmt-title>
              <p>body</p>
            </clause>
          </sections>
          <bibdata/>
        </root>
    "#;
    let document = adapter.convert(xml).expect("converts");
    let section = &document.sections[0];
    assert_eq!(section.number.as_deref(), Some("2.1"));
    assert_eq!(section.title.as_deref(), Some("Scope"));
}

#[test]
fn autonum_only_heading_has_no_title_and_is_not_a_heading() {
    let rules = json!({
        "selectors": { "heading": "fmt-title" },
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": { "clause": { "content_type": "section" } },
        "sections": { "container": "sections" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = r#"
        <root>
          <sections>
            <clause>
              <fmt-title depth="2">
                <span class="fmt-caption-label">
                  <semx element="autonum">2</semx>
                  <span class="fmt-autonum-delim">.</span>
                  <semx element="autonum">1</semx>
                </span>
              </fmt-title>
              <p>body</p>
            </clause>
          </sections>
          <bibdata/>
        </root>
    "#;
    let document = adapter.convert(xml).expect("converts");
    let section = &document.sections[0];
    assert_eq!(section.number.as_deref(), Some("2.1"));
    assert_eq!(section.title, None);
    assert!(!section.heading());
}

#[test]
fn derived_metadata_computes_revision_year_and_edition_label() {
    let rules = json!({
        "metadata": {
            "root": "bibdata",
            "fields": {
                "revision_date": "version",
                "language": "language"
            }
        }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<root><bibdata><version>2021-10-01</version><language current=\"true\">en</language></bibdata></root>";
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(meta_str(&document, "revision_year"), Some("2021"));
    assert_eq!(meta_str(&document, "edition_label"), Some("2021 (E)"));
}

#[test]
fn derived_metadata_sets_edition_label_without_year_when_revision_date_missing() {
    let rules = json!({
        "metadata": {
            "root": "bibdata",
            "fields": { "revision_date": "version", "language": "language" }
        }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let document = adapter
        .convert("<root><bibdata><language current=\"true\">en</language></bibdata></root>")
        .expect("converts");
    assert!(!document.metadata.contains_key("revision_year"));
    assert_eq!(meta_str(&document, "edition_label"), Some("(E)"));
}

#[test]
fn derived_metadata_ignores_non_year_revision_date_prefix() {
    let rules = json!({
        "metadata": {
            "root": "bibdata",
            "fields": { "revision_date": "version", "language": "language" }
        }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let document = adapter
        .convert("<root><bibdata><version>n/a</version><language current=\"true\">en</language></bibdata></root>")
        .expect("converts");
    assert!(!document.metadata.contains_key("revision_year"));
    assert_eq!(meta_str(&document, "edition_label"), Some("(E)"));
}

fn sub_sup_rules() -> Value {
    json!({
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "p": { "content_type": "paragraph" }
        },
        "sections": { "container": "sections" },
        "inline_styles": { "sub": "subscript", "sup": "superscript" }
    })
}

fn paragraph_with(inner: &str) -> Paragraph {
    let adapter = GenericAdapter::from_value(sub_sup_rules()).expect("adapter");
    let xml =
        format!("<root><sections><clause><p>{inner}</p></clause></sections><bibdata/></root>");
    let document = adapter.convert(&xml).expect("converts");
    find_paragraph(&document.sections[0]).clone()
}

#[test]
fn subscript_sets_sub_baseline_and_reduced_scale() {
    let paragraph = paragraph_with("H<sub>2</sub>O");
    let run = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "2")
        .expect("sub run");
    assert_eq!(run.baseline_shift, BaselineShift::Sub);
    assert!(run.font_size_scale < 1.0);
    assert_eq!(run.style_id, "subscript");
}

#[test]
fn superscript_sets_sup_baseline_and_reduced_scale() {
    let paragraph = paragraph_with("x<sup>2</sup>");
    let run = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "2")
        .expect("sup run");
    assert_eq!(run.baseline_shift, BaselineShift::Sup);
    assert!(run.font_size_scale < 1.0);
    assert_eq!(run.style_id, "superscript");
}

#[test]
fn sibling_runs_outside_sub_sup_keep_normal_baseline() {
    let paragraph = paragraph_with("a<sub>b</sub>c");
    let a = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "a")
        .expect("a");
    let c = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "c")
        .expect("c");
    assert_eq!(a.baseline_shift, BaselineShift::Normal);
    assert_eq!(c.baseline_shift, BaselineShift::Normal);
}

#[test]
fn nested_subscripts_compose_scales() {
    let paragraph = paragraph_with("x<sub><sub>y</sub></sub>z");
    let nested = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "y")
        .expect("nested sub run");
    assert_eq!(nested.baseline_shift, BaselineShift::Sub);
    assert!(nested.font_size_scale < 0.7);
    assert_eq!(nested.font_size_scale, 0.49);
}

#[test]
fn locality_reference_replaces_equals_with_space_inside_xref() {
    let rules = json!({
        "metadata": { "root": "bibdata", "fields": { "docidentifier": "docidentifier" } },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "p": { "content_type": "paragraph" }
        },
        "inline_styles": { "fmt-xref": "xref" },
        "selectors": { "paragraph": "p" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<root><bibdata><docidentifier>X</docidentifier></bibdata>\
               <sections><clause><p>See \
               <fmt-xref target=\"X\">clause=5.1.1</fmt-xref> \
               for details.</p></clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let text = find_paragraph(&document.sections[0]).text();
    assert!(text.contains("clause 5.1.1"), "text: {text}");
    assert!(!text.contains("clause=5.1.1"), "text: {text}");
}

fn figure_rules() -> Value {
    json!({
        "metadata": { "root": "bibdata", "fields": { "docidentifier": "docidentifier" } },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "figure": { "content_type": "figure" }
        },
        "selectors": {
            "figure_image": "image",
            "figure_caption": "fmt-name",
            "image_src_attribute": "src",
            "id_attribute": "id"
        },
        "sections": { "container": "sections" }
    })
}

#[test]
fn clause_level_derives_from_dotted_autonumber() {
    let adapter = GenericAdapter::from_value(figure_rules()).expect("adapter");
    let xml = "<root><bibdata><docidentifier>X</docidentifier></bibdata>\
               <sections><clause id=\"c1\"><title>One</title><fmt-title>One</fmt-title>\
               <clause id=\"c2\"><title>Two</title><fmt-title>\
               <semx element=\"autonum\">5.1</semx> Two</fmt-title>\
               <clause id=\"c3\"><title>Three</title><fmt-title>\
               <semx element=\"autonum\">5.1.1</semx> Three</fmt-title></clause>\
               </clause></clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let mut levels: Vec<(String, u32)> = Vec::new();
    fn collect(sections: &[Section], levels: &mut Vec<(String, u32)>) {
        for section in sections {
            levels.push((section.title.clone().unwrap_or_default(), section.level));
            let nested: Vec<Section> = section
                .children
                .iter()
                .filter_map(|node| match node {
                    Node::Section(section) => Some(section.clone()),
                    _ => None,
                })
                .collect();
            collect(&nested, levels);
        }
    }
    collect(&document.sections, &mut levels);
    assert!(levels
        .iter()
        .any(|(title, level)| title == "Two" && *level == 2));
    assert!(levels
        .iter()
        .any(|(title, level)| title == "Three" && *level == 3));
}

#[test]
fn inline_svg_image_extracts_payload_and_viewbox_points() {
    let adapter = GenericAdapter::from_value(figure_rules()).expect("adapter");
    let xml = "<root><bibdata><docidentifier>X</docidentifier></bibdata>\
               <sections><clause>\
               <figure id=\"fig-1\">\
               <image src=\"images/fig.svg\">\
               <svg viewBox=\"0 0 400 300\"><rect/></svg>\
               </image>\
               <fmt-name>Test Figure</fmt-name>\
               </figure>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let figure = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::FigureGroup(figure) => Some(figure),
            _ => None,
        })
        .expect("figure group");
    let image = figure.image.as_ref().expect("image");
    assert!(image.src.starts_with("inline-svg:"));
    assert!(image.src.contains("<svg"));
    assert!(image.src.contains("<rect/>"));
    assert_eq!(image.width, Some(300.0));
    assert_eq!(image.height, Some(225.0));
    assert_eq!(figure.id.as_deref(), Some("fig-1"));
    let caption = figure.caption.as_ref().expect("caption");
    assert_eq!(caption.style_id, "figure_caption");
    assert_eq!(caption.text(), "Test Figure");
}

#[test]
fn figure_falls_back_to_external_image_src() {
    let adapter = GenericAdapter::from_value(figure_rules()).expect("adapter");
    let xml = "<root><bibdata><docidentifier>X</docidentifier></bibdata>\
               <sections><clause>\
               <figure id=\"fig-2\">\
               <image src=\"external.png\"/>\
               <fmt-name>External Figure</fmt-name>\
               </figure>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let figure = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::FigureGroup(figure) => Some(figure),
            _ => None,
        })
        .expect("figure group");
    assert_eq!(figure.image.as_ref().expect("image").src, "external.png");
}

#[test]
fn svg_viewbox_pixels_convert_to_pdf_points() {
    let rules = json!({
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "figure": { "content_type": "figure" }
        },
        "selectors": {
            "figure_image": "image",
            "figure_caption": "fmt-name",
            "id_attribute": "id"
        },
        "sections": { "container": "sections" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 459.12 285.96\"><text>x</text></svg>";
    let xml = format!(
        "<root><bibdata/><sections><clause>\
         <figure id=\"fig-1\"><image>{svg}</image>\
         <name>Figure 1 - t</name></figure>\
         </clause></sections></root>"
    );
    let document = adapter.convert(&xml).expect("converts");
    let figure = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::FigureGroup(figure) => Some(figure),
            _ => None,
        })
        .expect("figure group");
    let image = figure.image.as_ref().expect("image");
    assert!((image.width.expect("width") - 459.12 * 72.0 / 96.0).abs() < 0.01);
    assert!((image.height.expect("height") - 285.96 * 72.0 / 96.0).abs() < 0.01);
}

fn definition_list_rules() -> Value {
    json!({
        "metadata": { "root": "bibdata", "fields": { "docidentifier": "docidentifier" } },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "p": { "content_type": "paragraph" },
            "dl": { "content_type": "list", "kind": "bullet" }
        },
        "selectors": { "paragraph": "p" },
        "sections": { "container": "sections" }
    })
}

#[test]
fn converts_definition_list_dt_dd_pairs_into_items() {
    let adapter = GenericAdapter::from_value(definition_list_rules()).expect("adapter");
    let xml = "<root><bibdata><docidentifier>X</docidentifier></bibdata>\
               <sections><clause>\
               <dl><dt>AC</dt><dd><p>Alternating Current</p></dd>\
               <dt>CH</dt><dd><p>Convection Heated</p></dd></dl>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let list = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::List(list) => Some(list),
            _ => None,
        })
        .expect("list");
    assert_eq!(list.items.len(), 2);
    assert_eq!(list.items[0].marker.as_deref(), Some("AC"));
    assert_eq!(list.items[1].marker.as_deref(), Some("CH"));
    assert_eq!(list.items[0].text(), "Alternating Current");
    assert_eq!(list.kind, "definition");
    assert_eq!(list.style_id, "list_bullet");
}

#[test]
fn definition_list_handles_an_empty_dd() {
    let adapter = GenericAdapter::from_value(definition_list_rules()).expect("adapter");
    let xml = "<root><bibdata><docidentifier>X</docidentifier></bibdata>\
               <sections><clause><dl><dt>X</dt><dd></dd></dl></clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let list = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::List(list) => Some(list),
            _ => None,
        })
        .expect("list");
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].marker.as_deref(), Some("X"));
}

#[test]
fn extracts_footnote_containers_from_sample_rules() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <doc xmlns="https://example.invalid/ns">
          <bibdata><docidentifier>FN-001</docidentifier></bibdata>
          <sections>
            <clause>
              <fmt-title depth="1"><semx element="autonum">1</semx><tab/><semx element="title">Body</semx></fmt-title>
              <p>Body text.</p>
            </clause>
          </sections>
          <fmt-footnote-container id="fn1">
            <fmt-fn-body><p>First footnote body.</p></fmt-fn-body>
          </fmt-footnote-container>
          <fmt-footnote-container id="fn2">
            <fmt-fn-body><p>Second footnote body.</p></fmt-fn-body>
          </fmt-footnote-container>
        </doc>"#;
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(document.footnotes.len(), 2);
    assert_eq!(document.footnotes[0].id.as_deref(), Some("fn1"));
    assert_eq!(document.footnotes[0].marker, "fn1");
    match &document.footnotes[0].body[0] {
        Node::Paragraph(paragraph) => assert_eq!(paragraph.text(), "First footnote body."),
        other => panic!("expected paragraph, got {}", other.kind_name()),
    }
    assert_eq!(document.footnotes[1].id.as_deref(), Some("fn2"));
}

#[test]
fn document_footnotes_default_to_empty_and_compare_by_value() {
    let document = Document::default();
    assert!(document.footnotes.is_empty());
    let a = Document::new(Default::default(), Vec::new());
    let b = Document::new(Default::default(), Vec::new());
    assert_eq!(a, b);
}

#[test]
fn produces_no_footnotes_when_xml_has_no_footnote_container() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let document = adapter
        .convert("<doc><bibdata/><sections/></doc>")
        .expect("converts");
    assert!(document.footnotes.is_empty());
}

#[test]
fn inline_fn_extracts_reference_into_paragraph_footnote_refs_and_superscript_marker() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <doc>
          <bibdata><docidentifier>FN-001</docidentifier></bibdata>
          <sections>
            <clause>
              <fmt-title depth="1"><semx element="autonum">1</semx><tab/><semx element="title">Body</semx></fmt-title>
              <p>See note<fn id="fn1">1</fn> for details.</p>
            </clause>
          </sections>
          <fmt-footnote-container id="fn1">
            <fmt-fn-body><p>First footnote body.</p></fmt-fn-body>
          </fmt-footnote-container>
        </doc>"#;
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(document.footnotes.len(), 1);
    let paragraph = find_paragraph(&document.sections[0]);
    assert_eq!(paragraph.footnote_refs, vec!["fn1".to_string()]);
    let marker = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "fn1")
        .expect("marker run");
    assert_eq!(marker.baseline_shift, BaselineShift::Sup);
    assert_eq!(marker.font_size_scale, 0.7);
    assert!(!paragraph.inline_runs.iter().any(|run| run.text == " 1 "));
}

#[test]
fn no_footnote_refs_are_produced_without_fn_elements() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let document = adapter
        .convert("<doc><bibdata/><sections><clause><p>no fn here</p></clause></sections></doc>")
        .expect("converts");
    let paragraph = find_paragraph(&document.sections[0]);
    assert!(paragraph.footnote_refs.is_empty());
}

fn table_rules() -> Value {
    json!({
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "table": { "content_type": "table" }
        },
        "selectors": {
            "figure_caption": "fmt-name",
            "figure_caption_fallback": "name",
            "table_header": "thead",
            "table_body": "tbody",
            "table_row": "tr",
            "table_cell": ["td", "th"],
            "footnote_marker": "fn",
            "paragraph": "p",
            "id_attribute": "id"
        },
        "sections": { "container": "sections" }
    })
}

#[test]
fn extracts_table_caption_from_fmt_name() {
    let adapter = GenericAdapter::from_value(table_rules()).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <table id=\"tbl-1\">\
               <fmt-name>Table 1 — Test Caption</fmt-name>\
               <thead><tr><th>Col A</th></tr></thead>\
               <tbody><tr><td>data</td></tr></tbody>\
               </table>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let table = find_table(&document.sections[0]);
    let caption = table.caption.as_ref().expect("caption");
    assert_eq!(caption.style_id, "figure_caption");
    assert_eq!(caption.text(), "Table 1 — Test Caption");
}

#[test]
fn table_without_caption_has_none() {
    let adapter = GenericAdapter::from_value(table_rules()).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <table id=\"tbl-2\">\
               <thead><tr><th>Col A</th></tr></thead>\
               <tbody><tr><td>data</td></tr></tbody>\
               </table>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    assert!(find_table(&document.sections[0]).caption.is_none());
}

fn find_table(section: &Section) -> &Table {
    section
        .children
        .iter()
        .find_map(|node| match node {
            Node::Table(table) => Some(table),
            _ => None,
        })
        .expect("table")
}

#[test]
fn table_caption_runs_through_inline_math_subscripts() {
    let adapter = GenericAdapter::from_value(table_rules()).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <table id=\"tbl-3\">\
               <fmt-name>Table 2 — Limits of <stem block=\"false\" type=\"MathML\">\
               <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><msub><mi>n</mi>\
               <mtext>LC</mtext></msub></math><asciimath>n_(\"LC\")</asciimath></stem> \
               intervals</fmt-name>\
               <thead><tr><th>Col A</th></tr></thead>\
               <tbody><tr><td>data</td></tr></tbody>\
               </table>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let table = find_table(&document.sections[0]);
    let text = table.caption.as_ref().expect("caption").text();
    assert!(text.contains('n'), "text: {text}");
    assert!(!text.contains("asciimath"), "text: {text}");
    assert!(!text.contains("_("), "text: {text}");
}

#[test]
fn table_cell_footnotes_keep_marker_in_cell_and_lift_body_to_table() {
    let adapter = GenericAdapter::from_value(table_rules()).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <table id=\"tbl-1\">\
               <thead><tr><th>Head<pLC/>text\
               <fn reference=\"a\" id=\"fn-1\"><p>p equals 0.7 applies here</p></fn>\
               </th></tr></thead>\
               <tbody><tr><td>cell</td></tr></tbody>\
               </table>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let table = find_table(&document.sections[0]);
    assert_eq!(table.footnotes.len(), 1);
    assert_eq!(table.footnotes[0].marker, "a");
    assert!(table.footnotes[0].body_text().contains("p equals 0.7"));
    let header_cell = &table.header[0].cells[0];
    assert!(!header_cell.text().contains("applies here"));
    assert!(header_cell.text().contains('a'));
    let paragraph = match &header_cell.content[0] {
        Node::Paragraph(paragraph) => paragraph,
        other => panic!("expected paragraph, got {}", other.kind_name()),
    };
    assert_eq!(paragraph.style_id, "table_header_cell");
    let marker = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "a")
        .expect("marker run");
    assert_eq!(marker.baseline_shift, BaselineShift::Sup);
    assert!(marker.font_size_scale < 1.0);
}

#[test]
fn table_cell_parses_colspan_rowspan_align_and_valign() {
    let adapter = GenericAdapter::from_value(table_rules()).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <table id=\"tbl-2\"><thead/><tbody>\
               <tr><td align=\"center\" valign=\"middle\" colspan=\"2\" rowspan=\"3\">x</td></tr>\
               </tbody></table></clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let table = find_table(&document.sections[0]);
    let cell = &table.body[0].cells[0];
    assert_eq!(cell.align.as_deref(), Some("center"));
    assert_eq!(cell.valign.as_deref(), Some("middle"));
    assert_eq!(cell.colspan, 2);
    assert_eq!(cell.rowspan, 3);
    assert_eq!(cell.style_id, "table_cell");
}

#[test]
fn example_dispatch_emits_example_with_label_and_body() {
    let rules = json!({
        "sections": { "container": "sections" },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "example": { "content_type": "example" }
        },
        "selectors": {
            "heading": "fmt-title",
            "paragraph": "p",
            "note_label": "fmt-name",
            "id_attribute": "id"
        }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<doc><sections><clause>\
               <example id=\"ex1\"><fmt-name>EXAMPLE 1</fmt-name>\
               <p>Text.</p></example></clause></sections></doc>";
    let document = adapter.convert(xml).expect("converts");
    let example = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::Example(example) => Some(example),
            _ => None,
        })
        .expect("example");
    assert_eq!(example.label, "EXAMPLE 1");
    assert_eq!(example.id.as_deref(), Some("ex1"));
    let paragraph = match &example.body[0] {
        Node::Paragraph(paragraph) => paragraph,
        other => panic!("expected paragraph, got {}", other.kind_name()),
    };
    assert_eq!(paragraph.text(), "Text.");
    assert_eq!(paragraph.style_id, "example");
}

#[test]
fn heading_walk_skips_cross_reference_autonums() {
    let rules = json!({
        "selectors": { "heading": "fmt-title" },
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": { "clause": { "content_type": "section" } },
        "sections": { "container": "sections" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = r#"
      <root>
        <sections>
          <clause>
            <fmt-title depth="4">
              <span class="fmt-caption-label">
                <semx element="autonum">5</semx>
                <span class="fmt-autonum-delim">.</span>
                <semx element="autonum">7</semx>
                <span class="fmt-autonum-delim">.</span>
                <semx element="autonum">1</semx>
                <span class="fmt-autonum-delim">.</span>
                <semx element="autonum">5</semx>
              </span>
              <span class="fmt-caption-delim"><tab/></span>
              <semx element="title">Application in
                <semx element="xref">
                  <fmt-xref target="X">
                    <span class="citesec">
                      <semx element="autonum">5</semx>
                      <span class="fmt-autonum-delim">.</span>
                      <semx element="autonum">7</semx>
                      <span class="fmt-autonum-delim">.</span>
                      <semx element="autonum">1</semx>
                      <span class="fmt-autonum-delim">.</span>
                      <semx element="autonum">1</semx>
                    </span>
                  </fmt-xref>
                </semx>
              </semx>
            </fmt-title>
            <p>body</p>
          </clause>
        </sections>
        <bibdata/>
      </root>
    "#;
    let document = adapter.convert(xml).expect("converts");
    let section = &document.sections[0];
    assert_eq!(section.number.as_deref(), Some("5.7.1.5"));
    assert!(!section
        .number
        .as_deref()
        .unwrap_or_default()
        .contains("5.7.1.55.7.1.1"));
    assert_eq!(
        section.title.as_deref(),
        Some("Application in 5 . 7 . 1 . 1")
    );
    assert_eq!(section.level, 4);
}

#[test]
fn altvocab_fixture_converts_through_selectors_only() {
    let adapter =
        GenericAdapter::from_path(fixture_path("altvocab", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <article>
          <meta>
            <id>ART-001</id>
            <lang>en</lang>
            <h1>Synthetic Article</h1>
          </meta>
          <body>
            <sec id="s1">
              <h2 level="1">First Section</h2>
              <para>This is a paragraph in the altvocab synthetic vocabulary.</para>
              <note>
                <label>NOTE</label>
                <para>This is a note.</para>
              </note>
              <ulist>
                <li><para>First item</para></li>
                <li><para>Second item</para></li>
              </ulist>
              <olist>
                <li><marker>1)</marker><para>Ordered first</para></li>
              </olist>
              <code>def hello; puts "hi"; end</code>
            </sec>
            <sec id="s2">
              <h2 level="2">Nested Section</h2>
              <para>Nested content.</para>
            </sec>
          </body>
          <refs>
            <list>
              <entry><citekey>Smith2020</citekey><formatted>Smith, J. (2020).</formatted></entry>
            </list>
          </refs>
        </article>"#;
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(meta_str(&document, "docidentifier"), Some("ART-001"));
    assert_eq!(meta_str(&document, "language"), Some("en"));
    assert_eq!(meta_str(&document, "title"), Some("Synthetic Article"));
    assert_eq!(document.sections.len(), 2);
    let first = &document.sections[0];
    assert_eq!(first.title.as_deref(), Some("First Section"));
    assert_eq!(first.level, 1);
    assert_eq!(
        find_paragraph(first).text(),
        "This is a paragraph in the altvocab synthetic vocabulary."
    );

    let note = first
        .children
        .iter()
        .find_map(|node| match node {
            Node::Note(note) => Some(note),
            _ => None,
        })
        .expect("note");
    assert_eq!(note.label, "NOTE");
    assert_eq!(note.body_text(), "This is a note.");

    let lists: Vec<&arrolio::content_model::List> = first
        .children
        .iter()
        .filter_map(|node| match node {
            Node::List(list) => Some(list),
            _ => None,
        })
        .collect();
    assert_eq!(lists.len(), 2);
    assert_eq!(lists[0].kind, "bullet");
    assert_eq!(lists[0].items.len(), 2);
    assert_eq!(lists[1].kind, "ordered");
    assert_eq!(lists[1].style_id, "list_ordered");
    assert_eq!(lists[1].items[0].marker.as_deref(), Some("1)"));

    let preformatted = first
        .children
        .iter()
        .find_map(|node| match node {
            Node::Preformatted(preformatted) => Some(preformatted),
            _ => None,
        })
        .expect("preformatted");
    assert_eq!(
        preformatted.lines,
        vec!["def hello; puts \"hi\"; end".to_string()]
    );
    assert_eq!(preformatted.style_id, "preformatted");

    assert_eq!(document.bibliography.len(), 1);
    let bibliography = &document.bibliography[0];
    assert_eq!(bibliography.title.as_deref(), Some("Bibliography"));
    assert_eq!(bibliography.level, 1);
    let item = bibliography
        .children
        .iter()
        .find_map(|node| match node {
            Node::BibliographyItem(item) => Some(item),
            _ => None,
        })
        .expect("bibliography item");
    assert_eq!(item.tag.as_deref(), Some("Smith2020"));
    assert_eq!(
        item.formattedref.as_ref().expect("formattedref").text(),
        "Smith, J. (2020)."
    );
}

#[test]
fn non_flavor_vocabulary_parses_using_only_selectors() {
    let rules = json!({
        "metadata": { "root": "meta", "fields": { "docidentifier": "id" } },
        "sections": { "container": "body" },
        "element_mapping": {
            "sec": { "content_type": "section" },
            "para": { "content_type": "paragraph" },
            "tbl": { "content_type": "table" }
        },
        "selectors": {
            "heading": "head",
            "heading_depth_attribute": "level",
            "paragraph": "para",
            "table_header": "thead",
            "table_body": "tbody",
            "table_row": "row",
            "table_cell": ["cell", "headcell"],
            "id_attribute": "id"
        }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = r#"
      <doc>
        <meta><id>CUSTOM-001</id></meta>
        <body>
          <sec id="s1">
            <head level="1">Introduction</head>
            <para>Hello from the custom vocabulary.</para>
          </sec>
        </body>
      </doc>
    "#;
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(meta_str(&document, "docidentifier"), Some("CUSTOM-001"));
    assert_eq!(document.sections.len(), 1);
    let section = &document.sections[0];
    assert_eq!(section.title.as_deref(), Some("Introduction"));
    assert_eq!(section.level, 1);
    assert_eq!(
        find_paragraph(section).text(),
        "Hello from the custom vocabulary."
    );
}

fn simple_rules() -> Value {
    json!({
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "p": { "content_type": "paragraph" }
        },
        "sections": { "container": "sections" }
    })
}

fn paragraph_in_root(inner: &str) -> Paragraph {
    let adapter = GenericAdapter::from_value(simple_rules()).expect("adapter");
    let xml =
        format!("<root><bibdata/><sections><clause><p>{inner}</p></clause></sections></root>");
    let document = adapter.convert(&xml).expect("converts");
    find_paragraph(&document.sections[0]).clone()
}

#[test]
fn normalize_text_converts_unicode_spaces_to_ascii() {
    let paragraph = paragraph_in_root("5\u{2009}+\u{2009}5");
    assert_eq!(paragraph.text(), "5 + 5");
    assert!(!paragraph.text().contains('\u{2009}'));
}

#[test]
fn normalize_text_converts_no_break_spaces() {
    let paragraph = paragraph_in_root("value\u{00a0}x");
    assert!(paragraph.text().contains("value"));
    assert!(!paragraph.text().contains('\u{00a0}'));
    assert_eq!(paragraph.text(), "value x");
}

#[test]
fn normalize_text_collapses_newlines_around_elements() {
    let rules = simple_rules();
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let document = adapter
        .convert("<root><sections><clause><p>before\n<strong>after</strong></p></clause></sections></root>")
        .expect("converts");
    let text = find_paragraph(&document.sections[0]).text();
    assert!(text.contains("before"));
    assert!(text.contains("after"));
    assert!(!text.contains('\n'));
}

#[test]
fn normalize_text_keeps_boundary_space_before_stem() {
    let adapter = GenericAdapter::from_value(simple_rules()).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <p>where\n<stem><math><mi>Y</mi></math></stem>X</p>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let text = find_paragraph(&document.sections[0]).text();
    assert!(text.starts_with("where Y"), "text: {text:?}");
}

#[test]
fn inline_styles_apply_to_elements_and_span_classes() {
    let rules = json!({
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": {
            "clause": { "content_type": "section" },
            "p": { "content_type": "paragraph" }
        },
        "inline_styles": { "strong": "strong" },
        "span_class_styles": { "boldtitle": "strong" },
        "sections": { "container": "sections" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let document = adapter
        .convert("<root><bibdata/><sections><clause><p>A <strong>B</strong> <span class=\"boldtitle\">C</span></p></clause></sections></root>")
        .expect("converts");
    let paragraph = find_paragraph(&document.sections[0]);
    let b = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "B")
        .expect("B");
    let c = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "C")
        .expect("C");
    assert_eq!(b.style_id, "strong");
    assert_eq!(c.style_id, "strong");
}

#[test]
fn tab_and_break_inline_elements_emit_control_runs() {
    let paragraph = paragraph_in_root("a<tab/>b<br/>c");
    assert_eq!(joined(&paragraph.inline_runs), "a\tb\nc");
    let tab = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "\t")
        .expect("tab");
    let br = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "\n")
        .expect("br");
    assert_eq!(tab.style_id, "inline");
    assert_eq!(br.style_id, "inline");
}

#[test]
fn math_stem_emits_math_runs_with_baseline_shift() {
    let adapter = GenericAdapter::from_value(simple_rules()).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <p>Area <stem><math><msub><mi>n</mi><mtext>LC</mtext></msub></math></stem> ok</p>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let paragraph = find_paragraph(&document.sections[0]);
    let base = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "n")
        .expect("n");
    let script = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "LC")
        .expect("LC");
    assert_eq!(base.style_id, "math_identifier");
    assert_eq!(script.baseline_shift, BaselineShift::Sub);
    assert_eq!(script.font_size_scale, 0.7);
    assert_eq!(script.style_id, "inline");
    let text = paragraph.text();
    assert!(text.contains("Area n"), "text: {text:?}");
}

#[test]
fn fmt_stem_emits_math_runs_directly() {
    let adapter = GenericAdapter::from_value(simple_rules()).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <p><fmt-stem><math><mi>x</mi></math></fmt-stem></p>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let paragraph = find_paragraph(&document.sections[0]);
    let run = paragraph
        .inline_runs
        .iter()
        .find(|run| run.text == "x")
        .expect("x");
    assert_eq!(run.style_id, "math_identifier");
}

#[test]
fn math_text_selector_emits_the_asciimath_fallback_text() {
    let mut rules = simple_rules();
    rules["selectors"] = json!({ "math_text": "asciimath" });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <p>Value <fmt-stem><math><msub><mi>E</mi><mtext>max</mtext></msub></math>\
               <asciimath>E_{&quot;max&quot;}</asciimath></fmt-stem> ok</p>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let paragraph = find_paragraph(&document.sections[0]);
    assert_eq!(paragraph.text(), "Value E_{\"max\"} ok");
}

#[test]
fn math_text_prefers_visible_text_over_the_asciimath_fallback() {
    let mut rules = simple_rules();
    rules["selectors"] = json!({ "math_text": "asciimath" });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <p><fmt-stem>50 000<math><mi>x</mi></math>\
               <asciimath>50000</asciimath></fmt-stem></p>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let paragraph = find_paragraph(&document.sections[0]);
    assert_eq!(paragraph.text(), "50 000");
}

#[test]
fn math_text_compact_option_preserves_tokens_while_compacting() {
    let mut rules = simple_rules();
    rules["selectors"] = json!({ "math_text": "asciimath" });
    rules["math_text_compact"] = json!(true);
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <p>Range <fmt-stem><math><msub><mi>p</mi><mtext>LC</mtext></msub></math>\
               <asciimath>0.3 &lt;= p_(&quot;LC&quot;) &lt;= 0.8</asciimath></fmt-stem>.</p>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let paragraph = find_paragraph(&document.sections[0]);
    assert_eq!(paragraph.text(), "Range 0.3≤p_LC≤0.8.");
}

#[test]
fn multi_predicate_xpath_selects_the_matching_metadata_element() {
    let mut rules = base_rules();
    rules["metadata"] = json!({
        "root": "bibdata",
        "fields": {
            "docidentifier": "docidentifier",
            "title_main_fr": "title[@type='title-main'][@language='fr']"
        }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = r#"
        <root>
          <bibdata>
            <docidentifier>SYN-1</docidentifier>
            <title type="title-main" language="en">English Title</title>
            <title type="title-main" language="fr">Titre français</title>
          </bibdata>
          <sections><clause><p>body</p></clause></sections>
        </root>
    "#;
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(meta_str(&document, "title_main_fr"), Some("Titre français"));
}

#[test]
fn term_entry_extracts_number_preferred_definition_and_source() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<root>
        <bibdata/>
        <sections>
          <clause>
            <term id="t1">
              <fmt-name>3.1</fmt-name>
              <fmt-preferred>load cell</fmt-preferred>
              <fmt-definition><p>Def text.</p></fmt-definition>
              <fmt-termsource>Ref source.</fmt-termsource>
            </term>
          </clause>
        </sections>
      </root>"#;
    let document = adapter.convert(xml).expect("converts");
    let entry = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::TermEntry(entry) => Some(entry),
            _ => None,
        })
        .expect("term entry");
    assert_eq!(entry.id.as_deref(), Some("t1"));
    assert_eq!(entry.number.as_deref(), Some("3.1"));
    let preferred = match entry.preferred.as_deref() {
        Some(Node::Paragraph(paragraph)) => paragraph,
        other => panic!("expected preferred paragraph, got {other:?}"),
    };
    assert_eq!(preferred.text(), "load cell");
    assert_eq!(preferred.style_id, "term");
    let definition = match &entry.definition[0] {
        Node::Paragraph(paragraph) => paragraph,
        other => panic!("expected definition paragraph, got {}", other.kind_name()),
    };
    assert_eq!(definition.text(), "Def text.");
    let source = match entry.source.as_deref() {
        Some(Node::Paragraph(paragraph)) => paragraph,
        other => panic!("expected source paragraph, got {other:?}"),
    };
    assert_eq!(source.text(), "Ref source.");
    assert_eq!(source.style_id, "bibitem");
}

#[test]
fn nested_term_entries_are_returned_alongside_the_parent() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<root>
        <bibdata/>
        <sections>
          <clause>
            <term id="t1">
              <fmt-name>3.1</fmt-name>
              <fmt-preferred>load cell</fmt-preferred>
              <term id="t2">
                <fmt-name>3.1.1</fmt-name>
                <fmt-preferred>sub cell</fmt-preferred>
              </term>
            </term>
          </clause>
        </sections>
      </root>"#;
    let document = adapter.convert(xml).expect("converts");
    let entries: Vec<&TermEntry> = document.sections[0]
        .children
        .iter()
        .filter_map(|node| match node {
            Node::TermEntry(entry) => Some(entry),
            _ => None,
        })
        .collect();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].number.as_deref(), Some("3.1"));
    assert_eq!(entries[1].number.as_deref(), Some("3.1.1"));
    assert_eq!(entries[1].id.as_deref(), Some("t2"));
}

#[test]
fn note_body_includes_paragraphs_and_lists() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<root>
        <bibdata/>
        <sections>
          <clause>
            <note id="n1">
              <fmt-name>NOTE</fmt-name>
              <p>Note text.</p>
              <ul><li><p>item one</p></li></ul>
            </note>
          </clause>
        </sections>
      </root>"#;
    let document = adapter.convert(xml).expect("converts");
    let note = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::Note(note) => Some(note),
            _ => None,
        })
        .expect("note");
    assert_eq!(note.label, "NOTE");
    assert_eq!(note.id.as_deref(), Some("n1"));
    assert_eq!(note.body.len(), 2);
    assert_eq!(note.body[0].text(), "Note text.");
    assert_eq!(note.body_text(), "Note text. ");
    match &note.body[1] {
        Node::List(list) => {
            assert_eq!(list.kind, "bullet");
            assert_eq!(list.items.len(), 1);
            assert_eq!(list.items[0].text(), "item one");
        }
        other => panic!("expected list, got {}", other.kind_name()),
    }
}

#[test]
fn preformatted_splits_lines_and_strips_outer_whitespace() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = "<root><bibdata/><sections><clause>\
               <pre>line1\n  line2\n</pre>\
               </clause></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let preformatted = document.sections[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::Preformatted(preformatted) => Some(preformatted),
            _ => None,
        })
        .expect("preformatted");
    assert_eq!(preformatted.lines, vec!["line1", "  line2"]);
    assert_eq!(preformatted.style_id, "preformatted");
}

#[test]
fn bibliography_item_tag_uses_tab_replacements_and_formattedref() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<root>
        <bibdata/>
        <sections/>
        <bibliography>
          <references>
            <bibitem id="b1">
              <biblio-tag>ISO<tab/>1</biblio-tag>
              <formattedref>Formatted ref.</formattedref>
            </bibitem>
          </references>
        </bibliography>
      </root>"#;
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(document.bibliography.len(), 1);
    let bibliography = &document.bibliography[0];
    assert_eq!(bibliography.title.as_deref(), Some("Bibliography"));
    let item = bibliography
        .children
        .iter()
        .find_map(|node| match node {
            Node::BibliographyItem(item) => Some(item),
            _ => None,
        })
        .expect("bibitem");
    assert_eq!(item.tag.as_deref(), Some("ISO 1"));
    assert_eq!(
        item.formattedref.as_ref().expect("ref").text(),
        "Formatted ref."
    );
    assert_eq!(item.id.as_deref(), Some("b1"));
}

#[test]
fn bibliography_item_bracketed_tag_splits_marker_from_body_text() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<root>
        <bibdata/>
        <sections/>
        <bibliography>
          <references>
            <bibitem id="b1">
              <biblio-tag>[1]<tab/>ISO 1:2020, </biblio-tag>
              <formattedref>Formatted ref.</formattedref>
            </bibitem>
          </references>
        </bibliography>
      </root>"#;
    let document = adapter.convert(xml).expect("converts");
    let item = document.bibliography[0]
        .children
        .iter()
        .find_map(|node| match node {
            Node::BibliographyItem(item) => Some(item),
            _ => None,
        })
        .expect("bibitem");
    assert_eq!(item.tag.as_deref(), Some("[1]"));
    assert_eq!(
        item.formattedref.as_ref().expect("ref").text().trim(),
        "ISO 1:2020, Formatted ref."
    );
}

#[test]
fn metadata_cover_and_title_block_extract_from_sample_rules() {
    let adapter =
        GenericAdapter::from_path(fixture_path("sample", "adapter_rules.yml")).expect("adapter");
    let xml = r#"<root>
        <bibdata>
          <docidentifier>DOC-9</docidentifier>
          <edition>2</edition>
          <title type="main">Main</title>
          <title type="title-main">Title Main</title>
          <title type="title-part">Part A</title>
          <language current="true">en</language>
        </bibdata>
        <sections>
          <p class="zzSTDTitle1" id="tb1">Ignored</p>
          <clause id="c1">
            <fmt-title depth="1"><semx element="autonum">1</semx><tab/><semx element="title">Intro</semx></fmt-title>
            <p>Hello</p>
          </clause>
        </sections>
      </root>"#;
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(meta_str(&document, "docidentifier"), Some("DOC-9"));
    assert_eq!(meta_str(&document, "edition"), Some("2"));
    assert_eq!(meta_str(&document, "title"), Some("Main"));
    assert_eq!(meta_str(&document, "title_main"), Some("Title Main"));
    assert_eq!(meta_str(&document, "title_part"), Some("Part A"));
    assert_eq!(meta_str(&document, "language"), Some("en"));
    assert_eq!(meta_str(&document, "edition_label"), Some("(E)"));
    assert!(!document.metadata.contains_key("revision_year"));

    let cover = document.cover.as_ref().expect("cover");
    assert_eq!(
        cover.get("docidentifier").and_then(Value::as_str),
        Some("DOC-9")
    );
    assert_eq!(cover.get("edition").and_then(Value::as_str), Some("2"));
    assert_eq!(
        cover.get("title_main").and_then(Value::as_str),
        Some("Title Main")
    );
    assert_eq!(
        cover.get("title_part").and_then(Value::as_str),
        Some("Part A")
    );

    let title_block = document.title_block.as_ref().expect("title block");
    assert_eq!(title_block.style_id, "doc_title");
    assert_eq!(title_block.id.as_deref(), Some("tb1"));
    assert_eq!(title_block.text(), "Part A");
    assert_eq!(title_block.inline_runs[0].style_id, "doc_title");
}

#[test]
fn title_block_uses_part_number_and_locality() {
    let rules = json!({
        "metadata": {
            "root": "bibdata",
            "fields": {
                "part_number": "partnumber",
                "title_part": "titlepart"
            }
        },
        "sections": { "container": "sections" },
        "paragraph_styles": { "titlep": "doc_title" },
        "i18n": { "locality_part": "Teil" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<root><bibdata><partnumber>2</partnumber><titlepart>Cells</titlepart></bibdata>\
               <sections><p class=\"titlep\">x</p></sections></root>";
    let document = adapter.convert(xml).expect("converts");
    let title_block = document.title_block.as_ref().expect("title block");
    assert_eq!(title_block.text(), "Teil 2 - Cells");

    let default_rules = json!({
        "metadata": {
            "root": "bibdata",
            "fields": {
                "part_number": "partnumber",
                "title_part": "titlepart"
            }
        },
        "sections": { "container": "sections" },
        "paragraph_styles": { "titlep": "doc_title" }
    });
    let adapter = GenericAdapter::from_value(default_rules).expect("adapter");
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(
        document.title_block.as_ref().expect("title block").text(),
        "Part 2 - Cells"
    );
}

#[test]
fn preface_sections_use_context_specific_title_styles() {
    let rules = json!({
        "metadata": { "root": "bibdata", "fields": {} },
        "element_mapping": { "p": { "content_type": "paragraph" } },
        "sections": { "container": "sections" },
        "title_styles": { "preface_1": "heading_preface" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<root><bibdata/><sections/>\
               <preface><foreword><fmt-title depth=\"1\">Foreword</fmt-title><p>F</p></foreword></preface>\
               </root>";
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(document.preface.len(), 1);
    let preface = &document.preface[0];
    assert_eq!(preface.title.as_deref(), Some("Foreword"));
    assert_eq!(preface.level, 1);
    assert_eq!(preface.title_style_id, "heading_preface");
    assert_eq!(preface.style_id, "section_body_1");
    assert_eq!(find_paragraph(preface).text(), "F");
}

#[test]
fn bibliography_title_style_uses_bibliography_context() {
    let rules = json!({
        "metadata": { "root": "bibdata", "fields": {} },
        "sections": { "container": "sections" },
        "title_styles": { "bibliography_1": "bibliography_heading" }
    });
    let adapter = GenericAdapter::from_value(rules).expect("adapter");
    let xml = "<root><bibdata/><sections/><bibliography><references/></bibliography></root>";
    let document = adapter.convert(xml).expect("converts");
    assert_eq!(document.bibliography.len(), 1);
    let bibliography = &document.bibliography[0];
    assert_eq!(bibliography.title_style_id, "bibliography_heading");
    assert_eq!(bibliography.style_id, "section_body_1");
}

#[test]
fn rejects_malformed_xml_with_a_validation_error() {
    let adapter = GenericAdapter::from_value(base_rules()).expect("adapter");
    let error = adapter.convert("<root>").expect_err("malformed XML");
    assert!(matches!(error, ModelError::Validation(_)));
}

#[test]
fn rejects_non_object_rules() {
    let error =
        GenericAdapter::from_value(json!(["not", "a", "mapping"])).expect_err("non-mapping rules");
    assert!(matches!(error, ModelError::Validation(_)));
    let error = GenericAdapter::from_yaml("").expect_err("empty yaml rules");
    assert!(matches!(error, ModelError::Validation(_)));
}

#[test]
fn rejects_a_missing_rules_file() {
    let error = GenericAdapter::from_path("/nonexistent/arrolio/adapter_rules.yml")
        .expect_err("missing file");
    assert!(matches!(error, ModelError::Validation(_)));
}
