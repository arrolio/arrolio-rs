//! SOTA 2027 gates: contrast auditing and provenance manifests for the
//! Rust runtime, aligned with the Ruby provenance/contrast contracts.

use arrolio::common::{Point, Style};
use arrolio::contrast::{audit, contrast_ratio, relative_luminance};
use arrolio::pps::{GlyphRun, Op, PagePresentation, PageRef, Resources};
use arrolio::provenance::{
    build_manifest, canonical_json, extract_manifest, sha256_hex, verify_manifest, ProvenanceConfig,
};
use arrolio::psm::{Orientation, TextDirection};
use serde_json::json;

fn run(id: &str, color: &str, size: f64) -> Op {
    Op::GlyphText {
        run: GlyphRun {
            font: "Times-Roman".to_string(),
            id: Some(id.to_string()),
            anchors: None,
            variation_selectors: None,
            glyphs: None,
            text: Some("contrast".to_string()),
            advances: vec![10.0],
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            baseline: Point { x: 10.0, y: 20.0 },
            size: Some(size),
            style: Some(Style {
                color: Some(color.to_string()),
                ..Style::default()
            }),
            decorations: None,
        },
    }
}

fn page(number: u32, ops: Vec<Op>) -> PagePresentation {
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number,
            page_master: None,
        },
        character_grid: None,
        ops,
        resources: Resources::default(),
    }
}

#[test]
fn wcag_contrast_ratios() {
    assert!((contrast_ratio("#000000", "#ffffff").unwrap() - 21.0).abs() < 0.01);
    assert!((relative_luminance("#ffffff").unwrap() - 1.0).abs() < 0.001);
    assert!(relative_luminance("#000000").unwrap() < 0.001);
    assert!(contrast_ratio("#777777", "#ffffff").unwrap() < 4.5);
    assert!(contrast_ratio("#767676", "#ffffff").unwrap() >= 4.5);
    assert!(contrast_ratio("not-a-colour", "#ffffff").is_none());
}

#[test]
fn contrast_audit_flags_low_contrast_and_accepts_large_text() {
    let pages = vec![page(
        1,
        vec![
            run("good", "#000000", 12.0),
            run("low", "#777777", 12.0),
            run("heading", "#777777", 18.0),
        ],
    )];
    let report = audit(&pages, "#ffffff");
    assert_eq!(report.pages, 1);
    assert!(!report.passed);
    assert_eq!(report.results.len(), 3);
    let low = report
        .results
        .iter()
        .find(|result| result.element_id == "low")
        .unwrap();
    assert!(!low.passed);
    assert_eq!(low.required, 4.5);
    let heading = report
        .results
        .iter()
        .find(|result| result.element_id == "heading")
        .unwrap();
    assert!(heading.large_text);
    assert_eq!(heading.required, 3.0);
    assert!(heading.passed);
    assert_eq!(report.machine_checks[0].failed, 1);
    assert!(report
        .manual_checks
        .iter()
        .any(|check| check.id == "pdfua2-reading-order"));
}

#[test]
fn sha256_matches_fips_vectors() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn provenance_manifest_is_deterministic_and_verifiable() {
    let config = ProvenanceConfig {
        issuer: "arrolio-test".to_string(),
        timestamp: "2026-12-31T00:00:00Z".to_string(),
        actions: vec![json!({"action": "c2pa.created"})],
        assertions: vec![json!({"label": "arrolio.test", "data": {"ok": true}})],
        claims: Default::default(),
    };
    let ingredients = json!({"content": {"alg": "sha256", "hash": "a"}});
    let first = build_manifest(&config, "pdfhash", ingredients.clone());
    let second = build_manifest(&config, "pdfhash", ingredients);
    assert_eq!(canonical_json(&first), canonical_json(&second));
    let id = first["manifest_id"].as_str().unwrap().to_string();
    assert_eq!(id.len(), 64);
    assert_eq!(canonical_json(&first), canonical_json(&first));

    let pdf = format!(
        "%PDF-1.7\n1 0 obj << /Type /Filespec /AFRelationship /Data >> endobj\n2 0 obj << /Length 10 >>\nstream\n{}\nendstream\nendobj\n%%EOF\n",
        canonical_json(&first)
    );
    let extracted = extract_manifest(pdf.as_bytes()).unwrap();
    assert_eq!(extracted["manifest_id"], first["manifest_id"]);
    let verification = verify_manifest(&extracted);
    assert!(verification.manifest_id_valid);
    assert!(!verification.signed);
    assert!(!verification.valid());
    assert!(verification
        .errors
        .iter()
        .any(|error| error.contains("unsigned")));

    let mut tampered = extracted.clone();
    tampered["issuer"] = json!("attacker");
    assert!(!verify_manifest(&tampered).manifest_id_valid);
}

#[test]
fn extract_manifest_rejects_missing_pdf() {
    let error = extract_manifest(b"%PDF-1.7\n%%EOF\n").unwrap_err();
    assert!(error.contains("no provenance manifest"));
}

#[test]
fn verifies_ruby_signed_provenance_manifest() {
    let raw = include_str!("fixtures/ruby_provenance_manifest.json");
    let manifest: serde_json::Value = serde_json::from_str(raw).unwrap();
    let verification = verify_manifest(&manifest);
    assert_eq!(verification.issuer, "Arrolio Test Publisher");
    assert_eq!(verification.timestamp, "2026-01-02T03:04:05Z");
    assert!(verification.manifest_id_valid);
    assert!(verification.signed);
    let openssl_available = std::process::Command::new("openssl")
        .arg("version")
        .output()
        .is_ok_and(|output| output.status.success());
    if openssl_available {
        assert!(verification.signature_valid, "{:?}", verification.errors);
        assert!(verification.valid());
    }
}
