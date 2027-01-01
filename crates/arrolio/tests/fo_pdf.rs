//! Pure-Rust XSL-FO 1.1 → PDF API tests: deterministic rendering, metadata,
//! resource base-dir resolution, layout-stream events and prepress profiles.

use std::collections::BTreeMap;

use arrolio::fo::{compile_with_options, FoCompileOptions};
use arrolio::fo_manifest::normalized_manifest_json;
use arrolio::fo_pdf::{render_pdf, FoOutputProfile, FoRenderOptions, DEFAULT_METADATA_DATE};
use arrolio::render_pdf::DocumentMetadata;
use arrolio::stream::EventEnvelope;

const SIMPLE_FO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body margin-top="10mm" margin-bottom="12mm"/>
      <fo:region-after extent="12mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:static-content flow-name="after">
      <fo:block text-align="center" font-family="Times-Roman" font-size="9pt"><fo:page-number/></fo:block>
    </fo:static-content>
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="Times-Roman" font-size="11pt" text-align="justify">
        Hello <fo:inline>world</fo:inline>.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;

const IMAGE_FO: &str = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block><fo:external-graphic src="assets/logo.png" width="20mm" height="10mm"/></fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;

fn cmyk_profile() -> Vec<u8> {
    let mut profile = vec![0u8; 132];
    profile[8] = 2;
    profile[12..16].copy_from_slice(b"prtr");
    profile[16..20].copy_from_slice(b"CMYK");
    profile[36..40].copy_from_slice(b"acsp");
    profile
}

#[test]
fn fo_xml_renders_pdf_with_psm_pps_and_metadata() {
    let options = FoRenderOptions {
        metadata: DocumentMetadata {
            title: Some("FO sample".to_string()),
            author: Some("Arrolio".to_string()),
            lang: Some("en".to_string()),
            ..DocumentMetadata::default()
        },
        ..FoRenderOptions::default()
    };
    let report = render_pdf(SIMPLE_FO, &options).expect("FO renders to PDF");
    assert!(report.bytes.starts_with(b"%PDF-"));
    assert_eq!(report.psm.pages.len(), 1);
    assert_eq!(report.pps.len(), 1);
    assert_eq!(report.psm.document.title, "FO sample");
    assert_eq!(report.psm.document.lang, "en");
    assert!(report.layout_stream_jsonl.is_none());
    let parsed = eikogram_pdf::parse(&report.bytes).expect("valid PDF");
    assert_eq!(parsed.pages().len(), 1);

    let again = render_pdf(SIMPLE_FO, &options).expect("second render");
    assert_eq!(report.bytes, again.bytes, "deterministic bytes");
}

#[test]
fn fo_render_can_emit_layout_stream_events() {
    let options = FoRenderOptions {
        emit_layout_stream: true,
        ..FoRenderOptions::default()
    };
    let report = render_pdf(SIMPLE_FO, &options).expect("FO renders");
    let jsonl = report
        .layout_stream_jsonl
        .as_deref()
        .expect("layout stream requested");
    let events: Vec<EventEnvelope> = jsonl
        .lines()
        .map(EventEnvelope::from_json_line)
        .collect::<arrolio::Result<_>>()
        .expect("valid canonical event lines");
    assert!(!events.is_empty());
    assert_eq!(events[0].protocol, 1);
    assert_eq!(events[0].kind, "page.start");
    assert_eq!(events.last().unwrap().kind, "stream.end");
    assert!(events.iter().any(|event| event.kind == "page.box"));
    assert!(events.iter().any(|event| event.kind == "artifact.page"));
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.seq as usize, index);
    }
    let digest = arrolio::provenance::sha256_hex(&report.bytes);
    assert_eq!(
        events.last().unwrap().payload["pdf_digest"]
            .as_str()
            .unwrap(),
        digest
    );
    assert_eq!(events.last().unwrap().payload["pages"], 1);
}

#[test]
fn fo_base_dir_resolves_relative_image_sources() {
    let base = std::path::PathBuf::from("fo-base");
    let compiled = compile_with_options(
        IMAGE_FO,
        &FoCompileOptions {
            base_dir: Some(base.clone()),
        },
    )
    .expect("compiles");
    let sources: Vec<String> = compiled
        .flowables
        .iter()
        .filter_map(|flowable| match flowable {
            arrolio::flowables::Flowable::Image(image) => Some(image.src.clone()),
            _ => None,
        })
        .collect();
    let expected = base.join("assets").join("logo.png");
    assert_eq!(sources, vec![expected.to_string_lossy().into_owned()]);
}

#[test]
fn fo_explicit_font_paths_are_forwarded_to_layout_and_renderer() {
    let options = FoRenderOptions {
        font_paths: BTreeMap::from([(
            "Times-Roman".to_string(),
            "/nonexistent/Times-Roman.ttf".to_string(),
        )]),
        ..FoRenderOptions::default()
    };
    let report = render_pdf(SIMPLE_FO, &options).expect("renders with fallback path diagnostic");
    assert!(report.bytes.starts_with(b"%PDF-"));
}

#[test]
fn fo_prepress_profiles_use_eikogram_writers_and_require_icc() {
    let base = FoRenderOptions {
        document: arrolio::psm::DocumentInfo {
            id: None,
            title: "Prepress sample".to_string(),
            lang: "en".to_string(),
            direction: arrolio::common::Direction::Ltr,
        },
        metadata_date: Some(DEFAULT_METADATA_DATE.to_string()),
        ..FoRenderOptions::default()
    };
    let pdfx = FoRenderOptions {
        profile: FoOutputProfile::PdfX4,
        ..base.clone()
    };
    let error = render_pdf(SIMPLE_FO, &pdfx).expect_err("PDF/X needs ICC profile");
    assert!(error.to_string().contains("ICC profile"), "{error}");

    let pdfx = FoRenderOptions {
        icc_profile: Some(cmyk_profile()),
        output_condition: Some("Custom".to_string()),
        ..pdfx
    };
    let report = render_pdf(SIMPLE_FO, &pdfx).expect("PDF/X-4 renders");
    assert!(report.bytes.starts_with(b"%PDF-1.6"), "PDF/X-4 version");
    assert_eq!(
        eikogram_pdf::prepress::pdfx_version(&report.bytes).unwrap(),
        Some("PDF/X-4".to_string())
    );

    let pdfa2b = FoRenderOptions {
        profile: FoOutputProfile::PdfA2b,
        ..base
    };
    let report = render_pdf(SIMPLE_FO, &pdfa2b).expect("PDF/A-2b renders");
    assert!(report.bytes.starts_with(b"%PDF-1.7"));
    let issues = eikogram_pdf::prepress::check_pdfa2b(&report.bytes);
    assert!(
        issues.iter().all(|issue| issue.contains("font")),
        "only unembedded standard-14 font issues expected, got {issues:?}"
    );
}

#[test]
fn fo_output_profile_names_parse_and_reject_unknown() {
    assert_eq!(
        FoOutputProfile::from_name("pdfx4").unwrap(),
        FoOutputProfile::PdfX4
    );
    assert_eq!(
        FoOutputProfile::from_name("tagged").unwrap(),
        FoOutputProfile::PdfUa2
    );
    assert_eq!(FoOutputProfile::WtpdfAccessibility.name(), "wtpdf1a");
    assert!(FoOutputProfile::from_name("bogus").is_err());
}

#[test]
fn normalized_manifest_reports_pdf_fonts_boxes_text_and_digest() {
    let options = FoRenderOptions {
        metadata: DocumentMetadata {
            title: Some("Manifest sample".to_string()),
            lang: Some("en".to_string()),
            ..DocumentMetadata::default()
        },
        ..FoRenderOptions::default()
    };
    let report = render_pdf(SIMPLE_FO, &options).expect("renders");
    let text =
        normalized_manifest_json(SIMPLE_FO, "simple-a4.fo", &options, &report).expect("manifest");
    let manifest: serde_json::Value = serde_json::from_str(&text).expect("manifest JSON");
    assert_eq!(manifest["fixture"], "simple-a4.fo");
    assert_eq!(manifest["pdf"]["pages"], 1);
    assert_eq!(manifest["pdf"]["geometry_boxes"][0]["page"], 1);
    assert_eq!(
        manifest["pdf"]["geometry_boxes"][0]["media_box"][0].as_f64(),
        Some(0.0)
    );
    assert_eq!(
        manifest["pdf"]["page_texts_sha256_by_page"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(manifest["pdf"]["fonts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|font| font["name"] == "Times-Roman"
            && font["embedded"] == false
            && font["subset"] == false
            && font["type"] == "Type1"));
    assert_eq!(manifest["pdf"]["profile"]["name"], "pdf");
    assert_eq!(manifest["pdf"]["profile"]["conformance"], "none");
    assert!(
        manifest["pdf"]["profile"]["xmp_sha"]
            .as_str()
            .unwrap()
            .len()
            == 64
    );
    assert_eq!(manifest["pdf"]["structure_tags"], serde_json::json!(["P"]));
    assert!(manifest["diagnostics"].is_array());
    assert_eq!(
        manifest["deterministic_run_sha256"].as_str().unwrap(),
        arrolio::provenance::sha256_hex(&report.bytes)
    );
    assert_eq!(manifest["tool"]["name"], "arrolio");
}
