//! End-to-end CLI smoke tests invoking the built `arrolio` binary.

#[path = "common/schema.rs"]
mod schema;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use arrolio::canonical::canonical_json;
use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;
use arrolio::diagnostics::DiagnosticsDocument;
use arrolio::facade;
use arrolio::language::{print_layoutspec, print_pps, print_psm};
use arrolio::layoutspec::LayoutSpec;
use arrolio::pps::{lower_psm, PagePresentation};
use arrolio::psm::LayoutDocument;

const BIN: &str = env!("CARGO_BIN_EXE_arrolio");
static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("arrolio-cli-{}-{label}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("temp dir creates");
        Self { path }
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.join(name);
        fs::write(&path, contents).expect("temp file writes");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn flavor_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flavors/sample")
}

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("path is UTF-8")
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("arrolio binary runs")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8")
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8")
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "command failed (status {:?}):\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_valid_schema(model: &str, value: &Value) {
    if let Err(error) = schema::validate(model, value) {
        panic!(
            "{model} document failed schema validation: {error}\n{}",
            serde_json::to_string_pretty(value).expect("valid JSON")
        );
    }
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

const FO_XML: &str = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body margin-top="10mm"/>
      <fo:region-before extent="12mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="Times-Roman" font-size="10pt" text-align="justify" space-before="6pt">
        Hello <fo:inline>world</fo:inline>.
      </fo:block>
      <fo:block hyphenate="true">Unsupported property here.</fo:block>
      <fo:float/>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;

const CHAM_JSON: &str = r#"{
  "hierarchy": ["卷"],
  "lang": "zh-Hant",
  "primary": {
    "meta": { "type": "primary", "id": "laozi-1", "title": "老子", "genre": "prose" },
    "textBlocks": [
      { "sectionIndex": 0, "text": "道可道" },
      { "sectionIndex": 0, "text": "非常道" }
    ],
    "sections": []
  }
}"#;

#[test]
fn render_writes_pdf_to_file_and_stdout() {
    let temp = TempDir::new("render");
    let xml_path = temp.write("input.xml", minimal_xml());
    let pdf_path = temp.join("out.pdf");
    let flavor = flavor_dir();

    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "-o",
        path_str(&pdf_path),
    ]);
    assert_success(&output);
    let bytes = fs::read(&pdf_path).expect("PDF file written");
    assert!(bytes.starts_with(b"%PDF-"), "output is a PDF");

    let output = run(&["render", "--flavor", path_str(&flavor), path_str(&xml_path)]);
    assert_success(&output);
    assert!(output.stdout.starts_with(b"%PDF-"), "stdout is a PDF");
}

#[test]
fn render_accepts_conformance_strict_and_metadata_options() {
    let temp = TempDir::new("render-options");
    let xml_path = temp.write("input.xml", minimal_xml());
    let pdf_path = temp.join("out.pdf");
    let flavor = flavor_dir();

    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--strict",
        "--conformance",
        "pdfa4",
        "--metadata",
        "title=Custom title",
        "--metadata=author=Alice",
        "-o",
        path_str(&pdf_path),
    ]);
    assert_success(&output);
    let bytes = fs::read(&pdf_path).expect("PDF file written");
    assert!(bytes.starts_with(b"%PDF-"));
}

#[test]
fn layout_matches_library_psm_and_writes_artifacts() {
    let temp = TempDir::new("layout");
    let xml_path = temp.write("input.xml", minimal_xml());
    let layout_path = temp.join("layout.json");
    let diagnostics_path = temp.join("diag.json");
    let pps_path = temp.join("pps.json");
    let flavor = flavor_dir();

    let output = run(&[
        "layout",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "-o",
        path_str(&layout_path),
        "--diagnostics",
        path_str(&diagnostics_path),
        "--pps",
        path_str(&pps_path),
    ]);
    assert_success(&output);

    let layout_text = fs::read_to_string(&layout_path).expect("layout.json written");
    assert!(
        layout_text.ends_with('\n'),
        "artifact is newline-terminated"
    );
    let layout_value: Value = serde_json::from_str(&layout_text).expect("layout.json is JSON");
    assert_eq!(layout_value["schema"], "arrolio.psm");
    assert!(layout_value["pages"]
        .as_array()
        .is_some_and(|pages| !pages.is_empty()));
    assert_valid_schema("psm", &layout_value);

    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    let psm = pipeline
        .layout_psm(minimal_xml(), &Metadata::new())
        .expect("library layout succeeds");
    let expected_layout = format!("{}\n", canonical_json(&psm).expect("canonical layout"));
    assert_eq!(layout_text, expected_layout);

    let diagnostics_text = fs::read_to_string(&diagnostics_path).expect("diagnostics.json written");
    let expected_diagnostics = format!(
        "{}\n",
        canonical_json(&DiagnosticsDocument::from_diagnostics(
            psm.diagnostics.clone()
        ))
        .expect("canonical diagnostics")
    );
    assert_eq!(diagnostics_text, expected_diagnostics);
    let diagnostics_value: Value =
        serde_json::from_str(&diagnostics_text).expect("diagnostics.json is JSON");
    assert_eq!(diagnostics_value["schema"], "arrolio.diagnostics");
    assert_valid_schema("diagnostics", &diagnostics_value);

    let pps_text = fs::read_to_string(&pps_path).expect("pps.json written");
    let expected_pps = facade::pps_json(&lower_psm(&psm)).expect("canonical PPS");
    assert_eq!(pps_text, expected_pps);
    let pps_value: Value = serde_json::from_str(&pps_text).expect("pps.json is JSON");
    match &pps_value {
        Value::Array(pages) => {
            assert!(!pages.is_empty());
            for page in pages {
                assert_eq!(page["schema"], "arrolio.pps");
                assert_valid_schema("pps", page);
            }
        }
        Value::Object(_) => {
            assert_eq!(pps_value["schema"], "arrolio.pps");
            assert_valid_schema("pps", &pps_value);
        }
        other => panic!("unexpected PPS artifact shape: {other}"),
    }

    let stdout_output = run(&["layout", "--flavor", path_str(&flavor), path_str(&xml_path)]);
    assert_success(&stdout_output);
    assert_eq!(stdout_text(&stdout_output), layout_text);
}

#[test]
fn layout_applies_metadata_override() {
    let temp = TempDir::new("layout-metadata");
    let xml_path = temp.write("input.xml", minimal_xml());
    let flavor = flavor_dir();

    let output = run(&[
        "layout",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--metadata",
        "title=Custom title",
    ]);
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).expect("layout output is JSON");
    assert_eq!(value["document"]["title"], "Custom title");
}

#[test]
fn diagnostics_command_writes_artifact() {
    let temp = TempDir::new("diagnostics");
    let xml_path = temp.write("input.xml", minimal_xml());
    let diagnostics_path = temp.join("diag.json");
    let flavor = flavor_dir();

    let output = run(&[
        "diagnostics",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "-o",
        path_str(&diagnostics_path),
    ]);
    assert_success(&output);
    let text = fs::read_to_string(&diagnostics_path).expect("diagnostics.json written");
    assert!(text.ends_with('\n'));
    let value: Value = serde_json::from_str(&text).expect("diagnostics.json is JSON");
    assert_eq!(value["schema"], "arrolio.diagnostics");
    assert!(value["diagnostics"].is_array());
    assert_valid_schema("diagnostics", &value);

    let stdout_output = run(&[
        "diagnostics",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
    ]);
    assert_success(&stdout_output);
    assert_eq!(stdout_text(&stdout_output), text);
}

#[test]
fn content_command_dumps_content_json() {
    let temp = TempDir::new("content");
    let xml_path = temp.write("input.xml", minimal_xml());
    let content_path = temp.join("content.json");
    let flavor = flavor_dir();

    let output = run(&[
        "content",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "-o",
        path_str(&content_path),
    ]);
    assert_success(&output);
    let text = fs::read_to_string(&content_path).expect("content.json written");
    assert!(text.ends_with('\n'));
    let value: Value = serde_json::from_str(&text).expect("content.json is JSON");
    assert_eq!(value["schema"], "arrolio.content");
    assert_valid_schema("content", &value);
    assert!(!value["body"].as_array().expect("body is array").is_empty());
}

#[test]
fn fmt_canonicalizes_psm_pps_and_layoutspec_documents() {
    let temp = TempDir::new("fmt");

    let psm_fixture =
        fs::read_to_string(schemas_dir().join("fixtures/psm/valid-minimal.json")).unwrap();
    let psm: LayoutDocument = serde_json::from_str(&psm_fixture).unwrap();
    let psm_text = print_psm(&psm).expect("PSM prints");
    let psm_path = temp.write("doc.psm", &format!("# leading comment\n{psm_text}"));
    let output = run(&["fmt", path_str(&psm_path)]);
    assert_success(&output);
    assert_eq!(stdout_text(&output), psm_text);

    let pps_fixture =
        fs::read_to_string(schemas_dir().join("fixtures/pps/valid-minimal.json")).unwrap();
    let page: PagePresentation = serde_json::from_str(&pps_fixture).unwrap();
    let pps_text = print_pps(&page).expect("PPS prints");
    let pps_path = temp.write("doc.pps", &pps_text);
    let output = run(&["fmt", path_str(&pps_path)]);
    assert_success(&output);
    assert_eq!(stdout_text(&output), pps_text);

    let spec_fixture =
        fs::read_to_string(schemas_dir().join("fixtures/layoutspec/valid-minimal.json")).unwrap();
    let spec: LayoutSpec = serde_json::from_str(&spec_fixture).unwrap();
    let spec_text = print_layoutspec(&spec).expect("LayoutSpec prints");
    let spec_path = temp.write("doc.layoutspec", &spec_text);
    let output = run(&["fmt", path_str(&spec_path)]);
    assert_success(&output);
    assert_eq!(stdout_text(&output), spec_text);

    let unknown_path = temp.write("unknown.lang", "unknown \"0.1.0\" {}\n");
    let output = run(&["fmt", path_str(&unknown_path)]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).starts_with("arrolio: "));

    let malformed_path = temp.write("malformed.psm", "psm \"0.1.0\" { pages: [ }\n");
    let output = run(&["fmt", path_str(&malformed_path)]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn validate_accepts_valid_fixtures_and_rejects_invalid() {
    for model in ["content", "layoutspec", "psm", "pps", "diagnostics"] {
        let dir = schemas_dir().join("fixtures").join(model);
        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
            .expect("fixtures dir readable")
            .map(|entry| entry.expect("dir entry").path())
            .collect();
        entries.sort();
        for path in entries {
            let name = path
                .file_name()
                .expect("fixture file name")
                .to_string_lossy()
                .to_string();
            let output = run(&["validate", path_str(&path)]);
            if name.starts_with("valid-") {
                assert_success(&output);
                assert!(stdout_text(&output).contains("valid arrolio."));
            } else if name.starts_with("invalid-") {
                assert_eq!(
                    output.status.code(),
                    Some(2),
                    "{} should be rejected: {}",
                    path.display(),
                    stderr_text(&output)
                );
                assert!(stderr_text(&output).starts_with("arrolio: "));
            }
        }
    }

    let temp = TempDir::new("validate");
    let malformed = temp.write("malformed.json", "{ not json");
    let output = run(&["validate", path_str(&malformed)]);
    assert_eq!(output.status.code(), Some(2));

    let unknown_schema = temp.write(
        "unknown.json",
        r#"{"schema": "arrolio.unknown", "schema_version": "0.1.0"}"#,
    );
    let output = run(&["validate", path_str(&unknown_schema)]);
    assert_eq!(output.status.code(), Some(2));

    let wrong_version = temp.write(
        "wrong-version.json",
        r#"{"schema": "arrolio.diagnostics", "schema_version": "1.0.0", "diagnostics": []}"#,
    );
    let output = run(&["validate", path_str(&wrong_version)]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn help_and_version() {
    let output = run(&["--help"]);
    assert_success(&output);
    let text = stdout_text(&output);
    assert!(text.contains("Usage:"));
    assert!(text.contains("arrolio <command> [options]"));
    assert!(text.contains("render"));
    assert!(text.contains("layout"));
    assert!(text.contains("validate"));

    let output = run(&["help", "layout"]);
    assert_success(&output);
    assert!(stdout_text(&output).contains("--diagnostics"));

    let output = run(&["--version"]);
    assert_success(&output);
    assert_eq!(
        stdout_text(&output).trim(),
        format!("arrolio {}", env!("CARGO_PKG_VERSION"))
    );

    let output = run(&["render", "--help"]);
    assert_success(&output);
    assert!(stdout_text(&output).contains("--flavor"));
}

#[test]
fn usage_errors_exit_2() {
    let output = run(&["frobnicate"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).starts_with("arrolio: "));

    let output = run(&[]);
    assert_eq!(output.status.code(), Some(2));

    let temp = TempDir::new("usage");
    let xml_path = temp.write("input.xml", minimal_xml());
    let flavor = flavor_dir();

    let output = run(&[
        "layout",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--bogus",
    ]);
    assert_eq!(output.status.code(), Some(2));

    let output = run(&["layout", path_str(&xml_path)]);
    assert_eq!(output.status.code(), Some(2));

    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--conformance",
        "not-a-profile",
    ]);
    assert_eq!(output.status.code(), Some(2));

    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--metadata",
        "no-equals",
    ]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn missing_input_file_exits_1() {
    let temp = TempDir::new("missing");
    let missing = temp.join("does-not-exist.xml");
    let flavor = flavor_dir();

    let output = run(&["layout", "--flavor", path_str(&flavor), path_str(&missing)]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr_text(&output).starts_with("arrolio: "));

    let output = run(&["validate", path_str(&missing)]);
    assert_eq!(output.status.code(), Some(1));

    let output = run(&["cham", path_str(&missing)]);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn cham_converts_to_content_json() {
    let temp = TempDir::new("cham");
    let input_path = temp.write("cham.json", CHAM_JSON);
    let content_path = temp.join("content.json");

    let output = run(&["cham", path_str(&input_path), "-o", path_str(&content_path)]);
    assert_success(&output);
    let text = fs::read_to_string(&content_path).expect("content.json written");
    assert!(text.ends_with('\n'));
    let value: Value = serde_json::from_str(&text).expect("content.json is JSON");
    assert_eq!(value["schema"], "arrolio.content");
    assert_eq!(value["meta"]["title"], "老子");
    assert_valid_schema("content", &value);

    let stdout_output = run(&["cham", path_str(&input_path)]);
    assert_success(&stdout_output);
    assert_eq!(stdout_text(&stdout_output), text);

    let output = run(&["validate", path_str(&content_path)]);
    assert_success(&output);
    assert!(stdout_text(&output).contains("arrolio.content"));

    let bad_path = temp.write("bad.json", "{ \"meta\": {} }");
    let output = run(&["cham", path_str(&bad_path)]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn css_compiles_to_layoutspec_json() {
    let temp = TempDir::new("css");
    let css_path = temp.write(
        "input.css",
        "@page { size: A4; margin: 20mm; }\np { font-family: \"Times-Roman\"; font-size: 10pt; }\n",
    );
    let out_path = temp.join("layouts.json");

    let output = run(&["css", path_str(&css_path), "-o", path_str(&out_path)]);
    assert_success(&output);
    let text = fs::read_to_string(&out_path).expect("layouts.json written");
    assert!(text.ends_with('\n'));
    let value: Value = serde_json::from_str(&text).expect("layouts.json is JSON");
    assert_eq!(value["schema"], "arrolio.layoutspec");
    assert!(value["page_masters"]["body"].is_object());
    assert_valid_schema("layoutspec", &value);

    let warn_path = temp.write("warn.css", "p { background: pink; }\n");
    let output = run(&["css", path_str(&warn_path)]);
    assert_success(&output);
    let summary = stderr_text(&output);
    assert!(summary.contains("ARO-CSS-001"), "summary: {summary}");
    assert!(summary.contains("1 warning"), "summary: {summary}");
    let stdout_value: Value =
        serde_json::from_slice(&output.stdout).expect("stdout layoutspec is JSON");
    assert_eq!(stdout_value["schema"], "arrolio.layoutspec");
}

#[test]
fn fo_compiles_to_layoutspec_json() {
    let temp = TempDir::new("fo");
    let fo_path = temp.write("input.fo", FO_XML);
    let out_path = temp.join("layouts.json");

    let output = run(&["fo", path_str(&fo_path), "-o", path_str(&out_path)]);
    assert_success(&output);
    let summary = stderr_text(&output);
    assert!(summary.contains("ARO-FO-002"), "summary: {summary}");
    assert!(summary.contains("ARO-FO-001"), "summary: {summary}");
    let text = fs::read_to_string(&out_path).expect("layouts.json written");
    assert!(text.ends_with('\n'));
    let value: Value = serde_json::from_str(&text).expect("layouts.json is JSON");
    assert_eq!(value["schema"], "arrolio.layoutspec");
    assert!(value["page_masters"]["A4"].is_object());
    assert_valid_schema("layoutspec", &value);

    let bad_path = temp.write("bad.fo", "<html/>");
    let output = run(&["fo", path_str(&bad_path)]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).starts_with("arrolio: "));
}

#[test]
fn render_writes_svg_html_and_epub_formats() {
    let temp = TempDir::new("render-formats");
    let xml_path = temp.write("input.xml", minimal_xml());
    let tiny_path = temp.write(
        "tiny.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Tiny</title>
    <docidentifier>TEST 2</docidentifier>
  </bibdata>
</doc>
"#,
    );
    let flavor = flavor_dir();

    // Single-page SVG goes to one document.
    let svg_path = temp.join("out.svg");
    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&tiny_path),
        "--format",
        "svg",
        "-o",
        path_str(&svg_path),
    ]);
    assert_success(&output);
    let svg = fs::read_to_string(&svg_path).expect("SVG written");
    assert!(svg.starts_with("<svg "), "{svg}");
    assert!(svg.contains("viewBox=\"0 0 595.276 841.89\""), "{svg}");
    assert!(svg.trim_end().ends_with("</svg>"));

    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&tiny_path),
        "--format=svg",
    ]);
    assert_success(&output);
    assert_eq!(stdout_text(&output), svg);

    // Multi-page SVG writes one file per page named <output>.p<N>.svg.
    let pages_path = temp.join("pages.svg");
    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--format",
        "svg",
        "-o",
        path_str(&pages_path),
    ]);
    assert_success(&output);
    assert!(
        !pages_path.exists(),
        "multi-page SVG does not write a combined file"
    );
    let page_one = fs::read_to_string(temp.join("pages.svg.p1.svg")).expect("page 1 SVG");
    let page_two = fs::read_to_string(temp.join("pages.svg.p2.svg")).expect("page 2 SVG");
    assert!(page_one.starts_with("<svg ") && page_one.trim_end().ends_with("</svg>"));
    assert!(page_two.starts_with("<svg ") && page_two.trim_end().ends_with("</svg>"));

    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--format",
        "svg",
    ]);
    assert_success(&output);
    assert_eq!(stdout_text(&output), format!("{page_one}{page_two}"));

    let html_path = temp.join("out.html");
    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--format",
        "html",
        "-o",
        path_str(&html_path),
    ]);
    assert_success(&output);
    let html = fs::read_to_string(&html_path).expect("HTML written");
    assert!(html.starts_with("<!DOCTYPE html>"), "{html}");
    assert!(html.contains("arrolio-fixed-layout"), "{html}");
    assert!(html.contains("arrolio-page"), "{html}");

    let epub_path = temp.join("out.epub");
    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--format",
        "epub",
        "-o",
        path_str(&epub_path),
    ]);
    assert_success(&output);
    let epub = fs::read(&epub_path).expect("EPUB written");
    assert!(epub.starts_with(b"PK"), "EPUB is a ZIP archive");
    let entries = arrolio::zip::read_zip(&epub).expect("EPUB unzips");
    let mimetype = entries.get("mimetype").expect("mimetype entry");
    assert_eq!(mimetype.as_slice(), b"application/epub+zip");
}

#[test]
fn render_rejects_unknown_format_and_non_pdf_conformance() {
    let temp = TempDir::new("render-format-errors");
    let xml_path = temp.write("input.xml", minimal_xml());
    let flavor = flavor_dir();

    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--format",
        "docx",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).starts_with("arrolio: "));

    let output = run(&[
        "render",
        "--flavor",
        path_str(&flavor),
        path_str(&xml_path),
        "--format",
        "svg",
        "--conformance",
        "pdfa4",
    ]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn diff_command_compares_json_artifacts() {
    let temp = TempDir::new("diff");
    let expected = temp.write(
        "expected.json",
        "{\n  \"schema\": \"arrolio.psm\",\n  \"pages\": [{\"number\": 1, \"id\": \"pg1\"}],\n  \"title\": \"Sample\"\n}\n",
    );
    let actual = temp.write(
        "actual.json",
        r#"{"title":"Sample","pages":[{"id":"pg1","number":1}],"schema":"arrolio.psm"}"#,
    );

    let output = run(&["diff", path_str(&expected), path_str(&actual)]);
    assert_success(&output);
    assert!(stdout_text(&output).contains("identical"));

    let changed = temp.write(
        "changed.json",
        r#"{"schema":"arrolio.psm","pages":[{"number":2,"id":"pg1"}],"title":"Sample"}"#,
    );
    let output = run(&["diff", path_str(&expected), path_str(&changed)]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout_text(&output);
    assert!(
        text.contains("/pages/0/number changed: expected=1 actual=2"),
        "{text}"
    );

    let missing = temp.write(
        "missing.json",
        r#"{"schema":"arrolio.psm","pages":[{"number":1,"id":"pg1"}]}"#,
    );
    let output = run(&["diff", path_str(&expected), path_str(&missing)]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout_text(&output);
    assert!(
        text.contains("/title missing: expected=\"Sample\" actual=nil"),
        "{text}"
    );

    let invalid = temp.write("invalid.json", "{ not json");
    let output = run(&["diff", path_str(&expected), path_str(&invalid)]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).starts_with("arrolio: "));

    let missing_file = temp.join("absent.json");
    let output = run(&["diff", path_str(&expected), path_str(&missing_file)]);
    assert_eq!(output.status.code(), Some(2));

    let output = run(&["diff", path_str(&expected)]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn pps_lowers_golden_layout_json_to_pps() {
    let temp = TempDir::new("pps-golden");
    let golden_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/golden");
    let layout_path = golden_dir.join("layout.json");
    let pps_path = temp.join("pps.json");
    let diagnostics_path = temp.join("diagnostics.json");

    let output = run(&[
        "pps",
        path_str(&layout_path),
        "-o",
        path_str(&pps_path),
        "--diagnostics",
        path_str(&diagnostics_path),
    ]);
    assert_success(&output);
    let text = fs::read_to_string(&pps_path).expect("pps.json written");
    assert!(text.ends_with('\n'));
    let value: Value = serde_json::from_str(&text).expect("pps.json is JSON");
    let pages = value.as_array().expect("multi-page PPS is an array");
    assert_eq!(pages.len(), 3);
    for page in pages {
        assert_eq!(page["schema"], "arrolio.pps");
        assert_valid_schema("pps", page);
    }
    let first = &pages[0];
    let expected_first: Value = serde_json::from_str(
        &fs::read_to_string(golden_dir.join("page-1.pps.json")).expect("golden pps readable"),
    )
    .expect("golden pps is JSON");
    assert_eq!(first, &expected_first);
    assert_eq!(first["page"]["number"], 1);
    assert!(first["ops"].as_array().is_some_and(|ops| !ops.is_empty()));

    let diagnostics_text = fs::read_to_string(&diagnostics_path).expect("diagnostics.json written");
    let diagnostics_value: Value =
        serde_json::from_str(&diagnostics_text).expect("diagnostics is JSON");
    assert_eq!(diagnostics_value["schema"], "arrolio.diagnostics");
    assert_valid_schema("diagnostics", &diagnostics_value);

    let stdout_output = run(&["pps", path_str(&layout_path)]);
    assert_success(&stdout_output);
    assert_eq!(stdout_text(&stdout_output), text);
}

#[test]
fn pps_single_page_layout_and_input_validation() {
    let temp = TempDir::new("pps-single");
    let fixture = schemas_dir().join("fixtures/psm/valid-minimal.json");

    let output = run(&["pps", path_str(&fixture)]);
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).expect("PPS JSON");
    assert!(value.is_object(), "single page PPS is one document");
    assert_eq!(value["schema"], "arrolio.pps");
    assert_valid_schema("pps", &value);
    let document: LayoutDocument =
        serde_json::from_str(&fs::read_to_string(&fixture).expect("fixture readable"))
            .expect("valid PSM fixture");
    let expected = facade::pps_json(&lower_psm(&document)).expect("expected PPS");
    assert_eq!(stdout_text(&output), expected);

    let invalid = temp.write("invalid.json", "{ not json");
    let output = run(&["pps", path_str(&invalid)]);
    assert_eq!(output.status.code(), Some(2));

    let wrong_model = schemas_dir().join("fixtures/layoutspec/valid-minimal.json");
    let output = run(&["pps", path_str(&wrong_model)]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).contains("arrolio.psm"));

    let missing = temp.join("missing.json");
    let output = run(&["pps", path_str(&missing)]);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn new_commands_and_formats_appear_in_help() {
    let output = run(&["--help"]);
    assert_success(&output);
    let help = stdout_text(&output);
    assert!(help.contains("pps"), "{help}");
    assert!(help.contains("diff"), "{help}");

    let output = run(&["render", "--help"]);
    assert_success(&output);
    let help = stdout_text(&output);
    assert!(help.contains("--format"), "{help}");
    assert!(help.contains("svg"), "{help}");
    assert!(help.contains("html"), "{help}");
    assert!(help.contains("epub"), "{help}");

    let output = run(&["pps", "--help"]);
    assert_success(&output);
    assert!(stdout_text(&output).contains("--diagnostics"));

    let output = run(&["diff", "--help"]);
    assert_success(&output);
    assert!(stdout_text(&output).contains("expected.json"));
}

#[test]
fn fo_pdf_renders_directly_with_metadata_and_events() {
    let temp = TempDir::new("fo-pdf");
    let fo = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="Times-Roman" font-size="11pt">CLI FO PDF</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let input = temp.write("doc.fo", fo);
    let pdf = temp.join("doc.pdf");
    let events = temp.join("events.jsonl");
    let output = run(&[
        "fo-pdf",
        path_str(&input),
        "-o",
        path_str(&pdf),
        "--metadata",
        "title=CLI FO PDF",
        "--metadata",
        "lang=en",
        "--events",
        path_str(&events),
    ]);
    assert_success(&output);
    let bytes = fs::read(&pdf).expect("PDF written");
    assert!(bytes.starts_with(b"%PDF-"));
    let event_text = fs::read_to_string(&events).expect("events written");
    assert!(
        event_text.contains("\"kind\":\"page.start\""),
        "{event_text}"
    );
    assert!(
        event_text.contains("\"kind\":\"stream.end\""),
        "{event_text}"
    );

    let output = run(&["fo-pdf", "--help"]);
    assert_success(&output);
    assert!(stdout_text(&output).contains("--profile"));
    assert!(stdout_text(&output).contains("--font-dir"));

    let output = run(&[
        "fo-pdf",
        path_str(&input),
        "--profile",
        "bogus",
        "-o",
        path_str(&temp.join("bad.pdf")),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).contains("unsupported FO output profile"));
}

#[test]
fn xslt_transforms_xml_to_fo_and_pdf_without_a_jvm() {
    let temp = TempDir::new("xslt");
    let xml = r#"<?xml version="1.0"?><doc><title>CLI XSLT</title></doc>"#;
    let xsl = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:template match="/doc">
    <fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
      <fo:layout-master-set>
        <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
          <fo:region-body/>
        </fo:simple-page-master>
      </fo:layout-master-set>
      <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
          <fo:block font-family="Times-Roman" font-size="11pt"><xsl:value-of select="/doc/title"/></fo:block>
        </fo:flow>
      </fo:page-sequence>
    </fo:root>
  </xsl:template>
</xsl:stylesheet>
"#;
    let xml_path = temp.write("doc.xml", xml);
    let xsl_path = temp.write("doc.xsl", xsl);
    let fo_path = temp.join("doc.fo");
    let output = run(&[
        "xslt",
        path_str(&xml_path),
        "--stylesheet",
        path_str(&xsl_path),
        "-o",
        path_str(&fo_path),
    ]);
    assert_success(&output);
    let fo = fs::read_to_string(&fo_path).expect("FO written");
    assert!(fo.contains("CLI XSLT"), "{fo}");

    let pdf_path = temp.join("doc.pdf");
    let output = run(&[
        "xslt",
        path_str(&xml_path),
        "--stylesheet",
        path_str(&xsl_path),
        "-o",
        path_str(&fo_path),
    ]);
    assert_success(&output);
    let output = run(&[
        "fo-pdf",
        path_str(&fo_path),
        "-o",
        path_str(&pdf_path),
        "--metadata",
        "title=CLI XSLT",
    ]);
    assert_success(&output);
    assert!(fs::read(&pdf_path)
        .expect("PDF written")
        .starts_with(b"%PDF-"));

    let output = run(&[
        "fo-pdf",
        path_str(&xml_path),
        "--stylesheet",
        path_str(&xsl_path),
        "-o",
        path_str(&temp.join("xslt.pdf")),
    ]);
    assert_success(&output);
    assert!(fs::read(temp.join("xslt.pdf"))
        .expect("XSLT PDF written")
        .starts_with(b"%PDF-"));

    let output = run(&["xslt", "--help"]);
    assert_success(&output);
    assert!(stdout_text(&output).contains("--stylesheet"));
}
