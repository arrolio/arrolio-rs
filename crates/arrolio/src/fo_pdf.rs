//! Pure-Rust XSL-FO 1.1 → PDF pipeline.
//!
//! This module is the single-call contract for consumers (MXG, FFI, CLI):
//! compile FO XML with an explicit base directory, resolve fonts, lay out
//! the flowables into the canonical PSM/PPS model, render PDF bytes via
//! eikogram-pdf (including its prepress profiles), and optionally emit the
//! `arrolio.layout_stream` v1 JSON Lines derived from the laid-out pages.
//! No JVM, no global filesystem side effects beyond reading the requested
//! resources and writing the caller's output.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::common::Direction;
use crate::diagnostics::{Diagnostic, Severity};
use crate::error::{ModelError, Result};
use crate::fo::{self, FoCompileOptions};
use crate::pps::PagePresentation;
use crate::psm::{DocumentInfo, LayoutDocument};
use crate::render_pdf::{
    build_document_object, render_document_with_options_and_report, DocumentMetadata,
    PdfConformance, PdfPage, RenderOptions,
};
use crate::stream::{
    page_kind, ArtifactPagePayload, EventEnvelope, PageArtifact, PageBoxPayload, PageEndPayload,
    PageEvent, PageFootnotePayload, PageStartPayload, StreamEndPayload,
};

/// Default deterministic XMP metadata date used by prepress profiles.
pub const DEFAULT_METADATA_DATE: &str = "1970-01-01T00:00:00Z";

/// Output PDF profile requested from the FO → PDF pipeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FoOutputProfile {
    /// Plain PDF (Arrolio's deterministic default output).
    #[default]
    Pdf,
    /// PDF/A-4 base conformance.
    PdfA4,
    /// PDF/A-4f (embedded files allowed).
    PdfA4f,
    /// PDF/A-4e (engineering).
    PdfA4e,
    /// PDF/UA-2 accessibility conformance.
    PdfUa2,
    /// WTPDF 1.0 Reuse.
    WtpdfReuse,
    /// WTPDF 1.0 Accessibility.
    WtpdfAccessibility,
    /// PDF/A-2b via eikogram-pdf prepress.
    PdfA2b,
    /// PDF/X-4 via eikogram-pdf prepress (requires an ICC profile).
    PdfX4,
    /// PDF/X-1a:2003 via eikogram-pdf prepress (requires an ICC profile;
    /// content must already be CMYK/flattened — eikogram reports blockers).
    PdfX1a2003,
}

impl FoOutputProfile {
    /// Parses a profile name used by CLI/FFI callers.
    pub fn from_name(name: &str) -> Result<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "pdf" => Ok(Self::Pdf),
            "pdfa4" | "pdfa4-base" => Ok(Self::PdfA4),
            "pdfa4f" => Ok(Self::PdfA4f),
            "pdfa4e" => Ok(Self::PdfA4e),
            "pdfua2" | "pdfua" | "tagged" => Ok(Self::PdfUa2),
            "wtpdf1r" | "wtpdf-reuse" => Ok(Self::WtpdfReuse),
            "wtpdf1a" | "wtpdf-accessibility" => Ok(Self::WtpdfAccessibility),
            "pdfa2b" | "pdfa-2b" => Ok(Self::PdfA2b),
            "pdfx4" | "pdfx-4" => Ok(Self::PdfX4),
            "pdfx1a2003" | "pdfx1a" | "pdfx-1a" => Ok(Self::PdfX1a2003),
            other => Err(ModelError::Validation(format!(
                "unsupported FO output profile `{other}`"
            ))),
        }
    }

    /// Canonical short profile name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::PdfA4 => "pdfa4",
            Self::PdfA4f => "pdfa4f",
            Self::PdfA4e => "pdfa4e",
            Self::PdfUa2 => "pdfua2",
            Self::WtpdfReuse => "wtpdf1r",
            Self::WtpdfAccessibility => "wtpdf1a",
            Self::PdfA2b => "pdfa2b",
            Self::PdfX4 => "pdfx4",
            Self::PdfX1a2003 => "pdfx1a2003",
        }
    }

    /// Conformance profile for the regular Arrolio render path, or `None`
    /// for prepress profiles handled by eikogram-pdf.
    fn conformance(self) -> Option<PdfConformance> {
        match self {
            Self::Pdf => Some(PdfConformance::None),
            Self::PdfA4 => Some(PdfConformance::PdfA4),
            Self::PdfA4f => Some(PdfConformance::PdfA4f),
            Self::PdfA4e => Some(PdfConformance::PdfA4e),
            Self::PdfUa2 => Some(PdfConformance::PdfUa2),
            Self::WtpdfReuse => Some(PdfConformance::WtpdfReuse),
            Self::WtpdfAccessibility => Some(PdfConformance::WtpdfAccessibility),
            Self::PdfA2b | Self::PdfX4 | Self::PdfX1a2003 => None,
        }
    }
}

/// Options for [`render_pdf`].
#[derive(Debug, Clone)]
pub struct FoRenderOptions {
    /// Base directory for relative `fo:external-graphic` references.
    pub base_dir: Option<PathBuf>,
    /// Extra font directories scanned before the system defaults.
    pub font_dirs: Vec<PathBuf>,
    /// Explicit font family → file path overrides (win over scanning).
    pub font_paths: BTreeMap<String, String>,
    /// Optional page master name; defaults to the compiled document master.
    pub page_master: Option<String>,
    /// Layout document metadata (title/language/direction).
    pub document: DocumentInfo,
    /// PDF `/Info` and XMP metadata.
    pub metadata: DocumentMetadata,
    /// Requested output profile.
    pub profile: FoOutputProfile,
    /// CMYK ICC profile bytes for PDF/X-4 and PDF/X-1a:2003.
    pub icc_profile: Option<Vec<u8>>,
    /// Output condition identifier (FOGRA39, Custom, ...) for PDF/X.
    pub output_condition: Option<String>,
    /// XMP metadata date for prepress profiles; defaults to
    /// [`DEFAULT_METADATA_DATE`] for deterministic output.
    pub metadata_date: Option<String>,
    /// Emit `arrolio.layout_stream` v1 JSON Lines for the laid-out pages.
    pub emit_layout_stream: bool,
}

impl Default for FoRenderOptions {
    fn default() -> Self {
        Self {
            base_dir: None,
            font_dirs: Vec::new(),
            font_paths: BTreeMap::new(),
            page_master: None,
            document: DocumentInfo {
                id: None,
                title: "Untitled".to_string(),
                lang: "en".to_string(),
                direction: Direction::Ltr,
            },
            metadata: DocumentMetadata::default(),
            profile: FoOutputProfile::Pdf,
            icc_profile: None,
            output_condition: None,
            metadata_date: None,
            emit_layout_stream: false,
        }
    }
}

/// Result of [`render_pdf`].
#[derive(Debug, Clone)]
pub struct FoRenderReport {
    /// Rendered PDF bytes.
    pub bytes: Vec<u8>,
    /// Typed diagnostics from FO compilation, layout, lowering and rendering.
    pub diagnostics: Vec<Diagnostic>,
    /// Canonical laid-out PSM document.
    pub psm: LayoutDocument,
    /// Lowered PPS pages (one per PSM page).
    pub pps: Vec<PagePresentation>,
    /// `arrolio.layout_stream` v1 JSON Lines when requested.
    pub layout_stream_jsonl: Option<String>,
}

/// Compiles XSL-FO 1.1 XML to PDF using an explicit resource base
/// directory and font configuration.
pub fn render_pdf(fo_xml: &str, options: &FoRenderOptions) -> Result<FoRenderReport> {
    let compiled = fo::compile_with_options(
        fo_xml,
        &FoCompileOptions {
            base_dir: options.base_dir.clone(),
        },
    )?;
    let mut diagnostics = compiled.diagnostics.clone();

    let mut font_paths = fo::compiled_font_paths_with_dirs(&compiled, &options.font_dirs);
    for (name, path) in &options.font_paths {
        font_paths.insert(name.clone(), path.clone());
    }
    for (name, path) in &font_paths {
        crate::fontmetrics::Registry::register_ttf(name, path);
    }

    let document_info = resolved_document_info(options);
    let outcome = fo::layout_compiled(&compiled, options.page_master.as_deref(), document_info)?;
    let psm = outcome.document;
    diagnostics.extend(psm.diagnostics.iter().cloned());
    let (pps, lowering_diagnostics) = crate::pps::lower_psm_with_diagnostics(&psm);
    diagnostics.extend(lowering_diagnostics);
    if psm.pages.len() != pps.len() {
        return Err(ModelError::Validation(format!(
            "FO PSM has {} pages but PPS lowered to {}",
            psm.pages.len(),
            pps.len()
        )));
    }

    let metadata = resolved_document_metadata(options, &psm);
    let pdf_pages: Vec<PdfPage<'_>> = pps
        .iter()
        .zip(psm.pages.iter())
        .map(|(presentation, page)| PdfPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect();

    let base_render_options = RenderOptions {
        font_paths: font_paths.clone(),
        conformance: PdfConformance::None,
        lang: metadata.lang.clone(),
        page_range: None,
    };

    let bytes = if let Some(conformance) = options.profile.conformance() {
        let render_options = RenderOptions {
            conformance,
            ..base_render_options
        };
        let report = render_document_with_options_and_report(
            &pdf_pages,
            Some(&metadata),
            &outcome.context.heading_entries,
            &render_options,
        )?;
        diagnostics.extend(report.diagnostics);
        report.bytes
    } else {
        let (mut document, render_diagnostics) = build_document_object(
            &pdf_pages,
            Some(&metadata),
            &outcome.context.heading_entries,
            &base_render_options,
        )?;
        diagnostics.extend(render_diagnostics);
        let (bytes, profile_checks) = render_prepress_profile(&mut document, options, &psm)?;
        for message in profile_checks {
            if let Ok(diagnostic) =
                Diagnostic::new("ARO-PDF-PROFILE-001", Severity::Warning, message)
            {
                diagnostics.push(diagnostic);
            }
        }
        bytes
    };

    let layout_stream_jsonl = if options.emit_layout_stream {
        Some(render_layout_stream(
            &psm,
            &pps,
            &outcome.context.heading_entries,
            &bytes,
            diagnostics.len(),
        )?)
    } else {
        None
    };

    Ok(FoRenderReport {
        bytes,
        diagnostics,
        psm,
        pps,
        layout_stream_jsonl,
    })
}

fn resolved_document_info(options: &FoRenderOptions) -> DocumentInfo {
    let mut info = options.document.clone();
    if info.title.is_empty() || info.title == "Untitled" {
        if let Some(title) = &options.metadata.title {
            info.title = title.clone();
        }
    }
    if info.lang.is_empty() || info.lang == "en" {
        if let Some(lang) = &options.metadata.lang {
            info.lang = lang.clone();
        }
    }
    info
}

fn resolved_document_metadata(options: &FoRenderOptions, psm: &LayoutDocument) -> DocumentMetadata {
    let mut metadata = options.metadata.clone();
    if metadata.title.is_none() && !psm.document.title.is_empty() {
        metadata.title = Some(psm.document.title.clone());
    }
    if metadata.lang.is_none() {
        metadata.lang = Some(if psm.document.lang.is_empty() {
            "en".to_string()
        } else {
            psm.document.lang.clone()
        });
    }
    metadata
}

fn render_prepress_profile(
    document: &mut eikogram_pdf::Document,
    options: &FoRenderOptions,
    psm: &LayoutDocument,
) -> Result<(Vec<u8>, Vec<String>)> {
    use eikogram_pdf::prepress::{
        check_pdfa2b, check_pdfx1a, check_pdfx4, page_boxes, set_page_boxes, write_pdfa2b,
        write_pdfx1a, write_pdfx4, Bleed, Marks, OutputIntent,
    };

    match options.profile {
        FoOutputProfile::PdfA2b => {
            let bytes = write_pdfa2b(document)?;
            let issues = check_pdfa2b(&bytes);
            Ok((bytes, issues))
        }
        FoOutputProfile::PdfX4 | FoOutputProfile::PdfX1a2003 => {
            let profile = options.profile.name();
            let Some(icc) = options.icc_profile.clone() else {
                return Err(ModelError::Validation(format!(
                    "profile `{profile}` requires a CMYK ICC profile (icc_profile / --icc-profile)"
                )));
            };
            let condition = options
                .output_condition
                .clone()
                .unwrap_or_else(|| "Custom".to_string());
            let intent = OutputIntent::pdfx(icc, condition)?;
            for (index, page) in psm.pages.iter().enumerate() {
                let trim = eikogram_pdf::prepress::Rect::new(
                    0.0,
                    0.0,
                    page.media_box.width,
                    page.media_box.height,
                );
                let boxes = page_boxes(trim, Bleed::NONE, &Marks::NONE, Bleed::NONE);
                set_page_boxes(document, index, &boxes)?;
            }
            let date = options
                .metadata_date
                .clone()
                .unwrap_or_else(|| DEFAULT_METADATA_DATE.to_string());
            let bytes = match options.profile {
                FoOutputProfile::PdfX4 => write_pdfx4(document, &intent, &date)?,
                FoOutputProfile::PdfX1a2003 => write_pdfx1a(document, &intent, &date)?,
                _ => unreachable!(),
            };
            let issues = match options.profile {
                FoOutputProfile::PdfX4 => check_pdfx4(&bytes),
                FoOutputProfile::PdfX1a2003 => check_pdfx1a(&bytes),
                _ => Vec::new(),
            };
            Ok((bytes, issues))
        }
        _ => Err(ModelError::Validation(format!(
            "profile `{}` is not a prepress profile",
            options.profile.name()
        ))),
    }
}

fn emit_page_event(
    events: &mut Vec<PageEvent>,
    seq: &mut u64,
    kind: &str,
    payload: &impl serde::Serialize,
) -> Result<()> {
    events.push(EventEnvelope::new(*seq, kind, payload)?);
    *seq += 1;
    Ok(())
}

fn render_layout_stream(
    psm: &LayoutDocument,
    pps: &[PagePresentation],
    headings: &[crate::flow_context::HeadingEntry],
    pdf: &[u8],
    diagnostics_count: usize,
) -> Result<String> {
    let mut seq = 0u64;
    let mut events: Vec<PageEvent> = Vec::new();
    let mut anchor_pages: BTreeMap<String, u32> = BTreeMap::new();
    for anchor in &psm.anchors {
        if let Some(id) = &anchor.id {
            anchor_pages.entry(id.clone()).or_insert(anchor.page);
        }
        anchor_pages
            .entry(anchor.source.node.clone())
            .or_insert(anchor.page);
    }
    for heading in headings {
        if let Some(id) = &heading.id {
            anchor_pages
                .entry(id.clone())
                .or_insert(heading.page_number);
        }
    }
    let mut page_footnotes: Vec<(u32, PageFootnotePayload)> = Vec::new();
    for annotation in &psm.annotations {
        if annotation.kind != "footnote" {
            continue;
        }
        let Some(page) = anchor_pages.get(&annotation.anchor).copied() else {
            continue;
        };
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

    for (psm_page, pps_page) in psm.pages.iter().zip(pps.iter()) {
        let page_no = psm_page.number;
        let width = psm_page.media_box.width;
        let height = psm_page.media_box.height;
        let artifact = PageArtifact::new(page_no, width, height, pps_page.clone())?;
        emit_page_event(
            &mut events,
            &mut seq,
            page_kind::PAGE_START,
            &PageStartPayload {
                page: page_no,
                page_master: psm_page.page_master.clone(),
                width,
                height,
            },
        )?;
        for region in &psm_page.regions {
            for item in &region.items {
                emit_page_event(
                    &mut events,
                    &mut seq,
                    page_kind::PAGE_BOX,
                    &PageBoxPayload {
                        page: page_no,
                        region: region.name.clone(),
                        item: item.clone(),
                    },
                )?;
            }
        }
        for (footnote_page, footnote) in &page_footnotes {
            if *footnote_page == page_no {
                emit_page_event(&mut events, &mut seq, page_kind::PAGE_FOOTNOTE, footnote)?;
            }
        }
        emit_page_event(
            &mut events,
            &mut seq,
            page_kind::PAGE_END,
            &PageEndPayload {
                page: page_no,
                digest: artifact.digest.clone(),
                width,
                height,
            },
        )?;
        emit_page_event(
            &mut events,
            &mut seq,
            page_kind::ARTIFACT_PAGE,
            &ArtifactPagePayload { artifact },
        )?;
    }
    let pdf_digest = crate::provenance::sha256_hex(pdf);
    let page_count = u32::try_from(psm.pages.len()).unwrap_or(u32::MAX);
    emit_page_event(
        &mut events,
        &mut seq,
        page_kind::STREAM_END,
        &StreamEndPayload {
            pages: page_count,
            diagnostics: diagnostics_count,
            pdf_digest,
        },
    )?;
    let mut out = String::new();
    for event in &events {
        out.push_str(&event.to_canonical_line()?);
    }
    Ok(out)
}
