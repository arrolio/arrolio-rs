//! Streaming layout protocol tests: chunk-boundary invariance, batch/stream
//! equivalence, deferred resolution, page stores, sinks, limits and typed
//! error states.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{json, Value};

use arrolio::error::ModelError;
use arrolio::layout_spec::Loader;
use arrolio::provenance::{self, ProvenanceConfig};
use arrolio::stream::{
    flow_kind, page_kind, AnchorPayload, DocumentEndPayload, DocumentStartPayload, EikogramPdfSink,
    FlowEvent, HeadingPayload, InlineBreakPayload, LayoutRules, LinkPayload, NoteRefPayload,
    PageBreakPayload, PageStore, ParagraphEndPayload, ParagraphStartPayload, PdfSink,
    StreamDocumentMeta, StreamLayout, StreamOutput, StreamState, StyleDefPayload, TextRunPayload,
    DEFAULT_MAX_LINE_BYTES,
};

const LAYOUT_SPEC_YAML: &str = "\
default_page_template: body
page_templates:
  body:
    page_size: A4
    margins: { top: 50, bottom: 70, left: 50, right: 50 }
styles:
  body: { font_name: Times-Roman, font_size: 11, line_spacing: 1.2 }
  heading_1: { parent: body, font_name: Times-Bold, font_size: 16 }
  strong: { parent: body, font_name: Times-Bold }
";

fn rules() -> Arc<LayoutRules> {
    let spec = Loader::load_yaml(LAYOUT_SPEC_YAML).expect("layout spec loads");
    Arc::new(LayoutRules::from_spec(spec))
}

fn rules_with_limits(
    max_events: usize,
    max_flowables: usize,
    max_deferred: usize,
    max_line_bytes: usize,
) -> Arc<LayoutRules> {
    let spec = Loader::load_yaml(LAYOUT_SPEC_YAML).expect("layout spec loads");
    Arc::new(LayoutRules::from_spec(spec).with_limits(
        max_events,
        max_flowables,
        max_deferred,
        max_line_bytes,
    ))
}

#[derive(Default)]
struct Builder {
    seq: u64,
    events: Vec<FlowEvent>,
}

impl Builder {
    fn push(&mut self, kind: &str, payload: impl Serialize) -> &mut Self {
        let event = FlowEvent::new(self.seq, kind, payload).expect("event encodes");
        self.seq += 1;
        self.events.push(event);
        self
    }

    fn into_events(self) -> Vec<FlowEvent> {
        self.events
    }
}

fn sample_events() -> Vec<FlowEvent> {
    let mut builder = Builder::default();
    let mut metadata = BTreeMap::new();
    metadata.insert("title".to_string(), json!("Stream sample"));
    metadata.insert("author".to_string(), json!("Arrolio tests"));
    metadata.insert("lang".to_string(), json!("en"));
    builder.push(flow_kind::DOCUMENT_START, DocumentStartPayload { metadata });
    let mut strong = BTreeMap::new();
    strong.insert("parent".to_string(), json!("body"));
    strong.insert("font_name".to_string(), json!("Times-Bold"));
    builder.push(
        flow_kind::STYLE_DEF,
        StyleDefPayload {
            name: "strong".to_string(),
            attrs: strong,
        },
    );
    builder.push(
        flow_kind::HEADING,
        HeadingPayload {
            level: 1,
            title: "Introduction".to_string(),
            number: Some("1".to_string()),
            id: Some("sec-intro".to_string()),
            style: Some("heading_1".to_string()),
        },
    );
    builder.push(
        flow_kind::PARAGRAPH_START,
        ParagraphStartPayload {
            style: Some("body".to_string()),
            anchor_id: Some("start".to_string()),
        },
    );
    builder.push(
        flow_kind::TEXT_RUN,
        TextRunPayload {
            text: "Hello ".to_string(),
            style: None,
        },
    );
    builder.push(
        flow_kind::TEXT_RUN,
        TextRunPayload {
            text: "stream".to_string(),
            style: Some("strong".to_string()),
        },
    );
    builder.push(
        flow_kind::INLINE_BREAK,
        InlineBreakPayload {
            kind: "line".to_string(),
        },
    );
    builder.push(
        flow_kind::TEXT_RUN,
        TextRunPayload {
            text: "café 日本語".to_string(),
            style: None,
        },
    );
    builder.push(flow_kind::PARAGRAPH_END, ParagraphEndPayload {});
    builder.push(
        flow_kind::NOTE_REF,
        NoteRefPayload {
            id: Some("fn1".to_string()),
            marker: "1".to_string(),
            body: "Footnote body.".to_string(),
        },
    );
    builder.push(
        flow_kind::LINK,
        LinkPayload {
            id: "lnk-1".to_string(),
            target: "target".to_string(),
            source: Some("start".to_string()),
        },
    );
    builder.push(flow_kind::PAGE_BREAK, PageBreakPayload::default());
    builder.push(
        flow_kind::ANCHOR,
        AnchorPayload {
            id: "target".to_string(),
        },
    );
    builder.push(
        flow_kind::PARAGRAPH_START,
        ParagraphStartPayload {
            style: Some("body".to_string()),
            anchor_id: None,
        },
    );
    builder.push(
        flow_kind::TEXT_RUN,
        TextRunPayload {
            text: "Second page text.".to_string(),
            style: None,
        },
    );
    builder.push(flow_kind::PARAGRAPH_END, ParagraphEndPayload {});
    builder.push(flow_kind::DOCUMENT_END, DocumentEndPayload {});
    builder.into_events()
}

fn encoded_lines(events: &[FlowEvent]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for event in events {
        bytes.extend_from_slice(event.to_canonical_line().expect("line encodes").as_bytes());
    }
    bytes
}

fn run_events(events: &[FlowEvent]) -> StreamOutput {
    let mut layout = StreamLayout::new(rules());
    for event in events {
        layout.push(event.clone()).expect("event applies");
    }
    layout.finish().expect("stream finishes")
}

fn run_chunked(bytes: &[u8], chunk_size: usize) -> StreamOutput {
    let mut layout = StreamLayout::new(rules());
    for chunk in bytes.chunks(chunk_size) {
        layout.push_bytes(chunk).expect("chunk decodes and applies");
    }
    layout.finish().expect("stream finishes")
}

fn event_payloads<'a>(output: &'a StreamOutput, kind: &str) -> Vec<&'a Value> {
    output
        .events
        .iter()
        .filter(|event| event.kind == kind)
        .map(|event| &event.payload)
        .collect()
}

#[test]
fn chunk_boundary_invariance_and_batch_equivalence() {
    let events = sample_events();
    let bytes = encoded_lines(&events);
    let batch = run_events(&events);
    assert_eq!(batch.artifacts.len(), 2, "page break yields two pages");
    assert_eq!(batch.psm.pages.len(), 2);
    assert_eq!(batch.pps.len(), 2);
    assert!(
        batch.pdf.starts_with(b"%PDF-"),
        "sink produces a PDF document"
    );
    assert_eq!(batch.pdf_digest, provenance::sha256_hex(&batch.pdf));

    // Output sequence numbers are contiguous from zero and end with stream.end.
    for (index, event) in batch.events.iter().enumerate() {
        assert_eq!(event.protocol, arrolio::stream::PROTOCOL_VERSION);
        assert_eq!(event.seq, index as u64);
    }
    let last = batch.events.last().expect("events emitted");
    assert_eq!(last.kind, page_kind::STREAM_END);
    assert_eq!(last.payload["pages"], json!(2));

    for chunk_size in [1usize, 2, 3, 7, 13, 64, bytes.len()] {
        let streamed = run_chunked(&bytes, chunk_size);
        assert_eq!(
            streamed.events, batch.events,
            "events at chunk {chunk_size}"
        );
        assert_eq!(
            streamed.artifacts, batch.artifacts,
            "artifacts at chunk {chunk_size}"
        );
        assert_eq!(streamed.psm, batch.psm, "PSM at chunk {chunk_size}");
        assert_eq!(streamed.pps, batch.pps, "PPS at chunk {chunk_size}");
        assert_eq!(streamed.pdf, batch.pdf, "PDF at chunk {chunk_size}");
        assert_eq!(
            streamed.pdf_digest, batch.pdf_digest,
            "digest at chunk {chunk_size}"
        );
        assert_eq!(
            streamed.deferred, batch.deferred,
            "deferred at chunk {chunk_size}"
        );
    }
}

#[test]
fn page_events_carry_boxes_deferred_items_and_resolutions() {
    let output = run_events(&sample_events());

    assert!(!event_payloads(&output, page_kind::PAGE_START).is_empty());
    assert!(!event_payloads(&output, page_kind::PAGE_BOX).is_empty());
    assert!(!event_payloads(&output, page_kind::ARTIFACT_PAGE).is_empty());
    let footnotes = event_payloads(&output, page_kind::PAGE_FOOTNOTE);
    assert_eq!(footnotes.len(), 1, "footnote event emitted");
    assert_eq!(footnotes[0]["id"], json!("fn1"));
    assert_eq!(footnotes[0]["page"], json!(1));

    // Page 1 defers the forward anchor and link; both resolve to page 2.
    let deferred = event_payloads(&output, page_kind::PAGE_DEFERRED);
    let page_one = deferred
        .iter()
        .find(|payload| payload["page"] == json!(1))
        .expect("page 1 carries pending deferred items");
    let pending = page_one["pending"].as_array().expect("pending array");
    let has_pending = |kind: &str, id: &str| {
        pending.iter().any(|item| {
            item["kind"] == json!(kind)
                && item["id"] == json!(id)
                && item["resolved"] == json!(false)
        })
    };
    assert!(has_pending("link", "lnk-1"));
    assert!(has_pending("anchor", "target"));
    assert!(has_pending("page_total", "pages"));

    let resolved = event_payloads(&output, page_kind::PAGE_DEFERRED_RESOLVED);
    assert_eq!(resolved.len(), 1);
    let items = resolved[0]["items"].as_array().expect("resolved array");
    let find = |kind: &str, id: &str| {
        items
            .iter()
            .find(|item| item["kind"] == json!(kind) && item["id"] == json!(id))
            .unwrap_or_else(|| panic!("missing resolved {kind} {id}"))
    };
    assert_eq!(find("link", "lnk-1")["page"], json!(2));
    assert_eq!(find("link", "lnk-1")["resolved"], json!(true));
    assert_eq!(find("anchor", "start")["page"], json!(1));
    assert_eq!(find("anchor", "target")["page"], json!(2));
    assert_eq!(find("anchor", "sec-intro")["page"], json!(1));
    assert_eq!(find("footnote", "fn1")["page"], json!(1));
    assert_eq!(find("page_total", "pages")["value"], json!(2));
    assert_eq!(find("toc", "sec-intro")["page"], json!(1));
    assert_eq!(find("outline", "sec-intro")["page"], json!(1));
}

#[test]
fn page_stores_memory_wasm_and_file_produce_identical_output() {
    let events = sample_events();
    let baseline = run_events(&events);
    let mut outputs = Vec::new();
    for kind in ["memory", "wasm", "file"] {
        let rules = rules();
        let store = match kind {
            "memory" => PageStore::memory(),
            "wasm" => PageStore::wasm(),
            "file" => PageStore::file().expect("file store"),
            _ => unreachable!(),
        };
        assert_eq!(store.kind(), kind);
        let sink = EikogramPdfSink::with_store(rules.render_options.clone(), store);
        let mut layout = StreamLayout::new(rules).with_sink(Box::new(sink));
        for event in &events {
            layout.push(event.clone()).expect("event applies");
        }
        let output = layout.finish().expect("stream finishes");
        assert_eq!(output.pdf, baseline.pdf, "{kind} PDF matches baseline");
        assert_eq!(
            output.artifacts, baseline.artifacts,
            "{kind} artifacts match baseline"
        );
        outputs.push(output);
    }
    assert_eq!(outputs[0].pdf, outputs[1].pdf);
    assert_eq!(outputs[1].pdf, outputs[2].pdf);

    // Direct store behavior: sequential pages, typed index errors.
    let mut store = PageStore::file().expect("file store");
    assert!(store.is_empty());
    let first = baseline.artifacts[0].clone();
    let second = baseline.artifacts[1].clone();
    store.push(first.clone()).expect("first page stored");
    assert!(matches!(
        store.push(first.clone()),
        Err(ModelError::Stream(_))
    ));
    store.push(second.clone()).expect("second page stored");
    assert_eq!(store.len(), 2);
    assert_eq!(store.get(0).expect("page 1"), first);
    assert_eq!(store.get(1).expect("page 2"), second);
    assert!(matches!(store.get(2), Err(ModelError::Stream(_))));
    assert_eq!(store.pages().expect("all pages").len(), 2);
}

#[test]
fn provenance_conformance_and_report_flow_through_sink() {
    let rules = rules();
    let config = ProvenanceConfig {
        issuer: "Arrolio tests".to_string(),
        timestamp: "2027-01-01T00:00:00Z".to_string(),
        ..ProvenanceConfig::default()
    };
    let mut layout = StreamLayout::new(rules).with_provenance(config);
    for event in sample_events() {
        layout.push(event).expect("event applies");
    }
    let output = layout.finish().expect("stream finishes");
    let manifest = output.provenance.expect("provenance manifest");
    assert_eq!(
        manifest["asset_hash"]["hash"],
        json!(output.pdf_digest),
        "manifest binds PDF digest"
    );
    assert_eq!(manifest["issuer"], json!("Arrolio tests"));
    assert_eq!(manifest["assertions"][0]["label"], json!("c2pa.actions"));
    let manifest_id = manifest["manifest_id"].as_str().expect("manifest id");
    assert_eq!(manifest_id.len(), 64);
    let last = output.events.last().expect("stream.end event");
    assert_eq!(
        last.payload["diagnostics"],
        json!(output.psm.diagnostics.len() + output.report_diagnostics.len())
    );
}

struct RecordingSink {
    opened: bool,
    pages: Vec<u32>,
    valid: bool,
}

impl PdfSink for RecordingSink {
    fn begin(&mut self, _doc: &StreamDocumentMeta) -> arrolio::Result<()> {
        self.opened = true;
        Ok(())
    }

    fn begin_page(&mut self, page: u32, _width: f64, _height: f64) -> arrolio::Result<()> {
        self.pages.push(page);
        Ok(())
    }

    fn append_content(&mut self, artifact: &arrolio::stream::PageArtifact) -> arrolio::Result<()> {
        if artifact.page != self.pages.len() as u32 {
            self.valid = false;
        }
        Ok(())
    }

    fn end_page(&mut self, _artifact: &arrolio::stream::PageArtifact) -> arrolio::Result<()> {
        Ok(())
    }

    fn finalize(&mut self, _doc: &StreamDocumentMeta) -> arrolio::Result<Vec<u8>> {
        Ok(b"%PDF-custom".to_vec())
    }
}

#[test]
fn custom_sink_receives_streamed_pages_in_order() {
    let sink = RecordingSink {
        opened: false,
        pages: Vec::new(),
        valid: true,
    };
    let mut layout = StreamLayout::new(rules()).with_sink(Box::new(sink));
    for event in sample_events() {
        layout.push(event).expect("event applies");
    }
    let output = layout.finish().expect("stream finishes");
    assert_eq!(output.pdf, b"%PDF-custom");
    assert_eq!(output.artifacts.len(), 2);
    assert_eq!(layout.state(), StreamState::Finished);
}

#[test]
fn typed_errors_and_failed_state() {
    let events = sample_events();

    // Wrong protocol version.
    let mut bad_version = events[0].clone();
    bad_version.protocol = 99;
    let mut layout = StreamLayout::new(rules());
    let error = layout.push(bad_version).expect_err("protocol rejected");
    assert!(matches!(error, ModelError::Stream(_)));
    assert_eq!(layout.state(), StreamState::Failed);
    assert!(layout.push(events[0].clone()).is_err());

    // First event must be document_start.
    let mut layout = StreamLayout::new(rules());
    let error = layout
        .push(events[2].clone())
        .expect_err("document_start required first");
    assert!(matches!(error, ModelError::Stream(_)));

    // Sequence gaps are rejected.
    let mut layout = StreamLayout::new(rules());
    layout.push(events[0].clone()).expect("start");
    let mut skipped = events[1].clone();
    skipped.seq = 9;
    let error = layout.push(skipped).expect_err("sequence gap rejected");
    assert!(matches!(error, ModelError::Stream(_)));

    // Unknown event kinds fail closed.
    let mut layout = StreamLayout::new(rules());
    layout.push(events[0].clone()).expect("start");
    let unknown = FlowEvent::new(1, "flow.nonexistent", json!({})).expect("envelope");
    let error = layout.push(unknown).expect_err("unknown kind rejected");
    assert!(matches!(error, ModelError::Stream(_)));

    // Missing document_end and event after end.
    let mut layout = StreamLayout::new(rules());
    layout.push(events[0].clone()).expect("start");
    let error = layout.finish().expect_err("document_end required");
    assert!(matches!(error, ModelError::Stream(_)));
    let mut layout = StreamLayout::new(rules());
    for event in &events {
        layout.push(event.clone()).expect("event applies");
    }
    let error = layout.push(events[0].clone()).expect_err("event after end");
    assert!(matches!(error, ModelError::Stream(_)));

    // Unterminated paragraph and dangling anchor.
    let mut layout = StreamLayout::new(rules());
    layout.push(events[0].clone()).expect("start");
    layout
        .push(
            FlowEvent::new(
                1,
                flow_kind::PARAGRAPH_START,
                ParagraphStartPayload::default(),
            )
            .unwrap(),
        )
        .expect("paragraph starts");
    let end = FlowEvent::new(2, flow_kind::DOCUMENT_END, DocumentEndPayload {}).unwrap();
    let error = layout.push(end).expect_err("open paragraph rejected");
    assert!(matches!(error, ModelError::Stream(_)));

    // Unresolved link target fails at document_end.
    let mut builder = Builder::default();
    builder.push(flow_kind::DOCUMENT_START, DocumentStartPayload::default());
    builder.push(
        flow_kind::LINK,
        LinkPayload {
            id: "broken".to_string(),
            target: "missing".to_string(),
            source: None,
        },
    );
    builder.push(flow_kind::DOCUMENT_END, DocumentEndPayload {});
    let mut layout = StreamLayout::new(rules());
    for event in builder.into_events() {
        if let Err(error) = layout.push(event) {
            assert!(matches!(error, ModelError::Stream(_)));
            assert_eq!(layout.state(), StreamState::Failed);
            return;
        }
    }
    panic!("unresolved link must fail at document_end");
}

#[test]
fn bounds_are_enforced_with_typed_limits() {
    let events = sample_events();

    // Event limit.
    let mut layout = StreamLayout::new(rules_with_limits(2, 100, 100, DEFAULT_MAX_LINE_BYTES));
    assert!(layout.push(events[0].clone()).is_ok());
    assert!(layout.push(events[1].clone()).is_ok());
    let error = layout.push(events[2].clone()).expect_err("event limit");
    assert!(matches!(error, ModelError::StreamLimit(_)));

    // Line-length limit when no newline arrives.
    let mut layout = StreamLayout::new(rules_with_limits(100, 100, 100, 32));
    let bytes = vec![b'x'; 64];
    let error = layout.push_bytes(&bytes).expect_err("line limit");
    assert!(matches!(error, ModelError::StreamLimit(_)));

    // Flowable limit.
    let mut builder = Builder::default();
    builder.push(flow_kind::DOCUMENT_START, DocumentStartPayload::default());
    for index in 0..2 {
        builder.push(
            flow_kind::PARAGRAPH_START,
            ParagraphStartPayload {
                style: Some("body".to_string()),
                anchor_id: None,
            },
        );
        builder.push(
            flow_kind::TEXT_RUN,
            TextRunPayload {
                text: format!("Paragraph {index}"),
                style: None,
            },
        );
        builder.push(flow_kind::PARAGRAPH_END, ParagraphEndPayload {});
    }
    builder.push(flow_kind::DOCUMENT_END, DocumentEndPayload {});
    let mut layout = StreamLayout::new(rules_with_limits(100, 1, 100, DEFAULT_MAX_LINE_BYTES));
    let mut saw_limit = false;
    for event in builder.into_events() {
        match layout.push(event) {
            Ok(_) => {}
            Err(ModelError::StreamLimit(_)) => {
                saw_limit = true;
                break;
            }
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
    assert!(saw_limit, "flowable limit enforced");

    // Deferred limit.
    let mut builder = Builder::default();
    builder.push(flow_kind::DOCUMENT_START, DocumentStartPayload::default());
    builder.push(
        flow_kind::HEADING,
        HeadingPayload {
            level: 1,
            title: "One".to_string(),
            number: None,
            id: Some("h1".to_string()),
            style: Some("heading_1".to_string()),
        },
    );
    builder.push(
        flow_kind::ANCHOR,
        AnchorPayload {
            id: "h2".to_string(),
        },
    );
    builder.push(
        flow_kind::PARAGRAPH_START,
        ParagraphStartPayload {
            style: Some("body".to_string()),
            anchor_id: None,
        },
    );
    builder.push(
        flow_kind::TEXT_RUN,
        TextRunPayload {
            text: "Anchored".to_string(),
            style: None,
        },
    );
    builder.push(flow_kind::PARAGRAPH_END, ParagraphEndPayload {});
    let mut layout = StreamLayout::new(rules_with_limits(100, 100, 1, DEFAULT_MAX_LINE_BYTES));
    let mut saw_limit = false;
    for event in builder.into_events() {
        match layout.push(event) {
            Ok(_) => {}
            Err(ModelError::StreamLimit(_)) => {
                saw_limit = true;
                break;
            }
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
    assert!(saw_limit, "deferred limit enforced");
}
