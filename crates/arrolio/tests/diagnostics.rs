//! Diagnostics contract tests: engine conditions, PSM validation, PPS
//! lowering, renderer reports, the diagnostics.json artifact and schema
//! envelope validation.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value as JsonValue;

use arrolio::common::{Alignment, Direction, Length, Point, Rect, WritingMode};
use arrolio::content::Content;
use arrolio::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticStage, DiagnosticsDocument, Severity,
};
use arrolio::engine::{layout_flowables, layout_text, Flowable};
use arrolio::flowables::{ImageFlowable, LineBreak, TextFlowable, TextStyle};
use arrolio::layoutspec::{LayoutSpec, Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::{
    lower_psm, lower_psm_with_diagnostics, DrawBody, FontResource, GlyphRun, ImageDraw,
    ImageFormat, ImageResource, Op, PagePresentation, PageRef, Resources,
};
use arrolio::psm::{
    validate_psm, BoxItem, DocumentInfo, LayoutDocument, Orientation, StructChild, TextDirection,
    TextRun,
};
use arrolio::render_pdf::{
    render_pdf_with_options_and_report, render_pdf_with_report, RenderOptions,
};
use arrolio::textlayout::ParagraphRun;
use arrolio::{canonical_json, validate_envelope, SCHEMA_VERSION};

use common::font::{build_font, write_font, FontSpec};

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn fixture(model: &str, name: &str) -> String {
    fs::read_to_string(schemas_dir().join("fixtures").join(model).join(name))
        .unwrap_or_else(|err| panic!("fixture {model}/{name} readable: {err}"))
}

fn read_json(path: &Path) -> JsonValue {
    serde_json::from_str(&fs::read_to_string(path).unwrap())
        .unwrap_or_else(|err| panic!("{} is valid JSON: {err}", path.display()))
}

fn merged_schema(model: &str) -> JsonValue {
    let dir = schemas_dir();
    let mut schema = read_json(&dir.join(format!("{model}.schema.json")));
    let common = read_json(&dir.join("common.schema.json"));
    let diagnostics = read_json(&dir.join("diagnostics.schema.json"));
    let mut defs = schema
        .get("$defs")
        .and_then(JsonValue::as_object)
        .cloned()
        .unwrap_or_default();
    for source in [&common, &diagnostics] {
        if let Some(source_defs) = source.get("$defs").and_then(JsonValue::as_object) {
            for (name, value) in source_defs {
                defs.entry(name.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    schema
        .as_object_mut()
        .expect("schema is an object")
        .insert("$defs".to_string(), JsonValue::Object(defs));
    rewrite_refs(&mut schema);
    schema
}

fn rewrite_refs(value: &mut JsonValue) {
    match value {
        JsonValue::Object(map) => {
            for (key, child) in map.iter_mut() {
                if key == "$ref" {
                    if let JsonValue::String(text) = child {
                        if let Some(rest) = text.strip_prefix("common.schema.json#/") {
                            *text = format!("#/{rest}");
                        } else if let Some(rest) = text.strip_prefix("diagnostics.schema.json#/") {
                            *text = format!("#/{rest}");
                        }
                    }
                } else {
                    rewrite_refs(child);
                }
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                rewrite_refs(item);
            }
        }
        _ => {}
    }
}

fn validate_document(model: &str, document: &JsonValue) -> Result<(), String> {
    let schema = merged_schema(model);
    let validator = jsonschema::validator_for(&schema).map_err(|err| err.to_string())?;
    validator.validate(document).map_err(|err| err.to_string())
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

fn style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_fallbacks: Vec::new(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        margin_right: 0.0,
        text_indent: 0.0,
        fill_color: None,
        underline: false,
        overline: false,
        emphasis_dot: false,
        wavy: false,
        side_line: None,
        line_pitch: None,
        widows: 1,
        keep_together: false,
        keep_with_next: false,
        page_break_before: false,
        page_break_after: false,
        page: None,
        running: None,
        line_break: LineBreak::Greedy,
        writing_mode: WritingMode::LrTb,
        text_orientation: Default::default(),
        combine_upright: None,
        text_autospace: false,
        font_kerning: false,
        hyphenate: false,
        hyphenation_lang: None,
    }
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Diagnostics test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn text(content: &str, style: TextStyle) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(content, style.font_size)],
        style,
    ))
}

fn stage_of(diagnostic: &Diagnostic) -> Option<DiagnosticStage> {
    match diagnostic.source.as_ref() {
        Some(DiagnosticSource::Structured(source)) => source.stage,
        _ => None,
    }
}

fn page_of(diagnostic: &Diagnostic) -> Option<u32> {
    match diagnostic.source.as_ref() {
        Some(DiagnosticSource::Structured(source)) => source.page,
        _ => None,
    }
}

#[test]
fn happy_path_engine_flows_emit_no_diagnostics() {
    let flowables = vec![
        text("Hello world", style()),
        Flowable::Image(ImageFlowable::new("fig.png", 100.0, 50.0).with_display_width(100.0)),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);
    assert_eq!(document.pages.len(), 1);
    assert!(
        document.diagnostics.is_empty(),
        "happy path diagnostics: {:?}",
        document.diagnostics
    );

    // A long paragraph that paginates normally also stays diagnostic-free.
    let long = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("word ".repeat(2000), 10.0)],
        style(),
    ));
    let document = layout_flowables(&master(), "body", &[long], document_info(), None);
    assert!(document.pages.len() > 1);
    assert!(
        document.diagnostics.is_empty(),
        "paginated happy path diagnostics: {:?}",
        document.diagnostics
    );

    // Vertical margins on a paginating paragraph stay box-clean too.
    let margined = TextStyle {
        margin_top: 4.0,
        margin_bottom: 4.0,
        ..style()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("word ".repeat(2000), 10.0)],
        margined,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    assert!(document.pages.len() > 1);
    assert!(
        document.diagnostics.is_empty(),
        "margined paginated diagnostics: {:?}",
        document.diagnostics
    );
}

#[test]
fn engine_reports_unfragmentable_content_larger_than_region() {
    let image = ImageFlowable::new("fig.png", 100.0, 1000.0).with_display_width(100.0);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Image(image)],
        document_info(),
        None,
    );
    let diagnostic = document
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-ENGINE-002")
        .unwrap_or_else(|| panic!("expected ARO-ENGINE-002 in {:?}", document.diagnostics));
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(stage_of(diagnostic), Some(DiagnosticStage::Engine));
    assert_eq!(page_of(diagnostic), Some(1));
    assert_eq!(document.pages.len(), 1);
}

#[test]
fn engine_reports_overflow_when_splittable_content_cannot_fit_region() {
    let oversized_style = TextStyle {
        font_size: 1000.0,
        ..style()
    };
    let flowable = text("Oversized line", oversized_style);
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let diagnostic = document
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-ENGINE-001")
        .unwrap_or_else(|| panic!("expected ARO-ENGINE-001 in {:?}", document.diagnostics));
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(stage_of(diagnostic), Some(DiagnosticStage::Engine));
    assert_eq!(page_of(diagnostic), Some(1));
}

#[test]
fn engine_reports_relaxed_keep_together_for_taller_than_page_content() {
    let keep_style = TextStyle {
        keep_together: true,
        ..style()
    };
    let flowable = text(&"word ".repeat(2000), keep_style);
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    assert!(
        document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "ARO-ENGINE-003"),
        "expected ARO-ENGINE-003 in {:?}",
        document.diagnostics
    );
    let relaxed = document
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-ENGINE-003")
        .unwrap();
    assert_eq!(relaxed.severity, Severity::Warning);
    assert_eq!(stage_of(relaxed), Some(DiagnosticStage::Engine));
    assert!(document.pages.len() > 1);
}

#[test]
fn validate_psm_reports_missing_anchor_and_structure_box_ids() {
    let json = fixture("psm", "valid-minimal.json");
    let mut document: LayoutDocument = serde_json::from_str(&json).unwrap();
    assert!(validate_psm(&document).is_empty());

    document.anchors[0].box_id = "missing-anchor-box".to_string();
    document
        .structure
        .children
        .push(StructChild::BoxRef(arrolio::psm::BoxRef {
            box_id: "missing-structure-box".to_string(),
        }));

    let diagnostics = validate_psm(&document);
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "ARO-PSM-002")
            .count(),
        2,
        "diagnostics: {diagnostics:?}"
    );
    let anchor_diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message.contains("missing-anchor-box"))
        .expect("anchor diagnostic");
    assert_eq!(anchor_diagnostic.severity, Severity::Error);
    assert_eq!(stage_of(anchor_diagnostic), Some(DiagnosticStage::Psm));
    assert_eq!(page_of(anchor_diagnostic), Some(1));
    let structure_diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message.contains("missing-structure-box"))
        .expect("structure diagnostic");
    assert_eq!(stage_of(structure_diagnostic), Some(DiagnosticStage::Psm));
}

#[test]
fn validate_psm_reports_unresolved_box_geometry() {
    let json = fixture("psm", "valid-minimal.json");
    let mut document: LayoutDocument = serde_json::from_str(&json).unwrap();
    match &mut document.pages[0].regions[0].items[0] {
        BoxItem::TextBlock(block) => block.rect.x = f64::NAN,
        other => panic!("expected text block, got {other:?}"),
    }
    let diagnostics = validate_psm(&document);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "ARO-PSM-001"),
        "diagnostics: {diagnostics:?}"
    );
}

#[test]
fn engine_emitted_psm_passes_validation() {
    let flowables = vec![
        text("Hello world", style()),
        text("Second paragraph", style()),
    ];
    let document = layout_flowables(&master(), "body", &flowables, document_info(), None);
    assert!(document.validate_psm().is_empty());
    assert!(validate_psm(&document).is_empty());
}

#[test]
fn pps_lowering_reports_unsupported_constructs() {
    let json = fixture("psm", "valid-minimal.json");
    let mut document: LayoutDocument = serde_json::from_str(&json).unwrap();
    document.pages[0].regions[0]
        .items
        .push(BoxItem::TextRun(TextRun {
            id: "loose-run".to_string(),
            font: "Times-Roman".to_string(),
            size: 11.0,
            text: Some("A".to_string()),
            glyphs: None,
            advances: Some(vec![7.0]),
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            style: None,
            decorations: None,
        }));

    let (pages, diagnostics) = lower_psm_with_diagnostics(&document);
    assert_eq!(pages.len(), 1);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "ARO-PPS-001"),
        "diagnostics: {diagnostics:?}"
    );
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-PPS-001")
        .unwrap();
    assert_eq!(stage_of(diagnostic), Some(DiagnosticStage::Pps));
    assert_eq!(page_of(diagnostic), Some(1));

    // The legacy lowering API still returns the pages and discards diagnostics.
    assert_eq!(lower_psm(&document).len(), 1);
}

#[test]
fn diagnostics_document_artifact_is_schema_valid_and_canonical() {
    let diagnostic = Diagnostic::new(
        "ARO-ENGINE-001",
        Severity::Error,
        "content overflow: text does not fit the destination region",
    )
    .unwrap()
    .with_source(DiagnosticSource::Structured(
        arrolio::DiagnosticSourceObject {
            stage: Some(DiagnosticStage::Engine),
            page: Some(2),
            ..Default::default()
        },
    ));
    let document = DiagnosticsDocument::from_diagnostics(vec![diagnostic.clone()]);
    assert_eq!(document.schema, "arrolio.diagnostics");
    assert_eq!(document.schema_version, SCHEMA_VERSION);

    let value = serde_json::to_value(&document).expect("serializes");
    let result = validate_document("diagnostics", &value);
    assert!(result.is_ok(), "diagnostics artifact invalid: {result:?}");

    let canonical = document.to_canonical_json().expect("canonical json");
    let parsed: JsonValue = serde_json::from_str(&canonical).expect("canonical parses");
    assert_eq!(parsed, value);
    assert_eq!(
        canonical,
        canonical_json(&document).expect("canonical helper matches")
    );
    let compact = document
        .to_canonical_compact_json()
        .expect("compact canonical json");
    let compact_parsed: DiagnosticsDocument =
        serde_json::from_str(&compact).expect("compact parses");
    assert_eq!(compact_parsed, document);

    let psm_json = fixture("psm", "valid-minimal.json");
    let psm: LayoutDocument = serde_json::from_str(&psm_json).unwrap();
    let artifact = psm.diagnostics_document();
    assert_eq!(artifact.diagnostics, psm.diagnostics);
    let artifact_value = serde_json::to_value(&artifact).expect("artifact serializes");
    assert!(validate_document("diagnostics", &artifact_value).is_ok());
}

fn font_resource(name: &str) -> FontResource {
    FontResource {
        name: name.to_string(),
        program: None,
        cid: None,
        widths: None,
        to_unicode: None,
        subset: None,
        embedded: None,
        vertical_metrics: None,
    }
}

fn glyph_run(font: &str, text: &str) -> Op {
    Op::GlyphText {
        run: GlyphRun {
            font: font.to_string(),
            glyphs: None,
            text: Some(text.to_string()),
            advances: Vec::new(),
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            baseline: Point { x: 72.0, y: 50.0 },
            size: Some(12.0),
            style: None,
            decorations: None,
            id: None,
            anchors: None,
            variation_selectors: None,
        },
    }
}

fn presentation(
    ops: Vec<Op>,
    fonts: BTreeMap<String, FontResource>,
    images: BTreeMap<String, ImageResource>,
) -> PagePresentation {
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: SCHEMA_VERSION.to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        ops,
        resources: Resources {
            fonts: Some(fonts),
            images: Some(images),
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

#[test]
fn renderer_report_is_empty_for_a_clean_render() {
    let mut fonts = BTreeMap::new();
    fonts.insert("F1".to_string(), font_resource("Times-Roman"));
    let page = presentation(vec![glyph_run("F1", "Hello")], fonts, BTreeMap::new());
    let report = render_pdf_with_report(&page, 200.0, 100.0).expect("renders");
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert!(report.bytes.starts_with(b"%PDF-"));
}

#[test]
fn renderer_reports_missing_font_and_missing_image() {
    let mut fonts = BTreeMap::new();
    fonts.insert("F1".to_string(), font_resource("MissingFace"));
    let mut images = BTreeMap::new();
    images.insert(
        "I1".to_string(),
        ImageResource {
            format: ImageFormat::Png,
            image_ref: "/does/not/exist-arrolio.png".to_string(),
            width: Some(10),
            height: Some(10),
        },
    );
    let page = presentation(
        vec![
            glyph_run("F1", "A"),
            Op::Draw {
                body: DrawBody::Image(ImageDraw {
                    image: "I1".to_string(),
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 10.0,
                        height: 10.0,
                    },
                }),
            },
        ],
        fonts,
        images,
    );
    let mut font_paths = BTreeMap::new();
    font_paths.insert(
        "MissingFace".to_string(),
        "/does/not/exist-arrolio.ttf".to_string(),
    );
    let report = render_pdf_with_options_and_report(
        &page,
        100.0,
        100.0,
        &RenderOptions {
            font_paths,
            ..RenderOptions::default()
        },
    )
    .expect("missing files do not fail the render");
    assert!(
        report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "ARO-RENDERER-002"),
        "diagnostics: {:?}",
        report.diagnostics
    );
    let image_diagnostic = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-RENDERER-003")
        .unwrap_or_else(|| panic!("expected ARO-RENDERER-003 in {:?}", report.diagnostics));
    assert_eq!(image_diagnostic.severity, Severity::Warning);
    assert_eq!(stage_of(image_diagnostic), Some(DiagnosticStage::Renderer));
    assert_eq!(page_of(image_diagnostic), Some(1));
}

#[test]
fn renderer_reports_glyph_missing_from_embedded_font() {
    let dir =
        std::env::temp_dir().join(format!("arrolio-diagnostics-glyph-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    let font_path = dir.join("TestFamily.ttf");
    write_font(&font_path, &build_font(&FontSpec::default()));

    let mut fonts = BTreeMap::new();
    fonts.insert("F1".to_string(), font_resource("TestFamily"));
    let page = presentation(vec![glyph_run("F1", "AZ")], fonts, BTreeMap::new());
    let mut font_paths = BTreeMap::new();
    font_paths.insert(
        "TestFamily".to_string(),
        font_path.to_string_lossy().into_owned(),
    );
    let report = render_pdf_with_options_and_report(
        &page,
        200.0,
        100.0,
        &RenderOptions {
            font_paths,
            ..RenderOptions::default()
        },
    )
    .expect("renders");
    let diagnostic = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-RENDERER-001")
        .unwrap_or_else(|| panic!("expected ARO-RENDERER-001 in {:?}", report.diagnostics));
    assert_eq!(diagnostic.severity, Severity::Warning);
    assert!(diagnostic.message.contains('Z'), "{}", diagnostic.message);
    assert!(String::from_utf8_lossy(&report.bytes).contains("/Subtype /Type0"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn envelope_validation_accepts_same_major_and_rejects_unknown_or_major_bump() {
    assert!(validate_envelope("arrolio.psm", "0.1.0").is_ok());
    assert!(validate_envelope("arrolio.pps", "0.2.5").is_ok());
    assert!(validate_envelope("arrolio.content", "0.1.0-rc.1").is_ok());
    assert!(validate_envelope("arrolio.unknown", "0.1.0").is_err());
    assert!(validate_envelope("arrolio.psm", "1.0.0").is_err());
    assert!(validate_envelope("arrolio.psm", "0.1").is_err());
    assert!(validate_envelope("arrolio.psm", "not-a-version").is_err());

    let content: Content = serde_json::from_str(&fixture("content", "valid-minimal.json")).unwrap();
    assert!(content.validate_envelope().is_ok());
    let mut bad = content.clone();
    bad.schema_version = "1.0.0".to_string();
    assert!(bad.validate_envelope().is_err());
    let mut wrong_schema = content.clone();
    wrong_schema.schema = "arrolio.psm".to_string();
    assert!(wrong_schema.validate_envelope().is_err());

    let layoutspec: LayoutSpec =
        serde_json::from_str(&fixture("layoutspec", "valid-minimal.json")).unwrap();
    assert!(layoutspec.validate_envelope().is_ok());
    let mut bad_spec = layoutspec;
    bad_spec.schema_version = "2.0.0".to_string();
    assert!(bad_spec.validate_envelope().is_err());

    let psm: LayoutDocument = serde_json::from_str(&fixture("psm", "valid-minimal.json")).unwrap();
    assert!(psm.validate_envelope().is_ok());
    let mut bad_psm = psm;
    bad_psm.schema_version = "1.2.0".to_string();
    assert!(bad_psm.validate_envelope().is_err());

    let pps: PagePresentation =
        serde_json::from_str(&fixture("pps", "valid-minimal.json")).unwrap();
    assert!(pps.validate_envelope().is_ok());
    let mut bad_pps = pps;
    bad_pps.schema_version = "10.0.0".to_string();
    assert!(bad_pps.validate_envelope().is_err());

    let diagnostics = DiagnosticsDocument::default();
    assert!(diagnostics.validate_envelope().is_ok());
    let mut bad_diagnostics = diagnostics;
    bad_diagnostics.schema_version = "1.0.0".to_string();
    assert!(bad_diagnostics.validate_envelope().is_err());
}

#[test]
fn engine_diagnostic_source_carries_structured_context() {
    let oversized_style = TextStyle {
        font_size: 1000.0,
        ..style()
    };
    let document = layout_text(
        &master(),
        "body",
        &[TextFlowable::new(
            vec![ParagraphRun::plain("Big", oversized_style.font_size)],
            oversized_style,
        )],
        document_info(),
    );
    let diagnostic = document
        .diagnostics
        .first()
        .unwrap_or_else(|| panic!("expected an engine diagnostic"));
    match diagnostic.source.as_ref().expect("structured source") {
        DiagnosticSource::Structured(source) => {
            assert_eq!(source.stage, Some(DiagnosticStage::Engine));
            assert_eq!(source.page, Some(1));
            assert_eq!(
                source.extra.get("region").and_then(JsonValue::as_str),
                Some("body")
            );
            assert!(source.extra.contains_key("flowable"));
            assert!(source.extra.contains_key("overflow_pt"));
        }
        other => panic!("expected structured source, got {other:?}"),
    }
}
