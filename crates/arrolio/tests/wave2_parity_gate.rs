//! Consolidated wave-2 parity gate: model schema validity, stream protocol
//! goldens, deterministic PSM/PPS/PDF output, FOP vertical golden manifest,
//! IDML round-trip determinism and AXF compatibility catalog integrity.

use std::path::PathBuf;
use std::sync::Arc;

use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::facade;
use arrolio::idml::parse_idml;
use arrolio::provenance::{self, ProvenanceConfig};
use arrolio::render_pdf::{
    render_document_with_options_and_report, DocumentMetadata, PdfConformance, PdfPage,
    RenderOptions,
};
use arrolio::stream::{FlowEvent, LayoutRules, StreamLayout};

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn stream_events_and_goldens() -> (String, String, serde_json::Value) {
    let root = fixtures_dir().join("stream");
    let events = read(root.join("events.jsonl"));
    let golden = read(root.join("golden/page_events.jsonl"));
    let manifest: serde_json::Value =
        serde_json::from_str(&read(root.join("golden/manifest.json"))).expect("manifest JSON");
    (events, golden, manifest)
}

#[test]
fn parity_gate_committed_model_schemas_validate() {
    for (kind, path) in [
        ("psm", fixtures_dir().join("golden/layout.json")),
        ("pps", fixtures_dir().join("golden/page-1.pps.json")),
    ] {
        let text = read(path);
        let validated = facade::validate_json(&text)
            .unwrap_or_else(|error| panic!("{kind} golden validates: {error}"));
        assert_eq!(validated.schema(), format!("arrolio.{kind}"));
    }
}

#[test]
fn parity_gate_layout_stream_goldens_and_psm_pps_schema_validity() {
    let (events, golden_lines, manifest) = stream_events_and_goldens();
    let pipeline =
        ConfigDrivenPipeline::new(fixtures_dir().join("stream/flavor")).expect("flavor loads");
    let rules = Arc::new(LayoutRules::new(pipeline));

    let mut batch = StreamLayout::new(rules.clone());
    for line in events.lines().filter(|line| !line.trim().is_empty()) {
        let event: FlowEvent =
            serde_json::from_str(line).expect("fixture event is a FlowEvent envelope");
        batch.push(event).expect("event applies");
    }
    let batch_output = batch.finish().expect("batch stream finishes");
    let mut lines = String::new();
    for event in &batch_output.events {
        lines.push_str(&event.to_canonical_line().expect("event canonicalizes"));
    }
    assert_eq!(lines, golden_lines, "batch PageEvent JSONL matches golden");

    // Chunked byte input (including UTF-8 splits) is byte-identical.
    let mut chunked = StreamLayout::new(rules);
    for chunk in events.as_bytes().chunks(3) {
        chunked.push_bytes(chunk).expect("chunk applies");
    }
    let chunked_output = chunked.finish().expect("chunked stream finishes");
    assert_eq!(chunked_output.pdf, batch_output.pdf);
    assert_eq!(chunked_output.psm, batch_output.psm);
    assert_eq!(chunked_output.pps, batch_output.pps);

    // Artifact hashes, PSM, PPS and PDF match the manifest goldens.
    assert_eq!(
        provenance::sha256_hex(events.as_bytes()),
        manifest["input_sha256"].as_str().unwrap()
    );
    assert_eq!(
        provenance::sha256_hex(lines.as_bytes()),
        manifest["page_events_sha256"].as_str().unwrap()
    );
    assert_eq!(batch_output.pdf_digest, manifest["pdf_sha256"]);
    assert_eq!(batch_output.artifacts.len(), 2);
    assert_eq!(batch_output.psm.pages.len(), 2);
    assert_eq!(batch_output.pps.len(), 2);

    // Generated canonical PSM/PPS artifacts validate against the model schemas.
    let psm_json = facade::layout_json(&batch_output.psm).expect("canonical PSM");
    let pps_json = facade::pps_json(&batch_output.pps).expect("canonical PPS");
    assert_eq!(
        facade::validate_json(&psm_json)
            .expect("PSM schema valid")
            .schema(),
        "arrolio.psm"
    );
    for page in &batch_output.pps {
        let page_json = arrolio::canonical::canonical_json(page).expect("canonical PPS page");
        assert_eq!(
            facade::validate_json(&page_json)
                .expect("PPS schema valid")
                .schema(),
            "arrolio.pps"
        );
    }
    assert_eq!(psm_json, facade::layout_json(&chunked_output.psm).unwrap());
    assert_eq!(pps_json, facade::pps_json(&chunked_output.pps).unwrap());
}

#[test]
fn parity_gate_pdf_conformance_and_determinism() {
    let (events, _golden, _manifest) = stream_events_and_goldens();
    let pipeline =
        ConfigDrivenPipeline::new(fixtures_dir().join("stream/flavor")).expect("flavor loads");
    let rules = Arc::new(LayoutRules::new(pipeline));
    let mut layout = StreamLayout::new(rules);
    layout.push_bytes(events.as_bytes()).expect("events apply");
    let output = layout.finish().expect("stream finishes");
    let pages: Vec<PdfPage<'_>> = output
        .pps
        .iter()
        .zip(output.psm.pages.iter())
        .map(|(presentation, page)| PdfPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect();
    let metadata = DocumentMetadata {
        title: Some("Parity gate".to_string()),
        lang: Some("en".to_string()),
        ..DocumentMetadata::default()
    };
    let options = RenderOptions {
        conformance: PdfConformance::PdfUa2,
        ..RenderOptions::default()
    };
    let first = render_document_with_options_and_report(&pages, Some(&metadata), &[], &options)
        .expect("PDF/UA-2 render");
    let second = render_document_with_options_and_report(&pages, Some(&metadata), &[], &options)
        .expect("PDF/UA-2 render again");
    assert_eq!(first.bytes, second.bytes, "conforming PDF is deterministic");
    assert!(first.bytes.starts_with(b"%PDF-"));
    assert_ne!(
        first.bytes, output.pdf,
        "conformance profile is applied to the PDF"
    );
}

#[test]
fn parity_gate_provenance_binds_pdf_digest() {
    let (events, _golden, manifest) = stream_events_and_goldens();
    let pipeline =
        ConfigDrivenPipeline::new(fixtures_dir().join("stream/flavor")).expect("flavor loads");
    let rules = Arc::new(LayoutRules::new(pipeline));
    let config = ProvenanceConfig {
        issuer: "parity-gate".to_string(),
        timestamp: "2027-01-01T00:00:00Z".to_string(),
        ..ProvenanceConfig::default()
    };
    let mut layout = StreamLayout::new(rules).with_provenance(config);
    layout.push_bytes(events.as_bytes()).expect("events apply");
    let output = layout.finish().expect("stream finishes");
    assert_eq!(output.pdf_digest, manifest["pdf_sha256"]);
    let manifest = output.provenance.expect("provenance manifest");
    assert_eq!(
        manifest["asset_hash"]["hash"].as_str().unwrap(),
        output.pdf_digest
    );
    assert_eq!(manifest["manifest_id"].as_str().unwrap().len(), 64);
}

#[test]
fn parity_gate_fop_vertical_manifest_and_idml_roundtrip() {
    let golden_path = fixtures_dir().join("golden/fop_pdfvert.json");
    let golden: serde_json::Value =
        serde_json::from_str(&read(golden_path)).expect("FOP golden JSON");
    let fixture = std::fs::read(fixtures_dir().join("fop/PDFVert.fo")).expect("PDFVert fixture");
    assert_eq!(
        provenance::sha256_hex(&fixture),
        golden["fixture_sha256"].as_str().unwrap()
    );
    assert_eq!(golden["pages"], serde_json::json!([123, 124, 125]));

    let idml_bytes =
        std::fs::read(fixtures_dir().join("idml/article-1photo.idml")).expect("idml fixture");
    let first = parse_idml(&idml_bytes).expect("IDML parses");
    let exported = first.export_idml().expect("IDML exports");
    let exported_again = first.export_idml().expect("IDML exports again");
    assert_eq!(exported, exported_again, "IDML export is deterministic");
    let reparsed = parse_idml(&exported).expect("exported IDML parses");
    assert_eq!(reparsed.content.meta.title, first.content.meta.title);
    assert!(!exported.is_empty());
}

#[test]
fn parity_gate_axf_catalog() {
    assert_eq!(arrolio::axf::catalog_error(), None);
    let catalog = arrolio::axf::catalog();
    assert!(catalog.len() >= 180);
    assert!(catalog
        .iter()
        .any(|entry| entry.name == "axf:text-orientation"));
}
