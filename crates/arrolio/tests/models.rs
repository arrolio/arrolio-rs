use std::fs;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::Serialize;

use arrolio::content::Content;
use arrolio::diagnostics::{Diagnostic, DiagnosticCodeRegistry, DiagnosticsDocument, Severity};
use arrolio::layoutspec::{LayoutSpec, Selector};
use arrolio::pps::PagePresentation;
use arrolio::psm::LayoutDocument;
use arrolio::registry::AnnotationKindRegistry;
use arrolio::{canonical_json, SCHEMA_VERSION};

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn fixture(model: &str, name: &str) -> String {
    fs::read_to_string(schemas_dir().join("fixtures").join(model).join(name))
        .unwrap_or_else(|err| panic!("fixture {model}/{name} readable: {err}"))
}

fn round_trip<T>(json: &str)
where
    T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug,
{
    let first: T = serde_json::from_str(json).expect("fixture deserializes");
    let serialized = serde_json::to_string(&first).expect("model serializes");
    let second: T = serde_json::from_str(&serialized).expect("serialized model deserializes");
    assert_eq!(first, second, "model round-trip must be stable");
}

#[test]
fn content_fixtures_round_trip() {
    for name in [
        "valid-minimal.json",
        "valid-cham.json",
        "valid-metanorma.json",
    ] {
        round_trip::<Content>(&fixture("content", name));
    }
}

#[test]
fn layoutspec_fixture_round_trips() {
    round_trip::<LayoutSpec>(&fixture("layoutspec", "valid-minimal.json"));
}

#[test]
fn psm_fixture_round_trips() {
    let json = fixture("psm", "valid-minimal.json");
    round_trip::<LayoutDocument>(&json);

    let doc: LayoutDocument = serde_json::from_str(&json).unwrap();
    assert_eq!(doc.schema, "arrolio.psm");
    assert_eq!(doc.schema_version, SCHEMA_VERSION);
    assert_eq!(doc.pages[0].number, 1);
    // Canonical geometry: top-left origin, points.
    assert!((doc.pages[0].media_box.width - 595.28).abs() < 1e-9);
    assert_eq!(doc.streams[0].flow.to_string(), "body");
    // Run decorations ride on text runs.
    let boxed = &doc.pages[0].regions[0].items[0];
    let serde_json::Value::Object(obj) = serde_json::to_value(boxed).unwrap() else {
        panic!("text block should serialize as an object");
    };
    assert_eq!(obj["type"], "text_block");
    assert_eq!(obj["lines"][0]["items"][0]["type"], "text_run");
    assert_eq!(
        obj["lines"][0]["items"][0]["decorations"][0]["kind"],
        "wavy"
    );
}

#[test]
fn pps_fixture_round_trips() {
    let json = fixture("pps", "valid-minimal.json");
    round_trip::<PagePresentation>(&json);
    let doc: PagePresentation = serde_json::from_str(&json).unwrap();
    assert_eq!(doc.page.number, 1);
    assert_eq!(doc.ops.len(), 6);
    let first_value = serde_json::to_value(&doc.ops[0]).unwrap();
    assert_eq!(first_value["op"], "draw");
    let glyph_value = serde_json::to_value(&doc.ops[2]).unwrap();
    assert_eq!(glyph_value["op"], "glyph_text");
    assert_eq!(glyph_value["run"]["direction"], "ltr");
}

#[test]
fn diagnostics_fixture_round_trips() {
    round_trip::<DiagnosticsDocument>(&fixture("diagnostics", "valid-minimal.json"));
}

#[test]
fn selector_grammar_accepts_and_rejects() {
    let valid = [
        "paragraph",
        "heading:first",
        "heading:left",
        "heading:right",
        "heading:nth(2)",
        "caption,note",
        "table-cell:first",
    ];
    for selector in valid {
        let parsed: Selector = selector
            .parse()
            .unwrap_or_else(|err| panic!("selector {selector:?} should parse: {err}"));
        assert_eq!(parsed.to_string(), selector);
    }
    let parsed: Selector = "heading:nth(2), caption".parse().unwrap();
    assert_eq!(parsed.to_string(), "heading:nth(2),caption");

    let invalid = [
        "",
        "paragraph:hover",
        ":first",
        "para > span",
        "a,,b",
        "heading:nth(x)",
    ];
    for selector in invalid {
        assert!(
            selector.parse::<Selector>().is_err(),
            "selector {selector:?} should be rejected"
        );
    }
}

#[test]
fn diagnostic_registry_is_shared_and_validated() {
    let registry = DiagnosticCodeRegistry::builtin();
    assert!(registry.is_known("ARO-ENGINE-003"));
    assert!(!registry.is_known("ARO-NOPE-999"));
    assert!(registry.codes().count() >= 20);
    let entry = registry.get("ARO-FO-001").unwrap();
    assert_eq!(entry.stage, arrolio::DiagnosticStage::FrontendFo);
    assert!(!entry.docs.is_empty());

    let ok = Diagnostic::new(
        "ARO-FO-001",
        Severity::Warning,
        "Unsupported XSL-FO element",
    )
    .unwrap();
    assert_eq!(ok.code, "ARO-FO-001");
    assert!(Diagnostic::new("ARO-NOPE-999", Severity::Warning, "x").is_err());

    let bad_format: Result<Diagnostic, _> =
        serde_json::from_str(r#"{"code":"BAD-CODE","severity":"warning","message":"x"}"#);
    assert!(bad_format.is_err());
    let unknown: Result<Diagnostic, _> =
        serde_json::from_str(r#"{"code":"ARO-NOPE-999","severity":"warning","message":"x"}"#);
    assert!(unknown.is_err());
}

#[test]
fn annotation_kind_registry_pins_cham_kinds() {
    let registry = AnnotationKindRegistry::builtin();
    assert_eq!(registry.kinds().count(), 20);
    for kind in [
        "pron",
        "pinyin",
        "bpmf",
        "jyutping",
        "fanqie",
        "zhiyin",
        "tone",
        "meaning",
        "person",
        "place",
        "event",
        "date",
        "allusion",
        "commentary",
        "translation",
        "collation",
        "variant",
        "skqs-variant",
        "see-also",
        "speaker",
    ] {
        assert!(registry.is_known(kind), "missing kind {kind}");
    }
    assert_eq!(registry.display_order("pron"), 1);
    assert_eq!(registry.display_order("speaker"), 12);
    assert_eq!(registry.display_order("custom-unknown"), 99);
}

#[test]
fn unknown_annotation_kind_round_trips() {
    let mut doc: Content = serde_json::from_str(&fixture("content", "valid-cham.json")).unwrap();
    doc.annotations.as_mut().unwrap()[0].kind = "my-custom-kind".to_string();
    let json = serde_json::to_string(&doc).unwrap();
    let back: Content = serde_json::from_str(&json).unwrap();
    assert_eq!(back.annotations.unwrap()[0].kind, "my-custom-kind");
}

#[test]
fn canonical_json_is_sorted_and_stable() {
    let doc: LayoutDocument = serde_json::from_str(&fixture("psm", "valid-minimal.json")).unwrap();
    let first = canonical_json(&doc).unwrap();
    let second = canonical_json(&doc).unwrap();
    assert_eq!(first, second);
    let anchors = first.find("\"anchors\"").unwrap();
    let diagnostics = first.find("\"diagnostics\"").unwrap();
    assert!(anchors < diagnostics);
    assert!(first.contains(SCHEMA_VERSION));
}
