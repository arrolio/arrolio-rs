//! Streaming page sinks: the boundary between the layout core and PDF bytes.

use serde_json::Value;

use crate::content_model::Metadata;
use crate::diagnostics::Diagnostic;
use crate::error::{ModelError, Result};
use crate::flow_context::HeadingEntry;
use crate::render_pdf::{
    render_document_with_options_and_report, DocumentMetadata, PdfPage, RenderOptions, RenderReport,
};
use crate::stream::store::{PageArtifact, PageStore};

/// Document-level information handed to a sink at `begin` and `finalize`.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamDocumentMeta {
    /// Merged document metadata (rules metadata overlaid with the
    /// `flow.document_start` metadata).
    pub metadata: Metadata,
    /// Document title (from metadata or the PSM document).
    pub title: Option<String>,
    /// Document language tag (from metadata or the PSM document).
    pub lang: Option<String>,
    /// Headings recorded during layout, in document order (outlines).
    pub headings: Vec<HeadingEntry>,
}

/// Consumer of streamed page artifacts. `EikogramPdfSink` is the production
/// implementation; custom sinks (for example file spools or tests) implement
/// the same state machine.
pub trait PdfSink {
    /// Opens a document.
    fn begin(&mut self, doc: &StreamDocumentMeta) -> Result<()>;
    /// Starts a page with its media-box dimensions in points.
    fn begin_page(&mut self, page: u32, width: f64, height: f64) -> Result<()>;
    /// Accepts the immutable page artifact for the active page.
    fn append_content(&mut self, artifact: &PageArtifact) -> Result<()>;
    /// Closes the active page.
    fn end_page(&mut self, artifact: &PageArtifact) -> Result<()>;
    /// Finalizes the document and returns the PDF bytes.
    fn finalize(&mut self, doc: &StreamDocumentMeta) -> Result<Vec<u8>>;
    /// Renderer diagnostics collected so far.
    fn diagnostics(&self) -> Vec<Diagnostic> {
        Vec::new()
    }
}

/// Production sink backed by the `eikogram-pdf` document renderer, with the
/// page artifacts spooled in a [`PageStore`].
pub struct EikogramPdfSink {
    render_options: RenderOptions,
    store: PageStore,
    report: Option<RenderReport>,
    active: bool,
}

impl EikogramPdfSink {
    /// Creates a sink with an in-memory page store.
    pub fn new(render_options: RenderOptions) -> Self {
        Self::with_store(render_options, PageStore::memory())
    }

    /// Creates a sink with an explicit page store (memory, wasm or file).
    pub fn with_store(render_options: RenderOptions, store: PageStore) -> Self {
        Self {
            render_options,
            store,
            report: None,
            active: false,
        }
    }

    /// The page store holding the emitted artifacts.
    pub fn store(&self) -> &PageStore {
        &self.store
    }

    /// The render report from the last [`PdfSink::finalize`] call.
    pub fn render_report(&self) -> Option<&RenderReport> {
        self.report.as_ref()
    }
}

impl PdfSink for EikogramPdfSink {
    fn begin(&mut self, _doc: &StreamDocumentMeta) -> Result<()> {
        if self.active {
            return Err(ModelError::Stream(
                "sink.begin called while a document is already open".to_string(),
            ));
        }
        self.report = None;
        self.active = true;
        Ok(())
    }

    fn begin_page(&mut self, page: u32, _width: f64, _height: f64) -> Result<()> {
        if !self.active {
            return Err(ModelError::Stream(
                "sink.begin_page called before sink.begin".to_string(),
            ));
        }
        let expected = u32::try_from(self.store.len() + 1).unwrap_or(u32::MAX);
        if page != expected {
            return Err(ModelError::Stream(format!(
                "sink page {page} does not match expected page {expected}"
            )));
        }
        Ok(())
    }

    fn append_content(&mut self, artifact: &PageArtifact) -> Result<()> {
        if !self.active {
            return Err(ModelError::Stream(
                "sink.append_content called before sink.begin".to_string(),
            ));
        }
        self.store.push(artifact.clone())
    }

    fn end_page(&mut self, artifact: &PageArtifact) -> Result<()> {
        let expected = u32::try_from(self.store.len()).unwrap_or(u32::MAX);
        if artifact.page != expected {
            return Err(ModelError::Stream(format!(
                "sink.end_page for page {} with {} stored pages",
                artifact.page,
                self.store.len()
            )));
        }
        Ok(())
    }

    fn finalize(&mut self, doc: &StreamDocumentMeta) -> Result<Vec<u8>> {
        if !self.active {
            return Err(ModelError::Stream(
                "sink.finalize called before sink.begin".to_string(),
            ));
        }
        let artifacts = self.store.pages()?;
        let pps_pages: Vec<crate::pps::PagePresentation> = artifacts
            .iter()
            .map(|artifact| artifact.pps.clone())
            .collect();
        let pdf_pages: Vec<PdfPage<'_>> = pps_pages
            .iter()
            .zip(artifacts.iter())
            .map(|(presentation, artifact)| PdfPage {
                presentation,
                width: artifact.width,
                height: artifact.height,
            })
            .collect();
        let document_metadata = DocumentMetadata {
            title: doc.title.clone(),
            author: metadata_string(&doc.metadata, "author"),
            lang: doc.lang.clone(),
            ..DocumentMetadata::default()
        };
        let report = render_document_with_options_and_report(
            &pdf_pages,
            Some(&document_metadata),
            &doc.headings,
            &self.render_options,
        )?;
        let bytes = report.bytes.clone();
        self.report = Some(report);
        self.active = false;
        Ok(bytes)
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.report
            .as_ref()
            .map(|report| report.diagnostics.clone())
            .unwrap_or_default()
    }
}

fn metadata_string(metadata: &Metadata, key: &str) -> Option<String> {
    metadata
        .get(key)
        .filter(|value| !matches!(value, Value::Null | Value::Bool(false)))
        .map(value_string)
}

fn value_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
