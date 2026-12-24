use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use eikogram_pdf::model::Value as PdfValue;
use serde_json::{json, Value};

use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;
use arrolio::error::ModelError;
use arrolio::layout_spec::PageTemplate;
use arrolio::psm::{BoxItem, LayoutDocument, Run};

fn flavor_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flavors/sample")
}

fn minimal_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Pipeline test</title>
    <docidentifier>TEST 1</docidentifier>
    <edition>1</edition>
  </bibdata>
  <sections>
    <clause id="c1">
      <fmt-title depth="1">
        <span class="fmt-caption-label"><semx element="autonum">1</semx></span>
        <span class="fmt-caption-delim"><tab/></span>
        <semx element="title">Introduction</semx>
      </fmt-title>
      <p>Hello, world.</p>
    </clause>
  </sections>
</doc>
"#
}

fn xml_with_preface() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Pipeline test</title>
    <docidentifier>TEST 1</docidentifier>
  </bibdata>
  <preface>
    <clause id="pref1">
      <fmt-title depth="1"><semx element="title">Foreword</semx></fmt-title>
      <p>Preface body.</p>
    </clause>
  </preface>
  <sections>
    <clause id="c1">
      <fmt-title depth="1">
        <semx element="autonum">1</semx><tab/>
        <semx element="title">Introduction</semx>
      </fmt-title>
      <p>Hello, world.</p>
    </clause>
  </sections>
</doc>
"#
}

fn pdf_page_count(bytes: &[u8]) -> usize {
    let document = eikogram_pdf::parse(bytes).expect("rendered PDF parses");
    let expected = PdfValue::name(b"Page".to_vec());
    document
        .objects
        .values()
        .filter(|object| object.value.get(b"Type") == Some(&expected))
        .count()
}

fn block_text(block: &arrolio::psm::TextBlock) -> String {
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

fn page_region_texts(document: &LayoutDocument, page_number: u32) -> Vec<String> {
    let page = document
        .pages
        .iter()
        .find(|page| page.number == page_number)
        .expect("page exists");
    let body = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    body.items
        .iter()
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(block_text(block)),
            _ => None,
        })
        .collect()
}

#[test]
fn renders_a_flavor_directory_to_a_readable_multi_page_pdf() {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    let pdf = pipeline
        .render(minimal_xml(), &Metadata::new())
        .expect("renders PDF");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf_page_count(&pdf) >= 1);

    let psm = pipeline
        .layout_psm(minimal_xml(), &Metadata::new())
        .expect("layouts PSM");
    assert!(!psm.pages.is_empty());
}

#[test]
fn exposes_loaded_layout_spec_adapter_rules_and_flow_rules() {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    let template = pipeline
        .layout_spec
        .page_template(None)
        .expect("default template");
    assert_eq!(template.page_size, PageTemplate::A4);
    assert!(pipeline.adapter_rules.is_object());
    assert!(pipeline.flow_rules.is_object());
    assert!(pipeline.flow_rules["page_sequences"].is_array());
    assert_eq!(
        pipeline.adapter_rules["element_mapping"]["clause"]["content_type"],
        json!("section")
    );
    let manifest = pipeline.manifest.as_ref().expect("manifest loaded");
    assert_eq!(manifest.name, "sample");
}

#[test]
fn reads_style_definitions_from_the_flavor_layout_spec() {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    let body = pipeline.layout_spec.resolve_style("body");
    assert_eq!(body.font_name, "Helvetica");
    assert_eq!(body.font_size, 11.0);
    assert!(pipeline.adapter_rules["element_mapping"]
        .as_object()
        .is_some_and(|map| map.contains_key("clause")));

    let psm = pipeline
        .layout_psm(minimal_xml(), &Metadata::new())
        .expect("layouts PSM");
    assert_eq!(psm.document.title, "Pipeline test");
    assert_eq!(psm.document.lang, "en");
}

#[test]
fn layout_psm_populates_toc_lines_on_the_first_preface_page() {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    let psm = pipeline
        .layout_psm(xml_with_preface(), &Metadata::new())
        .expect("layouts PSM");

    let texts = page_region_texts(&psm, 2);
    assert!(texts.iter().any(|text| text == "Foreword"));
    assert!(texts.iter().any(|text| text == "Preface body."));
    // ToC lines placed by populate_toc on the preface page.
    assert!(texts.iter().any(|text| text == "1"));
    assert!(texts.iter().any(|text| text == "Introduction"));
    assert!(texts.iter().any(|text| text == "3"));
    assert!(texts.iter().any(|text| text == "2"));

    let page = psm.pages.iter().find(|page| page.number == 2).unwrap();
    let body = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .unwrap();
    let stream = psm
        .streams
        .iter()
        .find(|stream| stream.flow == arrolio::layoutspec::Flow::Body)
        .expect("body stream");
    let fragment = stream
        .fragments
        .iter()
        .find(|fragment| fragment.page == 2)
        .expect("fragment for preface page");
    assert_eq!(fragment.item_range, [0, body.items.len() as u32]);
    assert!(psm.structure.children.len() > body.items.len());
}

#[test]
fn toc_rules_exclude_titles_from_the_table_of_contents() {
    let mut pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    pipeline.flow_rules["toc"]["exclude_titles"] = json!(["Introduction"]);
    let psm = pipeline
        .layout_psm(xml_with_preface(), &Metadata::new())
        .expect("layouts PSM");

    let texts = page_region_texts(&psm, 2);
    assert!(texts.iter().any(|text| text == "Foreword"));
    assert!(!texts.iter().any(|text| text == "1 Introduction"));
}

#[test]
fn resolved_font_paths_are_existence_checked() {
    let font_path =
        std::env::temp_dir().join(format!("arrolio-pipeline-font-{}.ttf", std::process::id()));
    std::fs::write(&font_path, b"font").expect("temp font writes");

    let mut pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    pipeline.layout_spec.font_paths.insert(
        "Helvetica".to_string(),
        font_path.to_string_lossy().into_owned(),
    );
    pipeline
        .layout_spec
        .font_paths
        .insert("Missing".to_string(), "/does/not/exist.ttf".to_string());
    let resolved = pipeline.resolved_font_paths();
    assert_eq!(
        resolved.get("Helvetica").map(String::as_str),
        Some(font_path.to_string_lossy().as_ref())
    );
    assert!(!resolved.contains_key("Missing"));

    let _ = std::fs::remove_file(&font_path);
}

#[test]
fn metadata_overrides_document_metadata_on_the_psm_document_info() {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    let mut metadata: Metadata = BTreeMap::new();
    metadata.insert("title".to_string(), Value::String("Override".to_string()));
    metadata.insert("lang".to_string(), Value::String("fr".to_string()));
    metadata.insert("direction".to_string(), Value::String("rtl".to_string()));
    let psm = pipeline.layout_psm(minimal_xml(), &metadata).expect("psm");
    assert_eq!(psm.document.title, "Override");
    assert_eq!(psm.document.lang, "fr");
    assert_eq!(psm.document.direction, arrolio::common::Direction::Rtl);
}

fn temp_flavor_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "arrolio-strict-{}-{nanos}-{label}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp flavor dir");
    dir
}

fn write_minimal_flavor(dir: &Path, font_paths: &str) {
    fs::write(
        dir.join("layout_spec.yml"),
        format!(
            "default_page_template: body\n\
             page_templates:\n  body:\n    page_size: A4\n\
             font_paths:\n{font_paths}\
             styles:\n  body:\n    font_name: Helvetica\n\
             flows:\n  main:\n    region: body\n"
        ),
    )
    .expect("layout spec writes");
    fs::write(
        dir.join("adapter_rules.yml"),
        "metadata:\n  root: bibdata\nsections:\n  container: sections\n",
    )
    .expect("adapter rules write");
    fs::write(dir.join("flow_rules.yml"), "page_sequences: []\n").expect("flow rules write");
}

fn strict_xml() -> &'static str {
    "<doc><bibdata><id>X</id></bibdata><sections/></doc>"
}

#[test]
fn strict_mode_errors_when_a_font_file_is_missing() {
    let dir = temp_flavor_dir("missing");
    write_minimal_flavor(&dir, "  BogoFont: /nonexistent/path/to/bogo.ttf\n");
    let pipeline = ConfigDrivenPipeline::new(&dir)
        .expect("pipeline loads")
        .with_strict(true);
    let error = pipeline
        .render(strict_xml(), &Metadata::new())
        .expect_err("strict mode fails");
    assert!(matches!(error, ModelError::Render { .. }));
    assert!(error.to_string().contains("missing required font files"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_fonts_are_exposed_on_the_strict_mode_error() {
    let dir = temp_flavor_dir("missing-fields");
    write_minimal_flavor(&dir, "  MissingA: /nope/a.ttf\n  MissingB: /nope/b.ttf\n");
    let pipeline = ConfigDrivenPipeline::new(&dir)
        .expect("pipeline loads")
        .with_strict(true);
    let error = pipeline
        .render(strict_xml(), &Metadata::new())
        .expect_err("strict mode fails");
    match error {
        ModelError::Render { missing_fonts, .. } => {
            let names: Vec<&str> = missing_fonts
                .iter()
                .map(|(name, _)| name.as_str())
                .collect();
            assert!(names.contains(&"MissingA"));
            assert!(names.contains(&"MissingB"));
        }
        other => panic!("expected a Render error, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn non_strict_mode_does_not_raise_for_the_same_missing_font() {
    let dir = temp_flavor_dir("non-strict");
    write_minimal_flavor(&dir, "  BogoFont: /nonexistent/path/to/bogo.ttf\n");
    let pipeline = ConfigDrivenPipeline::new(&dir).expect("pipeline loads");
    let rendered = pipeline.render(strict_xml(), &Metadata::new());
    assert!(rendered.is_ok(), "non-strict render failed: {rendered:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pipeline_exposes_the_strict_flag() {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir())
        .expect("pipeline loads")
        .with_strict(true);
    assert!(pipeline.strict);
}
