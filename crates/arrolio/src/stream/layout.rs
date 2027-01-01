//! Streaming layout state machine: immutable [`LayoutRules`] plus incremental
//! [`FlowEvent`] ingestion producing [`PageEvent`] records and final PDF
//! bytes through a [`PdfSink`].
//!
//! Batch layout is the special case where every input event is pushed before
//! `flow.document_end` arrives: the event sequence, artifacts and PDF are
//! identical regardless of how the input bytes were chunked, because events
//! are decoded at JSON Lines boundaries and composed by the same engine.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

use crate::config_driven_pipeline::{
    document_info, engine_layout_spec, page_master_from_template, ConfigDrivenPipeline,
};
use crate::content_model::Metadata;
use crate::diagnostics::Diagnostic;
use crate::engine::{layout_flowables_with_context_and_options, LayoutOptions};
use crate::error::{ModelError, Result};
use crate::flow_context::FlowContext;
use crate::flowables::{
    Flowable, Footnote, FootnoteMarkerFlowable, HeadingFlowable, PageBreak, TextFlowable, TextStyle,
};
use crate::layout_spec::LayoutSpec as FlavorLayoutSpec;
use crate::pps::{lower_psm, PagePresentation};
use crate::provenance::{self, ProvenanceConfig};
use crate::psm::LayoutDocument;
use crate::render_pdf::{PdfConformance, RenderOptions};
use crate::resolver::DEFAULT_MAX_PASSES;
use crate::stream::deferred::{DeferredItem, DeferredState};
use crate::stream::events::{
    flow_kind, page_kind, AnchorPayload, ArtifactPagePayload, DeferredResolvedPayload,
    DocumentEndPayload, DocumentStartPayload, EventDecoder, EventEnvelope, FlowEvent,
    HeadingPayload, InlineBreakPayload, LinkPayload, MarkerPayload, NoteRefPayload, PageBoxPayload,
    PageBreakPayload, PageDeferredPayload, PageEndPayload, PageEvent, PageFootnotePayload,
    PageStartPayload, ParagraphEndPayload, ParagraphStartPayload, StreamEndPayload,
    StyleDefPayload, TextRunPayload, DEFAULT_MAX_LINE_BYTES, PROTOCOL_VERSION,
};
use crate::stream::sink::{EikogramPdfSink, PdfSink, StreamDocumentMeta};
use crate::stream::store::PageArtifact;
use crate::style::StyleValue;
use crate::textlayout::ParagraphRun;

/// Default limit for input events per stream.
pub const DEFAULT_MAX_EVENTS: usize = 1_000_000;
/// Default limit for flowables per document.
pub const DEFAULT_MAX_FLOWABLES: usize = 1_000_000;
/// Default limit for deferred items per document.
pub const DEFAULT_MAX_DEFERRED: usize = 100_000;

/// Immutable layout rules shared by stream layouts.
#[derive(Debug, Clone)]
pub struct LayoutRules {
    /// Flavor pipeline providing the layout spec, page-master projection and
    /// font resolution.
    pub pipeline: Arc<ConfigDrivenPipeline>,
    /// Base document metadata overlaid by `flow.document_start`.
    pub metadata: Metadata,
    /// PDF render options (fonts, conformance profile, language).
    pub render_options: RenderOptions,
    /// Engine pagination options.
    pub layout_options: LayoutOptions,
    /// Maximum input events accepted.
    pub max_events: usize,
    /// Maximum flowables accepted.
    pub max_flowables: usize,
    /// Maximum deferred items accepted.
    pub max_deferred: usize,
    /// Maximum bytes per JSON Lines event record.
    pub max_line_bytes: usize,
}

impl LayoutRules {
    /// Builds rules from a flavor pipeline; font paths are resolved for the
    /// renderer from the pipeline's layout spec.
    pub fn new(pipeline: ConfigDrivenPipeline) -> Self {
        let font_paths = pipeline.resolved_font_paths_for_renderer();
        Self {
            pipeline: Arc::new(pipeline),
            metadata: Metadata::new(),
            render_options: RenderOptions {
                font_paths,
                ..RenderOptions::default()
            },
            layout_options: LayoutOptions {
                retry_split_tail: true,
            },
            max_events: DEFAULT_MAX_EVENTS,
            max_flowables: DEFAULT_MAX_FLOWABLES,
            max_deferred: DEFAULT_MAX_DEFERRED,
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
        }
    }

    /// Builds rules directly from a flavor layout spec with default engine
    /// and render options.
    pub fn from_spec(spec: FlavorLayoutSpec) -> Self {
        let pipeline = ConfigDrivenPipeline {
            flavor_dir: PathBuf::from("stream"),
            layout_spec: spec,
            adapter_rules: Value::Object(Default::default()),
            flow_rules: Value::Object(Default::default()),
            manifest: None,
            input_path: None,
            extra_image_dirs: Vec::new(),
            logo_path: None,
            strict: false,
            max_passes: DEFAULT_MAX_PASSES,
        };
        Self::new(pipeline)
    }

    /// Sets base document metadata.
    pub fn with_metadata(mut self, metadata: Metadata) -> Self {
        self.metadata = metadata;
        self
    }

    /// Sets the render options.
    pub fn with_render_options(mut self, render_options: RenderOptions) -> Self {
        self.render_options = render_options;
        self
    }

    /// Sets the PDF conformance claim.
    pub fn with_conformance(mut self, conformance: PdfConformance) -> Self {
        self.render_options.conformance = conformance;
        self
    }

    /// Sets engine pagination options.
    pub fn with_layout_options(mut self, layout_options: LayoutOptions) -> Self {
        self.layout_options = layout_options;
        self
    }

    /// Sets explicit resource limits.
    pub fn with_limits(
        mut self,
        max_events: usize,
        max_flowables: usize,
        max_deferred: usize,
        max_line_bytes: usize,
    ) -> Self {
        self.max_events = max_events;
        self.max_flowables = max_flowables;
        self.max_deferred = max_deferred;
        self.max_line_bytes = max_line_bytes;
        self
    }
}

/// Lifecycle state of a [`StreamLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamState {
    /// No `flow.document_start` received yet.
    Ready,
    /// Accepting input events.
    Started,
    /// `flow.document_end` processed and output finalized.
    Finished,
    /// A typed error occurred; the stream cannot accept more events.
    Failed,
}

/// Complete output of a finished stream.
#[derive(Debug, Clone)]
pub struct StreamOutput {
    /// Output events in emission order (the last event is `stream.end`).
    pub events: Vec<PageEvent>,
    /// Page artifacts in page order.
    pub artifacts: Vec<PageArtifact>,
    /// Paged Stream Model.
    pub psm: LayoutDocument,
    /// Lowered Page Presentation Stream pages.
    pub pps: Vec<PagePresentation>,
    /// Final PDF bytes.
    pub pdf: Vec<u8>,
    /// SHA-256 hex digest of `pdf`.
    pub pdf_digest: String,
    /// Renderer diagnostics from the sink.
    pub report_diagnostics: Vec<Diagnostic>,
    /// Provenance manifest when configured.
    pub provenance: Option<Value>,
    /// Deferred state snapshot.
    pub deferred: Vec<DeferredItem>,
}

struct OpenParagraph {
    style_id: String,
    style: TextStyle,
    runs: Vec<ParagraphRun>,
    anchor_id: Option<String>,
}

/// Resumable streaming layout state machine.
pub struct StreamLayout {
    rules: Arc<LayoutRules>,
    state: StreamState,
    decoder: EventDecoder,
    next_seq: u64,
    events_seen: usize,
    flowables: Vec<Flowable>,
    spec_cache: FlavorLayoutSpec,
    paragraph: Option<OpenParagraph>,
    pending_anchor_id: Option<String>,
    pending_named_page: Option<String>,
    metadata: Metadata,
    deferred: DeferredState,
    sink: Box<dyn PdfSink>,
    provenance_config: Option<ProvenanceConfig>,
    emitted_events: Vec<PageEvent>,
    output: Option<StreamOutput>,
}

impl StreamLayout {
    /// Creates a stream layout with an in-memory eikogram PDF sink.
    pub fn new(rules: Arc<LayoutRules>) -> Self {
        let decoder = EventDecoder::new(rules.max_line_bytes);
        let sink = Box::new(EikogramPdfSink::new(rules.render_options.clone()));
        let spec_cache = rules.pipeline.layout_spec.clone();
        Self {
            rules,
            state: StreamState::Ready,
            decoder,
            next_seq: 0,
            events_seen: 0,
            flowables: Vec::new(),
            spec_cache,
            paragraph: None,
            pending_anchor_id: None,
            pending_named_page: None,
            metadata: Metadata::new(),
            deferred: DeferredState::new(),
            sink,
            provenance_config: None,
            emitted_events: Vec::new(),
            output: None,
        }
    }

    /// Replaces the page sink (for example a file-spooled eikogram sink).
    pub fn with_sink(mut self, sink: Box<dyn PdfSink>) -> Self {
        self.sink = sink;
        self
    }

    /// Enables provenance manifest generation for the finalized PDF.
    pub fn with_provenance(mut self, config: ProvenanceConfig) -> Self {
        self.provenance_config = Some(config);
        self
    }

    /// Current lifecycle state.
    pub fn state(&self) -> StreamState {
        self.state
    }

    /// Next expected input sequence number.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Output events emitted so far.
    pub fn events(&self) -> &[PageEvent] {
        &self.emitted_events
    }

    /// Deferred state accumulated so far.
    pub fn deferred(&self) -> &DeferredState {
        &self.deferred
    }

    /// Finished output, when available.
    pub fn output(&self) -> Option<&StreamOutput> {
        self.output.as_ref()
    }

    /// Pushes one decoded input event, returning any page events emitted as
    /// a result (empty until `flow.document_end`).
    pub fn push(&mut self, event: FlowEvent) -> Result<Vec<PageEvent>> {
        if matches!(self.state, StreamState::Finished | StreamState::Failed) {
            return Err(ModelError::Stream(format!(
                "event received in {:?} stream state",
                self.state
            )));
        }
        if event.protocol != PROTOCOL_VERSION {
            self.state = StreamState::Failed;
            return Err(ModelError::Stream(format!(
                "unsupported protocol version {} (supported {})",
                event.protocol, PROTOCOL_VERSION
            )));
        }
        if event.seq != self.next_seq {
            self.state = StreamState::Failed;
            return Err(ModelError::Stream(format!(
                "expected event seq {}, received {}",
                self.next_seq, event.seq
            )));
        }
        if self.events_seen >= self.rules.max_events {
            self.state = StreamState::Failed;
            return Err(ModelError::StreamLimit(format!(
                "event limit {} exceeded",
                self.rules.max_events
            )));
        }
        match self.state {
            StreamState::Ready if event.kind != flow_kind::DOCUMENT_START => {
                self.state = StreamState::Failed;
                return Err(ModelError::Stream(format!(
                    "first event must be `{}`, received `{}`",
                    flow_kind::DOCUMENT_START,
                    event.kind
                )));
            }
            StreamState::Started if event.kind == flow_kind::DOCUMENT_START => {
                self.state = StreamState::Failed;
                return Err(ModelError::Stream(
                    "duplicate flow.document_start".to_string(),
                ));
            }
            _ => {}
        }
        let before = self.emitted_events.len();
        let document_end = event.kind == flow_kind::DOCUMENT_END;
        if let Err(error) = self.apply(&event.kind, event.payload) {
            self.state = StreamState::Failed;
            return Err(error);
        }
        self.next_seq += 1;
        self.events_seen += 1;
        if document_end {
            self.state = StreamState::Finished;
        }
        Ok(self.emitted_events[before..].to_vec())
    }

    /// Feeds a byte chunk of JSON Lines events (arbitrary byte boundaries
    /// are accepted), pushing every complete event in order.
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Result<Vec<PageEvent>> {
        let decoded = match self.decoder.push_chunk(chunk) {
            Ok(decoded) => decoded,
            Err(error) => {
                self.state = StreamState::Failed;
                return Err(error);
            }
        };
        let mut emitted = Vec::new();
        for event in decoded {
            emitted.extend(self.push(event)?);
        }
        Ok(emitted)
    }

    /// Flushes a trailing JSON line and returns the finished output. Fails
    /// with a typed error when `flow.document_end` was never received.
    pub fn finish(&mut self) -> Result<StreamOutput> {
        match self.state {
            StreamState::Failed => Err(ModelError::Stream(
                "stream is in a failed state".to_string(),
            )),
            StreamState::Ready => Err(ModelError::Stream(
                "flow.document_start not received".to_string(),
            )),
            StreamState::Started => {
                let trailing = match self.decoder.finish() {
                    Ok(trailing) => trailing,
                    Err(error) => {
                        self.state = StreamState::Failed;
                        return Err(error);
                    }
                };
                for event in trailing {
                    self.push(event)?;
                }
                if self.state != StreamState::Finished {
                    self.state = StreamState::Failed;
                    return Err(ModelError::Stream(
                        "flow.document_end not received".to_string(),
                    ));
                }
                self.output
                    .clone()
                    .ok_or_else(|| ModelError::Stream("stream produced no output".to_string()))
            }
            StreamState::Finished => self
                .output
                .clone()
                .ok_or_else(|| ModelError::Stream("stream produced no output".to_string())),
        }
    }

    fn apply(&mut self, kind: &str, payload: Value) -> Result<()> {
        match kind {
            flow_kind::DOCUMENT_START => {
                let payload: DocumentStartPayload = parse_payload(kind, payload)?;
                self.metadata = self.rules.metadata.clone();
                for (key, value) in payload.metadata {
                    self.metadata.insert(key, value);
                }
                self.state = StreamState::Started;
                Ok(())
            }
            flow_kind::STYLE_DEF => {
                let payload: StyleDefPayload = parse_payload(kind, payload)?;
                let attrs: BTreeMap<String, StyleValue> = payload
                    .attrs
                    .iter()
                    .map(|(key, value)| (key.clone(), StyleValue::from_json(value)))
                    .collect();
                let _ = self.spec_cache.styles.register(payload.name, attrs);
                Ok(())
            }
            flow_kind::PARAGRAPH_START => {
                let payload: ParagraphStartPayload = parse_payload(kind, payload)?;
                if self.paragraph.is_some() {
                    return Err(duplicate_block("flow.paragraph_start", "paragraph"));
                }
                let style_id = payload.style.unwrap_or_else(|| "body".to_string());
                let pending_master = self.pending_named_page.take();
                let mut style = self.text_style(&style_id);
                if let Some(master) = pending_master {
                    style.page = Some(master);
                }
                let anchor_id = payload.anchor_id.or_else(|| self.pending_anchor_id.take());
                self.paragraph = Some(OpenParagraph {
                    style_id,
                    style,
                    runs: Vec::new(),
                    anchor_id,
                });
                Ok(())
            }
            flow_kind::PARAGRAPH_END => {
                let _: ParagraphEndPayload = parse_payload(kind, payload)?;
                self.close_paragraph()
            }
            flow_kind::TEXT_RUN => {
                let payload: TextRunPayload = parse_payload(kind, payload)?;
                let paragraph_style_id = self
                    .paragraph
                    .as_ref()
                    .map(|paragraph| paragraph.style_id.clone())
                    .ok_or_else(|| outside_paragraph("flow.text_run"))?;
                let run_style = match &payload.style {
                    Some(id) => self.text_style(id),
                    None => self.text_style(&paragraph_style_id),
                };
                let mut run = run_style.run(payload.text);
                run.font = Some(run_style.font_name.clone());
                let paragraph = self
                    .paragraph
                    .as_mut()
                    .ok_or_else(|| outside_paragraph("flow.text_run"))?;
                paragraph.runs.push(run);
                Ok(())
            }
            flow_kind::INLINE_BREAK => {
                let payload: InlineBreakPayload = parse_payload(kind, payload)?;
                match payload.kind.as_str() {
                    "line" => {
                        let paragraph = self
                            .paragraph
                            .as_mut()
                            .ok_or_else(|| outside_paragraph("flow.inline_break"))?;
                        if let Some(last) = paragraph.runs.last_mut() {
                            last.text.push('\n');
                        } else {
                            let mut run = paragraph.style.run("\n");
                            run.font = Some(paragraph.style.font_name.clone());
                            paragraph.runs.push(run);
                        }
                        Ok(())
                    }
                    "page" => {
                        if self.paragraph.is_some() {
                            self.close_paragraph()?;
                        }
                        self.push_flowable(Flowable::PageBreak(PageBreak::new()))
                    }
                    other => Err(ModelError::Stream(format!(
                        "unsupported inline break kind `{other}` (expected line or page)"
                    ))),
                }
            }
            flow_kind::HEADING => {
                let payload: HeadingPayload = parse_payload(kind, payload)?;
                if self.paragraph.is_some() {
                    return Err(ModelError::Stream(
                        "flow.heading received inside an open paragraph".to_string(),
                    ));
                }
                let style_id = payload.style.unwrap_or_else(|| "heading_1".to_string());
                let pending_master = self.pending_named_page.take();
                let mut style = self.text_style(&style_id);
                if let Some(master) = pending_master {
                    style.page = Some(master);
                }
                let anchor_id = match payload.id {
                    Some(id) => {
                        if self.pending_anchor_id.is_some() {
                            return Err(ModelError::Stream(
                                "multiple pending anchors before a heading".to_string(),
                            ));
                        }
                        Some(id)
                    }
                    None => self.pending_anchor_id.take(),
                };
                let mut heading =
                    HeadingFlowable::new(payload.title, style).with_level(payload.level);
                if let Some(number) = payload.number {
                    heading = heading.with_number(number);
                }
                if let Some(id) = anchor_id {
                    self.ensure_deferred_capacity(1)?;
                    if self.deferred.register_anchor(id.clone()).is_err() {
                        return Err(ModelError::Stream(format!(
                            "duplicate deferred anchor id `{id}`"
                        )));
                    }
                    heading = heading.with_id(id);
                }
                self.push_flowable(Flowable::Heading(heading))
            }
            flow_kind::NOTE_REF => {
                let payload: NoteRefPayload = parse_payload(kind, payload)?;
                if self.paragraph.is_some() {
                    return Err(ModelError::Stream(
                        "flow.note_ref must appear outside an open paragraph".to_string(),
                    ));
                }
                let id = payload
                    .id
                    .unwrap_or_else(|| format!("note-{}", self.next_seq));
                self.ensure_deferred_capacity(1)?;
                if self.deferred.register_footnote(id.clone()).is_err() {
                    return Err(ModelError::Stream(format!(
                        "duplicate deferred footnote id `{id}`"
                    )));
                }
                let footnote = Footnote::from_text(payload.marker, payload.body).with_id(id);
                self.push_flowable(Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(
                    footnote,
                )))
            }
            flow_kind::MARKER => {
                let payload: MarkerPayload = parse_payload(kind, payload)?;
                if self.paragraph.is_some() {
                    return Err(ModelError::Stream(
                        "flow.marker must appear outside an open paragraph".to_string(),
                    ));
                }
                let style_id = payload.style.unwrap_or_else(|| "body".to_string());
                let mut style = self.text_style(&style_id);
                style.running = Some(payload.name);
                let mut run = style.run(payload.text);
                run.font = Some(style.font_name.clone());
                self.push_flowable(Flowable::Text(TextFlowable::new(vec![run], style)))
            }
            flow_kind::ANCHOR => {
                let payload: AnchorPayload = parse_payload(kind, payload)?;
                if self.paragraph.is_some() {
                    return Err(ModelError::Stream(
                        "flow.anchor received inside an open paragraph; use flow.paragraph_start.anchor_id"
                            .to_string(),
                    ));
                }
                if self.pending_anchor_id.is_some() {
                    return Err(ModelError::Stream(
                        "multiple pending anchors before a block".to_string(),
                    ));
                }
                self.pending_anchor_id = Some(payload.id);
                Ok(())
            }
            flow_kind::LINK => {
                let payload: LinkPayload = parse_payload(kind, payload)?;
                self.ensure_deferred_capacity(1)?;
                if self
                    .deferred
                    .register_link(payload.id, payload.target, payload.source)
                    .is_err()
                {
                    return Err(ModelError::Stream("duplicate deferred link id".to_string()));
                }
                Ok(())
            }
            flow_kind::PAGE_BREAK => {
                let payload: PageBreakPayload = parse_payload(kind, payload)?;
                if self.paragraph.is_some() {
                    return Err(ModelError::Stream(
                        "flow.page_break received inside an open paragraph".to_string(),
                    ));
                }
                if let Some(master) = payload.master {
                    self.pending_named_page = Some(master);
                }
                self.push_flowable(Flowable::PageBreak(PageBreak::new()))
            }
            flow_kind::DOCUMENT_END => {
                let _: DocumentEndPayload = parse_payload(kind, payload)?;
                if self.paragraph.is_some() {
                    return Err(ModelError::Stream(
                        "flow.paragraph_end missing before flow.document_end".to_string(),
                    ));
                }
                if self.pending_anchor_id.is_some() {
                    return Err(ModelError::Stream(
                        "dangling anchor before flow.document_end".to_string(),
                    ));
                }
                if self.pending_named_page.is_some() {
                    return Err(ModelError::Stream(
                        "page master without following content before flow.document_end"
                            .to_string(),
                    ));
                }
                self.finish_layout()
            }
            other => Err(ModelError::Stream(format!(
                "unknown flow event kind `{other}`"
            ))),
        }
    }

    fn close_paragraph(&mut self) -> Result<()> {
        let Some(mut paragraph) = self.paragraph.take() else {
            return Err(ModelError::Stream(
                "flow.paragraph_end without flow.paragraph_start".to_string(),
            ));
        };
        if paragraph.runs.is_empty() {
            let mut run = paragraph.style.run("");
            run.font = Some(paragraph.style.font_name.clone());
            paragraph.runs.push(run);
        }
        let mut text = TextFlowable::new(paragraph.runs, paragraph.style);
        if let Some(id) = paragraph.anchor_id {
            self.ensure_deferred_capacity(1)?;
            if self.deferred.register_anchor(id.clone()).is_err() {
                return Err(ModelError::Stream(format!(
                    "duplicate deferred anchor id `{id}`"
                )));
            }
            text = text.with_anchor_id(id);
        }
        self.push_flowable(Flowable::Text(text))
    }

    fn push_flowable(&mut self, flowable: Flowable) -> Result<()> {
        if self.flowables.len() >= self.rules.max_flowables {
            return Err(ModelError::StreamLimit(format!(
                "flowable limit {} exceeded",
                self.rules.max_flowables
            )));
        }
        self.flowables.push(flowable);
        Ok(())
    }

    fn ensure_deferred_capacity(&self, additional: usize) -> Result<()> {
        if self.deferred.len().saturating_add(additional) > self.rules.max_deferred {
            return Err(ModelError::StreamLimit(format!(
                "deferred item limit {} exceeded",
                self.rules.max_deferred
            )));
        }
        Ok(())
    }

    fn text_style(&self, id: &str) -> TextStyle {
        TextStyle::from(&self.spec_cache.resolve_style(id))
    }

    fn finish_layout(&mut self) -> Result<()> {
        self.rules.pipeline.register_fonts()?;
        let spec = self.spec_cache.clone();
        let page_master_name = spec.default_page_template.clone();
        let template = spec.page_template(None)?;
        let master = page_master_from_template(template);
        let engine_spec = engine_layout_spec(&spec);
        let info = document_info(&self.metadata);
        let mut context = FlowContext::new();
        let psm = layout_flowables_with_context_and_options(
            &master,
            &page_master_name,
            &self.flowables,
            info,
            Some(&engine_spec),
            &mut context,
            self.rules.layout_options,
        );
        let pps = lower_psm(&psm);
        if psm.pages.len() != pps.len() {
            return Err(ModelError::Stream(format!(
                "PSM has {} pages but PPS lowered to {}",
                psm.pages.len(),
                pps.len()
            )));
        }
        let mut anchor_pages: BTreeMap<String, u32> = BTreeMap::new();
        for anchor in &psm.anchors {
            if let Some(id) = &anchor.id {
                anchor_pages.entry(id.clone()).or_insert(anchor.page);
            }
            // PSM anchors carry the author-visible anchor id in
            // `source.node` and a box-derived id in `id`; links resolve
            // against the author-visible id.
            anchor_pages
                .entry(anchor.source.node.clone())
                .or_insert(anchor.page);
        }
        for heading in &context.heading_entries {
            if let Some(id) = &heading.id {
                anchor_pages
                    .entry(id.clone())
                    .or_insert(heading.page_number);
            }
        }
        let mut footnote_pages: BTreeMap<String, u32> = BTreeMap::new();
        let mut page_footnotes: Vec<(u32, PageFootnotePayload)> = Vec::new();
        for annotation in &psm.annotations {
            if annotation.kind != "footnote" {
                continue;
            }
            let Some(page) = anchor_pages.get(&annotation.anchor).copied() else {
                continue;
            };
            footnote_pages.insert(annotation.annotation.clone(), page);
            page_footnotes.push((
                page,
                PageFootnotePayload {
                    page,
                    id: annotation.annotation.clone(),
                    anchor: annotation.anchor.clone(),
                    rect: annotation.rect,
                },
            ));
        }
        let heading_items = context.heading_entries.len().saturating_mul(2);
        self.ensure_deferred_capacity(heading_items.saturating_add(1))?;
        self.deferred.add_headings(&context.heading_entries);
        self.deferred.resolve_anchors(&anchor_pages)?;
        self.deferred.resolve_links(&anchor_pages)?;
        self.deferred.resolve_footnotes(&footnote_pages)?;
        let page_count = u32::try_from(psm.pages.len()).unwrap_or(u32::MAX);
        self.deferred.register_page_total("pages");
        self.deferred.resolve_page_totals(page_count);
        self.deferred.ensure_resolved()?;

        let title = metadata_string(&self.metadata, "title")
            .or_else(|| (!psm.document.title.is_empty()).then(|| psm.document.title.clone()));
        let lang = metadata_string(&self.metadata, "lang")
            .or_else(|| (!psm.document.lang.is_empty()).then(|| psm.document.lang.clone()));
        let doc_meta = StreamDocumentMeta {
            metadata: self.metadata.clone(),
            title,
            lang,
            headings: context.heading_entries.clone(),
        };

        self.sink.begin(&doc_meta)?;
        let mut output_seq = 0u64;
        let mut events: Vec<PageEvent> = Vec::new();
        let mut artifacts: Vec<PageArtifact> = Vec::new();
        for (psm_page, pps_page) in psm.pages.iter().zip(pps.iter()) {
            let page_no = psm_page.number;
            let width = psm_page.media_box.width;
            let height = psm_page.media_box.height;
            let artifact = PageArtifact::new(page_no, width, height, pps_page.clone())?;
            self.sink.begin_page(page_no, width, height)?;
            events.push(emit_event(
                &mut output_seq,
                page_kind::PAGE_START,
                &PageStartPayload {
                    page: page_no,
                    page_master: psm_page.page_master.clone(),
                    width,
                    height,
                },
            )?);
            for region in &psm_page.regions {
                for item in &region.items {
                    events.push(emit_event(
                        &mut output_seq,
                        page_kind::PAGE_BOX,
                        &PageBoxPayload {
                            page: page_no,
                            region: region.name.clone(),
                            item: item.clone(),
                        },
                    )?);
                }
            }
            for (footnote_page, footnote) in &page_footnotes {
                if *footnote_page == page_no {
                    events.push(emit_event(
                        &mut output_seq,
                        page_kind::PAGE_FOOTNOTE,
                        footnote,
                    )?);
                }
            }
            let pending = self.deferred.pending_on_page(page_no);
            if !pending.is_empty() {
                events.push(emit_event(
                    &mut output_seq,
                    page_kind::PAGE_DEFERRED,
                    &PageDeferredPayload {
                        page: page_no,
                        pending,
                    },
                )?);
            }
            events.push(emit_event(
                &mut output_seq,
                page_kind::PAGE_END,
                &PageEndPayload {
                    page: page_no,
                    digest: artifact.digest.clone(),
                    width,
                    height,
                },
            )?);
            events.push(emit_event(
                &mut output_seq,
                page_kind::ARTIFACT_PAGE,
                &ArtifactPagePayload {
                    artifact: artifact.clone(),
                },
            )?);
            self.sink.append_content(&artifact)?;
            self.sink.end_page(&artifact)?;
            artifacts.push(artifact);
        }
        let resolved = self.deferred.resolved_items();
        if !resolved.is_empty() {
            events.push(emit_event(
                &mut output_seq,
                page_kind::PAGE_DEFERRED_RESOLVED,
                &DeferredResolvedPayload { items: resolved },
            )?);
        }
        let pdf = self.sink.finalize(&doc_meta)?;
        let pdf_digest = provenance::sha256_hex(&pdf);
        let report_diagnostics = self.sink.diagnostics();
        let total_diagnostics = psm.diagnostics.len() + report_diagnostics.len();
        events.push(emit_event(
            &mut output_seq,
            page_kind::STREAM_END,
            &StreamEndPayload {
                pages: page_count,
                diagnostics: total_diagnostics,
                pdf_digest: pdf_digest.clone(),
            },
        )?);
        let provenance_manifest = self.provenance_config.as_ref().map(|config| {
            provenance::build_manifest(
                config,
                &pdf_digest,
                serde_json::json!({
                    "format": "arrolio.stream",
                    "protocol": PROTOCOL_VERSION,
                    "pages": page_count,
                }),
            )
        });
        let deferred_items = self.deferred.items();
        let output = StreamOutput {
            events: events.clone(),
            artifacts,
            psm,
            pps,
            pdf,
            pdf_digest,
            report_diagnostics,
            provenance: provenance_manifest,
            deferred: deferred_items,
        };
        self.emitted_events.extend(events);
        self.output = Some(output);
        Ok(())
    }
}

fn parse_payload<T: serde::de::DeserializeOwned>(kind: &str, payload: Value) -> Result<T> {
    serde_json::from_value(payload)
        .map_err(|error| ModelError::Stream(format!("invalid payload for `{kind}`: {error}")))
}

fn duplicate_block(kind: &str, what: &str) -> ModelError {
    ModelError::Stream(format!("{kind} received inside an open {what}"))
}

fn outside_paragraph(kind: &str) -> ModelError {
    ModelError::Stream(format!("{kind} received outside a paragraph"))
}

fn emit_event(seq: &mut u64, kind: &str, payload: &impl Serialize) -> Result<PageEvent> {
    let event = EventEnvelope::new(*seq, kind, payload)?;
    *seq += 1;
    Ok(event)
}

fn metadata_string(metadata: &Metadata, key: &str) -> Option<String> {
    metadata
        .get(key)
        .filter(|value| !matches!(value, Value::Null | Value::Bool(false)))
        .map(|value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
}
