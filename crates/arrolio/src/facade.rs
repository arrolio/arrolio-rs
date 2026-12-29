//! High-level facade: one entry point from content + layout specification
//! to the Paged Stream Model (PSM), the Page Presentation Stream (PPS) and
//! the canonical JSON artifacts.
//!
//! The facade composes the crate's existing stages without duplicating
//! their logic:
//!
//! ```text
//! XML content + flavor directory (LayoutSpec)
//!   -> Content (generic adapter)
//!   -> PSM (paged engine, multi-pass resolver)
//!   -> PPS (lowering)
//!   -> artifacts: layout.json, diagnostics.json, PPS page JSON,
//!      content.json, layoutspec.json
//! ```
//!
//! Every JSON artifact is canonical (sorted object keys, fixed
//! indentation), newline-terminated and deterministic: identical input
//! produces byte-identical output. Documents keep their schema envelope
//! (`schema` = `arrolio.<model>`, `schema_version` =
//! [`crate::envelope::SCHEMA_VERSION`]).
//!
//! # Versioning
//!
//! Facade API version `0.1.0` (the crate version), emitting schema version
//! `0.1.0` documents. Envelope checks follow the schema migration policy:
//! same-major schema versions are accepted and a different major is
//! rejected.
//!
//! ```
//! use arrolio::facade;
//! use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
//! use arrolio::content_model::Metadata;
//! # fn demo(flavor_dir: &std::path::Path, xml: &str) -> arrolio::Result<()> {
//! let pipeline = ConfigDrivenPipeline::new(flavor_dir)?;
//! let output = facade::layout_flavor(xml, &pipeline, &Metadata::new())?;
//! let layout_json = output.layout_json()?;
//! assert!(layout_json.contains("\"schema\": \"arrolio.psm\""));
//! # Ok(())
//! # }
//! ```

use serde_json::Value;

use crate::canonical::canonical_json;
use crate::cham_adapter;
use crate::config_driven_pipeline::ConfigDrivenPipeline;
use crate::content::Content;
use crate::content_bridge;
use crate::content_model::Metadata;
use crate::diagnostics::{Diagnostic, DiagnosticsDocument};
use crate::envelope;
use crate::error::{ModelError, Result};
use crate::flow_context::FlowContext;
use crate::generic_adapter::GenericAdapter;
use crate::language::{
    parse_layoutspec, parse_pps, parse_psm, print_layoutspec, print_pps, print_psm,
};
use crate::layoutspec::LayoutSpec;
use crate::pps::{lower_psm, PagePresentation};
use crate::psm::LayoutDocument;
use crate::render_html;
use crate::render_pdf::{PageRange, PdfConformance, RenderOptions, RenderReport};
use crate::render_svg::render_svg;

// ---------------------------------------------------------------------------
// Artifact serialization
// ---------------------------------------------------------------------------

/// Ensures a JSON artifact text is newline-terminated.
fn newline_terminated(mut text: String) -> String {
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Canonical newline-terminated `layout.json` artifact for a PSM document.
///
/// The text is sorted-key pretty JSON terminated by a single newline, so
/// repeated runs are byte-identical.
pub fn layout_json(document: &LayoutDocument) -> Result<String> {
    Ok(newline_terminated(canonical_json(document)?))
}

/// Canonical newline-terminated `layoutspec.json` artifact for a
/// [`LayoutSpec`].
pub fn layoutspec_json(spec: &LayoutSpec) -> Result<String> {
    Ok(newline_terminated(canonical_json(spec)?))
}

/// Canonical newline-terminated `diagnostics.json` artifact for a
/// [`DiagnosticsDocument`].
pub fn diagnostics_document_json(document: &DiagnosticsDocument) -> Result<String> {
    Ok(newline_terminated(canonical_json(document)?))
}

/// Canonical newline-terminated `diagnostics.json` artifact for a list of
/// diagnostics.
///
/// The list is wrapped in a [`DiagnosticsDocument`] carrying the
/// `arrolio.diagnostics` envelope.
pub fn diagnostics_json(diagnostics: &[Diagnostic]) -> Result<String> {
    diagnostics_document_json(&DiagnosticsDocument::from_diagnostics(diagnostics.to_vec()))
}

/// Canonical newline-terminated PPS artifact for lowered pages.
///
/// A single page is written as one [`PagePresentation`] document
/// (`schema`: `arrolio.pps`); a multi-page document is written as a JSON
/// array of page presentations in page order.
pub fn pps_json(pages: &[PagePresentation]) -> Result<String> {
    match pages {
        [page] => Ok(newline_terminated(canonical_json(page)?)),
        _ => Ok(newline_terminated(canonical_json(&pages)?)),
    }
}

/// Canonical newline-terminated `content.json` artifact for a [`Content`]
/// document.
pub fn content_json(content: &Content) -> Result<String> {
    Ok(newline_terminated(canonical_json(content)?))
}

// ---------------------------------------------------------------------------
// Pipeline
// ---------------------------------------------------------------------------

/// Result of the full facade pipeline: PSM, lowered PPS pages and the
/// diagnostics artifact.
#[derive(Debug, Clone)]
pub struct PipelineOutput {
    /// The Paged Stream Model produced by the engine.
    pub psm: LayoutDocument,
    /// The Page Presentation Stream pages lowered from `psm`, one per page
    /// in page order.
    pub pps: Vec<PagePresentation>,
    /// Flow context of the final layout pass (headings, resolved targets).
    pub context: FlowContext,
    /// The merged document metadata used for the layout pass.
    pub metadata: Metadata,
    /// Whether the multi-pass resolver reached a fixed point.
    pub stable: bool,
    /// The `diagnostics.json` artifact for the PSM loss ledger.
    pub diagnostics: DiagnosticsDocument,
}

impl PipelineOutput {
    /// Canonical newline-terminated `layout.json` artifact.
    pub fn layout_json(&self) -> Result<String> {
        layout_json(&self.psm)
    }

    /// Canonical newline-terminated PPS artifact.
    pub fn pps_json(&self) -> Result<String> {
        pps_json(&self.pps)
    }

    /// Canonical newline-terminated `diagnostics.json` artifact.
    pub fn diagnostics_json(&self) -> Result<String> {
        diagnostics_document_json(&self.diagnostics)
    }
}

/// Runs the full flavor pipeline: XML content + flavor LayoutSpec -> PSM ->
/// PPS, collecting the merged metadata and the diagnostics artifact.
///
/// This is the facade's single layout entry point. It wraps
/// [`ConfigDrivenPipeline::layout_with_resolution_and_metadata`], lowers
/// the PSM with [`crate::pps::lower_psm`] and builds the diagnostics
/// document from the PSM loss ledger.
///
/// # Errors
///
/// Returns the underlying pipeline errors (flavor configuration, adapter,
/// layout or convergence failures).
pub fn layout_flavor(
    xml: &str,
    pipeline: &ConfigDrivenPipeline,
    metadata: &Metadata,
) -> Result<PipelineOutput> {
    layout_flavor_inner(xml, pipeline, metadata, None)
}

// ---------------------------------------------------------------------------
// Publication issue layout (design 14 / design issue #31)
// ---------------------------------------------------------------------------

/// Lays out a publication issue (cover, masthead, TOC, section dividers and
/// articles) into the Paged Stream Model through the publication flow
/// pipeline, deriving the [`crate::publication_layout::PublicationLayout`]
/// from `spec.publication` and resolving TOC page numbers through the
/// multi-pass resolver.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when `spec` has no page masters or the
/// issue has no sections, and propagates layout-pass errors.
pub fn layout_publication(
    publication: &crate::content::Publication,
    issue: &crate::content::Issue,
    spec: &LayoutSpec,
) -> Result<LayoutDocument> {
    let layout = crate::publication_layout::PublicationLayout::from_layoutspec(spec);
    crate::publication_flow::layout_issue(publication, issue, &layout, spec)
}

/// Renders a publication issue as multi-page PDF bytes through the
/// publication flow pipeline, deriving the
/// [`crate::publication_layout::PublicationLayout`] from `spec.publication`.
///
/// # Errors
///
/// Same as [`layout_publication`], plus PDF rendering errors.
pub fn render_publication_pdf(
    publication: &crate::content::Publication,
    issue: &crate::content::Issue,
    spec: &LayoutSpec,
) -> Result<Vec<u8>> {
    let layout = crate::publication_layout::PublicationLayout::from_layoutspec(spec);
    crate::publication_flow::render_issue_pdf(publication, issue, &layout, spec)
}

/// Like [`layout_flavor`], and additionally places `content`'s annotations
/// into the PSM annotation lanes and renders their text as PSM text blocks
/// before lowering to PPS.
///
/// Placement and text rendering use the flavor's `annotation_lanes`
/// configuration and annotation style (see
/// [`ConfigDrivenPipeline::place_annotations`] and
/// [`ConfigDrivenPipeline::render_annotations`]); unresolved targets and
/// unrenderable annotations are recorded in the PSM loss ledger before the
/// diagnostics artifact is built. Layer display names from the flavor and the
/// content's `annotation_layers` are applied to each page's PPS layer
/// resources.
pub fn layout_flavor_with_content(
    xml: &str,
    pipeline: &ConfigDrivenPipeline,
    metadata: &Metadata,
    content: &Content,
) -> Result<PipelineOutput> {
    layout_flavor_inner(xml, pipeline, metadata, Some(content))
}

fn layout_flavor_inner(
    xml: &str,
    pipeline: &ConfigDrivenPipeline,
    metadata: &Metadata,
    content: Option<&Content>,
) -> Result<PipelineOutput> {
    let (outcome, merged_metadata) = pipeline.layout_with_resolution_and_metadata(xml, metadata)?;
    let stable = outcome.is_stable();
    let mut psm = outcome.document;
    if let Some(content) = content {
        pipeline.place_annotations(&mut psm, content);
        pipeline.render_annotations(&mut psm, content);
    }
    let diagnostics = psm.diagnostics_document();
    let mut pps = lower_psm(&psm);
    if let Some(content) = content {
        let layers = pipeline.annotation_layer_resources(content);
        if !layers.is_empty() {
            for page in &mut pps {
                if page.resources.layers.is_some() {
                    page.resources.layers = Some(layers.clone());
                }
            }
        }
    }
    Ok(PipelineOutput {
        psm,
        pps,
        context: outcome.context,
        metadata: merged_metadata,
        stable,
        diagnostics,
    })
}

/// Renders the flavor pipeline input to multi-page PDF bytes using the
/// pipeline's default render options (resolved fonts, no conformance
/// claim).
///
/// Wraps [`ConfigDrivenPipeline::render`].
pub fn render_pdf(
    xml: &str,
    pipeline: &ConfigDrivenPipeline,
    metadata: &Metadata,
) -> Result<Vec<u8>> {
    pipeline.render(xml, metadata)
}

/// Renders the flavor pipeline input to multi-page PDF bytes claiming
/// `conformance`, resolving the flavor's font paths for the renderer.
pub fn render_pdf_with_conformance(
    xml: &str,
    pipeline: &ConfigDrivenPipeline,
    metadata: &Metadata,
    conformance: PdfConformance,
) -> Result<Vec<u8>> {
    Ok(render_pdf_report(xml, pipeline, metadata, conformance)?.bytes)
}

/// Like [`render_pdf_with_conformance`], returning the render report (PDF
/// bytes and renderer diagnostics).
pub fn render_pdf_report(
    xml: &str,
    pipeline: &ConfigDrivenPipeline,
    metadata: &Metadata,
    conformance: PdfConformance,
) -> Result<RenderReport> {
    let options = RenderOptions {
        font_paths: pipeline.resolved_font_paths_for_renderer(),
        conformance,
        ..RenderOptions::default()
    };
    pipeline.render_with_options(xml, metadata, &options)
}

/// Like [`render_pdf_report`], rendered to a page range (1-based inclusive;
/// `None` renders every page). Out-of-range requests are rejected with
/// [`crate::error::ModelError::Validation`].
pub fn render_pdf_report_for_pages(
    xml: &str,
    pipeline: &ConfigDrivenPipeline,
    metadata: &Metadata,
    conformance: PdfConformance,
    page_range: Option<PageRange>,
) -> Result<RenderReport> {
    let options = RenderOptions {
        font_paths: pipeline.resolved_font_paths_for_renderer(),
        conformance,
        page_range,
        ..RenderOptions::default()
    };
    pipeline.render_with_options(xml, metadata, &options)
}

// ---------------------------------------------------------------------------
// Output projections (SVG preview, fixed-layout HTML, fixed-layout EPUB)
// ---------------------------------------------------------------------------

/// A4 page size in points used as the SVG preview canvas fallback when a PPS
/// page has no matching PSM page geometry.
const FALLBACK_PAGE_WIDTH: f64 = 595.276;
const FALLBACK_PAGE_HEIGHT: f64 = 841.89;

/// Renders the PPS pages of a pipeline output as SVG preview documents, one
/// SVG document per page in page order.
///
/// Each SVG canvas takes its width and height from the matching PSM page's
/// `media_box` (matched by page number), so the preview matches the PSM
/// geometry; a page with no matching PSM page falls back to A4.
pub fn render_svg_pages(output: &PipelineOutput) -> Vec<String> {
    output
        .pps
        .iter()
        .map(|page| {
            let (width, height) = output
                .psm
                .pages
                .iter()
                .find(|psm_page| psm_page.number == page.page.number)
                .map(|psm_page| (psm_page.media_box.width, psm_page.media_box.height))
                .unwrap_or((FALLBACK_PAGE_WIDTH, FALLBACK_PAGE_HEIGHT));
            render_svg(page, width, height)
        })
        .collect()
}

/// Renders the PSM of a pipeline output as a fixed-layout HTML5 document
/// with one absolutely positioned page per PSM page (page geometry from
/// each page's `media_box`).
pub fn render_fixed_layout_html(output: &PipelineOutput) -> String {
    render_html::render_fixed_layout_html_from_psm(&output.psm)
}

/// Packages the PSM/PPS pages of a pipeline output as a fixed-layout
/// (pre-paginated) EPUB 3, taking EPUB metadata from the PSM document info
/// and page geometry from each page's `media_box`.
pub fn render_fixed_layout_epub(output: &PipelineOutput) -> Result<Vec<u8>> {
    crate::epub::render_fixed_layout_epub_from_psm(&output.psm)
}

// ---------------------------------------------------------------------------
// Content conversion
// ---------------------------------------------------------------------------

/// Converts flavor XML content into the v0 [`Content`] model through the
/// pipeline's generic adapter and the runtime-to-schema bridge. When the
/// flavor's LayoutSpec declares a `hierarchy`, it is applied to the section
/// tree (level names, sibling indices and labels).
pub fn content_from_xml(xml: &str, pipeline: &ConfigDrivenPipeline) -> Result<Content> {
    let adapter = GenericAdapter::new(
        pipeline.adapter_rules.clone(),
        Some(pipeline.layout_spec.clone()),
    )?;
    let document = adapter.convert(xml)?;
    let mut content = content_bridge::to_content(&document)?;
    if let Some(schema) = &pipeline.layout_spec.hierarchy {
        crate::hierarchy::apply_to_content(&mut content, schema);
    }
    Ok(content)
}

/// Converts a CHAM JSON document into the v0 [`Content`] model.
///
/// Wraps [`crate::cham_adapter::from_str`].
pub fn content_from_cham(json: &str) -> Result<Content> {
    cham_adapter::from_str(json)
}

// ---------------------------------------------------------------------------
// Model document validation
// ---------------------------------------------------------------------------

/// The typed model carried by a [`ValidatedDocument`].
#[derive(Debug, Clone, PartialEq)]
pub enum ModelDocument {
    /// A Content document (`arrolio.content`).
    Content(Content),
    /// A LayoutSpec document (`arrolio.layoutspec`).
    LayoutSpec(LayoutSpec),
    /// A Paged Stream Model document (`arrolio.psm`).
    Psm(LayoutDocument),
    /// A Page Presentation Stream document (`arrolio.pps`).
    Pps(PagePresentation),
    /// A diagnostics document (`arrolio.diagnostics`).
    Diagnostics(DiagnosticsDocument),
}

/// A model document that passed envelope validation and typed
/// deserialization.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedDocument {
    schema: String,
    schema_version: String,
    model: ModelDocument,
}

impl ValidatedDocument {
    /// The schema id carried by the document (`arrolio.psm`, ...).
    pub fn schema(&self) -> &str {
        &self.schema
    }

    /// The schema version carried by the document (`0.1.0`, ...).
    pub fn schema_version(&self) -> &str {
        &self.schema_version
    }

    /// The deserialized typed model.
    pub fn model(&self) -> &ModelDocument {
        &self.model
    }

    /// Consumes the wrapper and returns the typed model.
    pub fn into_model(self) -> ModelDocument {
        self.model
    }
}

/// Validates a JSON model document: parses the JSON, checks that it
/// carries a `schema` naming a known Arrolio model and a supported
/// `schema_version` (through [`crate::envelope::validate`]), then
/// deserializes it into the matching typed model.
///
/// # Errors
///
/// Returns [`ModelError::Json`] for malformed JSON, [`ModelError::Validation`]
/// for a non-object document or a missing envelope field,
/// [`ModelError::UnknownSchema`] / [`ModelError::UnsupportedSchemaVersion`]
/// for envelope failures, and the deserialization error when the body does
/// not match the model.
pub fn validate_json(text: &str) -> Result<ValidatedDocument> {
    let value: Value = serde_json::from_str(text)?;
    let object = value.as_object().ok_or_else(|| {
        ModelError::Validation("model document must be a JSON object".to_string())
    })?;
    let schema = object
        .get("schema")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ModelError::Validation("model document is missing a string `schema` field".to_string())
        })?
        .to_string();
    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ModelError::Validation(
                "model document is missing a string `schema_version` field".to_string(),
            )
        })?
        .to_string();
    envelope::validate(&schema, &schema_version)?;
    let model = match schema.as_str() {
        envelope::CONTENT_SCHEMA => ModelDocument::Content(serde_json::from_value(value)?),
        envelope::LAYOUTSPEC_SCHEMA => ModelDocument::LayoutSpec(serde_json::from_value(value)?),
        envelope::PSM_SCHEMA => ModelDocument::Psm(serde_json::from_value(value)?),
        envelope::PPS_SCHEMA => ModelDocument::Pps(serde_json::from_value(value)?),
        envelope::DIAGNOSTICS_SCHEMA => ModelDocument::Diagnostics(serde_json::from_value(value)?),
        other => return Err(ModelError::UnknownSchema(other.to_string())),
    };
    Ok(ValidatedDocument {
        schema,
        schema_version,
        model,
    })
}

// ---------------------------------------------------------------------------
// Model languages
// ---------------------------------------------------------------------------

/// A model-language dialect (`psm`, `pps` or `layoutspec`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// Paged Stream Model (`psm`).
    Psm,
    /// Page Presentation Stream (`pps`).
    Pps,
    /// LayoutSpec layout language (`layoutspec`).
    LayoutSpec,
}

impl Dialect {
    /// The dialect keyword written at the start of a model-language
    /// document.
    pub fn keyword(self) -> &'static str {
        match self {
            Dialect::Psm => "psm",
            Dialect::Pps => "pps",
            Dialect::LayoutSpec => "layoutspec",
        }
    }
}

/// Returns the dialect named by the leading dialect word of a
/// model-language document.
///
/// Leading whitespace and `#` / `//` line comments are skipped; the next
/// identifier is the dialect word (`psm`, `pps` or `layoutspec`).
///
/// # Errors
///
/// Returns [`ModelError::Language`] when the text is empty or starts with
/// an unknown dialect word.
pub fn detect_dialect(input: &str) -> Result<Dialect> {
    match leading_word(input) {
        Some("psm") => Ok(Dialect::Psm),
        Some("pps") => Ok(Dialect::Pps),
        Some("layoutspec") => Ok(Dialect::LayoutSpec),
        Some(other) => Err(ModelError::Language {
            line: 1,
            column: 1,
            message: format!(
                "unknown model-language dialect `{other}` (expected `psm`, `pps` or `layoutspec`)"
            ),
        }),
        None => Err(ModelError::Language {
            line: 1,
            column: 1,
            message: "empty model-language document".to_string(),
        }),
    }
}

/// Parses a model-language document and returns its canonical printed
/// projection.
///
/// The dialect is selected from the leading dialect word
/// ([`detect_dialect`]); parsing goes through the PARG model-language
/// grammars in [`crate::language`]. Parsing and printing are lossless, so
/// the result parses back to the same model.
pub fn format_model_language(input: &str) -> Result<String> {
    match detect_dialect(input)? {
        Dialect::Psm => print_psm(&parse_psm(input)?),
        Dialect::Pps => print_pps(&parse_pps(input)?),
        Dialect::LayoutSpec => print_layoutspec(&parse_layoutspec(input)?),
    }
}

fn leading_word(input: &str) -> Option<&str> {
    let bytes = input.as_bytes();
    let mut index = 0usize;
    loop {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if bytes[index..].starts_with(b"#") || bytes[index..].starts_with(b"//") {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
        } else {
            break;
        }
    }
    let start = index;
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric()
            || bytes[index] == b'_'
            || bytes[index] == b'-'
            || bytes[index] == b'.')
    {
        index += 1;
    }
    if index == start {
        None
    } else {
        input.get(start..index)
    }
}
