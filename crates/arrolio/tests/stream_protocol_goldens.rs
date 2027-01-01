//! `arrolio.layout_stream` v1 protocol goldens and FFI session tests.

use std::sync::Arc;

use serde_json::Value;

use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::ffi;
use arrolio::provenance;
use arrolio::stream::{
    EventDecoder, EventEnvelope, FlowEvent, LayoutRules, StreamLayout, StreamOutput,
    PROTOCOL_VERSION,
};

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/stream")
        .join(name)
}

fn flavor_dir() -> String {
    fixture("flavor").to_string_lossy().into_owned()
}

fn update_requested() -> bool {
    std::env::var("ARROLIO_UPDATE_STREAM_GOLDEN").is_ok_and(|value| value == "1")
}

fn run_stream(events: &[u8], chunk_size: usize) -> StreamOutput {
    let pipeline = ConfigDrivenPipeline::new(fixture("flavor")).expect("stream flavor loads");
    let rules = Arc::new(LayoutRules::new(pipeline));
    let mut layout = StreamLayout::new(rules);
    for chunk in events.chunks(chunk_size) {
        layout.push_bytes(chunk).expect("event chunk decodes");
    }
    layout.finish().expect("stream finishes")
}

fn event_lines(output: &StreamOutput) -> String {
    let mut lines = String::new();
    for event in &output.events {
        lines.push_str(&event.to_canonical_line().expect("event serializes"));
    }
    lines
}

#[test]
fn stream_protocol_v1_goldens_are_byte_identical_across_chunking() {
    let events = std::fs::read(fixture("events.jsonl")).expect("events fixture");
    let events_text = String::from_utf8(events.clone()).expect("events UTF-8");

    // Input events decode to the declared protocol version and contiguous seq.
    let mut decoder = EventDecoder::new(arrolio::stream::DEFAULT_MAX_LINE_BYTES);
    let decoded: Vec<FlowEvent> = decoder.push_chunk(&events).expect("input decodes");
    assert!(!decoded.is_empty());
    for (index, event) in decoded.iter().enumerate() {
        assert_eq!(event.protocol, PROTOCOL_VERSION);
        assert_eq!(event.seq, index as u64);
    }

    let baseline = run_stream(&events, events.len());
    let baseline_lines = event_lines(&baseline);
    for chunk_size in [1usize, 2, 5, 17, 64, events.len()] {
        let streamed = run_stream(&events, chunk_size);
        assert_eq!(event_lines(&streamed), baseline_lines, "chunk {chunk_size}");
        assert_eq!(streamed.pdf, baseline.pdf, "PDF chunk {chunk_size}");
        assert_eq!(streamed.artifacts, baseline.artifacts);
        assert_eq!(streamed.pps, baseline.pps);
    }

    let manifest_path = fixture("golden/manifest.json");
    let events_golden_path = fixture("golden/page_events.jsonl");
    let manifest = serde_json::json!({
        "schema": "arrolio.layout_stream.goldens",
        "version": 1,
        "protocol": PROTOCOL_VERSION,
        "input_sha256": provenance::sha256_hex(events_text.as_bytes()),
        "page_events_sha256": provenance::sha256_hex(baseline_lines.as_bytes()),
        "pdf_sha256": baseline.pdf_digest,
        "pages": baseline.artifacts.len(),
        "artifacts": baseline
            .artifacts
            .iter()
            .map(|artifact| artifact.digest.clone())
            .collect::<Vec<_>>(),
        "deferred_items": baseline.deferred.len(),
    });
    if update_requested() {
        std::fs::write(&events_golden_path, baseline_lines.as_bytes())
            .expect("write events golden");
        std::fs::write(
            &manifest_path,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&manifest).expect("manifest serializes")
            ),
        )
        .expect("write manifest golden");
    }

    let golden_lines = std::fs::read_to_string(&events_golden_path).expect("events golden exists");
    assert_eq!(golden_lines, baseline_lines, "PageEvent JSONL golden");
    let golden_manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(&manifest_path).expect("manifest golden exists"),
    )
    .expect("manifest JSON");
    assert_eq!(golden_manifest, manifest);
}

#[test]
fn ffi_stream_events_pdf_and_session_match_goldens() {
    let events = std::fs::read_to_string(fixture("events.jsonl")).expect("events fixture");
    let golden_lines =
        std::fs::read_to_string(fixture("golden/page_events.jsonl")).expect("events golden");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("golden/manifest.json")).unwrap())
            .unwrap();
    let flavor = flavor_dir();

    let one_shot_events = ffi::layout_stream_events(&events, &flavor, None).expect("events");
    assert_eq!(one_shot_events, golden_lines);

    let one_shot_pdf = ffi::layout_stream_pdf(&events, &flavor, None).expect("pdf");
    assert_eq!(
        provenance::sha256_hex(&one_shot_pdf),
        manifest["pdf_sha256"].as_str().unwrap()
    );
    assert!(one_shot_pdf.starts_with(b"%PDF-"));

    // Session lifecycle: feed in chunks split at char boundaries, finish once,
    // return PDF, and reject further feeds.
    let mut session = ffi::LayoutStreamSession::new(&flavor, None).expect("session");
    assert!(session.pdf().is_err(), "pdf before finish is an error");
    let boundaries: Vec<usize> = events
        .char_indices()
        .step_by(13)
        .map(|(index, _)| index)
        .chain(std::iter::once(events.len()))
        .collect();
    let mut collected = String::new();
    for window in boundaries.windows(2) {
        collected.push_str(&session.feed(&events[window[0]..window[1]]).expect("feed"));
    }
    collected.push_str(&session.finish().expect("finish"));
    assert!(session.is_finished());
    assert_eq!(collected, golden_lines);
    assert_eq!(session.pdf().expect("pdf"), one_shot_pdf);
    assert_eq!(session.finish().expect("finish is idempotent"), "");
    assert!(session.feed("").is_err(), "feed after finish is rejected");
}

#[test]
fn stream_protocol_errors_are_typed() {
    let flavor = flavor_dir();
    let bad = "{\"protocol\":1,\"seq\":0,\"kind\":\"flow.document_end\",\"payload\":{}}\n";
    let error = ffi::layout_stream_events(bad, &flavor, None).expect_err("bad first event");
    assert!(error.to_string().contains("flow.document_start"));

    let malformed = "{\"protocol\":1,\"seq\":0";
    let error = ffi::layout_stream_events(malformed, &flavor, None).expect_err("malformed line");
    assert!(error.to_string().starts_with("stream error"));

    let mut session = ffi::LayoutStreamSession::new(&flavor, None).expect("session");
    assert!(session.feed("not json\n").is_err());
    assert!(session.pdf().is_err());
}

#[test]
fn event_envelope_roundtrip_is_canonical() {
    let events = std::fs::read_to_string(fixture("events.jsonl")).expect("events fixture");
    let first = events.lines().next().expect("first event");
    let parsed: FlowEvent = EventEnvelope::from_json_line(first).expect("parses");
    assert_eq!(
        parsed.to_canonical_line().expect("canonical"),
        format!("{first}\n")
    );
}
